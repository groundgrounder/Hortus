// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L33a 回归测试与隔离 Xvfb 视觉证据采集（单源 13 项协议预设、动静分离、显式连接测试探针、
//! `agent.auth_required` 映射、非法输入就地拦截、取消防串台、零泄漏与 3 张证据截图）。

use crate::agent::protocol_bridge::RuntimeFactory;
use crate::core::ColorSchemeChoice;
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::i18n::{Key, tr};
use crate::platform::style::run_on_gtk_test_thread;
use crate::services::AppServices;
use crate::settings::agent_profile_form::ProtocolAgentPreset;
use crate::settings::{SettingsDialog, SettingsPage};
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_agent::{
    AgentRuntime, ExitOutcome, RuntimeResult, SessionConfig, Timeouts, Transport, TransportEvent,
    TransportFactory,
};
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

fn line_bytes(value: Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&value).expect("serialize json frame");
    bytes.push(b'\n');
    bytes
}

#[derive(Clone)]
enum ProbeMockBehavior {
    Success {
        name: Option<&'static str>,
        version: Option<&'static str>,
        load_session: bool,
        resume_session: bool,
        mcp_stdio: bool,
        interactive_approval: bool,
        read_only: bool,
    },
    AuthRequired,
    DeferForever,
}

#[derive(Clone)]
struct RecordedConfig {
    cwd: std::path::PathBuf,
    mcp_len: usize,
    env: BTreeMap<OsString, Option<OsString>>,
}

struct MockProbeTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    behavior: ProbeMockBehavior,
    shutdown_count: Arc<AtomicUsize>,
    saw_initialize: Arc<AtomicBool>,
}

impl Transport for MockProbeTransport {
    fn send(&mut self, line: Vec<u8>) -> RuntimeResult<()> {
        let frame: Value = serde_json::from_slice(&line).expect("valid json frame");
        let method = frame["method"].as_str().unwrap_or_default();
        if method != "initialize" {
            return Ok(());
        }
        self.saw_initialize.store(true, Ordering::Release);
        match &self.behavior {
            ProbeMockBehavior::DeferForever => Ok(()),
            ProbeMockBehavior::AuthRequired => {
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                    "jsonrpc": "2.0",
                    "id": frame["id"],
                    "error": { "code": -32000, "message": "authentication required" }
                }))));
                Ok(())
            }
            ProbeMockBehavior::Success {
                name,
                version,
                load_session,
                resume_session,
                mcp_stdio,
                interactive_approval,
                read_only,
            } => {
                let mut agent_info = serde_json::Map::new();
                if let Some(n) = name {
                    agent_info.insert("name".into(), json!(n));
                }
                if let Some(v) = version {
                    agent_info.insert("version".into(), json!(v));
                }
                let mut session_caps = serde_json::Map::new();
                if *resume_session {
                    session_caps.insert("resume".into(), json!({}));
                }
                let mut caps = serde_json::Map::new();
                caps.insert("loadSession".into(), json!(load_session));
                caps.insert("mcpCapabilities".into(), json!({ "stdio": mcp_stdio }));
                if !session_caps.is_empty() {
                    caps.insert("sessionCapabilities".into(), Value::Object(session_caps));
                }
                if *interactive_approval {
                    caps.insert("interactiveApproval".into(), json!(true));
                }
                if *read_only {
                    caps.insert("readOnly".into(), json!(true));
                }
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                    "jsonrpc": "2.0",
                    "id": frame["id"],
                    "result": {
                        "protocolVersion": 1,
                        "agentInfo": Value::Object(agent_info),
                        "agentCapabilities": Value::Object(caps),
                    }
                }))));
                Ok(())
            }
        }
    }

    fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
        match self.inbound.recv_timeout(timeout) {
            Ok(ev) => Ok(Some(ev)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Some(TransportEvent::Eof)),
        }
    }

    fn shutdown(&mut self, _timeouts: &Timeouts) -> RuntimeResult<ExitOutcome> {
        self.shutdown_count.fetch_add(1, Ordering::AcqRel);
        Ok(ExitOutcome {
            code: Some(0),
            group_reaped: true,
            ..ExitOutcome::default()
        })
    }
}

struct CountingRuntimeFactory {
    build_calls: AtomicUsize,
    spawn_calls: Arc<AtomicUsize>,
    shutdown_count: Arc<AtomicUsize>,
    saw_initialize: Arc<AtomicBool>,
    recorded_configs: Arc<Mutex<Vec<RecordedConfig>>>,
    behavior: Mutex<ProbeMockBehavior>,
}

impl CountingRuntimeFactory {
    fn new(behavior: ProbeMockBehavior) -> Arc<Self> {
        Arc::new(Self {
            build_calls: AtomicUsize::new(0),
            spawn_calls: Arc::new(AtomicUsize::new(0)),
            shutdown_count: Arc::new(AtomicUsize::new(0)),
            saw_initialize: Arc::new(AtomicBool::new(false)),
            recorded_configs: Arc::new(Mutex::new(Vec::new())),
            behavior: Mutex::new(behavior),
        })
    }

    fn set_behavior(&self, behavior: ProbeMockBehavior) {
        *self.behavior.lock().unwrap() = behavior;
    }

    fn build_count(&self) -> usize {
        self.build_calls.load(Ordering::Acquire)
    }

    fn shutdown_count(&self) -> usize {
        self.shutdown_count.load(Ordering::Acquire)
    }

    fn last_config(&self) -> Option<RecordedConfig> {
        self.recorded_configs.lock().unwrap().last().cloned()
    }
}

struct MockTransportFactory {
    behavior: ProbeMockBehavior,
    spawn_calls: Arc<AtomicUsize>,
    shutdown_count: Arc<AtomicUsize>,
    saw_initialize: Arc<AtomicBool>,
    recorded_configs: Arc<Mutex<Vec<RecordedConfig>>>,
}

impl TransportFactory for MockTransportFactory {
    fn spawn(&mut self, config: &SessionConfig) -> RuntimeResult<Box<dyn Transport>> {
        self.spawn_calls.fetch_add(1, Ordering::AcqRel);
        self.recorded_configs.lock().unwrap().push(RecordedConfig {
            cwd: config.cwd.clone(),
            mcp_len: config.mcp.len(),
            env: config.env.clone(),
        });
        let (inject, inbound) = mpsc::channel();
        Ok(Box::new(MockProbeTransport {
            inbound,
            inject,
            behavior: self.behavior.clone(),
            shutdown_count: Arc::clone(&self.shutdown_count),
            saw_initialize: Arc::clone(&self.saw_initialize),
        }))
    }
}

impl RuntimeFactory for CountingRuntimeFactory {
    fn build(&self) -> AgentRuntime {
        self.build_calls.fetch_add(1, Ordering::AcqRel);
        let factory = MockTransportFactory {
            behavior: self.behavior.lock().unwrap().clone(),
            spawn_calls: Arc::clone(&self.spawn_calls),
            shutdown_count: Arc::clone(&self.shutdown_count),
            saw_initialize: Arc::clone(&self.saw_initialize),
            recorded_configs: Arc::clone(&self.recorded_configs),
        };
        AgentRuntime::with_transport_factory(factory)
    }
}

fn make_services(tmp: &tempfile::TempDir) -> Arc<AppServices> {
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
fn l33a_presets_are_single_source_13_items_without_suffixes_and_non_overwriting() {
    run_on_gtk_test_thread(
        "l33a_presets_are_single_source_13_items_without_suffixes_and_non_overwriting",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let services = make_services(&tmp);
            let factory = CountingRuntimeFactory::new(ProbeMockBehavior::AuthRequired);
            let dlg = SettingsDialog::new_with_runtime_factory(
                services,
                Some("/nonexistent".into()),
                BTreeMap::new(),
                factory.clone(),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            let labels = dlg.add_preset_labels_for_test();
            let core_presets = hortus_config::protocol_agent_presets();
            assert_eq!(labels.len(), 13);
            assert_eq!(labels.len(), core_presets.len());
            for (label, core) in labels.iter().zip(core_presets.iter()) {
                assert_eq!(label, core.display_name);
                assert!(!label.contains("(ACP)"));
                assert!(!label.contains("(Codex)"));
            }
            let pop = dlg.add_popover_for_test().expect("add presets popover");
            let pop_box = pop
                .child()
                .and_then(|w| w.downcast::<gtk4::Box>().ok())
                .expect("popover box");
            let scroll = pop_box
                .first_child()
                .and_then(|w| w.downcast::<gtk4::ScrolledWindow>().ok())
                .expect("presets scrolled window");
            assert_eq!(scroll.hscrollbar_policy(), gtk4::PolicyType::Never);
            assert_eq!(scroll.max_content_height(), 320);

            // Adding a preset and editing it, then adding another preset must not overwrite the first.
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("claude-code").unwrap());
            dlg.set_profile_fields_for_test(
                Some("My Claude Code"),
                0,
                "claude-agent-acp",
                "--flag",
            );
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("hermes").unwrap());
            assert_eq!(dlg.visible_profile_ids_for_test().len(), 2);
            dlg.select_profile_for_test(0);
            let (name, proto_idx, cmd, args, _, _) = dlg.profile_form_snapshot_for_test();
            assert_eq!(name, "My Claude Code");
            assert_eq!(proto_idx, 0);
            assert_eq!(cmd, "claude-agent-acp");
            assert_eq!(args, vec!["--flag"]);

            // Strictly zero RuntimeFactory::build() calls during passive editing/switching/refresh.
            dlg.refresh_discovery_for_test();
            pump_ms(80);
            assert_eq!(factory.build_count(), 0);
        },
    );
}

#[test]
fn l33a_probe_static_dynamic_separation_success_chips_auth_required_and_validation() {
    run_on_gtk_test_thread(
        "l33a_probe_static_dynamic_separation_success_chips_auth_required_and_validation",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let services = make_services(&tmp);
            let factory = CountingRuntimeFactory::new(ProbeMockBehavior::Success {
                name: Some("Claude Code"),
                version: Some("1.2.3"),
                load_session: true,
                resume_session: false,
                mcp_stdio: true,
                interactive_approval: false,
                read_only: false,
            });
            let login_proxy_env = BTreeMap::from([(
                "HTTPS_PROXY".to_string(),
                "http://127.0.0.1:7890".to_string(),
            )]);
            let dlg = SettingsDialog::new_with_runtime_factory(
                services,
                Some(tmp.path().to_string_lossy().into_owned()),
                login_proxy_env,
                factory.clone(),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| Some("/should/not/be/used".into())),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));

            // Passive operations must never invoke RuntimeFactory::build().
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("opencode").unwrap());
            dlg.set_profile_fields_for_test(Some("OpenCode"), 0, "opencode", "acp");
            dlg.set_proxy_for_test(0, "");
            dlg.set_env_for_test("SECRET_API_KEY=super-secret-value-123", "");
            dlg.refresh_discovery_for_test();
            pump_ms(100);
            assert_eq!(factory.build_count(), 0);

            // Invalid env / env_unset / proxy URL must be blocked locally with zero spawns.
            dlg.set_env_for_test("BROKEN_SECRET_VALUE", "");
            dlg.start_connection_test_for_test();
            let (testing, _, visible, msg, _, _) = dlg.conn_test_state_for_test();
            assert!(!testing && visible);
            assert!(!msg.contains("BROKEN_SECRET_VALUE"));
            assert_eq!(factory.build_count(), 0);

            dlg.set_env_for_test("TOKEN=super-secret-token", "BAD=UNSET");
            dlg.start_connection_test_for_test();
            let (_, _, visible, msg, _, _) = dlg.conn_test_state_for_test();
            assert!(visible && !msg.contains("super-secret-token") && !msg.contains("UNSET"));
            assert_eq!(factory.build_count(), 0);

            for bad_proxy in ["127.0.0.1:7890", "ftp://127.0.0.1:21", "http://user:pw@"] {
                dlg.set_env_for_test("TOKEN=super-secret-token", "");
                dlg.set_proxy_for_test(2, bad_proxy);
                dlg.start_connection_test_for_test();
                let (_, _, visible, msg, _, _) = dlg.conn_test_state_for_test();
                assert!(visible);
                assert!(!msg.contains("super-secret-token"));
                assert!(!msg.contains("pw"));
                assert_eq!(factory.build_count(), 0);
            }

            // Explicit test connection with Follow proxy injects neutral cwd, empty mcp, login_proxy_env.
            dlg.set_proxy_for_test(0, "");
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || {
                let (testing, _, visible, _, _, _) = dlg.conn_test_state_for_test();
                !testing && visible
            }));
            assert_eq!(factory.build_count(), 1);
            let cfg = factory.last_config().expect("recorded probe config");
            assert_eq!(cfg.cwd, std::env::temp_dir());
            assert_eq!(cfg.mcp_len, 0);
            let proc_has_https_proxy = std::env::vars_os().any(|(k, v)| {
                k.to_string_lossy().eq_ignore_ascii_case("HTTPS_PROXY")
                    && !v.to_string_lossy().trim().is_empty()
            });
            if proc_has_https_proxy {
                assert!(!cfg.env.contains_key(&OsString::from("HTTPS_PROXY")));
            } else {
                assert_eq!(
                    cfg.env.get(&OsString::from("HTTPS_PROXY")),
                    Some(&Some(OsString::from("http://127.0.0.1:7890")))
                );
            }
            let (_, _, visible, msg, caps, caps_visible) = dlg.conn_test_state_for_test();
            assert!(visible);
            assert_eq!(msg, "Claude Code · 1.2.3");
            assert!(caps_visible);
            assert_eq!(
                caps,
                vec![
                    tr(Key::SettingsCapabilityResume).to_string(),
                    tr(Key::SettingsCapabilityMcp).to_string(),
                    tr(Key::SettingsCapabilityApproval).to_string(),
                ]
            );

            // Success with server name/version absent falls back to adapter name;
            // only genuinely true capabilities are shown (ACP always reports interactive_approval=true, read_only=false).
            factory.set_behavior(ProbeMockBehavior::Success {
                name: None,
                version: None,
                load_session: false,
                resume_session: false,
                mcp_stdio: false,
                interactive_approval: false,
                read_only: false,
            });
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || {
                let (testing, _, visible, msg, _, _) = dlg.conn_test_state_for_test();
                !testing && visible && msg == "ACP"
            }));
            let (_, _, _, _, caps, caps_visible) = dlg.conn_test_state_for_test();
            assert_eq!(
                caps,
                vec![
                    tr(Key::SettingsCapabilityMcp).to_string(),
                    tr(Key::SettingsCapabilityApproval).to_string(),
                ]
            );
            assert!(caps_visible);

            // When all capabilities are false, the capability chip row is hidden completely.
            dlg.apply_probe_outcome_for_test(hortus_agent::ProbeOutcome {
                adapter: hortus_agent::Adapter::Acp,
                server: hortus_agent::AgentServerInfo::default(),
                capabilities: hortus_agent::Capabilities::default(),
                auth_methods: Vec::new(),
            });
            let (_, _, visible, msg, caps, caps_visible) = dlg.conn_test_state_for_test();
            assert!(visible);
            assert_eq!(msg, "ACP");
            assert!(caps.is_empty());
            assert!(!caps_visible);

            // Remote ACP -32000 maps to Key::AgentErrAuthRequired and never leaks secrets.
            factory.set_behavior(ProbeMockBehavior::AuthRequired);
            dlg.start_connection_test_for_test();
            assert!(pump_until(2500, || {
                let (testing, _, visible, _, _, _) = dlg.conn_test_state_for_test();
                !testing && visible
            }));
            let (_, _, _, msg, _, caps_visible) = dlg.conn_test_state_for_test();
            assert_eq!(msg, tr(Key::AgentErrAuthRequired));
            assert!(!msg.contains("super-secret-token"));
            assert!(!caps_visible);
        },
    );
}

#[test]
fn l33a_probe_cancel_stale_discard_timeout_and_zero_leak() {
    run_on_gtk_test_thread(
        "l33a_probe_cancel_stale_discard_timeout_and_zero_leak",
        || {
            let _log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let services = make_services(&tmp);
            let factory = CountingRuntimeFactory::new(ProbeMockBehavior::DeferForever);
            let dlg = SettingsDialog::new_with_runtime_factory(
                services,
                None,
                BTreeMap::new(),
                factory.clone(),
                ColorSchemeChoice::Light,
                Rc::new(|_| {}),
                Rc::new(|_| None),
                Rc::new(|| None),
            );
            assert!(pump_until(2000, || dlg.config_loaded_for_test()));
            dlg.set_probe_timeout_ms_for_test(5_000);
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("pi").unwrap());
            dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("codex").unwrap());
            dlg.select_profile_for_test(0);

            // 1. Cancel explicitly while in-flight.
            dlg.start_connection_test_for_test();
            assert!(pump_until(1000, || {
                factory.saw_initialize.load(Ordering::Acquire)
            }));
            assert!(dlg.conn_test_state_for_test().0);
            dlg.cancel_connection_test_for_test();
            assert!(!dlg.conn_test_state_for_test().0);
            assert!(pump_until(1500, || factory.shutdown_count() >= 1));

            // 2. Switching profile while in-flight cancels old probe.
            factory.saw_initialize.store(false, Ordering::Release);
            dlg.start_connection_test_for_test();
            assert!(pump_until(1000, || {
                factory.saw_initialize.load(Ordering::Acquire)
            }));
            dlg.select_profile_for_test(1);
            assert!(!dlg.conn_test_state_for_test().0);
            assert!(pump_until(1500, || factory.shutdown_count() >= 2));

            // 3. Editing command while in-flight cancels probe.
            factory.saw_initialize.store(false, Ordering::Release);
            dlg.start_connection_test_for_test();
            assert!(pump_until(1000, || {
                factory.saw_initialize.load(Ordering::Acquire)
            }));
            dlg.set_profile_fields_for_test(None, 1, "codex-alt", "app-server --stdio");
            assert!(!dlg.conn_test_state_for_test().0);
            assert!(pump_until(1500, || factory.shutdown_count() >= 3));

            // 4. Short timeout produces AgentErrTimeout.
            dlg.set_probe_timeout_ms_for_test(120);
            dlg.start_connection_test_for_test();
            assert!(pump_until(2000, || {
                let (testing, _, visible, _, _, _) = dlg.conn_test_state_for_test();
                !testing && visible
            }));
            assert_eq!(dlg.conn_test_state_for_test().3, tr(Key::AgentErrTimeout));

            // 5. Closing/dropping while in-flight cancels cleanly with strong_count == 0.
            dlg.set_probe_timeout_ms_for_test(5_000);
            factory.saw_initialize.store(false, Ordering::Release);
            dlg.start_connection_test_for_test();
            assert!(pump_until(1000, || {
                factory.saw_initialize.load(Ordering::Acquire)
            }));
            let probe = dlg.strong_count_probe();
            dlg.force_close();
            drop(dlg);
            assert!(pump_until(1500, || probe() == 0));
            assert_eq!(probe(), 0);
        },
    );
}

fn capture_window_png(
    window: &adw::ApplicationWindow,
    popover_overlay: Option<(&gtk4::MenuButton, &gtk4::Popover)>,
    output_path: &Path,
) -> Result<(), String> {
    for _ in 0..30 {
        let width = window.width().max(1);
        let height = window.height().max(1);
        let paintable = gtk4::WidgetPaintable::new(Some(window));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        if let Some((anchor_btn, pop)) = popover_overlay {
            let pop_w = pop.width().max(1) as f32;
            let pop_h = pop.height().max(1) as f32;
            if pop.is_visible()
                && pop_w > 1.0
                && pop_h > 1.0
                && let Some(bounds) = anchor_btn.compute_bounds(window)
            {
                let x = (bounds.x() + bounds.width() - pop_w)
                    .clamp(8.0, (width as f32 - pop_w - 8.0).max(8.0));
                let y = (bounds.y() + bounds.height() + 4.0)
                    .clamp(8.0, (height as f32 - pop_h - 8.0).max(8.0));
                snapshot.save();
                snapshot.translate(&gtk4::graphene::Point::new(x, y));
                let pop_paintable = gtk4::WidgetPaintable::new(Some(pop));
                pop_paintable.snapshot(&snapshot, f64::from(pop_w), f64::from(pop_h));
                snapshot.restore();
            }
        }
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
fn l33a_capture_visual_evidence_when_env_set() {
    let Ok(out_dir_raw) = std::env::var("HORTUS_L33A_EVIDENCE_DIR") else {
        return;
    };
    let out_dir = std::path::PathBuf::from(out_dir_raw);
    run_on_gtk_test_thread("l33a_capture_visual_evidence_when_env_set", move || {
        let _log_guard = GtkLogGuard::install();
        let app = adw::Application::builder()
            .application_id("io.github.groundgrounder.Hortus.l33a.evidence")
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
                let services = make_services(&tmp);
                let style_mgr = adw::StyleManager::default();
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);

                let win = adw::ApplicationWindow::builder()
                    .application(app)
                    .default_width(900)
                    .default_height(780)
                    .title("Hortus")
                    .build();
                win.present();
                pump_ms(200);

                let factory = CountingRuntimeFactory::new(ProbeMockBehavior::Success {
                    name: Some("Claude Code"),
                    version: Some("1.2.3"),
                    load_session: true,
                    resume_session: false,
                    mcp_stdio: true,
                    interactive_approval: true,
                    read_only: true,
                });
                let dlg = SettingsDialog::new_with_runtime_factory(
                    services,
                    Some("/nonexistent".into()),
                    BTreeMap::new(),
                    factory.clone(),
                    ColorSchemeChoice::Light,
                    Rc::new(|_| {}),
                    Rc::new(|_| None),
                    Rc::new(|| None),
                );
                dlg.present(&win, Some(SettingsPage::Agent));
                assert!(pump_until(2000, || dlg.config_loaded_for_test()));
                dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("claude-code").unwrap());
                dlg.set_profile_fields_for_test(Some("Claude Code"), 0, "claude-agent-acp", "");
                pump_ms(300);

                // 1. Light mode with 13-item presets popover open
                dlg.popup_add_presets_menu_for_test();
                pump_ms(350);
                let pop = dlg.add_popover_for_test();
                let overlay = pop.as_ref().map(|p| (dlg.add_menu_btn_for_test(), p));
                capture_window_png(
                    &win,
                    overlay,
                    &out_dir.join("settings-agent-presets-light.png"),
                )
                .expect("capture presets light");
                dlg.popdown_add_presets_menu_for_test();
                pump_ms(180);

                // 2. Light mode with connection test success + capability chips
                dlg.start_connection_test_for_test();
                assert!(pump_until(2500, || {
                    let (testing, _, visible, _, _, _) = dlg.conn_test_state_for_test();
                    !testing && visible
                }));
                pump_ms(250);
                capture_window_png(
                    &win,
                    None,
                    &out_dir.join("settings-agent-probe-ok-light.png"),
                )
                .expect("capture probe ok light");

                // 3. Dark mode with agent.auth_required warning
                style_mgr.set_color_scheme(adw::ColorScheme::ForceDark);
                factory.set_behavior(ProbeMockBehavior::AuthRequired);
                dlg.start_connection_test_for_test();
                assert!(pump_until(2500, || {
                    let (testing, _, visible, _, _, _) = dlg.conn_test_state_for_test();
                    !testing && visible
                }));
                pump_ms(300);
                capture_window_png(
                    &win,
                    None,
                    &out_dir.join("settings-agent-probe-auth-dark.png"),
                )
                .expect("capture probe auth dark");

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
