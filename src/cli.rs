use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{json, Value};

use crate::compiler::{check_dist, inspect_dist, CheckReport, ProjectSummary};
use crate::remote::{RemoteClient, RemoteResponse};
use crate::server::{run_server, ServeOptions};

#[derive(Debug, Parser)]
#[command(
    name = "wx-lite",
    version,
    about = "Ultra-lightweight (<30MB RAM), AI-friendly WeChat MiniProgram dist preview & debug CLI"
)]
pub struct Cli {
    /// Emit machine-readable JSON on stdout
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Args)]
pub struct RemoteTarget {
    /// Server host
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Server port
    #[arg(long, default_value_t = 9100)]
    pub port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum NavigateMethod {
    #[value(name = "navigateTo")]
    NavigateTo,
    #[value(name = "redirectTo")]
    RedirectTo,
    #[value(name = "reLaunch")]
    ReLaunch,
    #[value(name = "switchTab")]
    SwitchTab,
    #[value(name = "navigateBack")]
    NavigateBack,
}

impl NavigateMethod {
    fn as_str(self) -> &'static str {
        match self {
            Self::NavigateTo => "navigateTo",
            Self::RedirectTo => "redirectTo",
            Self::ReLaunch => "reLaunch",
            Self::SwitchTab => "switchTab",
            Self::NavigateBack => "navigateBack",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MockAction {
    Get,
    Set,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Inspect compiled MiniProgram dist structure (pages, components, subpackages, files)
    Inspect {
        /// Path to compiled dist directory
        dist_dir: PathBuf,
    },

    /// Validate dist integrity, WXML/WXSS syntax, and missing file references
    Check {
        /// Path to compiled dist directory
        dist_dir: PathBuf,
    },

    /// Start the local preview server and WebSocket debug bridge
    Serve {
        /// Path to compiled dist directory
        dist_dir: PathBuf,

        /// Bind host address
        #[arg(long, default_value = "127.0.0.1")]
        host: String,

        /// Bind port
        #[arg(long, default_value_t = 9100)]
        port: u16,

        /// Open preview URL in the default browser
        #[arg(long)]
        open: bool,

        /// Path to initial JSON mock rules file
        #[arg(long)]
        mock: Option<PathBuf>,

        /// Append structured runtime logs to a JSONL file
        #[arg(long)]
        jsonl_log: Option<PathBuf>,
    },

    /// Query running simulator state, server RSS, and recent errors
    State {
        #[command(flatten)]
        target: RemoteTarget,
    },

    /// Trigger page navigation in the active simulator session
    Navigate {
        /// Target MiniProgram page URL (optional when --method navigateBack)
        url: Option<String>,

        /// WeChat router method
        #[arg(long, value_enum, default_value = "navigateTo")]
        method: NavigateMethod,

        #[command(flatten)]
        target: RemoteTarget,
    },

    /// Apply a JSON data patch via active page setData()
    #[command(name = "set-data")]
    SetData {
        /// JSON object string, e.g. '{"count": 42}'
        json_patch: String,

        #[command(flatten)]
        target: RemoteTarget,
    },

    /// Dispatch a tap event on an element matching a CSS selector
    Tap {
        /// CSS selector inside the MiniProgram viewport
        selector: String,

        #[command(flatten)]
        target: RemoteTarget,
    },

    /// Dump the rendered MiniProgram DOM tree as compact JSON
    Dom {
        /// Optional CSS selector to scope the DOM snapshot
        #[arg(long)]
        selector: Option<String>,

        #[command(flatten)]
        target: RemoteTarget,
    },

    /// Fetch captured console, network, and error logs from the running server
    Logs {
        /// Return only warning/error logs
        #[arg(long)]
        errors_only: bool,

        /// Maximum number of log entries to return
        #[arg(long, default_value_t = 100)]
        limit: usize,

        #[command(flatten)]
        target: RemoteTarget,
    },

    /// Inspect or update runtime wx API and HTTP URL mocks
    Mock {
        /// Action: get or set
        #[arg(value_enum)]
        action: MockAction,

        /// wx API name (e.g. login) or URL/path prefix (starting with http://, https://, or /)
        api_name: Option<String>,

        /// JSON payload to return when the mock matches
        json_value: Option<String>,

        #[command(flatten)]
        target: RemoteTarget,
    },
}

pub async fn run() -> ExitCode {
    let cli = Cli::parse();
    let json_mode = cli.json;

    match dispatch(cli).await {
        Ok(code) => code,
        Err(err) => {
            if json_mode {
                let payload = json!({
                    "ok": false,
                    "error": err.to_string(),
                });
                if let Ok(text) = serde_json::to_string_pretty(&payload) {
                    println!("{text}");
                } else {
                    println!("{{\"ok\":false,\"error\":\"internal serialization error\"}}");
                }
            } else {
                eprintln!("Error: {err:#}");
            }
            ExitCode::from(1)
        }
    }
}

async fn dispatch(cli: Cli) -> Result<ExitCode> {
    let json_mode = cli.json;
    match cli.command {
        Commands::Inspect { dist_dir } => {
            let summary = inspect_dist(&dist_dir)?;
            if json_mode {
                print_json(&summary)?;
            } else {
                print_inspect_human(&summary);
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Check { dist_dir } => {
            let report = check_dist(&dist_dir)?;
            if json_mode {
                print_json(&report)?;
            } else {
                print_check_human(&report);
            }
            if report.ok {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::from(1))
            }
        }
        Commands::Serve {
            dist_dir,
            host,
            port,
            open,
            mock,
            jsonl_log,
        } => {
            run_server(ServeOptions {
                dist_dir,
                host,
                port,
                open_browser: open,
                mock_file: mock,
                jsonl_log,
            })
            .await?;
            Ok(ExitCode::SUCCESS)
        }
        Commands::State { target } => {
            let client = RemoteClient::new(&target.host, target.port);
            let resp = client.get_state().await?;
            finish_remote(resp, json_mode)
        }
        Commands::Navigate {
            url,
            method,
            target,
        } => {
            let url_str = url.unwrap_or_default();
            if method != NavigateMethod::NavigateBack && url_str.trim().is_empty() {
                bail!("url is required when method is {}", method.as_str());
            }
            let client = RemoteClient::new(&target.host, target.port);
            let resp = client
                .send_command(
                    "navigate",
                    json!({
                        "url": url_str,
                        "method": method.as_str(),
                    }),
                )
                .await?;
            finish_remote(resp, json_mode)
        }
        Commands::SetData { json_patch, target } => {
            let patch: Value = serde_json::from_str(&json_patch)
                .with_context(|| "set-data expects a valid JSON object string")?;
            if !patch.is_object() {
                bail!("set-data patch must be a JSON object");
            }
            let client = RemoteClient::new(&target.host, target.port);
            let resp = client.send_command("set_data", patch).await?;
            finish_remote(resp, json_mode)
        }
        Commands::Tap { selector, target } => {
            let client = RemoteClient::new(&target.host, target.port);
            let resp = client
                .send_command("tap", json!({ "selector": selector }))
                .await?;
            finish_remote(resp, json_mode)
        }
        Commands::Dom { selector, target } => {
            let client = RemoteClient::new(&target.host, target.port);
            let resp = client
                .send_command("get_dom", json!({ "selector": selector }))
                .await?;
            finish_remote(resp, json_mode)
        }
        Commands::Logs {
            errors_only,
            limit,
            target,
        } => {
            let client = RemoteClient::new(&target.host, target.port);
            let resp = client.get_logs(errors_only, limit).await?;
            finish_remote(resp, json_mode)
        }
        Commands::Mock {
            action,
            api_name,
            json_value,
            target,
        } => {
            let client = RemoteClient::new(&target.host, target.port);
            let resp = match action {
                MockAction::Get => client.get_mocks().await?,
                MockAction::Set => {
                    let name = api_name
                        .context("mock set requires <api_name> (or URL) and <json_value>")?;
                    let raw_val = json_value.context("mock set requires <json_value>")?;
                    let parsed: Value = serde_json::from_str(&raw_val)
                        .with_context(|| "mock set <json_value> must be valid JSON")?;
                    client.set_mock(&name, parsed).await?
                }
            };
            finish_remote(resp, json_mode)
        }
    }
}

fn finish_remote(resp: RemoteResponse, json_mode: bool) -> Result<ExitCode> {
    if json_mode {
        print_json(&resp.body)?;
    } else if resp.ok {
        print_json(&resp.body)?;
    } else {
        let msg = resp
            .body
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| resp.body.to_string());
        eprintln!("Request failed (HTTP {}): {}", resp.status, msg);
    }

    if resp.ok {
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::from(1))
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    println!("{text}");
    Ok(())
}

fn print_inspect_human(summary: &ProjectSummary) {
    println!("dist_root: {}", summary.dist_root);
    println!("entry_page: {}", summary.entry_page_path);
    println!("pages ({}):", summary.pages.len());
    for page in &summary.pages {
        if page.package_root.is_empty() {
            println!("  - {}", page.route);
        } else {
            println!("  - {} [subpackage: {}]", page.route, page.package_root);
        }
    }
    println!("components: {}", summary.components.len());
    println!("subpackages: {}", summary.subpackages.len());
    if let Some(tab_bar) = &summary.tab_bar {
        println!("tab_bar items: {}", tab_bar.list.len());
    }
    println!(
        "files: {} total ({} js, {} wxs, {} bytes)",
        summary.total_files,
        summary.js_files.len(),
        summary.wxs_files.len(),
        summary.total_bytes
    );
}

fn print_check_human(report: &CheckReport) {
    println!(
        "check: {} (errors: {}, warnings: {})",
        if report.ok { "OK" } else { "FAILED" },
        report.error_count,
        report.warning_count
    );
    for d in &report.diagnostics {
        println!(
            "  [{}] {}:{}:{} {}",
            d.level, d.file, d.line, d.column, d.message
        );
    }
}
