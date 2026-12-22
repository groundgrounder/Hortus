// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L23 窗口级专项回归测试：
//! 1. 真实 `vte4::Terminal` 真等宽单元格宽高比与终端内 `Ctrl+=`/`Ctrl+-`/`Ctrl+0` 快捷缩放、
//!    字体热切换不重置缩放及不干扰 Mermaid 专注模式；
//! 2. 笔记代码块 / 行内代码 / 伴随纯文本 / 改动对比 CSS 与 `TextTagTable` 同源加固及双态排版零退化；
//! 3. 设置 → 终端页真等宽字体异步下拉选择器、回退提示、实时预览、注释保留与零引用循环。

use crate::core::{CliOptions, PanelRegion};
use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::platform::monospace::{
    installed_monospace_families, is_cjk_primary_family, is_excluded_katex_family,
    is_generic_alias_family,
};
use crate::platform::style::{
    apply_tag_table_monospace_family, format_typography_css, update_editor_typography_css,
};
use crate::services::AppServices;
use crate::settings::SettingsPage;
use crate::terminal::host::{
    TERMINAL_ZOOM_MAX, TERMINAL_ZOOM_MIN, TerminalZoomAction, classify_terminal_zoom_key,
    next_terminal_font_scale,
};
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use vte4::prelude::*;

struct L23Harness {
    _tmp: tempfile::TempDir,
    config_path: PathBuf,
    services: Arc<AppServices>,
    win: HortusWindow,
}

impl L23Harness {
    fn run(
        app_id: &str,
        initial_config_toml: Option<&str>,
        notes: &[(&str, &str)],
        body: impl FnOnce(L23Harness) + 'static,
    ) {
        let owned_notes: Vec<(String, String)> = notes
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let owned_cfg = initial_config_toml.map(str::to_string);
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
                let tmp = tempfile::tempdir().unwrap();
                let vault_dir = tmp.path().join("vault");
                let cfg_dir = tmp.path().join("cfg");
                let cache_dir = tmp.path().join("cache");
                std::fs::create_dir_all(&vault_dir).unwrap();
                std::fs::create_dir_all(&cfg_dir).unwrap();
                for (rel, content) in &owned_notes {
                    let path = vault_dir.join(rel);
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).unwrap();
                    }
                    std::fs::write(&path, content).unwrap();
                }
                let config_path = cfg_dir.join("config.toml");
                if let Some(ref cfg_text) = owned_cfg {
                    std::fs::write(&config_path, cfg_text).unwrap();
                }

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
                        width: Some(1240),
                        height: Some(820),
                        ..CliOptions::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.present();
                win.inner.open_vault_path(vault_dir);
                assert!(
                    pump_until(4000, || win.inner.state.borrow().scan_complete),
                    "vault scan should complete"
                );
                pump_ms(80);
                f(L23Harness {
                    _tmp: tmp,
                    config_path,
                    services,
                    win,
                });
            }));
            if let Err(payload) = res {
                *panic_cb.borrow_mut() = Some(payload);
            }
            app.quit();
        });

        let _ = app.run_with_args(&Vec::<String>::new());
        if let Some(payload) = panic_slot.borrow_mut().take() {
            std::panic::resume_unwind(payload);
        }
    }

    fn open_note(&self, rel: &str) {
        self.win.inner.open_note_at(rel, None);
        assert!(
            pump_until(4000, || {
                self.win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get(rel)
                    .is_some_and(|t| t.source_loaded && t.reading_loaded)
            }),
            "note {rel} should finish loading"
        );
    }

    fn note_code_tag_family(&self, rel: &str, tag_name: &str) -> Option<String> {
        self.win
            .inner
            .state
            .borrow()
            .tabs
            .get(rel)?
            .edit_buffer
            .tag_table()
            .lookup(tag_name)?
            .family()
            .map(|s| s.to_string())
    }

    fn close_and_assert_zero_leaks(self) {
        self.win.inner.state.borrow_mut().close_approved = true;
        let weak = self.win.downgrade();
        let gtk_win = self.win.inner.window.clone();
        drop(self.win);
        gtk_win.close();
        drop(gtk_win);
        pump_ms(140);
        assert_eq!(
            weak.strong_count(),
            0,
            "WindowInner leaked strong reference after close"
        );
        drop(self._tmp);
    }
}

#[test]
fn l23_04_real_vte_cell_aspect_and_terminal_zoom_shortcuts() {
    // 1. 纯逻辑按键分类与上下限夹逼校验
    let ctrl = gdk::ModifierType::CONTROL_MASK;
    let ctrl_shift = ctrl | gdk::ModifierType::SHIFT_MASK;
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::equal, ctrl),
        Some(TerminalZoomAction::ZoomIn)
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::plus, ctrl_shift),
        Some(TerminalZoomAction::ZoomIn)
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::KP_Add, ctrl),
        Some(TerminalZoomAction::ZoomIn)
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::minus, ctrl),
        Some(TerminalZoomAction::ZoomOut)
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::KP_Subtract, ctrl),
        Some(TerminalZoomAction::ZoomOut)
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::_0, ctrl),
        Some(TerminalZoomAction::Reset)
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::KP_0, ctrl),
        Some(TerminalZoomAction::Reset)
    );
    // 保留 Ctrl+Shift+_ 给 readline/emacs 撤销，且忽略带 Alt/Super 的组合键
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::underscore, ctrl_shift),
        None
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::equal, ctrl | gdk::ModifierType::ALT_MASK),
        None
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::equal, ctrl | gdk::ModifierType::SUPER_MASK),
        None
    );
    assert_eq!(
        classify_terminal_zoom_key(gdk::Key::equal, gdk::ModifierType::empty()),
        None
    );

    let mut scale = 1.0;
    for _ in 0..30 {
        scale = next_terminal_font_scale(scale, TerminalZoomAction::ZoomIn);
    }
    assert!((scale - TERMINAL_ZOOM_MAX).abs() < 1e-6);
    for _ in 0..40 {
        scale = next_terminal_font_scale(scale, TerminalZoomAction::ZoomOut);
    }
    assert!((scale - TERMINAL_ZOOM_MIN).abs() < 1e-6);
    assert!((next_terminal_font_scale(scale, TerminalZoomAction::Reset) - 1.0).abs() < 1e-6);

    // 2. 真实 Xvfb + VTE4 单元格宽高比、真 XTest 快捷键缩放、apply_font 保留缩放、不干扰专注模式
    run_on_gtk_test_thread(
        "l23_04_real_vte_cell_aspect_and_terminal_zoom_shortcuts",
        || {
            let log_guard = GtkLogGuard::install();
            L23Harness::run(
                "org.hortus.test.L23VteZoom",
                None,
                &[(
                    "Diagram.md",
                    "# Diagram\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n",
                )],
                |h| {
                    h.open_note("Diagram.md");
                    let tab_id = h
                        .win
                        .inner
                        .panels()
                        .terminal_host
                        .open_shell_in_region(PanelRegion::Right);
                    h.win.inner.set_region_revealed(PanelRegion::Right, true);
                    pump_ms(180);

                    let resolved = h
                        .win
                        .inner
                        .panels()
                        .terminal_host
                        .last_resolved_font()
                        .expect("terminal_host should resolve font");
                    assert!(resolved.is_monospace);
                    assert_eq!(resolved.fallback_reason, None);
                    assert!(!resolved.resolved_family.eq_ignore_ascii_case("monospace"));
                    assert!(!is_cjk_primary_family(&resolved.resolved_family));

                    let vte = h
                        .win
                        .inner
                        .panels()
                        .terminal_host
                        .tab_vte(tab_id)
                        .expect("vte widget");
                    assert!(
                        pump_until(2000, || vte.char_width() > 0 && vte.char_height() > 0),
                        "VTE terminal should compute non-zero cell metrics"
                    );
                    let cell_w = vte.char_width();
                    let cell_h = vte.char_height();
                    let aspect = cell_w as f64 / cell_h as f64;
                    eprintln!(
                        "L23 VTE metrics: family={:?} size_pt={} cell={}x{} aspect={:.3}",
                        resolved.resolved_family, resolved.size_pt, cell_w, cell_h, aspect
                    );
                    assert!(
                        (0.40..=0.72).contains(&aspect),
                        "VTE cell_w/cell_h={aspect:.3} ({cell_w}x{cell_h}) outside healthy 0.40..=0.72 range for {:?}",
                        resolved.resolved_family
                    );

                    // 聚焦 VTE 并经 XTest 真实按键触发 Ctrl+= / Ctrl+- / Ctrl+0
                    vte.grab_focus();
                    assert!(
                        pump_until(1500, || vte.has_focus()),
                        "VTE terminal should receive keyboard focus"
                    );
                    assert!((vte.font_scale() - 1.0).abs() < 1e-6);

                    let mut xtest = XTestClient::connect();
                    xtest.press_ctrl_key(gdk::Key::equal, pump_ms);
                    assert!(
                        (vte.font_scale() - 1.1).abs() < 1e-6,
                        "Ctrl+= should zoom VTE scale to 1.1, got {}",
                        vte.font_scale()
                    );
                    xtest.press_ctrl_key(gdk::Key::equal, pump_ms);
                    assert!(
                        (vte.font_scale() - 1.2).abs() < 1e-6,
                        "second Ctrl+= should zoom VTE scale to 1.2, got {}",
                        vte.font_scale()
                    );

                    // apply_font 刷新字体族时必须保留用户当前缩放倍率
                    let families = installed_monospace_families();
                    let alt_family = families
                        .iter()
                        .find(|f| !f.eq_ignore_ascii_case(&resolved.resolved_family))
                        .cloned()
                        .unwrap_or_else(|| resolved.resolved_family.clone());
                    h.win
                        .inner
                        .panels()
                        .terminal_host
                        .apply_font(Some(alt_family));
                    pump_ms(60);
                    assert!(
                        (vte.font_scale() - 1.2).abs() < 1e-6,
                        "apply_font must preserve current font_scale=1.2, got {}",
                        vte.font_scale()
                    );

                    xtest.press_ctrl_key(gdk::Key::minus, pump_ms);
                    assert!(
                        (vte.font_scale() - 1.1).abs() < 1e-6,
                        "Ctrl+- should shrink VTE scale back to 1.1, got {}",
                        vte.font_scale()
                    );

                    // 验证打开 Mermaid 专注模式后，专注模式内缩放完全不受终端缩放拦截干扰
                    let _ = gtk4::prelude::WidgetExt::activate_action(
                        &h.win.inner.window,
                        "win.focus-diagram",
                        None,
                    );
                    assert!(
                        pump_until(2500, || h.win.inner.focus.is_open()),
                        "focus mode should open for Diagram.md"
                    );
                    pump_ms(80);
                    let term_scale_before_focus = vte.font_scale();
                    xtest.press_ctrl_key(gdk::Key::equal, pump_ms);
                    xtest.press_ctrl_key(gdk::Key::minus, pump_ms);
                    assert!(
                        (vte.font_scale() - term_scale_before_focus).abs() < 1e-6,
                        "focus mode shortcuts must not alter background terminal font_scale"
                    );
                    h.win.inner.focus.close();
                    pump_ms(60);

                    // 切回终端并按 Ctrl+0 重置缩放
                    vte.grab_focus();
                    assert!(pump_until(1500, || vte.has_focus()));
                    xtest.press_ctrl_key(gdk::Key::_0, pump_ms);
                    assert!(
                        (vte.font_scale() - 1.0).abs() < 1e-6,
                        "Ctrl+0 should reset VTE font_scale to 1.0, got {}",
                        vte.font_scale()
                    );

                    // 验证上下限夹逼在真实 VTE 上成立
                    vte.set_font_scale(TERMINAL_ZOOM_MAX);
                    xtest.press_ctrl_key(gdk::Key::equal, pump_ms);
                    assert!((vte.font_scale() - TERMINAL_ZOOM_MAX).abs() < 1e-6);
                    vte.set_font_scale(TERMINAL_ZOOM_MIN);
                    xtest.press_ctrl_key(gdk::Key::minus, pump_ms);
                    assert!((vte.font_scale() - TERMINAL_ZOOM_MIN).abs() < 1e-6);

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard
                .assert_zero_warnings("l23_04_real_vte_cell_aspect_and_terminal_zoom_shortcuts");
        },
    );
}

#[test]
fn l23_05_code_plain_text_diff_css_and_tag_table_sync_zero_regression() {
    run_on_gtk_test_thread(
        "l23_05_code_plain_text_diff_css_and_tag_table_sync_zero_regression",
        || {
            let log_guard = GtkLogGuard::install();
            let families = installed_monospace_families();
            assert!(!families.is_empty());
            let first_mono = families[0].clone();
            let second_mono = families
                .iter()
                .find(|f| !f.eq_ignore_ascii_case(&first_mono))
                .cloned()
                .unwrap_or_else(|| first_mono.clone());

            // 1. CSS 生成与特殊字符转义 0 解析错误校验
            for test_fam in [first_mono.as_str(), "Quote \"Mono\" \\ Font"] {
                let css = format_typography_css(15.0, None, test_fam);
                for selector in [
                    ".hortus-plain-text-view",
                    ".hortus-code-view",
                    ".hortus-code-view text",
                    ".hortus-note-view .hortus-code-view",
                    ".hortus-note-view .hortus-code-view text",
                    ".hortus-code-lang",
                    ".hortus-diff-hunk-header",
                    ".hortus-diff-add",
                    ".hortus-diff-del",
                    ".hortus-diff-ctx",
                ] {
                    assert!(css.contains(selector), "missing selector {selector} in CSS");
                }
                let provider = gtk4::CssProvider::new();
                let errs = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
                let errs_cb = Rc::clone(&errs);
                provider.connect_parsing_error(move |_, sec, err| {
                    errs_cb.borrow_mut().push(format!(
                        "{}:{} {err}",
                        sec.start_location().lines() + 1,
                        sec.start_location().line_chars() + 1
                    ));
                });
                provider.load_from_string(&css);
                assert!(
                    errs.borrow().is_empty(),
                    "DYNAMIC_FONT_PROVIDER CSS parse errors for {test_fam:?}: {:?}",
                    errs.borrow()
                );
            }

            // 2. 打开真实 Markdown 笔记与伴随纯文本，验证 code_font 驱动 TextTagTable 初始与热更新同步、
            //    terminal_font 变更不干扰代码标签及双态排版零退化
            let note_md = concat!(
                "# Monospace Parity\n\n",
                "Inline code `il1I O0 mW` inside prose paragraph.\n\n",
                "```rust\n",
                "fn check_align() {\n",
                "    let cols = \"0123456789\";\n",
                "}\n",
                "```\n"
            );
            let yaml_txt = "terminal:\n  font: \"monospace\"\n  aligned: true\n";
            let cfg_init = format!(
                "font_size = 15\ndefault_view = \"reading\"\ncode_font = \"{first_mono}\"\n"
            );
            let first_clone = first_mono.clone();
            let second_clone = second_mono.clone();
            L23Harness::run(
                "org.hortus.test.L23CodeCssSync",
                Some(&cfg_init),
                &[("Code.md", note_md), ("config.yaml", yaml_txt)],
                move |h| {
                    h.open_note("Code.md");
                    h.open_note("config.yaml");
                    pump_ms(80);

                    // 重新选中 Code.md 并等待阅读态完成映射与非零宽度分配，
                    // 防止后台未映射页以 0/1 px 宽度折行导致行高失真。
                    h.open_note("Code.md");
                    assert!(
                        pump_until(4000, || {
                            let st = h.win.inner.state.borrow();
                            st.tabs
                                .get("Code.md")
                                .and_then(|tab| tab.reading.as_ref())
                                .and_then(|reading| reading.text_views().into_iter().next())
                                .is_some_and(|(rtv, _)| rtv.is_mapped() && rtv.width() > 200)
                        }),
                        "Code.md reading view should be mapped with non-zero width"
                    );
                    pump_ms(80);

                    // 验证编辑态与阅读态 TextTagTable 均使用已校验真等宽家族
                    {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("Code.md").expect("Code.md tab");
                        let edit_tbl = tab.edit_buffer.tag_table();
                        for name in ["code", "codeblock", "live_math_fallback"] {
                            let fam = edit_tbl
                                .lookup(name)
                                .expect(name)
                                .family()
                                .map(|s| s.to_string());
                            assert_eq!(
                                fam.as_deref(),
                                Some(first_clone.as_str()),
                                "edit tag {name} should use {first_clone:?}"
                            );
                        }
                        let reading = tab.reading.as_ref().expect("reading surface");
                        for (_, buf) in reading.text_views() {
                            let rtbl = buf.tag_table();
                            for name in ["code", "codeblock"] {
                                if let Some(tag) = rtbl.lookup(name) {
                                    assert_eq!(
                                        tag.family().as_deref(),
                                        Some(first_clone.as_str()),
                                        "reading tag {name} should use {first_clone:?}"
                                    );
                                }
                            }
                        }
                    }

                    // 校验阅读态与编辑态行高一致与零 pixels_below_lines>=2 护栏（防 GNOME/gtk#8346）
                    let read_line_heights = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("Code.md").expect("Code.md tab");
                        let edit_tbl = tab.edit_buffer.tag_table();
                        for name in ["code", "codeblock", "live_math_fallback"] {
                            let tag = edit_tbl.lookup(name).unwrap();
                            assert!(
                                tag.pixels_below_lines() < 2,
                                "edit tag {name} must preserve GNOME/gtk#8346 guardrail"
                            );
                        }
                        let reading = tab.reading.as_ref().expect("reading surface");
                        let (rtv, rbuf) = reading
                            .text_views()
                            .into_iter()
                            .next()
                            .expect("reading text view");
                        let (_, h0) = rtv.line_yrange(&rbuf.iter_at_line(0).unwrap());
                        let (_, h2) = rtv.line_yrange(&rbuf.iter_at_line(2).unwrap());
                        (h0, h2)
                    };
                    h.win.inner.switch_edit_mode();
                    assert!(
                        pump_until(4000, || {
                            let st = h.win.inner.state.borrow();
                            st.tabs.get("Code.md").is_some_and(|tab| {
                                tab.editing
                                    && tab.edit_view.is_mapped()
                                    && tab.edit_view.width() > 200
                            })
                        }),
                        "Code.md edit view should be mapped with non-zero width"
                    );
                    pump_ms(100);
                    let edit_line_heights = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("Code.md").expect("Code.md tab");
                        let (_, h0) = tab
                            .edit_view
                            .line_yrange(&tab.edit_buffer.iter_at_line(0).unwrap());
                        let (_, h2) = tab
                            .edit_view
                            .line_yrange(&tab.edit_buffer.iter_at_line(2).unwrap());
                        (h0, h2)
                    };
                    assert!(read_line_heights.0 > 0 && edit_line_heights.0 > 0);
                    assert!(read_line_heights.1 > 0 && edit_line_heights.1 > 0);
                    assert!(
                        (read_line_heights.0 - edit_line_heights.0).abs() <= 2
                            && (read_line_heights.1 - edit_line_heights.1).abs() <= 2,
                        "reading vs edit line height regressed: reading={read_line_heights:?}, edit={edit_line_heights:?}"
                    );
                    h.win.inner.switch_edit_mode();
                    pump_ms(80);

                    // 仅改 terminal_font 不得影响笔记 code / codeblock / live_math_fallback 标签
                    let mut term_only_cfg = h.services.config.snapshot();
                    term_only_cfg.terminal_font = Some(second_clone.clone());
                    h.win.inner.apply_config_update(&term_only_cfg);
                    pump_ms(80);
                    for name in ["code", "codeblock", "live_math_fallback"] {
                        assert_eq!(
                            h.note_code_tag_family("Code.md", name).as_deref(),
                            Some(first_clone.as_str()),
                            "changing terminal_font must not alter edit tag {name}"
                        );
                    }

                    // 配置热更新切换 code_font：验证全部打开标签页 TextTagTable 实时刷新
                    let mut next_cfg = h.services.config.snapshot();
                    next_cfg.code_font = Some(second_clone.clone());
                    h.win.inner.apply_config_update(&next_cfg);
                    pump_ms(100);
                    for name in ["code", "codeblock", "live_math_fallback"] {
                        assert_eq!(
                            h.note_code_tag_family("Code.md", name).as_deref(),
                            Some(second_clone.as_str()),
                            "edit tag {name} should refresh to {second_clone:?}"
                        );
                    }
                    if let Some(ref reading) = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("Code.md")
                        .unwrap()
                        .reading
                    {
                        for (_, buf) in reading.text_views() {
                            if let Some(tag) = buf.tag_table().lookup("code") {
                                assert_eq!(
                                    tag.family().as_deref(),
                                    Some(second_clone.as_str()),
                                    "reading tag code should refresh to {second_clone:?}"
                                );
                            }
                        }
                    }

                    // 独立验证 apply_tag_table_monospace_family 边界
                    let standalone = crate::platform::style::create_edit_tag_table();
                    apply_tag_table_monospace_family(&standalone, &first_clone);
                    assert_eq!(
                        standalone.lookup("code").unwrap().family().as_deref(),
                        Some(first_clone.as_str())
                    );
                    // 恢复默认等宽 CSS，避免影响后续顺序执行的用例
                    let default_code = crate::platform::monospace::resolve_code_font(None);
                    update_editor_typography_css(15.0, None, &default_code.code_family);

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard.assert_zero_warnings(
                "l23_05_code_plain_text_diff_css_and_tag_table_sync_zero_regression",
            );
        },
    );
}

#[test]
fn l23_06_settings_terminal_font_selector_roundtrip_and_zero_leaks() {
    run_on_gtk_test_thread(
        "l23_06_settings_terminal_font_selector_roundtrip_and_zero_leaks",
        || {
            let log_guard = GtkLogGuard::install();
            let initial_toml =
                "# L23-PRESERVED-COMMENT\nfont_size = 15\ndefault_view = \"reading\"\n";
            L23Harness::run(
                "org.hortus.test.L23SettingsSelector",
                Some(initial_toml),
                &[("Note.md", "# Note\n\nCheck `inline_code()` refresh.\n")],
                |h| {
                    h.open_note("Note.md");
                    let tab_id = h
                        .win
                        .inner
                        .panels()
                        .terminal_host
                        .open_shell_in_region(PanelRegion::Right);
                    h.win.inner.set_region_revealed(PanelRegion::Right, true);
                    pump_ms(120);

                    h.win
                        .inner
                        .open_settings_dialog(Some(SettingsPage::Terminal));
                    let dlg = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("settings dialog should open");
                    let dlg_strong_count = dlg.strong_count_probe();

                    assert!(
                        pump_until(4000, || {
                            dlg.terminal_fonts_loaded() && dlg.config_loaded_for_test()
                        }),
                        "settings dialog should finish async monospace enumeration and config load"
                    );

                    let items = dlg.terminal_font_items();
                    assert!(
                        items.len() >= 2,
                        "expected System Default + >=1 true monospace family, got {items:?}"
                    );
                    assert_eq!(dlg.terminal_font_selected_index(), 0);
                    let default_lbl = items[0].as_str();
                    assert!(
                        default_lbl.starts_with("System Default (")
                            || default_lbl.starts_with("系统默认（"),
                        "item 0 should display resolved system default family, got {default_lbl:?}"
                    );
                    assert!(!dlg.terminal_font_fallback_visible());
                    for fam in &items[1..] {
                        assert!(!is_excluded_katex_family(fam), "KaTeX leaked: {fam}");
                        assert!(!is_generic_alias_family(fam), "generic alias leaked: {fam}");
                        assert!(
                            !fam.eq_ignore_ascii_case("Noto Sans CJK SC")
                                && !fam.eq_ignore_ascii_case("DejaVu Sans"),
                            "proportional font leaked into selector: {fam}"
                        );
                    }

                    // 1. 选定具体真等宽终端字体并保存：验证预览同步、写盘保留注释、VTE 终端热刷新，
                    //    且不改动笔记 code 标签（三项字体独立契约）
                    let code_tag_before = h.note_code_tag_family("Note.md", "code");
                    let chosen_idx = items
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, f)| {
                            code_tag_before
                                .as_deref()
                                .is_none_or(|cur| !f.eq_ignore_ascii_case(cur))
                        })
                        .map_or(1, |(i, _)| i);
                    let chosen_family = items[chosen_idx].clone();
                    dlg.select_terminal_font_index(chosen_idx as u32);
                    pump_ms(40);
                    assert!(!dlg.terminal_font_fallback_visible());
                    assert_eq!(
                        dlg.terminal_font_preview_family().as_deref(),
                        Some(chosen_family.as_str())
                    );
                    dlg.save_config_for_test(false);
                    assert!(
                        pump_until(3000, || {
                            h.services.config.snapshot().terminal_font.as_deref()
                                == Some(chosen_family.as_str())
                        }),
                        "saving selected monospace family should update ConfigSnapshot"
                    );
                    drop(dlg);
                    assert!(
                        pump_until(2000, || {
                            h.win.inner.state.borrow().settings_dialog.is_none()
                                && dlg_strong_count() == 0
                        }),
                        "SettingsDialog should auto-close and drop cleanly after saving"
                    );
                    let saved_toml = std::fs::read_to_string(&h.config_path).unwrap();
                    assert!(
                        saved_toml.contains("# L23-PRESERVED-COMMENT"),
                        "config.toml comments must be preserved"
                    );
                    let vte = h.win.inner.panels().terminal_host.tab_vte(tab_id).unwrap();
                    assert_eq!(
                        vte.font().and_then(|f| f.family()).as_deref(),
                        Some(chosen_family.as_str()),
                        "open VTE terminal should hot-refresh to selected family"
                    );
                    assert_eq!(
                        h.note_code_tag_family("Note.md", "code"),
                        code_tag_before,
                        "changing terminal_font must not alter note code tag"
                    );

                    // 2. 未安装字体与非等宽字体均保留原值并显示清晰回退提示
                    h.win
                        .inner
                        .open_settings_dialog(Some(SettingsPage::Terminal));
                    let dlg = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("settings dialog should reopen");
                    let dlg_strong_count = dlg.strong_count_probe();
                    assert!(pump_until(4000, || {
                        dlg.terminal_fonts_loaded() && dlg.config_loaded_for_test()
                    }));
                    dlg.set_terminal_font_spec("Menlo");
                    pump_ms(30);
                    let missing_lbl = dlg.terminal_font_selected_label().unwrap_or_default();
                    assert!(
                        missing_lbl.contains("Menlo")
                            && (missing_lbl.contains("not installed")
                                || missing_lbl.contains("未安装")),
                        "missing font item should show not installed suffix, got {missing_lbl:?}"
                    );
                    assert!(dlg.terminal_font_fallback_visible());
                    assert!(!dlg.terminal_font_fallback_text().is_empty());

                    dlg.set_terminal_font_spec("sans-serif");
                    pump_ms(30);
                    let prop_lbl = dlg.terminal_font_selected_label().unwrap_or_default();
                    assert!(
                        prop_lbl.contains("sans-serif")
                            && (prop_lbl.contains("not monospaced") || prop_lbl.contains("非等宽")),
                        "proportional font item should show not monospaced suffix, got {prop_lbl:?}"
                    );
                    assert!(dlg.terminal_font_fallback_visible());

                    // 3. 兼容旧自动化与带字号规格 "Monospace 13"
                    dlg.set_terminal_font_spec("Monospace 13");
                    pump_ms(30);
                    assert_eq!(
                        dlg.terminal_font_selected_label().as_deref(),
                        Some("Monospace 13")
                    );
                    assert!(!dlg.terminal_font_fallback_visible());
                    dlg.save_config_for_test(false);
                    assert!(
                        pump_until(3000, || {
                            h.services.config.snapshot().terminal_font.as_deref()
                                == Some("Monospace 13")
                        }),
                        "Monospace 13 roundtrip must succeed"
                    );
                    drop(dlg);
                    assert!(pump_until(2000, || {
                        h.win.inner.state.borrow().settings_dialog.is_none()
                            && dlg_strong_count() == 0
                    }));

                    // 4. 选回系统默认并保存，清除 terminal_font 并保留注释
                    h.win
                        .inner
                        .open_settings_dialog(Some(SettingsPage::Terminal));
                    let dlg = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("settings dialog should reopen for reset");
                    let dlg_strong_count = dlg.strong_count_probe();
                    assert!(pump_until(4000, || {
                        dlg.terminal_fonts_loaded() && dlg.config_loaded_for_test()
                    }));
                    dlg.select_terminal_font_index(0);
                    pump_ms(30);
                    assert!(!dlg.terminal_font_fallback_visible());
                    dlg.save_config_for_test(false);
                    assert!(
                        pump_until(3000, || h
                            .services
                            .config
                            .snapshot()
                            .terminal_font
                            .is_none()),
                        "selecting System Default and saving must clear terminal_font"
                    );
                    let cleared_toml = std::fs::read_to_string(&h.config_path).unwrap();
                    assert!(cleared_toml.contains("# L23-PRESERVED-COMMENT"));

                    // 5. 自动关闭设置窗与关闭主窗，验证双零引用循环
                    drop(dlg);
                    assert!(
                        pump_until(2000, || {
                            h.win.inner.state.borrow().settings_dialog.is_none()
                                && dlg_strong_count() == 0
                        }),
                        "SettingsDialog leaked strong reference after auto-close"
                    );
                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard.assert_zero_warnings(
                "l23_06_settings_terminal_font_selector_roundtrip_and_zero_leaks",
            );
        },
    );
}
