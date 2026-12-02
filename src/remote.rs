use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct RemoteClient {
    base_url: String,
}

#[derive(Debug, Clone)]
pub struct RemoteResponse {
    pub ok: bool,
    pub status: u16,
    pub body: Value,
}

impl RemoteClient {
    pub fn new(host: &str, port: u16) -> Self {
        Self {
            base_url: format!("http://{host}:{port}"),
        }
    }

    pub async fn get_state(&self) -> Result<RemoteResponse> {
        let url = format!("{}/__wx_lite/api/state", self.base_url);
        let base_url = self.base_url.clone();
        tokio::task::spawn_blocking(move || execute_get(&url, &base_url)).await?
    }

    pub async fn send_command(&self, action: &str, payload: Value) -> Result<RemoteResponse> {
        let url = format!("{}/__wx_lite/api/command", self.base_url);
        let base_url = self.base_url.clone();
        let body = json!({
            "action": action,
            "payload": payload,
        });
        tokio::task::spawn_blocking(move || execute_post(&url, &base_url, body)).await?
    }

    pub async fn get_logs(&self, errors_only: bool, limit: usize) -> Result<RemoteResponse> {
        let url = format!(
            "{}/__wx_lite/api/logs?errors_only={errors_only}&limit={limit}",
            self.base_url
        );
        let base_url = self.base_url.clone();
        tokio::task::spawn_blocking(move || execute_get(&url, &base_url)).await?
    }

    pub async fn get_mocks(&self) -> Result<RemoteResponse> {
        let url = format!("{}/__wx_lite/api/mocks", self.base_url);
        let base_url = self.base_url.clone();
        tokio::task::spawn_blocking(move || execute_get(&url, &base_url)).await?
    }

    pub async fn set_mock(&self, target: &str, value: Value) -> Result<RemoteResponse> {
        let url = format!("{}/__wx_lite/api/mocks", self.base_url);
        let base_url = self.base_url.clone();

        let mut apis = BTreeMap::new();
        let mut urls = BTreeMap::new();
        if target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with('/')
        {
            urls.insert(target.to_string(), value);
        } else {
            apis.insert(target.to_string(), value);
        }

        let body = json!({
            "apis": apis,
            "urls": urls,
        });
        tokio::task::spawn_blocking(move || execute_post(&url, &base_url, body)).await?
    }
}

fn build_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout(Duration::from_secs(10))
        .build()
}

fn execute_get(url: &str, base_url: &str) -> Result<RemoteResponse> {
    let agent = build_agent();
    parse_ureq_result(agent.get(url).call(), base_url)
}

fn execute_post(url: &str, base_url: &str, body: Value) -> Result<RemoteResponse> {
    let agent = build_agent();
    parse_ureq_result(agent.post(url).send_json(body), base_url)
}

fn parse_ureq_result(
    result: std::result::Result<ureq::Response, ureq::Error>,
    base_url: &str,
) -> Result<RemoteResponse> {
    match result {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.into_string().unwrap_or_default();
            let body = parse_json_or_wrap(&text, status, true);
            let ok = (200..300).contains(&status)
                && body.get("ok").and_then(Value::as_bool) != Some(false);
            Ok(RemoteResponse { ok, status, body })
        }
        Err(ureq::Error::Status(status, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            let body = parse_json_or_wrap(&text, status, false);
            Ok(RemoteResponse {
                ok: false,
                status,
                body,
            })
        }
        Err(ureq::Error::Transport(err)) => Err(anyhow!(
            "failed to connect to wx-lite server at {base_url}: {err}"
        )),
    }
}

fn parse_json_or_wrap(text: &str, status: u16, default_ok: bool) -> Value {
    if text.trim().is_empty() {
        return json!({
            "ok": default_ok,
            "status": status,
        });
    }
    match serde_json::from_str::<Value>(text) {
        Ok(val) => val,
        Err(_) => json!({
            "ok": default_ok,
            "status": status,
            "error": text,
        }),
    }
}
