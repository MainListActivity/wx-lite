use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, Mutex, RwLock};

use crate::compiler::{compile_dist, CompiledBundle};
use crate::server::ServeOptions;

pub const MAX_LOG_ENTRIES: usize = 500;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MockConfig {
    #[serde(default)]
    pub apis: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub urls: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub level: String,
    pub message: String,
    pub route: String,
    pub timestamp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl LogEntry {
    pub fn info(message: impl Into<String>, route: impl Into<String>, source: Option<&str>) -> Self {
        Self {
            level: "info".to_string(),
            message: message.into(),
            route: route.into(),
            timestamp: now_ms(),
            source: source.map(str::to_string),
        }
    }

    pub fn error(
        message: impl Into<String>,
        route: impl Into<String>,
        source: Option<&str>,
    ) -> Self {
        Self {
            level: "error".to_string(),
            message: message.into(),
            route: route.into(),
            timestamp: now_ms(),
            source: source.map(str::to_string),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserSnapshot {
    pub route: String,
    #[serde(default)]
    pub page_stack: Vec<serde_json::Value>,
    #[serde(default)]
    pub data: serde_json::Value,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthInfo {
    pub ok: bool,
    pub pid: u32,
    pub rss_bytes: u64,
    pub rss_mb: f64,
    pub dist_dir: String,
    pub connected_clients: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CmdResultPayload {
    pub ok: bool,
    #[serde(default)]
    pub data: serde_json::Value,
    pub error: Option<String>,
}

#[derive(Debug)]
pub enum CmdDispatchError {
    NoClient,
    Timeout,
    SendFailed,
}

#[derive(Clone)]
struct WsClientEntry {
    id: u64,
    tx: mpsc::UnboundedSender<String>,
}

pub struct AppState {
    pub dist_dir: PathBuf,
    pub bundle: RwLock<CompiledBundle>,
    pub mocks: RwLock<MockConfig>,
    pub logs: Mutex<VecDeque<LogEntry>>,
    pub jsonl_log: Option<PathBuf>,
    jsonl_lock: Mutex<()>,
    pub snapshot: RwLock<Option<BrowserSnapshot>>,
    ws_clients: Mutex<Vec<WsClientEntry>>,
    pending_cmds: Mutex<HashMap<String, oneshot::Sender<CmdResultPayload>>>,
    next_client_id: AtomicU64,
    next_cmd_id: AtomicU64,
}

impl AppState {
    pub fn new(
        dist_dir: PathBuf,
        bundle: CompiledBundle,
        mocks: MockConfig,
        jsonl_log: Option<PathBuf>,
    ) -> Self {
        Self {
            dist_dir,
            bundle: RwLock::new(bundle),
            mocks: RwLock::new(mocks),
            logs: Mutex::new(VecDeque::with_capacity(MAX_LOG_ENTRIES)),
            jsonl_log,
            jsonl_lock: Mutex::new(()),
            snapshot: RwLock::new(None),
            ws_clients: Mutex::new(Vec::new()),
            pending_cmds: Mutex::new(HashMap::new()),
            next_client_id: AtomicU64::new(1),
            next_cmd_id: AtomicU64::new(1),
        }
    }

    pub fn from_options(opts: &ServeOptions) -> anyhow::Result<Arc<Self>> {
        let dist_dir = opts
            .dist_dir
            .canonicalize()
            .unwrap_or_else(|_| opts.dist_dir.clone());
        let bundle = compile_dist(&dist_dir)
            .with_context(|| format!("failed to compile dist at {}", dist_dir.display()))?;
        let mocks = match &opts.mock_file {
            Some(path) => load_mock_file(path)?,
            None => MockConfig::default(),
        };
        Ok(Arc::new(Self::new(
            dist_dir,
            bundle,
            mocks,
            opts.jsonl_log.clone(),
        )))
    }

    pub async fn register_client(&self) -> (u64, mpsc::UnboundedReceiver<String>) {
        let id = self.next_client_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut clients = self.ws_clients.lock().await;
        clients.push(WsClientEntry { id, tx });
        (id, rx)
    }

    pub async fn unregister_client(&self, id: u64) {
        let mut clients = self.ws_clients.lock().await;
        clients.retain(|c| c.id != id);
    }

    pub async fn connected_clients_count(&self) -> usize {
        self.ws_clients.lock().await.len()
    }

    pub async fn broadcast_json(&self, value: &serde_json::Value) {
        let Ok(text) = serde_json::to_string(value) else {
            return;
        };
        let mut clients = self.ws_clients.lock().await;
        clients.retain(|client| client.tx.send(text.clone()).is_ok());
    }

    pub async fn push_log(&self, entry: LogEntry) {
        {
            let mut logs = self.logs.lock().await;
            if logs.len() >= MAX_LOG_ENTRIES {
                logs.pop_front();
            }
            logs.push_back(entry.clone());
        }

        if let Some(path) = &self.jsonl_log {
            if let Ok(line) = serde_json::to_string(&entry) {
                let _guard = self.jsonl_lock.lock().await;
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                }
                if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(file, "{line}");
                }
            }
        }
    }

    pub async fn query_logs(&self, errors_only: bool, limit: usize) -> Vec<LogEntry> {
        let logs = self.logs.lock().await;
        let cap = limit.max(1);
        let mut filtered: Vec<LogEntry> = logs
            .iter()
            .filter(|entry| !errors_only || entry.level.eq_ignore_ascii_case("error"))
            .cloned()
            .collect();
        if filtered.len() > cap {
            filtered.drain(0..(filtered.len() - cap));
        }
        filtered
    }

    pub async fn resolve_command(&self, id: &str, payload: CmdResultPayload) {
        let sender = {
            let mut pending = self.pending_cmds.lock().await;
            pending.remove(id)
        };
        if let Some(tx) = sender {
            let _ = tx.send(payload);
        }
    }

    pub async fn send_command(
        &self,
        action: &str,
        payload: serde_json::Value,
        timeout_ms: u64,
    ) -> Result<CmdResultPayload, CmdDispatchError> {
        let cmd_id = format!("cmd_{}", self.next_cmd_id.fetch_add(1, Ordering::Relaxed));
        let msg_text = serde_json::json!({
            "type": "cmd",
            "id": cmd_id,
            "action": action,
            "payload": payload,
        })
        .to_string();

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending_cmds.lock().await;
            pending.insert(cmd_id.clone(), tx);
        }

        let sent = {
            let mut clients = self.ws_clients.lock().await;
            let mut dispatched = false;
            while let Some(last) = clients.last() {
                if last.tx.send(msg_text.clone()).is_ok() {
                    dispatched = true;
                    break;
                }
                clients.pop();
            }
            dispatched
        };

        if !sent {
            self.pending_cmds.lock().await.remove(&cmd_id);
            return Err(CmdDispatchError::NoClient);
        }

        match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
            Ok(Ok(res)) => Ok(res),
            Ok(Err(_)) => {
                self.pending_cmds.lock().await.remove(&cmd_id);
                Err(CmdDispatchError::SendFailed)
            }
            Err(_) => {
                self.pending_cmds.lock().await.remove(&cmd_id);
                Err(CmdDispatchError::Timeout)
            }
        }
    }

    pub async fn health_info(&self) -> HealthInfo {
        let pid = std::process::id();
        let connected_clients = self.connected_clients_count().await;
        let rss_bytes = tokio::task::spawn_blocking(move || measure_process_rss_bytes(pid))
            .await
            .unwrap_or(0);
        let rss_mb = ((rss_bytes as f64 / (1024.0 * 1024.0)) * 100.0).round() / 100.0;
        HealthInfo {
            ok: true,
            pid,
            rss_bytes,
            rss_mb,
            dist_dir: self.dist_dir.display().to_string(),
            connected_clients,
        }
    }
}

fn load_mock_file(path: &Path) -> anyhow::Result<MockConfig> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read mock file {}", path.display()))?;
    let cfg: MockConfig = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse mock file {}", path.display()))?;
    Ok(cfg)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn measure_process_rss_bytes(pid: u32) -> u64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
            if let Some(pages_str) = statm.split_whitespace().nth(1) {
                if let Ok(pages) = pages_str.parse::<u64>() {
                    return pages * 4096;
                }
            }
        }
    }

    let Ok(output) = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
    else {
        return 0;
    };
    if !output.status.success() {
        return 0;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let kb = text.trim().parse::<u64>().unwrap_or(0);
    kb * 1024
}
