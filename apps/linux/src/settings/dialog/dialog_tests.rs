// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::services::config_service::ConfigService;
use crate::services::vault_registry::VaultRegistry;
use crate::services::window_registry::WindowRegistry;
use crate::test_support::pump_until_ms as pump_until;
use hortus_ffi::WorkspaceCore;

#[test]
fn settings_dialog_drops_without_reference_cycle() {
    crate::platform::style::run_on_gtk_test_thread(
        "settings_dialog_drops_without_reference_cycle",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let dlg = SettingsDialog::new(
                services,
                None,
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            let weak = Rc::downgrade(&dlg.inner);
            assert_eq!(weak.strong_count(), 1);
            drop(dlg);
            assert_eq!(weak.strong_count(), 0);
        },
    );
}

fn make_test_services(tmp: &tempfile::TempDir) -> Arc<AppServices> {
    let cfg = tmp.path().join("cfg");
    let cache = tmp.path().join("cache");
    let core = WorkspaceCore::in_directories(
        cfg.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
    )
    .unwrap();
    let windows = Arc::new(WindowRegistry::new());
    let config = ConfigService::new(Arc::clone(&core), Arc::clone(&windows));
    Arc::new(AppServices {
        core,
        diagram_engine: hortus_ffi::DiagramEngine::new().unwrap(),
        math_service: Arc::new(crate::render::math::MathRenderService::new()),
        vaults: Arc::new(VaultRegistry::new()),
        windows,
        config,
        api_secrets: Arc::new(crate::services::InMemoryApiSecretStore::new()),
        api_models_cache: crate::services::ApiModelsCache::in_memory(),
    })
}

#[test]
fn legacy_agent_config_is_hidden_in_ui_and_preserved_losslessly_on_save() {
    crate::platform::style::run_on_gtk_test_thread(
        "legacy_agent_config_is_hidden_in_ui_and_preserved_losslessly_on_save",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let cfg_path =
                std::path::PathBuf::from(services.core.editable_config().unwrap().config_path);
            std::fs::write(
                &cfg_path,
                "font_size = 15.0\ndefault_view = \"reading\"\n\n[agent]\ncommand = \"/usr/local/bin/claude\"\nargs = [\"--print\", \"{guide}\"]\n",
            )
            .unwrap();

            let dlg = SettingsDialog::new(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(
                pump_until(2000, || dlg.config_loaded_for_test()),
                "settings dialog should load legacy 1.4.0 config cleanly"
            );
            // UI 不暴露旧终端 [agent] 配置项
            assert!(dlg.visible_profile_ids_for_test().is_empty());
            assert!(!dlg.detail_fields_visibility_for_test().0);

            // 仅调整外观字号保存，旧 [agent] 单命令原样保留不丢失
            dlg.set_font_size_for_test(17.0);
            dlg.save_config_for_test(false);
            assert!(
                pump_until(2500, || {
                    services
                        .core
                        .editable_config_full()
                        .is_ok_and(|c| (c.settings.font_size - 17.0).abs() < 0.01)
                }),
                "saving font size must succeed"
            );
            let saved = services.core.editable_config_full().unwrap();
            assert!(saved.diagnostics.is_empty(), "{:?}", saved.diagnostics);
            assert_eq!(
                saved.agent_command.as_deref(),
                Some("/usr/local/bin/claude")
            );
            assert_eq!(saved.agent_args, vec!["--print", "{guide}"]);
        },
    );
}

#[test]
fn color_scheme_switch_preserves_external_conflict_and_allows_clean_saves() {
    crate::platform::style::run_on_gtk_test_thread(
        "color_scheme_switch_preserves_external_conflict_and_allows_clean_saves",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let core_scheme = Arc::clone(&services.core);
            let dlg = SettingsDialog::new(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(move |choice| {
                    crate::services::ui_prefs::save_color_scheme_with_digests(&core_scheme, choice)
                        .ok()
                }),
                Rc::new(|| None),
            );
            assert!(
                pump_until(2000, || !dlg.inner.state.borrow().digest.is_empty()),
                "settings dialog should load initial config"
            );

            dlg.select_color_scheme(ColorSchemeChoice::Dark);
            dlg.select_color_scheme(ColorSchemeChoice::Light);
            dlg.inner.font_spin.set_value(17.0);
            SettingsDialog::save_config_impl(&dlg.inner, false);
            assert!(
                pump_until(2500, || {
                    services
                        .core
                        .editable_config()
                        .is_ok_and(|c| (c.font_size - 17.0).abs() < 0.01)
                }),
                "clean save after repeated scheme switches should succeed"
            );
            assert!(!dlg.last_conflict_for_test());
            assert_eq!(services.core.color_scheme().unwrap(), "light");

            let cfg_path =
                std::path::PathBuf::from(services.core.editable_config().unwrap().config_path);
            let raw = std::fs::read_to_string(&cfg_path).unwrap();
            let external_b = raw.replace("font_size = 17", "font_size = 19");
            assert_ne!(raw, external_b);
            std::fs::write(&cfg_path, &external_b).unwrap();

            dlg.select_color_scheme(ColorSchemeChoice::Dark);
            let menu_digests = crate::services::ui_prefs::save_color_scheme_with_digests(
                &services.core,
                ColorSchemeChoice::System,
            )
            .ok();
            dlg.sync_color_scheme_with_digests(
                ColorSchemeChoice::System,
                menu_digests.as_ref().map(|(b, a)| (b.as_str(), a.as_str())),
            );

            dlg.inner.font_spin.set_value(15.0);
            SettingsDialog::save_config_impl(&dlg.inner, false);
            assert!(
                pump_until(2500, || dlg.last_conflict_for_test()),
                "external modification before scheme switch must still trigger conflict"
            );
            let on_disk = services.core.editable_config().unwrap();
            assert!(
                (on_disk.font_size - 19.0).abs() < 0.01,
                "external config B must remain intact on disk, got {}",
                on_disk.font_size
            );
            dlg.force_close();
        },
    );
}

#[test]
fn protocol_agent_profiles_discovery_non_overwrite_proxy_env_and_legacy_roundtrip() {
    crate::platform::style::run_on_gtk_test_thread(
        "protocol_agent_profiles_discovery_non_overwrite_proxy_env_and_legacy_roundtrip",
        || {
            use std::os::unix::fs::PermissionsExt;

            let tmp = tempfile::tempdir().unwrap();
            let bin = tmp.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let mock_acp = bin.join("agy");
            let mock_omp = bin.join("omp");
            let mock_codex = bin.join("codex");
            for path in [&mock_acp, &mock_omp, &mock_codex] {
                std::fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }

            let services = make_test_services(&tmp);
            let cfg_path =
                std::path::PathBuf::from(services.core.editable_config_full().unwrap().config_path);
            std::fs::write(
                &cfg_path,
                "# L29A-EXTERNAL-COMMENT\nfont_size = 15.0\ndefault_view = \"reading\"\n\n[[agent.profiles]]\nid = \"legacy-term\"\nname = \"Legacy Terminal\"\ncommand = \"/bin/sh\"\nargs = [\"{guide}\"]\n",
            )
            .unwrap();

            let dlg = SettingsDialog::new(
                Arc::clone(&services),
                Some(bin.to_string_lossy().into_owned()),
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2500, || {
                dlg.config_loaded_for_test() && dlg.unadded_discovered_ids_for_test().len() == 3
            }));

            // 旧终端配置档不在 UI 暴露；本机已安装自动显示 3 项官方协议 CLI
            assert!(dlg.visible_profile_ids_for_test().is_empty());
            assert!(dlg.discovered_group_visible_for_test());
            assert!(!dlg.detail_fields_visibility_for_test().0);

            // 点击本机已安装添加 agy，再修改其名称后继续添加 omp/codex，绝不覆盖前一项
            assert!(dlg.add_detected_agent_for_test("agy"));
            assert_eq!(dlg.visible_profile_ids_for_test(), vec!["agy"]);
            assert_eq!(dlg.unadded_discovered_ids_for_test().len(), 2);
            let (name, proto_idx, cmd, args, _, _) = dlg.profile_form_snapshot_for_test();
            assert_eq!(name, "Antigravity CLI");
            assert_eq!(proto_idx, 0);
            assert!(cmd.ends_with("/agy"));
            assert_eq!(args, vec!["acp", "--stdio"]);
            assert!(
                pump_until(2500, || {
                    dlg.last_probe_for_test()
                        .is_some_and(|p| p.available && p.error.is_none())
                }),
                "detected ACP profile must probe available"
            );
            dlg.set_profile_fields_for_test(
                Some("My Antigravity"),
                0,
                &cmd,
                "acp --stdio --label \"my workspace\"",
            );

            // 追加 OMP 与 Codex 后，本机已安装组全部已添加 -> 自动隐藏
            assert!(dlg.add_detected_agent_for_test("omp"));
            dlg.set_proxy_for_test(1, ""); // Direct -> force_direct
            assert!(dlg.add_detected_agent_for_test("codex"));
            assert!(dlg.unadded_discovered_ids_for_test().is_empty());
            assert!(!dlg.discovered_group_visible_for_test());

            // 额外验证预设/自定义追加不覆盖且可删除，以及 MCP 复制输出完整 JSON
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("codex").unwrap());
            assert_eq!(dlg.visible_profile_ids_for_test().len(), 4);
            let added_preset_id = dlg.visible_profile_ids_for_test().pop().unwrap();
            assert_ne!(added_preset_id, "codex");
            dlg.add_custom_profile_for_test();
            let added_custom_id = dlg.visible_profile_ids_for_test().pop().unwrap();
            assert_eq!(added_custom_id, "custom");
            dlg.delete_profile_for_test(&added_custom_id);
            dlg.delete_profile_for_test(&added_preset_id);
            assert_eq!(dlg.visible_profile_ids_for_test().len(), 3);
            let mcp_json = dlg.copy_mcp_config_for_test();
            assert!(mcp_json.contains("\"mcpServers\"") && mcp_json.contains("\"hortus\""));

            // 确认第一个配置档未被后续添加覆盖
            dlg.select_profile_for_test(0);
            let (kept_name, _, _, kept_args, _, _) = dlg.profile_form_snapshot_for_test();
            assert_eq!(kept_name, "My Antigravity");
            assert_eq!(kept_args, vec!["acp", "--stdio", "--label", "my workspace"]);

            // 切回 Codex 配置自定义代理与环境变量并设为默认
            dlg.select_profile_for_test(2);
            dlg.set_selected_as_default_for_test();
            dlg.set_proxy_for_test(2, "http://127.0.0.1:7890");
            assert_eq!(dlg.detail_fields_visibility_for_test(), (true, true, false));

            // 非法环境变量阻止写盘并保持未关闭
            dlg.set_env_for_test("BROKEN_ENV_LINE", "DROP_ME");
            dlg.save_config_for_test(false);
            assert!(!dlg.save_status_text_for_test().is_empty());
            assert!(!dlg.saved_and_closed_for_test());
            assert_eq!(
                services
                    .core
                    .editable_config_full()
                    .unwrap()
                    .agent_profiles
                    .len(),
                1
            );

            // 修正后保存：旧终端档无损保留、3 个协议档完整落盘、默认指向 codex、外部注释保留
            dlg.set_env_for_test("NO_COLOR=1\nCUSTOM_FLAG=yes", "OLD_PROXY\nTEMP_VAR");
            dlg.save_config_for_test(false);
            assert!(
                pump_until(2500, || {
                    services.config.snapshot().agent_profiles_full.len() == 4
                }),
                "protocol profiles and preserved legacy profile must save cleanly"
            );
            assert!(dlg.saved_and_closed_for_test());
            let reloaded = services.core.editable_config_full().unwrap();
            assert!(
                reloaded.diagnostics.is_empty(),
                "{:?}",
                reloaded.diagnostics
            );
            assert_eq!(reloaded.agent_default_profile.as_deref(), Some("codex"));
            assert_eq!(reloaded.agent_profiles[0].id, "legacy-term");
            assert_eq!(reloaded.agent_profiles[0].adapter, None);
            assert_eq!(reloaded.agent_profiles[1].name, "My Antigravity");
            assert_eq!(
                reloaded.agent_profiles[1].args,
                vec!["acp", "--stdio", "--label", "my workspace"]
            );
            assert_eq!(
                reloaded.agent_profiles[2]
                    .proxy
                    .as_ref()
                    .map(|p| p.mode.as_str()),
                Some("force_direct")
            );
            let codex_saved = &reloaded.agent_profiles[3];
            assert_eq!(codex_saved.adapter.as_deref(), Some("codex"));
            assert_eq!(
                codex_saved.proxy.as_ref().map(|p| p.mode.as_str()),
                Some("force_proxy")
            );
            assert_eq!(
                codex_saved.proxy.as_ref().and_then(|p| p.url.as_deref()),
                Some("http://127.0.0.1:7890")
            );
            assert_eq!(
                codex_saved.env.get("NO_COLOR").map(String::as_str),
                Some("1")
            );
            assert_eq!(codex_saved.env_unset, vec!["OLD_PROXY", "TEMP_VAR"]);

            let raw = std::fs::read_to_string(&cfg_path).unwrap();
            assert!(raw.contains("# L29A-EXTERNAL-COMMENT"));
            dlg.force_close();
        },
    );
}

#[test]
fn duplicate_in_flight_save_is_ignored_and_save_buttons_toggle_sensitivity() {
    crate::platform::style::run_on_gtk_test_thread(
        "duplicate_in_flight_save_is_ignored_and_save_buttons_toggle_sensitivity",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let dlg = SettingsDialog::new(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(
                pump_until(2000, || dlg.config_loaded_for_test()),
                "settings dialog should load initial config"
            );
            assert_eq!(dlg.save_buttons_sensitive_for_test(), [true; 3]);
            dlg.set_font_size_for_test(17.0);
            dlg.save_config_for_test(false);
            assert_eq!(dlg.save_buttons_sensitive_for_test(), [false; 3]);
            dlg.save_config_for_test(false);
            assert!(
                pump_until(2500, || dlg.save_buttons_sensitive_for_test() == [true; 3]),
                "save buttons should restore after in-flight save finishes"
            );
            assert!(!dlg.last_conflict_for_test());
            assert!(
                services
                    .core
                    .editable_config()
                    .is_ok_and(|c| (c.font_size - 17.0).abs() < 0.01),
                "first save should persist font size 17"
            );
            assert!(dlg.saved_and_closed_for_test());
            dlg.force_close();
        },
    );
}

#[test]
fn in_flight_save_with_changed_form_chains_newer_value_without_overwriting_controls() {
    crate::platform::style::run_on_gtk_test_thread(
        "in_flight_save_with_changed_form_chains_newer_value_without_overwriting_controls",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let dlg = SettingsDialog::new(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(
                pump_until(2000, || dlg.config_loaded_for_test()),
                "settings dialog should load initial config"
            );
            dlg.set_font_size_for_test(17.0);
            dlg.save_config_for_test(false);
            dlg.set_font_size_for_test(18.5);
            dlg.save_config_for_test(false);
            assert_eq!(dlg.save_buttons_sensitive_for_test(), [false; 3]);
            assert!(
                pump_until(3000, || {
                    services
                        .core
                        .editable_config()
                        .is_ok_and(|c| (c.font_size - 18.5).abs() < 0.01)
                }),
                "chained save should persist the newer dirty spin value"
            );
            assert!(pump_until(2500, || {
                dlg.save_buttons_sensitive_for_test() == [true; 3]
            }));
            assert!(!dlg.last_conflict_for_test());
            assert!((dlg.inner.font_spin.value() - 18.5).abs() < 0.01);
            assert!(dlg.saved_and_closed_for_test());
            dlg.force_close();
        },
    );
}

#[test]
fn in_flight_save_with_changed_form_reports_external_conflict_without_losing_dirty_value() {
    crate::platform::style::run_on_gtk_test_thread(
        "in_flight_save_with_changed_form_reports_external_conflict_without_losing_dirty_value",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let dlg = SettingsDialog::new(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                ColorSchemeChoice::System,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(
                pump_until(2000, || dlg.config_loaded_for_test()),
                "settings dialog should load initial config"
            );
            let cfg_path =
                std::path::PathBuf::from(services.core.editable_config().unwrap().config_path);
            dlg.set_font_size_for_test(17.0);
            dlg.save_config_for_test(false);
            assert_eq!(dlg.save_buttons_sensitive_for_test(), [false; 3]);
            // 推进一次主上下文以启动异步任务，随后只轮询磁盘、不派发完成回调。
            let _ = gtk4::glib::MainContext::default().iteration(false);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if services
                    .core
                    .editable_config()
                    .is_ok_and(|c| (c.font_size - 17.0).abs() < 0.01)
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "in-flight save should write font size 17"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let raw = std::fs::read_to_string(&cfg_path).unwrap();
            let external = raw.replace("font_size = 17", "font_size = 19");
            assert_ne!(raw, external);
            std::fs::write(&cfg_path, external).unwrap();
            dlg.set_font_size_for_test(18.5);
            dlg.save_config_for_test(false);
            assert!(
                pump_until(3000, || dlg.last_conflict_for_test()),
                "chained save must report external modification conflict"
            );
            assert!(pump_until(2500, || {
                dlg.save_buttons_sensitive_for_test() == [true; 3]
            }));
            assert!((dlg.inner.font_spin.value() - 18.5).abs() < 0.01);
            let on_disk = services.core.editable_config().unwrap();
            assert!(
                (on_disk.font_size - 19.0).abs() < 0.01,
                "external config B must remain intact on disk, got {}",
                on_disk.font_size
            );
            dlg.force_close();
        },
    );
}
