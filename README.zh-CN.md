<h1>Hortus</h1>
<p><strong><a href="https://groundgrounder.github.io/Hortus/?lang=zh">主页</a></strong> · <strong><a href="README.md">English</a></strong></p>

Hortus 是一款 Markdown 笔记应用，支持阅读、编辑、Mermaid 图表和 AI Agent 协作，支持 **macOS 26.0+**、**Linux（GTK4）**、**Android** 和 **iOS** 。四端共用一套 Rust 内核，不用 WebView。

![同一张 81 节点 Mermaid 树形图放进 700 px：左为 Mermaid 默认布局，右为 Hortus 分栏排版](docs/images/mermaid-comparison.png)

[![前往 GitHub Releases 下载](docs/images/download-macos.svg)](https://github.com/groundgrounder/Hortus/releases)

## 为什么做 Hortus

很多 Markdown 笔记软件内置了浏览器引擎，画大幅 Mermaid 图时会缩成小字或只能横滚，接入 AI Agent 时也只能外开终端、手动用 Git 备份。Hortus 共用一套 Rust 内核，把阅读、编辑、22 类 Mermaid 图表、内置终端和全库快照做进同一个应用里。

| | 常见 Web / Electron 笔记软件 | Hortus |
|---|---|---|
| 阅读与编辑 | 纯编辑框或浏览器预览 | 默认居中阅读；双击或按 `⌘E` / `Ctrl+E` 切入实时预览、代码块和表格编辑，按 `⌘/` / `Ctrl+/` 切到源码模式 |
| 大幅 Mermaid 图 | 整体缩成小字或横滚 | 22 类 Mermaid 图型，Rust 排版，大图按正文字号分栏 |
| 运行 Agent | 外开终端或装插件 | 根目录内置终端、多配置档启动、自带 `hortus` CLI 与只读 MCP |
| 改动兜底 | 手动 Git 提交 | 启动前拍全库快照；支持按块、单文件或整场回滚 |
| 运行占用 | 自带浏览器内核 | 四端用各自系统框架绘制，共用一套 Rust 内核，不用 WebView |
| 笔记目录 | 混入应用状态配置 | 只放用户文件；设置存在 `~/.config/hortus` |

## 阅读与编辑

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
  <img alt="Hortus 工作区展示 callout、列对齐表格、代码块和 LaTeX 公式" src="docs/images/workspace-reading-light.png" width="800">
</picture>

- 笔记打开后排在居中列宽里，隐藏 Markdown 标记符和注释（`<!-- … -->`、`%% … %%`）。标题、列表、任务复选框、引用、callout、脚注、代码块、列对齐表格、本地图片和 YAML Frontmatter 直接渲染；行内（`$…$`）和块级（`$$…$$`）LaTeX 公式通过 RaTeX 与内置 KaTeX 字体排版，复制时还原 `$` / `$$` 源码，出错就地提示原因。
- 在 macOS 和 Linux 上双击任意位置，或按 `⌘E` / `Ctrl+E` 即可进入实时预览编辑，画面位置保持不变。阅读和编辑用同一套排版，编辑哪一行就展开哪一行的源码，公式、图片、Mermaid 图表和笔记嵌入留在原地显示，YAML Frontmatter 收为一行。
- 单击或双击代码块和表格单元格可直接在原地修改，代码块支持词法高亮，表格提供格内编辑；macOS 按 `⌘/`、Linux 按 `Ctrl+/` 在实时预览和源码模式之间切换。
- macOS 和 Linux 可打开和编辑伴随文本与配置文件（`.txt`、`.yaml`、`.yml`、`.toml`、`.json`、`.csv`、`.tsv`），双态均为等宽排版，YAML、TOML 和 JSON 支持词法高亮；快速打开和全文搜索收录这些文件，知识图谱只保留笔记和图表。
- 编辑支持 `[[` 双链补全和列表续写；重命名笔记或文件夹时自动更新库内双链；保存走原子替换，保留文件元数据；设置窗口与 `~/.config/hortus/config.toml` 双向同步，不覆盖手动注释。

## 内容内嵌

- `![[笔记]]`、`![[笔记#章节]]`、`![[笔记|别名]]`、独立图 `![[diagram.mmd]]` 在阅读视图直接显示为原生嵌入卡片。
- 卡片内部保留完整 Markdown、公式、图片、Mermaid 交互、嵌套链接。
- 内置循环检测，自动限制 3 层嵌套上限。

## 知识图谱

- 阅读视图直接点击 `[[双链]]`（支持标题锚点）、`#标签`。
- **反链**列出全部引用来源（含嵌入、Mermaid 节点双链）；**标签**按层级筛选 `#标签`。
- **大纲**随滚动高亮当前标题；快速打开（`⌘P` / `Ctrl+P`）按标题路径秒开；**搜索**（`⇧⌘F` / `Ctrl+Shift+F`）实时检索全文。

## 原生 Mermaid 图表

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/flowchart-dark.png">
  <img alt="Hortus 原生渲染 Mermaid 流程图，展示正交折线、菱形判断、边标签" src="docs/images/flowchart-light.png" width="800">
</picture>

Hortus 用 Rust 为 22 类原生 Mermaid 图型排版，四端与命令行共用同一套布局。

- **基础图型**包括 `mindmap`、`flowchart`、`sequenceDiagram`、`stateDiagram`、`classDiagram` 和 `erDiagram`。
- **数据图**包括 `pie`、`quadrantChart`、`xychart-beta`、`radar-beta`、`sankey-beta`、`treemap-beta` 和 `packet-beta`。
- **计划图**包括 `timeline`、`gantt`、`gitGraph`、`journey` 和 `kanban`。
- **系统图**包括 `block-beta`、`requirementDiagram`、`architecture-beta` 和 C4 系列（`C4Context`、`C4Container`、`C4Component`、`C4Dynamic`、`C4Deployment`）。

思维导图与树形流程图按正文字号分栏，并记住分支的折叠状态。流程图支持最多八层嵌套 `subgraph`、跨子图边界连线，以及 Mermaid v11 的 `@{ shape, label }` 节点形状语法。全部 22 类图型都支持 YAML Frontmatter（`title` 和 `config`）。遇到 `zenuml` 等暂未支持的图型时显示源码。

- 点击节点内的 `[[双链]]` 可跳转，按住 `⌘` 点击可定位源码。专注模式（macOS 上为 `⇧⌘D`）支持 25%–400% 矢量缩放、平移、小地图和节点搜索，macOS 与 Linux 上的悬浮工具栏会自动隐藏。
- 任意图表均可从已排版场景直出 **SVG**、**2× PNG**、**矢量 PDF**。

## 内置终端

- 按 `⌃\``（Linux 为 `Ctrl+\``）在库根目录打开内置终端，自动注入 `HORTUS_VAULT` 并将内置 `hortus` 加入 `PATH`。
- **设置 → Agent** 不执行外部程序即可扫描已安装 CLI（`omp`、`codex`、`claude`、`gemini`、`opencode`、`aider`、`goose`），支持管理多套命名 `[[agent.profiles]]` 及临时**自定义命令**弹窗。
- 按 `⌃⌘L` 发送当前笔记相对路径，按 `⇧⌃⌘L` 将选区经安全 bracketed paste 发到终端，绝不自动按回车执行。

## 快照回滚

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/changes-review-dark.png">
  <img alt="Hortus Changes 面板展示行级改动对比及回滚按钮" src="docs/images/changes-review-light.png" width="800">
</picture>

- 启动独立 Agent 标签前自动拍摄全库快照（支持 APFS / reflink 写时复制，保留附件权限，跳过 `.git`，不跟随符号链接）。
- 快照未完整建立时拒绝启动 Agent。
- 外部改动原地刷新打开中的笔记；**Changes** 面板逐块展示改动、重命名、元数据，校验摘要后按块、单文件或整场会话回滚。

## 命令行

- macOS 在 `Hortus.app` 内置 `Contents/Helpers/hortus`，在 **设置 → Agent** 可一键软链至 `~/.local/bin/hortus`；Releases 另附独立压缩包。
- 离线输出结构化 JSON：`hortus search`、`backlinks`、`links`、`tags`、`outline`、`orphans`、`broken-links`、`mermaid check`、`mermaid render`、`guide`。

## MCP 服务

通过 stdio 接入任意支持 MCP 的 Agent：

```json
{
  "mcpServers": {
    "hortus": {
      "command": "hortus",
      "args": ["mcp", "--vault", "/path/to/your/vault"]
    }
  }
}
```

`hortus mcp` 提供 9 个只读工具（`hortus_search`、`hortus_backlinks`、`hortus_links`、`hortus_tags`、`hortus_outline`、`hortus_orphans`、`hortus_broken_links`、`hortus_mermaid_check`、`hortus_guide`）及 `hortus://guide` 资源，零写盘、零联网。

## 四端原生

四端原生应用支持相同的 22 类 Mermaid 图型。macOS 和 Linux 均支持从阅读视图双击原位编辑、在代码块内实时语法高亮，以及用 `⌘/` 或 `Ctrl+/` 在实时预览和源码模式间切换。两款桌面应用也支持打开和编辑伴随纯文本和配置文件。

- **macOS** 用 AppKit 和 SwiftUI 提供多窗口工作区，支持工具标签停靠。界面跟随系统外观，支持简体中文与英文。
- **Linux** 用 GTK4、libadwaita 和 VTE4 提供桌面工作区，支持标签停靠、Portal 文件对话框和 `fcitx5` 输入法。
- **Android** 用 Jetpack Compose 打开本地同步文件夹，支持阅读、编辑、内嵌和知识导航。应用零 `INTERNET` 权限。
- **iOS / iPadOS** 用 SwiftUI、Core Text 和 Core Graphics 提供本地阅读、编辑、内嵌、LaTeX 公式和直接导出 SVG。

## 实测数据

均基于原创 [CC0 演示库](fixtures/demo-vault/README.md) 测量，每项取五次中位数。

**macOS 1.0.0** — Apple M3 MacBook Air（macOS 27.2.1），测法见 `tools/compare-obsidian.py`：

| 指标 | Hortus 1.0.0（macOS） |
|---|---|
| 安装占用（`du`，含内置 `hortus` CLI） | 22.1 MiB |
| 热启动到显示笔记 | 约 0.9 s（888 ms） |
| 打开 81 节点演示大图内存 | 约 137 MiB |
| 进程数 | 1 个原生进程 |

**Linux 1.0.0** — `x86_64` Linux（NixOS）生产二进制，测法见 `tools/check-linux-release.py`：

| 指标 | Hortus 1.0.0（Linux `x86_64`） |
|---|---|
| 二进制体积（ELF） | 20.0 MiB（`hortus-gtk` 15.4 MiB + `hortus` CLI 4.5 MiB） |
| 冷启动（五次中位数） | 223.7 ms |
| 打开演示库内存 RSS | 278.5 MiB |
| 15 s 静息 CPU 增量 | 0.0% |
| 进程数 / 网络套接字 | 1 个原生进程 / 0 个套接字 |

## 安装

### macOS

需要 **macOS 26.0 或更高版本、Apple 芯片 Mac**。DMG 采用 ad-hoc 签名。

1. 从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载 `Hortus-1.2.0-arm64.dmg`，拖入“应用程序”。
2. 首次打开任选以下方式放行：

**系统设置：** 被系统拦截后点 **完成**，打开 **系统设置 → 隐私安全**，点 **仍要打开**。

**终端：**

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

内置终端访问“文稿”等受保护目录时系统会弹出授权提示；应用更新后按需在系统设置重新授权即可。独立 CLI 包为 `hortus-cli-1.2.0-arm64.tar.gz`。

### Linux

`x86_64` 桌面环境需 **GTK4 ≥ 4.16**、**libadwaita ≥ 1.6**、**VTE4 ≥ 0.76**（Debian 13+、Ubuntu 25.04+、Fedora 42+、NixOS）。

- **Nix flake：** `nix profile add github:groundgrounder/Hortus`
- **从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载安装包：**
  - Debian / Ubuntu — `hortus-linux_1.2.0_amd64.deb`
  - Fedora / RHEL — `hortus-linux-1.2.0-1.x86_64.rpm`
  - 桌面端便携包 — `hortus-linux-1.2.0-x86_64-linux.tar.gz`
  - 独立 CLI 包 — `hortus-cli-1.2.0-x86_64-linux.tar.gz`

### Android

从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载 `Hortus-1.2.0-android-arm64.apk`（Android 10+ / API 29+，`arm64-v8a`）。授权目录访问后即可打开本地笔记库，应用零 `INTERNET` 权限。

### iOS

从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载 `Hortus-1.2.0-ios-arm64-unsigned.ipa`（iOS / iPadOS 18.0+，`arm64`），通过 AltStore、SideStore 或 Sideloadly 用个人 Apple ID 签名安装。

## 架构

共享 Rust 工作区（`crates/`）负责目录监听、文件管理、Markdown、内嵌、链接与标签索引、22 类 Mermaid 图型排版、RaTeX 公式、全文搜索、会话快照、配置与离线 CLI 和 MCP 查询。四个原生应用（`apps/macos/`、`apps/linux/`、`apps/android/`、`apps/ios/`）直接用各自的系统框架绘制，零 WebView。下图由 Hortus 用 `hortus mermaid render` 生成。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-zh-dark.png">
  <img alt="Hortus 的四个原生应用共享同一套 Rust 内核" src="docs/images/architecture-zh-light.png" width="700">
</picture>

<details>
<summary>Mermaid 源码</summary>

```mermaid
flowchart TD
  app[Hortus]
  core[Rust 内核]
  clients[四大原生端]
  app --> core
  app --> clients
  vault[笔记库：扫描、监听、文件管理、原子保存]
  doc[文档：Markdown 语义、完整内嵌]
  links[知识图谱：双链、反链、标签、重命名改链]
  diagram[图引擎：22 类 Mermaid 图型、图内双链、SVG/PNG/PDF 导出]
  math[公式：基于 RaTeX 的原生 LaTeX]
  search[全文搜索、快速打开]
  history[会话历史：快照、diff、回滚]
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

## 路线图

- 超大导图的经典放射或横向视图模式、语义缩放。
- 窄宽度 Mermaid 端口间距细节优化。
- 库级知识图谱浏览、更多离线 CLI / MCP 工作流。

<details>
<summary>持续集成</summary>

CI 在拉取请求、推送 `main`、手动触发时运行。Ubuntu 检查 Rust 格式、Clippy、工作区测试、公式检查器测试。macOS CI 以警告即错误构建应用、运行 Swift 测试、检查公开树。

`.github/workflows/linux-packages.yml` 在 `debian:trixie`（Debian 13）、`fedora:43` 容器中构建 `.deb`、`.rpm`、`.tar.gz` 包，完成真包安装烟测后上传 Artifacts。

</details>

## 许可证

- 本仓库（`crates/`、`apps/`、`tools/`）统一采用 GNU AGPL-3.0-only 许可证（[LICENSE](LICENSE)）。
- `fixtures/vault-sample/` 示例笔记保留原有 CC0 声明；原创[演示库](fixtures/demo-vault/LICENSE.txt)采用 CC0。
- 第三方开源组件、KaTeX 字体（SIL OFL 1.1）许可列于各端 `ThirdPartyNotices.txt`。

贡献按 AGPL-3.0-only 接收，无需签署 CLA。
