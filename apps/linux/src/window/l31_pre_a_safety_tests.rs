// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L31-PRE-A 组 1 数据安全与关闭闸门回归测试（F-01、F-02、F-03、F-04、F-07、F-08、F-11、F-27）。

use crate::core::{CliOptions, FileKind};
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::{AppServices, VaultRenameEvent};
use crate::window::HortusWindow;
use crate::window::open_router::route_open_targets;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, WorkspaceCore};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct AppQuitGuard(adw::Application);

impl Drop for AppQuitGuard {
    fn drop(&mut self) {
        let app = self.0.clone();
        glib::idle_add_local_once(move || {
            for w in app.windows() {
                w.close();
            }
            app.quit();
        });
    }
}

async fn wait_until(timeout_ms: u64, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        glib::timeout_future(Duration::from_millis(15)).await;
    }
    pred()
}

fn make_test_services(tmp: &tempfile::TempDir) -> Arc<AppServices> {
    let cfg = tmp.path().join("cfg");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::create_dir_all(&cache).unwrap();
    let core = WorkspaceCore::in_directories(
        cfg.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
    )
    .unwrap();
    AppServices::init_for_test(core)
}

#[test]
fn f01_cross_type_rename_with_preedit_and_standalone_symlink_reload_zero_panic() {
    run_on_gtk_test_thread(
        "f01_cross_type_rename_with_preedit_and_standalone_symlink_reload_zero_panic",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("reenter.md"), "# Hello\n\nBody text\n").unwrap();

            // 单文件 symlink 跨类型重载样本
            let target_md = tmp.path().join("sym-a.md");
            let target_txt = tmp.path().join("sym-b.txt");
            let link_path = tmp.path().join("live-link.md");
            std::fs::write(&target_md, "# Sym MD\n").unwrap();
            std::fs::write(&target_txt, "plain text target\n").unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target_md, &link_path).unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF01")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let vault_act = vault.clone();
            let link_act = link_path.clone();
            let target_txt_act = target_txt.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                win.present();
                let inner = Rc::clone(&win.inner);
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let svcs_done = Arc::clone(&svcs_act);
                let link_done = link_act.clone();
                let target_txt_done = target_txt_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(wait_until(6000, || inner.state.borrow().scan_complete).await);
                    inner.open_note_at("reenter.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("reenter.md")
                                .is_some_and(|t| t.source_loaded && t.reading_loaded)
                        })
                        .await
                    );

                    // 切到实时预览编辑态并注入活跃 IME 预编辑，然后跨类型改名为 .txt，绝不可触发 RefCell 重入 panic
                    inner.switch_edit_mode();
                    {
                        let st = inner.state.borrow();
                        let tab = st.tabs.get("reenter.md").unwrap();
                        assert!(tab.editing && tab.live_preview.is_enabled());
                        tab.edit_view
                            .emit_by_name::<()>("preedit-changed", &[&"zhongwen"]);
                        assert!(tab.live_preview.is_preedit_active());
                    }

                    // 模拟兄弟窗广播迁移与本窗跨类型重命名
                    inner.migrate_renamed_tabs(&[VaultRenameEvent {
                        old_path: "reenter.md".into(),
                        new_path: "reenter.txt".into(),
                        is_dir: false,
                    }]);
                    {
                        let st = inner.state.borrow();
                        let tab = st.tabs.get("reenter.txt").expect("renamed tab must exist");
                        assert_eq!(tab.file_kind, FileKind::PlainText);
                        assert!(!tab.live_preview.is_enabled());
                        assert!(!tab.live_preview.is_preedit_active());
                    }

                    // 路径二：单文件 symlink 目标从 .md 切换为 .txt 并外部重载（含预编辑），零 BorrowError
                    #[cfg(unix)]
                    {
                        let report = route_open_targets(
                            &app_done,
                            std::slice::from_ref(&link_done),
                            Some(Arc::clone(&svcs_done)),
                            &CliOptions::default(),
                        );
                        assert_eq!(report.opened_windows.len(), 1);
                        let sa_win = Rc::clone(&report.opened_windows[0].inner);
                        let sa_key = link_done.to_string_lossy().into_owned();
                        assert!(
                            wait_until(6000, || {
                                sa_win
                                    .state
                                    .borrow()
                                    .tabs
                                    .get(&sa_key)
                                    .is_some_and(|t| t.source_loaded && t.reading_loaded)
                            })
                            .await
                        );
                        {
                            let st = sa_win.state.borrow();
                            let tab = st.tabs.get(&sa_key).unwrap();
                            tab.edit_view
                                .emit_by_name::<()>("preedit-changed", &[&"pinyin"]);
                            assert!(tab.live_preview.is_preedit_active());
                        }
                        std::fs::remove_file(&link_done).unwrap();
                        std::os::unix::fs::symlink(&target_txt_done, &link_done).unwrap();
                        sa_win.refresh_document_tab(&sa_key);
                        {
                            let st = sa_win.state.borrow();
                            let tab = st.tabs.get(&sa_key).unwrap();
                            assert!(
                                tab.live_preview.is_preedit_active(),
                                "active IME preedit must not be interrupted by a deferred reload"
                            );
                            assert!(tab.edit_state.borrow().pending_reload_after_preedit);
                            assert!(
                                !tab.edit_state.borrow().text.contains("plain text target"),
                                "deferred reload must not overwrite the buffer during active preedit"
                            );
                        }
                        let _ = wait_until(150, || false).await;
                        {
                            let st = sa_win.state.borrow();
                            let tab = st.tabs.get(&sa_key).unwrap();
                            assert!(tab.live_preview.is_preedit_active());
                            assert!(!tab.edit_state.borrow().text.contains("plain text target"));
                        }
                        {
                            let st = sa_win.state.borrow();
                            let tab = st.tabs.get(&sa_key).unwrap();
                            tab.edit_view
                                .emit_by_name::<()>("preedit-changed", &[&""]);
                            assert!(!tab.live_preview.is_preedit_active());
                        }
                        assert!(
                            wait_until(4000, || {
                                sa_win
                                    .state
                                    .borrow()
                                    .tabs
                                    .get(&sa_key)
                                    .is_some_and(|t| t.text.contains("plain text target"))
                            })
                            .await
                        );
                        {
                            let st = sa_win.state.borrow();
                            let tab = st.tabs.get(&sa_key).unwrap();
                            assert!(tab.text.contains("plain text target"));
                            assert!(!tab.edit_state.borrow().pending_reload_after_preedit);
                        }
                        sa_win.state.borrow_mut().close_approved = true;
                        sa_win.window.close();
                    }

                    *passed_done.borrow_mut() = true;
                    inner.state.borrow_mut().close_approved = true;
                    inner.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f02_trash_locks_editor_and_preserves_concurrent_edits_without_force_close() {
    run_on_gtk_test_thread(
        "f02_trash_locks_editor_and_preserves_concurrent_edits_without_force_close",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("trash-me.md"), "initial body\n").unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF02")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let vault_act = vault.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                win.present();
                let inner = Rc::clone(&win.inner);
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(wait_until(6000, || inner.state.borrow().scan_complete).await);
                    inner.open_note_at("trash-me.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("trash-me.md")
                                .is_some_and(|t| t.source_loaded && t.reading_loaded)
                        })
                        .await
                    );
                    inner.switch_edit_mode();

                    // 发起移入回收站后，编辑器必须在后台阶段立刻冻结锁定并禁止新打开同路径
                    inner.perform_trash("trash-me.md", false);
                    let (locked_immediately, frozen_immediately, files_busy) = {
                        let st = inner.state.borrow();
                        let tab = st.tabs.get("trash-me.md").unwrap();
                        (
                            !tab.edit_view.is_editable()
                                && tab.edit_state.borrow().file_op_locked
                                && tab.edit_state.borrow().is_edit_locked(),
                            st.is_path_frozen_for_file_op("trash-me.md"),
                            st.files_busy,
                        )
                    };
                    assert!(
                        locked_immediately && frozen_immediately && files_busy,
                        "perform_trash must immediately freeze and lock affected editor before spawn_blocking completes"
                    );

                    // 模拟极端竞态：若后台期间 edit_seq/dirty 发生新变化，完成端必须拒绝 force_close 保留新输入
                    {
                        let st = inner.state.borrow();
                        let tab = st.tabs.get("trash-me.md").unwrap();
                        let mut edit = tab.edit_state.borrow_mut();
                        edit.edit_seq += 1;
                        edit.dirty = true;
                        edit.text.push_str("\nnew unsaved line");
                    }

                    assert!(wait_until(6000, || !inner.state.borrow().files_busy).await);
                    assert!(
                        inner.state.borrow().tabs.contains_key("trash-me.md"),
                        "tab with concurrent edit_seq/dirty change must NOT be force-closed after trash"
                    );
                    assert!(
                        !inner
                            .state
                            .borrow()
                            .tabs
                            .get("trash-me.md")
                            .unwrap()
                            .edit_state
                            .borrow()
                            .file_op_locked,
                        "file_op_locked must be released after trash completes"
                    );

                    *passed_done.borrow_mut() = true;
                    inner.state.borrow_mut().close_approved = true;
                    inner.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f03_rename_blocked_by_open_dirty_missing_tab_and_unknown_page_refused() {
    run_on_gtk_test_thread(
        "f03_rename_blocked_by_open_dirty_missing_tab_and_unknown_page_refused",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("A.md"), "alpha\n").unwrap();
            std::fs::write(vault.join("B.md"), "beta\n").unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF03")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let vault_act = vault.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                win.present();
                let inner = Rc::clone(&win.inner);
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let vault_done = vault_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(wait_until(6000, || inner.state.borrow().scan_complete).await);
                    inner.open_note_at("A.md", None);
                    inner.open_note_at("B.md", None);
                    assert!(
                        wait_until(6000, || {
                            let st = inner.state.borrow();
                            st.tabs.get("A.md").is_some_and(|t| t.source_loaded)
                                && st.tabs.get("B.md").is_some_and(|t| t.source_loaded)
                        })
                        .await
                    );

                    // 删除磁盘上的 B.md，保留打开的脏 Missing 页 B.md
                    let b_tab_id = inner.state.borrow().tabs.get("B.md").unwrap().tab_id;
                    std::fs::remove_file(vault_done.join("B.md")).unwrap();
                    {
                        let st = inner.state.borrow();
                        let b_tab = st.tabs.get("B.md").unwrap();
                        let mut edit = b_tab.edit_state.borrow_mut();
                        edit.issue = Some(DocumentIssue::Missing);
                        edit.dirty = true;
                        edit.text.push_str("unsaved beta edit");
                    }

                    // 尝试把 A.md 改名为 B.md：必须被阻止且不覆写 st.tabs["B.md"]
                    inner.perform_rename("A.md", "B.md", false, false);
                    glib::timeout_future(Duration::from_millis(60)).await;
                    {
                        let st = inner.state.borrow();
                        assert!(st.tabs.contains_key("A.md"), "A.md must remain intact");
                        assert_eq!(
                            st.tabs.get("B.md").map(|t| t.tab_id),
                            Some(b_tab_id),
                            "dirty Missing tab B.md must NOT be overwritten"
                        );
                        assert!(vault_done.join("A.md").is_file(), "A.md must stay on disk");
                        assert!(st.last_alert.as_deref().is_some_and(
                            |m| m == crate::i18n::tr(crate::i18n::Key::ToastRenameTargetOpen)
                        ));
                    }

                    // save_notice.rs 关闭未登记的未知 TabPage 时拒绝无条件放行
                    let orphan_child = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                    let orphan_page = inner.tab_view.append(&orphan_child);
                    let count_before = inner.tab_view.n_pages();
                    inner.tab_view.close_page(&orphan_page);
                    glib::timeout_future(Duration::from_millis(60)).await;
                    assert_eq!(
                        inner.tab_view.n_pages(),
                        count_before,
                        "untracked orphan page must NOT be blindly closed"
                    );

                    *passed_done.borrow_mut() = true;
                    inner.state.borrow_mut().close_approved = true;
                    inner.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f04_f08_loading_placeholder_inherits_close_lock_single_close_unwedged_and_standalone_deferred_close()
 {
    run_on_gtk_test_thread(
        "f04_f08_loading_placeholder_inherits_close_lock_single_close_unwedged_and_standalone_deferred_close",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("a.md"), "alpha\n").unwrap();
            std::fs::write(vault.join("b.md"), "beta\n").unwrap();
            let standalone_file = tmp.path().join("solo.md");
            std::fs::write(&standalone_file, "solo content\n").unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF04F08")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let vault_act = vault.clone();
            let solo_act = standalone_file.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                win.present();
                let inner = Rc::clone(&win.inner);
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let svcs_done = Arc::clone(&svcs_act);
                let solo_done = solo_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(wait_until(6000, || inner.state.borrow().scan_complete).await);
                    inner.open_note_at("a.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("a.md")
                                .is_some_and(|t| t.source_loaded)
                        })
                        .await
                    );

                    // F-04：在 b.md 尚处于加载中占位态（session.is_none()）时收集关闭快照，必须包含 b.md 且装载完成后继承锁
                    inner.open_note_at("b.md", None);
                    let (_gen, snaps) = inner.collect_close_tab_snapshots_for(|_| true);
                    assert!(
                        snaps.len() == 2,
                        "close gate snapshot must include loading placeholder tab b.md, got {}",
                        snaps.len()
                    );
                    {
                        let mut st = inner.state.borrow_mut();
                        st.window_close_inflight = true;
                        st.close_gate_blocks_new_tabs = true;
                        for tab in st.tabs.values() {
                            tab.edit_state.borrow_mut().close_inflight = true;
                        }
                    }
                    // 等 b.md 异步装载完成：必须继承 close_inflight 且保持不可编辑
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("b.md")
                                .is_some_and(|t| t.source_loaded && t.session.is_some())
                        })
                        .await
                    );
                    {
                        let st = inner.state.borrow();
                        let b_tab = st.tabs.get("b.md").unwrap();
                        assert!(
                            b_tab.edit_state.borrow().close_inflight
                                && !b_tab.edit_view.is_editable(),
                            "loaded placeholder tab must inherit close freeze lock"
                        );
                    }

                    // F-08：批关/窗口关闭闸门活跃时触发单页关闭，必须显式 close_page_finish(false) 避免 AdwTabPage 卡死
                    let a_page = inner.state.borrow().tabs.get("a.md").unwrap().page.clone();
                    inner.tab_view.close_page(&a_page);
                    glib::timeout_future(Duration::from_millis(50)).await;
                    assert!(inner.state.borrow().tabs.contains_key("a.md"));

                    // 取消批量闸门后，a.md 的 AdwTabPage 必须仍可正常再关闭（绝未卡死）
                    inner.unlock_tabs_after_window_close();
                    inner.tab_view.close_page(&a_page);
                    assert!(
                        wait_until(3000, || !inner.state.borrow().tabs.contains_key("a.md")).await,
                        "AdwTabPage must NOT be wedged after single-tab close collided with batch gate"
                    );

                    // F-08 窗口关闭入口检查单页 save_inflight：有活跃保存时拒绝重入返回 Stop
                    {
                        let st = inner.state.borrow();
                        let b_tab = st.tabs.get("b.md").unwrap();
                        b_tab.edit_state.borrow_mut().save_inflight = true;
                    }
                    assert_eq!(inner.handle_window_close(), glib::Propagation::Stop);
                    {
                        let st = inner.state.borrow();
                        let b_tab = st.tabs.get("b.md").unwrap();
                        b_tab.edit_state.borrow_mut().save_inflight = false;
                    }

                    // F-08 单文件「打开所在文件夹」拒绝保存/走延迟关闭后正常关闭单文件窗口
                    let report = route_open_targets(
                        &app_done,
                        std::slice::from_ref(&solo_done),
                        Some(Arc::clone(&svcs_done)),
                        &CliOptions::default(),
                    );
                    assert_eq!(report.opened_windows.len(), 1);
                    let sa_win = Rc::clone(&report.opened_windows[0].inner);
                    let sa_key = solo_done.to_string_lossy().into_owned();
                    assert!(
                        wait_until(6000, || {
                            sa_win
                                .state
                                .borrow()
                                .tabs
                                .get(&sa_key)
                                .is_some_and(|t| t.source_loaded)
                        })
                        .await
                    );
                    assert!(sa_win.finish_open_containing_folder());
                    assert!(
                        wait_until(4000, || sa_win.state.borrow().disposing).await,
                        "standalone window must close cleanly via deferred idle after OpenContainingFolder"
                    );

                    // 清理打开的所在文件夹窗口与主测试窗
                    for w in app_done.windows() {
                        w.close();
                    }
                    *passed_done.borrow_mut() = true;
                    inner.state.borrow_mut().close_approved = true;
                    inner.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f07_f11_f27_sibling_dir_rename_source_readonly_flush_and_md_to_txt_resets_source_mode() {
    run_on_gtk_test_thread(
        "f07_f11_f27_sibling_dir_rename_source_readonly_flush_and_md_to_txt_resets_source_mode",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(vault.join("sub")).unwrap();
            std::fs::write(vault.join("sub/only_b.md"), "# Only B\n").unwrap();
            std::fs::write(vault.join("src_note.md"), "# Source Note\n").unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF07F11F27")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let vault_act = vault.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let win_a = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                let win_b = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                win_a.present();
                win_b.present();
                let a = Rc::clone(&win_a.inner);
                let b = Rc::clone(&win_b.inner);
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let vault_done = vault_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(
                        wait_until(6000, || {
                            a.state.borrow().scan_complete && b.state.borrow().scan_complete
                        })
                        .await
                    );

                    // F-07：窗口 B 独有打开 sub/only_b.md，窗口 A 未打开它，由窗口 A 重命名目录 sub -> sub2
                    b.open_note_at("sub/only_b.md", None);
                    assert!(
                        wait_until(6000, || {
                            b.state
                                .borrow()
                                .tabs
                                .get("sub/only_b.md")
                                .is_some_and(|t| t.source_loaded)
                        })
                        .await
                    );
                    a.perform_rename("sub", "sub2", false, true);
                    assert!(
                        wait_until(6000, || {
                            !a.state.borrow().files_busy
                                && b.state.borrow().tabs.contains_key("sub2/only_b.md")
                        })
                        .await,
                        "sibling window's unique child tab must migrate when folder is renamed"
                    );
                    assert!(!b.state.borrow().tabs.contains_key("sub/only_b.md"));

                    // F-11：源码编辑态输入后 < 1 s 内按 Ctrl+E 切回只读源码，仍必须落盘磁盘文件
                    a.open_note_at("src_note.md", None);
                    assert!(
                        wait_until(6000, || {
                            a.state
                                .borrow()
                                .tabs
                                .get("src_note.md")
                                .is_some_and(|t| t.source_loaded && t.reading_loaded)
                        })
                        .await
                    );
                    a.switch_edit_mode();
                    a.toggle_source_mode();
                    assert!(
                        a.state
                            .borrow()
                            .tabs
                            .get("src_note.md")
                            .is_some_and(|t| t.editing && t.source_mode)
                    );
                    {
                        let buf = a
                            .state
                            .borrow()
                            .tabs
                            .get("src_note.md")
                            .unwrap()
                            .edit_buffer
                            .clone();
                        let mut end = buf.end_iter();
                        buf.insert(&mut end, "\nflushed-on-readonly-switch");
                    }
                    // 立即（< 1 s）切回只读源码态
                    a.switch_edit_mode();
                    assert!(
                        a.state
                            .borrow()
                            .tabs
                            .get("src_note.md")
                            .is_some_and(|t| !t.editing && t.source_mode)
                    );
                    assert!(
                        wait_until(4000, || {
                            let flushed_to_disk =
                                std::fs::read_to_string(vault_done.join("src_note.md"))
                                    .unwrap_or_default()
                                    .contains("flushed-on-readonly-switch");
                            let st = a.state.borrow();
                            let save_idle = !st.files_busy
                                && st.tabs.get("src_note.md").is_some_and(|t| {
                                    let edit = t.edit_state.borrow();
                                    !edit.save_inflight
                                        && !edit.close_inflight
                                        && !edit.external_accept_inflight
                                        && !edit.file_op_locked
                                });
                            flushed_to_disk && save_idle
                        })
                        .await,
                        "switching from editing source mode to readonly source within < 1 s must persist to disk and finish save callback"
                    );

                    // F-27：在只读源码态下将 src_note.md 重命名为 src_note.txt，必须重置 source_mode = false 并恢复阅读视图
                    a.perform_rename("src_note.md", "src_note.txt", false, false);
                    assert!(
                        wait_until(6000, || {
                            !a.state.borrow().files_busy
                                && a.state.borrow().tabs.contains_key("src_note.txt")
                        })
                        .await
                    );
                    {
                        let st = a.state.borrow();
                        let tab = st.tabs.get("src_note.txt").unwrap();
                        assert_eq!(tab.file_kind, FileKind::PlainText);
                        assert!(
                            !tab.source_mode,
                            "renaming .md -> .txt must clear source_mode"
                        );
                        assert_eq!(
                            tab.content_stack.visible_child_name().as_deref(),
                            Some("reading"),
                            "readonly source .md renamed to .txt must return to reading view"
                        );
                    }

                    *passed_done.borrow_mut() = true;
                    a.state.borrow_mut().close_approved = true;
                    b.state.borrow_mut().close_approved = true;
                    a.window.close();
                    b.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f04_real_open_vault_path_candidate_load_locks_editor_recovers_on_fail_cancel_and_rechecks_dirty()
{
    run_on_gtk_test_thread(
        "f04_real_open_vault_path_candidate_load_locks_editor_recovers_on_fail_cancel_and_rechecks_dirty",
        || {
            let temp = tempfile::tempdir().unwrap();
            let old_root = temp.path().join("old");
            let new_root = temp.path().join("new");
            let third_root = temp.path().join("third");
            let missing_root = temp.path().join("missing-vault");
            std::fs::create_dir(&old_root).unwrap();
            std::fs::create_dir(&new_root).unwrap();
            std::fs::create_dir(&third_root).unwrap();
            std::fs::write(old_root.join("original.md"), "original\n").unwrap();
            std::fs::write(old_root.join("loading.md"), "loading\n").unwrap();
            std::fs::write(new_root.join("note_in_new.md"), "new vault note\n").unwrap();
            std::fs::write(third_root.join("third.md"), "third vault\n").unwrap();

            let services = make_test_services(&temp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF04RealSwitch")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let outcome = Rc::new(RefCell::new(None));
            let outcome_activation = Rc::clone(&outcome);
            app.connect_activate(move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(old_root.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.present();
                let inner = Rc::clone(&win.inner);
                let app = app.clone();
                let old_root = old_root.clone();
                let new_root = new_root.clone();
                let third_root = third_root.clone();
                let missing_root = missing_root.clone();
                let outcome = Rc::clone(&outcome_activation);
                glib::MainContext::default().spawn_local(async move {
                    let _quit = AppQuitGuard(app);
                    assert!(wait_until(6000, || inner.state.borrow().scan_complete).await);

                    // 1. 复现 independent-probes.patch：干净编辑页 + 加载占位页发起真实 open_vault_path(B)
                    inner.open_note_at("original.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("original.md")
                                .is_some_and(|tab| tab.source_loaded && tab.reading_loaded)
                        })
                        .await
                    );
                    inner.switch_edit_mode();
                    let (view, buffer) = {
                        let state = inner.state.borrow();
                        let tab = state.tabs.get("original.md").unwrap();
                        assert!(tab.edit_view.is_editable() && !tab.edit_state.borrow().dirty);
                        (tab.edit_view.clone(), tab.edit_buffer.clone())
                    };

                    inner.open_note_at("loading.md", None);
                    assert!(inner.state.borrow().tabs["loading.md"].session.is_none());
                    inner.open_vault_path(new_root.clone());
                    {
                        let st = inner.state.borrow();
                        assert!(st.pending_vault_root.is_some());
                        assert!(st.window_close_inflight && st.close_gate_blocks_new_tabs);
                        assert!(st.tabs["original.md"].edit_state.borrow().close_inflight);
                        assert!(st.tabs["loading.md"].edit_state.borrow().close_inflight);
                    }
                    assert!(
                        !view.is_editable(),
                        "existing editor must be locked immediately during candidate vault open"
                    );
                    let inserted = buffer.insert_interactive(
                        &mut buffer.end_iter(),
                        "new unsaved input\n",
                        view.is_editable(),
                    );
                    assert!(
                        !inserted,
                        "interactive insert must be rejected while candidate vault is opening"
                    );
                    let switched = wait_until(6000, || {
                        inner.state.borrow().scan_complete
                            && inner.state.borrow().vault_root().as_deref() == new_root.to_str()
                    })
                    .await;
                    assert!(switched);
                    let retained = inner.state.borrow().tabs.contains_key("original.md");
                    let saved = std::fs::read_to_string(old_root.join("original.md"))
                        .unwrap()
                        .contains("new unsaved input");
                    assert!(
                        !inserted || retained || saved,
                        "folder switch must never discard input accepted during candidate open"
                    );

                    // 2. 候选打开失败（Err）：必须对称解锁原库编辑器
                    inner.open_note_at("note_in_new.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("note_in_new.md")
                                .is_some_and(|tab| tab.source_loaded && tab.reading_loaded)
                        })
                        .await
                    );
                    inner.switch_edit_mode();
                    let (new_view, new_buf) = {
                        let st = inner.state.borrow();
                        let tab = st.tabs.get("note_in_new.md").unwrap();
                        assert!(tab.edit_view.is_editable());
                        (tab.edit_view.clone(), tab.edit_buffer.clone())
                    };
                    inner.state.borrow_mut().last_toast = None;
                    inner.open_vault_path(missing_root);
                    assert!(!new_view.is_editable());
                    assert!(
                        wait_until(4000, || {
                            inner.state.borrow().pending_vault_root.is_none()
                                && inner.state.borrow().last_toast.is_some()
                        })
                        .await
                    );
                    assert!(
                        new_view.is_editable(),
                        "editor must unlock symmetrically after failed candidate vault open"
                    );
                    assert!(
                        !inner.state.borrow().window_close_inflight
                            && !inner.state.borrow().close_gate_blocks_new_tabs
                    );

                    // 3. 候选打开被取消（vault_switch_gen 变更且无新切库接管）：必须对称解锁编辑器
                    inner.open_vault_path(third_root.clone());
                    assert!(!new_view.is_editable());
                    {
                        let mut st = inner.state.borrow_mut();
                        st.vault_switch_gen = st.vault_switch_gen.wrapping_add(1);
                    }
                    assert!(
                        wait_until(4000, || {
                            inner.state.borrow().pending_vault_root.is_none()
                                && !inner.state.borrow().window_close_inflight
                        })
                        .await
                    );
                    assert!(
                        new_view.is_editable(),
                        "editor must unlock symmetrically when candidate switch is cancelled"
                    );
                    assert_eq!(inner.state.borrow().vault_root().as_deref(), new_root.to_str());

                    // 4. 最终复核纵深防御：若候选加载期间缓冲区绕过 editable 锁发生编程写入变脏，
                    // Ok(ctx) 绝不强关丢数据，而是回退重入关闭保存闸门落盘后再完成切换
                    inner.open_vault_path(third_root.clone());
                    assert!(inner.state.borrow().pending_vault_root.is_some());
                    let mut end = new_buf.end_iter();
                    new_buf.insert(&mut end, "programmatic edit during candidate open\n");
                    assert!(
                        inner.state.borrow().tabs["note_in_new.md"]
                            .edit_state
                            .borrow()
                            .dirty
                    );
                    assert!(
                        wait_until(6000, || {
                            inner.state.borrow().scan_complete
                                && inner.state.borrow().vault_root().as_deref()
                                    == third_root.to_str()
                        })
                        .await
                    );
                    let persisted_new =
                        std::fs::read_to_string(new_root.join("note_in_new.md")).unwrap();
                    assert!(
                        persisted_new.contains("programmatic edit during candidate open"),
                        "final pre-switch check must save dirty edit before closing old tabs: {persisted_new:?}"
                    );

                    *outcome.borrow_mut() = Some((inserted, switched, retained, saved));
                    inner.state.borrow_mut().close_approved = true;
                    inner.window.close();
                });
            });
            app.run_with_args(&Vec::<String>::new());
            let (inserted, switched, retained, saved) = outcome.borrow().expect("probe completed");
            assert!(!inserted && switched && !retained && !saved);
        },
    );
}

#[cfg(unix)]
#[test]
fn f08_standalone_save_failure_alert_dialog_discard_defers_close_and_opens_folder() {
    use std::os::unix::fs::PermissionsExt;

    struct PermRestoreGuard {
        dirs: Vec<std::path::PathBuf>,
        file: std::path::PathBuf,
    }
    impl Drop for PermRestoreGuard {
        fn drop(&mut self) {
            for d in &self.dirs {
                let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755));
            }
            let _ = std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o644));
        }
    }

    run_on_gtk_test_thread(
        "f08_standalone_save_failure_alert_dialog_discard_defers_close_and_opens_folder",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let ro_dir = tmp.path().join("ro-folder");
            std::fs::create_dir_all(&ro_dir).unwrap();
            let solo = ro_dir.join("solo.md");
            std::fs::write(&solo, "original solo content\n").unwrap();

            // 探测 chmod 0o555 是否能生效（root 环境跳过权限限制部分）
            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let probe_writable = std::fs::write(ro_dir.join(".probe"), b"x").is_ok();
            let _ = std::fs::remove_file(ro_dir.join(".probe"));
            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            if probe_writable {
                eprintln!("skipping readonly permission failure assertion under root-like uid");
                return;
            }

            let services = make_test_services(&tmp);
            let cache_dir = tmp.path().join("cache");
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF08AlertDialog")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let ro_dir_act = ro_dir.clone();
            let cache_dir_act = cache_dir.clone();
            let solo_act = solo.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let ro_dir_done = ro_dir_act.clone();
                let cache_dir_done = cache_dir_act.clone();
                let solo_done = solo_act.clone();
                let svcs_done = Arc::clone(&svcs_act);
                let report = route_open_targets(
                    app,
                    std::slice::from_ref(&solo_done),
                    Some(Arc::clone(&svcs_done)),
                    &CliOptions::default(),
                );
                assert_eq!(report.opened_windows.len(), 1);
                let sa_win = Rc::clone(&report.opened_windows[0].inner);
                let sa_key = solo_done.to_string_lossy().into_owned();

                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    let recovery_dir = cache_dir_done.join("recovery");
                    let _perm_guard = PermRestoreGuard {
                        dirs: vec![
                            ro_dir_done.clone(),
                            cache_dir_done.clone(),
                            recovery_dir.clone(),
                        ],
                        file: solo_done.clone(),
                    };
                    assert!(
                        wait_until(6000, || {
                            sa_win
                                .state
                                .borrow()
                                .tabs
                                .get(&sa_key)
                                .is_some_and(|t| t.source_loaded && t.reading_loaded)
                        })
                        .await
                    );

                    // 写入未保存编辑，再把目标文件、所在目录与恢复缓存目录设为只读以触发真实保存失败 AlertDialog
                    {
                        let buf = sa_win
                            .state
                            .borrow()
                            .tabs
                            .get(&sa_key)
                            .unwrap()
                            .edit_buffer
                            .clone();
                        let mut end = buf.end_iter();
                        buf.insert(&mut end, "\nunsaved line doomed to fail save\n");
                    }
                    assert!(
                        wait_until(2000, || {
                            sa_win
                                .state
                                .borrow()
                                .tabs
                                .get(&sa_key)
                                .is_some_and(|t| t.edit_state.borrow().dirty)
                        })
                        .await
                    );

                    std::fs::set_permissions(&solo_done, std::fs::Permissions::from_mode(0o444))
                        .unwrap();
                    std::fs::set_permissions(&ro_dir_done, std::fs::Permissions::from_mode(0o555))
                        .unwrap();
                    if recovery_dir.exists() {
                        std::fs::set_permissions(
                            &recovery_dir,
                            std::fs::Permissions::from_mode(0o555),
                        )
                        .unwrap();
                    }
                    std::fs::set_permissions(
                        &cache_dir_done,
                        std::fs::Permissions::from_mode(0o555),
                    )
                    .unwrap();

                    // 1. 触发「打开所在文件夹」-> 保存失败 -> 弹出真实未保存 AlertDialog -> 选「取消」保持窗口并解锁编辑器
                    sa_win.request_open_containing_folder();
                    assert!(
                        wait_until(4000, || {
                            sa_win.state.borrow().last_alert_dialog.upgrade().is_some()
                        })
                        .await,
                        "save failure must present real AlertDialog"
                    );
                    let dlg_cancel = sa_win.state.borrow().last_alert_dialog.upgrade().unwrap();
                    assert_eq!(
                        dlg_cancel.heading().as_deref(),
                        Some(crate::i18n::tr(crate::i18n::Key::UnsavedHeading))
                    );
                    dlg_cancel.emit_by_name::<()>("response", &[&"cancel"]);
                    dlg_cancel.force_close();
                    assert!(
                        wait_until(3000, || {
                            !sa_win.state.borrow().window_close_inflight
                                && sa_win
                                    .state
                                    .borrow()
                                    .tabs
                                    .get(&sa_key)
                                    .is_some_and(|t| t.edit_view.is_editable())
                        })
                        .await,
                        "cancelling save-failure dialog must unlock standalone editor"
                    );
                    assert!(!sa_win.state.borrow().disposing);

                    // 2. 再次触发「打开所在文件夹」-> 弹出真实 AlertDialog -> 选「放弃并关闭」("discard")
                    // -> 经 CloseGateAction::OpenContainingFolder 延迟关闭单文件窗并打开文件夹窗
                    sa_win.request_open_containing_folder();
                    assert!(
                        wait_until(4000, || {
                            sa_win.state.borrow().last_alert_dialog.upgrade().is_some()
                        })
                        .await
                    );
                    let dlg_discard = sa_win.state.borrow().last_alert_dialog.upgrade().unwrap();
                    dlg_discard.emit_by_name::<()>("response", &[&"discard"]);
                    dlg_discard.force_close();

                    assert!(
                        wait_until(4000, || sa_win.state.borrow().disposing).await,
                        "discarding in AlertDialog must close standalone window via deferred idle"
                    );
                    let ro_canon = std::fs::canonicalize(&ro_dir_done).unwrap();
                    assert!(
                        wait_until(4000, || {
                            svcs_done.windows.activate_folder_window(&ro_canon, None)
                        })
                        .await,
                        "containing folder window must be opened after discarding standalone edits"
                    );
                    assert_eq!(
                        std::fs::read_to_string(&solo_done).unwrap(),
                        "original solo content\n"
                    );

                    *passed_done.borrow_mut() = true;
                    for w in app_done.windows() {
                        w.close();
                    }
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}
