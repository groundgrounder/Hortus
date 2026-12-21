// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 窗口关闭、切库闸门、捕获回车与查找冲刷专项 GTK4 回归测试（F03/F04/F07/F10/F15）。

use crate::core::CliOptions;
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::editor::live_preview_blocks::EditBlockKind;
use crate::services::AppServices;
use crate::window::HortusWindow;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) fn pump_until(timeout_ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        while ctx.pending() {
            ctx.iteration(false);
        }
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    while ctx.pending() {
        ctx.iteration(false);
    }
    cond()
}

pub(super) fn pump_ms(ms: u64) {
    let _ = pump_until(ms, || false);
}

pub(super) struct TestWindowHarness {
    _tmp: tempfile::TempDir,
    pub(super) cache_dir: std::path::PathBuf,
    pub(super) win: HortusWindow,
}

impl TestWindowHarness {
    pub(super) fn run_with_vault(vault_a: &Path, body: impl FnOnce(TestWindowHarness) + 'static) {
        let vault_owned = vault_a.to_path_buf();
        let app = adw::Application::builder()
            .application_id("org.hortus.test.L17B")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let body_slot = std::cell::RefCell::new(Some(body));
        let panic_slot: std::rc::Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        let panic_cb = std::rc::Rc::clone(&panic_slot);
        app.connect_activate(move |app| {
            let Some(f) = body_slot.borrow_mut().take() else {
                return;
            };
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let tmp = tempfile::tempdir().unwrap();
                let cache_dir = tmp.path().join("cache");
                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    cache_dir.to_string_lossy().into_owned(),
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
                win.inner.open_vault_path(vault_owned.clone());
                assert!(
                    pump_until(4000, || win.inner.state.borrow().scan_complete),
                    "vault scan should complete"
                );
                let harness = TestWindowHarness {
                    _tmp: tmp,
                    cache_dir,
                    win,
                };
                f(harness);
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

    pub(super) fn open_note_in_edit_mode(&self, rel: &str) {
        self.win.inner.open_note_at(rel, None);
        assert!(
            pump_until(4000, || {
                self.win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get(rel)
                    .is_some_and(|t| t.source_loaded && t.reading.is_some())
            }),
            "note {rel} should finish initial load"
        );
        self.win.inner.switch_edit_mode();
        pump_ms(120);
        assert!(
            self.win
                .inner
                .state
                .borrow()
                .tabs
                .get(rel)
                .is_some_and(|t| t.editing),
            "note {rel} should be in edit mode"
        );
    }

    pub(super) fn cleanup(self) {
        self.win.inner.teardown();
        self.win.inner.window.destroy();
        pump_ms(40);
    }
}

pub(super) fn wait_inline_table_ready(win: &HortusWindow, rel: &str) {
    assert!(
        pump_until(3000, || {
            let blk = win
                .inner
                .state
                .borrow()
                .tabs
                .get(rel)
                .map(|t| t.live_preview_blocks.clone());
            let Some(blk) = blk else { return false };
            blk.debug_snapshots()
                .iter()
                .any(|s| s.kind == EditBlockKind::Table && s.mounted)
        }),
        "table block should mount in edit mode"
    );
}

#[test]
fn l17b_f03_request_close_tab_missing_entry_no_refcell_panic() {
    run_on_gtk_test_thread(
        "l17b_f03_request_close_tab_missing_entry_no_refcell_panic",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("a.md"), "# A\n\nhello\n").unwrap();

            TestWindowHarness::run_with_vault(&vault, |h| {
                h.open_note_in_edit_mode("a.md");
                let page = h.win.inner.tab_view.nth_page(0);
                let removed = h.win.inner.state.borrow_mut().tabs.remove("a.md");
                assert!(removed.is_some());
                h.win.inner.tab_view.close_page(&page);
                pump_ms(40);
                // 脱离索引的未知页在非销毁期应拒绝无条件放行，且不触发 RefCell 重入崩溃。
                assert_eq!(h.win.inner.tab_view.n_pages(), 1);
                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f04_capture_list_return_ignores_unfocused_outer_view() {
    run_on_gtk_test_thread(
        "l17b_f04_capture_list_return_ignores_unfocused_outer_view",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let content = "- first item\n\n```rust\nlet x = 1;\n```\n";
            std::fs::write(vault.join("list.md"), content).unwrap();

            TestWindowHarness::run_with_vault(&vault, |h| {
                h.open_note_in_edit_mode("list.md");
                assert!(
                    pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("list.md")
                            .is_some_and(|t| {
                                t.live_preview_blocks
                                    .debug_snapshots()
                                    .iter()
                                    .any(|s| s.kind == EditBlockKind::CodeBlock && s.mounted)
                            })
                    }),
                    "code block should mount"
                );

                let (edit_view, edit_buf, blocks) = {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("list.md").unwrap();
                    (
                        tab.edit_view.clone(),
                        tab.edit_buffer.clone(),
                        tab.live_preview_blocks.clone(),
                    )
                };
                let list_end = edit_buf.iter_at_offset(12);
                edit_buf.place_cursor(&list_end);
                assert!(blocks.activate_code_block_by_index(0, Some(5)));
                pump_ms(60);
                let code_tv = blocks
                    .active_code_text_view()
                    .expect("active inline code TextView");
                code_tv.grab_focus();
                pump_ms(40);
                assert!(
                    !edit_view.has_focus(),
                    "焦点位于原位代码块子控件时外层 edit_view 不应有焦点"
                );

                let outer_before = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), false)
                    .to_string();
                let code_buf = code_tv.buffer();
                code_buf.insert_at_cursor("\n");
                pump_ms(30);
                let outer_after = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), false)
                    .to_string();
                assert_eq!(outer_before, outer_after);
                assert!(
                    !outer_after.starts_with("- first item\n- "),
                    "外层列表行绝不得被篡改续写"
                );
                assert!(
                    code_buf
                        .text(&code_buf.start_iter(), &code_buf.end_iter(), false)
                        .contains('\n')
                );
                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f07_window_close_flushes_inline_table_draft_to_disk() {
    run_on_gtk_test_thread(
        "l17b_f07_window_close_flushes_inline_table_draft_to_disk",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let md = "# Table Note\n\n| ColA | ColB |\n| --- | --- |\n| oldval | 10 |\n\nTail.\n";
            std::fs::write(vault.join("table.md"), md).unwrap();

            let vault_check = vault.clone();
            TestWindowHarness::run_with_vault(&vault, move |h| {
                h.open_note_in_edit_mode("table.md");
                wait_inline_table_ready(&h.win, "table.md");

                let blocks = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("table.md")
                    .unwrap()
                    .live_preview_blocks
                    .clone();
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                pump_ms(40);
                let cell_tv = blocks.active_table_text_view().expect("active table cell");
                cell_tv.buffer().set_text("NEW_CLOSE_DRAFT");
                assert!(blocks.is_inline_editing());

                let prop = h.win.inner.handle_window_close();
                assert_eq!(
                    prop,
                    glib::Propagation::Stop,
                    "冲刷原位草稿后应进入异步保存闸门而非直接退出"
                );
                assert!(
                    pump_until(4000, || h.win.inner.state.borrow().close_approved),
                    "关窗保存完成后应放行关闭"
                );
                let on_disk = std::fs::read_to_string(vault_check.join("table.md")).unwrap();
                assert!(
                    on_disk.contains("NEW_CLOSE_DRAFT"),
                    "关窗时未提交原位表格草稿必须落盘，实得: {on_disk}"
                );
                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f10_switch_vault_with_dirty_tabs_save_fail_cancel_and_same_name() {
    run_on_gtk_test_thread(
        "l17b_f10_switch_vault_with_dirty_tabs_save_fail_cancel_and_same_name",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault-a");
            let vault_b = tmp.path().join("vault-b");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(vault_a.join("README.md"), "# Vault A\n\ninitial A\n").unwrap();
            std::fs::write(vault_b.join("README.md"), "# Vault B\n\nfresh B content\n").unwrap();

            let vault_a_cl = vault_a.clone();
            let vault_b_cl = vault_b.clone();
            TestWindowHarness::run_with_vault(&vault_a, move |h| {
                // 1. 保存成功 + 同名文件
                h.open_note_in_edit_mode("README.md");
                {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("README.md").unwrap();
                    let mut end = tab.edit_buffer.end_iter();
                    tab.edit_buffer.insert(&mut end, "SAVED_BEFORE_SWITCH\n");
                }
                pump_ms(40);
                h.win.inner.open_vault_path(vault_b_cl.clone());
                assert!(
                    pump_until(4000, || {
                        let st = h.win.inner.state.borrow();
                        st.scan_complete
                            && st.vault_root().as_deref()
                                == Some(vault_b_cl.to_string_lossy().as_ref())
                    }),
                    "保存成功后应切换到库 B"
                );
                assert_eq!(
                    h.win.inner.tab_view.n_pages(),
                    0,
                    "切库后不得残留旧库僵尸页"
                );
                assert!(
                    std::fs::read_to_string(vault_a_cl.join("README.md"))
                        .unwrap()
                        .contains("SAVED_BEFORE_SWITCH"),
                    "切库前脏页应自动落盘到库 A"
                );
                h.open_note_in_edit_mode("README.md");
                let b_text = {
                    let st = h.win.inner.state.borrow();
                    let b = &st.tabs.get("README.md").unwrap().edit_buffer;
                    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
                };
                assert!(
                    b_text.contains("fresh B content"),
                    "同名笔记应加载库 B 内容: {b_text}"
                );

                // 2. 保存失败（笔记与恢复检查点均不可写 -> DocumentPersistence::Unsaved）+ 取消切库 + 放弃切库
                #[cfg(unix)]
                if unsafe { libc::geteuid() } != 0 {
                    use std::os::unix::fs::PermissionsExt;
                    {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("README.md").unwrap();
                        let mut end = tab.edit_buffer.end_iter();
                        tab.edit_buffer.insert(&mut end, "UNSAVABLE_CHANGE\n");
                    }
                    pump_ms(40);
                    let orig_dir_perm = std::fs::metadata(&vault_b_cl).unwrap().permissions();
                    let orig_file_perm = std::fs::metadata(vault_b_cl.join("README.md"))
                        .unwrap()
                        .permissions();
                    let mut saved_cache_perms = Vec::new();
                    let mut stack = vec![h.cache_dir.clone()];
                    while let Some(dir) = stack.pop() {
                        if let Ok(meta) = std::fs::metadata(&dir) {
                            saved_cache_perms.push((dir.clone(), meta.permissions()));
                        }
                        if let Ok(entries) = std::fs::read_dir(&dir) {
                            for e in entries.flatten() {
                                if e.path().is_dir() {
                                    stack.push(e.path());
                                }
                            }
                        }
                    }
                    std::fs::set_permissions(
                        vault_b_cl.join("README.md"),
                        std::fs::Permissions::from_mode(0o444),
                    )
                    .unwrap();
                    std::fs::set_permissions(&vault_b_cl, std::fs::Permissions::from_mode(0o555))
                        .unwrap();
                    for (dir, _) in saved_cache_perms.iter().rev() {
                        let _ =
                            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555));
                    }

                    h.win.inner.open_vault_path(vault_a_cl.clone());
                    assert!(
                        pump_until(4000, || {
                            h.win
                                .inner
                                .state
                                .borrow()
                                .last_alert_dialog
                                .upgrade()
                                .is_some()
                        }),
                        "保存与恢复稿均失败时应弹出汇总未保存确认框"
                    );
                    let dlg = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .unwrap();
                    dlg.emit_by_name::<()>("response", &[&"cancel"]);
                    dlg.force_close();
                    pump_ms(80);
                    assert_eq!(
                        h.win.inner.state.borrow().vault_root().as_deref(),
                        Some(vault_b_cl.to_string_lossy().as_ref()),
                        "取消切库后应留在原库 B"
                    );
                    assert!(
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("README.md")
                            .unwrap()
                            .edit_view
                            .is_editable(),
                        "取消切库后旧页必须恢复可编辑态"
                    );

                    h.win.inner.open_vault_path(vault_a_cl.clone());
                    assert!(
                        pump_until(4000, || {
                            h.win
                                .inner
                                .state
                                .borrow()
                                .last_alert_dialog
                                .upgrade()
                                .is_some()
                        }),
                        "第二次保存失败应再次弹出确认框"
                    );
                    let dlg2 = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .unwrap();
                    dlg2.emit_by_name::<()>("response", &[&"discard"]);
                    dlg2.force_close();
                    assert!(
                        pump_until(4000, || {
                            let st = h.win.inner.state.borrow();
                            st.scan_complete
                                && st.vault_root().as_deref()
                                    == Some(vault_a_cl.to_string_lossy().as_ref())
                        }),
                        "选放弃后应成功切回库 A"
                    );
                    assert_eq!(h.win.inner.tab_view.n_pages(), 0);

                    for (dir, perm) in saved_cache_perms {
                        let _ = std::fs::set_permissions(dir, perm);
                    }
                    std::fs::set_permissions(&vault_b_cl, orig_dir_perm).unwrap();
                    std::fs::set_permissions(vault_b_cl.join("README.md"), orig_file_perm).unwrap();
                }

                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f15_find_open_flushes_inline_draft_before_search() {
    run_on_gtk_test_thread(
        "l17b_f15_find_open_flushes_inline_draft_before_search",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let md = "# Find\n\n| A | B |\n| --- | --- |\n| old | 1 |\n";
            std::fs::write(vault.join("find.md"), md).unwrap();

            TestWindowHarness::run_with_vault(&vault, |h| {
                h.open_note_in_edit_mode("find.md");
                wait_inline_table_ready(&h.win, "find.md");
                let blocks = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("find.md")
                    .unwrap()
                    .live_preview_blocks
                    .clone();
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                pump_ms(30);
                blocks
                    .active_table_text_view()
                    .unwrap()
                    .buffer()
                    .set_text("L17B_FIND_INLINE_NEEDLE");

                h.win.inner.find_open(false);
                assert!(!blocks.is_inline_editing());
                let txt = {
                    let st = h.win.inner.state.borrow();
                    let b = &st.tabs.get("find.md").unwrap().edit_buffer;
                    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
                };
                assert!(txt.contains("L17B_FIND_INLINE_NEEDLE"));
                h.cleanup();
            });
        },
    );
}
