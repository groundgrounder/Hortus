/* Hortus Product Homepage — Zero-dependency vanilla JS
 * Top-level tabbed single-viewport folio (#workspace / #mermaid / #agent / #download),
 * native <dialog> specimen zoom lightbox, bilingual EN / 简体中文 dictionary,
 * and two-state <meta name="color-scheme"> toggle.
 */
(() => {
  "use strict";

  const THEME_STORAGE_KEY = "hortus-color-scheme";
  const LANG_STORAGE_KEY = "hortus-lang";
  const RELEASES_API = "https://api.github.com/repos/groundgrounder/Hortus/releases/latest";
  const FOLIO_IDS = ["workspace", "mermaid", "agent", "download"];

  const WORKSPACE_MATRIX = {
    macos: {
      standard: { base: "macos-standard", w: 2640, h: 1680, cap: "cap_macos_standard" },
      split: { base: "macos-split", w: 2640, h: 1680, cap: "cap_macos_split" },
      sidebar: { base: "macos-sidebar", w: 2640, h: 1680, cap: "cap_macos_sidebar" },
      fourth: { base: "macos-standalone", w: 1960, h: 1560, cap: "cap_macos_fourth" },
    },
    linux: {
      standard: { base: "linux-standard", w: 2840, h: 1640, cap: "cap_linux_standard" },
      split: { base: "linux-split", w: 2840, h: 1640, cap: "cap_linux_split" },
      sidebar: { base: "linux-sidebar", w: 2840, h: 1640, cap: "cap_linux_sidebar" },
      fourth: { base: "linux-standalone", w: 1940, h: 1540, cap: "cap_linux_fourth" },
    },
    android: {
      standard: { base: "android-standard", w: 2560, h: 1600, cap: "cap_android_standard" },
      split: { base: "android-split", w: 2560, h: 1600, cap: "cap_android_split" },
      sidebar: { base: "android-sidebar", w: 2560, h: 1600, cap: "cap_android_sidebar" },
      fourth: { base: "android-phone", w: 1080, h: 2400, cap: "cap_android_fourth" },
    },
  };

  const MERMAID_DIAGRAMS = {
    flowchart: { w: 760, h: 894, syntax: "flowchart" },
    mindmap: { w: 760, h: 375, syntax: "mindmap" },
    sequence: { w: 820, h: 828, syntax: "sequenceDiagram" },
    state: { w: 740, h: 678, syntax: "stateDiagram" },
    class: { w: 760, h: 428, syntax: "classDiagram" },
    er: { w: 760, h: 480, syntax: "erDiagram" },
    pie: { w: 680, h: 328, syntax: "pie" },
    quadrant: { w: 700, h: 521, syntax: "quadrantChart" },
    xychart: { w: 740, h: 447, syntax: "xychart-beta" },
    radar: { w: 680, h: 496, syntax: "radar-beta" },
    sankey: { w: 780, h: 368, syntax: "sankey-beta" },
    treemap: { w: 740, h: 422, syntax: "treemap-beta" },
    packet: { w: 760, h: 296, syntax: "packet-beta" },
    timeline: { w: 760, h: 477, syntax: "timeline" },
    gantt: { w: 820, h: 444, syntax: "gantt" },
    gitgraph: { w: 760, h: 182, syntax: "gitGraph" },
    journey: { w: 760, h: 725, syntax: "journey" },
    kanban: { w: 780, h: 242, syntax: "kanban" },
    block: { w: 740, h: 256, syntax: "block-beta" },
    requirement: { w: 760, h: 362, syntax: "requirementDiagram" },
    architecture: { w: 820, h: 306, syntax: "architecture-beta" },
    c4: { w: 780, h: 468, syntax: "C4Context" },
  };

  const I18N = {
    en: {
      doc_title: "Hortus: Native Markdown Workspace",
      skip_link: "Skip to main content",
      nav_label: "Product sections",
      nav_workspace: "Workspace",
      nav_mermaid: "Mermaid",
      nav_agent: "Agent",
      nav_download: "Download",
      lang_toggle_label: "中文",
      lang_toggle_aria: "Switch language to Simplified Chinese",
      theme_to_dark: "Switch to dark theme",
      theme_to_light: "Switch to light theme",
      zoom_shot_aria: "Inspect full-size screenshot",
      zoom_diag_aria: "Inspect full-size diagram",
      btn_close: "Close",

      hero_title: "Native Markdown workspace",
      hero_subtitle:
        "Offline Markdown app built on one Rust core and four native frontends: macOS (AppKit + SwiftUI), Linux (GTK4 + libadwaita), Android (Jetpack Compose), and Terminal (hortus tui via ratatui). Open local folders directly without hidden files, or edit individual files in standalone windows.",
      hero_cta_download: "Download Hortus v1.7.1",
      hero_cta_download_os: "Download for {os} · v1.7.1",

      hero_tabs_aria: "Platforms",
      ws_views_aria: "Workspace layout views",
      view_standard: "Standard",
      view_split: "Split panes",
      view_sidebar: "Sidebar split",
      view_single: "Single file",
      view_phone: "Phone view",
      alt_ws_prefix: "Hortus workspace view: ",

      cap_macos_standard:
        "AppKit and SwiftUI reading view with tables, code, and LaTeX math.",
      cap_macos_split:
        "Horizontal multi-tab note split with independent scroll positions.",
      cap_macos_sidebar:
        "Vertical sidebar split pairing Outline and Backlinks in one rail.",
      cap_macos_fourth:
        "Standalone single-file window for individual Markdown and Mermaid files.",

      cap_linux_standard:
        "GTK4 and libadwaita three-column workspace with Live Preview.",
      cap_linux_split:
        "Side-by-side note split editing Markdown beside a Mermaid mindmap.",
      cap_linux_sidebar:
        "Right sidebar split showing Outline above real Backlinks.",
      cap_linux_fourth:
        "Standalone GTK4 single-file window without sidebar chrome.",

      cap_android_standard:
        "Jetpack Compose tablet three-column reading and Live Preview workspace.",
      cap_android_split:
        "Tablet horizontal multi-tab note split with native format bar.",
      cap_android_sidebar:
        "Tablet vertical sidebar split pairing Outline above Backlinks.",
      cap_android_fourth:
        "Phone portrait view with navigation drawer and bottom sheet tools.",

      pt1_k: "Live Preview",
      pt1_v:
        "Double-click to edit Markdown, tables, and code in place without losing scroll position.",
      pt2_k: "Clean folders",
      pt2_v:
        "Opens existing Obsidian folders directly and ignores .obsidian; settings stay outside your folder.",
      pt3_k: "Link navigation",
      pt3_v:
        "Follow [[wikilinks]], inline note embeds, backlinks, and tags, or jump straight to #L42 source lines.",

      mermaid_title: "22 native Rust Mermaid diagrams",
      mermaid_lead:
        "Hortus parses and lays out 22 Mermaid diagram types in Rust with identical geometry across apps and CLI. Select any syntax below to inspect its vector output.",
      gallery_tabs_aria: "22 Mermaid diagram types",
      alt_diag_prefix: "Hortus vector diagram for ",
      diag_cap_flowchart:
        "flowchart: nested subgraphs, smooth spline edges, and borderless halo labels.",
      diag_cap_mindmap:
        "mindmap: wraps wide branches into multi-column layouts at body text size.",
      diag_cap_sequence:
        "sequenceDiagram: participant lifelines, activation bars, and alt / loop blocks.",
      diag_cap_state:
        "stateDiagram: composite states, smooth transitions, and self-loop arcs.",
      diag_cap_class:
        "classDiagram: three-compartment UML cards, generics, and multiplicity labels.",
      diag_cap_er:
        "erDiagram: typed entity columns, PK / FK badges, and Crow's Foot cardinality.",
      diag_cap_pie:
        "pie: proportional ring slices with numeric values and adaptive legend.",
      diag_cap_quadrant:
        "quadrantChart: four-quadrant scatter plot with collision-free point labels.",
      diag_cap_xychart:
        "xychart-beta: combined bar and line series with automatic axis ticks.",
      diag_cap_radar:
        "radar-beta: multi-series polygon radar grid with non-overlapping axis labels.",
      diag_cap_sankey:
        "sankey-beta: topological flow columns connected by cubic Bezier ribbons.",
      diag_cap_treemap:
        "treemap-beta: squarified nested hierarchy blocks sized by value share.",
      diag_cap_packet:
        "packet-beta: 32-bit binary header grid with bit-offset rulers.",
      diag_cap_timeline:
        "timeline: sectioned chronological milestones with multi-event cards.",
      diag_cap_gantt:
        "gantt: dependency-aware schedule bars, sections, and milestones.",
      diag_cap_gitgraph:
        "gitGraph: commit lanes, branch splits, tags, and merge commits.",
      diag_cap_journey:
        "journey: stage cards, actor badges, and satisfaction score curve.",
      diag_cap_kanban:
        "kanban: multi-column board cards with ticket, assignee, and priority badges.",
      diag_cap_block:
        "block-beta: multi-column grid architecture with column spans and routed edges.",
      diag_cap_requirement:
        "requirementDiagram: requirement cards, risk badges, and satisfaction links.",
      diag_cap_architecture:
        "architecture-beta: nested groups, vector service icons, and directional edge ports.",
      diag_cap_c4:
        "C4 family: C4Context, Container, Component, Dynamic, and Deployment boundaries.",

      cat_core: "Core",
      cat_data: "Data",
      cat_planning: "Planning",
      cat_system: "System",
      cat_footnote:
        "Click [[wikilinks]] inside nodes to open notes, inspect large diagrams in Focus Mode with 25%–400% vector zoom and node search, or export directly to SVG, 2× PNG, and vector PDF.",

      agent_title: "Native Agent panel",
      alt_agent_light:
        "Hortus macOS native Agent panel in light theme showing streamed Markdown replies and model controls beside a note",
      alt_agent_dark:
        "Hortus macOS native Agent panel in dark theme showing streamed Markdown replies and model controls beside a note",
      agent_shot_caption:
        "Native Agent panel streaming Markdown, math, and Mermaid diagrams beside the active note.",
      step1_title: "Direct API",
      step1_body:
        "Built-in OpenAI-compatible and Anthropic sessions on macOS, Linux, Android, and Terminal (hortus tui) with 13 folder tools. Desktop and Terminal also run 13 local ACP and Codex CLI presets.",
      step2_title: "Folder snapshots",
      step2_body:
        "Saves a full-folder snapshot in app data before the first message. Inspect line-level edits in Changes and restore by block, file, or session.",
      step3_title: "Offline CLI",
      step3_body:
        "Desktop apps bundle a built-in terminal alongside the hortus CLI, including the read-only query subcommands, stdio MCP server, and interactive hortus tui workspace.",
      code_tabs_aria: "CLI and MCP examples",
      code_tab_mcp: "MCP Config",
      code_tab_cli: "CLI Queries",
      btn_copy: "Copy",
      btn_copied: "Copied",
      copy_mac_aria: "Copy macOS quarantine command",
      copy_nix_aria: "Copy Nix command",
      copy_adb_aria: "Copy ADB install command",
      announce_copied: "Copied to clipboard",

      dl_title: "Download Hortus",
      dl_lead:
        "Packages and SHA-256 digests are published on GitHub Releases, with no telemetry and no background service.",
      dl_latest_label: "Release",
      dl_all_releases: "All assets & SHA-256 digests →",
      rec_badge: "Detected OS",
      mac_req: "macOS 26.0+ · Apple Silicon",
      mac_desc:
        "AppKit and SwiftUI workspace. Ad-hoc signed DMG with bundled hortus CLI and hortus tui terminal workspace.",
      mac_btn: "Download .dmg",
      mac_cli: "Standalone CLI (.tar.gz)",
      mac_note: "First launch requires approval in System Settings or terminal: ",
      mac_note_link: "README steps",

      linux_req: "x86_64 · GTK4 ≥ 4.16 · libadwaita ≥ 1.6 · VTE4 ≥ 0.76",
      linux_desc:
        "GTK4, libadwaita, and VTE4 desktop app with bundled hortus CLI, hortus tui terminal workspace, and fcitx5 support.",
      linux_btn: "Download .deb",
      linux_cli: "CLI (.tar.gz)",
      linux_note: "Debian 13+, Ubuntu 25.04+, Fedora 42+, and NixOS.",

      android_req: "Android 10+ (API 29+) · arm64-v8a",
      android_desc:
        "Jetpack Compose app with tablet three-column splits and phone drawer, supporting Live Preview, 22 Mermaid types, and built-in API Agent.",
      android_btn: "Download .apk",
      android_sha: "SHA-256 digest",
      android_readme: "Install steps",
      android_note:
        "Signed APK. Notes work offline on local folders; network access is used only when you configure an API Agent endpoint.",

      footer_tagline: "Hortus · Offline native Markdown app · Shared Rust core",
      footer_releases: "Releases",
      footer_issues: "Issues",
    },

    zh: {
      doc_title: "Hortus：跨平台原生 Markdown 工作区",
      skip_link: "跳至主要内容",
      nav_label: "产品栏目",
      nav_workspace: "工作区",
      nav_mermaid: "Mermaid",
      nav_agent: "Agent",
      nav_download: "下载",
      lang_toggle_label: "EN",
      lang_toggle_aria: "切换为英文界面",
      theme_to_dark: "切换至深色主题",
      theme_to_light: "切换至浅色主题",
      zoom_shot_aria: "放大查看实机界面",
      zoom_diag_aria: "放大查看矢量图表",
      btn_close: "关闭",

      hero_title: "原生 Markdown 工作区",
      hero_subtitle:
        "离线运行的 Markdown 应用，由一套 Rust 内核驱动 macOS（AppKit + SwiftUI）、Linux（GTK4 + libadwaita）、Android（Jetpack Compose）和终端（hortus tui，基于 ratatui）四套原生前端。可直接打开本地文件夹而不写入隐藏文件，也支持单文件独立窗口编辑。",
      hero_cta_download: "下载 Hortus v1.7.1",
      hero_cta_download_os: "下载 {os} 版 · v1.7.1",

      hero_tabs_aria: "操作系统平台",
      ws_views_aria: "工作区视图切换",
      view_standard: "常规视图",
      view_split: "分屏视图",
      view_sidebar: "侧栏拆分",
      view_single: "单文件视图",
      view_phone: "手机视图",
      alt_ws_prefix: "Hortus 实机界面：",

      cap_macos_standard: "AppKit 和 SwiftUI 三栏阅读视图，直接渲染表格、代码和 LaTeX 公式。",
      cap_macos_split: "正文区水平拆分为多标签并排分屏，各分栏独立滚动编辑。",
      cap_macos_sidebar: "侧栏工具纵向拆分为上下分组，同时展示大纲和反链面板。",
      cap_macos_fourth: "无侧栏单文件独立窗口，直接打开并编辑单个 Markdown 或 Mermaid 文件。",

      cap_linux_standard: "GTK4 和 libadwaita 三栏原生工作区，支持原位实时预览。",
      cap_linux_split: "双栏并排分屏，左侧实时预览编辑，右侧同步对照思维导图。",
      cap_linux_sidebar: "右侧栏纵向拆分为上下双组，同屏查看大纲和反向链接。",
      cap_linux_fourth: "Linux 单文件独立编辑窗口，可直接从命令行或文件管理器启动。",

      cap_android_standard: "Jetpack Compose 平板三栏工作区，共享原生实时预览排版。",
      cap_android_split: "平板正文区水平双栏分屏，配合底部原生格式工具栏编辑。",
      cap_android_sidebar: "平板侧栏工具纵向拆分，上方展示章节大纲，下方展示反链。",
      cap_android_fourth: "手机竖屏阅读视图，配合侧滑导航抽屉和底部工具面板操作。",

      pt1_k: "实时预览",
      pt1_v: "双击段落、表格或代码块即可原位编辑，切换视图时保持滚动位置。",
      pt2_k: "纯净文件夹",
      pt2_v: "直接打开现有 Obsidian 文件夹并忽略 .obsidian，应用设置存放在文件夹外部。",
      pt3_k: "双链定位",
      pt3_v: "支持 [[双链]]、内嵌卡片和反链标签检索，点击 #L42 锚点直达目标行。",

      mermaid_title: "22 类原生 Rust Mermaid 图表",
      mermaid_lead:
        "Hortus 由 Rust 内核统一解析和排版 22 类 Mermaid 图表，三端应用和命令行输出一致。点击下方任一图型即可查看对应的纯矢量输出。",
      gallery_tabs_aria: "22 类 Mermaid 图型目录",
      alt_diag_prefix: "Hortus 渲染的纯矢量图表：",
      diag_cap_flowchart: "flowchart：支持嵌套 subgraph、平滑样条曲线和无边框光晕标签。",
      diag_cap_mindmap: "mindmap：宽幅分支按正文字号自动折为多栏，支持分支折叠记忆。",
      diag_cap_sequence: "sequenceDiagram：支持生命线激活条、alt / loop 控制块和消息编号。",
      diag_cap_state: "stateDiagram：支持复合嵌套状态、平滑样条转换和圆弧自环。",
      diag_cap_class: "classDiagram：支持三段式 UML 类卡片、泛型标记和端点基数。",
      diag_cap_er: "erDiagram：支持三列字段属性、PK / FK 键值标记和 Crow's Foot 基数。",
      diag_cap_pie: "pie：按比例绘制扇区数值和自适应图例。",
      diag_cap_quadrant: "quadrantChart：四象限坐标散点图，密集标签自动避让防重叠。",
      diag_cap_xychart: "xychart-beta：支持柱状图和折线图叠加，自动推算坐标刻度。",
      diag_cap_radar: "radar-beta：多系列半透明叠加雷达图，自动防止维度标签重叠。",
      diag_cap_sankey: "sankey-beta：按总流量比例定高节点，以三次贝塞尔流带连接。",
      diag_cap_treemap: "treemap-beta：嵌套分组矩形树图，按数值占比切分面积。",
      diag_cap_packet: "packet-beta：按 32 位行宽排布二进制位段网格和刻度标尺。",
      diag_cap_timeline: "timeline：按阶段分组排布时间节点和多项事件卡片。",
      diag_cap_gantt: "gantt：支持分组区间、依赖推算和里程碑标记的甘特进度图。",
      diag_cap_gitgraph: "gitGraph：自动排布分支泳道、高亮提交节点和合并标签。",
      diag_cap_journey: "journey：展示分阶段任务卡片、参与角色和评分曲线。",
      diag_cap_kanban: "kanban：多列任务看板，支持单号、负责人和优先级徽章。",
      diag_cap_block: "block-beta：自定义网格列数和跨列宽度的分层块状架构图。",
      diag_cap_requirement: "requirementDiagram：展示需求卡片、风险等级徽章和追踪连线。",
      diag_cap_architecture: "architecture-beta：支持分组边界、纯矢量服务图标和四向端口连线。",
      diag_cap_c4: "C4 系列：统一支持 C4Context, Container 和 Deployment 等系统边界图。",

      cat_core: "基础图型",
      cat_data: "数据图型",
      cat_planning: "计划图型",
      cat_system: "系统图型",
      cat_footnote:
        "点击节点内的 [[双链]] 可打开对应笔记，专注模式提供 25%–400% 矢量缩放和节点搜索，并可导出 SVG, 2× PNG 和矢量 PDF。",

      agent_title: "原生 Agent 对话面板",
      alt_agent_light: "Hortus macOS 浅色原生 Agent 对话面板，在笔记旁展示流式 Markdown 回复和模型控制栏",
      alt_agent_dark: "Hortus macOS 深色原生 Agent 对话面板，在笔记旁展示流式 Markdown 回复和模型控制栏",
      agent_shot_caption: "在当前笔记旁流式渲染 Markdown、公式和 Mermaid 图表的对话面板。",
      step1_title: "直连 API",
      step1_body:
        "macOS, Linux, Android 和终端（hortus tui）均内置 OpenAI 兼容和 Anthropic 双协议直连 API Agent，提供 13 项文件夹读写工具。桌面端和终端另支持 13 项本机 ACP 和 Codex CLI 预设。",
      step2_title: "文件夹快照",
      step2_body:
        "发送首条消息前自动在应用数据目录保存文件夹快照。可在「改动」面板查看行级差异，按块、单文件或整场会话恢复。",
      step3_title: "离线命令行",
      step3_body:
        "桌面端内置终端，附带 hortus 命令行，提供只读查询子命令、stdio MCP 服务以及交互式 hortus tui 终端工作区。",
      code_tabs_aria: "CLI 和 MCP 示例",
      code_tab_mcp: "MCP 配置",
      code_tab_cli: "CLI 查询",
      btn_copy: "复制",
      btn_copied: "已复制",
      copy_mac_aria: "复制 macOS 首次启动放行命令",
      copy_nix_aria: "复制 Nix 运行命令",
      copy_adb_aria: "复制 ADB 安装命令",
      announce_copied: "已复制到剪贴板",

      dl_title: "下载 Hortus",
      dl_lead:
        "安装包和 SHA-256 摘要发布在 GitHub Releases，无遥测，无需后台服务。",
      dl_latest_label: "当前版本",
      dl_all_releases: "全部发布包和 SHA-256 摘要 →",
      rec_badge: "当前系统",
      mac_req: "macOS 26.0+ · Apple 芯片",
      mac_desc: "AppKit 和 SwiftUI 原生工作区，ad-hoc 签名 DMG，内置 hortus CLI 和 hortus tui 终端工作区。",
      mac_btn: "下载 .dmg",
      mac_cli: "独立 CLI（.tar.gz）",
      mac_note: "首次打开需在系统设置或终端放行：",
      mac_note_link: "README 步骤",

      linux_req: "x86_64 · GTK4 ≥ 4.16 · libadwaita ≥ 1.6 · VTE4 ≥ 0.76",
      linux_desc: "GTK4, libadwaita 和 VTE4 桌面应用，内置 hortus CLI 和 hortus tui 终端工作区，支持 fcitx5 输入法。",
      linux_btn: "下载 .deb",
      linux_cli: "独立 CLI（.tar.gz）",
      linux_note: "支持 Debian 13+, Ubuntu 25.04+, Fedora 42+ 和 NixOS。",

      android_req: "Android 10+（API 29+） · arm64-v8a",
      android_desc:
        "Jetpack Compose 原生应用，支持平板三栏分屏和手机抽屉布局，提供实时预览、22 类 Mermaid 图表和内置 API Agent。",
      android_btn: "下载 .apk",
      android_sha: "SHA-256 摘要",
      android_readme: "安装步骤",
      android_note:
        "签名 APK，可离线读写本地文件夹。仅在用户主动配置 API Agent 端点时使用网络连接。",

      footer_tagline: "Hortus · 离线跨平台原生 Markdown 应用 · 共享 Rust 内核",
      footer_releases: "发布记录",
      footer_issues: "问题反馈",
    },
  };

  let currentLang = "en";
  let currentOsKey = "macos";
  let currentViewKey = "standard";
  let currentDiagramKey = "flowchart";
  let activeZoomSource = null;
  let detectedPlatform = null;
  let selectFolioPage = null;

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

  function renderWorkspaceStage() {
    const osMap = WORKSPACE_MATRIX[currentOsKey];
    if (!osMap) return;
    const shot = osMap[currentViewKey] || osMap.standard;

    const fourthTab = document.getElementById("tab-view-fourth");
    if (fourthTab) {
      const fourthI18nKey = currentOsKey === "android" ? "view_phone" : "view_single";
      fourthTab.setAttribute("data-i18n", fourthI18nKey);
      fourthTab.textContent = t(fourthI18nKey);
    }

    const lightImg = document.getElementById("ws-img-light");
    const darkImg = document.getElementById("ws-img-dark");
    const caption = document.getElementById("ws-stage-caption");
    const captionText = t(shot.cap);
    const altText = `${t("alt_ws_prefix")}${captionText}`;

    if (lightImg) {
      lightImg.src = `assets/${shot.base}-light.webp`;
      lightImg.width = shot.w;
      lightImg.height = shot.h;
      lightImg.alt = altText;
    }
    if (darkImg) {
      darkImg.src = `assets/${shot.base}-dark.webp`;
      darkImg.width = shot.w;
      darkImg.height = shot.h;
      darkImg.alt = altText;
    }
    if (caption) {
      caption.setAttribute("data-i18n", shot.cap);
      caption.textContent = captionText;
    }
    if (activeZoomSource === "workspace") {
      syncLightboxMedia("workspace");
    }
  }

  function renderMermaidStage(diagKey) {
    const meta = MERMAID_DIAGRAMS[diagKey];
    if (!meta) return;
    currentDiagramKey = diagKey;

    const stage = document.getElementById("panel-mermaid-stage");
    const lightImg = document.getElementById("mermaid-img-light");
    const darkImg = document.getElementById("mermaid-img-dark");
    const caption = document.getElementById("mermaid-stage-caption");

    if (stage) stage.setAttribute("aria-labelledby", `tab-diag-${diagKey}`);
    const altText = `${t("alt_diag_prefix")}${meta.syntax}`;
    if (lightImg) {
      lightImg.src = `assets/diagrams/${diagKey}-light.svg`;
      lightImg.width = meta.w;
      lightImg.height = meta.h;
      lightImg.alt = altText;
    }
    if (darkImg) {
      darkImg.src = `assets/diagrams/${diagKey}-dark.svg`;
      darkImg.width = meta.w;
      darkImg.height = meta.h;
      darkImg.alt = altText;
    }
    if (caption) {
      const capKey = `diag_cap_${diagKey}`;
      caption.setAttribute("data-i18n", capKey);
      caption.textContent = t(capKey);
    }
    if (activeZoomSource === "mermaid") {
      syncLightboxMedia("mermaid");
    }
  }

  /* 1. Bilingual language toggle */
  function resolveInitialLang() {
    try {
      const params = new URLSearchParams(location.search);
      const q = params.get("lang");
      if (q === "zh" || q === "en") return q;
      const saved = localStorage.getItem(LANG_STORAGE_KEY);
      if (saved === "zh" || saved === "en") return saved;
      const navLangs = Array.isArray(navigator.languages) && navigator.languages.length
        ? navigator.languages
        : [navigator.language || ""];
      if (navLangs.some((l) => /^zh\b/i.test(String(l)))) return "zh";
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

    const androidReadmeLink = document.getElementById("android-readme-link");
    if (androidReadmeLink) {
      androidReadmeLink.href =
        currentLang === "zh"
          ? "https://github.com/groundgrounder/Hortus/blob/main/README.zh-CN.md#android"
          : "https://github.com/groundgrounder/Hortus#android";
    }

    updateHeroCtaForPlatform();
    renderWorkspaceStage();
    renderMermaidStage(currentDiagramKey);
    if (activeZoomSource) syncLightboxMedia(activeZoomSource);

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
      applyLanguage(currentLang === "en" ? "zh" : "en", true);
    });
  }

  /* 2. Two-state dark mode toggle backed by <meta name="color-scheme"> */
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
      meta.content =
        event.newValue === "light" || event.newValue === "dark"
          ? event.newValue
          : "light dark";
    });
  }

  /* 3. Accessible tablists + URL hash routing for top-level Folio pages */
  function setupTablists() {
    document.querySelectorAll('[role="tablist"]').forEach((tablist) => {
      const tabs = Array.from(tablist.querySelectorAll('[role="tab"]'));
      if (!tabs.length) return;

      const isFolioNav = tablist.getAttribute("data-tabs") === "folio-pages";
      const isMermaidCatalog = tablist.getAttribute("data-tabs") === "mermaid-catalog";
      const isHeroPlatforms = tablist.getAttribute("data-tabs") === "hero-platforms";
      const isWorkspaceViews = tablist.getAttribute("data-tabs") === "workspace-views";
      const usesDynamicStage = isMermaidCatalog || isHeroPlatforms || isWorkspaceViews;
      const panels = usesDynamicStage
        ? []
        : tabs.map((tab) =>
            document.querySelector(`[role="tabpanel"][aria-labelledby="${tab.id}"]`)
          );

      function selectTab(index, shouldFocus, updateHash) {
        tabs.forEach((tab, i) => {
          const active = i === index;
          tab.setAttribute("aria-selected", active ? "true" : "false");
          tab.tabIndex = active ? 0 : -1;
          if (!usesDynamicStage) {
            const panel = panels[i];
            if (panel) {
              if (active) {
                panel.removeAttribute("hidden");
              } else {
                panel.setAttribute("hidden", "until-found");
              }
            }
          }
        });

        const selectedTab = tabs[index];
        if (shouldFocus) selectedTab.focus();
        selectedTab.scrollIntoView({ block: "nearest", inline: "nearest" });

        if (isHeroPlatforms) {
          const osKey = selectedTab.getAttribute("data-os");
          if (osKey) {
            currentOsKey = osKey;
            renderWorkspaceStage();
          }
        }

        if (isWorkspaceViews) {
          const viewKey = selectedTab.getAttribute("data-view");
          if (viewKey) {
            currentViewKey = viewKey;
            renderWorkspaceStage();
          }
        }

        if (isMermaidCatalog) {
          const diagKey = selectedTab.getAttribute("data-diag");
          if (diagKey) renderMermaidStage(diagKey);
        }

        if (isFolioNav && updateHash) {
          const folioId = selectedTab.getAttribute("data-folio");
          if (folioId) {
            const nextUrl =
              folioId === "workspace"
                ? location.pathname + location.search
                : `${location.pathname}${location.search}#${folioId}`;
            const curUrl = location.pathname + location.search + location.hash;
            if (nextUrl !== curUrl) {
              try {
                history.pushState(null, "", nextUrl);
              } catch (_) {}
            }
          }
        }

        if (tablist.getAttribute("data-tabs") === "agent-code") {
          const copyBtn = document.getElementById("copy-agent-code");
          const activePanel = panels[index];
          if (copyBtn && activePanel) {
            copyBtn.setAttribute("data-copy-target", activePanel.id);
          }
        }
      }

      if (isFolioNav) {
        selectFolioPage = (folioId, shouldFocus, updateHash) => {
          const idx = tabs.findIndex((t) => t.getAttribute("data-folio") === folioId);
          if (idx >= 0) selectTab(idx, shouldFocus, updateHash);
        };
      }

      tabs.forEach((tab, index) => {
        tab.addEventListener("click", () => selectTab(index, false, isFolioNav));
        tab.addEventListener("keydown", (event) => {
          let next = null;
          if (event.key === "ArrowRight" || (!isFolioNav && event.key === "ArrowDown")) {
            next = (index + 1) % tabs.length;
          } else if (event.key === "ArrowLeft" || (!isFolioNav && event.key === "ArrowUp")) {
            next = (index - 1 + tabs.length) % tabs.length;
          } else if (event.key === "Home") {
            next = 0;
          } else if (event.key === "End") {
            next = tabs.length - 1;
          }
          if (next !== null) {
            event.preventDefault();
            selectTab(next, true, isFolioNav);
          }
        });

        const panel = panels[index];
        if (panel) {
          panel.addEventListener("beforematch", () => selectTab(index, false, isFolioNav));
        }
      });
    });

    document.querySelectorAll("[data-goto-folio]").forEach((link) => {
      link.addEventListener("click", (event) => {
        const target = link.getAttribute("data-goto-folio");
        if (target && selectFolioPage) {
          event.preventDefault();
          selectFolioPage(target, false, true);
          window.scrollTo({ top: 0 });
        }
      });
    });

    function syncFromUrl(applyQueryOverrides) {
      const raw = (location.hash || "").replace(/^#/, "");
      const target = raw === "features" ? "workspace" : raw || "workspace";
      if (FOLIO_IDS.includes(target) && selectFolioPage) {
        selectFolioPage(target, false, false);
      }
      if (!applyQueryOverrides) return;
      try {
        const params = new URLSearchParams(location.search);
        const qOs = params.get("os");
        if (qOs && WORKSPACE_MATRIX[qOs]) {
          const btn = document.getElementById(`tab-os-${qOs}`);
          if (btn) btn.click();
        }
        const qView = params.get("view");
        if (qView) {
          const btn = document.getElementById(`tab-view-${qView}`);
          if (btn) btn.click();
        }
        const qDiag = params.get("diag");
        if (qDiag && MERMAID_DIAGRAMS[qDiag]) {
          const btn = document.getElementById(`tab-diag-${qDiag}`);
          if (btn) btn.click();
        }
      } catch (_) {}
    }

    syncFromUrl(true);
    window.addEventListener("hashchange", () => syncFromUrl(false));
    window.addEventListener("popstate", () => syncFromUrl(false));
  }

  /* 4. Native <dialog> Specimen Zoom Lightbox */
  function syncLightboxMedia(source) {
    const lightTarget = document.getElementById("lightbox-img-light");
    const darkTarget = document.getElementById("lightbox-img-dark");
    const titleEl = document.getElementById("lightbox-caption");
    if (!lightTarget || !darkTarget || !titleEl) return;

    let lightSrc = null;
    let darkSrc = null;
    let caption = "";

    if (source === "workspace") {
      const l = document.getElementById("ws-img-light");
      const d = document.getElementById("ws-img-dark");
      const c = document.getElementById("ws-stage-caption");
      lightSrc = l;
      darkSrc = d;
      caption = c ? c.textContent || "" : "";
    } else if (source === "mermaid") {
      const l = document.getElementById("mermaid-img-light");
      const d = document.getElementById("mermaid-img-dark");
      const c = document.getElementById("mermaid-stage-caption");
      lightSrc = l;
      darkSrc = d;
      caption = c ? c.textContent || "" : "";
    } else if (source === "agent") {
      const l = document.getElementById("agent-img-light");
      const d = document.getElementById("agent-img-dark");
      const c = document.getElementById("agent-stage-caption");
      lightSrc = l;
      darkSrc = d;
      caption = c ? c.textContent || "" : "";
    }

    if (lightSrc && darkSrc) {
      lightTarget.src = lightSrc.src;
      lightTarget.alt = lightSrc.alt;
      lightTarget.width = lightSrc.width;
      lightTarget.height = lightSrc.height;
      darkTarget.src = darkSrc.src;
      darkTarget.alt = darkSrc.alt;
      darkTarget.width = darkSrc.width;
      darkTarget.height = darkSrc.height;
      titleEl.textContent = caption;
    }
  }

  function setupSpecimenLightbox() {
    const dialog = document.getElementById("specimen-lightbox");
    if (!dialog || typeof dialog.showModal !== "function") return;

    document.querySelectorAll("[data-zoom-source]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const source = btn.getAttribute("data-zoom-source");
        if (!source) return;
        activeZoomSource = source;
        syncLightboxMedia(source);
        dialog.showModal();
      });
    });

    dialog.addEventListener("close", () => {
      activeZoomSource = null;
      dialog.returnValue = "";
    });

    if (!("closedBy" in HTMLDialogElement.prototype)) {
      const sheet = dialog.querySelector(".lightbox-sheet") || dialog;
      const outside = (e) => {
        const r = sheet.getBoundingClientRect();
        return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      };
      let pressedOutside = false;
      dialog.addEventListener("pointerdown", (e) => {
        pressedOutside = outside(e);
      });
      dialog.addEventListener("pointerup", (e) => {
        if (pressedOutside && outside(e)) dialog.close();
      });
    }
  }

  /* 5. Copy buttons */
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

  /* 6. Platform detection & GitHub Releases latest enhancement */
  function detectPlatform() {
    const ua = navigator.userAgent || "";
    const plat =
      (navigator.userAgentData && navigator.userAgentData.platform) ||
      navigator.platform ||
      "";
    if (/Android/i.test(ua)) return { id: "android", label: "Android" };
    if (
      /iPhone|iPad|iPod/i.test(ua) ||
      (plat === "MacIntel" && navigator.maxTouchPoints > 1)
    ) {
      return null;
    }
    if (/Mac/i.test(plat) || /Macintosh|Mac OS X/i.test(ua)) {
      return { id: "macos", label: "macOS" };
    }
    if (/Linux/i.test(plat) || /Linux/i.test(ua)) {
      return { id: "linux", label: "Linux" };
    }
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
    const col = document.querySelector(
      `.dispatch-column[data-platform="${detectedPlatform.id}"]`
    );
    if (col) col.setAttribute("data-recommended", "true");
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
      const androidSha = document.getElementById("dl-android-sha");
      if (
        typeof data.html_url === "string" &&
        data.html_url.startsWith("https://github.com/")
      ) {
        if (allLink) allLink.href = data.html_url;
        if (androidSha) androidSha.href = data.html_url;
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
          if (id === "dl-android-apk" && /^[\w.-]+\.apk$/i.test(asset.name)) {
            const adbCmd = document.getElementById("adb-cmd");
            const adbBtn = document.getElementById("copy-adb-btn");
            if (adbCmd) {
              adbCmd.textContent = "";
              adbCmd.append("adb install -r ", document.createElement("wbr"), asset.name);
            }
            if (adbBtn) {
              adbBtn.setAttribute("data-copy-text", `adb install -r ${asset.name}`);
            }
          }
        }
      }
    } catch (_) {
      /* Offline or API rate-limited: preserve valid v1.7.1 links */
    } finally {
      clearTimeout(timeoutId);
    }
  }

  highlightRecommendedPlatform();
  applyLanguage(resolveInitialLang(), false);
  setupLanguageToggle();
  setupThemeToggle();
  setupTablists();
  setupSpecimenLightbox();
  setupCopyButtons();
  enhanceReleaseLinks();
})();
