// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L22 专项回归测试：标签总览手动关空自动返回主界面、0 标签防困死守卫、
//! 总览次级菜单、标签页右键菜单与走统一未保存关闭闸门的批量关闭闭环。

use crate::core::CliOptions;
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

struct L22Harness {
    _tmp: tempfile::TempDir,
    vault_dir: PathBuf,
    cache_dir: PathBuf,
    services: Arc<AppServices>,
    win: HortusWindow,
}

impl L22Harness {
    fn run(app_id: &str, notes: &[(&str, &str)], body: impl FnOnce(L22Harness) + 'static) {
        let owned_notes: Vec<(String, String)> = notes
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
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
                let cache_dir = tmp.path().join("cache");
                std::fs::create_dir_all(&vault_dir).unwrap();
                for (rel, content) in &owned_notes {
                    let path = vault_dir.join(rel);
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).unwrap();
                    }
                    std::fs::write(&path, content).unwrap();
                }

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    cache_dir.to_string_lossy().into_owned(),
                )
                .unwrap();
                let services = AppServices::init_for_test(core);
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        width: Some(1200),
                        height: Some(780),
                        ..CliOptions::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.present();
                win.inner.open_vault_path(vault_dir.clone());
                assert!(
                    pump_until(4000, || win.inner.state.borrow().scan_complete),
                    "vault scan should complete"
                );
                pump_ms(60);
                let harness = L22Harness {
                    _tmp: tmp,
                    vault_dir,
                    cache_dir,
                    services,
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

    fn open_note_in_edit_mode(&self, rel: &str) {
        self.open_note(rel);
        self.win.inner.switch_edit_mode();
        pump_ms(80);
        assert!(
            self.win
                .inner
                .state
                .borrow()
                .tabs
                .get(rel)
                .is_some_and(|t| t.editing),
            "note {rel} should be in editing mode"
        );
    }

    fn action_enabled(&self, name: &str) -> bool {
        self.win
            .inner
            .window
            .lookup_action(name)
            .expect("action should exist")
            .is_enabled()
    }

    fn activate_win_action(&self, name: &str) {
        let full = format!("win.{name}");
        let _ = gtk4::prelude::WidgetExt::activate_action(&self.win.inner.window, &full, None);
    }

    fn close_and_assert_zero_leaks(self) {
        self.win.inner.state.borrow_mut().close_approved = true;
        let weak = self.win.downgrade();
        let gtk_win = self.win.inner.window.clone();
        drop(self.win);
        gtk_win.close();
        drop(gtk_win);
        pump_ms(120);
        assert_eq!(
            weak.strong_count(),
            0,
            "WindowInner leaked strong reference after close"
        );
        drop(self._tmp);
    }
}

fn collect_menu_actions(model: &gio::MenuModel, out: &mut Vec<String>) {
    for idx in 0..model.n_items() {
        if let Some(act) = model
            .item_attribute_value(
                idx,
                gio::MENU_ATTRIBUTE_ACTION,
                Some(glib::VariantTy::STRING),
            )
            .and_then(|v| v.str().map(str::to_string))
        {
            out.push(act);
        }
        if let Some(sec) = model.item_link(idx, gio::MENU_LINK_SECTION) {
            collect_menu_actions(&sec, out);
        }
        if let Some(sub) = model.item_link(idx, gio::MENU_LINK_SUBMENU) {
            collect_menu_actions(&sub, out);
        }
    }
}

fn collect_dir_perms(root: &Path) -> Vec<(PathBuf, std::fs::Permissions)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(meta) = std::fs::metadata(&dir) {
            out.push((dir.clone(), meta.permissions()));
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    stack.push(entry.path());
                }
            }
        }
    }
    out
}

#[test]
fn l22_01_manual_close_all_in_overview_auto_exits_to_empty() {
    run_on_gtk_test_thread(
        "l22_01_manual_close_all_in_overview_auto_exits_to_empty",
        || {
            let log_guard = GtkLogGuard::install();
            L22Harness::run(
                "org.hortus.test.L22ManualCloseOverview",
                &[
                    ("Alpha.md", "# Alpha\n\nFirst note.\n"),
                    ("Beta.md", "# Beta\n\nSecond note.\n"),
                ],
                |h| {
                    h.open_note("Alpha.md");
                    h.open_note("Beta.md");
                    assert_eq!(h.win.inner.note_page_count(), 2);
                    assert!(h.action_enabled("toggle-tab-overview"));
                    assert!(h.action_enabled("close-all-tabs"));
                    assert!(h.action_enabled("close-tab"));

                    h.activate_win_action("toggle-tab-overview");
                    pump_ms(80);
                    assert!(h.win.inner.tab_overview.is_open());

                    // 关闭第 1 张：总览仍保持打开，不打断连续关闭
                    let first_page = h.win.inner.focused_view().nth_page(0);
                    h.win.inner.close_note_page(&first_page);
                    assert!(
                        pump_until(2000, || h.win.inner.note_page_count() == 1),
                        "first tab should close"
                    );
                    assert!(
                        h.win.inner.tab_overview.is_open(),
                        "closing non-last tab must keep tab overview open"
                    );

                    // 关闭最后 1 张：总览自动收起并切回 empty 主界面，相关动作自动禁用
                    let last_page = h.win.inner.focused_view().nth_page(0);
                    h.win.inner.close_note_page(&last_page);
                    assert!(
                        pump_until(2000, || h.win.inner.note_page_count() == 0),
                        "last tab should close"
                    );
                    pump_ms(60);
                    assert!(
                        !h.win.inner.tab_overview.is_open(),
                        "closing last tab must auto-close tab overview"
                    );
                    assert_eq!(
                        h.win.inner.center_stack.visible_child_name().as_deref(),
                        Some("empty")
                    );
                    assert!(!h.action_enabled("toggle-tab-overview"));
                    assert!(!h.action_enabled("close-all-tabs"));
                    assert!(!h.action_enabled("close-tab"));
                    assert!(!h.action_enabled("close-tab-overview"));

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard
                .assert_zero_warnings("l22_01_manual_close_all_in_overview_auto_exits_to_empty");
        },
    );
}

#[test]
fn l22_02_zero_tab_overview_guard_and_secondary_menu_exit() {
    run_on_gtk_test_thread(
        "l22_02_zero_tab_overview_guard_and_secondary_menu_exit",
        || {
            let log_guard = GtkLogGuard::install();
            L22Harness::run(
                "org.hortus.test.L22GuardAndMenu",
                &[("Alpha.md", "# Alpha\n\nBody.\n")],
                |h| {
                    // 0 标签态：动作不可用，即使直接 activate 也绝不打开空白总览
                    assert_eq!(h.win.inner.note_page_count(), 0);
                    assert!(!h.win.inner.tab_overview.is_open());
                    assert!(!h.action_enabled("toggle-tab-overview"));
                    assert!(!h.action_enabled("close-all-tabs"));
                    h.activate_win_action("toggle-tab-overview");
                    if let Some(act) = h
                        .win
                        .inner
                        .window
                        .lookup_action("toggle-tab-overview")
                        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
                    {
                        act.activate(None);
                    }
                    pump_ms(40);
                    assert!(
                        !h.win.inner.tab_overview.is_open(),
                        "toggle-tab-overview must not open when 0 tabs are open"
                    );

                    // 打开笔记后：总览动作启用，secondary_menu 含关闭全部标签与退出总览
                    h.open_note("Alpha.md");
                    assert!(h.action_enabled("toggle-tab-overview"));
                    h.activate_win_action("toggle-tab-overview");
                    pump_ms(60);
                    assert!(h.win.inner.tab_overview.is_open());
                    assert!(h.action_enabled("close-tab-overview"));

                    let header = h
                        .win
                        .inner
                        .tab_overview
                        .root
                        .first_child()
                        .expect("overview header");
                    let close_all = header
                        .first_child()
                        .and_downcast::<gtk4::Button>()
                        .expect("close-all button");
                    let close = header
                        .last_child()
                        .and_downcast::<gtk4::Button>()
                        .expect("close button");
                    assert_eq!(
                        close_all.action_name().as_deref(),
                        Some("win.close-all-tabs")
                    );
                    assert_eq!(
                        close.action_name().as_deref(),
                        Some("win.close-tab-overview")
                    );

                    // 触发退出总览动作：关闭总览并保留已打开标签
                    h.activate_win_action("close-tab-overview");
                    pump_ms(60);
                    assert!(!h.win.inner.tab_overview.is_open());
                    assert_eq!(h.win.inner.note_page_count(), 1);
                    assert_eq!(
                        h.win.inner.center_stack.visible_child_name().as_deref(),
                        Some("tabs")
                    );

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard
                .assert_zero_warnings("l22_02_zero_tab_overview_guard_and_secondary_menu_exit");
        },
    );
}

#[test]
fn l22_03_close_all_tabs_clean_path_and_session_update() {
    run_on_gtk_test_thread(
        "l22_03_close_all_tabs_clean_path_and_session_update",
        || {
            let log_guard = GtkLogGuard::install();
            L22Harness::run(
                "org.hortus.test.L22CloseAllClean",
                &[
                    ("One.md", "# One\n\n## Heading One\n"),
                    ("Two.md", "# Two\n\n## Heading Two\n"),
                    ("Three.md", "# Three\n\n## Heading Three\n"),
                ],
                |h| {
                    h.open_note("One.md");
                    h.open_note("Two.md");
                    h.open_note("Three.md");
                    assert_eq!(h.win.inner.note_page_count(), 3);
                    assert!(!h.win.inner.state.borrow().outline_items.is_empty());

                    h.activate_win_action("toggle-tab-overview");
                    pump_ms(60);
                    assert!(h.win.inner.tab_overview.is_open());

                    h.activate_win_action("close-all-tabs");
                    assert!(
                        pump_until(3000, || {
                            h.win.inner.note_page_count() == 0
                                && h.win.inner.state.borrow().tabs.is_empty()
                        }),
                        "all 3 tabs should close"
                    );
                    pump_ms(60);
                    assert!(!h.win.inner.tab_overview.is_open());
                    assert_eq!(
                        h.win.inner.center_stack.visible_child_name().as_deref(),
                        Some("empty")
                    );
                    assert!(h.win.inner.state.borrow().outline_items.is_empty());
                    assert!(!h.action_enabled("close-all-tabs"));
                    assert!(!h.action_enabled("toggle-tab-overview"));

                    let session_json = h.services.core.session_json().unwrap_or_default();
                    assert!(
                        session_json.contains("\"tabs\":[]"),
                        "session_json should persist empty tabs list: {session_json}"
                    );

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard.assert_zero_warnings("l22_03_close_all_tabs_clean_path_and_session_update");
        },
    );
}

#[test]
fn l22_04_close_all_tabs_unsaved_gate_autosave_and_failure_dialog() {
    run_on_gtk_test_thread(
        "l22_04_close_all_tabs_unsaved_gate_autosave_and_failure_dialog",
        || {
            let log_guard = GtkLogGuard::install();
            L22Harness::run(
                "org.hortus.test.L22CloseAllUnsavedGate",
                &[
                    ("Writable.md", "# Writable\n\nInitial text.\n"),
                    ("Clean.md", "# Clean\n\nUntouched.\n"),
                    ("Readonly.md", "# Readonly\n\nOriginal.\n"),
                ],
                |h| {
                    // 子用例 A：可落盘脏笔记 -> 触发 win.close-all-tabs 自动保存落盘后关闭全部标签
                    h.open_note_in_edit_mode("Writable.md");
                    h.open_note("Clean.md");
                    {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("Writable.md").unwrap();
                        let mut end = tab.edit_buffer.end_iter();
                        tab.edit_buffer.insert(&mut end, "L22_AUTOSAVED_CONTENT\n");
                    }
                    pump_ms(40);
                    assert!(
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("Writable.md")
                            .unwrap()
                            .edit_state
                            .borrow()
                            .dirty
                    );

                    h.activate_win_action("close-all-tabs");
                    assert!(
                        pump_until(4000, || {
                            h.win.inner.note_page_count() == 0
                                && !h.win.inner.state.borrow().window_close_inflight
                        }),
                        "close-all-tabs should autosave dirty note and close all tabs"
                    );
                    let disk_text =
                        std::fs::read_to_string(h.vault_dir.join("Writable.md")).unwrap();
                    assert!(
                        disk_text.contains("L22_AUTOSAVED_CONTENT"),
                        "dirty note must be saved to disk before closing: {disk_text}"
                    );

                    // 子用例 B：不可落盘失败保护 -> 弹窗选取消保留并恢复可编辑；再触发选放弃并关闭且自动收起总览
                    #[cfg(unix)]
                    if unsafe { libc::geteuid() } != 0 {
                        use std::os::unix::fs::PermissionsExt;
                        h.open_note_in_edit_mode("Readonly.md");
                        h.open_note("Clean.md");
                        {
                            let st = h.win.inner.state.borrow();
                            let tab = st.tabs.get("Readonly.md").unwrap();
                            let mut end = tab.edit_buffer.end_iter();
                            tab.edit_buffer.insert(&mut end, "UNSAVABLE_L22_EDIT\n");
                        }
                        pump_ms(40);

                        let orig_vault_perm =
                            std::fs::metadata(&h.vault_dir).unwrap().permissions();
                        let saved_cache_perms = collect_dir_perms(&h.cache_dir);

                        // 目录与缓存目录置 0o555：原子保存与恢复草稿均必然失败，
                        // 同时文件自身保持可写权限，避免 inotify ATTRIB 把文档标记为只读锁定。
                        std::fs::set_permissions(
                            &h.vault_dir,
                            std::fs::Permissions::from_mode(0o555),
                        )
                        .unwrap();
                        for (dir, _) in saved_cache_perms.iter().rev() {
                            let _ = std::fs::set_permissions(
                                dir,
                                std::fs::Permissions::from_mode(0o555),
                            );
                        }

                        // 在总览打开状态下触发关闭全部标签
                        h.activate_win_action("toggle-tab-overview");
                        pump_ms(60);
                        assert!(h.win.inner.tab_overview.is_open());

                        h.activate_win_action("close-all-tabs");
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
                            "unsavable dirty note should present AlertDialog"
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
                            h.win.inner.note_page_count(),
                            2,
                            "cancel must preserve all open tabs"
                        );
                        let (editable_after_cancel, lock_debug) = {
                            let st = h.win.inner.state.borrow();
                            let tab = st.tabs.get("Readonly.md").unwrap();
                            let edit = tab.edit_state.borrow();
                            (
                                tab.edit_view.is_editable(),
                                format!(
                                    "session_bound={} issue={:?} read_only={:?} ext_accept={} close_inflight={} win_close={}",
                                    edit.session_bound,
                                    edit.issue,
                                    edit.read_only_reason,
                                    edit.external_accept_inflight,
                                    edit.close_inflight,
                                    st.window_close_inflight
                                ),
                            )
                        };
                        assert!(
                            editable_after_cancel,
                            "cancel must unlock edit_view back to editable ({lock_debug})"
                        );
                        let kept_buf = {
                            let st = h.win.inner.state.borrow();
                            let b = &st.tabs.get("Readonly.md").unwrap().edit_buffer;
                            b.text(&b.start_iter(), &b.end_iter(), false).to_string()
                        };
                        assert!(
                            kept_buf.contains("UNSAVABLE_L22_EDIT"),
                            "cancel must preserve unsaved edits"
                        );

                        // 再次触发并选择放弃并关闭
                        h.activate_win_action("close-all-tabs");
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
                            "second attempt should present AlertDialog again"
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
                            pump_until(4000, || h.win.inner.note_page_count() == 0),
                            "discard must close all target tabs"
                        );
                        pump_ms(60);
                        assert!(
                            !h.win.inner.tab_overview.is_open(),
                            "discarding all tabs must auto-close tab overview"
                        );
                        assert_eq!(
                            h.win.inner.center_stack.visible_child_name().as_deref(),
                            Some("empty")
                        );

                        for (dir, perm) in saved_cache_perms {
                            let _ = std::fs::set_permissions(dir, perm);
                        }
                        std::fs::set_permissions(&h.vault_dir, orig_vault_perm).unwrap();
                    }

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard.assert_zero_warnings(
                "l22_04_close_all_tabs_unsaved_gate_autosave_and_failure_dialog",
            );
        },
    );
}

#[test]
fn l22_05_close_other_tabs_context_menu_and_primary_menu() {
    run_on_gtk_test_thread(
        "l22_05_close_other_tabs_context_menu_and_primary_menu",
        || {
            let log_guard = GtkLogGuard::install();
            L22Harness::run(
                "org.hortus.test.L22CloseOthersAndMenus",
                &[
                    ("Keep.md", "# Keep\n\nInitial keep text.\n"),
                    ("OtherA.md", "# OtherA\n\nBody A.\n"),
                    ("OtherB.md", "# OtherB\n\nBody B.\n"),
                ],
                |h| {
                    // 校验主菜单含 win.close-all-tabs
                    let primary_menu = h
                        .win
                        .inner
                        .primary_menu_button
                        .menu_model()
                        .expect("primary menu model must exist");
                    let mut primary_actions = Vec::new();
                    collect_menu_actions(&primary_menu, &mut primary_actions);
                    assert!(
                        primary_actions.iter().any(|a| a == "win.close-all-tabs"),
                        "primary menu must contain win.close-all-tabs: {primary_actions:?}"
                    );

                    // 校验 tab_view.menu_model() 已挂接并包含 3 项右键菜单动作
                    let tab_menu = h
                        .win
                        .inner
                        .focused_view()
                        .menu_model()
                        .expect("tab_view menu_model must be attached");
                    let mut tab_menu_actions = Vec::new();
                    collect_menu_actions(&tab_menu, &mut tab_menu_actions);
                    assert!(
                        tab_menu_actions.iter().any(|a| a == "win.tab-menu-close")
                            && tab_menu_actions
                                .iter()
                                .any(|a| a == "win.tab-menu-close-others")
                            && tab_menu_actions.iter().any(|a| a == "win.close-all-tabs"),
                        "tab_view menu_model missing expected actions: {tab_menu_actions:?}"
                    );

                    // 打开 3 篇笔记：Keep.md 为未保存脏页，OtherA.md / OtherB.md 为待关页
                    h.open_note_in_edit_mode("Keep.md");
                    {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("Keep.md").unwrap();
                        let mut end = tab.edit_buffer.end_iter();
                        tab.edit_buffer.insert(&mut end, "KEEP_DIRTY_DRAFT\n");
                    }
                    h.open_note("OtherA.md");
                    h.open_note("OtherB.md");
                    assert_eq!(h.win.inner.note_page_count(), 3);

                    let keep_page = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("Keep.md")
                        .unwrap()
                        .page
                        .clone();

                    // 在总览打开状态下通过 setup-menu 指向 Keep.md 并触发「关闭其他标签」
                    h.activate_win_action("toggle-tab-overview");
                    pump_ms(60);
                    assert!(h.win.inner.tab_overview.is_open());

                    h.win
                        .inner
                        .focused_view()
                        .emit_by_name::<()>("setup-menu", &[&Some(keep_page.clone())]);
                    pump_ms(20);
                    assert!(h.action_enabled("tab-menu-close"));
                    assert!(h.action_enabled("tab-menu-close-others"));

                    h.activate_win_action("tab-menu-close-others");
                    assert!(
                        pump_until(3000, || h.win.inner.note_page_count() == 1),
                        "close-other-tabs should close the other 2 tabs"
                    );
                    pump_ms(60);

                    // 保留页及其未保存内容完好无损
                    {
                        let st = h.win.inner.state.borrow();
                        assert_eq!(st.tabs.len(), 1);
                        let kept = st.tabs.get("Keep.md").expect("Keep.md must remain open");
                        assert!(kept.editing, "Keep.md editing state must remain intact");
                        assert!(
                            kept.edit_state.borrow().dirty,
                            "Keep.md unsaved dirty state must remain intact"
                        );
                        let text = kept
                            .edit_buffer
                            .text(
                                &kept.edit_buffer.start_iter(),
                                &kept.edit_buffer.end_iter(),
                                false,
                            )
                            .to_string();
                        assert!(
                            text.contains("KEEP_DIRTY_DRAFT"),
                            "Keep.md unsaved content must be preserved: {text}"
                        );
                    }
                    // 页数变为 1 后 win.tab-menu-close-others 自动更新为不可用
                    assert!(
                        !h.action_enabled("tab-menu-close-others"),
                        "win.tab-menu-close-others must disable when only 1 tab remains"
                    );
                    // 总览仍可通过退出总览返回主界面并保留唯一标签
                    assert!(h.win.inner.tab_overview.is_open());
                    h.activate_win_action("close-tab-overview");
                    pump_ms(50);
                    assert!(!h.win.inner.tab_overview.is_open());
                    assert_eq!(h.win.inner.note_page_count(), 1);

                    // 验证右键「关闭当前标签」(win.tab-menu-close) 仅关闭右键目标页
                    h.open_note("OtherA.md");
                    assert_eq!(h.win.inner.note_page_count(), 2);
                    let other_a_page = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("OtherA.md")
                        .unwrap()
                        .page
                        .clone();
                    h.win
                        .inner
                        .focused_view()
                        .emit_by_name::<()>("setup-menu", &[&Some(other_a_page)]);
                    pump_ms(20);
                    assert!(h.action_enabled("tab-menu-close"));
                    h.activate_win_action("tab-menu-close");
                    assert!(
                        pump_until(2000, || {
                            h.win.inner.note_page_count() == 1
                                && !h.win.inner.state.borrow().tabs.contains_key("OtherA.md")
                                && h.win.inner.state.borrow().tabs.contains_key("Keep.md")
                        }),
                        "win.tab-menu-close should close only the targeted tab"
                    );

                    // 菜单关闭信号 (None) 后 idle 清理目标并禁用右键专属动作
                    h.win
                        .inner
                        .focused_view()
                        .emit_by_name::<()>("setup-menu", &[&None::<adw::TabPage>]);
                    pump_ms(40);
                    assert!(!h.action_enabled("tab-menu-close"));
                    assert!(!h.action_enabled("tab-menu-close-others"));

                    h.close_and_assert_zero_leaks();
                },
            );
            log_guard.assert_zero_warnings("l22_05_close_other_tabs_context_menu_and_primary_menu");
        },
    );
}
