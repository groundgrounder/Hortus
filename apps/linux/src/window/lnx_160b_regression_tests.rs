// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! LNX-160B 专项隔离 Xvfb 回归测试套件（`A1`）：
//! 1. M1：CSS 零硬编码色值 / 零 `@media` / 五档圆角、生产与自动化 `.rs` 零散落色值字面量、真实对比度阈值与亮/暗/高对比度/强调色实时响应；
//! 2. M2：真实业务面板共享 `crate::ui` / 原生 Adwaita 原语挂载、`agent/cards.rs` 符号状态图标、全局 `:focus-visible` 与 Mermaid 键盘/AT-SPI 无障碍 + 静态图层缓存失效；
//! 3. M3：500 行 × 8 列大表阅读态真实滚动与编辑态键盘导航自动跟滚写回（窄栏 280 px 与宽栏零告警）、>= 1.5 MB + 120 混合块文档视口对应懒物化与 `FormatToolbar` 零拷贝查询；
//! 4. M4：`ActiveInlineSession` 互斥/失焦写回/单步撤销、`ui_prefs` `toml_edit` 多行/注释保留/损坏拒绝覆写、`XDG_CONFIG_HOME` 同源解析与双真实目录写保护。

use crate::agent::cards::ToolCard;
use crate::agent::history_popover::HistoryPopover;
use crate::core::{CliOptions, ColorSchemeChoice};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::editor::table_editor::TableCellKeyAction;
use crate::i18n::{Key, tr};
use crate::platform::format_icons::{FormatActionSymbolicIcon, FormatIconKind};
use crate::platform::icons::{
    TableActionSymbolicIcon, TableIconKind, bind_paintable_theme_invalidation,
};
use crate::platform::style::{
    ADWAITA_DARK_BG, ADWAITA_LIGHT_BG, BASE_CSS, DEFAULT_ACCENT_RGBA, ThemeContext,
    callout_palette_tokens, composite_over, contrast_ratio, diagram_hover_colors, focus_canvas_bg,
    math_fallback_colors, palette_for_theme_with, relative_luminance, run_on_gtk_test_thread,
};
use crate::reading::focus::{FocusCallbacks, FocusController, FocusRequest};
use crate::reading::prepare::{PrepareInlineMarkdownRequest, prepare_inline_markdown_bg};
use crate::reading::surface::{ReadingEnv, build_inline_markdown_body};
use crate::render::diagram::{RenderedDiagram, render_block_with_engine};
use crate::render::diagram_card::{DiagramCallbacks, build_diagram_card};
use crate::render::embed::EmbedCallbacks;
use crate::render::math::MathRenderService;
use crate::services::AppServices;
use crate::services::ui_prefs::{
    AgentChoices, linux_prefs_path_with, linux_prefs_path_with_core, load_agent_choices,
    load_group_weights, load_show_format_toolbar_from, parse_show_format_toolbar_toml,
    save_agent_choices, save_group_weights, save_show_format_toolbar_to,
    should_block_automation_config_write_with,
};
use crate::ui::{
    BannerTone, InlineBanner, build_adw_banner, build_compact_empty_hint, build_empty_status_page,
    build_filter_entry,
};
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, DiagramIdentity, MarkdownFormatAction, WorkspaceCore};
use libadwaita as adw;
use libadwaita::prelude::{AdwApplicationWindowExt, AdwDialogExt};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

fn with_isolated_window(
    app_id: &str,
    vault_files: &[(&str, String)],
    width: i32,
    height: i32,
    f: impl FnOnce(HortusWindow, Arc<AppServices>, PathBuf) + 'static,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let vault = tmp.path().join("vault");
    let cfg = tmp.path().join("cfg");
    let cache = tmp.path().join("cache");
    fs::create_dir_all(&vault).expect("mkdir vault");
    fs::create_dir_all(&cfg).expect("mkdir cfg");
    fs::create_dir_all(&cache).expect("mkdir cache");
    for (rel, body) in vault_files {
        let p = vault.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(&p, body).expect("write note");
    }
    let core = WorkspaceCore::in_directories(
        cfg.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
    )
    .expect("core");
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let f_cell = RefCell::new(Some(f));
    let panic_cell: Rc<RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(RefCell::new(None));
    let panic_slot = Rc::clone(&panic_cell);
    let core_cell = RefCell::new(Some(core));
    app.connect_activate(move |app| {
        let Some(f) = f_cell.borrow_mut().take() else {
            return;
        };
        let core = core_cell.borrow_mut().take().expect("core once");
        let services = AppServices::init_for_test(core);
        let win = HortusWindow::new_with_services(
            app,
            CliOptions {
                vault: Some(vault.clone()),
                ..CliOptions::default()
            },
            Some(Arc::clone(&services)),
        );
        win.inner.window.set_default_size(width, height);
        win.present();
        assert!(pump_until(4000, || {
            win.inner.state.borrow().vault_root().is_some()
                && win.inner.state.borrow().scan_complete
        }));
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(win, services, vault.clone());
        }));
        if let Err(payload) = res {
            *panic_slot.borrow_mut() = Some(payload);
        }
        app.quit();
    });
    let _ = app.run_with_args::<&str>(&[]);
    drop(tmp);
    if let Some(payload) = panic_cell.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn close_test_window(win: HortusWindow) {
    win.inner.state.borrow_mut().close_approved = true;
    win.inner.window.close();
    pump_ms(80);
}

fn contains_hex_color_literal(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i = start;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    let inner = &line[start..i];
                    if let Some(hex) = inner.strip_prefix('#')
                        && (3..=8).contains(&hex.len())
                        && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return true;
                    }
                    break;
                }
                i += 1;
            }
        }
        i += 1;
    }
    false
}

fn find_descendant(
    root: &gtk4::Widget,
    pred: &impl Fn(&gtk4::Widget) -> bool,
) -> Option<gtk4::Widget> {
    if pred(root) {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_descendant(&c, pred) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn render_symbolic_rgba_bytes(
    renderer: &gtk4::gsk::Renderer,
    icon: &impl IsA<gtk4::SymbolicPaintable>,
    size: i32,
    fg: gdk::RGBA,
) -> Vec<u8> {
    let snap = gtk4::Snapshot::new();
    icon.snapshot_symbolic(
        snap.upcast_ref::<gdk::Snapshot>(),
        f64::from(size),
        f64::from(size),
        &[fg],
    );
    let node = snap.to_node().expect("symbolic icon render node");
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, size as f32, size as f32);
    let tex = renderer.render_texture(&node, Some(&bounds));
    let stride = (size * 4) as usize;
    let mut buf = vec![0u8; stride * size as usize];
    tex.download(&mut buf, stride);
    buf
}

fn render_widget_rgba_bytes(widget: &gtk4::Widget) -> (i32, i32, Vec<u8>) {
    let w = widget.width().max(1);
    let h = widget.height().max(1);
    let renderer = gtk4::prelude::NativeExt::renderer(&widget.native().expect("widget native"))
        .expect("renderer");
    let paintable = gtk4::WidgetPaintable::new(Some(widget));
    let snap = gtk4::Snapshot::new();
    paintable.snapshot(&snap, f64::from(w), f64::from(h));
    let node = snap.to_node().expect("widget render node");
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
    let tex = renderer.render_texture(&node, Some(&bounds));
    let stride = (w * 4) as usize;
    let mut buf = vec![0u8; stride * h as usize];
    tex.download(&mut buf, stride);
    (w, h, buf)
}

#[test]
fn m1_css_and_rust_color_radius_and_hc_contracts() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let css_dir = manifest_dir.join("src/platform/style/css");
    let allowed_radii = ["0", "0px", "4px", "6px", "8px", "12px", "999px"];
    let mut css_count = 0usize;
    for entry in fs::read_dir(&css_dir).expect("read css dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("css") {
            continue;
        }
        css_count += 1;
        let text = fs::read_to_string(&path).expect("read css");
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            assert!(
                !trimmed.contains("@media"),
                "CSS must not use @media in {}:{}",
                path.display(),
                idx + 1
            );
            assert!(
                !trimmed.contains("rgb(") && !trimmed.contains("rgba("),
                "CSS must not hardcode rgb()/rgba() in {}:{}",
                path.display(),
                idx + 1
            );
            let bytes = trimmed.as_bytes();
            for (pos, &b) in bytes.iter().enumerate() {
                if b == b'#' && pos + 3 < bytes.len() {
                    let rest = &trimmed[pos + 1..];
                    let hex_len = rest.chars().take_while(|c| c.is_ascii_hexdigit()).count();
                    assert!(
                        hex_len < 3,
                        "CSS must not hardcode hex color in {}:{}: {trimmed}",
                        path.display(),
                        idx + 1
                    );
                }
            }
            if let Some(rest) = trimmed.strip_prefix("border-radius:") {
                let value = rest.split(';').next().unwrap_or("").trim();
                for tok in value.split_whitespace() {
                    assert!(
                        allowed_radii.contains(&tok),
                        "non-5-tier border-radius {tok:?} in {}:{}: {trimmed}",
                        path.display(),
                        idx + 1
                    );
                }
            }
            assert!(
                trimmed != "outline: none;" && !trimmed.starts_with("outline: none;"),
                "bare outline: none blocks keyboard focus in {}:{}: {trimmed}",
                path.display(),
                idx + 1
            );
        }
    }
    assert!(css_count >= 5, "expected css files under style/css");
    assert!(
        BASE_CSS.contains(":focus-visible"),
        "BASE_CSS must include global :focus-visible focus ring rules"
    );

    // 生产与自动化 .rs（不再跳过 automation/）除 palette.rs 与 terminal/theme.rs ANSI 色表外
    // 不得散落 RGBA 字面量或 "#hex" 色值字符串字面量
    let src_dir = manifest_dir.join("src");
    fn scan_rs(dir: &Path) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name == "test_support" {
                    continue;
                }
                scan_rs(&path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let rel = path.to_string_lossy();
            if rel.ends_with("_tests.rs") || rel.ends_with("platform/style/palette.rs") {
                continue;
            }
            let text = fs::read_to_string(&path).expect("read rs");
            let prod = text
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or(&text)
                .split("#[cfg(test)]\n#[path =")
                .next()
                .unwrap_or(&text);
            for (idx, line) in prod.lines().enumerate() {
                let s = line.trim();
                if s.starts_with("//") || rel.ends_with("terminal/theme.rs") {
                    continue;
                }
                assert!(
                    !s.contains("gdk::RGBA::new(")
                        && !s.contains("RGBA::BLACK")
                        && !s.contains("RGBA::WHITE"),
                    "hardcoded RGBA literal outside palette.rs at {}:{}: {s}",
                    path.display(),
                    idx + 1
                );
                assert!(
                    !contains_hex_color_literal(s),
                    "hardcoded hex color literal outside palette.rs at {}:{}: {s}",
                    path.display(),
                    idx + 1
                );
            }
        }
    }
    scan_rs(&src_dir);

    // 亮/暗/高对比度与自定义强调色语义色板真实对比度阈值契约
    let orange_accent = gdk::RGBA::new(0.92, 0.38, 0.0, 1.0);
    for dark in [false, true] {
        let page_bg = if dark {
            ADWAITA_DARK_BG
        } else {
            ADWAITA_LIGHT_BG
        };
        let normal = palette_for_theme_with(dark, DEFAULT_ACCENT_RGBA, false);
        let hc = palette_for_theme_with(dark, DEFAULT_ACCENT_RGBA, true);
        let normal_orange = palette_for_theme_with(dark, orange_accent, false);
        let hc_orange = palette_for_theme_with(dark, orange_accent, true);

        assert_ne!(
            normal.find_match_bg, normal.find_current_bg,
            "find_match and find_current must differ"
        );
        assert_ne!(
            hc.find_match_bg, hc.find_current_bg,
            "HC find_match and find_current must differ"
        );
        assert_ne!(
            normal.find_match_bg, hc.find_match_bg,
            "find_match_bg must respond to high_contrast"
        );
        assert!(
            hc.find_current_bg.alpha() > normal.find_current_bg.alpha(),
            "HC find_current_bg alpha must exceed normal (dark={dark})"
        );
        assert!(
            contrast_ratio(&normal_orange.link, &page_bg) >= 4.5,
            "orange accent link contrast must be >= 4.5 (dark={dark})"
        );
        assert!(
            contrast_ratio(&hc_orange.link, &page_bg) >= 6.5,
            "HC orange accent link contrast must be >= 6.5 (dark={dark})"
        );
        assert_ne!(
            normal.link, normal_orange.link,
            "link color must react to custom accent color (dark={dark})"
        );

        let n_ctx = ThemeContext {
            is_dark: dark,
            high_contrast: false,
            accent: DEFAULT_ACCENT_RGBA,
        };
        let hc_ctx = ThemeContext {
            is_dark: dark,
            high_contrast: true,
            accent: DEFAULT_ACCENT_RGBA,
        };
        let (n_math_bg, n_math_fg) = math_fallback_colors(n_ctx);
        let (hc_math_bg, hc_math_fg) = math_fallback_colors(hc_ctx);
        let n_math_eff = composite_over(&n_math_bg, &page_bg);
        let hc_math_eff = composite_over(&hc_math_bg, &page_bg);
        assert_ne!(n_math_fg, hc_math_fg, "math fallback fg must respond to HC");
        assert!(
            contrast_ratio(&n_math_fg, &n_math_eff) >= 4.5,
            "math fallback contrast must be >= 4.5 (dark={dark}): {}",
            contrast_ratio(&n_math_fg, &n_math_eff)
        );
        assert!(
            contrast_ratio(&hc_math_fg, &hc_math_eff) >= 6.5,
            "HC math fallback contrast must be >= 6.5 (dark={dark}): {}",
            contrast_ratio(&hc_math_fg, &hc_math_eff)
        );

        let (n_fill, n_border) = diagram_hover_colors(n_ctx);
        let (hc_fill, hc_border) = diagram_hover_colors(hc_ctx);
        assert!(
            hc_fill.alpha() > n_fill.alpha() && hc_border.alpha() > n_border.alpha(),
            "diagram hover HC fill/border alpha must exceed normal (dark={dark})"
        );

        let (_, _, _, callout_title, _, callout_surface) =
            callout_palette_tokens(Some(255.0), hc_ctx);
        assert!(
            contrast_ratio(&callout_title, &callout_surface) >= 6.5,
            "HC callout title contrast must be >= 6.5 (dark={dark})"
        );
        let n_focus = focus_canvas_bg(n_ctx);
        let hc_focus = focus_canvas_bg(hc_ctx);
        assert_ne!(n_focus, hc_focus, "focus canvas bg must respond to HC");
        if dark {
            assert!(relative_luminance(&hc_focus) < 0.05);
        } else {
            assert!(relative_luminance(&hc_focus) > 0.95);
        }
    }

    run_on_gtk_test_thread("lnx160b_m1_live_theme_updates", move || {
        let guard = GtkLogGuard::install();
        let sm = adw::StyleManager::default();
        let prev_scheme = sm.color_scheme();
        sm.set_color_scheme(adw::ColorScheme::ForceLight);

        // 1. FormatActionSymbolicIcon 与 TableActionSymbolicIcon：像素差异 + invalidate-contents 实时通知
        let fmt_icon = FormatActionSymbolicIcon::with_size(
            FormatIconKind::for_action(MarkdownFormatAction::Bold),
            16,
        );
        let tbl_icon = TableActionSymbolicIcon::new(TableIconKind::RowBelow);
        assert!(fmt_icon.intrinsic_width() > 0 && tbl_icon.intrinsic_width() > 0);

        let fmt_invalidated = Rc::new(Cell::new(0usize));
        let tbl_invalidated = Rc::new(Cell::new(0usize));
        {
            let fi = Rc::clone(&fmt_invalidated);
            fmt_icon.connect_invalidate_contents(move |_| fi.set(fi.get() + 1));
            let ti = Rc::clone(&tbl_invalidated);
            tbl_icon.connect_invalidate_contents(move |_| ti.set(ti.get() + 1));
        }
        let fmt_img = gtk4::Image::from_paintable(Some(&fmt_icon));
        let tbl_img = gtk4::Image::from_paintable(Some(&tbl_icon));
        bind_paintable_theme_invalidation(&fmt_img, &fmt_icon);
        bind_paintable_theme_invalidation(&tbl_img, &tbl_icon);

        let host_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        host_box.append(&fmt_img);
        host_box.append(&tbl_img);
        let icon_win = gtk4::Window::new();
        icon_win.set_default_size(240, 120);
        icon_win.set_child(Some(&host_box));
        icon_win.present();
        pump_ms(80);

        let renderer = gtk4::prelude::NativeExt::renderer(&icon_win).expect("icon_win renderer");
        let fg_dark = gdk::RGBA::new(0.10, 0.12, 0.16, 1.0);
        let fg_orange = orange_accent;
        assert_ne!(
            render_symbolic_rgba_bytes(&renderer, &fmt_icon, 16, fg_dark),
            render_symbolic_rgba_bytes(&renderer, &fmt_icon, 16, fg_orange),
            "FormatActionSymbolicIcon rendered pixels must update with foreground color"
        );
        assert_ne!(
            render_symbolic_rgba_bytes(&renderer, &tbl_icon, 16, fg_dark),
            render_symbolic_rgba_bytes(&renderer, &tbl_icon, 16, fg_orange),
            "TableActionSymbolicIcon rendered pixels must update with foreground color"
        );

        let fmt_before = fmt_invalidated.get();
        let tbl_before = tbl_invalidated.get();
        sm.set_color_scheme(adw::ColorScheme::ForceDark);
        pump_ms(60);
        assert!(
            fmt_invalidated.get() > fmt_before,
            "FormatActionSymbolicIcon must fire invalidate-contents on dark mode switch"
        );
        assert!(
            tbl_invalidated.get() > tbl_before,
            "TableActionSymbolicIcon must fire invalidate-contents on dark mode switch"
        );
        sm.set_color_scheme(adw::ColorScheme::ForceLight);
        pump_ms(40);
        icon_win.close();
        pump_ms(40);

        // 2. InlineMarkdownSurface::apply_theme：切换亮/暗、high_contrast 与自定义强调色实时更新 link 标签色与下划线
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&cfg).expect("mkdir cfg");
        fs::create_dir_all(&cache).expect("mkdir cache");
        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");
        let engine = DiagramEngine::new().expect("DiagramEngine::new");
        let math_svc = Arc::new(MathRenderService::new());
        let req = PrepareInlineMarkdownRequest {
            markdown: "see [[Alpha]] note".into(),
            virtual_doc_id: "inline-theme.md".into(),
            vault_root: None,
            handle: None,
            diagram_engine: Arc::clone(&engine),
            math_service: Arc::clone(&math_svc),
            content_width: 480.0,
            font_size: 14.0,
            dark: false,
            request_generation: 1,
            main_thread: std::thread::current().id(),
        };
        let prepared = std::thread::spawn(move || prepare_inline_markdown_bg(&req))
            .join()
            .expect("join prepare")
            .expect("prepare inline markdown");
        let env = ReadingEnv {
            note_path: "inline-theme.md".into(),
            shared_note_path: Rc::new(RefCell::new("inline-theme.md".into())),
            vault_root: String::new(),
            core: Arc::clone(&core),
            handle: None,
            diagram_engine: Arc::clone(&engine),
            math_service: Arc::clone(&math_svc),
            font_size: 14.0,
            content_width: 480.0,
            ancestors: Vec::new(),
            parent_window: None,
            scrolled: None,
            callbacks: EmbedCallbacks {
                on_open_note: Rc::new(|_, _| {}),
                on_open_external: Rc::new(|_| {}),
                on_open_tag: Rc::new(|_| {}),
                on_export_diagram: Rc::new(|_, _| {}),
                on_open_focus: Rc::new(|_, _| {}),
            },
            on_double_click: None,
            on_open_tag: Rc::new(|_| {}),
        };
        let surface = build_inline_markdown_body(&prepared, &env, None);
        let (_, buf) = surface
            .text_views()
            .into_iter()
            .next()
            .expect("inline surface text view");
        let tag_table = buf.tag_table();
        let link_tag = tag_table
            .lookup("link")
            .expect("link tag in inline surface");

        let light_default_ctx = ThemeContext {
            is_dark: false,
            high_contrast: false,
            accent: DEFAULT_ACCENT_RGBA,
        };
        let light_orange_hc_ctx = ThemeContext {
            is_dark: false,
            high_contrast: true,
            accent: orange_accent,
        };
        let dark_default_ctx = ThemeContext {
            is_dark: true,
            high_contrast: false,
            accent: DEFAULT_ACCENT_RGBA,
        };
        surface.apply_theme(light_default_ctx);
        let fg_light_default = link_tag.foreground_rgba().expect("link fg light");
        assert_eq!(link_tag.underline(), pango::Underline::None);
        surface.apply_theme(light_orange_hc_ctx);
        let fg_light_orange_hc = link_tag.foreground_rgba().expect("link fg orange hc");
        assert_eq!(link_tag.underline(), pango::Underline::Single);
        assert_ne!(
            fg_light_default, fg_light_orange_hc,
            "InlineMarkdownSurface link color must update for custom accent + HC"
        );
        surface.apply_theme(dark_default_ctx);
        let fg_dark = link_tag.foreground_rgba().expect("link fg dark");
        assert_eq!(link_tag.underline(), pango::Underline::None);
        assert_ne!(
            fg_light_default, fg_dark,
            "InlineMarkdownSurface link color must update for dark theme"
        );
        surface.teardown();

        // 3. DiagramCard 静态缓存随主题切换失效重建 + FocusController 画布底色随亮/暗实时切换
        let d_src: Arc<str> = Arc::from("flowchart LR\n  A[One] --> B[Two]\n");
        let scene = render_block_with_engine(
            &engine,
            &d_src,
            true,
            520.0,
            &[],
            DiagramIdentity {
                document: "theme.md".into(),
                block: 1,
                revision: 1,
                dark: false,
                font_generation: 0,
                request_generation: 1,
            },
            None,
        )
        .expect("render diagram");
        let card = build_diagram_card(
            "theme.md".into(),
            Arc::clone(&d_src),
            true,
            RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: d_src.len() as u64,
                previous: scene.previous.clone(),
                scene: Some(scene.clone()),
                failure: None,
                collapsed: Vec::new(),
            },
            Arc::clone(&engine),
            DiagramCallbacks {
                on_collapse_changed: Rc::new(|_, _, _| {}),
                on_scene_updated: Rc::new(|_, _| {}),
                on_open_link: Rc::new(|_, _| {}),
                on_focus: Rc::new(|_| {}),
                on_export: Rc::new(|_, _| {}),
            },
            520.0,
        );
        let d_win = gtk4::Window::new();
        d_win.set_default_size(640, 320);
        d_win.set_child(Some(card.widget()));
        d_win.present();
        pump_ms(120);
        let (builds_light, _) = card
            .static_cache_stats_for_test()
            .expect("cache stats light");
        assert!(builds_light >= 1, "expected initial static cache build");
        sm.set_color_scheme(adw::ColorScheme::ForceDark);
        pump_ms(140);
        let (builds_dark, _) = card
            .static_cache_stats_for_test()
            .expect("cache stats dark");
        assert!(
            builds_dark > builds_light,
            "DiagramCard static cache must invalidate and rebuild on dark mode switch ({builds_light} -> {builds_dark})"
        );
        d_win.close();
        pump_ms(40);

        let focus = FocusController::new();
        let f_win = gtk4::Window::new();
        f_win.set_default_size(480, 320);
        f_win.set_child(Some(focus.root()));
        f_win.present();
        focus.open(
            FocusRequest {
                vault_root: String::new(),
                note_path: "theme.md".into(),
                ordinal: 1,
                source: d_src.to_string(),
                mmd: true,
                collapsed: Vec::new(),
                scene,
                core,
                engine,
                persist_state: false,
            },
            FocusCallbacks {
                on_collapse_changed: Rc::new(|_, _, _| {}),
                on_open_link: Rc::new(|_, _| {}),
                on_source: None,
                on_export: Rc::new(|_, _| {}),
                on_exit: Rc::new(|| {}),
            },
        );
        sm.set_color_scheme(adw::ColorScheme::ForceLight);
        pump_ms(100);
        let f_da = focus.drawing_area_for_test();
        let (fw_l, _, light_bytes) = render_widget_rgba_bytes(f_da.upcast_ref());
        let light_corner = (
            light_bytes[(2 * fw_l as usize + 2) * 4],
            light_bytes[(2 * fw_l as usize + 2) * 4 + 1],
            light_bytes[(2 * fw_l as usize + 2) * 4 + 2],
        );
        sm.set_color_scheme(adw::ColorScheme::ForceDark);
        pump_ms(100);
        let (fw_d, _, dark_bytes) = render_widget_rgba_bytes(f_da.upcast_ref());
        let dark_corner = (
            dark_bytes[(2 * fw_d as usize + 2) * 4],
            dark_bytes[(2 * fw_d as usize + 2) * 4 + 1],
            dark_bytes[(2 * fw_d as usize + 2) * 4 + 2],
        );
        assert_ne!(
            light_corner, dark_corner,
            "FocusController canvas background must switch live between light and dark"
        );
        assert!(
            light_corner.0 > 200 && dark_corner.0 < 60,
            "FocusController canvas bg luminance mismatch: light={light_corner:?} dark={dark_corner:?}"
        );
        f_win.close();
        sm.set_color_scheme(prev_scheme);
        pump_ms(40);
        guard.assert_zero_warnings("m1_live_theme_updates");
    });
}

#[test]
fn m2_shared_ui_primitives_symbolic_status_and_diagram_a11y_and_cache() {
    run_on_gtk_test_thread("lnx160b_m2_ui_a11y", || {
        let guard = GtkLogGuard::install();

        // 1. 共享 ui/ 原语基线
        let banner = InlineBanner::new(
            "hortus-test-banner",
            Some("dialog-warning-symbolic"),
            BannerTone::Warning,
            true,
            Some(tr(Key::AgentDismissTooltip)),
        );
        assert!(banner.icon.is_some());
        assert!(banner.dismiss_button.is_some());
        banner.set_tone(BannerTone::Error);
        assert!(banner.root.has_css_class("hortus-notice-error"));
        let adw_b = build_adw_banner("test", Some(tr(Key::AgentDismissTooltip)));
        assert!(!adw_b.is_revealed());
        let _empty = build_empty_status_page(
            Some("dialog-information-symbolic"),
            "title",
            Some("desc"),
            None::<&gtk4::Widget>,
            None,
        );
        let _hint = build_compact_empty_hint("empty");
        let _filter = build_filter_entry("filter", "filter", None);

        // 2. agent/cards.rs 状态位使用符号图标控件，而非裸 Unicode "…/✓/✕" 拼入文本
        let tool_card = ToolCard::new_from_transcript("read_file", None, Some("done".into()), "");
        assert!(
            tool_card.has_visible_status_icon(),
            "tool card status must display symbolic icon"
        );
        let status_txt = tool_card.status_label_text();
        assert!(
            !status_txt.contains('✓') && !status_txt.contains('✕') && !status_txt.contains('…'),
            "tool status label must not use raw Unicode glyphs: {status_txt:?}"
        );

        // 3. HistoryPopover 实际挂载共享筛选输入框与内联横幅
        let history = HistoryPopover::new();
        let history_child = history
            .popover()
            .child()
            .expect("history popover must have child widget");
        assert!(
            find_descendant(&history_child, &|w| {
                w.is::<gtk4::SearchEntry>()
                    && w.has_css_class("hortus-filter-entry")
                    && w.has_css_class("hortus-agent-history-search")
            })
            .is_some(),
            "HistoryPopover must mount crate::ui::build_filter_entry"
        );
        assert!(
            find_descendant(&history_child, &|w| {
                w.has_css_class("hortus-inline-banner")
                    && w.has_css_class("hortus-agent-history-banner")
            })
            .is_some(),
            "HistoryPopover must mount crate::ui::InlineBanner"
        );

        // 4. 真实隔离窗口验证 AgentPanel / ToolDock / Knowledge / files/dialogs.rs 原生原语挂载
        with_isolated_window(
            "io.github.groundgrounder.Hortus.TestLnx160b.Panels",
            &[("Solo.md", "# Solo\n\nNo backlinks here.\n".into())],
            960,
            700,
            |win, _svcs, _vault| {
                win.inner.open_note_at("Solo.md", None);
                assert!(pump_until(4000, || {
                    win.inner.state.borrow().tabs.contains_key("Solo.md")
                }));
                let panels = win.inner.panels();

                // AgentPanel: adw::StatusPage 欢迎空态 + InlineBanner 错误横幅
                let agent_root: gtk4::Widget = panels.agent_panel.root().clone().upcast();
                assert!(
                    find_descendant(&agent_root, &|w| {
                        w.is::<adw::StatusPage>()
                            && w.has_css_class("hortus-empty-state")
                            && w.has_css_class("hortus-agent-welcome")
                    })
                    .is_some(),
                    "AgentPanel must mount adw::StatusPage welcome state via crate::ui"
                );
                assert!(
                    find_descendant(&agent_root, &|w| {
                        w.has_css_class("hortus-inline-banner")
                            && w.has_css_class("hortus-agent-error-banner")
                    })
                    .is_some(),
                    "AgentPanel must mount InlineBanner error banner via crate::ui"
                );

                // ToolDock: 共享空态 adw::StatusPage
                let dock_empty = find_descendant(win.inner.window.upcast_ref(), &|w| {
                    w.is::<adw::StatusPage>()
                        && w.has_css_class("hortus-empty-state")
                        && w.has_css_class("hortus-tool-empty")
                });
                assert!(
                    dock_empty.is_some(),
                    "ToolDock must mount crate::ui::build_empty_status_page"
                );

                // Knowledge: SearchPanel 共享筛选框 + BacklinksPanel 紧凑空态提示
                let search_root: gtk4::Widget = panels.search_panel.root().clone().upcast();
                assert!(
                    find_descendant(&search_root, &|w| {
                        w.is::<gtk4::SearchEntry>() && w.has_css_class("hortus-filter-entry")
                    })
                    .is_some(),
                    "SearchPanel must mount crate::ui::build_filter_entry"
                );
                let backlinks_root: gtk4::Widget = panels.backlinks_panel.root().clone().upcast();
                assert!(
                    pump_until(4000, || {
                        find_descendant(&backlinks_root, &|w| {
                            w.is::<gtk4::Label>() && w.has_css_class("hortus-empty-state-hint")
                        })
                        .is_some()
                    }),
                    "BacklinksPanel must mount crate::ui::build_compact_empty_hint for empty backlinks"
                );
                let tags_root: gtk4::Widget = panels.tags_panel.root().clone().upcast();
                assert!(
                    find_descendant(&tags_root, &|w| { w.is::<gtk4::SearchEntry>() }).is_some(),
                    "TagsPanel must mount search entry"
                );

                // files/dialogs.rs: 重命名对话框包含原生 adw::SwitchRow
                let handle = win
                    .inner
                    .state
                    .borrow()
                    .vault_handle()
                    .expect("vault handle");
                crate::files::dialogs::prompt_rename(
                    &win.inner.window,
                    handle,
                    "Solo.md".into(),
                    false,
                    None,
                    Rc::new(|_, _| {}),
                );
                pump_ms(120);
                let dlg = win
                    .inner
                    .window
                    .visible_dialog()
                    .expect("rename dialog must be presented");
                assert!(
                    find_descendant(dlg.upcast_ref(), &|w| w.is::<adw::SwitchRow>()).is_some(),
                    "files/dialogs.rs rename dialog must use native adw::SwitchRow"
                );
                dlg.force_close();
                pump_ms(60);

                close_test_window(win);
            },
        );

        // 5. DiagramCard 键盘可聚焦、AT-SPI 角色/标签文本、以及静态 Cairo 图层缓存命中
        let engine = DiagramEngine::new().expect("DiagramEngine::new");
        let src: Arc<str> = Arc::from("flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]\n");
        let scene = render_block_with_engine(
            &engine,
            &src,
            true,
            760.0,
            &[],
            DiagramIdentity {
                document: "cache.md".into(),
                block: 1,
                revision: 1,
                dark: false,
                font_generation: 0,
                request_generation: 1,
            },
            None,
        )
        .expect("render diagram");
        let focus_hits = Rc::new(Cell::new(0usize));
        let focus_hits_cb = Rc::clone(&focus_hits);
        let card = build_diagram_card(
            "cache.md".into(),
            Arc::clone(&src),
            true,
            RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: src.len() as u64,
                previous: scene.previous.clone(),
                scene: Some(scene),
                failure: None,
                collapsed: Vec::new(),
            },
            engine,
            DiagramCallbacks {
                on_collapse_changed: Rc::new(|_, _, _| {}),
                on_scene_updated: Rc::new(|_, _| {}),
                on_open_link: Rc::new(|_, _| {}),
                on_focus: Rc::new(move |_| focus_hits_cb.set(focus_hits_cb.get() + 1)),
                on_export: Rc::new(|_, _| {}),
            },
            760.0,
        );
        let da = card.drawing_area_for_test().expect("diagram drawing area");
        assert!(da.is_focusable(), "DiagramCard canvas must be focusable");
        assert_eq!(da.accessible_role(), gtk4::AccessibleRole::Group);
        assert_eq!(
            card.accessible_label_for_test(),
            Some(tr(Key::DiagramFocusBtnTooltip)),
            "DiagramCard AT-SPI Label must match DiagramFocusBtnTooltip"
        );

        let win = gtk4::Window::new();
        win.set_default_size(820, 400);
        win.set_child(Some(card.widget()));
        win.present();
        pump_ms(120);

        let ctrls = da.observe_controllers();
        let key_ctrl = (0..ctrls.n_items())
            .filter_map(|i| ctrls.item(i))
            .find_map(|obj| obj.downcast::<gtk4::EventControllerKey>().ok())
            .expect("DiagramCard must attach EventControllerKey");
        let handled_ret = key_ctrl.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk4::glib::translate::IntoGlib::into_glib(gdk::Key::Return),
                &0u32,
                &gdk::ModifierType::empty(),
            ],
        );
        let handled_space = key_ctrl.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk4::glib::translate::IntoGlib::into_glib(gdk::Key::space),
                &0u32,
                &gdk::ModifierType::empty(),
            ],
        );
        assert!(handled_ret && handled_space, "Enter/Space must be handled");
        assert_eq!(
            focus_hits.get(),
            2,
            "Enter and Space must activate DiagramCard action callback"
        );

        card.trigger_hover_draw_for_test(Some(0));
        pump_ms(80);
        card.trigger_hover_draw_for_test(None);
        pump_ms(80);
        let (builds, hits) = card
            .static_cache_stats_for_test()
            .expect("static cache stats");
        assert_eq!(builds, 1, "hover redraws must reuse cached static surface");
        assert!(
            hits >= 1,
            "expected at least 1 static surface cache hit during hover redraws, got {hits}"
        );
        win.close();
        pump_ms(40);
        guard.assert_zero_warnings("m2_ui_a11y");
    });
}

#[test]
fn m3_virtualized_500_row_table_reading_and_editing_narrow_and_wide() {
    run_on_gtk_test_thread("lnx160b_m3_big_table", || {
        let guard = GtkLogGuard::install();
        let mut md = String::from("# Big Table\n\n");
        md.push_str("| C0 | C1 | C2 | C3 | C4 | C5 | C6 | C7 |\n");
        md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");
        for r in 0..500 {
            md.push_str(&format!(
                "| R{r}C0 | val_{r}_1 | val_{r}_2 | val_{r}_3 | val_{r}_4 | val_{r}_5 | val_{r}_6 | val_{r}_7 |\n"
            ));
        }

        with_isolated_window(
            "io.github.groundgrounder.Hortus.TestLnx160b.Table",
            &[("BigTable.md", md)],
            920,
            720,
            |win, _svcs, _vault| {
                win.inner.open_note_at("BigTable.md", None);
                assert!(pump_until(8000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("BigTable.md")
                        .is_some_and(|t| t.reading_loaded && t.reading.is_some())
                }));
                pump_ms(160);

                let (tbl, reading_scrolled) = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("BigTable.md").expect("tab");
                    let tbl = tab
                        .reading
                        .as_ref()
                        .expect("reading")
                        .table_blocks_for_test()
                        .into_iter()
                        .next()
                        .expect("reading table block");
                    (tbl, tab.reading_scrolled.clone())
                };
                assert!(
                    tbl.is_virtualized(),
                    "500-row reading table must virtualize"
                );
                assert_eq!(tbl.total_row_count(), 501);
                assert!(
                    tbl.mounted_data_row_count() <= 64,
                    "initial reading mounted rows too high: {}",
                    tbl.mounted_data_row_count()
                );

                // 驱动真实 ScrolledWindow vadjustment 滚至中部与底部（宽栏与 280px 窄栏）
                for width in [820.0, 280.0] {
                    tbl.relayout_to_width(width);
                    pump_ms(80);
                    let adj = reading_scrolled.vadjustment();
                    let max_v = (adj.upper() - adj.page_size()).max(0.0);
                    assert!(
                        max_v > 500.0,
                        "reading table must be scrollable (max={max_v})"
                    );
                    adj.set_value(0.0);
                    pump_ms(80);
                    let top_range = tbl.mounted_range();

                    adj.set_value(max_v * 0.5);
                    pump_ms(100);
                    let mid_range = tbl.mounted_range();
                    assert!(
                        mid_range.0 > top_range.0 && tbl.mounted_data_row_count() <= 64,
                        "reading mid scroll must advance window (w={width}): {top_range:?} -> {mid_range:?}"
                    );

                    adj.set_value(max_v);
                    pump_ms(100);
                    let bot_range = tbl.mounted_range();
                    assert!(
                        bot_range.0 > mid_range.0 && tbl.mounted_data_row_count() <= 64,
                        "reading bottom scroll must advance window (w={width}): {mid_range:?} -> {bot_range:?}"
                    );
                }

                // 切入实时预览编辑态：从首屏格通过键盘导航跨越可见视口并进入第 60 行，断言外层自动滚动与文档写回
                win.inner.switch_edit_mode();
                assert!(pump_until(8000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("BigTable.md")
                        .is_some_and(|t| !t.live_preview_blocks.table_cards().is_empty())
                }));
                pump_ms(200);
                let (blocks, edit_scrolled, edit_buf, edit_view, session) = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("BigTable.md").unwrap();
                    (
                        tab.live_preview_blocks.clone(),
                        tab.edit_scrolled.clone(),
                        tab.edit_buffer.clone(),
                        tab.edit_view.clone(),
                        tab.session.clone().expect("document session"),
                    )
                };
                let edit_card = blocks.table_cards()[0].clone();
                assert!(
                    edit_card.is_virtualized(),
                    "500-row editing table must virtualize"
                );
                assert!(
                    edit_card.mounted_data_row_count() <= 64,
                    "editing table mounted rows too high: {}",
                    edit_card.mounted_data_row_count()
                );

                // 激活首屏 (1, 2) 并通过键盘 Return/DownEdge 逐行下移至第 60 行
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 2));
                pump_ms(120);
                // 若大表超过编辑视口高度被 LiveBlockSlot 纵向容器限高，则该容器即为真实外层纵向 ScrolledWindow
                let table_vscroll = {
                    let mut cur = edit_card.grid_widget().parent();
                    let mut found = edit_scrolled.clone();
                    while let Some(w) = cur {
                        if let Ok(sw) = w.clone().downcast::<gtk4::ScrolledWindow>() {
                            let (_, vpol) = sw.policy();
                            if vpol != gtk4::PolicyType::Never {
                                found = sw;
                                break;
                            }
                        }
                        cur = w.parent();
                    }
                    found
                };
                // 活动单元格编辑期间滚轮滑窗挂载：输入草稿保持焦点滚至中下部（约第 250 行），
                // 断言窗口前移、挂载行数有界、活动编辑器仍 mapped 且草稿完好保留，随后滚回顶部继续键盘导航
                assert_eq!(edit_card.active_coords(), Some((1, 2)));
                let init_tv = blocks
                    .active_table_text_view()
                    .expect("initial (1, 2) text view");
                init_tv.buffer().set_text("active_scroll_draft");
                pump_ms(60);
                let top_edit_range = edit_card.mounted_range();
                let edit_adj = table_vscroll.vadjustment();
                let edit_max_v = (edit_adj.upper() - edit_adj.page_size()).max(0.0);
                assert!(
                    edit_max_v > 1000.0,
                    "editing 500-row table must be scrollable (max={edit_max_v})"
                );
                edit_adj.set_value(edit_max_v * 0.5);
                pump_ms(120);
                let mid_edit_range = edit_card.mounted_range();
                assert!(
                    mid_edit_range.0 > top_edit_range.0 + 100 && mid_edit_range.1 > 200,
                    "scrolling while editing row 1 must advance window to mid-lower rows: {top_edit_range:?} -> {mid_edit_range:?}"
                );
                assert!(
                    edit_card.mounted_data_row_count() <= 64,
                    "editing table mounted rows exceeded cap while scrolling with active cell: {}",
                    edit_card.mounted_data_row_count()
                );
                assert_eq!(
                    edit_card.active_coords(),
                    Some((1, 2)),
                    "active cell coords must stay (1, 2) during out-of-window scroll"
                );
                assert_eq!(
                    edit_card.current_draft(),
                    Some((1, 2, "active_scroll_draft".to_string())),
                    "active cell draft must be preserved during out-of-window scroll"
                );
                assert!(
                    edit_card
                        .active_text_view()
                        .is_some_and(|tv| tv.is_mapped()),
                    "active cell TextView must stay mapped during out-of-window scroll"
                );
                edit_adj.set_value(0.0);
                pump_ms(120);
                assert!(
                    (edit_card.mounted_range().0..edit_card.mounted_range().1).contains(&1),
                    "scrolling back to top must include active row 1 in mounted window"
                );
                assert_eq!(edit_card.active_coords(), Some((1, 2)));
                assert_eq!(
                    edit_card.current_draft(),
                    Some((1, 2, "active_scroll_draft".to_string()))
                );

                let initial_v = table_vscroll.vadjustment().value();
                for step in 0..59 {
                    let action = if step % 2 == 0 {
                        TableCellKeyAction::ReturnNextRow
                    } else {
                        TableCellKeyAction::DownEdge
                    };
                    assert!(
                        blocks.dispatch_table_key_for_test(action),
                        "keyboard navigation failed at step {step}"
                    );
                    if step % 10 == 9 || step == 58 {
                        pump_ms(40);
                    }
                }
                pump_ms(120);
                let after_v = table_vscroll.vadjustment().value();
                assert!(
                    after_v > initial_v + 100.0,
                    "keyboard navigation to row 60 must auto-scroll table vertical ScrolledWindow: {initial_v} -> {after_v}"
                );
                assert!(
                    edit_card.mounted_data_row_count() <= 64,
                    "editing table mounted rows exceeded cap after keyboard nav: {}",
                    edit_card.mounted_data_row_count()
                );
                let (ws, we) = edit_card.mounted_range();
                assert!(
                    (ws..we).contains(&60),
                    "mounted window {ws}..{we} must contain keyboard-navigated row 60"
                );

                // 在活动格 TextView 写入新文本并失焦收口，核验 edit_buffer 与 DocumentSession 同步写回
                let tv = blocks.active_table_text_view().expect("row 60 text view");
                tv.buffer().set_text("kbd_row60_ok");
                edit_view.grab_focus();
                assert!(
                    pump_until(3000, || !blocks.is_inline_editing()),
                    "focusing outer edit_view must close inline table session"
                );
                let buf_text = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                    .to_string();
                assert!(
                    buf_text.contains("kbd_row60_ok"),
                    "edit_buffer must contain keyboard-edited row 60 cell text"
                );
                assert!(
                    pump_until(3000, || {
                        session
                            .snapshot()
                            .ok()
                            .is_some_and(|s| s.text.contains("kbd_row60_ok"))
                    }),
                    "DocumentSession must contain keyboard-edited row 60 cell text"
                );

                close_test_window(win);
            },
        );
        guard.assert_zero_warnings("m3_big_table");
    });
}

#[test]
fn m3_large_doc_lazy_reading_lazy_edit_blocks_and_format_context_zero_copy() {
    run_on_gtk_test_thread("lnx160b_m3_large_doc", || {
        let guard = GtkLogGuard::install();
        let mut md = String::with_capacity(1_700_000);
        md.push_str("# Large Mixed Document\n\n");
        let filler = "这是一段用于压测阅读与编辑视口懒物化及零拷贝格式上下文查询的中文长段落文本。";
        for i in 0..120 {
            match i % 4 {
                0 => md.push_str(&format!(
                    "```rust\nfn block_{i}() -> usize {{ {i} }}\n```\n\n"
                )),
                1 => md.push_str(&format!("| H1 | H2 |\n| --- | --- |\n| k{i} | v{i} |\n\n")),
                2 => md.push_str(&format!("$$\nx_{i} = \\frac{{{i}}}{{2}}\n$$\n\n")),
                _ => md.push_str(&format!(
                    "```mermaid\nflowchart LR\n  A{i} --> B{i}\n```\n\n"
                )),
            }
            for _ in 0..110 {
                md.push_str(filler);
            }
            md.push_str("\n\n");
        }
        assert!(
            md.len() >= 1_500_000,
            "doc must be >= 1.5 MB, got {}",
            md.len()
        );

        with_isolated_window(
            "io.github.groundgrounder.Hortus.TestLnx160b.LargeDoc",
            &[("Large.md", md)],
            960,
            720,
            |win, _svcs, _vault| {
                win.inner.open_note_at("Large.md", None);
                assert!(pump_until(12000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Large.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded && t.reading.is_some())
                }));
                pump_ms(250);

                // 1. 默认阅读态打开时，未映射 edit_view 的 live_preview_blocks 已物化控件数严格为 0
                let (edit_mat_in_reading, total_segs, initial_mounted_segs) = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Large.md").unwrap();
                    let reading = tab.reading.as_ref().unwrap();
                    (
                        tab.live_preview_blocks.materialized_block_count(),
                        reading.total_segment_count(),
                        reading.mounted_segment_count(),
                    )
                };
                assert_eq!(
                    edit_mat_in_reading, 0,
                    "unmapped edit view must materialize 0 heavy block widgets in reading mode"
                );
                assert!(
                    initial_mounted_segs < total_segs && initial_mounted_segs <= 24,
                    "reading initial mounted segments must be bounded: {initial_mounted_segs}/{total_segs}"
                );

                // 滚动阅读到底部按需物化后续分段
                {
                    let st = win.inner.state.borrow();
                    let reading = st.tabs.get("Large.md").unwrap().reading.as_ref().unwrap();
                    reading.scroll_fraction(1.0);
                }
                pump_ms(120);
                let after_scroll_segs = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("Large.md")
                    .unwrap()
                    .reading
                    .as_ref()
                    .unwrap()
                    .mounted_segment_count();
                assert!(
                    after_scroll_segs > initial_mounted_segs,
                    "scrolling to bottom must lazily materialize additional segments"
                );

                // 2. 切入实时预览：断言顶部物化块含首屏且不含尾部 >=100，滚至底部后尾部已物化且总数保持有界
                win.inner.switch_edit_mode();
                assert!(pump_until(8000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Large.md")
                        .is_some_and(|t| t.live_preview_blocks.materialized_block_count() > 0)
                }));
                pump_ms(200);
                let (blocks, edit_scrolled) = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Large.md").unwrap();
                    (tab.live_preview_blocks.clone(), tab.edit_scrolled.clone())
                };
                let top_indices = blocks.materialized_block_indices();
                assert!(
                    !top_indices.is_empty() && top_indices.len() < 120,
                    "live preview must lazily materialize only viewport blocks, got {}/120",
                    top_indices.len()
                );
                assert!(
                    top_indices.iter().any(|&i| i < 10),
                    "top viewport must materialize initial blocks: {top_indices:?}"
                );
                assert!(
                    top_indices.iter().all(|&i| i < 100),
                    "top viewport must NOT materialize tail blocks >= 100: {top_indices:?}"
                );

                let adj = edit_scrolled.vadjustment();
                let max_v = (adj.upper() - adj.page_size()).max(0.0);
                assert!(max_v > 1000.0, "large doc edit_scrolled must be scrollable");
                let last_block_line = blocks
                    .debug_snapshots()
                    .last()
                    .expect("expected 120 blocks")
                    .first_line;
                let tail_y = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Large.md").unwrap();
                    let it = tab
                        .edit_buffer
                        .iter_at_line(last_block_line as i32)
                        .expect("last block line iter");
                    f64::from(tab.edit_view.line_yrange(&it).0)
                };
                adj.set_value(tail_y.clamp(0.0, max_v));
                assert!(
                    pump_until(4000, || {
                        blocks
                            .materialized_block_indices()
                            .iter()
                            .any(|&i| i >= 100)
                    }),
                    "scrolling live preview to bottom must materialize tail blocks >= 100"
                );
                let bot_indices = blocks.materialized_block_indices();
                assert!(
                    bot_indices.len() < 120,
                    "total materialized blocks after bottom scroll must remain bounded (<120), got {}",
                    bot_indices.len()
                );

                let sync_handle = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("Large.md")
                    .unwrap()
                    .format_toolbar_sync
                    .clone();
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Large.md").unwrap();
                    let mut it = tab.edit_buffer.start_iter();
                    it.forward_chars(10);
                    tab.edit_buffer.place_cursor(&it);
                }
                assert!(pump_until(3000, || {
                    let sync = sync_handle.borrow();
                    sync.bg_query_count > 0 && sync.last_bg_used_session_snapshot
                }));
                let (bg_chars, used_session) = {
                    let sync = sync_handle.borrow();
                    (sync.last_bg_text_chars, sync.last_bg_used_session_snapshot)
                };
                assert_eq!(bg_chars, 0, "FormatToolbar must not copy 1.5 MB text to bg");
                assert!(
                    used_session,
                    "FormatToolbar must query DocumentSession::format_context"
                );

                close_test_window(win);
            },
        );
        guard.assert_zero_warnings("m3_large_doc");
    });
}

#[test]
fn m4_ui_prefs_toml_edit_xdg_parity_and_write_guard() {
    let dir = tempfile::tempdir().expect("tempdir");
    let prefs_path = dir.path().join("linux-prefs.toml");

    // 1. 合法多行数组 + [section] + 注释 + 未知键保留
    let seed = "\
# leading comment preserved
unknown_user_flag = \"keep-me\"
dock_group_weights = [
    [\"left\", 0.6],
    [\"right\", 0.4],
]
show_format_toolbar = false

[custom_section]
note = \"stay\"
";
    fs::write(&prefs_path, seed).expect("seed");
    assert_eq!(parse_show_format_toolbar_toml(seed), Ok(false));
    assert!(!load_show_format_toolbar_from(&prefs_path));
    assert_eq!(
        load_group_weights(&prefs_path).get("left").copied(),
        Some(0.6)
    );

    save_show_format_toolbar_to(&prefs_path, true).expect("save toolbar");
    save_agent_choices(
        &prefs_path,
        "profile-1",
        &AgentChoices {
            model: Some("m-1".into()),
            thought: Some("high".into()),
        },
    )
    .expect("save agent choices");
    let mut next_weights = BTreeMap::new();
    next_weights.insert("left".into(), 0.75);
    save_group_weights(&prefs_path, &next_weights).expect("save weights");

    let updated = fs::read_to_string(&prefs_path).expect("read updated");
    assert!(updated.contains("# leading comment preserved"));
    assert!(updated.contains("unknown_user_flag = \"keep-me\""));
    assert!(updated.contains("[custom_section]"));
    assert!(updated.contains("note = \"stay\""));
    assert!(load_show_format_toolbar_from(&prefs_path));
    assert_eq!(
        load_agent_choices(&prefs_path, "profile-1"),
        AgentChoices {
            model: Some("m-1".into()),
            thought: Some("high".into()),
        }
    );

    // 2. 损坏 TOML 回退默认值，且调用保存接口必须拒绝覆写、磁盘原字节 100% 不变
    let corrupt = "[[[ broken ==\nshow_format_toolbar = false\n";
    fs::write(&prefs_path, corrupt).expect("write corrupt");
    assert!(parse_show_format_toolbar_toml(corrupt).is_err());
    assert!(load_show_format_toolbar_from(&prefs_path));
    assert!(
        save_show_format_toolbar_to(&prefs_path, true).is_err(),
        "save_show_format_toolbar_to must refuse to overwrite corrupt TOML"
    );
    assert!(
        save_agent_choices(&prefs_path, "profile-1", &AgentChoices::default()).is_err(),
        "save_agent_choices must refuse to overwrite corrupt TOML"
    );
    assert!(
        save_group_weights(&prefs_path, &next_weights).is_err(),
        "save_group_weights must refuse to overwrite corrupt TOML"
    );
    assert_eq!(
        fs::read(&prefs_path).expect("read corrupt bytes"),
        corrupt.as_bytes(),
        "corrupt linux-prefs.toml bytes must remain 100% unchanged after rejected saves"
    );
    let _ = ColorSchemeChoice::System;

    // 3. 自定义 XDG_CONFIG_HOME 与 legacy ~/.config/hortus/config.toml 回退 parity
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    let cache = dir.path().join("cache");
    let legacy_dir = home.join(".config").join("hortus");
    let xdg_dir = xdg.join("hortus");
    fs::create_dir_all(&legacy_dir).expect("mkdir legacy");
    fs::create_dir_all(&xdg_dir).expect("mkdir xdg");
    fs::create_dir_all(&cache).expect("mkdir cache");

    let core = WorkspaceCore::in_directories(
        xdg_dir.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
    )
    .expect("core");
    let lookup_fresh = |k: &str| match k {
        "HOME" => Some(home.clone()),
        "XDG_CONFIG_HOME" => Some(xdg.clone()),
        _ => None,
    };
    assert_eq!(
        linux_prefs_path_with(lookup_fresh),
        linux_prefs_path_with_core(&core)
    );

    // 旧 ~/.config/hortus/config.toml 存在且新的 XDG 目录下无 config.toml 时回退至旧目录
    let xdg_fresh = dir.path().join("xdg_fresh");
    fs::write(legacy_dir.join("config.toml"), "font_size = 15.0\n").expect("legacy cfg");
    let lookup_fallback = |k: &str| match k {
        "HOME" => Some(home.clone()),
        "XDG_CONFIG_HOME" => Some(xdg_fresh.clone()),
        _ => None,
    };
    let resolved =
        hortus_config::Directories::resolve_from_lookup(lookup_fallback).expect("resolve");
    assert_eq!(
        linux_prefs_path_with(lookup_fallback),
        Some(resolved.config.join("linux-prefs.toml"))
    );
    assert_eq!(resolved.config, legacy_dir);

    // 4. 写保护同时拦截真实 ~/.config/hortus 与真实 $XDG_CONFIG_HOME/hortus（含 HORTUS_CONFIG_DIR 误指）
    assert!(should_block_automation_config_write_with(
        true,
        None,
        |k| match k {
            "HOME" => Some(home.clone()),
            "XDG_CONFIG_HOME" => Some(xdg.clone()),
            "HORTUS_CONFIG_DIR" => Some(legacy_dir.clone()),
            _ => None,
        }
    ));
    assert!(should_block_automation_config_write_with(
        true,
        None,
        |k| match k {
            "HOME" => Some(home.clone()),
            "XDG_CONFIG_HOME" => Some(xdg.clone()),
            "HORTUS_CONFIG_DIR" => Some(xdg_dir.clone()),
            _ => None,
        }
    ));
}

#[test]
fn m4_active_inline_session_mutex_focus_out_and_single_undo() {
    run_on_gtk_test_thread("lnx160b_m4_inline_mutex", || {
        let guard = GtkLogGuard::install();
        let md = concat!(
            "# Inline Mutex\n\n",
            "| ColA | ColB |\n",
            "| --- | --- |\n",
            "| init_cell | right |\n\n",
            "```rust\n",
            "let init_code = 1;\n",
            "```\n\n",
            "tail paragraph\n",
        )
        .to_string();
        with_isolated_window(
            "io.github.groundgrounder.Hortus.TestLnx160b.InlineMutex",
            &[("Mutex.md", md)],
            900,
            700,
            |win, _svcs, _vault| {
                win.inner.open_note_at("Mutex.md", None);
                assert!(pump_until(8000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Mutex.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));
                win.inner.switch_edit_mode();
                let (blocks, edit_buf, edit_view) = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Mutex.md").unwrap();
                    (
                        tab.live_preview_blocks.clone(),
                        tab.edit_buffer.clone(),
                        tab.edit_view.clone(),
                    )
                };
                assert!(pump_until(5000, || blocks.debug_snapshots().len() >= 2));

                // 1. 激活表格原位编辑并改写单元格
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                assert!(blocks.is_table_editing() && !blocks.is_code_editing());
                let tv_tbl = blocks.active_table_text_view().expect("table text view");
                tv_tbl.buffer().set_text("TBL_MUTEX_OK");

                // 2. 直接切换至代码块原位编辑：互斥收起表格会话并同步冲刷表格修改
                assert!(blocks.activate_code_block_by_index(0, None));
                assert!(
                    blocks.is_code_editing() && !blocks.is_table_editing(),
                    "ActiveInlineSession must enforce mutual exclusion between table and code"
                );
                let after_switch = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                    .to_string();
                assert!(
                    after_switch.contains("TBL_MUTEX_OK"),
                    "switching from table to code must flush table draft: {after_switch}"
                );

                // 3. 修改代码后将焦点移回外层 edit_view，验证失焦写回收口与单步 Undo
                let tv_code = blocks.active_code_text_view().expect("code text view");
                tv_code.buffer().set_text("let code_mutex_ok = 42;");
                edit_view.grab_focus();
                assert!(
                    pump_until(2000, || !blocks.is_inline_editing()),
                    "focusing outer edit view must auto-commit and close inline code session"
                );
                let after_code = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                    .to_string();
                assert!(
                    after_code.contains("code_mutex_ok"),
                    "focus-out must write code draft back to buffer: {after_code}"
                );

                edit_buf.undo();
                let after_undo = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                    .to_string();
                assert!(
                    !after_undo.contains("code_mutex_ok") && after_undo.contains("init_code"),
                    "single-step undo must revert inline code writeback atomically: {after_undo}"
                );

                close_test_window(win);
            },
        );
        guard.assert_zero_warnings("m4_inline_mutex");
    });
}
