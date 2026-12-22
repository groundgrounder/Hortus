// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L27b 离线确定性 Mock 集成回归测试（覆盖 A1 内存级原生富文本渲染与零临时文件、
//! A2 主题/字体/180px 窄侧栏热同步、A3 上下文芯片去重/拼装/边界提示、
//! A4 插入光标处三路径与单步原生撤销、A5 富渲染卡片与芯片切库/关窗零泄露、
//! A6 公开演示库浅/深视觉截图自证）。

use crate::agent::cards::{AssistantMessageCard, ThoughtCard, ToolCard};
use crate::agent::context_chips::ContextChip;
use crate::agent::protocol_bridge::RuntimeFactory;
use crate::agent::session_controller::{PanelSessionPhase, live_agent_session_threads};
use crate::core::{CliOptions, ColorSchemeChoice, PanelRegion, StaticToolKind};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::actions::apply_color_scheme;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::sidebar_resize::MIN_SIDEBAR_WIDTH;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{
    AgentRuntime, ApprovalDisposition, ExitOutcome, ItemId, PermissionMode, RuntimeResult,
    SessionConfig, Timeouts, ToolUpdate, Transport, TransportEvent, TurnId,
};
use hortus_config::{AgentProfile, AgentProxyConfig, EditableConfigInput};
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(6);

struct MockAcpTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Sender<Value>,
    session_id: String,
    model_id: String,
}

struct MockAcpPeer {
    inbound: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Receiver<Value>,
    session_id: String,
}

fn frame_line(value: Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&value).expect("serialize frame");
    bytes.push(b'\n');
    bytes
}

fn make_acp_mock(session_id: &str, model_id: &str) -> (MockAcpTransport, MockAcpPeer) {
    let (inject, inbound) = mpsc::channel();
    let (outbound, output) = mpsc::channel();
    (
        MockAcpTransport {
            inbound,
            inject: inject.clone(),
            outbound,
            session_id: session_id.to_string(),
            model_id: model_id.to_string(),
        },
        MockAcpPeer {
            inbound: inject,
            outbound: output,
            session_id: session_id.to_string(),
        },
    )
}

impl Transport for MockAcpTransport {
    fn send(&mut self, line: Vec<u8>) -> RuntimeResult<()> {
        let frame: Value = serde_json::from_slice(&line).expect("valid json frame");
        let _ = self.outbound.send(frame.clone());
        let method = frame["method"].as_str().unwrap_or_default();
        let reply = match method {
            "initialize" => Some(json!({
                "result": {
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "loadSession": true,
                        "sessionCapabilities": { "resume": {}, "close": {} },
                        "mcpCapabilities": { "http": false }
                    }
                }
            })),
            "session/new" => Some(json!({
                "result": {
                    "sessionId": self.session_id,
                    "models": { "currentModelId": self.model_id }
                }
            })),
            "session/close" => Some(json!({ "result": {} })),
            _ => None,
        };
        if let Some(mut reply) = reply {
            reply["id"] = frame["id"].clone();
            reply["jsonrpc"] = json!("2.0");
            let _ = self.inject.send(TransportEvent::Bytes(frame_line(reply)));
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
        Ok(ExitOutcome {
            code: Some(0),
            group_reaped: true,
            ..ExitOutcome::default()
        })
    }
}

impl MockAcpPeer {
    fn send_frame(&self, value: Value) {
        self.inbound
            .send(TransportEvent::Bytes(frame_line(value)))
            .expect("inject frame");
    }

    fn expect_call(&self, method: &str) -> Value {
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

    fn update(&self, update: Value) {
        self.send_frame(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": self.session_id, "update": update }
        }));
    }

    fn thought(&self, text: &str) {
        self.update(json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": text }
        }));
    }

    fn tool(&self, id: &str, title: &str, kind: &str, status: &str, output: &str) {
        let structured = if output.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str::<Value>(output).unwrap_or_else(|_| json!(output))
        };
        self.update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "title": title,
            "kind": kind,
            "status": status,
            "rawOutput": { "structuredContent": structured }
        }));
    }

    fn approval(&self, id: Value, item: &str, title: &str) {
        self.send_frame(json!({
            "jsonrpc": "2.0",
            "method": "session/request_permission",
            "id": id,
            "params": {
                "sessionId": self.session_id,
                "toolCall": { "toolCallId": item, "title": title },
                "options": [
                    { "optionId": "allow-once", "kind": "allow_once", "name": "Allow Once" },
                    { "optionId": "allow-always", "kind": "allow_always", "name": "Always Allow" },
                    { "optionId": "deny", "kind": "reject_once", "name": "Deny" }
                ]
            }
        }));
    }

    fn approval_four_options(&self, id: Value, item: &str, title: &str) {
        self.send_frame(json!({
            "jsonrpc": "2.0",
            "method": "session/request_permission",
            "id": id,
            "params": {
                "sessionId": self.session_id,
                "toolCall": { "toolCallId": item, "title": title },
                "options": [
                    { "optionId": "allow-once", "kind": "allow_once", "name": "Allow once" },
                    { "optionId": "allow-always", "kind": "allow_always", "name": "Always allow" },
                    { "optionId": "reject-once", "kind": "reject_once", "name": "Reject" },
                    { "optionId": "reject-always", "kind": "reject_always", "name": "Always reject" }
                ]
            }
        }));
    }

    fn approval_two_options(&self, id: Value, item: &str, title: &str) {
        self.send_frame(json!({
            "jsonrpc": "2.0",
            "method": "session/request_permission",
            "id": id,
            "params": {
                "sessionId": self.session_id,
                "toolCall": { "toolCallId": item, "title": title },
                "options": [
                    { "optionId": "allow", "kind": "allow_once", "name": "Allow" },
                    { "optionId": "deny", "kind": "reject_once", "name": "Deny" }
                ]
            }
        }));
    }

    fn next_outbound(&self) -> Value {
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

    fn text(&self, text: &str) {
        self.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": text }
        }));
    }

    fn finish(&self, prompt: &Value, model_id: &str, inp: u64, out: u64) {
        self.send_frame(json!({
            "jsonrpc": "2.0",
            "id": prompt["id"],
            "result": {
                "stopReason": "end_turn",
                "modelId": model_id,
                "usage": { "inputTokens": inp, "outputTokens": out }
            }
        }));
    }
}

struct MockRuntimeFactory {
    transports: Arc<Mutex<VecDeque<MockAcpTransport>>>,
}

impl MockRuntimeFactory {
    fn new(transports: impl IntoIterator<Item = MockAcpTransport>) -> Arc<Self> {
        Arc::new(Self {
            transports: Arc::new(Mutex::new(transports.into_iter().collect())),
        })
    }
}

impl RuntimeFactory for MockRuntimeFactory {
    fn build(&self) -> AgentRuntime {
        let transports = Arc::clone(&self.transports);
        AgentRuntime::with_transport_factory(move |_cfg: &SessionConfig| {
            let mock = transports
                .lock()
                .unwrap()
                .pop_front()
                .expect("expected scripted mock transport");
            Ok(Box::new(mock) as Box<dyn Transport>)
        })
    }
}

fn demo_acp_profile(id: &str, name: &str) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: "demo-agent".into(),
        args: vec!["acp".into(), "--stdio".into()],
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

fn demo_codex_profile(id: &str, name: &str) -> AgentProfile {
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

fn visible_direct_children(container: &gtk4::Box) -> Vec<gtk4::Widget> {
    let mut out = Vec::new();
    let mut child = container.first_child();
    while let Some(c) = child {
        if c.is_visible() {
            out.push(c.clone());
        }
        child = c.next_sibling();
    }
    out
}

fn find_button_by_action_and_target(
    root: &gtk4::Widget,
    action: &str,
    target_str: &str,
) -> Option<gtk4::Button> {
    if let Some(btn) = root.downcast_ref::<gtk4::Button>()
        && btn.action_name().as_deref() == Some(action)
        && btn
            .action_target_value()
            .and_then(|v| v.str().map(str::to_string))
            .as_deref()
            == Some(target_str)
    {
        return Some(btn.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_button_by_action_and_target(&c, action, target_str) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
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

fn run_app(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: std::rc::Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let panic_cb = std::rc::Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        crate::platform::style::install_css();
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(app);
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

fn open_window_with_vault(
    app: &adw::Application,
    cfg_dir: &Path,
    data_dir: &Path,
    vault_dir: &Path,
    profiles: Vec<AgentProfile>,
    default_id: &str,
    size: (i32, i32),
) -> (Arc<WorkspaceCore>, HortusWindow) {
    let (width, height) = size;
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
            width: Some(width),
            height: Some(height),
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
        pump_until(5000, || {
            win.inner.state.borrow().scan_complete
                && win.inner.panels().agent_panel.visible_stack_page() == "chat"
        }),
        "vault scan and agent panel initialization should converge"
    );
    win.inner.activate_static_tool(StaticToolKind::Agent);
    pump_ms(80);
    (core, win)
}

fn open_and_wait_note(win: &HortusWindow, relpath: &str) {
    win.inner.open_note_at(relpath, None);
    assert!(
        pump_until(5000, || {
            win.inner
                .state
                .borrow()
                .tabs
                .get(relpath)
                .is_some_and(|t| t.source_loaded && t.reading_loaded)
        }),
        "note {relpath} should load"
    );
}

fn close_window_and_verify_zero_leaks(win: HortusWindow) {
    let win_weak = win.downgrade();
    let panel_weak = win.inner.panels().agent_panel.downgrade();
    win.inner.state.borrow_mut().close_approved = true;
    let gtk_win = win.inner.window.clone();
    drop(win);
    gtk_win.close();
    drop(gtk_win);
    assert!(
        pump_until(5000, || live_agent_session_threads() == 0),
        "all agent session threads must exit cleanly"
    );
    pump_ms(120);
    assert_eq!(
        win_weak.strong_count(),
        0,
        "WindowInner leaked strong reference after close"
    );
    assert_eq!(
        panel_weak.strong_count(),
        0,
        "AgentPanel leaked strong reference after close"
    );
}

fn collect_tree_paths(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path.clone());
            }
            out.push(path.to_string_lossy().into_owned());
        }
    }
    out.sort();
    out
}

fn has_descendant_css_class(widget: &gtk4::Widget, class_name: &str) -> bool {
    if widget.has_css_class(class_name) {
        return true;
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if has_descendant_css_class(&c, class_name) {
            return true;
        }
        child = c.next_sibling();
    }
    false
}

fn rich_sample_markdown() -> &'static str {
    concat!(
        "## Native Pipeline Summary\n\n",
        "- Direct memory parsing for [[Target]] and #architecture\n",
        "- [Jump to source](Target.md#L3)\n",
        "- Inline math $E = mc^2$ with **bold** and `inline_code`\n\n",
        "```rust\n",
        "fn render_native(width: f64) -> f64 {\n",
        "    width.clamp(180.0, 480.0)\n",
        "}\n",
        "```\n\n",
        "$$\n",
        "\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n",
        "$$\n\n",
        "```mermaid\n",
        "flowchart LR\n",
        "  Input[Markdown] --> Core[Rust Core]\n",
        "  Core --> UI[GTK4 Native]\n",
        "```\n\n",
        "| Component | Engine | Status |\n",
        "| --- | --- | ---: |\n",
        "| Math | RaTeX | Ready |\n",
        "| Diagrams | Mermaid | Ready |\n"
    )
}

#[test]
fn l27b_a1_in_memory_rich_rendering_blocks_wikilink_and_zero_temp_files() {
    run_on_gtk_test_thread(
        "l27b_a1_in_memory_rich_rendering_blocks_wikilink_and_zero_temp_files",
        || {
            run_app("org.hortus.test.L27bA1", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nIntro note.\n").unwrap();
                std::fs::write(
                    vault.join("Target.md"),
                    "# Target\n\nTagged #architecture for navigation check.\n",
                )
                .unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-demo", "Demo Agent")],
                    "acp-demo",
                    (1240, 800),
                );
                open_and_wait_note(&win, "Alpha.md");

                // 核验所有新增与既有关键图标在当前主题中真实可用。
                let display = gtk4::gdk::Display::default().expect("gdk display");
                let theme = gtk4::IconTheme::for_display(&display);
                for icon_name in [
                    "insert-text-symbolic",
                    "edit-copy-symbolic",
                    "text-x-generic-symbolic",
                    "edit-select-all-symbolic",
                    "window-close-symbolic",
                    "pan-end-symbolic",
                    "pan-down-symbolic",
                ] {
                    assert!(
                        theme.has_icon(icon_name),
                        "expected symbolic icon `{icon_name}` to exist in icon theme"
                    );
                }

                let (transport, peer) = make_acp_mock("sess-a1", "demo-model-v1");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([transport]));

                let vault_before = collect_tree_paths(&vault);
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Render full rich sample".into())
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");

                let md = rich_sample_markdown();
                let split_at = md.len() / 2;
                peer.text(&md[..split_at]);
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.assistant_cards().len() == 1
                }));
                let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();
                assert!(
                    !card.is_rich_rendered(),
                    "streaming turn should stay on lightweight TextView before TurnFinished"
                );
                peer.text(&md[split_at..]);
                peer.finish(&prompt, "demo-model-v1", 210, 95);

                assert!(
                    pump_until(5000, || {
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && card.is_rich_rendered()
                    }),
                    "TurnFinished must mount native InlineMarkdownSurface"
                );
                assert_eq!(card.raw_text(), md);

                let surface = card.rendered_surface().expect("mounted surface");
                assert_eq!(surface.code_block_cards().len(), 1);
                assert!(
                    surface.code_block_cards()[0]
                        .code_text()
                        .contains("render_native")
                );
                assert_eq!(surface.display_math_count(), 1);
                assert_eq!(surface.diagram_count(), 1);
                assert_eq!(surface.table_count(), 1);
                assert!(surface.text_segment_count() >= 1);

                let body_root: gtk4::Widget = card.body_container().clone().upcast();
                assert!(has_descendant_css_class(&body_root, "hortus-code-card"));
                assert!(has_descendant_css_class(&body_root, "hortus-diagram-card"));
                assert!(has_descendant_css_class(&body_root, "hortus-math-block"));
                assert!(has_descendant_css_class(&body_root, "hortus-table-wrap"));

                // 点击回复内 [[Target]] 直接路由到主窗打开 Target.md。
                assert!(surface.click_wikilink("Target").is_some());
                assert!(
                    pump_until(4000, || {
                        win.inner.active_tab_path().as_deref() == Some("Target.md")
                    }),
                    "clicking [[Target]] in assistant reply must open Target.md"
                );
                assert!(surface.click_markdown_link("Jump to source"));
                assert!(pump_until(4000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Target.md")
                        .is_some_and(|tab| {
                            tab.source_highlight.is_active() && !tab.edit_state.borrow().dirty
                        })
                }));

                // 点击 #architecture 路由到标签面板。
                assert!(surface.click_tag("architecture"));
                assert!(
                    pump_until(3000, || {
                        win.inner.is_static_tool_visible(StaticToolKind::Tags)
                    }),
                    "clicking #architecture in assistant reply must reveal Tags panel"
                );

                // 验证库内零临时文件写入且测试隔离目录下无虚拟文档落盘。
                assert_eq!(
                    collect_tree_paths(&vault),
                    vault_before,
                    "in-memory rendering must never write temp files into vault"
                );
                assert!(
                    !collect_tree_paths(tmp.path())
                        .iter()
                        .any(|p| p.contains("__agent_msg__")),
                    "virtual agent document must never touch disk"
                );

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_a2_theme_typography_and_narrow_sidebar_hot_sync() {
    run_on_gtk_test_thread(
        "l27b_a2_theme_typography_and_narrow_sidebar_hot_sync",
        || {
            run_app("org.hortus.test.L27bA2", |app| {
                apply_color_scheme(ColorSchemeChoice::Light);
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nBody.\n").unwrap();
                std::fs::write(vault.join("Target.md"), "# Target\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-theme", "Demo Agent")],
                    "acp-theme",
                    (1240, 800),
                );
                open_and_wait_note(&win, "Alpha.md");

                let (transport, peer) = make_acp_mock("sess-a2", "demo-model-v2");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([transport]));

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Render for theme sync".into())
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");
                peer.text(rich_sample_markdown());
                peer.finish(&prompt, "demo-model-v2", 100, 80);

                assert!(pump_until(5000, || {
                    win.inner
                        .panels()
                        .agent_panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();
                let light_kw_rgba = card.rendered_surface().unwrap().code_block_cards()[0]
                    .buffer()
                    .tag_table()
                    .lookup("syn_keyword")
                    .and_then(|t| t.foreground_rgba())
                    .expect("light keyword color");

                let log_guard = GtkLogGuard::install();

                // 1. 浅色 -> 深色 -> 浅色热同步，验证代码高亮配色更新且图表后台重绘完成。
                let gen_before_dark = card.current_render_generation();
                apply_color_scheme(ColorSchemeChoice::Dark);
                assert!(
                    pump_until(4000, || {
                        card.current_render_generation() > gen_before_dark
                            && card.is_rich_rendered()
                    }),
                    "dark switch should trigger background diagram rerender"
                );
                pump_ms(120);
                let dark_kw_rgba = card.rendered_surface().unwrap().code_block_cards()[0]
                    .buffer()
                    .tag_table()
                    .lookup("syn_keyword")
                    .and_then(|t| t.foreground_rgba())
                    .expect("dark keyword color");
                assert_ne!(
                    light_kw_rgba, dark_kw_rgba,
                    "code block syntax palette must update on light/dark theme switch"
                );

                // 2. 更新正文字号与代码字体，验证热刷新生效。
                let gen_before_font = card.current_render_generation();
                let mut cfg = win
                    .inner
                    .state
                    .borrow()
                    .services
                    .as_ref()
                    .unwrap()
                    .config
                    .snapshot();
                cfg.font_size = 18.0;
                cfg.code_font = Some("DejaVu Sans Mono".into());
                win.inner.apply_config_update(&cfg);
                assert!(
                    pump_until(4000, || {
                        card.current_render_generation() > gen_before_font
                            && card.is_rich_rendered()
                    }),
                    "font size update should re-render rich assistant cards"
                );
                pump_ms(100);
                let updated_family = card
                    .rendered_surface()
                    .unwrap()
                    .text_views()
                    .first()
                    .and_then(|(_, buf)| buf.tag_table().lookup("code"))
                    .and_then(|t| t.family())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                assert!(
                    !updated_family.is_empty(),
                    "inline code tag family should be updated after config change"
                );

                // 3. 验证 AgentPanel 及富渲染卡片本身最小宽度 <= 180px，且在 400px -> 280px -> 180px 缩放时不抬高最小宽度。
                let (panel_min_w, _, _, _) = win
                    .inner
                    .panels()
                    .agent_panel
                    .root()
                    .measure(gtk4::Orientation::Horizontal, -1);
                let (card_min_w, _, _, _) = card.root().measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    panel_min_w <= MIN_SIDEBAR_WIDTH as i32,
                    "AgentPanel with rich cards and 18px font must keep min_width <= 180px (got {panel_min_w})"
                );
                assert!(
                    card_min_w <= MIN_SIDEBAR_WIDTH as i32,
                    "rich AssistantMessageCard must keep min_width <= 180px (got {card_min_w})"
                );
                // 将预存的 ChangesPanel 移出右侧栏后，右侧栏（Outline + Backlinks + 富渲染 Agent）应实际缩至 180px。
                win.inner.panels().tool_dock.move_tab(
                    crate::dock::DockTabId::Static(StaticToolKind::Changes),
                    PanelRegion::Left,
                );
                win.inner
                    .panels()
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Agent);
                pump_ms(80);
                for target_w in [400.0, 280.0, 220.0, MIN_SIDEBAR_WIDTH] {
                    win.inner.apply_sidebar_widths(240.0, target_w);
                    pump_ms(140);
                }
                let actual_right_w = win.inner.current_sidebar_width(PanelRegion::Right);
                assert!(
                    actual_right_w <= MIN_SIDEBAR_WIDTH + 6.0,
                    "rich assistant cards must not block shrinking right sidebar to 180px (got {actual_right_w})"
                );

                apply_color_scheme(ColorSchemeChoice::Light);
                pump_ms(120);
                log_guard.assert_zero_warnings("l27b_a2 theme/font/width hot sync");

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_a3_context_chips_dedup_prompt_composition_and_boundaries() {
    run_on_gtk_test_thread(
        "l27b_a3_context_chips_dedup_prompt_composition_and_boundaries",
        || {
            run_app("org.hortus.test.L27bA3", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(
                    vault.join("Alpha.md"),
                    "# Alpha\n\nFirst selected line.\nSecond selected line.\n",
                )
                .unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-chips", "Demo Agent")],
                    "acp-chips",
                    (1200, 780),
                );

                // 边界 1：未打开笔记点击 + 当前笔记 / + 当前选区，安全提示不崩溃。
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                assert!(win.inner.panels().agent_panel.context_chips().is_empty());
                assert!(win.inner.state.borrow().last_toast.is_some());

                win.inner
                    .panels()
                    .agent_panel
                    .add_selection_button()
                    .emit_clicked();
                assert!(win.inner.panels().agent_panel.context_chips().is_empty());

                // 打开 Alpha.md 后：无选区点击 + 当前选区安全提示。
                open_and_wait_note(&win, "Alpha.md");
                win.inner
                    .panels()
                    .agent_panel
                    .add_selection_button()
                    .emit_clicked();
                assert!(win.inner.panels().agent_panel.context_chips().is_empty());

                // 重复点击 + 当前笔记自动去重。
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                assert_eq!(
                    win.inner.panels().agent_panel.context_chips(),
                    vec![ContextChip::ActiveNote {
                        relpath: "Alpha.md".into(),
                    }]
                );

                // 切到编辑态并选中一段文本 -> 添加选区芯片 -> 改选区再点替换最新选区。
                win.inner.switch_edit_mode();
                pump_ms(60);
                {
                    let st = win.inner.state.borrow();
                    let buf = &st.tabs.get("Alpha.md").unwrap().edit_buffer;
                    let s = buf.iter_at_offset(9);
                    let e = buf.iter_at_offset(29);
                    buf.select_range(&s, &e);
                }
                win.inner
                    .panels()
                    .agent_panel
                    .add_selection_button()
                    .emit_clicked();
                assert_eq!(win.inner.panels().agent_panel.context_chips().len(), 2);

                {
                    let st = win.inner.state.borrow();
                    let buf = &st.tabs.get("Alpha.md").unwrap().edit_buffer;
                    let s = buf.iter_at_offset(30);
                    let e = buf.iter_at_offset(51);
                    buf.select_range(&s, &e);
                }
                win.inner
                    .panels()
                    .agent_panel
                    .add_selection_button()
                    .emit_clicked();
                assert_eq!(win.inner.panels().agent_panel.context_chips().len(), 2);
                assert!(matches!(
                    &win.inner.panels().agent_panel.context_chips()[1],
                    ContextChip::Selection {
                        source_path: Some(p),
                        lines: Some(_),
                        text
                    } if p == "Alpha.md" && text.contains("Second selected line")
                ));

                // 移除笔记芯片并重新添加。
                win.inner.panels().agent_panel.remove_context_chip(0);
                assert_eq!(win.inner.panels().agent_panel.context_chips().len(), 1);
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                assert_eq!(win.inner.panels().agent_panel.context_chips().len(), 2);

                // 发送消息：核验 Mock 实际收到的 TurnInput.text 包含相对路径与选区正文，
                // 用户气泡仅展示紧凑上下文徽标与用户正文，发送后芯片自动清空。
                let (transport, peer) = make_acp_mock("sess-a3", "demo-model-v3");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([transport]));
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Summarize this excerpt.".into())
                );
                assert!(
                    win.inner.panels().agent_panel.context_chips().is_empty(),
                    "context chips must auto-clear after submit"
                );
                assert!(pump_until(3000, || !win
                    .inner
                    .panels()
                    .agent_panel
                    .user_cards()
                    .is_empty()));
                let user_cards = win.inner.panels().agent_panel.user_cards();
                assert_eq!(user_cards.len(), 1);
                assert_eq!(user_cards[0].text(), "Summarize this excerpt.");
                assert!(
                    !user_cards[0].text().contains("[Context]"),
                    "user bubble must not dump raw prompt wrapper"
                );
                assert_eq!(user_cards[0].context_badges().len(), 2);
                assert!(
                    user_cards[0]
                        .context_badges()
                        .iter()
                        .any(|b| b == "Alpha.md")
                );

                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt_frame = peer.expect_call("session/prompt");
                let sent_text = prompt_frame["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default();
                assert!(sent_text.contains("Alpha.md"), "sent={sent_text}");
                assert!(
                    sent_text.contains("Second selected line"),
                    "sent={sent_text}"
                );
                assert!(
                    sent_text.contains("Summarize this excerpt."),
                    "sent={sent_text}"
                );

                peer.text("Done.");
                peer.finish(&prompt_frame, "demo-model-v3", 40, 12);
                assert!(pump_until(4000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                }));

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_a4_insert_at_cursor_modes_single_step_undo_and_guards() {
    run_on_gtk_test_thread(
        "l27b_a4_insert_at_cursor_modes_single_step_undo_and_guards",
        || {
            run_app("org.hortus.test.L27bA4", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                let original = "# Draft\n\nBefore After\n";
                std::fs::write(vault.join("Draft.md"), original).unwrap();
                std::fs::write(vault.join("Flow.mmd"), "flowchart LR\n  A --> B\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-insert", "Demo Agent")],
                    "acp-insert",
                    (1200, 780),
                );

                // 守卫 1：无打开笔记拒插。
                assert!(!win.inner.insert_text_at_active_editor_cursor("snippet"));

                // 守卫 2：.mmd 文件拒插。
                open_and_wait_note(&win, "Flow.mmd");
                assert!(!win.inner.insert_text_at_active_editor_cursor("snippet"));
                assert_eq!(
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Flow.mmd")
                        .unwrap()
                        .edit_state
                        .borrow()
                        .text,
                    "flowchart LR\n  A --> B\n"
                );

                // 生成一条带富 Markdown 的助手回复卡片。
                let (transport, peer) = make_acp_mock("sess-a4", "demo-model-v4");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([transport]));
                let reply_md = "**Inserted** `fn ok()`\n- item";
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Provide snippet".into())
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");
                peer.text(reply_md);
                peer.finish(&prompt, "demo-model-v4", 30, 15);
                assert!(pump_until(5000, || {
                    win.inner
                        .panels()
                        .agent_panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();

                // 打开 Draft.md 并验证守卫 3：锁定/只读态拒插。
                open_and_wait_note(&win, "Draft.md");
                {
                    let st = win.inner.state.borrow();
                    st.tabs
                        .get("Draft.md")
                        .unwrap()
                        .edit_state
                        .borrow_mut()
                        .read_only_reason = Some("readonly.no_write_permission".into());
                }
                assert!(!win.inner.insert_text_at_active_editor_cursor(reply_md));
                {
                    let st = win.inner.state.borrow();
                    st.tabs
                        .get("Draft.md")
                        .unwrap()
                        .edit_state
                        .borrow_mut()
                        .read_only_reason = None;
                }

                // 路径 1：编辑态光标中段插入 + 单步 undo() 100% 还原。
                win.inner.switch_edit_mode();
                pump_ms(60);
                {
                    let st = win.inner.state.borrow();
                    let buf = &st.tabs.get("Draft.md").unwrap().edit_buffer;
                    let mid = buf.iter_at_offset(16); // right after "Before "
                    buf.place_cursor(&mid);
                }
                card.trigger_insert();
                pump_ms(60);
                let expected_mid = format!("# Draft\n\nBefore {reply_md}After\n");
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Draft.md").unwrap();
                    let buf_text = tab
                        .edit_buffer
                        .text(
                            &tab.edit_buffer.start_iter(),
                            &tab.edit_buffer.end_iter(),
                            true,
                        )
                        .to_string();
                    assert_eq!(buf_text, expected_mid);
                    assert!(tab.edit_state.borrow().dirty);
                    let sess_text = tab.session.as_ref().unwrap().snapshot().unwrap().text;
                    assert_eq!(sess_text, expected_mid);
                    assert!(tab.edit_buffer.can_undo());
                    tab.edit_buffer.undo();
                }
                pump_ms(60);
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Draft.md").unwrap();
                    let buf_text = tab
                        .edit_buffer
                        .text(
                            &tab.edit_buffer.start_iter(),
                            &tab.edit_buffer.end_iter(),
                            true,
                        )
                        .to_string();
                    assert_eq!(
                        buf_text, original,
                        "single undo must restore 100% of original text after mid-cursor insert"
                    );
                    assert_eq!(
                        tab.session.as_ref().unwrap().snapshot().unwrap().text,
                        original
                    );
                }

                // 路径 2：编辑态带选区替换 + 单步 undo() 100% 还原。
                {
                    let st = win.inner.state.borrow();
                    let buf = &st.tabs.get("Draft.md").unwrap().edit_buffer;
                    let s = buf.iter_at_offset(9);
                    let e = buf.iter_at_offset(15); // "Before"
                    buf.select_range(&s, &e);
                }
                card.trigger_insert();
                pump_ms(60);
                let expected_rep = format!("# Draft\n\n{reply_md} After\n");
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Draft.md").unwrap();
                    let buf_text = tab
                        .edit_buffer
                        .text(
                            &tab.edit_buffer.start_iter(),
                            &tab.edit_buffer.end_iter(),
                            true,
                        )
                        .to_string();
                    assert_eq!(buf_text, expected_rep);
                    assert_eq!(
                        tab.session.as_ref().unwrap().snapshot().unwrap().text,
                        expected_rep
                    );
                    tab.edit_buffer.undo();
                }
                pump_ms(60);
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Draft.md").unwrap();
                    let buf_text = tab
                        .edit_buffer
                        .text(
                            &tab.edit_buffer.start_iter(),
                            &tab.edit_buffer.end_iter(),
                            true,
                        )
                        .to_string();
                    assert_eq!(
                        buf_text, original,
                        "single undo must restore 100% of original text after selection replace"
                    );
                    assert_eq!(
                        tab.session.as_ref().unwrap().snapshot().unwrap().text,
                        original
                    );
                }

                // 路径 3：阅读态点击「插入光标处」自动切入编辑态并插入 + 单步 undo() 100% 还原。
                win.inner.switch_edit_mode();
                pump_ms(80);
                assert!(
                    !win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Draft.md")
                        .unwrap()
                        .editing
                );
                card.trigger_insert();
                pump_ms(80);
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Draft.md").unwrap();
                    assert!(
                        tab.editing,
                        "inserting from reading mode must switch active tab to edit mode"
                    );
                    let buf_text = tab
                        .edit_buffer
                        .text(
                            &tab.edit_buffer.start_iter(),
                            &tab.edit_buffer.end_iter(),
                            true,
                        )
                        .to_string();
                    assert!(buf_text.contains(reply_md));
                    assert_eq!(
                        tab.session.as_ref().unwrap().snapshot().unwrap().text,
                        buf_text
                    );
                    tab.edit_buffer.undo();
                }
                pump_ms(60);
                {
                    let st = win.inner.state.borrow();
                    let tab = st.tabs.get("Draft.md").unwrap();
                    let buf_text = tab
                        .edit_buffer
                        .text(
                            &tab.edit_buffer.start_iter(),
                            &tab.edit_buffer.end_iter(),
                            true,
                        )
                        .to_string();
                    assert_eq!(
                        buf_text, original,
                        "single undo must restore 100% of original text after reading-mode insert"
                    );
                    assert_eq!(
                        tab.session.as_ref().unwrap().snapshot().unwrap().text,
                        original
                    );
                }

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_a5_rich_cards_and_chips_vault_switch_and_close_zero_leaks() {
    run_on_gtk_test_thread(
        "l27b_a5_rich_cards_and_chips_vault_switch_and_close_zero_leaks",
        || {
            run_app("org.hortus.test.L27bA5", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault_a = tmp.path().join("vault-a");
                let vault_b = tmp.path().join("vault-b");
                std::fs::create_dir_all(&vault_a).unwrap();
                std::fs::create_dir_all(&vault_b).unwrap();
                std::fs::write(vault_a.join("Alpha.md"), "# Alpha\n\nSelectable body.\n").unwrap();
                std::fs::write(vault_a.join("Target.md"), "# Target\n").unwrap();
                std::fs::write(vault_b.join("Beta.md"), "# Beta\n\nSecond folder.\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault_a,
                    vec![demo_acp_profile("acp-leak", "Demo Agent")],
                    "acp-leak",
                    (1200, 780),
                );
                open_and_wait_note(&win, "Alpha.md");

                let (t1, p1) = make_acp_mock("sess-a5-1", "demo-model-a5");
                let (t2, p2) = make_acp_mock("sess-a5-2", "demo-model-a5");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([t1, t2]));

                // 附加笔记与选区芯片 + 生成完整富渲染卡片。
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Generate rich reply".into())
                );
                let _ = p1.expect_call("initialize");
                let _ = p1.expect_call("session/new");
                let pr1 = p1.expect_call("session/prompt");
                p1.thought("Planning native layout...");
                p1.tool(
                    "call-1",
                    "Read Alpha.md",
                    "read",
                    "completed",
                    "{\"ok\":true}",
                );
                p1.text(rich_sample_markdown());
                p1.finish(&pr1, "demo-model-a5", 150, 90);
                assert!(pump_until(5000, || {
                    win.inner
                        .panels()
                        .agent_panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                assert_eq!(win.inner.panels().agent_panel.context_chips().len(), 1);

                // 切换文件夹：旧会话线程清零、富渲染卡片与芯片全部拆除。
                win.inner.open_vault_path(vault_b);
                assert!(
                    pump_until(5000, || {
                        win.inner.state.borrow().scan_complete
                            && live_agent_session_threads() == 0
                            && win.inner.panels().agent_panel.assistant_cards().is_empty()
                            && win.inner.panels().agent_panel.context_chips().is_empty()
                    }),
                    "vault switch must close session thread and clear rich cards + context chips"
                );

                // 在新文件夹内再渲染一轮富文本并附加芯片，随后直接关窗检验零泄露。
                open_and_wait_note(&win, "Beta.md");
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Second vault reply".into())
                );
                let _ = p2.expect_call("initialize");
                let _ = p2.expect_call("session/new");
                let pr2 = p2.expect_call("session/prompt");
                p2.text(rich_sample_markdown());
                p2.finish(&pr2, "demo-model-a5", 120, 70);
                assert!(pump_until(5000, || {
                    win.inner
                        .panels()
                        .agent_panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_v2_a1_a2_strict_acp_timeline_segmentation_and_trace_group_collapse() {
    run_on_gtk_test_thread(
        "l27b_v2_a1_a2_strict_acp_timeline_segmentation_and_trace_group_collapse",
        || {
            run_app("org.hortus.test.L27bV2A1A2", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Overview.md"), "# Overview\n\nPrimary note.\n").unwrap();
                std::fs::write(vault.join("DesignNotes.md"), "# Design Notes\n\nRef.\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-timeline", "ACP Assistant")],
                    "acp-timeline",
                    (1240, 820),
                );
                open_and_wait_note(&win, "Overview.md");

                let (transport, peer) = make_acp_mock("sess-v2-a1", "acp-timeline-v2");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([transport]));

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Check both notes and summarize.".into())
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");

                // 真实 ACP 场景：不带 itemId（固定映射到同一 agent_message_chunk / agent_thought_chunk），
                // 按序发送：前置正文 -> 思考 1 -> 工具 1 -> 工具 2 -> 思考 2 -> 最终正文。
                peer.text("Let me inspect **Overview.md** first.");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.assistant_cards().len() == 1
                }));

                peer.thought("Planning to read Overview.md and DesignNotes.md.");
                peer.tool("t-1", "Read Overview.md", "read", "in_progress", "");
                peer.tool(
                    "t-1",
                    "Read Overview.md",
                    "read",
                    "completed",
                    "{\"lines\": 3, \"note\": \"Overview.md\"}",
                );
                peer.tool(
                    "t-2",
                    "Read DesignNotes.md",
                    "read",
                    "completed",
                    "{\"lines\": 3, \"note\": \"DesignNotes.md\"}",
                );
                peer.thought("Both notes align; ready to answer.");

                assert!(
                    pump_until(3000, || {
                        win.inner.panels().agent_panel.thought_cards().len() == 2
                            && win.inner.panels().agent_panel.tool_cards().len() == 2
                    }),
                    "interleaved thoughts and tools should create distinct trace entries"
                );
                let groups_mid = win.inner.panels().agent_panel.trace_groups();
                assert_eq!(groups_mid.len(), 1);
                assert_eq!(groups_mid[0].item_count(), 4);
                assert!(groups_mid[0].is_grouped());

                // 后续最终正文使用同一固定 agent_message_chunk，必须新建卡片追加到过程组下方，绝不倒灌旧卡片。
                peer.text(
                    "## Final Summary\n\nVerified [[DesignNotes]] cleanly.\n\n```rust\nfn ok() -> bool { true }\n```\n",
                );
                peer.finish(&prompt, "acp-timeline-v2", 180, 75);

                assert!(
                    pump_until(5000, || {
                        let cards = win.inner.panels().agent_panel.assistant_cards();
                        win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                            && cards.len() == 2
                            && cards[0].is_rich_rendered()
                            && cards[1].is_rich_rendered()
                    }),
                    "both pre-tool and final assistant segments must exist separately and finish rich rendering"
                );

                // A1：核验前/后正文内容零串灌，且 messages_box 实际子控件顺序严格为：
                // 用户消息 -> 前置正文 -> 思考/工具过程组 -> 最终正文
                let users = win.inner.panels().agent_panel.user_cards();
                let assistants = win.inner.panels().agent_panel.assistant_cards();
                let groups = win.inner.panels().agent_panel.trace_groups();
                assert_eq!(users.len(), 1);
                assert_eq!(assistants.len(), 2);
                assert_eq!(groups.len(), 1);
                assert!(assistants[0].raw_text().contains("Overview.md"));
                assert!(!assistants[0].raw_text().contains("Final Summary"));
                assert!(assistants[1].raw_text().contains("Final Summary"));
                assert!(!assistants[1].raw_text().contains("Let me inspect"));
                assert!(assistants[1].meta_text().contains("acp-timeline-v2"));

                let children =
                    visible_direct_children(win.inner.panels().agent_panel.messages_box());
                assert_eq!(
                    children.len(),
                    4,
                    "expected [user, pre-text, trace-group, final-reply] in messages_box"
                );
                assert_eq!(&children[0], users[0].root().upcast_ref::<gtk4::Widget>());
                assert_eq!(
                    &children[1],
                    assistants[0].root().upcast_ref::<gtk4::Widget>()
                );
                assert_eq!(&children[2], groups[0].root().upcast_ref::<gtk4::Widget>());
                assert_eq!(
                    &children[3],
                    assistants[1].root().upcast_ref::<gtk4::Widget>()
                );

                // A2：核验无重卡片外框、多步过程默认折叠为单行小字摘要、点开可展开且单条可展开看输出。
                assert!(
                    !groups[0].is_expanded(),
                    "multi-step trace group must auto-collapse once final text arrives"
                );
                assert!(
                    groups[0].summary_text().contains('4'),
                    "collapsed trace summary should report 4 steps, got {}",
                    groups[0].summary_text()
                );
                groups[0].trigger_toggle();
                assert!(
                    groups[0].is_expanded(),
                    "clicking trace group header must expand all trace rows"
                );

                let thoughts = win.inner.panels().agent_panel.thought_cards();
                let tools = win.inner.panels().agent_panel.tool_cards();
                assert_eq!(thoughts.len(), 2);
                assert_eq!(tools.len(), 2);
                for th in &thoughts {
                    assert!(th.root().has_css_class("hortus-agent-trace-row"));
                    assert!(!th.root().has_css_class("hortus-agent-thought-card"));
                    assert!(!th.is_expanded());
                }
                for tl in &tools {
                    assert!(tl.root().has_css_class("hortus-agent-trace-row"));
                    assert!(!tl.root().has_css_class("hortus-agent-tool-card"));
                    assert!(!tl.is_expanded());
                }
                thoughts[0].set_expanded(true);
                assert!(thoughts[0].is_expanded());
                assert!(thoughts[0].text().contains("Overview.md"));
                tools[0].set_expanded(true);
                assert!(tools[0].is_expanded());
                assert!(tools[0].output_text().contains("Overview.md"));
                assert_eq!(tools[0].status(), "completed");

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_v2_a3_approval_collapse_and_auto_approve_zero_residue() {
    run_on_gtk_test_thread(
        "l27b_v2_a3_approval_collapse_and_auto_approve_zero_residue",
        || {
            run_app("org.hortus.test.L27bV2A3", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Note.md"), "# Note\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-approve", "ACP Assistant")],
                    "acp-approve",
                    (1200, 780),
                );

                let (t1, p1) = make_acp_mock("sess-v2-a3-int", "m-int");
                let (t2, p2) = make_acp_mock("sess-v2-a3-auto", "m-auto");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([t1, t2]));

                // 1. Interactive 模式：待确认态显按钮，决断收到 ApprovalResolved 后立即隐藏按钮行并坍缩为单行态。
                win.inner
                    .panels()
                    .agent_panel
                    .set_permission_mode_for_test(PermissionMode::Interactive);
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Run interactive write".into())
                );
                let _ = p1.expect_call("initialize");
                let _ = p1.expect_call("session/new");
                let pr1 = p1.expect_call("session/prompt");

                p1.approval(json!("req-int-1"), "tool-w1", "Write Note.md");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::AwaitingApproval
                        && win.inner.panels().agent_panel.approval_cards().len() == 1
                }));
                let card = win.inner.panels().agent_panel.approval_cards()[0].clone();
                assert!(card.actions_visible(), "pending approval must show buttons");
                assert!(card.root().has_css_class("hortus-agent-approval-card"));
                assert!(
                    !card.status_visible(),
                    "pending approval must hide Pending status badge"
                );
                assert!(
                    card.title_label()
                        .has_css_class("hortus-agent-approval-command")
                );
                assert_eq!(card.visible_action_buttons().len(), 3);

                card.trigger_option(0);
                let _resp = p1.next_outbound();
                assert!(pump_until(3000, || {
                    card.disposition() == Some(ApprovalDisposition::Allowed)
                        && win.inner.panels().agent_panel.phase() == PanelSessionPhase::Running
                }));
                assert!(
                    !card.actions_visible(),
                    "resolved approval must immediately hide actions_row"
                );
                assert!(
                    card.status_visible(),
                    "resolved approval must reveal final disposition label"
                );
                assert!(
                    card.is_resolved_compact(),
                    "resolved approval must collapse to compact single-line state"
                );
                p1.text("Saved Note.md.");
                p1.finish(&pr1, "m-int", 40, 20);
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                }));

                // 2. AutoApprove 模式：自动放行不向消息流残留带按钮的审批卡片。
                win.inner.panels().agent_panel.new_session();
                win.inner
                    .panels()
                    .agent_panel
                    .set_permission_mode_for_test(PermissionMode::AutoApprove);
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Run auto-approved tool".into())
                );
                let _ = p2.expect_call("initialize");
                let _ = p2.expect_call("session/new");
                let pr2 = p2.expect_call("session/prompt");

                p2.approval(json!("req-auto-1"), "tool-a1", "Run ls -la");
                let auto_resp = p2.next_outbound();
                assert_eq!(auto_resp["id"], json!("req-auto-1"));
                p2.tool(
                    "tool-a1",
                    "Run ls -la",
                    "execute",
                    "completed",
                    "{\"ok\":true}",
                );
                p2.text("Auto-approved command completed.");
                p2.finish(&pr2, "m-auto", 30, 15);

                assert!(pump_until(4000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                        && win
                            .inner
                            .panels()
                            .agent_panel
                            .assistant_cards()
                            .first()
                            .is_some_and(|c| c.is_rich_rendered())
                }));

                let visible_children =
                    visible_direct_children(win.inner.panels().agent_panel.messages_box());
                assert!(
                    !visible_children.iter().any(|w| {
                        w.has_css_class("hortus-agent-approval-card")
                            || w.has_css_class("hortus-agent-approval-resolved")
                    }),
                    "AutoApprove mode must not leave approval cards in visible messages_box"
                );
                for c in win.inner.panels().agent_panel.approval_cards() {
                    assert!(!c.actions_visible());
                    assert!(!c.root().is_visible());
                    assert_eq!(c.disposition(), Some(ApprovalDisposition::Allowed));
                }

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_v2_a4_structured_launch_routing_empty_dock_and_terminal_fallback() {
    run_on_gtk_test_thread(
        "l27b_v2_a4_structured_launch_routing_empty_dock_and_terminal_fallback",
        || {
            run_app("org.hortus.test.L27bV2A4", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Hello.md"), "# Hello\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![
                        demo_acp_profile("acp-default", "ACP Assistant"),
                        demo_codex_profile("codex-alt", "Codex App Server"),
                    ],
                    "acp-default",
                    (1240, 800),
                );

                // 0. 校验输入区占位提示与空闲态无冗余状态文字。
                assert!(win.inner.panels().agent_panel.placeholder_visible());
                assert!(!win.inner.panels().agent_panel.phase_hint_visible());
                win.inner
                    .panels()
                    .agent_panel
                    .input_view()
                    .buffer()
                    .set_text("hello");
                assert!(!win.inner.panels().agent_panel.placeholder_visible());
                win.inner
                    .panels()
                    .agent_panel
                    .input_view()
                    .buffer()
                    .set_text("");
                assert!(win.inner.panels().agent_panel.placeholder_visible());

                // 1. 清空右侧停靠区 -> 触发空态按钮（win.dock-add-tool "right:agent"）直接挂载原生 Agent 面板且零弹窗。
                for kind in [
                    StaticToolKind::Outline,
                    StaticToolKind::Backlinks,
                    StaticToolKind::Changes,
                    StaticToolKind::Agent,
                ] {
                    win.inner
                        .panels()
                        .tool_dock
                        .close_tab(crate::dock::DockTabId::Static(kind));
                }
                pump_ms(60);
                assert_eq!(
                    win.inner.panels().tool_dock.tab_count(PanelRegion::Right),
                    0
                );
                let right_region = win
                    .inner
                    .panels()
                    .tool_dock
                    .region_widget(PanelRegion::Right);
                let empty_agent_btn = find_button_by_action_and_target(
                    right_region.upcast_ref(),
                    "win.dock-add-tool",
                    "right:agent",
                )
                .expect("empty dock region must expose native Agent panel button");
                empty_agent_btn.emit_clicked();
                assert!(
                    pump_until(2000, || {
                        win.inner.is_static_tool_visible(StaticToolKind::Agent)
                    }),
                    "empty dock Agent button should open native AgentPanel"
                );
                assert_eq!(win.inner.state.borrow().last_alert, None);

                // 2. 旧终端 Agent 动作已彻底移除；win.open-agent-panel 与 dock-add-tool("left:agent")
                // 全部直达原生 AgentPanel，绝不弹出告警。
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
                            && win
                                .inner
                                .panels()
                                .agent_panel
                                .selected_profile_id()
                                .as_deref()
                                == Some("acp-default")
                    }),
                    "win.open-agent-panel should open AgentPanel with default structured profile"
                );
                assert_eq!(win.inner.state.borrow().last_alert, None);

                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "dock-add-tool",
                    Some(&"left:agent".to_variant()),
                );
                assert!(
                    pump_until(2000, || {
                        win.inner
                            .panels()
                            .tool_dock
                            .static_tool_region(StaticToolKind::Agent)
                            == Some(PanelRegion::Left)
                            && win
                                .inner
                                .panels()
                                .agent_panel
                                .selected_profile_id()
                                .as_deref()
                                == Some("acp-default")
                    }),
                    "win.dock-add-tool('left:agent') should open AgentPanel in requested region"
                );
                assert_eq!(win.inner.state.borrow().last_alert, None);

                // 3. 新建纯粹终端标签零告警（无底栏后按 preferred 归入右侧栏）。
                assert_eq!(win.inner.panels().terminal_host.last_active_tab_id(), None);
                gio::prelude::ActionGroupExt::activate_action(
                    &win.inner.window,
                    "dock-new-shell",
                    Some(&"preferred".to_variant()),
                );
                assert!(
                    pump_until(3000, || {
                        win.inner
                            .panels()
                            .terminal_host
                            .last_active_tab_id()
                            .and_then(|id| win.inner.panels().terminal_host.tab_region(id))
                            == Some(PanelRegion::Right)
                    }),
                    "dock-new-shell must open a pure shell terminal tab in Right sidebar"
                );
                assert_eq!(win.inner.state.borrow().last_alert, None);

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[cfg(feature = "automation")]
fn mean_luminance_and_variance(rgba: &[u8]) -> (f64, f64) {
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for px in rgba.chunks_exact(4).step_by(7) {
        let luma =
            0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]);
        sum += luma;
        sum_sq += luma * luma;
        count += 1;
    }
    let n = count.max(1) as f64;
    let mean = sum / n;
    let var = (sum_sq / n - mean * mean).max(0.0);
    (mean, var)
}

#[cfg(feature = "automation")]
#[test]
fn l27b_a6_capture_public_demo_screenshots_light_and_dark() {
    run_on_gtk_test_thread(
        "l27b_a6_capture_public_demo_screenshots_light_and_dark",
        || {
            run_app("org.hortus.test.L27bA6", |app| {
                apply_color_scheme(ColorSchemeChoice::Light);
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("demo-notes");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(
                    vault.join("Overview.md"),
                    concat!(
                        "# Hortus Native Workspace\n\n",
                        "Hortus keeps local Markdown notes fast and self-contained with native rendering.\n\n",
                        "## Highlights\n\n",
                        "- Native reading and editing without WebView\n",
                        "- Inline math $f(x) = \\sum_{k=0}^{n} a_k x^k$ and local Mermaid graphs\n",
                        "- Cross-links such as [[DesignNotes]] and #architecture\n\n",
                        "```rust\n",
                        "pub fn clamp_sidebar(width: f64) -> f64 {\n",
                        "    width.clamp(180.0, 480.0)\n",
                        "}\n",
                        "```\n"
                    ),
                )
                .unwrap();
                std::fs::write(
                    vault.join("DesignNotes.md"),
                    "# Design Notes\n\nNative GTK4 + libadwaita components for #architecture.\n",
                )
                .unwrap();

                let out_dir = std::env::var("HORTUS_L27B_EVIDENCE_DIR")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| tmp.path().join("screenshots"));
                std::fs::create_dir_all(&out_dir).unwrap();

                let profiles = vec![
                    AgentProfile {
                        id: "acp-assistant".into(),
                        name: "ACP Assistant".into(),
                        command: "example-acp".into(),
                        args: vec!["acp".into(), "--stdio".into()],
                        adapter: Some("acp".into()),
                        home_mode: Some("native".into()),
                        env: BTreeMap::new(),
                        env_unset: Vec::new(),
                        proxy: Some(AgentProxyConfig {
                            mode: "follow".into(),
                            url: None,
                            profile: None,
                        }),
                    },
                    AgentProfile {
                        id: "codex-assistant".into(),
                        name: "Codex App Server".into(),
                        command: "codex".into(),
                        args: vec!["app-server".into(), "--stdio".into()],
                        adapter: Some("codex".into()),
                        home_mode: Some("native".into()),
                        env: BTreeMap::new(),
                        env_unset: Vec::new(),
                        proxy: Some(AgentProxyConfig {
                            mode: "force_direct".into(),
                            url: None,
                            profile: None,
                        }),
                    },
                ];

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    profiles,
                    "acp-assistant",
                    (1400, 1020),
                );
                win.inner.apply_sidebar_widths(220.0, 420.0);
                open_and_wait_note(&win, "Overview.md");
                pump_ms(150);

                let (t1, peer) = make_acp_mock("sess-demo", "native-demo-1.5");
                let (t2, peer2) = make_acp_mock("sess-demo-trace", "native-demo-1.5");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([t1, t2]));

                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Summarize this note with a diagram and table.".into())
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");
                peer.thought("Reviewing Overview.md structure and local references.");
                peer.tool(
                    "t-1",
                    "Read Overview.md",
                    "read",
                    "completed",
                    "{\"lines\": 14, \"links\": [\"DesignNotes\"]}",
                );
                peer.tool(
                    "t-2",
                    "Read DesignNotes.md",
                    "read",
                    "completed",
                    "{\"lines\": 3, \"tags\": [\"architecture\"]}",
                );
                let demo_reply = concat!(
                    "- Links [[DesignNotes]] under #architecture, $O(n \\log n)$\n\n",
                    "```rust\n",
                    "fn clamp_w(w: f64) -> f64 {\n",
                    "    w.clamp(180.0, 480.0)\n",
                    "}\n",
                    "```\n\n",
                    "$$\n",
                    "E = \\sum_{i=1}^{n} w_i x_i\n",
                    "$$\n\n",
                    "```mermaid\n",
                    "flowchart LR\n",
                    "  Doc[Markdown] --> UI[GTK4 Native]\n",
                    "```\n\n",
                    "| Layer | Renderer |\n",
                    "| --- | --- |\n",
                    "| Math | RaTeX |\n",
                    "| Graph | Native Scene |\n"
                );
                peer.text(demo_reply);
                peer.finish(&prompt, "native-demo-1.5", 340, 165);
                assert!(pump_until(5000, || {
                    win.inner
                        .panels()
                        .agent_panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                // 再附加一枚当前笔记芯片以便截图中完整呈现统一圆角输入卡片与占位文案。
                win.inner
                    .panels()
                    .agent_panel
                    .add_note_button()
                    .emit_clicked();
                pump_ms(260);

                // 01: Agent 面板重构后浅色完整截图
                let p1 = out_dir.join("01-agent-panel-light.png");
                let (w1, h1, rgba1) =
                    crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p1))
                        .expect("capture 01-agent-panel-light.png");
                let (luma1, var1) = mean_luminance_and_variance(&rgba1);
                assert!(w1 >= 1000 && h1 >= 700, "unexpected size {w1}x{h1}");
                assert!(
                    var1 > 80.0,
                    "light agent screenshot appears blank (var={var1})"
                );

                // 02: Agent 面板重构后深色完整截图
                let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();
                let gen_dark = card.current_render_generation();
                apply_color_scheme(ColorSchemeChoice::Dark);
                assert!(pump_until(4000, || {
                    card.current_render_generation() > gen_dark && card.is_rich_rendered()
                }));
                pump_ms(260);
                let p2 = out_dir.join("02-agent-panel-dark.png");
                let (w2, h2, rgba2) =
                    crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p2))
                        .expect("capture 02-agent-panel-dark.png");
                let (luma2, var2) = mean_luminance_and_variance(&rgba2);
                assert!(w2 >= 1000 && h2 >= 700, "unexpected size {w2}x{h2}");
                assert!(
                    var2 > 40.0,
                    "dark agent screenshot appears blank (var={var2})"
                );
                assert!(
                    luma1 - luma2 > 60.0,
                    "expected light luma ({luma1:.1}) significantly brighter than dark ({luma2:.1})"
                );

                // 03: 深色交互态截图（多步折叠过程条展开态 + 单条工具展开输出 + 已决断单行审批 + 待确认审批 + 占位输入提示）
                win.inner.panels().agent_panel.new_session();
                win.inner
                    .panels()
                    .agent_panel
                    .set_permission_mode_for_test(PermissionMode::Interactive);
                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Audit Overview.md and update DesignNotes.md.".into())
                );
                let _ = peer2.expect_call("initialize");
                let _ = peer2.expect_call("session/new");
                let _prompt2 = peer2.expect_call("session/prompt");
                peer2.thought(
                    "Checking Overview.md references and verifying section links in DesignNotes.md.",
                );
                peer2.tool(
                    "t-a",
                    "Read Overview.md",
                    "read",
                    "completed",
                    "{\"lines\": 14, \"links\": [\"DesignNotes\"]}",
                );
                peer2.tool(
                    "t-b",
                    "Read DesignNotes.md",
                    "read",
                    "completed",
                    "{\"lines\": 3, \"tags\": [\"architecture\"]}",
                );
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.trace_groups().len() == 1
                        && win.inner.panels().agent_panel.tool_cards().len() == 2
                }));

                // 第 1 条审批已允许并收口为极简单行；第 2 条保持待确认态以展示克制按钮布局。
                peer2.approval(json!("req-demo-1"), "t-c", "Write DesignNotes.md");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.approval_cards().len() == 1
                }));
                let resolved_card = win.inner.panels().agent_panel.approval_cards()[0].clone();
                resolved_card.trigger_option(0);
                let _ = peer2.next_outbound();
                assert!(pump_until(3000, || {
                    resolved_card.disposition() == Some(ApprovalDisposition::Allowed)
                        && !resolved_card.actions_visible()
                }));

                peer2.approval(
                    json!("req-demo-2"),
                    "t-d",
                    "Update heading index in Overview.md",
                );
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.approval_cards().len() == 2
                        && win.inner.panels().agent_panel.phase()
                            == PanelSessionPhase::AwaitingApproval
                }));

                // 展开多步过程组并展开首条工具行输出，清晰展示极细左引导线与嵌套小字输出。
                win.inner.panels().agent_panel.trace_groups()[0].set_expanded(true);
                win.inner.panels().agent_panel.tool_cards()[0].set_expanded(true);
                pump_ms(280);

                let p3 = out_dir.join("03-agent-panel-trace-and-approval-dark.png");
                let (w3, h3, rgba3) =
                    crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p3))
                        .expect("capture 03-agent-panel-trace-and-approval-dark.png");
                let (_luma3, var3) = mean_luminance_and_variance(&rgba3);
                assert!(w3 >= 1000 && h3 >= 700, "unexpected size {w3}x{h3}");
                assert!(
                    var3 > 40.0,
                    "trace-and-approval dark screenshot appears blank (var={var3})"
                );

                for p in [&p1, &p2, &p3] {
                    let meta = std::fs::metadata(p).expect("screenshot exists");
                    assert!(
                        meta.len() > 10_000,
                        "screenshot {} too small ({} bytes)",
                        p.display(),
                        meta.len()
                    );
                }

                apply_color_scheme(ColorSchemeChoice::Light);
                pump_ms(120);
                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

fn collect_text_views(widget: &gtk4::Widget, out: &mut Vec<gtk4::TextView>) {
    if let Some(view) = widget.downcast_ref::<gtk4::TextView>() {
        out.push(view.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        collect_text_views(&c, out);
        child = c.next_sibling();
    }
}

fn assert_transparent_inline(view: &gtk4::TextView, label: &str) {
    assert!(
        view.has_css_class("inline"),
        "{label} must carry the libadwaita `.inline` transparent class"
    );
    assert!(
        !view.has_css_class("view"),
        "{label} must drop GtkTextView's default `.view` class so user-level themes cannot paint it"
    );
}

fn selected_text_present(buffer: &gtk4::TextBuffer) -> bool {
    buffer.selection_bounds().is_some()
}

#[test]
fn l27b_v3_a1_all_transparent_textviews_inline_and_interaction_intact() {
    run_on_gtk_test_thread(
        "l27b_v3_a1_all_transparent_textviews_inline_and_interaction_intact",
        || {
            run_app("org.hortus.test.L27bV3A1", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nBody text.\n").unwrap();
                std::fs::write(vault.join("Target.md"), "# Target\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-v3", "Demo Agent")],
                    "acp-v3",
                    (1240, 800),
                );
                open_and_wait_note(&win, "Alpha.md");
                pump_ms(120);

                let panel = &win.inner.panels().agent_panel;

                // 1. 底部输入框：透明类 + 原生编辑/选中未退化。
                assert_transparent_inline(panel.input_view(), "composer input_view");
                assert!(
                    panel.input_view().is_editable(),
                    "composer input must stay editable"
                );
                {
                    let buf = panel.input_view().buffer();
                    buf.set_text("");
                    buf.insert_at_cursor("hello");
                    buf.insert_at_cursor(" world");
                    let text = buf
                        .text(&buf.start_iter(), &buf.end_iter(), false)
                        .to_string();
                    assert_eq!(text, "hello world", "native input editing must still work");
                    let start = buf.iter_at_offset(0);
                    let end = buf.iter_at_offset(5);
                    buf.select_range(&start, &end);
                    assert!(
                        selected_text_present(&buf),
                        "input selection must remain available"
                    );
                    let cursor = buf.iter_at_offset(0);
                    buf.place_cursor(&cursor);
                }

                // 2. 流式 AssistantMessageCard 轻量 TextView。
                let streaming = AssistantMessageCard::new(Rc::new(|| {}), Rc::new(|_| {}));
                streaming.append_delta("Streaming native text.");
                let streaming_root: gtk4::Widget = streaming.root().clone().upcast();
                let mut views = Vec::new();
                collect_text_views(&streaming_root, &mut views);
                assert_eq!(
                    views.len(),
                    1,
                    "streaming assistant card should expose exactly one prose view"
                );
                assert_transparent_inline(&views[0], "streaming AssistantMessageCard");

                // 3. ThoughtCard 折叠过程 TextView。
                let thought = ThoughtCard::new();
                thought.append_delta("Checking note references.");
                // GtkExpander 仅在展开态把正文挂入控件树，展开后再断言透明度类。
                thought.set_expanded(true);
                let thought_root: gtk4::Widget = thought.root().clone().upcast();
                let mut views = Vec::new();
                collect_text_views(&thought_root, &mut views);
                assert_eq!(views.len(), 1, "thought card should expose one prose view");
                assert_transparent_inline(&views[0], "ThoughtCard");

                // 4. ToolCard 工具输出 TextView。
                let tool = ToolCard::new(&ToolUpdate {
                    turn: TurnId(1),
                    item: ItemId(1),
                    kind: Some("read".into()),
                    title: Some("Read Alpha.md".into()),
                    status: Some("completed".into()),
                    content: Vec::new(),
                    structured_content: Vec::new(),
                });
                tool.set_expanded(true);
                let tool_root: gtk4::Widget = tool.root().clone().upcast();
                let mut views = Vec::new();
                collect_text_views(&tool_root, &mut views);
                assert_eq!(views.len(), 1, "tool card should expose one output view");
                assert_transparent_inline(&views[0], "ToolCard");

                // 5. Agent 富回复：InlineMarkdownSurface 内嵌 hortus-embedded-reading-view 全部透明。
                let (transport, peer) = make_acp_mock("sess-v3-a1", "demo-model-v3");
                panel.set_runtime_factory(MockRuntimeFactory::new([transport]));
                assert!(panel.submit_prompt_text("Render rich sample".into()));
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");
                peer.text(rich_sample_markdown());
                peer.finish(&prompt, "demo-model-v3", 120, 60);
                assert!(pump_until(5000, || {
                    panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                let card = panel.assistant_cards()[0].clone();
                let surface = card.rendered_surface().expect("mounted inline surface");
                let embedded: Vec<_> = surface
                    .text_views()
                    .into_iter()
                    .filter(|(view, _)| view.has_css_class("hortus-embedded-reading-view"))
                    .collect();
                assert!(
                    !embedded.is_empty(),
                    "rich assistant reply must expose embedded reading prose views"
                );
                for (view, _) in &embedded {
                    assert_transparent_inline(view, "InlineMarkdownSurface embedded prose");
                }
                {
                    let buf = &embedded[0].1;
                    let start = buf.iter_at_offset(0);
                    let end = buf.iter_at_offset(5);
                    buf.select_range(&start, &end);
                    assert!(
                        selected_text_present(buf),
                        "rich reply prose selection must remain available"
                    );
                    let cursor = buf.iter_at_offset(0);
                    buf.place_cursor(&cursor);
                }

                // 6. 普通全页阅读视图保持 GtkTextView 默认 `.view`，未被本次收口误伤。
                let plain_views = {
                    let st = win.inner.state.borrow();
                    st.tabs
                        .get("Alpha.md")
                        .and_then(|tab| tab.reading.as_ref())
                        .map(|reading| reading.text_views())
                        .expect("Alpha.md reading surface")
                };
                assert!(
                    plain_views.iter().any(|(view, _)| {
                        view.has_css_class("hortus-reading-view")
                            && view.has_css_class("view")
                            && !view.has_css_class("inline")
                    }),
                    "full-page reading views must keep the default `.view` class"
                );

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_v3_a2_permission_combo_right_group_adjacent_and_narrow_safe() {
    run_on_gtk_test_thread(
        "l27b_v3_a2_permission_combo_right_group_adjacent_and_narrow_safe",
        || {
            run_app("org.hortus.test.L27bV3A2", |app| {
                apply_color_scheme(ColorSchemeChoice::Light);
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nBody.\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-v3-a2", "Demo Agent")],
                    "acp-v3-a2",
                    (1240, 800),
                );
                open_and_wait_note(&win, "Alpha.md");
                win.inner.panels().tool_dock.move_tab(
                    crate::dock::DockTabId::Static(StaticToolKind::Changes),
                    PanelRegion::Left,
                );
                win.inner
                    .panels()
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Agent);
                pump_ms(160);

                let panel = &win.inner.panels().agent_panel;
                let attach = panel.attach_button().clone();
                let perm = panel.perm_button().clone();
                let send = panel.send_stop_button().clone();
                let model = panel.model_button().clone();

                // `+` 附加上下文、权限菜单与发送按钮收口在同一右侧动作组，且顺序为 [+][权限][发送]。
                let group = perm
                    .parent()
                    .and_downcast::<gtk4::Box>()
                    .expect("permission menu button should live inside a horizontal action box");
                assert!(
                    group.has_css_class("hortus-agent-composer-right-actions"),
                    "permission button must be in the right action group"
                );
                assert!(
                    attach
                        .parent()
                        .is_some_and(|p| p.has_css_class("hortus-agent-composer-right-actions")),
                    "attach context button must share the right action group"
                );
                assert!(
                    send.parent()
                        .is_some_and(|p| p.has_css_class("hortus-agent-composer-right-actions")),
                    "send button must share the right action group"
                );
                assert_eq!(
                    group.first_child().as_ref(),
                    Some(attach.upcast_ref::<gtk4::Widget>()),
                    "attach context button must be the first child of the right action group"
                );
                assert!(
                    model
                        .parent()
                        .is_some_and(|p| p.has_css_class("hortus-agent-composer-leading")),
                    "model control must live in the left leading controls box"
                );

                let root: gtk4::Widget = panel.root().clone().upcast();
                assert!(root.width() > 0, "agent panel must be allocated");
                let attach_rect = attach.compute_bounds(&root).expect("attach button bounds");
                let perm_rect = perm
                    .compute_bounds(&root)
                    .expect("permission button bounds");
                let send_rect = send
                    .compute_bounds(&root)
                    .expect("send button allocated bounds");
                let model_rect = model.compute_bounds(&root).expect("model button bounds");
                assert!(
                    attach_rect.x() >= model_rect.x() + model_rect.width() - 1.0,
                    "attach button must sit right of the model control: attach={attach_rect:?} model={model_rect:?}"
                );
                assert!(
                    perm_rect.x() >= attach_rect.x() + attach_rect.width() - 1.0,
                    "permission button must sit right of attach button: perm={perm_rect:?} attach={attach_rect:?}"
                );
                assert!(
                    perm_rect.x() > root.width() as f32 * 0.50,
                    "permission button must occupy the right side (x={}, width={})",
                    perm_rect.x(),
                    root.width()
                );
                let gap = send_rect.x() - (perm_rect.x() + perm_rect.width());
                assert!(
                    (0.0..=12.0).contains(&gap),
                    "permission button must sit directly left of send button (gap={gap})"
                );
                assert!(
                    send_rect.x() + send_rect.width() <= root.width() as f32 + 1.0,
                    "send button must stay inside the composer"
                );
                assert!(
                    perm_rect.y() < send_rect.y() + send_rect.height()
                        && send_rect.y() < perm_rect.y() + perm_rect.height(),
                    "permission button and send button must share one action row"
                );

                // 18px 正文字号下最小自然宽度仍 <= 180px。
                let mut cfg = win
                    .inner
                    .state
                    .borrow()
                    .services
                    .as_ref()
                    .unwrap()
                    .config
                    .snapshot();
                cfg.font_size = 18.0;
                win.inner.apply_config_update(&cfg);
                pump_ms(180);
                let (min_w, _, _, _) = panel.root().measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    min_w <= MIN_SIDEBAR_WIDTH as i32,
                    "AgentPanel min natural width with 18px font must stay <= 180px (got {min_w})"
                );

                // 右侧栏缩到 180px 后，右侧动作组仍不溢出且保持相邻。
                for target_w in [320.0, 240.0, MIN_SIDEBAR_WIDTH] {
                    win.inner.apply_sidebar_widths(240.0, target_w);
                    pump_ms(150);
                }
                let actual_right_w = win.inner.current_sidebar_width(PanelRegion::Right);
                assert!(
                    actual_right_w <= MIN_SIDEBAR_WIDTH + 6.0,
                    "AgentPanel must shrink to 180px with the right action group (got {actual_right_w})"
                );
                pump_ms(120);
                let perm_rect = perm
                    .compute_bounds(&root)
                    .expect("narrow permission bounds");
                let send_rect = send.compute_bounds(&root).expect("narrow send bounds");
                let gap = send_rect.x() - (perm_rect.x() + perm_rect.width());
                assert!(
                    (0.0..=12.0).contains(&gap),
                    "narrow layout must keep permission dropdown adjacent to send (gap={gap})"
                );
                assert!(
                    send_rect.x() + send_rect.width() <= root.width() as f32 + 1.0,
                    "narrow layout must not overflow the composer (send_right={}, width={})",
                    send_rect.x() + send_rect.width(),
                    root.width()
                );

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[cfg(feature = "automation")]
#[test]
fn l27b_v3_a3_capture_light_dark_evidence() {
    run_on_gtk_test_thread("l27b_v3_a3_capture_light_dark_evidence", || {
        run_app("org.hortus.test.L27bV3A3", |app| {
            apply_color_scheme(ColorSchemeChoice::Light);
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("demo-notes");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Overview.md"),
                concat!(
                    "# Hortus Native Workspace\n\n",
                    "Hortus keeps local Markdown notes fast and self-contained with native rendering.\n\n",
                    "## Highlights\n\n",
                    "- Native reading and editing without WebView\n",
                    "- Inline math $f(x) = \\sum_{k=0}^{n} a_k x^k$ and local Mermaid graphs\n",
                    "- Cross-links such as [[DesignNotes]] and #architecture\n\n",
                    "```rust\n",
                    "pub fn clamp_sidebar(width: f64) -> f64 {\n",
                    "    width.clamp(180.0, 480.0)\n",
                    "}\n",
                    "```\n"
                ),
            )
            .unwrap();
            std::fs::write(
                vault.join("DesignNotes.md"),
                "# Design Notes\n\nNative GTK4 + libadwaita components for #architecture.\n",
            )
            .unwrap();

            let out_dir = std::env::var("HORTUS_L27B_V3_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let (_core, win) = open_window_with_vault(
                app,
                &tmp.path().join("cfg"),
                &tmp.path().join("data"),
                &vault,
                vec![demo_acp_profile("acp-v3-a3", "Demo Agent")],
                "acp-v3-a3",
                (1400, 1020),
            );
            win.inner.apply_sidebar_widths(220.0, 420.0);
            open_and_wait_note(&win, "Overview.md");
            pump_ms(150);

            let (transport, peer) = make_acp_mock("sess-v3-a3", "demo-model-v3");
            win.inner
                .panels()
                .agent_panel
                .set_runtime_factory(MockRuntimeFactory::new([transport]));
            win.inner
                .panels()
                .agent_panel
                .add_note_button()
                .emit_clicked();
            assert!(
                win.inner
                    .panels()
                    .agent_panel
                    .submit_prompt_text("Summarize this note with a diagram and table.".into())
            );
            let _ = peer.expect_call("initialize");
            let _ = peer.expect_call("session/new");
            let prompt = peer.expect_call("session/prompt");
            peer.text(rich_sample_markdown());
            peer.finish(&prompt, "demo-model-v3", 300, 150);
            assert!(pump_until(5000, || {
                win.inner
                    .panels()
                    .agent_panel
                    .assistant_cards()
                    .first()
                    .is_some_and(|c| c.is_rich_rendered())
            }));
            win.inner
                .panels()
                .agent_panel
                .input_view()
                .buffer()
                .set_text("Summarize the open note into three action items for tomorrow's review.");
            pump_ms(260);

            // 01: 浅色主题下回复正文与底部输入框零嵌套黑框。
            let p1 = out_dir.join("01-agent-panel-light.png");
            let (w1, h1, rgba1) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p1))
                    .expect("capture 01-agent-panel-light.png");
            let (luma1, var1) = mean_luminance_and_variance(&rgba1);
            assert!(w1 >= 1000 && h1 >= 700, "unexpected size {w1}x{h1}");
            assert!(
                var1 > 80.0,
                "light agent screenshot appears blank (var={var1})"
            );

            // 02: 深色主题下回复正文与底部输入框零嵌套黑框。
            let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();
            let gen_dark = card.current_render_generation();
            apply_color_scheme(ColorSchemeChoice::Dark);
            assert!(pump_until(4000, || {
                card.current_render_generation() > gen_dark && card.is_rich_rendered()
            }));
            pump_ms(260);
            let p2 = out_dir.join("02-agent-panel-dark.png");
            let (w2, h2, rgba2) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p2))
                    .expect("capture 02-agent-panel-dark.png");
            let (luma2, var2) = mean_luminance_and_variance(&rgba2);
            assert!(w2 >= 1000 && h2 >= 700, "unexpected size {w2}x{h2}");
            assert!(
                var2 > 40.0,
                "dark agent screenshot appears blank (var={var2})"
            );
            assert!(
                luma1 - luma2 > 60.0,
                "expected light luma ({luma1:.1}) significantly brighter than dark ({luma2:.1})"
            );

            for p in [&p1, &p2] {
                let meta = std::fs::metadata(p).expect("screenshot exists");
                assert!(
                    meta.len() > 10_000,
                    "screenshot {} too small ({} bytes)",
                    p.display(),
                    meta.len()
                );
            }

            apply_color_scheme(ColorSchemeChoice::Light);
            pump_ms(120);
            close_window_and_verify_zero_leaks(win);
        });
    });
}

#[test]
fn l27b_v4_a1_topbar_three_actions_more_menu_and_on_demand_status_dot() {
    run_on_gtk_test_thread(
        "l27b_v4_a1_topbar_three_actions_more_menu_and_on_demand_status_dot",
        || {
            run_app("org.hortus.test.L27bV4A1", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nBody.\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-v4-a1", "Demo Agent")],
                    "acp-v4-a1",
                    (1240, 800),
                );
                pump_ms(100);

                // 1. 校验新增图标在当前主题中真实存在。
                let display = gtk4::gdk::Display::default().expect("gdk display");
                let theme = gtk4::IconTheme::for_display(&display);
                for icon_name in [
                    "view-more-symbolic",
                    "system-run-symbolic",
                    "document-new-symbolic",
                    "document-open-recent-symbolic",
                    "document-edit-symbolic",
                    "utilities-terminal-symbolic",
                ] {
                    assert!(
                        theme.has_icon(icon_name),
                        "expected symbolic icon `{icon_name}` to exist in icon theme"
                    );
                }

                let panel = &win.inner.panels().agent_panel;

                // 2. 顶栏右侧动作组严格收敛为 3 枚按钮（新建、历史、⋯ 更多操作）。
                let actions = visible_direct_children(panel.topbar_actions_box());
                assert_eq!(
                    actions.len(),
                    3,
                    "topbar right actions must contain strictly 3 buttons (new, history, more)"
                );
                assert!(
                    actions[0].downcast_ref::<gtk4::Button>().is_some(),
                    "first topbar action must be New Session Button"
                );
                assert!(
                    actions[1].downcast_ref::<gtk4::MenuButton>().is_some(),
                    "second topbar action must be History MenuButton"
                );
                let more_btn = actions[2]
                    .downcast_ref::<gtk4::MenuButton>()
                    .expect("third topbar action must be More MenuButton");
                assert_eq!(
                    more_btn.icon_name().as_deref(),
                    Some("view-more-symbolic"),
                    "more button must use view-more-symbolic"
                );
                assert_eq!(
                    panel.more_menu_button().icon_name().as_deref(),
                    Some("view-more-symbolic")
                );

                // 3. 空闲态 status_dot 不可见；各瞬态与异常态可见；Ready 态恢复隐藏且保留 tooltip 模型信息。
                assert_eq!(panel.phase(), PanelSessionPhase::Idle);
                assert!(
                    !panel.status_dot_visible(),
                    "status_dot must be hidden in Idle phase"
                );
                assert!(!panel.phase_hint_visible());

                for active_phase in [
                    PanelSessionPhase::Snapshotting,
                    PanelSessionPhase::Connecting,
                    PanelSessionPhase::Running,
                    PanelSessionPhase::AwaitingApproval,
                    PanelSessionPhase::Cancelling,
                    PanelSessionPhase::Failed,
                    PanelSessionPhase::Exited,
                ] {
                    panel.set_phase_for_test(active_phase);
                    assert!(
                        panel.status_dot_visible(),
                        "status_dot must be visible in {active_phase:?} phase"
                    );
                    assert!(
                        panel.phase_hint_visible(),
                        "phase_hint must be visible in {active_phase:?} phase"
                    );
                }
                panel.set_phase_for_test(PanelSessionPhase::Idle);
                assert!(!panel.status_dot_visible());

                // 真实 mock 会话流转：Running 显示圆点 -> Ready 隐藏圆点且 status_box 与 profile_combo tooltip 均含模型名。
                let (transport, peer) = make_acp_mock("sess-v4-a1", "demo-model-v4");
                panel.set_runtime_factory(MockRuntimeFactory::new([transport]));
                assert!(panel.submit_prompt_text("Check phase dot".into()));
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");
                assert!(
                    pump_until(3000, || panel.phase() == PanelSessionPhase::Running),
                    "session should enter Running phase"
                );
                assert!(
                    panel.status_dot_visible(),
                    "status_dot must be visible while Running"
                );

                peer.approval(json!("req-v4-dot"), "tool-dot", "Inspect Alpha.md");
                assert!(pump_until(3000, || {
                    panel.phase() == PanelSessionPhase::AwaitingApproval
                }));
                assert!(
                    panel.status_dot_visible(),
                    "status_dot must be visible while AwaitingApproval"
                );
                panel.approval_cards()[0].trigger_option(0);
                let _ = peer.next_outbound();
                peer.text("Done.");
                peer.finish(&prompt, "demo-model-v4", 40, 20);
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                }));
                assert!(
                    !panel.status_dot_visible(),
                    "status_dot must be hidden in Ready phase"
                );
                assert!(
                    !panel.phase_hint_visible(),
                    "phase_hint must be hidden in Ready phase"
                );
                let status_tip = panel
                    .status_box()
                    .tooltip_text()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let combo_tip = panel
                    .profile_combo()
                    .tooltip_text()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                assert!(
                    status_tip.contains("demo-model-v4") && combo_tip.contains("demo-model-v4"),
                    "status_box ({status_tip:?}) and profile_combo ({combo_tip:?}) tooltips must keep confirmed model name"
                );

                // 4. 校验 ⋯ 更多菜单的 2 条回调（查看改动 / Agent 设置）独立可触发且无旧终端兜底项。
                let standalone = crate::agent::AgentPanel::new();
                let changes_hits = Rc::new(std::cell::Cell::new(0usize));
                let settings_hits = Rc::new(std::cell::Cell::new(0usize));
                standalone.set_callbacks(crate::agent::AgentPanelCallbacks {
                    on_open_settings: {
                        let c = Rc::clone(&settings_hits);
                        Rc::new(move || c.set(c.get() + 1))
                    },
                    on_open_changes: {
                        let c = Rc::clone(&changes_hits);
                        Rc::new(move || c.set(c.get() + 1))
                    },
                    on_changes_dirty: Rc::new(|| {}),
                    on_turn_settled: Rc::new(|| {}),
                    on_toast: Rc::new(|_| {}),
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_query_active_note: Rc::new(|| None),
                    on_query_active_selection: Rc::new(|| None),
                    on_insert_reply: Rc::new(|_| {}),
                });
                let (btn_changes, btn_settings) = standalone.more_menu_buttons();
                btn_changes.emit_clicked();
                btn_settings.emit_clicked();
                assert_eq!(
                    changes_hits.get(),
                    1,
                    "more menu must trigger on_open_changes"
                );
                assert_eq!(
                    settings_hits.get(),
                    1,
                    "more menu must trigger on_open_settings"
                );
                let weak_standalone = standalone.downgrade();
                standalone.teardown();
                drop(standalone);
                assert_eq!(
                    weak_standalone.strong_count(),
                    0,
                    "standalone AgentPanel with more menu must drop with zero leaks"
                );

                // 同时在主窗验证 ⋯ 菜单「查看改动」真实联动窗口。
                let (win_changes_btn, _win_settings_btn) = panel.more_menu_buttons();
                win_changes_btn.emit_clicked();
                assert!(
                    pump_until(2000, || {
                        win.inner.is_static_tool_visible(StaticToolKind::Changes)
                    }),
                    "more menu Open Changes must activate Changes panel"
                );

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[test]
fn l27b_v4_a2_spacing_left_alignment_welcome_state_and_180px_narrow_floor() {
    run_on_gtk_test_thread(
        "l27b_v4_a2_spacing_left_alignment_welcome_state_and_180px_narrow_floor",
        || {
            run_app("org.hortus.test.L27bV4A2", |app| {
                apply_color_scheme(ColorSchemeChoice::Light);
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n\nBody.\n").unwrap();
                std::fs::write(vault.join("Target.md"), "# Target\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-v4-a2", "Demo Agent")],
                    "acp-v4-a2",
                    (1240, 800),
                );
                open_and_wait_note(&win, "Alpha.md");
                pump_ms(120);

                let panel = &win.inner.panels().agent_panel;

                // 1. 空会话居中欢迎区：初始可见且垂直/水平居中、包含 system-run-symbolic 图标与欢迎文案。
                let welcome = panel.welcome_box();
                assert!(
                    welcome.is_visible(),
                    "empty session must show centered welcome container"
                );
                assert!(welcome.vexpands(), "welcome_box must set vexpand(true)");
                assert_eq!(welcome.valign(), gtk4::Align::Center);
                assert_eq!(welcome.halign(), gtk4::Align::Center);
                let first_welcome_child = welcome
                    .first_child()
                    .and_downcast::<gtk4::Image>()
                    .expect("welcome_box should start with symbolic icon");
                assert_eq!(
                    first_welcome_child.icon_name().as_deref(),
                    Some("system-run-symbolic")
                );
                assert_eq!(first_welcome_child.pixel_size(), 28);

                // 2. 输入框最小高度收敛在 28..=32（保持 max_content_height == 140 自动增高）、
                //    保持 inline && !view 零黑框、占位文字与首行光标垂直重合，且权限选择器稳居右下紧邻发送按钮。
                let min_h = panel.input_scroll().min_content_height();
                assert!(
                    (28..=32).contains(&min_h),
                    "input_scroll min_content_height must be in 28..=32 (got {min_h})"
                );
                assert_eq!(
                    panel.input_scroll().max_content_height(),
                    140,
                    "input_scroll max_content_height must stay 140"
                );
                assert_transparent_inline(panel.input_view(), "l28 agent composer input_view");
                let input_overlay = panel
                    .input_scroll()
                    .parent()
                    .expect("input_scroll parent should be input_overlay");
                let composer_card = input_overlay
                    .parent()
                    .expect("input_overlay parent should be composer_card");
                let card_h = composer_card.height();
                let card_bounds = composer_card
                    .compute_bounds(panel.root())
                    .expect("composer_card bounds");
                let scroll_h = panel.input_scroll().height();
                let start_iter = panel.input_view().buffer().start_iter();
                let iter_rect = panel.input_view().iter_location(&start_iter);
                let (_wx, caret_wy) = panel.input_view().buffer_to_window_coords(
                    gtk4::TextWindowType::Widget,
                    iter_rect.x(),
                    iter_rect.y(),
                );
                let view_bounds = panel
                    .input_view()
                    .compute_bounds(&input_overlay)
                    .expect("input_view bounds");
                let ph_bounds = panel
                    .placeholder_label()
                    .compute_bounds(&input_overlay)
                    .expect("placeholder bounds");
                let (_ph_ox, ph_oy) = panel.placeholder_label().layout_offsets();
                let caret_y = view_bounds.y() + caret_wy as f32;
                let placeholder_y = ph_bounds.y() + ph_oy as f32;
                eprintln!(
                    "L28 composer metrics: card_h={card_h} card_bounds_h={:.1} input_scroll_h={scroll_h} iter_h={} caret_y={caret_y:.1} placeholder_y={placeholder_y:.1}",
                    card_bounds.height(),
                    iter_rect.height(),
                );
                assert!(
                    (28..=36).contains(&scroll_h),
                    "empty/single-line input_scroll height should stay compact near min_content_height=30 (got {scroll_h})"
                );
                assert!(
                    (74.0..=88.0).contains(&card_bounds.height()),
                    "empty/single-line composer card height should be compact (~78-84px, got {:.1})",
                    card_bounds.height()
                );
                assert!(
                    (caret_y - placeholder_y).abs() <= 2.5,
                    "first-line caret ({caret_y:.1}) and placeholder ({placeholder_y:.1}) should align vertically"
                );
                // 多行输入平滑增高，清空后回落紧凑高度并恢复占位提示。
                panel
                    .input_view()
                    .buffer()
                    .set_text("Line 1\nLine 2\nLine 3\nLine 4");
                pump_ms(60);
                let multi_scroll_h = panel.input_scroll().height();
                assert!(
                    multi_scroll_h > scroll_h + 24 && multi_scroll_h <= 144,
                    "multi-line input should grow smoothly up to max_content_height=140 (single={scroll_h}, multi={multi_scroll_h})"
                );
                assert!(!panel.placeholder_visible());
                panel.input_view().buffer().set_text("");
                pump_ms(60);
                assert!(
                    (28..=36).contains(&panel.input_scroll().height()),
                    "clearing input should restore compact height (got {})",
                    panel.input_scroll().height()
                );
                assert!(panel.placeholder_visible());
                let root_widget: gtk4::Widget = panel.root().clone().upcast();
                let perm_rect = panel
                    .perm_button()
                    .compute_bounds(&root_widget)
                    .expect("perm bounds");
                let send_rect = panel
                    .send_stop_button()
                    .compute_bounds(&root_widget)
                    .expect("send bounds");
                let gap = send_rect.x() - (perm_rect.x() + perm_rect.width());
                assert!(
                    (0.0..=12.0).contains(&gap),
                    "perm_button must stay directly left of send button (gap={gap})"
                );

                // 3. 发送后隐藏欢迎区；富回复内嵌入式阅读 TextView 左右边距均为 0 且保持 inline && !view，并与代码块左缘对齐。
                let (transport, peer) = make_acp_mock("sess-v4-a2", "demo-model-v4");
                panel.set_runtime_factory(MockRuntimeFactory::new([transport]));
                assert!(panel.submit_prompt_text("Check left baseline".into()));
                assert!(
                    !panel.welcome_box().is_visible(),
                    "welcome_box must hide once user sends a message"
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");
                peer.text(rich_sample_markdown());
                peer.finish(&prompt, "demo-model-v4", 120, 60);
                assert!(pump_until(5000, || {
                    panel
                        .assistant_cards()
                        .first()
                        .is_some_and(|c| c.is_rich_rendered())
                }));
                pump_ms(120);

                let card = panel.assistant_cards()[0].clone();
                let surface = card.rendered_surface().expect("mounted inline surface");
                let embedded: Vec<_> = surface
                    .text_views()
                    .into_iter()
                    .filter(|(v, _)| v.has_css_class("hortus-embedded-reading-view"))
                    .collect();
                assert!(!embedded.is_empty());
                for (view, _) in &embedded {
                    assert_transparent_inline(view, "v4 agent embedded prose");
                    assert_eq!(
                        view.left_margin(),
                        0,
                        "agent embedded reading TextView must set left_margin == 0"
                    );
                    assert_eq!(
                        view.right_margin(),
                        0,
                        "agent embedded reading TextView must set right_margin == 0"
                    );
                }

                // 验证正文 TextView 与代码块卡片左缘对齐在同一左侧基线上（<= 1px）。
                let text_bounds = embedded[0]
                    .0
                    .compute_bounds(card.root())
                    .expect("text view bounds");
                let code_bounds = surface.code_block_cards()[0]
                    .widget()
                    .compute_bounds(card.root())
                    .expect("code block bounds");
                assert!(
                    (text_bounds.x() - code_bounds.x()).abs() <= 1.0,
                    "prose left ({}) must align with code card left ({})",
                    text_bounds.x(),
                    code_bounds.x()
                );

                // 4. 18px 字号下 AgentPanel 最小自然宽度仍严格 <= 180px。
                let mut cfg = win
                    .inner
                    .state
                    .borrow()
                    .services
                    .as_ref()
                    .unwrap()
                    .config
                    .snapshot();
                cfg.font_size = 18.0;
                win.inner.apply_config_update(&cfg);
                pump_ms(180);
                let (min_w, _, _, _) = panel.root().measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    min_w <= MIN_SIDEBAR_WIDTH as i32,
                    "AgentPanel min natural width at 18px font must remain <= 180px (got {min_w})"
                );

                // 5. 新建会话后欢迎区恢复可见。
                panel.new_session();
                pump_ms(60);
                assert!(
                    panel.welcome_box().is_visible(),
                    "new_session must restore centered welcome_box"
                );

                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[cfg(feature = "automation")]
#[test]
fn l27b_v4_a3_capture_light_dark_evidence() {
    run_on_gtk_test_thread("l27b_v4_a3_capture_light_dark_evidence", || {
        run_app("org.hortus.test.L27bV4A3", |app| {
            apply_color_scheme(ColorSchemeChoice::Light);
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("demo-notes");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Overview.md"),
                concat!(
                    "# Hortus Native Workspace\n\n",
                    "Hortus keeps local Markdown notes fast and self-contained with native rendering.\n\n",
                    "## Highlights\n\n",
                    "- Native reading and editing without WebView\n",
                    "- Inline math $f(x) = \\sum_{k=0}^{n} a_k x^k$ and local Mermaid graphs\n",
                    "- Cross-links such as [[DesignNotes]] and #architecture\n\n",
                    "```rust\n",
                    "pub fn clamp_sidebar(width: f64) -> f64 {\n",
                    "    width.clamp(180.0, 480.0)\n",
                    "}\n",
                    "```\n"
                ),
            )
            .unwrap();
            std::fs::write(
                vault.join("DesignNotes.md"),
                "# Design Notes\n\nNative GTK4 + libadwaita components for #architecture.\n",
            )
            .unwrap();

            let out_dir = std::env::var("HORTUS_L27B_V4_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let (_core, win) = open_window_with_vault(
                app,
                &tmp.path().join("cfg"),
                &tmp.path().join("data"),
                &vault,
                vec![demo_acp_profile("acp-v4-a3", "Demo Agent")],
                "acp-v4-a3",
                (1400, 1020),
            );
            win.inner.apply_sidebar_widths(220.0, 420.0);
            open_and_wait_note(&win, "Overview.md");
            pump_ms(150);

            let (transport, peer) = make_acp_mock("sess-v4-a3", "demo-model-v4");
            win.inner
                .panels()
                .agent_panel
                .set_runtime_factory(MockRuntimeFactory::new([transport]));
            win.inner
                .panels()
                .agent_panel
                .add_note_button()
                .emit_clicked();
            assert!(
                win.inner
                    .panels()
                    .agent_panel
                    .submit_prompt_text("Summarize this note with a diagram and table.".into())
            );
            let _ = peer.expect_call("initialize");
            let _ = peer.expect_call("session/new");
            let prompt = peer.expect_call("session/prompt");
            peer.text(rich_sample_markdown());
            peer.finish(&prompt, "demo-model-v4", 300, 150);
            assert!(pump_until(5000, || {
                win.inner
                    .panels()
                    .agent_panel
                    .assistant_cards()
                    .first()
                    .is_some_and(|c| c.is_rich_rendered())
            }));
            win.inner
                .panels()
                .agent_panel
                .input_view()
                .buffer()
                .set_text("Summarize the open note into three action items for tomorrow's review.");
            pump_ms(260);

            // 01: 浅色终版精修截图
            let p1 = out_dir.join("01-agent-panel-light.png");
            let (w1, h1, rgba1) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p1))
                    .expect("capture 01-agent-panel-light.png");
            let (luma1, var1) = mean_luminance_and_variance(&rgba1);
            assert!(w1 >= 1000 && h1 >= 700, "unexpected size {w1}x{h1}");
            assert!(
                var1 > 80.0,
                "light agent screenshot appears blank (var={var1})"
            );

            // 02: 深色终版精修截图
            let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();
            let gen_dark = card.current_render_generation();
            apply_color_scheme(ColorSchemeChoice::Dark);
            assert!(pump_until(4000, || {
                card.current_render_generation() > gen_dark && card.is_rich_rendered()
            }));
            pump_ms(260);
            let p2 = out_dir.join("02-agent-panel-dark.png");
            let (w2, h2, rgba2) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p2))
                    .expect("capture 02-agent-panel-dark.png");
            let (luma2, var2) = mean_luminance_and_variance(&rgba2);
            assert!(w2 >= 1000 && h2 >= 700, "unexpected size {w2}x{h2}");
            assert!(
                var2 > 40.0,
                "dark agent screenshot appears blank (var={var2})"
            );
            assert!(
                luma1 - luma2 > 60.0,
                "expected light luma ({luma1:.1}) significantly brighter than dark ({luma2:.1})"
            );

            for p in [&p1, &p2] {
                let meta = std::fs::metadata(p).expect("screenshot exists");
                assert!(
                    meta.len() > 10_000,
                    "screenshot {} too small ({} bytes)",
                    p.display(),
                    meta.len()
                );
            }

            apply_color_scheme(ColorSchemeChoice::Light);
            pump_ms(120);
            close_window_and_verify_zero_leaks(win);
        });
    });
}

#[cfg(feature = "automation")]
#[test]
fn l28_a3_capture_headerbar_and_agent_light_dark() {
    run_on_gtk_test_thread("l28_a3_capture_headerbar_and_agent_light_dark", || {
        run_app("org.hortus.test.L28A3", |app| {
            apply_color_scheme(ColorSchemeChoice::Light);
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("demo-notes");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Overview.md"),
                concat!(
                    "# Hortus Native Workspace\n\n",
                    "Hortus keeps local Markdown notes fast and self-contained with native rendering.\n\n",
                    "## Highlights\n\n",
                    "- Native reading and editing without WebView\n",
                    "- Inline math $f(x) = \\sum_{k=0}^{n} a_k x^k$ and local Mermaid graphs\n",
                    "- Cross-links such as [[DesignNotes]] and #architecture\n\n",
                    "```rust\n",
                    "pub fn clamp_sidebar(width: f64) -> f64 {\n",
                    "    width.clamp(180.0, 480.0)\n",
                    "}\n",
                    "```\n"
                ),
            )
            .unwrap();
            std::fs::write(
                vault.join("DesignNotes.md"),
                "# Design Notes\n\nNative GTK4 + libadwaita components for #architecture.\n",
            )
            .unwrap();

            let out_dir = std::env::var("HORTUS_L28_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let (_core, win) = open_window_with_vault(
                app,
                &tmp.path().join("cfg"),
                &tmp.path().join("data"),
                &vault,
                vec![demo_acp_profile("acp-l28-a3", "Demo Agent")],
                "acp-l28-a3",
                (1400, 1020),
            );
            win.inner.apply_sidebar_widths(220.0, 420.0);
            open_and_wait_note(&win, "Overview.md");
            pump_ms(150);

            let (transport, peer) = make_acp_mock("sess-l28-a3", "demo-model-l28");
            win.inner
                .panels()
                .agent_panel
                .set_runtime_factory(MockRuntimeFactory::new([transport]));
            win.inner
                .panels()
                .agent_panel
                .add_note_button()
                .emit_clicked();
            assert!(
                win.inner
                    .panels()
                    .agent_panel
                    .submit_prompt_text("Summarize this note with a diagram and table.".into())
            );
            let _ = peer.expect_call("initialize");
            let _ = peer.expect_call("session/new");
            let prompt = peer.expect_call("session/prompt");
            peer.text(rich_sample_markdown());
            peer.finish(&prompt, "demo-model-l28", 300, 150);
            assert!(pump_until(5000, || {
                win.inner
                    .panels()
                    .agent_panel
                    .assistant_cards()
                    .first()
                    .is_some_and(|c| c.is_rich_rendered())
            }));
            // 单行输入文本，清晰展示紧凑单行输入卡片高度与文字垂直居中效果
            win.inner
                .panels()
                .agent_panel
                .input_view()
                .buffer()
                .set_text("Summarize this note in three bullets.");
            pump_ms(260);

            // 01: 浅色完整窗口截图（对称顶栏 + 清爽侧栏标签条 + 紧凑 Agent 输入框）
            let p1 = out_dir.join("01-headerbar-and-agent-light.png");
            let (w1, h1, rgba1) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p1))
                    .expect("capture 01-headerbar-and-agent-light.png");
            let (luma1, var1) = mean_luminance_and_variance(&rgba1);
            assert!(w1 >= 1000 && h1 >= 700, "unexpected size {w1}x{h1}");
            assert!(
                var1 > 80.0,
                "light L28 screenshot appears blank (var={var1})"
            );

            // 02: 深色完整窗口截图
            let card = win.inner.panels().agent_panel.assistant_cards()[0].clone();
            let gen_dark = card.current_render_generation();
            apply_color_scheme(ColorSchemeChoice::Dark);
            assert!(pump_until(4000, || {
                card.current_render_generation() > gen_dark && card.is_rich_rendered()
            }));
            pump_ms(260);
            let p2 = out_dir.join("02-headerbar-and-agent-dark.png");
            let (w2, h2, rgba2) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p2))
                    .expect("capture 02-headerbar-and-agent-dark.png");
            let (luma2, var2) = mean_luminance_and_variance(&rgba2);
            assert!(w2 >= 1000 && h2 >= 700, "unexpected size {w2}x{h2}");
            assert!(
                var2 > 40.0,
                "dark L28 screenshot appears blank (var={var2})"
            );
            assert!(
                luma1 - luma2 > 60.0,
                "expected light luma ({luma1:.1}) significantly brighter than dark ({luma2:.1})"
            );

            for p in [&p1, &p2] {
                let meta = std::fs::metadata(p).expect("screenshot exists");
                assert!(
                    meta.len() > 10_000,
                    "screenshot {} too small ({} bytes)",
                    p.display(),
                    meta.len()
                );
            }

            apply_color_scheme(ColorSchemeChoice::Light);
            pump_ms(120);
            close_window_and_verify_zero_leaks(win);
        });
    });
}

#[test]
fn l28_v2_a1_minimal_inline_approval_four_and_two_options_and_narrow_width() {
    run_on_gtk_test_thread(
        "l28_v2_a1_minimal_inline_approval_four_and_two_options_and_narrow_width",
        || {
            run_app("org.hortus.test.L28V2A1", |app| {
                apply_color_scheme(ColorSchemeChoice::Dark);
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Overview.md"), "# Overview\n\nBody.\n").unwrap();

                let (_core, win) = open_window_with_vault(
                    app,
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![demo_acp_profile("acp-l28-v2-a1", "Demo Agent")],
                    "acp-l28-v2-a1",
                    (1320, 860),
                );
                open_and_wait_note(&win, "Overview.md");
                win.inner.panels().tool_dock.move_tab(
                    crate::dock::DockTabId::Static(StaticToolKind::Changes),
                    PanelRegion::Left,
                );
                win.inner
                    .panels()
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Agent);
                win.inner.apply_sidebar_widths(220.0, 380.0);
                pump_ms(120);

                let (transport, peer) = make_acp_mock("sess-l28-v2-a1", "demo-model-l28-v2");
                win.inner
                    .panels()
                    .agent_panel
                    .set_runtime_factory(MockRuntimeFactory::new([transport]));
                win.inner
                    .panels()
                    .agent_panel
                    .set_permission_mode_for_test(PermissionMode::Interactive);

                assert!(
                    win.inner
                        .panels()
                        .agent_panel
                        .submit_prompt_text("Run approval command checks".into())
                );
                let _ = peer.expect_call("initialize");
                let _ = peer.expect_call("session/new");
                let prompt = peer.expect_call("session/prompt");

                // 1. 4 选项请求：仅显示左 ✓/× + 右 Always allow（绝无 Always reject），单行不折行，18px 下保持 <= 180px。
                let cmd = "echo \"approval test\" && date -u +\"%Y-%m-%dT%H:%M:%SZ\"";
                peer.approval_four_options(json!("req-4-allow"), "tool-1", cmd);
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::AwaitingApproval
                        && win.inner.panels().agent_panel.approval_cards().len() == 1
                }));
                pump_ms(100);

                let card1 = win.inner.panels().agent_panel.approval_cards()[0].clone();
                assert!(card1.root().has_css_class("hortus-agent-approval-card"));
                assert!(!card1.status_visible());
                assert!(
                    card1
                        .title_label()
                        .has_css_class("hortus-agent-approval-command")
                );
                assert_eq!(
                    card1.button_labels(),
                    vec!["Allow once", "Always allow", "Reject", "Always reject"]
                );
                let btns1 = card1.visible_action_buttons();
                assert_eq!(
                    btns1.len(),
                    3,
                    "4-option approval must render only ✓, ×, and Always allow"
                );
                assert_eq!(
                    btns1[0].icon_name().as_deref(),
                    Some("object-select-symbolic")
                );
                assert_eq!(
                    btns1[1].icon_name().as_deref(),
                    Some("window-close-symbolic")
                );
                let always_lbl1 = btns1[2]
                    .child()
                    .and_downcast::<gtk4::Label>()
                    .expect("Always allow label");
                assert_eq!(always_lbl1.text(), "Always allow");

                // 校验单行排布：✓ 与 × 位于左侧，Always allow 位于右侧，三枚控件同一水平行零折行。
                let row_w: gtk4::Widget = card1.actions_row().clone().upcast();
                let b_allow = btns1[0].compute_bounds(&row_w).expect("allow bounds");
                let b_deny = btns1[1].compute_bounds(&row_w).expect("deny bounds");
                let b_always = btns1[2].compute_bounds(&row_w).expect("always bounds");
                assert!(
                    b_deny.x() > b_allow.x() + b_allow.width() - 1.0,
                    "× must sit right of ✓: allow={b_allow:?} deny={b_deny:?}"
                );
                assert!(
                    b_always.x() > b_deny.x() + b_deny.width() + 20.0,
                    "Always allow must be pushed to the right side: deny={b_deny:?} always={b_always:?}"
                );
                assert!(
                    (b_allow.y() - b_deny.y()).abs() <= 4.0
                        && (b_allow.y() - b_always.y()).abs() <= 4.0,
                    "✓, ×, Always allow must stay on a single horizontal line: allow={b_allow:?} deny={b_deny:?} always={b_always:?}"
                );

                // 18px 正文字号下待确认 4 选项审批块本身最小宽度（含消息流左右 28px 外边距）严格 <= 180px，
                // 绝不因 Always allow 按钮撑破窄侧栏下限。
                let mut cfg = win
                    .inner
                    .state
                    .borrow()
                    .services
                    .as_ref()
                    .unwrap()
                    .config
                    .snapshot();
                cfg.font_size = 18.0;
                win.inner.apply_config_update(&cfg);
                pump_ms(140);
                let (card_min_w, _, _, _) = card1.root().measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    card_min_w + 28 <= MIN_SIDEBAR_WIDTH as i32,
                    "pending 4-option ApprovalCard (+ 28px messages margins) at 18px must stay <= 180px (got card_min_w={card_min_w})"
                );
                let (row_min_w, _, _, _) = card1
                    .actions_row()
                    .measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    row_min_w + 44 <= MIN_SIDEBAR_WIDTH as i32,
                    "minimal approval action row at 18px must stay narrow-safe (got row_min_w={row_min_w})"
                );
                cfg.font_size = 15.0;
                win.inner.apply_config_update(&cfg);
                pump_ms(80);

                // 点击 ✓ -> 派发 allow-once 并收口为单行态
                btns1[0].emit_clicked();
                assert!(!card1.any_button_sensitive());
                let resp1 = peer.next_outbound();
                assert_eq!(
                    resp1["result"]["outcome"]["optionId"],
                    json!("allow-once"),
                    "clicking ✓ must select allow-once"
                );
                assert!(pump_until(3000, || {
                    card1.disposition() == Some(ApprovalDisposition::Allowed)
                        && card1.is_resolved_compact()
                }));

                // 2. 点击 × -> 派发 reject-once 并收口为 Denied 单行态
                peer.approval_four_options(json!("req-4-reject"), "tool-2", "rm -rf /tmp/demo");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.approval_cards().len() == 2
                }));
                let card2 = win.inner.panels().agent_panel.approval_cards()[1].clone();
                let btns2 = card2.visible_action_buttons();
                assert_eq!(btns2.len(), 3);
                btns2[1].emit_clicked();
                assert!(!card2.any_button_sensitive());
                let resp2 = peer.next_outbound();
                assert_eq!(
                    resp2["result"]["outcome"]["optionId"],
                    json!("reject-once"),
                    "clicking × must select reject-once"
                );
                assert!(pump_until(3000, || {
                    card2.disposition() == Some(ApprovalDisposition::Denied)
                        && card2.is_resolved_compact()
                }));

                // 3. 点击 Always allow -> 派发 allow-always 并收口为 Allowed 单行态
                peer.approval_four_options(json!("req-4-always"), "tool-3", "git status -sb");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.approval_cards().len() == 3
                }));
                let card3 = win.inner.panels().agent_panel.approval_cards()[2].clone();
                let btns3 = card3.visible_action_buttons();
                assert_eq!(btns3.len(), 3);
                btns3[2].emit_clicked();
                assert!(!card3.any_button_sensitive());
                let resp3 = peer.next_outbound();
                assert_eq!(
                    resp3["result"]["outcome"]["optionId"],
                    json!("allow-always"),
                    "clicking Always allow must select allow-always"
                );
                assert!(pump_until(3000, || {
                    card3.disposition() == Some(ApprovalDisposition::Allowed)
                        && card3.is_resolved_compact()
                }));

                // 4. 2 选项请求（Allow / Deny，不含 AllowAlways）：右侧无 Always allow 按钮。
                peer.approval_two_options(json!("req-2-only"), "tool-4", "Read Overview.md");
                assert!(pump_until(3000, || {
                    win.inner.panels().agent_panel.approval_cards().len() == 4
                }));
                let card4 = win.inner.panels().agent_panel.approval_cards()[3].clone();
                let btns4 = card4.visible_action_buttons();
                assert_eq!(
                    btns4.len(),
                    2,
                    "2-option approval without AllowAlways must only render ✓ and ×"
                );
                assert!(!card4.status_visible());
                btns4[0].emit_clicked();
                let resp4 = peer.next_outbound();
                assert_eq!(resp4["result"]["outcome"]["optionId"], json!("allow"));
                assert!(pump_until(3000, || {
                    card4.disposition() == Some(ApprovalDisposition::Allowed)
                        && card4.is_resolved_compact()
                }));

                peer.text("All approval checks passed.");
                peer.finish(&prompt, "demo-model-l28-v2", 80, 30);
                assert!(pump_until(4000, || {
                    win.inner.panels().agent_panel.phase() == PanelSessionPhase::Ready
                }));

                // 收口后含 4 条历史审批记录，18px 下整面板最小宽仍严格 <= 180px。
                cfg.font_size = 18.0;
                win.inner.apply_config_update(&cfg);
                pump_ms(120);
                let (panel_min_w, _, _, _) = win
                    .inner
                    .panels()
                    .agent_panel
                    .root()
                    .measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    panel_min_w <= MIN_SIDEBAR_WIDTH as i32,
                    "AgentPanel with resolved approvals at 18px must stay <= 180px (got {panel_min_w})"
                );

                apply_color_scheme(ColorSchemeChoice::Light);
                pump_ms(120);
                close_window_and_verify_zero_leaks(win);
            });
        },
    );
}

#[cfg(feature = "automation")]
#[test]
fn l28_v2_a2_capture_minimal_approval_dark() {
    run_on_gtk_test_thread("l28_v2_a2_capture_minimal_approval_dark", || {
        run_app("org.hortus.test.L28V2A2", |app| {
            apply_color_scheme(ColorSchemeChoice::Dark);
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("demo-notes");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Overview.md"),
                concat!(
                    "# Hortus Native Workspace\n\n",
                    "Hortus keeps local Markdown notes fast and self-contained with native rendering.\n\n",
                    "## Highlights\n\n",
                    "- Native reading and editing without WebView\n",
                    "- Inline math $f(x) = \\sum_{k=0}^{n} a_k x^k$ and local Mermaid graphs\n",
                    "- Cross-links such as [[DesignNotes]] and #architecture\n\n",
                    "```rust\n",
                    "pub fn clamp_sidebar(width: f64) -> f64 {\n",
                    "    width.clamp(180.0, 480.0)\n",
                    "}\n",
                    "```\n"
                ),
            )
            .unwrap();
            std::fs::write(
                vault.join("DesignNotes.md"),
                "# Design Notes\n\nNative GTK4 + libadwaita components for #architecture.\n",
            )
            .unwrap();

            let out_dir = std::env::var("HORTUS_L28_V2_EVIDENCE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| tmp.path().join("screenshots"));
            std::fs::create_dir_all(&out_dir).unwrap();

            let (_core, win) = open_window_with_vault(
                app,
                &tmp.path().join("cfg"),
                &tmp.path().join("data"),
                &vault,
                vec![demo_acp_profile("acp-l28-v2", "Demo Agent")],
                "acp-l28-v2",
                (1400, 1020),
            );
            win.inner.apply_sidebar_widths(220.0, 420.0);
            open_and_wait_note(&win, "Overview.md");
            pump_ms(160);

            let (transport, peer) = make_acp_mock("sess-l28-v2-shot", "demo-model-l28-v2");
            win.inner
                .panels()
                .agent_panel
                .set_runtime_factory(MockRuntimeFactory::new([transport]));
            win.inner
                .panels()
                .agent_panel
                .set_permission_mode_for_test(PermissionMode::Interactive);

            assert!(
                win.inner.panels().agent_panel.submit_prompt_text(
                    "Run the approval check command and report UTC time.".into()
                )
            );
            let _ = peer.expect_call("initialize");
            let _ = peer.expect_call("session/new");
            let _prompt = peer.expect_call("session/prompt");

            peer.thought("Checking Overview.md before running the verification command.");
            peer.tool(
                "t-overview",
                "Read Overview.md",
                "read",
                "completed",
                "{\"lines\": 14, \"links\": [\"DesignNotes\"]}",
            );
            peer.approval_four_options(
                json!("req-l28-v2-shot"),
                "t-cmd",
                "echo \"approval test\" && date -u +\"%Y-%m-%dT%H:%M:%SZ\"",
            );
            assert!(pump_until(4000, || {
                win.inner.panels().agent_panel.phase() == PanelSessionPhase::AwaitingApproval
                    && win.inner.panels().agent_panel.trace_groups().len() == 1
                    && win.inner.panels().agent_panel.approval_cards().len() == 1
            }));
            pump_ms(280);

            let group = &win.inner.panels().agent_panel.trace_groups()[0];
            assert!(group.is_grouped(), "2 steps must be grouped");
            assert!(
                !group.is_expanded(),
                "trace group above pending approval must be collapsed to single-line summary"
            );
            let card = &win.inner.panels().agent_panel.approval_cards()[0];
            assert!(!card.status_visible());
            assert_eq!(card.visible_action_buttons().len(), 3);

            let p = out_dir.join("01-approval-minimal-dark.png");
            let (w, h, rgba) =
                crate::automation::driver::capture_widget_rgba(&win.inner.window, Some(&p))
                    .expect("capture 01-approval-minimal-dark.png");
            let (luma, var) = mean_luminance_and_variance(&rgba);
            assert!(w >= 1000 && h >= 700, "unexpected size {w}x{h}");
            assert!(
                var > 40.0,
                "dark minimal approval screenshot appears blank (var={var})"
            );
            assert!(
                luma < 110.0,
                "expected dark theme luminance < 110 (got {luma:.1})"
            );
            let meta = std::fs::metadata(&p).expect("screenshot exists");
            assert!(
                meta.len() > 10_000,
                "screenshot {} too small ({} bytes)",
                p.display(),
                meta.len()
            );

            apply_color_scheme(ColorSchemeChoice::Light);
            pump_ms(120);
            close_window_and_verify_zero_leaks(win);
        });
    });
}
