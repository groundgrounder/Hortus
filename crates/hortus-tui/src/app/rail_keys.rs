// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Left/right rail and Agent composer keyboard routing.

use crate::doc::SourcePos;
use crate::i18n::{Key, format_jumped_heading, tr};
use crate::ui::text_input::has_shortcut_modifier;
use crate::ui::{InputAction, SelectableList};
use crate::workspace::agent::{AgentPicker, EffortLevel};
use crate::workspace::index::open_error_key;
use crate::workspace::{FocusPane, LeftTab, RightTab, Workspace};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hortus_agent::ApprovalDecision;

pub(crate) fn activate_left_rail_item(ws: &mut Workspace, idx: usize) {
    match ws.left_tab {
        LeftTab::Files => {
            let rows = ws.file_tree_rows();
            if let Some(row) = rows.get(idx).cloned() {
                match row {
                    crate::workspace::FileTreeRow::Dir { rel_path, .. } => {
                        ws.toggle_dir_collapsed(&rel_path);
                    }
                    crate::workspace::FileTreeRow::File { rel_path, .. } => {
                        if let Err(err) = ws.open_note_tab(&rel_path, None) {
                            ws.toast = Some(tr(ws.lang, open_error_key(&err)).to_owned());
                        }
                    }
                }
            }
        }
        LeftTab::Search => {
            if let Some(hit) = ws.search_hits.get(idx).cloned()
                && let Err(err) = ws.open_note_tab(&hit.path, Some(hit.line))
            {
                ws.toast = Some(tr(ws.lang, open_error_key(&err)).to_owned());
            }
        }
        LeftTab::Tags => {
            ws.flush_pending_index();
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
                ws.leave_vim_insert_and_seal_undo();
                ws.focus = FocusPane::Center;
                ws.narrow_overlay_pane = None;
                if from_keyboard {
                    ws.toast = Some(format_jumped_heading(ws.lang, &title));
                }
            }
        }
        RightTab::Backlinks => {
            ws.flush_pending_index();
            if let Some(item) = ws.backlinks().get(idx).cloned()
                && let Err(err) = ws.open_note_tab(&item.source, Some(item.line))
            {
                ws.toast = Some(tr(ws.lang, open_error_key(&err)).to_owned());
            }
        }
        RightTab::Changes if from_keyboard => {
            if ws.history_session_id.is_none() {
                if ws.history_snapshot_pending() {
                    ws.toast = Some(tr(ws.lang, Key::StatusSnapshotPreparing).to_owned());
                } else if ws.history_store.is_some()
                    && ws.history_note != Some(Key::StatusHistorySkippedVault)
                {
                    ws.start_async_history_snapshot(None);
                } else {
                    let key = ws.history_note.unwrap_or(Key::StatusSnapshotUnavailable);
                    ws.toast = Some(tr(ws.lang, key).to_owned());
                }
            } else {
                ws.restore_change(idx);
            }
        }
        RightTab::Changes | RightTab::Agent => {}
    }
}

fn cycle_left_tab(ws: &mut Workspace, term_width: u16, forward: bool) {
    let next = match (ws.left_tab, forward) {
        (LeftTab::Files, true) | (LeftTab::Tags, false) => LeftTab::Search,
        (LeftTab::Search, true) | (LeftTab::Files, false) => LeftTab::Tags,
        (LeftTab::Tags, true) | (LeftTab::Search, false) => LeftTab::Files,
    };
    ws.select_left_tab(next, term_width);
}

fn cycle_right_tab(ws: &mut Workspace, term_width: u16, forward: bool) {
    let next = match (ws.right_tab, forward) {
        (RightTab::Outline, true) | (RightTab::Changes, false) => RightTab::Backlinks,
        (RightTab::Backlinks, true) | (RightTab::Agent, false) => RightTab::Changes,
        (RightTab::Changes, true) | (RightTab::Outline, false) => RightTab::Agent,
        (RightTab::Agent, true) | (RightTab::Backlinks, false) => RightTab::Outline,
    };
    ws.select_right_tab(next, term_width);
}

fn left_list_len(ws: &mut Workspace) -> usize {
    match ws.left_tab {
        LeftTab::Files => ws.file_tree_rows().len(),
        LeftTab::Search => ws.search_hits.len(),
        LeftTab::Tags => {
            ws.flush_pending_index();
            ws.tags().len()
        }
    }
}

fn right_list_len(ws: &mut Workspace) -> usize {
    match ws.right_tab {
        RightTab::Outline => ws.outline_items().len(),
        RightTab::Backlinks => {
            ws.flush_pending_index();
            ws.backlinks().len()
        }
        RightTab::Changes => ws.changes.len(),
        RightTab::Agent => 0,
    }
}

pub(super) fn handle_left_rail_key(key: KeyEvent, ws: &mut Workspace, term_width: u16) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let shortcut = has_shortcut_modifier(key.modifiers);

    if !ctrl && !alt {
        if key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && shift) {
            cycle_left_tab(ws, term_width, false);
            return;
        }
        if key.code == KeyCode::Tab {
            cycle_left_tab(ws, term_width, true);
            return;
        }
    }

    if ws.left_tab != LeftTab::Search {
        if ws.pending_rail_g {
            ws.pending_rail_g = false;
            if key.code == KeyCode::Char('g') && !shortcut {
                ws.left_selected = 0;
            }
            return;
        }
        if !shortcut {
            match key.code {
                KeyCode::Char('[') => {
                    cycle_left_tab(ws, term_width, false);
                    return;
                }
                KeyCode::Char(']') => {
                    cycle_left_tab(ws, term_width, true);
                    return;
                }
                KeyCode::Char('j') => {
                    let len = left_list_len(ws);
                    SelectableList::move_down(&mut ws.left_selected, len);
                    return;
                }
                KeyCode::Char('k') => {
                    SelectableList::move_up(&mut ws.left_selected);
                    return;
                }
                KeyCode::Char('g') => {
                    ws.pending_rail_g = true;
                    return;
                }
                KeyCode::Char('G') => {
                    ws.left_selected = left_list_len(ws).saturating_sub(1);
                    return;
                }
                KeyCode::Char('i') => {
                    ws.wide_overlay_cycle = false;
                    ws.focus = FocusPane::Center;
                    ws.narrow_overlay_pane = None;
                    return;
                }
                KeyCode::Char('x') => {
                    if ws.active_tag_filter.is_some() {
                        ws.clear_tag_filter();
                    }
                    return;
                }
                KeyCode::Char('h') if ws.left_tab == LeftTab::Files => {
                    ws.collapse_or_jump_parent();
                    return;
                }
                KeyCode::Char('l') if ws.left_tab == LeftTab::Files => {
                    ws.expand_or_open_tree_row();
                    return;
                }
                KeyCode::Char(' ') if ws.left_tab == LeftTab::Files => {
                    if let Some(crate::workspace::FileTreeRow::Dir { rel_path, .. }) =
                        ws.file_tree_rows().get(ws.left_selected).cloned()
                    {
                        ws.toggle_dir_collapsed(&rel_path);
                    }
                    return;
                }
                KeyCode::Char('a') if ws.left_tab == LeftTab::Files => {
                    let parent = ws.selected_dir_target();
                    ws.open_new_note_dialog(parent);
                    return;
                }
                KeyCode::Char('A') if ws.left_tab == LeftTab::Files => {
                    let parent = ws.selected_dir_target();
                    ws.open_new_folder_dialog(parent);
                    return;
                }
                KeyCode::Char('r') if ws.left_tab == LeftTab::Files => {
                    if let Some(row) = ws.file_tree_rows().get(ws.left_selected).cloned() {
                        ws.open_rename_dialog(row.rel_path().to_owned(), row.is_dir());
                    }
                    return;
                }
                _ => {}
            }
        }
    } else {
        ws.pending_rail_g = false;
    }

    match key.code {
        KeyCode::Up => {
            let len = left_list_len(ws);
            SelectableList::clamp(&mut ws.left_selected, len);
            SelectableList::move_up(&mut ws.left_selected);
        }
        KeyCode::Down => {
            let len = left_list_len(ws);
            SelectableList::clamp(&mut ws.left_selected, len);
            SelectableList::move_down(&mut ws.left_selected, len);
        }
        KeyCode::Esc => {
            ws.pending_rail_g = false;
            if ws.left_tab == LeftTab::Search && !ws.search_query.is_empty() {
                ws.search_query.clear();
                ws.left_selected = 0;
                ws.update_search_hits();
                return;
            }
            ws.wide_overlay_cycle = false;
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

pub(super) fn handle_right_rail_key(key: KeyEvent, ws: &mut Workspace, term_width: u16) {
    if ws.right_tab == RightTab::Agent {
        ws.pending_rail_g = false;
        handle_agent_rail_key(key, ws, term_width);
        return;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let shortcut = has_shortcut_modifier(key.modifiers);

    if !ctrl && !alt {
        if key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && shift) {
            cycle_right_tab(ws, term_width, false);
            return;
        }
        if key.code == KeyCode::Tab {
            cycle_right_tab(ws, term_width, true);
            return;
        }
    }

    if ws.pending_rail_g {
        ws.pending_rail_g = false;
        if key.code == KeyCode::Char('g') && !shortcut {
            ws.right_selected = 0;
        }
        return;
    }

    if !shortcut {
        match key.code {
            KeyCode::Char('[') => {
                cycle_right_tab(ws, term_width, false);
                return;
            }
            KeyCode::Char(']') => {
                cycle_right_tab(ws, term_width, true);
                return;
            }
            KeyCode::Char('j') => {
                let len = right_list_len(ws);
                SelectableList::move_down(&mut ws.right_selected, len);
                return;
            }
            KeyCode::Char('k') => {
                SelectableList::move_up(&mut ws.right_selected);
                return;
            }
            KeyCode::Char('g') => {
                ws.pending_rail_g = true;
                return;
            }
            KeyCode::Char('G') => {
                ws.right_selected = right_list_len(ws).saturating_sub(1);
                return;
            }
            KeyCode::Char('i') => {
                ws.wide_overlay_cycle = false;
                ws.focus = FocusPane::Center;
                ws.narrow_overlay_pane = None;
                return;
            }
            _ => {}
        }
    }

    match key.code {
        KeyCode::Esc => {
            ws.pending_rail_g = false;
            ws.wide_overlay_cycle = false;
            ws.focus = FocusPane::Center;
            ws.narrow_overlay_pane = None;
        }
        KeyCode::Up => {
            let len = right_list_len(ws);
            SelectableList::clamp(&mut ws.right_selected, len);
            SelectableList::move_up(&mut ws.right_selected);
        }
        KeyCode::Down => {
            let len = right_list_len(ws);
            SelectableList::clamp(&mut ws.right_selected, len);
            SelectableList::move_down(&mut ws.right_selected, len);
        }
        KeyCode::Enter => activate_right_rail_item(ws, ws.right_selected, true),
        KeyCode::Char('r') if ws.right_tab == RightTab::Changes && !shortcut => {
            if ws.history_session_id.is_none() {
                activate_right_rail_item(ws, ws.right_selected, true);
            } else {
                ws.restore_change(ws.right_selected);
            }
        }
        _ => {}
    }
}

fn handle_agent_rail_key(key: KeyEvent, ws: &mut Workspace, term_width: u16) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

    if ctrl && !alt && !shift && key.code == KeyCode::Char('t') {
        ws.agent.toggle_latest_thought();
        return;
    }
    if let Some(picker) = ws.agent.picker
        && !ctrl
        && !alt
        && matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
    {
        let len = match picker {
            AgentPicker::Model => ws.agent.model_options.len(),
            AgentPicker::Effort => EffortLevel::ALL.len(),
            AgentPicker::Slash => ws.agent.filtered_slash_commands().len(),
        };
        if len > 0 {
            let forward = key.code == KeyCode::Tab && !shift;
            ws.agent.picker_selected = if forward {
                (ws.agent.picker_selected + 1) % len
            } else {
                (ws.agent.picker_selected + len - 1) % len
            };
        }
        return;
    }
    if key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && shift) {
        cycle_right_tab(ws, term_width, false);
        return;
    }
    if key.code == KeyCode::Tab && !ctrl && !alt && !shift {
        cycle_right_tab(ws, term_width, true);
        return;
    }

    match key.code {
        KeyCode::Esc => {
            if ws.agent.picker.is_some() {
                ws.agent.picker = None;
            } else {
                ws.wide_overlay_cycle = false;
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
        KeyCode::Left if !ctrl && !alt && ws.agent.pending_approval.is_some() => {
            if let Some(approval) = ws.agent.pending_approval.as_mut() {
                approval.selected = (approval.selected + 2) % 3;
            }
        }
        KeyCode::Right if !ctrl && !alt && ws.agent.pending_approval.is_some() => {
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
            } else if !ctrl
                && !alt
                && !shift
                && !key
                    .modifiers
                    .intersects(KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META)
                && let Some(approval) = ws.agent.pending_approval.as_ref()
            {
                let decision = match approval.selected {
                    0 => ApprovalDecision::AllowOnce,
                    1 => ApprovalDecision::AllowAlways,
                    _ => ApprovalDecision::Deny,
                };
                ws.resolve_agent_approval(decision);
            }
        }
        KeyCode::Char(ch)
            if !ctrl
                && ws.agent.pending_approval.is_some()
                && (alt || (ws.agent.draft.is_empty() && ws.agent.picker.is_none())) =>
        {
            match ch {
                'y' | 'Y' => {
                    ws.resolve_agent_approval(ApprovalDecision::AllowOnce);
                }
                'a' | 'A' => {
                    ws.resolve_agent_approval(ApprovalDecision::AllowAlways);
                }
                'n' | 'N' => {
                    ws.resolve_agent_approval(ApprovalDecision::Deny);
                }
                _ if !alt && ws.agent.draft.handle_key(key) == InputAction::Changed => {
                    ws.agent.sync_slash_picker();
                }
                _ => {}
            }
        }
        _ => {
            if ws.agent.draft.handle_key(key) == InputAction::Changed {
                ws.agent.sync_slash_picker();
            }
        }
    }
}
