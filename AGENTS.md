# AGENTS.md — AI Agent Guide for `wx-lite`

`wx-lite` is designed to be operated directly by AI coding agents via structured `--json` stdout output and deterministic exit codes.

## Exit Codes

- `0`: Command succeeded (and for `check`, `report.ok == true`).
- `1`: Command failed (missing files, invalid JSON input, `check` found error diagnostics, server unreachable, no browser client connected, or remote command returned `ok: false`).

When `--json` is supplied, stdout contains a single valid JSON document on both success and failure (`{"ok": false, "error": "..."}` on fatal errors).

## Recommended AI Agent Loop

1. **Validate static dist before launching a browser**:
   ```bash
   wx-lite inspect <dist_dir> --json
   wx-lite check <dist_dir> --json
   ```
   Fix any diagnostics reported in `check` (`level: "error"`, with `file`, `line`, `column`, `message`) before proceeding.

2. **Start preview server in background**:
   ```bash
   wx-lite serve <dist_dir> --host 127.0.0.1 --port 9100 --jsonl-log /tmp/wx-lite.jsonl
   ```
   Open `http://127.0.0.1:9100` in a real or headless browser so the WebSocket runtime bridge connects.

3. **Verify connection and server memory**:
   ```bash
   wx-lite state --host 127.0.0.1 --port 9100 --json
   ```
   Check `connected_clients >= 1`, `health.rss_mb`, `snapshot.route`, `snapshot.page_stack`, and `recent_errors`.

4. **Drive UI, inspect DOM, and verify behavior**:
   - Query DOM tree:
     `wx-lite dom [--selector <css_selector>] --port 9100 --json`
   - Tap interactive elements:
     `wx-lite tap '<css_selector>' --port 9100 --json`
   - Patch active page data directly:
     `wx-lite set-data '{"key":"value"}' --port 9100 --json`
   - Navigate between pages (`navigateTo`, `redirectTo`, `reLaunch`, `switchTab`, `navigateBack`):
     `wx-lite navigate '/pages/detail/index?id=88' --method navigateTo --port 9100 --json`
     `wx-lite navigate --method navigateBack --port 9100 --json`

5. **Inject mocks & inspect logs**:
   - Mock a `wx.*` API (name does not start with `http://`, `https://`, or `/`):
     `wx-lite mock set login '{"code":"test_code"}' --port 9100 --json`
   - Mock an HTTP URL or path prefix (starts with `http://`, `https://`, or `/`):
     `wx-lite mock set https://api.example.com/user '{"id":1}' --port 9100 --json`
   - Read current mock table:
     `wx-lite mock get --port 9100 --json`
   - Read runtime logs / errors:
     `wx-lite logs --errors-only --limit 100 --port 9100 --json`

## Command Reference (`--json`)

| Command | HTTP / Local Action | Notes |
| --- | --- | --- |
| `wx-lite inspect <dist_dir> --json` | `compiler::inspect_dist` | Returns `ProjectSummary` |
| `wx-lite check <dist_dir> --json` | `compiler::check_dist` | Returns `CheckReport`; exits `1` if `!ok` |
| `wx-lite serve <dist_dir> [--host H] [--port P] [--open] [--mock F] [--jsonl-log L]` | `server::run_server` | Long-running HTTP + WS server |
| `wx-lite state [--host H] [--port P] --json` | `GET /__wx_lite/api/state` | Returns `{ health, connected_clients, snapshot, recent_errors }` |
| `wx-lite navigate [<url>] [--method M] [--host H] [--port P] --json` | `POST /__wx_lite/api/command` | `action: "navigate"` |
| `wx-lite set-data '<json_obj>' [--host H] [--port P] --json` | `POST /__wx_lite/api/command` | `action: "set_data"` |
| `wx-lite tap '<selector>' [--host H] [--port P] --json` | `POST /__wx_lite/api/command` | `action: "tap"` |
| `wx-lite dom [--selector '<sel>'] [--host H] [--port P] --json` | `POST /__wx_lite/api/command` | `action: "get_dom"` |
| `wx-lite logs [--errors-only] [--limit N] [--host H] [--port P] --json` | `GET /__wx_lite/api/logs` | Returns `{ ok, logs }` |
| `wx-lite mock get [--host H] [--port P] --json` | `GET /__wx_lite/api/mocks` | Returns `{ apis, urls }` |
| `wx-lite mock set <target> '<json>' [--host H] [--port P] --json` | `POST /__wx_lite/api/mocks` | Routes URLs (`http://`, `https://`, `/`) to `urls`, others to `apis` |
