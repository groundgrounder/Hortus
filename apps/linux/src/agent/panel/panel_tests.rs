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
