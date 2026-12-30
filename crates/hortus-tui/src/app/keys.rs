// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Keyboard routing for modals, rails, Agent composer, Settings, and document editing.

use crate::app::doc_keys::{handle_document_key, switch_workspace_mode};
use crate::app::vim::{VimMode, handle_vim_key, is_redo_key};
use crate::doc::layout::VisualLayout;
use crate::doc::{Mode, SaveError, SourcePos};
use crate::graphics::Rasterizer;
use crate::i18n::{Key, tr};
use crate::theme::THEME_FAMILIES;
use crate::tty::{CellMetrics, ImageRegistry, Proto};
use crate::ui::text_input::has_shortcut_modifier;
use crate::ui::{InputAction, SelectableList};
use crate::workspace::agent::{AgentPicker, EffortLevel};
use crate::workspace::{
    AgentField, FocusPane, Keymap, LeftTab, RightTab, SettingsProfileKind, SettingsTab, Workspace,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hortus_agent::ApprovalDecision;

#[allow(clippy::too_many_arguments)]
pub fn handle_workspace_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    content_w: usize,
    viewport_rows: usize,
    term_width: u16,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    if ctrl && key.code == KeyCode::Char('q') {
        ws.pending_close_tab = None;
        ws.pending_restore_confirm = None;
        let snap = ws.dirty_tabs_snapshot();
        if !snap.is_empty() && ws.pending_quit_confirm.as_ref() != Some(&snap) {
            ws.pending_quit_confirm = Some(snap);
            ws.toast = Some(tr(ws.lang, Key::StatusQuitDirtyPrompt).to_owned());
            return false;
        }
        return true;
    }

    if ctrl && key.code == KeyCode::Char('c') {
        if ws.settings.open {
            if ws.settings.editing_field.is_some() {
                cancel_settings_edit(ws);
            } else {
                close_settings(ws);
            }
            return false;
        }
        if ws.diagram_viewer.open {
            ws.diagram_viewer.open = false;
            return false;
        }
        if ws.quick_open.open {
            ws.quick_open.open = false;
            ws.quick_open.query.clear();
            return false;
        }
        if ws.keymap == Keymap::Vim && ws.focus == FocusPane::Center && ws.vim.prompt.is_some() {
            ws.vim.prompt = None;
            return false;
        }
        if ws.focus == FocusPane::Right
            && ws.right_tab == RightTab::Agent
            && ws.agent.active_turn.is_some()
        {
            ws.cancel_agent_turn();
            return false;
        }
        if ws.keymap == Keymap::Vim
            && ws.focus == FocusPane::Center
            && ws.vim.mode != VimMode::Normal
        {
            ws.vim.reset_to_normal();
            return false;
        }
        ws.pending_close_tab = None;
        ws.pending_restore_confirm = None;
        let snap = ws.dirty_tabs_snapshot();
        if !snap.is_empty() && ws.pending_quit_confirm.as_ref() != Some(&snap) {
            ws.pending_quit_confirm = Some(snap);
            ws.toast = Some(tr(ws.lang, Key::StatusQuitDirtyPrompt).to_owned());
            return false;
        }
        return true;
    }

    let is_close_tab = ctrl && key.code == KeyCode::Char('w') && ws.is_folder();
    let is_changes_restore = !ws.settings.open
        && !ws.quick_open.open
        && !ws.diagram_viewer.open
        && ws.focus == FocusPane::Right
        && ws.right_tab == RightTab::Changes
        && ((key.code == KeyCode::Enter && !has_shortcut_modifier(key.modifiers))
            || (key.code == KeyCode::Char('r') && !has_shortcut_modifier(key.modifiers)));
    ws.pending_quit_confirm = None;
    if !is_close_tab {
        ws.pending_close_tab = None;
    }
    if !is_changes_restore {
        ws.pending_restore_confirm = None;
    }

    if (ctrl && matches!(key.code, KeyCode::Char(',' | '，'))) || key.code == KeyCode::F(2) {
        if ws.settings.open {
            close_settings(ws);
        } else {
            ws.quick_open.open = false;
            ws.diagram_viewer.open = false;
            ws.open_settings(ws.settings.tab);
        }
        return false;
    }

    if ws.diagram_viewer.open {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ws.diagram_viewer.open = false,
            KeyCode::Char('+') | KeyCode::Char('=') => ws.diagram_viewer.zoom_by(0.15),
            KeyCode::Char('-') | KeyCode::Char('_') => ws.diagram_viewer.zoom_by(-0.15),
            KeyCode::Left => ws.diagram_viewer.pan_by(-4, 0),
            KeyCode::Right => ws.diagram_viewer.pan_by(4, 0),
            KeyCode::Up => ws.diagram_viewer.pan_by(0, -2),
            KeyCode::Down => ws.diagram_viewer.pan_by(0, 2),
            _ => {}
        }
        return false;
    }

    if ws.settings.open {
        handle_settings_key(key, ws);
        return false;
    }

    if ws.quick_open.open {
        match key.code {
            KeyCode::Up => SelectableList::move_up(&mut ws.quick_open.selected),
            KeyCode::Down => {
                SelectableList::move_down(&mut ws.quick_open.selected, ws.quick_open.entries.len());
            }
            _ => match ws.quick_open.query.handle_key(key) {
                InputAction::Cancel => {
                    ws.quick_open.open = false;
                    ws.quick_open.query.clear();
                }
                InputAction::Submit => {
                    ws.execute_quick_open_selected();
                }
                InputAction::Changed => {
                    ws.quick_open.selected = 0;
                    ws.rebuild_quick_open_entries();
                }
                InputAction::Ignored => {}
            },
        }
        return false;
    }

    if alt {
        match key.code {
            KeyCode::Char('r') | KeyCode::Char('R') if ws.is_folder() => {
                ws.toggle_right_rail(term_width);
                return false;
            }
            KeyCode::Char(d @ '1'..='9') if ws.is_folder() => {
                ws.switch_tab((d as u8 - b'1') as usize);
                return false;
            }
            _ => {}
        }
    }

    if ctrl {
        match key.code {
            KeyCode::Char('p') => {
                ws.open_quick_open("");
                return false;
            }
            KeyCode::Char('m') if ws.is_folder() => {
                let already_agent = ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent;
                ws.select_right_tab(RightTab::Agent, term_width);
                if already_agent {
                    ws.toggle_agent_picker(AgentPicker::Model);
                } else {
                    ws.agent.picker = Some(AgentPicker::Model);
                    ws.agent.picker_selected = ws
                        .agent
                        .model_options
                        .iter()
                        .position(|o| {
                            o.profile_id == ws.agent.selected_profile_id
                                && o.model_id == ws.agent.selected_model_id
                        })
                        .unwrap_or(0);
                }
                return false;
            }
            KeyCode::Char('b') if ws.is_folder() => {
                ws.toggle_left_rail(term_width);
                return false;
            }
            KeyCode::Char('w') if ws.is_folder() => {
                ws.close_active_tab();
                return false;
            }
            KeyCode::Char('o') if !ws.is_folder() => {
                if ws.upgrade_standalone_to_folder().is_err() {
                    ws.toast = Some(tr(ws.lang, Key::StatusUpgradeFailed).to_owned());
                }
                return false;
            }
            KeyCode::Char('e') => {
                let next = if ws.active_session().mode == Mode::Read {
                    Mode::Edit
                } else {
                    Mode::Read
                };
                ws.vim.reset_to_normal();
                switch_workspace_mode(
                    ws,
                    layout,
                    next,
                    rasterizer,
                    image_registry,
                    cell_metrics,
                    content_w,
                    viewport_rows,
                );
                ws.toast = None;
                return false;
            }
            KeyCode::Char('/') | KeyCode::Char('_') | KeyCode::Char('7') => {
                let next = if ws.active_session().mode == Mode::Source {
                    Mode::Edit
                } else {
                    Mode::Source
                };
                ws.vim.reset_to_normal();
                switch_workspace_mode(
                    ws,
                    layout,
                    next,
                    rasterizer,
                    image_registry,
                    cell_metrics,
                    content_w,
                    viewport_rows,
                );
                ws.toast = None;
                return false;
            }
            KeyCode::Char('g') if ws.focus == FocusPane::Center => {
                let _ = ws.queue_external_editor();
                return false;
            }
            KeyCode::Char('s') => {
                let msg = match ws.save_active_tab() {
                    Ok(()) => ws.toast.clone(),
                    Err(SaveError::Changed) => Some(tr(ws.lang, Key::StatusConflict).to_owned()),
                    Err(SaveError::Missing) => Some(tr(ws.lang, Key::StatusMissing).to_owned()),
                    Err(SaveError::Io(_)) => Some(tr(ws.lang, Key::StatusSaveFailed).to_owned()),
                };
                ws.toast = msg;
                return false;
            }
            _ => {}
        }
    }

    let typing_in_center = ws.focus == FocusPane::Center
        && (ws.active_session().mode != Mode::Read || ws.keymap == Keymap::Vim);
    let typing_in_search = ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search;
    let typing_in_agent = ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent;
    if ws.is_folder() && !typing_in_center && !typing_in_search && !typing_in_agent && !ctrl && !alt
    {
        match key.code {
            KeyCode::Char('1') => {
                ws.select_left_tab(LeftTab::Files, term_width);
                return false;
            }
            KeyCode::Char('2') => {
                ws.select_left_tab(LeftTab::Search, term_width);
                return false;
            }
            KeyCode::Char('3') => {
                ws.select_left_tab(LeftTab::Tags, term_width);
                return false;
            }
            KeyCode::Char('4') => {
                ws.select_right_tab(RightTab::Outline, term_width);
                return false;
            }
            KeyCode::Char('5') => {
                ws.select_right_tab(RightTab::Backlinks, term_width);
                return false;
            }
            KeyCode::Char('6') => {
                ws.select_right_tab(RightTab::Changes, term_width);
                return false;
            }
            KeyCode::Char('7') => {
                ws.select_right_tab(RightTab::Agent, term_width);
                return false;
            }
            _ => {}
        }
    }

    if ws.focus == FocusPane::Left {
        handle_left_rail_key(key, ws);
        return false;
    }
    if ws.focus == FocusPane::Right {
        handle_right_rail_key(key, ws);
        return false;
    }

    if ws.keymap == Keymap::Default && ctrl && ws.active_session().mode != Mode::Read {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        if key.code == KeyCode::Char('z') && !shift {
            if ws.active_session_mut().undo() {
                ws.toast = None;
            }
            if !ws.active_session().dirty {
                ws.pending_close_tab = None;
            }
            return false;
        }
        if is_redo_key(key) {
            if ws.active_session_mut().redo() {
                ws.toast = None;
            }
            if !ws.active_session().dirty {
                ws.pending_close_tab = None;
            }
            return false;
        }
    }

    if ws.keymap == Keymap::Vim {
        if ws.vim.prompt.is_none()
            && key.code == KeyCode::Enter
            && try_activate_center_enter(ws, layout, alt)
        {
            return false;
        }
        let quit = handle_vim_key(
            key,
            ws,
            layout,
            rasterizer,
            image_registry,
            cell_metrics,
            content_w,
            viewport_rows,
        );
        if !ws.active_session().dirty {
            ws.pending_close_tab = None;
        }
        return quit;
    }

    if key.code == KeyCode::Enter && try_activate_center_enter(ws, layout, alt) {
        return false;
    }
    if key.code == KeyCode::Esc && ws.narrow_overlay_pane.is_some() {
        ws.narrow_overlay_pane = None;
        return false;
    }

    handle_document_key(key, ws, layout, viewport_rows);
    if !ws.active_session().dirty {
        ws.pending_close_tab = None;
    }
    false
}

fn try_activate_center_enter(ws: &mut Workspace, layout: &VisualLayout, alt: bool) -> bool {
    if ws.active_session().mode == Mode::Read || alt {
        let byte_off = ws.active_session().byte_offset_of_cursor();
        if ws.follow_wikilink_at(byte_off) {
            return true;
        }
    }
    if ws.active_session().mode == Mode::Read
        && let Some(diag_idx) = layout.diagram_index_at_line(ws.active_session().cursor.line)
        && let Some(block) = layout.diagrams.get(diag_idx)
    {
        ws.open_diagram_viewer(diag_idx, block.source.clone());
        return true;
    }
    false
}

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
                    ws.toast = Some(format!("{} {title}", tr(ws.lang, Key::StatusJumpedHeading)));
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

fn handle_left_rail_key(key: KeyEvent, ws: &mut Workspace) {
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

fn handle_right_rail_key(key: KeyEvent, ws: &mut Workspace) {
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

    if ctrl && key.code == KeyCode::Char('t') {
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

pub(super) fn close_settings(ws: &mut Workspace) {
    cancel_settings_edit(ws);
    ws.settings.cancel_connection_test();
    ws.settings.open = false;
    ws.settings.feedback = None;
}

pub(super) fn cancel_settings_edit(ws: &mut Workspace) {
    match ws.settings.editing_field.take() {
        Some(AgentField::BaseUrl) => ws.settings.base_url_draft.rollback_edit(),
        Some(AgentField::ApiKey) => ws.settings.api_key_draft.rollback_edit(),
        None => {}
    }
}

fn handle_settings_key(key: KeyEvent, ws: &mut Workspace) {
    if let Some(field) = ws.settings.editing_field {
        let action = match field {
            AgentField::BaseUrl => ws.settings.base_url_draft.handle_key(key),
            AgentField::ApiKey => ws.settings.api_key_draft.handle_key(key),
        };
        match action {
            InputAction::Cancel => {
                cancel_settings_edit(ws);
            }
            InputAction::Submit => {
                let saved = match field {
                    AgentField::BaseUrl => ws.save_settings_base_url(),
                    AgentField::ApiKey => ws.save_settings_api_key(),
                };
                if saved {
                    ws.settings.editing_field = None;
                }
            }
            InputAction::Changed | InputAction::Ignored => {}
        }
        return;
    }

    let is_cli_agent = ws.settings.tab == SettingsTab::Agent
        && matches!(
            ws.settings
                .profiles
                .get(ws.settings.active_profile_idx)
                .map(|p| &p.kind),
            Some(SettingsProfileKind::Cli { .. })
        );
    match key.code {
        KeyCode::Esc => {
            close_settings(ws);
        }
        KeyCode::Tab => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Editor,
                SettingsTab::Editor => SettingsTab::Agent,
                SettingsTab::Agent => SettingsTab::Appearance,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::BackTab => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Agent,
                SettingsTab::Editor => SettingsTab::Appearance,
                SettingsTab::Agent => SettingsTab::Editor,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::Char('1') => ws.switch_settings_tab(SettingsTab::Appearance),
        KeyCode::Char('2') => ws.switch_settings_tab(SettingsTab::Editor),
        KeyCode::Char('3') => ws.switch_settings_tab(SettingsTab::Agent),
        KeyCode::Char('s') if ws.settings.tab == SettingsTab::Agent && !is_cli_agent => {
            ws.settings.show_api_key = !ws.settings.show_api_key;
        }
        KeyCode::Char('t') if ws.settings.tab == SettingsTab::Agent && !is_cli_agent => {
            ws.test_settings_connection();
        }
        KeyCode::Char('o') if !has_shortcut_modifier(key.modifiers) => {
            close_settings(ws);
            if ws.open_config_toml_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusOpenConfigFailed).to_owned());
            }
        }
        KeyCode::Up => {
            if is_cli_agent && ws.settings.selected_row == 3 {
                ws.settings.selected_row = 0;
            } else {
                SelectableList::move_up(&mut ws.settings.selected_row);
            }
        }
        KeyCode::Down => {
            if is_cli_agent && ws.settings.selected_row == 0 {
                ws.settings.selected_row = 3;
            } else {
                let max_len = match ws.settings.tab {
                    SettingsTab::Appearance | SettingsTab::Editor | SettingsTab::Agent => 4,
                };
                SelectableList::move_down(&mut ws.settings.selected_row, max_len);
            }
        }
        KeyCode::Left => cycle_settings_row(ws, -1),
        KeyCode::Right => cycle_settings_row(ws, 1),
        KeyCode::Enter => match (ws.settings.tab, ws.settings.selected_row) {
            (SettingsTab::Appearance, 2) => {
                close_settings(ws);
                if ws.open_custom_theme_tab().is_err() {
                    ws.toast = Some(tr(ws.lang, Key::SettingsOpenCustomFailed).to_owned());
                }
            }
            (SettingsTab::Agent, 1) => {
                if matches!(
                    ws.settings
                        .profiles
                        .get(ws.settings.active_profile_idx)
                        .map(|p| &p.kind),
                    Some(SettingsProfileKind::Api { .. })
                ) {
                    ws.settings.base_url_draft.begin_edit();
                    ws.settings.editing_field = Some(AgentField::BaseUrl);
                }
            }
            (SettingsTab::Agent, 2) => {
                if matches!(
                    ws.settings
                        .profiles
                        .get(ws.settings.active_profile_idx)
                        .map(|p| &p.kind),
                    Some(SettingsProfileKind::Api { .. })
                ) {
                    ws.settings.api_key_draft.begin_edit();
                    ws.settings.editing_field = Some(AgentField::ApiKey);
                }
            }
            (SettingsTab::Agent, 3) => ws.copy_mcp_config(),
            (SettingsTab::Appearance, 3) => ws.toggle_language(),
            _ => cycle_settings_row(ws, 1),
        },
        _ => {}
    }
}

fn cycle_settings_row(ws: &mut Workspace, dir: isize) {
    match (ws.settings.tab, ws.settings.selected_row) {
        (SettingsTab::Appearance, 0) => {
            let total = THEME_FAMILIES.len() + 1;
            let cur = if ws.palette.ansi {
                THEME_FAMILIES.len()
            } else {
                THEME_FAMILIES
                    .iter()
                    .position(|(_, _, d, l)| ws.palette.slug == *d || ws.palette.slug == *l)
                    .unwrap_or(0)
            };
            let next = ((cur as isize + dir).rem_euclid(total as isize)) as usize;
            if next == THEME_FAMILIES.len() {
                ws.apply_theme_slug("ansi");
            } else {
                let (_, _, d, l) = THEME_FAMILIES[next];
                ws.apply_theme_slug(if ws.palette.dark { d } else { l });
            }
        }
        (SettingsTab::Appearance, 1) => ws.toggle_theme_dark_light(!ws.palette.dark),
        (SettingsTab::Appearance, 3) => ws.toggle_language(),
        (SettingsTab::Editor, 0) => {
            let modes = [Mode::Read, Mode::Edit, Mode::Source];
            let cur = modes
                .iter()
                .position(|&m| m == ws.configured_default_mode())
                .unwrap_or(0);
            let next = ((cur as isize + dir).rem_euclid(modes.len() as isize)) as usize;
            ws.apply_default_mode(modes[next]);
        }
        (SettingsTab::Editor, 1) => {
            let next = match ws.proto {
                Proto::Kitty => Proto::Ascii,
                Proto::Ascii => Proto::Kitty,
            };
            ws.apply_graphics_protocol(next);
        }
        (SettingsTab::Editor, 2) => ws.apply_osc66_scale(!ws.osc66_enabled),
        (SettingsTab::Editor, 3) => {
            let next = match ws.keymap {
                Keymap::Default => Keymap::Vim,
                Keymap::Vim => Keymap::Default,
            };
            ws.apply_keymap(next);
        }
        (SettingsTab::Agent, 0) if !ws.settings.profiles.is_empty() => {
            let len = ws.settings.profiles.len() as isize;
            let next = ((ws.settings.active_profile_idx as isize + dir).rem_euclid(len)) as usize;
            ws.select_settings_profile(next);
        }
        _ => {}
    }
}
