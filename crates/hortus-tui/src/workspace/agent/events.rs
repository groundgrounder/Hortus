// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Unified API/CLI Agent event reduction and error localization.

use crate::i18n::{Key, Lang, tr};
use crate::workspace::agent::{
    ActiveBackend, AgentApprovalState, AgentMessage, AgentPanelState, AgentToolTrace,
    ToolRunStatus, format_tool_title, redact_secrets,
};
use hortus_agent::api::ApiAgentEvent;
use hortus_agent::{AgentEvent, ErrorCode, RuntimeError, ToolUpdate, TurnId, TurnStatus};
use std::time::Instant;

pub use crate::i18n::localized_api_error;

pub fn localized_runtime_error(lang: Lang, err: &RuntimeError) -> &'static str {
    match err.code {
        ErrorCode::UnsupportedCapability => tr(lang, Key::AgentErrUnsupported),
        ErrorCode::Timeout => tr(lang, Key::AgentErrTimeout),
        ErrorCode::TurnBusy => tr(lang, Key::AgentErrTurnBusy),
        ErrorCode::ApprovalExpired => tr(lang, Key::AgentErrApprovalExpired),
        ErrorCode::SpawnFailed => tr(lang, Key::AgentErrSpawnFailed),
        ErrorCode::InvalidConfig | ErrorCode::InvalidInput => tr(lang, Key::AgentErrInvalidConfig),
        ErrorCode::TransportClosed => tr(lang, Key::AgentErrClosed),
        _ => tr(lang, Key::AgentErrProtocol),
    }
}

pub fn apply_api_event(
    agent: &mut AgentPanelState,
    event: ApiAgentEvent,
    lang: Lang,
) -> (bool, bool) {
    let mut fs_changed = false;
    let mut turn_finished = false;
    match event {
        ApiAgentEvent::Ready { .. } | ApiAgentEvent::UsageUpdated { .. } => {}
        ApiAgentEvent::TurnStarted { turn } => agent.active_turn = Some(turn),
        ApiAgentEvent::ThoughtDelta { turn, delta } => push_thought(agent, turn, &delta),
        ApiAgentEvent::TextDelta { turn, delta } => push_text(agent, turn, &delta),
        ApiAgentEvent::ToolUpdated(update) => {
            fs_changed = apply_tool_update(agent, &update, lang);
        }
        ApiAgentEvent::ApprovalRequested(req) => {
            let fallback = tr(lang, Key::AgentToolFallback);
            let secrets = agent.all_active_secrets();
            let title = redact_secrets(
                req.title.as_deref().unwrap_or(fallback),
                secrets.iter().map(String::as_str),
            );
            agent.pending_approval = Some(AgentApprovalState {
                id: req.id,
                title,
                selected: 0,
            });
        }
        ApiAgentEvent::ApprovalResolved { id, .. } => clear_resolved_approval(agent, id),
        ApiAgentEvent::TurnFinished { turn, status } => {
            finish_turn(agent, turn, status, lang);
            fs_changed = true;
            turn_finished = true;
        }
        ApiAgentEvent::Error { turn, error } => {
            push_error(agent, turn, localized_api_error(lang, error).to_owned());
        }
        ApiAgentEvent::Exited => {
            agent.finalize_all_thought_timers();
            agent.active_turn = None;
            agent.pending_approval = None;
            turn_finished = true;
        }
    }
    (fs_changed, turn_finished)
}

pub fn apply_cli_event(
    agent: &mut AgentPanelState,
    event: AgentEvent,
    lang: Lang,
) -> (bool, bool, bool) {
    let mut fs_changed = false;
    let mut turn_finished = false;
    let mut controls_updated = false;
    match event {
        AgentEvent::Ready { .. } | AgentEvent::UsageUpdated { .. } => {}
        AgentEvent::ControlsUpdated(controls) => {
            if let Some(ActiveBackend::Cli {
                profile_id,
                controls: slot,
                ..
            }) = agent.backend.as_mut()
            {
                *slot = controls.clone();
                agent.cli_controls.insert(profile_id.clone(), controls);
                controls_updated = true;
            }
        }
        AgentEvent::TurnStarted { turn } => agent.active_turn = Some(turn),
        AgentEvent::ThoughtDelta { turn, text, .. } => push_thought(agent, turn, &text),
        AgentEvent::TextDelta { turn, text, .. } => push_text(agent, turn, &text),
        AgentEvent::ToolUpdated(update) => {
            fs_changed = apply_tool_update(agent, &update, lang);
        }
        AgentEvent::ApprovalRequested(req) => {
            let fallback = tr(lang, Key::AgentToolFallback);
            let secrets = agent.all_active_secrets();
            let title = redact_secrets(
                req.title.as_deref().unwrap_or(fallback),
                secrets.iter().map(String::as_str),
            );
            agent.pending_approval = Some(AgentApprovalState {
                id: req.id,
                title,
                selected: 0,
            });
        }
        AgentEvent::ApprovalResolved { id, .. } => clear_resolved_approval(agent, id),
        AgentEvent::TurnFinished { turn, status, .. } => {
            finish_turn(agent, turn, status, lang);
            fs_changed = true;
            turn_finished = true;
        }
        AgentEvent::Error(err) => {
            let turn = agent.active_turn;
            push_error(agent, turn, localized_runtime_error(lang, &err).to_owned());
        }
        AgentEvent::Exited(_) => {
            agent.finalize_all_thought_timers();
            agent.active_turn = None;
            agent.pending_approval = None;
            turn_finished = true;
        }
    }
    (fs_changed, turn_finished, controls_updated)
}

pub(super) fn flush_stream_tail(display: &mut String, tail: &mut String, secrets: &[String]) {
    if tail.is_empty() {
        return;
    }
    let chunk = std::mem::take(tail);
    display.push_str(&chunk);
    if !secrets.is_empty() {
        *display = redact_secrets(display, secrets.iter().map(String::as_str));
    }
}

fn longest_secret_prefix_len(text: &str, secrets: &[String]) -> usize {
    let max_hold = text.len().min(
        secrets
            .iter()
            .map(|s| s.len().saturating_sub(1))
            .max()
            .unwrap_or(0),
    );
    let mut best = 0usize;
    for secret in secrets {
        let cap = secret.len().saturating_sub(1).min(max_hold);
        for len in (1..=cap).rev() {
            if len <= best {
                break;
            }
            if text.len() >= len
                && text.is_char_boundary(text.len() - len)
                && secret.starts_with(&text[text.len() - len..])
            {
                best = len;
                break;
            }
        }
    }
    best
}

fn append_stream_redacted(
    display: &mut String,
    tail: &mut String,
    delta: &str,
    secrets: &[String],
) {
    if secrets.is_empty() {
        display.push_str(delta);
        return;
    }
    tail.push_str(delta);
    let redacted = redact_secrets(tail, secrets.iter().map(String::as_str));
    let hold = longest_secret_prefix_len(&redacted, secrets);
    let split = redacted.len().saturating_sub(hold);
    let split = if redacted.is_char_boundary(split) {
        split
    } else {
        redacted.len()
    };
    display.push_str(&redacted[..split]);
    tail.clear();
    tail.push_str(&redacted[split..]);
    // Also catch any secret that completed right across `display` boundary.
    if display.len() <= 256 {
        *display = redact_secrets(display, secrets.iter().map(String::as_str));
    }
}

fn push_thought(agent: &mut AgentPanelState, turn: TurnId, delta: &str) {
    let secrets = agent.all_active_secrets();
    let msg = ensure_assistant_message(agent, turn);
    if msg.thought_started.is_none() && msg.thought_elapsed_fixed.is_none() {
        msg.thought_started = Some(Instant::now());
    }
    append_stream_redacted(&mut msg.thought, &mut msg.thought_tail, delta, &secrets);
}

fn push_text(agent: &mut AgentPanelState, turn: TurnId, delta: &str) {
    let secrets = agent.all_active_secrets();
    let msg = ensure_assistant_message(agent, turn);
    flush_stream_tail(&mut msg.thought, &mut msg.thought_tail, &secrets);
    msg.finalize_thought_timer();
    append_stream_redacted(&mut msg.text, &mut msg.text_tail, delta, &secrets);
}

fn apply_tool_update(agent: &mut AgentPanelState, update: &ToolUpdate, lang: Lang) -> bool {
    let status = ToolRunStatus::from_wire(update.status.as_deref());
    let secrets = agent.all_active_secrets();
    let title = redact_secrets(
        &format_tool_title(update, lang),
        secrets.iter().map(String::as_str),
    );
    let output = redact_secrets(
        &update.content.join(" "),
        secrets.iter().map(String::as_str),
    );
    let msg = ensure_assistant_message(agent, update.turn);
    if let Some(existing) = msg.traces.iter_mut().find(|t| t.item_id == update.item.0) {
        existing.title = title;
        existing.status = status;
        existing.output = output;
    } else {
        msg.traces.push(AgentToolTrace {
            item_id: update.item.0,
            title,
            status,
            output,
        });
    }
    matches!(status, ToolRunStatus::Completed | ToolRunStatus::Failed)
}

fn clear_resolved_approval(agent: &mut AgentPanelState, id: hortus_agent::ApprovalId) {
    if agent
        .pending_approval
        .as_ref()
        .is_some_and(|pending| pending.id == id)
    {
        agent.pending_approval = None;
    }
}

fn finish_turn(agent: &mut AgentPanelState, turn: TurnId, status: TurnStatus, lang: Lang) {
    let secrets = agent.all_active_secrets();
    let msg = ensure_assistant_message(agent, turn);
    flush_stream_tail(&mut msg.thought, &mut msg.thought_tail, &secrets);
    flush_stream_tail(&mut msg.text, &mut msg.text_tail, &secrets);
    msg.finalize_thought_timer();
    if status == TurnStatus::Cancelled && msg.error_note.is_none() {
        msg.error_note = Some(tr(lang, Key::AgentTurnCancelled).to_owned());
    }
    agent.active_turn = None;
    agent.pending_approval = None;
}

fn push_error(agent: &mut AgentPanelState, turn: Option<TurnId>, localized: String) {
    let secrets = agent.all_active_secrets();
    let clean = redact_secrets(&localized, secrets.iter().map(String::as_str));
    if let Some(turn_id) = turn {
        let msg = ensure_assistant_message(agent, turn_id);
        msg.finalize_thought_timer();
        msg.error_note = Some(clean);
    } else {
        agent.messages.push(AgentMessage::notice(clean, false));
    }
}

fn ensure_assistant_message(agent: &mut AgentPanelState, turn: TurnId) -> &mut AgentMessage {
    if let Some(pos) = agent
        .messages
        .iter()
        .rposition(|m| m.turn_id == Some(turn.0))
    {
        return &mut agent.messages[pos];
    }
    let short = agent.current_model_short();
    agent
        .messages
        .push(AgentMessage::assistant(short, agent.effort, Some(turn.0)));
    agent.messages.last_mut().unwrap()
}
