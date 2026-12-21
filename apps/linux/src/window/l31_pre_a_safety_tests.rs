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
                            std::fs::read_to_string(vault_done.join("src_note.md"))
                                .unwrap_or_default()
                                .contains("flushed-on-readonly-switch")
                        })
                        .await,
                        "switching from editing source mode to readonly source within < 1 s must persist to disk"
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
