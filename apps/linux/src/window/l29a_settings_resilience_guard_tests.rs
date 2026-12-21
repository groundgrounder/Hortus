// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L29a 全量回归测试（覆盖 A1 移除旧终端 Agent 与 1.4.0 兼容、A2 单页分组设置页与保存自动关闭、
//! A3 布局与会话损坏容错不覆写原盘、A4 Agent Esc 快捷中止精准无误伤、
//! A5 真实 PTY `/proc` 前台任务检测与三处原生 `AdwAlertDialog` 防误关闸门）。

use crate::agent::session_controller::PanelSessionPhase;
use crate::core::{CliOptions, PanelRegion, StaticToolKind};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::AppServices;
use crate::settings::SettingsPage;
use crate::terminal::process::{build_terminal_env_from_vars, is_pid_alive};
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::vault_lifecycle::{ActiveTaskGuardKind, ActiveTasksSummary};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

fn make_isolated_services(tmp: &tempfile::TempDir) -> (Arc<AppServices>, PathBuf, PathBuf) {
    let cfg = tmp.path().join("cfg");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::create_dir_all(&cache).unwrap();
    let core = WorkspaceCore::in_directories(
        cfg.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
    )
    .unwrap();
    (AppServices::init_for_test(core), cfg, cache)
}

fn make_test_app(id: &str) -> adw::Application {
    adw::Application::builder()
        .application_id(id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build()
}

fn run_with_app(id: &str, f: impl FnOnce(&adw::Application) + 'static) {
    let app = make_test_app(id);
    let slot = std::cell::RefCell::new(Some(f));
    let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        if let Some(body) = slot.borrow_mut().take()
            && let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                body(app);
            }))
        {
            *panic_cb.borrow_mut() = Some(payload);
        }
        app.quit();
    });
    app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn close_window_zero_leaks(win: HortusWindow) {
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    win.inner.state.borrow_mut().close_approved = true;
    drop(win);
    gtk_win.close();
    assert!(
        pump_until(3000, || weak.strong_count() == 0),
        "HortusWindow leaked after close (strong={})",
        weak.strong_count()
    );
}

#[test]
fn l29a_a1_legacy_terminal_agent_removed_and_140_config_preserved() {
    run_on_gtk_test_thread(
        "l29a_a1_legacy_terminal_agent_removed_and_140_config_preserved",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("Home.md"), "# Home\n\nHello.\n").unwrap();

            let cfg_dir = tmp.path().join("cfg");
            let cache_dir = tmp.path().join("cache");
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::create_dir_all(&cache_dir).unwrap();
            // 1.4.0 遗留 [agent]（含 {guide}）与无 adapter 旧终端 [[agent.profiles]]
            let cfg_path = cfg_dir.join("config.toml");
            std::fs::write(
                &cfg_path,
                concat!(
                    "# L29A-A1-COMMENT\n",
                    "font_size = 15.0\n",
                    "default_view = \"reading\"\n\n",
                    "[agent]\n",
                    "command = \"/usr/local/bin/legacy-cli\"\n",
                    "args = [\"--prompt\", \"{guide}\"]\n\n",
                    "[[agent.profiles]]\n",
                    "id = \"legacy-term\"\n",
                    "name = \"Legacy Terminal\"\n",
                    "command = \"/bin/sh\"\n",
                    "args = [\"{guide}\"]\n",
                ),
            )
            .unwrap();
            let core = WorkspaceCore::in_directories(
                cfg_dir.to_string_lossy().into_owned(),
                cache_dir.to_string_lossy().into_owned(),
            )
            .unwrap();
            let services = AppServices::init_for_test(core);

            let loaded = services.core.editable_config_full().unwrap();
            assert!(
                loaded.diagnostics.is_empty(),
                "1.4.0 legacy config must load with 0 diagnostics, got {:?}",
                loaded.diagnostics
            );

            // terminal/process.rs 仍剥离父进程遗留的 HORTUS_AGENT_* 隔离变量
            let env = build_terminal_env_from_vars(
                vec![
                    (
                        OsString::from("HORTUS_AGENT_GUIDE_FILE"),
                        OsString::from("/tmp/old"),
                    ),
                    (
                        OsString::from("HORTUS_AGENT_SESSION"),
                        OsString::from("old-session"),
                    ),
                    (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
                ],
                Some("/tmp/vault"),
                None,
            );
            assert!(
                !env.iter()
                    .any(|kv| kv.starts_with("HORTUS_AGENT_GUIDE_FILE="))
            );
            assert!(!env.iter().any(|kv| kv.starts_with("HORTUS_AGENT_SESSION=")));
            assert!(env.iter().any(|kv| kv == "HORTUS_VAULT=/tmp/vault"));

            run_with_app("org.hortus.test.L29aA1", move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault.clone()),
                        open_notes: vec!["Home.md".into()],
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.present();
                assert!(pump_until(5000, || win.inner.state.borrow().scan_complete));

                // 1. 全部旧终端 Agent 动作已彻底移除；原生 Agent 面板与纯终端动作完好保留
                for removed in [
                    "launch-agent",
                    "launch-agent-profile",
                    "launch-custom-agent",
                    "dock-launch-agent",
                    "dock-launch-agent-profile",
                    "dock-launch-custom-agent",
                ] {
                    assert!(
                        win.inner.window.lookup_action(removed).is_none(),
                        "legacy action {removed} must be removed"
                    );
                }
                for kept in [
                    "open-agent-panel",
                    "dock-new-shell",
                    "send-path-to-terminal",
                    "send-selection-to-terminal",
                ] {
                    assert!(
                        win.inner.window.lookup_action(kept).is_some(),
                        "expected action {kept} must remain registered"
                    );
                }

                // 2. Agent 面板 ⋯ 菜单仅含「查看改动」与「Agent 设置…」，无终端回退项
                let (chg_btn, set_btn) = win.inner.panels().agent_panel.more_menu_buttons();
                let pop_box = win
                    .inner
                    .panels()
                    .agent_panel
                    .more_popover()
                    .child()
                    .and_then(|w| w.downcast::<gtk4::Box>().ok())
                    .expect("more popover box");
                let mut child_count = 0usize;
                let mut cursor = pop_box.first_child();
                while let Some(c) = cursor {
                    child_count += 1;
                    cursor = c.next_sibling();
                }
                assert_eq!(child_count, 2, "more popover must have only 2 items");
                assert_eq!(
                    pop_box.first_child().as_ref(),
                    Some(chg_btn.upcast_ref::<gtk4::Widget>())
                );
                assert_eq!(
                    pop_box.last_child().as_ref(),
                    Some(set_btn.upcast_ref::<gtk4::Widget>())
                );

                // 3. 设置页隐藏旧终端配置档并在保存后原样保留
                win.inner.open_settings_dialog(Some(SettingsPage::Agent));
                let dlg = win
                    .inner
                    .state
                    .borrow()
                    .settings_dialog
                    .clone()
                    .expect("settings dialog opened");
                let dlg_strong = dlg.strong_count_probe();
                assert!(pump_until(3000, || dlg.config_loaded_for_test()));
                assert!(dlg.visible_profile_ids_for_test().is_empty());

                dlg.set_font_size_for_test(16.0);
                dlg.save_config_for_test(false);
                drop(dlg);
                assert!(pump_until(3000, || {
                    win.inner.state.borrow().settings_dialog.is_none() && dlg_strong() == 0
                }));

                let saved = services.core.editable_config_full().unwrap();
                assert!(saved.diagnostics.is_empty(), "{:?}", saved.diagnostics);
                assert_eq!(saved.agent_profiles.len(), 1);
                assert_eq!(saved.agent_profiles[0].id, "legacy-term");
                assert_eq!(saved.agent_profiles[0].adapter, None);
                assert_eq!(saved.agent_profiles[0].args, vec!["{guide}"]);
                let raw = std::fs::read_to_string(&cfg_path).unwrap();
                assert!(raw.contains("# L29A-A1-COMMENT"));

                close_window_zero_leaks(win);
            });
            log_guard.assert_zero_warnings(
                "l29a_a1_legacy_terminal_agent_removed_and_140_config_preserved",
            );
        },
    );
}

#[test]
fn l29a_a2_settings_agent_grouped_page_discovery_auto_close_error_conflict_and_zero_leaks() {
    run_on_gtk_test_thread(
        "l29a_a2_settings_agent_grouped_page_discovery_auto_close_error_conflict_and_zero_leaks",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            let bin = tmp.path().join("bin");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(vault.join("Home.md"), "# Home\n").unwrap();
            for tool in ["agy", "omp", "codex"] {
                let p = bin.join(tool);
                std::fs::write(&p, b"#!/bin/sh\nexit 0\n").unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }

            let (services, cfg_dir, _) = make_isolated_services(&tmp);
            let cfg_path = cfg_dir.join("config.toml");

            run_with_app("org.hortus.test.L29aA2", move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.present();
                assert!(pump_until(5000, || win.inner.state.borrow().scan_complete));
                win.inner.state.borrow_mut().login_path = Some(bin.to_string_lossy().into_owned());

                // 1. 打开 Agent 页：发现 3 个协议 CLI、增量添加不覆盖、全添自动隐藏、校验错误保持打开、保存自动关闭
                win.inner.open_settings_dialog(Some(SettingsPage::Agent));
                let dlg = win.inner.state.borrow().settings_dialog.clone().unwrap();
                let dlg_strong = dlg.strong_count_probe();
                assert!(pump_until(3000, || {
                    dlg.config_loaded_for_test() && dlg.unadded_discovered_ids_for_test().len() == 3
                }));
                assert!(dlg.discovered_group_visible_for_test());

                assert!(dlg.add_detected_agent_for_test("agy"));
                let (_, _, cmd_agy, _, _, _) = dlg.profile_form_snapshot_for_test();
                assert!(pump_until(2500, || {
                    dlg.last_probe_for_test()
                        .is_some_and(|p| p.available && p.error.is_none())
                }));
                dlg.set_profile_fields_for_test(
                    Some("Custom AGY"),
                    0,
                    &cmd_agy,
                    "acp --stdio --note \"hello world\"",
                );

                assert!(dlg.add_detected_agent_for_test("omp"));
                assert!(dlg.add_detected_agent_for_test("codex"));
                assert!(!dlg.discovered_group_visible_for_test());

                // 确认第一项未被后续添加覆盖
                dlg.select_profile_for_test(0);
                let (kept_name, _, _, kept_args, _, _) = dlg.profile_form_snapshot_for_test();
                assert_eq!(kept_name, "Custom AGY");
                assert_eq!(kept_args, vec!["acp", "--stdio", "--note", "hello world"]);

                // 自定义代理显隐 + 默认折叠环境变量 + MCP 复制
                dlg.select_profile_for_test(2);
                assert_eq!(
                    dlg.detail_fields_visibility_for_test(),
                    (true, false, false)
                );
                dlg.set_proxy_for_test(2, "http://127.0.0.1:7890");
                assert_eq!(dlg.detail_fields_visibility_for_test(), (true, true, false));
                let mcp_json = dlg.copy_mcp_config_for_test();
                assert!(mcp_json.contains("\"mcpServers\"") && mcp_json.contains("\"hortus\""));

                // 非法环境变量 -> 保持对话框打开且不写盘
                dlg.set_env_for_test("INVALID_NO_EQUALS", "");
                dlg.save_config_for_test(false);
                pump_ms(120);
                assert!(win.inner.state.borrow().settings_dialog.is_some());
                assert!(!dlg.save_status_text_for_test().is_empty());

                // 修正后保存 -> 自动关闭且零 Rc 泄漏
                dlg.set_env_for_test("NO_COLOR=1", "HTTP_PROXY");
                dlg.set_selected_as_default_for_test();
                dlg.save_config_for_test(false);
                drop(dlg);
                assert!(
                    pump_until(3000, || {
                        win.inner.state.borrow().settings_dialog.is_none() && dlg_strong() == 0
                    }),
                    "SettingsDialog on Agent page must auto-close with zero Rc leaks"
                );

                // 2. 外部修改冲突 -> 保持对话框打开并弹出冲突提示
                win.inner
                    .open_settings_dialog(Some(SettingsPage::Appearance));
                let dlg2 = win.inner.state.borrow().settings_dialog.clone().unwrap();
                let dlg2_strong = dlg2.strong_count_probe();
                assert!(pump_until(3000, || dlg2.config_loaded_for_test()));
                let raw = std::fs::read_to_string(&cfg_path).unwrap();
                std::fs::write(&cfg_path, format!("{raw}\n# EXTERNAL-CONFLICT-EDIT\n")).unwrap();
                dlg2.set_font_size_for_test(18.0);
                dlg2.save_config_for_test(false);
                assert!(pump_until(2500, || dlg2.last_conflict_for_test()));
                assert!(
                    win.inner.state.borrow().settings_dialog.is_some(),
                    "conflict must keep SettingsDialog open"
                );
                dlg2.force_close();
                drop(dlg2);
                assert!(pump_until(2500, || {
                    win.inner.state.borrow().settings_dialog.is_none() && dlg2_strong() == 0
                }));

                // 3. Appearance 页与 Terminal 页保存成功均自动关闭且零 Rc 泄漏
                for page in [SettingsPage::Appearance, SettingsPage::Terminal] {
                    win.inner.open_settings_dialog(Some(page));
                    let d = win.inner.state.borrow().settings_dialog.clone().unwrap();
                    let probe = d.strong_count_probe();
                    assert!(pump_until(4000, || {
                        d.config_loaded_for_test() && d.fonts_loaded()
                    }));
                    d.save_config_for_test(false);
                    drop(d);
                    assert!(
                        pump_until(3000, || {
                            win.inner.state.borrow().settings_dialog.is_none() && probe() == 0
                        }),
                        "SettingsDialog on {page:?} must auto-close with zero Rc leaks"
                    );
                }

                close_window_zero_leaks(win);
            });
            log_guard.assert_zero_warnings(
                "l29a_a2_settings_agent_grouped_page_discovery_auto_close_error_conflict_and_zero_leaks",
            );
        },
    );
}

#[test]
fn l29a_a3_layout_and_session_startup_resilience_and_no_overwrite() {
    run_on_gtk_test_thread(
        "l29a_a3_layout_and_session_startup_resilience_and_no_overwrite",
        || {
            let log_guard = GtkLogGuard::install();

            // ① 未知未来面板名 + 未知区域 + 越界尺寸 -> 内存平滑净化，磁盘原件逐字节不变
            {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Home.md"), "# Home\n").unwrap();
                let (services, cfg_dir, _) = make_isolated_services(&tmp);
                let layout_path = cfg_dir.join("layout.toml");
                let future_layout = concat!(
                    "version = 1\n\n",
                    "[regions.left]\n",
                    "size = 9999.0\n",
                    "visible = true\n",
                    "[[regions.left.groups]]\n",
                    "id = \"g1\"\n",
                    "tabs = [\"files\", \"future_panel_v9\"]\n",
                    "selected = \"future_panel_v9\"\n\n",
                    "[regions.right]\n",
                    "size = -42.0\n",
                    "visible = true\n",
                    "[[regions.right.groups]]\n",
                    "id = \"g2\"\n",
                    "tabs = [\"outline\", \"agent\"]\n",
                    "selected = \"agent\"\n\n",
                    "[regions.future_dock]\n",
                    "size = 300.0\n",
                    "visible = true\n",
                );
                std::fs::write(&layout_path, future_layout).unwrap();
                let before_bytes = std::fs::read(&layout_path).unwrap();

                run_with_app("org.hortus.test.L29aA3Future", move |app| {
                    let win = HortusWindow::new_with_services(
                        app,
                        CliOptions {
                            vault: Some(vault.clone()),
                            ..Default::default()
                        },
                        Some(Arc::clone(&services)),
                    );
                    win.present();
                    assert!(pump_until(5000, || {
                        let st = win.inner.state.borrow();
                        st.scan_complete && st.layout_loaded
                    }));
                    assert!(!win.inner.state.borrow().layout_load_degraded);
                    let st = win.inner.state.borrow();
                    assert!(
                        st.desired_left_width <= 640.0 && st.desired_left_width >= 160.0,
                        "oversized left width must be clamped, got {}",
                        st.desired_left_width
                    );
                    assert!(
                        st.desired_right_width <= 640.0 && st.desired_right_width >= 160.0,
                        "negative right width must be clamped, got {}",
                        st.desired_right_width
                    );
                    drop(st);
                    pump_ms(220);
                    close_window_zero_leaks(win);
                });
                assert_eq!(
                    std::fs::read(&layout_path).unwrap(),
                    before_bytes,
                    "future layout.toml must remain byte-identical on disk when user did not edit layout"
                );
            }

            // ②③ 彻底损坏的 layout.toml 与 session.toml -> 正常启动打开库、缩放/退出不覆写损坏原件
            // ④ 用户主动改布局后才解除降级标志并正常落盘
            {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Home.md"), "# Home\n").unwrap();
                let (services, cfg_dir, cache_dir) = make_isolated_services(&tmp);
                let layout_path = cfg_dir.join("layout.toml");
                let session_path = cache_dir.join("session.toml");
                let corrupt_layout = b"[regions.left\nbroken = [1, 2, \n";
                let corrupt_session = b"last_vault = \"/tmp/bad\"\nwindows = [unclosed\n";
                std::fs::write(&layout_path, corrupt_layout).unwrap();
                std::fs::write(&session_path, corrupt_session).unwrap();

                assert!(
                    crate::window::session::parse_restorable_entries(&services.core).is_empty(),
                    "corrupt session.toml must degrade cleanly to empty restorable entries"
                );

                // Phase A: 启动 + 窗口尺寸调整 + 触发自动 schedule_layout_save + 关闭 -> 原盘均逐字节不变
                let services_a = Arc::clone(&services);
                let vault_a = vault.clone();
                run_with_app("org.hortus.test.L29aA3CorruptA", move |app| {
                    let win = HortusWindow::new_with_services(
                        app,
                        CliOptions {
                            vault: Some(vault_a),
                            open_notes: vec!["Home.md".into()],
                            ..Default::default()
                        },
                        Some(services_a),
                    );
                    win.present();
                    assert!(pump_until(5000, || {
                        let st = win.inner.state.borrow();
                        st.scan_complete && st.layout_loaded
                    }));
                    assert!(
                        win.inner.state.borrow().layout_load_degraded,
                        "corrupt layout.toml must set layout_load_degraded = true"
                    );
                    // 模拟窗口缩窄触发断点与自动布局保存调度，以及显式 persist_layout_now
                    win.inner.window.set_default_size(700, 560);
                    win.inner.schedule_layout_save();
                    win.inner.persist_layout_now();
                    win.inner.persist_window_session();
                    pump_ms(220);
                    close_window_zero_leaks(win);
                });
                assert_eq!(
                    std::fs::read(&layout_path).unwrap(),
                    corrupt_layout,
                    "corrupt layout.toml must not be overwritten without user layout action"
                );
                assert_eq!(
                    std::fs::read(&session_path).unwrap(),
                    corrupt_session,
                    "corrupt session.toml must never be overwritten on startup or close"
                );

                // Phase B: 用户主动切换侧栏布局 -> 解除降级并正常落盘有效 layout.toml（session.toml 仍原样保护）
                let services_b = Arc::clone(&services);
                let vault_b = vault.clone();
                run_with_app("org.hortus.test.L29aA3CorruptB", move |app| {
                    let win = HortusWindow::new_with_services(
                        app,
                        CliOptions {
                            vault: Some(vault_b),
                            ..Default::default()
                        },
                        Some(services_b),
                    );
                    win.present();
                    assert!(pump_until(5000, || {
                        let st = win.inner.state.borrow();
                        st.scan_complete && st.layout_loaded
                    }));
                    assert!(win.inner.state.borrow().layout_load_degraded);
                    gio::prelude::ActionGroupExt::activate_action(
                        &win.inner.window,
                        "toggle-left-sidebar",
                        None,
                    );
                    assert!(
                        !win.inner.state.borrow().layout_load_degraded,
                        "explicit user layout action must clear layout_load_degraded"
                    );
                    assert!(
                        pump_until(2500, || {
                            services.core.layout_json().ok().flatten().is_some()
                        }),
                        "user layout action must persist valid layout.toml to disk"
                    );
                    close_window_zero_leaks(win);
                });
                assert_eq!(
                    std::fs::read(&session_path).unwrap(),
                    corrupt_session,
                    "corrupt session.toml must still remain untouched"
                );
            }
            log_guard.assert_zero_warnings(
                "l29a_a3_layout_and_session_startup_resilience_and_no_overwrite",
            );
        },
    );
}

#[test]
fn l29a_a4_agent_escape_cancel_precision_and_zero_collateral_interference() {
    run_on_gtk_test_thread(
        "l29a_a4_agent_escape_cancel_precision_and_zero_collateral_interference",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Doc.md"),
                "# Doc\n\n```mermaid\ngraph TD\n  A --> B\n```\n",
            )
            .unwrap();
            let (services, _, _) = make_isolated_services(&tmp);

            run_with_app("org.hortus.test.L29aA4", move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault.clone()),
                        open_notes: vec!["Doc.md".into()],
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.present();
                assert!(pump_until(5000, || {
                    let st = win.inner.state.borrow();
                    st.scan_complete
                        && st
                            .tabs
                            .get("Doc.md")
                            .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));

                // 打开并激活 Agent 面板，验证停止按钮 tooltip 含 Esc
                win.inner.activate_static_tool(StaticToolKind::Agent);
                win.inner
                    .panels()
                    .agent_panel
                    .set_phase_for_test(PanelSessionPhase::Running);
                let stop_tip = win
                    .inner
                    .panels()
                    .agent_panel
                    .send_stop_button()
                    .tooltip_text()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                assert!(
                    stop_tip.contains("Esc"),
                    "stop button tooltip must mention Esc, got {stop_tip:?}"
                );

                // 1. input_view 有 IME 预编辑时放行 Esc；无预编辑时中止
                win.inner.panels().agent_panel.input_view().grab_focus();
                pump_ms(40);
                win.inner
                    .panels()
                    .agent_panel
                    .set_ime_preediting_for_test(true);
                assert_eq!(
                    win.inner
                        .panels()
                        .agent_panel
                        .handle_input_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );

                win.inner
                    .panels()
                    .agent_panel
                    .set_ime_preediting_for_test(false);
                // 修饰键组合不得误触发
                assert_eq!(
                    win.inner
                        .panels()
                        .agent_panel
                        .handle_input_escape_key(gdk::Key::Escape, gdk::ModifierType::CONTROL_MASK),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .agent_panel
                        .handle_input_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Stop
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Idle
                );

                // 2. 面板子树内其他控件（停止按钮）在 Running / AwaitingApproval / Snapshotting / Connecting 按 Esc 均触发中止
                win.inner
                    .panels()
                    .agent_panel
                    .send_stop_button()
                    .grab_focus();
                pump_ms(40);
                for phase in [
                    PanelSessionPhase::Running,
                    PanelSessionPhase::AwaitingApproval,
                    PanelSessionPhase::Snapshotting,
                    PanelSessionPhase::Connecting,
                ] {
                    win.inner.panels().agent_panel.set_phase_for_test(phase);
                    assert_eq!(
                        win.inner
                            .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                        glib::Propagation::Stop,
                        "Esc inside AgentPanel subtree must cancel {phase:?}"
                    );
                    assert_eq!(
                        win.inner.panels().agent_panel.phase(),
                        PanelSessionPhase::Idle
                    );
                }

                // 3. 空闲 / Ready / Exited / Failed / Cancelling 不重复触发
                for phase in [
                    PanelSessionPhase::Idle,
                    PanelSessionPhase::Ready,
                    PanelSessionPhase::Exited,
                    PanelSessionPhase::Failed,
                    PanelSessionPhase::Cancelling,
                ] {
                    win.inner.panels().agent_panel.set_phase_for_test(phase);
                    assert_eq!(
                        win.inner
                            .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                        glib::Propagation::Proceed,
                        "Esc must be a no-op in {phase:?}"
                    );
                    assert_eq!(win.inner.panels().agent_panel.phase(), phase);
                }

                // 4. 零误伤检查：Popover / QuickOpen / Focus / VTE4 终端 / 正文阅读 / 正文编辑 / 查找栏 / 搜索框
                win.inner
                    .panels()
                    .agent_panel
                    .set_phase_for_test(PanelSessionPhase::Running);

                // 4a. Agent 面板内 Popover 打开时放行
                win.inner
                    .panels()
                    .agent_panel
                    .send_stop_button()
                    .grab_focus();
                win.inner.panels().agent_panel.more_popover().popup();
                pump_ms(40);
                assert!(win.inner.panels().agent_panel.has_visible_popover());
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );
                win.inner.panels().agent_panel.more_popover().popdown();
                pump_ms(30);

                // 4b. QuickOpen 打开时放行
                win.inner.open_quick_open();
                pump_ms(50);
                assert!(win.inner.window.visible_dialog().is_some());
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );
                win.inner.panels().quick_open.close_if_open();
                pump_ms(50);

                // 4c. 专注模式打开时放行
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "focus-diagram",
                    None,
                );
                assert!(pump_until(3000, || win.inner.focus.is_open()));
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );
                win.inner.focus.close();
                pump_ms(40);

                // 4d. 焦点在 VTE4 终端时放行
                let tid = win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                pump_ms(60);
                let vte = win.inner.panels().terminal_host.tab_vte(tid).unwrap();
                vte.grab_focus();
                pump_ms(40);
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );
                win.inner.panels().tool_dock.force_close_terminal_tab(tid);
                win.inner.panels().terminal_host.close_tab_from_dock(tid);

                // 4e. 焦点在正文阅读视图时放行
                if let Some(tv) = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("Doc.md")
                    .and_then(|t| t.reading.as_ref())
                    .and_then(|r| r.text_views().into_iter().next())
                    .map(|(tv, _)| tv)
                {
                    tv.grab_focus();
                    pump_ms(40);
                    assert_eq!(
                        win.inner
                            .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                        glib::Propagation::Proceed
                    );
                    assert_eq!(
                        win.inner.panels().agent_panel.phase(),
                        PanelSessionPhase::Running
                    );
                }

                // 4f. 焦点在正文编辑视图 & 查找栏时放行
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "toggle-edit-mode",
                    None,
                );
                pump_ms(80);
                let edit_view = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("Doc.md")
                    .unwrap()
                    .edit_view
                    .clone();
                edit_view.grab_focus();
                pump_ms(40);
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );

                win.inner.find_open(false);
                pump_ms(40);
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );

                // 4g. 焦点在搜索面板输入框时放行
                win.inner.focus_search_panel();
                pump_ms(40);
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );

                close_window_zero_leaks(win);
            });
            log_guard.assert_zero_warnings(
                "l29a_a4_agent_escape_cancel_precision_and_zero_collateral_interference",
            );
        },
    );
}

#[test]
fn l29a_a5_real_pty_proc_detection_and_three_active_task_close_guards() {
    run_on_gtk_test_thread(
        "l29a_a5_real_pty_proc_detection_and_three_active_task_close_guards",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault_a = tmp.path().join("vault_a");
            let vault_b = tmp.path().join("vault_b");
            std::fs::create_dir_all(&vault_a).unwrap();
            std::fs::create_dir_all(&vault_b).unwrap();
            std::fs::write(vault_a.join("Note.md"), "# Note A\n\nBody.\n").unwrap();
            std::fs::write(vault_b.join("Other.md"), "# Note B\n").unwrap();
            let (services, _, cache_dir) = make_isolated_services(&tmp);

            // 1. 真实 PTY /proc/{pid}/stat 前台任务检测：空闲 false -> sleep 30 true -> Ctrl+C 后回落 false 且无残留子进程
            let services_pty = Arc::clone(&services);
            let vault_pty = vault_a.clone();
            run_with_app("org.hortus.test.L29aA5Pty", move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_pty),
                        ..Default::default()
                    },
                    Some(services_pty),
                );
                win.present();
                assert!(pump_until(5000, || win.inner.state.borrow().scan_complete));

                let tid = win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                assert!(
                    pump_until(4000, || {
                        win.inner
                            .panels()
                            .terminal_host
                            .tab_child_pid_for_test(tid)
                            .is_some()
                    }),
                    "real PTY shell must spawn with a valid child PID"
                );
                let shell_pid = win
                    .inner
                    .panels()
                    .terminal_host
                    .tab_child_pid_for_test(tid)
                    .unwrap();
                pump_ms(200);
                assert!(
                    !win.inner.panels().terminal_host.has_foreground_task(tid),
                    "idle shell at prompt must report has_foreground_task == false"
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .terminal_host
                        .active_foreground_task_count(),
                    0
                );

                // 在真实 PTY 启动前台 sleep 30
                assert!(
                    win.inner
                        .panels()
                        .terminal_host
                        .feed_raw_for_test(tid, "sleep 30\n")
                );
                assert!(
                    pump_until(4000, || win
                        .inner
                        .panels()
                        .terminal_host
                        .has_foreground_task(tid)),
                    "foreground `sleep 30` in real PTY must report has_foreground_task == true"
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .terminal_host
                        .active_foreground_task_count(),
                    1
                );

                // 发送 Ctrl+C 结束前台 sleep，探测回落 false
                assert!(
                    win.inner
                        .panels()
                        .terminal_host
                        .feed_raw_for_test(tid, "\x03")
                );
                assert!(
                    pump_until(4000, || !win
                        .inner
                        .panels()
                        .terminal_host
                        .has_foreground_task(tid)),
                    "after Ctrl+C, shell must return to idle has_foreground_task == false"
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .terminal_host
                        .active_foreground_task_count(),
                    0
                );

                // 关闭标签并确认 shell 进程完全回收无残留
                win.inner.panels().tool_dock.close_terminal_tab(tid);
                assert!(
                    pump_until(3000, || !is_pid_alive(shell_pid)),
                    "shell pid {shell_pid} must exit cleanly without lingering"
                );
                close_window_zero_leaks(win);
            });

            // 2. 三处防误关闸门（单终端标签、切文件夹、主窗关闭）×（仅 Agent / 仅终端 / 两者 / 空闲）×（取消 / 确认）
            //    + 与未保存文档弹窗协同无重复弹窗、取消未保存后重置活跃任务确认标记
            let services_guards = Arc::clone(&services);
            let va = vault_a.clone();
            let vb = vault_b.clone();
            let cache_guards = cache_dir.clone();
            run_with_app("org.hortus.test.L29aA5Guards", move |app| {
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(va.clone()),
                        open_notes: vec!["Note.md".into()],
                        ..Default::default()
                    },
                    Some(services_guards),
                );
                win.present();
                assert!(pump_until(5000, || {
                    let st = win.inner.state.borrow();
                    st.scan_complete
                        && st
                            .tabs
                            .get("Note.md")
                            .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));

                // 2a. 单终端标签关闭：空闲直接关闭零弹窗；有前台任务时弹「终端任务仍在运行」
                let idle_tid = win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                assert!(pump_until(3000, || {
                    win.inner
                        .panels()
                        .terminal_host
                        .tab_child_pid_for_test(idle_tid)
                        .is_some()
                }));
                win.inner
                    .panels()
                    .terminal_host
                    .set_foreground_detector_for_test(Some(Rc::new(|_, _| false)));
                win.inner.panels().tool_dock.close_terminal_tab(idle_tid);
                pump_ms(60);
                assert_eq!(win.inner.panels().terminal_host.tab_count_for_test(), 0);
                assert!(win.inner.state.borrow().active_task_guard_log.is_empty());

                let busy_tid = win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                assert!(pump_until(3000, || {
                    win.inner
                        .panels()
                        .terminal_host
                        .tab_child_pid_for_test(busy_tid)
                        .is_some()
                }));
                let term_busy = Rc::new(std::cell::Cell::new(true));
                let term_busy_cb = Rc::clone(&term_busy);
                win.inner
                    .panels()
                    .terminal_host
                    .set_foreground_detector_for_test(Some(Rc::new(move |_, _| {
                        term_busy_cb.get()
                    })));

                win.inner.panels().tool_dock.close_terminal_tab(busy_tid);
                assert!(pump_until(2000, || {
                    win.inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .is_some()
                }));
                let dlg = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                assert_eq!(dlg.default_response().as_deref(), Some("cancel"));
                assert_eq!(
                    win.inner
                        .state
                        .borrow()
                        .active_task_guard_log
                        .last()
                        .unwrap()
                        .0,
                    ActiveTaskGuardKind::TerminalTab(busy_tid)
                );
                // 取消 -> 终端标签与进程完好保留
                dlg.emit_by_name::<()>("response", &[&"cancel"]);
                dlg.force_close();
                pump_ms(80);
                assert_eq!(win.inner.panels().terminal_host.tab_count_for_test(), 1);

                // 再次关闭并点「仍然关闭」-> 关闭标签
                win.inner.panels().tool_dock.close_terminal_tab(busy_tid);
                assert!(pump_until(2000, || {
                    win.inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .is_some()
                }));
                let dlg = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                dlg.emit_by_name::<()>("response", &[&"confirm"]);
                dlg.force_close();
                assert!(pump_until(2000, || {
                    win.inner.panels().terminal_host.tab_count_for_test() == 0
                }));

                // 2b. 切换文件夹：覆盖 仅 Agent / 仅终端 / 两者 × 取消，以及确认切库 + 空闲零弹窗切回
                let tid_sw = win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                assert!(pump_until(3000, || {
                    win.inner
                        .panels()
                        .terminal_host
                        .tab_child_pid_for_test(tid_sw)
                        .is_some()
                }));
                for (agent_phase, term_active, expected_summary) in [
                    (
                        PanelSessionPhase::Running,
                        false,
                        ActiveTasksSummary {
                            active_agents: 1,
                            active_terminals: 0,
                        },
                    ),
                    (
                        PanelSessionPhase::Idle,
                        true,
                        ActiveTasksSummary {
                            active_agents: 0,
                            active_terminals: 1,
                        },
                    ),
                    (
                        PanelSessionPhase::Running,
                        true,
                        ActiveTasksSummary {
                            active_agents: 1,
                            active_terminals: 1,
                        },
                    ),
                ] {
                    win.inner
                        .panels()
                        .agent_panel
                        .set_phase_for_test(agent_phase);
                    term_busy.set(term_active);
                    win.inner.open_vault_path(vb.clone());
                    assert!(pump_until(2000, || {
                        win.inner
                            .state
                            .borrow()
                            .last_alert_dialog
                            .upgrade()
                            .is_some()
                    }));
                    let last = win
                        .inner
                        .state
                        .borrow()
                        .active_task_guard_log
                        .last()
                        .unwrap()
                        .clone();
                    assert_eq!(last.0, ActiveTaskGuardKind::SwitchVault);
                    assert_eq!(last.1, expected_summary);
                    let dlg = win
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
                        win.inner.state.borrow().vault_root().as_deref(),
                        Some(va.to_string_lossy().as_ref()),
                        "cancelling folder switch must stay on vault A"
                    );
                }

                // 确认切换文件夹 -> 成功切至 vault B
                win.inner.open_vault_path(vb.clone());
                assert!(pump_until(2000, || {
                    win.inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .is_some()
                }));
                let dlg = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                dlg.emit_by_name::<()>("response", &[&"confirm"]);
                dlg.force_close();
                assert!(pump_until(4000, || {
                    let st = win.inner.state.borrow();
                    st.scan_complete
                        && st.vault_root().as_deref() == Some(vb.to_string_lossy().as_ref())
                }));

                // 空闲切回 vault A -> 零弹窗直接切换
                win.inner
                    .panels()
                    .agent_panel
                    .set_phase_for_test(PanelSessionPhase::Idle);
                term_busy.set(false);
                let log_before = win.inner.state.borrow().active_task_guard_log.len();
                win.inner.open_vault_path(va.clone());
                assert!(pump_until(4000, || {
                    let st = win.inner.state.borrow();
                    st.scan_complete
                        && st.vault_root().as_deref() == Some(va.to_string_lossy().as_ref())
                }));
                assert_eq!(
                    win.inner.state.borrow().active_task_guard_log.len(),
                    log_before,
                    "idle vault switch must not show any active-task dialog"
                );

                // 2c. 主窗口关闭 + 与未保存文档弹窗协同
                win.inner.open_note_at("Note.md", None);
                assert!(pump_until(3000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Note.md")
                        .is_some_and(|t| t.source_loaded)
                }));
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "toggle-edit-mode",
                    None,
                );
                pump_ms(80);
                // 制造编辑态未保存改动，并将笔记设为只读触发自动保存失败 -> 走未保存确认弹窗
                let note_disk = va.join("Note.md");
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Note.md").unwrap();
                    let mut end = tab.edit_buffer.end_iter();
                    tab.edit_buffer.insert(&mut end, "\nUnsaved line.\n");
                }
                pump_ms(60);
                let orig_dir_perm = std::fs::metadata(&va).unwrap().permissions();
                let orig_file_perm = std::fs::metadata(&note_disk).unwrap().permissions();
                let mut saved_cache_perms = Vec::new();
                let mut stack = vec![cache_guards.clone()];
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
                std::fs::set_permissions(&note_disk, std::fs::Permissions::from_mode(0o444))
                    .unwrap();
                std::fs::set_permissions(&va, std::fs::Permissions::from_mode(0o555)).unwrap();
                for (dir, _) in saved_cache_perms.iter().rev() {
                    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555));
                }

                win.inner
                    .panels()
                    .agent_panel
                    .set_phase_for_test(PanelSessionPhase::Running);
                let log_before_close = win.inner.state.borrow().active_task_guard_log.len();
                assert_eq!(win.inner.handle_window_close(), glib::Propagation::Stop);
                assert!(pump_until(2000, || {
                    win.inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .is_some()
                }));
                assert_eq!(
                    win.inner.state.borrow().active_task_guard_log.len(),
                    log_before_close + 1
                );
                assert_eq!(
                    win.inner
                        .state
                        .borrow()
                        .active_task_guard_log
                        .last()
                        .unwrap()
                        .0,
                    ActiveTaskGuardKind::CloseWindow
                );

                // 第一轮：点「取消」-> 保持窗口与任务运行
                let dlg = win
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
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );

                // 第二轮：点「仍然关闭」-> 进入未保存确认框（绝不重复弹活跃任务框），再点「取消」-> 重置确认标记
                assert_eq!(win.inner.handle_window_close(), glib::Propagation::Stop);
                assert!(pump_until(2000, || {
                    win.inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .is_some()
                }));
                let active_count_after_prompt2 =
                    win.inner.state.borrow().active_task_guard_log.len();
                let dlg_tasks = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                dlg_tasks.emit_by_name::<()>("response", &[&"confirm"]);
                dlg_tasks.force_close();
                // 等待未保存确认弹窗出现
                assert!(
                    pump_until(3500, || {
                        win.inner.state.borrow().last_alert.as_deref()
                            == Some(crate::i18n::tr(crate::i18n::Key::UnsavedHeading))
                            && win
                                .inner
                                .state
                                .borrow()
                                .last_alert_dialog
                                .upgrade()
                                .is_some()
                    }),
                    "after confirming active tasks, unsaved-doc dialog must appear"
                );
                assert_eq!(
                    win.inner.state.borrow().active_task_guard_log.len(),
                    active_count_after_prompt2,
                    "active-task dialog must not duplicate when entering unsaved-doc gate"
                );
                let dlg_unsaved = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                dlg_unsaved.emit_by_name::<()>("response", &[&"cancel"]);
                dlg_unsaved.force_close();
                pump_ms(100);
                assert!(
                    !win.inner.state.borrow().active_tasks_close_confirmed,
                    "cancelling unsaved-doc dialog must reset active_tasks_close_confirmed"
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Running
                );

                // 第三轮：再次关闭 -> 重新弹活跃任务确认 -> 确认 -> 未保存确认 -> 放弃并退出 -> 零重复弹窗且零 Rc 泄漏
                let weak = win.downgrade();
                assert_eq!(win.inner.handle_window_close(), glib::Propagation::Stop);
                assert!(pump_until(2000, || {
                    win.inner
                        .state
                        .borrow()
                        .last_alert_dialog
                        .upgrade()
                        .is_some()
                }));
                let active_count_after_prompt3 =
                    win.inner.state.borrow().active_task_guard_log.len();
                assert_eq!(active_count_after_prompt3, active_count_after_prompt2 + 1);
                let dlg_tasks3 = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                dlg_tasks3.emit_by_name::<()>("response", &[&"confirm"]);
                dlg_tasks3.force_close();
                assert!(pump_until(3500, || {
                    win.inner.state.borrow().last_alert.as_deref()
                        == Some(crate::i18n::tr(crate::i18n::Key::UnsavedHeading))
                        && win
                            .inner
                            .state
                            .borrow()
                            .last_alert_dialog
                            .upgrade()
                            .is_some()
                }));
                let dlg_unsaved3 = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                let win_ref = win.inner.clone();
                drop(win);
                dlg_unsaved3.emit_by_name::<()>("response", &[&"quit"]);
                dlg_unsaved3.force_close();
                assert_eq!(
                    win_ref.state.borrow().active_task_guard_log.len(),
                    active_count_after_prompt3
                );
                drop(win_ref);
                assert!(
                    pump_until(3500, || weak.strong_count() == 0),
                    "confirmed quit must close cleanly with 0 Rc leaks (strong={})",
                    weak.strong_count()
                );

                // 恢复目录与文件权限以便 tempdir 清理
                for (dir, perm) in saved_cache_perms {
                    let _ = std::fs::set_permissions(&dir, perm);
                }
                let _ = std::fs::set_permissions(&va, orig_dir_perm);
                let _ = std::fs::set_permissions(&note_disk, orig_file_perm);
            });

            // 3. 自动化模式下三处关停入口绝不弹窗阻塞
            #[cfg(feature = "automation")]
            {
                let services_auto = Arc::clone(&services);
                let va2 = vault_a.clone();
                let vb2 = vault_b.clone();
                run_with_app("org.hortus.test.L29aA5Auto", move |app| {
                    let win = HortusWindow::new_with_services(
                        app,
                        CliOptions {
                            vault: Some(va2),
                            quit_after_ms: Some(60_000),
                            ..Default::default()
                        },
                        Some(services_auto),
                    );
                    win.present();
                    assert!(pump_until(5000, || win.inner.state.borrow().scan_complete));
                    let tid = win
                        .inner
                        .panels()
                        .terminal_host
                        .open_shell_in_region(PanelRegion::Right);
                    assert!(pump_until(3000, || {
                        win.inner
                            .panels()
                            .terminal_host
                            .tab_child_pid_for_test(tid)
                            .is_some()
                    }));
                    win.inner
                        .panels()
                        .terminal_host
                        .set_foreground_detector_for_test(Some(Rc::new(|_, _| true)));
                    win.inner
                        .panels()
                        .agent_panel
                        .set_phase_for_test(PanelSessionPhase::Running);

                    // 单终端关闭零弹窗
                    win.inner.panels().tool_dock.close_terminal_tab(tid);
                    pump_ms(60);
                    assert_eq!(win.inner.panels().terminal_host.tab_count_for_test(), 0);
                    assert!(win.inner.state.borrow().active_task_guard_log.is_empty());

                    // 切换文件夹零弹窗
                    win.inner.open_vault_path(vb2.clone());
                    assert!(pump_until(4000, || {
                        let st = win.inner.state.borrow();
                        st.scan_complete
                            && st.vault_root().as_deref() == Some(vb2.to_string_lossy().as_ref())
                    }));
                    assert!(win.inner.state.borrow().active_task_guard_log.is_empty());

                    // 关闭主窗零弹窗
                    win.inner
                        .panels()
                        .agent_panel
                        .set_phase_for_test(PanelSessionPhase::Running);
                    let weak = win.downgrade();
                    let gtk_win = win.inner.window.clone();
                    drop(win);
                    gtk_win.close();
                    assert!(pump_until(3000, || weak.strong_count() == 0));
                });
            }

            log_guard.assert_zero_warnings(
                "l29a_a5_real_pty_proc_detection_and_three_active_task_close_guards",
            );
        },
    );
}

#[cfg(feature = "automation")]
#[test]
fn l29a_a6_capture_settings_agent_light_and_dark() {
    use crate::core::ColorSchemeChoice;
    use crate::window::actions::apply_color_scheme;

    run_on_gtk_test_thread("l29a_a6_capture_settings_agent_light_and_dark", || {
        let log_guard = GtkLogGuard::install();
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for tool in ["codex", "agy", "omp"] {
            let p = bin.join(tool);
            std::fs::write(&p, b"#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let cfg_dir = tmp.path().join("cfg");
        let cache_dir = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();
        let codex_bin = bin.join("codex").to_string_lossy().into_owned();
        let agy_bin = bin.join("agy").to_string_lossy().into_owned();
        std::fs::write(
            cfg_dir.join("config.toml"),
            format!(
                "font_size = 15.0\n\
                 default_view = \"reading\"\n\n\
                 [agent]\n\
                 default_profile = \"codex\"\n\n\
                 [[agent.profiles]]\n\
                 id = \"codex\"\n\
                 name = \"Codex\"\n\
                 adapter = \"codex\"\n\
                 command = \"{codex_bin}\"\n\
                 args = [\"app-server\"]\n\n\
                 [[agent.profiles]]\n\
                 id = \"agy\"\n\
                 name = \"Antigravity CLI\"\n\
                 adapter = \"acp\"\n\
                 command = \"{agy_bin}\"\n\
                 args = [\"acp\", \"--stdio\"]\n"
            ),
        )
        .unwrap();

        let core = WorkspaceCore::in_directories(
            cfg_dir.to_string_lossy().into_owned(),
            cache_dir.to_string_lossy().into_owned(),
        )
        .unwrap();
        let services = AppServices::init_for_test(core);

        let demo_vault =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/demo-vault");
        assert!(demo_vault.is_dir(), "public demo-vault must exist");

        let out_dir = std::env::var("HORTUS_L29A_EVIDENCE_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| tmp.path().join("screenshots"));
        std::fs::create_dir_all(&out_dir).unwrap();

        let bin_path = bin.to_string_lossy().into_owned();
        let out_dir_cb = out_dir.clone();
        run_with_app("org.hortus.test.L29aA6", move |app| {
            apply_color_scheme(ColorSchemeChoice::Light);
            let win = HortusWindow::new_with_services(
                app,
                CliOptions {
                    vault: Some(demo_vault),
                    open_notes: vec!["Start here.md".into()],
                    width: Some(1220),
                    height: Some(880),
                    ..Default::default()
                },
                Some(Arc::clone(&services)),
            );
            win.inner.window.set_default_size(1220, 880);
            win.present();
            assert!(pump_until(5000, || {
                let st = win.inner.state.borrow();
                st.scan_complete
                    && st
                        .tabs
                        .get("Start here.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
            }));
            win.inner.state.borrow_mut().login_path = Some(bin_path);
            win.inner.open_settings_dialog(Some(SettingsPage::Agent));
            let dlg = win.inner.state.borrow().settings_dialog.clone().unwrap();
            assert!(pump_until(4000, || {
                dlg.config_loaded_for_test()
                    && dlg.unadded_discovered_ids_for_test() == vec!["omp"]
                    && dlg
                        .last_probe_for_test()
                        .is_some_and(|p| p.available && p.error.is_none())
            }));
            let probe_path = dlg
                .last_probe_for_test()
                .and_then(|p| p.executable.clone())
                .unwrap_or_default();
            assert!(
                !probe_path.contains("/home/"),
                "demo screenshot probe path must not expose personal home path: {probe_path}"
            );
            pump_ms(260);

            let light_path = out_dir_cb.join("01-settings-agent-light.png");
            let (w1, h1, rgba1) = crate::automation::driver::capture_widget_rgba(
                &win.inner.window,
                Some(&light_path),
            )
            .expect("capture 01-settings-agent-light.png");
            assert!(w1 >= 1000 && h1 >= 760, "unexpected light size {w1}x{h1}");
            assert!(!rgba1.is_empty());

            apply_color_scheme(ColorSchemeChoice::Dark);
            pump_ms(280);
            let dark_path = out_dir_cb.join("02-settings-agent-dark.png");
            let (w2, h2, rgba2) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&dark_path))
                    .expect("capture 02-settings-agent-dark.png");
            assert!(w2 >= 1000 && h2 >= 760, "unexpected dark size {w2}x{h2}");
            assert!(!rgba2.is_empty());

            dlg.force_close();
            drop(dlg);
            pump_ms(120);
            apply_color_scheme(ColorSchemeChoice::System);
            close_window_zero_leaks(win);
        });
        assert!(out_dir.join("01-settings-agent-light.png").is_file());
        assert!(out_dir.join("02-settings-agent-dark.png").is_file());
        log_guard.assert_zero_warnings("l29a_a6_capture_settings_agent_light_and_dark");
    });
}
