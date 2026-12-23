// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L29b 端到端回归测试与视觉证据采集（覆盖 A1 自动预连接/0 快照/审批拒答/首条消息快照硬闸门/
//! 登录 Shell 代理兜底、A2 无框模型与引擎原名思考档位切换/上下文 `+` 菜单/窄栏自适应断点、
//! A3 Codex 网络错误本地化与无死循环内联重试、A4 原位复用快照历史恢复/双层回放/串行持久化队列/
//! 回放自动吸底、A5 与 L29a 防误关闸门及 `Esc` 兼容、A6 公开 demo-vault 4 张浅/深/窄栏/重试证据图）。

use crate::agent::protocol_bridge::RuntimeFactory;
use crate::agent::session_controller::{PanelSessionPhase, live_agent_session_threads};
use crate::agent::transcript::{live_agent_persistence_threads, parse_transcript};
use crate::core::{CliOptions, StaticToolKind};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::i18n::{Key, tr};
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{
    AgentRuntime, ExitOutcome, PermissionMode, ProxyPolicy, RuntimeError, RuntimeResult,
    SessionConfig, Timeouts, Transport, TransportEvent,
};
use hortus_config::{AgentProfile, AgentProxyConfig, EditableConfigInput};
use hortus_ffi::{AgentSessionDetailInfo, AgentSessionInfo, WorkspaceCore};
use libadwaita as adw;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

#[cfg(feature = "automation")]
use crate::core::{ColorSchemeChoice, PanelRegion};
#[cfg(feature = "automation")]
use crate::window::actions::apply_color_scheme;

// ── 离线确定性双向 Mock 传输（支持 ACP configOptions/replay 与 Codex model/list/network error） ──

fn line_bytes(value: Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&value).expect("serialize json frame");
    bytes.push(b'\n');
    bytes
}

#[derive(Clone)]
pub(super) enum MockSpec {
    Acp {
        session_id: String,
        config_options: Value,
        replay_updates: Vec<Value>,
        fail_init: bool,
    },
    Codex {
        thread_id: String,
        initial_model: String,
        initial_effort: Option<String>,
        models_payload: Value,
        fail_init: bool,
    },
}

pub(super) struct MockTransport {
    pub(super) defer_reply: Option<&'static str>,
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Sender<Value>,
    shutdowns: Arc<AtomicUsize>,
    spec: MockSpec,
    current_acp_cfg: Value,
}

impl Transport for MockTransport {
    fn send(&mut self, line: Vec<u8>) -> RuntimeResult<()> {
        let frame: Value = serde_json::from_slice(&line).expect("valid json frame");
        let method = frame["method"].as_str().unwrap_or_default();
        let _ = self.outbound.send(frame.clone());

        if self.defer_reply == Some(method) {
            return Ok(());
        }
        match &self.spec {
            MockSpec::Acp {
                session_id,
                replay_updates,
                fail_init,
                ..
            } => {
                let reply = match method {
                    "initialize" => {
                        if *fail_init {
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": frame["id"],
                                "error": { "code": -32000, "message": "connection refused" }
                            }))
                        } else {
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": frame["id"],
                                "result": {
                                    "protocolVersion": 1,
                                    "agentCapabilities": {
                                        "loadSession": true,
                                        "sessionCapabilities": { "resume": {}, "close": {} },
                                        "mcpCapabilities": { "http": false }
                                    }
                                }
                            }))
                        }
                    }
                    "session/new" => Some(json!({
                        "jsonrpc": "2.0",
                        "id": frame["id"],
                        "result": {
                            "sessionId": session_id,
                            "configOptions": self.current_acp_cfg,
                        }
                    })),
                    "session/load" | "session/resume" => {
                        for upd in replay_updates {
                            let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": { "sessionId": session_id, "update": upd }
                            }))));
                        }
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": frame["id"],
                            "result": {
                                "sessionId": session_id,
                                "configOptions": self.current_acp_cfg,
                            }
                        }))
                    }
                    "session/set_config_option" => {
                        let cfg_id = frame["params"]["configId"].as_str().unwrap_or_default();
                        let val = frame["params"]["value"].as_str().unwrap_or_default();
                        if let Some(arr) = self.current_acp_cfg.as_array_mut() {
                            for opt in arr.iter_mut() {
                                if opt["id"].as_str() == Some(cfg_id) {
                                    opt["currentValue"] = Value::String(val.to_string());
                                }
                            }
                            if cfg_id == "model" && val == "o4-mini" {
                                arr.retain(|opt| opt["category"] != "thought_level");
                            }
                            if cfg_id == "model" && val == "deepseek/deepseek-reasoner" {
                                for opt in arr.iter_mut() {
                                    if opt["category"].as_str() == Some("thought_level") {
                                        opt["currentValue"] = Value::String("high".to_string());
                                        opt["options"] = json!([
                                            { "value": "low", "name": "low" },
                                            { "value": "medium", "name": "medium" },
                                            { "value": "high", "name": "high" }
                                        ]);
                                    }
                                }
                            }
                        }
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": frame["id"],
                            "result": { "configOptions": self.current_acp_cfg }
                        }))
                    }
                    "session/close" => Some(json!({
                        "jsonrpc": "2.0",
                        "id": frame["id"],
                        "result": {}
                    })),
                    _ => None,
                };
                if let Some(reply) = reply {
                    let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
                }
            }
            MockSpec::Codex {
                thread_id,
                initial_model,
                initial_effort,
                models_payload,
                fail_init,
            } => {
                let reply = match method {
                    "initialize" => {
                        if *fail_init {
                            Some(json!({
                                "id": frame["id"],
                                "error": { "code": -32000, "message": "HTTP connection failed" }
                            }))
                        } else {
                            Some(json!({
                                "id": frame["id"],
                                "result": { "platformFamily": "unix" }
                            }))
                        }
                    }
                    "thread/start" | "thread/resume" => {
                        let mut res = json!({
                            "thread": { "id": thread_id },
                            "model": initial_model,
                        });
                        if let Some(eff) = initial_effort {
                            res["reasoningEffort"] = Value::String(eff.clone());
                        }
                        Some(json!({
                            "id": frame["id"],
                            "result": res
                        }))
                    }
                    "model/list" => Some(json!({
                        "id": frame["id"],
                        "result": models_payload
                    })),
                    _ => None,
                };
                if let Some(reply) = reply {
                    let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
        match self.inbound.recv_timeout(timeout) {
            Ok(ev) => Ok(Some(ev)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Some(TransportEvent::Eof)),
        }
    }

    fn shutdown(&mut self, _: &Timeouts) -> RuntimeResult<ExitOutcome> {
        self.shutdowns.fetch_add(1, Ordering::AcqRel);
        Ok(ExitOutcome {
            code: Some(0),
            group_reaped: true,
            ..ExitOutcome::default()
        })
    }
}

pub(super) struct MockPeer {
    inbound: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Receiver<Value>,
    shutdowns: Arc<AtomicUsize>,
    session_id: String,
    received_methods: Mutex<Vec<String>>,
}

impl MockPeer {
    pub(super) fn exit(&self) {
        self.inbound.send(TransportEvent::Eof).unwrap();
    }
    pub(super) fn send(&self, msg: Value) {
        let _ = self.inbound.send(TransportEvent::Bytes(line_bytes(msg)));
    }

    #[cfg(feature = "automation")]
    fn next_outbound(&self, timeout_ms: u64) -> Value {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let ctx = glib::MainContext::default();
        while Instant::now() < deadline {
            while ctx.pending() {
                ctx.iteration(false);
            }
            if let Ok(msg) = self.outbound.try_recv() {
                if let Some(m) = msg["method"].as_str() {
                    self.received_methods.lock().unwrap().push(m.to_string());
                }
                return msg;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for mock outbound JSON-RPC frame");
    }

    pub(super) fn expect_call(&self, expected: &str) -> Value {
        let deadline = Instant::now() + Duration::from_millis(4000);
        let ctx = glib::MainContext::default();
        while Instant::now() < deadline {
            while ctx.pending() {
                ctx.iteration(false);
            }
            if let Ok(msg) = self.outbound.try_recv() {
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                if !method.is_empty() {
                    self.received_methods.lock().unwrap().push(method.clone());
                }
                if method == expected {
                    return msg;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for outbound method {expected}");
    }

    pub(super) fn expect_response_id(&self, expected_id: &Value, timeout_ms: u64) -> Value {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let ctx = glib::MainContext::default();
        while Instant::now() < deadline {
            while ctx.pending() {
                ctx.iteration(false);
            }
            if let Ok(msg) = self.outbound.try_recv() {
                if let Some(m) = msg["method"].as_str() {
                    self.received_methods.lock().unwrap().push(m.to_string());
                }
                if &msg["id"] == expected_id {
                    return msg;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for outbound response id={expected_id}");
    }

    fn method_count(&self, method: &str) -> usize {
        self.received_methods
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.as_str() == method)
            .count()
    }

    fn drain_outbound(&self) {
        while let Ok(msg) = self.outbound.try_recv() {
            if let Some(m) = msg["method"].as_str() {
                self.received_methods.lock().unwrap().push(m.to_string());
            }
        }
    }

    pub(super) fn shutdown_count(&self) -> usize {
        self.shutdowns.load(Ordering::Acquire)
    }

    fn reply_ok(&self, req: &Value, result: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": req["id"],
            "result": result,
        }));
    }

    pub(super) fn acp_update(&self, update: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": self.session_id, "update": update }
        }));
    }

    fn acp_thought(&self, text: &str) {
        self.acp_update(json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": text }
        }));
    }

    fn acp_text(&self, text: &str) {
        self.acp_update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": text }
        }));
    }

    pub(super) fn acp_tool(&self, id: &str, title: &str, kind: &str, status: &str, output: &str) {
        self.acp_update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "kind": kind,
            "title": title,
            "status": status,
            "rawOutput": { "text": output }
        }));
    }

    pub(super) fn acp_finish(
        &self,
        prompt_req: &Value,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) {
        self.reply_ok(
            prompt_req,
            json!({
                "stopReason": "end_turn",
                "model": model,
                "usage": {
                    "inputTokens": input_tokens,
                    "outputTokens": output_tokens,
                    "totalTokens": input_tokens + output_tokens
                }
            }),
        );
    }

    pub(super) fn codex_ack_turn(&self, req: &Value, turn_id: &str) {
        self.send(json!({
            "id": req["id"],
            "result": { "turn": { "id": turn_id } }
        }));
        self.send(json!({
            "method": "turn/started",
            "params": { "threadId": self.session_id, "turn": { "id": turn_id } }
        }));
    }

    #[cfg(feature = "automation")]
    fn codex_thought(&self, turn_id: &str, item_id: &str, text: &str) {
        self.send(json!({
            "method": "item/reasoning/summaryTextDelta",
            "params": {
                "threadId": self.session_id,
                "turnId": turn_id,
                "itemId": item_id,
                "delta": text
            }
        }));
    }

    pub(super) fn codex_text(&self, turn_id: &str, item_id: &str, text: &str) {
        self.send(json!({
            "method": "item/agentMessage/delta",
            "params": {
                "threadId": self.session_id,
                "turnId": turn_id,
                "itemId": item_id,
                "delta": text
            }
        }));
    }

    pub(super) fn codex_finish(&self, turn_id: &str, status: &str) {
        self.send(json!({
            "method": "turn/completed",
            "params": {
                "threadId": self.session_id,
                "turn": { "id": turn_id, "status": status }
            }
        }));
    }
}

pub(super) fn make_mock(spec: MockSpec) -> (MockTransport, MockPeer) {
    let (inject, inbound) = mpsc::channel();
    let (outbound, rx_from_rt) = mpsc::channel();
    let shutdowns = Arc::new(AtomicUsize::new(0));
    let session_id = match &spec {
        MockSpec::Acp { session_id, .. } => session_id.clone(),
        MockSpec::Codex { thread_id, .. } => thread_id.clone(),
    };
    let current_acp_cfg = match &spec {
        MockSpec::Acp { config_options, .. } => config_options.clone(),
        MockSpec::Codex { .. } => Value::Null,
    };
    let transport = MockTransport {
        defer_reply: None,
        inbound,
        inject: inject.clone(),
        outbound,
        shutdowns: Arc::clone(&shutdowns),
        spec,
        current_acp_cfg,
    };
    let peer = MockPeer {
        inbound: inject,
        outbound: rx_from_rt,
        shutdowns,
        session_id,
        received_methods: Mutex::new(Vec::new()),
    };
    (transport, peer)
}

pub(super) struct ScriptedRuntimeFactory {
    queue: Arc<Mutex<VecDeque<MockTransport>>>,
    configs: Arc<Mutex<Vec<SessionConfig>>>,
    spawns: Arc<AtomicUsize>,
}

impl ScriptedRuntimeFactory {
    pub(super) fn new(transports: impl IntoIterator<Item = MockTransport>) -> Arc<Self> {
        Arc::new(Self {
            queue: Arc::new(Mutex::new(transports.into_iter().collect())),
            configs: Arc::new(Mutex::new(Vec::new())),
            spawns: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub(super) fn push_transport(&self, transport: MockTransport) {
        self.queue.lock().unwrap().push_back(transport);
    }

    pub(super) fn captured_configs(&self) -> Vec<SessionConfig> {
        self.configs.lock().unwrap().clone()
    }

    pub(super) fn spawn_count(&self) -> usize {
        self.spawns.load(Ordering::Acquire)
    }
}

impl RuntimeFactory for ScriptedRuntimeFactory {
    fn build(&self) -> AgentRuntime {
        let queue = Arc::clone(&self.queue);
        let configs = Arc::clone(&self.configs);
        let spawns = Arc::clone(&self.spawns);
        AgentRuntime::with_transport_factory(move |cfg: &SessionConfig| {
            spawns.fetch_add(1, Ordering::AcqRel);
            configs.lock().unwrap().push(cfg.clone());
            let mock = queue.lock().unwrap().pop_front().ok_or_else(|| {
                RuntimeError::new(hortus_agent::ErrorCode::SpawnFailed, "mock.exhausted")
            })?;
            Ok(Box::new(mock) as Box<dyn Transport>)
        })
    }
}

// ── 通用测试夹具辅助函数 ──

pub(super) fn run_app(id: &str, f: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let slot = std::cell::RefCell::new(Some(f));
    let panic_slot: std::rc::Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let panic_cb = std::rc::Rc::clone(&panic_slot);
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

pub(super) fn acp_profile(id: &str, name: &str, cmd: &str) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: cmd.into(),
        args: vec!["acp".into()],
        adapter: Some("acp".into()),
        home_mode: Some("native".into()),
        env: BTreeMap::new(),
        env_unset: Vec::new(),
        proxy: Some(AgentProxyConfig {
            mode: "follow".into(),
            url: None,
            profile: None,
        }),
    }
}

pub(super) fn codex_profile(id: &str, name: &str) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: "codex".into(),
        args: vec!["app-server".into(), "--stdio".into()],
        adapter: Some("codex".into()),
        home_mode: Some("native".into()),
        env: BTreeMap::new(),
        env_unset: Vec::new(),
        proxy: Some(AgentProxyConfig {
            mode: "follow".into(),
            url: None,
            profile: None,
        }),
    }
}

pub(super) fn sample_codex_models_payload() -> Value {
    json!({
        "data": [
            {
                "id": "gpt-5.3-codex",
                "displayName": "gpt-5.3-codex",
                "defaultReasoningEffort": "high",
                "supportedReasoningEfforts": [
                    { "reasoningEffort": "low" },
                    { "reasoningEffort": "medium" },
                    { "reasoningEffort": "high" },
                    { "reasoningEffort": "xhigh" }
                ]
            },
            {
                "id": "o4-mini",
                "displayName": "o4-mini",
                "supportedReasoningEfforts": []
            }
        ]
    })
}

pub(super) fn sample_acp_config_options() -> Value {
    json!([
        {
            "id": "model",
            "category": "model",
            "currentValue": "claude-opus-4-6",
            "options": [
                { "value": "claude-opus-4-6", "name": "Claude Opus 4.6" },
                { "value": "o4-mini", "name": "o4-mini" }
            ]
        },
        {
            "id": "thinking",
            "category": "thought_level",
            "currentValue": "High",
            "options": [
                { "value": "Low", "name": "Low" },
                { "value": "Medium", "name": "Medium" },
                { "value": "High", "name": "High" },
                { "value": "Max", "name": "Max" }
            ]
        }
    ])
}

#[allow(clippy::too_many_arguments)]
pub(super) fn open_window_with_vault(
    app: &adw::Application,
    cfg_dir: &Path,
    data_dir: &Path,
    vault_dir: &Path,
    profiles: Vec<AgentProfile>,
    default_profile: &str,
    auto_preconnect: bool,
    factory: Option<Arc<dyn RuntimeFactory>>,
    login_proxy_env: BTreeMap<String, String>,
) -> (Arc<WorkspaceCore>, HortusWindow) {
    let cache_dir = data_dir.join("cache");
    std::fs::create_dir_all(cfg_dir).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();
    let core = WorkspaceCore::in_directories_with_data(
        cfg_dir.to_string_lossy().into_owned(),
        cache_dir.to_string_lossy().into_owned(),
        data_dir.to_string_lossy().into_owned(),
    )
    .expect("core");
    let full = core.editable_config_full().expect("editable_config_full");
    let input = EditableConfigInput {
        settings: full.settings,
        agent_command: full.agent_command,
        agent_args: full.agent_args,
    };
    core.save_editable_config_full(
        input,
        profiles,
        Some(default_profile.to_string()),
        Some(full.digest),
    )
    .expect("save profiles");

    let services = AppServices::init_for_test(Arc::clone(&core));
    let win = HortusWindow::new_with_services(
        app,
        CliOptions {
            width: Some(1360),
            height: Some(920),
            ..CliOptions::default()
        },
        Some(services),
    );
    win.inner
        .panels()
        .agent_panel
        .set_auto_preconnect_enabled(auto_preconnect);
    if let Some(factory) = factory {
        win.inner.panels().agent_panel.set_runtime_factory(factory);
    }
    win.present();
    win.inner.open_vault_path(vault_dir.to_path_buf());
    assert!(
        pump_until(4000, || {
            win.inner.state.borrow().scan_complete
                && win.inner.panels().agent_panel.visible_stack_page() == "chat"
        }),
        "vault should finish opening"
    );
    if !login_proxy_env.is_empty() {
        let (vault_root, vault_handle, login_path) = {
            let mut st = win.inner.state.borrow_mut();
            st.login_proxy_env = login_proxy_env.clone();
            (st.vault_root(), st.vault_handle(), st.login_path.clone())
        };
        win.inner.panels().agent_panel.set_vault_context(
            Arc::clone(&core),
            vault_root,
            vault_handle,
            login_path,
            login_proxy_env,
        );
    }
    (core, win)
}

fn collect_button_labels(container: &gtk4::Box) -> Vec<String> {
    let mut out = Vec::new();
    let mut child = container.first_child();
    while let Some(widget) = child {
        if let Some(btn) = widget.downcast_ref::<gtk4::Button>() {
            collect_labels_recursive(btn.upcast_ref(), &mut out);
        } else if let Some(inner) = widget.downcast_ref::<gtk4::Box>() {
            out.extend(collect_button_labels(inner));
        }
        child = widget.next_sibling();
    }
    out
}

fn collect_labels_recursive(widget: &gtk4::Widget, out: &mut Vec<String>) {
    if let Some(lbl) = widget.downcast_ref::<gtk4::Label>() {
        let text = lbl.text().to_string();
        if !text.trim().is_empty() {
            out.push(text);
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        collect_labels_recursive(&c, out);
        child = c.next_sibling();
    }
}

fn find_button_with_label(container: &gtk4::Box, target: &str) -> Option<gtk4::Button> {
    let mut child = container.first_child();
    while let Some(widget) = child {
        if let Some(btn) = widget.downcast_ref::<gtk4::Button>() {
            let mut labels = Vec::new();
            collect_labels_recursive(btn.upcast_ref(), &mut labels);
            if labels.iter().any(|l| l == target) {
                return Some(btn.clone());
            }
        }
        child = widget.next_sibling();
    }
    None
}

fn close_window_zero_leaks(win: HortusWindow) {
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    win.inner.state.borrow_mut().close_approved = true;
    drop(win);
    gtk_win.close();
    assert!(
        pump_until(4000, || {
            weak.strong_count() == 0
                && live_agent_session_threads() == 0
                && live_agent_persistence_threads() == 0
        }),
        "window or agent threads leaked (strong={}, session_threads={}, persist_threads={})",
        weak.strong_count(),
        live_agent_session_threads(),
        live_agent_persistence_threads()
    );
}

// ── A1：面板可见自动预连接（0 快照）、预连接意外审批自动拒绝、首条消息快照硬闸门与代理兜底 ──

#[test]
fn l29b_a1_auto_preconnect_zero_snapshots_approval_auto_deny_hard_gate_and_proxy_fallback() {
    run_on_gtk_test_thread(
        "l29b_a1_auto_preconnect_zero_snapshots_approval_auto_deny_hard_gate_and_proxy_fallback",
        || {
            run_app("org.hortus.test.L29bA1", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).unwrap();
                std::fs::write(vault_dir.join("Note.md"), "# Note\nInitial content\n").unwrap();

                let (codex_t, codex_peer) = make_mock(MockSpec::Codex {
                    thread_id: "codex-pre-1".into(),
                    initial_model: "gpt-5.3-codex".into(),
                    initial_effort: Some("high".into()),
                    models_payload: sample_codex_models_payload(),
                    fail_init: false,
                });
                let (acp_t1, acp_peer1) = make_mock(MockSpec::Acp {
                    session_id: "acp-pre-1".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let (acp_t2, acp_peer2) = make_mock(MockSpec::Acp {
                    session_id: "acp-pre-2".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let factory = ScriptedRuntimeFactory::new([codex_t, acp_t1, acp_t2]);

                let mut proxy_env = BTreeMap::new();
                proxy_env.insert("HTTPS_PROXY".into(), "http://127.0.0.1:17890".into());
                proxy_env.insert("https_proxy".into(), "http://127.0.0.1:17891".into());
                proxy_env.insert("all_proxy".into(), "socks5://127.0.0.1:17892".into());

                let (core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![
                        codex_profile("codex-main", "Codex"),
                        acp_profile("acp-main", "ACP Assistant", "demo-acp"),
                    ],
                    "codex-main",
                    true,
                    Some(factory.clone()),
                    proxy_env.clone(),
                );

                // 1. 显示 Agent 面板自动触发后台预连接，拉取模型与思考档位，且 0 快照。
                win.inner.activate_static_tool(StaticToolKind::Agent);
                assert!(
                    pump_until(4000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win.inner.panels().agent_panel.model_label_text() == "gpt-5.3-codex"
                            && win.inner.panels().agent_panel.thought_label_text() == "high"
                    }),
                    "auto-preconnect must converge to Ready and populate model + thought controls"
                );
                assert!(!win.inner.panels().agent_panel.has_active_turn());
                assert!(!win.inner.panels().agent_panel.can_cancel_with_escape());
                assert!(
                    !win.inner
                        .panels()
                        .agent_panel
                        .send_stop_button()
                        .has_css_class("destructive-action")
                );

                let vault_str = vault_dir.to_string_lossy().into_owned();
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    0,
                    "auto-preconnect must create 0 snapshots"
                );
                assert_eq!(
                    core.list_agent_sessions_detail(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    0
                );

                // 校验 ProxyPolicy::Follow 下 login_proxy_env 兜底注入（不覆盖当前进程已有变量，补齐进程缺失变量）。
                let cfgs = factory.captured_configs();
                assert_eq!(cfgs.len(), 1);
                assert!(matches!(cfgs[0].proxy, ProxyPolicy::Follow));
                for (key, expected_val) in &proxy_env {
                    let proc_present = std::env::vars_os().any(|(k, v)| {
                        k.to_string_lossy().eq_ignore_ascii_case(key)
                            && !v.to_string_lossy().trim().is_empty()
                    });
                    if proc_present {
                        assert!(
                            !cfgs[0].env.contains_key(&OsString::from(key)),
                            "Follow mode must not override existing process proxy env {key}"
                        );
                    } else {
                        assert_eq!(
                            cfgs[0].env.get(&OsString::from(key)),
                            Some(&Some(OsString::from(expected_val))),
                            "Follow mode must inject login shell fallback for missing process proxy env {key}"
                        );
                    }
                }

                // 2. 纯预连接期收到意外审批请求：自动拒绝、绝不渲染审批卡片、不进入 AwaitingApproval。
                codex_peer.drain_outbound();
                codex_peer.send(json!({
                    "id": "pre-appr-1",
                    "method": "item/commandExecution/requestApproval",
                    "params": {
                        "threadId": "codex-pre-1",
                        "turnId": "t-pre",
                        "itemId": "i-pre",
                        "reason": "Unexpected preconnect command"
                    }
                }));
                let auto_reply = codex_peer.expect_response_id(&json!("pre-appr-1"), 3000);
                assert_eq!(auto_reply["result"]["decision"], json!("decline"));
                pump_ms(120);
                assert!(
                    win.inner.panels().agent_panel.approval_cards().is_empty(),
                    "unexpected approval during preconnect must not render any approval card"
                );
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Ready
                );

                // 3. 切配置档与点新建会话：自动预连接新配置档，仍维持 0 快照。
                win.inner
                    .panels()
                    .agent_panel
                    .profile_combo()
                    .set_selected(1);
                assert!(
                    pump_until(4000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win.inner.panels().agent_panel.model_label_text()
                                == "Claude Opus 4.6"
                            && win.inner.panels().agent_panel.thought_label_text() == "High"
                    }),
                    "switching profile while idle must auto-preconnect the new profile"
                );
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    0
                );
                assert!(pump_until(2000, || codex_peer.shutdown_count() >= 1));

                win.inner.panels().agent_panel.new_session();
                assert!(
                    pump_until(4000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && factory.spawn_count() == 3
                    }),
                    "new_session must preconnect cleanly with 0 snapshots"
                );
                assert!(pump_until(2000, || acp_peer1.shutdown_count() >= 1));
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    0
                );

                // 4. 首条消息发送前快照硬闸门：快照失败时 0 条 prompt 发往远端且保留输入草稿。
                let sessions_blocker = data_dir.join("agent-sessions");
                std::fs::write(&sessions_blocker, "block-directory-creation").unwrap();
                acp_peer2.drain_outbound();

                win.inner
                    .panels()
                    .agent_panel
                    .input_view()
                    .buffer()
                    .set_text("First prompt under hard gate");
                win.inner.panels().agent_panel.submit_from_composer();

                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.error_banner_visible()
                            && win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                    }),
                    "snapshot failure on preconnected handle must show error and stay Ready"
                );
                pump_ms(120);
                acp_peer2.drain_outbound();
                assert_eq!(
                    acp_peer2.method_count("session/prompt"),
                    0,
                    "session/prompt must NEVER be sent when snapshot hard gate fails"
                );
                let buf = win.inner.panels().agent_panel.input_view().buffer();
                let (s, e) = buf.bounds();
                assert_eq!(
                    buf.text(&s, &e, true).as_str(),
                    "First prompt under hard gate",
                    "composer draft must be restored on snapshot failure"
                );
                assert!(
                    win.inner.panels().agent_panel.user_card_texts().is_empty(),
                    "optimistic user card must be rolled back on snapshot failure"
                );

                // 解除快照阻塞后重发：同一预连接句柄先落盘快照并绑定 profile_id+title，再发 session/prompt。
                std::fs::remove_file(&sessions_blocker).unwrap();
                win.inner.panels().agent_panel.submit_from_composer();
                let prompt_req = acp_peer2.expect_call("session/prompt");
                assert_eq!(
                    factory.spawn_count(),
                    3,
                    "must reuse existing preconnected handle without respawning"
                );
                let details = core
                    .list_agent_sessions_detail(Some(vault_str.clone()))
                    .unwrap();
                assert_eq!(details.len(), 1);
                assert_eq!(details[0].profile_id.as_deref(), Some("acp-main"));
                assert_eq!(
                    details[0].title.as_deref(),
                    Some("First prompt under hard gate")
                );

                acp_peer2.acp_text("Hard gate passed cleanly.");
                acp_peer2.acp_finish(&prompt_req, "claude-opus-4-6", 120, 40);
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                        && win
                            .inner
                            .panels()
                            .agent_panel
                            .assistant_cards_snapshot()
                            .first()
                            .is_some_and(|(t, _)| t == "Hard gate passed cleanly.")
                }));

                close_window_zero_leaks(win);
            });
        },
    );
}

// ── A2：无框模型/原名思考档位切换、无档位隐藏、+ 附加上下文菜单与窄栏自适应断点 ──

#[test]
fn l29b_a2_frameless_model_thought_controls_attach_menu_and_narrow_breakpoints() {
    run_on_gtk_test_thread(
        "l29b_a2_frameless_model_thought_controls_attach_menu_and_narrow_breakpoints",
        || {
            run_app("org.hortus.test.L29bA2", |app| {
                let guard = GtkLogGuard::install();
                let tmp = tempfile::tempdir().unwrap();
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).unwrap();
                std::fs::write(vault_dir.join("Guide.md"), "# Guide\nAlpha beta gamma\n").unwrap();

                let (codex_t, codex_peer) = make_mock(MockSpec::Codex {
                    thread_id: "codex-a2".into(),
                    initial_model: "gpt-5.3-codex".into(),
                    initial_effort: Some("high".into()),
                    models_payload: sample_codex_models_payload(),
                    fail_init: false,
                });
                let (acp_t, _acp_peer) = make_mock(MockSpec::Acp {
                    session_id: "acp-a2".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let reconnect = || {
                    make_mock(MockSpec::Codex {
                        thread_id: "codex-a2".into(),
                        initial_model: "gpt-5.3-codex".into(),
                        initial_effort: Some("high".into()),
                        models_payload: sample_codex_models_payload(),
                        fail_init: false,
                    })
                };
                let (ro, _ro_peer) = reconnect();
                let (ask, _ask_peer) = reconnect();
                let factory = ScriptedRuntimeFactory::new([codex_t, ro, ask, acp_t]);

                let (_core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![
                        codex_profile("codex-a2", "Codex"),
                        acp_profile("acp-a2", "ACP Assistant", "demo-acp"),
                    ],
                    "codex-a2",
                    true,
                    Some(factory),
                    BTreeMap::new(),
                );
                win.inner.apply_sidebar_widths(220.0, 380.0);
                win.inner.open_note_at("Guide.md", None);
                assert!(pump_until(3000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Guide.md")
                        .is_some_and(|t| t.source_loaded)
                }));
                win.inner.activate_static_tool(StaticToolKind::Agent);

                assert!(
                    pump_until(4000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && !win
                                .inner
                                .panels()
                                .agent_panel
                                .session_controls()
                                .models
                                .is_empty()
                    }),
                    "Codex model/list must populate session_controls"
                );
                let panel = &win.inner.panels().agent_panel;

                // 1. 引擎原名 100% 透传，绝不翻译。
                assert_eq!(panel.model_label_text(), "gpt-5.3-codex");
                assert_eq!(panel.thought_label_text(), "high");
                assert!(panel.model_button().is_visible());
                assert!(panel.thought_button().is_visible());
                assert!(!panel.combined_mt_button().is_visible());
                assert_eq!(
                    collect_button_labels(panel.thought_menu_box()),
                    vec!["low", "medium", "high", "xhigh"]
                );

                // 2. 切到无思考档位的 o4-mini -> 思考触发器自动隐藏；切回 gpt-5.3-codex 并切到 xhigh。
                let o4_btn = find_button_with_label(panel.model_menu_box(), "o4-mini")
                    .expect("o4-mini menu item");
                o4_btn.emit_clicked();
                assert!(
                    pump_until(3000, || {
                        panel.model_label_text() == "o4-mini"
                            && !panel.thought_button().is_visible()
                    }),
                    "thought trigger must auto-hide when model has empty thought_levels"
                );
                assert!(panel.session_controls().thought_levels.is_empty());

                let codex_btn = find_button_with_label(panel.model_menu_box(), "gpt-5.3-codex")
                    .expect("gpt-5.3-codex menu item");
                codex_btn.emit_clicked();
                assert!(pump_until(3000, || {
                    panel.model_label_text() == "gpt-5.3-codex"
                        && panel.thought_button().is_visible()
                }));

                let xhigh_btn = find_button_with_label(panel.thought_menu_box(), "xhigh")
                    .expect("xhigh menu item");
                xhigh_btn.emit_clicked();
                assert!(pump_until(3000, || panel.thought_label_text() == "xhigh"));

                // 3. + 附加上下文菜单与芯片去重 + 发送消息，校验 turn/start 携带 effort=xhigh 及运行中切换模型报 TurnBusy 不毁会话。
                assert!(panel.attach_button().is_visible());
                panel.add_note_button().emit_clicked();
                panel.add_note_button().emit_clicked(); // 去重
                assert_eq!(panel.context_chips().len(), 1);
                panel.add_selection_button().emit_clicked();
                assert_eq!(panel.context_chips().len(), 1);

                codex_peer.drain_outbound();
                assert!(panel.submit_prompt_text("Check effort and turn busy".into()));
                let turn_req = codex_peer.expect_call("turn/start");
                assert_eq!(turn_req["params"]["effort"], json!("xhigh"));
                codex_peer.codex_ack_turn(&turn_req, "t-a2");
                assert!(pump_until(3000, || {
                    panel.phase() == PanelSessionPhase::Running
                }));

                // 轮次运行中尝试切换模型 -> 温和错误横幅（TurnBusy），不中断当前轮次。
                panel.request_set_model("o4-mini".into());
                assert!(pump_until(3000, || {
                    panel.error_banner_visible()
                        && panel.last_error().as_deref() == Some(tr(Key::AgentErrTurnBusy))
                }));
                codex_peer.codex_text("t-a2", "i-1", "Turn stayed intact.");
                codex_peer.codex_finish("t-a2", "completed");
                assert!(pump_until(3000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel
                            .assistant_cards_snapshot()
                            .first()
                            .is_some_and(|(t, _)| t == "Turn stayed intact.")
                }));

                // 4. 窄栏自适应断点：<= 300px 权限收为盾牌图标，<= 250px 模型+思考合并为单入口。
                panel.apply_composer_breakpoints_for_test(360);
                assert!(panel.perm_label().is_visible());
                assert!(panel.model_button().is_visible());
                assert!(panel.thought_button().is_visible());
                assert!(!panel.combined_mt_button().is_visible());

                panel.apply_composer_breakpoints_for_test(280);
                assert!(!panel.perm_label().is_visible());
                assert!(panel.perm_button().is_visible());
                assert!(panel.model_button().is_visible());
                assert!(panel.thought_button().is_visible());
                assert!(!panel.combined_mt_button().is_visible());

                let (ask_btn, auto_btn, ro_btn) = panel.perm_menu_buttons();
                auto_btn.emit_clicked();
                assert!(pump_until(3000, || panel.selected_permission_mode()
                    == PermissionMode::AutoApprove));
                assert_eq!(
                    panel.selected_permission_mode(),
                    PermissionMode::AutoApprove
                );
                ro_btn.emit_clicked();
                assert!(pump_until(3000, || panel.phase() == PanelSessionPhase::Ready));
                assert_eq!(panel.selected_permission_mode(), PermissionMode::ReadOnly);
                ask_btn.emit_clicked();
                assert!(pump_until(3000, || panel.phase()
                    == PanelSessionPhase::Ready
                    && panel.thought_label_text() == "xhigh"));
                assert_eq!(
                    panel.selected_permission_mode(),
                    PermissionMode::Interactive
                );

                panel.apply_composer_breakpoints_for_test(236);
                assert!(!panel.model_button().is_visible());
                assert!(!panel.thought_button().is_visible());
                assert!(panel.combined_mt_button().is_visible());
                assert_eq!(panel.combined_mt_label_text(), "gpt-5.3-codex · xhigh");
                let combined_items = collect_button_labels(panel.combined_mt_menu_box());
                assert!(combined_items.contains(&"gpt-5.3-codex".to_string()));
                assert!(combined_items.contains(&"xhigh".to_string()));

                // 5. 切 ACP 配置档并验证 ACP 原名档位（Low/Medium/High/Max）与实测侧栏缩放无 Gtk-WARNING。
                panel.set_auto_preconnect_enabled(false);
                panel.new_session();
                panel.set_auto_preconnect_enabled(true);
                panel.profile_combo().set_selected(1);
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel.combined_mt_label_text() == "Claude Opus 4.6 · High"
                }));
                win.inner.apply_sidebar_widths(220.0, 236.0);
                pump_ms(150);
                assert!(panel.combined_mt_button().is_visible());
                win.inner.apply_sidebar_widths(220.0, 380.0);
                pump_ms(150);
                assert!(panel.model_button().is_visible());
                assert!(panel.thought_button().is_visible());
                assert_eq!(
                    collect_button_labels(panel.thought_menu_box()),
                    vec!["Low", "Medium", "High", "Max"]
                );

                guard.assert_zero_warnings("l29b_a2");
                close_window_zero_leaks(win);
            });
        },
    );
}

// ── A3：Codex 网络错误本地化（零凭据/URL 泄漏）与内联「重试连接」（零死循环自动重试） ──

#[test]
fn l29b_a3_codex_network_error_localization_and_inline_retry() {
    run_on_gtk_test_thread(
        "l29b_a3_codex_network_error_localization_and_inline_retry",
        || {
            run_app("org.hortus.test.L29bA3", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).unwrap();
                std::fs::write(vault_dir.join("Doc.md"), "# Doc\n").unwrap();

                let (bad_t, _bad_peer) = make_mock(MockSpec::Codex {
                    thread_id: "codex-bad".into(),
                    initial_model: "gpt-5.3-codex".into(),
                    initial_effort: Some("high".into()),
                    models_payload: sample_codex_models_payload(),
                    fail_init: true,
                });
                let (good_t1, good_peer1) = make_mock(MockSpec::Codex {
                    thread_id: "codex-good-1".into(),
                    initial_model: "gpt-5.3-codex".into(),
                    initial_effort: Some("high".into()),
                    models_payload: sample_codex_models_payload(),
                    fail_init: false,
                });
                let (good_t2, _good_peer2) = make_mock(MockSpec::Codex {
                    thread_id: "codex-good-1".into(),
                    initial_model: "gpt-5.3-codex".into(),
                    initial_effort: Some("high".into()),
                    models_payload: sample_codex_models_payload(),
                    fail_init: false,
                });
                let factory = ScriptedRuntimeFactory::new([bad_t, good_t1, good_t2]);

                let (_core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![codex_profile("codex-net", "Codex")],
                    "codex-net",
                    true,
                    Some(factory.clone()),
                    BTreeMap::new(),
                );
                let panel = &win.inner.panels().agent_panel;
                win.inner.activate_static_tool(StaticToolKind::Agent);

                // 1. 预连接失败展示错误横幅与「重试连接」按钮，且绝不自动死循环重试。
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Failed
                        && panel.error_banner_visible()
                        && panel.retry_connection_button().is_visible()
                }));
                pump_ms(350);
                assert_eq!(
                    factory.spawn_count(),
                    1,
                    "failed preconnect must NEVER trigger automatic retry loop"
                );

                // 2. 点击「重试连接」主动发起一次重连，清横幅并成功达 Ready。
                panel.retry_connection_button().emit_clicked();
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && !panel.error_banner_visible()
                        && factory.spawn_count() == 2
                }));

                // 3. 模拟 Codex 轮次中远端返回带代理凭据/URL 的网络错误通知：
                // 横幅必须本地化引导且零凭据/URL 泄漏，同时展示内联「重试连接」。
                good_peer1.drain_outbound();
                assert!(panel.submit_prompt_text("Test codex network error".into()));
                let turn_req = good_peer1.expect_call("turn/start");
                good_peer1.codex_ack_turn(&turn_req, "codex-net-t1");
                assert!(pump_until(3000, || {
                    panel.phase() == PanelSessionPhase::Running
                }));
                good_peer1.send(json!({
                    "method": "error",
                    "params": {
                        "threadId": "codex-good-1",
                        "turnId": "codex-net-t1",
                        "willRetry": false,
                        "error": {
                            "message": "HTTP connection failed via http://alice:secretpass@127.0.0.1:7890",
                            "codexErrorInfo": "httpConnectionFailed"
                        }
                    }
                }));
                good_peer1.codex_finish("codex-net-t1", "failed");
                assert!(pump_until(3000, || {
                    panel.error_banner_visible()
                        && panel.retry_connection_button().is_visible()
                        && panel.phase() == PanelSessionPhase::Ready
                }));
                let err_text = panel.last_error().unwrap_or_default();
                assert_eq!(err_text, tr(Key::AgentErrCodexNetwork));
                assert!(!err_text.contains("secretpass"));
                assert!(!err_text.contains("alice"));
                assert!(!err_text.contains("7890"));

                // 点击内联「重试连接」再次干净建链。
                panel.retry_connection_button().emit_clicked();
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && !panel.error_banner_visible()
                        && factory.spawn_count() == 3
                }));

                close_window_zero_leaks(win);
            });
        },
    );
}

// ── A4：历史会话原位恢复（0 快照增殖）、严格 profile_id 匹配、双层回放、自动吸底与串行持久化 ──

#[test]
fn l29b_a4_in_place_history_resume_dual_replay_serial_persistence_and_autoscroll() {
    run_on_gtk_test_thread(
        "l29b_a4_in_place_history_resume_dual_replay_serial_persistence_and_autoscroll",
        || {
            run_app("org.hortus.test.L29bA4", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).unwrap();
                std::fs::write(vault_dir.join("Plan.md"), "# Plan\nDetails here.\n").unwrap();

                let (omp_t1, omp_peer1) = make_mock(MockSpec::Acp {
                    session_id: "omp-session-01".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let factory = ScriptedRuntimeFactory::new([omp_t1]);

                let (core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![
                        acp_profile("agy", "Antigravity CLI", "agy-bin"),
                        acp_profile("omp", "OMP", "omp-bin"),
                        codex_profile("codex-1", "Codex"),
                    ],
                    "omp",
                    false,
                    Some(factory.clone()),
                    BTreeMap::new(),
                );
                win.inner.apply_sidebar_widths(220.0, 380.0);
                win.inner.activate_static_tool(StaticToolKind::Agent);
                let panel = &win.inner.panels().agent_panel;
                let vault_str = vault_dir.to_string_lossy().into_owned();

                // 1. 用 omp 完成一轮长对话（含思考+工具+多段回复），触发本地 transcript.json 落盘。
                assert!(panel.submit_prompt_text("Summarize Plan.md architecture".into()));
                let p1 = omp_peer1.expect_call("session/prompt");
                omp_peer1.acp_thought("Checking Plan.md headings.");
                omp_peer1.acp_tool("tc-1", "Read Plan.md", "read", "completed", "ok");
                let long_reply = (1..=26)
                    .map(|i| {
                        format!(
                            "### Section {i}\n\nParagraph {i} with structured markdown details.\n"
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                omp_peer1.acp_text(&long_reply);
                omp_peer1.acp_finish(&p1, "claude-opus-4-6", 200, 180);
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel
                            .assistant_cards()
                            .first()
                            .is_some_and(|c| c.is_rich_rendered())
                }));
                panel.flush_persistence_for_test();

                // 2. 历史弹层消费 list_agent_sessions_detail，展示标题 + OMP 配置档标签。
                panel.history_popover().reload();
                assert!(pump_until(3000, || {
                    panel.history_popover().records().len() == 1
                }));
                let detail = panel.history_popover().records()[0].clone();
                assert_eq!(detail.profile_id.as_deref(), Some("omp"));
                assert_eq!(
                    detail.title.as_deref(),
                    Some("Summarize Plan.md architecture")
                );
                assert!(detail.has_transcript);
                let pop_labels = collect_button_labels(panel.history_popover().list_box());
                assert!(
                    pop_labels
                        .iter()
                        .any(|l| l == "Summarize Plan.md architecture")
                );
                assert!(pop_labels.iter().any(|l| l == "OMP"));

                // 3. 切当前配置档为同属 acp 的 agy，再恢复 omp 会话 -> 必须严格命中 omp，绝不串到 agy！
                panel.profile_combo().set_selected(0);
                assert_eq!(panel.selected_profile_id().as_deref(), Some("agy"));

                let (omp_res1, _omp_res_peer1) = make_mock(MockSpec::Acp {
                    session_id: "omp-session-01".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let (omp_res2, _omp_res_peer2) = make_mock(MockSpec::Acp {
                    session_id: "omp-session-01".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                factory.push_transport(omp_res1);
                factory.push_transport(omp_res2);

                // 第 1 次原位恢复（第一层：本地 transcript.json 立即回放 + 滚动区自动吸底）。
                panel.resume_session(detail.clone());
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel.user_card_texts() == vec!["Summarize Plan.md architecture"]
                        && panel.trace_groups().len() == 1
                        && panel
                            .assistant_cards()
                            .first()
                            .is_some_and(|c| c.is_rich_rendered())
                }));
                assert_eq!(panel.selected_profile_id().as_deref(), Some("omp"));
                let cfgs = factory.captured_configs();
                assert_eq!(
                    cfgs.last().unwrap().command,
                    std::path::PathBuf::from("omp-bin"),
                    "resuming omp session must strictly launch omp profile, never agy"
                );
                assert!(
                    pump_until(2000, || {
                        let adj = panel.scroll_widget().vadjustment();
                        adj.upper() > adj.page_size()
                            && adj.value() + adj.page_size() >= adj.upper() - 28.0
                    }),
                    "restored long conversation must auto-scroll to bottom"
                );

                // 第 2 次连续原位恢复：总会话/快照数必须严格保持为 1（0 增殖）。
                panel.resume_session(detail.clone());
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready && factory.spawn_count() == 3
                }));
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    1,
                    "2 consecutive in-place resumes must produce 0 snapshot proliferation"
                );

                // 4. 第二层兜底回放：先离开当前会话，再破坏磁盘 transcript.json，改走 ACP session/load replay 并回写本地。
                panel.new_session();
                panel.flush_persistence_for_test();
                let transcript_path = data_dir
                    .join("agent-sessions")
                    .join(&detail.base.id)
                    .join("transcript.json");
                std::fs::write(&transcript_path, "{corrupted-json").unwrap();

                let (omp_replay_t, _omp_replay_peer) = make_mock(MockSpec::Acp {
                    session_id: "omp-session-01".into(),
                    config_options: sample_acp_config_options(),
                    replay_updates: vec![
                        json!({
                            "sessionUpdate": "user_message_chunk",
                            "content": { "type": "text", "text": "Replayed prompt from ACP" }
                        }),
                        json!({
                            "sessionUpdate": "agent_thought_chunk",
                            "content": { "type": "text", "text": "Replayed thought" }
                        }),
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Replayed answer from ACP." }
                        }),
                    ],
                    fail_init: false,
                });
                factory.push_transport(omp_replay_t);
                panel.resume_session(detail.clone());
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel.user_card_texts() == vec!["Replayed prompt from ACP"]
                        && panel
                            .assistant_cards_snapshot()
                            .first()
                            .is_some_and(|(t, _)| t == "Replayed answer from ACP.")
                }));
                panel.flush_persistence_for_test();
                let written_back = core
                    .load_agent_transcript(detail.base.id.clone())
                    .unwrap()
                    .expect("ACP replay must write back local transcript.json");
                assert!(parse_transcript(&written_back).is_some());
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    1
                );

                // 5. 原 profile_id 被删除后尝试恢复：明确报错并中止，绝不静默用 agy 拉起。
                let spawns_before = factory.spawn_count();
                panel.set_profiles(
                    vec![
                        acp_profile("agy", "Antigravity CLI", "agy-bin"),
                        codex_profile("codex-1", "Codex"),
                    ],
                    Some("agy".into()),
                );
                panel.resume_session(detail.clone());
                assert!(panel.error_banner_visible());
                assert_eq!(
                    panel.last_error().as_deref(),
                    Some(tr(Key::AgentErrProfileMissing))
                );
                assert_eq!(
                    factory.spawn_count(),
                    spawns_before,
                    "missing profile_id must abort without spawning another engine"
                );

                // 6. 无效快照阻断，显式准备有效会话 + 高频多轮立刻切换会话串行持久化压力测试。
                let (codex_stress_t, codex_stress_peer) = make_mock(MockSpec::Codex {
                    thread_id: "codex-stress-1".into(),
                    initial_model: "gpt-5.3-codex".into(),
                    initial_effort: Some("high".into()),
                    models_payload: sample_codex_models_payload(),
                    fail_init: false,
                });
                factory.push_transport(codex_stress_t);
                let invalid_codex = AgentSessionDetailInfo {
                    base: AgentSessionInfo {
                        id: "missing-snap-local".into(),
                        vault: vault_str.clone(),
                        state: "failed".into(),
                        snapshot_path: String::new(),
                        created_at_ms: 1_700_000_000_000,
                        started_at_ms: None,
                        ended_at_ms: None,
                        entries: 0,
                        bytes: 0,
                        method: "copy".into(),
                        error: None,
                        usable: false,
                        snapshot_at_ms: 1_700_000_000_000,
                        exit_code: None,
                    },
                    adapter: Some("codex".into()),
                    external_session_id: Some("codex-stress-1".into()),
                    profile_id: None,
                    title: None,
                    updated_at_ms: None,
                    has_transcript: false,
                };
                panel.resume_session(invalid_codex);
                assert_eq!(
                    panel.last_error().as_deref(),
                    Some(tr(Key::AgentErrResumeUnavailable))
                );
                assert_eq!(factory.spawn_count(), spawns_before);
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .unwrap()
                        .len(),
                    1
                );
                let valid = core.begin_agent_session(vault_str.clone()).unwrap();
                let detail = core
                    .bind_agent_session_meta(
                        valid.id,
                        "codex".into(),
                        "codex-stress-1".into(),
                        Some("codex-1".into()),
                        None,
                    )
                    .unwrap();
                panel.resume_session(detail);
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && core
                            .list_agent_sessions_full(Some(vault_str.clone()))
                            .unwrap()
                            .len()
                            == 2
                }));

                // 连续 4 轮快速对话后立即新建会话，校验最终回复 100% 落盘且状态推进至 exited。
                codex_stress_peer.drain_outbound();
                for turn in 1..=4u32 {
                    assert!(panel.submit_prompt_text(format!("Stress turn {turn}")));
                    let req = codex_stress_peer.expect_call("turn/start");
                    let tid = format!("st-{turn}");
                    codex_stress_peer.codex_ack_turn(&req, &tid);
                    codex_stress_peer.codex_text(
                        &tid,
                        &format!("i-{turn}"),
                        &format!("Final stress reply #{turn}"),
                    );
                    codex_stress_peer.codex_finish(&tid, "completed");
                    assert!(pump_until(3000, || {
                        panel.phase() == PanelSessionPhase::Ready
                            && panel
                                .assistant_cards_snapshot()
                                .last()
                                .is_some_and(|(t, _)| t == &format!("Final stress reply #{turn}"))
                    }));
                }
                panel.new_session();
                panel.flush_persistence_for_test();

                let stress_detail = core
                    .list_agent_sessions_detail(Some(vault_str))
                    .unwrap()
                    .into_iter()
                    .find(|d| d.external_session_id.as_deref() == Some("codex-stress-1"))
                    .expect("stress session detail");
                assert_eq!(stress_detail.base.state, "exited");
                let raw_stress = core
                    .load_agent_transcript(stress_detail.base.id)
                    .unwrap()
                    .expect("stress transcript persisted");
                assert!(
                    raw_stress.contains("Final stress reply #4"),
                    "rapid switch must never lose the final assistant reply"
                );

                close_window_zero_leaks(win);
            });
        },
    );
}

// ── A5：与 L29a 关闭防误关闸门及 Esc 兼容验证 ──

#[test]
fn l29b_a5_l29a_guard_and_escape_compatibility() {
    run_on_gtk_test_thread("l29b_a5_l29a_guard_and_escape_compatibility", || {
        run_app("org.hortus.test.L29bA5", |app| {
            let tmp = tempfile::tempdir().unwrap();
            let cfg_dir = tmp.path().join("cfg");
            let data_dir = tmp.path().join("data");
            let vault_dir = tmp.path().join("vault");
            std::fs::create_dir_all(&vault_dir).unwrap();
            std::fs::write(vault_dir.join("Note.md"), "# Note\n").unwrap();

            let (t1, peer1) = make_mock(MockSpec::Acp {
                session_id: "acp-a5".into(),
                config_options: sample_acp_config_options(),
                replay_updates: Vec::new(),
                fail_init: false,
            });
            let factory = ScriptedRuntimeFactory::new([t1]);

            let (_core, win) = open_window_with_vault(
                app,
                &cfg_dir,
                &data_dir,
                &vault_dir,
                vec![acp_profile("acp-a5", "ACP", "acp-bin")],
                "acp-a5",
                false,
                Some(factory),
                BTreeMap::new(),
            );
            win.inner.activate_static_tool(StaticToolKind::Agent);
            let panel = &win.inner.panels().agent_panel;

            // 1. 纯 Preconnecting 阶段：非活跃任务，不触发 Esc 中止，不触发防误关弹窗。
            panel.set_phase_for_test(PanelSessionPhase::Preconnecting);
            assert!(!panel.has_active_turn());
            assert!(!panel.can_cancel_with_escape());
            assert_eq!(
                panel.handle_input_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                glib::Propagation::Proceed
            );
            let summary_pre = win.inner.active_tasks_summary();
            assert_eq!(summary_pre.active_agents, 0);
            assert!(summary_pre.is_empty());

            // 2. 真实 Running 轮次：触发防误关检测，且无修饰 Esc 精准中止当前轮次。
            panel.set_phase_for_test(PanelSessionPhase::Idle);
            assert!(panel.submit_prompt_text("Active turn for A5".into()));
            let prompt_req = peer1.expect_call("session/prompt");
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Running
            }));
            assert!(panel.has_active_turn());
            assert!(panel.can_cancel_with_escape());
            assert_eq!(win.inner.active_tasks_summary().active_agents, 1);

            assert_eq!(
                panel.handle_input_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            assert_eq!(panel.phase(), PanelSessionPhase::Cancelling);
            let cancel_req = peer1.expect_call("session/cancel");
            assert_eq!(cancel_req["params"]["sessionId"], "acp-a5");
            peer1.reply_ok(&prompt_req, json!({ "stopReason": "cancelled" }));
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Ready
            }));
            assert_eq!(win.inner.active_tasks_summary().active_agents, 0);

            close_window_zero_leaks(win);
        });
    });
}

// ── A6：使用公开 fixtures/demo-vault 在 Xvfb 中采集 4 张视觉证据图 ──

#[cfg(feature = "automation")]
fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[cfg(feature = "automation")]
fn mean_luminance_and_variance(rgba: &[u8]) -> (f64, f64) {
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut n = 0usize;
    for px in rgba.chunks_exact(4).step_by(4) {
        let luma =
            0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]);
        sum += luma;
        sum_sq += luma * luma;
        n += 1;
    }
    let mean = sum / (n.max(1) as f64);
    let var = (sum_sq / (n.max(1) as f64) - mean * mean).max(0.0);
    (mean, var)
}

#[cfg(feature = "automation")]
#[test]
fn l29b_a6_capture_public_demo_visual_evidence() {
    run_on_gtk_test_thread("l29b_a6_capture_public_demo_visual_evidence", || {
        run_app("org.hortus.test.L29bA6", |app| {
            let guard = GtkLogGuard::install();
            apply_color_scheme(ColorSchemeChoice::Light);

            let tmp = tempfile::tempdir().unwrap();
            let demo_src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join("fixtures/demo-vault");
            assert!(
                demo_src.is_dir(),
                "public fixtures/demo-vault must exist at {}",
                demo_src.display()
            );
            let demo_vault = tmp.path().join("demo-vault");
            copy_dir_recursive(&demo_src, &demo_vault);

            let out_dir = std::env::var("HORTUS_L29B_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let (codex_t1, codex_peer1) = make_mock(MockSpec::Codex {
                thread_id: "demo-codex-1".into(),
                initial_model: "gpt-5.3-codex".into(),
                initial_effort: Some("high".into()),
                models_payload: sample_codex_models_payload(),
                fail_init: false,
            });
            let (codex_t2, codex_peer2) = make_mock(MockSpec::Codex {
                thread_id: "demo-codex-narrow".into(),
                initial_model: "gpt-5.3-codex".into(),
                initial_effort: Some("high".into()),
                models_payload: sample_codex_models_payload(),
                fail_init: false,
            });
            let factory = ScriptedRuntimeFactory::new([codex_t1, codex_t2]);

            let (_core, win) = open_window_with_vault(
                app,
                &tmp.path().join("cfg"),
                &tmp.path().join("data"),
                &demo_vault,
                vec![
                    codex_profile("codex-demo", "Codex"),
                    acp_profile("acp-demo", "ACP Assistant", "demo-acp"),
                ],
                "codex-demo",
                true,
                Some(factory),
                BTreeMap::new(),
            );
            win.inner.window.set_default_size(1400, 960);
            win.inner.apply_sidebar_widths(220.0, 380.0);
            win.inner.set_region_revealed(PanelRegion::Right, true);
            win.inner.activate_static_tool(StaticToolKind::Agent);
            win.inner.open_note_at("Start here.md", None);
            assert!(pump_until(4000, || {
                win.inner
                    .state
                    .borrow()
                    .tabs
                    .get("Start here.md")
                    .is_some_and(|t| t.source_loaded)
            }));

            let panel = &win.inner.panels().agent_panel;
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel.model_label_text() == "gpt-5.3-codex"
                    && panel.thought_label_text() == "high"
            }));

            // 发送一轮带上下文芯片的公开示例对话，展示完整底栏（无框模型 + 原名思考档位 + [+][询问][发送]）。
            panel.add_note_button().emit_clicked();
            codex_peer1.drain_outbound();
            assert!(panel.submit_prompt_text("总结 Start here.md 的结构与核心阅读路径。".into()));
            let req1 = codex_peer1.expect_call("turn/start");
            codex_peer1.codex_ack_turn(&req1, "demo-t1");
            codex_peer1.codex_thought("demo-t1", "th-1", "梳理 Start here.md 的目录与双向链接。");
            codex_peer1.send(json!({
                "method": "item/started",
                "params": {
                    "threadId": "demo-codex-1",
                    "turnId": "demo-t1",
                    "item": {
                        "id": "tool-1",
                        "type": "commandExecution",
                        "command": "Read Start here.md",
                        "status": "inProgress"
                    }
                }
            }));
            codex_peer1.send(json!({
                "method": "item/completed",
                "params": {
                    "threadId": "demo-codex-1",
                    "turnId": "demo-t1",
                    "item": {
                        "id": "tool-1",
                        "type": "commandExecution",
                        "command": "Read Start here.md",
                        "status": "completed",
                        "aggregatedOutput": "Read 24 lines from Start here.md"
                    }
                }
            }));
            let rich_reply = concat!(
                "已梳理 `Start here.md` 的示例知识库结构：\n\n",
                "- **快速上手**：先浏览 [[Markdown field guide]] 了解排版与引用语法。\n",
                "- **学习地图**：按主题查看 `Learning/` 下的学习索引。\n",
                "- **项目工作流**：参考 `Project/` 内的计划与交付节奏。\n\n",
                "| 目录 | 用途 |\n",
                "| --- | --- |\n",
                "| `Learning/` | 学习主题与笔记索引 |\n",
                "| `Project/` | 项目流程与任务追踪 |\n"
            );
            codex_peer1.codex_text("demo-t1", "msg-1", rich_reply);
            codex_peer1.codex_finish("demo-t1", "completed");

            assert!(pump_until(5000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
            }));
            panel.add_note_button().emit_clicked();
            pump_ms(260);

            // 图 1：浅色完整面板
            let p1 = out_dir.join("01-agent-panel-light.png");
            let (w1, h1, rgba1) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p1))
                    .expect("capture 01-agent-panel-light.png");
            let (luma1, var1) = mean_luminance_and_variance(&rgba1);
            assert!(w1 >= 1000 && h1 >= 700 && var1 > 60.0);

            // 图 2：深色完整面板
            apply_color_scheme(ColorSchemeChoice::Dark);
            pump_ms(300);
            let p2 = out_dir.join("02-agent-panel-dark.png");
            let (w2, h2, rgba2) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p2))
                    .expect("capture 02-agent-panel-dark.png");
            let (luma2, var2) = mean_luminance_and_variance(&rgba2);
            assert!(w2 >= 1000 && h2 >= 700 && var2 > 40.0);
            assert!(
                luma1 - luma2 > 50.0,
                "light luma ({luma1:.1}) must be brighter than dark ({luma2:.1})"
            );

            // 图 3：深色窄栏（236px <= 250px）+ 合并模型/思考入口 + 纯盾牌图标 + 极简审批条
            panel.new_session();
            assert!(pump_until(4000, || {
                panel.phase() == PanelSessionPhase::Ready
                    && panel.model_label_text() == "gpt-5.3-codex"
            }));
            win.inner.apply_sidebar_widths(220.0, 236.0);
            pump_ms(220);
            assert!(panel.combined_mt_button().is_visible());
            assert!(!panel.perm_label().is_visible());

            codex_peer2.drain_outbound();
            assert!(panel.submit_prompt_text("更新 Markdown field guide.md 的示例清单。".into()));
            let req2 = codex_peer2.expect_call("turn/start");
            codex_peer2.codex_ack_turn(&req2, "demo-t2");
            codex_peer2.codex_thought("demo-t2", "th-2", "定位示例小节准备更新。");
            codex_peer2.send(json!({
                "id": "demo-appr-narrow",
                "method": "item/commandExecution/requestApproval",
                "params": {
                    "threadId": "demo-codex-narrow",
                    "turnId": "demo-t2",
                    "itemId": "i-appr",
                    "reason": "更新 Markdown field guide.md"
                }
            }));
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::AwaitingApproval
                    && panel.approval_cards().len() == 1
            }));
            pump_ms(260);
            let p3 = out_dir.join("03-agent-panel-narrow-approval-dark.png");
            let (w3, h3, rgba3) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p3))
                    .expect("capture 03-agent-panel-narrow-approval-dark.png");
            let (_luma3, var3) = mean_luminance_and_variance(&rgba3);
            assert!(w3 >= 1000 && h3 >= 700 && var3 > 40.0);

            // 拒绝示例审批让轮次结束，切回浅色宽栏捕获图 4（Codex 网络错误横幅 + 内联「重试连接」）。
            panel.approval_cards()[0].trigger_option(1);
            let _ = codex_peer2.next_outbound(3000);
            codex_peer2.codex_finish("demo-t2", "completed");
            assert!(pump_until(3000, || panel.phase() == PanelSessionPhase::Ready));

            apply_color_scheme(ColorSchemeChoice::Light);
            win.inner.apply_sidebar_widths(220.0, 380.0);
            pump_ms(220);
            codex_peer2.drain_outbound();
            assert!(panel.submit_prompt_text("检查 Start here.md 外部链接状态。".into()));
            let req_err = codex_peer2.expect_call("turn/start");
            codex_peer2.codex_ack_turn(&req_err, "demo-t3-net");
            assert!(pump_until(3000, || {
                panel.phase() == PanelSessionPhase::Running
            }));
            codex_peer2.send(json!({
                "method": "error",
                "params": {
                    "threadId": "demo-codex-narrow",
                    "turnId": "demo-t3-net",
                    "willRetry": false,
                    "error": {
                        "message": "HTTP connection failed",
                        "codexErrorInfo": "httpConnectionFailed"
                    }
                }
            }));
            codex_peer2.codex_finish("demo-t3-net", "failed");
            assert!(pump_until(3000, || {
                panel.error_banner_visible()
                    && panel.retry_connection_button().is_visible()
                    && panel.phase() == PanelSessionPhase::Ready
            }));
            pump_ms(260);
            let p4 = out_dir.join("04-agent-panel-error-retry-light.png");
            let (w4, h4, rgba4) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p4))
                    .expect("capture 04-agent-panel-error-retry-light.png");
            let (_luma4, var4) = mean_luminance_and_variance(&rgba4);
            assert!(w4 >= 1000 && h4 >= 700 && var4 > 60.0);

            for p in [&p1, &p2, &p3, &p4] {
                let meta = std::fs::metadata(p).expect("screenshot exists");
                assert!(
                    meta.len() > 10_000,
                    "screenshot {} too small ({} bytes)",
                    p.display(),
                    meta.len()
                );
            }

            guard.assert_zero_warnings("l29b_a6");
            apply_color_scheme(ColorSchemeChoice::Light);
            close_window_zero_leaks(win);
        });
    });
}

// ── L29b v2：120 模型大列表限高滚动、搜索过滤、同名提供方消歧、按需重建与零泄漏 ──

fn sample_omp_120_config_options() -> Value {
    let mut options = Vec::with_capacity(120);
    // 4 组跨提供方同名模型（模拟真实 OMP 120 模型分布：commandcode 112 + deepseek 4 + google-ai-ultra 4）
    options.push(json!({
        "value": "commandcode/deepseek-reasoner",
        "name": "DeepSeek Reasoner"
    }));
    options.push(json!({
        "value": "commandcode/gemini-2.5-pro",
        "name": "Gemini 2.5 Pro"
    }));
    options.push(json!({
        "value": "commandcode/claude-sonnet-4",
        "name": "Claude Sonnet 4"
    }));
    options.push(json!({
        "value": "commandcode/qwen3-coder",
        "name": "Qwen3 Coder"
    }));
    options.push(json!({
        "value": "commandcode/enterprise-ultra-long-reasoning-model-preview-20261218-extended",
        "name": "Enterprise Ultra Long Reasoning Model Preview 20261218 Extended Edition"
    }));
    for idx in 1..=107u32 {
        options.push(json!({
            "value": format!("commandcode/model-{idx:03}"),
            "name": format!("CommandCode Model {idx:03}")
        }));
    }
    options.push(json!({
        "value": "deepseek/deepseek-reasoner",
        "name": "DeepSeek Reasoner"
    }));
    options.push(json!({
        "value": "deepseek/deepseek-chat",
        "name": "DeepSeek Chat"
    }));
    options.push(json!({
        "value": "deepseek/deepseek-v3-2",
        "name": "DeepSeek V3.2"
    }));
    options.push(json!({
        "value": "deepseek/deepseek-coder",
        "name": "DeepSeek Coder"
    }));
    options.push(json!({
        "value": "google-ai-ultra/gemini-2.5-pro",
        "name": "Gemini 2.5 Pro"
    }));
    options.push(json!({
        "value": "google-ai-ultra/claude-sonnet-4",
        "name": "Claude Sonnet 4"
    }));
    options.push(json!({
        "value": "google-ai-ultra/qwen3-coder",
        "name": "Qwen3 Coder"
    }));
    options.push(json!({
        "value": "google-ai-ultra/gemini-2.5-flash",
        "name": "Gemini 2.5 Flash"
    }));
    assert_eq!(options.len(), 120);

    json!([
        {
            "id": "model",
            "category": "model",
            "currentValue": "commandcode/model-085",
            "options": options
        },
        {
            "id": "thinking",
            "category": "thought_level",
            "currentValue": "medium",
            "options": [
                { "value": "off", "name": "off" },
                { "value": "minimal", "name": "minimal" },
                { "value": "low", "name": "low" },
                { "value": "medium", "name": "medium" },
                { "value": "high", "name": "high" }
            ]
        }
    ])
}

fn sample_short_3_model_config_options() -> Value {
    json!([
        {
            "id": "model",
            "category": "model",
            "currentValue": "openai/alpha",
            "options": [
                { "value": "openai/alpha", "name": "Alpha" },
                { "value": "anthropic/alpha", "name": "Alpha" },
                { "value": "openai/beta", "name": "Beta" }
            ]
        },
        {
            "id": "thinking",
            "category": "thought_level",
            "currentValue": "Medium",
            "options": [
                { "value": "Low", "name": "Low" },
                { "value": "Medium", "name": "Medium" },
                { "value": "High", "name": "High" }
            ]
        }
    ])
}

fn direct_buttons(container: &gtk4::Box) -> Vec<gtk4::Button> {
    let mut out = Vec::new();
    let mut child = container.first_child();
    while let Some(widget) = child {
        if let Some(btn) = widget.downcast_ref::<gtk4::Button>() {
            out.push(btn.clone());
        }
        child = widget.next_sibling();
    }
    out
}

fn visible_direct_buttons(container: &gtk4::Box) -> Vec<gtk4::Button> {
    direct_buttons(container)
        .into_iter()
        .filter(|b| b.is_visible())
        .collect()
}

fn find_provider_tag_text(btn: &gtk4::Button) -> Option<String> {
    fn walk(widget: &gtk4::Widget) -> Option<String> {
        if let Some(lbl) = widget.downcast_ref::<gtk4::Label>()
            && lbl.has_css_class("hortus-agent-popover-tag")
        {
            return Some(lbl.text().to_string());
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            if let Some(found) = walk(&c) {
                return Some(found);
            }
            child = c.next_sibling();
        }
        None
    }
    walk(btn.upcast_ref())
}

fn has_visible_empty_hint(container: &gtk4::Box) -> bool {
    let mut child = container.first_child();
    while let Some(widget) = child {
        if let Some(lbl) = widget.downcast_ref::<gtk4::Label>()
            && lbl.has_css_class("hortus-agent-popover-empty")
            && lbl.is_visible()
        {
            return true;
        }
        child = widget.next_sibling();
    }
    false
}

#[test]
fn l29b_v2_large_model_list_popover_bounded_scrollable_searchable_and_disambiguated() {
    run_on_gtk_test_thread(
        "l29b_v2_large_model_list_popover_bounded_scrollable_searchable_and_disambiguated",
        || {
            run_app("org.hortus.test.L29bV2LargeModels", |app| {
                let guard = GtkLogGuard::install();
                let tmp = tempfile::tempdir().unwrap();
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).unwrap();
                std::fs::write(vault_dir.join("Note.md"), "# Note\nOMP popover test\n").unwrap();

                let (omp_t, omp_peer) = make_mock(MockSpec::Acp {
                    session_id: "omp-120-sess".into(),
                    config_options: sample_omp_120_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let (short_t, _short_peer) = make_mock(MockSpec::Acp {
                    session_id: "short-3-sess".into(),
                    config_options: sample_short_3_model_config_options(),
                    replay_updates: Vec::new(),
                    fail_init: false,
                });
                let factory = ScriptedRuntimeFactory::new([omp_t, short_t]);

                let (_core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![
                        acp_profile("omp", "OMP", "omp-bin"),
                        acp_profile("short-acp", "Short ACP", "short-bin"),
                    ],
                    "omp",
                    true,
                    Some(factory),
                    BTreeMap::new(),
                );
                win.inner.apply_sidebar_widths(220.0, 380.0);
                win.inner.activate_static_tool(StaticToolKind::Agent);
                let panel = &win.inner.panels().agent_panel;

                assert!(
                    pump_until(4000, || {
                        panel.phase() == PanelSessionPhase::Ready
                            && panel.session_controls().models.len() == 120
                            && panel.session_controls().thought_levels.len() == 5
                    }),
                    "OMP mock must populate 120 models and 5 thought levels"
                );
                assert_eq!(panel.model_label_text(), "CommandCode Model 085");
                assert_eq!(panel.thought_label_text(), "medium");

                // 1. 滚动限高与宽度受控：120 个模型下 model_popover 与 combined_mt_popover
                //    的 min_height / nat_height 均严格 <= 420，且 popup() 后可见且 0 Gtk-WARNING。
                assert_eq!(panel.model_scroll().max_content_height(), 320);
                assert_eq!(panel.model_scroll().max_content_width(), 320);
                assert_eq!(panel.thought_scroll().max_content_height(), 320);
                assert_eq!(panel.thought_scroll().max_content_width(), 320);
                assert_eq!(panel.combined_mt_scroll().max_content_height(), 320);
                assert_eq!(panel.combined_mt_scroll().max_content_width(), 320);

                let (t_min_h, t_nat_h, _, _) = panel
                    .thought_popover()
                    .measure(gtk4::Orientation::Vertical, -1);
                assert!(
                    t_min_h <= 420 && t_nat_h <= 420,
                    "thought_popover height must be bounded (got min={t_min_h}, nat={t_nat_h})"
                );
                panel.thought_popover().popup();
                pump_ms(40);
                assert!(panel.thought_popover().is_visible());
                panel.thought_popover().popdown();
                pump_ms(30);

                let (m_min_h, m_nat_h, _, _) = panel
                    .model_popover()
                    .measure(gtk4::Orientation::Vertical, -1);
                assert!(
                    m_min_h <= 420 && m_nat_h <= 420,
                    "120-model model_popover height must be strictly <= 420 (got min={m_min_h}, nat={m_nat_h})"
                );
                let (m_min_w, m_nat_w, _, _) = panel
                    .model_popover()
                    .measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    m_min_w <= 420 && m_nat_w <= 420,
                    "120-model model_popover width must be bounded (got min={m_min_w}, nat={m_nat_w})"
                );

                panel.model_popover().popup();
                assert!(
                    pump_until(2000, || {
                        let adj = panel.model_scroll().vadjustment();
                        panel.model_popover().is_visible()
                            && adj.upper() > adj.page_size()
                            && adj.value() > 0.0
                    }),
                    "120-model popover must be scrollable and auto-scroll selected model #85 into view"
                );
                assert!(panel.has_visible_popover());
                assert!(
                    panel.model_search_entry().is_visible(),
                    "120-model list must show model search entry"
                );
                assert_eq!(visible_direct_buttons(panel.model_menu_box()).len(), 120);

                // 2. 同名模型提供方消歧标签与完整 model_id tooltip 校验。
                let all_model_btns = direct_buttons(panel.model_menu_box());
                assert_eq!(all_model_btns.len(), 120);
                let cmd_ds = all_model_btns
                    .iter()
                    .find(|b| b.tooltip_text().as_deref() == Some("commandcode/deepseek-reasoner"))
                    .expect("commandcode/deepseek-reasoner button with full-id tooltip");
                let ds_ds = all_model_btns
                    .iter()
                    .find(|b| b.tooltip_text().as_deref() == Some("deepseek/deepseek-reasoner"))
                    .expect("deepseek/deepseek-reasoner button with full-id tooltip");
                let unique_flash = all_model_btns
                    .iter()
                    .find(|b| {
                        b.tooltip_text().as_deref() == Some("google-ai-ultra/gemini-2.5-flash")
                    })
                    .expect("unique model button with full-id tooltip");
                assert_eq!(
                    find_provider_tag_text(cmd_ds).as_deref(),
                    Some("commandcode"),
                    "duplicate model name must display first provider segment tag"
                );
                assert_eq!(
                    find_provider_tag_text(ds_ds).as_deref(),
                    Some("deepseek"),
                    "duplicate model name must display distinct provider tag"
                );
                assert_eq!(
                    find_provider_tag_text(unique_flash),
                    None,
                    "unique model name must not display redundant provider tag"
                );

                // 3. 搜索框实时过滤（按提供方前缀 / 按模型名，不区分大小写）、空匹配提示、清空恢复 120 项、
                //    connect_show 清空旧搜索词，以及在搜索框内按 Esc 不中止运行中轮次且正常关闭弹层。
                panel.model_search_entry().set_text("GOOGLE-AI-ULTRA");
                assert_eq!(
                    panel.model_scroll().vadjustment().value(),
                    0.0,
                    "filtering must reset scroll position to top"
                );
                let ultra_visible = visible_direct_buttons(panel.model_menu_box());
                assert_eq!(
                    ultra_visible.len(),
                    4,
                    "provider prefix filter must match exactly 4 google-ai-ultra models"
                );
                assert!(ultra_visible.iter().all(|b| {
                    b.tooltip_text()
                        .as_deref()
                        .is_some_and(|id| id.starts_with("google-ai-ultra/"))
                }));
                assert!(!has_visible_empty_hint(panel.model_menu_box()));

                panel.model_search_entry().set_text("deepseek reasoner");
                let reasoner_visible = visible_direct_buttons(panel.model_menu_box());
                assert_eq!(
                    reasoner_visible.len(),
                    2,
                    "display name filter must match both DeepSeek Reasoner models"
                );

                panel.model_search_entry().set_text("no-such-model-xyz");
                assert_eq!(visible_direct_buttons(panel.model_menu_box()).len(), 0);
                assert!(
                    has_visible_empty_hint(panel.model_menu_box()),
                    "unmatched query must display restrained empty hint row"
                );

                panel.model_search_entry().set_text("");
                assert_eq!(visible_direct_buttons(panel.model_menu_box()).len(), 120);
                assert!(!has_visible_empty_hint(panel.model_menu_box()));

                // 验证 connect_show 自动清空旧搜索词
                panel.model_search_entry().set_text("deepseek");
                assert_eq!(visible_direct_buttons(panel.model_menu_box()).len(), 5);
                panel.model_popover().popdown();
                pump_ms(40);
                panel.model_popover().popup();
                pump_ms(80);
                assert_eq!(panel.model_search_entry().text().as_str(), "");
                assert_eq!(visible_direct_buttons(panel.model_menu_box()).len(), 120);

                // 验证搜索框内按 Esc：Running 态不中止 Agent 轮次，stop-search 正常关闭弹层。
                panel.set_phase_for_test(PanelSessionPhase::Running);
                assert!(!panel.model_button().is_sensitive());
                // GTK 会收起被禁用的下拉。模拟已经打开的搜索弹层仍在处理最后一个按键。
                panel.model_button().set_sensitive(true);
                panel.model_popover().popup();
                panel.model_search_entry().grab_focus();
                pump_ms(40);
                assert!(panel.has_visible_popover());
                assert_eq!(
                    win.inner
                        .handle_agent_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(
                    panel.handle_input_escape_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                    glib::Propagation::Proceed
                );
                assert_eq!(panel.phase(), PanelSessionPhase::Running);
                panel
                    .model_search_entry()
                    .emit_by_name::<()>("stop-search", &[]);
                pump_ms(40);
                assert!(!panel.model_popover().is_visible());
                assert_eq!(panel.phase(), PanelSessionPhase::Running);
                panel.set_phase_for_test(PanelSessionPhase::Ready);

                // 4. 窄栏 combined_mt_popover 同样限高 <= 420，popup 可见，且搜索仅过滤模型不影响思考强度区。
                panel.apply_composer_breakpoints_for_test(236);
                assert!(panel.combined_mt_button().is_visible());
                let (c_min_h, c_nat_h, _, _) = panel
                    .combined_mt_popover()
                    .measure(gtk4::Orientation::Vertical, -1);
                assert!(
                    c_min_h <= 420 && c_nat_h <= 420,
                    "120-model combined_mt_popover height must be strictly <= 420 (got min={c_min_h}, nat={c_nat_h})"
                );
                panel.combined_mt_popover().popup();
                pump_ms(100);
                assert!(panel.combined_mt_popover().is_visible());
                assert!(panel.combined_mt_search_entry().is_visible());
                assert_eq!(
                    visible_direct_buttons(panel.combined_mt_menu_box()).len(),
                    120 + 5
                );
                panel.combined_mt_search_entry().set_text("google-ai-ultra");
                // 4 个匹配模型 + 5 个思考强度按钮均保持可见
                assert_eq!(
                    visible_direct_buttons(panel.combined_mt_menu_box()).len(),
                    4 + 5
                );
                let visible_combined_labels: Vec<String> =
                    visible_direct_buttons(panel.combined_mt_menu_box())
                        .iter()
                        .flat_map(|b| {
                            let mut labels = Vec::new();
                            collect_labels_recursive(b.upcast_ref(), &mut labels);
                            labels
                        })
                        .collect();
                for level in ["off", "minimal", "low", "medium", "high"] {
                    assert!(
                        visible_combined_labels.iter().any(|l| l == level),
                        "thought level {level} must remain visible during model filtering"
                    );
                }
                panel.combined_mt_popover().popdown();
                pump_ms(40);
                panel.apply_composer_breakpoints_for_test(380);

                // 5. 相同 SessionControls 下重复 sync_phase_ui() 不销毁重建弹层按钮。
                let model_btns_before = direct_buttons(panel.model_menu_box());
                let thought_btns_before = direct_buttons(panel.thought_menu_box());
                let combined_btns_before = direct_buttons(panel.combined_mt_menu_box());
                panel.sync_phase_ui_for_test();
                panel.set_phase_for_test(PanelSessionPhase::Running);
                panel.set_phase_for_test(PanelSessionPhase::Ready);
                panel.sync_phase_ui_for_test();
                assert_eq!(
                    direct_buttons(panel.model_menu_box()),
                    model_btns_before,
                    "unchanged SessionControls must not rebuild model_menu_box buttons"
                );
                assert_eq!(
                    direct_buttons(panel.thought_menu_box()),
                    thought_btns_before,
                    "unchanged SessionControls must not rebuild thought_menu_box buttons"
                );
                assert_eq!(
                    direct_buttons(panel.combined_mt_menu_box()),
                    combined_btns_before,
                    "unchanged SessionControls must not rebuild combined_mt_menu_box buttons"
                );

                // 6. 点击过滤后模型触发 set_model(exact_id) 并级联更新思考强度。
                omp_peer.drain_outbound();
                panel.model_popover().popup();
                pump_ms(60);
                panel
                    .model_search_entry()
                    .set_text("deepseek/deepseek-reasoner");
                let filtered = visible_direct_buttons(panel.model_menu_box());
                assert_eq!(filtered.len(), 1);
                assert_eq!(
                    filtered[0].tooltip_text().as_deref(),
                    Some("deepseek/deepseek-reasoner")
                );
                filtered[0].emit_clicked();
                let set_cfg = omp_peer.expect_call("session/set_config_option");
                assert_eq!(set_cfg["params"]["configId"], json!("model"));
                assert_eq!(
                    set_cfg["params"]["value"],
                    json!("deepseek/deepseek-reasoner")
                );
                assert!(
                    pump_until(3000, || {
                        panel.session_controls().current_model_id.as_deref()
                            == Some("deepseek/deepseek-reasoner")
                            && panel.thought_label_text() == "high"
                            && panel.session_controls().thought_levels.len() == 3
                    }),
                    "clicking filtered model must update current_model_id and cascade thought levels"
                );
                assert_eq!(panel.model_label_text(), "DeepSeek Reasoner");
                assert_eq!(
                    collect_button_labels(panel.thought_menu_box()),
                    vec!["low", "medium", "high"]
                );

                // 7. 切至短列表（3 项）配置档：搜索框自动隐藏、紧凑贴合内容、同名模型仍展示提供方标签。
                panel.profile_combo().set_selected(1);
                assert!(
                    pump_until(4000, || {
                        panel.phase() == PanelSessionPhase::Ready
                            && panel.session_controls().models.len() == 3
                    }),
                    "switching to 3-model profile must update session_controls"
                );
                assert!(
                    !panel.model_search_entry().is_visible(),
                    "short model list (< 10) must auto-hide model search entry"
                );
                assert!(
                    !panel.combined_mt_search_entry().is_visible(),
                    "short model list (< 10) must auto-hide combined search entry"
                );
                let (_s_min_h, s_nat_h, _, _) = panel
                    .model_popover()
                    .measure(gtk4::Orientation::Vertical, -1);
                assert!(
                    s_nat_h <= 240,
                    "3-model popover should remain compact (got nat_h={s_nat_h})"
                );
                let short_btns = direct_buttons(panel.model_menu_box());
                assert_eq!(short_btns.len(), 3);
                let alpha_openai = short_btns
                    .iter()
                    .find(|b| b.tooltip_text().as_deref() == Some("openai/alpha"))
                    .expect("openai/alpha button");
                let alpha_anthropic = short_btns
                    .iter()
                    .find(|b| b.tooltip_text().as_deref() == Some("anthropic/alpha"))
                    .expect("anthropic/alpha button");
                let beta_openai = short_btns
                    .iter()
                    .find(|b| b.tooltip_text().as_deref() == Some("openai/beta"))
                    .expect("openai/beta button");
                assert_eq!(
                    find_provider_tag_text(alpha_openai).as_deref(),
                    Some("openai")
                );
                assert_eq!(
                    find_provider_tag_text(alpha_anthropic).as_deref(),
                    Some("anthropic")
                );
                assert_eq!(find_provider_tag_text(beta_openai), None);

                guard.assert_zero_warnings("l29b_v2_large_model_list_popover");
                close_window_zero_leaks(win);
            });
        },
    );
}
