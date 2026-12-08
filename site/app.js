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
      doc_title: "Hortus — Native Read-First Markdown Knowledge Viewer",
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

      hero_badge: "Native · Shared Rust Core · Zero WebView",
      hero_title: "Read-first Markdown for the AI agent era.",
      hero_subtitle:
        "One shared Rust core powering native apps on macOS, Linux, Android, and iOS—with zero WebView, 22 native Mermaid diagram types, and snapshot-safe agent workflows.",
      hero_cta_download: "Download Hortus",
      hero_cta_download_os: "Download for {os}",
      hero_cta_github: "View on GitHub",
      hero_meta: "AGPL-3.0-only · Zero WebView · Offline-first",
      hero_tabs_aria: "Workspace views",
      hero_tab_reading: "Reading View",
      hero_tab_editing: "Live Preview Editing",
      hero_hint: "Double-click any element or press ⌘E / Ctrl+E to edit in place.",

      alt_hero_reading_light:
        "Hortus reading view in light appearance showing callouts, an aligned table, a syntax-highlighted code block, LaTeX math, and companion files in the folder tree",
      alt_hero_reading_dark:
        "Hortus reading view in dark appearance showing callouts, an aligned table, a syntax-highlighted code block, LaTeX math, and companion files in the folder tree",
      alt_hero_editing_light:
        "Hortus Live Preview editing in light appearance with source expanded at the cursor while callouts, tables, and code blocks render in place",
      alt_hero_editing_dark:
        "Hortus Live Preview editing in dark appearance with source expanded at the cursor while callouts, tables, and code blocks render in place",

      why_eyebrow: "Why Hortus",
      why_title: "Built for reading, verifying, and thinking clearly.",
      why_lead:
        "When AI agents draft and reorganize your notes, most of your time shifts to reading, checking changes, and keeping large diagrams legible. Hortus starts in a calm reading view and keeps native editing one keystroke away.",
      pillar1_title: "Read-first, edit in place",
      pillar1_body:
        "Notes open in a centered, distraction-free reading column. Double-click any element or press ⌘E / Ctrl+E for zero-jump Live Preview editing, in-place code and table editing, or ⌘/ / Ctrl+/ for Typora-style Source Mode.",
      pillar2_title: "Folder-pure & companion files",
      pillar2_body:
        "Your folder holds only your files—Hortus never writes app state, caches, or hidden config into it. Beyond .md and .mmd, open and edit companion .yaml, .toml, .json, .txt, .csv, and .tsv files natively.",
      pillar3_title: "One Rust core, zero WebView",
      pillar3_body:
        "Parsing, full-text indexing, knowledge graph, 22 Mermaid layouts, RaTeX math typesetting, and snapshot rollback run in one shared Rust core. Native AppKit, GTK4, Jetpack Compose, and SwiftUI interfaces draw directly with zero browser overhead.",
      pillar4_title: "Knowledge graph & live embeds",
      pillar4_body:
        "Follow [[wikilinks]] with heading anchors, render full note and standalone .mmd embed cards inline, track active headings in Outline, filter hierarchical #tags and backlinks, and search English or Chinese notes in milliseconds.",

      cmp_caption: "How Hortus differs from typical write-first note apps",
      cmp_col_aspect: "Workflow",
      cmp_col_typical: "Typical write-first app",
      cmp_row1_k: "Opening a note",
      cmp_row1_a: "Opens directly into an editor",
      cmp_row1_b: "Centered reading view by default; ⌘E / Ctrl+E or double-click enters editing",
      cmp_row2_k: "Running an Agent",
      cmp_row2_a: "External terminal window or third-party plugin",
      cmp_row2_b: "Built-in terminal at folder root, multi-profile launch, bundled hortus CLI",
      cmp_row3_k: "Safety net",
      cmp_row3_a: "Manual Git commits before every run",
      cmp_row3_b: "Mandatory pre-launch full-folder snapshot with block, file, or session rollback",
      cmp_row4_k: "Large Mermaid diagrams",
      cmp_row4_a: "Shrunk to unreadable text or scrolled sideways",
      cmp_row4_b: "22 native diagram types laid out in Rust at readable body text sizes",
      cmp_row5_k: "Folder hygiene",
      cmp_row5_a: "Hidden state and cache directories inside notes",
      cmp_row5_b: "Your files only; Settings live centrally in ~/.config/hortus",

      mermaid_eyebrow: "Mermaid as a First-Class Citizen",
      mermaid_title: "22 native diagram types, readable at any width.",
      mermaid_lead:
        "Every diagram is parsed and laid out in Rust so macOS, Linux, Android, iOS, and the CLI render identical, crisp vector graphics—without shrinking 80-node trees into unreadable thumbnails.",
      slider_title: "Same 81-node tree at 700 px",
      slider_sub:
        "Drag or use ← / → arrow keys to compare Mermaid’s default shrunken layout against Hortus responsive columns.",
      slider_before: "Mermaid default",
      slider_after: "Hortus native columns",
      slider_aria_label: "Compare Mermaid default layout and Hortus responsive layout",
      slider_caption_left: "Source: 81-node CC0 Learning map · 700 px container width",
      slider_caption_right: "Rendered directly by hortus mermaid render",
      alt_compare_before:
        "Mermaid default flowchart layout shrinking an 81-node tree into a narrow unreadable strip at 700 pixels",
      alt_compare_after_light:
        "Hortus responsive column tree layout rendering the same 81-node diagram at legible body text size in light theme",
      alt_compare_after_dark:
        "Hortus responsive column tree layout rendering the same 81-node diagram at legible body text size in dark theme",

      gallery_title: "Native vector output from the Rust layout engine",
      gallery_tabs_aria: "Mermaid diagram gallery",
      diag_tab_flowchart: "Flowchart",
      diag_tab_sequence: "Sequence",
      diag_tab_gantt: "Gantt",
      diag_tab_architecture: "Architecture",
      diag_cap_flowchart:
        "Nested subgraphs, orthogonal routing, and Mermaid v11 @{ shape } syntax rendered straight to SVG.",
      diag_cap_sequence:
        "Sequence diagrams with activation bars, alt/loop fragment badges, and autonumbered calls.",
      diag_cap_gantt:
        "Gantt schedules with milestones, active bars, and harmonized OKLCH accents.",
      diag_cap_architecture:
        "architecture-beta groups, typed service icons, and directional edge ports laid out natively.",
      alt_diag_flowchart: "Native Mermaid flowchart with nested subgraphs and Mermaid v11 node shapes",
      alt_diag_sequence: "Native Mermaid sequence diagram with alt and loop fragments",
      alt_diag_gantt: "Native Mermaid Gantt schedule diagram with milestones and sections",
      alt_diag_architecture: "Native Mermaid architecture-beta diagram showing Rust core and native clients",

      cat_core: "Core",
      cat_data: "Data",
      cat_planning: "Planning",
      cat_system: "Architecture & Spec",
      cat_footnote:
        "Supports up to 8 levels of nested subgraphs, Mermaid v11 @{ shape } extended shapes, YAML frontmatter across all 22 types, Focus Mode (25%–400% vector zoom, minimap, node search), and direct SVG, 2× PNG, or vector PDF export.",

      agent_eyebrow: "AI Agent Safe Collaboration",
      agent_title: "Let agents edit freely—with a hard safety boundary.",
      agent_lead:
        "Hortus keeps your folder plain and lets any terminal AI agent work at full speed while guaranteeing every run is snapshotted, inspectable, and reversible.",
      step1_title: "Built-in terminal & multi-profile launch",
      step1_body:
        "Open an agent tab directly at your folder root with HORTUS_VAULT and the bundled hortus CLI already in PATH. Manage named profiles or launch a one-off custom command.",
      step2_title: "Mandatory pre-launch full-folder snapshot",
      step2_body:
        "Before an agent process starts, Hortus captures a copy-on-write snapshot (APFS / reflink) stored outside your notes folder. If snapshotting fails, launch is refused.",
      step3_title: "Changes review & verified rollback",
      step3_body:
        "Open notes refresh in place as files change. Inspect every line-level edit in Session Changes and roll back a single block, one file, or the entire session with digest verification.",
      alt_changes_light:
        "Hortus Session Changes panel in light appearance showing line-level additions and removals with Revert Hunk, Revert File, and Roll Back All actions",
      alt_changes_dark:
        "Hortus Session Changes panel in dark appearance showing line-level additions and removals with Revert Hunk, Revert File, and Roll Back All actions",
      changes_caption:
        "Live session review beside the rendered note—every change block can be reverted independently.",
      code_tabs_aria: "CLI and MCP integration examples",
      code_tab_mcp: "MCP Config",
      code_tab_cli: "CLI Queries",
      code_card_foot:
        "hortus mcp exposes 9 read-only tools plus hortus://guide over stdio—zero disk writes, zero network calls.",
      btn_copy: "Copy",
      btn_copied: "Copied",
      copy_nix_aria: "Copy Nix command",
      announce_copied: "Copied to clipboard",

      dl_eyebrow: "Measured & Native",
      dl_title: "Small footprint. Four native platforms.",
      dl_lead:
        "Distributed directly via GitHub Releases and Nix flake—no Electron bundle, no telemetry, no background sync daemon required.",
      bench_title: "Verified footprint & startup",
      bench_note: "Measured on Hortus 1.0.0 · Original CC0 demo vault · 5-run medians",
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
      mac_desc: "AppKit & SwiftUI multi-window workspace. Ad-hoc signed DMG with bundled hortus CLI inside.",
      mac_btn: "Download .dmg",
      mac_cli: "Standalone CLI (.tar.gz)",
      mac_note: "Ad-hoc signed; first launch requires approval—see",
      mac_note_link: "README steps",

      linux_req: "GTK4 / libadwaita / VTE4 · x86_64",
      linux_desc: "Native GNOME desktop app with bundled hortus CLI, Portal file dialogs, and fcitx5 support.",
      linux_btn: "Download .deb",
      linux_cli: "CLI",

      android_req: "Android 10+ · arm64-v8a",
      android_desc: "Jetpack Compose reader & editor for local synced folders, 22 Mermaid types, and zero INTERNET permission.",
      android_btn: "Download .apk",
      android_note: "Signed Release APK. Zero network permissions requested.",

      ios_req: "iOS 18.0+ · arm64",
      ios_desc: "SwiftUI with Core Text & Core Graphics for local folder reading, LaTeX math, embeds, and SVG export.",
      ios_btn: "Download .ipa",
      ios_note: "Unsigned sideloadable IPA via AltStore, SideStore, or Sideloadly.",

      footer_tagline: "Native read-first Markdown knowledge viewer. One Rust core, zero WebView.",
      footer_releases: "Releases",
      footer_issues: "Issues",
    },

    zh: {
      doc_title: "Hortus — 面向 AI Agent 时代的原生只读优先 Markdown 知识阅读器",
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

      hero_badge: "全端原生 · 共享 Rust 内核 · 零 WebView",
      hero_title: "面向 AI Agent 时代的原生只读优先 Markdown 阅读器。",
      hero_subtitle:
        "四端共享同一套 Rust 内核、零 WebView，原生覆盖 macOS、Linux、Android 与 iOS；内置 22 类 Mermaid 原生图型与快照兜底的 Agent 协作闭环。",
      hero_cta_download: "下载 Hortus",
      hero_cta_download_os: "下载 {os} 版",
      hero_cta_github: "查看 GitHub",
      hero_meta: "AGPL-3.0-only · 零 WebView · 离线优先",
      hero_tabs_aria: "工作区视图切换",
      hero_tab_reading: "阅读视图",
      hero_tab_editing: "实时预览编辑",
      hero_hint: "双击任意元素或按 ⌘E / Ctrl+E 零跳动切入原位编辑。",

      alt_hero_reading_light:
        "Hortus 浅色阅读视图，展示精修后的 Callout、列对齐表格、语法高亮代码块、原生 LaTeX 公式与含伴随配置文件的文件树",
      alt_hero_reading_dark:
        "Hortus 深色阅读视图，展示精修后的 Callout、列对齐表格、语法高亮代码块、原生 LaTeX 公式与含伴随配置文件的文件树",
      alt_hero_editing_light:
        "Hortus 浅色实时预览编辑态，光标所在行展开源码，Callout、表格与代码块保持原位渲染",
      alt_hero_editing_dark:
        "Hortus 深色实时预览编辑态，光标所在行展开源码，Callout、表格与代码块保持原位渲染",

      why_eyebrow: "为什么是 Hortus",
      why_title: "为阅读、核对与清晰思考而设计。",
      why_lead:
        "当越来越多笔记由 AI Agent 起草与整理，人的大部分时间花在阅读、审阅改动与看清大图上。Hortus 默认打开安静的居中阅读视图，需要修改时一键切入原生编辑。",
      pillar1_title: "只读优先，原位编辑",
      pillar1_body:
        "打开笔记默认进入居中列宽阅读视图，隐藏繁杂标记符。双击任意元素或按 ⌘E / Ctrl+E 零跳动切入实时预览编辑，支持原位代码与表格编辑，以及 ⌘/ / Ctrl+/ 类 Typora 源码模式。",
      pillar2_title: "文件夹纯净，兼容伴随文件",
      pillar2_body:
        "你的文件夹里只存你的文件，应用绝不写入状态、缓存或隐藏配置。除 .md 与 .mmd 外，原生可读可改常见伴随文本与配置（.yaml / .toml / .json / .txt / .csv / .tsv）。",
      pillar3_title: "一套 Rust 内核，零 WebView",
      pillar3_body:
        "解析、全文检索、知识图谱、22 类 Mermaid 排版、RaTeX 公式与快照回滚全部运行在同一套 Rust 内核中；AppKit、GTK4、Jetpack Compose 与 SwiftUI 直接原生绘制，无浏览器内核拖累。",
      pillar4_title: "知识图谱与完整内嵌",
      pillar4_body:
        "支持带标题锚点的 [[双链]]、完整笔记与独立 .mmd 嵌入卡片、大纲随滚动高亮、层级 #标签 与反链面板、快速打开以及毫秒级中英文全文检索。",

      cmp_caption: "Hortus 与常见写优先笔记软件的核心区别",
      cmp_col_aspect: "使用场景",
      cmp_col_typical: "常见写优先软件",
      cmp_row1_k: "打开笔记",
      cmp_row1_a: "直接进入编辑器",
      cmp_row1_b: "默认居中只读阅读；按 ⌘E / Ctrl+E 或双击零跳动进入原位编辑",
      cmp_row2_k: "运行 Agent",
      cmp_row2_a: "外开终端窗口或依赖第三方插件",
      cmp_row2_b: "文件夹根目录内置终端、多配置档启动，自动注入内置 hortus CLI",
      cmp_row3_k: "改动兜底",
      cmp_row3_a: "每次运行前手动 Git 提交",
      cmp_row3_b: "启动前强制全文件夹快照，支持按单处改动、单文件或整场会话回滚",
      cmp_row4_k: "大幅 Mermaid 图",
      cmp_row4_a: "整体缩成无法辨认的小字或横向滚动",
      cmp_row4_b: "Rust 原生排版 22 类图型，始终保持正文字号清晰可读",
      cmp_row5_k: "文件夹卫生",
      cmp_row5_a: "在笔记目录内写入隐藏状态与缓存",
      cmp_row5_b: "只留用户文件；设置集中存放在 ~/.config/hortus",

      mermaid_eyebrow: "Mermaid 一等公民",
      mermaid_title: "22 类原生图型，任意宽度清晰可读。",
      mermaid_lead:
        "全部图型在 Rust 内核完成解析与排版，确保 macOS、Linux、Android、iOS 与命令行绘制结果完全一致，不再把 80 节点大图缩成看不清的缩略图。",
      slider_title: "同一张 81 节点树形图（700 px 宽）",
      slider_sub:
        "左右拖动滑块或按 ← / → 方向键，直观对比 Mermaid 默认缩字布局与 Hortus 响应式分栏排版。",
      slider_before: "Mermaid 默认布局",
      slider_after: "Hortus 原生分栏",
      slider_aria_label: "对比 Mermaid 默认布局与 Hortus 响应式分栏布局",
      slider_caption_left: "来源：81 节点 CC0 演示导图 · 700 px 容器宽度",
      slider_caption_right: "由 hortus mermaid render 直接生成矢量图",
      alt_compare_before: "Mermaid 默认流程图在 700 像素宽度下把 81 节点树形图缩成难以阅读的细条",
      alt_compare_after_light: "Hortus 浅色响应式分栏将同一张 81 节点图按正文字号清晰排版",
      alt_compare_after_dark: "Hortus 深色响应式分栏将同一张 81 节点图按正文字号清晰排版",

      gallery_title: "Rust 排版引擎直出原生矢量图",
      gallery_tabs_aria: "Mermaid 图型画廊",
      diag_tab_flowchart: "流程图 Flowchart",
      diag_tab_sequence: "时序图 Sequence",
      diag_tab_gantt: "甘特图 Gantt",
      diag_tab_architecture: "架构图 Architecture",
      diag_cap_flowchart: "支持多层嵌套 subgraph、正交避让连线与 Mermaid v11 @{ shape } 扩展形状。",
      diag_cap_sequence: "支持激活条、alt / loop 分组角标与自动编号调用。",
      diag_cap_gantt: "支持里程碑、活跃任务条与低饱和 OKLCH 协调配色。",
      diag_cap_architecture: "原生排布 architecture-beta 分组、服务图标与定向连线端口。",
      alt_diag_flowchart: "Hortus 原生渲染的多层嵌套子图流程图",
      alt_diag_sequence: "Hortus 原生渲染的含 alt 与 loop 分组时序图",
      alt_diag_gantt: "Hortus 原生渲染的含里程碑甘特图",
      alt_diag_architecture: "Hortus 原生渲染的共享 Rust 内核架构图",

      cat_core: "基础图型",
      cat_data: "数据图型",
      cat_planning: "计划图型",
      cat_system: "架构与规范",
      cat_footnote:
        "支持最高 8 层嵌套 subgraph、Mermaid v11 @{ shape } 扩展形状、全 22 类图型 YAML Frontmatter、专注模式（25%–400% 矢量缩放、小地图、节点搜索）及 SVG / 2× PNG / 矢量 PDF 直出。",

      agent_eyebrow: "AI Agent 安全协作闭环",
      agent_title: "让 Agent 自由改写，但守住安全底线。",
      agent_lead:
        "不侵入你的文件夹，也不束缚终端里的任何 AI Agent——每次启动前强制建立快照，结束后逐处审阅并可校验回滚。",
      step1_title: "内置终端与多配置档启动",
      step1_body:
        "在文件夹根目录一键打开 Agent 标签页，自动注入 HORTUS_VAULT 与内置 hortus CLI；支持在设置中管理多套命名配置档或临时自定义命令。",
      step2_title: "启动前强制全文件夹快照",
      step2_body:
        "Agent 进程启动前自动采用 APFS / reflink 写时复制拍下全文件夹快照并存于笔记目录外；快照失败直接拒绝启动，绝不静默降级。",
      step3_title: "改动审阅与精准回滚",
      step3_body:
        "外部改动原地刷新打开中的笔记；在「本次会话改动」面板查看行级增删，并按单处改动、单文件或整场会话校验摘要后安全回滚。",
      alt_changes_light:
        "Hortus 浅色本次会话改动审阅界面，展示行级增删高亮及单处、单文件、整场会话回滚按钮",
      alt_changes_dark:
        "Hortus 深色本次会话改动审阅界面，展示行级增删高亮及单处、单文件、整场会话回滚按钮",
      changes_caption: "在渲染好的笔记旁实时审阅改动——每一处改动块均可独立回滚。",
      code_tabs_aria: "CLI 与 MCP 只读集成示例",
      code_tab_mcp: "MCP 配置",
      code_tab_cli: "CLI 查询",
      code_card_foot:
        "hortus mcp 通过 stdio 提供 9 个只读工具与 hortus://guide 资源——零写盘、零联网。",
      btn_copy: "复制",
      btn_copied: "已复制",
      copy_nix_aria: "复制 Nix 运行命令",
      announce_copied: "已复制到剪贴板",

      dl_eyebrow: "实测克制 · 四端原生",
      dl_title: "轻量克制，四端原生覆盖。",
      dl_lead:
        "通过 GitHub Releases 与 Nix flake 直接分发——没有 Electron 运行时、没有统计埋点，也无需后台同步守护进程。",
      bench_title: "实测体积与启动表现",
      bench_note: "测得版本：Hortus 1.0.0 · 原创 CC0 演示库 · 五次测量中位数",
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

      dl_latest_label: "最新正式版",
      dl_all_releases: "查看全部发布包与 SHA-256 校验 →",
      rec_badge: "当前平台推荐",
      mac_req: "macOS 26.0+ · Apple 芯片",
      mac_desc: "AppKit 与 SwiftUI 多窗口工作区，ad-hoc 签名 .dmg，内置 hortus CLI。",
      mac_btn: "下载 .dmg",
      mac_cli: "独立 CLI（.tar.gz）",
      mac_note: "采用 ad-hoc 签名，首次打开需系统放行，步骤见",
      mac_note_link: "README 说明",

      linux_req: "GTK4 / libadwaita / VTE4 · x86_64",
      linux_desc: "原生 GNOME 桌面体验，内置 hortus CLI、Portal 文件对话框与 fcitx5 输入法支持。",
      linux_btn: "下载 .deb",
      linux_cli: "独立 CLI",

      android_req: "Android 10+ · arm64-v8a",
      android_desc: "Jetpack Compose 本地同步文件夹阅读与编辑，支持 22 类 Mermaid 图型，零 INTERNET 权限。",
      android_btn: "下载 .apk",
      android_note: "官方签名 Release APK，零网络权限。",

      ios_req: "iOS 18.0+ · arm64",
      ios_desc: "SwiftUI + Core Text / Core Graphics，本地目录阅读、LaTeX 公式、内嵌卡片与 SVG 直出。",
      ios_btn: "下载 .ipa",
      ios_note: "未签名侧载包，可通过 AltStore、SideStore 或 Sideloadly 签名安装。",

      footer_tagline: "原生只读优先 Markdown 知识阅读器。共享一套 Rust 内核，零 WebView。",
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
      // Offline or API rate-limited: keep valid static v1.1.1 / releases/latest links silently.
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
