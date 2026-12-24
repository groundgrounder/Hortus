// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L31-PRE-A 组 2–5 生命周期、会话/布局持久化、解环与接触面定向回归测试
//! （F-06、F-09、F-10、F-12..F-19、F-23..F-26、F-28..F-32、F-41..F-43）。

use crate::core::cli::{encode_local_file_uri, parse_open_target};
use crate::core::{CliOptions, ColorSchemeChoice, PanelRegion, StaticToolKind};
use crate::platform::style::{ensure_virtual_screen_for_gtk_tests, run_on_gtk_test_thread};
use crate::services::ui_prefs::{
    AgentChoices, load_agent_choices, load_show_format_toolbar_from, save_agent_choices,
    save_show_format_toolbar_to, should_block_automation_config_write,
    should_block_automation_config_write_with,
};
use crate::services::window_registry::{
    VaultRenameEvent, WindowBridge, WindowRegistry, WindowSessionEntry,
};
use crate::services::{AppServices, ConfigSnapshot};
use crate::terminal::host::TerminalPhase;
use crate::window::HortusWindow;
use crate::window::open_router::{
    OpenRoutingReport, append_rejected_uris, classify_open_files, route_open_targets,
};
use crate::window::session::{launch_initial_windows_with_shared, write_session_entries_to_core};
use crate::window::standalone::STANDALONE_DISABLED_ACTIONS;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::{LayoutState, PanelGroup, RegionLayout};
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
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
fn f06_f09_f10_f43_session_restore_vault_isolation_failure_consistency_and_cli_options() {
    run_on_gtk_test_thread(
        "f06_f09_f10_f43_session_restore_vault_isolation_failure_consistency_and_cli_options",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault-a");
            let vault_b = tmp.path().join("vault-b");
            let missing_vault = tmp.path().join("does-not-exist-vault");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(vault_a.join("shared.md"), "# A Shared\n").unwrap();
            std::fs::write(vault_b.join("shared.md"), "# B Shared\n").unwrap();
            std::fs::write(vault_b.join("b-only.md"), "# B Only\n").unwrap();

            let services = make_test_services(&tmp);
            // 预置带非空 frame/visible/layout 的双窗 session.toml（F-06）
            let win10_layout = serde_json::json!({
                "regions": {
                    "left": {
                        "groups": [{ "id": "left-10", "tabs": ["files", "search"], "selected": "files" }],
                        "visible": true,
                        "size": 270.0
                    },
                    "right": {
                        "groups": [{ "id": "right-10", "tabs": ["outline", "backlinks"], "selected": "outline" }],
                        "visible": true,
                        "size": 310.0
                    },
                    "bottom": {
                        "groups": [],
                        "visible": false,
                        "size": 210.0
                    }
                }
            });
            let win11_layout = serde_json::json!({
                "regions": {
                    "left": {
                        "groups": [{ "id": "left-11", "tabs": ["files"], "selected": "files" }],
                        "visible": true,
                        "size": 250.0
                    },
                    "right": {
                        "groups": [{ "id": "right-11", "tabs": ["outline"], "selected": "outline" }],
                        "visible": false,
                        "size": 295.0
                    },
                    "bottom": {
                        "groups": [],
                        "visible": false,
                        "size": 200.0
                    }
                }
            });
            let initial_session = serde_json::json!({
                "last_vault": vault_a.to_string_lossy(),
                "windows": [
                    {
                        "id": "win-10",
                        "path": vault_a.to_string_lossy(),
                        "tabs": ["shared.md"],
                        "selected": "shared.md",
                        "views": { "shared.md": "editing" },
                        "frame": { "x": 10.0, "y": 20.0, "width": 1100.0, "height": 760.0, "screen": null },
                        "visible": { "left": true, "right": true },
                        "layout": win10_layout
                    },
                    {
                        "id": "win-11",
                        "path": vault_b.to_string_lossy(),
                        "tabs": ["b-only.md"],
                        "selected": "b-only.md",
                        "views": { "b-only.md": "reading" },
                        "frame": { "x": 80.0, "y": 40.0, "width": 1000.0, "height": 720.0, "screen": null },
                        "visible": { "left": true, "right": false },
                        "layout": win11_layout
                    }
                ]
            });
            services
                .core
                .save_window_session(initial_session.to_string())
                .unwrap();

            // 单独验证 write_session_entries_to_core 按 window id 保留非空 frame/visible/layout
            write_session_entries_to_core(
                &services.core,
                &[
                    WindowSessionEntry {
                        id: "win-10".into(),
                        path: vault_a.to_string_lossy().into_owned(),
                        tabs: vec!["shared.md".into()],
                        selected: Some("shared.md".into()),
                        views: HashMap::from([("shared.md".into(), "editing".into())]),
                        is_automation: false,
                    },
                    WindowSessionEntry {
                        id: "win-11".into(),
                        path: vault_b.to_string_lossy().into_owned(),
                        tabs: vec!["b-only.md".into()],
                        selected: Some("b-only.md".into()),
                        views: HashMap::from([("b-only.md".into(), "reading".into())]),
                        is_automation: false,
                    },
                ],
            );
            let after_write: serde_json::Value =
                serde_json::from_str(&services.core.session_json().unwrap()).unwrap();
            let wins = after_write["windows"].as_array().unwrap();
            assert_eq!(wins.len(), 2);
            assert_eq!(wins[0]["frame"]["width"], 1100.0);
            assert_eq!(wins[0]["visible"]["left"], true);
            assert_eq!(wins[0]["layout"]["regions"]["left"]["size"], 270.0);
            assert_eq!(
                wins[0]["layout"]["regions"]["left"]["groups"][0]["id"],
                "left-10"
            );
            assert_eq!(wins[1]["frame"]["width"], 1000.0);
            assert_eq!(wins[1]["visible"]["right"], false);
            assert_eq!(wins[1]["layout"]["regions"]["right"]["size"], 295.0);
            assert_eq!(
                wins[1]["layout"]["regions"]["right"]["groups"][0]["id"],
                "right-11"
            );

            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF06F09F10F43")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let svcs_act = Arc::clone(&services);
            let vault_a_act = vault_a.clone();
            let vault_b_act = vault_b.clone();
            let missing_act = missing_vault.clone();

            app.connect_activate(move |app| {
                let shared = RefCell::new(Some(Arc::clone(&svcs_act)));
                // F-43：恢复双窗时透传 CLI 显式 --width / --height / --color-scheme
                launch_initial_windows_with_shared(
                    app,
                    CliOptions {
                        width: Some(1040),
                        height: Some(710),
                        color_scheme: Some(ColorSchemeChoice::Dark),
                        ..Default::default()
                    },
                    &shared,
                );

                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let svcs_done = Arc::clone(&svcs_act);
                let vault_a_done = vault_a_act.clone();
                let vault_b_done = vault_b_act.clone();
                let missing_done = missing_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    let app_wins = app_done.windows();
                    assert_eq!(app_wins.len(), 2, "both restored windows must be created");
                    for w in &app_wins {
                        assert_eq!(w.default_width(), 1040);
                        assert_eq!(w.default_height(), 710);
                    }
                    assert_eq!(
                        crate::window::actions::current_color_scheme(),
                        ColorSchemeChoice::Dark
                    );

                    // 等待全部恢复窗口完成装载后核验 session.toml 仍完整保留两窗及原 frame 字段
                    assert!(
                        wait_until(6000, || {
                            !svcs_done.windows.any_window_suppressing_session_save()
                                && svcs_done.windows.collect_session_entries().len() == 2
                        })
                        .await
                    );
                    let restored_json: serde_json::Value =
                        serde_json::from_str(&svcs_done.core.session_json().unwrap()).unwrap();
                    let restored_arr = restored_json["windows"].as_array().unwrap();
                    assert_eq!(
                        restored_arr.len(),
                        2,
                        "concurrent dual-window restore must NOT wipe sibling window"
                    );
                    assert_eq!(restored_arr[0]["frame"]["width"], 1100.0);
                    assert_eq!(restored_arr[0]["visible"]["right"], true);
                    assert_eq!(restored_arr[0]["layout"]["regions"]["left"]["size"], 270.0);
                    assert_eq!(restored_arr[1]["frame"]["width"], 1000.0);
                    assert_eq!(restored_arr[1]["visible"]["right"], false);
                    assert_eq!(restored_arr[1]["layout"]["regions"]["right"]["size"], 295.0);

                    // F-09 + F-10：新建一窗测试切库不串 pending_open_notes 且切库失败不撕裂旧态
                    let win = HortusWindow::new_with_services(
                        &app_done,
                        CliOptions {
                            vault: Some(vault_a_done.clone()),
                            open_notes: vec!["shared.md".into()],
                            ..Default::default()
                        },
                        Some(Arc::clone(&svcs_done)),
                    );
                    win.present();
                    let inner = Rc::clone(&win.inner);
                    // 等待 win 的 initialize_services_async 启动 vault_a 打开后（尚在扫描前）立刻切去 vault_b：
                    // 原挂在 vault_a 的 pending_open_notes("shared.md") 绝不得串开 vault_b/shared.md
                    assert!(wait_until(4000, || inner.state.borrow().vault_switch_gen >= 1).await);
                    inner.open_vault_path(vault_b_done.clone());
                    let vb_canon = std::fs::canonicalize(&vault_b_done)
                        .unwrap_or_else(|_| vault_b_done.clone());
                    assert!(
                        wait_until(6000, || {
                            inner.state.borrow().scan_complete
                                && inner
                                    .state
                                    .borrow()
                                    .vault_root()
                                    .as_deref()
                                    .map(|r| {
                                        std::fs::canonicalize(r)
                                            .unwrap_or_else(|_| PathBuf::from(r))
                                    })
                                    .as_ref()
                                    == Some(&vb_canon)
                        })
                        .await
                    );
                    assert!(
                        !inner.state.borrow().tabs.contains_key("shared.md"),
                        "pending_open_notes bound to vault A must NOT leak into vault B"
                    );
                    inner.open_note_at("b-only.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("b-only.md")
                                .is_some_and(|t| t.source_loaded)
                        })
                        .await
                    );

                    // F-10：切到不存在文件夹失败后，窗口保持一致的 vault_b 上下文（不出现无 vault_ctx 却挂旧标题/旧面板的撕裂态）
                    let prev_root = inner.state.borrow().vault_root();
                    let prev_subtitle = inner.panels().folder_name_label.label().to_string();
                    inner.open_vault_path(missing_done);
                    assert!(
                        wait_until(4000, || {
                            inner.state.borrow().pending_vault_root.is_none()
                                && inner.state.borrow().last_toast.is_some()
                        })
                        .await
                    );
                    assert_eq!(inner.state.borrow().vault_root(), prev_root);
                    assert_eq!(
                        inner.panels().folder_name_label.label().as_str(),
                        prev_subtitle
                    );
                    assert!(inner.state.borrow().tabs.contains_key("b-only.md"));

                    *passed_done.borrow_mut() = true;
                    inner.state.borrow_mut().close_approved = true;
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

struct DummyBridge {
    id: u64,
    alive: bool,
}

impl WindowBridge for DummyBridge {
    fn on_dark_changed(&self) {}
    fn on_config_changed(&self, _config: &ConfigSnapshot) {}
    fn on_vault_written(&self, _vault_root: &str, _changed_paths: &[String]) {}
    fn on_vault_renamed(&self, _vault_root: &str, _renames: &[VaultRenameEvent]) {}
    fn session_entry(&self) -> Option<WindowSessionEntry> {
        Some(WindowSessionEntry {
            id: format!("w-{}", self.id),
            path: "/tmp/v".into(),
            tabs: Vec::new(),
            selected: None,
            views: HashMap::new(),
            is_automation: false,
        })
    }
    fn is_alive(&self) -> bool {
        self.alive
    }
}

#[test]
fn f12_f13_f14_standalone_watch_reconcile_async_services_off_main_and_registry_isolation() {
    // F-14：双 WindowRegistry 实例严格隔离，互不 ID 碰撞、互不误注销
    let reg_a = Arc::new(WindowRegistry::new());
    let reg_b = Arc::new(WindowRegistry::new());
    let id_a = reg_a.allocate_id();
    let id_b = reg_b.allocate_id();
    assert_ne!(
        id_a, id_b,
        "allocated IDs must never collide across registries"
    );
    let tok_a = reg_a.register_with_token(
        id_a,
        DummyBridge {
            id: id_a,
            alive: true,
        },
    );
    let tok_b = reg_b.register_with_token(
        id_b,
        DummyBridge {
            id: id_b,
            alive: true,
        },
    );
    assert_eq!(reg_a.live_count(), 1);
    assert_eq!(reg_b.live_count(), 1);
    // 用错误令牌无法误注销，注销 B 不影响 A
    reg_a.unregister_checked(id_a, tok_b);
    assert_eq!(reg_a.live_count(), 1);
    reg_b.unregister_checked(id_b, tok_b);
    assert_eq!(reg_b.live_count(), 0);
    assert_eq!(reg_a.live_count(), 1);
    reg_a.unregister_checked(id_a, tok_a);
    assert_eq!(reg_a.live_count(), 0);

    // F-12 + F-13 + F-14（GTK 虚拟屏）：单文件监听对账 + 应用级单飞异步初始化（off_main == true）
    run_on_gtk_test_thread(
        "f12_f13_f14_standalone_watch_reconcile_async_services_off_main_and_registry_isolation",
        || {
            crate::platform::fonts::mark_main_thread();
            let tmp = tempfile::tempdir().unwrap();
            let solo = tmp.path().join("watch-test.md");
            std::fs::write(&solo, "v1 initial\n").unwrap();

            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF12F13F14")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let solo_act = solo.clone();

            app.connect_activate(move |app| {
                let gtk_main_tid = std::thread::current().id();
                // F-13 + F-14：并发两次 request_shared_app_services 必须汇聚为同一 Arc<AppServices>，且在后台线程初始化（含 KaTeX 字体注册）
                let first_svcs: Rc<RefCell<Option<Arc<AppServices>>>> = Rc::new(RefCell::new(None));
                let second_svcs: Rc<RefCell<Option<Arc<AppServices>>>> =
                    Rc::new(RefCell::new(None));
                let f1 = Rc::clone(&first_svcs);
                let f2 = Rc::clone(&second_svcs);
                crate::services::app_services::request_shared_app_services(app, move |res| {
                    if let Ok((svcs, _)) = res {
                        *f1.borrow_mut() = Some(svcs);
                    }
                });
                crate::services::app_services::request_shared_app_services(app, move |res| {
                    if let Ok((svcs, _)) = res {
                        *f2.borrow_mut() = Some(svcs);
                    }
                });

                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let solo_done = solo_act.clone();
                let _hold = app.hold();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    let _keep_alive = _hold;
                    assert!(
                        wait_until(6000, || {
                            first_svcs.borrow().is_some() && second_svcs.borrow().is_some()
                        })
                        .await
                    );
                    let s1 = first_svcs.borrow().clone().unwrap();
                    let s2 = second_svcs.borrow().clone().unwrap();
                    assert!(
                        Arc::ptr_eq(&s1, &s2),
                        "concurrent app service requests must share one Arc<AppServices> & WindowRegistry"
                    );
                    let init_tid = crate::services::app_services::last_async_init_thread_id();
                    assert!(
                        init_tid.is_some() && init_tid != Some(gtk_main_tid),
                        "AppServices::init_blocking (and KaTeX font registration) must run off GTK main thread: init={init_tid:?} main={gtk_main_tid:?}"
                    );

                    // F-12：打开单文件并在加载后立即外部写入，验证先建监听+对账能捕获更新
                    let report = route_open_targets(
                        &app_done,
                        std::slice::from_ref(&solo_done),
                        Some(Arc::clone(&s1)),
                        &CliOptions::default(),
                    );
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
                    std::fs::write(&solo_done, "v2 external atomic update\n").unwrap();
                    assert!(
                        wait_until(5000, || {
                            sa_win
                                .state
                                .borrow()
                                .tabs
                                .get(&sa_key)
                                .is_some_and(|t| t.text.contains("v2 external atomic update"))
                        })
                        .await,
                        "standalone watch must receive external file updates"
                    );

                    *passed_done.borrow_mut() = true;
                    sa_win.state.borrow_mut().close_approved = true;
                    sa_win.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f15_f16_f17_f18_f19_breakpoint_multigroup_close_flush_ref_cycles_and_automation_guard() {
    run_on_gtk_test_thread(
        "f15_f16_f17_f18_f19_breakpoint_multigroup_close_flush_ref_cycles_and_automation_guard",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("a.md"), "# A\n").unwrap();

            let services = make_test_services(&tmp);
            // F-16：预置合法多组 layout.toml（左侧两个分组）
            let mut regions = BTreeMap::new();
            regions.insert(
                "left".to_string(),
                RegionLayout {
                    groups: vec![
                        PanelGroup {
                            id: "left-top".into(),
                            tabs: vec!["files".into(), "search".into()],
                            selected: "files".into(),
                        },
                        PanelGroup {
                            id: "left-bottom".into(),
                            tabs: vec!["tags".into()],
                            selected: "tags".into(),
                        },
                    ],
                    visible: Some(true),
                    size: 260.0,
                },
            );
            regions.insert(
                "right".to_string(),
                RegionLayout {
                    groups: vec![PanelGroup {
                        id: "right-main".into(),
                        tabs: vec![
                            "outline".into(),
                            "backlinks".into(),
                            "changes".into(),
                            "agent".into(),
                            "terminal".into(),
                        ],
                        selected: "outline".into(),
                    }],
                    visible: Some(true),
                    size: 300.0,
                },
            );
            regions.insert(
                "bottom".to_string(),
                RegionLayout {
                    groups: Vec::new(),
                    visible: Some(false),
                    size: 230.0,
                },
            );
            let multi_layout = LayoutState { regions };
            services
                .core
                .save_layout(serde_json::to_string(&multi_layout).unwrap())
                .unwrap();

            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF15ToF19")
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
                let svcs_done = Arc::clone(&svcs_act);
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(
                        wait_until(6000, || {
                            inner.state.borrow().scan_complete && inner.state.borrow().layout_loaded
                        })
                        .await
                    );

                    // F-15：模拟窄窗 Breakpoint 折叠 left_split/right_split，不覆写 left_user_visible/right_user_visible，且退出折叠后恢复
                    assert!(inner.state.borrow().left_user_visible);
                    assert!(inner.state.borrow().right_user_visible);
                    inner.left_split.set_collapsed(true);
                    inner.right_split.set_collapsed(true);
                    inner.left_split.set_show_sidebar(false);
                    inner.right_split.set_show_sidebar(false);
                    assert!(
                        inner.state.borrow().left_user_visible
                            && inner.state.borrow().right_user_visible,
                        "collapsed breakpoint must NOT overwrite user_visible"
                    );
                    assert!(
                        inner.state.borrow().layout_save_source.is_none(),
                        "collapsed show-sidebar change must NOT schedule layout save"
                    );
                    inner.left_split.set_collapsed(false);
                    inner.right_split.set_collapsed(false);
                    assert!(
                        inner.left_split.shows_sidebar() && inner.right_split.shows_sidebar(),
                        "widening out of collapsed state must restore user_visible intent"
                    );

                    // F-16 + F-17：仅调宽左侧栏后 < 120 ms 直接关窗，验证防抖被冲刷落盘且多组结构无损保留
                    inner.apply_sidebar_widths(345.0, 300.0);
                    inner.schedule_layout_save();
                    assert!(inner.state.borrow().layout_save_source.is_some());

                    // F-18：文件树右键 Popover 多轮创建并关闭后 WeakRef::upgrade().is_none()（零强引用环）
                    for round in 0..3 {
                        let pop = inner.show_tree_context_menu(
                            inner.panels().vault_tree.widget().clone().upcast(),
                            "a.md",
                            false,
                        );
                        let w = pop.downgrade();
                        let child_w = pop.child().unwrap().downgrade();
                        glib::timeout_future(Duration::from_millis(60)).await;
                        pop.popdown();
                        drop(pop);
                        let released = wait_until(2000, || {
                            w.upgrade().is_none() && child_w.upgrade().is_none()
                        })
                        .await;
                        assert!(
                            released,
                            "round {round}: file tree context menu Popover leaked (pop_alive={} parent={:?} visible={:?} child_alive={})",
                            w.upgrade().is_some(),
                            w.upgrade().and_then(|p| p.parent()).is_some(),
                            w.upgrade().map(|p| p.is_visible()),
                            child_w.upgrade().is_some(),
                        );
                    }

                    // F-19：派生窗口继承 automation_mode，且自动化模式下未隔离默认配置目录时禁止写盘
                    inner.state.borrow_mut().automation_mode = true;
                    let derived = inner.open_new_window_with_vault(None).unwrap();
                    assert!(
                        derived.inner.is_automation_mode(),
                        "derived window must inherit parent automation_mode"
                    );
                    assert!(
                        should_block_automation_config_write_with(true, None, |key| {
                            (key == "HOME").then(|| PathBuf::from("/home/tester"))
                        }),
                        "automation mode without isolated HORTUS_CONFIG_DIR must block writes to default ~/.config/hortus"
                    );
                    assert!(
                        should_block_automation_config_write_with(true, None, |key| match key {
                            "HOME" => Some(PathBuf::from("/home/tester")),
                            "HORTUS_CONFIG_DIR" => Some(PathBuf::from("/home/tester/.config/hortus")),
                            _ => None,
                        }),
                        "automation mode pointing HORTUS_CONFIG_DIR at ~/.config/hortus must still block writes"
                    );
                    assert!(
                        !should_block_automation_config_write(true, Some(svcs_done.core.as_ref())),
                        "automation mode with isolated temp WorkspaceCore may persist for tests"
                    );
                    derived.inner.state.borrow_mut().close_approved = true;
                    derived.inner.window.close();
                    inner.state.borrow_mut().automation_mode = false;

                    // 记录拖拽手柄 WeakRef（F-18）后立即关窗触发 F-17 冲刷
                    let left_handle_weak = inner.left_resize_handle.downgrade();
                    let right_handle_weak = inner.right_resize_handle.downgrade();
                    inner.state.borrow_mut().close_approved = true;
                    inner.window.close();
                    drop(inner);
                    drop(win);

                    // 等待后台布局写入完成并校验 F-16 多组 + F-17 最新宽度 345.0 落盘
                    assert!(
                        wait_until(4000, || !crate::window::actions::layout_write_pending()).await
                    );
                    let saved_json = svcs_done.core.layout_json().unwrap().unwrap();
                    let saved_layout: LayoutState = serde_json::from_str(&saved_json).unwrap();
                    let saved_left = saved_layout.regions.get("left").unwrap();
                    assert!(
                        (saved_left.size - 345.0).abs() < 1.0,
                        "flushed layout on close must persist latest width 345.0, got {}",
                        saved_left.size
                    );
                    assert_eq!(saved_left.visible, Some(true));
                    assert_eq!(
                        saved_left.groups.len(),
                        2,
                        "multi-group layout.toml must NOT be flattened on width resize"
                    );
                    assert_eq!(saved_left.groups[0].id, "left-top");
                    assert_eq!(saved_left.groups[1].id, "left-bottom");

                    // 等待主循环排空后核验两侧拖拽手柄 WeakRef 全部回收（F-18）
                    assert!(
                        wait_until(3000, || {
                            left_handle_weak.upgrade().is_none()
                                && right_handle_weak.upgrade().is_none()
                        })
                        .await,
                        "sidebar resize handles must be released without GTK ref cycles"
                    );

                    *passed_done.borrow_mut() = true;
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f23_f24_f25_f26_f41_f42_panels_focus_changes_terminal_and_diagram_overlay_guards() {
    run_on_gtk_test_thread(
        "f23_f24_f25_f26_f41_f42_panels_focus_changes_terminal_and_diagram_overlay_guards",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault-a");
            let vault_b = tmp.path().join("vault-b");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(
                vault_a.join("README.md"),
                "# A\n\n```mermaid\ngraph TD\n  A --> B\n```\n",
            )
            .unwrap();
            std::fs::write(vault_a.join("linker.md"), "See [[README]]\n").unwrap();
            std::fs::write(vault_b.join("README.md"), "# B\n").unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAGroup4")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let va_act = vault_a.clone();
            let vb_act = vault_b.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(va_act.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&svcs_act)),
                );
                win.present();
                let inner = Rc::clone(&win.inner);
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let vb_done = vb_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(wait_until(6000, || inner.state.borrow().scan_complete).await);
                    inner.open_note_at("README.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("README.md")
                                .is_some_and(|t| t.source_loaded && t.reading_loaded)
                        })
                        .await
                    );

                    // F-23：反链加载出 Vault A 的 README.md 反链，切去 Vault B 同名 README.md 后绝不残留旧反链
                    inner.panels().backlinks_panel.update(Some("README.md".into()), true);
                    assert!(
                        wait_until(4000, || inner.panels().backlinks_panel.test_snapshot().1 >= 1).await,
                        "Vault A README.md must have backlink from linker.md"
                    );
                    let (qo_gen_before, _) = inner.panels().quick_open.test_generation_and_hits();

                    // F-24：焦点在 AgentPanel 输入框或模态对话框时，Ctrl+/ 捕获器与 win.toggle-source-mode 均放行不切换源码态
                    inner.panels().agent_panel.set_profiles(
                        vec![hortus_config::AgentProfile {
                            id: "test-agent".into(),
                            name: "Test Agent".into(),
                            command: "true".into(),
                            args: Vec::new(),
                            adapter: Some("acp".into()),
                            home_mode: Some("native".into()),
                            env: BTreeMap::new(),
                            env_unset: Vec::new(),
                            proxy: None,
                        }],
                        Some("test-agent".into()),
                    );
                    inner.activate_static_tool(StaticToolKind::Agent);
                    glib::timeout_future(Duration::from_millis(40)).await;
                    inner.panels().agent_panel.focus_input();
                    glib::timeout_future(Duration::from_millis(40)).await;
                    let focused_in_agent = gtk4::prelude::GtkWindowExt::focus(&inner.window)
                        .is_some_and(|f| {
                            let root: &gtk4::Widget = inner.panels().agent_panel.root().upcast_ref();
                            f == *root || f.is_ancestor(root)
                        });
                    assert!(
                        focused_in_agent,
                        "AgentPanel input_view must hold GTK window focus for F-24 check"
                    );
                    let src_before = inner
                        .state
                        .borrow()
                        .tabs
                        .get("README.md")
                        .unwrap()
                        .source_mode;
                    let prop = inner.handle_source_mode_shortcut_capture(
                        gdk::Key::slash,
                        gdk::ModifierType::CONTROL_MASK,
                    );
                    assert_eq!(prop, glib::Propagation::Proceed);
                    let _ = gtk4::prelude::WidgetExt::activate_action(
                        &inner.window,
                        "win.toggle-source-mode",
                        None,
                    );
                    glib::timeout_future(Duration::from_millis(30)).await;
                    assert_eq!(
                        inner
                            .state
                            .borrow()
                            .tabs
                            .get("README.md")
                            .unwrap()
                            .source_mode,
                        src_before,
                        "Ctrl+/ while focus is in AgentPanel TextView must NOT toggle source mode"
                    );

                    // 模态 AdwDialog 打开时同样阻止 Ctrl+/
                    let modal = adw::AlertDialog::builder().heading("Modal").build();
                    modal.add_response("ok", "OK");
                    modal.present(Some(&inner.window));
                    glib::timeout_future(Duration::from_millis(30)).await;
                    let prop_modal = inner.handle_source_mode_shortcut_capture(
                        gdk::Key::slash,
                        gdk::ModifierType::CONTROL_MASK,
                    );
                    assert_eq!(prop_modal, glib::Propagation::Proceed);
                    modal.force_close();
                    glib::timeout_future(Duration::from_millis(30)).await;

                    // F-42：图表专注浮层打开期间拦阻后台 close-tab 与 find-in-note
                    inner.open_focus_mode("README.md", 1);
                    assert!(inner.focus.is_open());
                    let _ = gtk4::prelude::WidgetExt::activate_action(
                        &inner.window,
                        "win.close-tab",
                        None,
                    );
                    let _ = gtk4::prelude::WidgetExt::activate_action(
                        &inner.window,
                        "win.find-in-note",
                        None,
                    );
                    glib::timeout_future(Duration::from_millis(40)).await;
                    assert!(
                        inner.state.borrow().tabs.contains_key("README.md"),
                        "Ctrl+W while FocusController is open must NOT close background tab"
                    );
                    assert!(
                        !inner
                            .state
                            .borrow()
                            .tabs
                            .get("README.md")
                            .unwrap()
                            .find
                            .is_open(),
                        "Ctrl+F while FocusController is open must NOT open background FindBar"
                    );
                    // 若源页被强制关闭，专注浮层必须自动退出
                    let readme_page = inner
                        .state
                        .borrow()
                        .tabs
                        .get("README.md")
                        .unwrap()
                        .page
                        .clone();
                    inner.state.borrow_mut().force_close.insert("README.md".into());
                    inner.close_note_page(&readme_page);
                    assert!(
                        wait_until(3000, || !inner.focus.is_open()).await,
                        "closing source tab must close FocusController"
                    );
                    // F-23：最后一页关闭后反链清空
                    assert_eq!(inner.panels().backlinks_panel.test_snapshot().0, None);
                    assert_eq!(inner.panels().backlinks_panel.test_snapshot().1, 0);

                    // F-26：向已退出终端发送内容绝不入队旧终端也不在重启后补送，而是新建运行中终端
                    let tid1 = inner.panels().terminal_host.open_shell_in_region(PanelRegion::Right);
                    assert!(
                        wait_until(4000, || {
                            inner
                                .panels().terminal_host
                                .test_tab_state(tid1)
                                .is_some_and(|(p, _)| p == TerminalPhase::Running)
                        })
                        .await
                    );
                    inner.panels().terminal_host.test_simulate_exited(tid1, 0);
                    assert_eq!(
                        inner.panels().terminal_host.test_tab_state(tid1),
                        Some((TerminalPhase::Exited(0), 0))
                    );
                    let (sent_id, _, _) = inner
                        .panels().terminal_host
                        .send_note_path("README.md", PanelRegion::Right);
                    assert_ne!(
                        sent_id, tid1,
                        "sending to terminal when only exited terminal exists must open a fresh terminal"
                    );
                    assert_eq!(
                        inner.panels().terminal_host.test_tab_state(tid1).map(|(_, q)| q),
                        Some(0),
                        "exited terminal must have zero queued pending_feeds"
                    );
                    // 手动重启旧终端后仍零旧负载
                    inner.panels().terminal_host.test_restart_tab(tid1);
                    assert_eq!(
                        inner.panels().terminal_host.test_tab_state(tid1).map(|(_, q)| q),
                        Some(0)
                    );

                    // F-25 + F-23：切换到 Vault B 后，旧库回滚结果不污染新库，且 QuickOpen/Backlinks 代号递增
                    let (old_vault_opt, old_rb_gen, _, _) =
                        inner.panels().changes_panel.test_state_snapshot();
                    let old_vault = old_vault_opt.unwrap();
                    inner.open_vault_path(vb_done.clone());
                    assert!(
                        wait_until(6000, || {
                            inner.state.borrow().scan_complete
                                && inner.state.borrow().vault_root().as_deref()
                                    == Some(vb_done.to_string_lossy().as_ref())
                        })
                        .await
                    );
                    assert!(
                        inner.panels().quick_open.test_generation_and_hits().0 > qo_gen_before,
                        "QuickOpen::set_handle must bump generation on vault switch"
                    );
                    inner.open_note_at("README.md", None);
                    assert!(
                        wait_until(6000, || {
                            inner
                                .state
                                .borrow()
                                .tabs
                                .get("README.md")
                                .is_some_and(|t| t.source_loaded)
                        })
                        .await
                    );
                    inner.panels().backlinks_panel.update(Some("README.md".into()), false);
                    glib::timeout_future(Duration::from_millis(80)).await;
                    assert_eq!(
                        inner.panels().backlinks_panel.test_snapshot().1,
                        0,
                        "Vault B README.md must NOT show stale Vault A backlinks"
                    );

                    // 模拟 Vault A 迟到的回滚结果：因 vault_root 与 rollback_gen 不匹配，绝不得关闭或污染 Vault B 的 README.md
                    inner.panels().changes_panel.test_simulate_rollback_result(
                        &old_vault,
                        old_rb_gen,
                        vec!["README.md".into()],
                    );
                    glib::timeout_future(Duration::from_millis(50)).await;
                    assert!(
                        inner.state.borrow().tabs.contains_key("README.md"),
                        "stale Vault A rollback must NOT affect Vault B tab"
                    );

                    // F-41：ChangesPanel 隐藏时保存笔记置 needs_refresh_on_map，重新显示时清零并刷新
                    inner.activate_static_tool(StaticToolKind::Outline);
                    inner.panels().changes_panel.note_saved_or_reverted("README.md");
                    // 切回 Changes 面板触发刷新并清除标记
                    inner.activate_static_tool(StaticToolKind::Changes);
                    glib::timeout_future(Duration::from_millis(50)).await;
                    assert!(!inner.panels().changes_panel.test_state_snapshot().2);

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
fn f28_f29_f30_f31_f32_mixed_cli_non_utf8_flock_standalone_actions_and_non_local_uris() {
    // F-29：非 UTF-8 路径在 parse_os 中绝不 panic，且经 file:// URI 编码/解码无损往返
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let raw_path = OsString::from_vec(b"/tmp/hortus-\xff-note.md".to_vec());
        let parsed = CliOptions::parse_os([OsString::from("hortus-gtk"), raw_path.clone()])
            .expect("parse_os must accept non-UTF-8 positional paths without panicking");
        assert_eq!(parsed.open_targets.len(), 1);
        assert_eq!(parsed.open_targets[0], PathBuf::from(&raw_path));
        let uri = encode_local_file_uri(&parsed.open_targets[0]);
        assert!(uri.is_ascii() && uri.starts_with("file://"));
        assert_eq!(
            parse_open_target(&uri).unwrap(),
            parsed.open_targets[0],
            "file:// URI encode/decode must round-trip non-UTF-8 bytes losslessly"
        );
    }

    // F-30：双并发写 linux-prefs.toml（经 flock 跨进程锁）同时保留 show_format_toolbar、agent_controls 与注释
    {
        let tmp = tempfile::tempdir().unwrap();
        let prefs_path = tmp.path().join("linux-prefs.toml");
        std::fs::write(
            &prefs_path,
            "# user comment preserved\nshow_format_toolbar = true\n",
        )
        .unwrap();
        let p1 = prefs_path.clone();
        let p2 = prefs_path.clone();
        let t1 = std::thread::spawn(move || {
            for i in 0..12 {
                save_show_format_toolbar_to(&p1, i % 2 == 0).unwrap();
            }
            save_show_format_toolbar_to(&p1, false).unwrap();
        });
        let t2 = std::thread::spawn(move || {
            for i in 0..12 {
                save_agent_choices(
                    &p2,
                    "codex",
                    &AgentChoices {
                        model: Some(format!("m-{i}")),
                        thought: Some("high".into()),
                    },
                )
                .unwrap();
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let final_raw = std::fs::read_to_string(&prefs_path).unwrap();
        assert!(final_raw.contains("# user comment preserved"));
        assert!(!load_show_format_toolbar_from(&prefs_path));
        let choices = load_agent_choices(&prefs_path, "codex");
        assert_eq!(choices.model.as_deref(), Some("m-11"));
        assert_eq!(choices.thought.as_deref(), Some("high"));
    }

    // F-32：classify_open_files 拒绝非本地 URI（smb://、sftp://、http://）并并入 OpenRoutingReport.errors
    {
        let files = vec![
            gio::File::for_uri("smb://nas/share/doc.md"),
            gio::File::for_uri("sftp://host/home/a.md"),
            gio::File::for_uri("http://example.com/note.md"),
        ];
        let (targets, rejected) = classify_open_files(&files);
        assert!(targets.is_empty());
        assert_eq!(rejected.len(), 3);
        let mut report = OpenRoutingReport::failed_init(&[], String::new());
        append_rejected_uris(&mut report, &rejected);
        assert_eq!(report.errors.len(), 3);
        assert!(report.errors[0].contains("smb://nas/share/doc.md"));
    }

    // F-28 + F-29 + F-31（GTK 虚拟屏）：混合 CLI --vault A --open x.md B + 非 UTF-8 报错 + STANDALONE_DISABLED_ACTIONS 校验
    run_on_gtk_test_thread(
        "f28_f29_f31_mixed_cli_and_standalone_disabled_actions",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault-a");
            let vault_b = tmp.path().join("vault-b");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(vault_a.join("x.md"), "# X in A\n").unwrap();
            std::fs::write(vault_b.join("x.md"), "# X in B\n").unwrap();
            let solo = tmp.path().join("solo.md");
            std::fs::write(&solo, "# Solo\n").unwrap();

            let services = make_test_services(&tmp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF28F29F31")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let svcs_act = Arc::clone(&services);
            let va_act = vault_a.clone();
            let vb_act = vault_b.clone();
            let solo_act = solo.clone();

            app.connect_activate(move |app| {
                // F-28：混合 CLI --vault A --open x.md B：A 打开 x.md，B 不继承 x.md
                let opts = CliOptions::parse([
                    "hortus-gtk",
                    "--vault",
                    va_act.to_string_lossy().as_ref(),
                    "--open",
                    "x.md",
                    vb_act.to_string_lossy().as_ref(),
                ])
                .unwrap();
                let shared = RefCell::new(Some(Arc::clone(&svcs_act)));
                launch_initial_windows_with_shared(app, opts, &shared);

                // F-29：route_open_targets 对不可 UTF-8 路径给出错误且不 panic
                #[cfg(unix)]
                {
                    use std::ffi::OsString;
                    use std::os::unix::ffi::OsStringExt;
                    let bad = PathBuf::from(OsString::from_vec(b"/tmp/bad-\xff.md".to_vec()));
                    let bad_report = route_open_targets(
                        app,
                        &[bad],
                        Some(Arc::clone(&svcs_act)),
                        &CliOptions::default(),
                    );
                    assert_eq!(bad_report.errors.len(), 1);
                }

                // F-31：STANDALONE_DISABLED_ACTIONS 每一项都真实注册在窗口动作表且包含 open-agent-panel
                assert!(STANDALONE_DISABLED_ACTIONS.contains(&"open-agent-panel"));
                let sa_report = route_open_targets(
                    app,
                    std::slice::from_ref(&solo_act),
                    Some(Arc::clone(&svcs_act)),
                    &CliOptions::default(),
                );
                let sa_win = Rc::clone(&sa_report.opened_windows[0].inner);
                for action_name in STANDALONE_DISABLED_ACTIONS {
                    let act = sa_win
                        .window
                        .lookup_action(action_name)
                        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
                        .unwrap_or_else(|| {
                            panic!("STANDALONE_DISABLED_ACTIONS contains non-existent action: {action_name}")
                        });
                    assert!(
                        !act.is_enabled(),
                        "standalone action {action_name} must be disabled"
                    );
                }

                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let svcs_done = Arc::clone(&svcs_act);
                let va_done = va_act.clone();
                let vb_done = vb_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    let va_canon = std::fs::canonicalize(&va_done).unwrap();
                    let vb_canon = std::fs::canonicalize(&vb_done).unwrap();
                    assert!(
                        wait_until(6000, || {
                            let entries = svcs_done.windows.collect_session_entries();
                            let has_a = entries.iter().any(|e| {
                                std::fs::canonicalize(&e.path).ok().as_ref() == Some(&va_canon)
                                    && e.tabs.iter().any(|t| t == "x.md")
                            });
                            let has_b = entries.iter().any(|e| {
                                std::fs::canonicalize(&e.path).ok().as_ref() == Some(&vb_canon)
                            });
                            has_a && has_b
                        })
                        .await,
                        "mixed CLI must open vault A with x.md and vault B separately"
                    );
                    let entries = svcs_done.windows.collect_session_entries();
                    let b_entry = entries
                        .iter()
                        .find(|e| std::fs::canonicalize(&e.path).ok().as_ref() == Some(&vb_canon))
                        .unwrap();
                    assert!(
                        b_entry.tabs.is_empty(),
                        "vault B must NOT inherit --open x.md bound to --vault A: {:?}",
                        b_entry.tabs
                    );

                    *passed_done.borrow_mut() = true;
                    sa_win.state.borrow_mut().close_approved = true;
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

#[test]
fn f06_close_fast_sibling_during_slow_restore_preserves_tabs_and_layout() {
    run_on_gtk_test_thread(
        "f06_close_fast_sibling_during_slow_restore_preserves_tabs_and_layout",
        || {
            let temp = tempfile::tempdir().unwrap();
            let fast_root = temp.path().join("fast");
            let slow_root = temp.path().join("slow");
            std::fs::create_dir(&fast_root).unwrap();
            std::fs::create_dir(&slow_root).unwrap();
            std::fs::write(slow_root.join("keep.md"), "retain this tab\n").unwrap();
            let services = make_test_services(&temp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF06CloseDuringRestore")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let observed = Rc::new(RefCell::new(None));
            let observed_activation = Rc::clone(&observed);
            app.connect_activate(move |app| {
                let fast = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(fast_root.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                fast.present();
                let app = app.clone();
                let services = Arc::clone(&services);
                let slow_root = slow_root.clone();
                let observed = Rc::clone(&observed_activation);
                glib::MainContext::default().spawn_local(async move {
                    assert!(wait_until(6000, || fast.inner.state.borrow().scan_complete).await);
                    let slow = HortusWindow::new_with_services(
                        &app,
                        CliOptions {
                            vault: Some(slow_root.clone()),
                            ..Default::default()
                        },
                        Some(Arc::clone(&services)),
                    );
                    let slow_id = slow.inner.state.borrow().window_id.clone();
                    {
                        let mut state = slow.inner.state.borrow_mut();
                        state.pending_vault_root = Some(slow_root.to_string_lossy().into_owned());
                        state.suppressing_session_save = true;
                        state.initial_tabs_override_root = Some(slow_root.canonicalize().unwrap());
                        state.initial_tabs_override =
                            Some(crate::window::state::RestoredTabsOverride {
                                tabs: vec!["keep.md".into()],
                                selected: Some("keep.md".into()),
                                views: HashMap::from([("keep.md".into(), "editing".into())]),
                            });
                    }
                    let slow_layout = serde_json::json!({
                        "regions": {
                            "left": {
                                "groups": [{ "id": "slow-left", "tabs": ["files", "tags"], "selected": "files" }],
                                "visible": true,
                                "size": 284.0
                            },
                            "right": {
                                "groups": [{ "id": "slow-right", "tabs": ["outline"], "selected": "outline" }],
                                "visible": true,
                                "size": 318.0
                            },
                            "bottom": {
                                "groups": [],
                                "visible": false,
                                "size": 200.0
                            }
                        }
                    });
                    let seed = serde_json::json!({
                        "last_vault": slow_root,
                        "windows": [
                            {
                                "id": slow_id,
                                "path": slow_root,
                                "tabs": ["keep.md"],
                                "selected": "keep.md",
                                "views": {"keep.md": "editing"},
                                "frame": {"x": 24.0, "y": 36.0, "width": 1120.0, "height": 740.0, "screen": null},
                                "visible": {"left": true, "right": true},
                                "layout": slow_layout
                            }
                        ]
                    });
                    services.core.save_window_session(seed.to_string()).unwrap();

                    let persist = Arc::clone(&services.core);
                    let weak_slow = Rc::downgrade(&slow.inner);
                    let fast_window = fast.inner.window.clone();
                    let app_on_attach = app.clone();
                    slow.inner.panels().folder_name_label.connect_notify_local(
                        Some("label"),
                        move |_, _| {
                            let slow = weak_slow.upgrade().unwrap();
                            {
                                let state = slow.state.borrow();
                                if state.vault_ctx.is_none()
                                    || state.scan_complete
                                    || observed.borrow().is_some()
                                {
                                    return;
                                }
                                assert!(state.suppressing_session_save && state.tabs.is_empty());
                            }
                            fast_window.close();
                            let snapshot: serde_json::Value =
                                serde_json::from_str(&persist.session_json().unwrap()).unwrap();
                            let slow_entry = snapshot["windows"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|entry| entry["id"] == slow_id)
                                .cloned();
                            let phase2_ok = slow_entry.as_ref().is_some_and(|entry| {
                                entry["tabs"] == serde_json::json!(["keep.md"])
                                    && entry["selected"] == "keep.md"
                                    && entry["views"]["keep.md"] == "editing"
                                    && entry["frame"]["width"] == 1120.0
                                    && entry["visible"]["left"] == true
                                    && entry["layout"]["regions"]["left"]["size"] == 284.0
                                    && entry["layout"]["regions"]["right"]["size"] == 318.0
                            });

                            // 同步验证 Phase 3：initial_tabs_override 已 take、restoring_expected_tabs 仍非空时
                            // build_session_entry 依旧返回完整 restoring_session_snapshot。
                            let phase3_ok = {
                                let mut st = slow.state.borrow_mut();
                                let ov = st.initial_tabs_override.take().unwrap();
                                st.restoring_expected_tabs.insert("keep.md".into());
                                st.restoring_session_snapshot = Some(ov);
                                drop(st);
                                slow.build_session_entry().is_some_and(|e| {
                                    e.tabs == vec!["keep.md".to_string()]
                                        && e.selected.as_deref() == Some("keep.md")
                                        && e.views.get("keep.md").map(String::as_str)
                                            == Some("editing")
                                })
                            };

                            *observed.borrow_mut() = Some((phase2_ok, phase3_ok));
                            slow.state.borrow_mut().close_approved = true;
                            slow.window.close();
                            app_on_attach.quit();
                        },
                    );
                    slow.present();
                });
            });
            let app_timeout = app.clone();
            let timeout =
                glib::timeout_add_local_once(Duration::from_secs(10), move || app_timeout.quit());
            app.run_with_args(&Vec::<String>::new());
            if observed.borrow().is_some() {
                timeout.remove();
            }
            let (phase2_ok, phase3_ok) = observed
                .borrow()
                .expect("slow window attached before opening restored tabs");
            assert!(
                phase2_ok,
                "closing a sibling must preserve pending restored tabs and non-null frame/visible/layout"
            );
            assert!(
                phase3_ok,
                "build_session_entry must preserve full restoring_session_snapshot while restoring_expected_tabs is non-empty"
            );
        },
    );
}

#[test]
fn f06_close_sibling_while_missing_vault_switch_is_pending() {
    run_on_gtk_test_thread(
        "f06_close_sibling_while_missing_vault_switch_is_pending",
        || {
            let temp = tempfile::tempdir().unwrap();
            let fast_root = temp.path().join("fast");
            let slow_root = temp.path().join("slow");
            std::fs::create_dir(&fast_root).unwrap();
            std::fs::create_dir(&slow_root).unwrap();
            std::fs::write(slow_root.join("keep.md"), "retain this tab\n").unwrap();
            std::fs::write(slow_root.join("second.md"), "secondary tab\n").unwrap();
            let services = make_test_services(&temp);
            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF06CloseDuringFailedSwitch")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let observed = Rc::new(RefCell::new(None));
            let observed_activation = Rc::clone(&observed);
            app.connect_activate(move |app| {
                let fast = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(fast_root.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                fast.present();
                let app = app.clone();
                let services = Arc::clone(&services);
                let slow_root = slow_root.clone();
                let observed = Rc::clone(&observed_activation);
                glib::MainContext::default().spawn_local(async move {
                    assert!(wait_until(6000, || fast.inner.state.borrow().scan_complete).await);
                    let slow = HortusWindow::new_with_services(
                        &app,
                        CliOptions {
                            vault: Some(slow_root.clone()),
                            ..Default::default()
                        },
                        Some(Arc::clone(&services)),
                    );
                    let slow_id = slow.inner.state.borrow().window_id.clone();
                    {
                        let mut state = slow.inner.state.borrow_mut();
                        state.pending_vault_root = Some(slow_root.to_string_lossy().into_owned());
                        state.suppressing_session_save = true;
                        state.initial_tabs_override_root = Some(slow_root.canonicalize().unwrap());
                        state.initial_tabs_override =
                            Some(crate::window::state::RestoredTabsOverride {
                                tabs: vec!["keep.md".into()],
                                selected: Some("keep.md".into()),
                                views: HashMap::from([("keep.md".into(), "editing".into())]),
                            });
                    }
                    let slow_layout = serde_json::json!({
                        "regions": {
                            "left": {
                                "groups": [{ "id": "slow-left", "tabs": ["files", "tags"], "selected": "files" }],
                                "visible": true,
                                "size": 284.0
                            },
                            "right": {
                                "groups": [{ "id": "slow-right", "tabs": ["outline"], "selected": "outline" }],
                                "visible": true,
                                "size": 318.0
                            },
                            "bottom": {
                                "groups": [],
                                "visible": false,
                                "size": 200.0
                            }
                        }
                    });
                    let seed = serde_json::json!({
                        "last_vault": slow_root,
                        "windows": [
                            {
                                "id": slow_id,
                                "path": slow_root,
                                "tabs": ["keep.md"],
                                "selected": "keep.md",
                                "views": {"keep.md": "editing"},
                                "frame": {"x": 24.0, "y": 36.0, "width": 1120.0, "height": 740.0, "screen": null},
                                "visible": {"left": true, "right": true},
                                "layout": slow_layout
                            }
                        ]
                    });
                    services.core.save_window_session(seed.to_string()).unwrap();

                    let persist = Arc::clone(&services.core);
                    let weak_slow = Rc::downgrade(&slow.inner);
                    let fast_window = fast.inner.window.clone();
                    let app_on_attach = app.clone();
                    let slow_root_on_attach = slow_root.clone();
                    slow.inner.panels().folder_name_label.connect_notify_local(
                        Some("label"),
                        move |_, _| {
                            let slow = weak_slow.upgrade().unwrap();
                            {
                                let state = slow.state.borrow();
                                if state.vault_ctx.is_none()
                                    || state.scan_complete
                                    || observed.borrow().is_some()
                                {
                                    return;
                                }
                                assert!(state.suppressing_session_save && state.tabs.is_empty());
                            }
                            let old_root = slow.state.borrow().vault_root().unwrap();
                            let missing_root = PathBuf::from(&old_root).join("nonexistent-vault");
                            slow.state.borrow_mut().last_toast = None;
                            assert!(!missing_root.exists());
                            slow.open_vault_path(missing_root.clone());
                            assert!(slow.state.borrow().window_close_inflight);
                            fast_window.close();
                            assert!(!fast_window.is_visible());

                            let snapshot: serde_json::Value =
                                serde_json::from_str(&persist.session_json().unwrap()).unwrap();
                            let slow_entry = snapshot["windows"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|entry| entry["id"] == slow_id)
                                .cloned();
                            let phase2_ok = slow_entry.as_ref().is_some_and(|entry| {
                                entry["tabs"] == serde_json::json!(["keep.md"])
                                    && entry["selected"] == "keep.md"
                                    && entry["views"]["keep.md"] == "editing"
                                    && entry["frame"]["width"] == 1120.0
                                    && entry["visible"]["left"] == true
                                    && entry["layout"]["regions"]["left"]["size"] == 284.0
                                    && entry["layout"]["regions"]["right"]["size"] == 318.0
                            });

                            let observed = Rc::clone(&observed);
                            let app = app_on_attach.clone();
                            let persist = Arc::clone(&persist);
                            let slow_id = slow_id.clone();
                            let slow_root_check = slow_root_on_attach.clone();
                            glib::MainContext::default().spawn_local(async move {
                                let _quit = AppQuitGuard(app);
                                assert!(
                                    wait_until(5000, || {
                                        let state = slow.state.borrow();
                                        state.pending_vault_root.is_none()
                                            && !state.window_close_inflight
                                            && state.scan_complete
                                            && state.last_toast.is_some()
                                    })
                                    .await
                                );
                                let live_tab_retained = slow.state.borrow().tabs.contains_key("keep.md");
                                let same_vault =
                                    slow.state.borrow().vault_root().as_deref() == Some(old_root.as_str());
                                let disk: serde_json::Value =
                                    serde_json::from_str(&persist.session_json().unwrap()).unwrap();
                                let saved_tab_retained =
                                    disk["windows"].as_array().unwrap().iter().any(|entry| {
                                        entry["id"] == slow_id
                                            && entry["tabs"] == serde_json::json!(["keep.md"])
                                            && entry["selected"] == "keep.md"
                                            && entry["views"]["keep.md"] == "editing"
                                            && entry["frame"]["width"] == 1120.0
                                            && entry["visible"]["left"] == true
                                            && entry["layout"]["regions"]["left"]["size"] == 284.0
                                            && entry["layout"]["regions"]["right"]["size"] == 318.0
                                    });
                                assert!(same_vault);

                                // 等待原库恢复彻底收口并解除恢复抑制，验证编辑态与磁盘会话仍完整保留。
                                assert!(
                                    wait_until(5000, || {
                                        let state = slow.state.borrow();
                                        !state.suppressing_session_save
                                            && state.restoring_expected_tabs.is_empty()
                                            && state
                                                .tabs
                                                .get("keep.md")
                                                .is_some_and(|t| t.source_loaded && t.editing)
                                    })
                                    .await
                                );
                                let settled_disk: serde_json::Value =
                                    serde_json::from_str(&persist.session_json().unwrap()).unwrap();
                                let settled_disk_ok =
                                    settled_disk["windows"].as_array().unwrap().iter().any(|entry| {
                                        entry["id"] == slow_id
                                            && entry["tabs"] == serde_json::json!(["keep.md"])
                                            && entry["selected"] == "keep.md"
                                            && entry["views"]["keep.md"] == "editing"
                                            && entry["frame"]["width"] == 1120.0
                                            && entry["visible"]["left"] == true
                                            && entry["layout"]["regions"]["left"]["size"] == 284.0
                                            && entry["layout"]["regions"]["right"]["size"] == 318.0
                                    });

                                // 同步覆盖另一时序：原库 scan_complete 已达成、但初始恢复项因候选切库加锁被推迟，
                                // 候选失败解锁后必须按原顺序继续恢复多标签、选中首项并解除恢复抑制落盘。
                                {
                                    let mut state = slow.state.borrow_mut();
                                    state.suppressing_session_save = true;
                                    state.initial_tabs_override_root =
                                        Some(slow_root_check.canonicalize().unwrap());
                                    state.initial_tabs_override =
                                        Some(crate::window::state::RestoredTabsOverride {
                                            tabs: vec!["keep.md".into(), "second.md".into()],
                                            selected: Some("keep.md".into()),
                                            views: HashMap::from([
                                                ("keep.md".into(), "editing".into()),
                                                ("second.md".into(), "reading".into()),
                                            ]),
                                        });
                                    state.last_toast = None;
                                }
                                slow.open_vault_path(missing_root);
                                assert!(slow.state.borrow().window_close_inflight);
                                assert!(
                                    wait_until(5000, || {
                                        let state = slow.state.borrow();
                                        state.pending_vault_root.is_none()
                                            && !state.window_close_inflight
                                            && state.last_toast.is_some()
                                            && !state.suppressing_session_save
                                            && state.restoring_expected_tabs.is_empty()
                                            && state
                                                .tabs
                                                .get("second.md")
                                                .is_some_and(|t| t.source_loaded)
                                    })
                                    .await
                                );
                                let deferred_ok = slow.active_tab_path().as_deref() == Some("keep.md")
                                    && slow.state.borrow().tabs.contains_key("second.md");

                                *observed.borrow_mut() = Some(
                                    phase2_ok
                                        && live_tab_retained
                                        && saved_tab_retained
                                        && settled_disk_ok
                                        && deferred_ok,
                                );
                                slow.state.borrow_mut().close_approved = true;
                                slow.window.close();
                            });
                        },
                    );
                    slow.present();
                });
            });
            let app_timeout = app.clone();
            let timeout =
                glib::timeout_add_local_once(Duration::from_secs(12), move || app_timeout.quit());
            app.run_with_args(&Vec::<String>::new());
            if observed.borrow().is_some() {
                timeout.remove();
            }
            assert_eq!(
                *observed.borrow(),
                Some(true),
                "closing a sibling during a failed candidate switch must preserve and finish the still-active vault's pending restore snapshot"
            );
        },
    );
}

#[test]
fn f06_close_before_slow_vault_attaches() {
    run_on_gtk_test_thread("f06_close_before_slow_vault_attaches", || {
        let temp = tempfile::tempdir().unwrap();
        let fast_root = temp.path().join("fast");
        let slow_root = temp.path().join("slow");
        std::fs::create_dir(&fast_root).unwrap();
        std::fs::create_dir(&slow_root).unwrap();
        std::fs::write(slow_root.join("keep.md"), "synthetic note\n").unwrap();
        let services = make_test_services(&temp);
        let app = adw::Application::builder()
            .application_id("org.hortus.test.L31PreAF06BeforeVault")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let observed = Rc::new(RefCell::new(None));
        let observed_cb = Rc::clone(&observed);
        app.connect_activate(move |app| {
            let fast = HortusWindow::new_with_services(
                app,
                CliOptions {
                    vault: Some(fast_root.clone()),
                    ..Default::default()
                },
                Some(Arc::clone(&services)),
            );
            fast.present();
            let app = app.clone();
            let services = Arc::clone(&services);
            let slow_root = slow_root.clone();
            let observed = Rc::clone(&observed_cb);
            glib::MainContext::default().spawn_local(async move {
                let _quit = AppQuitGuard(app.clone());
                assert!(wait_until(8000, || fast.inner.state.borrow().scan_complete).await);
                let slow = HortusWindow::new_with_services(
                    &app,
                    CliOptions {
                        vault: Some(slow_root.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                let slow_id = slow.inner.state.borrow().window_id.clone();
                {
                    let mut state = slow.inner.state.borrow_mut();
                    state.suppressing_session_save = true;
                    state.initial_tabs_override_root = Some(slow_root.canonicalize().unwrap());
                    state.initial_tabs_override =
                        Some(crate::window::state::RestoredTabsOverride {
                            tabs: vec!["keep.md".into()],
                            selected: Some("keep.md".into()),
                            views: HashMap::from([("keep.md".into(), "editing".into())]),
                        });
                    assert!(state.window_reg_id.is_some() && state.vault_ctx.is_none());
                }
                slow.present();
                let seed = serde_json::json!({ "windows": [
                    { "id": fast.inner.state.borrow().window_id, "path": fast.inner.state.borrow().vault_root().unwrap(), "tabs": [] },
                    { "id": slow_id, "path": slow_root, "tabs": ["keep.md"],
                        "selected": "keep.md", "views": { "keep.md": "editing" } }
                ] });
                services.core.save_window_session(seed.to_string()).unwrap();
                let has_slow_tab = || {
                    let disk: serde_json::Value =
                        serde_json::from_str(&services.core.session_json().unwrap()).unwrap();
                    disk["windows"].as_array().unwrap().iter().any(|window| {
                        window["id"] == slow_id && window["tabs"] == serde_json::json!(["keep.md"])
                    })
                };
                assert!(has_slow_tab());
                assert!(slow.inner.window.is_visible());
                assert_eq!(services.windows.live_count(), 2);
                fast.inner.window.close();
                assert!(fast.inner.state.borrow().disposing);
                assert!(slow.inner.state.borrow().suppressing_session_save);
                let retained = has_slow_tab();
                *observed.borrow_mut() = Some(retained);
                slow.inner.state.borrow_mut().close_approved = true;
                slow.inner.window.close();
            });
        });
        app.run_with_args(&Vec::<String>::new());
        assert_eq!(
            *observed.borrow(),
            Some(true),
            "closing fast window must not erase pending slow window's saved tab before vault attaches"
        );
    });
}

#[test]
fn f12_standalone_initial_load_window_reconcile_and_poll_fallback() {
    run_on_gtk_test_thread(
        "f12_standalone_initial_load_window_reconcile_and_poll_fallback",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let solo = tmp.path().join("bridge-reconcile.md");
            std::fs::write(&solo, "v1 initial content\n").unwrap();
            let services = make_test_services(&tmp);

            // 1. 注入首读后-挂监听前窗口期外部写入钩子（覆盖 F-12 首读与建监听衔接时段）
            let solo_hook_target = solo.clone();
            crate::window::standalone::set_test_standalone_after_initial_hook(Some(Box::new(
                move |p| {
                    assert_eq!(p, solo_hook_target.as_path());
                    std::fs::write(
                        &solo_hook_target,
                        "v2 external update during initial-load bridge window\n",
                    )
                    .unwrap();
                },
            )));

            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF12Bridge")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let solo_act = solo.clone();
            let svcs_act = Arc::clone(&services);

            app.connect_activate(move |app| {
                let report = route_open_targets(
                    app,
                    std::slice::from_ref(&solo_act),
                    Some(Arc::clone(&svcs_act)),
                    &CliOptions::default(),
                );
                assert_eq!(report.opened_windows.len(), 1);
                let sa_win = Rc::clone(&report.opened_windows[0].inner);
                let sa_key = solo_act.to_string_lossy().into_owned();
                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let solo_done = solo_act.clone();

                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(
                        wait_until(6000, || {
                            sa_win.state.borrow().tabs.get(&sa_key).is_some_and(|t| {
                                t.source_loaded
                                    && t.text.contains(
                                        "v2 external update during initial-load bridge window",
                                    )
                            })
                        })
                        .await,
                        "external write between initial read and watch attach must be reconciled"
                    );

                    // 2. 验证监听不可用时安全降级为单文件磁盘轮询，仍能捕获外部改动
                    {
                        let mut st = sa_win.state.borrow_mut();
                        if let Some(ref mut ctx) = st.standalone {
                            ctx.watch = None;
                        }
                    }
                    sa_win.start_standalone_disk_poll_timer();
                    std::fs::write(&solo_done, "v3 fallback poll timer update\n").unwrap();
                    assert!(
                        wait_until(5000, || {
                            sa_win
                                .state
                                .borrow()
                                .tabs
                                .get(&sa_key)
                                .is_some_and(|t| t.text.contains("v3 fallback poll timer update"))
                        })
                        .await,
                        "fallback standalone disk poll timer must reload external update"
                    );

                    // 3. 本地已有脏编辑时发生外部改写：必须弹出冲突态而非静默覆写或丢更新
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
                        buf.insert(&mut end, "local dirty edit\n");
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
                    std::fs::write(&solo_done, "v4 external conflicting edit from outside\n")
                        .unwrap();
                    assert!(
                        wait_until(5000, || {
                            sa_win.state.borrow().tabs.get(&sa_key).is_some_and(|t| {
                                t.edit_state.borrow().issue
                                    == Some(hortus_ffi::DocumentIssue::Conflict)
                            })
                        })
                        .await,
                        "external change while standalone buffer is dirty must surface Conflict"
                    );

                    *passed_done.borrow_mut() = true;
                    sa_win.state.borrow_mut().close_approved = true;
                    sa_win.window.close();
                    glib::idle_add_local_once(move || app_done.quit());
                });
            });
            app.run_with_args(&Vec::<String>::new());
            crate::window::standalone::set_test_standalone_after_initial_hook(None);
            assert!(*passed.borrow());
        },
    );
}

#[test]
fn f13_f14_real_startup_entry_points_off_main_fonts_and_single_shared_registry() {
    if std::env::var_os("HORTUS_TEST_F13_SUBPROC").is_none() {
        if !ensure_virtual_screen_for_gtk_tests() {
            eprintln!(
                "skipping f13_f14_real_startup_entry_points_off_main_fonts_and_single_shared_registry: headless environment without DISPLAY/WAYLAND_DISPLAY"
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let exe = std::env::current_exe().expect("current_exe");
        let output = std::process::Command::new(exe)
            .arg("--exact")
            .arg("window::l31_pre_a_lifecycle_tests::f13_f14_real_startup_entry_points_off_main_fonts_and_single_shared_registry")
            .arg("--nocapture")
            .arg("--test-threads=1")
            .env("HORTUS_TEST_F13_SUBPROC", "1")
            .env("HORTUS_CONFIG_DIR", &cfg)
            .env("HORTUS_CACHE_DIR", &cache)
            .output()
            .expect("spawn isolated F-13/F-14 subprocess");
        assert!(
            output.status.success(),
            "F-13/F-14 isolated subprocess failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            combined.contains("f13_f14_subproc_verified=true"),
            "subprocess must actually execute F-13/F-14 body: {combined}"
        );
        return;
    }

    run_on_gtk_test_thread(
        "f13_f14_real_startup_entry_points_off_main_fonts_and_single_shared_registry",
        || {
            crate::platform::fonts::mark_main_thread();
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault-a");
            let vault_b = tmp.path().join("vault-b");
            let solo = tmp.path().join("routed-solo.md");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(vault_a.join("a.md"), "# A\n").unwrap();
            std::fs::write(vault_b.join("b.md"), "# B\n").unwrap();
            std::fs::write(&solo, "# Routed Solo\n").unwrap();

            let app = adw::Application::builder()
                .application_id("org.hortus.test.L31PreAF13F14RealEntries")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let passed = Rc::new(RefCell::new(false));
            let passed_act = Rc::clone(&passed);
            let va_act = vault_a.clone();
            let vb_act = vault_b.clone();
            let solo_act = solo.clone();

            app.connect_activate(move |app| {
                let gtk_main_tid = std::thread::current().id();
                let shared_cell = RefCell::new(None);
                // 入口 1：真实无参启动（异步单飞初始化共享 AppServices 与后台 KaTeX 字体注册）
                launch_initial_windows_with_shared(app, CliOptions::default(), &shared_cell);

                // 入口 2：初始化异步窗口期内创建文件夹窗并立即通过 open_new_window_with_vault 打开新窗
                let win_va = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(va_act.clone()),
                        ..Default::default()
                    },
                    None,
                );
                win_va.present();
                let win_vb = win_va
                    .inner
                    .open_new_window_with_vault(Some(vb_act.clone()))
                    .expect("open_new_window_with_vault during async init must succeed");

                let app_done = app.clone();
                let passed_done = Rc::clone(&passed_act);
                let solo_done = solo_act.clone();
                glib::MainContext::default().spawn_local(async move {
                    let _quit_guard = AppQuitGuard(app_done.clone());
                    assert!(
                        wait_until(8000, || {
                            win_va.inner.state.borrow().services.is_some()
                                && win_vb.inner.state.borrow().services.is_some()
                                && crate::services::app_services::peek_shared_app_services(&app_done)
                                    .is_some()
                                && app_done.windows().len() >= 3
                        })
                        .await,
                        "all startup paths must converge on shared AppServices"
                    );

                    // 入口 3：文件打开路由 route_open_targets（不显式传 preloaded，验证复用应用级共享服务）
                    let report = route_open_targets(
                        &app_done,
                        std::slice::from_ref(&solo_done),
                        None,
                        &CliOptions::default(),
                    );
                    assert_eq!(report.opened_windows.len(), 1);
                    let sa_win = Rc::clone(&report.opened_windows[0].inner);
                    assert!(
                        wait_until(6000, || sa_win.state.borrow().services.is_some()).await
                    );

                    let svcs_shared =
                        crate::services::app_services::peek_shared_app_services(&app_done).unwrap();
                    let svcs_a = win_va.inner.state.borrow().services.clone().unwrap();
                    let svcs_b = win_vb.inner.state.borrow().services.clone().unwrap();
                    let svcs_sa = sa_win.state.borrow().services.clone().unwrap();
                    let svcs_report = report.services.clone().unwrap();
                    assert!(Arc::ptr_eq(&svcs_shared, &svcs_a));
                    assert!(Arc::ptr_eq(&svcs_shared, &svcs_b));
                    assert!(Arc::ptr_eq(&svcs_shared, &svcs_sa));
                    assert!(Arc::ptr_eq(&svcs_shared, &svcs_report));

                    // 验证 KaTeX 字体确在后台线程注册且主线程未被阻塞
                    let font_status =
                        crate::platform::fonts::ensure_katex_fonts_registered_sync().unwrap();
                    assert!(
                        font_status.registered && font_status.registered_off_main_thread,
                        "KaTeX fonts must register off GTK main thread: {font_status:?}"
                    );
                    let init_tid = crate::services::app_services::last_async_init_thread_id();
                    assert!(
                        init_tid.is_some() && init_tid != Some(gtk_main_tid),
                        "shared AppServices init must run off GTK main thread"
                    );

                    // 验证所有已注册窗口在共享唯一 WindowRegistry 中 ID 互不碰撞
                    let id_a = win_va.inner.state.borrow().window_reg_id.unwrap();
                    let id_b = win_vb.inner.state.borrow().window_reg_id.unwrap();
                    let id_sa = sa_win.state.borrow().window_reg_id.unwrap();
                    let mut ids = std::collections::HashSet::from([id_a, id_b, id_sa]);
                    assert_eq!(ids.len(), 3, "window_reg_id must never collide");
                    assert!(
                        svcs_shared.windows.live_count() >= 4,
                        "argless + vault_a + vault_b + standalone must all be registered in one WindowRegistry, got {}",
                        svcs_shared.windows.live_count()
                    );
                    ids.clear();

                    eprintln!("f13_f14_subproc_verified=true");
                    *passed_done.borrow_mut() = true;
                    win_va.inner.state.borrow_mut().close_approved = true;
                    win_vb.inner.state.borrow_mut().close_approved = true;
                    sa_win.state.borrow_mut().close_approved = true;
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
