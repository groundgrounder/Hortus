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
      doc_title: "Hortus: Native Markdown app",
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

      hero_badge: "One Rust Core · No WebView · 3 Platforms",
      hero_title: "Native offline Markdown app",
      hero_subtitle:
        "Hortus brings Markdown workspaces, 22 Mermaid diagram types, and a built-in direct API Agent to macOS, Linux, and Android. On macOS and Linux, edit single files, run local ACP and Codex clients, or open the built-in terminal.",
      hero_cta_download: "Download Hortus",
      hero_cta_download_os: "Download for {os}",
      hero_cta_github: "View on GitHub",
      hero_meta: "AGPL-3.0-only · No WebView · Offline",
      hero_tabs_aria: "Workspace views",
      hero_tab_reading: "Reading (macOS)",
      hero_tab_editing: "Editing (macOS)",
      hero_tab_standalone: "Single file (macOS)",
      hero_tab_linux: "Linux (GTK4)",
      hero_hint: "Open a folder workspace or launch any single file directly from the system.",

      alt_hero_reading_light:
        "Hortus macOS reading view in light appearance with edge-to-edge translucent sidebars, single-layer Liquid Glass top bar, callouts, an aligned table, a code block, and LaTeX math",
      alt_hero_reading_dark:
        "Hortus macOS reading view in dark appearance with edge-to-edge translucent sidebars, single-layer Liquid Glass top bar, callouts, an aligned table, a code block, and LaTeX math",
      alt_hero_editing_light:
        "Hortus macOS Live Preview editing in light appearance with Markdown source expanded at the cursor while callouts, tables, and code blocks render in place",
      alt_hero_editing_dark:
        "Hortus macOS Live Preview editing in dark appearance with Markdown source expanded at the cursor while callouts, tables, and code blocks render in place",
      alt_hero_standalone_light:
        "Hortus macOS standalone single-file editing window in light appearance without sidebars or tab bar, showing Live Preview and a native Mermaid flowchart",
      alt_hero_standalone_dark:
        "Hortus macOS standalone single-file editing window in dark appearance without sidebars or tab bar, showing Live Preview and a native Mermaid flowchart",
      alt_hero_linux_light:
        "Hortus Linux GTK4 and libadwaita workspace in light appearance with native Live Preview editing",
      alt_hero_linux_dark:
        "Hortus Linux GTK4 and libadwaita workspace in dark appearance with native Live Preview editing",

      why_eyebrow: "Comparison",
      why_title: "One native workspace",
      why_lead:
        "Typical web or Electron note apps bundle a browser engine, shrink large Mermaid diagrams, and leave Agent workflows to external terminals and manual Git commits. Hortus combines reading, editing, diagram layout, and native Agent conversations in one workspace.",
      pillar1_title: "Live Preview editing",
      pillar1_body:
        "While reading, click </> or use ⌘/ on macOS or Ctrl+/ on Linux to view read-only source. Double-click to edit in place. Use ⌥⌘B on macOS or Ctrl+Alt+B on Linux to show or hide the format toolbar. Body, Code, and Terminal fonts are set independently.",
      pillar2_title: "Single-file mode",
      pillar2_body:
        "Open Markdown folders, existing Obsidian folders (ignoring .obsidian), or individual files directly from Finder or Linux file managers. Desktop apps also edit .txt, .yaml, .yml, .toml, .json, .csv, and .tsv files.",
      pillar3_title: "Single Rust core",
      pillar3_body:
        "Parsing, full-text search, link indexing, 22 Mermaid layouts, RaTeX math, and snapshots run in one Rust core. AppKit, SwiftUI, GTK4, and Jetpack Compose draw directly without a WebView.",
      pillar4_title: "Knowledge graph",
      pillar4_body:
        "Follow [[wikilinks]] with heading anchors, render note and standalone .mmd embeds inline, track active headings in Outline, filter hierarchical #tags and backlinks, and run live full-text search.",

      cmp_caption: "How Hortus compares with typical web or Electron note apps",
      cmp_col_aspect: "Dimension",
      cmp_col_typical: "Typical web or Electron note app",
      cmp_row0_k: "Opening model",
      cmp_row0_a: "Usually requires opening a folder workspace first",
      cmp_row0_b:
        "Folder Mode and single-file editing coexist: open a folder for the full workspace, or open individual files directly from the system",
      cmp_row1_k: "Editing model",
      cmp_row1_a: "Plain editor or browser preview",
      cmp_row1_b:
        "Centered reading view with read-only Source Mode. Double-click or press ⌘E on macOS or Ctrl+E on Linux for in-place editing",
      cmp_row2_k: "Agent workflows",
      cmp_row2_a: "External terminal or plugin",
      cmp_row2_b:
        "Native Agent panel with a built-in direct API Agent on all three platforms; macOS and Linux add local ACP and Codex clients, a built-in terminal, bundled hortus CLI, and read-only MCP",
      cmp_row3_k: "Change recovery",
      cmp_row3_a: "Manual Git commits",
      cmp_row3_b: "Folder snapshot before the first Agent message. Restore by block, file, or session after digest verification",
      cmp_row4_k: "Large Mermaid diagrams",
      cmp_row4_a: "Shrunk down or scrolled sideways",
      cmp_row4_b: "22 Mermaid diagram types laid out in Rust; large trees wrap into columns at body text size",
      cmp_row5_k: "Folder boundary",
      cmp_row5_a: "Mixed with app state",
      cmp_row5_b: "Opens existing Obsidian folders directly (ignoring .obsidian); settings live in ~/.config/hortus",

      mermaid_eyebrow: "Mermaid Diagrams",
      mermaid_title: "22 Mermaid diagram types laid out in Rust",
      mermaid_lead:
        "All three apps and the CLI share one layout engine. Mindmaps and tree-shaped flowcharts wrap into columns at body text size instead of shrinking into unreadable strips.",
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
      alt_diag_architecture: "Mermaid architecture-beta diagram showing Rust core and three apps",

      cat_core: "Core",
      cat_data: "Data",
      cat_planning: "Planning",
      cat_system: "System",
      cat_footnote:
        "Supports up to 8 levels of nested subgraphs, Mermaid v11 @{ shape } syntax, YAML frontmatter across all 22 types, Focus Mode (25%–400% zoom, minimap, node search), and SVG, 2× PNG, or vector PDF export.",

      agent_eyebrow: "AI Agent Workflows",
      agent_title: "Native Agent panel",
      agent_lead:
        "Use the built-in direct API Agent (OpenAI-compatible and Anthropic) on macOS, Linux, and Android, or run locally installed ACP and Codex clients on macOS and Linux. Replies stream as native Markdown, code, math, and Mermaid diagrams. On desktop, the built-in terminal opens separately in the right sidebar.",
      step1_title: "Start a conversation",
      step1_body:
        "Open the Agent panel on macOS (⌘⇧A), Linux (Ctrl+Shift+A), or Android to use the built-in direct API Agent. On macOS and Linux, you can also run an ACP client such as agy or omp, or codex app-server, with read-only MCP connected automatically.",
      step2_title: "Folder snapshot",
      step2_body:
        "Hortus saves a folder snapshot in the app data directory before the first Agent message. It uses APFS or reflink copy-on-write where supported and blocks the message if the snapshot fails.",
      step3_title: "Change restore",
      step3_body:
        "External edits refresh open notes in place. Inspect line-level changes in Changes and restore a block, file, or full session after digest verification.",
      alt_changes_light:
        "Hortus Linux GTK4 Changes panel in light appearance showing line-level additions and removals with block, file, and session restore controls",
      alt_changes_dark:
        "Hortus Linux GTK4 Changes panel in dark appearance showing line-level additions and removals with block, file, and session restore controls",
      changes_caption:
        "Inspect session changes beside the rendered note and restore any block individually (Linux GTK4).",
      code_tabs_aria: "CLI and MCP integration examples",
      code_tab_mcp: "MCP Config",
      code_tab_cli: "CLI Queries",
      code_card_foot:
        "hortus mcp exposes 9 read-only tools plus hortus://guide over stdio, with zero disk writes or network calls.",
      btn_copy: "Copy",
      btn_copied: "Copied",
      copy_nix_aria: "Copy Nix command",
      announce_copied: "Copied to clipboard",

      dl_eyebrow: "Download",
      dl_title: "Three native platforms",
      dl_lead:
        "Distributed via GitHub Releases and Nix flake, with no browser engine, no telemetry, and no background sync daemon.",
      bench_title: "Measured performance",
      bench_note: "CC0 demo folder · 5-run medians (1 MB = 1,000,000 bytes)",
      bench_mac_label: "macOS 1.0.0 (Apple M3 MacBook Air)",
      bench_mac_size: "Installed",
      bench_mac_warm: "Warm launch",
      bench_mac_ram: "81-node map",
      bench_mac_proc: "Processes",
      bench_1_native: "1 native",
      bench_linux_label: "Linux 1.2.0 (NixOS x86_64)",
      bench_linux_size: "ELF size",
      bench_linux_cold: "Cold launch",
      bench_linux_ram: "RAM RSS",
      bench_linux_cpu: "15 s idle CPU",

      dl_latest_label: "Latest release",
      dl_all_releases: "All release assets (with SHA-256 digests) →",
      rec_badge: "Recommended",
      mac_req: "macOS 26.0+ · Apple Silicon",
      mac_desc: "AppKit and SwiftUI multi-window workspace. Ad-hoc signed DMG with bundled hortus CLI.",
      mac_btn: "Download .dmg",
      mac_cli: "Standalone CLI (.tar.gz)",
      mac_note: "Ad-hoc signed; first launch requires approval—see",
      mac_note_link: "README steps",

      linux_req: "x86_64 · GTK4 ≥ 4.16 · libadwaita ≥ 1.6 · VTE4 ≥ 0.76",
      linux_desc: "GTK4, libadwaita, and VTE4 desktop app with bundled hortus CLI, Portal dialogs, and fcitx5 input.",
      linux_btn: "Download .deb",
      linux_cli: "CLI",
      linux_note: "Debian 13+, Ubuntu 25.04+, Fedora 42+, or NixOS.",

      android_req: "Android 10+ · arm64-v8a",
      android_desc:
        "Jetpack Compose app with a tablet three-column workspace, phone drawer and bottom bar, in-place Live Preview editing, 22 Mermaid types, and a built-in direct API Agent.",
      android_btn: "Download .apk",
      android_note:
        "Signed Release APK. INTERNET permission is used only for user-configured API Agent endpoints, with no telemetry or background networking.",

      footer_tagline: "Offline cross-platform Markdown app. One Rust core, no WebView.",
      footer_releases: "Releases",
      footer_issues: "Issues",
    },

    zh: {
      doc_title: "Hortus：跨平台原生 Markdown 笔记应用",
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

      hero_badge: "单核 Rust · 无 WebView · 三端原生",
      hero_title: "本地原生 Markdown 笔记应用",
      hero_subtitle:
        "Hortus 在 macOS, Linux 和 Android 上提供 Markdown 工作区、22 类 Mermaid 图表和内置直连 API Agent。macOS 和 Linux 还支持单文件编辑、本机 ACP 和 Codex 客户端以及内置终端。",
      hero_cta_download: "下载 Hortus",
      hero_cta_download_os: "下载 {os} 版",
      hero_cta_github: "查看 GitHub",
      hero_meta: "AGPL-3.0-only · 无 WebView · 本地离线",
      hero_tabs_aria: "工作区视图切换",
      hero_tab_reading: "阅读（macOS）",
      hero_tab_editing: "编辑（macOS）",
      hero_tab_standalone: "单文件（macOS）",
      hero_tab_linux: "Linux（GTK4）",
      hero_hint: "可打开完整文件夹工作区，也可从系统直接打开单个文件独立编辑。",

      alt_hero_reading_light:
        "Hortus macOS 浅色阅读视图，展示贴边半透明侧栏、单层液态玻璃顶栏、Callout、列对齐表格、代码块与 LaTeX 公式",
      alt_hero_reading_dark:
        "Hortus macOS 深色阅读视图，展示贴边半透明侧栏、单层液态玻璃顶栏、Callout、列对齐表格、代码块与 LaTeX 公式",
      alt_hero_editing_light:
        "Hortus macOS 浅色实时预览编辑，光标所在行展开源码，Callout、表格与代码块在原地渲染",
      alt_hero_editing_dark:
        "Hortus macOS 深色实时预览编辑，光标所在行展开源码，Callout、表格与代码块在原地渲染",
      alt_hero_standalone_light:
        "Hortus macOS 浅色轻量单文件编辑窗口，无侧栏与标签栏，展示实时预览与 Mermaid 流程图",
      alt_hero_standalone_dark:
        "Hortus macOS 深色轻量单文件编辑窗口，无侧栏与标签栏，展示实时预览与 Mermaid 流程图",
      alt_hero_linux_light:
        "Hortus Linux GTK4 与 libadwaita 浅色实时预览编辑工作区",
      alt_hero_linux_dark:
        "Hortus Linux GTK4 与 libadwaita 深色实时预览编辑工作区",

      why_eyebrow: "方案差异",
      why_title: "原生一体的 Markdown 工作区",
      why_lead:
        "常见 Web 或 Electron 笔记软件内置浏览器内核，绘制大幅 Mermaid 图表时容易缩小文字，使用 Agent 时也需要额外打开终端并手动提交 Git 备份。Hortus 在同一工作区提供阅读、编辑、图表排版和原生 Agent 对话。",
      pillar1_title: "实时预览编辑",
      pillar1_body:
        "阅读时，点击 </>，或在 macOS 按 ⌘/、在 Linux 按 Ctrl+/，可查看只读源码。双击可原位编辑。macOS 按 ⌥⌘B，Linux 按 Ctrl+Alt+B 可显示或隐藏格式工具栏。正文、代码和终端字体可分别设置。",
      pillar2_title: "轻量单文件",
      pillar2_body:
        "支持直接打开本地 Markdown 文件夹、现有 Obsidian 文件夹（自动忽略 .obsidian），或在 macOS 和 Linux 上从系统直接打开单个文件独立编辑。桌面端同时支持 .txt, .yaml, .yml, .toml, .json, .csv 和 .tsv 文件。",
      pillar3_title: "单核原生架构",
      pillar3_body:
        "解析、全文搜索、双链索引、22 类 Mermaid 排版、RaTeX 公式和快照恢复均在同一套 Rust 内核中完成；三端分别由 AppKit, SwiftUI, GTK4 和 Jetpack Compose 绘制。",
      pillar4_title: "知识图谱",
      pillar4_body:
        "点击带标题锚点的 [[双链]]，在文中原地渲染笔记和独立 .mmd 嵌入卡片；侧栏提供随滚动高亮的大纲、层级 #标签、反链面板，以及快速打开和全文搜索。",

      cmp_caption: "Hortus 与常见 Web 或 Electron 笔记软件的方案差异",
      cmp_col_aspect: "维度",
      cmp_col_typical: "常见 Web 或 Electron 笔记软件",
      cmp_row0_k: "打开方式",
      cmp_row0_a: "通常需要先打开整个文件夹工作区",
      cmp_row0_b:
        "文件夹模式与单文件模式并存：打开文件夹走完整工作区，从系统打开单文件直接独立编辑",
      cmp_row1_k: "读写模式",
      cmp_row1_a: "纯编辑框或浏览器预览",
      cmp_row1_b: "默认居中阅读，可切换只读源码。双击，或在 macOS 按 ⌘E、在 Linux 按 Ctrl+E，可原位编辑",
      cmp_row2_k: "Agent 协作",
      cmp_row2_a: "额外打开终端或安装插件",
      cmp_row2_b:
        "三端均内置直连 API Agent 的原生对话面板；macOS 和 Linux 另支持本机 ACP 和 Codex 客户端、内置终端、hortus CLI 和只读 MCP",
      cmp_row3_k: "改动恢复",
      cmp_row3_a: "手动提交 Git 备份",
      cmp_row3_b: "发送首条 Agent 消息前创建文件夹快照。校验摘要后可按块、单文件或整场会话恢复",
      cmp_row4_k: "大幅 Mermaid 图",
      cmp_row4_a: "整体缩成小字或横向滚动",
      cmp_row4_b: "原生支持 22 类 Mermaid 图型，Rust 引擎排版，大图按正文字号分栏",
      cmp_row5_k: "文件夹边界",
      cmp_row5_a: "混入应用状态与配置",
      cmp_row5_b: "兼容现有 Obsidian 文件夹并自动忽略 .obsidian；应用设置存放在 ~/.config/hortus",

      mermaid_eyebrow: "Mermaid 图表",
      mermaid_title: "22 类 Mermaid 图型原生排版",
      mermaid_lead:
        "三端应用与命令行共用同一套排版引擎。思维导图和树形流程图按正文字号自动分栏，不再把 80 节点大图缩成难以辨认的细条。",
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
      cat_system: "系统图型",
      cat_footnote:
        "支持最多 8 层嵌套 subgraph, Mermaid v11 @{ shape } 语法、全部 22 类图型的 YAML Frontmatter、专注模式（25%–400% 缩放、小地图、节点搜索），以及 SVG, 2× PNG 和矢量 PDF 导出。",

      agent_eyebrow: "AI Agent 协作",
      agent_title: "原生 Agent 对话面板",
      agent_lead:
        "macOS, Linux 和 Android 均内置直连 API Agent（支持 OpenAI 兼容和 Anthropic 双协议）；macOS 和 Linux 另支持本机安装的 ACP 和 Codex 客户端。回复流式显示为原生 Markdown、代码、公式和 Mermaid 图表。桌面端内置终端可在右侧栏单独打开。",
      step1_title: "开始对话",
      step1_body:
        "在 macOS（按 ⌘⇧A）、Linux（按 Ctrl+Shift+A）或 Android 打开 Agent 面板，即可使用内置直连 API Agent。macOS 和 Linux 还可运行 agy, omp 等 ACP 客户端或 codex app-server，并自动连接内置只读 MCP 服务。",
      step2_title: "文件夹快照",
      step2_body:
        "发送首条 Agent 消息前，Hortus 会在应用数据目录中保存文件夹快照。系统支持时使用 APFS 或 reflink 写时复制。快照创建失败时会阻止发送。",
      step3_title: "改动恢复",
      step3_body:
        "外部改动会原地刷新已打开的笔记。可在「改动」面板查看行级改动，校验摘要后按块、单文件或整场会话恢复。",
      alt_changes_light:
        "Hortus Linux GTK4 浅色「改动」面板，展示行级增删与按块、单文件、整场会话恢复按钮",
      alt_changes_dark:
        "Hortus Linux GTK4 深色「改动」面板，展示行级增删与按块、单文件、整场会话恢复按钮",
      changes_caption: "在笔记旁查看本次会话改动，每一处改动块都可单独恢复（Linux GTK4）。",
      code_tabs_aria: "CLI 与 MCP 只读集成示例",
      code_tab_mcp: "MCP 配置",
      code_tab_cli: "CLI 查询",
      code_card_foot:
        "hortus mcp 通过 stdio 提供 9 个只读工具与 hortus://guide 资源，不写盘、不联网。",
      btn_copy: "复制",
      btn_copied: "已复制",
      copy_nix_aria: "复制 Nix 运行命令",
      announce_copied: "已复制到剪贴板",

      dl_eyebrow: "下载",
      dl_title: "三端原生下载",
      dl_lead:
        "通过 GitHub Releases 和 Nix flake 分发，不包含浏览器内核，无遥测，无需后台同步服务。",
      bench_title: "实测数据",
      bench_note: "CC0 演示文件夹 · 五次中位数（按 1 MB = 1,000,000 字节）",
      bench_mac_label: "macOS 1.0.0（Apple M3 MacBook Air）",
      bench_mac_size: "安装占用",
      bench_mac_warm: "热启动耗时",
      bench_mac_ram: "81 节点大图",
      bench_mac_proc: "原生进程",
      bench_1_native: "1 个",
      bench_linux_label: "Linux 1.2.0（NixOS x86_64）",
      bench_linux_size: "ELF 体积",
      bench_linux_cold: "冷启动中位数",
      bench_linux_ram: "内存 RSS",
      bench_linux_cpu: "15 s 静息 CPU",

      dl_latest_label: "最新版本",
      dl_all_releases: "查看全部发布包（含 SHA-256 摘要） →",
      rec_badge: "当前平台推荐",
      mac_req: "macOS 26.0+ · Apple 芯片",
      mac_desc: "AppKit 与 SwiftUI 多窗口工作区，ad-hoc 签名 DMG，内置 hortus CLI。",
      mac_btn: "下载 .dmg",
      mac_cli: "独立 CLI（.tar.gz）",
      mac_note: "采用 ad-hoc 签名，首次打开需系统放行，步骤见",
      mac_note_link: "README 说明",

      linux_req: "x86_64 · GTK4 ≥ 4.16 · libadwaita ≥ 1.6 · VTE4 ≥ 0.76",
      linux_desc: "GTK4, libadwaita 与 VTE4 桌面应用，内置 hortus CLI, Portal 文件对话框与 fcitx5 输入法。",
      linux_btn: "下载 .deb",
      linux_cli: "独立 CLI",
      linux_note: "适用于 Debian 13+, Ubuntu 25.04+, Fedora 42+ 和 NixOS。",

      android_req: "Android 10+ · arm64-v8a",
      android_desc:
        "Jetpack Compose 原生应用，提供平板三栏分屏、手机抽屉和底栏工作区、原位实时预览编辑、22 类 Mermaid 图表以及内置直连 API Agent。",
      android_btn: "下载 .apk",
      android_note:
        "官方签名 Release APK，INTERNET 权限仅用于用户自行配置的 API Agent 端点，无遥测或后台联网。",

      footer_tagline: "离线跨平台 Markdown 笔记应用。一套 Rust 内核，不使用 WebView。",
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

    const macReadmeLink = document.getElementById("mac-readme-link");
    if (macReadmeLink) {
      macReadmeLink.href =
        currentLang === "zh"
          ? "https://github.com/groundgrounder/Hortus/blob/main/README.zh-CN.md#macos"
          : "https://github.com/groundgrounder/Hortus#macos";
    }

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
    if (/iPhone|iPad|iPod/i.test(ua) || (plat === "MacIntel" && navigator.maxTouchPoints > 1)) return null;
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
      ];

      for (const [id, pattern] of map) {
        const asset = pick(pattern);
        const anchor = document.getElementById(id);
        if (asset && anchor) {
          anchor.href = asset.browser_download_url;
        }
      }
    } catch (_) {
      // Offline or API rate-limited: keep valid static v1.6.0 / releases/latest links silently.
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
