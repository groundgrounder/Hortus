<p align="center">
  <a href="https://groundgrounder.github.io/Hortus/?lang=zh"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-zh-dark.svg"><img src="docs/images/hero-zh-light.svg" alt="Hortus · 面向 macOS / Linux / Android / 终端的原生 Markdown 工作区 · 访问产品主页" width="100%"></picture></a>
</p>
<p align="right"><sub><a href="README.md">English</a></sub></p>

Hortus 是一款离线运行的原生 Markdown 应用，提供 **macOS 26.0+**（AppKit + SwiftUI）、**Linux**（GTK4 + libadwaita）、**Android**（Jetpack Compose）和 **终端**（macOS 和 Linux 上的 `hortus tui`，基于 `ratatui`）四套原生前端，直接读写本地 Markdown 文件夹，桌面端和终端另支持打开单个文件。一套 Rust 内核驱动四端且不含 WebView，按正文字号分栏排版 22 类 Mermaid 图表，并提供带全文件夹快照的原生 Agent 协作。

## 安装

最新版本 `v1.7.0` 全部安装包和原生 SHA-256 摘要发布在 [GitHub Releases](https://github.com/groundgrounder/Hortus/releases/latest)：

| 平台 | 系统要求 | 下载包（`v1.7.0`） |
| --- | --- | --- |
| **[macOS](#macos)** | macOS 26.0+，Apple 芯片 | [`Hortus-1.7.0-arm64.dmg`][dl-mac-dmg] · [`hortus-cli-1.7.0-arm64.tar.gz`][dl-mac-cli] |
| **[Linux](#linux)** | `x86_64`，GTK4 ≥ 4.16，libadwaita ≥ 1.6，VTE4 ≥ 0.76 | [`hortus-linux_1.7.0_amd64.deb`][dl-linux-deb] · [`hortus-linux-1.7.0-1.x86_64.rpm`][dl-linux-rpm] · [`hortus-linux-1.7.0-x86_64-linux.tar.gz`][dl-linux-tar] · [`hortus-cli-1.7.0-x86_64-linux.tar.gz`][dl-linux-cli] |
| **[Android](#android)** | Android 10+（API 29+），`arm64-v8a` | [`Hortus-1.7.0-android-arm64.apk`][dl-android] |

[dl-mac-dmg]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/Hortus-1.7.0-arm64.dmg
[dl-mac-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/hortus-cli-1.7.0-arm64.tar.gz
[dl-linux-deb]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/hortus-linux_1.7.0_amd64.deb
[dl-linux-rpm]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/hortus-linux-1.7.0-1.x86_64.rpm
[dl-linux-tar]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/hortus-linux-1.7.0-x86_64-linux.tar.gz
[dl-linux-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/hortus-cli-1.7.0-x86_64-linux.tar.gz
[dl-android]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.0/Hortus-1.7.0-android-arm64.apk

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

安装签名 APK 并授权本地目录访问权限，即可打开已同步的文件夹。笔记读写全程离线；`INTERNET` 权限仅用于用户自行配置的 API Agent 端点，无遥测或后台联网。

## 工作区

<table>
  <tr>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png"><img alt="Hortus macOS 原生工作区，展示左侧文件树、含 Callout、表格、代码块和 LaTeX 公式的正文阅读视图以及右侧大纲" src="docs/images/workspace-reading-light.png" width="100%"></picture>
      <br><sub>macOS 原生工作区（AppKit + SwiftUI）</sub>
    </td>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-linux-dark.png"><img alt="Hortus Linux GTK4 原生工作区，展示实时预览编辑、水平双分栏、原生 Mermaid 思维导图以及右侧大纲和反链纵向分组" src="docs/images/workspace-linux-light.png" width="100%"></picture>
      <br><sub>Linux 原生工作区（GTK4 + libadwaita）</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-android-dark.png"><img alt="Hortus Android 原生界面，左侧展示平板三栏工作区、实时预览编辑、大纲和反链，右侧展示手机阅读视图、原生 Mermaid 思维导图和 Callout" src="docs/images/workspace-android-light.png" width="100%"></picture>
      <br><sub>Android 平板三栏分屏和手机界面（Jetpack Compose）</sub>
    </td>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-standalone-dark.png"><img alt="Hortus macOS 独立单文件编辑窗口，展示实时预览、表格和平滑样条 Mermaid 流程图" src="docs/images/workspace-standalone-light.png" width="100%"></picture>
      <br><sub>macOS 单文件独立窗口</sub>
    </td>
  </tr>
</table>

- **阅读视图**：笔记默认在居中列宽中渲染 Callout、列对齐表格、高亮代码块、本地图片和 RaTeX 公式。双击或按 `⌘E` / `Ctrl+E` 可原位进入实时预览；外部修改文件时界面自动刷新并保持滚动位置。
- **动态分屏**：macOS, Linux 和 Android 平板的侧栏可纵向拆分为工具分组，正文区可水平拆分为多个独立标签分栏，并支持拖拽移动标签页。
- **单文件窗口**：桌面端可直接打开单个 Markdown 文件、Mermaid（`.mmd`）文件和 7 种伴随纯文本文件，无侧栏，默认进入编辑态；点击「打开所在文件夹」可切入完整工作区。
- **双链定位**：`[[双链]]`、`![[内嵌]]`、反链、`#标签`、大纲、快速打开（`⌘P` / `Ctrl+P`）和全文搜索串联起全部笔记；`#L42` 等源码行号锚点可在应用内直接跳转目标行。

## 终端工作区

`hortus tui` 随 macOS 和 Linux 的 `hortus` CLI 分发，将共享 Rust 内核带入无边框三栏终端工作区（**文件**、**搜索**、**标签**，中间正文流，右侧**大纲**、**反链**、**改动**、**Agent**）：

```sh
hortus tui /path/to/notes
hortus tui path/to/note.md
hortus tui /path/to/notes --keymap vim --theme tokyonight_night
```

- **原位编辑**：在**阅读**、**编辑**和**源码**三态间切换（`Ctrl+E` / `Ctrl+/`），支持横线表格编辑、语法高亮代码块、`[[双链]]` 跳转和单文件编辑。
- **内联图表**：在支持 Kitty 图形协议的终端经 `U+10EEEE` 占位符内联渲染 22 类 Mermaid 图表和 RaTeX 公式，支持全屏缩放平移和 OSC 66 标题字号分级，在 SSH 或传统终端自动回退为纯字符显示。
- **可选 Vim 模式**：启用 `[tui].keymap = "vim"`（或 `--keymap vim`），将阅读和编辑合并为 `Normal`, `Insert` 和 `Visual` 状态，支持按需展开源码抽屉、事务级撤销重做，并按 `Ctrl+G` 交由外部编辑器打开。
- **终端配色**：内置 5 套明暗配色族（Catppuccin, Tokyo Night, Gruvbox, Kanagawa, Rosé Pine）、终端 16 色继承（`ansi`）和 `~/.config/hortus/themes/custom.toml` 自定义主题；按 `Ctrl+,` 或 `F2` 打开设置面板切换中英文界面和渲染协议。
- **Agent 面板**：内置共享直连 API Agent（OpenAI 兼容和 Anthropic，7 家服务商预设，13 项限库工具）以及 13 项本机 ACP 和 Codex CLI 预设，支持权限审批和**改动**面板全文件夹快照恢复。

## Mermaid 图表

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/mermaid-comparison-dark.png">
    <img alt="同一张 81 节点 Mermaid 树形图在 700 px 宽度下的排版对比：左为 Mermaid 默认布局，右为 Hortus 分栏排版" src="docs/images/mermaid-comparison-light.png" width="860">
  </picture>
  <br>
  <sub>同一张 81 节点 Mermaid 树形图在 700 px 宽度下：左为 Mermaid 默认布局，右为 Hortus 原生 Rust 分栏排版</sub>
</p>

Hortus 由 Rust 引擎统一排版 22 类 Mermaid 图型，四端应用和命令行输出完全一致的几何布局。思维导图和树形流程图会按正文字号自动分栏，流程图和状态图采用平滑样条曲线以及无边框光晕边标签。

- 点击图表节点中的 `[[双链]]` 可跳转笔记，按住 `⌘`（Linux 为 `Ctrl`）点击可定位源码行。
- 进入专注模式（`⇧⌘D` / `Ctrl+Shift+D`）后支持 25%–400% 矢量缩放、平移、小地图和节点搜索；任意已排版图表可导出为 **SVG**、**2× PNG** 或 **矢量 PDF**。

完整的 22 类图型清单、排版规则和原生流程图预览见 [Mermaid 图表](docs/mermaid.zh-CN.md)。

## Agent 协作

- **对话面板**：macOS, Linux 和 Android 三端均内置直连 API Agent，支持 OpenAI 兼容和 Anthropic 双协议以及 13 项限库工具；macOS 和 Linux 另可启动 13 项本机 CLI 预设（ACP 或 Codex）。回复流式渲染为原生 Markdown、高亮代码、LaTeX 公式和 Mermaid 图表，并附审批控制。
- **快照恢复**：发送首条 Agent 消息前，Hortus 会在应用数据目录创建全文件夹快照。在**改动**面板可查看行级差异，并按块、单文件或整场会话恢复。
- **本地接口**：macOS 和 Linux 上的内置终端默认位于文件夹根目录，并将内置 `hortus` 加入 `PATH`。查询子命令和 stdio `hortus mcp` 均保持离线只读，`hortus tui` 则启动交互式终端工作区。

完整的对话面板说明、CLI 子命令、MCP 配置和 9 个只读工具清单见 [Agent 协作](docs/agent.zh-CN.md)。

## 参考文档

- [Mermaid 图表](docs/mermaid.zh-CN.md) — 22 类图型、样条布线、专注模式和导出格式。
- [Agent 协作](docs/agent.zh-CN.md) — 原生对话面板、快照恢复、命令行和 MCP 工具。
- [架构](docs/architecture.zh-CN.md) — 共享 Rust 内核、四端原生实现和 CI 概览。

## 许可证

本仓库（`crates/`, `apps/`, `tools/`）采用 GNU AGPL-3.0-only 许可证（[LICENSE](LICENSE)），贡献按 AGPL-3.0-only 接收，无需签署 CLA。`fixtures/vault-sample/` 示例笔记和原创[演示文件夹](fixtures/demo-vault/LICENSE.txt)采用 CC0。第三方许可和 KaTeX 字体声明（SIL OFL 1.1）列于各端 `ThirdPartyNotices.txt`。
