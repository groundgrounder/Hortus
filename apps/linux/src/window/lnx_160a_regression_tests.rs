// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Linux GTK4 前端架构收敛专项回归测试（隔离 Xvfb + `GtkLogGuard::assert_zero_warnings`）：
//! 1. 带快照硬闸门的 CLI 面板可见自动预连接、零孤儿清理、热晋升与零回合后静默刷模型；
//! 2. 历史恢复跨配置档隔离、`Ready` 缺密钥防死锁恢复、跨窗口禁删活跃 `Ready` 会话；
//! 3. 凭证/模型缓存对称上限、`HistoryPopover`/`ChangesPanel` 与 `SettingsDialog` 异步代次、
//!    未保存删档关闭不误删 `api-models.json`、API 失败重试与 `ui_prefs` 重启回填；
//! 4. 阅读视图全块级组件零 GObject 强引用环泄漏 + 纯 Agent 配置更新零阅读重建；
//! 5. 1.5 MB+ 重型文档 + 24K 单行代码块热路径护栏与内嵌 `![[sub/child]]` 相对链接定基。

use crate::agent::history_popover::{
    HistoryDeleteConfirmation, build_delete_confirmation_with_live,
    can_delete_history_item_with_live,
};
use crate::agent::panel::{AgentPanel, AgentPanelCallbacks, background_work_pending};
use crate::agent::protocol_bridge::{ProcessRuntimeFactory, RuntimeFactory};
use crate::agent::session_controller::{PanelSessionPhase, live_agent_session_threads};
use crate::core::{CliOptions, ColorSchemeChoice, StaticToolKind};
use crate::editor::completion::LinkCompletion;
use crate::editor::findbar::FindBar;
use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::i18n::{Key, Lang, tr};
use crate::platform::style::run_on_gtk_test_thread;
use crate::reading::surface::ReadingSegment;
use crate::render::code_block::{apply_code_syntax_highlighting, create_code_tag_table};
use crate::services::AppServices;
use crate::services::api_secret_store::{
    ApiModelsCache, ApiSecretStore, ApiSecretStoreError, FileApiSecretStore, InMemoryApiSecretStore,
};
use crate::settings::dialog::{ApiRuntimeFactory, SettingsDialog};
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::l19b_reading_dblclick_tests::scroll_reading_widget_into_middle;
use crate::window::l29b_agent_controls_resume_tests::{
    MockSpec, ScriptedRuntimeFactory, make_mock, sample_acp_config_options,
};
use crate::window::source_nav::{SourceLink, bind_text_source_links, link_at_point_for_test};
use gtk4::{gio, glib, prelude::*};
use hortus_agent::AgentRuntime;
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_ffi::{ApiAgentRuntimeHandle, CoreError, ReviewCancellation, WorkspaceCore};
use hortus_history::SessionState;
use libadwaita as adw;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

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

struct TrackingSecretStore {
    inner: InMemoryApiSecretStore,
    read_ids: Mutex<Vec<String>>,
}

impl TrackingSecretStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: InMemoryApiSecretStore::new(),
            read_ids: Mutex::new(Vec::new()),
        })
    }

    fn take_read_ids(&self) -> Vec<String> {
        std::mem::take(&mut *self.read_ids.lock().unwrap())
    }
}

impl ApiSecretStore for TrackingSecretStore {
    fn read_key(&self, profile_id: &str) -> Result<Option<String>, ApiSecretStoreError> {
        self.read_ids.lock().unwrap().push(profile_id.to_string());
        self.inner.read_key(profile_id)
    }

    fn save_key(&self, profile_id: &str, key: &str) -> Result<(), ApiSecretStoreError> {
        self.inner.save_key(profile_id, key)
    }

    fn delete_key(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        self.inner.delete_key(profile_id)
    }
}

fn openai_text_sse(text: &str) -> String {
    format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "delta": {"content": text},
                "finish_reason": "stop"
            }]
        })
    )
}

fn models_reply(models: &[&str], delay_ms: u64) -> serde_json::Value {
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
    let cache = tmp.path().join("cache");
    let data = tmp.path().join("data");
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&cfg).unwrap();
    fs::create_dir_all(&cache).unwrap();
    fs::create_dir_all(&data).unwrap();
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Welcome.md"), "# Welcome\n\nSeed note.\n").unwrap();
    let core = WorkspaceCore::in_directories_with_data(
        cfg.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
        data.to_string_lossy().into_owned(),
    )
    .unwrap();
    let vault_str = fs::canonicalize(&vault)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    (core, vault_str)
}

fn api_profile(
    id: &str,
    name: &str,
    model: &str,
    reasoning_effort: Option<&str>,
) -> ApiAgentProfile {
    ApiAgentProfile {
        id: id.into(),
        name: name.into(),
        format: "openai".into(),
        base_url: "https://api.deepseek.com/v1".into(),
        model: model.into(),
        proxy: None,
        reasoning_effort: reasoning_effort.map(str::to_string),
        temperature: None,
        max_tokens: None,
        max_steps: None,
    }
}

fn noop_panel_callbacks() -> AgentPanelCallbacks {
    AgentPanelCallbacks {
        on_open_settings: Rc::new(|| {}),
        on_open_changes: Rc::new(|| {}),
        on_changes_dirty: Rc::new(|| {}),
        on_turn_settled: Rc::new(|| {}),
        on_toast: Rc::new(|_| {}),
        on_open_note: Rc::new(|_, _| {}),
        on_open_external: Rc::new(|_| {}),
        on_open_tag: Rc::new(|_| {}),
        on_export_diagram: Rc::new(|_, _| {}),
        on_query_active_note: Rc::new(|| None),
        on_query_active_selection: Rc::new(|| None),
        on_insert_reply: Rc::new(|_| {}),
    }
}

fn run_with_app(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_cell = Rc::new(RefCell::new(Some(body)));
    let panic_slot: Rc<RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        crate::platform::style::install_css();
        if let Some(run) = body_cell.borrow_mut().take() {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(app)));
            if let Err(payload) = res {
                *panic_cb.borrow_mut() = Some(payload);
            }
        }
        app.quit();
    });
    app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn force_close_window(win: HortusWindow) {
    let gtk_win = win.inner.window.clone();
    drop(win);
    gtk_win.close();
    pump_ms(120);
    for _ in 0..3 {
        if gtk_win.is_visible() {
            gtk_win.close();
            pump_ms(60);
        }
    }
    if gtk_win.is_visible() {
        gtk_win.destroy();
    }
    pump_ms(140);
}

// ============================================================================
// A1.1 · 快照硬闸门 CLI 自动预连接、未发言零孤儿清理、热晋升与 API 零回合后静默刷模型
// ============================================================================
struct SnapshotOrderRuntimeFactory {
    inner: Arc<ScriptedRuntimeFactory>,
    core: Arc<WorkspaceCore>,
    vault: String,
    saw_ready_snapshot_before_spawn: Arc<Mutex<Vec<bool>>>,
}

impl RuntimeFactory for SnapshotOrderRuntimeFactory {
    fn build(&self) -> AgentRuntime {
        let ready = self
            .core
            .list_agent_sessions_full(Some(self.vault.clone()))
            .is_ok_and(|list| list.iter().any(|s| s.state == SessionState::Ready));
        self.saw_ready_snapshot_before_spawn
            .lock()
            .unwrap()
            .push(ready);
        self.inner.build()
    }
}

#[test]
fn lnx_160a_a1_snapshot_gated_preconnect_and_zero_silent_models_refresh() {
    run_on_gtk_test_thread(
        "lnx_160a_a1_snapshot_gated_preconnect_and_zero_silent_models_refresh",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let data_dir = tmp.path().join("data");

            let cli_profiles = vec![
                AgentProfile {
                    id: "cli-a".into(),
                    name: "CLI Alpha".into(),
                    command: "mock-acp-a".into(),
                    args: vec!["acp".into()],
                    env: BTreeMap::new(),
                    adapter: Some("acp".into()),
                    ..Default::default()
                },
                AgentProfile {
                    id: "cli-b".into(),
                    name: "CLI Beta".into(),
                    command: "mock-acp-b".into(),
                    args: vec!["acp".into()],
                    env: BTreeMap::new(),
                    adapter: Some("acp".into()),
                    ..Default::default()
                },
            ];

            let (t1, peer1) = make_mock(MockSpec::Acp {
                session_id: "pre-acp-1".into(),
                config_options: sample_acp_config_options(),
                replay_updates: Vec::new(),
                fail_init: false,
            });
            let (t2, _peer2) = make_mock(MockSpec::Acp {
                session_id: "pre-acp-2".into(),
                config_options: sample_acp_config_options(),
                replay_updates: Vec::new(),
                fail_init: false,
            });
            let (t3, peer3) = make_mock(MockSpec::Acp {
                session_id: "pre-acp-3".into(),
                config_options: sample_acp_config_options(),
                replay_updates: Vec::new(),
                fail_init: false,
            });
            let inner_factory = ScriptedRuntimeFactory::new([t1, t2, t3]);
            let order_flags = Arc::new(Mutex::new(Vec::new()));
            let factory = Arc::new(SnapshotOrderRuntimeFactory {
                inner: inner_factory.clone(),
                core: core.clone(),
                vault: vault.clone(),
                saw_ready_snapshot_before_spawn: order_flags.clone(),
            });

            let secrets = Arc::new(InMemoryApiSecretStore::new());
            secrets.save_key("ds", "sk-lnx-160a-a1").unwrap();
            let cache = ApiModelsCache::in_memory();
            let api_factory = ScriptedApiRuntimeFactory::new(
                json!([{"body": openai_text_sse("First API reply done.")}]).to_string(),
            );

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_panel_callbacks());
            panel.set_runtime_factory(factory);
            panel.set_api_runtime_factory(api_factory.clone());
            panel.set_api_services(secrets.clone(), cache.clone());
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                cli_profiles.clone(),
                vec![api_profile("ds", "DeepSeek", "deepseek-chat", None)],
                Some("cli-a".into()),
            );

            // ① 未打开面板（panel_visible == false）前：0 次启动 CLI、0 快照。
            pump_ms(120);
            panel.profile_combo().set_selected(1);
            pump_ms(120);
            panel.new_session();
            pump_ms(120);
            panel.profile_combo().set_selected(0);
            pump_ms(120);
            assert_eq!(inner_factory.spawn_count(), 0);
            assert!(
                core.list_agent_sessions_full(Some(vault.clone()))
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(panel.phase(), PanelSessionPhase::Idle);

            // ② 面板可见且选 CLI 时：严格先拍快照（ready）再启动 CLI 并拉出模型与思考强度；
            //    本地记录保持 ready 未绑定态，不污染可恢复历史。
            panel.set_panel_visible(true);
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && !panel.session_controls().models.is_empty()
                    && !panel.session_controls().thought_levels.is_empty()
            }));
            assert_eq!(inner_factory.spawn_count(), 1);
            assert_eq!(*order_flags.lock().unwrap(), vec![true]);
            assert!(panel.warm_preconnect_for_test());
            assert!(panel.active_local_session_id_for_test().is_none());
            let recoverable_warm = core
                .list_agent_sessions_detail(Some(vault.clone()))
                .unwrap();
            assert!(
                recoverable_warm.is_empty(),
                "unbound warm snapshot must not pollute recoverable history"
            );
            let sessions_warm = core.list_agent_sessions_full(Some(vault.clone())).unwrap();
            assert_eq!(sessions_warm.len(), 1);
            assert_eq!(sessions_warm[0].state, SessionState::Ready);
            assert_eq!(sessions_warm[0].external_session_id, None);

            // 预连期间收到意外审批请求：立即自动拒绝，不入时间线、不进 AwaitingApproval。
            peer1.send(json!({
                "jsonrpc": "2.0",
                "method": "session/request_permission",
                "id": 77,
                "params": {
                    "sessionId": "pre-acp-1",
                    "toolCall": { "toolCallId": "tc-warm", "title": "Unexpected write" },
                    "options": [
                        { "optionId": "allow-once", "kind": "allow_once", "name": "Allow" },
                        { "optionId": "reject-once", "kind": "reject_once", "name": "Deny" }
                    ]
                }
            }));
            let denied = peer1.expect_response_id(&json!(77), 3000);
            assert_eq!(
                denied["result"]["outcome"]["outcome"], "cancelled",
                "unexpected approval while idle must be auto-cancelled: {denied}"
            );
            assert_eq!(panel.phase(), PanelSessionPhase::Ready);
            assert!(panel.approval_cards().is_empty());

            // ④a 暖机未发言期间库内 0 改动切换配置档：自动关闭旧 CLI 并删除空快照目录。
            panel.profile_combo().set_selected(1);
            assert!(pump_until(4000, || {
                inner_factory.spawn_count() == 2
                    && panel.phase() == PanelSessionPhase::Ready
                    && panel.warm_preconnect_for_test()
            }));
            panel.flush_persistence_for_test();
            let after_clean_switch = core.list_agent_sessions_full(Some(vault.clone())).unwrap();
            assert_eq!(
                after_clean_switch.len(),
                1,
                "clean warm snapshot from cli-a must be deleted on profile switch"
            );
            assert_eq!(after_clean_switch[0].state, SessionState::Ready);

            // ④b 暖机未发言期间 CLI 偷偷修改库内文件：切到 API 档后保留快照并标为 exited。
            fs::write(
                Path::new(&vault).join("Welcome.md"),
                "# Welcome\n\nModified during preconnect.\n",
            )
            .unwrap();
            panel.profile_combo().set_selected(2);
            assert!(pump_until(4000, || {
                let list = core.list_agent_sessions_full(Some(vault.clone())).unwrap();
                list.len() == 1 && list[0].state == SessionState::Exited
            }));
            let dirty_id = core.list_agent_sessions_full(Some(vault.clone())).unwrap()[0]
                .id
                .clone();
            let dirty_review = core
                .review_agent_session(dirty_id.clone(), ReviewCancellation::new())
                .unwrap();
            assert!(!dirty_review.entries.is_empty());
            core.delete_agent_session(dirty_id).unwrap();
            fs::write(
                Path::new(&vault).join("Welcome.md"),
                "# Welcome\n\nSeed note.\n",
            )
            .unwrap();

            // ⑥ API 配置档：0 后台预连、0 自动拍快照、首轮完成后 0 静默 list_api_models。
            pump_ms(120);
            assert_eq!(api_factory.build_count(), 0);
            assert_eq!(inner_factory.spawn_count(), 2);
            assert!(panel.submit_prompt_text("Hello API gate".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(text, _)| text.contains("First API reply done."))
            }));
            pump_ms(320);
            assert_eq!(
                api_factory.build_count(),
                1,
                "expected exactly 1 API runtime build for the turn and 0 silent list_api_models calls"
            );
            assert_eq!(cache.models("ds"), None);
            assert!(!panel.api_models_refreshing_for_test());

            // 显式点击「刷新模型列表」按钮仍能正常拉取并更新缓存。
            api_factory.set_script(
                json!([models_reply(&["deepseek-chat", "deepseek-reasoner"], 0)]).to_string(),
            );
            panel.model_refresh_button().emit_clicked();
            assert!(pump_until(3000, || {
                cache.models("ds")
                    == Some(vec![
                        "deepseek-chat".to_string(),
                        "deepseek-reasoner".to_string(),
                    ])
            }));
            assert_eq!(api_factory.build_count(), 2);

            // ⑤ 暖机就绪后发首条消息直接复用热进程（总启动增量 = 1，快照数 = 1，完成绑定）。
            let pre_promote_spawns = inner_factory.spawn_count();
            panel.new_session();
            panel.profile_combo().set_selected(0);
            assert!(pump_until(4000, || {
                inner_factory.spawn_count() == pre_promote_spawns + 1
                    && panel.phase() == PanelSessionPhase::Ready
                    && panel.warm_preconnect_for_test()
            }));
            assert!(panel.submit_prompt_text("Promote warm CLI".into()));
            let p_req = peer3.expect_call("session/prompt");
            peer3.acp_finish(&p_req, "claude-opus-4-6", 10, 5);
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel.active_local_session_id_for_test().is_some()
                    && !panel.warm_preconnect_for_test()
            }));
            assert_eq!(inner_factory.spawn_count(), pre_promote_spawns + 1);
            panel.flush_persistence_for_test();
            let promoted_id = panel.active_local_session_id_for_test().unwrap();
            let promoted_detail = core
                .list_agent_sessions_detail(Some(vault.clone()))
                .unwrap()
                .into_iter()
                .find(|d| d.base.id == promoted_id)
                .unwrap();
            assert_eq!(
                promoted_detail.external_session_id.as_deref(),
                Some("pre-acp-3")
            );
            assert_eq!(promoted_detail.base.state, "running");

            // ③ 快照失败硬闸门：失败时 0 次启动 CLI 且进入 Failed 后不自动循环重试。
            panel.set_panel_visible(false);
            panel.new_session();
            assert!(pump_until(2500, || live_agent_session_threads() == 0));
            panel.flush_persistence_for_test();
            let spawns_before_fail = inner_factory.spawn_count();
            let sessions_path = data_dir.join("agent-sessions");
            if sessions_path.is_dir() {
                fs::remove_dir_all(&sessions_path).unwrap();
            }
            fs::write(&sessions_path, "block-snapshot").unwrap();
            panel.set_panel_visible(true);
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Failed && panel.error_banner_visible()
            }));
            pump_ms(320);
            assert_eq!(inner_factory.spawn_count(), spawns_before_fail);
            fs::remove_file(&sessions_path).unwrap();

            panel.teardown();
            drop(panel);
            assert!(pump_until(2500, || !background_work_pending()
                && live_agent_session_threads() == 0));
            log_guard.assert_zero_warnings(
                "lnx_160a_a1_snapshot_gated_preconnect_and_zero_silent_models_refresh",
            );
        },
    );
}

// ============================================================================
// A1.2 · 历史恢复防串台、Ready 缺密钥防死锁与跨窗禁删活 Ready 会话
// ============================================================================
#[test]
fn lnx_160a_a2_history_resume_isolation_ready_deadlock_and_cross_window_delete_guard() {
    run_on_gtk_test_thread(
        "lnx_160a_a2_history_resume_isolation_ready_deadlock_and_cross_window_delete_guard",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let secrets = TrackingSecretStore::new();
            secrets.save_key("api-a", "sk-key-a").unwrap();
            secrets.save_key("api-b", "sk-key-b").unwrap();
            secrets.save_key("api-c", "sk-key-c").unwrap();
            let cache = ApiModelsCache::in_memory();
            cache.set_models("api-a", vec!["model-a".into(), "model-a-alt".into()]);
            cache.set_models("api-b", vec!["model-b".into(), "model-b-alt".into()]);
            cache.set_models("api-c", vec!["model-c".into()]);

            let profiles = vec![
                api_profile("api-a", "Profile A", "model-a", Some("high")),
                api_profile("api-b", "Profile B", "model-b", Some("low")),
                api_profile("api-c", "Profile C", "model-c", None),
            ];

            // 1. 先分别在配置档 B 与配置档 C 下产生真实历史会话。
            let factory = ScriptedApiRuntimeFactory::new(
                json!([
                    {"body": openai_text_sse("Reply from B turn 1")},
                    {"body": openai_text_sse("Reply from C turn 1")},
                    {"body": openai_text_sse("Resumed reply on B")},
                    {"body": openai_text_sse("Recovered reply on A")},
                    {"body": openai_text_sse("Recovered reply on C")},
                ])
                .to_string(),
            );

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_panel_callbacks());
            panel.set_api_runtime_factory(factory.clone());
            panel.set_api_services(secrets.clone(), cache.clone());
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(vec![], profiles.clone(), Some("api-b".into()));
            assert!(panel.submit_prompt_text("Seed B".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Reply from B turn 1"))
            }));
            let b_session_id = panel.active_local_session_id_for_test().unwrap();
            panel.flush_persistence_for_test();

            panel.new_session();
            panel.profile_combo().set_selected(2);
            pump_ms(60);
            factory
                .set_script(json!([{"body": openai_text_sse("Reply from C turn 1")}]).to_string());
            assert!(panel.submit_prompt_text("Seed C".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Reply from C turn 1"))
            }));
            let c_session_id = panel.active_local_session_id_for_test().unwrap();
            panel.flush_persistence_for_test();

            let details = core
                .list_agent_sessions_detail(Some(vault.clone()))
                .unwrap();
            let detail_b = details
                .iter()
                .find(|d| d.base.id == b_session_id)
                .cloned()
                .expect("detail_b");
            let detail_c = details
                .iter()
                .find(|d| d.base.id == c_session_id)
                .cloned()
                .expect("detail_c");

            // 2. 切到配置档 A（model-a / high），再从历史恢复配置档 B 会话：
            //    严格使用 B 的模型、思考档与密钥，绝不串入 A 的 model-a / high / key。
            panel.new_session();
            panel.profile_combo().set_selected(0);
            pump_ms(60);
            panel.request_set_model("model-a".into());
            panel.request_set_thought_level("high".into());
            pump_ms(60);
            assert_eq!(
                panel.session_controls().current_model_id.as_deref(),
                Some("model-a")
            );
            assert_eq!(
                panel.session_controls().current_thought_level_id.as_deref(),
                Some("high")
            );
            let _ = secrets.take_read_ids();

            factory
                .set_script(json!([{"body": openai_text_sse("Resumed reply on B")}]).to_string());
            panel.resume_session(detail_b);
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel.selected_profile_id().as_deref() == Some("api-b")
                    && panel.session_controls().current_model_id.as_deref() == Some("model-b")
            }));
            assert_eq!(
                panel.session_controls().current_thought_level_id.as_deref(),
                Some("low"),
                "resuming profile B must not inherit profile A thought level"
            );
            assert!(panel.submit_prompt_text("Continue B".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Resumed reply on B"))
            }));
            assert_eq!(panel.confirmed_model_text(), "model-b");
            assert_eq!(
                panel.session_controls().current_thought_level_id.as_deref(),
                Some("low")
            );
            let reads = secrets.take_read_ids();
            assert!(
                !reads.is_empty() && reads.iter().all(|id| id == "api-b"),
                "resuming B must only read api-b secret, got {reads:?}"
            );

            // 3. 在 Ready 态恢复一条缺密钥的 API 历史会话 C：
            //    必须收口为可恢复错误态（非假忙死锁），补齐密钥或切正常档 A 后均可正常发送。
            secrets.delete_key("api-c").unwrap();
            assert_eq!(panel.phase(), PanelSessionPhase::Ready);
            panel.resume_session(detail_c.clone());
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Failed && panel.error_banner_visible()
            }));
            assert!(!panel.phase().is_busy());
            assert_eq!(
                panel.last_error().as_deref(),
                Some(tr(Key::AgentApiErrKeyMissing))
            );

            // 3a. 切回正常档 A 后能正常发送（不死锁）。
            factory
                .set_script(json!([{"body": openai_text_sse("Recovered reply on A")}]).to_string());
            panel.profile_combo().set_selected(0);
            pump_ms(80);
            assert!(panel.submit_prompt_text("Fresh on A".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Recovered reply on A"))
            }));

            // 3b. 再次从 Ready 态恢复缺密钥 C -> 补齐 C 的密钥并重试发送 -> 正常恢复。
            panel.resume_session(detail_c);
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Failed && panel.error_banner_visible()
            }));
            secrets.save_key("api-c", "sk-key-c-restored").unwrap();
            factory
                .set_script(json!([{"body": openai_text_sse("Recovered reply on C")}]).to_string());
            assert!(panel.submit_prompt_text("Continue C after key restore".into()));
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards_snapshot()
                        .iter()
                        .any(|(t, _)| t.contains("Recovered reply on C"))
            }));

            panel.teardown();
            drop(panel);
            assert!(pump_until(2500, || !background_work_pending()
                && live_agent_session_threads() == 0));

            // 4. 跨窗口禁删活 Ready 会话：窗口 1 持有一个活 Ready API 会话，
            //    窗口 2 的 HistoryPopover 与 ChangesPanel 均禁止删除该会话。
            let vault_clone = vault.clone();
            let core_clone = core.clone();
            let secrets_clone = secrets.clone();
            let cache_clone = cache.clone();
            let profiles_clone = profiles.clone();
            run_with_app("io.github.groundgrounder.Hortus.lnx160a.a2", move |app| {
                let services = AppServices::init_for_test_with_secrets(
                    core_clone.clone(),
                    secrets_clone.clone(),
                    cache_clone.clone(),
                );
                let opts = CliOptions {
                    vault: Some(vault_clone.clone().into()),
                    ..CliOptions::default()
                };
                let win1 =
                    HortusWindow::new_with_services(app, opts.clone(), Some(Arc::clone(&services)));
                let win2 = HortusWindow::new_with_services(app, opts, Some(Arc::clone(&services)));
                win1.present();
                win2.present();
                assert!(pump_until(3000, || {
                    win1.inner.state.borrow().vault_root().is_some()
                        && win2.inner.state.borrow().vault_root().is_some()
                }));

                win1.inner.activate_static_tool(StaticToolKind::Agent);
                let panel1 = win1.inner.panels().agent_panel.clone();
                let live_factory = ScriptedApiRuntimeFactory::new(
                    json!([{"body": openai_text_sse("Window 1 Ready live turn")}]).to_string(),
                );
                panel1.set_api_runtime_factory(live_factory);
                panel1.set_api_services(secrets_clone.clone(), cache_clone.clone());
                panel1.set_all_profiles(vec![], profiles_clone.clone(), Some("api-a".into()));
                pump_ms(100);
                assert!(panel1.submit_prompt_text("Keep window 1 Ready".into()));
                assert!(pump_until(4000, || {
                    panel1.phase() == PanelSessionPhase::Ready
                        && panel1.active_local_session_id_for_test().is_some()
                }));
                let live_id = panel1.active_local_session_id_for_test().unwrap();
                panel1.flush_persistence_for_test();

                // WindowRegistry 必须聚合到窗口 1 的 Ready 存活会话。
                let live_set: BTreeSet<String> = services
                    .windows
                    .live_agent_session_ids()
                    .into_iter()
                    .collect();
                assert!(
                    live_set.contains(&live_id),
                    "WindowRegistry must report window 1 Ready session {live_id}, got {live_set:?}"
                );

                // 窗口 2 的 HistoryPopover 必须拒绝删除窗口 1 的活 Ready 会话。
                let items = core_clone
                    .search_agent_history(
                        hortus_ffi::AgentHistorySearchQueryInfo {
                            vault: Some(vault_clone.clone()),
                            query: String::new(),
                            adapter: None,
                            states: Vec::new(),
                            only_recoverable: false,
                            limit: Some(50),
                        },
                        hortus_ffi::ReviewCancellation::new(),
                    )
                    .unwrap();
                let live_item = items
                    .iter()
                    .find(|it| it.detail.base.id == live_id)
                    .expect("window 1 session should appear in history");
                assert!(!can_delete_history_item_with_live(live_item, &live_set));
                assert!(
                    build_delete_confirmation_with_live(live_item, &live_set, Lang::En).is_none()
                );

                let pop2 = win2.inner.panels().agent_panel.history_popover().clone();
                pop2.confirm_delete_for_test(HistoryDeleteConfirmation {
                    session_id: live_id.clone(),
                    title: "Live".into(),
                    has_usable_snapshot: true,
                    snapshot_bytes: 0,
                    disk_bytes: 0,
                    confirm_title: "Delete".into(),
                    message: "Delete?".into(),
                    destructive_label: "Delete".into(),
                });
                pump_ms(160);
                assert!(
                    core_clone
                        .list_agent_sessions_full(Some(vault_clone.clone()))
                        .unwrap()
                        .iter()
                        .any(|s| s.id == live_id),
                    "HistoryPopover in window 2 must not delete window 1 live Ready session"
                );

                // 窗口 2 的 ChangesPanel 同样禁用删除按钮且直删路径被拒。
                let changes2 = win2.inner.panels().changes_panel.clone();
                let sessions_now = core_clone
                    .list_agent_sessions(Some(vault_clone.clone()))
                    .unwrap();
                changes2.test_apply_session_list(sessions_now);
                changes2.select_session(&live_id);
                pump_ms(80);
                assert!(
                    !changes2.test_delete_btn_sensitive(),
                    "ChangesPanel in window 2 must disable Delete for window 1 live Ready session"
                );
                changes2.test_delete_session_direct(&live_id);
                pump_ms(160);
                assert!(
                    core_clone
                        .list_agent_sessions_full(Some(vault_clone.clone()))
                        .unwrap()
                        .iter()
                        .any(|s| s.id == live_id),
                    "ChangesPanel in window 2 must not delete window 1 live Ready session"
                );

                drop(panel1);
                drop(pop2);
                drop(changes2);
                force_close_window(win2);
                force_close_window(win1);
            });
            assert!(pump_until(3000, || !background_work_pending()
                && live_agent_session_threads() == 0));
            log_guard.assert_zero_warnings(
                "lnx_160a_a2_history_resume_isolation_ready_deadlock_and_cross_window_delete_guard",
            );
        },
    );
}

// ============================================================================
// A1.3 · 凭证/模型缓存对称上限、异步代次、未保存删档保护、重试与偏好回填
// ============================================================================
#[test]
fn lnx_160a_a3_limits_async_gens_retry_and_prefs_reload() {
    run_on_gtk_test_thread(
        "lnx_160a_a3_limits_async_gens_retry_and_prefs_reload",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let vault_b = tmp.path().join("vault-b");
            fs::create_dir_all(&vault_b).unwrap();
            fs::write(vault_b.join("Other.md"), "# Other\n").unwrap();
            let vault_b_str = fs::canonicalize(&vault_b)
                .unwrap()
                .to_string_lossy()
                .into_owned();

            // 1. FileApiSecretStore 拒绝 > 1 MiB 写入且不自锁死既有合法凭证。
            let keys_path = tmp.path().join("sec").join("api-keys.json");
            let file_store = FileApiSecretStore::new(keys_path.clone());
            file_store.save_key("keep", "sk-keep-valid").unwrap();
            let chunk = "k".repeat(15 * 1024);
            let mut hit_limit = false;
            for i in 0..80 {
                if matches!(
                    file_store.save_key(&format!("fill-{i:03}"), &chunk),
                    Err(ApiSecretStoreError::InvalidInput)
                ) {
                    hit_limit = true;
                    break;
                }
            }
            assert!(hit_limit, "FileApiSecretStore must reject > 1 MiB payload");
            assert_eq!(
                FileApiSecretStore::new(keys_path)
                    .read_key("keep")
                    .unwrap()
                    .as_deref(),
                Some("sk-keep-valid")
            );

            // 2. ApiModelsCache 拒绝 > 2 MiB 且高频写入按序最终一致。
            let models_path = tmp.path().join("sec").join("api-models.json");
            let file_cache = ApiModelsCache::file(models_path.clone());
            assert!(file_cache.try_set_models("ds", vec!["deepseek-chat".into()]));
            let oversize_models: Vec<String> = (0..2200)
                .map(|i| format!("oversize-{i:04}-{}", "m".repeat(1024)))
                .collect();
            assert!(!file_cache.try_set_models("huge", oversize_models));
            assert_eq!(file_cache.models("huge"), None);
            for n in 0..100 {
                assert!(file_cache.try_set_models("seq", vec![format!("v-{n}")]));
            }
            file_cache.flush();
            let reloaded_cache = ApiModelsCache::file(models_path.clone());
            assert_eq!(reloaded_cache.models("seq"), Some(vec!["v-99".into()]));
            assert_eq!(
                reloaded_cache.models("ds"),
                Some(vec!["deepseek-chat".into()])
            );

            // 3. HistoryPopover & ChangesPanel 切库代次守卫：异步飞行中切库丢弃迟到结果。
            let s1 = core.begin_agent_session(vault.clone()).unwrap();
            core.mark_agent_session(s1.id.clone(), "exited".into(), Some(0))
                .unwrap();
            let s2 = core.begin_agent_session(vault.clone()).unwrap();
            core.mark_agent_session(s2.id.clone(), "exited".into(), Some(0))
                .unwrap();

            let panel = AgentPanel::new();
            panel.set_callbacks(noop_panel_callbacks());
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            let pop = panel.history_popover().clone();
            pop.reload();
            // 飞行期间立即切到空库 vault-b：旧 vault-a 检索结果必须被代次守卫丢弃。
            panel.set_vault_context(
                core.clone(),
                Some(vault_b_str.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            pump_ms(180);
            assert!(
                pop.items().is_empty(),
                "stale HistoryPopover refresh from vault A must be discarded after switching to vault B"
            );
            assert!(!pop.has_active_dialog_for_test());

            // ChangesPanel 同库切换会话与切库代次保护：不回跳第 0 项、不跨库弹窗。
            let changes = crate::agent::changes_panel::ChangesPanel::new();
            let temp_dir = tmp.path().join("changes-tmp");
            fs::create_dir_all(&temp_dir).unwrap();
            changes.set_context(core.clone(), Some(vault.clone()), temp_dir.clone());
            changes.test_apply_session_list(core.list_agent_sessions(Some(vault.clone())).unwrap());
            changes.select_session(&s2.id);
            changes.refresh();
            // 飞行期间切到 vault B
            changes.set_context(core.clone(), Some(vault_b_str.clone()), temp_dir.clone());
            pump_ms(180);
            assert!(changes.test_selected_session_id().is_none());
            assert!(!changes.test_has_active_dialog());

            // 切回 vault A，确认刷新时保留当前选中的非第 0 项会话。
            changes.set_context(core.clone(), Some(vault.clone()), temp_dir);
            assert!(pump_until(2000, || {
                changes.test_selected_session_id().is_some()
            }));
            changes.select_session(&s2.id);
            changes.refresh();
            pump_ms(180);
            assert_eq!(
                changes.test_selected_session_id().as_deref(),
                Some(s2.id.as_str()),
                "ChangesPanel refresh must keep selected session instead of jumping back to index 0"
            );
            changes.teardown();

            // 4. SettingsDialog：删档后迟到 CLI 可用性探针不回写新选档，且未点保存关窗不误删磁盘 api-models.json。
            let dlg_models_path = tmp.path().join("dlg").join("api-models.json");
            let dlg_cache = ApiModelsCache::file(dlg_models_path.clone());
            dlg_cache.set_models("api-keep", vec!["deepseek-chat".into()]);
            dlg_cache.flush();

            let dlg_secrets = Arc::new(InMemoryApiSecretStore::new());
            let dlg_services = AppServices::init_for_test_with_secrets(
                core.clone(),
                dlg_secrets,
                Arc::clone(&dlg_cache),
            );
            let api_factory = ScriptedApiRuntimeFactory::new("[]".into());
            let dlg = SettingsDialog::new_with_factories(
                dlg_services,
                None,
                BTreeMap::new(),
                Arc::new(ProcessRuntimeFactory),
                api_factory,
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            // 添加一个 API 档与一个 CLI 档并保存建立磁盘基线。
            dlg.add_custom_api_profile_for_test();
            let api_id = dlg.visible_profile_ids_for_test().last().unwrap().clone();
            dlg_cache.set_models(&api_id, vec!["saved-model-x".into()]);
            dlg_cache.flush();
            dlg.add_custom_profile_for_test();
            let cli_id = dlg.visible_profile_ids_for_test().last().unwrap().clone();
            dlg.set_profile_fields_for_test(Some("CLI Probe"), 0, "/bin/sh", "");
            dlg.save_config_for_test(false);
            pump_ms(160);

            // 选中 CLI 档触发 CLI 可用性探针，紧接着删除该 CLI 档切回 API 档：
            // 迟到 CLI 探针结果绝不能回写到新选中的 API 档界面。
            let ids = dlg.visible_profile_ids_for_test();
            let cli_idx = ids.iter().position(|id| id == &cli_id).unwrap();
            dlg.select_profile_for_test(cli_idx);
            dlg.trigger_cli_probe_for_test();
            dlg.delete_profile_for_test(&cli_id);
            pump_ms(220);
            assert!(
                dlg.last_probe_for_test().is_none() && !dlg.probe_row_visible_for_test(),
                "late CLI availability probe must not overwrite newly selected API profile"
            );

            // 删除 API 档但不点保存直接关窗：磁盘 api-models.json 中该档模型必须完好保留。
            dlg.delete_profile_for_test(&api_id);
            dlg.force_close();
            pump_ms(120);
            dlg_cache.flush();
            let disk_after_cancel = ApiModelsCache::file(dlg_models_path);
            assert_eq!(
                disk_after_cancel.models(&api_id),
                Some(vec!["saved-model-x".into()]),
                "cancelling SettingsDialog after deleting API profile must not prune disk api-models.json"
            );

            // 5. API 空闲拉取模型失败后点击横幅「重试」能真实重发拉取，
            //    且 API 模型/思考偏好在面板重建（模拟重启）后正确从 ui_prefs 回填。
            let retry_secrets = Arc::new(InMemoryApiSecretStore::new());
            retry_secrets.save_key("ds", "sk-retry-prefs").unwrap();
            let retry_cache = ApiModelsCache::in_memory();
            retry_cache.set_models(
                "ds",
                vec!["deepseek-chat".into(), "deepseek-reasoner".into()],
            );
            let retry_factory = ScriptedApiRuntimeFactory::new(
                json!([{"status": 503, "body": "service unavailable"}]).to_string(),
            );

            panel.set_api_runtime_factory(retry_factory.clone());
            panel.set_api_services(retry_secrets.clone(), retry_cache.clone());
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_all_profiles(
                vec![],
                vec![api_profile("ds", "DeepSeek", "deepseek-chat", None)],
                Some("ds".into()),
            );
            pump_ms(100);

            panel.refresh_api_models();
            assert!(pump_until(3000, || {
                panel.error_banner_visible()
                    && !panel.api_models_refreshing_for_test()
                    && panel.retry_connection_button().is_visible()
            }));
            assert_eq!(retry_factory.build_count(), 1);

            // 点击横幅「重试」真实重发模型拉取并成功更新缓存。
            retry_factory.set_script(
                json!([models_reply(
                    &["deepseek-chat", "deepseek-reasoner", "deepseek-v3"],
                    0
                )])
                .to_string(),
            );
            panel.retry_connection_button().emit_clicked();
            assert!(pump_until(3000, || {
                retry_cache
                    .models("ds")
                    .is_some_and(|m| m.contains(&"deepseek-v3".to_string()))
            }));
            assert_eq!(retry_factory.build_count(), 2);

            // 在空闲态切换模型与思考强度 -> 落盘 ui_prefs -> 销毁并新建面板验证重启回填。
            panel.request_set_model("deepseek-v3".into());
            panel.request_set_thought_level("high".into());
            pump_ms(120);
            panel.flush_persistence_for_test();
            panel.teardown();
            drop(panel);
            assert!(pump_until(2500, || !background_work_pending()));

            let panel_reloaded = AgentPanel::new();
            panel_reloaded.set_callbacks(noop_panel_callbacks());
            panel_reloaded.set_api_services(retry_secrets, retry_cache);
            panel_reloaded.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel_reloaded.set_all_profiles(
                vec![],
                vec![api_profile("ds", "DeepSeek", "deepseek-chat", None)],
                Some("ds".into()),
            );
            assert!(pump_until(3000, || {
                panel_reloaded
                    .session_controls()
                    .current_model_id
                    .as_deref()
                    == Some("deepseek-v3")
                    && panel_reloaded
                        .session_controls()
                        .current_thought_level_id
                        .as_deref()
                        == Some("high")
            }));
            panel_reloaded.teardown();
            drop(panel_reloaded);
            assert!(pump_until(2500, || !background_work_pending()
                && live_agent_session_threads() == 0));

            log_guard.assert_zero_warnings("lnx_160a_a3_limits_async_gens_retry_and_prefs_reload");
        },
    );
}

// ============================================================================
// A1.4 · 阅读视图零 GObject 强引用环泄漏 + 纯 Agent 配置保存零阅读重建
// ============================================================================
#[test]
fn lnx_160a_a4_reading_zero_gobject_leaks_and_agent_config_no_rebuild() {
    run_on_gtk_test_thread(
        "lnx_160a_a4_reading_zero_gobject_leaks_and_agent_config_no_rebuild",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let vault_path = Path::new(&vault);
            fs::create_dir_all(vault_path.join("sub")).unwrap();
            fs::write(
                vault_path.join("sub/child.md"),
                "# Child Note\n\nEmbedded paragraph with `code`.\n",
            )
            .unwrap();
            fs::write(
                vault_path.join("Full.md"),
                "# Reading Leak Probe\n\n\
                 Paragraph with `inline_code()` and **bold**.\n\n\
                 > [!NOTE] Callout Title\n\
                 > Callout body line.\n\n\
                 ```mermaid\n\
                 graph TD\n\
                 A[Start] --> B[End]\n\
                 ```\n\n\
                 ![[sub/child]]\n\n\
                 | Col A | Col B |\n\
                 | --- | --- |\n\
                 | [Child](./sub/child.md) | `cell_code` |\n",
            )
            .unwrap();

            let style_mgr = adw::StyleManager::default();
            let prev_scheme = style_mgr.color_scheme();
            style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);

            let vault_for_app = vault.clone();
            let core_for_app = core.clone();
            let win_weak_slot: Rc<
                RefCell<Option<std::rc::Weak<crate::window::shell::WindowInner>>>,
            > = Rc::new(RefCell::new(None));
            let win_weak_act = Rc::clone(&win_weak_slot);

            run_with_app("io.github.groundgrounder.Hortus.lnx160a.a4", move |app| {
                let services = AppServices::init_for_test(core_for_app.clone());
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_for_app.clone().into()),
                        ..CliOptions::default()
                    },
                    Some(Arc::clone(&services)),
                );
                *win_weak_act.borrow_mut() = Some(win.downgrade());
                win.inner.window.set_default_size(1100, 760);
                win.present();
                assert!(pump_until(3000, || {
                    win.inner.state.borrow().vault_root().is_some()
                        && win.inner.state.borrow().scan_complete
                }));

                win.inner.open_note_at("Full.md", None);
                assert!(pump_until(5000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Full.md")
                        .and_then(|t| t.reading.as_ref())
                        .is_some_and(|r| {
                            r.segments
                                .iter()
                                .any(|s| matches!(s, ReadingSegment::Diagram { .. }))
                                && r.segments
                                    .iter()
                                    .any(|s| matches!(s, ReadingSegment::Embed { .. }))
                                && r.segments
                                    .iter()
                                    .any(|s| matches!(s, ReadingSegment::Table { .. }))
                        })
                }));
                pump_ms(200);

                let collect_reading_weaks = |win: &HortusWindow,
                                             out: &mut Vec<(
                    &'static str,
                    glib::WeakRef<gtk4::Widget>,
                )>| {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Full.md").expect("Full.md open");
                    let r = tab.reading.as_ref().expect("reading loaded");
                    out.push((
                        "content_box",
                        r.content_box.clone().upcast::<gtk4::Widget>().downgrade(),
                    ));
                    for seg in &r.segments {
                        match seg {
                            ReadingSegment::Diagram { card, .. } => {
                                out.push(("diagram_card", card.widget().downgrade()));
                            }
                            ReadingSegment::Embed { embed, .. } => {
                                out.push(("embed_card", embed.widget().downgrade()));
                            }
                            ReadingSegment::Table { table, .. } => {
                                out.push(("table_widget", table.widget().downgrade()));
                                for cell in table.cells() {
                                    out.push((
                                        "table_cell_frame",
                                        cell.frame.clone().upcast::<gtk4::Widget>().downgrade(),
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }
                };

                let scrolled_weak: glib::WeakRef<gtk4::Widget> = win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("Full.md")
                    .unwrap()
                    .reading_scrolled
                    .clone()
                    .upcast::<gtk4::Widget>()
                    .downgrade();
                let mut widget_weaks = Vec::new();
                collect_reading_weaks(&win, &mut widget_weaks);
                assert!(
                    widget_weaks.len() >= 5,
                    "expected content_box + diagram + embed + table + cells, got {}",
                    widget_weaks.len()
                );

                // 1. 仅修改 Agent 配置档保存并触发配置热更新：打开的阅读标签页必须 0 次重建。
                let rebuilds_before = win.inner.state.borrow().tabs["Full.md"].surface_rebuilds;
                let mut agent_only_cfg = services.config.snapshot();
                agent_only_cfg.api_profiles.push(api_profile(
                    "agent-only",
                    "Agent Only",
                    "deepseek-chat",
                    None,
                ));
                agent_only_cfg.agent_default_profile = Some("agent-only".into());
                win.inner.apply_config_update(&agent_only_cfg);
                pump_ms(220);
                assert_eq!(
                    win.inner.state.borrow().tabs["Full.md"].surface_rebuilds,
                    rebuilds_before,
                    "Agent-only config update must cause 0 reading surface rebuilds"
                );

                // 2. 触发主题更新（含 Diagram/Embed 的表面会安全重建并释放旧表面控件）。
                let rebuilds_before_theme =
                    win.inner.state.borrow().tabs["Full.md"].surface_rebuilds;
                adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
                assert!(pump_until(4000, || {
                    win.inner.state.borrow().tabs["Full.md"].surface_rebuilds
                        > rebuilds_before_theme
                }));
                pump_ms(160);
                collect_reading_weaks(&win, &mut widget_weaks);

                // 3. 打开并关闭 TabOverviewOverlay（验证 TabOverviewOverlay 弱引用与关闭清空）。
                win.inner.set_tab_overview_open(true);
                pump_ms(80);
                assert!(win.inner.tab_overview.is_open());
                win.inner.set_tab_overview_open(false);
                pump_ms(80);
                assert!(!win.inner.tab_overview.is_open());
                assert_eq!(win.inner.tab_overview.card_count(), 0);

                // 4. 关闭标签页并泵送主循环：所有已卸阅读控件（含 reading_scrolled、图表、内嵌、表格格）
                //    的 WeakRef::upgrade() 必须严格返回 None！
                let page = win.inner.state.borrow().tabs["Full.md"].page.clone();
                win.inner.close_note_page(&page);
                drop(page);
                assert!(pump_until(3000, || {
                    !win.inner.state.borrow().tabs.contains_key("Full.md")
                        && scrolled_weak.upgrade().is_none()
                        && widget_weaks.iter().all(|(_, w)| w.upgrade().is_none())
                }));
                assert!(
                    scrolled_weak.upgrade().is_none(),
                    "reading_scrolled leaked strong reference after tab close"
                );
                for (kind, weak) in &widget_weaks {
                    assert!(
                        weak.upgrade().is_none(),
                        "reading widget `{kind}` leaked strong reference after tab close"
                    );
                }

                force_close_window(win);
            });

            style_mgr.set_color_scheme(prev_scheme);
            let win_weak = win_weak_slot.borrow().as_ref().unwrap().clone();
            assert_eq!(win_weak.strong_count(), 0, "WindowInner leaked after close");
            log_guard.assert_zero_warnings(
                "lnx_160a_a4_reading_zero_gobject_leaks_and_agent_config_no_rebuild",
            );
        },
    );
}

// ============================================================================
// A1.5 · 重型文档（>= 1.5 MB + 24K 单行代码块）热路径与内嵌相对链接定基
// ============================================================================
#[test]
fn lnx_160a_a5_heavy_doc_hotpaths_and_embedded_relative_link() {
    run_on_gtk_test_thread(
        "lnx_160a_a5_heavy_doc_hotpaths_and_embedded_relative_link",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = make_core_and_vault(&tmp);
            let vault_path = Path::new(&vault);
            fs::create_dir_all(vault_path.join("sub")).unwrap();
            fs::write(vault_path.join("AlphaTarget.md"), "# Alpha Target\n").unwrap();
            fs::write(vault_path.join("sibling.md"), "# Wrong Root Sibling\n").unwrap();
            fs::write(
                vault_path.join("sub/sibling.md"),
                "# Correct Sub Sibling\n\nOpened via embedded relative link.\n",
            )
            .unwrap();
            fs::write(
                vault_path.join("sub/child.md"),
                "# Child\n\nOpen [sib](./sibling.md) now.\n",
            )
            .unwrap();
            fs::write(
                vault_path.join("index.md"),
                "# Root Index\n\n![[sub/child]]\n",
            )
            .unwrap();

            // 1. 24,000 字符零换行单行代码块必须触发 > 16 KiB 护栏并降级为纯文本（不跑 syn_keyword）。
            let huge_single_line = format!("let s = \"{}\";", "a".repeat(24_000));
            assert!(huge_single_line.len() > 24_000);
            let code_table = create_code_tag_table(crate::platform::style::ThemeContext::current());
            let code_buf = gtk4::TextBuffer::new(Some(&code_table));
            code_buf.set_text(&huge_single_line);
            let t_code = Instant::now();
            apply_code_syntax_highlighting(&code_buf, Some("rust"));
            assert!(
                t_code.elapsed().as_millis() < 500,
                "24K single-line code block guardrail should degrade immediately"
            );
            let kw_tag = code_table.lookup("syn_keyword").unwrap();
            assert!(
                !code_buf.start_iter().has_tag(&kw_tag),
                "24K single-line code block must degrade to syn_plain without keyword highlighting"
            );
            let plain_tag = code_table.lookup("syn_plain").unwrap();
            assert!(code_buf.start_iter().has_tag(&plain_tag));

            // 2. 构造 >= 1.5 MB 长文本 + 24K 单行代码块，验证 source_nav / LinkCompletion / FindBar 热路径。
            let mut heavy = String::with_capacity(1_650_000);
            heavy.push_str(
                "# Heavy Doc\n\nSee [local](./sub/sibling.md) and [[AlphaTarget]].\nEdit ",
            );
            let completion_insert_char = heavy.chars().count() as i32;
            heavy.push_str("\n\n```rust\n");
            heavy.push_str(&huge_single_line);
            heavy.push_str("\n```\n\n");
            let para = "Normal prose paragraph with HORTUS_NEEDLE_160A marker and steady words for heavy layout testing.\n\n";
            while heavy.len() < 1_550_000 {
                heavy.push_str(para);
            }
            assert!(heavy.len() >= 1_550_000);

            let handle = core.open_vault(vault.clone()).unwrap();
            handle.update_search_index(
                vec![
                    "AlphaTarget.md".into(),
                    "index.md".into(),
                    "sub/child.md".into(),
                    "sub/sibling.md".into(),
                ],
                vec![],
            );

            let heavy_win = gtk4::Window::builder()
                .default_width(720)
                .default_height(460)
                .build();
            let overlay = gtk4::Overlay::new();
            let edit_table = crate::platform::style::create_edit_tag_table_for_font(15.0);
            let heavy_buf = gtk4::TextBuffer::new(Some(&edit_table));
            heavy_buf.set_text(&heavy);
            let heavy_view = gtk4::TextView::with_buffer(&heavy_buf);
            heavy_view.set_editable(true);
            let scrolled = gtk4::ScrolledWindow::builder()
                .vexpand(true)
                .hexpand(true)
                .child(&heavy_view)
                .build();
            overlay.set_child(Some(&scrolled));
            heavy_win.set_child(Some(&overlay));
            heavy_win.present();
            heavy_view.grab_focus();
            assert!(pump_until(2500, || heavy_view.is_mapped() && heavy_view.has_focus()));

            // 2a. source_nav 单行链接命中测试（含普通行链接与 24K 超长行安全跳过）。
            bind_text_source_links(&heavy_view, false, Rc::new(|_| {}));
            let link_byte = heavy.find("local").unwrap();
            let link_char = heavy[..link_byte].chars().count() as i32;
            let link_rect = heavy_view.iter_location(&heavy_buf.iter_at_offset(link_char));
            let (lx, ly) = heavy_view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                link_rect.x() + 2,
                link_rect.y() + link_rect.height().max(2) / 2,
            );
            let t_hover = Instant::now();
            let hit = link_at_point_for_test(&heavy_view, f64::from(lx), f64::from(ly));
            assert!(t_hover.elapsed().as_millis() < 500);
            assert!(
                matches!(hit, Some(SourceLink::Markdown(ref d)) if d == "./sub/sibling.md"),
                "expected ./sub/sibling.md hit on heavy doc"
            );
            let long_byte = heavy.find("let s =").unwrap();
            let long_char = heavy[..long_byte].chars().count() as i32;
            let long_rect = heavy_view.iter_location(&heavy_buf.iter_at_offset(long_char));
            let (hx, hy) = heavy_view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                long_rect.x() + 2,
                long_rect.y() + long_rect.height().max(2) / 2,
            );
            let t_long_hover = Instant::now();
            assert!(link_at_point_for_test(&heavy_view, f64::from(hx), f64::from(hy)).is_none());
            assert!(t_long_hover.elapsed().as_millis() < 500);

            // 2b. `[[` 双链补全在 1.5 MB+ 文档内仅提取单行切片并在限时内弹出候选。
            let completion = LinkCompletion::new();
            completion.set_handle(handle);
            completion.bind(&heavy_view, &heavy_buf, &overlay);
            let mut edit_it = heavy_buf.iter_at_offset(completion_insert_char);
            heavy_buf.place_cursor(&edit_it);
            heavy_view.grab_focus();
            pump_ms(40);
            heavy_buf.insert(&mut edit_it, "[[Alpha");
            assert!(pump_until(3000, || {
                completion.is_popup_visible()
                    && completion
                        .first_insert_target()
                        .as_deref()
                        .is_some_and(|t| t.contains("AlphaTarget"))
            }));
            completion.teardown();

            // 2c. FindBar 首次查找后，连续 10 次 Next 严格复用缓存（0 次重扫）。
            let find = FindBar::new();
            find.bind(&heavy_view, &heavy_buf, true);
            find.open(true);
            find.set_query("HORTUS_NEEDLE_160A");
            let searches_after_query = find.searches_count_for_test();
            assert!(searches_after_query >= 1);
            let t_nav = Instant::now();
            for _ in 0..10 {
                find.next();
            }
            assert_eq!(
                find.searches_count_for_test(),
                searches_after_query,
                "FindBar Next/Prev must reuse cached matches with 0 full rescans"
            );
            assert!(
                t_nav.elapsed().as_millis() < 1500,
                "10 FindBar Next hops on 1.5MB doc took too long: {:?}",
                t_nav.elapsed()
            );
            find.teardown();
            heavy_win.close();
            let _ = pump_until(1000, || !heavy_win.is_mapped());
            if heavy_win.is_visible() {
                heavy_win.destroy();
                pump_ms(60);
            }

            // 3. 点击内嵌 `![[sub/child]]` 内的相对链接 `[sib](./sibling.md)` 必须打开 `sub/sibling.md` 而非根目录 `sibling.md`。
            let vault_for_app = vault.clone();
            let core_for_app = core.clone();
            run_with_app("io.github.groundgrounder.Hortus.lnx160a.a5", move |app| {
                let services = AppServices::init_for_test(core_for_app.clone());
                let win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_for_app.clone().into()),
                        ..CliOptions::default()
                    },
                    Some(Arc::clone(&services)),
                );
                win.inner.window.set_default_size(1100, 760);
                win.present();
                assert!(pump_until(3000, || {
                    win.inner.state.borrow().vault_root().is_some()
                        && win.inner.state.borrow().scan_complete
                }));

                win.inner.open_note_at("index.md", None);
                assert!(pump_until(5000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("index.md")
                        .is_some_and(|t| {
                            t.reading_loaded
                                && t.source_loaded
                                && t.reading.as_ref().is_some_and(|r| {
                                    r.segments.iter().any(|s| match s {
                                        ReadingSegment::Embed { embed, .. } => embed
                                            .embedded_text_views()
                                            .into_iter()
                                            .any(|(_, buf)| {
                                                buf.text(&buf.start_iter(), &buf.end_iter(), true)
                                                    .contains("sib")
                                            }),
                                        _ => false,
                                    })
                                })
                        })
                }));
                pump_ms(200);

                let (embed_card, scrolled) = {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("index.md").unwrap();
                    let card = tab
                        .reading
                        .as_ref()
                        .unwrap()
                        .segments
                        .iter()
                        .find_map(|s| match s {
                            ReadingSegment::Embed { embed, .. } => Some(embed.clone()),
                            _ => None,
                        })
                        .expect("EmbedCard");
                    (card, tab.reading_scrolled.clone())
                };
                // 1. 先在 EmbedCard 内定位含 `sib` 的嵌入式 TextView/TextBuffer。
                let (embed_tv, embed_buf) = embed_card
                    .embedded_text_views()
                    .into_iter()
                    .find_map(|(tv, buf)| {
                        buf.text(&buf.start_iter(), &buf.end_iter(), true)
                            .contains("sib")
                            .then_some((tv, buf))
                    })
                    .expect("embedded TextView containing `sib`");
                assert!(pump_until(2000, || {
                    embed_tv.is_mapped() && embed_tv.width() > 0 && embed_tv.height() > 0
                }));

                // 2. 解析 `sib` 的字符区间与中段字符 `'i'` 偏移，等待 Pango 排版落定。
                let embed_text = embed_buf
                    .text(&embed_buf.start_iter(), &embed_buf.end_iter(), true)
                    .to_string();
                let sib_byte = embed_text.find("sib").expect("`sib` in embedded buffer");
                let sib_start = embed_text[..sib_byte].chars().count() as i32;
                let sib_end = sib_start + "sib".chars().count() as i32;
                let sib_mid = sib_start + 1;
                assert!(pump_until(2000, || {
                    embed_tv
                        .iter_location(&embed_buf.iter_at_offset(sib_mid))
                        .height()
                        > 0
                }));

                // 3. 先按当前排版把 `sib` 中段滚到阅读区中部，再置顶窗口并泵事件直到布局稳定。
                let pre_rect = embed_tv.iter_location(&embed_buf.iter_at_offset(sib_mid));
                let (_, pre_ly) = embed_tv.buffer_to_window_coords(
                    gtk4::TextWindowType::Widget,
                    pre_rect.x() + pre_rect.width().max(2) / 2,
                    pre_rect.y() + pre_rect.height().max(2) / 2,
                );
                scroll_reading_widget_into_middle(&scrolled, embed_tv.upcast_ref(), pre_ly as f32);
                win.present();
                pump_ms(160);

                // 3b. 等待内嵌 TextView 高度收敛到内容底边内，`sib` 中段坐标必须落入分配高度且命中自身字符区间。
                let converged = pump_until(2000, || {
                    let rect = embed_tv.iter_location(&embed_buf.iter_at_offset(sib_mid));
                    let (lx, ly) = embed_tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x() + rect.width().max(2) / 2,
                        rect.y() + rect.height().max(2) / 2,
                    );
                    if ly < 0 || ly >= embed_tv.height() {
                        return false;
                    }
                    let (bx, by) =
                        embed_tv.window_to_buffer_coords(gtk4::TextWindowType::Widget, lx, ly);
                    embed_tv
                        .iter_at_location(bx, by)
                        .map(|it| it.offset())
                        .is_some_and(|off| off >= sib_start && off < sib_end)
                });
                if !converged {
                    let rect = embed_tv.iter_location(&embed_buf.iter_at_offset(sib_mid));
                    let (_, ly) = embed_tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x() + rect.width().max(2) / 2,
                        rect.y() + rect.height().max(2) / 2,
                    );
                    let end_rect = embed_tv.iter_location(&embed_buf.end_iter());
                    let (_, end_bottom) = embed_tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        0,
                        end_rect.y() + end_rect.height(),
                    );
                    let w = embed_tv.width();
                    let h = embed_tv.height();
                    let nat_h = embed_tv.measure(gtk4::Orientation::Vertical, w).1;
                    panic!(
                        "embed_tv height did not converge: embed_tv={w}x{h}, nat_h={nat_h}, ly={ly}, end_bottom={end_bottom}"
                    );
                }

                // 4. 稳定后重新采样 `sib` 中段的窗口坐标，并反查字符偏移严格落在 `sib` 内。
                let rect = embed_tv.iter_location(&embed_buf.iter_at_offset(sib_mid));
                let (lx, ly) = embed_tv.buffer_to_window_coords(
                    gtk4::TextWindowType::Widget,
                    rect.x() + rect.width().max(2) / 2,
                    rect.y() + rect.height().max(2) / 2,
                );
                let (bx, by) =
                    embed_tv.window_to_buffer_coords(gtk4::TextWindowType::Widget, lx, ly);
                let hit_offset = embed_tv.iter_at_location(bx, by).map(|it| it.offset());
                assert!(
                    hit_offset.is_some_and(|off| off >= sib_start && off < sib_end),
                    "click target (lx={lx}, ly={ly}) must resolve inside `sib` char range {sib_start}..{sib_end}, got offset {hit_offset:?}"
                );

                // 5. XTest 真实点击前映射为根坐标，失败时附诊断信息。
                let mut xtest = XTestClient::connect();
                let (rx, ry) = xtest.widget_point_to_root(&embed_tv, lx as f32, ly as f32);
                xtest.click_at(rx, ry, pump_ms);

                assert!(
                    pump_until(4000, || {
                        win.inner.active_tab_path().as_deref() == Some("sub/sibling.md")
                    }),
                    "clicking [sib](./sibling.md) inside ![[sub/child]] must open sub/sibling.md, got {:?} (lx={lx}, ly={ly}, rx={rx}, ry={ry}, embed_tv={}x{})",
                    win.inner.active_tab_path(),
                    embed_tv.width(),
                    embed_tv.height()
                );

                force_close_window(win);
            });

            log_guard
                .assert_zero_warnings("lnx_160a_a5_heavy_doc_hotpaths_and_embedded_relative_link");
        },
    );
}
