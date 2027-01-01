// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Top-level keyboard routing for modals, shortcuts, rails, and document editing.

use crate::app::doc_keys::{handle_document_key, switch_workspace_mode};
use crate::app::rail_keys::{handle_left_rail_key, handle_right_rail_key};
use crate::app::settings_keys::{cancel_settings_edit, close_settings, handle_settings_key};
use crate::app::vim::{VimMode, handle_vim_key, is_redo_key};
use crate::doc::Mode;
use crate::doc::layout::VisualLayout;
use crate::graphics::Rasterizer;
use crate::i18n::{Key, tr};
use crate::render::is_viewport_too_small;
use crate::tty::{CellMetrics, ImageRegistry};
use crate::ui::text_input::has_shortcut_modifier;
use crate::ui::{InputAction, SelectableList};
use crate::workspace::agent::AgentPicker;
use crate::workspace::{FocusPane, Keymap, LeftTab, RightTab, Workspace};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui_core::layout::Rect;

pub(crate) use crate::app::rail_keys::{activate_left_rail_item, activate_right_rail_item};
pub(crate) use crate::app::settings_keys::close_settings as close_settings_modal;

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
    if key.kind == KeyEventKind::Release {
        return false;
    }

    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let pure_ctrl = ctrl && !alt && !shift;
    let is_press = key.kind == KeyEventKind::Press;

    if is_viewport_too_small(Rect::new(0, 0, term_width, ws.last_frame_height)) {
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        if pure_ctrl && key.code == KeyCode::Char('q') {
            if !is_press {
                return false;
            }
            ws.pending_close_tab = None;
            ws.pending_restore_confirm = None;
            ws.pending_force_save = None;
            let snap = ws.dirty_tabs_snapshot();
            if !snap.is_empty() && ws.pending_quit_confirm.as_ref() != Some(&snap) {
                ws.pending_quit_confirm = Some(snap);
                ws.toast = Some(tr(ws.lang, Key::StatusQuitDirtyPrompt).to_owned());
                return false;
            }
            return true;
        }
        ws.clear_pending_confirms();
        if (key.code == KeyCode::Esc && !ctrl && !alt)
            || (pure_ctrl && key.code == KeyCode::Char('c'))
        {
            ws.toast = None;
        }
        return false;
    }

    if pure_ctrl && key.code == KeyCode::Char('q') {
        if !is_press {
            return false;
        }
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        ws.pending_close_tab = None;
        ws.pending_restore_confirm = None;
        ws.pending_force_save = None;
        let snap = ws.dirty_tabs_snapshot();
        if !snap.is_empty() && ws.pending_quit_confirm.as_ref() != Some(&snap) {
            ws.pending_quit_confirm = Some(snap);
            ws.toast = Some(tr(ws.lang, Key::StatusQuitDirtyPrompt).to_owned());
            return false;
        }
        return true;
    }

    if pure_ctrl && key.code == KeyCode::Char('c') {
        if !is_press {
            return false;
        }
        if ws.pending_ctrl_w || ws.pending_rail_g {
            ws.pending_ctrl_w = false;
            ws.pending_rail_g = false;
            return false;
        }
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
        if ws.agent.picker.is_some() {
            ws.agent.picker = None;
            return false;
        }
        if ws.keymap == Keymap::Vim && ws.focus == FocusPane::Center && ws.vim.prompt.is_some() {
            ws.vim.prompt = None;
            return false;
        }
        if ws.keymap == Keymap::Vim && ws.focus == FocusPane::Center {
            if ws.vim.mode != VimMode::Normal {
                ws.leave_vim_insert_and_seal_undo();
                return false;
            }
            if ws.vim.has_pending() {
                ws.vim.clear_pending();
                return false;
            }
        }
        if ws.history_snapshot_pending() {
            ws.cancel_pending_snapshot(true, false);
            ws.toast = Some(tr(ws.lang, Key::StatusSnapshotCancelled).to_owned());
            return false;
        }
        if ws.focus == FocusPane::Right
            && ws.right_tab == RightTab::Agent
            && !ws.agent.draft.is_empty()
        {
            ws.agent.draft.clear();
            ws.agent.picker = None;
            return false;
        }
        if ws.agent.active_turn.is_some() || ws.agent.starting_cli() {
            ws.cancel_agent_turn();
            return false;
        }
        if ws.narrow_overlay_pane.is_some() {
            ws.narrow_overlay_pane = None;
            ws.focus = FocusPane::Center;
            return false;
        }
        ws.clear_pending_confirms();
        ws.toast = Some(tr(ws.lang, Key::StatusPressCtrlQToQuit).to_owned());
        return false;
    }

    let modal_open = ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open;
    let is_ctrl_w_prefix_ctx = ws.is_folder()
        && ws.keymap == Keymap::Vim
        && !modal_open
        && (ws.focus != FocusPane::Center
            || (ws.vim.mode != VimMode::Insert && ws.vim.prompt.is_none()));
    let is_close_tab = pure_ctrl
        && key.code == KeyCode::Char('w')
        && ws.is_folder()
        && ws.keymap == Keymap::Default;
    let is_changes_restore = !ws.settings.open
        && !ws.quick_open.open
        && !ws.diagram_viewer.open
        && ws.focus == FocusPane::Right
        && ws.right_tab == RightTab::Changes
        && ((key.code == KeyCode::Enter && !has_shortcut_modifier(key.modifiers))
            || (key.code == KeyCode::Char('r') && !has_shortcut_modifier(key.modifiers)));
    let is_save = pure_ctrl && key.code == KeyCode::Char('s');
    let had_pending_confirm = ws.pending_quit_confirm.is_some()
        || (!is_close_tab && ws.pending_close_tab.is_some())
        || (!is_changes_restore && ws.pending_restore_confirm.is_some())
        || (!is_save && ws.pending_force_save.is_some());
    if had_pending_confirm {
        let keep_close = is_close_tab.then_some(ws.pending_close_tab).flatten();
        let keep_restore = is_changes_restore
            .then(|| ws.pending_restore_confirm.clone())
            .flatten();
        let keep_save = is_save.then_some(ws.pending_force_save).flatten();
        ws.clear_pending_confirms();
        ws.pending_close_tab = keep_close;
        ws.pending_restore_confirm = keep_restore;
        ws.pending_force_save = keep_save;
        ws.toast = None;
    }

    if (pure_ctrl && matches!(key.code, KeyCode::Char(',' | '，'))) || key.code == KeyCode::F(2) {
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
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

    if ws.pending_ctrl_w {
        if !is_press {
            return false;
        }
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        if key.code == KeyCode::F(6) && !ctrl && !alt {
            ws.cycle_focus_visible(term_width, !shift);
            return false;
        }
        if !alt && !shift {
            match key.code {
                KeyCode::Char('h') => ws.step_focus_pane(false, term_width),
                KeyCode::Char('l') => ws.step_focus_pane(true, term_width),
                KeyCode::Char('w') => ws.cycle_next_pane_expanding(term_width),
                KeyCode::Char('c') if !ctrl => {
                    ws.close_active_tab();
                }
                _ => {}
            }
        }
        return false;
    }

    if key.code == KeyCode::F(6) && !ctrl && !alt {
        if is_press {
            ws.cycle_focus_visible(term_width, !shift);
        }
        return false;
    }

    if pure_ctrl && ws.is_folder() && !ws.tabs.is_empty() {
        match key.code {
            KeyCode::PageUp => {
                let len = ws.tabs.len();
                ws.switch_tab((ws.active_tab + len - 1) % len);
                return false;
            }
            KeyCode::PageDown => {
                let len = ws.tabs.len();
                ws.switch_tab((ws.active_tab + 1) % len);
                return false;
            }
            _ => {}
        }
    }

    if alt && !ctrl {
        match key.code {
            KeyCode::Char('r') | KeyCode::Char('R') if ws.is_folder() => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                ws.toggle_right_rail(term_width);
                return false;
            }
            KeyCode::Char(d @ '1'..='9') if ws.is_folder() => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                ws.switch_tab((d as u8 - b'1') as usize);
                return false;
            }
            _ => {}
        }
    }

    if pure_ctrl {
        ws.pending_rail_g = false;
        match key.code {
            KeyCode::Char('p') => {
                ws.open_quick_open("");
                return false;
            }
            KeyCode::Char('m') => {
                if !ws.is_folder() {
                    ws.toast = Some(tr(ws.lang, Key::AgentStandaloneOnlyHint).to_owned());
                    return false;
                }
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
            KeyCode::Char('w') if is_ctrl_w_prefix_ctx => {
                if is_press {
                    ws.pending_ctrl_w = true;
                    ws.pending_rail_g = false;
                }
                return false;
            }
            KeyCode::Char('w') if ws.is_folder() && ws.keymap == Keymap::Default => {
                if is_press {
                    ws.close_active_tab();
                }
                return false;
            }
            KeyCode::Char('o') if !ws.is_folder() => {
                ws.toast = None;
                if ws.upgrade_standalone_to_folder().is_err() && ws.toast.is_none() {
                    ws.toast = Some(tr(ws.lang, Key::StatusUpgradeFailed).to_owned());
                }
                return false;
            }
            KeyCode::Char('e') => {
                if ws.keymap == Keymap::Vim {
                    if ws.active_session().mode == Mode::Source {
                        switch_workspace_mode(
                            ws,
                            layout,
                            Mode::Edit,
                            rasterizer,
                            image_registry,
                            cell_metrics,
                            content_w,
                            viewport_rows,
                        );
                    } else {
                        ws.leave_vim_insert_and_seal_undo();
                        ws.active_session_mut().expanded_drawer = None;
                    }
                    ws.toast = None;
                    return false;
                }
                let next = if ws.active_session().mode == Mode::Read {
                    Mode::Edit
                } else {
                    Mode::Read
                };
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
                if is_press {
                    crate::app::doc_keys::handle_save_key(ws);
                }
                return false;
            }
            _ => {}
        }
    }

    let typing_in_center = ws.focus == FocusPane::Center
        && (ws.active_session().mode != Mode::Read || ws.keymap == Keymap::Vim);
    let typing_in_search = ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search;
    let typing_in_agent = ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent;
    if ws.is_folder()
        && !typing_in_center
        && !typing_in_search
        && !typing_in_agent
        && !has_shortcut_modifier(key.modifiers)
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
        handle_left_rail_key(key, ws, term_width);
        return false;
    }
    if ws.focus == FocusPane::Right {
        if is_changes_restore && !is_press {
            return false;
        }
        handle_right_rail_key(key, ws, term_width);
        return false;
    }

    if ws.keymap == Keymap::Default && ctrl && !alt && ws.active_session().mode != Mode::Read {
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
        let hard_mod = ctrl
            || key
                .modifiers
                .intersects(KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META);
        if ws.vim.prompt.is_none()
            && key.code == KeyCode::Enter
            && !hard_mod
            && try_activate_center_enter(ws, layout, alt)
        {
            return false;
        }
        let quit = handle_vim_key(key, ws, layout, viewport_rows);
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
    if (ws.active_session().mode == Mode::Read
        || (alt && ws.keymap == Keymap::Vim && ws.active_session().mode == Mode::Edit))
        && let Some(diag_idx) = layout.diagram_index_at_line(ws.active_session().cursor.line)
        && let Some(block) = layout.diagrams.get(diag_idx)
    {
        ws.open_diagram_viewer(diag_idx, block.source.clone());
        return true;
    }
    false
}
