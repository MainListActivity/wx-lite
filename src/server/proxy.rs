use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::server::state::{AppState, LogEntry};

#[derive(Debug, Deserialize)]
pub struct ProxyRequest {
    pub url: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

fn default_method() -> String {
    "GET".to_string()
}

#[derive(Debug, Serialize)]
pub struct ProxyResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub data: Option<serde_json::Value>,
    pub raw_text: String,
    pub mocked: bool,
    pub duration_ms: u128,
}

fn find_mock_url<'a>(
    urls: &'a BTreeMap<String, serde_json::Value>,
    target: &str,
) -> Option<&'a serde_json::Value> {
    if let Some(exact) = urls.get(target) {
        return Some(exact);
    }

    // Prefer longest prefix match before substring match.
    let mut best_prefix: Option<(usize, &serde_json::Value)> = None;
    for (pattern, val) in urls {
        if pattern.is_empty() {
            continue;
        }
        if target.starts_with(pattern.as_str())
            && best_prefix
                .as_ref()
                .map_or(true, |(len, _)| pattern.len() > *len)
        {
            best_prefix = Some((pattern.len(), val));
        }
    }
    if let Some((_, val)) = best_prefix {
        return Some(val);
    }

    let mut best_contains: Option<(usize, &serde_json::Value)> = None;
    for (pattern, val) in urls {
        if pattern.is_empty() {
            continue;
        }
        if target.contains(pattern.as_str())
            && best_contains
                .as_ref()
                .map_or(true, |(len, _)| pattern.len() > *len)
        {
            best_contains = Some((pattern.len(), val));
        }
    }
    best_contains.map(|(_, val)| val)
}

pub async fn handle_proxy(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ProxyRequest>,
) -> impl IntoResponse {
    let method = if req.method.trim().is_empty() {
        "GET".to_string()
    } else {
        req.method.trim().to_ascii_uppercase()
    };

    let matched_mock = {
        let mocks = state.mocks.read().await;
        find_mock_url(&mocks.urls, &req.url).cloned()
    };

    if let Some(mock_val) = matched_mock {
        let raw_text = match &mock_val {
            serde_json::Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        state
            .push_log(LogEntry::info(
                format!("[proxy:mock] {method} {} -> 200", req.url),
                "",
                Some("proxy"),
            ))
            .await;
        return (
            StatusCode::OK,
            Json(serde_json::json!(ProxyResponse {
                status: 200,
                headers: BTreeMap::new(),
                data: Some(mock_val),
                raw_text,
                mocked: true,
                duration_ms: 0,
            })),
        );
    }

    let url = req.url.clone();
    let req_method = method.clone();
    let headers = req.headers;
    let body_data = req.data;
    let timeout_ms = req.timeout_ms.unwrap_or(15_000).clamp(100, 120_000);

    let start = Instant::now();
    let join_res = tokio::task::spawn_blocking(move || {
        execute_ureq(&url, &req_method, &headers, body_data.as_ref(), timeout_ms)
    })
    .await;
    let duration_ms = start.elapsed().as_millis();

    match join_res {
        Ok(Ok((status, resp_headers, raw_text))) => {
            let parsed_data = serde_json::from_str::<serde_json::Value>(&raw_text).ok();
            state
                .push_log(LogEntry::info(
                    format!("[proxy] {method} {} -> {status} ({duration_ms}ms)", req.url),
                    "",
                    Some("proxy"),
                ))
                .await;
            (
                StatusCode::OK,
                Json(serde_json::json!(ProxyResponse {
                    status,
                    headers: resp_headers,
                    data: parsed_data,
                    raw_text,
                    mocked: false,
                    duration_ms,
                })),
            )
        }
        Ok(Err(err_msg)) => {
            state
                .push_log(LogEntry::error(
                    format!("[proxy] {method} {} failed: {err_msg}", req.url),
                    "",
                    Some("proxy"),
                ))
                .await;
            (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({
                    "ok": false,
                    "status": 0,
                    "headers": {},
                    "data": null,
                    "raw_text": "",
                    "mocked": false,
                    "duration_ms": duration_ms,
                    "error": err_msg,
                })),
            )
        }
        Err(join_err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "ok": false,
                "status": 0,
                "error": format!("proxy worker failed: {join_err}"),
            })),
        ),
    }
}

fn execute_ureq(
    url: &str,
    method: &str,
    headers: &BTreeMap<String, String>,
    data: Option<&serde_json::Value>,
    timeout_ms: u64,
) -> Result<(u16, BTreeMap<String, String>, String), String> {
    let timeout = Duration::from_millis(timeout_ms);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout(timeout)
        .build();

    let mut request = agent.request(method, url);
    let mut has_content_type = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("host")
            || k.eq_ignore_ascii_case("content-length")
            || k.eq_ignore_ascii_case("transfer-encoding")
            || k.eq_ignore_ascii_case("connection")
        {
            continue;
        }
        if k.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        request = request.set(k, v);
    }

    let send_body = !matches!(method, "GET" | "HEAD");
    let call_res = if send_body {
        match data {
            Some(serde_json::Value::Null) | None => request.call(),
            Some(serde_json::Value::String(s)) => request.send_string(s),
            Some(other) => {
                if !has_content_type {
                    request = request.set("Content-Type", "application/json");
                }
                let encoded =
                    serde_json::to_string(other).map_err(|e| format!("serialize body: {e}"))?;
                request.send_string(&encoded)
            }
        }
    } else {
        request.call()
    };

    let resp = match call_res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => return Err(t.to_string()),
    };

    let status = resp.status();
    let mut resp_headers = BTreeMap::new();
    for name in resp.headers_names() {
        if let Some(val) = resp.header(&name) {
            resp_headers.insert(name, val.to_string());
        }
    }
    let raw_text = resp.into_string().unwrap_or_default();
    Ok((status, resp_headers, raw_text))
}
