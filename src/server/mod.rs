pub mod proxy;
pub mod state;
pub mod watcher;

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use tokio::sync::oneshot;

pub use state::{AppState, BrowserSnapshot, CmdResultPayload, HealthInfo, LogEntry, MockConfig};
use state::{now_ms, CmdDispatchError};

#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub dist_dir: PathBuf,
    pub host: String,
    pub port: u16,
    pub open_browser: bool,
    pub mock_file: Option<PathBuf>,
    pub jsonl_log: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Default)]
pub struct LogsQuery {
    #[serde(default)]
    pub errors_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct CommandRequest {
    pub action: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

#[derive(Debug, Deserialize, Default)]
pub struct MockPatch {
    #[serde(default)]
    pub apis: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub urls: BTreeMap<String, serde_json::Value>,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/__wx_lite/shell.css", get(serve_shell_css))
        .route("/__wx_lite/runtime.js", get(serve_runtime_js))
        .route("/__wx_lite/bundle.json", get(serve_bundle))
        .route("/__wx_lite/file/*path", get(serve_dist_file))
        .route("/__wx_lite/proxy", post(proxy::handle_proxy))
        .route("/__wx_lite/ws", get(ws_upgrade))
        .route("/__wx_lite/api/health", get(api_health))
        .route("/__wx_lite/api/state", get(api_state))
        .route("/__wx_lite/api/command", post(api_command))
        .route("/__wx_lite/api/logs", get(api_logs))
        .route("/__wx_lite/api/mocks", get(api_get_mocks).post(api_post_mocks))
        .with_state(state)
}

pub async fn run_server(opts: ServeOptions) -> anyhow::Result<()> {
    let state = AppState::from_options(&opts)?;
    let bind_addr = format!("{}:{}", opts.host, opts.port);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    let local_addr = listener.local_addr()?;
    let url = format!("http://{}:{}", opts.host, local_addr.port());
    eprintln!(
        "wx-lite serving {} at {}",
        state.dist_dir.display(),
        url
    );

    if opts.open_browser {
        open_in_browser(&url);
    }

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    if let Err(err) = watcher::spawn_watcher(state.clone(), shutdown_rx) {
        eprintln!("wx-lite warning: failed to start file watcher: {err}");
    }

    let app = build_router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            let _ = shutdown_tx.send(());
        })
        .await?;

    Ok(())
}

fn open_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", url])
            .spawn();
    }
}

async fn serve_index() -> Html<&'static str> {
    Html(crate::assets::INDEX_HTML)
}

async fn serve_shell_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        crate::assets::SHELL_CSS,
    )
}

async fn serve_runtime_js() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        crate::assets::RUNTIME_JS,
    )
}

async fn serve_bundle(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let bundle = state.bundle.read().await.clone();
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(bundle),
    )
}

async fn serve_dist_file(
    State(state): State<Arc<AppState>>,
    AxumPath(rel_path): AxumPath<String>,
) -> Response {
    if rel_path.is_empty()
        || rel_path.contains('\0')
        || rel_path.contains('\\')
        || rel_path.starts_with('/')
    {
        return (StatusCode::FORBIDDEN, "forbidden path").into_response();
    }

    let mut clean_rel = PathBuf::new();
    for comp in Path::new(&rel_path).components() {
        match comp {
            Component::Normal(seg) => {
                if seg == ".." {
                    return (StatusCode::FORBIDDEN, "path traversal rejected").into_response();
                }
                clean_rel.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return (StatusCode::FORBIDDEN, "path traversal rejected").into_response();
            }
        }
    }

    if clean_rel.as_os_str().is_empty() {
        return (StatusCode::FORBIDDEN, "forbidden path").into_response();
    }

    let candidate = state.dist_dir.join(&clean_rel);
    let canon_root = match state.dist_dir.canonicalize() {
        Ok(p) => p,
        Err(_) => return (StatusCode::NOT_FOUND, "dist root missing").into_response(),
    };
    let canon_target = match candidate.canonicalize() {
        Ok(p) => p,
        Err(_) => return (StatusCode::NOT_FOUND, "file not found").into_response(),
    };
    if !canon_target.starts_with(&canon_root) {
        return (StatusCode::FORBIDDEN, "path traversal rejected").into_response();
    }

    let bytes = match tokio::fs::read(&canon_target).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::NOT_FOUND, "file not found").into_response(),
    };

    let content_type = content_type_for_path(&canon_target);
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    (StatusCode::OK, headers, bytes).into_response()
}

fn content_type_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("js") | Some("wxs") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("wxml") => "text/plain; charset=utf-8",
        Some("wxss") | Some("css") => "text/css; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: Arc<AppState>) {
    let (client_id, mut rx) = state.register_client().await;

    // Push current mocks so newly connected browser starts in sync.
    {
        let mocks = state.mocks.read().await.clone();
        if let Ok(msg) = serde_json::to_string(&serde_json::json!({
            "type": "mock_updated",
            "mocks": mocks,
        })) {
            let _ = socket.send(Message::Text(msg)).await;
        }
    }

    loop {
        tokio::select! {
            outgoing = rx.recv() => {
                match outgoing {
                    Some(text) => {
                        if socket.send(Message::Text(text)).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        handle_ws_text(&state, &text).await;
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }

    state.unregister_client(client_id).await;
}

async fn handle_ws_text(state: &Arc<AppState>, text: &str) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    let Some(msg_type) = val.get("type").and_then(|v| v.as_str()) else {
        return;
    };

    match msg_type {
        "hello" => {
            let route = val
                .get("route")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut snap = state.snapshot.write().await;
            if snap.is_none() && !route.is_empty() {
                *snap = Some(BrowserSnapshot {
                    route,
                    page_stack: Vec::new(),
                    data: serde_json::json!({}),
                    updated_at_ms: now_ms(),
                });
            }
        }
        "state_sync" => {
            let route = val
                .get("route")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let page_stack = val
                .get("page_stack")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let data = val.get("data").cloned().unwrap_or(serde_json::Value::Null);
            *state.snapshot.write().await = Some(BrowserSnapshot {
                route,
                page_stack,
                data,
                updated_at_ms: now_ms(),
            });
        }
        "log" => {
            let level = val
                .get("level")
                .and_then(|v| v.as_str())
                .unwrap_or("info")
                .to_string();
            let message = match val.get("message") {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            let route = val
                .get("route")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let timestamp = val
                .get("timestamp")
                .and_then(|v| v.as_u64())
                .unwrap_or_else(now_ms);
            state
                .push_log(LogEntry {
                    level,
                    message,
                    route,
                    timestamp,
                    source: Some("browser".to_string()),
                })
                .await;
        }
        "cmd_result" => {
            let Some(id) = val.get("id").and_then(|v| v.as_str()) else {
                return;
            };
            let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let data = val.get("data").cloned().unwrap_or(serde_json::Value::Null);
            let error = val
                .get("error")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            state
                .resolve_command(id, CmdResultPayload { ok, data, error })
                .await;
        }
        _ => {}
    }
}

async fn api_health(State(state): State<Arc<AppState>>) -> Json<HealthInfo> {
    Json(state.health_info().await)
}

async fn api_state(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let health = state.health_info().await;
    let connected_clients = health.connected_clients;

    let snapshot = if connected_clients > 0 {
        match state
            .send_command("get_state", serde_json::json!({}), 1500)
            .await
        {
            Ok(res) if res.ok => {
                let fresh = BrowserSnapshot {
                    route: res
                        .data
                        .get("route")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    page_stack: res
                        .data
                        .get("page_stack")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default(),
                    data: res
                        .data
                        .get("data")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null),
                    updated_at_ms: now_ms(),
                };
                *state.snapshot.write().await = Some(fresh.clone());
                Some(fresh)
            }
            _ => state.snapshot.read().await.clone(),
        }
    } else {
        state.snapshot.read().await.clone()
    };

    let recent_errors = state.query_logs(true, 20).await;
    Json(serde_json::json!({
        "ok": true,
        "health": health,
        "connected_clients": connected_clients,
        "snapshot": snapshot,
        "recent_errors": recent_errors,
    }))
}

async fn api_command(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CommandRequest>,
) -> impl IntoResponse {
    if state.connected_clients_count().await == 0 {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "ok": false,
                "error": "no browser client connected",
            })),
        );
    }

    match state.send_command(&req.action, req.payload, 5000).await {
        Ok(res) => {
            if res.ok {
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "ok": true,
                        "action": req.action,
                        "data": res.data,
                    })),
                )
            } else {
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "ok": false,
                        "action": req.action,
                        "data": res.data,
                        "error": res.error.unwrap_or_else(|| "command failed".to_string()),
                    })),
                )
            }
        }
        Err(CmdDispatchError::NoClient) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "ok": false,
                "error": "no browser client connected",
            })),
        ),
        Err(CmdDispatchError::Timeout) => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(serde_json::json!({
                "ok": false,
                "error": "command timed out after 5000ms",
            })),
        ),
        Err(CmdDispatchError::SendFailed) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "ok": false,
                "error": "browser client disconnected",
            })),
        ),
    }
}

async fn api_logs(
    State(state): State<Arc<AppState>>,
    Query(query): Query<LogsQuery>,
) -> impl IntoResponse {
    let errors_only = query.errors_only.unwrap_or(false);
    let limit = query.limit.unwrap_or(100);
    let logs = state.query_logs(errors_only, limit).await;
    Json(serde_json::json!({
        "ok": true,
        "logs": logs,
    }))
}

async fn api_get_mocks(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mocks = state.mocks.read().await.clone();
    Json(serde_json::json!({
        "ok": true,
        "apis": mocks.apis,
        "urls": mocks.urls,
    }))
}

async fn api_post_mocks(
    State(state): State<Arc<AppState>>,
    Json(patch): Json<MockPatch>,
) -> impl IntoResponse {
    let updated = {
        let mut mocks = state.mocks.write().await;
        for (k, v) in patch.apis {
            mocks.apis.insert(k, v);
        }
        for (k, v) in patch.urls {
            mocks.urls.insert(k, v);
        }
        mocks.clone()
    };

    state
        .broadcast_json(&serde_json::json!({
            "type": "mock_updated",
            "mocks": updated,
        }))
        .await;

    Json(serde_json::json!({
        "ok": true,
        "apis": updated.apis,
        "urls": updated.urls,
    }))
}
