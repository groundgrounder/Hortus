// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Left/right rail and Agent composer keyboard routing.

use crate::doc::SourcePos;
use crate::i18n::format_jumped_heading;
use crate::ui::text_input::has_shortcut_modifier;
use crate::ui::{InputAction, SelectableList};
use crate::workspace::agent::{AgentPicker, EffortLevel};
use crate::workspace::{FocusPane, LeftTab, RightTab, Workspace};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hortus_agent::ApprovalDecision;

pub(crate) fn activate_left_rail_item(ws: &mut Workspace, idx: usize) {
    match ws.left_tab {
        LeftTab::Files => {
            if let Some(rel) = ws.filtered_files().get(idx).cloned() {
                let _ = ws.open_note_tab(&rel, None);
            }
        }
        LeftTab::Search => {
            if let Some(hit) = ws.search_hits.get(idx).cloned() {
                let _ = ws.open_note_tab(&hit.path, Some(hit.line));
            }
        }
        LeftTab::Tags => {
            if let Some(tag) = ws.tags().get(idx) {
                let t = tag.tag.clone();
                ws.toggle_tag_filter(&t);
            }
        }
    }
}

pub(crate) fn activate_right_rail_item(ws: &mut Workspace, idx: usize, from_keyboard: bool) {
    match ws.right_tab {
        RightTab::Outline => {
            if let Some(item) = ws.outline_items().get(idx) {
                let target_line = item.line;
                let title = item.title.clone();
                ws.active_session_mut().jump_to_pos(
                    SourcePos {
                        line: target_line,
                        byte_col: 0,
                    },
                    true,
                );
                ws.vim.reset_to_normal();
                ws.focus = FocusPane::Center;
                if from_keyboard {
                    ws.narrow_overlay_pane = None;
                    ws.toast = Some(format_jumped_heading(ws.lang, &title));
                }
            }
        }
        RightTab::Backlinks => {
            if let Some(item) = ws.backlinks().get(idx).cloned() {
                let _ = ws.open_note_tab(&item.source, Some(item.line));
            }
        }
        RightTab::Changes if from_keyboard => {
            ws.restore_change(idx);
        }
        RightTab::Changes | RightTab::Agent => {}
    }
}

pub(super) fn handle_left_rail_key(key: KeyEvent, ws: &mut Workspace) {
    match key.code {
        KeyCode::Up => SelectableList::move_up(&mut ws.left_selected),
        KeyCode::Down => {
            let len = match ws.left_tab {
                LeftTab::Files => ws.filtered_files().len(),
                LeftTab::Search => ws.search_hits.len(),
                LeftTab::Tags => ws.tags().len(),
            };
            SelectableList::move_down(&mut ws.left_selected, len);
        }
        KeyCode::Esc => {
            ws.focus = FocusPane::Center;
            ws.narrow_overlay_pane = None;
        }
        KeyCode::Enter => activate_left_rail_item(ws, ws.left_selected),
        _ if ws.left_tab == LeftTab::Search
            && ws.search_query.handle_key(key) == InputAction::Changed =>
        {
            ws.left_selected = 0;
            ws.update_search_hits();
        }
        _ => {}
    }
}

pub(super) fn handle_right_rail_key(key: KeyEvent, ws: &mut Workspace) {
    if ws.right_tab == RightTab::Agent {
        handle_agent_rail_key(key, ws);
        return;
    }
    match key.code {
        KeyCode::Esc => {
            ws.focus = FocusPane::Center;
            ws.narrow_overlay_pane = None;
        }
        KeyCode::Up => SelectableList::move_up(&mut ws.right_selected),
        KeyCode::Down => {
            let len = match ws.right_tab {
                RightTab::Outline => ws.outline_items().len(),
                RightTab::Backlinks => ws.backlinks().len(),
                RightTab::Changes => ws.changes.len(),
                RightTab::Agent => 0,
            };
            SelectableList::move_down(&mut ws.right_selected, len);
        }
        KeyCode::Enter => activate_right_rail_item(ws, ws.right_selected, true),
        KeyCode::Char('r')
            if ws.right_tab == RightTab::Changes && !has_shortcut_modifier(key.modifiers) =>
        {
            ws.restore_change(ws.right_selected);
        }
        _ => {}
    }
}

fn handle_agent_rail_key(key: KeyEvent, ws: &mut Workspace) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

    if ctrl && !alt && !shift && key.code == KeyCode::Char('t') {
        ws.agent.toggle_latest_thought();
        return;
    }
    if key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && shift) {
        ws.cycle_agent_effort();
        return;
    }

    match key.code {
        KeyCode::Esc => {
            if ws.agent.picker.is_some() {
                ws.agent.picker = None;
            } else if ws.agent.active_turn.is_some() {
                ws.cancel_agent_turn();
            } else {
                ws.focus = FocusPane::Center;
                ws.narrow_overlay_pane = None;
            }
        }
        KeyCode::Up => {
            if ws.agent.picker.is_some() {
                SelectableList::move_up(&mut ws.agent.picker_selected);
            } else {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(1);
            }
        }
        KeyCode::Down => {
            if let Some(picker) = ws.agent.picker {
                let len = match picker {
                    AgentPicker::Model => ws.agent.model_options.len(),
                    AgentPicker::Effort => EffortLevel::ALL.len(),
                    AgentPicker::Slash => ws.agent.filtered_slash_commands().len(),
                };
                SelectableList::move_down(&mut ws.agent.picker_selected, len);
            } else {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(1);
            }
        }
        KeyCode::PageUp => {
            ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(8);
        }
        KeyCode::PageDown => {
            ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(8);
        }
        KeyCode::Left if ws.agent.draft.is_empty() && ws.agent.pending_approval.is_some() => {
            if let Some(approval) = ws.agent.pending_approval.as_mut() {
                approval.selected = (approval.selected + 2) % 3;
            }
        }
        KeyCode::Right if ws.agent.draft.is_empty() && ws.agent.pending_approval.is_some() => {
            if let Some(approval) = ws.agent.pending_approval.as_mut() {
                approval.selected = (approval.selected + 1) % 3;
            }
        }
        KeyCode::Enter => {
            if let Some(picker) = ws.agent.picker {
                let sel = ws.agent.picker_selected;
                match picker {
                    AgentPicker::Model => {
                        ws.select_agent_model_option(sel);
                    }
                    AgentPicker::Effort => {
                        if let Some(&level) = EffortLevel::ALL.get(sel) {
                            ws.set_agent_effort(level);
                        }
                    }
                    AgentPicker::Slash => {
                        let cmds = ws.agent.filtered_slash_commands();
                        if let Some(spec) = cmds.get(sel) {
                            ws.execute_agent_slash_spec(spec.cmd);
                        } else if ws.agent.draft.as_str().trim().starts_with('/') {
                            let draft = ws.agent.draft.as_str().to_owned();
                            ws.execute_agent_slash_command(&draft);
                        }
                    }
                }
            } else if ws.agent.draft.as_str().trim().starts_with('/') {
                let draft = ws.agent.draft.as_str().to_owned();
                if !ws.execute_agent_slash_command(&draft) {
                    ws.send_agent_message(draft);
                }
            } else if !ws.agent.draft.as_str().trim().is_empty() {
                let draft = ws.agent.draft.as_str().to_owned();
                ws.send_agent_message(draft);
            } else if let Some(approval) = ws.agent.pending_approval.as_ref() {
                let decision = match approval.selected {
                    0 => ApprovalDecision::AllowOnce,
                    1 => ApprovalDecision::AllowAlways,
                    _ => ApprovalDecision::Deny,
                };
                ws.resolve_agent_approval(decision);
            }
        }
        KeyCode::Char(ch) if alt && !ctrl && ws.agent.pending_approval.is_some() => match ch {
            'y' | 'Y' => {
                ws.resolve_agent_approval(ApprovalDecision::AllowOnce);
            }
            'a' | 'A' => {
                ws.resolve_agent_approval(ApprovalDecision::AllowAlways);
            }
            'n' | 'N' => {
                ws.resolve_agent_approval(ApprovalDecision::Deny);
            }
            _ => {}
        },
        _ => {
            if ws.agent.draft.handle_key(key) == InputAction::Changed {
                ws.agent.sync_slash_picker();
            }
        }
    }
}
