use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use wx_lite::compiler::{check_dist, inspect_dist};
use wx_lite::server::{build_router, AppState, ServeOptions};

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn make_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn inspect_native_and_taro3_fixtures() {
    let native_dir = fixture_path("native-dist");
    let native_summary = inspect_dist(&native_dir).expect("inspect native-dist should succeed");
    assert_eq!(native_summary.entry_page_path, "pages/index/index");
    assert!(
        native_summary
            .pages
            .iter()
            .any(|p| p.route == "pages/index/index"),
        "native-dist should contain pages/index/index"
    );
    assert!(
        native_summary
            .pages
            .iter()
            .any(|p| p.route == "subpkg/pages/info/info"),
        "native-dist should discover subPackage page"
    );
    assert!(
        native_summary
            .components
            .contains_key("components/counter-card/counter-card"),
        "native-dist should discover custom component counter-card"
    );
    assert!(native_summary.subpackages.contains(&"subpkg".to_string()));
    assert!(native_summary.total_files > 0);
    assert!(native_summary.total_bytes > 0);

    let taro_dir = fixture_path("taro3-dist");
    let taro_summary = inspect_dist(&taro_dir).expect("inspect taro3-dist should succeed");
    assert_eq!(taro_summary.entry_page_path, "pages/index/index");
    assert!(taro_summary
        .pages
        .iter()
        .any(|p| p.route == "pages/index/index"));
    assert!(taro_summary
        .pages
        .iter()
        .any(|p| p.route == "pages/detail/index"));
    assert!(
        taro_summary.wxs_files.iter().any(|f| f == "utils.wxs"),
        "taro3-dist should list utils.wxs in wxs_files: {:?}",
        taro_summary.wxs_files
    );
    assert!(taro_summary.js_files.iter().any(|f| f == "runtime.js"));
    assert!(taro_summary.js_files.iter().any(|f| f == "taro.js"));
    assert!(taro_summary.js_files.iter().any(|f| f == "common.js"));
}

#[test]
fn check_valid_fixtures_and_invalid_temp_dist() {
    let native_report =
        check_dist(&fixture_path("native-dist")).expect("check native-dist should not error");
    assert!(
        native_report.ok,
        "native-dist check should be ok, diagnostics: {:?}",
        native_report.diagnostics
    );
    assert_eq!(native_report.error_count, 0);

    let taro_report =
        check_dist(&fixture_path("taro3-dist")).expect("check taro3-dist should not error");
    assert!(
        taro_report.ok,
        "taro3-dist check should be ok, diagnostics: {:?}",
        taro_report.diagnostics
    );
    assert_eq!(taro_report.error_count, 0);

    // Create a temp invalid dist containing both a broken WXML and a missing page.
    let invalid_dir = make_temp_dir("wx-lite-invalid-dist");
    std::fs::create_dir_all(invalid_dir.join("pages/broken")).unwrap();
    std::fs::write(
        invalid_dir.join("app.json"),
        r#"{
  "pages": [
    "pages/broken/index",
    "pages/missing/index"
  ]
}"#,
    )
    .unwrap();
    std::fs::write(invalid_dir.join("pages/broken/index.js"), "Page({});").unwrap();
    std::fs::write(
        invalid_dir.join("pages/broken/index.wxml"),
        "<view>\n  <text class=\"x\">unclosed\n</view>\n",
    )
    .unwrap();

    let report = check_dist(&invalid_dir).expect("check_dist should return report for invalid dist");
    let _ = std::fs::remove_dir_all(&invalid_dir);

    assert!(!report.ok, "invalid dist must yield ok == false");
    assert!(
        report.error_count >= 2,
        "expected errors for broken WXML and missing page, got: {:?}",
        report.diagnostics
    );

    let has_missing_page = report
        .diagnostics
        .iter()
        .any(|d| d.level == "error" && d.file.contains("pages/missing/index"));
    assert!(
        has_missing_page,
        "expected diagnostic for missing page, got: {:?}",
        report.diagnostics
    );

    let broken_wxml_diag = report
        .diagnostics
        .iter()
        .find(|d| d.level == "error" && d.file.contains("pages/broken/index.wxml"))
        .expect("expected diagnostic for broken WXML");
    assert!(
        broken_wxml_diag.line >= 1 && broken_wxml_diag.column >= 1,
        "expected 1-based line/column in diagnostic, got {:?}",
        broken_wxml_diag
    );
}

async fn spawn_test_server(dist_dir: PathBuf) -> (String, tokio::task::JoinHandle<()>) {
    let opts = ServeOptions {
        dist_dir,
        host: "127.0.0.1".to_string(),
        port: 0,
        open_browser: false,
        mock_file: None,
        jsonl_log: None,
    };
    let state: Arc<AppState> = AppState::from_options(&opts).expect("AppState::from_options");
    let router = build_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{}", addr), handle)
}

async fn spawn_mock_upstream() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf).await;
            let body = r#"{"upstream":"ok","count":42}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    (format!("http://{}", addr), handle)
}

#[tokio::test]
async fn http_router_endpoints_proxy_and_path_traversal() {
    let (base_url, server_handle) = spawn_test_server(fixture_path("taro3-dist")).await;
    let (upstream_url, upstream_handle) = spawn_mock_upstream().await;

    // 1. GET /
    let url = format!("{}/", base_url);
    let (status, html) = tokio::task::spawn_blocking(move || {
        let resp = ureq::get(&url).call().unwrap();
        let status = resp.status();
        let body = resp.into_string().unwrap();
        (status, body)
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    assert!(
        html.contains("wx-app-viewport"),
        "index HTML should contain simulator viewport"
    );

    // 2. GET /__wx_lite/bundle.json
    let url = format!("{}/__wx_lite/bundle.json", base_url);
    let bundle_json: serde_json::Value = tokio::task::spawn_blocking(move || {
        ureq::get(&url).call().unwrap().into_json().unwrap()
    })
    .await
    .unwrap();
    assert_eq!(bundle_json["project"]["entry_page_path"], "pages/index/index");
    assert!(bundle_json["templates"]["base.wxml"].is_object());
    assert!(bundle_json["templates"]["pages/index/index.wxml"].is_object());

    // 3. GET /__wx_lite/api/health
    let url = format!("{}/__wx_lite/api/health", base_url);
    let health_json: serde_json::Value = tokio::task::spawn_blocking(move || {
        ureq::get(&url).call().unwrap().into_json().unwrap()
    })
    .await
    .unwrap();
    assert_eq!(health_json["ok"], true);
    assert!(health_json["pid"].as_u64().unwrap_or(0) > 0);
    assert!(health_json["rss_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(health_json["rss_mb"].as_f64().unwrap_or(0.0) > 0.0);

    // 4. GET & POST /__wx_lite/api/mocks
    let url = format!("{}/__wx_lite/api/mocks", base_url);
    let initial_mocks: serde_json::Value = tokio::task::spawn_blocking({
        let url = url.clone();
        move || ureq::get(&url).call().unwrap().into_json().unwrap()
    })
    .await
    .unwrap();
    assert_eq!(initial_mocks["ok"], true);

    let mock_target = "https://mocked.local/v1/profile";
    let post_res: serde_json::Value = tokio::task::spawn_blocking({
        let url = url.clone();
        move || {
            ureq::post(&url)
                .send_json(json!({
                    "apis": { "login": { "code": "test_code_123" } },
                    "urls": { mock_target: { "user": "alice" } }
                }))
                .unwrap()
                .into_json()
                .unwrap()
        }
    })
    .await
    .unwrap();
    assert_eq!(post_res["ok"], true);
    assert_eq!(post_res["apis"]["login"]["code"], "test_code_123");
    assert_eq!(post_res["urls"][mock_target]["user"], "alice");

    let after_mocks: serde_json::Value = tokio::task::spawn_blocking(move || {
        ureq::get(&url).call().unwrap().into_json().unwrap()
    })
    .await
    .unwrap();
    assert_eq!(after_mocks["apis"]["login"]["code"], "test_code_123");

    // 5a. POST /__wx_lite/proxy against real local mock HTTP listener
    let proxy_url = format!("{}/__wx_lite/proxy", base_url);
    let upstream_target = format!("{}/api/items", upstream_url);
    let live_proxy: serde_json::Value = tokio::task::spawn_blocking({
        let proxy_url = proxy_url.clone();
        move || {
            ureq::post(&proxy_url)
                .send_json(json!({
                    "url": upstream_target,
                    "method": "GET"
                }))
                .unwrap()
                .into_json()
                .unwrap()
        }
    })
    .await
    .unwrap();
    assert_eq!(live_proxy["status"], 200);
    assert_eq!(live_proxy["mocked"], false);
    assert_eq!(live_proxy["data"]["upstream"], "ok");
    assert_eq!(live_proxy["data"]["count"], 42);

    // 5b. POST /__wx_lite/proxy matching configured URL mock
    let mocked_proxy: serde_json::Value = tokio::task::spawn_blocking(move || {
        ureq::post(&proxy_url)
            .send_json(json!({
                "url": mock_target,
                "method": "GET"
            }))
            .unwrap()
            .into_json()
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(mocked_proxy["status"], 200);
    assert_eq!(mocked_proxy["mocked"], true);
    assert_eq!(mocked_proxy["data"]["user"], "alice");

    // 6. Path traversal rejection on /__wx_lite/file/.. and /__wx_lite/file/../../Cargo.toml
    // Send raw HTTP over TcpStream so client URL normalization never strips `..` segments.
    let host_port = base_url.trim_start_matches("http://").to_string();
    for raw_target in [
        "/__wx_lite/file/..",
        "/__wx_lite/file/../../Cargo.toml",
        "/__wx_lite/file/pages/../../../Cargo.toml",
    ] {
        let addr = host_port.clone();
        let target = raw_target.to_string();
        let status_line = tokio::task::spawn_blocking(move || {
            let mut stream = TcpStream::connect(&addr).unwrap();
            let req = format!(
                "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                target, addr
            );
            stream.write_all(req.as_bytes()).unwrap();
            let mut resp = String::new();
            stream.read_to_string(&mut resp).unwrap();
            resp.lines().next().unwrap_or("").to_string()
        })
        .await
        .unwrap();
        assert!(
            status_line.contains("403") || status_line.contains("400"),
            "path traversal '{}' should be rejected with 403/400, got: {}",
            raw_target,
            status_line
        );
    }

    upstream_handle.abort();
    server_handle.abort();
}
