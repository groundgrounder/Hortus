// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L34a 回归测试与隔离 Xvfb 视觉证据采集（内置 API Agent Wave A：0600 密钥存储、共享模型缓存、
//! 三态协议切换、7 家单源预设、精细作用域取消、零泄漏与 3 张证据截图）。

use crate::agent::protocol_bridge::ProcessRuntimeFactory;
use crate::core::ColorSchemeChoice;
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::i18n::{Key, fmt1, tr};
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::{ApiModelsCache, ApiSecretStore, AppServices, InMemoryApiSecretStore};
use crate::settings::agent_profile_form::{
    ProtocolAgentPreset, api_provider_presets, localize_api_error_key,
};
use crate::settings::dialog::ApiRuntimeFactory;
use crate::settings::{SettingsDialog, SettingsPage};
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::{ApiAgentRuntimeHandle, CoreError, WorkspaceCore};
use libadwaita as adw;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct ScriptedApiRuntimeFactory {
    build_calls: AtomicUsize,
    next_script: Mutex<String>,
}

impl ScriptedApiRuntimeFactory {
    fn new(script_json: String) -> Arc<Self> {
        Arc::new(Self {
            build_calls: AtomicUsize::new(0),
            next_script: Mutex::new(script_json),
        })
    }

    fn set_script(&self, script_json: String) {
        *self.next_script.lock().unwrap() = script_json;
    }

    fn build_count(&self) -> usize {
        self.build_calls.load(Ordering::Acquire)
    }
}

impl ApiRuntimeFactory for ScriptedApiRuntimeFactory {
    fn build(&self) -> Result<Arc<ApiAgentRuntimeHandle>, CoreError> {
        self.build_calls.fetch_add(1, Ordering::AcqRel);
        let script = self.next_script.lock().unwrap().clone();
        ApiAgentRuntimeHandle::new_mock(script)
    }
}

fn make_services_with(
    tmp: &tempfile::TempDir,
    secrets: Arc<InMemoryApiSecretStore>,
    cache: Arc<ApiModelsCache>,
) -> Arc<AppServices> {
    let cfg = tmp.path().join("cfg");
    let cache_dir = tmp.path().join("cache");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();
    let core = WorkspaceCore::in_directories(
        cfg.to_string_lossy().into_owned(),
        cache_dir.to_string_lossy().into_owned(),
    )
    .unwrap();
    AppServices::init_for_test_with_secrets(core, secrets, cache)
}

fn make_openai_probe_ok_script(model: &str, delay_ms: u64) -> String {
    let sse = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"model": model, "choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]})
    );
    json!([{
        "status": 200,
        "body": sse,
        "delay_ms": delay_ms,
        "expect_path": "/v1/chat/completions"
    }])
    .to_string()
}

fn make_models_ok_script(models: &[&str], delay_ms: u64) -> String {
    let data: Vec<_> = models.iter().map(|id| json!({"id": id})).collect();
    json!([{
        "status": 200,
        "body": json!({"data": data}).to_string(),
        "delay_ms": delay_ms,
        "expect_path": "/v1/models"
    }])
    .to_string()
}

#[test]
fn l34a_add_menu_presets_mode_switch_guards_and_key_status() {
    run_on_gtk_test_thread(
        "l34a_add_menu_presets_mode_switch_guards_and_key_status",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            let cache = ApiModelsCache::in_memory();
            let services = make_services_with(&tmp, Arc::clone(&secrets), Arc::clone(&cache));
            let api_factory = ScriptedApiRuntimeFactory::new("[]".into());
            let dlg = SettingsDialog::new_with_factories(
                services,
                None,
                BTreeMap::new(),
                Arc::new(ProcessRuntimeFactory),
                api_factory.clone(),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            // 1. Add menu: 13 CLI presets + Custom API + Custom Command
            assert_eq!(dlg.add_preset_labels_for_test().len(), 13);
            let (custom_api_lbl, custom_cmd_lbl) = dlg.add_menu_custom_labels_for_test();
            assert_eq!(custom_api_lbl, tr(Key::SettingsProfileAddCustomApi));
            assert_eq!(custom_cmd_lbl, tr(Key::SettingsProfileAddCustomCmd));

            // 2. Add Custom API profile -> defaults to first preset (DeepSeek)
            dlg.add_custom_api_profile_for_test();
            let (prov_vis, url_vis, model_vis, cmd_vis, env_vis) = dlg.api_visibility_for_test();
            assert!(prov_vis && url_vis && model_vis);
            assert!(!cmd_vis && !env_vis);
            let api0 = dlg.api_profile_snapshot_for_test().expect("api profile");
            assert_eq!(api0.base_url, api_provider_presets()[0].base_url);
            assert_eq!(api0.model, api_provider_presets()[0].models[0]);
            assert_eq!(api0.max_steps, Some(16));

            // 3. Provider presets & manual URL reverse reflection
            dlg.select_api_provider_for_test(2); // Anthropic
            let api_ant = dlg.api_profile_snapshot_for_test().unwrap();
            assert_eq!(api_ant.format, "anthropic");
            assert_eq!(api_ant.base_url, api_provider_presets()[2].base_url);
            assert_eq!(api_ant.model, api_provider_presets()[2].models[0]);

            // No-op guard: changing model then re-selecting same provider must NOT overwrite model
            dlg.set_api_model_for_test("claude-custom-model");
            dlg.select_api_provider_for_test(2);
            assert_eq!(
                dlg.api_profile_snapshot_for_test().unwrap().model,
                "claude-custom-model"
            );

            // Manual URL reflects Custom (7) and back to Ollama (6)
            dlg.set_api_base_url_for_test("https://my-gateway.example/v1");
            assert_eq!(dlg.api_provider_selected_for_test(), 7);
            dlg.set_api_base_url_for_test("http://127.0.0.1:11434/v1");
            assert_eq!(dlg.api_provider_selected_for_test(), 6);
            let (hint_local, clear_local) = dlg.api_key_status_for_test();
            assert_eq!(hint_local, tr(Key::SettingsApiKeyLocalOptional));
            assert!(!clear_local);

            // 4. Switch ACP -> Codex -> API preserves id and name
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("codex").unwrap());
            dlg.set_profile_fields_for_test(Some("Bridge Profile"), 1, "codex", "app-server");
            let id_before = dlg.visible_profile_ids_for_test()[1].clone();
            dlg.set_protocol_mode_for_test(2);
            let switched = dlg
                .api_profile_snapshot_for_test()
                .expect("switched to api");
            assert_eq!(switched.id, id_before);
            assert_eq!(switched.name, "Bridge Profile");
            assert!(dlg.api_visibility_for_test().0);
            dlg.set_protocol_mode_for_test(0);
            assert!(!dlg.api_visibility_for_test().0);
            assert!(dlg.api_visibility_for_test().3);

            // 5. Passive operations never invoke API runtime factory
            pump_ms(80);
            assert_eq!(api_factory.build_count(), 0);
        },
    );
}

#[test]
fn l34a_validation_save_zero_plaintext_delete_cleanup_and_conflict() {
    run_on_gtk_test_thread(
        "l34a_validation_save_zero_plaintext_delete_cleanup_and_conflict",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            let cache = ApiModelsCache::in_memory();
            let services = make_services_with(&tmp, Arc::clone(&secrets), Arc::clone(&cache));
            let dlg = SettingsDialog::new_with_factories(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                Arc::new(ProcessRuntimeFactory),
                ScriptedApiRuntimeFactory::new("[]".into()),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            dlg.add_custom_api_profile_for_test();
            let api_id = dlg.visible_profile_ids_for_test()[0].clone();
            dlg.set_api_key_for_test("sk-top-secret-never-in-toml");

            // Invalid base_url: does NOT auto-expand advanced section, does NOT write secret
            dlg.set_api_base_url_for_test("file:///tmp/bad");
            dlg.save_config_for_test(false);
            assert!(!dlg.api_advanced_expanded_for_test());
            assert!(
                dlg.agent_save_status_text_for_test()
                    .contains(tr(Key::SettingsApiValidationBaseUrl))
            );
            assert_eq!(secrets.read_key(&api_id).unwrap(), None);

            // Restore valid URL; invalid temperature DOES auto-expand advanced section
            dlg.set_api_base_url_for_test("https://api.deepseek.com/v1");
            dlg.set_api_advanced_for_test(1, "2.8", "", "16");
            dlg.save_config_for_test(false);
            assert!(dlg.api_advanced_expanded_for_test());
            assert!(
                dlg.agent_save_status_text_for_test()
                    .contains(tr(Key::SettingsApiValidationTemperature))
            );
            assert_eq!(secrets.read_key(&api_id).unwrap(), None);

            // Invalid max_tokens & max_steps
            dlg.set_api_advanced_for_test(1, "0.5", "0", "16");
            dlg.save_config_for_test(false);
            assert!(
                dlg.agent_save_status_text_for_test()
                    .contains(tr(Key::SettingsApiValidationMaxTokens))
            );
            dlg.set_api_advanced_for_test(1, "0.5", "1024", "99");
            dlg.save_config_for_test(false);
            assert!(
                dlg.agent_save_status_text_for_test()
                    .contains(tr(Key::SettingsApiValidationMaxSteps))
            );

            // External conflict must NOT touch secrets
            dlg.set_api_advanced_for_test(2, "0.7", "2048", "12");
            let cfg_path = services.core.editable_config_full().unwrap().config_path;
            let orig_cfg = std::fs::read_to_string(&cfg_path).unwrap();
            std::fs::write(&cfg_path, format!("{orig_cfg}\n# external edit\n")).unwrap();
            dlg.save_config_for_test(false);
            assert!(pump_until(2000, || dlg.last_conflict_for_test()));
            assert_eq!(secrets.read_key(&api_id).unwrap(), None);

            // Force overwrite succeeds, stores secret in store, ZERO plaintext in config.toml
            dlg.save_config_for_test(true);
            assert!(pump_until(2500, || dlg.saved_and_closed_for_test()));
            assert_eq!(
                secrets.read_key(&api_id).unwrap().as_deref(),
                Some("sk-top-secret-never-in-toml")
            );
            let saved_toml = std::fs::read_to_string(&cfg_path).unwrap();
            assert!(!saved_toml.contains("api_key"));
            assert!(!saved_toml.contains("sk-top-secret-never-in-toml"));
            assert_eq!(services.config.snapshot().api_profiles.len(), 1);
            assert!(services.config.snapshot().agent_configured);

            // Partial failure: config saved, secret write fails -> shows SettingsApiKeySaveFailed
            cache.set_models(&api_id, vec!["deepseek-flash".into()]);
            secrets.set_fail_writes(true);
            let dlg2 = SettingsDialog::new_with_factories(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                Arc::new(ProcessRuntimeFactory),
                ScriptedApiRuntimeFactory::new("[]".into()),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg2.config_loaded_for_test()));
            assert!(pump_until(2000, || {
                dlg2.api_key_status_for_test() == (tr(Key::SettingsApiKeyStored).to_string(), true)
            }));
            let (stored_hint, show_clear) = dlg2.api_key_status_for_test();
            assert_eq!(stored_hint, tr(Key::SettingsApiKeyStored));
            assert!(show_clear);
            // Empty draft guard: leaving key field blank preserves stored key
            dlg2.set_api_key_for_test("");
            dlg2.set_api_key_for_test("sk-new-key-fails-write");
            dlg2.save_config_for_test(false);
            assert!(pump_until(2500, || {
                dlg2.agent_save_status_text_for_test() == tr(Key::SettingsApiKeySaveFailed)
            }));
            assert!(!dlg2.saved_and_closed_for_test());

            // Retry after write failure: pending draft survives apply_editable_config and stores key
            secrets.set_fail_writes(false);
            dlg2.save_config_for_test(false);
            assert!(pump_until(2500, || dlg2.saved_and_closed_for_test()));
            assert_eq!(
                secrets.read_key(&api_id).unwrap().as_deref(),
                Some("sk-new-key-fails-write")
            );

            // Deleting API profile cleans up BOTH secret and shared models cache
            cache.set_models(&api_id, vec!["deepseek-flash".into()]);
            dlg2.delete_profile_for_test(&api_id);
            dlg2.save_config_for_test(false);
            assert!(pump_until(2500, || dlg2.saved_and_closed_for_test()));
            assert_eq!(secrets.read_key(&api_id).unwrap(), None);
            assert_eq!(cache.models(&api_id), None);
        },
    );
}

#[test]
fn l34a_explicit_models_and_probe_cancellation_scopes_and_12_errors() {
    run_on_gtk_test_thread(
        "l34a_explicit_models_and_probe_cancellation_scopes_and_12_errors",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            let cache = ApiModelsCache::in_memory();
            let services = make_services_with(&tmp, Arc::clone(&secrets), Arc::clone(&cache));
            let api_factory = ScriptedApiRuntimeFactory::new("[]".into());
            let dlg = SettingsDialog::new_with_factories(
                services,
                None,
                BTreeMap::new(),
                Arc::new(ProcessRuntimeFactory),
                api_factory.clone(),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            dlg.add_custom_api_profile_for_test();
            let api_id = dlg.visible_profile_ids_for_test()[0].clone();
            dlg.set_api_key_for_test("sk-mock-key-abc");

            // 1. Explicit list_api_models success -> cache + "Loaded N models" button
            api_factory.set_script(make_models_ok_script(
                &["deepseek-flash", "deepseek-v4-pro"],
                0,
            ));
            dlg.start_api_models_fetch_for_test();
            assert!(pump_until(2500, || {
                let (loading, btn_vis, _, _, _, _) = dlg.api_models_state_for_test();
                !loading && btn_vis
            }));
            let (_, btn_vis, btn_lbl, _, _, _) = dlg.api_models_state_for_test();
            assert!(btn_vis);
            assert_eq!(btn_lbl, fmt1(Key::SettingsApiLoadedModelsCount, 2));
            dlg.click_loaded_models_btn_for_test();
            assert_eq!(
                cache.models(&api_id),
                Some(vec!["deepseek-flash".into(), "deepseek-v4-pro".into()])
            );

            // 2. Explicit probe_api success -> "<model> · X.XX s" + real capabilities (NO MCP)
            api_factory.set_script(make_openai_probe_ok_script("deepseek-flash", 0));
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || {
                let (testing, visible, _, _, _) = dlg.api_probe_state_for_test();
                !testing && visible
            }));
            let (_, visible, msg, caps, caps_vis) = dlg.api_probe_state_for_test();
            assert!(visible && caps_vis);
            assert!(msg.starts_with("deepseek-flash · "), "got: {msg}");
            assert!(msg.ends_with(" s"), "must use seconds unit, got: {msg}");
            assert!(!msg.contains("ms"));
            assert!(caps.contains(&tr(Key::SettingsCapabilityStreaming).to_string()));
            assert!(caps.contains(&tr(Key::SettingsCapabilityResume).to_string()));
            assert!(caps.contains(&tr(Key::SettingsCapabilityApproval).to_string()));
            assert!(caps.contains(&tr(Key::SettingsCapabilityReadOnly).to_string()));
            assert!(!caps.contains(&tr(Key::SettingsCapabilityMcp).to_string()));

            // 3. Fine-grained invalidation:
            // Editing name preserves BOTH probe and loaded models
            dlg.set_profile_fields_for_test(Some("Renamed DeepSeek"), 2, "", "");
            assert!(dlg.api_probe_state_for_test().1);
            assert!(dlg.api_models_state_for_test().1);

            // Editing model clears ONLY probe, keeps loaded models
            dlg.set_api_model_for_test("deepseek-v4-pro");
            assert!(!dlg.api_probe_state_for_test().1);
            assert!(dlg.api_models_state_for_test().1);

            // Switching format clears both probe and loaded models (+ shared cache)
            dlg.set_api_format_for_test(true);
            assert!(!dlg.api_probe_state_for_test().1);
            assert!(!dlg.api_models_state_for_test().1);
            assert_eq!(cache.models(&api_id), None);
            dlg.set_api_format_for_test(false);

            // Re-run probe ok, then trigger models error -> probe result stays intact!
            api_factory.set_script(make_openai_probe_ok_script("deepseek-v4-pro", 0));
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || dlg.api_probe_state_for_test().1));
            api_factory.set_script(json!([{"status": 500, "body": "boom"}]).to_string());
            dlg.start_api_models_fetch_for_test();
            assert!(pump_until(2500, || {
                let (loading, _, _, hint_vis, _, _) = dlg.api_models_state_for_test();
                !loading && hint_vis
            }));
            assert!(dlg.api_probe_state_for_test().1); // untouched!
            assert_eq!(
                dlg.api_models_state_for_test().4,
                tr(Key::AgentApiErrNetworkError)
            );

            // 4. Empty models array shows dedicated empty hint
            api_factory.set_script(make_models_ok_script(&[], 0));
            dlg.start_api_models_fetch_for_test();
            assert!(pump_until(2500, || {
                let (loading, _, _, hint_vis, _, _) = dlg.api_models_state_for_test();
                !loading && hint_vis
            }));
            assert_eq!(
                dlg.api_models_state_for_test().4,
                tr(Key::SettingsApiModelsEmpty)
            );

            // 5. Probe auth_required error never leaks secret key
            api_factory.set_script(json!([{"status": 401, "body": "sk-mock-key-abc"}]).to_string());
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || dlg.api_probe_state_for_test().1));
            let (_, _, err_msg, _, caps_vis) = dlg.api_probe_state_for_test();
            assert_eq!(err_msg, tr(Key::AgentApiErrAuthRequired));
            assert!(!err_msg.contains("sk-mock-key-abc"));
            assert!(!caps_vis);

            // 6. Key read error clears previous green probe success
            api_factory.set_script(make_openai_probe_ok_script("deepseek-v4-pro", 0));
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || dlg.api_probe_state_for_test().1));
            dlg.click_api_key_clear_for_test();
            secrets.set_fail_reads(true);
            // Force read from secret store by saving a mock removal state reset via fresh profile
            dlg.add_custom_api_profile_for_test();
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || dlg.api_probe_state_for_test().1));
            assert_eq!(
                dlg.api_probe_state_for_test().2,
                tr(Key::SettingsApiKeyReadFailed)
            );
            secrets.set_fail_reads(false);

            // 7. Cancel in-flight API probe: token triggered, stale response dropped by generation
            api_factory.set_script(make_openai_probe_ok_script("slow", 400));
            dlg.set_api_key_for_test("sk-slow");
            dlg.start_connection_test_for_test();
            assert!(dlg.api_probe_state_for_test().0);
            assert!(!dlg.api_probe_cancel_triggered_for_test());
            dlg.cancel_connection_test_for_test();
            let (testing, visible, label, caps, caps_vis) = dlg.api_probe_state_for_test();
            assert!(!testing);
            assert!(!visible);
            assert!(label.is_empty());
            assert!(caps.is_empty());
            assert!(!caps_vis);
            assert!(dlg.api_probe_cancel_triggered_for_test());
            // Wait past the slow response delay: old outcome must not pollute the result label
            pump_ms(600);
            let (testing, visible, label, _, caps_vis) = dlg.api_probe_state_for_test();
            assert!(!testing);
            assert!(!visible);
            assert!(label.is_empty());
            assert!(!caps_vis);
            // Models fetch cancel still clears loading state
            api_factory.set_script(make_models_ok_script(&["slow-model"], 300));
            dlg.start_api_models_fetch_for_test();
            assert!(dlg.api_models_state_for_test().0);
            dlg.cancel_api_models_fetch_for_test();
            assert!(!dlg.api_models_state_for_test().0);

            // 8. Verify all 12 error keys map to non-empty localized text
            let keys = [
                "agent.auth_required",
                "agent.rate_limited",
                "agent.network_error",
                "agent.timeout",
                "agent.invalid_config",
                "agent.tools_unsupported",
                "agent.protocol_error",
                "agent.turn_busy",
                "agent.approval_expired",
                "agent.step_limit",
                "agent.cancelled",
                "agent.closed",
            ];
            for code in keys {
                assert!(!tr(localize_api_error_key(code)).is_empty(), "{code}");
            }

            // 9. Closing and dropping while in-flight yields strong_count == 0
            api_factory.set_script(make_openai_probe_ok_script("slow", 800));
            dlg.start_connection_test_for_test();
            let probe = dlg.strong_count_probe();
            dlg.force_close();
            drop(dlg);
            assert!(pump_until(1500, || probe() == 0));
            assert_eq!(probe(), 0);
        },
    );
}

#[test]
fn l34a_delete_key_retry_and_proxy_change_clear_models_cache() {
    run_on_gtk_test_thread(
        "l34a_delete_key_retry_and_proxy_change_clear_models_cache",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            let cache = ApiModelsCache::in_memory();
            let services = make_services_with(&tmp, Arc::clone(&secrets), Arc::clone(&cache));
            let api_factory = ScriptedApiRuntimeFactory::new("[]".into());
            let dlg = SettingsDialog::new_with_factories(
                Arc::clone(&services),
                None,
                BTreeMap::new(),
                Arc::new(ProcessRuntimeFactory),
                api_factory.clone(),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            // Part A: delete_key failure keeps pending id; retry after storage recovers cleans secret
            dlg.add_custom_api_profile_for_test();
            let deleted_api_id = dlg.visible_profile_ids_for_test()[0].clone();
            dlg.set_api_key_for_test("sk-delete-me");
            dlg.save_config_for_test(false);
            assert!(pump_until(2500, || dlg.saved_and_closed_for_test()));
            assert_eq!(
                secrets.read_key(&deleted_api_id).unwrap().as_deref(),
                Some("sk-delete-me")
            );

            secrets.set_fail_deletes(true);
            dlg.delete_profile_for_test(&deleted_api_id);
            dlg.save_config_for_test(false);
            assert!(pump_until(2500, || {
                dlg.agent_save_status_text_for_test() == tr(Key::SettingsApiKeySaveFailed)
            }));
            assert!(!dlg.saved_and_closed_for_test());
            assert_eq!(
                dlg.pending_api_key_deletes_for_test(),
                vec![deleted_api_id.clone()]
            );
            assert_eq!(
                secrets.read_key(&deleted_api_id).unwrap().as_deref(),
                Some("sk-delete-me")
            );

            secrets.set_fail_deletes(false);
            dlg.save_config_for_test(false);
            assert!(pump_until(2500, || dlg.saved_and_closed_for_test()));
            assert!(dlg.pending_api_key_deletes_for_test().is_empty());
            assert_eq!(secrets.read_key(&deleted_api_id).unwrap(), None);
            assert!(dlg.agent_save_status_text_for_test().is_empty());

            // Part B: proxy mode / URL changes clear loaded models UI and shared cache
            dlg.add_custom_api_profile_for_test();
            let proxy_api_id = dlg.visible_profile_ids_for_test()[0].clone();
            dlg.set_api_key_for_test("sk-proxy-models");
            api_factory.set_script(make_models_ok_script(&["model-a", "model-b"], 0));
            dlg.start_api_models_fetch_for_test();
            assert!(pump_until(2500, || {
                let (loading, btn_vis, _, _, _, _) = dlg.api_models_state_for_test();
                !loading && btn_vis
            }));
            assert_eq!(
                cache.models(&proxy_api_id),
                Some(vec!["model-a".into(), "model-b".into()])
            );

            // Switching proxy mode Follow -> Direct clears loaded models and cache immediately
            dlg.set_proxy_for_test(1, "");
            pump_ms(50);
            assert!(!dlg.api_models_state_for_test().1);
            assert_eq!(cache.models(&proxy_api_id), None);

            // Re-fetch under ForceProxy, then edit only the proxy URL -> clears again
            dlg.set_proxy_for_test(2, "http://127.0.0.1:7890");
            api_factory.set_script(make_models_ok_script(&["model-a", "model-b"], 0));
            dlg.start_api_models_fetch_for_test();
            assert!(pump_until(2500, || {
                let (loading, btn_vis, _, _, _, _) = dlg.api_models_state_for_test();
                !loading && btn_vis
            }));
            assert_eq!(
                cache.models(&proxy_api_id),
                Some(vec!["model-a".into(), "model-b".into()])
            );
            dlg.set_proxy_for_test(2, "http://127.0.0.1:7891");
            pump_ms(50);
            assert!(!dlg.api_models_state_for_test().1);
            assert_eq!(cache.models(&proxy_api_id), None);
        },
    );
}

fn capture_window_png(window: &adw::ApplicationWindow, output_path: &Path) -> Result<(), String> {
    for _ in 0..30 {
        let width = window.width().max(1);
        let height = window.height().max(1);
        let paintable = gtk4::WidgetPaintable::new(Some(window));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let Some(node) = snapshot.to_node() else {
            pump_ms(60);
            continue;
        };
        let Some(renderer) = gtk4::prelude::NativeExt::renderer(window) else {
            pump_ms(60);
            continue;
        };
        let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        let texture = renderer.render_texture(&node, Some(&bounds));
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        texture
            .save_to_png(output_path)
            .map_err(|e| format!("save_to_png failed: {e}"))?;
        return Ok(());
    }
    Err("failed to capture window PNG".into())
}

#[test]
fn l34a_capture_visual_evidence_when_env_set() {
    let Ok(out_dir_raw) = std::env::var("HORTUS_L34A_CAPTURE_DIR") else {
        return;
    };
    let out_dir = std::path::PathBuf::from(out_dir_raw);
    run_on_gtk_test_thread("l34a_capture_visual_evidence_when_env_set", move || {
        let _log_guard = GtkLogGuard::install();
        let app = adw::Application::builder()
            .application_id("io.github.groundgrounder.Hortus.l34a.evidence")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let out_dir = out_dir.clone();
        let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let panic_cb = Rc::clone(&panic_slot);
        app.connect_activate(move |app| {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::platform::style::install_css();
                let tmp = tempfile::tempdir().unwrap();
                let secrets = Arc::new(InMemoryApiSecretStore::new());
                secrets
                    .save_key("deepseek", "sk-evidence-placeholder")
                    .unwrap();
                secrets.save_key("anthropic", "sk-ant-placeholder").unwrap();
                let cache = ApiModelsCache::in_memory();
                let services = make_services_with(&tmp, Arc::clone(&secrets), Arc::clone(&cache));
                let style_mgr = adw::StyleManager::default();
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);

                let win = adw::ApplicationWindow::builder()
                    .application(app)
                    .default_width(920)
                    .default_height(920)
                    .title("Hortus")
                    .build();
                win.present();
                pump_ms(200);

                let api_factory = ScriptedApiRuntimeFactory::new(make_openai_probe_ok_script(
                    "deepseek-flash",
                    0,
                ));
                let dlg = SettingsDialog::new_with_factories(
                    services,
                    Some("/nonexistent".into()),
                    BTreeMap::new(),
                    Arc::new(ProcessRuntimeFactory),
                    api_factory.clone(),
                    ColorSchemeChoice::Light,
                    Rc::new(|_| {}),
                    Rc::new(|_| None),
                    Rc::new(|| None),
                );
                dlg.present(&win, Some(SettingsPage::Agent));
                assert!(pump_until(2000, || dlg.config_loaded_for_test()));

                // 1. OpenAI-compatible light mode + probe success with capability chips
                dlg.add_custom_api_profile_for_test();
                api_factory.set_script(make_models_ok_script(
                    &["deepseek-flash", "deepseek-v4-pro"],
                    0,
                ));
                dlg.start_api_models_fetch_for_test();
                assert!(pump_until(2500, || dlg.api_models_state_for_test().1));
                api_factory.set_script(make_openai_probe_ok_script("deepseek-flash", 0));
                dlg.start_connection_test_for_test();
                assert!(pump_until(2500, || dlg.api_probe_state_for_test().1));
                dlg.clear_agent_focus_for_test();
                pump_ms(120);
                dlg.scroll_agent_page_to_bottom_for_test();
                pump_ms(260);
                capture_window_png(&win, &out_dir.join("settings-api-openai-light.png"))
                    .expect("capture openai light");

                // 2. Anthropic dark mode + Advanced expander expanded showing AGENTS.md read-only note
                style_mgr.set_color_scheme(adw::ColorScheme::ForceDark);
                dlg.select_api_provider_for_test(2);
                dlg.set_api_advanced_for_test(2, "0.7", "4096", "16");
                dlg.set_api_advanced_expanded_for_test(true);
                dlg.clear_agent_focus_for_test();
                pump_ms(160);
                dlg.scroll_agent_page_to_bottom_for_test();
                pump_ms(280);
                capture_window_png(&win, &out_dir.join("settings-api-anthropic-dark.png"))
                    .expect("capture anthropic dark");

                // 3. Auth required error in light mode
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);
                dlg.set_api_advanced_expanded_for_test(false);
                api_factory
                    .set_script(json!([{"status": 401, "body": "unauthorized"}]).to_string());
                dlg.start_connection_test_for_test();
                assert!(pump_until(2500, || dlg.api_probe_state_for_test().1));
                dlg.clear_agent_focus_for_test();
                pump_ms(160);
                dlg.scroll_agent_page_to_bottom_for_test();
                pump_ms(280);
                capture_window_png(&win, &out_dir.join("settings-api-auth-err-light.png"))
                    .expect("capture auth err light");

                dlg.force_close();
                win.close();
                pump_ms(120);
            }));
            if let Err(payload) = res {
                *panic_cb.borrow_mut() = Some(payload);
            }
            app.quit();
        });
        app.run_with_args(&Vec::<String>::new());
        if let Some(payload) = panic_slot.borrow_mut().take() {
            std::panic::resume_unwind(payload);
        }
    });
}
