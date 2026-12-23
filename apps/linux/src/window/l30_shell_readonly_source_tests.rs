// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L30 专项回归测试与公开演示库截图自证：
//! - A1：阅读态只读源码四态正交切换、只读守卫、双击原位无跳动切编辑（主窗与单文件窗对称）
//! - A2：底部格式工具栏 `Ctrl+Alt+B` 显隐开关、多窗同步、`linux-prefs.toml` 持久化与损坏回退
//! - A3：底栏移除、终端按需归入右侧栏、旧 `layout.toml` 无损迁移与合法空 `bottom` 占位往返
//! - A4：纯单图标侧栏工具条、同侧多终端轻序号角标、内联 `+` 180px 不裁切、精简顶栏与 `expand_tabs`
//! - A5：公开 `fixtures/demo-vault` 4 张虚拟屏 PNG 视觉自证（零个人路径、临时目录自动清理）

use crate::core::{CliOptions, ColorSchemeChoice, PanelRegion, StaticToolKind};
use crate::dock::DockTabId;
use crate::editor::format_toolbar::FormatToolbarPolicy;
use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::i18n::{Key, fmt1, tr};
use crate::services::AppServices;
use crate::services::ui_prefs::{linux_prefs_path_with_core, load_show_format_toolbar_with_core};
use crate::window::HortusWindow;
use crate::window::actions::{apply_color_scheme, build_primary_menu};
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use crate::window::menu::build_standalone_primary_menu;
use crate::window::open_router::route_open_targets;
use crate::window::sidebar_resize::{DEFAULT_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::{
    AgentProfile, AgentProxyConfig, EditableConfigInput, LayoutState, PanelGroup, RegionLayout,
};
use hortus_ffi::{MarkdownFormatAction, WorkspaceCore};
use libadwaita as adw;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use vte4::prelude::TerminalExt as _;

fn buffer_text(buf: &gtk4::TextBuffer) -> String {
    buf.text(&buf.start_iter(), &buf.end_iter(), true)
        .to_string()
}

fn collect_menu_entries(menu: &gio::MenuModel) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for idx in 0..menu.n_items() {
        let label = menu
            .item_attribute_value(idx, "label", Some(glib::VariantTy::STRING))
            .and_then(|v| v.str().map(str::to_string));
        let action = menu
            .item_attribute_value(idx, "action", Some(glib::VariantTy::STRING))
            .and_then(|v| v.str().map(str::to_string));
        if let Some(lbl) = label {
            out.push((lbl, action));
        }
        if let Some(sub) = menu.item_link(idx, gio::MENU_LINK_SECTION) {
            out.extend(collect_menu_entries(&sub));
        }
        if let Some(sub) = menu.item_link(idx, gio::MENU_LINK_SUBMENU) {
            out.extend(collect_menu_entries(&sub));
        }
    }
    out
}

fn find_descendants_matching(
    root: &gtk4::Widget,
    pred: &impl Fn(&gtk4::Widget) -> bool,
    out: &mut Vec<gtk4::Widget>,
) {
    if pred(root) {
        out.push(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        find_descendants_matching(&c, pred, out);
        child = c.next_sibling();
    }
}

fn close_window_and_verify_zero_leaks(win: HortusWindow) {
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    // 清理可能打开的终端标签页，避免关闭时触发前台任务确认框。
    if let Some(folder) = &win.inner.folder {
        let term_ids: Vec<u64> = PanelRegion::ALL
            .into_iter()
            .flat_map(|r| folder.tool_dock.tabs_in_region(r))
            .filter_map(|id| match id {
                DockTabId::Terminal(tid) => Some(tid),
                DockTabId::Static(_) => None,
            })
            .collect();
        for tid in term_ids {
            folder.tool_dock.force_close_terminal_tab(tid);
            folder.terminal_host.close_tab_from_dock(tid);
        }
    }
    pump_ms(40);
    drop(win);
    gtk_win.close();
    assert!(
        pump_until(3000, || weak.strong_count() == 0),
        "HortusWindow leaked after close (strong_count={})",
        weak.strong_count()
    );
    drop(gtk_win);
    pump_ms(40);
}

fn run_adw_app(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    crate::register_app_accelerators(&app);
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);

    app.connect_activate(move |app| {
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let _hold = app.hold();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::platform::style::install_css();
            f(app);
        }));
        if let Err(payload) = res {
            *panic_cb.borrow_mut() = Some(payload);
        }
        for w in app.windows() {
            w.close();
        }
        pump_ms(80);
        drop(_hold);
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            std::fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

pub(super) fn capture_window_rgba(
    window: &adw::ApplicationWindow,
    output_path: &Path,
) -> Result<(i32, i32, Vec<u8>), String> {
    let mut last_err = String::from("empty render node");
    for _ in 0..30 {
        let width = window.width().max(1);
        let height = window.height().max(1);
        let paintable = gtk4::WidgetPaintable::new(Some(window));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let Some(node) = snapshot.to_node() else {
            last_err = "empty render node".to_string();
            pump_ms(60);
            continue;
        };
        let Some(renderer) = gtk4::prelude::NativeExt::renderer(window) else {
            last_err = "window GskRenderer unavailable".to_string();
            pump_ms(60);
            continue;
        };
        let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        let texture = renderer.render_texture(&node, Some(&bounds));
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        texture
            .save_to_png(output_path)
            .map_err(|e| format!("save_to_png failed: {e}"))?;
        let tw = texture.width().max(1);
        let th = texture.height().max(1);
        let stride = (tw as usize) * 4;
        let mut bytes = vec![0u8; stride * (th as usize)];
        texture.download(&mut bytes, stride);
        return Ok((tw, th, bytes));
    }
    Err(last_err)
}

fn mean_luminance_and_variance(rgba: &[u8]) -> (f64, f64) {
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for px in rgba.chunks_exact(4).step_by(4) {
        let luma =
            0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]);
        sum += luma;
        sum_sq += luma * luma;
        count += 1;
    }
    if count == 0 {
        return (0.0, 0.0);
    }
    let mean = sum / (count as f64);
    let var = (sum_sq / (count as f64) - mean * mean).max(0.0);
    (mean, var)
}

fn build_long_test_markdown() -> String {
    let mut md = String::from("# L30 Readonly Source Test\n\n");
    for idx in 1..=28 {
        md.push_str(&format!(
            "Intro paragraph {idx:02}: padding text so mid-document scrolling stays well away from top and bottom bounds.\n\n"
        ));
    }
    md.push_str("## Mid Target Section\n\n");
    md.push_str("Mid-doc readonly source target alpha beta gamma.\n\n");
    md.push_str("- [ ] pending readonly task\n\n");
    md.push_str("| ColA | ColB |\n|---|---|\n| 1 | 2 |\n\n");
    for idx in 1..=28 {
        md.push_str(&format!(
            "Outro paragraph {idx:02}: trailing lines providing ample scroll headroom below target.\n\n"
        ));
    }
    md
}

fn scroll_edit_substring_into_middle_and_locate(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    edit_scrolled: &gtk4::ScrolledWindow,
    needle: &str,
) -> (usize, f64, f64) {
    let full = buffer_text(edit_buffer);
    let byte_off = full
        .find(needle)
        .unwrap_or_else(|| panic!("substring `{needle}` missing from buffer"));
    let char_off = full[..byte_off].chars().count();
    let iter = edit_buffer.iter_at_offset(char_off as i32);
    let rect = edit_view.iter_location(&iter);
    let adj = edit_scrolled.vadjustment();
    let target_scroll = (f64::from(rect.y()) - adj.page_size() * 0.45).clamp(
        adj.lower(),
        (adj.upper() - adj.page_size()).max(adj.lower()),
    );
    adj.set_value(target_scroll);
    pump_ms(120);

    let iter_now = edit_buffer.iter_at_offset((char_off + 2) as i32);
    let r = edit_view.iter_location(&iter_now);
    let (wx, wy) = edit_view.buffer_to_window_coords(
        gtk4::TextWindowType::Widget,
        r.x() + (r.width().max(6) / 2),
        r.y() + (r.height().max(12) / 2),
    );
    (char_off + 2, f64::from(wx), f64::from(wy))
}

/// A1：阅读态只读源码 + 四态正交切换 + 全量修改守卫 + 双击原位无跳动切编辑（文件夹窗与单文件轻量窗 100% 对称）。
#[test]
fn l30_a1_readonly_source_and_dblclick_folder_and_standalone() {
    run_on_gtk_test_thread(
        "l30_a1_readonly_source_and_dblclick_folder_and_standalone",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let long_md = build_long_test_markdown();
            std::fs::write(vault.join("long.md"), &long_md).unwrap();
            std::fs::write(vault.join("plain.txt"), "plain text line\n").unwrap();
            std::fs::write(vault.join("diag.mmd"), "flowchart LR\n  A --> B\n").unwrap();

            let long_md_folder = long_md.clone();
            // 1. 文件夹主窗口全流程验证
            TestWindowHarness::run_with_vault(&vault, move |h| {
                let mut xtest = XTestClient::connect();
                h.win.inner.open_note_at("long.md", None);
                assert!(pump_until(5000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("long.md")
                        .is_some_and(|t| t.reading_loaded && t.source_loaded)
                }));
                pump_ms(120);

                // 初始为渲染阅读态 (!editing && !source_mode)
                assert!(h.win.inner.source_mode_toggle.is_visible());
                assert!(h.win.inner.source_mode_toggle.is_sensitive());
                assert!(!h.win.inner.source_mode_toggle.is_active());
                assert_eq!(
                    h.win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToEditing))
                );
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(!tab.editing && !tab.source_mode);
                    assert!(!tab.format_toolbar.is_visible());
                }

                // 在阅读态通过真实 XTest Ctrl+/ 进入只读源码态
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                assert!(
                    pump_until(2000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .is_some_and(|t| !t.editing && t.source_mode)
                    }),
                    "Ctrl+/ in reading mode must enter readonly source mode without editing"
                );
                pump_ms(100);

                let (edit_view, edit_buf, edit_scrolled, tb, find) = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(tab.is_readonly_source());
                    assert_eq!(
                        tab.content_stack.visible_child_name().as_deref(),
                        Some("edit")
                    );
                    assert!(!tab.edit_view.is_editable());
                    assert!(!tab.edit_view.is_cursor_visible());
                    assert!(!tab.format_toolbar.is_visible());
                    (
                        tab.edit_view.clone(),
                        tab.edit_buffer.clone(),
                        tab.edit_scrolled.clone(),
                        tab.format_toolbar.clone(),
                        tab.find.clone(),
                    )
                };
                assert!(h.win.inner.source_mode_toggle.is_active());
                assert_eq!(
                    h.win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToEditing))
                );

                let original_text = buffer_text(&edit_buf);
                assert_eq!(original_text, long_md_folder);

                // 允许项：选字 -> active_note_selection、复制纯文本、Ctrl+F 查找（但禁止替换）
                let alpha_byte = original_text.find("alpha beta").unwrap();
                let alpha_char = original_text[..alpha_byte].chars().count();
                let s_it = edit_buf.iter_at_offset(alpha_char as i32);
                let e_it = edit_buf.iter_at_offset((alpha_char + "alpha beta".len()) as i32);
                edit_buf.select_range(&e_it, &s_it);
                assert_eq!(
                    h.win.inner.active_note_selection().as_deref(),
                    Some("alpha beta"),
                    "active_note_selection must read edit_buffer in readonly source mode"
                );
                h.win.inner.copy_active_note_plain_text();

                h.win.inner.find_open(true);
                pump_ms(60);
                assert!(find.is_open());
                find.set_query("alpha beta");
                pump_ms(60);
                #[cfg(feature = "automation")]
                assert!(find.stats().matches >= 1);
                find.next();
                pump_ms(40);
                find.set_replacement("MUTATED_BY_FIND");
                find.replace_current();
                find.replace_all();
                pump_ms(60);
                find.close();
                pump_ms(40);
                assert_eq!(
                    buffer_text(&edit_buf),
                    original_text,
                    "replace in readonly source must be blocked"
                );

                // 阻断项：格式快捷键、任务勾选、表格对齐、Agent 插入、直接键入均被拦截且 0 脏态
                assert!(
                    !h.win
                        .inner
                        .apply_format_action_for_tab("long.md", MarkdownFormatAction::Bold)
                );
                assert!(
                    !h.win
                        .inner
                        .apply_format_action_for_tab("long.md", MarkdownFormatAction::Italic)
                );
                let task_char = original_text[..original_text.find("- [ ] pending").unwrap()]
                    .chars()
                    .count();
                let task_it = edit_buf.iter_at_offset(task_char as i32);
                edit_buf.place_cursor(&task_it);
                h.win.inner.perform_toggle_task();
                let table_char = original_text[..original_text.find("| ColA |").unwrap()]
                    .chars()
                    .count();
                let table_it = edit_buf.iter_at_offset(table_char as i32);
                edit_buf.place_cursor(&table_it);
                h.win.inner.perform_align_table();
                assert!(
                    !h.win
                        .inner
                        .insert_text_at_active_editor_cursor("SHOULD_NOT_INSERT"),
                    "Agent cursor insert must return false in readonly source mode"
                );
                edit_view.grab_focus();
                pump_ms(40);
                xtest.press_key(gdk::Key::x, pump_ms);
                xtest.press_key(gdk::Key::y, pump_ms);
                pump_ms(60);

                assert_eq!(buffer_text(&edit_buf), original_text);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(!tab.editing && tab.source_mode);
                    assert!(!tab.edit_state.borrow().dirty);
                }

                // 双击中段原位切入编辑态（精确落点 + 零跳动）
                let (expected_off, wx, wy) = scroll_edit_substring_into_middle_and_locate(
                    &edit_view,
                    &edit_buf,
                    &edit_scrolled,
                    "alpha beta gamma",
                );
                let scroll_before = edit_scrolled.vadjustment().value();
                assert!(scroll_before > 80.0, "expected scrolled mid-doc position");
                let (rx, ry) = xtest.widget_point_to_root(&edit_view, wx as f32, wy as f32);
                xtest.double_click_at(rx, ry, pump_ms);

                assert!(
                    pump_until(2000, || {
                        let st = h.win.inner.state.borrow();
                        let tab = &st.tabs["long.md"];
                        tab.editing && tab.source_mode && tab.edit_view.is_editable()
                    }),
                    "double-click in readonly source must switch in-place to editable source"
                );
                pump_ms(120);

                let scroll_after = edit_scrolled.vadjustment().value();
                let drift = (scroll_after - scroll_before).abs();
                assert!(
                    drift <= 2.0,
                    "readonly source double-click scroll drift {drift:.2}px > 2.0px"
                );
                let cursor_it = edit_buf.iter_at_mark(&edit_buf.get_insert());
                let cursor_off = cursor_it.offset() as usize;
                assert!(
                    cursor_off.abs_diff(expected_off) <= 4,
                    "cursor offset {cursor_off} drifted from clicked offset {expected_off}"
                );
                assert!(edit_view.is_cursor_visible());
                assert!(edit_view.has_focus());
                assert!(tb.is_visible());
                assert_eq!(
                    h.win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToReading))
                );

                // 可编辑源码态再次双击 -> 保留编辑源码态并走原生选词，不误切视图
                xtest.double_click_at(rx, ry, pump_ms);
                pump_ms(100);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(tab.editing && tab.source_mode);
                    assert!(tab.edit_view.is_editable());
                }

                // 四态正交无损切换验证
                // (editing, source) -> Ctrl+E -> (!editing, source)
                let scroll_lock = edit_scrolled.vadjustment().value();
                h.win.inner.switch_edit_mode();
                pump_ms(100);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(!tab.editing && tab.source_mode);
                    assert!(!tab.edit_view.is_editable());
                    assert!(!tab.edit_view.is_cursor_visible());
                    assert!(!tab.format_toolbar.is_visible());
                    assert!((tab.edit_scrolled.vadjustment().value() - scroll_lock).abs() <= 2.0);
                }
                assert_eq!(
                    h.win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToEditing))
                );

                // (!editing, source) -> Ctrl+E -> (editing, source)
                h.win.inner.switch_edit_mode();
                pump_ms(100);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(tab.editing && tab.source_mode && tab.edit_view.is_editable());
                    assert!(tab.format_toolbar.is_visible());
                    assert!((tab.edit_scrolled.vadjustment().value() - scroll_lock).abs() <= 2.0);
                }

                // (editing, source) -> toggle_source_mode -> (editing, !source)
                h.win.inner.toggle_source_mode();
                pump_ms(100);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(tab.editing && !tab.source_mode);
                    assert!(tab.format_toolbar.is_visible());
                }

                // (editing, !source) -> switch_edit_mode -> (!editing, !source)
                h.win.inner.switch_edit_mode();
                pump_ms(100);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(!tab.editing && !tab.source_mode);
                    assert_eq!(
                        tab.content_stack.visible_child_name().as_deref(),
                        Some("reading")
                    );
                    assert!(!tab.format_toolbar.is_visible());
                }

                // 渲染阅读态 (!editing && !source_mode) 保留既有 L27b 契约：Agent 插入自动切编辑并成功插入
                assert!(
                    h.win
                        .inner
                        .insert_text_at_active_editor_cursor("AGENT_RENDERED_OK"),
                    "rendered reading mode must keep L27b auto-switch-to-edit insert contract"
                );
                pump_ms(80);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["long.md"];
                    assert!(tab.editing);
                    assert!(buffer_text(&tab.edit_buffer).contains("AGENT_RENDERED_OK"));
                }
                // 还原文本保持干净退出
                edit_buf.set_text(&original_text);
                pump_ms(40);
                h.win.inner.state.borrow().tabs["long.md"]
                    .edit_state
                    .borrow_mut()
                    .dirty = false;

                // 非 Markdown 文件：顶栏 [</>] 保持隐藏/禁用
                for non_md in ["plain.txt", "diag.mmd"] {
                    h.win.inner.open_note_at(non_md, None);
                    assert!(pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get(non_md)
                            .is_some_and(|t| t.source_loaded)
                    }));
                    pump_ms(60);
                    assert!(
                        !h.win.inner.source_mode_toggle.is_visible()
                            || !h.win.inner.source_mode_toggle.is_sensitive(),
                        "{non_md} must not expose active source mode toggle"
                    );
                }
            });

            // 2. 单文件轻量窗 100% 对称验证
            let standalone_md = tmp.path().join("standalone_long.md");
            std::fs::write(&standalone_md, &long_md).unwrap();
            run_adw_app("org.hortus.test.L30A1Standalone", move |app| {
                let mut xtest = XTestClient::connect();
                let cfg_tmp = tempfile::tempdir().unwrap();
                let core = WorkspaceCore::in_directories(
                    cfg_tmp.path().join("cfg").to_string_lossy().into_owned(),
                    cfg_tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let services = AppServices::init_for_test(core);
                let report = route_open_targets(
                    app,
                    std::slice::from_ref(&standalone_md),
                    Some(services),
                    &CliOptions {
                        width: Some(920),
                        height: Some(740),
                        ..CliOptions::default()
                    },
                );
                assert!(report.errors.is_empty(), "{:?}", report.errors);
                let win = report.opened_windows.into_iter().next().unwrap();
                assert!(pump_until(4000, || {
                    let st = win.inner.state.borrow();
                    !st.tabs.is_empty()
                        && st
                            .tabs
                            .values()
                            .all(|t| t.source_loaded && t.reading_loaded && t.editing)
                }));
                pump_ms(120);
                let key = win.inner.active_tab_path().unwrap();

                // 切到阅读态再切阅读只读源码
                win.inner.switch_edit_mode();
                pump_ms(100);
                win.inner.toggle_source_mode();
                pump_ms(100);
                let (edit_view, edit_buf, edit_scrolled) = {
                    let st = win.inner.state.borrow();
                    let tab = &st.tabs[&key];
                    assert!(tab.is_readonly_source());
                    assert!(!tab.edit_view.is_editable());
                    assert!(!tab.edit_view.is_cursor_visible());
                    assert!(!tab.format_toolbar.is_visible());
                    (
                        tab.edit_view.clone(),
                        tab.edit_buffer.clone(),
                        tab.edit_scrolled.clone(),
                    )
                };
                assert_eq!(
                    win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToEditing))
                );
                assert!(
                    !win.inner
                        .insert_text_at_active_editor_cursor("STANDALONE_BLOCKED")
                );

                // 单文件窗双击原位平滑切编辑
                let (expected_off, wx, wy) = scroll_edit_substring_into_middle_and_locate(
                    &edit_view,
                    &edit_buf,
                    &edit_scrolled,
                    "alpha beta gamma",
                );
                let scroll_before = edit_scrolled.vadjustment().value();
                let (rx, ry) = xtest.widget_point_to_root(&edit_view, wx as f32, wy as f32);
                xtest.double_click_at(rx, ry, pump_ms);

                assert!(
                    pump_until(2000, || {
                        let st = win.inner.state.borrow();
                        let tab = &st.tabs[&key];
                        tab.editing && tab.source_mode && tab.edit_view.is_editable()
                    }),
                    "standalone readonly source double-click must switch in-place to editing"
                );
                pump_ms(100);
                assert!((edit_scrolled.vadjustment().value() - scroll_before).abs() <= 2.0);
                let cursor_off = edit_buf.iter_at_mark(&edit_buf.get_insert()).offset() as usize;
                assert!(cursor_off.abs_diff(expected_off) <= 4);
                assert!(
                    win.inner.state.borrow().tabs[&key]
                        .format_toolbar
                        .is_visible()
                );
                assert_eq!(
                    win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToReading))
                );

                close_window_and_verify_zero_leaks(win);
            });

            log_guard.assert_zero_warnings("l30_a1_readonly_source_and_dblclick");
        },
    );
}

/// A2：底部格式工具栏显隐策略矩阵、菜单与快捷键、多窗同步、`linux-prefs.toml` 持久化与损坏回退。
#[test]
fn l30_a2_format_toolbar_toggle_and_persistence() {
    // 1. 显隐纯函数 5 参数完整矩阵
    for loaded in [false, true] {
        for editing in [false, true] {
            for is_md in [false, true] {
                for focus_open in [false, true] {
                    for user_enabled in [false, true] {
                        let expected = loaded && editing && is_md && !focus_open && user_enabled;
                        assert_eq!(
                            FormatToolbarPolicy::is_visible(
                                loaded,
                                editing,
                                is_md,
                                focus_open,
                                user_enabled
                            ),
                            expected
                        );
                    }
                }
            }
        }
    }

    // 2. 主菜单与单文件菜单均包含「格式工具栏」-> win.toggle-format-toolbar
    for (name, menu) in [
        ("folder", build_primary_menu()),
        ("standalone", build_standalone_primary_menu()),
    ] {
        let entries = collect_menu_entries(menu.upcast_ref());
        assert!(
            entries.iter().any(|(lbl, act)| {
                lbl == tr(Key::MenuFormatToolbar)
                    && act.as_deref() == Some("win.toggle-format-toolbar")
            }),
            "{name} menu must include MenuFormatToolbar -> win.toggle-format-toolbar"
        );
    }

    // 3. 文件夹窗 + 单文件窗多窗同步 + linux-prefs.toml 跨重启持久化 + 损坏回退
    run_on_gtk_test_thread("l30_a2_format_toolbar_toggle_and_persistence", || {
        let log_guard = GtkLogGuard::install();
        run_adw_app("org.hortus.test.L30A2", |app| {
            assert_eq!(
                app.accels_for_action("win.toggle-format-toolbar")
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>(),
                vec!["<Control><Alt>b"]
            );

            let tmp = tempfile::tempdir().unwrap();
            let cfg_dir = tmp.path().join("cfg");
            let cache_dir = tmp.path().join("cache");
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Doc.md"),
                "# Doc\n\n```mermaid\nflowchart TD\n  A --> B\n```\n\nBody text.\n",
            )
            .unwrap();
            std::fs::write(vault.join("cfg.toml"), "flag = true\n").unwrap();
            std::fs::write(vault.join("diag.mmd"), "flowchart TD\n  A --> B\n").unwrap();
            let solo_file = tmp.path().join("Solo.md");
            std::fs::write(&solo_file, "# Solo\n\nStandalone body.\n").unwrap();

            let open_pair =
                |app: &adw::Application| -> (HortusWindow, HortusWindow, String, PathBuf) {
                    let core = WorkspaceCore::in_directories(
                        cfg_dir.to_string_lossy().into_owned(),
                        cache_dir.to_string_lossy().into_owned(),
                    )
                    .unwrap();
                    let prefs_path = linux_prefs_path_with_core(&core).unwrap();
                    let services = AppServices::init_for_test(core);

                    let folder_win = HortusWindow::new_with_services(
                        app,
                        CliOptions {
                            width: Some(1120),
                            height: Some(760),
                            ..CliOptions::default()
                        },
                        Some(std::sync::Arc::clone(&services)),
                    );
                    folder_win.present();
                    folder_win.inner.open_vault_path(vault.clone());
                    assert!(pump_until(4000, || {
                        folder_win.inner.state.borrow().scan_complete
                    }));
                    folder_win.inner.open_note_at("Doc.md", None);
                    assert!(pump_until(4000, || {
                        folder_win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("Doc.md")
                            .is_some_and(|t| t.reading_loaded && t.source_loaded)
                    }));
                    folder_win.inner.switch_edit_mode();
                    pump_ms(100);

                    let report = route_open_targets(
                        app,
                        std::slice::from_ref(&solo_file),
                        Some(services),
                        &CliOptions {
                            width: Some(860),
                            height: Some(700),
                            ..CliOptions::default()
                        },
                    );
                    assert!(report.errors.is_empty(), "{:?}", report.errors);
                    let solo_win = report.opened_windows.into_iter().next().unwrap();
                    assert!(pump_until(4000, || {
                        let st = solo_win.inner.state.borrow();
                        !st.tabs.is_empty()
                            && st
                                .tabs
                                .values()
                                .all(|t| t.source_loaded && t.reading_loaded && t.editing)
                    }));
                    pump_ms(100);
                    let solo_key = solo_win.inner.active_tab_path().unwrap();
                    (folder_win, solo_win, solo_key, prefs_path)
                };

            // 第 1 轮：默认 true，在文件夹窗切关 -> 单文件窗实时同步隐藏 + 落盘 linux-prefs.toml
            let (folder_win, solo_win, solo_key, prefs_path) = open_pair(app);
            assert!(folder_win.inner.state.borrow().show_format_toolbar);
            assert!(solo_win.inner.state.borrow().show_format_toolbar);
            assert!(
                folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            assert!(
                solo_win.inner.state.borrow().tabs[&solo_key]
                    .format_toolbar
                    .is_visible()
            );

            gio::prelude::ActionGroupExt::activate_action(
                &folder_win.inner.window,
                "toggle-format-toolbar",
                None,
            );
            pump_ms(100);
            assert!(!folder_win.inner.state.borrow().show_format_toolbar);
            assert!(!solo_win.inner.state.borrow().show_format_toolbar);
            assert!(
                !folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            assert!(
                !solo_win.inner.state.borrow().tabs[&solo_key]
                    .format_toolbar
                    .is_visible()
            );
            let raw_saved = std::fs::read_to_string(&prefs_path).expect("linux-prefs.toml saved");
            assert!(raw_saved.contains("show_format_toolbar = false"));

            close_window_and_verify_zero_leaks(solo_win);
            close_window_and_verify_zero_leaks(folder_win);

            // 第 2 轮：重启新窗 -> 恢复 false；从单文件窗切回 true -> 双窗实时恢复显示
            let (folder_win, solo_win, solo_key, prefs_path) = open_pair(app);
            assert!(!folder_win.inner.state.borrow().show_format_toolbar);
            assert!(!solo_win.inner.state.borrow().show_format_toolbar);
            assert!(
                !folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            assert!(
                !solo_win.inner.state.borrow().tabs[&solo_key]
                    .format_toolbar
                    .is_visible()
            );

            gio::prelude::ActionGroupExt::activate_action(
                &solo_win.inner.window,
                "toggle-format-toolbar",
                None,
            );
            pump_ms(100);
            assert!(folder_win.inner.state.borrow().show_format_toolbar);
            assert!(solo_win.inner.state.borrow().show_format_toolbar);
            assert!(
                folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            assert!(
                solo_win.inner.state.borrow().tabs[&solo_key]
                    .format_toolbar
                    .is_visible()
            );
            let raw_saved = std::fs::read_to_string(&prefs_path).unwrap();
            assert!(raw_saved.contains("show_format_toolbar = true"));

            // user_enabled == true 时，阅读态 / 只读源码态 / 非 Markdown / Mermaid 专注态仍恒隐
            folder_win.inner.switch_edit_mode();
            pump_ms(60);
            assert!(
                !folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            folder_win.inner.toggle_source_mode();
            pump_ms(60);
            assert!(
                !folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            folder_win.inner.switch_edit_mode();
            pump_ms(60);
            assert!(
                folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            for non_md in ["cfg.toml", "diag.mmd"] {
                folder_win.inner.open_note_at(non_md, None);
                assert!(pump_until(3000, || {
                    folder_win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get(non_md)
                        .is_some_and(|t| t.source_loaded)
                }));
                pump_ms(60);
                assert!(
                    !folder_win.inner.state.borrow().tabs[non_md]
                        .format_toolbar
                        .is_visible(),
                    "{non_md} must never show format toolbar"
                );
            }

            close_window_and_verify_zero_leaks(solo_win);
            close_window_and_verify_zero_leaks(folder_win);

            // 第 3 轮：损坏 linux-prefs.toml -> 安全回退 true 且绝不覆写损坏原件
            let malformed = "show_format_toolbar = maybe\n[[broken_section\n";
            std::fs::write(&prefs_path, malformed).unwrap();
            let core_check = WorkspaceCore::in_directories(
                cfg_dir.to_string_lossy().into_owned(),
                cache_dir.to_string_lossy().into_owned(),
            )
            .unwrap();
            assert!(load_show_format_toolbar_with_core(&core_check));
            assert_eq!(std::fs::read_to_string(&prefs_path).unwrap(), malformed);

            let (folder_win, solo_win, solo_key, _) = open_pair(app);
            assert!(folder_win.inner.state.borrow().show_format_toolbar);
            assert!(
                folder_win.inner.state.borrow().tabs["Doc.md"]
                    .format_toolbar
                    .is_visible()
            );
            assert!(
                solo_win.inner.state.borrow().tabs[&solo_key]
                    .format_toolbar
                    .is_visible()
            );
            assert_eq!(
                std::fs::read_to_string(&prefs_path).unwrap(),
                malformed,
                "malformed linux-prefs.toml must never be overwritten on read/startup"
            );
            close_window_and_verify_zero_leaks(solo_win);
            close_window_and_verify_zero_leaks(folder_win);
        });
        log_guard.assert_zero_warnings("l30_a2_format_toolbar_toggle_and_persistence");
    });
}

/// A3：底栏彻底移除 + 终端按需归入右侧栏 + 旧 `layout.toml` 无损迁入右栏 + 合法空 `bottom` 占位往返。
#[test]
fn l30_a3_bottom_removed_legacy_migration_and_right_terminal() {
    assert_eq!(PanelRegion::ALL, [PanelRegion::Left, PanelRegion::Right]);
    for menu in [build_primary_menu(), build_standalone_primary_menu()] {
        for (lbl, act) in collect_menu_entries(menu.upcast_ref()) {
            assert_ne!(act.as_deref(), Some("win.toggle-bottom-panel"));
            assert!(
                !lbl.contains("底栏") && !lbl.to_lowercase().contains("bottom"),
                "unexpected bottom menu entry: {lbl} ({act:?})"
            );
        }
    }

    run_on_gtk_test_thread(
        "l30_a3_bottom_removed_legacy_migration_and_right_terminal",
        || {
            let log_guard = GtkLogGuard::install();
            run_adw_app("org.hortus.test.L30A3", |app| {
                assert!(
                    app.accels_for_action("win.toggle-bottom-panel").is_empty(),
                    "Ctrl+J / toggle-bottom-panel must be removed"
                );

                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nSend selection line.\n")
                    .unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let services = AppServices::init_for_test(core);
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        width: Some(1280),
                        height: Some(820),
                        ..CliOptions::default()
                    },
                    Some(std::sync::Arc::clone(&services)),
                );
                win.present();
                win.inner.open_vault_path(vault);
                assert!(pump_until(4000, || win.inner.state.borrow().scan_complete));
                win.inner.open_note_at("Alpha.md", None);
                assert!(pump_until(4000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Alpha.md")
                        .is_some_and(|t| t.reading_loaded && t.source_loaded)
                }));
                pump_ms(120);

                // 1. 无 toggle-bottom-panel 动作，默认布局左 3 右 4 且 0 预开终端
                assert!(
                    win.inner
                        .window
                        .lookup_action("toggle-bottom-panel")
                        .is_none()
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tabs_in_region(PanelRegion::Left),
                    vec![
                        DockTabId::Static(StaticToolKind::Files),
                        DockTabId::Static(StaticToolKind::Search),
                        DockTabId::Static(StaticToolKind::Tags),
                    ]
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tabs_in_region(PanelRegion::Right),
                    vec![
                        DockTabId::Static(StaticToolKind::Outline),
                        DockTabId::Static(StaticToolKind::Backlinks),
                        DockTabId::Static(StaticToolKind::Changes),
                        DockTabId::Static(StaticToolKind::Agent),
                    ]
                );
                assert_eq!(
                    win.inner.panels().tool_dock.preferred_terminal_region(),
                    PanelRegion::Right
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .active_tab_in_region(PanelRegion::Left),
                    Some(DockTabId::Static(StaticToolKind::Files))
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .active_tab_in_region(PanelRegion::Right),
                    Some(DockTabId::Static(StaticToolKind::Outline))
                );

                // 2. 旧 layout.toml（含 bottom 静态工具 + terminal）无损迁入右栏，且保留右栏原选中静态工具
                let mut legacy_regions = BTreeMap::new();
                legacy_regions.insert(
                    "left".to_string(),
                    RegionLayout {
                        groups: vec![PanelGroup {
                            id: "left-main".into(),
                            tabs: vec!["files".into(), "search".into(), "tags".into()],
                            selected: "files".into(),
                        }],
                        visible: Some(true),
                        size: 260.0,
                    },
                );
                legacy_regions.insert(
                    "right".to_string(),
                    RegionLayout {
                        groups: vec![PanelGroup {
                            id: "right-main".into(),
                            tabs: vec!["outline".into(), "backlinks".into(), "agent".into()],
                            selected: "outline".into(),
                        }],
                        visible: Some(true),
                        size: 280.0,
                    },
                );
                legacy_regions.insert(
                    "bottom".to_string(),
                    RegionLayout {
                        groups: vec![PanelGroup {
                            id: "bottom-main".into(),
                            tabs: vec!["changes".into(), "terminal".into()],
                            selected: "changes".into(),
                        }],
                        visible: Some(true),
                        size: 240.0,
                    },
                );
                let legacy_layout = LayoutState {
                    regions: legacy_regions,
                };
                legacy_layout.validate().unwrap();
                win.inner
                    .panels()
                    .tool_dock
                    .apply_layout_state(&legacy_layout);
                pump_ms(60);

                let right_after = win
                    .inner
                    .panels()
                    .tool_dock
                    .tabs_in_region(PanelRegion::Right);
                assert!(right_after.contains(&DockTabId::Static(StaticToolKind::Changes)));
                assert!(
                    right_after
                        .iter()
                        .all(|t| matches!(t, DockTabId::Static(_))),
                    "legacy migration must not auto-spawn startup terminals"
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .active_tab_in_region(PanelRegion::Right),
                    Some(DockTabId::Static(StaticToolKind::Outline)),
                    "existing valid right selection must be preserved"
                );
                assert_eq!(
                    win.inner.panels().tool_dock.preferred_terminal_region(),
                    PanelRegion::Right
                );

                // 3. 若右栏原本无选中静态项，则采用迁移自 bottom 的选中态
                let mut legacy_empty_right = BTreeMap::new();
                legacy_empty_right.insert(
                    "left".to_string(),
                    RegionLayout {
                        groups: vec![PanelGroup {
                            id: "left-main".into(),
                            tabs: vec!["files".into(), "search".into(), "tags".into()],
                            selected: "files".into(),
                        }],
                        visible: Some(true),
                        size: 260.0,
                    },
                );
                legacy_empty_right.insert(
                    "right".to_string(),
                    RegionLayout {
                        groups: Vec::new(),
                        visible: Some(false),
                        size: 280.0,
                    },
                );
                legacy_empty_right.insert(
                    "bottom".to_string(),
                    RegionLayout {
                        groups: vec![PanelGroup {
                            id: "bottom-main".into(),
                            tabs: vec!["changes".into(), "terminal".into()],
                            selected: "changes".into(),
                        }],
                        visible: Some(true),
                        size: 230.0,
                    },
                );
                win.inner
                    .panels()
                    .tool_dock
                    .apply_layout_state(&LayoutState {
                        regions: legacy_empty_right,
                    });
                pump_ms(60);
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .active_tab_in_region(PanelRegion::Right),
                    Some(DockTabId::Static(StaticToolKind::Changes))
                );

                // 恢复默认布局并验证 export_layout_state 经共享 WorkspaceCore::save_layout 往返合法
                win.inner.panels().tool_dock.apply_default_layout();
                let exported = win
                    .inner
                    .panels()
                    .tool_dock
                    .export_layout_state(280.0, true, 280.0, true);
                exported
                    .validate()
                    .expect("exported LayoutState must validate");
                let bottom_reg = exported.regions.get("bottom").expect("bottom placeholder");
                assert!(bottom_reg.groups.is_empty());
                assert_eq!(bottom_reg.visible, Some(false));
                assert!((bottom_reg.size - 230.0).abs() < 0.01);
                let json = serde_json::to_string(&exported).unwrap();
                services
                    .core
                    .save_layout(json)
                    .expect("WorkspaceCore::save_layout must accept exported layout");
                let roundtrip_json = services
                    .core
                    .layout_json()
                    .unwrap()
                    .expect("saved layout_json");
                let roundtrip: LayoutState = serde_json::from_str(&roundtrip_json).unwrap();
                roundtrip.validate().unwrap();
                assert!(roundtrip.regions["bottom"].groups.is_empty());

                // 4. 新建终端（preferred）与发送路径/选区到终端按需归入右侧栏
                win.inner.right_split.set_show_sidebar(false);
                pump_ms(60);
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "dock-new-shell",
                    Some(&"preferred".to_variant()),
                );
                assert!(
                    pump_until(3000, || {
                        win.inner
                            .panels()
                            .tool_dock
                            .tabs_in_region(PanelRegion::Right)
                            .iter()
                            .any(|t| matches!(t, DockTabId::Terminal(_)))
                    }),
                    "dock-new-shell('preferred') must create terminal in Right sidebar"
                );
                assert!(win.inner.right_split.shows_sidebar());

                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "send-path-to-terminal",
                    None,
                );
                pump_ms(80);
                win.inner.toggle_source_mode();
                pump_ms(80);
                {
                    let st = win.inner.state.borrow();
                    let buf = &st.tabs["Alpha.md"].edit_buffer;
                    let s = buf.iter_at_offset(0);
                    let e = buf.iter_at_offset(7);
                    buf.select_range(&e, &s);
                }
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "send-selection-to-terminal",
                    None,
                );
                pump_ms(80);
                assert!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tabs_in_region(PanelRegion::Left)
                        .iter()
                        .all(|t| matches!(t, DockTabId::Static(_))),
                    "send-to-terminal must keep terminals in Right sidebar"
                );

                close_window_and_verify_zero_leaks(win);
            });
            log_guard.assert_zero_warnings("l30_a3_bottom_removed_legacy_migration");
        },
    );
}

/// A4：纯单图标侧栏工具条、同侧多终端轻序号角标、内联 `+` 180px 不裁切、精简顶栏、`expand_tabs` 与非回归边界。
#[test]
fn l30_a4_pure_icon_sidebars_inline_add_badges_header_and_expand_tabs() {
    run_on_gtk_test_thread(
        "l30_a4_pure_icon_sidebars_inline_add_badges_header_and_expand_tabs",
        || {
            let log_guard = GtkLogGuard::install();
            run_adw_app("org.hortus.test.L30A4", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nBody.\n").unwrap();
                std::fs::write(vault.join("Beta.md"), "# Beta\n\nSecond.\n").unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let services = AppServices::init_for_test(core);
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        width: Some(1320),
                        height: Some(840),
                        ..CliOptions::default()
                    },
                    Some(services),
                );
                win.present();
                win.inner.open_vault_path(vault);
                assert!(pump_until(4000, || win.inner.state.borrow().scan_complete));
                win.inner.open_note_at("Alpha.md", None);
                win.inner.open_note_at("Beta.md", None);
                assert!(pump_until(4000, || {
                    let st = win.inner.state.borrow();
                    st.tabs.get("Alpha.md").is_some_and(|t| t.reading_loaded)
                        && st.tabs.get("Beta.md").is_some_and(|t| t.reading_loaded)
                }));
                pump_ms(160);

                // 1. tab_bar.expands_tabs() == true 且三栏底线精确齐平 (<= 1.0px)
                assert!(win.inner.center_splits.focused().tabs.expands_tabs());
                let left_strip = win
                    .inner
                    .panels()
                    .tool_dock
                    .strip_bar_widget(PanelRegion::Left)
                    .unwrap();
                let right_strip = win
                    .inner
                    .panels()
                    .tool_dock
                    .strip_bar_widget(PanelRegion::Right)
                    .unwrap();
                let left_b = left_strip.compute_bounds(&win.inner.window).unwrap();
                let center_b = win
                    .inner
                    .center_splits
                    .focused()
                    .tabs
                    .compute_bounds(&win.inner.window)
                    .unwrap();
                let right_b = right_strip.compute_bounds(&win.inner.window).unwrap();
                let left_bot = left_b.y() + left_b.height();
                let center_bot = center_b.y() + center_b.height();
                let right_bot = right_b.y() + right_b.height();
                let max_diff = (left_bot - center_bot)
                    .abs()
                    .max((right_bot - center_bot).abs())
                    .max((left_bot - right_bot).abs());
                assert!(
                    max_diff <= 1.0,
                    "3-column bottom hairline mismatch: left={left_bot:.2} center={center_bot:.2} right={right_bot:.2} diff={max_diff:.2}"
                );

                // 2. 纯单图标芯片：无文字标签、完整 tooltip、在 280px 与 180px 下宽度无跳动
                for region in PanelRegion::ALL {
                    for id in win.inner.panels().tool_dock.tabs_in_region(region) {
                        assert!(
                            !win.inner.panels().tool_dock.tab_has_visible_text_label(id),
                            "{id:?} must render pure icon without visible text label"
                        );
                        let tip = win
                            .inner
                            .panels()
                            .tool_dock
                            .tab_tooltip(id)
                            .unwrap_or_default();
                        assert!(!tip.is_empty(), "{id:?} must expose full tooltip");
                        let chip = win.inner.panels().tool_dock.tab_chip_widget(id).unwrap();
                        let w = chip.width();
                        assert!(
                            (24..=36).contains(&w),
                            "{id:?} chip width {w} out of pure-icon range 24..=36"
                        );
                    }
                }

                // 3. 右键菜单仅保留左/右迁移与关闭，并验证实迁往返
                let ctx_labels = win
                    .inner
                    .panels()
                    .tool_dock
                    .context_menu_labels_for(DockTabId::Static(StaticToolKind::Changes));
                assert!(
                    ctx_labels
                        .iter()
                        .all(|l| !l.contains("底栏") && !l.to_lowercase().contains("bottom")),
                    "context menu must have zero bottom entries: {ctx_labels:?}"
                );
                win.inner.panels().tool_dock.move_tab(
                    DockTabId::Static(StaticToolKind::Changes),
                    PanelRegion::Left,
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tab_region(DockTabId::Static(StaticToolKind::Changes)),
                    Some(PanelRegion::Left)
                );
                win.inner.panels().tool_dock.move_tab(
                    DockTabId::Static(StaticToolKind::Changes),
                    PanelRegion::Right,
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tab_region(DockTabId::Static(StaticToolKind::Changes)),
                    Some(PanelRegion::Right)
                );

                // 4. 检查增减终端和移动终端时的序号角标。
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "dock-new-shell",
                    Some(&"right".to_variant()),
                );
                assert!(pump_until(3000, || {
                    win.inner
                        .panels()
                        .tool_dock
                        .tabs_in_region(PanelRegion::Right)
                        .iter()
                        .filter(|t| matches!(t, DockTabId::Terminal(_)))
                        .count()
                        == 1
                }));
                let t1 = win
                    .inner
                    .panels()
                    .tool_dock
                    .tabs_in_region(PanelRegion::Right)
                    .into_iter()
                    .find(|t| matches!(t, DockTabId::Terminal(_)))
                    .unwrap();
                assert_eq!(
                    win.inner.panels().tool_dock.tab_terminal_badge_text(t1),
                    None
                );
                assert_eq!(
                    win.inner.panels().tool_dock.tab_tooltip(t1).as_deref(),
                    Some(tr(Key::TermTabSingleTitle))
                );

                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "dock-new-shell",
                    Some(&"right".to_variant()),
                );
                assert!(pump_until(3000, || {
                    win.inner
                        .panels()
                        .tool_dock
                        .tabs_in_region(PanelRegion::Right)
                        .iter()
                        .filter(|t| matches!(t, DockTabId::Terminal(_)))
                        .count()
                        == 2
                }));
                let terms: Vec<DockTabId> = win
                    .inner
                    .panels()
                    .tool_dock
                    .tabs_in_region(PanelRegion::Right)
                    .into_iter()
                    .filter(|t| matches!(t, DockTabId::Terminal(_)))
                    .collect();
                let (t1, t2) = (terms[0], terms[1]);
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tab_terminal_badge_text(t1)
                        .as_deref(),
                    Some("1")
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tab_terminal_badge_text(t2)
                        .as_deref(),
                    Some("2")
                );
                assert_eq!(
                    win.inner.panels().tool_dock.tab_tooltip(t1).as_deref(),
                    Some(fmt1(Key::TermTabShellTitle, 1).as_str())
                );
                assert_eq!(
                    win.inner.panels().tool_dock.tab_tooltip(t2).as_deref(),
                    Some(fmt1(Key::TermTabShellTitle, 2).as_str())
                );

                // 迁 1 个终端至左栏 -> 左右各 1 个均隐藏角标
                win.inner.panels().tool_dock.move_tab(t2, PanelRegion::Left);
                pump_ms(60);
                assert_eq!(
                    win.inner.panels().tool_dock.tab_terminal_badge_text(t1),
                    None
                );
                assert_eq!(
                    win.inner.panels().tool_dock.tab_terminal_badge_text(t2),
                    None
                );

                // 迁回右栏 -> 重新显示 1 / 2；关闭 t1 -> 剩余 t2 自动隐藏角标恢复纯图标
                win.inner
                    .panels()
                    .tool_dock
                    .move_tab(t2, PanelRegion::Right);
                pump_ms(60);
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tab_terminal_badge_text(t1)
                        .as_deref(),
                    Some("1")
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .tab_terminal_badge_text(t2)
                        .as_deref(),
                    Some("2")
                );
                if let DockTabId::Terminal(tid1) = t1 {
                    win.inner.panels().tool_dock.force_close_terminal_tab(tid1);
                    win.inner.panels().terminal_host.close_tab_from_dock(tid1);
                }
                pump_ms(60);
                assert_eq!(
                    win.inner.panels().tool_dock.tab_terminal_badge_text(t2),
                    None
                );
                assert_eq!(
                    win.inner.panels().tool_dock.tab_tooltip(t2).as_deref(),
                    Some(tr(Key::TermTabSingleTitle))
                );

                // 5. 内联 `+` 固定在左右侧栏末尾，缩窄至 180px 时零裁切且侧栏保持不自动收回（遵守 1.3 边界）
                assert!(
                    win.inner
                        .panels()
                        .tool_dock
                        .region_has_add_button(PanelRegion::Left)
                );
                assert!(
                    win.inner
                        .panels()
                        .tool_dock
                        .region_has_add_button(PanelRegion::Right)
                );
                win.inner
                    .apply_sidebar_widths(MIN_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH);
                pump_ms(140);
                assert!(
                    win.inner.left_split.shows_sidebar() && win.inner.right_split.shows_sidebar(),
                    "sidebar_resize must keep 180px clamp without auto-collapsing"
                );
                for region in PanelRegion::ALL {
                    let strip = win
                        .inner
                        .panels()
                        .tool_dock
                        .strip_bar_widget(region)
                        .unwrap();
                    let add_btn = win
                        .inner
                        .panels()
                        .tool_dock
                        .add_button_widget(region)
                        .unwrap();
                    let sb = add_btn.compute_bounds(&strip).unwrap();
                    assert!(
                        sb.x() >= 0.0
                            && sb.width() >= 20.0
                            && sb.x() + sb.width() <= strip.width() as f32 + 0.5,
                        "{region:?} inline + clipped at 180px: bounds={sb:?} strip_w={}",
                        strip.width()
                    );
                    for id in win.inner.panels().tool_dock.tabs_in_region(region) {
                        let chip = win.inner.panels().tool_dock.tab_chip_widget(id).unwrap();
                        assert!(
                            (24..=36).contains(&chip.width()),
                            "{id:?} chip width changed at 180px: {}",
                            chip.width()
                        );
                    }
                }
                win.inner
                    .apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH);
                pump_ms(60);

                // 6. 顶栏精简收口检查：仅 1 个 MenuButton（主菜单），无左右 +，无底栏开关
                let mut menu_buttons = Vec::new();
                find_descendants_matching(
                    win.inner.chrome.right_chrome_slot.upcast_ref(),
                    &|w| w.is::<gtk4::MenuButton>(),
                    &mut menu_buttons,
                );
                assert_eq!(
                    menu_buttons.len(),
                    1,
                    "folder HeaderBar must only contain primary menu button (no dock + buttons)"
                );
                let mut toggle_buttons = Vec::new();
                let sides = win.inner.chrome.sides.as_ref().unwrap();
                for slot in [
                    &sides[0].row,
                    &win.inner.center_splits.focused().bar.row,
                    &sides[1].row,
                ] {
                    find_descendants_matching(
                        slot.upcast_ref(),
                        &|w| {
                            w.is::<gtk4::ToggleButton>()
                                && !w.parent().is_some_and(|p| p.is::<gtk4::MenuButton>())
                        },
                        &mut toggle_buttons,
                    );
                }
                assert_eq!(
                    toggle_buttons.len(),
                    3,
                    "folder chrome must contain the two sidebar controls and source mode control once each"
                );

                // 7. 保留 Agent 卡片风（未改为细线风）
                let mut composer_cards = Vec::new();
                find_descendants_matching(
                    win.inner.panels().agent_panel.root().upcast_ref(),
                    &|w| w.has_css_class("hortus-agent-composer-card"),
                    &mut composer_cards,
                );
                assert_eq!(
                    composer_cards.len(),
                    1,
                    "Agent panel must preserve L29b card-style composer"
                );

                close_window_and_verify_zero_leaks(win);
            });
            log_guard.assert_zero_warnings("l30_a4_pure_icon_sidebars_inline_add_badges_header");
        },
    );
}

/// A5：使用公开 `fixtures/demo-vault` 副本在私有 `Xvfb` 采集 4 张 PNG 视觉自证（零个人路径，临时目录自动清理）。
#[test]
fn l30_a5_capture_demo_vault_screenshots() {
    run_on_gtk_test_thread("l30_a5_capture_demo_vault_screenshots", || {
        let log_guard = GtkLogGuard::install();
        run_adw_app("org.hortus.test.L30A5Screenshots", |app| {
            let demo_src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("fixtures")
                .join("demo-vault");
            assert!(
                demo_src.join("Start here.md").is_file(),
                "public demo-vault missing at {}",
                demo_src.display()
            );

            let tmp = tempfile::tempdir().unwrap();
            let demo_copy = tmp.path().join("demo-vault");
            copy_dir_recursive(&demo_src, &demo_copy);

            let out_dir = std::env::var("HORTUS_L30_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let full_cfg = core.editable_config_full().unwrap();
            let demo_profile = AgentProfile {
                id: "demo-agent".into(),
                name: "Demo Agent".into(),
                command: "demo-agent".into(),
                args: vec!["app-server".into(), "--stdio".into()],
                adapter: Some("codex".into()),
                home_mode: Some("native".into()),
                env: BTreeMap::new(),
                env_unset: Vec::new(),
                proxy: Some(AgentProxyConfig {
                    mode: "follow".into(),
                    url: None,
                    profile: None,
                }),
            };
            core.save_editable_config_full(
                EditableConfigInput {
                    settings: full_cfg.settings,
                    agent_command: full_cfg.agent_command,
                    agent_args: full_cfg.agent_args,
                },
                vec![demo_profile],
                Some("demo-agent".into()),
                Some(full_cfg.digest),
            )
            .unwrap();
            let services = AppServices::init_for_test(core);

            // --- 1. 01-folder-light-icon-sidebars.png (Light 1320x840) ---
            apply_color_scheme(ColorSchemeChoice::Light);
            let win1 = HortusWindow::new_with_services(
                app,
                CliOptions {
                    width: Some(1320),
                    height: Some(840),
                    ..CliOptions::default()
                },
                Some(std::sync::Arc::clone(&services)),
            );
            win1.present();
            win1.inner.open_vault_path(demo_copy.clone());
            assert!(pump_until(5000, || win1.inner.state.borrow().scan_complete));
            for rel in ["Start here.md", "Markdown field guide.md", "README.md"] {
                win1.inner.open_note_at(rel, None);
            }
            win1.inner.open_note_at("Start here.md", None);
            assert!(pump_until(5000, || {
                let st = win1.inner.state.borrow();
                st.tabs
                    .get("Start here.md")
                    .is_some_and(|t| t.reading_loaded)
                    && st
                        .tabs
                        .get("Markdown field guide.md")
                        .is_some_and(|t| t.reading_loaded)
                    && st.tabs.get("README.md").is_some_and(|t| t.reading_loaded)
                    && win1.inner.window.width() >= 1280
            }));
            // 右侧栏切至 Agent 面板展示保留的 L29b 卡片风与纯单图标工具条
            win1.inner
                .panels()
                .tool_dock
                .activate_static_tool(StaticToolKind::Agent);
            pump_ms(220);

            let p1 = out_dir.join("01-folder-light-icon-sidebars.png");
            let (w1, h1, rgba1) = capture_window_rgba(&win1.inner.window, &p1).unwrap();
            let (luma1, var1) = mean_luminance_and_variance(&rgba1);
            assert!(w1 >= 1200 && h1 >= 760, "shot 1 unexpected size {w1}x{h1}");
            assert!(
                var1 > 30.0 && luma1 > 160.0,
                "shot 1 luma={luma1:.1} var={var1:.1}"
            );
            assert!(std::fs::metadata(&p1).unwrap().len() > 15_000);

            // --- 2. 02-folder-dark-readonly-source-dual-term.png (Dark 1320x840) ---
            apply_color_scheme(ColorSchemeChoice::Dark);
            win1.inner.open_note_at("Markdown field guide.md", None);
            assert!(pump_until(4000, || {
                win1.inner
                    .state
                    .borrow()
                    .tabs
                    .get("Markdown field guide.md")
                    .is_some_and(|t| t.source_loaded && t.reading_loaded)
            }));
            win1.inner.toggle_source_mode();
            pump_ms(120);
            assert!(win1.inner.state.borrow().tabs["Markdown field guide.md"].is_readonly_source());
            assert!(
                !win1.inner.state.borrow().tabs["Markdown field guide.md"]
                    .format_toolbar
                    .is_visible()
            );
            for _ in 0..2 {
                gio::prelude::ActionGroupExt::activate_action(
                    &win1.inner.window,
                    "dock-new-shell",
                    Some(&"right".to_variant()),
                );
            }
            assert!(pump_until(4000, || {
                win1.inner
                    .panels()
                    .tool_dock
                    .tabs_in_region(PanelRegion::Right)
                    .iter()
                    .filter(|t| matches!(t, DockTabId::Terminal(_)))
                    .count()
                    == 2
            }));
            let right_terms: Vec<DockTabId> = win1
                .inner
                .panels()
                .tool_dock
                .tabs_in_region(PanelRegion::Right)
                .into_iter()
                .filter(|t| matches!(t, DockTabId::Terminal(_)))
                .collect();
            assert_eq!(
                win1.inner
                    .panels()
                    .tool_dock
                    .tab_terminal_badge_text(right_terms[0])
                    .as_deref(),
                Some("1")
            );
            assert_eq!(
                win1.inner
                    .panels()
                    .tool_dock
                    .tab_terminal_badge_text(right_terms[1])
                    .as_deref(),
                Some("2")
            );
            // 清空宿主 shell 初始提示符，渲染公开演示提示符，杜绝截图露出本机用户名或临时路径
            pump_ms(220);
            for term_tab in &right_terms {
                if let DockTabId::Terminal(tid) = term_tab
                    && let Some(vte) = win1.inner.panels().terminal_host.tab_vte(*tid)
                {
                    vte.reset(true, true);
                    vte.feed(
                        b"\x1b[32mdemo@hortus\x1b[0m:\x1b[34m~/demo-vault\x1b[0m$ ls\r\nAssets  Learning  LICENSE.txt\r\nMarkdown field guide.md  Project\r\nREADME.md  Start here.md\r\n\x1b[32mdemo@hortus\x1b[0m:\x1b[34m~/demo-vault\x1b[0m$ ",
                    );
                }
            }
            pump_ms(120);

            let p2 = out_dir.join("02-folder-dark-readonly-source-dual-term.png");
            let (w2, h2, rgba2) = capture_window_rgba(&win1.inner.window, &p2).unwrap();
            let (luma2, var2) = mean_luminance_and_variance(&rgba2);
            assert!(w2 >= 1200 && h2 >= 760, "shot 2 unexpected size {w2}x{h2}");
            assert!(
                var2 > 20.0 && luma2 < 110.0,
                "shot 2 luma={luma2:.1} var={var2:.1}"
            );
            assert!(std::fs::metadata(&p2).unwrap().len() > 15_000);

            close_window_and_verify_zero_leaks(win1);

            // --- 3. 03-folder-narrow-edit-format-bar.png (Light 1280x800, 180px narrow sidebars + edit format bar) ---
            apply_color_scheme(ColorSchemeChoice::Light);
            let win3 = HortusWindow::new_with_services(
                app,
                CliOptions {
                    width: Some(1280),
                    height: Some(800),
                    ..CliOptions::default()
                },
                Some(std::sync::Arc::clone(&services)),
            );
            win3.present();
            win3.inner.open_vault_path(demo_copy.clone());
            assert!(pump_until(5000, || win3.inner.state.borrow().scan_complete));
            win3.inner.open_note_at("Markdown field guide.md", None);
            assert!(pump_until(4000, || {
                win3.inner
                    .state
                    .borrow()
                    .tabs
                    .get("Markdown field guide.md")
                    .is_some_and(|t| t.reading_loaded && t.source_loaded)
                    && win3.inner.window.width() >= 1240
            }));
            win3.inner.switch_edit_mode();
            win3.inner
                .apply_sidebar_widths(MIN_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH);
            pump_ms(260);
            assert!(
                win3.inner.state.borrow().tabs["Markdown field guide.md"]
                    .format_toolbar
                    .is_visible()
            );

            let p3 = out_dir.join("03-folder-narrow-edit-format-bar.png");
            let (w3, h3, rgba3) = capture_window_rgba(&win3.inner.window, &p3).unwrap();
            let (luma3, var3) = mean_luminance_and_variance(&rgba3);
            assert!(w3 >= 1200 && h3 >= 740, "shot 3 unexpected size {w3}x{h3}");
            assert!(
                var3 > 30.0 && luma3 > 160.0,
                "shot 3 luma={luma3:.1} var={var3:.1}"
            );
            assert!(std::fs::metadata(&p3).unwrap().len() > 15_000);

            close_window_and_verify_zero_leaks(win3);

            // --- 4. 04-standalone-readonly-and-edit.png (Light 920x760 standalone + outline drawer + format bar) ---
            let solo_md = demo_copy.join("Markdown field guide.md");
            let report = route_open_targets(
                app,
                std::slice::from_ref(&solo_md),
                Some(services),
                &CliOptions {
                    width: Some(920),
                    height: Some(760),
                    color_scheme: Some(ColorSchemeChoice::Light),
                    ..CliOptions::default()
                },
            );
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            let win4 = report.opened_windows.into_iter().next().unwrap();
            assert!(pump_until(4000, || {
                let st = win4.inner.state.borrow();
                !st.tabs.is_empty()
                    && st
                        .tabs
                        .values()
                        .all(|t| t.source_loaded && t.reading_loaded && t.editing)
                    && win4.inner.window.width() >= 880
            }));
            win4.inner.right_split.set_show_sidebar(true);
            let solo_key = win4.inner.active_tab_path().unwrap();
            {
                let st = win4.inner.state.borrow();
                let tab = &st.tabs[&solo_key];
                let full = buffer_text(&tab.edit_buffer);
                if let Some(byte_idx) = full.find("bold") {
                    let char_off = full[..byte_idx].chars().count() as i32;
                    let it = tab.edit_buffer.iter_at_offset(char_off + 1);
                    tab.edit_buffer.place_cursor(&it);
                }
            }
            win4.inner.sync_format_toolbar_for_tab(&solo_key, true);
            pump_ms(240);
            assert!(
                win4.inner.state.borrow().tabs[&solo_key]
                    .format_toolbar
                    .is_visible()
            );

            let p4 = out_dir.join("04-standalone-readonly-and-edit.png");
            let (w4, h4, rgba4) = capture_window_rgba(&win4.inner.window, &p4).unwrap();
            let (luma4, var4) = mean_luminance_and_variance(&rgba4);
            assert!(w4 >= 860 && h4 >= 700, "shot 4 unexpected size {w4}x{h4}");
            assert!(
                var4 > 30.0 && luma4 > 160.0,
                "shot 4 luma={luma4:.1} var={var4:.1}"
            );
            assert!(std::fs::metadata(&p4).unwrap().len() > 15_000);

            close_window_and_verify_zero_leaks(win4);
            apply_color_scheme(ColorSchemeChoice::Light);
        });
        log_guard.assert_zero_warnings("l30_a5_capture_demo_vault_screenshots");
    });
}

#[derive(Debug, Clone, Copy)]
struct WidgetPixelMetrics {
    delta_luma: f64,
    fg_pixels: usize,
    max_chroma: i32,
}

fn measure_widget_pixels_in_rgba(
    window: &adw::ApplicationWindow,
    bg_ref_widget: &impl IsA<gtk4::Widget>,
    target_widget: &impl IsA<gtk4::Widget>,
    tw: i32,
    th: i32,
    rgba: &[u8],
    inset: i32,
) -> WidgetPixelMetrics {
    let bg_b = bg_ref_widget
        .compute_bounds(window)
        .expect("bg_ref_widget bounds inside window");
    let bx0 = (bg_b.x().floor() as i32).clamp(0, tw - 1);
    let by0 = (bg_b.y().floor() as i32).clamp(0, th - 1);
    let bx1 = ((bg_b.x() + bg_b.width()).ceil() as i32).clamp(bx0 + 1, tw);
    let by1 = ((bg_b.y() + bg_b.height()).ceil() as i32).clamp(by0 + 1, th);

    let mut border_sum = 0.0f64;
    let mut border_n = 0usize;
    for y in by0..by1 {
        for x in bx0..bx1 {
            if x == bx0 || x == bx1 - 1 || y == by0 || y == by1 - 1 {
                let idx = ((y * tw + x) * 4) as usize;
                let luma = 0.2126 * f64::from(rgba[idx])
                    + 0.7152 * f64::from(rgba[idx + 1])
                    + 0.0722 * f64::from(rgba[idx + 2]);
                border_sum += luma;
                border_n += 1;
            }
        }
    }
    let bg_luma = border_sum / border_n.max(1) as f64;

    let tb = target_widget
        .compute_bounds(window)
        .expect("target_widget bounds inside window");
    let tx0 = (tb.x().floor() as i32 + inset).clamp(0, tw - 1);
    let ty0 = (tb.y().floor() as i32 + inset).clamp(0, th - 1);
    let tx1 = ((tb.x() + tb.width()).ceil() as i32 - inset).clamp(tx0 + 1, tw);
    let ty1 = ((tb.y() + tb.height()).ceil() as i32 - inset).clamp(ty0 + 1, th);

    let mut min_luma = 255.0f64;
    let mut max_luma = 0.0f64;
    let mut fg_pixels = 0usize;
    let mut max_chroma = 0i32;
    for y in ty0..ty1 {
        for x in tx0..tx1 {
            let idx = ((y * tw + x) * 4) as usize;
            let (r, g, b) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
            let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
            min_luma = min_luma.min(luma);
            max_luma = max_luma.max(luma);
            if (luma - bg_luma).abs() >= 40.0 {
                fg_pixels += 1;
            }
            let chroma = (i32::from(r) - i32::from(g))
                .abs()
                .max((i32::from(g) - i32::from(b)).abs())
                .max((i32::from(r) - i32::from(b)).abs());
            max_chroma = max_chroma.max(chroma);
        }
    }
    let delta_luma = (max_luma - bg_luma).abs().max((bg_luma - min_luma).abs());
    WidgetPixelMetrics {
        delta_luma,
        fg_pixels,
        max_chroma,
    }
}

fn configure_demo_agent_profile(core: &WorkspaceCore) {
    let full_cfg = core.editable_config_full().unwrap();
    let demo_profile = AgentProfile {
        id: "demo-agent".into(),
        name: "Demo Agent".into(),
        command: "demo-agent".into(),
        args: vec!["app-server".into(), "--stdio".into()],
        adapter: Some("codex".into()),
        home_mode: Some("native".into()),
        env: BTreeMap::new(),
        env_unset: Vec::new(),
        proxy: Some(AgentProxyConfig {
            mode: "follow".into(),
            url: None,
            profile: None,
        }),
    };
    core.save_editable_config_full(
        EditableConfigInput {
            settings: full_cfg.settings,
            agent_command: full_cfg.agent_command,
            agent_args: full_cfg.agent_args,
        },
        vec![demo_profile],
        Some("demo-agent".into()),
        Some(full_cfg.digest),
    )
    .unwrap();
}

fn scan_rs_files_for_needle(dir: &Path, needle: &str, hits: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            scan_rs_files_for_needle(&path, needle, hits);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            let content = std::fs::read_to_string(&path).unwrap();
            if content.contains(needle) {
                hits.push(path);
            }
        }
    }
}

/// L30b A1：深色未选中态、浅→深切换、暗色用户 `gtk.css` 覆写与选中态/浅色态在文件夹主窗与单文件窗下的真实像素可见性。
#[test]
fn l30b_a1_source_mode_toggle_visibility_across_themes_and_windows() {
    // 静态验证 BASE_CSS 已修复 GTK4 `button.toggle.hortus-source-mode-toggle` 选择器（不再使用无效 `togglebutton`）。
    let css = crate::platform::style::BASE_CSS;
    assert!(
        !css.contains("togglebutton.hortus-source-mode-toggle"),
        "BASE_CSS must not use invalid GTK4 `togglebutton.hortus-source-mode-toggle` selector"
    );
    assert!(css.contains(".hortus-col-topbar button.toggle.hortus-source-mode-toggle"));
    assert!(css.contains(".hortus-col-topbar button.toggle.hortus-source-mode-toggle:checked"));
    assert!(
        !css.contains("@media"),
        "BASE_CSS must remain compatible with GTK 4.18 (no @media rules)"
    );
    let hc_css = crate::platform::style::HIGH_CONTRAST_CSS;
    assert!(
        !hc_css.contains("togglebutton.hortus-source-mode-toggle"),
        "HIGH_CONTRAST_CSS must not use invalid GTK4 `togglebutton.hortus-source-mode-toggle` selector"
    );
    assert!(
        hc_css.contains(".hortus-col-topbar button.toggle.hortus-source-mode-toggle:checked"),
        "HIGH_CONTRAST_CSS must style checked source mode toggle"
    );

    run_on_gtk_test_thread(
        "l30b_a1_source_mode_toggle_visibility_across_themes_and_windows",
        || {
            let log_guard = GtkLogGuard::install();
            run_adw_app("org.hortus.test.L30bA1", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Doc.md"), "# Doc\n\nBody paragraph.\n").unwrap();
                let solo_md = tmp.path().join("Solo.md");
                std::fs::write(&solo_md, "# Solo\n\nStandalone paragraph.\n").unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let services = AppServices::init_for_test(core);

                let assert_toggle_visible =
                    |tag: &str, win: &HortusWindow, expect_checked: bool| {
                        let btn = &win.inner.source_mode_toggle;
                        assert!(
                            btn.is_visible(),
                            "{tag}: source_mode_toggle must be visible"
                        );
                        assert!(btn.is_mapped(), "{tag}: source_mode_toggle must be mapped");
                        assert_eq!(
                            btn.is_active(),
                            expect_checked,
                            "{tag}: unexpected checked state"
                        );
                        let img = btn
                            .child()
                            .and_downcast::<gtk4::Image>()
                            .expect("source_mode_toggle child must be gtk4::Image");
                        assert!(img.paintable().is_some(), "{tag}: paintable missing");
                        let shot_path = tmp.path().join(format!("{tag}.png"));
                        let (tw, th, rgba) = capture_window_rgba(&win.inner.window, &shot_path)
                            .unwrap_or_else(|e| panic!("{tag}: capture failed: {e}"));
                        let m = measure_widget_pixels_in_rgba(
                            &win.inner.window,
                            btn,
                            btn,
                            tw,
                            th,
                            &rgba,
                            2,
                        );
                        assert!(
                            m.delta_luma >= 40.0 && m.fg_pixels > 0,
                            "{tag}: source toggle invisible (metrics={m:?})"
                        );
                        if expect_checked {
                            assert!(
                                m.max_chroma >= 40,
                                "{tag}: checked source toggle must render accent tint + accent icon (metrics={m:?})"
                            );
                        }
                        m
                    };

                let verify_window_matrix = |prefix: &str, win: &HortusWindow| {
                    // ① 深色冷启动未选中态
                    assert_toggle_visible(&format!("{prefix}_dark_cold_unselected"), win, false);

                    // ④a 深色选中态（柔蓝底 + @accent_color）
                    win.inner.toggle_source_mode();
                    pump_ms(140);
                    assert_toggle_visible(&format!("{prefix}_dark_selected"), win, true);

                    // 切回未选中，再验证浅色未选中 / 浅色选中
                    win.inner.toggle_source_mode();
                    pump_ms(120);
                    apply_color_scheme(ColorSchemeChoice::Light);
                    pump_ms(160);
                    assert_toggle_visible(&format!("{prefix}_light_unselected"), win, false);

                    win.inner.toggle_source_mode();
                    pump_ms(140);
                    assert_toggle_visible(&format!("{prefix}_light_selected"), win, true);

                    // ② 浅→深运行期切换后未选中态
                    win.inner.toggle_source_mode();
                    pump_ms(120);
                    apply_color_scheme(ColorSchemeChoice::Dark);
                    pump_ms(180);
                    assert_toggle_visible(
                        &format!("{prefix}_light_to_dark_unselected"),
                        win,
                        false,
                    );

                    // ③ 模拟常见暗色用户 gtk.css 覆写（优先于 APPLICATION 的 USER 级样式表）
                    let display = gdk::Display::default().unwrap();
                    let overrides = [
                        (
                            "user_dark_palette",
                            "@define-color window_bg_color #1e1e2e;\n\
                             @define-color window_fg_color #cdd6f4;\n\
                             @define-color headerbar_bg_color #181825;\n\
                             @define-color headerbar_fg_color #cdd6f4;\n\
                             headerbar { background-color: #181825; color: #cdd6f4; }\n\
                             button.flat { background-color: transparent; }",
                        ),
                        (
                            "user_dark_bad_flat_fg",
                            "headerbar { background-color: #1f1f24; color: #ececf0; }\n\
                             headerbar button.flat { color: #222226; }\n\
                             button.toggle:not(:checked) { color: #1e1e2e; }",
                        ),
                        (
                            "user_icon_style_regular",
                            "image { -gtk-icon-style: regular; }",
                        ),
                    ];
                    for (name, rule) in overrides {
                        let provider = gtk4::CssProvider::new();
                        provider.load_from_string(rule);
                        gtk4::style_context_add_provider_for_display(
                            &display,
                            &provider,
                            gtk4::STYLE_PROVIDER_PRIORITY_USER,
                        );
                        pump_ms(140);
                        assert_toggle_visible(&format!("{prefix}_{name}"), win, false);
                        gtk4::style_context_remove_provider_for_display(&display, &provider);
                        pump_ms(60);
                    }
                };

                // 1. 文件夹主窗（深色冷启动）
                apply_color_scheme(ColorSchemeChoice::Dark);
                let folder_win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        width: Some(1200),
                        height: Some(800),
                        ..CliOptions::default()
                    },
                    Some(std::sync::Arc::clone(&services)),
                );
                folder_win.present();
                folder_win.inner.open_vault_path(vault);
                assert!(pump_until(4000, || {
                    folder_win.inner.state.borrow().scan_complete
                }));
                folder_win.inner.open_note_at("Doc.md", None);
                assert!(pump_until(4000, || {
                    folder_win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("Doc.md")
                        .is_some_and(|t| t.reading_loaded && t.source_loaded)
                }));
                pump_ms(160);
                verify_window_matrix("folder", &folder_win);
                close_window_and_verify_zero_leaks(folder_win);

                // 2. 单文件轻量窗（深色冷启动）
                apply_color_scheme(ColorSchemeChoice::Dark);
                let report = route_open_targets(
                    app,
                    std::slice::from_ref(&solo_md),
                    Some(services),
                    &CliOptions {
                        width: Some(920),
                        height: Some(740),
                        color_scheme: Some(ColorSchemeChoice::Dark),
                        ..CliOptions::default()
                    },
                );
                assert!(report.errors.is_empty(), "{:?}", report.errors);
                let solo_win = report.opened_windows.into_iter().next().unwrap();
                assert!(pump_until(4000, || {
                    let st = solo_win.inner.state.borrow();
                    !st.tabs.is_empty()
                        && st
                            .tabs
                            .values()
                            .all(|t| t.source_loaded && t.reading_loaded)
                }));
                pump_ms(160);
                verify_window_matrix("standalone", &solo_win);
                close_window_and_verify_zero_leaks(solo_win);

                apply_color_scheme(ColorSchemeChoice::Light);
            });
            log_guard.assert_zero_warnings(
                "l30b_a1_source_mode_toggle_visibility_across_themes_and_windows",
            );
        },
    );
}

/// L30b A2：彻底移除旧系统盾牌图标依赖、宽栏纯文字零左空白、极窄栏自绘矢量盾牌全语义态渲染与弹窗三态切换。
#[test]
fn l30b_a2_agent_permission_pure_text_wide_and_vector_shield_narrow() {
    // ① 全仓 apps/linux/src 检索旧图标名命中数必须严格为 0
    let src_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden_icon = concat!("security-high", "-symbolic");
    let mut hits = Vec::new();
    scan_rs_files_for_needle(&src_root, forbidden_icon, &mut hits);
    assert!(
        hits.is_empty(),
        "apps/linux/src must have zero references to `{forbidden_icon}`, found: {hits:?}"
    );

    run_on_gtk_test_thread(
        "l30b_a2_agent_permission_pure_text_wide_and_vector_shield_narrow",
        || {
            let log_guard = GtkLogGuard::install();
            run_adw_app("org.hortus.test.L30bA2", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Guide.md"), "# Guide\n\nAgent check.\n").unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                configure_demo_agent_profile(&core);
                let services = AppServices::init_for_test(core);

                apply_color_scheme(ColorSchemeChoice::Light);
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        width: Some(1320),
                        height: Some(820),
                        ..CliOptions::default()
                    },
                    Some(services),
                );
                win.inner
                    .panels()
                    .agent_panel
                    .set_auto_preconnect_enabled(false);
                win.present();
                win.inner.open_vault_path(vault);
                assert!(pump_until(4000, || {
                    win.inner.state.borrow().scan_complete
                        && win.inner.panels().agent_panel.visible_stack_page() == "chat"
                }));
                win.inner.open_note_at("Guide.md", None);
                win.inner
                    .panels()
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Agent);
                win.inner.apply_sidebar_widths(220.0, 360.0);
                pump_ms(180);

                let panel = &win.inner.panels().agent_panel;
                let perm_btn = panel.perm_button();
                let perm_icon = panel.perm_icon();
                let perm_label = panel.perm_label();
                let perm_chevron = panel.perm_chevron();

                // 自绘矢量盾牌不依赖任何系统图标名
                assert!(perm_icon.icon_name().is_none());
                assert!(perm_icon.paintable().is_some());
                assert_eq!(perm_icon.pixel_size(), 13);

                // ② 宽栏（360px > 300px）：隐藏盾牌图标，仅展示纯文字 + 下拉箭头，文字左侧零 13px 空白占位
                assert!(!perm_icon.is_visible());
                assert!(perm_label.is_visible());
                assert!(perm_chevron.is_visible());
                assert!(!perm_btn.has_css_class("hortus-agent-perm-compact"));
                let btn_bounds = perm_btn
                    .compute_bounds(&win.inner.window)
                    .expect("wide perm_btn bounds");
                let label_bounds = perm_label
                    .compute_bounds(&win.inner.window)
                    .expect("wide perm_label bounds");
                let left_inset = label_bounds.x() - btn_bounds.x();
                assert!(
                    (0.0..=8.0).contains(&left_inset),
                    "wide perm_label must sit flush at left padding with zero 13px icon blank (left_inset={left_inset:.2}px)"
                );

                // ③ 极窄栏（240px <= 300px）：隐藏文字与下拉箭头，显示 13×13 自绘矢量盾牌并在浅/深/Auto/ReadOnly 全态像素校验通过
                win.inner.apply_sidebar_widths(220.0, 240.0);
                pump_ms(200);
                assert!(perm_icon.is_visible());
                assert!(!perm_label.is_visible());
                assert!(!perm_chevron.is_visible());
                assert!(perm_btn.has_css_class("hortus-agent-perm-compact"));

                let states = [
                    (
                        "narrow_light_ask",
                        ColorSchemeChoice::Light,
                        hortus_agent::PermissionMode::Interactive,
                        false,
                    ),
                    (
                        "narrow_dark_ask",
                        ColorSchemeChoice::Dark,
                        hortus_agent::PermissionMode::Interactive,
                        false,
                    ),
                    (
                        "narrow_dark_auto",
                        ColorSchemeChoice::Dark,
                        hortus_agent::PermissionMode::AutoApprove,
                        true,
                    ),
                    (
                        "narrow_light_auto",
                        ColorSchemeChoice::Light,
                        hortus_agent::PermissionMode::AutoApprove,
                        true,
                    ),
                    (
                        "narrow_dark_readonly",
                        ColorSchemeChoice::Dark,
                        hortus_agent::PermissionMode::ReadOnly,
                        true,
                    ),
                    (
                        "narrow_light_readonly",
                        ColorSchemeChoice::Light,
                        hortus_agent::PermissionMode::ReadOnly,
                        true,
                    ),
                ];
                for (name, scheme, mode, expect_semantic_chroma) in states {
                    apply_color_scheme(scheme);
                    panel.set_permission_mode_for_test(mode);
                    pump_ms(160);
                    let shot = tmp.path().join(format!("{name}.png"));
                    let (tw, th, rgba) = capture_window_rgba(&win.inner.window, &shot)
                        .unwrap_or_else(|e| panic!("{name}: capture failed: {e}"));
                    let m = measure_widget_pixels_in_rgba(
                        &win.inner.window,
                        perm_btn,
                        perm_icon,
                        tw,
                        th,
                        &rgba,
                        0,
                    );
                    assert!(
                        m.delta_luma >= 40.0 && m.fg_pixels > 0,
                        "{name}: compact vector shield invisible (metrics={m:?})"
                    );
                    if expect_semantic_chroma {
                        assert!(
                            m.max_chroma >= 30,
                            "{name}: compact shield must reflect semantic accent/warning color (metrics={m:?})"
                        );
                    }
                }

                // ④ 点击弹窗与三态切换零回归（窄态 + 恢复宽态）
                perm_btn.popup();
                pump_ms(80);
                let (ask_btn, auto_btn, ro_btn) = panel.perm_menu_buttons();
                auto_btn.emit_clicked();
                pump_ms(60);
                assert_eq!(
                    panel.selected_permission_mode(),
                    hortus_agent::PermissionMode::AutoApprove
                );
                assert!(perm_btn.has_css_class("hortus-agent-perm-auto"));
                assert!(
                    perm_btn
                        .tooltip_text()
                        .unwrap_or_default()
                        .contains(tr(Key::AgentPanelPermMenuAuto))
                );

                ro_btn.emit_clicked();
                pump_ms(60);
                assert_eq!(
                    panel.selected_permission_mode(),
                    hortus_agent::PermissionMode::ReadOnly
                );
                assert!(perm_btn.has_css_class("hortus-agent-perm-readonly"));
                assert!(
                    perm_btn
                        .tooltip_text()
                        .unwrap_or_default()
                        .contains(tr(Key::AgentPanelPermMenuReadOnly))
                );

                ask_btn.emit_clicked();
                pump_ms(60);
                assert_eq!(
                    panel.selected_permission_mode(),
                    hortus_agent::PermissionMode::Interactive
                );
                assert!(!perm_btn.has_css_class("hortus-agent-perm-auto"));
                assert!(!perm_btn.has_css_class("hortus-agent-perm-readonly"));
                perm_btn.popdown();
                pump_ms(60);

                // 恢复宽栏：盾牌重新隐藏、文字与箭头恢复可见
                win.inner.apply_sidebar_widths(220.0, 360.0);
                pump_ms(180);
                assert!(!perm_icon.is_visible());
                assert!(perm_label.is_visible());
                assert!(perm_chevron.is_visible());
                assert_eq!(perm_label.text().as_str(), tr(Key::AgentPanelPermAsk));

                close_window_and_verify_zero_leaks(win);
                apply_color_scheme(ColorSchemeChoice::Light);
            });
            log_guard
                .assert_zero_warnings("l30b_a2_agent_permission_pure_text_wide_and_vector_shield");
        },
    );
}

/// L30b A3：Agent 底栏附加上下文 `+` 图标缩至 `12–13 px`、`>= 24×24 px` 热区、垂直居中对齐与弹窗动作零回归。
#[test]
fn l30b_a3_agent_attach_icon_scale_alignment_and_actions() {
    run_on_gtk_test_thread(
        "l30b_a3_agent_attach_icon_scale_alignment_and_actions",
        || {
            let log_guard = GtkLogGuard::install();
            run_adw_app("org.hortus.test.L30bA3", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(
                    vault.join("Guide.md"),
                    "# Guide\n\nSelectable phrase for Agent context.\n",
                )
                .unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                configure_demo_agent_profile(&core);
                let services = AppServices::init_for_test(core);

                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        width: Some(1320),
                        height: Some(820),
                        ..CliOptions::default()
                    },
                    Some(services),
                );
                win.inner
                    .panels()
                    .agent_panel
                    .set_auto_preconnect_enabled(false);
                win.present();
                win.inner.open_vault_path(vault);
                assert!(pump_until(4000, || {
                    win.inner.state.borrow().scan_complete
                        && win.inner.panels().agent_panel.visible_stack_page() == "chat"
                }));
                win.inner.open_note_at("Guide.md", None);
                assert!(pump_until(4000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Guide.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));
                win.inner
                    .panels()
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Agent);
                win.inner.apply_sidebar_widths(220.0, 360.0);
                pump_ms(180);

                let panel = &win.inner.panels().agent_panel;
                let attach_btn = panel.attach_button();
                let perm_btn = panel.perm_button();
                let send_btn = panel.send_stop_button();
                let model_btn = panel.model_button();

                // 1. 校验 `+` 按钮内部 Image 像素尺寸为 12..=13 px（严禁 16 px 或未设置 -1）
                let attach_img = attach_btn
                    .child()
                    .and_downcast::<gtk4::Image>()
                    .expect("attach_btn child must be explicit gtk4::Image");
                assert_eq!(attach_img.icon_name().as_deref(), Some("list-add-symbolic"));
                assert!(
                    (12..=13).contains(&attach_img.pixel_size()),
                    "attach icon pixel_size must be in 12..=13, got {}",
                    attach_img.pixel_size()
                );
                assert_ne!(attach_img.pixel_size(), 16);
                assert!(
                    (12..=13).contains(&attach_img.width())
                        && (12..=13).contains(&attach_img.height()),
                    "attach icon allocated size must be 12..=13, got {}x{}",
                    attach_img.width(),
                    attach_img.height()
                );

                let assert_hitbox_and_alignment = |label: &str, left_ctrl: &gtk4::MenuButton| {
                    let ab = attach_btn
                        .compute_bounds(&win.inner.window)
                        .expect("attach_btn bounds");
                    let pb = perm_btn
                        .compute_bounds(&win.inner.window)
                        .expect("perm_btn bounds");
                    let sb = send_btn
                        .compute_bounds(&win.inner.window)
                        .expect("send_btn bounds");
                    let lb = left_ctrl
                        .compute_bounds(&win.inner.window)
                        .expect("left control bounds");
                    assert!(
                        ab.width() >= 24.0 && ab.height() >= 24.0,
                        "{label}: attach_btn hitbox must be >= 24x24, got {}x{}",
                        ab.width(),
                        ab.height()
                    );
                    let ay = ab.y() + ab.height() * 0.5;
                    let py = pb.y() + pb.height() * 0.5;
                    let sy = sb.y() + sb.height() * 0.5;
                    let ly = lb.y() + lb.height() * 0.5;
                    assert!(
                        (ay - py).abs() <= 2.0,
                        "{label}: attach/perm vertical center diff {:.2}px > 2px",
                        (ay - py).abs()
                    );
                    assert!(
                        (ay - ly).abs() <= 2.0,
                        "{label}: attach/left-control vertical center diff {:.2}px > 2px",
                        (ay - ly).abs()
                    );
                    assert!(
                        (ay - sy).abs() <= 2.0,
                        "{label}: attach/send vertical center diff {:.2}px > 2px",
                        (ay - sy).abs()
                    );
                };

                // 2. 宽栏与窄栏均保持 >= 24×24 热区且垂直中心对齐 <= 2px
                assert_hitbox_and_alignment("wide_360", model_btn);
                win.inner.apply_sidebar_widths(220.0, 240.0);
                pump_ms(180);
                let left_narrow = if panel.combined_mt_button().is_visible() {
                    panel.combined_mt_button()
                } else {
                    model_btn
                };
                assert_hitbox_and_alignment("narrow_240", left_narrow);

                // 3. 弹出菜单添加当前笔记与当前选区动作正常
                win.inner.apply_sidebar_widths(220.0, 360.0);
                pump_ms(140);
                win.inner.toggle_source_mode();
                pump_ms(100);
                {
                    let st = win.inner.state.borrow();
                    let buf = &st.tabs["Guide.md"].edit_buffer;
                    let full = buffer_text(buf);
                    let byte_off = full.find("Selectable phrase").unwrap();
                    let start_ch = full[..byte_off].chars().count() as i32;
                    let end_ch = start_ch + "Selectable phrase".chars().count() as i32;
                    let s_it = buf.iter_at_offset(start_ch);
                    let e_it = buf.iter_at_offset(end_ch);
                    buf.select_range(&e_it, &s_it);
                }
                attach_btn.popup();
                pump_ms(80);
                panel.add_note_button().emit_clicked();
                pump_ms(60);
                assert_eq!(panel.context_chips().len(), 1);
                attach_btn.popup();
                pump_ms(80);
                panel.add_selection_button().emit_clicked();
                pump_ms(60);
                assert_eq!(panel.context_chips().len(), 2);
                attach_btn.popdown();
                pump_ms(60);

                close_window_and_verify_zero_leaks(win);
            });
            log_guard.assert_zero_warnings("l30b_a3_agent_attach_icon_scale_alignment_and_actions");
        },
    );
}

/// L30b A4：使用公开 `fixtures/demo-vault` 副本在私有 `Xvfb` 采集 3 张视觉自证 PNG。
#[test]
fn l30b_a4_capture_demo_vault_screenshots() {
    run_on_gtk_test_thread("l30b_a4_capture_demo_vault_screenshots", || {
        let log_guard = GtkLogGuard::install();
        run_adw_app("org.hortus.test.L30bA4Screenshots", |app| {
            let demo_src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("fixtures")
                .join("demo-vault");
            assert!(
                demo_src.join("Start here.md").is_file(),
                "public demo-vault missing at {}",
                demo_src.display()
            );

            let tmp = tempfile::tempdir().unwrap();
            let demo_copy = tmp.path().join("demo-vault");
            copy_dir_recursive(&demo_src, &demo_copy);

            let out_dir = std::env::var("HORTUS_L30B_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            configure_demo_agent_profile(&core);
            let services = AppServices::init_for_test(core);

            // --- 1. 01-dark-unselected-source-toggle.png（深色冷启动未选中态顶栏 `</>` 清晰可见） ---
            apply_color_scheme(ColorSchemeChoice::Dark);
            let win = HortusWindow::new_with_services(
                app,
                CliOptions {
                    width: Some(1320),
                    height: Some(840),
                    ..CliOptions::default()
                },
                Some(services),
            );
            win.inner
                .panels()
                .agent_panel
                .set_auto_preconnect_enabled(false);
            win.present();
            win.inner.open_vault_path(demo_copy);
            assert!(pump_until(5000, || {
                win.inner.state.borrow().scan_complete
                    && win.inner.panels().agent_panel.visible_stack_page() == "chat"
            }));
            for rel in ["Start here.md", "Markdown field guide.md"] {
                win.inner.open_note_at(rel, None);
            }
            win.inner.open_note_at("Start here.md", None);
            assert!(pump_until(5000, || {
                let st = win.inner.state.borrow();
                st.tabs
                    .get("Start here.md")
                    .is_some_and(|t| t.reading_loaded && t.source_loaded)
                    && win.inner.window.width() >= 1280
            }));
            win.inner
                .panels()
                .tool_dock
                .activate_static_tool(StaticToolKind::Agent);
            win.inner.apply_sidebar_widths(240.0, 380.0);
            pump_ms(240);

            assert!(win.inner.source_mode_toggle.is_visible());
            assert!(!win.inner.source_mode_toggle.is_active());
            let p1 = out_dir.join("01-dark-unselected-source-toggle.png");
            let (w1, h1, rgba1) = capture_window_rgba(&win.inner.window, &p1).unwrap();
            let (luma1, var1) = mean_luminance_and_variance(&rgba1);
            let src_m1 = measure_widget_pixels_in_rgba(
                &win.inner.window,
                &win.inner.source_mode_toggle,
                &win.inner.source_mode_toggle,
                w1,
                h1,
                &rgba1,
                2,
            );
            assert!(w1 >= 1200 && h1 >= 760, "shot 1 unexpected size {w1}x{h1}");
            assert!(
                var1 > 20.0 && luma1 < 110.0,
                "shot 1 luma={luma1:.1} var={var1:.1}"
            );
            assert!(
                src_m1.delta_luma >= 40.0 && src_m1.fg_pixels > 0,
                "shot 1 dark unselected source toggle not visible: {src_m1:?}"
            );
            assert!(std::fs::metadata(&p1).unwrap().len() > 15_000);

            // --- 2. 02-agent-wide-pure-text-perm-and-plus.png（宽右栏 380px：12px `+` 与无左空白纯文字权限钮） ---
            apply_color_scheme(ColorSchemeChoice::Light);
            win.inner.apply_sidebar_widths(240.0, 380.0);
            win.inner
                .panels()
                .agent_panel
                .set_permission_mode_for_test(hortus_agent::PermissionMode::Interactive);
            pump_ms(240);

            let panel = &win.inner.panels().agent_panel;
            assert!(!panel.perm_icon().is_visible());
            assert!(panel.perm_label().is_visible());
            assert!(panel.perm_chevron().is_visible());
            let attach_img = panel
                .attach_button()
                .child()
                .and_downcast::<gtk4::Image>()
                .unwrap();
            assert!((12..=13).contains(&attach_img.pixel_size()));

            let p2 = out_dir.join("02-agent-wide-pure-text-perm-and-plus.png");
            let (w2, h2, rgba2) = capture_window_rgba(&win.inner.window, &p2).unwrap();
            let (luma2, var2) = mean_luminance_and_variance(&rgba2);
            assert!(w2 >= 1200 && h2 >= 760, "shot 2 unexpected size {w2}x{h2}");
            assert!(
                var2 > 30.0 && luma2 > 160.0,
                "shot 2 luma={luma2:.1} var={var2:.1}"
            );
            assert!(std::fs::metadata(&p2).unwrap().len() > 15_000);

            // --- 3. 03-agent-narrow-vector-shield-and-plus.png（<= 300px 窄右栏：12px `+` 与自绘矢量盾牌） ---
            apply_color_scheme(ColorSchemeChoice::Dark);
            win.inner.apply_sidebar_widths(240.0, 260.0);
            panel.set_permission_mode_for_test(hortus_agent::PermissionMode::AutoApprove);
            pump_ms(260);

            assert!(panel.perm_icon().is_visible());
            assert!(!panel.perm_label().is_visible());
            assert!(!panel.perm_chevron().is_visible());
            let p3 = out_dir.join("03-agent-narrow-vector-shield-and-plus.png");
            let (w3, h3, rgba3) = capture_window_rgba(&win.inner.window, &p3).unwrap();
            let (luma3, var3) = mean_luminance_and_variance(&rgba3);
            let shield_m3 = measure_widget_pixels_in_rgba(
                &win.inner.window,
                panel.perm_button(),
                panel.perm_icon(),
                w3,
                h3,
                &rgba3,
                0,
            );
            assert!(w3 >= 1200 && h3 >= 760, "shot 3 unexpected size {w3}x{h3}");
            assert!(
                var3 > 20.0 && luma3 < 110.0,
                "shot 3 luma={luma3:.1} var={var3:.1}"
            );
            assert!(
                shield_m3.delta_luma >= 40.0 && shield_m3.fg_pixels > 0,
                "shot 3 compact vector shield not visible: {shield_m3:?}"
            );
            assert!(std::fs::metadata(&p3).unwrap().len() > 15_000);

            close_window_and_verify_zero_leaks(win);
            apply_color_scheme(ColorSchemeChoice::Light);
        });
        log_guard.assert_zero_warnings("l30b_a4_capture_demo_vault_screenshots");
    });
}
