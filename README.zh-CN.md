<h1>Hortus</h1>
<p><strong><a href="README.md">English</a></strong></p>

Hortus 是一款跨平台原生 Markdown 知识库应用，面向阅读、AI Agent 协作场景，覆盖 **macOS 26.0+**、**Linux（GTK4）**、**Android**、**iOS**。四端共用一套 Rust 内核，零 WebView。

![同一张 81 节点 Mermaid 树形图放进 700 px：左为 Mermaid 默认布局，右为 Hortus 分栏排版](docs/images/mermaid-comparison.png)

[![前往 GitHub Releases 下载](docs/images/download-macos.svg)](https://github.com/groundgrounder/Hortus/releases)

## 为什么做 Hortus

多数笔记软件围绕手写输入设计。当越来越多笔记由 AI Agent 起草、整理，人大部分时间花在阅读、核对改动、看清大图上。Hortus 默认打开阅读视图，在 Agent 启动前自动拍全库快照，需要手动修改时一键切到原生编辑。

| | 常见写优先笔记软件 | Hortus |
|---|---|---|
| 打开笔记 | 直接进编辑器 | 默认进居中阅读视图；`⌘E` / `Ctrl+E` 切编辑 |
| 运行 Agent | 外开终端或装插件 | 库根目录内置终端、多配置档启动、内置 `hortus` CLI |
| 改动兜底 | 手动 Git 提交 | 启动前自动全库快照；支持按块、单文件、整场回滚 |
| 大幅 Mermaid 图 | 整体缩成小字或横滚 | Rust 统一排版 6 大图型，各端正文字号原生绘制 |
| 运行占用 | 自带浏览器内核 | 四端原生界面共享一套 Rust 内核；macOS 占 22.1 MiB、单进程 |
| 笔记目录 | 混入应用状态配置 | 只放用户文件；设置集中存于 `~/.config/hortus` |

## 阅读视图

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
  <img alt="Hortus 阅读视图展示 callout、列对齐表格、代码块、原生 LaTeX 公式" src="docs/images/workspace-reading-light.png" width="800">
</picture>

- 宽屏下正文自动排在居中舒适列宽内，隐藏原始 Markdown 标记符、注释（`<!-- … -->`、`%% … %%`）。
- 标题、列表、可勾选任务、引用、callout、脚注、代码块、列对齐表格、本地图片原生渲染；YAML frontmatter 以紧凑属性行展示。
- 行内（`$…$`）、块级（`$$…$$`）LaTeX 公式由 RaTeX 配合内置 KaTeX 字体原生排版，复制还原 `$` / `$$` 源码，出错原地提示原因。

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

- 6 大主流图型在 Rust 内核统一解析排版，各端原生矢量绘制，零 WebView：
  - **思维导图 / 树形流程图**：超宽时排成均衡多栏并维持正文字号，点击分支可折叠并持久记住。
  - **一般流程图**：正交圆角走线，支持分支、汇合、回路、长链、多根、节点形状、边标签、`classDef`、顶层子图、`~~~` 隐形排序边。
  - **时序图（`sequenceDiagram`）**：角色对象、控制块、便签、激活条、长图底部镜像表头。
  - **状态图（`stateDiagram-v2` / `stateDiagram`）**：起止状态、复合状态、并发区域、fork/join、choice、便签、双向或自环转换。
  - **类图（`classDiagram`）**：三段式 UML 卡片、泛型、构造型、可见性标记、`namespace` 分组、8 类关系及基数。
  - **实体关系图（`erDiagram`）**：三列属性、`PK`/`FK`/`UK` 徽标、完整 Crow's Foot 鸦脚基数、自关联。
- 暂不支持的图型（如 `gantt`、`pie`）保持显示源码。
- 点击节点内 `[[双链]]` 直接跳转；`⌘` 点击定位源码不重排；专注模式（`⇧⌘D`）提供 25%–400% 矢量缩放、平移、小地图、节点搜索。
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

## 原生编辑

- 按 `⌘E` / `Ctrl+E` 进入样式化源码编辑，支持块级实时预览、`[[` 双链补全、列表续写。
- 重命名单篇笔记或整个文件夹自动批量更新库内双链；原子保存完整保留文件元数据。
- 设置窗口双向读写 `~/.config/hortus/config.toml`，完整保留手动注释。

## 四端原生

- **macOS**：AppKit / SwiftUI 多窗口工作区，支持自由停靠工具标签，支持简中、英文并跟随系统深浅外观。
- **Linux**：GTK4 / libadwaita / VTE4 原生桌面工作区，支持自由停靠标签、Portal 文件对话框、`fcitx5` 输入法。
- **Android**：Jetpack Compose 原生应用，直接打开外部同步工具维护的本地目录，支持阅读、编辑、内嵌、知识图谱、6 大 Mermaid 图型，零 `INTERNET` 权限。
- **iOS / iPadOS**：SwiftUI 原生应用，复用 Apple Core Text / Core Graphics 渲染层，支持本地阅读、编辑、内嵌、公式、6 大 Mermaid 图型、SVG 导出。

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

需要 **macOS 26.0 或更高版本、Apple 芯片 Mac**。1.0.0 采用 ad-hoc 签名。

1. 从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载 `Hortus-1.0.0-arm64.dmg`，拖入“应用程序”。
2. 首次打开任选以下方式放行：

**系统设置：** 被系统拦截后点 **完成**，打开 **系统设置 → 隐私安全**，点 **仍要打开**。

**终端：**

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

内置终端访问“文稿”等受保护目录时系统会弹出授权提示；应用更新后按需在系统设置重新授权即可。独立 CLI 包为 `hortus-cli-1.0.0-arm64.tar.gz`。

### Linux

`x86_64` 桌面环境需 **GTK4 ≥ 4.16**、**libadwaita ≥ 1.6**、**VTE4 ≥ 0.76**（Debian 13+、Ubuntu 25.04+、Fedora 42+、NixOS）。

- **Nix flake：** `nix profile add github:groundgrounder/Hortus`
- **从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载安装包：**
  - Debian / Ubuntu：`hortus-linux_1.0.0_amd64.deb`
  - Fedora / RHEL：`hortus-linux-1.0.0-1.x86_64.rpm`
  - 桌面端便携包：`hortus-linux-1.0.0-x86_64-linux.tar.gz`
  - 独立 CLI 包：`hortus-cli-1.0.0-x86_64-linux.tar.gz`

### Android

从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载 `Hortus-1.0.0-android-arm64.apk`（Android 10+ / API 29+，`arm64-v8a`）。授权目录访问后即可打开本地笔记库，应用零 `INTERNET` 权限。

### iOS

从 [Releases](https://github.com/groundgrounder/Hortus/releases) 下载 `Hortus-1.0.0-ios-unsigned.ipa`（iOS / iPadOS 18.0+，`arm64`），通过 AltStore、SideStore 或 Sideloadly 用个人 Apple ID 签名安装。

## 架构

共享 Rust 工作区（`crates/`）负责目录监听、文件管理、Markdown 语义、内嵌、知识图谱、6 大 Mermaid 图型排版、RaTeX 公式、全文搜索、会话快照、配置管理、离线只读 CLI / MCP 服务。四大原生端（`apps/macos/`、`apps/linux/`、`apps/android/`、`apps/ios/`）直接基于各自系统框架绘制，零 WebView。下图由 Hortus 1.0.0 自己用 `hortus mermaid render` 生成。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-zh-dark.png">
  <img alt="Hortus 1.0.0 架构：共享 Rust 内核支撑四大原生客户端" src="docs/images/architecture-zh-light.png" width="700">
</picture>

<details>
<summary>Mermaid 源码</summary>

```mermaid
flowchart TD
  app[Hortus 1.0.0]
  core[Rust 内核]
  clients[四大原生端]
  app --> core
  app --> clients
  vault[笔记库：扫描、监听、文件管理、原子保存]
  doc[文档：Markdown 语义、完整内嵌]
  links[知识图谱：双链、反链、标签、重命名改链]
  diagram[图引擎：6 大 Mermaid 图型、图内双链、导出]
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
