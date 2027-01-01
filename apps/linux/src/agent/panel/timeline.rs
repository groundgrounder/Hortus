// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    AgentPanel, CHANGES_DIRTY_THROTTLE, RetryAction, SegmentKey, TimelineItemRef, TraceStepRef,
    derive_session_title,
};
use crate::agent::cards::{
    ApprovalCard, AssistantMessageCard, ThoughtCard, ToolCard, TraceGroup, UserMessageCard,
    format_turn_meta,
};
use crate::agent::context_chips::chip_compact_label;
use crate::agent::message_renderer::{
    AgentLinkCallbacks, AgentRenderContext, effective_agent_render_width,
    spawn_render_assistant_markdown,
};
use crate::agent::protocol_bridge::{is_retryable_runtime_error, localize_runtime_error};
use crate::agent::session_controller::PanelSessionPhase;
use crate::agent::transcript::{
    AgentPersistenceHandle, PersistedTranscript, TRANSCRIPT_VERSION, TranscriptEntry,
    TranscriptTraceStep, TranscriptWrite, disposition_from_str, disposition_to_str,
    sanitize_step_text,
};
use crate::i18n::{Key, fmt1, tr};
use crate::knowledge::widgets::clear_box;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{
    AgentEvent, ApprovalDecision, ApprovalDisposition, ApprovalId, ApprovalOptionKind, ItemId,
    ModelId, PermissionMode, TurnId, TurnStatus, UsageScope,
};
use libadwaita as adw;
use std::rc::Rc;
use std::time::Instant;

impl AgentPanel {
    pub(super) fn handle_agent_event(&self, event: AgentEvent) {
        match event {
            AgentEvent::Ready {
                identity,
                capabilities,
            } => {
                let confirmed_model = identity
                    .model
                    .turn_confirmed
                    .or(identity.model.session_confirmed);
                let has_local_snapshot = {
                    let mut st = self.inner.state.borrow_mut();
                    if confirmed_model.is_some() {
                        st.session_model = confirmed_model;
                    }
                    let bound = st.active_local_session_id.is_some();
                    st.protocol_ready = true;
                    st.needs_resume = false;
                    st.resume_blocked = !(capabilities.load_session || capabilities.resume_session);
                    st.phase = if st.pending_first_turn_draft.is_some() {
                        PanelSessionPhase::Connecting
                    } else {
                        PanelSessionPhase::Ready
                    };
                    bound
                };
                self.restore_controls();
                self.after_control_change();
                if has_local_snapshot {
                    self.emit_changes_dirty();
                }
            }
            AgentEvent::TurnStarted { turn } => {
                self.seal_open_text_segment();
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                {
                    let mut st = self.inner.state.borrow_mut();
                    st.active_turn = Some(turn);
                    st.turn_started = Some(Instant::now());
                    st.turn_usage = None;
                    st.phase = PanelSessionPhase::Running;
                    if std::mem::take(&mut st.pending_cancel)
                        && st.active_client.as_ref().is_some_and(|c| c.cancel(turn))
                    {
                        st.phase = PanelSessionPhase::Cancelling;
                    }
                }
                let draft = self
                    .inner
                    .state
                    .borrow_mut()
                    .pending_first_turn_draft
                    .take();
                if let Some(draft) = draft {
                    let badges = draft
                        .chips
                        .iter()
                        .map(chip_compact_label)
                        .collect::<Vec<_>>();
                    self.append_user_card(&draft.raw_text, &badges);
                    let mut st = self.inner.state.borrow_mut();
                    if st.active_session_title.is_none() {
                        let title = derive_session_title(&draft.raw_text);
                        if let (Some(core), Some(id), Some(h)) =
                            (&st.core, &st.active_local_session_id, &st.persistence)
                        {
                            h.update_title(core.clone(), id.clone(), st.session_gen, title.clone());
                        }
                        st.active_session_title = Some(title);
                    }
                    drop(st);
                    self.persist_active_transcript();
                }
                self.sync_phase_ui();
            }
            AgentEvent::ThoughtDelta { turn, item, text } => {
                if text.is_empty() {
                    return;
                }
                self.ensure_messages_started();
                self.seal_open_text_segment();
                let existing = {
                    let st = self.inner.state.borrow();
                    st.active_thought_seg
                        .filter(|(t, i, _)| *t == turn && *i == item)
                        .and_then(|key| st.thought_cards.get(&key).cloned())
                };
                let card = if let Some(card) = existing {
                    card
                } else {
                    let created = ThoughtCard::new();
                    let group = self.ensure_active_trace_group();
                    group.append_item(
                        created.root().upcast_ref(),
                        Some(tr(Key::AgentCardThinkingTitle)),
                    );
                    let mut st = self.inner.state.borrow_mut();
                    let seg = st.next_seg_id;
                    st.next_seg_id = seg.wrapping_add(1);
                    let key = (turn, item, seg);
                    st.thought_cards.insert(key, created.clone());
                    st.thought_order.push(key);
                    st.active_thought_seg = Some(key);
                    if let Some(idx) = st.active_trace_timeline_idx
                        && let Some(TimelineItemRef::TraceGroup { steps }) =
                            st.timeline_items.get_mut(idx)
                    {
                        steps.push(TraceStepRef::Thought(created.clone()));
                    }
                    created
                };
                card.append_delta(&text);
                self.scroll_to_bottom_if_sticky();
            }
            AgentEvent::ToolUpdated(update) => {
                self.ensure_messages_started();
                let key = (update.turn, update.item);
                let existing = {
                    let st = self.inner.state.borrow();
                    st.tool_cards
                        .get(&key)
                        .cloned()
                        .map(|card| (card, st.tool_groups.get(&key).cloned()))
                };
                if let Some((card, group)) = existing {
                    card.apply_update(&update);
                    if let Some(group) = group {
                        group.update_live_title(&card.current_title());
                    }
                } else {
                    self.seal_open_text_segment();
                    self.seal_open_thought_segment();
                    let created = ToolCard::new(&update);
                    let title = created.current_title();
                    let group = self.ensure_active_trace_group();
                    group.append_item(created.root().upcast_ref(), Some(&title));
                    let mut st = self.inner.state.borrow_mut();
                    st.tool_cards.insert(key, created.clone());
                    st.tool_order.push(key);
                    st.tool_groups.insert(key, group);
                    if let Some(idx) = st.active_trace_timeline_idx
                        && let Some(TimelineItemRef::TraceGroup { steps }) =
                            st.timeline_items.get_mut(idx)
                    {
                        steps.push(TraceStepRef::Tool(created));
                    }
                }
                self.scroll_to_bottom_if_sticky();
                self.emit_changes_dirty_throttled();
            }
            AgentEvent::TextDelta { turn, item, text } => {
                if text.is_empty() {
                    return;
                }
                self.ensure_messages_started();
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                let existing = {
                    let st = self.inner.state.borrow();
                    st.active_text_seg
                        .filter(|(t, i, _)| *t == turn && *i == item)
                        .and_then(|key| st.assistant_cards.get(&key).cloned())
                };
                let card = if let Some(card) = existing {
                    card
                } else {
                    self.seal_open_text_segment();
                    let weak_copy = Rc::downgrade(&self.inner);
                    let weak_ins = Rc::downgrade(&self.inner);
                    let created = AssistantMessageCard::new(
                        Rc::new(move || {
                            if let Some(inner) = weak_copy.upgrade() {
                                (AgentPanel { inner })
                                    .emit_toast(tr(Key::AgentCardCopiedReplyToast));
                            }
                        }),
                        Rc::new(move |raw_md| {
                            if let Some(inner) = weak_ins.upgrade() {
                                let cb = inner
                                    .state
                                    .borrow()
                                    .callbacks
                                    .as_ref()
                                    .map(|c| Rc::clone(&c.on_insert_reply));
                                if let Some(cb) = cb {
                                    cb(raw_md);
                                }
                            }
                        }),
                    );
                    {
                        let mut st = self.inner.state.borrow_mut();
                        let seg = st.next_seg_id;
                        st.next_seg_id = seg.wrapping_add(1);
                        let key = (turn, item, seg);
                        st.assistant_cards.insert(key, created.clone());
                        st.assistant_order.push(key);
                        st.last_assistant_by_turn.insert(turn, key);
                        st.active_text_seg = Some(key);
                        st.timeline_items.push(TimelineItemRef::Assistant(key));
                    }
                    self.inner.messages_box.append(created.root());
                    created
                };
                card.append_delta(&text);
                self.scroll_to_bottom_if_sticky();
            }
            AgentEvent::ApprovalRequested(req) => {
                if self.inner.state.borrow().warm_preconnect {
                    if let Some(client) = self.inner.state.borrow().active_client.as_ref() {
                        let _ = client.decide(req.id, ApprovalDecision::Deny);
                    }
                    return;
                }
                let weak = Rc::downgrade(&self.inner);
                let card = ApprovalCard::new(
                    &req,
                    Rc::new(move |approval_id, decision| {
                        if let Some(inner) = weak.upgrade() {
                            (AgentPanel { inner }).send_approval_decision(approval_id, decision);
                        }
                    }),
                );
                let mut st = self.inner.state.borrow_mut();
                let hide = st.session_permission_mode == PermissionMode::AutoApprove
                    && req
                        .options
                        .iter()
                        .any(|o| o.kind == ApprovalOptionKind::AllowOnce);
                st.approval_cards.insert(req.id, card.clone());
                st.approval_order.push(req.id);
                if hide {
                    card.root().set_visible(false);
                    st.hidden_auto_approvals.push(req.id);
                } else {
                    drop(st);
                    self.present_approval(card);
                }
            }
            AgentEvent::ApprovalResolved { id, disposition } => {
                let mut st = self.inner.state.borrow_mut();
                let Some(card) = st.approval_cards.get(&id).cloned() else {
                    return;
                };
                let hidden = st.hidden_auto_approvals.contains(&id);
                st.hidden_auto_approvals.retain(|&other| other != id);
                drop(st);
                card.mark_resolved(disposition);
                if hidden && disposition != ApprovalDisposition::Allowed {
                    self.present_approval(card.clone());
                }
                if card.root().is_visible() {
                    self.persist_active_transcript();
                }
                let mut st = self.inner.state.borrow_mut();
                if st.phase == PanelSessionPhase::AwaitingApproval
                    && !st
                        .approval_cards
                        .values()
                        .any(|c| !c.is_resolved() && c.root().is_visible())
                {
                    st.phase = PanelSessionPhase::Running;
                    drop(st);
                    self.sync_phase_ui();
                }
            }
            AgentEvent::UsageUpdated { turn, usage } => {
                let mut st = self.inner.state.borrow_mut();
                if st.active_turn.is_some()
                    && (turn.is_none() || turn == st.active_turn)
                    && usage.scope == UsageScope::Turn
                {
                    st.turn_usage = Some(usage);
                }
            }
            AgentEvent::TurnFinished {
                turn,
                status,
                usage,
                resolved_model,
            } => {
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                let (effective_model, effective_usage, target_card, turn_keys) = {
                    let mut st = self.inner.state.borrow_mut();
                    st.active_text_seg = None;
                    let model = resolved_model.clone().or_else(|| st.session_model.clone());
                    let merged_usage = usage
                        .filter(|u| u.scope == UsageScope::Turn)
                        .or(st.turn_usage.take());
                    let card = st
                        .last_assistant_by_turn
                        .get(&turn)
                        .and_then(|k| st.assistant_cards.get(k))
                        .cloned();
                    let keys: Vec<SegmentKey> = st
                        .assistant_order
                        .iter()
                        .copied()
                        .filter(|k @ (t, _, _)| {
                            *t == turn
                                && st.assistant_cards.get(k).is_some_and(|c| {
                                    !c.is_rich_rendered()
                                        && c.current_render_generation() == 0
                                        && !c.raw_text().trim().is_empty()
                                })
                        })
                        .collect();
                    st.active_turn = None;
                    let is_live_api = st.active_client.is_some()
                        && st.protocol_ready
                        && st
                            .selected_profile_id
                            .as_deref()
                            .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                            .is_some_and(crate::agent::api_session_bridge::PanelProfile::is_api);
                    if status == TurnStatus::Completed {
                        st.last_api_turn_prompt = None;
                    }
                    if !is_live_api {
                        st.needs_resume |= status == TurnStatus::Failed;
                    }
                    st.phase = PanelSessionPhase::Ready;
                    (model, merged_usage, card, keys)
                };
                let meta = format_turn_meta(
                    effective_model.as_ref(),
                    effective_usage.as_ref(),
                    status,
                    target_card.is_none(),
                );
                if let Some(card) = target_card {
                    card.set_turn_meta(&meta);
                } else if !meta.is_empty() && status != TurnStatus::Completed {
                    let elapsed = self
                        .inner
                        .state
                        .borrow()
                        .turn_started
                        .map(|t| t.elapsed().as_secs())
                        .unwrap_or_default();
                    self.append_terminal(&format!(
                        "{meta} · {}",
                        fmt1(Key::AgentTurnSeconds, elapsed)
                    ));
                }
                for key in turn_keys {
                    self.schedule_rich_render_for_key(key);
                }
                self.sync_phase_ui();
                self.scroll_to_bottom_if_sticky();
                self.persist_active_transcript();
                self.emit_turn_settled();
            }
            AgentEvent::ControlsUpdated(controls) => {
                {
                    let mut st = self.inner.state.borrow_mut();
                    if let Some(ref model_id) = controls.current_model_id
                        && !model_id.trim().is_empty()
                    {
                        st.session_model = Some(ModelId(model_id.clone()));
                    }
                    st.session_controls = controls;
                }
                self.restore_controls();
                self.sync_phase_ui();
            }
            AgentEvent::Error(err) => {
                let action = {
                    let mut st = self.inner.state.borrow_mut();
                    st.needs_resume = true;
                    if is_retryable_runtime_error(&err) && st.active_local_session_id.is_some() {
                        RetryAction::ReconnectSession
                    } else {
                        RetryAction::None
                    }
                };
                self.show_error_banner_with_action(&localize_runtime_error(&err), action);
            }
            AgentEvent::Exited(_) => {
                self.restore_pending_first_turn_draft();
                self.cancel_snapshot();
                self.inner.state.borrow_mut().pending_permission = false;
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                let (unresolved, unrendered_keys, had_local_snapshot): (
                    Vec<ApprovalCard>,
                    Vec<SegmentKey>,
                    bool,
                ) = {
                    let mut st = self.inner.state.borrow_mut();
                    st.active_text_seg = None;
                    st.active_client = None;
                    st.active_turn = None;
                    st.warm_preconnect = false;
                    st.warm_profile_id = None;
                    st.prepared_local_id = None;
                    let bound = st.active_local_session_id.is_some();
                    st.phase = PanelSessionPhase::Exited;
                    let pending_approvals = st
                        .approval_cards
                        .values()
                        .filter(|c| !c.is_resolved())
                        .cloned()
                        .collect();
                    let pending_render = st
                        .assistant_order
                        .iter()
                        .copied()
                        .filter(|k| {
                            st.assistant_cards.get(k).is_some_and(|c| {
                                !c.is_rich_rendered()
                                    && c.current_render_generation() == 0
                                    && !c.raw_text().trim().is_empty()
                            })
                        })
                        .collect();
                    (pending_approvals, pending_render, bound)
                };
                for card in unresolved {
                    card.mark_resolved(ApprovalDisposition::Cancelled);
                }
                for key in unrendered_keys {
                    self.schedule_rich_render_for_key(key);
                }
                self.sync_phase_ui();
                if had_local_snapshot {
                    self.persist_active_transcript();
                    self.emit_turn_settled();
                }
                if self.selected_profile().is_some_and(|p| p.is_api()) {
                    self.refresh_api_models_controls();
                }
            }
        }
    }

    fn append_terminal(&self, meta: &str) {
        self.ensure_messages_started();
        let note = gtk4::Label::new(Some(meta));
        note.add_css_class("caption");
        note.add_css_class("dim-label");
        note.set_xalign(0.0);
        note.set_wrap(true);
        self.inner.messages_box.append(&note);
        self.inner
            .state
            .borrow_mut()
            .timeline_items
            .push(TimelineItemRef::Terminal(meta.into()));
    }

    fn present_approval(&self, card: ApprovalCard) {
        self.ensure_messages_started();
        self.seal_open_text_segment();
        self.seal_open_thought_segment();
        self.finalize_active_trace_group();
        card.root().set_visible(true);
        self.inner.messages_box.append(card.root());
        let mut st = self.inner.state.borrow_mut();
        if !card.is_resolved() && st.phase != PanelSessionPhase::Cancelling {
            st.phase = PanelSessionPhase::AwaitingApproval;
        }
        st.timeline_items.push(TimelineItemRef::Approval(card));
        drop(st);
        self.sync_phase_ui();
        self.scroll_to_bottom_if_sticky();
    }

    pub(super) fn reveal_hidden(&self) {
        let ids = std::mem::take(&mut self.inner.state.borrow_mut().hidden_auto_approvals);
        for id in ids {
            let card = self.inner.state.borrow().approval_cards.get(&id).cloned();
            if let Some(c) = card
                && !c.is_resolved()
            {
                self.present_approval(c);
            }
        }
    }

    fn seal_open_text_segment(&self) {
        let sealed_key = self.inner.state.borrow_mut().active_text_seg.take();
        if let Some(key) = sealed_key {
            let should_render = self
                .inner
                .state
                .borrow()
                .assistant_cards
                .get(&key)
                .is_some_and(|c| {
                    !c.is_rich_rendered()
                        && c.current_render_generation() == 0
                        && !c.raw_text().trim().is_empty()
                });
            if should_render {
                self.schedule_rich_render_for_key(key);
            }
        }
    }

    fn seal_open_thought_segment(&self) {
        self.inner.state.borrow_mut().active_thought_seg = None;
    }

    fn finalize_active_trace_group(&self) {
        let group = {
            let mut st = self.inner.state.borrow_mut();
            st.active_trace_timeline_idx = None;
            st.active_trace_group.take()
        };
        if let Some(group) = group {
            group.finalize();
        }
    }

    fn ensure_active_trace_group(&self) -> TraceGroup {
        if let Some(existing) = self.inner.state.borrow().active_trace_group.clone() {
            return existing;
        }
        let created = TraceGroup::new();
        {
            let mut st = self.inner.state.borrow_mut();
            st.active_trace_group = Some(created.clone());
            st.trace_groups.push(created.clone());
            let idx = st.timeline_items.len();
            st.timeline_items
                .push(TimelineItemRef::TraceGroup { steps: Vec::new() });
            st.active_trace_timeline_idx = Some(idx);
        }
        self.inner.messages_box.append(created.root());
        created
    }

    pub(super) fn schedule_rich_render_for_key(&self, key: SegmentKey) {
        let (card, ctx) = {
            let st = self.inner.state.borrow();
            let Some(card) = st.assistant_cards.get(&key).cloned() else {
                return;
            };
            let (Some(core), Some(diagram_engine), Some(math_service)) = (
                st.core.clone(),
                st.diagram_engine.clone(),
                st.math_service.clone(),
            ) else {
                return;
            };
            let ctx = AgentRenderContext {
                core,
                vault_root: st.vault_root.clone(),
                handle: st.handle.clone(),
                diagram_engine,
                math_service,
                font_size: st.font_size,
                code_font_family: st.code_font_family.clone(),
                content_width: effective_agent_render_width(
                    self.inner.scroll.width().max(st.last_panel_width),
                ),
                dark: adw::StyleManager::default().is_dark(),
                parent_window: st.parent_window.as_ref().and_then(glib::WeakRef::upgrade),
            };
            (card, ctx)
        };
        let markdown = card.raw_text();
        if markdown.trim().is_empty() {
            return;
        }
        let gen_token = card.next_render_generation();
        let weak_panel = Rc::downgrade(&self.inner);
        let weak_note = Rc::downgrade(&self.inner);
        let weak_tag = Rc::downgrade(&self.inner);
        let weak_ext = Rc::downgrade(&self.inner);
        let weak_exp = Rc::downgrade(&self.inner);
        let links = AgentLinkCallbacks {
            on_open_note: Rc::new(move |target, heading| {
                if let Some(inner) = weak_note.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_open_note));
                    if let Some(cb) = cb {
                        cb(target, heading);
                    }
                }
            }),
            on_open_tag: Rc::new(move |tag| {
                if let Some(inner) = weak_tag.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_open_tag));
                    if let Some(cb) = cb {
                        cb(tag);
                    }
                }
            }),
            on_open_external: Rc::new(move |url| {
                if let Some(inner) = weak_ext.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_open_external));
                    if let Some(cb) = cb {
                        cb(url);
                    }
                }
            }),
            on_export_diagram: Rc::new(move |kind, meta| {
                if let Some(inner) = weak_exp.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_export_diagram));
                    if let Some(cb) = cb {
                        cb(kind, meta);
                    }
                }
            }),
        };
        let card_check = card.clone();
        let weak_check = weak_panel.clone();
        let card_mount = card;
        spawn_render_assistant_markdown(
            markdown,
            ctx,
            links,
            gen_token,
            move |expected| {
                weak_check.upgrade().is_some_and(|inner| {
                    inner.state.borrow().assistant_cards.contains_key(&key)
                        && card_check.current_render_generation() == expected
                })
            },
            move |surface, dark, font_size| {
                card_mount.mount_rendered_surface(surface, dark, font_size);
                if let Some(inner) = weak_panel.upgrade() {
                    (AgentPanel { inner }).scroll_to_bottom_if_sticky();
                }
            },
        );
    }

    fn send_approval_decision(&self, id: ApprovalId, decision: ApprovalDecision) {
        let sent = self
            .inner
            .state
            .borrow()
            .active_client
            .as_ref()
            .is_some_and(|client| client.decide(id, decision));
        if !sent {
            self.show_error_banner(tr(Key::AgentErrTransportClosed));
        }
    }

    pub(super) fn ensure_persistence(&self) -> AgentPersistenceHandle {
        let mut st = self.inner.state.borrow_mut();
        if let Some(ref h) = st.persistence {
            return h.clone();
        }
        let handle = AgentPersistenceHandle::new();
        let queue = handle.notices();
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            while let Some(notice) = queue.next().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let crate::agent::transcript::SaveNotice::Transcript { id, result } = notice else {
                    (AgentPanel { inner }).emit_toast(tr(Key::AgentPrefsWriteError));
                    continue;
                };
                let mut st = inner.state.borrow_mut();
                if st.active_local_session_id.as_ref() != Some(&id) {
                    continue;
                }
                if result.is_err() {
                    drop(st);
                    (AgentPanel { inner }).show_error_banner(tr(Key::AgentTranscriptWriteError));
                } else if !st.truncated {
                    st.truncated = true;
                    inner.truncated_banner.set_visible(true);
                }
            }
        });
        st.persistence = Some(handle.clone());
        handle
    }

    pub(super) fn snapshot_transcript(&self) -> Option<PersistedTranscript> {
        let st = self.inner.state.borrow();
        let mut items = Vec::with_capacity(st.timeline_items.len());
        for entry in &st.timeline_items {
            match entry {
                TimelineItemRef::User(card) => {
                    let text = card.text();
                    if text.trim().is_empty() {
                        continue;
                    }
                    items.push(TranscriptEntry::User {
                        text,
                        context_badges: card.context_badges().to_vec(),
                    });
                }
                TimelineItemRef::TraceGroup { steps } => {
                    let mut out_steps = Vec::with_capacity(steps.len());
                    for step in steps {
                        match step {
                            TraceStepRef::Thought(card) => {
                                let text = card.text();
                                if !text.trim().is_empty() {
                                    out_steps.push(TranscriptTraceStep::Thought {
                                        text: sanitize_step_text(&text),
                                    });
                                }
                            }
                            TraceStepRef::Tool(card) => {
                                out_steps.push(TranscriptTraceStep::Tool {
                                    title: card.title(),
                                    tool_kind: card.tool_kind(),
                                    status: Some(card.status()),
                                    output: sanitize_step_text(&card.output_text()),
                                });
                            }
                        }
                    }
                    if !out_steps.is_empty() {
                        items.push(TranscriptEntry::TraceGroup { steps: out_steps });
                    }
                }
                TimelineItemRef::Terminal(meta) => items.push(TranscriptEntry::Assistant {
                    text: String::new(),
                    meta: meta.clone(),
                }),
                TimelineItemRef::Approval(card) => {
                    if card.root().is_visible() {
                        let disp = card
                            .disposition_value()
                            .unwrap_or(ApprovalDisposition::Cancelled);
                        items.push(TranscriptEntry::Approval {
                            title: card.title_text(),
                            disposition: disposition_to_str(disp).to_string(),
                        });
                    }
                }
                TimelineItemRef::Assistant(key) => {
                    if let Some(card) = st.assistant_cards.get(key) {
                        let text = card.raw_text();
                        if text.trim().is_empty() {
                            continue;
                        }
                        items.push(TranscriptEntry::Assistant {
                            text,
                            meta: card.meta_text(),
                        });
                    }
                }
            }
        }
        (!items.is_empty()).then_some(PersistedTranscript {
            version: TRANSCRIPT_VERSION,
            truncated: st.truncated,
            items,
        })
    }

    pub(super) fn persist_active_transcript(&self) {
        let (core, local_id, gen_id, persistence) = {
            let st = self.inner.state.borrow();
            (
                st.core.clone(),
                st.active_local_session_id.clone(),
                st.session_gen,
                st.persistence.clone(),
            )
        };
        let (Some(core), Some(local_id), Some(persistence)) = (core, local_id, persistence) else {
            return;
        };
        let Some(transcript) = self.snapshot_transcript() else {
            return;
        };
        persistence.save_transcript(
            core,
            local_id,
            gen_id,
            TranscriptWrite::Timeline(transcript),
        );
    }

    pub(super) fn render_persisted_transcript(&self, transcript: &PersistedTranscript) {
        self.clear_conversation_cards();
        self.inner.state.borrow_mut().truncated = transcript.truncated;
        self.inner
            .truncated_banner
            .set_visible(transcript.truncated);
        if transcript.items.is_empty() {
            return;
        }
        self.ensure_messages_started();
        let mut render_keys = Vec::new();
        for item in &transcript.items {
            match item {
                TranscriptEntry::User {
                    text,
                    context_badges,
                } => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let card = UserMessageCard::new_with_context(text, context_badges);
                    {
                        let mut st = self.inner.state.borrow_mut();
                        st.user_cards.push(card.clone());
                        st.timeline_items.push(TimelineItemRef::User(card.clone()));
                    }
                    self.inner.messages_box.append(card.root());
                }
                TranscriptEntry::TraceGroup { steps } => {
                    if steps.is_empty() {
                        continue;
                    }
                    let group = TraceGroup::new();
                    let mut step_refs = Vec::with_capacity(steps.len());
                    for step in steps {
                        match step {
                            TranscriptTraceStep::Thought { text } => {
                                if text.trim().is_empty() {
                                    continue;
                                }
                                let card = ThoughtCard::new();
                                card.append_delta(text);
                                group.append_item(
                                    card.root().upcast_ref(),
                                    Some(tr(Key::AgentCardThinkingTitle)),
                                );
                                let mut st = self.inner.state.borrow_mut();
                                let seg = st.next_seg_id;
                                st.next_seg_id = seg.wrapping_add(1);
                                let key = (TurnId(u64::MAX), ItemId(seg), seg);
                                st.thought_cards.insert(key, card.clone());
                                st.thought_order.push(key);
                                step_refs.push(TraceStepRef::Thought(card));
                            }
                            TranscriptTraceStep::Tool {
                                title,
                                tool_kind,
                                status,
                                output,
                            } => {
                                let card = ToolCard::new_from_transcript(
                                    title,
                                    tool_kind.clone(),
                                    status.clone(),
                                    output,
                                );
                                let cur_title = card.current_title();
                                group.append_item(card.root().upcast_ref(), Some(&cur_title));
                                let mut st = self.inner.state.borrow_mut();
                                let seg = st.next_seg_id;
                                st.next_seg_id = seg.wrapping_add(1);
                                let key = (TurnId(u64::MAX), ItemId(seg));
                                st.tool_cards.insert(key, card.clone());
                                st.tool_order.push(key);
                                st.tool_groups.insert(key, group.clone());
                                step_refs.push(TraceStepRef::Tool(card));
                            }
                        }
                    }
                    if !step_refs.is_empty() {
                        group.finalize();
                        {
                            let mut st = self.inner.state.borrow_mut();
                            st.trace_groups.push(group.clone());
                            st.timeline_items
                                .push(TimelineItemRef::TraceGroup { steps: step_refs });
                        }
                        self.inner.messages_box.append(group.root());
                    }
                }
                TranscriptEntry::Approval { title, disposition } => {
                    let disp = disposition_from_str(disposition);
                    let card = ApprovalCard::new_resolved_from_transcript(title, disp);
                    {
                        let mut st = self.inner.state.borrow_mut();
                        let seg = st.next_seg_id;
                        st.next_seg_id = seg.wrapping_add(1);
                        let id = ApprovalId(u64::MAX.saturating_sub(seg));
                        st.approval_cards.insert(id, card.clone());
                        st.approval_order.push(id);
                        st.timeline_items
                            .push(TimelineItemRef::Approval(card.clone()));
                    }
                    self.inner.messages_box.append(card.root());
                }
                TranscriptEntry::Assistant { text, meta } => {
                    if text.trim().is_empty() {
                        if !meta.is_empty() {
                            self.append_terminal(meta);
                        }
                        continue;
                    }
                    let weak_copy = Rc::downgrade(&self.inner);
                    let weak_ins = Rc::downgrade(&self.inner);
                    let card = AssistantMessageCard::new(
                        Rc::new(move || {
                            if let Some(inner) = weak_copy.upgrade() {
                                (AgentPanel { inner })
                                    .emit_toast(tr(Key::AgentCardCopiedReplyToast));
                            }
                        }),
                        Rc::new(move |raw_md| {
                            if let Some(inner) = weak_ins.upgrade() {
                                let cb = inner
                                    .state
                                    .borrow()
                                    .callbacks
                                    .as_ref()
                                    .map(|c| Rc::clone(&c.on_insert_reply));
                                if let Some(cb) = cb {
                                    cb(raw_md);
                                }
                            }
                        }),
                    );
                    card.append_delta(text);
                    if !meta.trim().is_empty() {
                        card.set_turn_meta(meta);
                    }
                    let key = {
                        let mut st = self.inner.state.borrow_mut();
                        let seg = st.next_seg_id;
                        st.next_seg_id = seg.wrapping_add(1);
                        let key = (TurnId(u64::MAX), ItemId(seg), seg);
                        st.assistant_cards.insert(key, card.clone());
                        st.assistant_order.push(key);
                        st.timeline_items.push(TimelineItemRef::Assistant(key));
                        key
                    };
                    self.inner.messages_box.append(card.root());
                    render_keys.push(key);
                }
            }
        }
        for key in render_keys {
            self.schedule_rich_render_for_key(key);
        }
        // 回放完成后自动吸底到最新消息，且不锁死用户后续向上回看。
        self.inner.auto_scroll.set(true);
        self.scroll_to_bottom_if_sticky();
    }

    pub(super) fn ensure_messages_started(&self) {
        let mut st = self.inner.state.borrow_mut();
        if !st.has_messages {
            st.has_messages = true;
            self.inner.welcome_box.set_visible(false);
        }
    }

    pub(super) fn append_user_card(
        &self,
        text: &str,
        context_badges: &[String],
    ) -> UserMessageCard {
        self.ensure_messages_started();
        self.seal_open_text_segment();
        self.seal_open_thought_segment();
        self.finalize_active_trace_group();
        let card = UserMessageCard::new_with_context(text, context_badges);
        {
            let mut st = self.inner.state.borrow_mut();
            st.user_cards.push(card.clone());
            st.timeline_items.push(TimelineItemRef::User(card.clone()));
        }
        self.inner.messages_box.append(card.root());
        self.inner.auto_scroll.set(true);
        self.scroll_to_bottom_if_sticky();
        card
    }

    pub(super) fn clear_conversation_cards(&self) {
        let (assistants, approvals) = {
            let mut st = self.inner.state.borrow_mut();
            st.has_messages = false;
            st.active_text_seg = None;
            st.active_thought_seg = None;
            st.active_trace_group = None;
            st.active_trace_timeline_idx = None;
            st.timeline_items.clear();
            st.trace_groups.clear();
            st.user_cards.clear();
            st.assistant_order.clear();
            st.last_assistant_by_turn.clear();
            st.thought_cards.clear();
            st.thought_order.clear();
            st.tool_cards.clear();
            st.tool_order.clear();
            st.tool_groups.clear();
            st.approval_order.clear();
            (
                std::mem::take(&mut st.assistant_cards),
                std::mem::take(&mut st.approval_cards),
            )
        };
        for card in assistants.into_values() {
            card.clear_callbacks();
        }
        for card in approvals.into_values() {
            card.clear_callbacks();
        }
        clear_box(&self.inner.messages_box);
        self.inner.welcome_box.set_visible(true);
        self.inner.messages_box.append(&self.inner.welcome_box);
        self.inner.auto_scroll.set(true);
    }

    pub(super) fn scroll_to_bottom_if_sticky(&self) {
        if !self.inner.auto_scroll.get() || self.inner.scroll_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.scroll_pending.set(false);
            if !inner.auto_scroll.get() {
                return;
            }
            let adj = inner.scroll.vadjustment();
            let target = (adj.upper() - adj.page_size()).max(adj.lower());
            inner.suppressing_scroll.set(true);
            adj.set_value(target);
            inner.suppressing_scroll.set(false);
        });
    }

    pub(super) fn emit_changes_dirty(&self) {
        self.inner.state.borrow_mut().last_changes_notify = Some(Instant::now());
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_changes_dirty));
        if let Some(cb) = cb {
            cb();
        }
    }

    pub(super) fn emit_changes_dirty_throttled(&self) {
        let now = Instant::now();
        let should_fire = {
            let mut st = self.inner.state.borrow_mut();
            let ok = st
                .last_changes_notify
                .is_none_or(|prev| now.saturating_duration_since(prev) >= CHANGES_DIRTY_THROTTLE);
            if ok {
                st.last_changes_notify = Some(now);
            }
            ok
        };
        if should_fire {
            let cb = self
                .inner
                .state
                .borrow()
                .callbacks
                .as_ref()
                .map(|c| Rc::clone(&c.on_changes_dirty));
            if let Some(cb) = cb {
                cb();
            }
        }
    }

    pub(super) fn emit_turn_settled(&self) {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_turn_settled));
        if let Some(cb) = cb {
            cb();
        }
    }

    pub(super) fn emit_toast(&self, msg: &str) {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_toast));
        if let Some(cb) = cb {
            cb(msg.to_string());
        }
    }
}
