// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L27a 离线确定性 Mock 集成回归测试（覆盖 A2 窗口入口与单文件禁用、A4 快照硬闸门、
//! A5 流式卡片/历史绑定/改动面板与标签刷新联动、A6 原生权限审批卡片、A7 取消追问与历史恢复、
//! A8 切库/关窗零线程残留与零引用环）。

use crate::agent::protocol_bridge::RuntimeFactory;
use crate::agent::session_controller::{PanelSessionPhase, live_agent_session_threads};
use crate::agent::transcript::live_agent_persistence_threads;
use crate::core::{CliOptions, PanelRegion, StaticToolKind};
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{
    Adapter, AgentRuntime, ApprovalDisposition, ExitOutcome, McpServer, PermissionMode,
    ProxyPolicy, RuntimeResult, SessionConfig, Timeouts, Transport, TransportEvent,
};
use hortus_config::{AgentProfile, AgentProxyConfig, EditableConfigInput};
use hortus_ffi::WorkspaceCore;
use hortus_history::SessionState as HistorySessionState;
use hortus_vault::note::resolve_standalone_path;
use libadwaita as adw;
use libadwaita::prelude::AdwDialogExt;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(5);

#[derive(Clone)]
enum MockHandshake {
    Acp {
        session_id: String,
        model_id: String,
        resumed_model: String,
    },
    Codex {
        thread_id: String,
        model_id: String,
    },
}

struct MockTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Sender<Value>,
    shutdown_count: Arc<AtomicUsize>,
    handshake: MockHandshake,
}

struct MockPeer {
    inbound: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Receiver<Value>,
    shutdown_count: Arc<AtomicUsize>,
    session_id: String,
}

fn line_bytes(value: Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&value).expect("serialize frame");
    bytes.push(b'\n');
    bytes
}

fn make_mock(handshake: MockHandshake) -> (MockTransport, MockPeer) {
    let (inject, inbound) = mpsc::channel();
    let (outbound, output) = mpsc::channel();
    let shutdown_count = Arc::new(AtomicUsize::new(0));
    let session_id = match &handshake {
        MockHandshake::Acp { session_id, .. } => session_id.clone(),
        MockHandshake::Codex { thread_id, .. } => thread_id.clone(),
    };
    (
        MockTransport {
            inbound,
            inject: inject.clone(),
            outbound,
            shutdown_count: Arc::clone(&shutdown_count),
            handshake,
        },
        MockPeer {
            inbound: inject,
            outbound: output,
            shutdown_count,
            session_id,
        },
    )
}

impl Transport for MockTransport {
    fn send(&mut self, line: Vec<u8>) -> RuntimeResult<()> {
        let frame: Value = serde_json::from_slice(&line).expect("valid json frame");
        let method = frame["method"].as_str().unwrap_or_default();
        if matches!(self.handshake, MockHandshake::Codex { .. }) && method == "model/list" {
            return Ok(());
        }
        let _ = self.outbound.send(frame.clone());
        let reply = match (&self.handshake, method) {
            (MockHandshake::Acp { .. }, "initialize") => Some(json!({
                "result": {
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "loadSession": true,
                        "sessionCapabilities": { "resume": {}, "close": {} },
                        "mcpCapabilities": { "http": false }
                    }
                }
            })),
            (
                MockHandshake::Acp {
                    session_id,
                    model_id,
                    ..
                },
                "session/new",
            ) => Some(json!({
                "result": {
                    "sessionId": session_id,
                    "models": { "currentModelId": model_id }
                }
            })),
            (MockHandshake::Acp { resumed_model, .. }, "session/load" | "session/resume") => {
                Some(json!({
                    "result": {
                        "configOptions": [{
                            "category": "model",
                            "currentValue": resumed_model,
                            "name": "Model"
                        }]
                    }
                }))
            }
            (MockHandshake::Acp { .. }, "session/close") => Some(json!({ "result": {} })),
            (MockHandshake::Codex { .. }, "initialize") => {
                Some(json!({ "result": { "platformFamily": "unix" } }))
            }
            (
                MockHandshake::Codex {
                    thread_id,
                    model_id,
                },
                "thread/start" | "thread/resume",
            ) => Some(json!({
                "result": {
                    "thread": { "id": thread_id },
                    "model": model_id
                }
            })),
            _ => None,
        };
        if let Some(mut reply) = reply {
            reply["id"] = frame["id"].clone();
            if matches!(self.handshake, MockHandshake::Acp { .. }) {
                reply["jsonrpc"] = json!("2.0");
            }
            let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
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
        self.shutdown_count.fetch_add(1, Ordering::Release);
        Ok(ExitOutcome {
            code: Some(0),
            group_reaped: true,
            ..ExitOutcome::default()
        })
    }
}

impl MockPeer {
    fn frame(&self, value: Value) {
        self.inbound
            .send(TransportEvent::Bytes(line_bytes(value)))
            .expect("inject frame");
    }

    fn call_while_pumping(&self, method: &str) -> Value {
        let deadline = Instant::now() + WAIT;
        let ctx = glib::MainContext::default();
        while Instant::now() < deadline {
            while ctx.pending() {
                ctx.iteration(false);
            }
            if let Ok(frame) = self.outbound.try_recv() {
                assert_eq!(
                    frame["method"], method,
                    "expected outbound method {method}, got {frame}"
                );
                return frame;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for outbound method {method}");
    }

    fn next_frame_while_pumping(&self) -> Value {
        let deadline = Instant::now() + WAIT;
        let ctx = glib::MainContext::default();
        while Instant::now() < deadline {
            while ctx.pending() {
                ctx.iteration(false);
            }
            if let Ok(frame) = self.outbound.try_recv() {
                return frame;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for outbound frame");
    }

    fn acp_update(&self, update: Value) {
        self.frame(json!({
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

    fn acp_approval(&self, id: Value, item: &str, title: &str) {
        self.frame(json!({
            "jsonrpc": "2.0",
            "method": "session/request_permission",
            "id": id,
            "params": {
                "sessionId": self.session_id,
                "toolCall": { "toolCallId": item, "title": title },
                "options": [
                    { "optionId": "approve-example", "kind": "allow_once", "name": "Allow" },
                    { "optionId": "deny-example", "kind": "reject_once", "name": "Deny" }
                ]
            }
        }));
    }

    fn acp_finish(
        &self,
        prompt: &Value,
        reason: &str,
        model_id: Option<&str>,
        usage: Option<Value>,
    ) {
        let mut result = json!({ "stopReason": reason });
        if let Some(m) = model_id {
            result["modelId"] = json!(m);
        }
        if let Some(u) = usage {
            result["usage"] = u;
        }
        self.frame(json!({
            "jsonrpc": "2.0",
            "id": prompt["id"],
            "result": result
        }));
    }

    fn codex_ack(&self, prompt: &Value, turn_id: &str) {
        self.frame(json!({
            "id": prompt["id"],
            "result": { "turn": { "id": turn_id, "status": "inProgress" } }
        }));
    }

    fn codex_text(&self, turn_id: &str, item_id: &str, delta: &str) {
        self.frame(json!({
            "method": "item/agentMessage/delta",
            "params": {
                "threadId": self.session_id,
                "turnId": turn_id,
                "itemId": item_id,
                "delta": delta
            }
        }));
    }

    fn codex_finish(&self, turn_id: &str, status: &str) {
        self.frame(json!({
            "method": "turn/completed",
            "params": {
                "threadId": self.session_id,
                "turn": { "id": turn_id, "status": status }
            }
        }));
    }

    fn shutdown_count(&self) -> usize {
        self.shutdown_count.load(Ordering::Acquire)
    }
}

struct ScriptedRuntimeFactory {
    transports: Arc<Mutex<VecDeque<MockTransport>>>,
    build_count: Arc<AtomicUsize>,
    spawn_count: Arc<AtomicUsize>,
    captured_configs: Arc<Mutex<Vec<SessionConfig>>>,
}

impl ScriptedRuntimeFactory {
    fn new(transports: impl IntoIterator<Item = MockTransport>) -> Arc<Self> {
        Arc::new(Self {
            transports: Arc::new(Mutex::new(transports.into_iter().collect())),
            build_count: Arc::new(AtomicUsize::new(0)),
            spawn_count: Arc::new(AtomicUsize::new(0)),
            captured_configs: Arc::new(Mutex::new(Vec::new())),
        })
    }

    fn push_transport(&self, transport: MockTransport) {
        self.transports.lock().unwrap().push_back(transport);
    }

    fn build_count(&self) -> usize {
        self.build_count.load(Ordering::Acquire)
    }

    fn spawn_count(&self) -> usize {
        self.spawn_count.load(Ordering::Acquire)
    }

    fn captured_configs(&self) -> Vec<SessionConfig> {
        self.captured_configs.lock().unwrap().clone()
    }
}

impl RuntimeFactory for ScriptedRuntimeFactory {
    fn build(&self) -> AgentRuntime {
        self.build_count.fetch_add(1, Ordering::Release);
        let transports = Arc::clone(&self.transports);
        let spawns = Arc::clone(&self.spawn_count);
        let captured = Arc::clone(&self.captured_configs);
        AgentRuntime::with_transport_factory(move |cfg: &SessionConfig| {
            spawns.fetch_add(1, Ordering::Release);
            captured.lock().unwrap().push(cfg.clone());
            let mock = transports
                .lock()
                .unwrap()
                .pop_front()
                .expect("expected scripted mock transport");
            Ok(Box::new(mock) as Box<dyn Transport>)
        })
    }
}

fn acp_profile(id: &str, name: &str) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: "agy".into(),
        args: vec!["acp".into(), "--stdio".into()],
        adapter: Some("acp".into()),
        home_mode: Some("native".into()),
        env: BTreeMap::from([("CUSTOM_FLAG".into(), "yes".into())]),
        env_unset: vec!["UNSET_ME".into()],
        proxy: Some(AgentProxyConfig {
            mode: "force_direct".into(),
            url: None,
            profile: None,
        }),
    }
}

fn codex_profile(id: &str, name: &str) -> AgentProfile {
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

fn configure_profiles(core: &Arc<WorkspaceCore>, profiles: Vec<AgentProfile>, default_id: &str) {
    let full = core.editable_config_full().expect("editable_config_full");
    let input = EditableConfigInput {
        settings: full.settings,
        agent_command: full.agent_command,
        agent_args: full.agent_args,
    };
    core.save_editable_config_full(input, profiles, Some(default_id.into()), Some(full.digest))
        .expect("save_editable_config_full");
}

fn collect_label_texts(widget: &gtk4::Widget, out: &mut Vec<String>) {
    if let Some(lbl) = widget.downcast_ref::<gtk4::Label>() {
        let t = lbl.text().to_string();
        if !t.is_empty() {
            out.push(t);
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        collect_label_texts(&c, out);
        child = c.next_sibling();
    }
}

fn run_app_test(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: std::rc::Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let panic_cb = std::rc::Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(app);
        }));
        if let Err(payload) = res {
            for win in app.windows() {
                win.close();
            }
            let _ = pump_until(3000, || {
                live_agent_session_threads() == 0 && live_agent_persistence_threads() == 0
            });
            *panic_cb.borrow_mut() = Some(payload);
        }
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn open_window_with_vault(
    app: &adw::Application,
    cfg_dir: &Path,
    data_dir: &Path,
    vault_dir: &Path,
    profiles: Vec<AgentProfile>,
    default_id: &str,
) -> (Arc<WorkspaceCore>, HortusWindow) {
    let core = WorkspaceCore::in_directories_with_data(
        cfg_dir.to_string_lossy().into_owned(),
        data_dir.join("cache").to_string_lossy().into_owned(),
        data_dir.to_string_lossy().into_owned(),
    )
    .expect("workspace core");
    configure_profiles(&core, profiles, default_id);
    let services = AppServices::init_for_test(Arc::clone(&core));
    let win = HortusWindow::new_with_services(
        app,
        CliOptions {
            width: Some(1120),
            height: Some(740),
            ..CliOptions::default()
        },
        Some(services),
    );
    win.present();
    win.inner
        .panels()
        .agent_panel
        .set_auto_preconnect_enabled(false);
    win.inner.open_vault_path(vault_dir.to_path_buf());
    assert!(
        pump_until(4000, || {
            win.inner.state.borrow().scan_complete
                && win.inner.panels().agent_panel.visible_stack_page() == "chat"
        }),
        "vault scan and agent panel initialization should converge"
    );
    (core, win)
}

#[test]
fn l27a_a2_window_agent_panel_entry_legacy_layout_and_standalone_disabled() {
    run_on_gtk_test_thread(
        "l27a_a2_window_agent_panel_entry_legacy_layout_and_standalone_disabled",
        || {
            run_app_test("org.hortus.test.L27aA2", |app| {
                // 1. 单文件轻量编辑模式下必须禁用 win.open-agent-panel 且不显示 Agent 面板。
                let tmp = tempfile::tempdir().expect("tempdir");
                let standalone_file = tmp.path().join("single.md");
                std::fs::write(&standalone_file, "# Single Note\n").expect("write single");
                let target = resolve_standalone_path(&standalone_file).expect("target");
                let core_s = WorkspaceCore::in_directories_with_data(
                    tmp.path().join("cfg-s").to_string_lossy().into_owned(),
                    tmp.path().join("cache-s").to_string_lossy().into_owned(),
                    tmp.path().join("data-s").to_string_lossy().into_owned(),
                )
                .expect("core standalone");
                let services_s = AppServices::init_for_test(core_s);
                let standalone_win = HortusWindow::new_standalone(
                    app,
                    target,
                    CliOptions::default(),
                    Some(services_s),
                );
                let weak_s = standalone_win.downgrade();
                standalone_win.present();
                pump_ms(80);
                let open_agent_act = standalone_win
                    .inner
                    .window
                    .lookup_action("open-agent-panel")
                    .expect("open-agent-panel action registered");
                assert!(
                    !open_agent_act.is_enabled(),
                    "standalone mode must disable win.open-agent-panel"
                );
                gio::prelude::ActionGroupExt::activate_action(
                    &standalone_win.inner.window,
                    "open-agent-panel",
                    None,
                );
                pump_ms(40);
                assert!(
                    !standalone_win.inner.right_split.shows_sidebar(),
                    "standalone mode must not open right sidebar for Agent"
                );
                standalone_win.inner.teardown();
                standalone_win.inner.window.destroy();
                drop(standalone_win);
                pump_ms(40);
                assert_eq!(weak_s.strong_count(), 0);

                // 2. 文件夹模式读取 1.4.0 遗留 layout.toml（不含 "agent"）后，触发 win.open-agent-panel 正常挂载并展开右侧栏。
                let cfg_dir = tmp.path().join("cfg-f");
                let data_dir = tmp.path().join("data-f");
                let vault_dir = tmp.path().join("vault-f");
                std::fs::create_dir_all(&cfg_dir).expect("cfg_dir");
                std::fs::create_dir_all(&vault_dir).expect("vault_dir");
                std::fs::write(vault_dir.join("hello.md"), "# Hello\n").expect("write note");
                let legacy_layout_toml = r#"[regions.left]
views = ["files", "search", "tags"]
active = "files"
visible = true
size = 260.0

[regions.right]
views = ["outline", "backlinks", "changes"]
active = "outline"
visible = false
size = 280.0

[regions.bottom]
views = []
visible = false
size = 200.0
"#;
                std::fs::write(cfg_dir.join("layout.toml"), legacy_layout_toml)
                    .expect("write legacy layout");

                let (_core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![acp_profile("acp-1", "Antigravity CLI")],
                    "acp-1",
                );
                let weak_f = win.downgrade();
                win.inner.right_split.set_show_sidebar(false);
                pump_ms(40);
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "open-agent-panel",
                    None,
                );
                assert!(
                    pump_until(2000, || {
                        win.inner.is_static_tool_visible(StaticToolKind::Agent)
                    }),
                    "win.open-agent-panel should recover/reveal Agent panel in right sidebar"
                );
                assert_eq!(
                    win.inner
                        .panels()
                        .tool_dock
                        .static_tool_region(StaticToolKind::Agent),
                    Some(PanelRegion::Right)
                );
                assert!(win.inner.right_split.shows_sidebar());

                win.inner.teardown();
                win.inner.window.destroy();
                drop(win);
                pump_ms(40);
                assert_eq!(weak_f.strong_count(), 0);
            });
        },
    );
}

#[test]
fn l27a_a4_snapshot_hard_gate_blocks_spawn_on_failure_and_cancel() {
    run_on_gtk_test_thread(
        "l27a_a4_snapshot_hard_gate_blocks_spawn_on_failure_and_cancel",
        || {
            run_app_test("org.hortus.test.L27aA4", |app| {
                let tmp = tempfile::tempdir().expect("tempdir");
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&data_dir).expect("data_dir");
                std::fs::create_dir_all(&vault_dir).expect("vault_dir");
                std::fs::write(vault_dir.join("doc.md"), "# Doc\n").expect("write doc");

                let (_core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![acp_profile("acp-1", "Antigravity CLI")],
                    "acp-1",
                );

                // 1. 使 HistoryStore 的 agent-sessions 路径变成普通文件，强制快照建目录失败。
                let blocker = data_dir.join("agent-sessions");
                std::fs::write(&blocker, b"not-a-directory").expect("write blocker");

                let factory = ScriptedRuntimeFactory::new([]);
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(factory.clone());

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Should fail before spawn".into())
                );
                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Failed
                    }),
                    "snapshot failure should transition panel to Failed"
                );
                assert_eq!(
                    factory.build_count(),
                    0,
                    "RuntimeFactory::build must never be called when snapshot fails"
                );
                assert_eq!(
                    factory.spawn_count(),
                    0,
                    "Transport spawn must never happen when snapshot fails"
                );
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .last_error()
                        .as_deref()
                        .is_some_and(|e| !e.is_empty()),
                    "panel must show localized snapshot failure banner"
                );
                assert!(
                    pump_until(2000, || live_agent_session_threads() == 0),
                    "actor thread should exit after snapshot failure"
                );

                // 2. 移除阻断后立刻在 Snapshotting 态调用 stop_or_cancel，面板应干净回到 Idle 且不留线程。
                std::fs::remove_file(&blocker).expect("remove blocker");
                win.inner.panels().agent_panel.new_session();
                let (mock_unused, _peer) = make_mock(MockHandshake::Acp {
                    session_id: "never-used".into(),
                    model_id: "m".into(),
                    resumed_model: "m".into(),
                });
                factory.push_transport(mock_unused);
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Cancel immediately".into())
                );
                win.inner.panels().agent_panel.stop_or_cancel();
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Idle
                );
                assert!(
                    pump_until(3000, || live_agent_session_threads() == 0),
                    "cancelled startup actor thread must exit cleanly"
                );

                win.inner.teardown();
                win.inner.window.destroy();
                drop(win);
                pump_ms(40);
            });
        },
    );
}

#[test]
fn l27a_a5_streaming_cards_history_binding_and_changes_panel_linkage() {
    run_on_gtk_test_thread(
        "l27a_a5_streaming_cards_history_binding_and_changes_panel_linkage",
        || {
            run_app_test("org.hortus.test.L27aA5", |app| {
                let tmp = tempfile::tempdir().expect("tempdir");
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).expect("vault_dir");
                let note_path = vault_dir.join("note.md");
                std::fs::write(&note_path, "# Initial\nOriginal body\n").expect("write note");

                let (core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![acp_profile("acp-1", "Antigravity CLI")],
                    "acp-1",
                );

                // 打开 note.md 标签页，用于验证轮次结束后自动刷新已打开笔记。
                win.inner.open_note_at("note.md", None);
                assert!(
                    pump_until(4000, || {
                        win.inner
                            .state
                            .borrow()
                            .tabs
                            .get("note.md")
                            .is_some_and(|t| t.source_loaded)
                    }),
                    "note.md should finish loading"
                );

                let fake_cli_dir = tmp.path().join("fake-cli");
                std::fs::create_dir_all(&fake_cli_dir).expect("fake_cli_dir");
                let fake_hortus = fake_cli_dir.join("hortus");
                std::fs::write(&fake_hortus, "#!/bin/sh\nexit 0\n").expect("write fake hortus");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&fake_hortus, std::fs::Permissions::from_mode(0o755))
                        .expect("chmod fake hortus");
                }
                win.inner
                    .panels()
                    .agent_panel
                    .set_hortus_cli_command_for_test(fake_hortus.to_string_lossy().into_owned());

                let (mock, peer) = make_mock(MockHandshake::Acp {
                    session_id: "acp-session-a5-1234".into(),
                    model_id: "confirmed-acp-v1".into(),
                    resumed_model: "confirmed-acp-v1".into(),
                });
                let factory = ScriptedRuntimeFactory::new([mock]);
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(factory.clone());

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Edit note.md please".into())
                );

                let _init = peer.call_while_pumping("initialize");
                let _new_sess = peer.call_while_pumping("session/new");
                let prompt = peer.call_while_pumping("session/prompt");

                // 校验 SessionConfig 桥接（含 cwd / PATH / hortus MCP / ForceDirect / env & env_unset）。
                let cfgs = factory.captured_configs();
                assert_eq!(cfgs.len(), 1);
                let cfg = &cfgs[0];
                assert_eq!(cfg.adapter, Adapter::Acp);
                assert_eq!(cfg.cwd, vault_dir);
                assert!(matches!(cfg.proxy, ProxyPolicy::ForceDirect));
                assert_eq!(
                    cfg.env.get(&OsString::from("CUSTOM_FLAG")),
                    Some(&Some(OsString::from("yes")))
                );
                assert_eq!(cfg.env.get(&OsString::from("UNSET_ME")), Some(&None));
                assert!(cfg.env.contains_key(&OsString::from("PATH")));
                assert_eq!(cfg.mcp.len(), 1);
                let McpServer::Stdio {
                    name,
                    command,
                    args,
                    ..
                } = &cfg.mcp[0];
                assert_eq!(name, "hortus");
                assert_eq!(command, &fake_hortus);
                assert!(command.is_absolute());
                assert_eq!(args[0], OsString::from("mcp"));
                assert_eq!(args[1], OsString::from("--vault"));
                assert_eq!(
                    args[2],
                    OsString::from(vault_dir.to_string_lossy().as_ref())
                );

                // 校验 HistoryStore 已绑定 adapter + external_session_id 且处于 running。
                let vault_str = vault_dir.to_string_lossy().into_owned();
                let sessions = core
                    .list_agent_sessions_full(Some(vault_str.clone()))
                    .expect("list sessions");
                assert_eq!(sessions.len(), 1);
                assert_eq!(sessions[0].adapter.as_deref(), Some("acp"));
                assert_eq!(
                    sessions[0].external_session_id.as_deref(),
                    Some("acp-session-a5-1234")
                );
                assert_eq!(sessions[0].state, HistorySessionState::Running);

                assert!(
                    pump_until(2000, || {
                        win.inner.panels().agent_panel.confirmed_model_text() == "confirmed-acp-v1"
                    }),
                    "panel statusbar should show confirmed model"
                );

                // 驱动流式思考 + 就地更新工具调用 + 磁盘改动 + 流式正文 + 轮次完成（带真实 usage）。
                peer.acp_thought("Checking ");
                peer.acp_thought("note.md");
                peer.acp_update(json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-1",
                    "kind": "edit",
                    "title": "Edit note.md",
                    "status": "in_progress"
                }));
                std::fs::write(&note_path, "# Initial\nUpdated by Agent\n")
                    .expect("agent edits note.md");
                peer.acp_update(json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "completed",
                    "rawOutput": {
                        "details": {
                            "toolCommands": [{
                                "inner": {
                                    "structuredContent": { "path": "note.md", "updated": true }
                                }
                            }]
                        }
                    }
                }));
                peer.acp_text("Done ");
                peer.acp_text("updating ");
                peer.acp_text("note.md.");
                peer.acp_finish(
                    &prompt,
                    "end_turn",
                    Some("confirmed-acp-v1"),
                    Some(json!({ "inputTokens": 120, "outputTokens": 45, "totalTokens": 165 })),
                );

                assert!(
                    pump_until(4000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win
                                .inner
                                .panels()
                                .agent_panel
                                .assistant_cards_snapshot()
                                .first()
                                .is_some_and(|(t, m)| {
                                    t == "Done updating note.md." && !m.is_empty()
                                })
                    }),
                    "turn should finish and render streaming cards + footer meta"
                );

                assert_eq!(
                    win.inner.panels().agent_panel.user_card_texts(),
                    vec!["Edit note.md please"]
                );

                let thoughts = win.inner.panels().agent_panel.thought_cards();
                assert_eq!(
                    thoughts.len(),
                    1,
                    "single ThoughtCard for contiguous thought"
                );
                assert!(
                    !thoughts[0].is_expanded(),
                    "ThoughtCard must default collapsed"
                );
                assert_eq!(thoughts[0].text(), "Checking note.md");
                thoughts[0].set_expanded(true);
                assert!(thoughts[0].is_expanded());

                let tools = win.inner.panels().agent_panel.tool_cards();
                assert_eq!(
                    tools.len(),
                    1,
                    "same (turn, item) ToolUpdated must update in-place"
                );
                assert_eq!(tools[0].title(), "Edit note.md");
                assert_eq!(tools[0].status(), "completed");
                assert!(
                    tools[0].output_text().contains("note.md"),
                    "ToolCard should display structuredContent: {}",
                    tools[0].output_text()
                );

                let assistants = win.inner.panels().agent_panel.assistant_cards_snapshot();
                assert_eq!(assistants.len(), 1);
                assert_eq!(assistants[0].0, "Done updating note.md.");
                assert!(
                    assistants[0].1.contains("confirmed-acp-v1")
                        && assistants[0].1.contains("120")
                        && assistants[0].1.contains("45"),
                    "footer meta should reflect real model & usage: {}",
                    assistants[0].1
                );

                // 验证 ChangesPanel 联动刷新并识别到 note.md 改动。
                assert!(
                    pump_until(4000, || {
                        let mut labels = Vec::new();
                        collect_label_texts(
                            win.inner.panels().changes_panel.root().upcast_ref(),
                            &mut labels,
                        );
                        labels.iter().any(|s| s.contains("note.md"))
                    }),
                    "ChangesPanel must refresh and show modified note.md"
                );

                // 验证已打开标签页已从磁盘自动刷新为 Agent 写入的新内容。
                assert!(
                    pump_until(4000, || {
                        let st = win.inner.state.borrow();
                        let Some(tab) = st.tabs.get("note.md") else {
                            return false;
                        };
                        let (s, e) = tab.edit_buffer.bounds();
                        tab.edit_buffer
                            .text(&s, &e, true)
                            .contains("Updated by Agent")
                    }),
                    "open tab for note.md must reload external agent write"
                );

                win.inner.teardown();
                win.inner.window.destroy();
                drop(win);
                assert!(
                    pump_until(3000, || live_agent_session_threads() == 0),
                    "agent session thread should exit after teardown"
                );
            });
        },
    );
}

#[test]
fn l27a_a6_native_approval_card_allow_and_deny_paths() {
    run_on_gtk_test_thread("l27a_a6_native_approval_card_allow_and_deny_paths", || {
        run_app_test("org.hortus.test.L27aA6", |app| {
            let tmp = tempfile::tempdir().expect("tempdir");
            let cfg_dir = tmp.path().join("cfg");
            let data_dir = tmp.path().join("data");
            let vault_dir = tmp.path().join("vault");
            std::fs::create_dir_all(&vault_dir).expect("vault_dir");
            std::fs::write(vault_dir.join("a.md"), "# A\n").expect("write a");

            let (_core, win) = open_window_with_vault(
                app,
                &cfg_dir,
                &data_dir,
                &vault_dir,
                vec![acp_profile("acp-1", "Antigravity CLI")],
                "acp-1",
            );

            let (mock, peer) = make_mock(MockHandshake::Acp {
                session_id: "acp-session-a6".into(),
                model_id: "m-a6".into(),
                resumed_model: "m-a6".into(),
            });
            let factory = ScriptedRuntimeFactory::new([mock]);
            win.inner.panels().agent_panel.set_runtime_factory(factory);
            win.inner
                .panels()
                .agent_panel
                .set_permission_mode_for_test(PermissionMode::Interactive);

            assert!(
                win.inner
                    .panels()
                    .agent_panel
                    .submit_prompt_text("Run privileged step".into())
            );
            peer.call_while_pumping("initialize");
            peer.call_while_pumping("session/new");
            let prompt = peer.call_while_pumping("session/prompt");

            // 1. 允许路径 + 防重复点击
            peer.acp_approval(json!("req-allow"), "tool-1", "Write note");
            assert!(
                pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::AwaitingApproval
                        && win.inner.panels().agent_panel.approval_cards().len() == 1
                }),
                "first approval card should render and pause session"
            );
            let card1 = win.inner.panels().agent_panel.approval_cards()[0].clone();
            assert_eq!(card1.button_labels(), vec!["Allow", "Deny"]);
            assert!(card1.any_button_sensitive());
            assert!(card1.actions_visible());

            card1.trigger_option(0);
            card1.trigger_option(1); // 重复点击必须被忽略
            assert!(
                !card1.any_button_sensitive(),
                "buttons must disable immediately on first click"
            );

            let resp1 = peer.next_frame_while_pumping();
            assert_eq!(
                resp1,
                json!({
                    "jsonrpc": "2.0",
                    "id": "req-allow",
                    "result": { "outcome": { "outcome": "selected", "optionId": "approve-example" } }
                })
            );
            assert!(
                pump_until(3000, || {
                    card1.disposition() == Some(ApprovalDisposition::Allowed)
                        && win.inner.panels().agent_panel.phase() == PanelSessionPhase::Running
                }),
                "first approval card should resolve to Allowed and return to Running"
            );
            assert!(
                !card1.actions_visible() && card1.is_resolved_compact(),
                "resolved approval card must immediately hide action buttons and switch to compact state"
            );

            // 2. 拒绝路径
            peer.acp_approval(json!("req-deny"), "tool-2", "Delete file");
            assert!(
                pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::AwaitingApproval
                        && win.inner.panels().agent_panel.approval_cards().len() == 2
                }),
                "second approval card should render"
            );
            let card2 = win.inner.panels().agent_panel.approval_cards()[1].clone();
            assert!(card2.actions_visible());
            card2.trigger_option(1);
            assert!(!card2.any_button_sensitive());

            let resp2 = peer.next_frame_while_pumping();
            assert_eq!(
                resp2,
                json!({
                    "jsonrpc": "2.0",
                    "id": "req-deny",
                    "result": { "outcome": { "outcome": "selected", "optionId": "deny-example" } }
                })
            );
            assert!(
                pump_until(3000, || {
                    card2.disposition() == Some(ApprovalDisposition::Denied)
                        && win.inner.panels().agent_panel.phase() == PanelSessionPhase::Running
                }),
                "second approval card should resolve to Denied"
            );
            assert!(
                !card2.actions_visible() && card2.is_resolved_compact(),
                "denied approval card must hide action buttons and switch to compact state"
            );

            peer.acp_text("Handled approvals.");
            peer.acp_finish(&prompt, "end_turn", None, None);
            assert!(
                pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                }),
                "turn should complete after approvals"
            );

            win.inner.teardown();
            win.inner.window.destroy();
            drop(win);
            assert!(pump_until(3000, || live_agent_session_threads() == 0));
        });
    });
}

#[test]
fn l27a_a7_cancel_followup_turn_and_history_resume_without_new_snapshot() {
    run_on_gtk_test_thread(
        "l27a_a7_cancel_followup_turn_and_history_resume_without_new_snapshot",
        || {
            run_app_test("org.hortus.test.L27aA7", |app| {
                let tmp = tempfile::tempdir().expect("tempdir");
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_dir = tmp.path().join("vault");
                std::fs::create_dir_all(&vault_dir).expect("vault_dir");
                std::fs::write(vault_dir.join("note.md"), "# Note\n").expect("write note");

                let (core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_dir,
                    vec![
                        acp_profile("acp-1", "Antigravity CLI"),
                        codex_profile("codex-1", "Codex"),
                    ],
                    "acp-1",
                );

                // 1. 首轮取消 + 同会话继续追问
                let (mock1, peer1) = make_mock(MockHandshake::Acp {
                    session_id: "acp-session-a7".into(),
                    model_id: "m-a7".into(),
                    resumed_model: "m-a7-resumed".into(),
                });
                let factory = ScriptedRuntimeFactory::new([mock1]);
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(factory.clone());

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Long running turn".into())
                );
                peer1.call_while_pumping("initialize");
                peer1.call_while_pumping("session/new");
                let prompt1 = peer1.call_while_pumping("session/prompt");

                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Running
                    }),
                    "panel should enter Running"
                );
                // 点击停止按钮触发取消
                win.inner
                    .panels()
                    .agent_panel
                    .send_stop_button()
                    .emit_clicked();
                assert_eq!(
                    win.inner.panels().agent_panel.phase(),
                    PanelSessionPhase::Cancelling
                );
                let cancel_frame = peer1.call_while_pumping("session/cancel");
                assert_eq!(cancel_frame["params"]["sessionId"], "acp-session-a7");

                peer1.acp_finish(&prompt1, "cancelled", None, None);
                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                    }),
                    "cancelled turn must settle back to Ready"
                );

                // 同会话继续发送下一轮追问
                win.inner
                    .panels()
                    .agent_panel
                    .input_view()
                    .buffer()
                    .set_text("Follow-up after cancel");
                win.inner.panels().agent_panel.submit_from_composer();
                let prompt2 = peer1.call_while_pumping("session/prompt");
                peer1.acp_text("Recovered cleanly.");
                peer1.acp_finish(&prompt2, "end_turn", None, None);
                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win
                                .inner
                                .panels()
                                .agent_panel
                                .assistant_cards_snapshot()
                                .iter()
                                .any(|(t, _)| t == "Recovered cleanly.")
                    }),
                    "follow-up turn after cancel should succeed"
                );

                // 2. 历史弹层加载当前库可恢复会话 -> 恢复必须先创建全新快照，再发 session/load 或 session/resume
                let vault_str = vault_dir.to_string_lossy().into_owned();
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault_str.clone()))
                        .expect("list")
                        .len(),
                    1
                );

                win.inner.panels().agent_panel.history_popover().reload();
                assert!(
                    pump_until(3000, || {
                        win.inner
                            .panels()
                            .agent_panel
                            .history_popover()
                            .records()
                            .iter()
                            .any(|r| r.external_session_id.as_deref() == Some("acp-session-a7"))
                    }),
                    "history popover must list recoverable session"
                );
                let rec = win
                    .inner
                    .panels()
                    .agent_panel
                    .history_popover()
                    .records()
                    .into_iter()
                    .find(|r| r.external_session_id.as_deref() == Some("acp-session-a7"))
                    .expect("recoverable record");

                let (mock2, peer2) = make_mock(MockHandshake::Acp {
                    session_id: "acp-session-a7".into(),
                    model_id: "m-a7".into(),
                    resumed_model: "m-a7-resumed".into(),
                });
                factory.push_transport(mock2);

                win.inner.panels().agent_panel.resume_session(rec);
                peer2.call_while_pumping("initialize");
                let resume_frame = peer2.next_frame_while_pumping();
                let resume_method = resume_frame["method"].as_str().unwrap_or_default();
                assert!(
                    matches!(resume_method, "session/load" | "session/resume"),
                    "expected session/load or session/resume, got {resume_frame}"
                );
                assert_eq!(resume_frame["params"]["sessionId"], "acp-session-a7");

                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win.inner.panels().agent_panel.confirmed_model_text()
                                == "m-a7-resumed"
                    }),
                    "resumed session should converge to Ready with resumed model"
                );
                assert!(
                    pump_until(3000, || peer1.shutdown_count() >= 1),
                    "old transport must shut down when resuming"
                );
                let all_sessions = core
                    .list_agent_sessions_full(Some(vault_str.clone()))
                    .expect("list sessions after resume");
                assert_eq!(
                    all_sessions.len(),
                    1,
                    "resuming a valid local session must reuse its snapshot in place (0 proliferation)"
                );

                // 3. 顺带验证 Codex 协议同样可在原生面板端到端建链与流式回复（拒绝无效快照后恢复有效快照）。
                let (codex_mock, codex_peer) = make_mock(MockHandshake::Codex {
                    thread_id: "codex-thread-a7".into(),
                    model_id: "codex-confirmed-v1".into(),
                });
                factory.push_transport(codex_mock);
                let codex_rec = hortus_ffi::AgentSessionDetailInfo {
                    base: hortus_ffi::AgentSessionInfo {
                        id: "dummy-local".into(),
                        vault: vault_str.clone(),
                        state: "exited".into(),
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
                        exit_code: Some(0),
                    },
                    adapter: Some("codex".into()),
                    external_session_id: Some("codex-thread-a7".into()),
                    profile_id: None,
                    title: None,
                    updated_at_ms: None,
                    has_transcript: false,
                };
                win.inner.panels().agent_panel.resume_session(codex_rec);
                assert!(win.inner.panels().agent_panel.error_banner_visible());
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
                        "codex-thread-a7".into(),
                        None,
                        None,
                    )
                    .unwrap();
                win.inner.panels().agent_panel.resume_session(detail);
                codex_peer.call_while_pumping("initialize");
                codex_peer.call_while_pumping("initialized");
                let thread_resume = codex_peer.call_while_pumping("thread/resume");
                assert_eq!(thread_resume["params"]["threadId"], "codex-thread-a7");
                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win.inner.panels().agent_panel.confirmed_model_text()
                                == "codex-confirmed-v1"
                    }),
                    "Codex session should converge to Ready"
                );
                let after_resume_sessions = core
                    .list_agent_sessions_full(Some(vault_str))
                    .expect("list sessions after valid resume");
                assert_eq!(
                    after_resume_sessions.len(),
                    2,
                    "valid resume must use the explicitly prepared snapshot"
                );
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Ping Codex".into())
                );
                let turn_start = codex_peer.call_while_pumping("turn/start");
                codex_peer.codex_ack(&turn_start, "ct-1");
                codex_peer.codex_text("ct-1", "item-1", "Pong from Codex");
                codex_peer.codex_finish("ct-1", "completed");
                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && win
                                .inner
                                .panels()
                                .agent_panel
                                .assistant_cards_snapshot()
                                .iter()
                                .any(|(t, _)| t == "Pong from Codex")
                    }),
                    "Codex streaming reply should render cleanly"
                );

                win.inner.teardown();
                win.inner.window.destroy();
                drop(win);
                assert!(pump_until(3000, || live_agent_session_threads() == 0));
            });
        },
    );
}

#[test]
fn l27a_a8_vault_switch_and_window_close_clean_threads_and_zero_cycles() {
    run_on_gtk_test_thread(
        "l27a_a8_vault_switch_and_window_close_clean_threads_and_zero_cycles",
        || {
            let weak_win_slot: std::rc::Rc<std::cell::RefCell<Option<std::rc::Weak<WindowInner>>>> =
                std::rc::Rc::new(std::cell::RefCell::new(None));
            let weak_panel_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let weak_win_cb = std::rc::Rc::clone(&weak_win_slot);
            let weak_panel_cb = std::rc::Rc::clone(&weak_panel_slot);

            let shutdown_a_slot = Arc::new(AtomicUsize::new(0));
            let shutdown_b_slot = Arc::new(AtomicUsize::new(0));
            let shutdown_a_cb = Arc::clone(&shutdown_a_slot);
            let shutdown_b_cb = Arc::clone(&shutdown_b_slot);

            run_app_test("org.hortus.test.L27aA8", move |app| {
                let tmp = tempfile::tempdir().expect("tempdir");
                let cfg_dir = tmp.path().join("cfg");
                let data_dir = tmp.path().join("data");
                let vault_a = tmp.path().join("vault-a");
                let vault_b = tmp.path().join("vault-b");
                std::fs::create_dir_all(&vault_a).expect("vault_a");
                std::fs::create_dir_all(&vault_b).expect("vault_b");
                std::fs::write(vault_a.join("a.md"), "# Vault A\n").expect("write a");
                std::fs::write(vault_b.join("b.md"), "# Vault B\n").expect("write b");

                let (core, win) = open_window_with_vault(
                    app,
                    &cfg_dir,
                    &data_dir,
                    &vault_a,
                    vec![acp_profile("acp-1", "Antigravity CLI")],
                    "acp-1",
                );
                struct ActiveWindowCleanup(std::rc::Weak<WindowInner>);
                impl Drop for ActiveWindowCleanup {
                    fn drop(&mut self) {
                        if let Some(w) = self.0.upgrade() {
                            w.state.borrow_mut().close_approved = true;
                            w.window.close();
                        }
                    }
                }
                let _cleanup_guard = ActiveWindowCleanup(win.downgrade());
                *weak_win_cb.borrow_mut() = Some(win.downgrade());
                *weak_panel_cb.borrow_mut() = Some(win.inner.panels().agent_panel.downgrade());

                // 1. 在库 A 启动活跃会话，然后切换至库 B，必须关闭旧会话、回收线程并推进历史状态至 exited。
                let (mock_a, peer_a) = make_mock(MockHandshake::Acp {
                    session_id: "acp-vault-a".into(),
                    model_id: "m-a".into(),
                    resumed_model: "m-a".into(),
                });
                let (mock_b, peer_b) = make_mock(MockHandshake::Acp {
                    session_id: "acp-vault-b".into(),
                    model_id: "m-b".into(),
                    resumed_model: "m-b".into(),
                });
                let factory = ScriptedRuntimeFactory::new([mock_a, mock_b]);
                win.inner.panels().agent_panel.set_runtime_factory(factory);

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Working in vault A".into())
                );
                peer_a.call_while_pumping("initialize");
                peer_a.call_while_pumping("session/new");
                let _prompt_a = peer_a.call_while_pumping("session/prompt");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Running
                }));
                assert_eq!(live_agent_session_threads(), 1);

                // 切换文件夹 -> 活跃任务确认后立即关闭库 A 会话
                win.inner.open_vault_path(vault_b.clone());
                assert!(
                    pump_until(2000, || {
                        win.inner
                            .state
                            .borrow()
                            .last_alert_dialog
                            .upgrade()
                            .is_some()
                    }),
                    "switching vault with active Agent must prompt confirmation"
                );
                let switch_dlg = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                switch_dlg.emit_by_name::<()>("response", &[&"confirm"]);
                switch_dlg.force_close();
                assert!(
                    pump_until(6000, || {
                        win.inner.state.borrow().scan_complete
                            && win.inner.state.borrow().vault_root()
                                == Some(vault_b.to_string_lossy().into_owned())
                    }),
                    "switch to vault B should complete"
                );
                assert!(
                    pump_until(6000, || live_agent_session_threads() == 0),
                    "old vault A session thread must exit after vault switch"
                );
                assert!(
                    peer_a.shutdown_count() >= 1,
                    "vault A transport must receive shutdown on vault switch"
                );
                shutdown_a_cb.store(peer_a.shutdown_count(), Ordering::Release);
                assert!(
                    win.inner.panels().agent_panel.user_card_texts().is_empty(),
                    "conversation cards must clear on vault switch"
                );
                let vault_a_sessions = core
                    .list_agent_sessions_full(Some(vault_a.to_string_lossy().into_owned()))
                    .expect("vault A sessions");
                assert_eq!(vault_a_sessions.len(), 1);
                assert_eq!(
                    vault_a_sessions[0].state,
                    HistorySessionState::Exited,
                    "vault A session must be marked exited after vault switch"
                );

                // 2. 在库 B 启动活跃会话，然后关闭窗口：GTK 主线程非阻塞返回、后台线程归零、WindowInner 与 AgentPanel 零引用环。
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Working in vault B".into())
                );
                peer_b.call_while_pumping("initialize");
                peer_b.call_while_pumping("session/new");
                let _prompt_b = peer_b.call_while_pumping("session/prompt");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Running
                }));
                assert_eq!(live_agent_session_threads(), 1);

                let close_started = Instant::now();
                let prop = win.inner.handle_window_close();
                let close_elapsed = close_started.elapsed();
                assert_eq!(prop, glib::Propagation::Stop);
                assert!(
                    close_elapsed < Duration::from_millis(1500),
                    "handle_window_close must not block GTK main thread (took {close_elapsed:?})"
                );
                assert!(
                    pump_until(4000, || {
                        win.inner
                            .state
                            .borrow()
                            .last_alert_dialog
                            .upgrade()
                            .is_some()
                    }),
                    "closing window with active Agent must prompt confirmation"
                );
                let close_dlg = win
                    .inner
                    .state
                    .borrow()
                    .last_alert_dialog
                    .upgrade()
                    .unwrap();
                let weak_win_inner = win.downgrade();
                let weak_panel_inner = win.inner.panels().agent_panel.downgrade();
                drop(win);
                let confirm_started = Instant::now();
                close_dlg.emit_by_name::<()>("response", &[&"confirm"]);
                close_dlg.force_close();
                let confirm_elapsed = confirm_started.elapsed();
                assert!(
                    confirm_elapsed < Duration::from_millis(1500),
                    "confirming active-task close must not block GTK main thread (took {confirm_elapsed:?})"
                );
                assert!(
                    pump_until(6000, || {
                        live_agent_session_threads() == 0
                            && live_agent_persistence_threads() == 0
                            && weak_win_inner.strong_count() == 0
                            && weak_panel_inner.strong_count() == 0
                    }),
                    "vault B session/persistence threads and window references must drop after close (session_threads={}, persist_threads={}, win_strong={}, panel_strong={})",
                    live_agent_session_threads(),
                    live_agent_persistence_threads(),
                    weak_win_inner.strong_count(),
                    weak_panel_inner.strong_count()
                );
                assert!(
                    peer_b.shutdown_count() >= 1,
                    "vault B transport must receive shutdown on window close"
                );
                shutdown_b_cb.store(peer_b.shutdown_count(), Ordering::Release);
            });

            assert!(shutdown_a_slot.load(Ordering::Acquire) >= 1);
            assert!(shutdown_b_slot.load(Ordering::Acquire) >= 1);
            assert_eq!(live_agent_session_threads(), 0);
            assert_eq!(live_agent_persistence_threads(), 0);
            let weak_win = weak_win_slot
                .borrow()
                .as_ref()
                .expect("weak window")
                .clone();
            let weak_panel = weak_panel_slot
                .borrow()
                .as_ref()
                .expect("weak panel")
                .clone();
            assert_eq!(
                weak_win.strong_count(),
                0,
                "WindowInner must drop with zero reference cycles after active Agent session close"
            );
            assert_eq!(
                weak_panel.strong_count(),
                0,
                "AgentPanel must drop with zero reference cycles after active Agent session close"
            );
        },
    );
}
