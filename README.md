# wx-lite

> **超轻量（服务端常驻内存约 ~10MB RSS）、零专有依赖、AI 友好的微信小程序 `dist` 产物本地预览与调试工具（Rust CLI）**  
> *Ultra-lightweight (~10MB server RSS), clean-room, AI-friendly WeChat MiniProgram `dist` preview & debugging Rust CLI.*

<p align="center">
  <a href="https://github.com/MainListActivity/wx-lite/releases/download/v0.1.0/wx-lite-promo.mp4">
    <img src="./assets/promo.svg" width="100%" alt="wx-lite 宣传演示动画" />
  </a>
</p>

<p align="center">
  <a href="https://github.com/MainListActivity/wx-lite/releases/download/v0.1.0/wx-lite-promo.mp4">🎬 点击观看 / 下载 1080p 有声宣传视频 (MP4)</a>
</p>

---

## 1. 项目简介与核心优势 / Overview & Key Advantages

`wx-lite` 面向微信小程序（原生、Taro 1/2/3、uni-app 等编译输出的 `dist` 目录）提供本地编译校验、浏览器实时预览、Chrome DevTools 源码断点调试与 AI Agent 命令行远程控制能力。

### 与官方微信开发者工具对比 / Comparison vs. Official WeChat DevTools

| 维度 / Dimension | `wx-lite` | 官方微信开发者工具 / Official DevTools |
| --- | --- | --- |
| **内存占用 / Memory** | **~10MB RSS**（服务端目标 `<30MB`），基于 Rust (`axum` + `tokio`) | 常驻数 GB（Electron + 多进程 Chromium） |
| **分发体积与依赖 / Binary & Deps** | **单一零依赖二进制文件**，无需 Node.js / Electron / 内置浏览器 | 庞大的桌面客户端安装包，依赖专用运行时 |
| **账号与登录 / Login & AppID** | **免扫码登录**，无需绑定真实 AppID 即可本地调试 | 需微信扫码登录并受 AppID / 权限校验约束 |
| **实现合规性 / Clean-Room** | **零腾讯专有二进制或私有 API**，模板与样式解析完全基于 MIT 开源的 `glass-easel-template-compiler` 与 `glass-easel-stylesheet-compiler` | 包含闭源专有组件与私有通信协议 |
| **框架兼容 / Frameworks** | 直接加载 **Taro 1/2/3**、**uni-app** 与**原生小程序**构建后的 `dist` 目录 | 支持，但强耦合IDE项目配置 |
| **断点调试 / Debugging** | 直接使用本机 Chrome DevTools **Sources -> `wx://`** 源码树设置断点 | 内置调试器（与外部 Chrome/Agent 集成较重） |
| **网络请求 / Networking** | 内置 Rust **`wx.request` 无 CORS 代理**，自动绕过浏览器跨域限制 | 需配置域名白名单或勾选“不校验合法域名” |
| **AI 自动化 / AI Agent Ready** | 原生提供 `--json` 结构化控制 CLI（`state` / `dom` / `tap` / `set-data` / `navigate` / `mock` / `logs`） | 缺少轻量原生 CLI 控制面 |

---

## 2. 安装指南 / Installation

### 方式 1：从 GitHub Releases 下载预编译二进制（推荐，无需 Rust 环境）

前往 [GitHub Releases](https://github.com/MainListActivity/wx-lite/releases) 下载对应平台的最新构建包。

#### macOS Apple Silicon (`aarch64-apple-darwin`) 一键安装示例

```bash
curl -fsSL https://github.com/MainListActivity/wx-lite/releases/download/v0.1.0/wx-lite-v0.1.0-aarch64-apple-darwin.tar.gz | tar -xz
chmod +x wx-lite
sudo mv wx-lite /usr/local/bin/wx-lite
```

如遇 macOS Gatekeeper 安全提示（“无法验证开发者”），移除隔离属性后重试：

```bash
xattr -d com.apple.quarantine $(which wx-lite)
```

验证安装：

```bash
wx-lite --version
```

#### 各平台发布包列表 / Release Artifacts (`v0.1.0`)

| 平台 / Platform | 架构 / Target | 压缩包文件名 / Archive Name |
| --- | --- | --- |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `wx-lite-v0.1.0-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `x86_64-apple-darwin` | `wx-lite-v0.1.0-x86_64-apple-darwin.tar.gz` |
| Linux (x86_64) | `x86_64-unknown-linux-gnu` | `wx-lite-v0.1.0-x86_64-unknown-linux-gnu.tar.gz` |
| Windows (x86_64) | `x86_64-pc-windows-msvc` | `wx-lite-v0.1.0-x86_64-pc-windows-msvc.zip` |

> 每个发布包均附带对应的 `.sha256` 校验文件，可用于完整性验证。

---

### 方式 2：通过 Cargo 一键安装 / Install via Cargo

如果你已安装 Rust 工具链（`cargo`）：

```bash
cargo install --git https://github.com/MainListActivity/wx-lite --tag v0.1.0
```

---

### 方式 3：源码本地编译 / Build from Source

```bash
git clone https://github.com/MainListActivity/wx-lite.git
cd wx-lite
cargo build --release
cp target/release/wx-lite /usr/local/bin/
rm -rf target # 可选：安装后清理构建缓存节省磁盘
```

---

## 3. 日常研发使用教程 / Daily Development Workflow (Taro / uni-app / 原生)

### 第 1 步：启动框架构建监听 (`dist`)

保持你现有小程序项目的编译监听处于运行状态，输出到 `dist`（或原生项目目录）：

```bash
# Taro 1/2/3 项目
pnpm build:weapp --watch
# 或部分模板中的 dev 脚本
pnpm dev:weapp

# uni-app 项目 (输出目录通常为 dist/dev/mp-weixin)
uni -p mp-weixin

# 原生微信小程序项目：直接使用包含 app.json 的目录即可
```

### 第 2 步：启动 `wx-lite` 预览服务与文件热重载

```bash
wx-lite serve ./dist --open
```

常用参数说明：

| 参数 | 默认值 | 说明 |
| --- | --- | --- |
| `<dist_dir>` | （必填） | 编译后的小程序产物目录路径（需包含 `app.json`） |
| `--host <HOST>` | `127.0.0.1` | 服务端监听地址 |
| `--port <PORT>` | `9100` | 服务端监听端口 |
| `--open` | `false` | 启动后自动在系统默认浏览器打开预览页面 |
| `--mock <FILE>` | 无 | 预加载本地 Mock 规则 JSON 文件（如 `./mocks.json`） |
| `--jsonl-log <FILE>` | 无 | 将结构化运行日志（console / network / error）追加写入 JSONL 文件 |

> **自动热重载**：`wx-lite serve` 内置文件监听器（`notify`），当 `dist` 中的 `.json`、`.wxml`、`.wxss`、`.wxs` 或 `.js` 发生变动时，服务端会自动重新编译并通过 WebSocket 通知浏览器刷新。

### 第 3 步：界面预览与 Chrome DevTools 调试

1. **机型视口切换与 `rpx` 适配**：顶部工具栏提供 `iPhone 14 (375×812)`、`iPhone SE (375×667)`、`Pixel 7 (412×915)` 与 `Responsive (100%)` 预设，切换时会自动更新 CSS 变量 `--wx-rpx`（按 `视口宽度 / 750` 计算），实时还原小程序 `rpx` 排版。
2. **内置调试抽屉（Inspector）**：点击右上角 `Inspector` 按钮可切换右侧调试面板，包含四个标签页：
   - **AppData**：查看并刷新当前激活页面的实时 `data` 快照。
   - **PageStack**：查看当前页面栈路径与层级关系。
   - **Mocks**：在线查看、编辑并即时应用 API / URL Mock 规则。
   - **Console**：查看运行时日志、网络请求与异常堆栈。
3. **Chrome DevTools `wx://` 源码断点**：
   - 在浏览器中按 `Cmd+Option+I`（macOS）或 `F12`（Windows/Linux）打开 Chrome DevTools。
   - 切换到 **Sources** 面板，在左侧文件树中展开 `wx://`（例如 `wx://app.js`、`wx://pages/index/index.js`），即可直接打断点、单步调试与查看作用域变量。
4. **自动无 CORS `wx.request` 代理**：
   - 小程序代码发起的 `wx.request` 会先匹配本地 Mock 规则；未命中 Mock 时自动经由 Rust 服务端 `/__wx_lite/api/proxy` 转发真实请求，彻底免除浏览器 CORS 跨域拦截。

### 第 4 步：本地 Mock 配置与热更新

创建 `mocks.json`，同时支持拦截 `wx.*` API（`apis`）与网络 URL / 路径前缀（`urls`）：

```json
{
  "apis": {
    "login": {
      "code": "dev_mock_code"
    }
  },
  "urls": {
    "https://api.example.com/user": {
      "id": 1,
      "name": "test"
    }
  }
}
```

启动服务时挂载 Mock 配置：

```bash
wx-lite serve ./dist --open --mock ./mocks.json
```

运行过程中无需重启服务，可通过 CLI 热更新或读取当前 Mock 规则：

```bash
# 热更新 wx.login 返回值
wx-lite mock set login '{"code":"dev_mock_code_2"}'

# 热更新 HTTP URL Mock（以 http://、https:// 或 / 开头自动写入 urls）
wx-lite mock set https://api.example.com/user '{"id":2,"name":"alice"}'

# 查看当前生效的 Mock 表
wx-lite mock get
```

---

## 4. 静态体检与 CI 校验 / Static Inspection & CI Checks

在提交代码、CI 流水线或启动浏览器预览之前，可以先用以下两个无头命令对 `dist` 进行快速体检（不启动 HTTP 服务）：

```bash
# 检查项目结构摘要（页面列表、组件、分包、tabBar、文件清单）
wx-lite inspect ./dist --json

# 静态完整性与语法校验（校验 app.json、页面/组件路径、WXML/WXSS 语法、<import>/<include>/<wxs> 引用）
wx-lite check ./dist --json
```

- **退出码约定**：
  - `0`：校验通过（`check` 报告中 `ok: true`）。
  - `1`：存在阻塞性错误（如缺失 `app.json`、页面文件丢失、WXML/WXSS 编译错误等），并输出包含 `file`、`line`、`column`、`message` 的结构化诊断信息。

---

## 5. AI Agent 自动化调试指南 / AI Agent Automation Guide

`wx-lite` 支持全局 `--json` 参数，在成功与失败时均在 `stdout` 输出单份合法 JSON（失败时退出码为 `1` 并返回 `{"ok": false, "error": "..."}`），天然适合接入 Claude Code、Codex、Antigravity 等 AI 编程代理的闭环调试。

### 远程控制子命令参考表 / Subcommand Reference

> 下列控制命令均支持全局 `--json` 选项，以及 `--host <HOST>`（默认 `127.0.0.1`）和 `--port <PORT>`（默认 `9100`）。

| 子命令 / Subcommand | 用法示例 / Usage Example | 作用说明 / Description |
| --- | --- | --- |
| `--json`（全局） | `wx-lite <subcommand> ... --json` | 全局开关：以结构化 JSON 输出执行结果或错误信息 |
| `state` | `wx-lite state --port 9100 --json` | 查询服务端 RSS 内存、已连接客户端数、当前路由、页面栈与最近错误 |
| `dom` | `wx-lite dom [--selector "#app"] --port 9100 --json` | 导出当前渲染后的小程序 DOM 树（可选 CSS 选择器过滤子树） |
| `tap` | `wx-lite tap "#submit-btn" --port 9100 --json` | 触发匹配 CSS 选择器元素的点击（`tap`）事件 |
| `set-data` | `wx-lite set-data '{"count":42}' --port 9100 --json` | 向当前激活页面直接下发 `setData()` 数据补丁 |
| `navigate` | `wx-lite navigate "/pages/detail/index?id=88" --method navigateTo --json` | 执行小程序路由跳转（支持 `navigateTo` / `redirectTo` / `reLaunch` / `switchTab` / `navigateBack`） |
| `mock` | `wx-lite mock get --json` / `wx-lite mock set <target> '<json>' --json` | 查询或热更新运行时的 `wx.*` API 与 HTTP URL Mock 规则 |
| `logs` | `wx-lite logs --errors-only --limit 50 --json` | 拉取服务端采集的运行时日志、网络记录与异常（支持 `--errors-only` 与 `--limit`） |

### 无头浏览器（Headless Chrome）+ CLI 自动化示例

```bash
# 1. 先做静态校验
wx-lite check ./dist --json

# 2. 后台启动预览服务并记录 JSONL 日志
wx-lite serve ./dist --host 127.0.0.1 --port 9100 --jsonl-log /tmp/wx-lite.jsonl &
WX_PID=$!

# 3. 启动无头 Chrome 挂载小程序运行时（macOS 示例路径）
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  --headless=new --disable-gpu --remote-debugging-port=9222 \
  http://127.0.0.1:9100 &
CHROME_PID=$!

# 4. 等待客户端连入后执行状态读取、交互与断言
wx-lite state --port 9100 --json
wx-lite mock set login '{"code":"ai_test_code"}' --port 9100 --json
wx-lite tap "#btn-login" --port 9100 --json
wx-lite dom --selector "#user-info" --port 9100 --json
wx-lite set-data '{"debugBanner":true}' --port 9100 --json
wx-lite navigate "/pages/detail/index?id=1" --method navigateTo --port 9100 --json
wx-lite logs --errors-only --limit 50 --port 9100 --json

# 5. 清理进程
kill $CHROME_PID $WX_PID
```

> 更多面向 AI Agent 的标准闭环工作流、退出码语义与接口细节，请参阅 [AGENTS.md](AGENTS.md)。

---

## 6. 合规声明与开源协议 / Legal Notice & MIT License

- **独立净室实现（Clean-Room Implementation）**：`wx-lite` 是一款独立的本地开发与调试辅助工具，使用 MIT 协议开源的 [`glass-easel-template-compiler`](https://crates.io/crates/glass-easel-template-compiler) 与 [`glass-easel-stylesheet-compiler`](https://crates.io/crates/glass-easel-stylesheet-compiler) 解析小程序模板和样式，并在标准 Web 浏览器中运行编译产物。本仓库**不包含、不分发、不封装、也不调用**任何腾讯微信开发者工具专有二进制文件、加密运行时组件或私有服务接口。
- **开源协议**：本项目基于 [MIT License](LICENSE) 开源。
