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
  <a href="#实测数据">实测数据</a>
  &nbsp;·&nbsp;
  AGPL-3.0-only
</p>

<p>
  <a href="#macos"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-macos-dark.svg"><img alt="下载 macOS 版（Apple Silicon · DMG）" src="docs/images/btn-macos-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#linux"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-linux-dark.svg"><img alt="下载 Linux 版（DEB · RPM · Nix）" src="docs/images/btn-linux-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#android"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-android-dark.svg"><img alt="下载 Android 版（ARM64 · APK）" src="docs/images/btn-android-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#ios"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-ios-dark.svg"><img alt="下载 iOS 版（Sideload · IPA）" src="docs/images/btn-ios-light.svg" width="176" height="54"></picture></a>
</p>

</div>

<p align="center">
  <img alt="同一张 81 节点 Mermaid 树形图在 700 px 宽度下的排版对比：左为 Mermaid 默认布局，右为 Hortus 分栏排版" src="docs/images/mermaid-comparison.png" width="860">
  <br>
  <sub>同一张 81 节点 Mermaid 树形图在 700 px 宽度下：左为 Mermaid 默认布局，右为 Hortus 原生 Rust 分栏排版</sub>
</p>

Hortus 覆盖 **macOS 26.0+**、**Linux（GTK4）**、**Android** 和 **iOS**。四端共用一套 Rust 内核，不使用 WebView，可直接打开本地 Markdown 文件夹、现有 Obsidian 文件夹（自动忽略 `.obsidian`），或在 macOS 和 Linux 上直接打开单个文件独立编辑，在同一应用中提供阅读、编辑、22 类 Mermaid 图表和 AI Agent 终端协作。

## 方案差异

常见 Web 或 Electron 笔记软件内置浏览器内核，绘制大幅 Mermaid 图表时容易缩小文字或出现横向滚动，运行 AI Agent 时也需要额外打开终端并手动提交 Git 备份。Hortus 基于一套 Rust 原生内核，将文件夹工作区、轻量单文件编辑、大图排版、内置终端和会话快照整合在同一应用中。

| 维度 | 常见 Web 或 Electron 笔记软件 | Hortus |
| --- | --- | --- |
| 打开方式 | 通常需要先打开整个文件夹工作区 | 文件夹模式与单文件模式并存：打开文件夹走完整工作区，从系统打开单文件直接独立编辑 |
| 读写模式 | 纯编辑框或浏览器预览 | 文件夹模式默认居中阅读，双击或按 `⌘E` / `Ctrl+E` 切入实时预览、代码块和表格编辑，按 `⌘/` / `Ctrl+/` 切入源码模式；单文件默认直接进入编辑视图 |
| 大幅 Mermaid 图 | 整体缩成小字或横向滚动 | 原生支持 22 类 Mermaid 图型，Rust 引擎排版，大图按正文字号分栏 |
| Agent 协作 | 额外打开终端或安装插件 | 文件夹根目录内置终端、多配置档启动、自带 `hortus` CLI 与只读 MCP |
| 改动恢复 | 手动提交 Git 备份 | 启动前创建文件夹快照；校验摘要后按块、单文件或整场会话恢复 |
| 运行形态 | 自带浏览器内核 | 四端使用各自系统框架绘制，共用一套 Rust 内核，不使用 WebView |
| 文件夹边界 | 混入应用状态与配置 | 兼容现有 Obsidian 文件夹并自动忽略 `.obsidian`；应用设置存放在 `~/.config/hortus` |

## 笔记工作区

Hortus 在同一个标签页中提供阅读、编辑和本地知识图谱浏览，切换视图时保持当前滚动位置。

### 阅读

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
    <img alt="Hortus macOS 端阅读视图，展示语义 Callout、列对齐表格、语法高亮代码块、LaTeX 公式和伴随纯文本文件" src="docs/images/workspace-reading-light.png" width="820">
  </picture>
  <br>
  <sub>macOS 原生阅读视图（AppKit + SwiftUI）</sub>
</p>

打开笔记后，Hortus 默认在居中列宽中展示正文，隐藏 Markdown 标记符以及 `<!-- … -->`、`%% … %%` 注释。

- 界面直接渲染标题、列表、任务复选框、引用、Callout、脚注、代码块、列对齐表格、本地图片和紧凑 YAML Frontmatter 属性条。
- 行内公式（`$…$`）和块级公式（`$$…$$`）通过 RaTeX 与内置 KaTeX 字体排版；复制公式时还原原始 `$` 或 `$$` 源码，公式出错时在原地显示原因。
- 当外部程序修改已打开的笔记文件时，阅读界面会自动刷新并保持当前滚动位置。

### 编辑

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-editing-linux-dark.png">
    <img alt="Hortus Linux GTK4 端实时预览编辑视图，光标所在行展开源码，块级元素保持原地渲染" src="docs/images/workspace-editing-linux-light.png" width="820">
  </picture>
  <br>
  <sub>Linux 原生实时预览编辑（GTK4 + libadwaita）</sub>
</p>

在 macOS 和 Linux 上双击任意位置，或按 `⌘E`（Linux 按 `Ctrl+E`）即可切换为实时预览编辑，当前滚动位置保持不变。

- 编辑视图与阅读视图共用同一套排版：光标所在行展开 Markdown 源码，公式、图片、Mermaid 图表和嵌入卡片继续在原地显示，YAML Frontmatter 收为单行。
- 单击或双击代码块和表格单元格后，可以直接在原地修改内容；代码块支持实时词法高亮，表格支持格内编辑。编辑状态下，macOS 按 `⌘/`、Linux 按 `Ctrl+/` 可在实时预览与源码模式之间切换。
- macOS 和 Linux 支持打开并编辑文件夹中的 7 种伴随纯文本文件（`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`）。这类文件采用等宽排版，YAML, TOML 和 JSON 支持词法高亮；快速打开和全文搜索收录这些文件，知识图谱不纳入这些文件。
- 编辑支持 `[[` 双链补全和列表续写；重命名笔记或文件夹时，Hortus 会自动更新文件夹内的双链。
- 保存时采用原子替换写入磁盘，保留文件权限；设置界面与 `~/.config/hortus/config.toml` 双向同步，写入时保留用户手动注释。

### 单文件

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-standalone-dark.png">
    <img alt="Hortus macOS 端轻量单文件编辑窗口，无侧栏与标签栏，直接展示实时预览编辑与 Mermaid 流程图" src="docs/images/workspace-standalone-light.png" width="820">
  </picture>
  <br>
  <sub>macOS 轻量单文件编辑窗口（无侧栏、无标签栏，默认直接进入编辑视图）</sub>
</p>

在 macOS 和 Linux 上，Hortus 可以在文件夹模式之外直接打开并编辑单个文件，两种模式互不干扰。

- **打开入口**：两平台均注册了 Markdown（`.md`, `.markdown`）、Mermaid（`.mmd`）及 7 种纯文本格式（`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`，纯文本上限 4 MB）的系统关联；可通过访达、Linux 文件管理器、`hortus-gtk <路径>` 或应用「打开文件…」菜单（macOS 为 `⇧⌘O`）直接打开，支持隐藏目录（如 `~/.config/`）和符号链接。
- **独立窗口**：每个文件在无侧栏、无标签栏和无终端的独立窗口中默认直接进入编辑视图（Markdown 进入实时预览，纯文本直接编辑），仍可按 `⌘E` / `Ctrl+E` 切回阅读视图或按 `⌘/` / `Ctrl+/` 切入源码模式；保留代码块与表格原位编辑、查找替换、Mermaid 专注模式以及可选单文大纲（Markdown 默认折叠，其余格式隐藏）。
- **协同路由**：若打开的文件位于已打开文件夹窗口的可见文件树中，应用会自动激活该文件夹窗口并在标签页中打开；点击单文件窗口中的「打开所在文件夹」，即可保存改动并切入完整文件夹工作区。
- **文件保存**：单文件窗口只监测当前文件，不递归扫描父目录，相对路径本地图片直接解析；保存采用独立草稿与同卷或跨卷原子替换（保留 BOM, CRLF, 文件权限和符号链接指向），且不改写文件夹模式的会话与窗口布局。

### 知识图谱

在阅读视图中点击带标题锚点的 `[[双链]]` 可以跳转至对应位置，点击 `#标签` 可以按标签筛选笔记。

- **内容内嵌**：写入 `![[笔记]]`、`![[笔记#章节]]`、`![[笔记|别名]]` 或独立图表 `![[diagram.mmd]]` 后，阅读视图会在原地渲染嵌入卡片，保留 Markdown 格式、公式、图片、Mermaid 交互和嵌套双链，并自动检测循环引用（上限 3 层）。
- **反链**：列出引用当前笔记的全部来源，包含正文双链、内容内嵌和 Mermaid 节点双链。
- **标签**：按层级筛选文件夹中的 `#标签`。
- **大纲**：随滚动高亮当前所在标题。
- **快速打开**：按 `⌘P`（Linux 按 `Ctrl+P`）按标题或路径检索并打开文件。
- **搜索**：按 `⇧⌘F`（Linux 按 `Ctrl+Shift+F`）实时检索文件夹全文。

## Mermaid 图表

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/flowchart-dark.png">
    <img alt="Hortus 原生渲染 Mermaid 流程图，展示嵌套子图、正交连线和 Mermaid v11 节点形状" src="docs/images/flowchart-light.png" width="760">
  </picture>
  <br>
  <sub>Rust 引擎原生渲染：嵌套子图、正交路由与 Mermaid v11 扩展节点形状</sub>
</p>

Hortus 内置 Rust 编写的 Mermaid 排版引擎，原生支持 22 类图型，四端应用与命令行输出同一套布局：

- **基础图型**：`mindmap`, `flowchart`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, `erDiagram`。
- **数据图型**：`pie`, `quadrantChart`, `xychart-beta`, `radar-beta`, `sankey-beta`, `treemap-beta`, `packet-beta`。
- **计划图型**：`timeline`, `gantt`, `gitGraph`, `journey`, `kanban`。
- **系统图型**：`block-beta`, `requirementDiagram`, `architecture-beta` 以及 C4 系列（`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`）。

绘制思维导图和树形流程图时，引擎按正文字号分栏排版，并记住分支的折叠状态。流程图支持最多 8 层嵌套 `subgraph`、跨子图边界连线以及 Mermaid v11 的 `@{ shape, label }` 节点形状语法。全部 22 类图型均支持 YAML Frontmatter（`title` 和 `config`）。遇到 `zenuml` 等暂未支持的图型时，界面直接显示源码。

- 点击图表节点内的 `[[双链]]` 可直接跳转，按住 `⌘` 点击可定位源码。
- 进入专注模式（macOS 按 `⇧⌘D`，Linux 按 `Ctrl+Shift+D`）后，界面提供 25%–400% 矢量缩放、平移、小地图和节点搜索；macOS 和 Linux 上的顶部悬浮栏会在静止后自动隐藏。
- 任意已排版图表都可以直接导出为 **SVG**、**2× PNG** 或 **矢量 PDF**。

## AI Agent 协作

Hortus 在桌面端提供内置终端、启动前文件夹快照、会话改动恢复以及离线只读命令行与 MCP 接口，方便在不破坏原有文件结构的前提下让命令行 Agent 协助整理笔记。

### 终端

macOS 按 `⌃\``、Linux 按 `Ctrl+J` 后，Hortus 会在当前文件夹根目录打开内置终端，自动注入 `HORTUS_VAULT` 环境变量，并将内置 `hortus` 命令加入 `PATH`。

- 打开 **设置 → Agent** 后，应用无需执行外部程序即可扫描已安装的 CLI（`omp`, `codex`, `claude`, `gemini`, `opencode`, `aider`, `goose`），支持管理多套命名 `[[agent.profiles]]` 配置档或通过**自定义命令**弹窗临时启动。
- 按 `⌃⌘L`（Linux 按 `Ctrl+Shift+L`）可发送当前笔记相对路径到终端，按 `⇧⌃⌘L`（Linux 按 `Ctrl+Shift+K`）可将选区经 bracketed paste 发送到终端，发送后不会自动按回车执行。

### 快照恢复

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/changes-review-dark.png">
    <img alt="Hortus Linux GTK4 端「改动」面板，展示行级改动对比与恢复按钮" src="docs/images/changes-review-light.png" width="820">
  </picture>
  <br>
  <sub>Linux GTK4「改动」面板：在笔记旁逐块核对差异并按需恢复</sub>
</p>

启动独立 Agent 标签前，Hortus 会自动为整个文件夹创建快照并存放在应用数据目录中；在支持写时复制的系统上优先使用 APFS 或 reflink，保留附件权限，跳过 `.git`，不跟随符号链接。

- 当快照未能完整建立时，Hortus 会拒绝启动该 Agent 会话。
- 外部改动会原地刷新打开中的笔记；打开右侧**改动**面板可逐块查看行级增删与重命名记录，在校验文件摘要后按块、单文件或整场会话恢复内容。

### 命令行

macOS 版在 `Hortus.app` 中内置了 `Contents/Helpers/hortus`（在 **设置 → Agent** 可直接软链至 `~/.local/bin/hortus`），Linux 桌面安装包同样内置同级 `hortus` 命令；GitHub Releases 中另提供各平台独立压缩包。

`hortus` 命令行支持离线输出结构化 JSON，覆盖 `search`, `backlinks`, `links`, `tags`, `outline`, `orphans`, `broken-links`, `mermaid check`, `mermaid render` 和 `guide` 子命令。

### MCP

通过 stdio 可以将 `hortus` 接入任意支持 MCP 的 Agent：

```json
{
  "mcpServers": {
    "hortus": {
      "command": "hortus",
      "args": ["mcp", "--vault", "/path/to/your/folder"]
    }
  }
}
```

`hortus mcp` 提供 9 个只读工具（`hortus_search`, `hortus_backlinks`, `hortus_links`, `hortus_tags`, `hortus_outline`, `hortus_orphans`, `hortus_broken_links`, `hortus_mermaid_check`, `hortus_guide`）以及 `hortus://guide` 资源，运行过程中不写盘、不联网。

## 平台支持

四端原生应用共用一套 Rust 内核与相同的 22 类 Mermaid 图型，均不依赖 WebView。

- **macOS**：基于 AppKit 和 SwiftUI，采用贴边半透明侧栏与单层液态玻璃顶栏，支持多窗口文件夹工作区、轻量单文件编辑、访达文件关联、工具标签停靠以及简体中文和英文界面。
- **Linux**：基于 GTK4, libadwaita 和 VTE4，支持文件夹工作区、轻量单文件编辑、桌面文件关联、单实例路由、等宽字体选择器、Portal 文件对话框和 `fcitx5` 输入法。
- **Android**：基于 Jetpack Compose 打开本地同步文件夹，支持阅读、编辑、内嵌卡片和知识图谱浏览，不申请 `INTERNET` 权限。
- **iOS**：基于 SwiftUI, Core Text 和 Core Graphics 在 iPhone 和 iPad 上提供本地阅读、编辑、内嵌卡片、LaTeX 公式和 SVG 导出。

## 实测数据

以下数据基于原创 [CC0 演示文件夹](fixtures/demo-vault/README.md) 测得，每项取 5 次运行中位数；体积与内存均按十进制 `MB`（`1 MB = 1,000,000 字节`）标示。

**macOS 1.0.0**（Apple M3 MacBook Air，macOS 27.2.1，测法见 `tools/compare-obsidian.py`）：

| 指标 | Hortus 1.0.0（macOS） |
| --- | --- |
| 安装占用（`du`，含内置 `hortus` CLI） | 23.2 MB |
| 热启动到显示笔记 | 约 0.9 s（888 ms） |
| 打开 81 节点演示大图内存 | 约 144 MB |
| 进程数 | 1 个原生进程 |

**Linux 1.2.0**（`x86_64` NixOS 生产二进制，同口径测法见 `tools/check-linux-release.py`）：

| 指标 | Hortus 1.2.0（Linux `x86_64`） |
| --- | --- |
| 二进制体积（ELF） | 25.2 MB（`hortus-gtk` 19.1 MB + `hortus` CLI 6.1 MB） |
| 冷启动中位数 | 204.6 ms |
| 打开演示文件夹内存 RSS | 300.6 MB |
| 15 s 静息 CPU 增量 | 0.0% |
| 进程数 | 1 个原生进程 |
| 网络套接字 | 0 个 |

## 安装

最新版本 `v1.3.0` 全部安装包及原生 SHA-256 摘要均发布在 [GitHub Releases](https://github.com/groundgrounder/Hortus/releases/latest)：

| 平台 | 系统要求 | 下载包（`v1.3.0`） |
| --- | --- | --- |
| **macOS** | macOS 26.0+，Apple 芯片 | [`Hortus-1.3.0-arm64.dmg`][dl-mac-dmg] · [`hortus-cli-1.3.0-arm64.tar.gz`][dl-mac-cli] |
| **Linux** | `x86_64`，GTK4 ≥ 4.16，libadwaita ≥ 1.6，VTE4 ≥ 0.76 | [`hortus-linux_1.3.0_amd64.deb`][dl-linux-deb] · [`hortus-linux-1.3.0-1.x86_64.rpm`][dl-linux-rpm] · [`hortus-linux-1.3.0-x86_64-linux.tar.gz`][dl-linux-tar] · [`hortus-cli-1.3.0-x86_64-linux.tar.gz`][dl-linux-cli] |
| **Android** | Android 10+（API 29+），`arm64-v8a` | [`Hortus-1.3.0-android-arm64.apk`][dl-android] |
| **iOS** | iOS 或 iPadOS 18.0+，`arm64` | [`Hortus-1.3.0-ios-arm64-unsigned.ipa`][dl-ios] |

[dl-mac-dmg]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/Hortus-1.3.0-arm64.dmg
[dl-mac-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/hortus-cli-1.3.0-arm64.tar.gz
[dl-linux-deb]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/hortus-linux_1.3.0_amd64.deb
[dl-linux-rpm]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/hortus-linux-1.3.0-1.x86_64.rpm
[dl-linux-tar]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/hortus-linux-1.3.0-x86_64-linux.tar.gz
[dl-linux-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/hortus-cli-1.3.0-x86_64-linux.tar.gz
[dl-android]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/Hortus-1.3.0-android-arm64.apk
[dl-ios]: https://github.com/groundgrounder/Hortus/releases/download/v1.3.0/Hortus-1.3.0-ios-arm64-unsigned.ipa

### macOS

DMG 采用 ad-hoc 签名。下载后将应用放入「应用程序」文件夹，首次打开时任选以下方式放行：

- **系统设置**：被系统拦截后点击**完成**，打开 **系统设置 → 隐私与安全性**，点击**仍要打开**。
- **终端命令**：

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

内置终端访问「文稿」等受保护目录时，系统会弹出授权提示；应用更新后按需在系统设置中重新授权。

### Linux

适用于 Debian 13+, Ubuntu 25.04+, Fedora 42+ 和 NixOS。Nix 用户可以直接试用或安装：

```sh
# 零安装试用
nix run github:groundgrounder/Hortus

# 安装到用户环境
nix profile add github:groundgrounder/Hortus
```

### Android

安装签名 APK 后授权目录访问即可打开本地文件夹，应用不申请 `INTERNET` 权限。

### iOS

下载未签名 `.ipa` 后，通过 AltStore, SideStore 或 Sideloadly 使用个人 Apple ID 签名安装。

## 架构

共享 Rust 工作区（`crates/`）负责目录监听、文件管理、Markdown 解析、内嵌展开、双链与标签索引、22 类 Mermaid 图型排版、RaTeX 公式排版、全文搜索、会话快照、配置读写以及离线 CLI 和 MCP 查询。四个原生应用（`apps/macos/`、`apps/linux/`、`apps/android/`、`apps/ios/`）直接调用各自的系统框架绘制，不使用 WebView。下图由 `hortus mermaid render` 生成。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-zh-dark.png">
    <img alt="Hortus 的四个原生应用共享同一套 Rust 内核" src="docs/images/architecture-zh-light.png" width="700">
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
  cli[CLI / MCP：离线只读结构化 JSON]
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
  android[Android：Jetpack Compose、Canvas、UniFFI]
  ios[iOS：SwiftUI、Core Text、Core Graphics]
  clients --> mac
  clients --> linux
  clients --> android
  clients --> ios
```

</details>

<details>
<summary>CI 流程</summary>

CI 在拉取请求、推送 `main` 或手动触发时运行。Ubuntu 节点检查 Rust 格式、Clippy、工作区测试、公式检查器测试和跨端文案门禁；macOS 节点以警告即错误构建应用、运行 Swift 测试并检查公开树。

`.github/workflows/linux-packages.yml` 在 `debian:trixie`（Debian 13）和 `fedora:43` 容器中构建 `.deb`、`.rpm` 和 `.tar.gz` 包，完成真包安装烟测后上传 Artifacts。

</details>

## 许可证

- 本仓库（`crates/`、`apps/`、`tools/`）采用 GNU AGPL-3.0-only 许可证（[LICENSE](LICENSE)）。
- `fixtures/vault-sample/` 示例笔记保留原有 CC0 声明；原创[演示文件夹](fixtures/demo-vault/LICENSE.txt)采用 CC0。
- 第三方开源组件和 KaTeX 字体（SIL OFL 1.1）的许可声明列于各端 `ThirdPartyNotices.txt`。

贡献按 AGPL-3.0-only 接收，无需签署 CLA。
