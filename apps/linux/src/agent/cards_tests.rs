// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use hortus_agent::{TurnUsage, UsageScope};

#[test]
fn format_turn_meta_only_includes_reported_fields() {
    assert_eq!(
        format_turn_meta(None, None, TurnStatus::Completed, false),
        ""
    );
    let usage = TurnUsage {
        input: Some(120),
        output: Some(45),
        cache_read: None,
        cache_write: None,
        reasoning: None,
        total: Some(165),
        cost: None,
        scope: UsageScope::Turn,
    };
    let meta = format_turn_meta(
        Some(&ModelId("confirmed-model".into())),
        Some(&usage),
        TurnStatus::Completed,
        false,
    );
    assert!(meta.contains("confirmed-model"), "{meta}");
    assert!(meta.contains("120") && meta.contains("45"), "{meta}");

    let cancelled = format_turn_meta(None, None, TurnStatus::Cancelled, true);
    assert!(!cancelled.is_empty());
}

#[test]
fn cards_cap_tool_output_and_fallback_approval_options() {
    crate::platform::style::run_on_gtk_test_thread(
        "cards_cap_tool_output_and_fallback_approval_options",
        || {
            let tool = ToolCard::new(&ToolUpdate {
                turn: hortus_agent::TurnId(2),
                item: hortus_agent::ItemId(3),
                kind: Some("read".into()),
                title: Some("Read note".into()),
                status: Some("completed".into()),
                content: Vec::new(),
                structured_content: vec![hortus_agent::StructuredContent(
                    (0..400)
                        .map(|i| format!("\"line-{i}\""))
                        .collect::<Vec<_>>()
                        .join("\n"),
                )],
            });
            let expander = tool
                .root()
                .first_child()
                .and_downcast::<gtk4::Expander>()
                .expect("tool card should start with an expander");
            let scrolled = expander
                .child()
                .and_downcast::<gtk4::ScrolledWindow>()
                .expect("tool output should live in a scrolled window");
            assert_eq!(scrolled.hscrollbar_policy(), gtk4::PolicyType::Never);
            assert_eq!(scrolled.vscrollbar_policy(), gtk4::PolicyType::Automatic);
            assert_eq!(scrolled.max_content_height(), 200);
            assert!(scrolled.propagates_natural_height());
            assert!(scrolled.has_css_class("hortus-agent-trace-body"));
            assert!(tool.root().has_css_class("hortus-agent-trace-row"));
            assert!(!tool.root().has_css_class("hortus-agent-tool-card"));
            assert!(!tool.is_expanded());
            tool.set_expanded(true);
            assert!(tool.is_expanded());
            assert!(
                scrolled
                    .child()
                    .is_some_and(|child| child.is::<gtk4::TextView>()),
                "scrolled window should wrap the read-only output view"
            );
            assert!(tool.output_text().contains("line-399"));

            let expected = [
                (
                    tr(Key::AgentCardApprovalAllowOnce),
                    ApprovalDecision::AllowOnce,
                ),
                (
                    tr(Key::AgentCardApprovalAllowAlways),
                    ApprovalDecision::AllowAlways,
                ),
                (tr(Key::AgentCardApprovalDeny), ApprovalDecision::Deny),
            ];
            for (index, (label, decision)) in expected.iter().enumerate() {
                let decisions = Rc::new(RefCell::new(Vec::new()));
                let dec_clone = Rc::clone(&decisions);
                let approval = ApprovalCard::new(
                    &ApprovalRequest {
                        id: ApprovalId(11),
                        turn: hortus_agent::TurnId(1),
                        item: None,
                        title: None,
                        options: vec![],
                    },
                    Rc::new(move |id, d| dec_clone.borrow_mut().push((id, d))),
                );
                assert!(approval.root().has_css_class("hortus-agent-approval-card"));
                assert!(
                    !approval.status_visible(),
                    "pending approval must hide status_label (no orange Pending badge)"
                );
                assert!(
                    approval
                        .title_label()
                        .has_css_class("hortus-agent-approval-command"),
                    "pending approval title must use monospace command style"
                );
                let row = approval
                    .root()
                    .last_child()
                    .and_downcast::<gtk4::Box>()
                    .expect("approval card should use a horizontal Box for its minimal action bar");
                assert_eq!(row.orientation(), gtk4::Orientation::Horizontal);
                assert_eq!(row.spacing(), 4);
                assert_eq!(row.margin_top(), 2);
                assert!(row.hexpands());
                let visible_btns = approval.visible_action_buttons();
                assert_eq!(
                    visible_btns.len(),
                    3,
                    "empty fallback request should display ✓, ×, and Always Allow"
                );
                assert_eq!(
                    visible_btns[0].icon_name().as_deref(),
                    Some("object-select-symbolic")
                );
                assert!(visible_btns[0].has_css_class("flat"));
                assert!(visible_btns[0].has_css_class("hortus-agent-approval-icon-btn"));
                assert!(visible_btns[0].has_css_class("hortus-agent-approval-allow-btn"));
                assert_eq!(
                    visible_btns[0].tooltip_text().as_deref(),
                    Some(tr(Key::AgentCardApprovalAllowOnce))
                );
                assert_eq!(
                    visible_btns[1].icon_name().as_deref(),
                    Some("window-close-symbolic")
                );
                assert!(visible_btns[1].has_css_class("flat"));
                assert!(visible_btns[1].has_css_class("hortus-agent-approval-icon-btn"));
                assert!(visible_btns[1].has_css_class("hortus-agent-approval-deny-btn"));
                assert_eq!(
                    visible_btns[1].tooltip_text().as_deref(),
                    Some(tr(Key::AgentCardApprovalDeny))
                );
                let always_lbl = visible_btns[2]
                    .child()
                    .and_downcast::<gtk4::Label>()
                    .expect("Always Allow button should wrap an ellipsizable Label");
                assert_eq!(always_lbl.text(), tr(Key::AgentCardApprovalAllowAlways));
                assert!(always_lbl.is_single_line_mode());
                assert_eq!(always_lbl.ellipsize(), gtk4::pango::EllipsizeMode::End);
                assert!(visible_btns[2].has_css_class("flat"));
                assert!(visible_btns[2].has_css_class("hortus-agent-approval-always-btn"));
                assert_eq!(
                    approval.button_labels(),
                    expected
                        .iter()
                        .map(|(label, _)| label.to_string())
                        .collect::<Vec<_>>(),
                    "empty options should fall back to localized standard buttons"
                );
                assert_eq!(approval.button_labels()[index], *label);

                approval.trigger_option(index);
                assert_eq!(
                    decisions.borrow().as_slice(),
                    &[(ApprovalId(11), *decision)]
                );
                assert!(!approval.any_button_sensitive());
            }
        },
    );
}

#[test]
fn cards_render_thought_collapsed_tool_inplace_and_approval_once() {
    crate::platform::style::run_on_gtk_test_thread(
        "cards_render_thought_collapsed_tool_inplace_and_approval_once",
        || {
            let user = UserMessageCard::new_with_context("hello", &["Alpha.md".into()]);
            assert_eq!(user.text(), "hello");
            assert_eq!(user.context_badges(), &["Alpha.md"]);
            assert_eq!(UserMessageCard::new("plain").text(), "plain");

            let assistant = AssistantMessageCard::new(Rc::new(|| {}), Rc::new(|_| {}));
            assistant.append_delta("part 1 ");
            assistant.append_delta("part 2");
            assistant.set_turn_meta("model-x");
            assert_eq!(assistant.raw_text(), "part 1 part 2");
            assert_eq!(assistant.meta_text(), "model-x");
            assistant.clear_callbacks();

            let thought = ThoughtCard::new();
            assert!(!thought.is_expanded());
            thought.append_delta("step A");
            thought.set_expanded(true);
            assert!(thought.is_expanded());
            assert_eq!(thought.text(), "step A");

            let tool = ToolCard::new(&ToolUpdate {
                turn: hortus_agent::TurnId(1),
                item: hortus_agent::ItemId(1),
                kind: Some("edit".into()),
                title: Some("Update note".into()),
                status: Some("in_progress".into()),
                content: Vec::new(),
                structured_content: vec![],
            });
            assert_eq!(tool.title(), "Update note");
            assert_eq!(tool.status(), "in_progress");
            tool.apply_update(&ToolUpdate {
                turn: hortus_agent::TurnId(1),
                item: hortus_agent::ItemId(1),
                kind: None,
                title: None,
                status: Some("completed".into()),
                content: Vec::new(),
                structured_content: vec![hortus_agent::StructuredContent("{\"ok\":true}".into())],
            });
            assert_eq!(tool.title(), "Update note");
            assert_eq!(tool.status(), "completed");
            assert!(tool.output_text().contains("\"ok\": true"));

            let decisions = Rc::new(RefCell::new(Vec::new()));
            let dec_clone = Rc::clone(&decisions);
            let approval = ApprovalCard::new(
                &ApprovalRequest {
                    id: ApprovalId(7),
                    turn: hortus_agent::TurnId(1),
                    item: None,
                    title: Some("Allow edit".into()),
                    options: vec![
                        hortus_agent::ApprovalOption {
                            kind: ApprovalOptionKind::AllowOnce,
                            label: "Allow".into(),
                        },
                        hortus_agent::ApprovalOption {
                            kind: ApprovalOptionKind::RejectOnce,
                            label: "Deny".into(),
                        },
                    ],
                },
                Rc::new(move |id, d| dec_clone.borrow_mut().push((id, d))),
            );
            assert_eq!(approval.button_labels(), vec!["Allow", "Deny"]);
            assert!(!approval.status_visible());
            assert_eq!(
                approval.visible_action_buttons().len(),
                2,
                "2-option request without AllowAlways must only render ✓ and ×"
            );
            assert!(approval.any_button_sensitive());
            approval.trigger_option(0);
            approval.trigger_option(1);
            assert!(!approval.any_button_sensitive());
            assert_eq!(
                decisions.borrow().as_slice(),
                &[(ApprovalId(7), ApprovalDecision::Select(0))]
            );
            approval.mark_resolved(ApprovalDisposition::Allowed);
            assert_eq!(approval.disposition(), Some(ApprovalDisposition::Allowed));
            assert!(!approval.actions_visible());
            assert!(approval.status_visible());
            assert!(approval.is_resolved_compact());

            // TraceGroup 多步骤归组与折叠/展开行为校验
            let group = TraceGroup::new();
            let t1 = ThoughtCard::new();
            t1.append_delta("step 1");
            group.append_item(t1.root().upcast_ref(), Some("Thinking"));
            assert!(
                !group.is_grouped(),
                "single trace item should not render group header"
            );
            assert!(group.is_expanded());
            let tool2 = ToolCard::new(&ToolUpdate {
                turn: hortus_agent::TurnId(1),
                item: hortus_agent::ItemId(2),
                kind: Some("read".into()),
                title: Some("Read Overview.md".into()),
                status: Some("in_progress".into()),
                content: Vec::new(),
                structured_content: vec![],
            });
            group.append_item(tool2.root().upcast_ref(), Some("Read Overview.md"));
            assert!(group.is_grouped(), "two or more trace items must group");
            assert_eq!(group.item_count(), 2);
            assert!(group.summary_text().contains("Read Overview.md"));
            group.finalize();
            assert!(
                !group.is_expanded(),
                "multi-step group must collapse on finalize"
            );
            assert!(group.summary_text().contains('2'));
            group.trigger_toggle();
            assert!(
                group.is_expanded(),
                "clicking trace group header must expand"
            );
        },
    );
}

#[test]
fn approval_card_minimal_inline_four_and_two_options_contracts() {
    crate::platform::style::run_on_gtk_test_thread(
        "approval_card_minimal_inline_four_and_two_options_contracts",
        || {
            let display = gtk4::gdk::Display::default().expect("gdk display");
            let theme = gtk4::IconTheme::for_display(&display);
            assert!(
                theme.has_icon("object-select-symbolic"),
                "object-select-symbolic icon must exist in icon theme"
            );
            assert!(
                theme.has_icon("window-close-symbolic"),
                "window-close-symbolic icon must exist in icon theme"
            );

            let four_options = vec![
                hortus_agent::ApprovalOption {
                    kind: ApprovalOptionKind::AllowOnce,
                    label: "Allow once".into(),
                },
                hortus_agent::ApprovalOption {
                    kind: ApprovalOptionKind::AllowAlways,
                    label: "Always allow".into(),
                },
                hortus_agent::ApprovalOption {
                    kind: ApprovalOptionKind::RejectOnce,
                    label: "Reject".into(),
                },
                hortus_agent::ApprovalOption {
                    kind: ApprovalOptionKind::RejectAlways,
                    label: "Always reject".into(),
                },
            ];

            // 逐一验证点击可见 ✓（index 0）、×（index 2）、Always allow（index 1）
            // 以及内部保留槽位 trigger_option(3) 均派发正确决策并即时锁定全部按钮。
            for (click_target, expected_idx) in [
                (Some(0usize), 0usize),
                (Some(1usize), 2usize),
                (Some(2usize), 1usize),
                (None, 3usize),
            ] {
                let decisions = Rc::new(RefCell::new(Vec::new()));
                let dec_clone = Rc::clone(&decisions);
                let cmd = "echo \"approval test\" && date -u +\"%Y-%m-%dT%H:%M:%SZ\"";
                let card = ApprovalCard::new(
                    &ApprovalRequest {
                        id: ApprovalId(42),
                        turn: hortus_agent::TurnId(1),
                        item: None,
                        title: Some(cmd.into()),
                        options: four_options.clone(),
                    },
                    Rc::new(move |id, d| dec_clone.borrow_mut().push((id, d))),
                );

                assert!(card.root().has_css_class("hortus-agent-approval-card"));
                assert!(!card.root().has_css_class("hortus-agent-approval-resolved"));
                assert!(!card.status_visible());
                assert!(
                    card.title_label()
                        .has_css_class("hortus-agent-approval-command")
                );
                assert_eq!(card.title_label().tooltip_text().as_deref(), Some(cmd));
                assert!(card.title_label().wraps());

                assert_eq!(
                    card.button_labels(),
                    vec!["Allow once", "Always allow", "Reject", "Always reject"]
                );
                let visible = card.visible_action_buttons();
                assert_eq!(
                    visible.len(),
                    3,
                    "4-option request must only show ✓, ×, and Always allow (never Always reject)"
                );
                assert_eq!(
                    visible[0].icon_name().as_deref(),
                    Some("object-select-symbolic")
                );
                assert_eq!(visible[0].tooltip_text().as_deref(), Some("Allow once"));
                assert_eq!(
                    visible[1].icon_name().as_deref(),
                    Some("window-close-symbolic")
                );
                assert_eq!(visible[1].tooltip_text().as_deref(), Some("Reject"));
                let always_lbl = visible[2]
                    .child()
                    .and_downcast::<gtk4::Label>()
                    .expect("Always allow label");
                assert_eq!(always_lbl.text(), "Always allow");
                assert!(always_lbl.is_single_line_mode());
                assert_eq!(always_lbl.ellipsize(), gtk4::pango::EllipsizeMode::End);

                // 确认中间存在弹性空白 spacer
                let mut row_children = Vec::new();
                let mut ch = card.actions_row().first_child();
                while let Some(c) = ch {
                    row_children.push(c.clone());
                    ch = c.next_sibling();
                }
                assert_eq!(row_children.len(), 4);
                assert!(
                    row_children[2].hexpands() && !row_children[2].is::<gtk4::Button>(),
                    "spacer between × and Always allow must expand horizontally"
                );

                if let Some(vis_idx) = click_target {
                    visible[vis_idx].emit_clicked();
                } else {
                    card.trigger_option(expected_idx);
                }
                // 重复点击必须被忽略
                visible[0].emit_clicked();
                visible[1].emit_clicked();
                visible[2].emit_clicked();
                assert!(!card.any_button_sensitive());
                assert_eq!(
                    decisions.borrow().as_slice(),
                    &[(ApprovalId(42), ApprovalDecision::Select(expected_idx))]
                );

                let disp = if expected_idx == 2 || expected_idx == 3 {
                    ApprovalDisposition::Denied
                } else {
                    ApprovalDisposition::Allowed
                };
                card.mark_resolved(disp);
                assert!(!card.actions_visible());
                assert!(card.status_visible());
                assert!(card.is_resolved_compact());
                assert!(
                    !card
                        .title_label()
                        .has_css_class("hortus-agent-approval-command")
                );
                assert!(
                    card.title_label()
                        .has_css_class("hortus-agent-approval-resolved-title")
                );
                assert!(card.title_label().is_single_line_mode());
                assert_eq!(
                    card.title_label().ellipsize(),
                    gtk4::pango::EllipsizeMode::End
                );
            }

            // 仅含永久授权时须明确显示文字，拒绝按钮保留原选项索引。
            let decisions = Rc::new(RefCell::new(Vec::new()));
            let dec_clone = Rc::clone(&decisions);
            let fallback_kind_card = ApprovalCard::new(
                &ApprovalRequest {
                    id: ApprovalId(43),
                    turn: hortus_agent::TurnId(1),
                    item: None,
                    title: Some("Run check".into()),
                    options: vec![
                        hortus_agent::ApprovalOption {
                            kind: ApprovalOptionKind::AllowAlways,
                            label: "Always allow".into(),
                        },
                        hortus_agent::ApprovalOption {
                            kind: ApprovalOptionKind::RejectAlways,
                            label: "Always reject".into(),
                        },
                    ],
                },
                Rc::new(move |id, d| dec_clone.borrow_mut().push((id, d))),
            );
            let vis = fallback_kind_card.visible_action_buttons();
            assert_eq!(vis.len(), 2);
            assert_eq!(vis[0].icon_name().as_deref(), Some("window-close-symbolic"));
            assert!(vis[1].icon_name().is_none());
            assert_eq!(
                vis[1].child().and_downcast::<gtk4::Label>().unwrap().text(),
                tr(Key::AgentCardApprovalAllowAlways)
            );
            vis[1].emit_clicked();
            assert_eq!(
                decisions.borrow().as_slice(),
                &[(ApprovalId(43), ApprovalDecision::Select(0))]
            );
        },
    );
}

#[test]
fn l30c_a4_tool_status_localization_and_raw_tooltip() {
    crate::platform::style::run_on_gtk_test_thread("l30c_a4_status", || {
        for (raw, key) in [
            ("denied", Key::AgentCardApprovalDenied),
            ("deny", Key::AgentCardApprovalDenied),
            ("declined", Key::AgentCardApprovalDenied),
            ("rejected", Key::AgentCardApprovalDenied),
            ("error", Key::AgentPanelStatusFailed),
            ("failed", Key::AgentPanelStatusFailed),
            ("aborted", Key::AgentCardApprovalCancelled),
            ("cancelled", Key::AgentCardApprovalCancelled),
            ("timeout", Key::AgentToolTimedOut),
            ("timed_out", Key::AgentToolTimedOut),
            ("expired", Key::AgentCardApprovalExpired),
        ] {
            let card = ToolCard::new_from_transcript("test", None, Some(raw.into()), "");
            assert!(
                card.status_label
                    .has_css_class("hortus-agent-trace-status-err")
            );
            assert_eq!(card.status_label.text(), tr(key));
            assert_eq!(card.status_label.tooltip_text().as_deref(), Some(raw));
        }
    });
}
