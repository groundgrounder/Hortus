// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L25 窗口级专项集成测试：三项字体独立与全视图热生效、自定义字体双态零跳动、设置页双选择器零泄漏。

use crate::core::{CliOptions, PanelRegion, Utf16Mapper};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::platform::body_font::installed_body_families;
use crate::platform::monospace::{
    installed_monospace_families, is_excluded_katex_family, is_generic_alias_family,
    resolve_code_font,
};
use crate::platform::style::{
    current_body_font_family, current_code_monospace_family, update_editor_typography_css,
};
use crate::reading::surface::ReadingSegment;
use crate::services::AppServices;
use crate::settings::SettingsPage;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::mode_anchor::{capture_edit_anchor, capture_reading_anchor};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use vte4::prelude::*;

fn pick_two_body_fonts() -> (String, String) {
    let all = installed_body_families();
    assert!(!all.is_empty(), "expected >=1 installed body font family");
    let first = ["DejaVu Serif", "Noto Serif", "Liberation Serif"]
        .into_iter()
        .find_map(|c| all.iter().find(|f| f.eq_ignore_ascii_case(c)).cloned())
        .unwrap_or_else(|| all[0].clone());
    let second = ["DejaVu Sans", "Noto Sans", "Liberation Sans"]
        .into_iter()
        .find_map(|c| {
            all.iter()
                .find(|f| f.eq_ignore_ascii_case(c) && !f.eq_ignore_ascii_case(&first))
                .cloned()
        })
        .or_else(|| {
            all.iter()
                .find(|f| !f.eq_ignore_ascii_case(&first))
                .cloned()
        })
        .unwrap_or_else(|| first.clone());
    (first, second)
}

fn pick_two_mono_fonts() -> (String, String) {
    let all = installed_monospace_families();
    assert!(!all.is_empty(), "expected >=1 installed monospace family");
    let first = ["DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono"]
        .into_iter()
        .find_map(|c| all.iter().find(|f| f.eq_ignore_ascii_case(c)).cloned())
        .unwrap_or_else(|| all[0].clone());
    let second = all
        .iter()
        .find(|f| !f.eq_ignore_ascii_case(&first))
        .cloned()
        .unwrap_or_else(|| first.clone());
    (first, second)
}

fn widget_pango_family<W: IsA<gtk4::Widget>>(w: &W) -> String {
    w.pango_context()
        .font_description()
        .and_then(|d| d.family())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn family_stack_contains(stack: &str, expected: &str) -> bool {
    stack
        .split(',')
        .any(|p| p.trim().trim_matches('"').eq_ignore_ascii_case(expected))
}

fn edit_tag_family(win: &HortusWindow, key: &str, tag: &str) -> Option<String> {
    win.inner
        .state
        .borrow()
        .tabs
        .get(key)?
        .edit_buffer
        .tag_table()
        .lookup(tag)?
        .family()
        .map(|s| s.to_string())
}

fn run_l25_app(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::platform::style::install_css();
            f(app);
        }));
        if let Err(payload) = res {
            *panic_cb.borrow_mut() = Some(payload);
        }
        let def_code = resolve_code_font(None);
        update_editor_typography_css(15.0, None, &def_code.code_family);
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

struct L25Env {
    tmp: tempfile::TempDir,
    config_path: PathBuf,
    services: Arc<AppServices>,
    win: HortusWindow,
}

impl L25Env {
    fn open(
        app: &adw::Application,
        config_toml: &str,
        notes: &[(&str, &str)],
        size: (i32, i32),
    ) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        let cfg_dir = tmp.path().join("cfg");
        let cache_dir = tmp.path().join("cache");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();
        for (rel, content) in notes {
            let p = vault.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&p, content).unwrap();
        }
        let config_path = cfg_dir.join("config.toml");
        std::fs::write(&config_path, config_toml).unwrap();
        let core = WorkspaceCore::in_directories(
            cfg_dir.to_string_lossy().into_owned(),
            cache_dir.to_string_lossy().into_owned(),
        )
        .unwrap();
        let services = AppServices::init_for_test(core);
        services.config.ensure_monitor_and_css();
        let win = HortusWindow::new_with_services(
            app,
            CliOptions {
                width: Some(size.0),
                height: Some(size.1),
                ..CliOptions::default()
            },
            Some(Arc::clone(&services)),
        );
        win.present();
        win.inner.open_vault_path(vault);
        assert!(pump_until(4000, || win.inner.state.borrow().scan_complete));
        Self {
            tmp,
            config_path,
            services,
            win,
        }
    }

    fn open_note(&self, rel: &str) {
        self.win.inner.open_note_at(rel, None);
        assert!(
            pump_until(5000, || {
                self.win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get(rel)
                    .is_some_and(|t| t.source_loaded && t.reading_loaded && t.reading.is_some())
            }),
            "note {rel} should finish loading"
        );
    }

    fn close_zero_leaks(self) {
        close_window_zero_leaks(self.win);
        drop(self.tmp);
    }
}

fn close_window_zero_leaks(win: HortusWindow) {
    win.inner.state.borrow_mut().close_approved = true;
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    drop(win);
    gtk_win.close();
    drop(gtk_win);
    pump_ms(140);
    assert_eq!(weak.strong_count(), 0, "WindowInner leaked after close");
}

#[test]
fn l25_01_three_font_independence_and_full_view_hot_reload() {
    run_on_gtk_test_thread(
        "l25_01_three_font_independence_and_full_view_hot_reload",
        || {
            let log_guard = GtkLogGuard::install();
            let (body_a, body_b) = pick_two_body_fonts();
            let (mono_a, mono_b) = pick_two_mono_fonts();
            assert_ne!(body_a, body_b);
            assert_ne!(mono_a, mono_b);

            run_l25_app("org.hortus.test.L25Independence", move |app| {
                let rich_md = concat!(
                    "# Custom Font Integration\n\n",
                    "Prose paragraph with `inline_code()` and math $E = mc^2$.\n\n",
                    "$$\\int_0^1 x^2\\,dx = \\frac{1}{3}$$\n\n",
                    "```rust\nfn demo() -> usize { 42 }\n```\n\n",
                    "| Field | Value |\n| --- | --- |\n| Plain | `cell_code()` |\n\n",
                    "![[Embedded]]\n\n",
                    "```mermaid\nflowchart LR\n  A[Source] --> B[Scene]\n```\n"
                );
                let init_cfg = format!(
                    "font_size = 15\ndefault_view = \"reading\"\ncode_font = \"{mono_a}\"\nterminal_font = \"{mono_a}\"\n"
                );
                let env = L25Env::open(
                    app,
                    &init_cfg,
                    &[
                        ("Note.md", rich_md),
                        (
                            "Embedded.md",
                            "# Embedded\n\nEmbedded prose `embed_fn()`.\n",
                        ),
                        ("config.yaml", "typography:\n  body: custom\n  code: mono\n"),
                    ],
                    (1220, 820),
                );
                env.open_note("Note.md");
                env.open_note("config.yaml");

                // 另开单文件轻量窗（.md 与 .toml）验证跨窗口全覆盖热刷新
                let solo_dir = env.tmp.path().join("standalone");
                std::fs::create_dir_all(&solo_dir).unwrap();
                let solo_md = solo_dir.join("solo.md");
                let solo_toml = solo_dir.join("solo.toml");
                std::fs::write(&solo_md, "# Solo\n\nSolo prose with `solo_code()`.\n").unwrap();
                std::fs::write(&solo_toml, "[fonts]\nmode = \"standalone\"\n").unwrap();
                let solo_opts = CliOptions {
                    width: Some(920),
                    height: Some(720),
                    ..CliOptions::default()
                };
                let routed = crate::window::open_router::route_open_targets(
                    app,
                    &[solo_md.clone(), solo_toml.clone()],
                    Some(Arc::clone(&env.services)),
                    &solo_opts,
                );
                let mut solo_wins = routed.opened_windows.into_iter();
                let solo_md_win = solo_wins.next().expect("standalone md window");
                let solo_toml_win = solo_wins.next().expect("standalone toml window");
                assert!(pump_until(4000, || {
                    solo_md_win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .values()
                        .any(|t| t.source_loaded && t.reading_loaded)
                        && solo_toml_win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .values()
                            .any(|t| t.source_loaded && t.reading_loaded)
                }));
                let solo_md_key = solo_md_win.inner.active_tab_path().unwrap();
                let solo_toml_key = solo_toml_win.inner.active_tab_path().unwrap();

                // 打开 VTE4 终端标签并切 Note.md 至编辑态挂载表格卡片
                let tid = env
                    .win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                env.win.inner.set_region_revealed(PanelRegion::Right, true);
                pump_ms(140);
                let vte = env.win.inner.panels().terminal_host.tab_vte(tid).unwrap();
                assert_eq!(
                    vte.font().and_then(|f| f.family()).as_deref(),
                    Some(mono_a.as_str())
                );
                env.win.inner.open_note_at("Note.md", None);
                env.win.inner.switch_edit_mode();
                assert!(pump_until(3000, || {
                    env.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("Note.md")
                        .is_some_and(|t| !t.live_preview_blocks.table_cards().is_empty())
                }));
                pump_ms(80);

                // 1. 单改 body_font：正文与纯文本优先级正确，code 标签与 VTE 终端不变
                let mut cfg1 = env.services.config.snapshot();
                cfg1.body_font = Some(body_a.clone());
                env.win.inner.apply_config_update(&cfg1);
                pump_ms(140);
                assert_eq!(current_body_font_family().as_deref(), Some(body_a.as_str()));
                assert_eq!(current_code_monospace_family(), mono_a);
                assert_eq!(
                    vte.font().and_then(|f| f.family()).as_deref(),
                    Some(mono_a.as_str())
                );
                assert_eq!(
                    edit_tag_family(&env.win, "Note.md", "code").as_deref(),
                    Some(mono_a.as_str())
                );
                {
                    let st = env.win.inner.state.borrow();
                    let note_fam = widget_pango_family(&st.tabs["Note.md"].edit_view);
                    let yaml_fam = widget_pango_family(&st.tabs["config.yaml"].edit_view);
                    assert!(
                        family_stack_contains(&note_fam, &body_a),
                        "Markdown edit view should resolve to {body_a:?}, got {note_fam:?}"
                    );
                    assert!(
                        family_stack_contains(&yaml_fam, &mono_a),
                        "plain-text .yaml must override body_font with {mono_a:?}, got {yaml_fam:?}"
                    );
                }

                // 2. 单改 code_font：代码标签 + 编辑态表格单元格内行内代码热刷新，正文与 VTE 不变
                let mut cfg2 = cfg1.clone();
                cfg2.code_font = Some(mono_b.clone());
                env.win.inner.apply_config_update(&cfg2);
                pump_ms(140);
                assert_eq!(current_body_font_family().as_deref(), Some(body_a.as_str()));
                assert_eq!(current_code_monospace_family(), mono_b);
                assert_eq!(
                    vte.font().and_then(|f| f.family()).as_deref(),
                    Some(mono_a.as_str())
                );
                for name in ["code", "codeblock", "live_math_fallback"] {
                    assert_eq!(
                        edit_tag_family(&env.win, "Note.md", name).as_deref(),
                        Some(mono_b.as_str())
                    );
                }
                let tbl_fams: Vec<Option<String>> = env.win.inner.state.borrow().tabs["Note.md"]
                    .live_preview_blocks
                    .table_cards()
                    .into_iter()
                    .flat_map(|c| c.cell_code_tag_families())
                    .collect();
                assert!(
                    !tbl_fams.is_empty()
                        && tbl_fams
                            .iter()
                            .all(|f| f.as_deref() == Some(mono_b.as_str())),
                    "edit table cell inline code must hot-refresh to {mono_b:?}, got {tbl_fams:?}"
                );

                // 3. 单改 terminal_font：仅 VTE 更新，正文 CSS 与代码标签不变
                let mut cfg3 = cfg2.clone();
                cfg3.terminal_font = Some(mono_b.clone());
                env.win.inner.apply_config_update(&cfg3);
                pump_ms(100);
                assert_eq!(
                    vte.font().and_then(|f| f.family()).as_deref(),
                    Some(mono_b.as_str())
                );
                assert_eq!(current_body_font_family().as_deref(), Some(body_a.as_str()));
                assert_eq!(current_code_monospace_family(), mono_b);

                // 4. 外部写盘 config.toml：文件夹窗 + 两个单文件轻量窗全部广播热生效，Mermaid/公式专用渲染不退化
                std::fs::write(
                    &env.config_path,
                    format!(
                        "font_size = 16\ndefault_view = \"reading\"\nbody_font = \"{body_b}\"\ncode_font = \"{mono_a}\"\nterminal_font = \"{mono_b}\"\n"
                    ),
                )
                .unwrap();
                env.services.config.reload_from_disk_async();
                assert!(pump_until(4000, || {
                    let s = env.services.config.snapshot();
                    s.body_font.as_deref() == Some(body_b.as_str())
                        && s.code_font.as_deref() == Some(mono_a.as_str())
                }));
                pump_ms(220);

                assert_eq!(
                    edit_tag_family(&env.win, "Note.md", "code").as_deref(),
                    Some(mono_a.as_str())
                );
                assert_eq!(
                    edit_tag_family(&solo_md_win, &solo_md_key, "code").as_deref(),
                    Some(mono_a.as_str())
                );
                {
                    let st = env.win.inner.state.borrow();
                    let tab = &st.tabs["Note.md"];
                    assert!(family_stack_contains(
                        &widget_pango_family(&tab.edit_view),
                        &body_b
                    ));
                    let reading = tab.reading.as_ref().unwrap();
                    assert!(
                        reading
                            .segments
                            .iter()
                            .any(|s| matches!(s, ReadingSegment::Diagram { .. }))
                    );
                    assert!(
                        reading
                            .segments
                            .iter()
                            .any(|s| matches!(s, ReadingSegment::DisplayMath { .. }))
                    );
                    assert!(
                        reading
                            .segments
                            .iter()
                            .any(|s| matches!(s, ReadingSegment::Embed { .. }))
                    );
                }
                assert!(family_stack_contains(
                    &widget_pango_family(
                        &solo_md_win.inner.state.borrow().tabs[&solo_md_key].edit_view
                    ),
                    &body_b
                ));
                assert!(family_stack_contains(
                    &widget_pango_family(
                        &solo_toml_win.inner.state.borrow().tabs[&solo_toml_key].edit_view
                    ),
                    &mono_a
                ));

                close_window_zero_leaks(solo_toml_win);
                close_window_zero_leaks(solo_md_win);
                env.close_zero_leaks();
            });
            log_guard
                .assert_zero_warnings("l25_01_three_font_independence_and_full_view_hot_reload");
        },
    );
}

#[test]
fn l25_02_custom_fonts_reading_edit_zero_jump_and_gtk8346_guard() {
    run_on_gtk_test_thread(
        "l25_02_custom_fonts_reading_edit_zero_jump_and_gtk8346_guard",
        || {
            let log_guard = GtkLogGuard::install();
            let (body_a, body_b) = pick_two_body_fonts();
            let (mono_a, _) = pick_two_mono_fonts();

            run_l25_app("org.hortus.test.L25ZeroJump", move |app| {
                let mut md = String::from("# Custom Font Zero Jump Stress\n\n");
                for i in 1..=34 {
                    md.push_str(&format!(
                        "Leading paragraph {i:02} with `code_{i:02}()` for mid-doc scrolling.\n\n"
                    ));
                }
                md.push_str("## Midpoint Section\n\n- Item alpha `pill()`\n- Item **beta**\n\n");
                md.push_str("Midpoint target paragraph anchoring reading and editing.\n\n");
                md.push_str("```rust\nfn anchor_check(x: i32) -> i32 { x + 1 }\n```\n\n");
                for i in 1..=34 {
                    md.push_str(&format!(
                        "Trailing paragraph {i:02} preserving bottom viewport headroom.\n\n"
                    ));
                }
                let init_cfg = format!(
                    "font_size = 15\ndefault_view = \"reading\"\nbody_font = \"{body_a}\"\ncode_font = \"{mono_a}\"\n"
                );
                let env = L25Env::open(app, &init_cfg, &[("Long.md", &md)], (1180, 780));
                env.open_note("Long.md");
                pump_ms(160);

                // 滚至长文档中段并记录阅读锚点
                {
                    let st = env.win.inner.state.borrow();
                    let vadj = st.tabs["Long.md"].reading_scrolled.vadjustment();
                    vadj.set_value(((vadj.upper() - vadj.page_size()) * 0.48).max(200.0));
                }
                pump_ms(100);
                let anchor_r0 = capture_reading_anchor(
                    env.win.inner.state.borrow().tabs["Long.md"]
                        .reading
                        .as_ref()
                        .unwrap(),
                );
                assert!(anchor_r0.source_utf16 > 200);

                // 阅读 -> 编辑：保锚漂移 <= 2.0 px 且 GNOME/gtk#8346 护栏成立
                env.win.inner.switch_edit_mode();
                pump_ms(260);
                let mapper = Utf16Mapper::new(&md);
                let edit_drift = {
                    let st = env.win.inner.state.borrow();
                    let tab = &st.tabs["Long.md"];
                    assert!(tab.editing);
                    let mut bad_tags = Vec::new();
                    tab.edit_buffer.tag_table().foreach(|tag| {
                        let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                        if !name.starts_with("live_block_pad_") && tag.pixels_below_lines() >= 2 {
                            bad_tags.push((name, tag.pixels_below_lines()));
                        }
                    });
                    assert!(
                        bad_tags.is_empty() && tab.edit_view.pixels_below_lines() < 2,
                        "GNOME/gtk#8346 violation: view={} tags={bad_tags:?}",
                        tab.edit_view.pixels_below_lines()
                    );
                    let char_off = mapper.utf16_to_char(anchor_r0.source_utf16 as usize) as i32;
                    let it = tab.edit_buffer.iter_at_offset(char_off);
                    let (y_top, _) = tab.edit_view.line_yrange(&it);
                    let vp_y = f64::from(tab.edit_view.top_margin() + y_top)
                        - tab.edit_scrolled.vadjustment().value();
                    (vp_y - anchor_r0.viewport_offset_y).abs()
                };
                assert!(
                    edit_drift <= 2.0,
                    "Reading->Editing drift {edit_drift:.2}px exceeded 2.0px under body_font {body_a:?}"
                );

                // 编辑 -> 阅读：双向切回漂移 <= 2.0 px
                let anchor_e0 = {
                    let st = env.win.inner.state.borrow();
                    let tab = &st.tabs["Long.md"];
                    let edit = tab.edit_state.borrow();
                    capture_edit_anchor(
                        &tab.edit_view,
                        &tab.edit_buffer,
                        &tab.edit_scrolled,
                        &tab.live_preview_blocks,
                        &edit.text,
                    )
                };
                env.win.inner.switch_edit_mode();
                pump_ms(240);
                let anchor_r1 = capture_reading_anchor(
                    env.win.inner.state.borrow().tabs["Long.md"]
                        .reading
                        .as_ref()
                        .unwrap(),
                );
                let back_drift = (anchor_r1.viewport_offset_y - anchor_e0.viewport_offset_y).abs();
                assert!(
                    anchor_r1.source_utf16.abs_diff(anchor_e0.source_utf16) <= 256
                        && back_drift <= 2.0,
                    "Editing->Reading drift {back_drift:.2}px exceeded 2.0px"
                );

                // 编辑态热切正文字体后验证 idle 重算零告警与护栏保持
                env.win.inner.switch_edit_mode();
                pump_ms(100);
                let mut next_cfg = env.services.config.snapshot();
                next_cfg.body_font = Some(body_b);
                env.win.inner.apply_config_update(&next_cfg);
                pump_ms(180);
                assert!(
                    env.win.inner.state.borrow().tabs["Long.md"]
                        .edit_view
                        .pixels_below_lines()
                        < 2
                );

                env.close_zero_leaks();
            });
            log_guard.assert_zero_warnings(
                "l25_02_custom_fonts_reading_edit_zero_jump_and_gtk8346_guard",
            );
        },
    );
}

#[test]
fn l25_03_settings_appearance_dual_font_pickers_roundtrip_and_zero_leaks() {
    run_on_gtk_test_thread(
        "l25_03_settings_appearance_dual_font_pickers_roundtrip_and_zero_leaks",
        || {
            let log_guard = GtkLogGuard::install();
            let (body_a, _) = pick_two_body_fonts();
            let (mono_a, _) = pick_two_mono_fonts();

            run_l25_app("org.hortus.test.L25SettingsAppearance", move |app| {
                let env = L25Env::open(
                    app,
                    "# L25-PRESERVED-COMMENT\nfont_size = 15\ndefault_view = \"reading\"\n",
                    &[("Sample.md", "# Sample\n\nProse with `sample_code()`.\n")],
                    (1200, 800),
                );
                env.open_note("Sample.md");
                let tid = env
                    .win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                env.win.inner.set_region_revealed(PanelRegion::Right, true);
                pump_ms(120);
                let vte = env.win.inner.panels().terminal_host.tab_vte(tid).unwrap();
                let init_vte_fam = vte.font().and_then(|f| f.family()).map(|s| s.to_string());

                env.win
                    .inner
                    .open_settings_dialog(Some(SettingsPage::Appearance));
                let dlg = env
                    .win
                    .inner
                    .state
                    .borrow()
                    .settings_dialog
                    .clone()
                    .unwrap();
                let dlg_strong = dlg.strong_count_probe();

                assert!(pump_until(5000, || {
                    dlg.fonts_loaded() && dlg.config_loaded_for_test()
                }));
                assert!(dlg.body_font_search_enabled() && dlg.code_font_search_enabled());

                let body_items = dlg.body_font_items();
                let code_items = dlg.code_font_items();
                assert!(body_items.len() > code_items.len() && code_items.len() >= 2);
                assert_eq!(dlg.body_font_selected_index(), 0);
                assert_eq!(dlg.code_font_selected_index(), 0);
                for lbl in [&body_items[0], &code_items[0]] {
                    assert!(
                        lbl.starts_with("System Default (") || lbl.starts_with("系统默认（"),
                        "item 0 should display system default family, got {lbl:?}"
                    );
                }
                for fam in body_items[1..].iter().chain(code_items[1..].iter()) {
                    assert!(!is_excluded_katex_family(fam) && !is_generic_alias_family(fam));
                }
                assert_eq!(dlg.body_font_preview_family(), None);
                assert!(dlg.code_font_preview_family().is_some());
                assert!(!dlg.body_font_fallback_visible() && !dlg.code_font_fallback_visible());

                // 1. 选定具体正文字体与代码字体 -> 实时预览同步、保存保注释热生效、终端不受影响
                let b_idx = body_items
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(_, f)| f.eq_ignore_ascii_case(&body_a))
                    .map_or(1, |(i, _)| i);
                let c_idx = code_items
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(_, f)| f.eq_ignore_ascii_case(&mono_a))
                    .map_or(1, |(i, _)| i);
                let chosen_body = body_items[b_idx].clone();
                let chosen_code = code_items[c_idx].clone();
                dlg.select_body_font_index(b_idx as u32);
                dlg.select_code_font_index(c_idx as u32);
                pump_ms(50);
                assert_eq!(
                    dlg.body_font_preview_family().as_deref(),
                    Some(chosen_body.as_str())
                );
                assert_eq!(
                    dlg.code_font_preview_family().as_deref(),
                    Some(chosen_code.as_str())
                );

                dlg.save_config_for_test(false);
                assert!(pump_until(3000, || {
                    let s = env.services.config.snapshot();
                    s.body_font.as_deref() == Some(chosen_body.as_str())
                        && s.code_font.as_deref() == Some(chosen_code.as_str())
                }));
                drop(dlg);
                assert!(pump_until(2000, || {
                    env.win.inner.state.borrow().settings_dialog.is_none() && dlg_strong() == 0
                }));
                pump_ms(100);
                assert!(
                    std::fs::read_to_string(&env.config_path)
                        .unwrap()
                        .contains("# L25-PRESERVED-COMMENT")
                );
                assert_eq!(
                    current_body_font_family().as_deref(),
                    Some(chosen_body.as_str())
                );
                assert_eq!(
                    edit_tag_family(&env.win, "Sample.md", "code").as_deref(),
                    Some(chosen_code.as_str())
                );
                assert_eq!(
                    vte.font().and_then(|f| f.family()).map(|s| s.to_string()),
                    init_vte_fam
                );

                // 2. 未安装正文字体与未安装/非等宽代码字体：保留原值并显示警告行
                env.win
                    .inner
                    .open_settings_dialog(Some(SettingsPage::Appearance));
                let dlg = env
                    .win
                    .inner
                    .state
                    .borrow()
                    .settings_dialog
                    .clone()
                    .unwrap();
                let dlg_strong = dlg.strong_count_probe();
                assert!(pump_until(5000, || {
                    dlg.fonts_loaded() && dlg.config_loaded_for_test()
                }));
                dlg.set_body_font_spec("__MissingBodyFont__");
                dlg.set_code_font_spec("__MissingCodeFont__");
                pump_ms(40);
                let mb = dlg.body_font_selected_label().unwrap_or_default();
                let mc = dlg.code_font_selected_label().unwrap_or_default();
                assert!(
                    mb.contains("__MissingBodyFont__")
                        && (mb.contains("not installed") || mb.contains("未安装"))
                );
                assert!(
                    mc.contains("__MissingCodeFont__")
                        && (mc.contains("not installed") || mc.contains("未安装"))
                );
                assert!(
                    dlg.body_font_fallback_visible() && !dlg.body_font_fallback_text().is_empty()
                );
                assert!(
                    dlg.code_font_fallback_visible() && !dlg.code_font_fallback_text().is_empty()
                );
                assert_eq!(dlg.body_font_preview_family(), None);
                dlg.save_config_for_test(false);
                assert!(pump_until(3000, || {
                    let s = env.services.config.snapshot();
                    s.body_font.as_deref() == Some("__MissingBodyFont__")
                        && s.code_font.as_deref() == Some("__MissingCodeFont__")
                }));
                drop(dlg);
                assert!(pump_until(2000, || {
                    env.win.inner.state.borrow().settings_dialog.is_none() && dlg_strong() == 0
                }));

                env.win
                    .inner
                    .open_settings_dialog(Some(SettingsPage::Appearance));
                let dlg = env
                    .win
                    .inner
                    .state
                    .borrow()
                    .settings_dialog
                    .clone()
                    .unwrap();
                let dlg_strong = dlg.strong_count_probe();
                assert!(pump_until(5000, || {
                    dlg.fonts_loaded() && dlg.config_loaded_for_test()
                }));
                dlg.set_code_font_spec("sans-serif");
                pump_ms(40);
                let nm = dlg.code_font_selected_label().unwrap_or_default();
                assert!(
                    nm.contains("sans-serif")
                        && (nm.contains("not monospaced") || nm.contains("非等宽"))
                );
                assert!(dlg.code_font_fallback_visible());

                // 3. 切回系统默认并保存 -> 清除两键且保注释
                dlg.select_body_font_index(0);
                dlg.select_code_font_index(0);
                pump_ms(40);
                assert!(!dlg.body_font_fallback_visible() && !dlg.code_font_fallback_visible());
                dlg.save_config_for_test(false);
                assert!(pump_until(3000, || {
                    let s = env.services.config.snapshot();
                    s.body_font.is_none() && s.code_font.is_none()
                }));
                let cleared = std::fs::read_to_string(&env.config_path).unwrap();
                assert!(cleared.contains("# L25-PRESERVED-COMMENT"));
                assert!(!cleared.contains("body_font =") && !cleared.contains("code_font ="));

                // 4. 终端页回归无损 + 双零 Rc 泄漏
                drop(dlg);
                assert!(pump_until(2000, || {
                    env.win.inner.state.borrow().settings_dialog.is_none() && dlg_strong() == 0
                }));
                env.win
                    .inner
                    .open_settings_dialog(Some(SettingsPage::Terminal));
                let dlg = env
                    .win
                    .inner
                    .state
                    .borrow()
                    .settings_dialog
                    .clone()
                    .unwrap();
                let dlg_strong = dlg.strong_count_probe();
                assert!(pump_until(5000, || {
                    dlg.fonts_loaded() && dlg.config_loaded_for_test()
                }));
                pump_ms(40);
                assert!(dlg.terminal_font_items().len() >= 2);
                assert_eq!(dlg.terminal_font_selected_index(), 0);
                dlg.force_close();
                drop(dlg);
                pump_ms(140);
                assert_eq!(dlg_strong(), 0, "SettingsDialog leaked after close");
                env.close_zero_leaks();
            });
            log_guard.assert_zero_warnings(
                "l25_03_settings_appearance_dual_font_pickers_roundtrip_and_zero_leaks",
            );
        },
    );
}
