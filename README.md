# wx-lite

Ultra-lightweight (`<30MB` RSS server target), AI-friendly WeChat MiniProgram `dist` preview & debug Rust CLI.  
超轻量（服务端常驻内存目标 `<30MB`）、AI 友好的微信小程序 `dist` 产物本地预览与调试 Rust CLI。

## Architecture / 核心架构

- **Single Rust Binary (`wx-lite`)**: Uses `axum` + `tokio` + `notify` + `ureq` with embedded vanilla HTML/CSS/JS simulator assets. No Electron, no Chromium bundle, no Node.js runtime required on the server side.
- **Native-Speed Dist Compiler**: Parses `app.json`, `usingComponents`, WXML, WXSS (`rpx` -> `calc(var(--wx-rpx, 0.5px) * N)`), WXS, and subpackages in Rust, compiling WXML into compact JSON IR (`CompiledBundle`).
- **Your Browser as Runtime**: Open `http://127.0.0.1:9100` in Chrome/Edge/Safari (or headless Chrome for CI/AI). Each compiled CommonJS module is wrapped with `//# sourceURL=wx://<path>` so Chrome DevTools **Sources** displays readable `wx://pages/...` files with source breakpoints.
- **Bidirectional WebSocket Bridge**: Hot-reloads dist changes (`notify` watcher) and exposes HTTP control endpoints (`/__wx_lite/api/*`) for AI coding agents (`--json` CLI).

## Quickstart / 快速上手

### 1. Build / 安装构建

```bash
cargo build --release
# Binary at ./target/release/wx-lite
```

### 2. Inspect & Validate Dist / 检查与校验产物

```bash
# Inspect project structure (pages, components, subpackages, tabBar, files)
wx-lite inspect ./dist --json

# Static check (missing pages, broken WXML/WXSS, invalid <import>/<include>/<wxs>)
wx-lite check ./dist --json
```

### 3. Preview & Debug / 启动本地预览

```bash
wx-lite serve ./dist --host 127.0.0.1 --port 9100 --open
```

Optional flags:
- `--mock ./mocks.json`: Preload `wx` API & HTTP URL mocks.
- `--jsonl-log ./wx-lite.jsonl`: Stream structured console/network/error events to JSONL.

### 4. AI-Friendly `--json` Remote Control / AI 远程控制工作流

While `wx-lite serve` is running and a browser tab is connected:

```bash
# Check server RSS, connected clients, current route & data snapshot
wx-lite state --port 9100 --json

# Inspect rendered DOM tree
wx-lite dom --port 9100 --json
wx-lite dom --selector "#main" --port 9100 --json

# Trigger UI interaction or page data update
wx-lite tap "#inc-btn" --port 9100 --json
wx-lite set-data '{"count": 42}' --port 9100 --json
wx-lite navigate "/pages/detail/index?id=88" --method navigateTo --port 9100 --json

# Hot-update wx API or HTTP URL mocks
wx-lite mock set login '{"code":"ai_mock_code_999"}' --port 9100 --json
wx-lite mock set https://api.example.com/profile '{"user":"demo"}' --port 9100 --json
wx-lite mock get --port 9100 --json

# Query captured logs / errors
wx-lite logs --errors-only --limit 50 --port 9100 --json
```

### 5. Chrome DevTools (`wx://`) Debugging / 断点调试

1. Start `wx-lite serve ./dist` and open `http://127.0.0.1:9100` in Chrome.
2. Open Chrome DevTools (`Cmd+Option+I` / `F12`) -> **Sources**.
3. Expand the `wx://` tree (e.g. `wx://pages/index/index.js`, `wx://app.js`) to set breakpoints and inspect `Page` / `Component` closures directly.

## Legal Notice / 合规说明

`wx-lite` is an independent clean-room preview & debugging tool licensed under the [MIT License](LICENSE). It parses MiniProgram templates and stylesheets using the open-source MIT-licensed [`glass-easel-template-compiler`](https://crates.io/crates/glass-easel-template-compiler) and [`glass-easel-stylesheet-compiler`](https://crates.io/crates/glass-easel-stylesheet-compiler) crates and executes compiled output in a standard web browser. It does **not** include, redistribute, wrap, or call any proprietary Tencent WeChat DevTools binaries, encrypted runtime blobs, or private Tencent APIs.
