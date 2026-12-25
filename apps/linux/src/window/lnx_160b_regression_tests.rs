// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! LNX-160B 专项隔离 Xvfb 回归测试套件（`A1`）：
//! 1. M1：CSS 零硬编码色值 / 零 `@media` / 五档圆角、生产 `.rs` 零散落色值字面量、高对比度响应；
//! 2. M2：共享 `crate::ui` 原语、`agent/cards.rs` 符号状态图标、全局 `:focus-visible` 与 Mermaid 键盘/AT-SPI 无障碍 + 静态图层缓存；
//! 3. M3：500 行 × 8 列大表阅读态/编辑态行窗口虚拟化（窄栏 280 px 与宽栏零告警）、>= 1.5 MB + 120 混合块文档懒物化与 `FormatToolbar` 零拷贝查询；
//! 4. M4：`ActiveInlineSession` 互斥/失焦写回/单步撤销、`ui_prefs` `toml_edit` 多行/注释保留/损坏不覆写、`XDG_CONFIG_HOME` 同源解析与双真实目录写保护。

use crate::agent::cards::ToolCard;
use crate::core::{CliOptions, ColorSchemeChoice};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::i18n::{Key, tr};
use crate::platform::format_icons::FormatActionSymbolicIcon;
use crate::platform::icons::{TableActionSymbolicIcon, TableIconKind};
use crate::platform::style::{
    BASE_CSS, DEFAULT_ACCENT_RGBA, ThemeContext, callout_palette_tokens, contrast_ratio,
    diagram_hover_colors, focus_canvas_bg, math_fallback_colors, palette_for_theme_with,
    run_on_gtk_test_thread,
};
use crate::render::diagram::{RenderedDiagram, render_block_with_engine};
use crate::render::diagram_card::{DiagramCallbacks, build_diagram_card};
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
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, DiagramIdentity, MarkdownFormatAction, WorkspaceCore};
use libadwaita as adw;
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
    let f_cell = std::cell::RefCell::new(Some(f));
    let panic_cell: std::rc::Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let panic_slot = std::rc::Rc::clone(&panic_cell);
    let core_cell = std::cell::RefCell::new(Some(core));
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

    // 生产 .rs 除 palette.rs 与 terminal/theme.rs ANSI 对比极点外不得散落颜色字面量
    let src_dir = manifest_dir.join("src");
    fn scan_rs(dir: &Path) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "test_support" | "automation") {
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
            }
        }
    }
    scan_rs(&src_dir);

    // 亮/暗/高对比度语义色板契约
    for dark in [false, true] {
        let normal = palette_for_theme_with(dark, DEFAULT_ACCENT_RGBA, false);
        let hc = palette_for_theme_with(dark, DEFAULT_ACCENT_RGBA, true);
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
        let (_, normal_math) = math_fallback_colors(n_ctx);
        let (_, hc_math) = math_fallback_colors(hc_ctx);
        assert_ne!(normal_math, hc_math, "math fallback fg must respond to HC");
        assert_ne!(
            diagram_hover_colors(n_ctx),
            diagram_hover_colors(hc_ctx),
            "diagram hover colors must respond to HC"
        );
        let _ = callout_palette_tokens(Some(255.0), hc_ctx);
        let bg = focus_canvas_bg(hc_ctx);
        assert!(contrast_ratio(&hc.find_current_bg, &bg) >= 1.0);
    }

    run_on_gtk_test_thread("lnx160b_m1_symbolic_icons", || {
        let guard = GtkLogGuard::install();
        let fmt_icon = FormatActionSymbolicIcon::with_size(
            crate::platform::format_icons::FormatIconKind::for_action(MarkdownFormatAction::Bold),
            16,
        );
        let tbl_icon = TableActionSymbolicIcon::new(TableIconKind::RowBelow);
        assert!(fmt_icon.intrinsic_width() > 0);
        assert!(tbl_icon.intrinsic_width() > 0);
        guard.assert_zero_warnings("m1_symbolic_icons");
    });
}

#[test]
fn m2_shared_ui_primitives_symbolic_status_and_diagram_a11y_and_cache() {
    run_on_gtk_test_thread("lnx160b_m2_ui_a11y", || {
        let guard = GtkLogGuard::install();

        // 1. 共享 ui/ 原语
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

        // 3. DiagramCard 键盘可聚焦、AT-SPI 角色/标签、以及静态 Cairo 图层缓存命中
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
        let focus_hits = Rc::new(std::cell::Cell::new(0usize));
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
                &gtk4::glib::translate::IntoGlib::into_glib(gtk4::gdk::Key::Return),
                &0u32,
                &gtk4::gdk::ModifierType::empty(),
            ],
        );
        let handled_space = key_ctrl.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk4::glib::translate::IntoGlib::into_glib(gtk4::gdk::Key::space),
                &0u32,
                &gtk4::gdk::ModifierType::empty(),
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

                let tbl = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("BigTable.md").expect("tab");
                    tab.reading
                        .as_ref()
                        .expect("reading")
                        .table_blocks_for_test()
                        .into_iter()
                        .next()
                        .expect("reading table block")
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

                // 常规宽栏滚动至中部与底部 + 280px 窄栏复测
                for width in [820.0, 280.0] {
                    tbl.relayout_to_width(width);
                    pump_ms(80);
                    tbl.update_viewport_window(9000.0, 600.0);
                    pump_ms(60);
                    let mid_range = tbl.mounted_range();
                    assert!(mid_range.0 > 1 && tbl.mounted_data_row_count() <= 64);
                    tbl.update_viewport_window(20000.0, 600.0);
                    pump_ms(60);
                    assert!(tbl.mounted_data_row_count() <= 64);
                }

                // 切入实时预览编辑态并测试离屏行 450 激活与写回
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
                let edit_card = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("BigTable.md")
                    .unwrap()
                    .live_preview_blocks
                    .table_cards()[0]
                    .clone();
                assert!(
                    edit_card.is_virtualized(),
                    "500-row editing table must virtualize"
                );
                assert!(
                    edit_card.mounted_data_row_count() <= 64,
                    "editing table mounted rows too high: {}",
                    edit_card.mounted_data_row_count()
                );
                assert!(edit_card.activate_cell(
                    450,
                    2,
                    "val_449_2",
                    crate::editor::table_editor_model::TableAlign::Left
                ));
                pump_ms(80);
                assert!(edit_card.mounted_data_row_count() <= 64);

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

                // 2. 切入实时预览后仅物化视口窗口内块，并核验 FormatToolbar 后台零拷贝查询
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
                let edit_mat_after = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("Large.md")
                    .unwrap()
                    .live_preview_blocks
                    .materialized_block_count();
                assert!(
                    edit_mat_after > 0 && edit_mat_after < 120,
                    "live preview must lazily materialize only viewport blocks, got {edit_mat_after}/120"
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

    // 2. 损坏 TOML 回退默认值且不改写原盘字节
    let corrupt = "[[[ broken ==\nshow_format_toolbar = false\n";
    fs::write(&prefs_path, corrupt).expect("write corrupt");
    assert!(parse_show_format_toolbar_toml(corrupt).is_err());
    assert!(load_show_format_toolbar_from(&prefs_path));
    assert_eq!(
        fs::read_to_string(&prefs_path).expect("read corrupt"),
        corrupt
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
