<div align="center">

<img src="docs/images/hortus-icon.svg" alt="Hortus" width="76" height="76">

<h1>Hortus</h1>

<p>离线跨平台原生 Markdown 笔记应用 · 单核 Rust · 无 WebView</p>

<p>
  <strong><a href="https://groundgrounder.github.io/Hortus/?lang=zh">产品主页</a></strong>
  &nbsp;·&nbsp;
  <strong><a href="README.md">English</a></strong>
  &nbsp;·&nbsp;
  <a href="https://github.com/groundgrounder/Hortus/releases">GitHub Releases</a>
  &nbsp;·&nbsp;
  <a href="#参考文档">参考文档</a>
  &nbsp;·&nbsp;
  AGPL-3.0-only
</p>

<p>
  <a href="#macos"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-macos-dark.svg"><img alt="下载 macOS 版（Apple Silicon · DMG）" src="docs/images/btn-macos-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#linux"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-linux-dark.svg"><img alt="下载 Linux 版（DEB · RPM · Nix）" src="docs/images/btn-linux-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#android"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-android-dark.svg"><img alt="下载 Android 版（ARM64 · APK）" src="docs/images/btn-android-light.svg" width="176" height="54"></picture></a>
</p>

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
    <img alt="Hortus macOS 原生工作区，展示左侧文件树、含 Callout、表格、代码块和 LaTeX 公式的正文阅读视图以及右侧大纲" src="docs/images/workspace-reading-light.png" width="860">
  </picture>
  <br>
  <sub>macOS 原生工作区（AppKit + SwiftUI 液态玻璃）</sub>
</p>

Hortus 是一款离线 Markdown 应用，支持 **macOS 26.0+**、**Linux（GTK4）** 和 **Android**。三端共用一套 Rust 内核，无需 WebView 即可完成文件夹读写、原位实时预览、22 类原生 Mermaid 图表排版以及带全文件夹快照的内置直连 API Agent。桌面端另含单文件轻量窗、本机 CLI Agent 和内置终端。

## 工作区

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-linux-dark.png">
    <img alt="Hortus Linux GTK4 原生工作区，展示实时预览编辑、水平双分栏、原生 Mermaid 思维导图以及右侧大纲和反链纵向分组" src="docs/images/workspace-linux-light.png" width="860">
  </picture>
  <br>
  <sub>Linux 原生工作区（GTK4 + libadwaita，实时预览编辑和动态分屏）</sub>
</p>

- **阅读视图**：默认在居中列宽中渲染标题、Callout、列对齐表格、高亮代码块、本地图片、YAML Frontmatter 属性条和 RaTeX 公式（`$…$`, `$$…$$`）。双击或按 `⌘E` / `Ctrl+E`（Android 端双击或点击编辑）可原位进入实时预览并切换源码模式，超大文档通过后台有界透明滑窗保持完整实时预览；外部修改文件时界面自动刷新并保持滚动位置。
- **动态分屏**：macOS, Linux 和 Android 平板均采用单行三栏贯通顶栏，侧栏可按高度纵向拆分为工具分组（桌面端跨组移动内置终端时保留运行中会话）。正文区可按宽度水平拆分为多个独立标签分栏，支持拖拽移动标签页；顶栏保留单一组源码模式和阅读/编辑切换控件，自动跟随当前焦点分栏。
- **单文件窗口**：支持直接打开单个 Markdown（`.md`, `.markdown`, `.mkd`, `.mdown`, `.mkdn`）、Mermaid（`.mmd`）及 7 种伴随纯文本文件（`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`），无侧栏和标签栏，默认直接进入编辑态。若文件位于已打开文件夹内，应用会自动定位到对应标签页；点击「打开所在文件夹」可切入完整工作区。
- **双链定位**：提供 `[[双链]]`、`![[内嵌]]`、反链、`#标签`、大纲、快速打开（`⌘P` / `Ctrl+P`）和全文搜索（`⇧⌘F` / `Ctrl+Shift+F`）。正文中的 `#L42` 和 `:42:10` 等源码行号锚点可在应用内直接跳转目标行；非笔记源码链接可在**设置**中指定外部编辑器（VS Code, Cursor, Zed, Sublime Text, Xcode 或自定义命令）直达对应行列。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-standalone-dark.png">
    <img alt="Hortus macOS 独立单文件编辑窗口，展示实时预览、表格和平滑样条 Mermaid 流程图" src="docs/images/workspace-standalone-light.png" width="820">
  </picture>
  <br>
  <sub>macOS 独立单文件编辑窗口（实时预览和原生 Mermaid 流程图）</sub>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-android-dark.png">
    <img alt="Hortus Android 原生界面，左侧展示平板三栏工作区、实时预览编辑、大纲和反链，右侧展示手机阅读视图、原生 Mermaid 思维导图和 Callout" src="docs/images/workspace-android-light.png" width="860">
  </picture>
  <br>
  <sub>Android 原生界面（Jetpack Compose + Material 3，平板三栏分屏和手机阅读视图）</sub>
</p>

## Mermaid 图表

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/mermaid-comparison-dark.png">
    <img alt="同一张 81 节点 Mermaid 树形图在 700 px 宽度下的排版对比：左为 Mermaid 默认布局，右为 Hortus 分栏排版" src="docs/images/mermaid-comparison-light.png" width="860">
  </picture>
  <br>
  <sub>同一张 81 节点 Mermaid 树形图在 700 px 宽度下：左为 Mermaid 默认布局，右为 Hortus 原生 Rust 分栏排版</sub>
</p>

Hortus 由 Rust 引擎统一排版 22 类 Mermaid 图型，三端应用和命令行输出完全一致的几何布局。思维导图和树形流程图会按正文字号自动分栏，流程图和状态图采用平滑样条曲线以及无边框光晕边标签。

- 点击图表节点中的 `[[双链]]` 可跳转笔记，按住 `⌘`（Linux 为 `Ctrl`）点击可定位源码行。
- 进入专注模式（`⇧⌘D` / `Ctrl+Shift+D`）后支持 25%–400% 矢量缩放、平移、小地图和节点搜索；任意已排版图表可导出为 **SVG**、**2× PNG** 或 **矢量 PDF**。

完整的 22 类图型清单、排版规则和原生流程图预览见 [Mermaid 图表](docs/mermaid.zh-CN.md)。

## Agent 协作

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/agent-panel-dark.png">
    <img alt="Hortus macOS 原生 Agent 对话面板，展示流式 Markdown 回复、工具调用轨迹和模型控制" src="docs/images/agent-panel-light.png" width="860">
  </picture>
  <br>
  <sub>macOS 原生 Agent 对话面板（演示会话）</sub>
</p>

- **对话面板**：macOS, Linux 和 Android 三端均内置直连 API Agent（支持 OpenAI 兼容、Anthropic 双协议，含 7 家预设、13 项限库工具、只读根目录 `AGENTS.md` 和**设置**内按需连接测试），桌面端将 API Key 存于本机 `0600` `api-keys.json`，Android 端经 `AndroidKeyStore` AES-256-GCM 加密保存在应用私有目录，均不写入 `config.toml`。macOS 和 Linux 另可按 `⌘⇧A` / `Ctrl+Shift+A` 启动 13 项本机 CLI 预设（ACP 或 Codex）。回复流式渲染为原生 Markdown、高亮代码、LaTeX 公式和 Mermaid 图表，支持审批控制、模型切换、上下文附件、本地会话记录，以及历史会话搜索、重命名和清理。
- **快照恢复**：macOS, Linux 和 Android 三端在发送首条 Agent 消息前，均会在应用数据目录创建全文件夹快照（桌面端支持时使用 APFS 或 reflink 写时复制，跳过 `.git` 和符号链接）。可在**改动**面板查看行级差异，校验摘要后按块、单文件或整场会话恢复。
- **本地接口**：macOS 和 Linux 上的内置终端（`` ⌃` `` / `Ctrl+J`）默认位于文件夹根目录，自动注入 `HORTUS_VAULT` 并将内置 `hortus` 加入 `PATH`。`hortus` CLI 和 stdio `hortus mcp` 均保持离线只读。

完整的 CLI 子命令、MCP 配置和 9 个只读工具清单见 [Agent 协作](docs/agent.zh-CN.md)。

## 安装

最新版本 `v1.6.0` 全部安装包和原生 SHA-256 摘要发布在 [GitHub Releases](https://github.com/groundgrounder/Hortus/releases/latest)：

| 平台 | 原生框架 | 系统要求 | 下载包（`v1.6.0`） |
| --- | --- | --- | --- |
| **macOS** | AppKit, SwiftUI, TextKit 2, SwiftTerm | macOS 26.0+，Apple 芯片 | [`Hortus-1.6.0-arm64.dmg`][dl-mac-dmg] · [`hortus-cli-1.6.0-arm64.tar.gz`][dl-mac-cli] |
| **Linux** | GTK4, libadwaita, VTE4, Cairo/Pango | `x86_64`，GTK4 ≥ 4.16，libadwaita ≥ 1.6，VTE4 ≥ 0.76 | [`hortus-linux_1.6.0_amd64.deb`][dl-linux-deb] · [`hortus-linux-1.6.0-1.x86_64.rpm`][dl-linux-rpm] · [`hortus-linux-1.6.0-x86_64-linux.tar.gz`][dl-linux-tar] · [`hortus-cli-1.6.0-x86_64-linux.tar.gz`][dl-linux-cli] |
| **Android** | Jetpack Compose, Material 3, Canvas, UniFFI | Android 10+（API 29+），`arm64-v8a` | [`Hortus-1.6.0-android-arm64.apk`][dl-android] |

[dl-mac-dmg]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/Hortus-1.6.0-arm64.dmg
[dl-mac-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/hortus-cli-1.6.0-arm64.tar.gz
[dl-linux-deb]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/hortus-linux_1.6.0_amd64.deb
[dl-linux-rpm]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/hortus-linux-1.6.0-1.x86_64.rpm
[dl-linux-tar]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/hortus-linux-1.6.0-x86_64-linux.tar.gz
[dl-linux-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/hortus-cli-1.6.0-x86_64-linux.tar.gz
[dl-android]: https://github.com/groundgrounder/Hortus/releases/download/v1.6.0/Hortus-1.6.0-android-arm64.apk

### macOS

DMG 采用 ad-hoc 签名。将 `Hortus.app` 拖入「应用程序」文件夹后，首次启动任选以下方式放行：

- **系统设置**：被拦截后点击「完成」，打开「系统设置 → 隐私与安全性」，点击「仍要打开」。
- **终端命令**：

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

### Linux

适用于 Debian 13+、Ubuntu 25.04+、Fedora 42+ 和 NixOS。Nix 用户可直接试用或安装：

```sh
nix run github:groundgrounder/Hortus
nix profile add github:groundgrounder/Hortus
```

### Android

安装签名 APK 并授权本地目录访问权限，即可打开已同步的文件夹。手机端采用抽屉和底栏布局，平板端支持三栏分屏工作区；`INTERNET` 权限仅用于用户自行配置的 API Agent 端点，无遥测或后台联网。

## 参考文档

- [Mermaid 图表](docs/mermaid.zh-CN.md) — 22 类图型、样条布线、专注模式和导出格式。
- [Agent 协作](docs/agent.zh-CN.md) — 原生对话面板、快照恢复、命令行和 MCP 工具。
- [架构](docs/architecture.zh-CN.md) — 共享 Rust 内核、三端原生实现和 CI 概览。

## 许可证

本仓库（`crates/`, `apps/`, `tools/`）采用 GNU AGPL-3.0-only 许可证（[LICENSE](LICENSE)），贡献按 AGPL-3.0-only 接收，无需签署 CLA。`fixtures/vault-sample/` 示例笔记和原创[演示文件夹](fixtures/demo-vault/LICENSE.txt)采用 CC0。第三方许可和 KaTeX 字体声明（SIL OFL 1.1）列于各端 `ThirdPartyNotices.txt`。
