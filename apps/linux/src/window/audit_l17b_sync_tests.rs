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

#[test]
fn l18_f15_findbar_open_replace_and_replace_all_flush_table_and_code_drafts() {
    run_on_gtk_test_thread(
        "l18_f15_findbar_open_replace_and_replace_all_flush_table_and_code_drafts",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let note = concat!(
                "# F15 FindBar Inline Flush\n\n",
                "| ColA | ColB |\n",
                "| --- | --- |\n",
                "| cell_init | b1 |\n\n",
                "```rust\n",
                "let code_init = 1;\n",
                "```\n\n",
                "tail paragraph\n",
            );
            std::fs::write(vault.join("f15.md"), note).unwrap();

            TestWindowHarness::run_with_vault(&vault, |h| {
                h.open_note_in_edit_mode("f15.md");
                let (find, blocks, edit_buf) = {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("f15.md").unwrap();
                    (
                        tab.find.clone(),
                        tab.live_preview_blocks.clone(),
                        tab.edit_buffer.clone(),
                    )
                };
                assert!(
                    pump_until(4000, || blocks.debug_snapshots().len() >= 2),
                    "表格与代码块卡片应已挂载"
                );

                // 1. FindBar 已打开 -> 进入表格原位编辑并输入草稿 -> 直接 Replace 同步冲刷并参与替换
                h.win.inner.find_open(true);
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                assert!(blocks.is_table_editing());
                let tv_tbl = blocks.active_table_text_view().expect("table cell tv");
                tv_tbl.buffer().set_text("DRAFT_TBL_TOK");
                find.set_query("DRAFT_TBL_TOK");
                // set_query 已同步冲刷草稿，但再测试一次直接编辑后不调 set_query 直接触发 Replace：
                assert!(
                    edit_buf
                        .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                        .contains("DRAFT_TBL_TOK"),
                    "打开查询前应已同步冲刷表格草稿"
                );

                // 重新进入表格修改为新草稿，直接设置 replacement 并调用 replace_current
                assert!(pump_until(3000, || !blocks.debug_snapshots().is_empty()));
                assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
                let tv_tbl2 = blocks.active_table_text_view().expect("table cell tv 2");
                tv_tbl2.buffer().set_text("DRAFT_TBL_TOK");
                find.set_replacement("REPLACED_TBL_OK");
                find.replace_current();
                assert!(
                    !blocks.is_inline_editing(),
                    "Replace 触发 on_before_mutate 后原位表格编辑应已收起"
                );
                let after_tbl = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                    .to_string();
                assert!(
                    after_tbl.contains("REPLACED_TBL_OK") && !after_tbl.contains("DRAFT_TBL_TOK"),
                    "表格草稿必须被同步冲刷并参与 Replace: {after_tbl}"
                );

                // 2. FindBar 保持打开 -> 进入代码块原位编辑写入双份草稿 -> 直接 Replace All 同步冲刷并全量替换
                assert!(
                    pump_until(4000, || blocks.activate_code_block_by_index(0, None)),
                    "应可进入代码块原位编辑"
                );
                assert!(blocks.is_code_editing());
                let tv_code = blocks.active_code_text_view().expect("code tv");
                tv_code
                    .buffer()
                    .set_text("let a = DRAFT_CODE_TOK;\nlet b = DRAFT_CODE_TOK;");
                // 直接修改查询与替换文本并调用 replace_all，不经失焦 idle
                find.set_query("DRAFT_CODE_TOK");
                assert!(
                    edit_buf
                        .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                        .matches("DRAFT_CODE_TOK")
                        .count()
                        == 2
                );
                assert!(pump_until(4000, || {
                    blocks.activate_code_block_by_index(0, None)
                }));
                let tv_code2 = blocks.active_code_text_view().expect("code tv 2");
                tv_code2
                    .buffer()
                    .set_text("let a = DRAFT_CODE_TOK;\nlet b = DRAFT_CODE_TOK;\nlet c = DRAFT_CODE_TOK;");
                find.set_replacement("REPLACED_CODE_OK");
                find.replace_all();
                assert!(
                    !blocks.is_inline_editing(),
                    "Replace All 触发 on_before_mutate 后代码块原位编辑应已收起"
                );
                let after_code = edit_buf
                    .text(&edit_buf.start_iter(), &edit_buf.end_iter(), true)
                    .to_string();
                assert_eq!(
                    after_code.matches("REPLACED_CODE_OK").count(),
                    3,
                    "代码块 3 处最新草稿必须全部冲刷并参与 Replace All: {after_code}"
                );
                assert!(!after_code.contains("DRAFT_CODE_TOK"));

                // 3. 校验 FindBar 接线后 teardown 零强引用环
                let weak_blocks = blocks.downgrade_probe();
                drop(find);
                drop(blocks);
                drop(edit_buf);
                h.cleanup();
                assert_eq!(
                    weak_blocks.strong_count(),
                    0,
                    "FindBar on_before_mutate 接线严禁引入强引用环"
                );
                eprintln!(
                    "PASS [non-skipped]: l18_f15_findbar_open_replace_and_replace_all_flush_table_and_code_drafts"
                );
            });
        },
    );
}

#[test]
fn l18_f40_perform_trash_removes_unopened_note_and_directory_from_search_index() {
    run_on_gtk_test_thread(
        "l18_f40_perform_trash_removes_unopened_note_and_directory_from_search_index",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            let folder = vault.join("trash_dir");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(vault.join("keep.md"), "# Keep\n\nL18_KEEP_TOKEN\n").unwrap();
            std::fs::write(
                vault.join("unopened_solo.md"),
                "# Solo\n\nL18_TRASH_SOLO_TOKEN\n",
            )
            .unwrap();
            std::fs::write(folder.join("a.md"), "# A\n\nL18_TRASH_DIR_TOKEN_A\n").unwrap();
            std::fs::write(folder.join("b.md"), "# B\n\nL18_TRASH_DIR_TOKEN_B\n").unwrap();

            let xdg_data = tmp.path().join("xdg-data");
            std::fs::create_dir_all(&xdg_data).unwrap();
            // 指向临时 XDG_DATA_HOME，避免污染宿主回收站（仅单线程测试下设置）
            let prev_xdg = std::env::var_os("XDG_DATA_HOME");
            unsafe {
                std::env::set_var("XDG_DATA_HOME", &xdg_data);
            }

            TestWindowHarness::run_with_vault(&vault, |h| {
                let handle = h.win.inner.state.borrow().vault_handle().unwrap();
                let search_hits = |q: &str| {
                    handle.search(q.into(), 10, hortus_ffi::SearchCancellation::new())
                };
                assert!(
                    !search_hits("L18_TRASH_SOLO_TOKEN").is_empty(),
                    "删除前未打开笔记应位于搜索索引中"
                );
                assert!(
                    !search_hits("L18_TRASH_DIR_TOKEN_A").is_empty(),
                    "删除前目录内笔记 A 应位于搜索索引中"
                );
                assert!(
                    !search_hits("L18_TRASH_DIR_TOKEN_B").is_empty(),
                    "删除前目录内笔记 B 应位于搜索索引中"
                );

                // 1. 删除未打开的单篇笔记 -> 搜索索引立刻清除
                h.win.inner.perform_trash("unopened_solo.md", false);
                assert!(
                    pump_until(4000, || !h.win.inner.state.borrow().files_busy),
                    "单文件移入回收站应完成"
                );
                assert!(
                    search_hits("L18_TRASH_SOLO_TOKEN").is_empty(),
                    "F40：移入回收站的未打开笔记必须从搜索索引移除"
                );

                // 2. 删除含多篇未打开笔记的整目录 -> 搜索索引全部清除
                h.win.inner.perform_trash("trash_dir", true);
                assert!(
                    pump_until(4000, || !h.win.inner.state.borrow().files_busy),
                    "目录移入回收站应完成"
                );
                assert!(
                    search_hits("L18_TRASH_DIR_TOKEN_A").is_empty()
                        && search_hits("L18_TRASH_DIR_TOKEN_B").is_empty(),
                    "F40：移入回收站的整目录内全部笔记必须从搜索索引移除"
                );
                assert!(
                    !search_hits("L18_KEEP_TOKEN").is_empty(),
                    "未删除笔记应保留在搜索索引中"
                );

                h.cleanup();
                eprintln!(
                    "PASS [non-skipped]: l18_f40_perform_trash_removes_unopened_note_and_directory_from_search_index"
                );
            });

            match prev_xdg {
                Some(v) => unsafe { std::env::set_var("XDG_DATA_HOME", v) },
                None => unsafe { std::env::remove_var("XDG_DATA_HOME") },
            }
        },
    );
}
