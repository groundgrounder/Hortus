// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L26 专项回归测试（下）：保护区/只读/恢复/忙锁守卫、IME 组合冻结、可视化表格格内与代码块卡片联动、
//! `Ctrl+B`/`Ctrl+I` 真实事件派发与不劫持查找框/终端、轻量单文件窗与零 `Rc` 泄漏。

use crate::core::{CliOptions, PanelRegion};
use crate::editor::format_toolbar::{ALL_FORMAT_ACTIONS, INLINE_FORMAT_ACTIONS};
use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::editor::live_preview_blocks::EditBlockKind;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{
    TestWindowHarness, pump_ms, pump_until, wait_inline_table_ready,
};
use crate::window::format_toolbar::is_format_shortcut;
use crate::window::l26_format_toolbar_tests::{
    buffer_text, set_selection_chars, wait_toolbar_context,
};
use crate::window::open_router::route_open_targets;
use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, MarkdownFormatAction, WorkspaceCore};
use libadwaita as adw;
use std::path::Path;
use std::rc::Rc;

fn run_standalone_test(
    app_id: &str,
    file_path: &Path,
    width: i32,
    body: impl FnOnce(HortusWindow, String) + 'static,
) {
    let path_owned = file_path.to_path_buf();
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
            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let services = AppServices::init_for_test(core);
            let report = route_open_targets(
                app,
                std::slice::from_ref(&path_owned),
                Some(services),
                &CliOptions {
                    width: Some(width),
                    height: Some(720),
                    ..CliOptions::default()
                },
            );
            assert!(
                report.errors.is_empty(),
                "standalone open failed: {:?}",
                report.errors
            );
            let win = report
                .opened_windows
                .into_iter()
                .next()
                .expect("standalone window");
            assert!(
                pump_until(4000, || {
                    let st = win.inner.state.borrow();
                    !st.tabs.is_empty()
                        && st
                            .tabs
                            .values()
                            .all(|t| t.source_loaded && t.reading_loaded && t.editing)
                }),
                "standalone file should load into edit mode"
            );
            pump_ms(120);
            let key = win
                .inner
                .active_tab_path()
                .expect("standalone active tab key");
            f(win, key);
        }));
        if let Err(payload) = res {
            *panic_cb.borrow_mut() = Some(payload);
        }
        for w in app.windows() {
            w.close();
        }
        pump_ms(100);
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

#[test]
fn l26_a3_guards_ime_table_cell_code_block_shortcuts_and_standalone() {
    // 快捷键修饰符纯函数验证
    assert_eq!(
        is_format_shortcut(gdk::Key::b, gdk::ModifierType::CONTROL_MASK),
        Some(MarkdownFormatAction::Bold)
    );
    assert_eq!(
        is_format_shortcut(gdk::Key::I, gdk::ModifierType::CONTROL_MASK),
        Some(MarkdownFormatAction::Italic)
    );
    assert_eq!(
        is_format_shortcut(
            gdk::Key::b,
            gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK
        ),
        None
    );
    assert_eq!(
        is_format_shortcut(
            gdk::Key::i,
            gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK
        ),
        None
    );

    run_on_gtk_test_thread(
        "l26_a3_guards_ime_table_cell_code_block_shortcuts_and_standalone",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let rich_md = concat!(
                "---\ntitle: Demo\n---\n\n",
                "Normal hello world text.\n\n",
                "| ColA | ColB |\n| --- | --- |\n| alpha beta | gamma |\n\n",
                "```rust\nlet x = 1;\n```\n\n",
                "```mermaid\nflowchart TD\n    A --> B\n```\n\n",
                "$$\nE = mc^2\n$$\n"
            );
            std::fs::write(vault.join("rich.md"), rich_md).unwrap();
            std::fs::write(vault.join("cfg.toml"), "key = \"value\"\n").unwrap();
            std::fs::write(vault.join("diag.mmd"), "flowchart TD\n    A --> B\n").unwrap();

            TestWindowHarness::run_with_vault(&vault, |h| {
                h.open_note_in_edit_mode("rich.md");
                wait_inline_table_ready(&h.win, "rich.md");

                let (buf, view, edit_state, lp, blocks, tb, find) = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["rich.md"];
                    (
                        tab.edit_buffer.clone(),
                        tab.edit_view.clone(),
                        tab.edit_state.clone(),
                        tab.live_preview.clone(),
                        tab.live_preview_blocks.clone(),
                        tab.format_toolbar.clone(),
                        tab.find.clone(),
                    )
                };

                // 1. 源码模式下 Frontmatter / 代码块 / Mermaid / 公式块全部触发 formatting_disabled
                h.win.inner.toggle_source_mode();
                pump_ms(80);
                let full = buffer_text(&buf);
                for needle in ["title: Demo", "let x = 1;", "A --> B", "E = mc^2"] {
                    let off = full
                        .find(needle)
                        .map(|b| full[..b].chars().count() + 1)
                        .unwrap();
                    let it = buf.iter_at_offset(off as i32);
                    buf.place_cursor(&it);
                    wait_toolbar_context(&h.win, "rich.md", |s| s.context.formatting_disabled);
                    for action in ALL_FORMAT_ACTIONS {
                        assert!(
                            !tb.is_action_button_sensitive(action),
                            "{action:?} must be disabled inside {needle}"
                        );
                    }
                    assert!(!tb.is_heading_button_sensitive());
                    let before = buffer_text(&buf);
                    tb.trigger_action_for_test(MarkdownFormatAction::Bold);
                    assert_eq!(
                        buffer_text(&buf),
                        before,
                        "protected region {needle} must stay intact"
                    );
                }

                // 光标回到普通正文，验证只读 / Recovery / files_busy 锁定与恢复
                let normal_off = full
                    .find("hello")
                    .map(|b| full[..b].chars().count())
                    .unwrap();
                set_selection_chars(&buf, normal_off, normal_off + 5);
                wait_toolbar_context(&h.win, "rich.md", |s| !s.is_fully_disabled());
                assert!(tb.is_action_button_sensitive(MarkdownFormatAction::Bold));

                h.win.inner.set_files_busy(true);
                assert!(!tb.is_action_button_sensitive(MarkdownFormatAction::Bold));
                assert!(
                    !h.win
                        .inner
                        .apply_format_action_for_tab("rich.md", MarkdownFormatAction::Bold)
                );
                h.win.inner.set_files_busy(false);
                assert!(tb.is_action_button_sensitive(MarkdownFormatAction::Bold));

                edit_state.borrow_mut().issue = Some(DocumentIssue::Recovery);
                h.win.inner.update_tab_notice("rich.md");
                assert!(!tb.is_action_button_sensitive(MarkdownFormatAction::Bold));
                edit_state.borrow_mut().issue = None;
                edit_state.borrow_mut().read_only_reason = Some("read-only".into());
                h.win.inner.update_tab_notice("rich.md");
                assert!(!tb.is_action_button_sensitive(MarkdownFormatAction::Bold));
                edit_state.borrow_mut().read_only_reason = None;
                h.win.inner.update_tab_notice("rich.md");
                assert!(tb.is_action_button_sensitive(MarkdownFormatAction::Bold));

                // 2. 外层 IME preedit_active 冻结后台查询并禁用工具栏
                let queries_before_ime = h.win.inner.state.borrow().tabs["rich.md"]
                    .format_toolbar_sync
                    .borrow()
                    .bg_query_count;
                lp.set_preedit_active(true);
                pump_ms(60);
                assert!(tb.current_state().is_composing);
                assert!(!tb.is_action_button_sensitive(MarkdownFormatAction::Bold));
                let it_move = buf.iter_at_offset((normal_off + 2) as i32);
                buf.place_cursor(&it_move);
                pump_ms(80);
                assert_eq!(
                    h.win.inner.state.borrow().tabs["rich.md"]
                        .format_toolbar_sync
                        .borrow()
                        .bg_query_count,
                    queries_before_ime,
                    "IME composition must freeze background format context queries"
                );
                assert!(
                    !h.win
                        .inner
                        .apply_format_action_for_tab("rich.md", MarkdownFormatAction::Bold)
                );
                lp.set_preedit_active(false);
                pump_ms(80);
                assert!(!tb.current_state().is_composing);

                // 3. 切回实时预览，测试可视化表格格内编辑联动（含窄宽溢出菜单、真 XTest Ctrl+I、单步撤销与外层写回）
                h.win.inner.toggle_source_mode();
                wait_inline_table_ready(&h.win, "rich.md");
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                pump_ms(80);
                wait_toolbar_context(&h.win, "rich.md", |s| {
                    s.is_editing_table_cell
                        && s.context.table
                        && s.context.block_formatting_disabled
                });
                for action in INLINE_FORMAT_ACTIONS {
                    assert!(
                        tb.is_action_button_sensitive(action),
                        "inline {action:?} must be enabled in table cell"
                    );
                }
                for action in ALL_FORMAT_ACTIONS {
                    if !INLINE_FORMAT_ACTIONS.contains(&action) {
                        assert!(
                            !tb.is_action_button_sensitive(action),
                            "block {action:?} must be disabled in table cell"
                        );
                    }
                }
                assert!(!tb.is_heading_button_sensitive());

                let cell_tv = blocks
                    .active_table_text_view()
                    .expect("active cell TextView");
                let cell_buf = cell_tv.buffer();
                set_selection_chars(&cell_buf, 0, 5); // "alpha"
                tb.trigger_action_for_test(MarkdownFormatAction::Bold);
                pump_ms(40);
                assert!(
                    blocks.is_table_editing(),
                    "clicking Bold must keep table cell open"
                );
                assert_eq!(buffer_text(&cell_buf), "**alpha** beta");
                assert!(
                    cell_tv.has_focus(),
                    "focus must remain on active table cell"
                );

                // 模拟窄宽 280px：InlineMath 收折进溢出菜单，禁用块级项在溢出菜单中呈禁用态
                tb.sync_for_width(280);
                pump_ms(40);
                assert!(tb.is_more_button_visible());
                assert!(tb.is_more_button_sensitive());
                let overflow_rows = tb.overflow_row_states_for_test();
                assert!(
                    overflow_rows
                        .iter()
                        .find(|(a, _, _)| *a == MarkdownFormatAction::Table)
                        .is_some_and(|(_, sens, _)| !*sens),
                    "block action in overflow popover must be disabled inside table cell"
                );
                let beta_start = buffer_text(&cell_buf).find("beta").unwrap();
                set_selection_chars(&cell_buf, beta_start, beta_start + 4);
                assert!(tb.open_more_popover_for_test());
                pump_ms(30);
                assert!(tb.trigger_overflow_action_for_test(MarkdownFormatAction::InlineMath));
                pump_ms(60);
                assert!(
                    blocks.is_table_editing(),
                    "overflow popover click must keep table cell open"
                );
                assert_eq!(buffer_text(&cell_buf), "**alpha** $beta$");
                assert!(
                    cell_tv.has_focus(),
                    "focus must return to active table cell after popover"
                );
                tb.sync_for_width(1200);

                // 点击禁用块级项安全空操作
                assert!(
                    !h.win
                        .inner
                        .apply_format_action_for_tab("rich.md", MarkdownFormatAction::Heading1)
                );
                assert!(blocks.is_table_editing());

                // 表格内真 XTest Ctrl+I 快捷键与单步单元格 Undo
                let mut xtest = XTestClient::connect();
                let cell_before_i = buffer_text(&cell_buf);
                set_selection_chars(&cell_buf, 2, 7); // "alpha"
                cell_tv.grab_focus();
                pump_ms(40);
                xtest.press_ctrl_key(gdk::Key::i, pump_ms);
                assert_ne!(
                    buffer_text(&cell_buf),
                    cell_before_i,
                    "real Ctrl+I must format active table cell"
                );
                cell_buf.undo();
                assert_eq!(
                    buffer_text(&cell_buf),
                    cell_before_i,
                    "single undo must restore table cell"
                );

                // 单元格内 IME 冻结
                let active_card = blocks.active_table_card().unwrap();
                active_card.set_preedit_active_for_test(true);
                pump_ms(40);
                assert!(tb.current_state().is_composing);
                assert!(!tb.is_action_button_sensitive(MarkdownFormatAction::Bold));
                active_card.set_preedit_active_for_test(false);
                pump_ms(40);
                assert!(!tb.current_state().is_composing);

                // 写回外层文档验证
                assert!(blocks.flush_active_inline_editors());
                assert!(
                    buffer_text(&buf).contains("**alpha** $beta$"),
                    "table cell formatting must write back to outer document"
                );
                blocks.commit_and_close_table_editor(true);
                pump_ms(60);

                // 4. 代码块卡片原位编辑（code_session）：全栏禁用且点击不退卡
                assert!(pump_until(3000, || {
                    blocks
                        .debug_snapshots()
                        .iter()
                        .any(|s| s.kind == EditBlockKind::CodeBlock && s.mounted)
                }));
                assert!(blocks.activate_code_block_by_index(0, Some(4)));
                pump_ms(60);
                wait_toolbar_context(&h.win, "rich.md", |s| {
                    s.is_editing_code_block && s.context.code_block && s.context.formatting_disabled
                });
                for action in ALL_FORMAT_ACTIONS {
                    assert!(
                        !tb.is_action_button_sensitive(action),
                        "{action:?} must be disabled in code block card"
                    );
                }
                let code_before = blocks.active_code_editor().unwrap().current_code();
                tb.trigger_action_for_test(MarkdownFormatAction::Bold);
                pump_ms(40);
                assert!(
                    blocks.is_code_editing(),
                    "clicking disabled button must not exit code card"
                );
                assert_eq!(
                    blocks.active_code_editor().unwrap().current_code(),
                    code_before
                );
                blocks.commit_and_close_code_editor(true);
                pump_ms(60);

                // 5. 真 XTest Ctrl+B / Ctrl+I：主编辑器生效；查找框 / VTE 终端 / 阅读态 / .toml / .mmd 均不拦截
                let cur_text = buffer_text(&buf);
                let h_off = cur_text
                    .find("hello")
                    .map(|b| cur_text[..b].chars().count())
                    .unwrap();
                set_selection_chars(&buf, h_off, h_off + 5);
                view.grab_focus();
                pump_ms(50);
                xtest.press_ctrl_key(gdk::Key::b, pump_ms);
                assert!(
                    buffer_text(&buf).contains("**hello**"),
                    "real Ctrl+B must wrap selection in outer editor"
                );
                buf.undo();
                assert!(!buffer_text(&buf).contains("**hello**"));

                // 焦点位于文内查找框：Ctrl+B / Ctrl+I 不得改动外层正文
                let doc_before_find = buffer_text(&buf);
                set_selection_chars(&buf, h_off, h_off + 5);
                find.open(true);
                pump_ms(60);
                assert!(
                    !view.has_focus(),
                    "find entry must take focus away from editor"
                );
                xtest.press_ctrl_key(gdk::Key::b, pump_ms);
                xtest.press_ctrl_key(gdk::Key::i, pump_ms);
                assert_eq!(
                    buffer_text(&buf),
                    doc_before_find,
                    "Ctrl+B/I while FindBar is focused must not format document"
                );
                find.close();
                pump_ms(40);

                // 焦点位于侧栏 VTE 终端：Ctrl+B / Ctrl+I 不得改动外层正文
                let tab_id = h
                    .win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                h.win.inner.set_region_revealed(PanelRegion::Right, true);
                pump_ms(140);
                let vte = h
                    .win
                    .inner
                    .panels()
                    .terminal_host
                    .tab_vte(tab_id)
                    .expect("vte widget");
                set_selection_chars(&buf, h_off, h_off + 5);
                vte.grab_focus();
                pump_ms(60);
                assert!(vte.has_focus(), "VTE terminal must hold focus");
                xtest.press_ctrl_key(gdk::Key::b, pump_ms);
                xtest.press_ctrl_key(gdk::Key::i, pump_ms);
                assert_eq!(
                    buffer_text(&buf),
                    doc_before_find,
                    "Ctrl+B/I while VTE terminal is focused must not format document"
                );

                // 阅读态下不生效
                h.win.inner.switch_edit_mode();
                pump_ms(60);
                assert!(
                    !h.win
                        .inner
                        .handle_outer_format_shortcut("rich.md", MarkdownFormatAction::Bold)
                );

                // .toml 与 .mmd 不生效
                h.open_note_in_edit_mode("cfg.toml");
                assert!(
                    !h.win
                        .inner
                        .handle_outer_format_shortcut("cfg.toml", MarkdownFormatAction::Bold)
                );
                h.open_note_in_edit_mode("diag.mmd");
                assert!(
                    !h.win
                        .inner
                        .handle_outer_format_shortcut("diag.mmd", MarkdownFormatAction::Italic)
                );

                h.cleanup();
            });

            // 6. 单文件轻量窗（route_open_targets）：Markdown 显示并支持窄宽溢出，.toml / .mmd 隐藏
            let md_file = tmp.path().join("single.md");
            std::fs::write(
                &md_file,
                "# Single\n\n## Section\n\nSample **word** here.\n",
            )
            .unwrap();
            run_standalone_test(
                "org.hortus.test.L26StandaloneMd",
                &md_file,
                620,
                |win, md_key| {
                    let (buf, tb) = {
                        let st = win.inner.state.borrow();
                        let tab = &st.tabs[&md_key];
                        (tab.edit_buffer.clone(), tab.format_toolbar.clone())
                    };
                    assert!(
                        tb.is_visible(),
                        "standalone Markdown must show format toolbar"
                    );
                    win.inner.right_split.set_show_sidebar(true);
                    pump_ms(140);
                    assert!(
                        !win.inner.right_split.is_collapsed(),
                        "620px standalone outline drawer should sit side-by-side"
                    );
                    assert!(
                        tb.is_more_button_visible(),
                        "narrow standalone with outline open must show More overflow button (host_w={})",
                        tb.host_allocated_width()
                    );
                    assert!(tb.strip_allocated_width() <= tb.host_allocated_width());
                    let sample_off = buffer_text(&buf).find("Sample").unwrap();
                    set_selection_chars(&buf, sample_off, sample_off + 6);
                    assert!(
                        win.inner
                            .apply_format_action_for_tab(&md_key, MarkdownFormatAction::Italic)
                    );
                    assert!(buffer_text(&buf).contains("*Sample*"));
                    buf.undo();
                    assert!(!buffer_text(&buf).contains("*Sample*"));

                    win.inner.state.borrow_mut().close_approved = true;
                    win.inner.teardown();
                },
            );

            for (app_id, fname, content) in [
                (
                    "org.hortus.test.L26StandaloneToml",
                    "single.toml",
                    "mode = \"light\"\n",
                ),
                (
                    "org.hortus.test.L26StandaloneMmd",
                    "single.mmd",
                    "flowchart TD\n    A --> B\n",
                ),
            ] {
                let p = tmp.path().join(fname);
                std::fs::write(&p, content).unwrap();
                run_standalone_test(app_id, &p, 720, move |win, key| {
                    assert!(
                        !win.inner.state.borrow().tabs[&key]
                            .format_toolbar
                            .is_visible(),
                        "standalone {fname} must hide format toolbar"
                    );
                    win.inner.state.borrow_mut().close_approved = true;
                    win.inner.teardown();
                });
            }

            log_guard.assert_zero_warnings("l26_a3");
        },
    );
}

#[test]
fn l26_a4_zero_rc_leaks_folder_and_standalone_windows() {
    run_on_gtk_test_thread("l26_a4_zero_rc_leaks_folder_and_standalone_windows", || {
        let log_guard = GtkLogGuard::install();
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("a.md"), "# A\n\nhello **world**\n").unwrap();
        std::fs::write(vault.join("b.md"), "# B\n\n- item\n").unwrap();

        // 1. 文件夹窗零泄漏（WindowInner 与 FormatToolbar strong_count 双归零）
        let app = adw::Application::builder()
            .application_id("org.hortus.test.L26ZeroLeakFolder")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let weak_win_slot = Rc::new(std::cell::RefCell::new(None));
        let weak_tb_slot = Rc::new(std::cell::RefCell::new(Vec::new()));
        let w_slot_cb = Rc::clone(&weak_win_slot);
        let t_slot_cb = Rc::clone(&weak_tb_slot);
        let vault_cb = vault.clone();
        let tmp_cfg = tmp.path().join("cfg1");
        let tmp_cache = tmp.path().join("cache1");
        app.connect_activate(move |app| {
            crate::platform::style::install_css();
            let core = WorkspaceCore::in_directories(
                tmp_cfg.to_string_lossy().into_owned(),
                tmp_cache.to_string_lossy().into_owned(),
            )
            .unwrap();
            let services = AppServices::init_for_test(core);
            let win = HortusWindow::new_with_services(
                app,
                CliOptions {
                    width: Some(1080),
                    height: Some(720),
                    ..CliOptions::default()
                },
                Some(services),
            );
            win.present();
            win.inner.open_vault_path(vault_cb.clone());
            assert!(pump_until(4000, || win.inner.state.borrow().scan_complete));
            for rel in ["a.md", "b.md"] {
                win.inner.open_note_at(rel, None);
                assert!(pump_until(4000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get(rel)
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));
                win.inner.switch_edit_mode();
            }
            pump_ms(120);
            *w_slot_cb.borrow_mut() = Some(win.downgrade());
            for tab in win.inner.state.borrow().tabs.values() {
                t_slot_cb.borrow_mut().push(tab.format_toolbar.weak_probe());
            }
            win.inner.state.borrow_mut().close_approved = true;
            let gtk_win = win.inner.window.clone();
            drop(win);
            gtk_win.close();
            drop(gtk_win);
            pump_ms(140);
            app.quit();
        });
        let _ = app.run_with_args(&Vec::<String>::new());
        assert_eq!(
            weak_win_slot.borrow().as_ref().unwrap().strong_count(),
            0,
            "folder WindowInner must reach strong_count == 0"
        );
        for probe in weak_tb_slot.borrow().iter() {
            assert_eq!(
                probe.strong_count(),
                0,
                "folder FormatToolbar must reach strong_count == 0"
            );
        }

        // 2. 单文件轻量窗零泄漏
        let single_path = tmp.path().join("standalone.md");
        std::fs::write(&single_path, "# Solo\n\n**text**\n").unwrap();
        let weak_win2 = Rc::new(std::cell::RefCell::new(None));
        let weak_tb2 = Rc::new(std::cell::RefCell::new(None));
        let w2_cb = Rc::clone(&weak_win2);
        let t2_cb = Rc::clone(&weak_tb2);
        run_standalone_test(
            "org.hortus.test.L26ZeroLeakStandalone",
            &single_path,
            620,
            move |win, key| {
                *w2_cb.borrow_mut() = Some(win.downgrade());
                *t2_cb.borrow_mut() = Some(
                    win.inner.state.borrow().tabs[&key]
                        .format_toolbar
                        .weak_probe(),
                );
                win.inner.state.borrow_mut().close_approved = true;
                let gtk_win = win.inner.window.clone();
                drop(win);
                gtk_win.close();
                drop(gtk_win);
                pump_ms(140);
            },
        );
        assert_eq!(
            weak_win2.borrow().as_ref().unwrap().strong_count(),
            0,
            "standalone WindowInner must reach strong_count == 0"
        );
        assert_eq!(
            weak_tb2.borrow().as_ref().unwrap().strong_count(),
            0,
            "standalone FormatToolbar must reach strong_count == 0"
        );

        log_guard.assert_zero_warnings("l26_a4");
    });
}
