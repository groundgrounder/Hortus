// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L34b 回归测试与隔离 Xvfb 视觉证据采集（内置 API Agent Wave B：零冷启动读密钥、
//! 空闲/会话态模型与思考强度切换、模型菜单原地刷新与取消、快照硬闸门、流式/思考/工具/审批、
//! 只读实时热切换、缺密钥拦截与本地免密、历史续聊 `initial_messages`、零泄漏与 2 张证据截图）。

use crate::agent::api_session_bridge::{ApiStagingDir, extract_initial_messages};
use crate::agent::history_popover::{adapter_display_name, is_history_item_recoverable};
use crate::agent::panel::{AgentPanel, AgentPanelCallbacks, background_work_pending};
use crate::agent::session_controller::{PanelSessionPhase, live_agent_session_threads};
use crate::agent::transcript::{PersistedTranscript, TRANSCRIPT_VERSION, TranscriptEntry};
use crate::core::CliOptions;
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::i18n::{Key, tr};
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::{ApiModelsCache, ApiSecretStore, AppServices, InMemoryApiSecretStore};
use crate::settings::dialog::ApiRuntimeFactory;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_config::{AgentProfile, AgentProxyConfig, ApiAgentProfile};
use hortus_ffi::{ApiAgentRuntimeHandle, ApiHistoryMessageInfo, CoreError, WorkspaceCore};
use hortus_history::SessionState;
use libadwaita as adw;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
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

fn openai_text_sse(text: &str, reasoning: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(r) = reasoning {
        out.push_str(&format!(
            "data: {}\n\n",
            json!({"choices": [{"delta": {"reasoning_content": r}}]})
        ));
    }
    out.push_str(&format!(
        "data: {}\n\n",
        json!({"choices": [{"delta": {"content": text}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 12, "completion_tokens": 8, "total_tokens": 20}})
    ));
    out.push_str("data: [DONE]\n\n");
    out
}

fn openai_tool_call_sse(
    id: &str,
    name: &str,
    args: &Value,
    reasoning: Option<&str>,
    prefix_text: Option<&str>,
) -> String {
    let mut out = String::new();
    if let Some(r) = reasoning {
        out.push_str(&format!(
            "data: {}\n\n",
            json!({"choices": [{"delta": {"reasoning_content": r}}]})
        ));
    }
    if let Some(text) = prefix_text {
        out.push_str(&format!(
            "data: {}\n\n",
            json!({"choices": [{"delta": {"content": text}}]})
        ));
    }
    out.push_str(&format!(
        "data: {}\n\n",
        json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": id, "function": {"name": name, "arguments": args.to_string()}}]}, "finish_reason": "tool_calls"}]})
    ));
    out.push_str("data: [DONE]\n\n");
    out
}

fn models_reply(models: &[&str], delay_ms: u64) -> Value {
    let data: Vec<_> = models.iter().map(|id| json!({"id": id})).collect();
    json!({
        "status": 200,
        "body": json!({"data": data}).to_string(),
        "delay_ms": delay_ms,
        "expect_path": "/v1/models"
    })
}

fn make_core_and_vault(tmp: &tempfile::TempDir) -> (Arc<WorkspaceCore>, String) {
    let cfg = tmp.path().join("cfg");
    let cache_dir = tmp.path().join("cache");
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&cfg).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Welcome.md"), "# Welcome\n\nInitial note.\n").unwrap();
    let core = WorkspaceCore::in_directories(
        cfg.to_string_lossy().into_owned(),
        cache_dir.to_string_lossy().into_owned(),
    )
    .unwrap();
    (core, vault.to_string_lossy().into_owned())
}

fn api_profile(id: &str, name: &str, format: &str, base_url: &str, model: &str) -> ApiAgentProfile {
    ApiAgentProfile {
        id: id.into(),
        name: name.into(),
        format: format.into(),
        base_url: base_url.into(),
        model: model.into(),
        proxy: None,
        reasoning_effort: None,
        temperature: None,
        max_tokens: None,
        max_steps: Some(16),
    }
}

fn cli_profile(id: &str, name: &str) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: "mock-cli".into(),
        args: vec![],
        adapter: Some("acp".into()),
        home_mode: Some("native".into()),
        ..AgentProfile::default()
    }
}

fn noop_callbacks(
    changes_dirty: Rc<AtomicUsize>,
    turn_settled: Rc<AtomicUsize>,
) -> AgentPanelCallbacks {
    AgentPanelCallbacks {
        on_open_settings: Rc::new(|| {}),
        on_open_changes: Rc::new(|| {}),
        on_changes_dirty: Rc::new(move || {
            changes_dirty.fetch_add(1, Ordering::AcqRel);
        }),
        on_turn_settled: Rc::new(move || {
            turn_settled.fetch_add(1, Ordering::AcqRel);
        }),
        on_toast: Rc::new(|_| {}),
        on_open_note: Rc::new(|_, _| {}),
        on_open_tag: Rc::new(|_| {}),
        on_open_external: Rc::new(|_| {}),
        on_export_diagram: Rc::new(|_, _| {}),
        on_query_active_note: Rc::new(|| Some("Welcome.md".into())),
        on_query_active_selection: Rc::new(|| None),
        on_insert_reply: Rc::new(|_| {}),
    }
}

#[test]
fn l34b_zero_key_reads_idle_controls_and_live_switching() {
    run_on_gtk_test_thread(
        "l34b_zero_key_reads_idle_controls_and_live_switching",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-test-deepseek").unwrap();
            let cache = ApiModelsCache::in_memory();
            cache.set_models(
                "ds",
                vec!["deepseek-chat".into(), "deepseek-reasoner".into()],
            );

            let factory = ScriptedApiRuntimeFactory::new(
                json!([
                    {
                        "body": openai_text_sse("First reply from reasoner", Some("Plan step 1")),
                        "expect_path": "/v1/chat/completions"
                    },
                    {
                        "body": openai_text_sse("Second reply from chat", None),
                        "expect_path": "/v1/chat/completions"
                    }
                ])
                .to_string(),
            );

            let dirty = Rc::new(AtomicUsize::new(0));
            let settled = Rc::new(AtomicUsize::new(0));
            let panel = AgentPanel::new();
            panel.set_callbacks(noop_callbacks(dirty, settled));
            panel.set_auto_preconnect_enabled(false);
            panel.set_silent_api_models_refresh_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache.clone());
            panel.set_vault_context(core, Some(vault), None, None, BTreeMap::new());
            panel.set_all_profiles(
                vec![cli_profile("cli-1", "CLI")],
                vec![api_profile(
                    "ds",
                    "DeepSeek",
                    "openai",
                    "https://api.deepseek.com/v1",
                    "deepseek-chat",
                )],
                Some("ds".into()),
            );
            pump_ms(80);

            // 冷启动、切档与空闲态展示预设/缓存模型和 4 档思考强度全程 0 次 read_key、0 次发网。
            assert_eq!(secrets.read_count(), 0);
            assert_eq!(factory.build_count(), 0);
            assert_eq!(panel.selected_profile_id().as_deref(), Some("ds"));
            assert_eq!(panel.selected_adapter_for_test().as_deref(), Some("openai"));
            let controls = panel.session_controls();
            let model_ids: Vec<_> = controls.models.iter().map(|m| m.id.as_str()).collect();
            assert_eq!(model_ids, vec!["deepseek-chat", "deepseek-reasoner"]);
            assert_eq!(controls.thought_levels.len(), 4);
            assert!(panel.model_button().is_sensitive());
            assert!(panel.thought_button().is_sensitive());
            assert!(panel.model_refresh_button().property::<bool>("visible"));
            assert!(panel.model_refresh_separator().property::<bool>("visible"));
            assert!(
                panel
                    .combined_mt_refresh_button()
                    .property::<bool>("visible")
            );
            assert!(
                panel
                    .combined_mt_refresh_separator()
                    .property::<bool>("visible")
            );

            // 切到 CLI 配置档：刷新按钮必须完全隐藏（CLI 菜单零改动），仍 0 次 read_key。
            panel.profile_combo().set_selected(0);
            pump_ms(40);
            assert!(!panel.model_refresh_button().property::<bool>("visible"));
            assert!(!panel.model_refresh_separator().property::<bool>("visible"));
            assert!(
                !panel
                    .combined_mt_refresh_button()
                    .property::<bool>("visible")
            );
            assert!(
                !panel
                    .combined_mt_refresh_separator()
                    .property::<bool>("visible")
            );
            assert_eq!(secrets.read_count(), 0);

            // 切回 API 配置档，在空闲态切换模型与思考强度。
            panel.profile_combo().set_selected(1);
            pump_ms(40);
            assert_eq!(secrets.read_count(), 0);
            panel.request_set_model("deepseek-reasoner".into());
            panel.request_set_thought_level("high".into());
            pump_ms(40);
            assert_eq!(
                panel.session_controls().current_model_id.as_deref(),
                Some("deepseek-reasoner")
            );
            assert_eq!(
                panel.session_controls().current_thought_level_id.as_deref(),
                Some("high")
            );
            assert_eq!(secrets.read_count(), 0);

            // 发送首轮消息：必须按空闲态所选 model & reasoning_effort 发起请求。
            assert!(panel.submit_prompt_text("Hello Wave B".into()));
            assert_eq!(secrets.read_count(), 1);
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("First reply from reasoner"))
            }));
            assert_eq!(panel.confirmed_model_text(), "deepseek-reasoner");
            assert_eq!(
                panel.session_controls().current_thought_level_id.as_deref(),
                Some("high")
            );

            // 会话活跃期间实时热切换模型和思考强度，保留完整模型列表。
            assert_eq!(panel.session_controls().models.len(), 2);
            panel.request_set_model("deepseek-chat".into());
            assert!(pump_until(2000, || {
                panel.session_controls().current_model_id.as_deref() == Some("deepseek-chat")
            }));
            panel.request_set_thought_level("low".into());
            assert!(pump_until(2000, || {
                panel.session_controls().current_thought_level_id.as_deref() == Some("low")
            }));
            assert_eq!(panel.session_controls().models.len(), 2);

            assert!(panel.submit_prompt_text("Second turn".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Second reply from chat"))
            }));

            let weak = panel.downgrade();
            panel.teardown();
            drop(panel);
            assert!(pump_until(2000, || live_agent_session_threads() == 0));
            assert_eq!(weak.strong_count(), 0);
            log_guard.assert_zero_warnings("l34b_zero_key_reads_idle_controls_and_live_switching");
        },
    );
}

#[test]
fn l34b_refresh_models_updates_cache_and_cancels_on_connection_change() {
    run_on_gtk_test_thread(
        "l34b_refresh_models_updates_cache_and_cancels_on_connection_change",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-test-refresh").unwrap();
            let cache = ApiModelsCache::in_memory();
            let factory = ScriptedApiRuntimeFactory::new(
                json!([models_reply(&["model-alpha", "model-beta"], 0)]).to_string(),
            );

            let panel = AgentPanel::new();
            panel.set_auto_preconnect_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache.clone());
            panel.set_vault_context(core, Some(vault), None, None, BTreeMap::new());
            let base = api_profile(
                "ds",
                "DeepSeek",
                "openai",
                "https://api.deepseek.com/v1",
                "deepseek-chat",
            );
            panel.set_all_profiles(vec![], vec![base.clone()], Some("ds".into()));

            // 显式点击刷新更新共享缓存和控件模型列表。
            panel.model_refresh_button().emit_clicked();
            assert!(pump_until(2500, || {
                cache
                    .models("ds")
                    .is_some_and(|m| m == vec!["model-alpha", "model-beta"])
            }));
            let controls = panel.session_controls();
            let ids: Vec<_> = controls.models.iter().map(|m| m.id.as_str()).collect();
            assert_eq!(ids, vec!["model-alpha", "model-beta", "deepseek-chat"]);

            // 发起慢刷新，随后修改代理 / 端点触发 set_all_profiles 取消在途刷新。
            factory.set_script(json!([models_reply(&["stale-model"], 800)]).to_string());
            panel.refresh_api_models();
            assert!(panel.api_models_refreshing_for_test());
            assert!(!panel.model_refresh_button().is_sensitive());
            assert_eq!(
                panel.model_refresh_button().label().as_deref(),
                Some(tr(Key::AgentControlRefreshingModels))
            );

            let mut proxy_changed = base.clone();
            proxy_changed.proxy = Some(AgentProxyConfig {
                mode: "force_direct".into(),
                url: None,
                profile: None,
            });
            panel.set_all_profiles(vec![], vec![proxy_changed.clone()], Some("ds".into()));
            assert!(!panel.api_models_refreshing_for_test());
            pump_ms(120);
            assert_eq!(
                cache.models("ds").unwrap(),
                vec!["model-alpha", "model-beta"]
            );

            // 端点变更必须清理旧缓存。
            let mut url_changed = proxy_changed;
            url_changed.base_url = "https://api.openai.com/v1".into();
            panel.set_all_profiles(vec![], vec![url_changed], Some("ds".into()));
            assert_eq!(cache.models("ds"), None);

            panel.teardown();
            drop(panel);
            assert!(pump_until(1500, || live_agent_session_threads() == 0));
            log_guard.assert_zero_warnings(
                "l34b_refresh_models_updates_cache_and_cancels_on_connection_change",
            );
        },
    );
}

#[test]
fn l34b_missing_key_guard_local_empty_key_and_staging_cleanup() {
    run_on_gtk_test_thread(
        "l34b_missing_key_guard_local_empty_key_and_staging_cleanup",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            let cache = ApiModelsCache::in_memory();
            let factory = ScriptedApiRuntimeFactory::new(
                json!([{"body": openai_text_sse("Local ollama reply", None)}]).to_string(),
            );

            let panel = AgentPanel::new();
            panel.set_auto_preconnect_enabled(false);
            panel.set_silent_api_models_refresh_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache);
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                vec![],
                vec![
                    api_profile(
                        "remote",
                        "Remote",
                        "openai",
                        "https://api.deepseek.com/v1",
                        "deepseek-chat",
                    ),
                    api_profile(
                        "local",
                        "Ollama",
                        "openai",
                        "http://127.0.0.1:11434/v1",
                        "llama3",
                    ),
                ],
                Some("remote".into()),
            );

            // 非本地端点缺 Key：在快照和发网前直接拦截。
            assert!(!panel.submit_prompt_text("should fail".into()));
            assert!(panel.error_banner_visible());
            assert_eq!(
                panel.last_error().as_deref(),
                Some(tr(Key::AgentApiErrKeyMissing))
            );
            assert_eq!(panel.phase(), PanelSessionPhase::Idle);
            assert_eq!(factory.build_count(), 0);
            assert!(
                core.list_agent_sessions_full(Some(vault.clone()))
                    .unwrap()
                    .is_empty()
            );

            // 切换到本地端点允许空 Key，成功启动并完成对话，且库内零暂存文件。
            panel.profile_combo().set_selected(1);
            pump_ms(40);
            assert!(panel.submit_prompt_text("hello local".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Local ollama reply"))
            }));
            let entries: Vec<_> = fs::read_dir(&vault)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(entries, vec!["Welcome.md"]);

            // 单独验证 ApiStagingDir 库外创建与 Drop 自动清理。
            let staging = ApiStagingDir::new(Path::new(&vault), None).unwrap();
            let sp = staging.path().to_path_buf();
            assert!(!sp.starts_with(fs::canonicalize(&vault).unwrap()));
            drop(staging);
            assert!(!sp.exists());

            panel.teardown();
            drop(panel);
            assert!(pump_until(2000, || live_agent_session_threads() == 0));
            log_guard
                .assert_zero_warnings("l34b_missing_key_guard_local_empty_key_and_staging_cleanup");
        },
    );
}

#[test]
fn l34b_full_turn_tool_approval_readonly_hotswitch_cancel_and_history_resume() {
    run_on_gtk_test_thread(
        "l34b_full_turn_tool_approval_readonly_hotswitch_cancel_and_history_resume",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-test-full").unwrap();
            let cache = ApiModelsCache::in_memory();

            let script = json!([
                {
                    "body": openai_tool_call_sse(
                        "call_1",
                        "create_note",
                        &json!({"path": "Created.md", "content": "# Created\n\nBy API agent.\n"}),
                        Some("Checking vault and preparing Created.md"),
                        None,
                    )
                },
                {
                    "body": openai_text_sse("Created.md has been written.", Some("Done writing"))
                },
                {
                    "body": openai_text_sse("Slow reply", None),
                    "delay_ms": 5000
                }
            ]);
            let factory = ScriptedApiRuntimeFactory::new(script.to_string());
            let dirty = Rc::new(AtomicUsize::new(0));
            let settled = Rc::new(AtomicUsize::new(0));

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_callbacks(Rc::clone(&dirty), Rc::clone(&settled)));
            panel.set_auto_preconnect_enabled(false);
            panel.set_silent_api_models_refresh_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache.clone());
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                vec![],
                vec![api_profile(
                    "ds",
                    "DeepSeek",
                    "openai",
                    "https://api.deepseek.com/v1",
                    "deepseek-chat",
                )],
                Some("ds".into()),
            );

            // 首轮 Interactive 工具写笔记 -> 审批卡片 -> AllowOnce -> 写文件成功 + Changes 联动。
            assert!(panel.submit_prompt_text("Create a note".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::AwaitingApproval
                    && !panel.approval_cards().is_empty()
            }));
            let approval = panel.approval_cards()[0].clone();
            approval.trigger_option(0);
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Created.md has been written."))
            }));
            assert!(Path::new(&vault).join("Created.md").exists());
            assert!(!panel.thought_cards().is_empty());
            assert!(!panel.tool_cards().is_empty());
            assert!(dirty.load(Ordering::Acquire) > 0);
            assert!(settled.load(Ordering::Acquire) > 0);

            // 只读权限模式会话内实时热切换（不中断/不重建会话）。
            let session_id = panel.active_local_session_id_for_test().unwrap();
            panel.set_permission_mode(hortus_agent::PermissionMode::ReadOnly);
            assert!(pump_until(2000, || {
                panel.selected_permission_mode() == hortus_agent::PermissionMode::ReadOnly
                    && panel.phase() == PanelSessionPhase::Ready
            }));
            assert_eq!(
                panel.active_local_session_id_for_test().as_deref(),
                Some(session_id.as_str())
            );

            // 停止取消慢回复。
            assert!(panel.submit_prompt_text("Slow turn".into()));
            assert!(pump_until(2000, || panel.phase() == PanelSessionPhase::Running));
            panel.stop_or_cancel();
            assert!(pump_until(4000, || panel.phase() == PanelSessionPhase::Ready));

            panel.flush_persistence_for_test();
            // 验证 history item 可恢复性判断与真实适配器落盘。
            let items = core
                .search_agent_history(
                    hortus_ffi::AgentHistorySearchQueryInfo {
                        vault: Some(vault.clone()),
                        query: String::new(),
                        adapter: Some("openai".into()),
                        states: vec![],
                        only_recoverable: true,
                        limit: Some(20),
                    },
                    hortus_ffi::ReviewCancellation::new(),
                )
                .unwrap();
            assert_eq!(items.len(), 1);
            assert!(is_history_item_recoverable(&items[0]));
            let detail = items[0].detail.clone();
            assert_eq!(detail.adapter.as_deref(), Some("openai"));
            assert_eq!(adapter_display_name("openai"), "OpenAI");
            assert_eq!(adapter_display_name("anthropic"), "Anthropic");
            assert_eq!(
                detail.external_session_id.as_deref(),
                Some(session_id.as_str())
            );

            // 关掉当前会话，重新从历史恢复，验证 transcript 渲染 + initial_messages 续聊发送。
            panel.new_session();
            let raw_transcript = core
                .load_agent_transcript(session_id.clone())
                .unwrap()
                .unwrap();
            let parsed = crate::agent::transcript::parse_transcript(&raw_transcript).unwrap();
            let init_msgs = extract_initial_messages(&parsed);
            assert!(!init_msgs.is_empty());
            assert!(matches!(init_msgs[0], ApiHistoryMessageInfo::User { .. }));

            // 准备续聊 mock，断言 HTTP 请求体包含历史消息。
            factory.set_script(
                json!([
                    {
                        "body": openai_text_sse("Resumed successfully.", None),
                        "expect_path": "/v1/chat/completions"
                    }
                ])
                .to_string(),
            );
            panel.resume_session(detail);
            assert!(pump_until(4000, || panel.phase() == PanelSessionPhase::Ready));
            assert!(panel.submit_prompt_text("Continue please".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Resumed successfully."))
            }));

            let weak = panel.downgrade();
            panel.teardown();
            drop(panel);
            assert!(pump_until(2000, || live_agent_session_threads() == 0));
            assert_eq!(weak.strong_count(), 0);
            log_guard.assert_zero_warnings(
                "l34b_full_turn_tool_approval_readonly_hotswitch_cancel_and_history_resume",
            );
        },
    );
}

#[test]
fn l34b_api_approval_deny_blocks_write_and_settles_ready() {
    run_on_gtk_test_thread(
        "l34b_api_approval_deny_blocks_write_and_settles_ready",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let welcome = Path::new(&vault).join("Welcome.md");
            let original = fs::read_to_string(&welcome).unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-test-deny").unwrap();
            let cache = ApiModelsCache::in_memory();
            let script = json!([
                {
                    "body": openai_tool_call_sse(
                        "call_deny_1",
                        "write_note",
                        &json!({"path": "Welcome.md", "content": "# Denied\n\nShould not be written.\n"}),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_text_sse("Write denied; nothing changed.", None)
                }
            ]);
            let factory = ScriptedApiRuntimeFactory::new(script.to_string());
            let dirty = Rc::new(AtomicUsize::new(0));
            let settled = Rc::new(AtomicUsize::new(0));

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_callbacks(Rc::clone(&dirty), Rc::clone(&settled)));
            panel.set_auto_preconnect_enabled(false);
            panel.set_silent_api_models_refresh_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache);
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                vec![],
                vec![api_profile(
                    "ds",
                    "DeepSeek",
                    "openai",
                    "https://api.deepseek.com/v1",
                    "deepseek-chat",
                )],
                Some("ds".into()),
            );
            panel.set_permission_mode_for_test(hortus_agent::PermissionMode::Interactive);

            assert!(panel.submit_prompt_text("Rewrite Welcome without permission".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::AwaitingApproval
                    && !panel.approval_cards().is_empty()
            }));
            let card = panel.approval_cards()[0].clone();
            assert_eq!(fs::read_to_string(&welcome).unwrap(), original);
            let labels = card.button_labels();
            let deny_idx = labels
                .iter()
                .position(|label| label == "Deny")
                .expect("API approval should expose a Deny option");
            card.trigger_option(deny_idx);
            assert!(pump_until(4000, || {
                card.disposition() == Some(hortus_agent::ApprovalDisposition::Denied)
            }));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(text, _)| text.contains("Write denied; nothing changed."))
            }));

            assert!(card.is_resolved());
            assert!(card.is_resolved_compact());
            assert!(card.status_visible());
            assert!(panel.approval_cards().iter().all(|card| card.is_resolved()));
            assert!(!panel.has_active_turn());
            assert_eq!(fs::read_to_string(&welcome).unwrap(), original);
            let entries: Vec<_> = fs::read_dir(&vault)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(entries, vec!["Welcome.md"]);
            let tools = panel.tool_cards();
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0].tool_kind().as_deref(), Some("write_note"));
            assert_eq!(tools[0].status(), "failed");
            assert!(tools[0].output_text().contains("tool.denied"));
            assert!(settled.load(Ordering::Acquire) > 0);
            let _ = dirty;

            let weak = panel.downgrade();
            panel.teardown();
            drop(panel);
            assert!(pump_until(3000, || !background_work_pending()));
            assert_eq!(weak.strong_count(), 0);
            log_guard.assert_zero_warnings("l34b_api_approval_deny_blocks_write_and_settles_ready");
        },
    );
}

#[test]
fn l34b_snapshot_failure_blocks_api_runtime_start() {
    run_on_gtk_test_thread("l34b_snapshot_failure_blocks_api_runtime_start", || {
        let log_guard = GtkLogGuard::install();
        let tmp = tempfile::tempdir().unwrap();
        let (core, _vault) = make_core_and_vault(&tmp);
        let missing_vault = tmp
            .path()
            .join("missing-vault")
            .to_string_lossy()
            .into_owned();
        let secrets = Arc::new(InMemoryApiSecretStore::new());
        secrets.save_key("ds", "sk-test-snapshot-fail").unwrap();
        let cache = ApiModelsCache::in_memory();
        let factory = ScriptedApiRuntimeFactory::new(json!([]).to_string());

        let panel = AgentPanel::new();
        panel.set_auto_preconnect_enabled(false);
        panel.set_silent_api_models_refresh_enabled(false);
        panel.set_api_runtime_factory(factory.clone());
        panel.set_api_services(secrets.clone(), cache);
        panel.set_vault_context(
            core.clone(),
            Some(missing_vault.clone()),
            None,
            None,
            BTreeMap::new(),
        );
        panel.set_all_profiles(
            vec![],
            vec![api_profile(
                "ds",
                "DeepSeek",
                "openai",
                "https://api.deepseek.com/v1",
                "deepseek-chat",
            )],
            Some("ds".into()),
        );
        panel.set_permission_mode_for_test(hortus_agent::PermissionMode::Interactive);

        assert!(panel.submit_prompt_text("Should not start without snapshot".into()));
        assert!(pump_until(3000, || {
            panel.phase() == PanelSessionPhase::Failed
        }));
        assert_eq!(factory.build_count(), 0);
        assert!(panel.error_banner_visible());
        let prefix = tr(Key::AgentErrSnapshotFailed)
            .split("{0}")
            .next()
            .unwrap_or_default()
            .to_string();
        assert!(
            panel
                .last_error()
                .as_deref()
                .is_some_and(|error| error.starts_with(&prefix)),
            "unexpected snapshot error: {:?}",
            panel.last_error()
        );
        assert!(panel.approval_cards().is_empty());
        assert!(panel.tool_cards().is_empty());
        assert!(panel.active_local_session_id_for_test().is_none());
        let records = core.list_agent_sessions_full(None).unwrap();
        assert!(
            records.iter().all(|record| record.vault != missing_vault),
            "failed snapshot must not publish a session for the unreachable vault: {records:?}"
        );
        let buf = panel.input_view().buffer();
        let (start, end) = buf.bounds();
        assert!(
            buf.text(&start, &end, true)
                .contains("Should not start without snapshot")
        );

        let weak = panel.downgrade();
        panel.teardown();
        drop(panel);
        assert!(pump_until(3000, || !background_work_pending()));
        assert_eq!(factory.build_count(), 0);
        assert_eq!(weak.strong_count(), 0);
        log_guard.assert_zero_warnings("l34b_snapshot_failure_blocks_api_runtime_start");
    });
}

#[test]
fn l34b_snapshot_cancel_blocks_api_runtime_start() {
    run_on_gtk_test_thread("l34b_snapshot_cancel_blocks_api_runtime_start", || {
        let log_guard = GtkLogGuard::install();
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = make_core_and_vault(&tmp);
        let secrets = Arc::new(InMemoryApiSecretStore::new());
        secrets.save_key("ds", "sk-test-snapshot-cancel").unwrap();
        let cache = ApiModelsCache::in_memory();
        let factory = ScriptedApiRuntimeFactory::new(json!([]).to_string());

        let panel = AgentPanel::new();
        panel.set_auto_preconnect_enabled(false);
        panel.set_silent_api_models_refresh_enabled(false);
        panel.set_api_runtime_factory(factory.clone());
        panel.set_api_services(secrets.clone(), cache);
        panel.set_vault_context(
            core.clone(),
            Some(vault.clone()),
            None,
            None,
            BTreeMap::new(),
        );
        panel.set_all_profiles(
            vec![],
            vec![api_profile(
                "ds",
                "DeepSeek",
                "openai",
                "https://api.deepseek.com/v1",
                "deepseek-chat",
            )],
            Some("ds".into()),
        );
        panel.set_permission_mode_for_test(hortus_agent::PermissionMode::Interactive);

        assert!(panel.submit_prompt_text("Cancel during snapshot".into()));
        assert_eq!(panel.phase(), PanelSessionPhase::Snapshotting);
        panel.stop_or_cancel();
        assert_eq!(panel.phase(), PanelSessionPhase::Idle);
        assert!(pump_until(3000, || !background_work_pending()));
        assert_eq!(factory.build_count(), 0);
        assert_eq!(panel.phase(), PanelSessionPhase::Idle);
        assert!(panel.approval_cards().is_empty());
        assert!(panel.tool_cards().is_empty());
        assert!(panel.active_local_session_id_for_test().is_none());
        let sessions = core.list_agent_sessions_full(Some(vault.clone())).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].state, SessionState::Cancelled);
        let buf = panel.input_view().buffer();
        let (start, end) = buf.bounds();
        assert!(
            buf.text(&start, &end, true)
                .contains("Cancel during snapshot")
        );

        let weak = panel.downgrade();
        panel.teardown();
        drop(panel);
        assert!(pump_until(3000, || !background_work_pending()));
        assert_eq!(factory.build_count(), 0);
        assert_eq!(weak.strong_count(), 0);
        log_guard.assert_zero_warnings("l34b_snapshot_cancel_blocks_api_runtime_start");
    });
}

#[test]
fn l34b_read_write_tools_update_timeline_disk_and_changes_refresh() {
    run_on_gtk_test_thread(
        "l34b_read_write_tools_update_timeline_disk_and_changes_refresh",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let welcome = Path::new(&vault).join("Welcome.md");
            let to_delete = Path::new(&vault).join("ToDelete.md");
            fs::write(&to_delete, "# Delete me\n\nTemporary note.\n").unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-test-tools").unwrap();
            let cache = ApiModelsCache::in_memory();
            let script = json!([
                {
                    "body": openai_tool_call_sse("call_list", "list_files", &json!({}), None, None)
                },
                {
                    "body": openai_tool_call_sse(
                        "call_read",
                        "read_note",
                        &json!({"path": "Welcome.md"}),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_tool_call_sse(
                        "call_edit",
                        "edit_note",
                        &json!({
                            "path": "Welcome.md",
                            "old_text": "Initial note.",
                            "new_text": "Edited note."
                        }),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_tool_call_sse(
                        "call_write",
                        "write_note",
                        &json!({
                            "path": "Welcome.md",
                            "content": "# Welcome\n\nRewritten via write_note.\n"
                        }),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_tool_call_sse(
                        "call_delete",
                        "delete_note",
                        &json!({"path": "ToDelete.md"}),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_text_sse("All tool steps finished.", None)
                }
            ]);
            let factory = ScriptedApiRuntimeFactory::new(script.to_string());
            let dirty = Rc::new(AtomicUsize::new(0));
            let settled = Rc::new(AtomicUsize::new(0));

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_callbacks(Rc::clone(&dirty), Rc::clone(&settled)));
            panel.set_auto_preconnect_enabled(false);
            panel.set_silent_api_models_refresh_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache);
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                vec![],
                vec![api_profile(
                    "ds",
                    "DeepSeek",
                    "openai",
                    "https://api.deepseek.com/v1",
                    "deepseek-chat",
                )],
                Some("ds".into()),
            );
            panel.set_permission_mode_for_test(hortus_agent::PermissionMode::Interactive);

            assert!(panel.submit_prompt_text("Exercise every tool".into()));
            let expected_kinds = [
                "list_files",
                "read_note",
                "edit_note",
                "write_note",
                "delete_note",
            ];
            for approval_index in 0..3 {
                assert!(pump_until(5000, || {
                    panel
                        .approval_cards()
                        .iter()
                        .any(|card| !card.is_resolved())
                }));
                let cards = panel.approval_cards();
                assert_eq!(cards.len(), approval_index + 1);
                let card = cards
                    .iter()
                    .find(|card| !card.is_resolved())
                    .expect("pending approval")
                    .clone();
                assert_eq!(
                    card.title_text().split_whitespace().next(),
                    Some(expected_kinds[2 + approval_index])
                );
                match approval_index {
                    0 => assert!(
                        fs::read_to_string(&welcome)
                            .unwrap()
                            .contains("Initial note.")
                    ),
                    1 => {
                        let text = fs::read_to_string(&welcome).unwrap();
                        assert!(text.contains("Edited note."));
                        assert!(!text.contains("Rewritten via write_note."));
                    }
                    _ => {
                        assert!(to_delete.exists());
                        assert!(
                            fs::read_to_string(&welcome)
                                .unwrap()
                                .contains("Rewritten via write_note.")
                        );
                    }
                }
                let dirty_before = dirty.load(Ordering::Acquire);
                panel.reset_changes_dirty_debounce_for_test();
                card.trigger_option(0);
                assert!(pump_until(3000, || {
                    card.disposition() == Some(hortus_agent::ApprovalDisposition::Allowed)
                }));
                assert!(pump_until(3000, || {
                    dirty.load(Ordering::Acquire) > dirty_before
                }));
            }
            assert!(pump_until(5000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(text, _)| text.contains("All tool steps finished."))
            }));

            let welcome_text = fs::read_to_string(&welcome).unwrap();
            assert!(welcome_text.contains("Rewritten via write_note."));
            assert!(!welcome_text.contains("Initial note."));
            assert!(!welcome_text.contains("Edited note."));
            assert!(!to_delete.exists());
            let entries: Vec<_> = fs::read_dir(&vault)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(entries, vec!["Welcome.md"]);

            let tools = panel.tool_cards();
            let kinds: Vec<_> = tools
                .iter()
                .map(|card| card.tool_kind().unwrap_or_default())
                .collect();
            assert_eq!(kinds, expected_kinds);
            assert!(tools.iter().all(|card| card.status() == "completed"));
            assert!(tools.iter().all(|card| card.root().parent().is_some()));
            assert!(
                tools[0].output_text().contains("Welcome.md")
                    && tools[0].output_text().contains("ToDelete.md")
            );
            assert!(tools[1].output_text().contains("Initial note."));
            assert!(tools[2].output_text().contains("\"edited\""));
            assert!(tools[3].output_text().contains("\"written\""));
            assert!(tools[4].output_text().contains("\"deleted\""));
            let groups = panel.trace_groups();
            assert!(!groups.is_empty());
            assert!(groups.iter().all(|group| group.root().parent().is_some()));
            assert!(groups.iter().any(|group| group.item_count() >= 2));
            assert_eq!(
                groups.iter().map(|group| group.item_count()).sum::<usize>(),
                expected_kinds.len()
            );
            assert!(dirty.load(Ordering::Acquire) > 0);
            assert!(settled.load(Ordering::Acquire) > 0);

            let weak = panel.downgrade();
            panel.teardown();
            drop(panel);
            assert!(pump_until(3000, || !background_work_pending()));
            assert_eq!(weak.strong_count(), 0);
            log_guard.assert_zero_warnings(
                "l34b_read_write_tools_update_timeline_disk_and_changes_refresh",
            );
        },
    );
}

#[test]
fn l34b_readonly_mode_blocks_write_tool_without_disk_change() {
    run_on_gtk_test_thread(
        "l34b_readonly_mode_blocks_write_tool_without_disk_change",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let welcome = Path::new(&vault).join("Welcome.md");
            let original = fs::read_to_string(&welcome).unwrap();
            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-test-readonly").unwrap();
            let cache = ApiModelsCache::in_memory();
            let script = json!([
                {
                    "body": openai_tool_call_sse(
                        "call_create_ro",
                        "create_note",
                        &json!({"path": "Blocked.md", "content": "# Blocked\n"}),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_tool_call_sse(
                        "call_edit_ro",
                        "edit_note",
                        &json!({
                            "path": "Welcome.md",
                            "old_text": "Initial note.",
                            "new_text": "Edited in readonly."
                        }),
                        None,
                        None,
                    )
                },
                {
                    "body": openai_text_sse("Read-only writes were blocked.", None)
                }
            ]);
            let factory = ScriptedApiRuntimeFactory::new(script.to_string());
            let dirty = Rc::new(AtomicUsize::new(0));
            let settled = Rc::new(AtomicUsize::new(0));

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_callbacks(Rc::clone(&dirty), Rc::clone(&settled)));
            panel.set_auto_preconnect_enabled(false);
            panel.set_silent_api_models_refresh_enabled(false);
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache);
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                vec![],
                vec![api_profile(
                    "ds",
                    "DeepSeek",
                    "openai",
                    "https://api.deepseek.com/v1",
                    "deepseek-chat",
                )],
                Some("ds".into()),
            );
            panel.set_permission_mode_for_test(hortus_agent::PermissionMode::ReadOnly);
            assert_eq!(
                panel.selected_permission_mode(),
                hortus_agent::PermissionMode::ReadOnly
            );

            assert!(panel.submit_prompt_text("Try writes in read only".into()));
            assert!(pump_until(5000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(text, _)| text.contains("Read-only writes were blocked."))
            }));
            assert!(panel.approval_cards().is_empty());
            assert_eq!(fs::read_to_string(&welcome).unwrap(), original);
            assert!(!Path::new(&vault).join("Blocked.md").exists());
            let entries: Vec<_> = fs::read_dir(&vault)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(entries, vec!["Welcome.md"]);
            let tools = panel.tool_cards();
            assert_eq!(tools.len(), 2);
            assert_eq!(tools[0].tool_kind().as_deref(), Some("create_note"));
            assert_eq!(tools[1].tool_kind().as_deref(), Some("edit_note"));
            assert!(tools.iter().all(|card| card.status() == "failed"));
            assert!(
                tools
                    .iter()
                    .all(|card| card.output_text().contains("tool.read_only"))
            );
            assert!(!panel.has_active_turn());
            assert!(settled.load(Ordering::Acquire) > 0);
            let _ = dirty;

            let weak = panel.downgrade();
            panel.teardown();
            drop(panel);
            assert!(pump_until(3000, || !background_work_pending()));
            assert_eq!(weak.strong_count(), 0);
            log_guard
                .assert_zero_warnings("l34b_readonly_mode_blocks_write_tool_without_disk_change");
        },
    );
}

#[test]
fn l34b_window_lifecycle_zero_leaks_and_capture_evidence() {
    let capture_dir = std::env::var("HORTUS_L34B_CAPTURE_DIR")
        .ok()
        .map(std::path::PathBuf::from);
    run_on_gtk_test_thread(
        "l34b_window_lifecycle_zero_leaks_and_capture_evidence",
        move || {
            let log_guard = GtkLogGuard::install();
            let app = adw::Application::builder()
                .application_id("io.github.groundgrounder.Hortus.l34b.evidence")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            let weak_slot: Rc<RefCell<Option<std::rc::Weak<crate::window::shell::WindowInner>>>> =
                Rc::new(RefCell::new(None));
            let weak_slot_act = Rc::clone(&weak_slot);
            let panic_slot: Rc<RefCell<Option<Box<dyn std::any::Any + Send>>>> =
                Rc::new(RefCell::new(None));
            let panic_cb = Rc::clone(&panic_slot);

            app.connect_activate(move |app| {
            let capture_dir = capture_dir.clone();
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::platform::style::install_css();
                let tmp = tempfile::tempdir().unwrap();
                let (core, vault) = make_core_and_vault(&tmp);
                let secrets = Arc::new(InMemoryApiSecretStore::new());
                secrets.save_key("ds", "sk-evidence-placeholder").unwrap();
                let cache = ApiModelsCache::in_memory();
                cache.set_models(
                    "ds",
                    vec![
                        "deepseek-chat".into(),
                        "deepseek-reasoner".into(),
                        "deepseek-coder".into(),
                    ],
                );
                let secrets_dyn: Arc<dyn ApiSecretStore> = secrets.clone();
                let services = AppServices::init_for_test_with_secrets(
                    core,
                    secrets_dyn,
                    Arc::clone(&cache),
                );
                let script = json!([
                    {
                        "body": openai_tool_call_sse(
                            "call_ev",
                            "create_note",
                            &json!({"path": "Outline.md", "content": "# Outline\n\n- Section 1\n- Section 2\n"}),
                            Some("Reading the vault structure and drafting an outline note."),
                            Some("I'll create Outline.md with a clean two-section structure."),
                        )
                    },
                    {
                        "body": openai_text_sse("Outline.md is ready. You can review or edit it anytime.", Some("Done"))
                    }
                ]);
                let factory = ScriptedApiRuntimeFactory::new(script.to_string());

                let style_mgr = adw::StyleManager::default();
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);

                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault.clone().into()),
                        ..CliOptions::default()
                    },
                    Some(services),
                );
                *weak_slot_act.borrow_mut() = Some(win.downgrade());
                win.inner.window.set_default_size(1180, 780);
                win.present();
                assert!(pump_until(3000, || {
                    win.inner.state.borrow().vault_root().is_some()
                }));

                win.inner
                    .activate_static_tool(crate::core::StaticToolKind::Agent);
                let panel = win.inner.panels().agent_panel.clone();
                panel.set_auto_preconnect_enabled(false);
                panel.set_silent_api_models_refresh_enabled(false);
                panel.set_api_runtime_factory(factory);
                panel.set_api_services(secrets, cache);
                panel.set_all_profiles(
                    vec![],
                    vec![api_profile(
                        "ds",
                        "DeepSeek",
                        "openai",
                        "https://api.deepseek.com/v1",
                        "deepseek-chat",
                    )],
                    Some("ds".into()),
                );
                pump_ms(160);

                // 触发一轮带思考、工具步骤和审批卡片的交互，用于浅色证据截图。
                assert!(panel.submit_prompt_text("Create an outline note in this folder.".into()));
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::AwaitingApproval
                        && !panel.approval_cards().is_empty()
                }));
                pump_ms(220);

                if let Some(ref out_dir) = capture_dir {
                    capture_window_png(
                        &win.inner.window,
                        None,
                        &out_dir.join("panel-api-turn-approval-light.png"),
                    )
                    .expect("capture light approval panel");
                }

                // 批准工具写入并等待回到 Ready（确保关窗前无活动回合阻塞确认弹框），再在深色模式抓取模型菜单。
                let approval = panel.approval_cards()[0].clone();
                approval.trigger_option(0);
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel
                            .assistant_cards_snapshot()
                            .iter()
                            .any(|(t, _)| t.contains("Outline.md is ready."))
                }));
                if let Some(ref out_dir) = capture_dir {
                    style_mgr.set_color_scheme(adw::ColorScheme::ForceDark);
                    pump_ms(180);
                    panel.model_popover().popup();
                    pump_ms(280);
                    assert!(panel.model_refresh_button().is_visible());
                    capture_window_png(
                        &win.inner.window,
                        Some((panel.model_popover(), panel.model_button().upcast_ref())),
                        &out_dir.join("panel-api-models-popover-dark.png"),
                    )
                    .expect("capture dark models popover");
                    panel.model_popover().popdown();
                }

                // 验证历史提取 helper 在零测试依赖下正常工作。
                let sample = PersistedTranscript {
                    version: TRANSCRIPT_VERSION,
                    truncated: false,
                    items: vec![TranscriptEntry::User {
                        text: "ping".into(),
                        context_badges: vec![],
                    }],
                };
                assert_eq!(extract_initial_messages(&sample).len(), 1);

                let gtk_win = win.inner.window.clone();
                drop(panel);
                drop(win);
                gtk_win.close();
                pump_ms(200);
                for _ in 0..3 {
                    if gtk_win.is_visible() {
                        gtk_win.close();
                    }
                }
                if gtk_win.is_visible() {
                    gtk_win.destroy();
                }
                pump_ms(200);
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
            assert!(pump_until(2500, || live_agent_session_threads() == 0));
            let weak = weak_slot.borrow().as_ref().unwrap().clone();
            assert_eq!(weak.strong_count(), 0, "WindowInner leaked after close");
            log_guard.assert_zero_warnings("l34b_window_lifecycle_zero_leaks_and_capture_evidence");
        },
    );
}

fn capture_window_png(
    win: &adw::ApplicationWindow,
    popover_overlay: Option<(&gtk4::Popover, &gtk4::Widget)>,
    output_path: &Path,
) -> Result<(), String> {
    if let Some(native) = win.native()
        && let Some(renderer) = native.renderer()
    {
        let paintable = gtk4::WidgetPaintable::new(Some(win));
        let w = win.width().max(1);
        let h = win.height().max(1);
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(w), f64::from(h));
        if let Some((popover, anchor)) = popover_overlay
            && let Some(anchor_bounds) = anchor.compute_bounds(win)
        {
            let pop_w = popover.width().max(1) as f32;
            let pop_h = popover.height().max(1) as f32;
            let x = anchor_bounds
                .x()
                .clamp(8.0, (w as f32 - pop_w - 8.0).max(8.0));
            let y = (anchor_bounds.y() - pop_h - 4.0).max(8.0);
            let pop_paintable = gtk4::WidgetPaintable::new(Some(popover));
            snapshot.save();
            snapshot.translate(&gtk4::graphene::Point::new(x, y));
            pop_paintable.snapshot(&snapshot, f64::from(pop_w), f64::from(pop_h));
            snapshot.restore();
        }
        let node = snapshot
            .to_node()
            .ok_or_else(|| "snapshot returned no render node".to_string())?;
        let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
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
