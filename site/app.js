/* Hortus Product Homepage — Zero-dependency vanilla JS */
(() => {
  "use strict";

  const THEME_STORAGE_KEY = "hortus-color-scheme";
  const LANG_STORAGE_KEY = "hortus-lang";
  const RELEASES_API = "https://api.github.com/repos/groundgrounder/Hortus/releases/latest";

  /* -------------------------------------------------------------------------
   * 1. Bilingual dictionary (EN / 简体中文)
   * Copy follows design-spec.md §2/§10: restrained, natural, concise;
   * unified terms: Folder/文件夹, Agent, Settings/设置.
   * ---------------------------------------------------------------------- */
  const I18N = {
    en: {
      doc_title: "Hortus — Markdown app for reading, editing, diagrams, and AI agents",
      skip_link: "Skip to main content",
      nav_label: "Primary",
      nav_features: "Features",
      nav_mermaid: "Mermaid",
      nav_agent: "Agent",
      nav_download: "Download",
      lang_toggle_label: "中文",
      lang_toggle_aria: "Switch language to Simplified Chinese",
      theme_to_dark: "Switch to dark theme",
      theme_to_light: "Switch to light theme",

      hero_badge: "One Rust Core · No WebView · 4 Platforms",
      hero_title: "Markdown for reading, editing, diagrams, and AI agents.",
      hero_subtitle:
        "One Rust core across macOS, Linux, Android, and iOS without a WebView—with 22 Mermaid diagram types, a built-in terminal, and full-vault snapshots.",
      hero_cta_download: "Download Hortus",
      hero_cta_download_os: "Download for {os}",
      hero_cta_github: "View on GitHub",
      hero_meta: "AGPL-3.0-only · No WebView · Offline",
      hero_tabs_aria: "Workspace views",
      hero_tab_reading: "Reading View",
      hero_tab_editing: "Live Preview Editing",
      hero_hint: "Double-click any block or press ⌘E / Ctrl+E to edit in place.",

      alt_hero_reading_light:
        "Hortus reading view in light appearance showing callouts, an aligned table, a code block, LaTeX math, and companion files in the folder tree",
      alt_hero_reading_dark:
        "Hortus reading view in dark appearance showing callouts, an aligned table, a code block, LaTeX math, and companion files in the folder tree",
      alt_hero_editing_light:
        "Hortus Live Preview editing in light appearance with Markdown source expanded at the cursor while callouts, tables, and code blocks render in place",
      alt_hero_editing_dark:
        "Hortus Live Preview editing in dark appearance with Markdown source expanded at the cursor while callouts, tables, and code blocks render in place",

      why_eyebrow: "Why Hortus",
      why_title: "Reading, editing, diagrams, and agents in one app.",
      why_lead:
        "Many Markdown apps bundle a browser engine, shrink large Mermaid diagrams until the text is hard to read, and leave AI agent workflows to external terminals and manual Git commits. Hortus puts them in one app backed by a single Rust core.",
      pillar1_title: "Reading & in-place editing",
      pillar1_body:
        "Notes open in a centered column. Double-click or press ⌘E / Ctrl+E for Live Preview without shifting the page, edit code blocks and tables in place, or press ⌘/ / Ctrl+/ for Source Mode.",
      pillar2_title: "Notes folder & companion files",
      pillar2_body:
        "Your folder holds only your files—settings live in ~/.config/hortus. Beyond .md and .mmd, desktop apps open and edit companion .yaml, .toml, .json, .txt, .csv, and .tsv files.",
      pillar3_title: "One Rust core, no WebView",
      pillar3_body:
        "Parsing, full-text search, link indexing, 22 Mermaid layouts, RaTeX math, and snapshots run in one Rust core. AppKit, GTK4, Jetpack Compose, and SwiftUI draw directly without a browser engine.",
      pillar4_title: "Knowledge graph & embeds",
      pillar4_body:
        "Follow [[wikilinks]] with heading anchors, render note and standalone .mmd embeds inline, track active headings in Outline, filter hierarchical #tags and backlinks, and run live full-text search.",

      cmp_caption: "How Hortus compares with typical web-based note apps",
      cmp_col_aspect: "Workflow",
      cmp_col_typical: "Typical web / Electron note app",
      cmp_row1_k: "Reading & editing",
      cmp_row1_a: "Editor-only or browser-rendered preview",
      cmp_row1_b:
        "Centered reading view by default; double-click or press ⌘E / Ctrl+E for Live Preview, code and table editing, or ⌘/ / Ctrl+/ for Source Mode",
      cmp_row2_k: "Running an agent",
      cmp_row2_a: "External window or plugin",
      cmp_row2_b: "Built-in terminal tabs at the vault root, multi-profile launch, bundled hortus CLI, and read-only MCP",
      cmp_row3_k: "Safety net",
      cmp_row3_a: "Manual Git commits",
      cmp_row3_b: "Full-vault snapshot before launch; review diffs and roll back by hunk, file, or session",
      cmp_row4_k: "Large Mermaid diagrams",
      cmp_row4_a: "Shrunk down or scrolled sideways",
      cmp_row4_b: "22 Mermaid diagram types laid out in Rust; large trees wrap into columns at body text size",
      cmp_row5_k: "Notes folder",
      cmp_row5_a: "Mixed with app state",
      cmp_row5_b: "Holds only your files; settings live in ~/.config/hortus",

      mermaid_eyebrow: "Mermaid Diagrams",
      mermaid_title: "22 Mermaid diagram types, laid out in Rust.",
      mermaid_lead:
        "All four apps and the CLI share one layout engine. Mindmaps and tree-shaped flowcharts wrap into columns at body text size instead of shrinking into unreadable strips.",
      slider_title: "Same 81-node tree at 700 px",
      slider_sub:
        "Drag or use ← / → keys to compare Mermaid’s default layout against Hortus columns.",
      slider_before: "Mermaid default",
      slider_after: "Hortus columns",
      slider_aria_label: "Compare Mermaid default layout and Hortus column layout",
      slider_caption_left: "Source: 81-node CC0 Learning map · 700 px width",
      slider_caption_right: "Rendered by hortus mermaid render",
      alt_compare_before_light:
        "Mermaid default flowchart layout shrinking an 81-node tree into a narrow unreadable strip at 700 pixels in light theme",
      alt_compare_before_dark:
        "Mermaid default flowchart layout shrinking an 81-node tree into a narrow unreadable strip at 700 pixels in dark theme",
      alt_compare_after_light:
        "Hortus column tree layout rendering the same 81-node diagram at body text size in light theme",
      alt_compare_after_dark:
        "Hortus column tree layout rendering the same 81-node diagram at body text size in dark theme",

      gallery_title: "Vector output from the Rust layout engine",
      gallery_tabs_aria: "Mermaid diagram gallery",
      diag_tab_flowchart: "Flowchart",
      diag_tab_sequence: "Sequence",
      diag_tab_gantt: "Gantt",
      diag_tab_architecture: "Architecture",
      diag_cap_flowchart:
        "Nested subgraphs, orthogonal routing, and Mermaid v11 @{ shape } syntax rendered to SVG.",
      diag_cap_sequence:
        "Sequence diagrams with activation bars, alt/loop fragments, and autonumbered calls.",
      diag_cap_gantt:
        "Gantt schedules with milestones, sections, and active bars.",
      diag_cap_architecture:
        "architecture-beta groups, service icons, and directional edge ports.",
      alt_diag_flowchart: "Mermaid flowchart with nested subgraphs and Mermaid v11 node shapes",
      alt_diag_sequence: "Mermaid sequence diagram with alt and loop fragments",
      alt_diag_gantt: "Mermaid Gantt schedule diagram with milestones and sections",
      alt_diag_architecture: "Mermaid architecture-beta diagram showing Rust core and four apps",

      cat_core: "Core",
      cat_data: "Data",
      cat_planning: "Planning",
      cat_system: "Architecture & Spec",
      cat_footnote:
        "Supports up to 8 levels of nested subgraphs, Mermaid v11 @{ shape } syntax, YAML frontmatter across all 22 types, Focus Mode (25%–400% zoom, minimap, node search), and SVG, 2× PNG, or vector PDF export.",

      agent_eyebrow: "AI Agent Workflows",
      agent_title: "Built-in terminal with snapshot rollback.",
      agent_lead:
        "Run terminal AI agents directly at your vault root. Hortus snapshots the folder before launch so every edit can be inspected and reversed.",
      step1_title: "Built-in terminal & agent profiles",
      step1_body:
        "Press ⌃` / Ctrl+` to open a terminal at the vault root with HORTUS_VAULT set and bundled hortus in PATH. Manage named profiles or run a custom command.",
      step2_title: "Full-vault snapshot before launch",
      step2_body:
        "Before an agent starts, Hortus takes a copy-on-write snapshot (APFS / reflink) outside your notes folder. If snapshotting fails, the agent does not launch.",
      step3_title: "Diff review & hunk rollback",
      step3_body:
        "External edits refresh open notes in place. Inspect line-level diffs in Changes and roll back a hunk, file, or full session with digest checks.",
      alt_changes_light:
        "Hortus Changes panel in light appearance showing line-level additions and removals with Revert Hunk, Revert File, and Roll Back All controls",
      alt_changes_dark:
        "Hortus Changes panel in dark appearance showing line-level additions and removals with Revert Hunk, Revert File, and Roll Back All controls",
      changes_caption:
        "Changes panel beside the rendered note—each hunk can be reverted on its own.",
      code_tabs_aria: "CLI and MCP integration examples",
      code_tab_mcp: "MCP Config",
      code_tab_cli: "CLI Queries",
      code_card_foot:
        "hortus mcp exposes 9 read-only tools plus hortus://guide over stdio, with zero disk writes or network calls.",
      btn_copy: "Copy",
      btn_copied: "Copied",
      copy_nix_aria: "Copy Nix command",
      announce_copied: "Copied to clipboard",

      dl_eyebrow: "Performance & Download",
      dl_title: "Four platforms, one Rust core.",
      dl_lead:
        "Distributed via GitHub Releases and Nix flake—no bundled browser engine, no telemetry, no sync daemon.",
      bench_title: "Measured footprint & startup",
      bench_note: "Measured on Hortus 1.0.0 · CC0 demo vault · 5-run medians",
      bench_mac_label: "macOS (Apple M3 MacBook Air)",
      bench_mac_size: "Installed (incl. CLI)",
      bench_mac_ram: "RAM (81-node map)",
      bench_mac_proc: "Processes",
      bench_1_native: "1 native",
      bench_linux_label: "Linux (NixOS x86_64)",
      bench_linux_size: "ELF (GUI + CLI)",
      bench_linux_cold: "Cold launch",
      bench_linux_cpu: "15 s idle CPU",
      bench_linux_net: "Network sockets",

      dl_latest_label: "Latest release",
      dl_all_releases: "All release assets & SHA-256 digests →",
      rec_badge: "Recommended",
      mac_req: "macOS 26.0+ · Apple Silicon",
      mac_desc: "AppKit and SwiftUI multi-window workspace. Ad-hoc signed DMG with bundled hortus CLI.",
      mac_btn: "Download .dmg",
      mac_cli: "Standalone CLI (.tar.gz)",
      mac_note: "Ad-hoc signed; first launch requires approval—see",
      mac_note_link: "README steps",

      linux_req: "GTK4 / libadwaita / VTE4 · x86_64",
      linux_desc: "GTK4, libadwaita, and VTE4 desktop app with bundled hortus CLI, Portal dialogs, and fcitx5 input.",
      linux_btn: "Download .deb",
      linux_cli: "CLI",

      android_req: "Android 10+ · arm64-v8a",
      android_desc: "Jetpack Compose app for local synced folders with 22 Mermaid types and no INTERNET permission.",
      android_btn: "Download .apk",
      android_note: "Signed Release APK. Zero network permissions requested.",

      ios_req: "iOS 18.0+ · arm64",
      ios_desc: "SwiftUI with Core Text and Core Graphics for local reading, editing, embeds, LaTeX math, and SVG export.",
      ios_btn: "Download .ipa",
      ios_note: "Unsigned sideloadable IPA via AltStore, SideStore, or Sideloadly.",

      footer_tagline: "Markdown app for reading, editing, diagrams, and AI agents. One Rust core, no WebView.",
      footer_releases: "Releases",
      footer_issues: "Issues",
    },

    zh: {
      doc_title: "Hortus — 兼顾阅读、编辑、Mermaid 图表与 AI Agent 的 Markdown 应用",
      skip_link: "跳至主要内容",
      nav_label: "主导航",
      nav_features: "特性",
      nav_mermaid: "Mermaid",
      nav_agent: "Agent",
      nav_download: "下载",
      lang_toggle_label: "EN",
      lang_toggle_aria: "切换为英文界面",
      theme_to_dark: "切换至深色主题",
      theme_to_light: "切换至浅色主题",

      hero_badge: "一套 Rust 内核 · 零 WebView · 四端原生",
      hero_title: "阅读、编辑、画图表，和 AI Agent 协作。",
      hero_subtitle:
        "四端共用一套 Rust 内核、不用 WebView，支持 macOS、Linux、Android 与 iOS；内置 22 类 Mermaid 图表、终端与全库快照。",
      hero_cta_download: "下载 Hortus",
      hero_cta_download_os: "下载 {os} 版",
      hero_cta_github: "查看 GitHub",
      hero_meta: "AGPL-3.0-only · 零 WebView · 本地离线",
      hero_tabs_aria: "工作区视图切换",
      hero_tab_reading: "阅读视图",
      hero_tab_editing: "实时预览编辑",
      hero_hint: "双击任意位置或按 ⌘E / Ctrl+E 切入原位编辑。",

      alt_hero_reading_light:
        "Hortus 浅色阅读视图，展示 callout、列对齐表格、代码块、LaTeX 公式与含伴随配置文件的文件树",
      alt_hero_reading_dark:
        "Hortus 深色阅读视图，展示 callout、列对齐表格、代码块、LaTeX 公式与含伴随配置文件的文件树",
      alt_hero_editing_light:
        "Hortus 浅色实时预览编辑，光标所在行展开源码，callout、表格与代码块在原地渲染",
      alt_hero_editing_dark:
        "Hortus 深色实时预览编辑，光标所在行展开源码，callout、表格与代码块在原地渲染",

      why_eyebrow: "为什么做 Hortus",
      why_title: "笔记、图表与 Agent，放进同一个应用。",
      why_lead:
        "很多 Markdown 软件内置了浏览器引擎，画大幅 Mermaid 图时会缩成小字或只能横滚，接入 AI Agent 时也只能外开终端、手动用 Git 备份。Hortus 共用一套 Rust 内核，把阅读、编辑、图表、终端和快照做进同一个应用里。",
      pillar1_title: "阅读与原位编辑",
      pillar1_body:
        "笔记默认排在居中列宽里，隐藏标记符和注释。双击或按 ⌘E / Ctrl+E 切入实时预览且画面不跳动，支持代码块和表格原地修改，按 ⌘/ / Ctrl+/ 切到源码模式。",
      pillar2_title: "目录只放笔记，兼容伴随文件",
      pillar2_body:
        "你的目录里只存你自己的文件，设置统一放在 ~/.config/hortus。除 .md 与 .mmd 外，桌面端可直接打开和编辑 .yaml、.toml、.json、.txt、.csv 和 .tsv 文件。",
      pillar3_title: "一套 Rust 内核，不用 WebView",
      pillar3_body:
        "解析、全文搜索、双链索引、22 类 Mermaid 排版、RaTeX 公式和快照回滚都在同一套 Rust 内核里完成；四端分别用 AppKit、GTK4、Jetpack Compose 和 SwiftUI 绘制。",
      pillar4_title: "知识图谱与内容内嵌",
      pillar4_body:
        "点击带标题锚点的 [[双链]]，在文中直接展开笔记和独立 .mmd 嵌入卡片；侧栏提供随滚动高亮的大纲、层级 #标签、反链面板，以及快速打开和全文搜索。",

      cmp_caption: "Hortus 与常见 Web / Electron 笔记软件的对比",
      cmp_col_aspect: "对比项",
      cmp_col_typical: "常见 Web / Electron 笔记软件",
      cmp_row1_k: "阅读与编辑",
      cmp_row1_a: "纯编辑框或浏览器预览",
      cmp_row1_b: "默认居中阅读；双击或按 ⌘E / Ctrl+E 切入实时预览、代码块和表格编辑，按 ⌘/ / Ctrl+/ 切到源码模式",
      cmp_row2_k: "运行 Agent",
      cmp_row2_a: "外开终端或装插件",
      cmp_row2_b: "根目录内置终端、多配置档启动、自带 hortus CLI 与只读 MCP",
      cmp_row3_k: "改动兜底",
      cmp_row3_a: "手动 Git 提交",
      cmp_row3_b: "启动前拍全库快照；支持按块、单文件或整场回滚",
      cmp_row4_k: "大幅 Mermaid 图",
      cmp_row4_a: "整体缩成小字或横滚",
      cmp_row4_b: "22 类 Mermaid 图型，Rust 排版，大图按正文字号分栏",
      cmp_row5_k: "笔记目录",
      cmp_row5_a: "混入应用状态配置",
      cmp_row5_b: "只放用户文件；设置存在 ~/.config/hortus",

      mermaid_eyebrow: "Mermaid 图表",
      mermaid_title: "22 类 Mermaid 图型，Rust 统一排版。",
      mermaid_lead:
        "四端应用与命令行共用一套排版引擎。思维导图和树形流程图按正文字号自动分栏，不再把 80 节点大图缩成看不清的细条。",
      slider_title: "同一张 81 节点树形图（700 px 宽）",
      slider_sub:
        "拖动滑块或按 ← / → 方向键，对比 Mermaid 默认布局与 Hortus 分栏排版。",
      slider_before: "Mermaid 默认布局",
      slider_after: "Hortus 分栏排版",
      slider_aria_label: "对比 Mermaid 默认布局与 Hortus 分栏排版",
      slider_caption_left: "来源：81 节点 CC0 演示导图 · 700 px 宽度",
      slider_caption_right: "由 hortus mermaid render 生成",
      alt_compare_before_light: "Mermaid 默认流程图在浅色下把 81 节点树形图缩成 700 像素细条",
      alt_compare_before_dark: "Mermaid 默认流程图在深色下把 81 节点树形图缩成 700 像素细条",
      alt_compare_after_light: "Hortus 浅色分栏将同一张 81 节点图按正文字号排版",
      alt_compare_after_dark: "Hortus 深色分栏将同一张 81 节点图按正文字号排版",

      gallery_title: "Rust 引擎输出的矢量图表",
      gallery_tabs_aria: "Mermaid 图型画廊",
      diag_tab_flowchart: "流程图",
      diag_tab_sequence: "时序图",
      diag_tab_gantt: "甘特图",
      diag_tab_architecture: "架构图",
      diag_cap_flowchart: "多层嵌套 subgraph、正交连线与 Mermaid v11 @{ shape } 节点形状，直接导出 SVG。",
      diag_cap_sequence: "包含激活条、alt / loop 分组与自动编号的时序图。",
      diag_cap_gantt: "包含里程碑、分组与进行中任务条的甘特图。",
      diag_cap_architecture: "architecture-beta 分组、服务图标与定向连线端口。",
      alt_diag_flowchart: "Hortus 渲染的多层嵌套子图流程图",
      alt_diag_sequence: "Hortus 渲染的含 alt 与 loop 分组时序图",
      alt_diag_gantt: "Hortus 渲染的含里程碑甘特图",
      alt_diag_architecture: "Hortus 渲染的共享 Rust 内核架构图",

      cat_core: "基础图型",
      cat_data: "数据图型",
      cat_planning: "计划图型",
      cat_system: "架构与规范",
      cat_footnote:
        "支持最多 8 层嵌套 subgraph、Mermaid v11 @{ shape } 语法、全部 22 类图型的 YAML Frontmatter、专注模式（25%–400% 缩放、小地图、节点搜索），以及 SVG、2× PNG 和矢量 PDF 导出。",

      agent_eyebrow: "AI Agent 协作",
      agent_title: "内置终端运行 Agent，改动可审可回滚。",
      agent_lead:
        "在笔记库根目录直接运行终端 AI Agent。启动前自动拍全库快照，结束后逐块查看改动，按需回滚。",
      step1_title: "内置终端与多配置档",
      step1_body:
        "按 ⌃` 或 Ctrl+` 在库根目录打开终端，自动设置 HORTUS_VAULT 并将内置 hortus 加入 PATH；支持管理命名配置档或临时自定义命令。",
      step2_title: "启动前拍全库快照",
      step2_body:
        "启动 Agent 前自动用 APFS / reflink 写时复制拍全库快照并存在笔记目录外；快照未建立时拒绝启动。",
      step3_title: "改动审阅与分块回滚",
      step3_body:
        "外部改动原地刷新打开中的笔记；在 Changes 面板查看行级增删，校验摘要后按块、单文件或整场会话回滚。",
      alt_changes_light:
        "Hortus 浅色 Changes 面板，展示行级增删与按块、单文件、整场会话回滚按钮",
      alt_changes_dark:
        "Hortus 深色 Changes 面板，展示行级增删与按块、单文件、整场会话回滚按钮",
      changes_caption: "在笔记旁查看本次会话改动，每一处改动块都可单独回滚。",
      code_tabs_aria: "CLI 与 MCP 只读集成示例",
      code_tab_mcp: "MCP 配置",
      code_tab_cli: "CLI 查询",
      code_card_foot:
        "hortus mcp 通过 stdio 提供 9 个只读工具与 hortus://guide 资源，零写盘、零联网。",
      btn_copy: "复制",
      btn_copied: "已复制",
      copy_nix_aria: "复制 Nix 运行命令",
      announce_copied: "已复制到剪贴板",

      dl_eyebrow: "实测与下载",
      dl_title: "四端原生，直接下载。",
      dl_lead:
        "通过 GitHub Releases 和 Nix flake 分发，不捆绑浏览器引擎，无遥测，无需后台同步服务。",
      bench_title: "实测体积与启动数据",
      bench_note: "测得版本：Hortus 1.0.0 · CC0 演示库 · 五次中位数",
      bench_mac_label: "macOS（Apple M3 MacBook Air）",
      bench_mac_size: "安装占用（含 CLI）",
      bench_mac_ram: "内存（81 节点大图）",
      bench_mac_proc: "进程数",
      bench_1_native: "1 个原生进程",
      bench_linux_label: "Linux（NixOS x86_64）",
      bench_linux_size: "ELF 体积（GUI + CLI）",
      bench_linux_cold: "冷启动中位数",
      bench_linux_cpu: "15 s 静息 CPU",
      bench_linux_net: "网络套接字",

      dl_latest_label: "最新版本",
      dl_all_releases: "全部发布包与 SHA-256 校验 →",
      rec_badge: "当前平台推荐",
      mac_req: "macOS 26.0+ · Apple 芯片",
      mac_desc: "AppKit 与 SwiftUI 多窗口工作区，ad-hoc 签名 DMG，内置 hortus CLI。",
      mac_btn: "下载 .dmg",
      mac_cli: "独立 CLI（.tar.gz）",
      mac_note: "采用 ad-hoc 签名，首次打开需系统放行，步骤见",
      mac_note_link: "README 说明",

      linux_req: "GTK4 / libadwaita / VTE4 · x86_64",
      linux_desc: "GTK4、libadwaita 与 VTE4 桌面应用，内置 hortus CLI、Portal 文件对话框与 fcitx5 输入法。",
      linux_btn: "下载 .deb",
      linux_cli: "独立 CLI",

      android_req: "Android 10+ · arm64-v8a",
      android_desc: "Jetpack Compose 本地同步文件夹读写应用，支持 22 类 Mermaid 图型，零 INTERNET 权限。",
      android_btn: "下载 .apk",
      android_note: "官方签名 Release APK，零网络权限。",

      ios_req: "iOS 18.0+ · arm64",
      ios_desc: "SwiftUI + Core Text / Core Graphics，本地阅读、编辑、内嵌、LaTeX 公式与 SVG 导出。",
      ios_btn: "下载 .ipa",
      ios_note: "未签名侧载包，可通过 AltStore、SideStore 或 Sideloadly 签名安装。",

      footer_tagline: "兼顾阅读、编辑、图表与 AI Agent 的 Markdown 应用。一套 Rust 内核，不用 WebView。",
      footer_releases: "发布记录",
      footer_issues: "问题反馈",
    },
  };

  let currentLang = "en";
  let detectedPlatform = null;

  function t(key) {
    return (I18N[currentLang] && I18N[currentLang][key]) || I18N.en[key] || key;
  }

  function announce(message) {
    const el = document.getElementById("live-announcer");
    if (!el) return;
    el.textContent = "";
    requestAnimationFrame(() => {
      el.textContent = message;
    });
  }

  /* -------------------------------------------------------------------------
   * 2. Language switching (EN default, ?lang=zh|en, localStorage persistence)
   * ---------------------------------------------------------------------- */
  function resolveInitialLang() {
    try {
      const params = new URLSearchParams(location.search);
      const q = params.get("lang");
      if (q === "zh" || q === "en") return q;
      const saved = localStorage.getItem(LANG_STORAGE_KEY);
      if (saved === "zh" || saved === "en") return saved;
    } catch (_) {}
    return "en";
  }

  function applyLanguage(lang, persist) {
    currentLang = lang === "zh" ? "zh" : "en";
    document.documentElement.lang = currentLang === "zh" ? "zh-CN" : "en";
    document.title = t("doc_title");

    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      if (key && I18N[currentLang][key] !== undefined) {
        el.textContent = I18N[currentLang][key];
      }
    });

    document.querySelectorAll("[data-i18n-aria]").forEach((el) => {
      const key = el.getAttribute("data-i18n-aria");
      if (key && I18N[currentLang][key] !== undefined) {
        el.setAttribute("aria-label", I18N[currentLang][key]);
      }
    });

    document.querySelectorAll("[data-i18n-alt]").forEach((el) => {
      const key = el.getAttribute("data-i18n-alt");
      if (key && I18N[currentLang][key] !== undefined) {
        el.setAttribute("alt", I18N[currentLang][key]);
      }
    });

    const toggleLabel = document.getElementById("lang-toggle-label");
    if (toggleLabel) toggleLabel.textContent = t("lang_toggle_label");

    updateHeroCtaForPlatform();

    if (persist) {
      try {
        localStorage.setItem(LANG_STORAGE_KEY, currentLang);
      } catch (_) {}
    }
  }

  function setupLanguageToggle() {
    const btn = document.getElementById("lang-toggle");
    if (!btn) return;
    btn.addEventListener("click", () => {
      const next = currentLang === "en" ? "zh" : "en";
      applyLanguage(next, true);
    });
  }

  /* -------------------------------------------------------------------------
   * 3. Theme toggle (Modern Web Guidance two-state model backed by <meta>)
   * ---------------------------------------------------------------------- */
  function setupThemeToggle() {
    const meta = document.querySelector('meta[name="color-scheme"]');
    const btn = document.getElementById("theme-toggle");
    if (!meta || !btn) return;

    const mql = window.matchMedia("(prefers-color-scheme: dark)");

    function systemScheme() {
      return mql.matches ? "dark" : "light";
    }

    function renderedScheme() {
      if (meta.content === "dark" || meta.content === "light") return meta.content;
      return systemScheme();
    }

    btn.addEventListener("click", () => {
      const target = renderedScheme() === "dark" ? "light" : "dark";
      const sys = systemScheme();
      try {
        if (target === sys) {
          localStorage.removeItem(THEME_STORAGE_KEY);
          meta.content = "light dark";
        } else {
          localStorage.setItem(THEME_STORAGE_KEY, target);
          meta.content = target;
        }
      } catch (_) {
        meta.content = target;
      }
    });

    window.addEventListener("storage", (event) => {
      if (event.key !== THEME_STORAGE_KEY) return;
      if (event.newValue === "light" || event.newValue === "dark") {
        meta.content = event.newValue;
      } else {
        meta.content = "light dark";
      }
    });
  }

  /* -------------------------------------------------------------------------
   * 4. Accessible Tablists (Selection follows focus + Arrow/Home/End keys)
   * ---------------------------------------------------------------------- */
  function setupTablists() {
    document.querySelectorAll('[role="tablist"]').forEach((tablist) => {
      const tabs = Array.from(tablist.querySelectorAll('[role="tab"]'));
      if (!tabs.length) return;

      const panels = tabs.map((tab) =>
        document.querySelector(`[role="tabpanel"][aria-labelledby="${tab.id}"]`)
      );

      function selectTab(index, shouldFocus) {
        tabs.forEach((tab, i) => {
          const active = i === index;
          tab.setAttribute("aria-selected", active ? "true" : "false");
          tab.tabIndex = active ? 0 : -1;
          const panel = panels[i];
          if (panel) panel.hidden = !active;
        });

        const selectedTab = tabs[index];
        if (shouldFocus) selectedTab.focus();
        selectedTab.scrollIntoView({ block: "nearest", inline: "nearest" });

        // Sync copy button target for CLI/MCP code card
        if (tablist.getAttribute("data-tabs") === "agent-code") {
          const copyBtn = document.getElementById("copy-agent-code");
          const activePanel = panels[index];
          if (copyBtn && activePanel) {
            copyBtn.setAttribute("data-copy-target", activePanel.id);
          }
        }
      }

      tabs.forEach((tab, index) => {
        tab.addEventListener("click", () => selectTab(index, false));
        tab.addEventListener("keydown", (event) => {
          let next = null;
          if (event.key === "ArrowRight") next = (index + 1) % tabs.length;
          else if (event.key === "ArrowLeft") next = (index - 1 + tabs.length) % tabs.length;
          else if (event.key === "Home") next = 0;
          else if (event.key === "End") next = tabs.length - 1;
          if (next !== null) {
            event.preventDefault();
            selectTab(next, true);
          }
        });
      });
    });
  }

  /* -------------------------------------------------------------------------
   * 5. Mermaid Before/After Compare Slider (native <input type="range">)
   * ---------------------------------------------------------------------- */
  function setupCompareSlider() {
    const stage = document.getElementById("compare-stage");
    const range = document.getElementById("compare-range");
    if (!stage || !range) return;

    function sync() {
      const pct = `${range.value}%`;
      stage.style.setProperty("--split", pct);
      range.setAttribute("aria-valuetext", pct);
    }

    sync();
    range.addEventListener("input", sync);
    range.addEventListener("change", sync);
  }

  /* -------------------------------------------------------------------------
   * 6. One-click Copy buttons (MCP / CLI / Nix)
   * ---------------------------------------------------------------------- */
  async function writeClipboard(text) {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch (_) {}
    document.body.removeChild(area);
    return ok;
  }

  function setupCopyButtons() {
    document.querySelectorAll(".copy-btn").forEach((btn) => {
      let timer = null;
      btn.addEventListener("click", async () => {
        let text = btn.getAttribute("data-copy-text") || "";
        const targetId = btn.getAttribute("data-copy-target");
        if (targetId) {
          const panel = document.getElementById(targetId);
          const code = panel ? panel.querySelector("code") : null;
          if (code) text = code.textContent || "";
        }
        if (!text) return;

        try {
          await writeClipboard(text);
        } catch (_) {
          return;
        }

        const label = btn.querySelector("span");
        btn.setAttribute("data-copied", "true");
        if (label) label.textContent = t("btn_copied");
        announce(t("announce_copied"));

        clearTimeout(timer);
        timer = setTimeout(() => {
          btn.removeAttribute("data-copied");
          if (label) label.textContent = t("btn_copy");
        }, 1800);
      });
    });
  }

  /* -------------------------------------------------------------------------
   * 7. Lightweight platform detection & GitHub Releases Latest enhancement
   * ---------------------------------------------------------------------- */
  function detectPlatform() {
    const ua = navigator.userAgent || "";
    const plat = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
    if (/Android/i.test(ua)) return { id: "android", label: "Android" };
    if (/iPhone|iPad|iPod/i.test(ua) || (plat === "MacIntel" && navigator.maxTouchPoints > 1)) {
      return { id: "ios", label: "iOS / iPadOS" };
    }
    if (/Mac/i.test(plat) || /Macintosh|Mac OS X/i.test(ua)) return { id: "macos", label: "macOS" };
    if (/Linux/i.test(plat) || /Linux/i.test(ua)) return { id: "linux", label: "Linux" };
    return null;
  }

  function updateHeroCtaForPlatform() {
    const btn = document.getElementById("hero-download-btn");
    if (!btn) return;
    if (detectedPlatform) {
      btn.textContent = t("hero_cta_download_os").replace("{os}", detectedPlatform.label);
    } else {
      btn.textContent = t("hero_cta_download");
    }
  }

  function highlightRecommendedPlatform() {
    detectedPlatform = detectPlatform();
    updateHeroCtaForPlatform();
    if (!detectedPlatform) return;
    const card = document.querySelector(`.platform-card[data-platform="${detectedPlatform.id}"]`);
    if (card) card.setAttribute("data-recommended", "true");
  }

  async function enhanceReleaseLinks() {
    const controller = new AbortController();
    const timeoutId = setTimeout(() => controller.abort(), 4500);
    try {
      const resp = await fetch(RELEASES_API, {
        headers: { Accept: "application/vnd.github+json" },
        signal: controller.signal,
      });
      if (!resp.ok) return;
      const data = await resp.json();
      if (!data || typeof data.tag_name !== "string") return;

      const versionEl = document.getElementById("release-version");
      if (versionEl) versionEl.textContent = data.tag_name;

      const allLink = document.getElementById("all-releases-link");
      if (allLink && typeof data.html_url === "string" && data.html_url.startsWith("https://github.com/")) {
        allLink.href = data.html_url;
      }

      const assets = Array.isArray(data.assets) ? data.assets : [];
      const pick = (re) =>
        assets.find(
          (a) =>
            a &&
            typeof a.name === "string" &&
            typeof a.browser_download_url === "string" &&
            a.browser_download_url.startsWith("https://github.com/") &&
            re.test(a.name)
        );

      const map = [
        ["dl-macos-dmg", /^Hortus-.*-arm64\.dmg$/i],
        ["dl-macos-cli", /^hortus-cli-.*-arm64\.tar\.gz$/i],
        ["dl-linux-deb", /^hortus-linux_.*_amd64\.deb$/i],
        ["dl-linux-rpm", /^hortus-linux-.*\.x86_64\.rpm$/i],
        ["dl-linux-tar", /^hortus-linux-.*-x86_64-linux\.tar\.gz$/i],
        ["dl-linux-cli", /^hortus-cli-.*-x86_64-linux\.tar\.gz$/i],
        ["dl-android-apk", /^Hortus-.*-android-arm64\.apk$/i],
        ["dl-ios-ipa", /^Hortus-.*-ios-.*\.ipa$/i],
      ];

      for (const [id, pattern] of map) {
        const asset = pick(pattern);
        const anchor = document.getElementById(id);
        if (asset && anchor) {
          anchor.href = asset.browser_download_url;
        }
      }
    } catch (_) {
      // Offline or API rate-limited: keep valid static v1.2.0 / releases/latest links silently.
    } finally {
      clearTimeout(timeoutId);
    }
  }

  /* -------------------------------------------------------------------------
   * Bootstrap
   * ---------------------------------------------------------------------- */
  highlightRecommendedPlatform();
  applyLanguage(resolveInitialLang(), false);
  setupLanguageToggle();
  setupThemeToggle();
  setupTablists();
  setupCompareSlider();
  setupCopyButtons();
  enhanceReleaseLinks();
})();
