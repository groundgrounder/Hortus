// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Top-level keyboard routing for modals, shortcuts, rails, and document editing.

use crate::app::doc_keys::{handle_document_key, switch_workspace_mode};
use crate::app::folder_dialog_keys::handle_folder_dialog_key;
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
    let ctrl_code = match key.code {
        KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
        other => other,
    };
    let is_press = key.kind == KeyEventKind::Press;

    if is_viewport_too_small(Rect::new(0, 0, term_width, ws.last_frame_height)) {
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        if pure_ctrl && ctrl_code == KeyCode::Char('q') {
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
            || (pure_ctrl && ctrl_code == KeyCode::Char('c'))
        {
            ws.toast = None;
        }
        return false;
    }

    if pure_ctrl && ctrl_code == KeyCode::Char('q') {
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

    if pure_ctrl && ctrl_code == KeyCode::Char('c') {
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
        if ws.folder_dialog.open {
            ws.close_folder_dialog();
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

    let modal_open =
        ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open || ws.folder_dialog.open;
    let is_ctrl_w_prefix_ctx = ws.is_folder()
        && ws.keymap == Keymap::Vim
        && !modal_open
        && (ws.focus != FocusPane::Center
            || (ws.vim.mode != VimMode::Insert && ws.vim.prompt.is_none()));
    let is_close_tab = ws.is_folder()
        && ((pure_ctrl && ctrl_code == KeyCode::Char('w') && ws.keymap == Keymap::Default)
            || (is_ctrl_w_prefix_ctx && pure_ctrl && ctrl_code == KeyCode::Char('w'))
            || (ws.pending_ctrl_w && !ctrl && !alt && !shift && key.code == KeyCode::Char('c')));
    let is_changes_restore = !modal_open
        && ws.focus == FocusPane::Right
        && ws.right_tab == RightTab::Changes
        && ((key.code == KeyCode::Enter && !has_shortcut_modifier(key.modifiers))
            || (key.code == KeyCode::Char('r') && !has_shortcut_modifier(key.modifiers)));
    let is_save = pure_ctrl && ctrl_code == KeyCode::Char('s');
    let keep_switch_folder = ws.folder_dialog.open
        || (ws.keymap == Keymap::Vim
            && ws.focus == FocusPane::Center
            && (ws.vim.prompt.is_some()
                || (ws.vim.mode == VimMode::Normal
                    && key.code == KeyCode::Char(':')
                    && !has_shortcut_modifier(key.modifiers))));
    let had_pending_confirm = ws.pending_quit_confirm.is_some()
        || (!is_close_tab && ws.pending_close_tab.is_some())
        || (!is_changes_restore && ws.pending_restore_confirm.is_some())
        || (!is_save && ws.pending_force_save.is_some())
        || (!keep_switch_folder && ws.pending_switch_folder_confirm.is_some());
    if had_pending_confirm {
        let keep_close = is_close_tab.then_some(ws.pending_close_tab).flatten();
        let keep_restore = is_changes_restore
            .then(|| ws.pending_restore_confirm.clone())
            .flatten();
        let keep_save = is_save.then_some(ws.pending_force_save).flatten();
        let keep_switch = keep_switch_folder
            .then(|| ws.pending_switch_folder_confirm.clone())
            .flatten();
        ws.clear_pending_confirms();
        ws.pending_close_tab = keep_close;
        ws.pending_restore_confirm = keep_restore;
        ws.pending_force_save = keep_save;
        ws.pending_switch_folder_confirm = keep_switch;
        ws.toast = None;
    }

    if (pure_ctrl && matches!(ctrl_code, KeyCode::Char(',' | '，'))) || key.code == KeyCode::F(2) {
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        if ws.settings.open {
            close_settings(ws);
        } else {
            ws.quick_open.open = false;
            ws.folder_dialog.open = false;
            ws.diagram_viewer.open = false;
            ws.open_settings(ws.settings.tab);
        }
        return false;
    }

    if ws.diagram_viewer.open {
        let plain = !has_shortcut_modifier(key.modifiers);
        match key.code {
            KeyCode::Esc if !ctrl && !alt => ws.diagram_viewer.open = false,
            KeyCode::Char('q') if plain => ws.diagram_viewer.open = false,
            KeyCode::Char('+' | '=') if plain => ws.diagram_viewer.zoom_by(0.15),
            KeyCode::Char('-' | '_') if plain => ws.diagram_viewer.zoom_by(-0.15),
            KeyCode::Left if plain => ws.diagram_viewer.pan_by(-4, 0),
            KeyCode::Right if plain => ws.diagram_viewer.pan_by(4, 0),
            KeyCode::Up if plain => ws.diagram_viewer.pan_by(0, -2),
            KeyCode::Down if plain => ws.diagram_viewer.pan_by(0, 2),
            KeyCode::Char('h') if plain => ws.diagram_viewer.pan_by(-4, 0),
            KeyCode::Char('l') if plain => ws.diagram_viewer.pan_by(4, 0),
            KeyCode::Char('k') if plain => ws.diagram_viewer.pan_by(0, -2),
            KeyCode::Char('j') if plain => ws.diagram_viewer.pan_by(0, 2),
            _ => {}
        }
        return false;
    }

    if ws.settings.open {
        handle_settings_key(key, ws);
        return false;
    }

    if ws.folder_dialog.open {
        handle_folder_dialog_key(key, ws);
        return false;
    }

    if ws.quick_open.open {
        if key.code == KeyCode::Up || (pure_ctrl && matches!(ctrl_code, KeyCode::Char('p' | 'k'))) {
            SelectableList::move_up(&mut ws.quick_open.selected);
            return false;
        }
        if key.code == KeyCode::Down || (pure_ctrl && matches!(ctrl_code, KeyCode::Char('n' | 'j')))
        {
            SelectableList::move_down(&mut ws.quick_open.selected, ws.quick_open.entries.len());
            return false;
        }
        match ws.quick_open.query.handle_key(key) {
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
                KeyCode::Char('1') if !ctrl => ws.select_left_tab(LeftTab::Files, term_width),
                KeyCode::Char('2') if !ctrl => ws.select_left_tab(LeftTab::Search, term_width),
                KeyCode::Char('3') if !ctrl => ws.select_left_tab(LeftTab::Tags, term_width),
                KeyCode::Char('4') if !ctrl => ws.select_right_tab(RightTab::Outline, term_width),
                KeyCode::Char('5') if !ctrl => ws.select_right_tab(RightTab::Backlinks, term_width),
                KeyCode::Char('6') if !ctrl => ws.select_right_tab(RightTab::Changes, term_width),
                KeyCode::Char('7') if !ctrl => ws.select_right_tab(RightTab::Agent, term_width),
                _ => {}
            }
        }
        return false;
    }

    if !ctrl && !alt {
        match key.code {
            KeyCode::F(6) => {
                if is_press {
                    if !ws.is_folder() {
                        ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                    } else {
                        ws.cycle_focus_visible(term_width, !shift);
                    }
                }
                return false;
            }
            KeyCode::F(3) if !shift => {
                if is_press {
                    if ws.is_folder() {
                        ws.toggle_left_rail(term_width);
                    } else {
                        ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                    }
                }
                return false;
            }
            KeyCode::F(4) if !shift => {
                if is_press {
                    if ws.is_folder() {
                        ws.toggle_right_rail(term_width);
                    } else {
                        ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                    }
                }
                return false;
            }
            KeyCode::F(7) if !shift => {
                if is_press {
                    switch_adjacent_tab(ws, false);
                }
                return false;
            }
            KeyCode::F(8) if !shift => {
                if is_press {
                    switch_adjacent_tab(ws, true);
                }
                return false;
            }
            _ => {}
        }
    }

    if pure_ctrl && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
        if !ws.is_folder() {
            ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
            return false;
        }
        if !ws.tabs.is_empty() {
            switch_adjacent_tab(ws, key.code == KeyCode::PageDown);
            return false;
        }
    }

    if alt && !ctrl {
        match key.code {
            KeyCode::Char('r' | 'R') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                if ws.is_folder() {
                    ws.toggle_right_rail(term_width);
                } else {
                    ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                }
                return false;
            }
            KeyCode::Char('b' | 'B') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                if ws.is_folder() {
                    ws.toggle_left_rail(term_width);
                } else {
                    ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                }
                return false;
            }
            KeyCode::Char('[') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                switch_adjacent_tab(ws, false);
                return false;
            }
            KeyCode::Char(']') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                switch_adjacent_tab(ws, true);
                return false;
            }
            KeyCode::Char('m' | 'M') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                open_agent_model_picker_global(ws, term_width);
                return false;
            }
            KeyCode::Char('e' | 'E') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                if !ws.is_folder() {
                    ws.toast = Some(tr(ws.lang, Key::AgentStandaloneOnlyHint).to_owned());
                } else {
                    ws.cycle_agent_effort();
                }
                return false;
            }
            KeyCode::Char(d @ '1'..='9') => {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                if ws.is_folder() {
                    ws.switch_tab((d as u8 - b'1') as usize);
                } else {
                    ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                }
                return false;
            }
            _ => {}
        }
    }

    // `Ctrl+Shift+C` copies the active line to clipboard in Default mode (and Vim when pressed).
    if ctrl && shift && !alt && matches!(key.code, KeyCode::Char('c' | 'C')) {
        if is_press {
            ws.copy_active_line();
        }
        return false;
    }

    // `Ctrl+Shift+_` (Kitty `CSI 95;6u`) includes SHIFT and toggles Source mode alongside `Ctrl+/`.
    if ctrl && !alt && key.code == KeyCode::Char('_') {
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

    if pure_ctrl {
        ws.pending_rail_g = false;
        match ctrl_code {
            KeyCode::Char('p') => {
                ws.open_quick_open("");
                return false;
            }
            KeyCode::Char('m') => {
                open_agent_model_picker_global(ws, term_width);
                return false;
            }
            KeyCode::Char('t') => {
                if !ws.is_folder() {
                    ws.toast = Some(tr(ws.lang, Key::AgentStandaloneOnlyHint).to_owned());
                    return false;
                }
                ws.select_right_tab(RightTab::Agent, term_width);
                ws.agent.toggle_latest_thought();
                return false;
            }
            KeyCode::Char('b') => {
                if ws.is_folder() {
                    ws.toggle_left_rail(term_width);
                } else {
                    ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                }
                return false;
            }
            KeyCode::Char('w') if is_ctrl_w_prefix_ctx => {
                if is_press {
                    ws.pending_ctrl_w = true;
                    ws.pending_rail_g = false;
                }
                return false;
            }
            KeyCode::Char('w') if ws.keymap == Keymap::Default => {
                if is_press {
                    if ws.is_folder() {
                        ws.close_active_tab();
                    } else {
                        ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
                    }
                }
                return false;
            }
            KeyCode::Char('o') => {
                ws.toast = None;
                if ws.is_folder() {
                    ws.open_folder_dialog();
                } else if ws.upgrade_standalone_to_folder().is_err() && ws.toast.is_none() {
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
            KeyCode::Char('/') | KeyCode::Char('7') => {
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
            KeyCode::Char('g') => {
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
    if !typing_in_center
        && !typing_in_search
        && !typing_in_agent
        && !has_shortcut_modifier(key.modifiers)
        && matches!(key.code, KeyCode::Char('1'..='7'))
    {
        if !ws.is_folder() {
            ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
            return false;
        }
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

fn switch_adjacent_tab(ws: &mut Workspace, next: bool) {
    if !ws.is_folder() {
        ws.toast = Some(tr(ws.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
        return;
    }
    if ws.tabs.is_empty() {
        return;
    }
    let len = ws.tabs.len();
    let target = if next {
        (ws.active_tab + 1) % len
    } else {
        (ws.active_tab + len - 1) % len
    };
    ws.switch_tab(target);
}

fn open_agent_model_picker_global(ws: &mut Workspace, term_width: u16) {
    if !ws.is_folder() {
        ws.toast = Some(tr(ws.lang, Key::AgentStandaloneOnlyHint).to_owned());
        return;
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
}

fn try_activate_center_enter(ws: &mut Workspace, layout: &VisualLayout, alt: bool) -> bool {
    let target_line =
        if ws.active_session().mode == Mode::Read && !ws.active_session().last_cursor_in_viewport {
            layout
                .rows
                .iter()
                .skip(ws.active_session().scroll_row)
                .take(ws.active_session().last_viewport_rows.max(1))
                .find_map(|r| r.source_line)
                .unwrap_or(ws.active_session().cursor.line)
        } else {
            ws.active_session().cursor.line
        };
    if ws.active_session().mode == Mode::Read || alt {
        let byte_off = ws.active_session().byte_offset_of_cursor();
        if (ws.active_session().mode != Mode::Read || ws.active_session().last_cursor_in_viewport)
            && ws.follow_wikilink_at(byte_off)
        {
            return true;
        }
        // In Read mode, pressing Enter anywhere on a line containing a wikilink follows it.
        if ws.active_session().mode == Mode::Read && ws.is_folder() {
            let parsed_line = ws.active_session().parsed();
            if let Some(line_start) = parsed_line.line_starts.get(target_line).copied() {
                let line_str = parsed_line.line_str(target_line);
                if let Some(open_rel) = line_str.find("[[") {
                    let link_byte = line_start + open_rel + 2;
                    drop(parsed_line);
                    if ws.follow_wikilink_at(link_byte) {
                        return true;
                    }
                }
            }
        }
    }
    if (ws.active_session().mode == Mode::Read
        || (alt && ws.keymap == Keymap::Vim && ws.active_session().mode == Mode::Edit))
        && let Some(diag_idx) = layout.diagram_index_at_line(target_line)
        && let Some(block) = layout.diagrams.get(diag_idx)
    {
        ws.open_diagram_viewer(diag_idx, block.source.clone());
        return true;
    }
    false
}
