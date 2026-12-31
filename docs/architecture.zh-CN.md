# 架构

[English](architecture.md)

[返回首页](../README.zh-CN.md)

Hortus 使用单一 Rust 工作区（`crates/`）支撑四套原生前端（`apps/macos/`, `apps/linux/`, `apps/android/` 以及通过 `hortus tui` 启动的 `crates/hortus-tui/`）和 `hortus` CLI。所有客户端均不含 WebView, JavaScript 运行时或遥测上报。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/architecture-zh-dark.png">
    <img alt="Hortus 的三个原生应用共享同一套 Rust 内核" src="images/architecture-zh-light.png" width="700">
  </picture>
</p>

<details>
<summary>Mermaid 源码</summary>

```mermaid
flowchart TD
  app[Hortus]
  core[Rust 内核]
  clients[四大原生端]
  app --> core
  app --> clients
  vault[文件夹：扫描、监听、文件管理、原子保存]
  doc[文档：Markdown 语义、完整内嵌]
  links[知识图谱：双链、反链、标签、重命名改链]
  diagram[图引擎：22 类 Mermaid 图型、图内双链、SVG/PNG/PDF 导出]
  math[公式：基于 RaTeX 的原生 LaTeX]
  search[全文搜索、快速打开]
  history[会话历史：快照、对比、恢复]
  cli[CLI / MCP：只读 JSON 与 hortus tui]
  config[设置、Agent 多配置档、内置指南]
  core --> vault
  core --> doc
  core --> links
  core --> diagram
  core --> math
  core --> search
  core --> history
  core --> cli
  core --> config
  mac[macOS：AppKit、SwiftUI、TextKit 2、SwiftTerm]
  linux[Linux：GTK4、libadwaita、VTE4、Cairo/Pango]
  android[Android：Jetpack Compose、Material 3、Canvas、UniFFI]
  tui[终端：hortus tui、ratatui、Kitty 图形]
  clients --> mac
  clients --> linux
  clients --> android
  clients --> tui
```

</details>

## 内核模块

- **`hortus-vault`**：目录扫描、监听、文件操作以及保留权限的原子保存。
- **`hortus-document`**：Markdown 语义解析、编辑事务、Frontmatter 和带循环检测的内容内嵌。
- **`hortus-links`**：双链、反链、层级标签以及重命名时的全文件夹改链。
- **`hortus-diagram`**：22 类 Mermaid 图型的解析器、排版引擎、配色主题以及 SVG 和语义场景输出。
- **`hortus-math`**：封装 RaTeX 排版逻辑，使用随包分发的 KaTeX 字体（SIL OFL 1.1）。
- **`hortus-search`**：增量全文搜索和快速打开索引。
- **`hortus-history`**：全文件夹写时复制快照、行级差异比对以及摘要校验恢复。
- **`hortus-agent`**：跨端共享的直连 API Agent 运行时（桌面端另含 ACP 和 Codex 运行时）、回合状态、审批控制以及会话记录存储。
- **`hortus-config`**：XDG 配置目录、分文件夹布局保存、Agent 配置档以及指南加载。
- **`hortus-tui`**：纯 Rust `ratatui` 终端工作区前端，提供原位编辑、Kitty 图形协议内联图表公式、可选 Vim 模式、5 套主题配色族和 Agent 面板。
- **`hortus-cli`**：离线 JSON 查询 CLI, stdio `hortus mcp` 服务以及 `hortus tui` 启动入口。
- **`hortus-ffi`**：向 Swift, Kotlin 和桌面端导出 Rust 内核接口的 UniFFI 绑定层。

## 原生客户端

- **macOS**（`apps/macos/`）：基于 AppKit, SwiftUI, TextKit 2 和 SwiftTerm，采用原生液态玻璃分栏侧栏和工具栏分隔结构。
- **Linux**（`apps/linux/`）：基于 GTK4, libadwaita, VTE4 和 Cairo/Pango，采用 44 px 单行三栏贯通顶栏、Portal 对话框并支持 `fcitx5` 输入法。
- **Android**（`apps/android/`）：基于 Jetpack Compose, Material 3, Canvas 和 UniFFI 绑定，声明 `INTERNET` 权限仅用于用户自行配置的 API Agent 端点。
- **终端**（`crates/hortus-tui/`）：在 macOS 和 Linux 通过 `hortus tui` 启动，基于纯 Rust `ratatui-core` 和 `crossterm`，使用 `tiny-skia` 和 Kitty Unicode 占位符内联渲染图表公式，提供可选 Vim 模式和 5 套内置配色族。

## CI 检查

`.github/workflows/ci.yml` 在拉取请求、推送 `main` 和手动触发时运行 4 项任务：

- **Rust 检查**（`ubuntu-24.04`）：`cargo fmt`、Clippy（`-D warnings`）、工作区测试、公式检查器测试和跨端文案检查。
- **Linux 检查**（`debian:trixie`）：格式检查、双特性 Clippy、发布静态门禁（`tools/check-linux-release.py --static-only`）和隔离 GTK4 测试套件（`./tools/test-linux.sh`）。
- **macOS 构建**（`xcode-27`）：以警告即错误构建应用、运行 Swift 测试（`./tools/test-macos.sh`）、执行系统字体图表测试并校验公开树（`tools/check-public-tree.py`）。
- **macOS 26 兼容**（`macos-26`）：验证签名、`minos 26.0`、内置 CLI 渲染，并在 `fixtures/demo-vault/` 上完成冷启动烟测。

`.github/workflows/linux-packages.yml` 在 `debian:trixie` 和 `fedora:43` 容器中构建 `.deb`, `.rpm` 和 `.tar.gz` 包，完成真包安装烟测后上传产物。
