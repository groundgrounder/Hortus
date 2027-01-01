// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::agent::session_controller::{CommandKind, ControllerEvent};
use crate::agent::transcript::{TranscriptEntry, TranscriptTraceStep};
use crate::i18n::{Key, tr};
use hortus_agent::{AgentEvent, ApprovalDisposition, ApprovalOptionKind, TurnStatus, UsageScope};
use std::time::{Duration, Instant};

mod tests {
    use super::*;

    #[test]
    fn agent_panel_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "agent_panel_drops_without_reference_cycle",
            || {
                let panel = AgentPanel::new();
                let weak = panel.downgrade();
                assert_eq!(panel.visible_stack_page(), "no_vault");
                assert_eq!(panel.phase(), PanelSessionPhase::Idle);

                panel.set_callbacks(AgentPanelCallbacks {
                    on_open_settings: Rc::new(|| {}),
                    on_open_changes: Rc::new(|| {}),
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
                assert!(panel.context_chips().is_empty());
                assert!(panel.user_cards().is_empty());
                assert!(!panel.perm_icon().is_visible());
                assert!(panel.perm_label().is_visible());
                assert!(panel.perm_chevron().is_visible());
                assert!(panel.perm_icon().icon_name().is_none());
                assert!(panel.perm_icon().paintable().is_some());
                let attach_img = panel
                    .attach_button()
                    .child()
                    .and_downcast::<gtk4::Image>()
                    .expect("attach_btn child should be gtk4::Image");
                assert_eq!(attach_img.pixel_size(), 12);
                panel.apply_composer_breakpoints_for_test(240);
                assert!(panel.perm_icon().is_visible());
                assert!(!panel.perm_label().is_visible());
                assert!(!panel.perm_chevron().is_visible());
                panel.apply_composer_breakpoints_for_test(360);
                assert!(!panel.perm_icon().is_visible());
                assert!(panel.perm_label().is_visible());
                assert!(panel.perm_chevron().is_visible());
                let _ = (panel.add_note_button(), panel.add_selection_button());
                panel.teardown();
                assert!(panel.assistant_cards().is_empty());
                assert_eq!(panel.strong_count(), 1);
                drop(panel);
                assert_eq!(
                    weak.strong_count(),
                    0,
                    "AgentPanel must drop with zero reference cycles after teardown"
                );
            },
        );
    }
}

mod hardening_tests {
    use super::*;
    use crate::platform::style::run_on_gtk_test_thread;
    use hortus_agent::{ApprovalOption, ApprovalRequest, StructuredContent, ToolUpdate};

    fn approval(id: u64) -> AgentEvent {
        AgentEvent::ApprovalRequested(ApprovalRequest {
            id: ApprovalId(id),
            turn: TurnId(1),
            item: None,
            title: Some("test".into()),
            options: vec![ApprovalOption {
                kind: ApprovalOptionKind::AllowOnce,
                label: "once".into(),
            }],
        })
    }

    #[test]
    fn l30c_a2_failed_permission_and_decision_restore_pending_approval() {
        run_on_gtk_test_thread("l30c_a2_failure", || {
            let p = AgentPanel::new();
            let mut st = p.inner.state.borrow_mut();
            st.active_turn = Some(TurnId(1));
            st.phase = PanelSessionPhase::Running;
            st.session_permission_mode = PermissionMode::AutoApprove;
            st.selected_permission_mode = PermissionMode::Interactive;
            st.pending_permission = true;
            drop(st);
            p.handle_agent_event(approval(7));
            let card = p.approval_cards().pop().unwrap();
            assert!(!card.root().is_visible());
            let fail = |kind| {
                p.handle_controller_event(ControllerEvent::CommandError {
                    gen_id: 0,
                    kind,
                    error: "temporary".into(),
                    retryable: true,
                })
            };
            fail(CommandKind::Permission);
            assert!(card.root().is_visible());
            assert_eq!(p.phase(), PanelSessionPhase::AwaitingApproval);
            assert_eq!(p.selected_permission_mode(), PermissionMode::AutoApprove);
            card.trigger_option(0);
            assert!(!card.any_button_sensitive());
            fail(CommandKind::Decide(ApprovalId(7)));
            assert!(card.any_button_sensitive());
            p.set_phase_for_test(PanelSessionPhase::Cancelling);
            fail(CommandKind::Cancel);
            assert_eq!(p.phase(), PanelSessionPhase::AwaitingApproval);
            p.teardown();
        });
    }

    #[test]
    fn l30c_a4_order_hidden_approval_usage_and_terminal_roundtrip() {
        run_on_gtk_test_thread("l30c_a4_trace", || {
            let p = AgentPanel::new();
            p.inner.state.borrow_mut().session_permission_mode = PermissionMode::AutoApprove;
            let turn = TurnId(1);
            let thought = |s: &str| {
                p.handle_agent_event(AgentEvent::ThoughtDelta {
                    turn,
                    item: ItemId(1),
                    text: s.into(),
                })
            };
            let text = |id, s: &str| {
                p.handle_agent_event(AgentEvent::TextDelta {
                    turn,
                    item: ItemId(id),
                    text: s.into(),
                })
            };
            let tool = |status: &str| {
                p.handle_agent_event(AgentEvent::ToolUpdated(ToolUpdate {
                    turn,
                    item: ItemId(2),
                    kind: None,
                    title: Some("read".into()),
                    status: Some(status.into()),
                    content: vec!["Demo.md".into(), "Demo.md".into()],
                    structured_content: vec![
                        StructuredContent("\"Demo.md\"".into()),
                        StructuredContent("\"count=1\"".into()),
                    ],
                }))
            };
            let usage = |scope, total| TurnUsage {
                scope,
                total: Some(total),
                input: None,
                output: None,
                cache_write: None,
                cache_read: None,
                reasoning: None,
                cost: None,
            };
            p.handle_agent_event(AgentEvent::TurnStarted { turn });
            thought("a");
            p.handle_agent_event(approval(1));
            p.handle_agent_event(AgentEvent::ApprovalResolved {
                id: ApprovalId(1),
                disposition: ApprovalDisposition::Allowed,
            });
            thought("b");
            tool("running");
            thought("c");
            text(3, "x");
            tool("denied");
            text(3, "y");
            text(4, "z");
            assert_eq!(p.trace_groups().len(), 1);
            assert_eq!(p.assistant_cards_snapshot()[0].0, "xy");
            assert_eq!(p.assistant_cards_snapshot()[1].0, "z");
            let timeline = p.snapshot_transcript().unwrap();
            let TranscriptEntry::TraceGroup { steps } = &timeline.items[0] else {
                panic!()
            };
            assert!(
                matches!(&steps[..],[TranscriptTraceStep::Thought{text:a},TranscriptTraceStep::Tool{output,..},TranscriptTraceStep::Thought{text:b}] if a=="ab" && b=="c" && output=="Demo.md\ncount=1")
            );
            for (scope, n) in [
                (UsageScope::Turn, 42),
                (UsageScope::Session, 222),
                (UsageScope::Unspecified, 333),
            ] {
                p.handle_agent_event(AgentEvent::UsageUpdated {
                    turn: Some(turn),
                    usage: usage(scope, n),
                });
            }
            p.handle_agent_event(AgentEvent::TurnFinished {
                turn,
                status: TurnStatus::Completed,
                usage: Some(usage(UsageScope::Session, 999)),
                resolved_model: Some(ModelId("only-first".into())),
            });
            let meta = p.assistant_cards_snapshot()[1].1.clone();
            assert!(meta.contains("42") && !meta.contains("999"));
            for (id, status) in [(2, TurnStatus::Failed), (3, TurnStatus::Cancelled)] {
                p.handle_agent_event(AgentEvent::TurnStarted { turn: TurnId(id) });
                p.handle_agent_event(AgentEvent::TurnFinished {
                    turn: TurnId(id),
                    status,
                    usage: None,
                    resolved_model: None,
                });
            }
            let json =
                crate::agent::transcript::serialize_transcript(&p.snapshot_transcript().unwrap())
                    .unwrap();
            let restored = crate::agent::transcript::parse_transcript(&json).unwrap();
            assert!(
                matches!(&restored.items[3],TranscriptEntry::Assistant{text,meta} if text.is_empty() && meta.contains(tr(Key::AgentTerminalFailed)) && !meta.contains("only-first") && !meta.contains("42"))
            );
            assert!(
                matches!(&restored.items[4],TranscriptEntry::Assistant{text,meta} if text.is_empty() && meta.contains(tr(Key::AgentCardTurnCancelled)))
            );
            p.render_persisted_transcript(&restored);
            assert_eq!(p.assistant_cards().len(), 2);
            assert_eq!(restored, p.snapshot_transcript().unwrap());
            p.teardown();
        });
    }

    #[test]
    fn l30c_a4_bounded_save_notice_dismiss_reload() {
        use crate::agent::transcript::parse_transcript;
        run_on_gtk_test_thread("l30c_a4_bounded", || {
            let tmp = tempfile::tempdir().unwrap();
            let dir = |s: &str| tmp.path().join(s).to_string_lossy().into_owned();
            std::fs::create_dir_all(dir("notes")).unwrap();
            let core =
                WorkspaceCore::in_directories_with_data(dir("cfg"), dir("cache"), dir("data"))
                    .unwrap();
            let id = core.begin_agent_session(dir("notes")).unwrap().id;
            let panel = AgentPanel::new();
            panel.inner.stack.set_visible_child_name("chat");
            panel.inner.state.borrow_mut().active_local_session_id = Some(id.clone());
            let h = panel.ensure_persistence();
            let json = serde_json::json!({
                "version": 1,
                "items": [
                    {"kind": "user", "text": "x".repeat(8 * 1024 * 1024)},
                    {"kind": "user", "text": "latest"}
                ]
            })
            .to_string();
            let bytes = json.len();
            h.save_transcript(core.clone(), id.clone(), 1, json);
            let ctx = glib::MainContext::default();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !panel.inner.state.borrow().truncated && Instant::now() < deadline {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(
                panel.inner.state.borrow().truncated,
                "error={:?}, saved={:?}, bytes={}, id_active={}",
                panel.last_error(),
                core.load_agent_transcript(id.clone())
                    .map(|v| v.map(|s| s.len())),
                bytes,
                panel.inner.state.borrow().active_local_session_id.is_some()
            );
            assert!(panel.inner.truncated_banner.is_visible());
            panel
                .inner
                .truncated_banner
                .last_child()
                .and_downcast::<gtk4::Button>()
                .unwrap()
                .emit_clicked();
            assert!(!panel.inner.truncated_banner.is_visible());
            let raw = core.load_agent_transcript(id).unwrap().unwrap();
            assert!(raw.len() <= 8 * 1024 * 1024 && raw.contains("latest"));
            eprintln!("bounded transcript {bytes} -> {} bytes", raw.len());
            let parsed = parse_transcript(&raw).unwrap();
            assert!(parsed.truncated);
            panel.render_persisted_transcript(&parsed);
            assert!(panel.inner.truncated_banner.is_visible());
            panel.teardown();
        });
    }
}

mod warm_preconnect_tests {
    use super::*;
    use crate::agent::protocol_bridge::RuntimeFactory;
    use crate::agent::session_controller::SessionStartMode;
    use crate::platform::style::run_on_gtk_test_thread;
    use hortus_agent::{
        AgentRuntime, ExitOutcome, RuntimeResult, SessionConfig, Timeouts, Transport,
        TransportEvent,
    };
    use hortus_history::SessionState;
    use std::collections::VecDeque;
    use std::sync::mpsc;

    struct StubAcpTransport {
        session_id: String,
        rx: mpsc::Receiver<TransportEvent>,
        tx: mpsc::Sender<TransportEvent>,
    }

    impl StubAcpTransport {
        fn new(session_id: String) -> Self {
            let (tx, rx) = mpsc::channel();
            Self { session_id, rx, tx }
        }

        fn push_json(&self, val: serde_json::Value) {
            let mut bytes = serde_json::to_vec(&val).expect("serialize frame");
            bytes.push(b'\n');
            let _ = self.tx.send(TransportEvent::Bytes(bytes));
        }
    }

    impl Transport for StubAcpTransport {
        fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
            let req: serde_json::Value = serde_json::from_slice(&frame).expect("valid json frame");
            let method = req["method"].as_str().unwrap_or_default();
            let reply = match method {
                "initialize" => Some(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": {
                            "loadSession": true,
                            "sessionCapabilities": { "resume": {}, "close": {} },
                            "mcpCapabilities": { "http": false }
                        }
                    }
                })),
                "session/new" => Some(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "sessionId": self.session_id,
                        "configOptions": [],
                    }
                })),
                "session/prompt" => Some(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": { "stopReason": "end_turn" }
                })),
                "session/close" => Some(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {}
                })),
                _ => None,
            };
            if let Some(val) = reply {
                self.push_json(val);
            }
            Ok(())
        }

        fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
            match self.rx.recv_timeout(timeout) {
                Ok(ev) => Ok(Some(ev)),
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Some(TransportEvent::Eof)),
            }
        }

        fn shutdown(&mut self, _timeouts: &Timeouts) -> RuntimeResult<ExitOutcome> {
            Ok(ExitOutcome::default())
        }
    }

    struct StubRuntimeFactory {
        sessions: Arc<Mutex<VecDeque<String>>>,
        spawns: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl RuntimeFactory for StubRuntimeFactory {
        fn build(&self) -> AgentRuntime {
            let sessions = Arc::clone(&self.sessions);
            let spawns = Arc::clone(&self.spawns);
            AgentRuntime::with_transport_factory(move |_cfg: &SessionConfig| {
                spawns.fetch_add(1, Ordering::AcqRel);
                let sid = sessions
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| "stub-acp".to_string());
                Ok(Box::new(StubAcpTransport::new(sid)) as Box<dyn Transport>)
            })
        }
    }

    fn pump_until(timeout_ms: u64, mut pred: impl FnMut() -> bool) -> bool {
        let ctx = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            while ctx.pending() {
                ctx.iteration(false);
            }
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        while ctx.pending() {
            ctx.iteration(false);
        }
        pred()
    }

    fn acp_profile(id: &str) -> AgentProfile {
        AgentProfile {
            id: id.into(),
            name: id.into(),
            command: "mock-acp".into(),
            args: vec!["acp".into()],
            adapter: Some("acp".into()),
            ..Default::default()
        }
    }

    #[test]
    fn warm_preconnect_survives_detach_in_start_session_actor_and_cleans_up_cleanly() {
        run_on_gtk_test_thread(
            "warm_preconnect_survives_detach_in_start_session_actor_and_cleans_up_cleanly",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let dir = |s: &str| tmp.path().join(s).to_string_lossy().into_owned();
                for sub in ["cfg", "cache", "data", "vault"] {
                    std::fs::create_dir_all(dir(sub)).unwrap();
                }
                std::fs::write(tmp.path().join("vault/Welcome.md"), "# Seed\n").unwrap();
                let core =
                    WorkspaceCore::in_directories_with_data(dir("cfg"), dir("cache"), dir("data"))
                        .unwrap();
                let vault = std::fs::canonicalize(tmp.path().join("vault"))
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();

                let spawns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let factory = Arc::new(StubRuntimeFactory {
                    sessions: Arc::new(Mutex::new(VecDeque::from([
                        "warm-a".to_string(),
                        "warm-b".to_string(),
                        "warm-c".to_string(),
                    ]))),
                    spawns: Arc::clone(&spawns),
                });

                let panel = AgentPanel::new();
                panel.set_auto_preconnect_enabled_for_test(false);
                panel.set_runtime_factory(factory);
                panel.set_vault_context(
                    Arc::clone(&core),
                    Some(vault.clone()),
                    None,
                    None,
                    BTreeMap::new(),
                );
                let prof_a = acp_profile("cli-a");
                let prof_b = acp_profile("cli-b");
                panel.set_all_profiles(
                    vec![prof_a.clone(), prof_b.clone()],
                    Vec::new(),
                    Some("cli-a".into()),
                );

                // 1. Preconnect actor 启动时经过 detach_client() 后必须保留完整暖机状态与新快照 ID。
                let id_a = core.begin_agent_session(vault.clone()).unwrap().id;
                panel.start_session_actor(
                    prof_a.clone(),
                    SessionStartMode::Preconnect {
                        local_id: id_a.clone(),
                    },
                );
                {
                    let st = panel.inner.state.borrow();
                    assert!(st.warm_preconnect);
                    assert_eq!(st.warm_profile_id.as_deref(), Some("cli-a"));
                    assert_eq!(st.warm_permission_mode, PermissionMode::Interactive);
                    assert_eq!(st.prepared_local_id.as_deref(), Some(id_a.as_str()));
                    assert!(st.active_local_session_id.is_none());
                    assert!(!st.has_bound_session());
                    assert!(!st.is_user_busy());
                }
                assert!(pump_until(4000, || panel.phase() == PanelSessionPhase::Ready));
                assert!(panel.warm_preconnect_for_test());
                assert_eq!(spawns.load(Ordering::Acquire), 1);

                // 2. 暖机期 PermissionChanged 必须同步更新 warm_permission_mode。
                let cur_gen = panel.inner.state.borrow().session_gen;
                panel.handle_controller_event(ControllerEvent::PermissionChanged {
                    gen_id: cur_gen,
                    mode: PermissionMode::AutoApprove,
                });
                {
                    let st = panel.inner.state.borrow();
                    assert_eq!(st.selected_permission_mode, PermissionMode::AutoApprove);
                    assert_eq!(st.warm_permission_mode, PermissionMode::AutoApprove);
                }

                // 3. 已有旧暖机客户端时再次启动新 Preconnect：旧客户端安全 detach 并删除空快照，不混用旧 local_id。
                let id_b = core.begin_agent_session(vault.clone()).unwrap().id;
                panel.start_session_actor(
                    prof_b.clone(),
                    SessionStartMode::Preconnect {
                        local_id: id_b.clone(),
                    },
                );
                {
                    let st = panel.inner.state.borrow();
                    assert!(st.warm_preconnect);
                    assert_eq!(st.warm_profile_id.as_deref(), Some("cli-b"));
                    assert_eq!(st.warm_permission_mode, PermissionMode::AutoApprove);
                    assert_eq!(st.prepared_local_id.as_deref(), Some(id_b.as_str()));
                    assert!(st.active_local_session_id.is_none());
                }
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready && spawns.load(Ordering::Acquire) == 2
                }));
                assert!(panel.warm_preconnect_for_test());
                assert!(pump_until(4000, || {
                    let list = core.list_agent_sessions_full(Some(vault.clone())).unwrap();
                    list.len() == 1 && list[0].id == id_b && list[0].state == SessionState::Ready
                }));

                // 4. 首句提交就地热晋升：不重拍快照、不额外 spawn CLI，完成后绑定 id_b。
                panel.inner.state.borrow_mut().selected_profile_id = Some("cli-b".into());
                assert!(panel.submit_prompt_text("Promote warm session".into()));
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready
                        && panel.active_local_session_id_for_test().as_deref()
                            == Some(id_b.as_str())
                        && !panel.warm_preconnect_for_test()
                }));
                assert_eq!(spawns.load(Ordering::Acquire), 2);
                assert_eq!(
                    core.list_agent_sessions_full(Some(vault.clone()))
                        .unwrap()
                        .len(),
                    1
                );

                // 5. 未发言暖机切档走 close -> review -> delete，零空快照孤儿。
                let id_c = core.begin_agent_session(vault.clone()).unwrap().id;
                panel.start_session_actor(
                    prof_a,
                    SessionStartMode::Preconnect {
                        local_id: id_c.clone(),
                    },
                );
                assert!(pump_until(4000, || {
                    panel.phase() == PanelSessionPhase::Ready && spawns.load(Ordering::Acquire) == 3
                }));
                panel.inner.state.borrow_mut().selected_profile_id = Some("cli-b".into());
                panel.profile_changed();
                assert!(pump_until(4000, || {
                    let list = core.list_agent_sessions_full(Some(vault.clone())).unwrap();
                    list.len() == 1 && list[0].id == id_b
                }));

                panel.teardown();
                drop(panel);
                assert!(pump_until(4000, || !background_work_pending()));
            },
        );
    }
}
