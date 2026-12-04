// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 热重载/回滚/文件操作原位草稿保护、阅读保锚与定时器清理专项回归测试（F08/F24/F29/F31）。

use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::window::audit_l17b_lifecycle_tests::{
    TestWindowHarness, pump_ms, pump_until, wait_inline_table_ready,
};
use crate::window::mode_anchor::EditAnchorGuard;
use crate::window::reading_layout::ReadingScrollTarget;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::DocumentIssue;
use std::rc::Rc;
use std::time::Duration;

#[test]
fn l17b_f08_external_reload_rollback_rename_and_trash_protect_inline_draft() {
    run_on_gtk_test_thread(
        "l17b_f08_external_reload_rollback_rename_and_trash_protect_inline_draft",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let md = "# Sync\n\n| K | V |\n| --- | --- |\n| init | 1 |\n\nBottom.\n";
            std::fs::write(vault.join("sync.md"), md).unwrap();
            std::fs::write(vault.join("ren.md"), md).unwrap();
            std::fs::write(vault.join("del.md"), md).unwrap();

            let vault_cl = vault.clone();
            TestWindowHarness::run_with_vault(&vault, move |h| {
                // 1. 外部热重载：活跃原位草稿遇外部磁盘改写 -> 冲刷后触发冲突，绝不静默丢稿
                h.open_note_in_edit_mode("sync.md");
                wait_inline_table_ready(&h.win, "sync.md");
                let blocks = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("sync.md")
                    .unwrap()
                    .live_preview_blocks
                    .clone();
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                pump_ms(30);
                blocks
                    .active_table_text_view()
                    .unwrap()
                    .buffer()
                    .set_text("INLINE_RELOAD_KEEP");
                std::fs::write(
                    vault_cl.join("sync.md"),
                    "# Sync\n\n| K | V |\n| --- | --- |\n| init | 1 |\n\nExternal edit!\n",
                )
                .unwrap();
                h.win.inner.refresh_document_tab("sync.md");
                assert!(
                    pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("sync.md")
                            .is_some_and(|t| {
                                t.edit_state.borrow().issue == Some(DocumentIssue::Conflict)
                            })
                    }),
                    "活跃原位草稿遇外部改写必须进入 Conflict 而非静默覆盖"
                );
                let buf_txt = {
                    let st = h.win.inner.state.borrow();
                    let b = &st.tabs.get("sync.md").unwrap().edit_buffer;
                    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
                };
                assert!(buf_txt.contains("INLINE_RELOAD_KEEP"));

                // 2. Agent 回滚删除文件：存在活跃原位草稿时 sync_paths_with_disk(true) 绝不静默强关标签
                h.open_note_in_edit_mode("del.md");
                wait_inline_table_ready(&h.win, "del.md");
                let del_blk = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("del.md")
                    .unwrap()
                    .live_preview_blocks
                    .clone();
                assert!(del_blk.activate_table_cell_by_table_index(0, 1, 0));
                pump_ms(30);
                del_blk
                    .active_table_text_view()
                    .unwrap()
                    .buffer()
                    .set_text("INLINE_DEL_KEEP");
                std::fs::remove_file(vault_cl.join("del.md")).unwrap();
                h.win
                    .inner
                    .sync_paths_with_disk(&["del.md".to_string()], true);
                pump_ms(200);
                assert!(
                    h.win.inner.state.borrow().tabs.contains_key("del.md"),
                    "含活跃原位草稿的文件被回滚删除时不得静默关闭标签"
                );

                // 3. 重命名：perform_rename 入口先冲刷原位草稿并落盘到重命名后的文件
                h.open_note_in_edit_mode("ren.md");
                wait_inline_table_ready(&h.win, "ren.md");
                let ren_blk = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("ren.md")
                    .unwrap()
                    .live_preview_blocks
                    .clone();
                assert!(ren_blk.activate_table_cell_by_table_index(0, 1, 0));
                pump_ms(30);
                ren_blk
                    .active_table_text_view()
                    .unwrap()
                    .buffer()
                    .set_text("INLINE_RENAME_SAVED");
                h.win
                    .inner
                    .perform_rename("ren.md", "ren_after.md", false, false);
                assert!(
                    pump_until(4000, || {
                        !h.win.inner.state.borrow().files_busy
                            && h.win.inner.state.borrow().tabs.contains_key("ren_after.md")
                    }),
                    "重命名应成功并迁移标签"
                );
                let renamed_disk = std::fs::read_to_string(vault_cl.join("ren_after.md")).unwrap();
                assert!(
                    renamed_disk.contains("INLINE_RENAME_SAVED"),
                    "重命名前原位草稿必须已保存至磁盘: {renamed_disk}"
                );

                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f24_theme_refresh_preserves_reading_scroll_and_manual_scroll_cancels_restore() {
    run_on_gtk_test_thread(
        "l17b_f24_theme_refresh_preserves_reading_scroll_and_manual_scroll_cancels_restore",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let mut long_md = String::from("# Long Reading Note\n\n");
            for i in 1..=35 {
                long_md.push_str(&format!(
                    "## Heading {i}\n\nParagraph {i} contains enough prose text to span multiple viewport heights in reading mode.\n\n"
                ));
            }
            std::fs::write(vault.join("long.md"), &long_md).unwrap();

            TestWindowHarness::run_with_vault(&vault, |h| {
                h.win.inner.open_note_at("long.md", None);
                assert!(
                    pump_until(4000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .and_then(|t| t.reading.as_ref())
                            .is_some_and(|r| r.scrolled.vadjustment().upper() > 1200.0)
                    }),
                    "long reading note should lay out with tall scroll upper"
                );

                let adj = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("long.md")
                    .unwrap()
                    .reading_scrolled
                    .vadjustment();
                adj.set_value(520.0);
                pump_ms(60);
                assert!(adj.value() >= 450.0);

                h.win.inner.refresh_all_reading_tabs();
                pump_ms(450);
                assert!(
                    adj.value() >= 300.0,
                    "切换主题刷新阅读态不应丢滚动位置回顶: value={}",
                    adj.value()
                );

                let (tab_id, open_gen, surface_id, token_before) = {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("long.md").unwrap();
                    let r = tab.reading.as_ref().unwrap();
                    (
                        tab.tab_id,
                        st.vault_open_gen,
                        r.surface_id(),
                        r.scroll_token(),
                    )
                };
                crate::window::outline::schedule_reading_scroll_restore(
                    Rc::downgrade(&h.win.inner),
                    tab_id,
                    open_gen,
                    surface_id,
                    ReadingScrollTarget::Fraction(0.05),
                    token_before,
                    0.0,
                    0,
                    10,
                );
                adj.set_value(780.0);
                pump_ms(320);
                assert!(
                    (adj.value() - 780.0).abs() <= 20.0,
                    "用户手动滚动后延迟保锚不得抢回滚动条: got {}",
                    adj.value()
                );

                let token2 = h
                    .win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("long.md")
                    .unwrap()
                    .reading
                    .as_ref()
                    .unwrap()
                    .scroll_token();
                crate::window::outline::schedule_reading_scroll_restore(
                    Rc::downgrade(&h.win.inner),
                    tab_id,
                    open_gen,
                    surface_id,
                    ReadingScrollTarget::Fraction(0.0),
                    token2,
                    0.0,
                    0,
                    10,
                );
                h.win.inner.switch_edit_mode();
                pump_ms(320);
                assert!(
                    adj.value() >= 600.0,
                    "已切入编辑态时延迟保锚不得改写隐藏阅读面滚动位置: got {}",
                    adj.value()
                );

                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f29_rename_trims_name_and_guards_vault_switch_race() {
    run_on_gtk_test_thread(
        "l17b_f29_rename_trims_name_and_guards_vault_switch_race",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault-a");
            let vault_b = tmp.path().join("vault-b");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(vault_a.join("orig.md"), "# Orig\n\ncontent\n").unwrap();
            std::fs::write(vault_a.join("race.md"), "# Race A\n").unwrap();
            std::fs::write(vault_b.join("race.md"), "# Race B\n").unwrap();

            let vault_a_cl = vault_a.clone();
            TestWindowHarness::run_with_vault(&vault_a, move |h| {
                h.open_note_in_edit_mode("orig.md");

                h.win
                    .inner
                    .perform_rename("orig.md", "  trimmed.md  ", false, false);
                assert!(
                    pump_until(4000, || {
                        !h.win.inner.state.borrow().files_busy
                            && h.win.inner.state.borrow().tabs.contains_key("trimmed.md")
                    }),
                    "带空格重命名应迁移到 trimmed.md"
                );
                assert!(vault_a_cl.join("trimmed.md").exists());
                assert!(
                    !h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .contains_key("  trimmed.md  ")
                );
                pump_ms(200);
                assert_ne!(
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("trimmed.md")
                        .unwrap()
                        .edit_state
                        .borrow()
                        .issue,
                    Some(DocumentIssue::Missing),
                    "重命名后会话路径应与磁盘一致，不得报 Missing"
                );

                h.open_note_in_edit_mode("race.md");
                h.win
                    .inner
                    .perform_rename("race.md", "race_moved.md", false, false);
                h.win.inner.state.borrow_mut().vault_open_gen += 1;
                assert!(
                    pump_until(4000, || !h.win.inner.state.borrow().files_busy),
                    "files_busy 必须复位"
                );
                assert!(
                    h.win.inner.state.borrow().tabs.contains_key("race.md")
                        && !h
                            .win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .contains_key("race_moved.md"),
                    "切库代次变化后旧库重命名回包不得改写当前窗口标签"
                );

                h.cleanup();
            });
        },
    );
}

#[test]
fn l17b_f31_teardown_and_edit_anchor_guard_drop_cancel_timer() {
    run_on_gtk_test_thread(
        "l17b_f31_teardown_and_edit_anchor_guard_drop_cancel_timer",
        || {
            let guard = EditAnchorGuard::new();
            let fired = Rc::new(std::cell::Cell::new(false));
            let fired_cb = Rc::clone(&fired);
            let src = glib::timeout_add_local_once(Duration::from_millis(40), move || {
                fired_cb.set(true);
            });
            guard.set_test_settle_source(src);
            drop(guard);
            pump_ms(100);
            assert!(
                !fired.get(),
                "EditAnchorGuard Drop 必须自动取消未触发的定时器"
            );

            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("t.md"), "# T\n\nhello\n").unwrap();
            TestWindowHarness::run_with_vault(&vault, |h| {
                h.open_note_in_edit_mode("t.md");
                let fired2 = Rc::new(std::cell::Cell::new(false));
                let fired2_cb = Rc::clone(&fired2);
                {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("t.md").unwrap();
                    let src2 = glib::timeout_add_local_once(Duration::from_millis(40), move || {
                        fired2_cb.set(true);
                    });
                    tab.mode_anchor.set_test_settle_source(src2);
                }
                h.win.inner.teardown();
                h.win.inner.window.destroy();
                pump_ms(100);
                assert!(
                    !fired2.get(),
                    "WindowInner::teardown 必须取消 tab.mode_anchor 挂起定时器"
                );
            });
        },
    );
}
