// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Mouse hit testing for overlays, rails, Agent controls, and viewport scrolling.

use crate::app::keys::{
    activate_left_rail_item, activate_right_rail_item, close_settings_modal as close_settings,
};
use crate::app::settings_keys::cancel_settings_edit;
use crate::doc::Mode;
use crate::doc::layout::{VisualLayout, VisualPos};
use crate::i18n::{Key, tr};
use crate::render::{DiagramViewerClick, RenderOverlay, SettingsClick, is_viewport_too_small};
use crate::ui::SelectableList;
use crate::workspace::agent::{AgentPicker, EffortLevel};
use crate::workspace::{AgentField, FocusPane, LeftTab, RightTab, SettingsTab, Workspace};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui_core::layout::Rect;

/// Handles mouse input and returns `true` only when visible workspace state changed.
pub fn handle_workspace_mouse(
    mouse: MouseEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    overlay: &RenderOverlay,
    viewport_rows: usize,
    term_width: u16,
) -> bool {
    if matches!(
        mouse.kind,
        MouseEventKind::Moved | MouseEventKind::Up(_) | MouseEventKind::Drag(_)
    ) {
        return false;
    }
    if overlay.frame_area.width > 0
        && overlay.frame_area.height > 0
        && is_viewport_too_small(overlay.frame_area)
    {
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        ws.clear_pending_confirms();
        return false;
    }

    let contains = |rect: Rect| {
        mouse.column >= rect.x
            && mouse.column < rect.right()
            && mouse.row >= rect.y
            && mouse.row < rect.bottom()
    };

    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Middle)) {
        if !ws.settings.open
            && !ws.quick_open.open
            && !ws.folder_dialog.open
            && !ws.diagram_viewer.open
        {
            for &(rect, idx) in &overlay.doc_tabs {
                if contains(rect) {
                    ws.switch_tab(idx);
                    ws.close_active_tab();
                    return true;
                }
            }
        }
        return false;
    }

    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
        let clicking_restore = overlay
            .restore_buttons
            .iter()
            .any(|&(rect, _)| contains(rect));
        let had_confirm = ws.pending_quit_confirm.is_some()
            || ws.pending_close_tab.is_some()
            || ws.pending_force_save.is_some()
            || (!clicking_restore && ws.pending_restore_confirm.is_some())
            || (!ws.folder_dialog.open && ws.pending_switch_folder_confirm.is_some());
        if had_confirm {
            let keep_restore = clicking_restore
                .then(|| ws.pending_restore_confirm.clone())
                .flatten();
            let keep_switch = ws
                .folder_dialog
                .open
                .then(|| ws.pending_switch_folder_confirm.clone())
                .flatten();
            ws.clear_pending_confirms();
            ws.pending_restore_confirm = keep_restore;
            ws.pending_switch_folder_confirm = keep_switch;
            ws.toast = None;
        }
        if ws.folder_dialog.open {
            if overlay.folder_dialog_close_trigger.is_some_and(contains) {
                ws.close_folder_dialog();
                return true;
            }
            for &(rect, idx) in &overlay.folder_dialog_rows {
                if contains(rect) {
                    ws.folder_dialog.selected = idx;
                    ws.folder_dialog.input.clear();
                    ws.submit_folder_dialog();
                    return true;
                }
            }
            if overlay.modal_rect.is_some_and(|r| !contains(r)) {
                ws.close_folder_dialog();
                return true;
            }
            return false;
        }
        if ws.settings.open {
            for &(rect, tab) in &overlay.settings_tabs {
                if contains(rect) {
                    ws.switch_settings_tab(tab);
                    return true;
                }
            }
            if overlay.settings_close_trigger.is_some_and(contains) {
                close_settings(ws);
                return true;
            }
            for &(rect, action) in &overlay.settings_controls {
                if contains(rect) {
                    apply_settings_click(ws, action);
                    return true;
                }
            }
            if overlay.modal_rect.is_some_and(|r| !contains(r)) {
                close_settings(ws);
                return true;
            }
            return false;
        }
        if ws.diagram_viewer.open {
            for &(rect, action) in &overlay.diagram_viewer_controls {
                if contains(rect) {
                    match action {
                        DiagramViewerClick::ZoomOut => ws.diagram_viewer.zoom_by(-0.15),
                        DiagramViewerClick::ZoomIn => ws.diagram_viewer.zoom_by(0.15),
                        DiagramViewerClick::Close => ws.diagram_viewer.open = false,
                    }
                    return true;
                }
            }
            if overlay.modal_rect.is_some_and(|r| !contains(r)) {
                ws.diagram_viewer.open = false;
                return true;
            }
            return false;
        }
        if ws.folder_dialog.open {
            let prev = ws.folder_dialog.selected;
            match mouse.kind {
                MouseEventKind::ScrollUp => SelectableList::move_up(&mut ws.folder_dialog.selected),
                MouseEventKind::ScrollDown => {
                    SelectableList::move_down(
                        &mut ws.folder_dialog.selected,
                        ws.folder_dialog.recent.len(),
                    );
                }
                _ => {}
            }
            return ws.folder_dialog.selected != prev;
        }
        if ws.quick_open.open {
            if overlay.quick_open_close_trigger.is_some_and(contains) {
                ws.quick_open.open = false;
                ws.quick_open.query.clear();
                return true;
            }
            for &(rect, idx) in &overlay.quick_open_rows {
                if contains(rect) {
                    ws.quick_open.selected = idx;
                    ws.execute_quick_open_selected();
                    return true;
                }
            }
            if overlay.modal_rect.is_some_and(|r| !contains(r)) {
                ws.quick_open.open = false;
                ws.quick_open.query.clear();
                return true;
            }
            return false;
        }
        if overlay.status_theme_trigger.is_some_and(contains) {
            ws.open_settings(SettingsTab::Appearance);
            return true;
        }
        if overlay.status_settings_trigger.is_some_and(contains) {
            ws.open_settings(ws.settings.tab);
            return true;
        }
        if overlay.upgrade_folder_trigger.is_some_and(contains) {
            if ws.upgrade_standalone_to_folder().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusUpgradeFailed).to_owned());
            }
            return true;
        }
        if overlay.quick_open_trigger.is_some_and(contains) {
            ws.open_quick_open("");
            return true;
        }
        if overlay.tab_prev_trigger.is_some_and(contains) && !ws.tabs.is_empty() {
            let len = ws.tabs.len();
            ws.switch_tab((ws.active_tab + len - 1) % len);
            return true;
        }
        if overlay.tab_next_trigger.is_some_and(contains) && !ws.tabs.is_empty() {
            let len = ws.tabs.len();
            ws.switch_tab((ws.active_tab + 1) % len);
            return true;
        }
        for &(rect, idx) in &overlay.doc_tabs {
            if contains(rect) {
                ws.switch_tab(idx);
                return true;
            }
        }
        for &(rect, tab) in &overlay.left_tabs {
            if contains(rect) {
                ws.select_left_tab(tab, term_width);
                return true;
            }
        }
        if overlay.clear_tag_rect.is_some_and(contains) {
            ws.pending_ctrl_w = false;
            ws.pending_rail_g = false;
            ws.clear_tag_filter();
            return true;
        }
        if ws.left_tab == LeftTab::Search && overlay.search_input_rect.is_some_and(contains) {
            ws.leave_vim_insert_and_seal_undo();
            ws.focus = FocusPane::Left;
            return true;
        }
        for &(rect, idx) in &overlay.left_rows {
            if contains(rect) {
                ws.leave_vim_insert_and_seal_undo();
                ws.left_selected = idx;
                ws.focus = FocusPane::Left;
                activate_left_rail_item(ws, idx);
                return true;
            }
        }
        if overlay.right_tab_prev_trigger.is_some_and(contains) {
            let order = [
                RightTab::Outline,
                RightTab::Backlinks,
                RightTab::Changes,
                RightTab::Agent,
            ];
            if let Some(pos) = order.iter().position(|&t| t == ws.right_tab)
                && pos > 0
            {
                ws.select_right_tab(order[pos - 1], term_width);
            }
            return true;
        }
        if overlay.right_tab_next_trigger.is_some_and(contains) {
            let order = [
                RightTab::Outline,
                RightTab::Backlinks,
                RightTab::Changes,
                RightTab::Agent,
            ];
            if let Some(pos) = order.iter().position(|&t| t == ws.right_tab)
                && pos + 1 < order.len()
            {
                ws.select_right_tab(order[pos + 1], term_width);
            }
            return true;
        }
        for &(rect, tab) in &overlay.right_tabs {
            if contains(rect) {
                ws.select_right_tab(tab, term_width);
                return true;
            }
        }
        if overlay
            .agent_open_settings_trigger
            .iter()
            .any(|&r| contains(r))
        {
            ws.open_settings(SettingsTab::Agent);
            return true;
        }
        if ws.right_tab == RightTab::Agent {
            if overlay.agent_refresh_models_trigger.is_some_and(contains) {
                ws.leave_vim_insert_and_seal_undo();
                ws.refresh_agent_models();
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_effort_collapse_trigger.is_some_and(contains) {
                ws.leave_vim_insert_and_seal_undo();
                ws.agent.picker = None;
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_model_trigger.is_some_and(contains) {
                ws.leave_vim_insert_and_seal_undo();
                ws.toggle_agent_picker(AgentPicker::Model);
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_effort_trigger.is_some_and(contains) {
                ws.leave_vim_insert_and_seal_undo();
                ws.toggle_agent_picker(AgentPicker::Effort);
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_perm_trigger.is_some_and(contains) {
                ws.leave_vim_insert_and_seal_undo();
                ws.cycle_agent_permission_mode();
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_input_rect.is_some_and(contains) {
                ws.leave_vim_insert_and_seal_undo();
                ws.focus = FocusPane::Right;
                return true;
            }
            for &(rect, idx) in &overlay.agent_picker_rows {
                if contains(rect) {
                    ws.leave_vim_insert_and_seal_undo();
                    match ws.agent.picker {
                        Some(AgentPicker::Model) => {
                            ws.select_agent_model_option(idx);
                        }
                        Some(AgentPicker::Effort) => {
                            if let Some(&level) = EffortLevel::ALL.get(idx) {
                                ws.set_agent_effort(level);
                            }
                        }
                        Some(AgentPicker::Slash) => {
                            let cmds = ws.agent.filtered_slash_commands();
                            if let Some(spec) = cmds.get(idx) {
                                ws.execute_agent_slash_spec(spec.cmd);
                            }
                        }
                        None => {}
                    }
                    ws.focus = FocusPane::Right;
                    return true;
                }
            }
            for &(rect, msg_idx) in &overlay.agent_thought_toggles {
                if contains(rect) {
                    ws.leave_vim_insert_and_seal_undo();
                    ws.agent.toggle_thought_at(msg_idx);
                    ws.focus = FocusPane::Right;
                    return true;
                }
            }
            for &(rect, decision) in &overlay.agent_approval_buttons {
                if contains(rect) {
                    ws.leave_vim_insert_and_seal_undo();
                    ws.resolve_agent_approval(decision);
                    ws.focus = FocusPane::Right;
                    return true;
                }
            }
        }
        for &(rect, idx) in &overlay.restore_buttons {
            if contains(rect) {
                ws.leave_vim_insert_and_seal_undo();
                ws.restore_change(idx);
                return true;
            }
        }
        for &(rect, idx) in &overlay.right_rows {
            if contains(rect) {
                ws.leave_vim_insert_and_seal_undo();
                ws.right_selected = idx;
                ws.focus = FocusPane::Right;
                activate_right_rail_item(ws, idx, false);
                return true;
            }
        }
        if ws.active_session().mode == Mode::Read {
            for &(rect, placement_idx) in &overlay.image_slice_rects {
                if contains(rect)
                    && let Some(p) = layout.placements.get(placement_idx)
                    && let Some(diag_idx) = layout.diagram_index_at_line(p.source_line)
                    && let Some(block) = layout.diagrams.get(diag_idx)
                {
                    ws.open_diagram_viewer(diag_idx, block.source.clone());
                    return true;
                }
            }
            for &(rect, source_line) in &overlay.ascii_diagram_rects {
                if contains(rect)
                    && let Some(diag_idx) = layout.diagram_index_at_line(source_line)
                    && let Some(block) = layout.diagrams.get(diag_idx)
                {
                    ws.open_diagram_viewer(diag_idx, block.source.clone());
                    return true;
                }
            }
        }
        if overlay.left_rail_rect.is_some_and(contains) {
            let prev = ws.focus;
            let was_insert = ws.vim.mode == crate::app::vim::VimMode::Insert;
            ws.leave_vim_insert_and_seal_undo();
            ws.focus = FocusPane::Left;
            return prev != FocusPane::Left || was_insert;
        }
        if overlay.right_rail_rect.is_some_and(contains) {
            let prev = ws.focus;
            let was_insert = ws.vim.mode == crate::app::vim::VimMode::Insert;
            ws.leave_vim_insert_and_seal_undo();
            ws.focus = FocusPane::Right;
            return prev != FocusPane::Right || was_insert;
        }
        if ws.active_session().mode == Mode::Edit {
            for &(rect, drawer_id) in &overlay.drawer_caption_rects {
                if contains(rect) {
                    ws.leave_vim_insert_and_seal_undo();
                    let session = ws.active_session_mut();
                    session.expanded_drawer = None;
                    session.collapsed_drawer = Some(drawer_id);
                    session.break_undo_group();
                    ws.focus = FocusPane::Center;
                    return true;
                }
            }
        }
    }

    if ws.settings.open {
        if matches!(
            mouse.kind,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) {
            let dir: isize = if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                -1
            } else {
                1
            };
            if overlay.settings_theme_row_rect.is_some_and(contains) {
                ws.step_settings_theme(dir);
                return true;
            }
            if overlay.settings_profile_row_rect.is_some_and(contains)
                && !ws.settings.profiles.is_empty()
            {
                let len = ws.settings.profiles.len();
                let next = ((ws.settings.active_profile_idx as isize + dir)
                    .rem_euclid(len as isize)) as usize;
                ws.select_settings_profile(next);
                return true;
            }
            if overlay.settings_body_rect.is_some_and(contains) {
                let prev = ws.settings.scroll_offset;
                if dir < 0 {
                    ws.settings.scroll_offset = ws.settings.scroll_offset.saturating_sub(1);
                } else {
                    ws.settings.scroll_offset = ws.settings.scroll_offset.saturating_add(1);
                }
                return ws.settings.scroll_offset != prev;
            }
        }
        return false;
    }
    if ws.diagram_viewer.open {
        return false;
    }
    if ws.folder_dialog.open {
        let prev = ws.folder_dialog.selected;
        match mouse.kind {
            MouseEventKind::ScrollUp => SelectableList::move_up(&mut ws.folder_dialog.selected),
            MouseEventKind::ScrollDown => {
                SelectableList::move_down(
                    &mut ws.folder_dialog.selected,
                    ws.folder_dialog.recent.len(),
                );
            }
            _ => {}
        }
        return ws.folder_dialog.selected != prev;
    }
    if ws.quick_open.open {
        let prev = ws.quick_open.selected;
        match mouse.kind {
            MouseEventKind::ScrollUp => SelectableList::move_up(&mut ws.quick_open.selected),
            MouseEventKind::ScrollDown => {
                SelectableList::move_down(&mut ws.quick_open.selected, ws.quick_open.entries.len());
            }
            _ => {}
        }
        return ws.quick_open.selected != prev;
    }

    if matches!(
        mouse.kind,
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    ) {
        if overlay.left_rail_rect.is_some_and(contains) {
            let len = match ws.left_tab {
                LeftTab::Files => ws.file_tree_rows().len(),
                LeftTab::Search => ws.search_hits.len(),
                LeftTab::Tags => {
                    ws.flush_pending_index();
                    ws.tags().len()
                }
            };
            let prev = ws.left_selected;
            match mouse.kind {
                MouseEventKind::ScrollUp => SelectableList::move_up(&mut ws.left_selected),
                MouseEventKind::ScrollDown => {
                    SelectableList::move_down(&mut ws.left_selected, len);
                }
                _ => {}
            }
            return ws.left_selected != prev;
        }
        if overlay.right_rail_rect.is_some_and(contains) {
            if ws.right_tab == RightTab::Agent {
                let prev = ws.agent.scroll_from_bottom;
                match mouse.kind {
                    MouseEventKind::ScrollUp => {
                        ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(3);
                    }
                    MouseEventKind::ScrollDown => {
                        ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(3);
                    }
                    _ => {}
                }
                return ws.agent.scroll_from_bottom != prev;
            }
            let len = match ws.right_tab {
                RightTab::Outline => ws.outline_items().len(),
                RightTab::Backlinks => {
                    ws.flush_pending_index();
                    ws.backlinks().len()
                }
                RightTab::Changes => ws.changes.len(),
                RightTab::Agent => 0,
            };
            let prev = ws.right_selected;
            match mouse.kind {
                MouseEventKind::ScrollUp => SelectableList::move_up(&mut ws.right_selected),
                MouseEventKind::ScrollDown => {
                    SelectableList::move_down(&mut ws.right_selected, len);
                }
                _ => {}
            }
            return ws.right_selected != prev;
        }
    }

    let prev_focus = ws.focus;
    let was_insert = ws.vim.mode == crate::app::vim::VimMode::Insert;
    let closed_drawer = if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        && mouse.row >= overlay.content_origin_y
        && mouse.row < overlay.content_origin_y + overlay.viewport_rows
        && mouse.column >= overlay.content_origin_x
        && mouse.column < overlay.content_origin_x + overlay.content_width
    {
        ws.narrow_overlay_pane.take().is_some()
    } else {
        false
    };
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            let session = ws.active_session_mut();
            let prev = session.scroll_row;
            session.scroll_row = session.scroll_row.saturating_sub(3);
            if session.scroll_row != prev {
                session.free_scroll = true;
                true
            } else {
                false
            }
        }
        MouseEventKind::ScrollDown => {
            let session = ws.active_session_mut();
            let prev = session.scroll_row;
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            session.scroll_row = (session.scroll_row + 3).min(max_scroll);
            if session.scroll_row != prev {
                session.free_scroll = true;
                true
            } else {
                false
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if !contains(overlay.center_rect) {
                return false;
            }
            if mouse.row < overlay.content_origin_y
                || mouse.row >= overlay.content_origin_y + overlay.viewport_rows
                || mouse.column < overlay.content_origin_x
                || mouse.column >= overlay.content_origin_x + overlay.content_width
            {
                let closed = ws.narrow_overlay_pane.take().is_some();
                ws.leave_vim_insert_and_seal_undo();
                ws.focus = FocusPane::Center;
                return closed || prev_focus != FocusPane::Center || was_insert;
            }
            let rel_row = mouse.row - overlay.content_origin_y;
            let vrow = ws.active_session().scroll_row + rel_row as usize;
            let col = (mouse.column - overlay.content_origin_x) as usize;
            let vpos = VisualPos { vrow, col };
            let Some((target, affinity)) = layout.visual_to_source_with_affinity(vpos) else {
                if let Some(row) = layout.rows.get(vpos.vrow)
                    && matches!(row.kind, crate::doc::layout::RowKind::TableRule)
                    && let Some(rule_line) = row.source_line
                    && let Some(tbl_start) = ws
                        .active_session()
                        .parsed()
                        .table_at_line(rule_line)
                        .map(|t| t.start_line)
                {
                    let keep_vim_insert = ws.keymap == crate::workspace::Keymap::Vim
                        && ws.vim.mode == crate::app::vim::VimMode::Insert
                        && ws.active_session().mode != Mode::Read;
                    let session = ws.active_session_mut();
                    let prev_cursor = session.cursor;
                    let prev_cell = session.active_table_cell;
                    session.collapsed_drawer = None;
                    session.expanded_drawer = None;
                    session.free_scroll = false;
                    session.focus_table_cell(tbl_start, 0, 0, false);
                    session.break_undo_group();
                    let next_cursor = session.cursor;
                    let next_cell = session.active_table_cell;
                    if keep_vim_insert {
                        ws.pending_ctrl_w = false;
                        ws.pending_rail_g = false;
                    } else {
                        ws.leave_vim_insert_and_seal_undo();
                    }
                    ws.focus = FocusPane::Center;
                    return closed_drawer
                        || prev_focus != FocusPane::Center
                        || (was_insert && !keep_vim_insert)
                        || prev_cursor != next_cursor
                        || prev_cell != next_cell;
                }
                ws.leave_vim_insert_and_seal_undo();
                ws.focus = FocusPane::Center;
                return closed_drawer || prev_focus != FocusPane::Center || was_insert;
            };
            let table_cell = layout.visual_to_table_cell(vpos);
            let keep_vim_insert = ws.keymap == crate::workspace::Keymap::Vim
                && ws.vim.mode == crate::app::vim::VimMode::Insert
                && ws.active_session().mode != Mode::Read;
            let clicked_collapsed = (ws.active_session().mode == Mode::Edit)
                .then(|| {
                    layout.foldables.iter().copied().find(|f| {
                        f.collapsed && target.line >= f.start_line && target.line <= f.end_line
                    })
                })
                .flatten();
            let session = ws.active_session_mut();
            let prev_cursor = session.cursor;
            let prev_aff = session.cursor_affinity;
            let prev_cell = session.active_table_cell;
            let prev_collapsed = session.collapsed_drawer;
            let prev_expanded = session.expanded_drawer;
            if let Some(fb) = clicked_collapsed {
                let body_line = if fb.end_line > fb.start_line + 1 {
                    fb.start_line + 1
                } else {
                    fb.start_line
                };
                session.cursor = crate::doc::SourcePos {
                    line: body_line,
                    byte_col: 0,
                };
                session.cursor_affinity = crate::doc::WrapAffinity::Downstream;
                session.active_table_cell = None;
                session.pending_table_space = None;
                session.preferred_col = None;
                session.collapsed_drawer = None;
                session.expanded_drawer = Some(fb.id);
                session.clamp_cursor();
            } else {
                session.cursor = target;
                session.cursor_affinity = affinity;
                session.active_table_cell = table_cell;
                session.preferred_col = None;
                session.pending_table_space = None;
                session.collapsed_drawer = None;
                session.sync_expanded_drawer_for_cursor();
            }
            session.free_scroll = false;
            session.break_undo_group();
            let next_cursor = session.cursor;
            let next_aff = session.cursor_affinity;
            let next_cell = session.active_table_cell;
            let next_expanded = session.expanded_drawer;
            if keep_vim_insert {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
            } else {
                ws.leave_vim_insert_and_seal_undo();
            }
            ws.focus = FocusPane::Center;
            let mut followed = false;
            if ws.active_session().mode == Mode::Read
                || mouse
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::ALT)
            {
                let off = ws.active_session().byte_offset_of_cursor();
                followed = ws.follow_wikilink_at(off);
            }
            followed
                || closed_drawer
                || prev_focus != FocusPane::Center
                || (was_insert && !keep_vim_insert)
                || prev_cursor != next_cursor
                || prev_aff != next_aff
                || prev_cell != next_cell
                || prev_collapsed.is_some()
                || prev_expanded != next_expanded
        }
        _ => false,
    }
}

fn apply_settings_click(ws: &mut Workspace, action: SettingsClick) {
    match action {
        SettingsClick::SelectTheme(slug) => ws.apply_theme_slug(slug),
        SettingsClick::SelectCustomTheme(idx) => {
            if let Some(stem) = ws.custom_theme_stems.get(idx).cloned() {
                ws.apply_theme_slug(&stem);
            }
        }
        SettingsClick::PrevTheme => ws.step_settings_theme(-1),
        SettingsClick::NextTheme => ws.step_settings_theme(1),
        SettingsClick::SetLanguage(lang) => ws.apply_language(lang),
        SettingsClick::SetDarkLight(dark) => ws.toggle_theme_dark_light(dark),
        SettingsClick::OpenCustomTheme => {
            close_settings(ws);
            if ws.open_custom_theme_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::SettingsOpenCustomFailed).to_owned());
            }
        }
        SettingsClick::SetDefaultMode(mode) => ws.apply_default_mode(mode),
        SettingsClick::SetGraphics(proto) => ws.apply_graphics_protocol(proto),
        SettingsClick::SetOsc66(enabled) => ws.apply_osc66_scale(enabled),
        SettingsClick::SetKeymap(keymap) => ws.apply_keymap(keymap),
        SettingsClick::SelectProfile(idx) => ws.select_settings_profile(idx),
        SettingsClick::PrevProfile => {
            if !ws.settings.profiles.is_empty() {
                ws.select_settings_profile(ws.settings.active_profile_idx.saturating_sub(1));
            }
        }
        SettingsClick::NextProfile => {
            if !ws.settings.profiles.is_empty() {
                let next = (ws.settings.active_profile_idx + 1)
                    .min(ws.settings.profiles.len().saturating_sub(1));
                ws.select_settings_profile(next);
            }
        }
        SettingsClick::EditField(field) => {
            if ws.settings.editing_field != Some(field) {
                cancel_settings_edit(ws);
                match field {
                    AgentField::BaseUrl => ws.settings.base_url_draft.begin_edit(),
                    AgentField::ApiKey => ws.settings.api_key_draft.begin_edit(),
                }
                ws.settings.editing_field = Some(field);
            }
            ws.settings.selected_row = match field {
                AgentField::BaseUrl => 1,
                AgentField::ApiKey => 2,
            };
        }
        SettingsClick::ToggleShowKey => ws.settings.show_api_key = !ws.settings.show_api_key,
        SettingsClick::TestConnection => ws.test_settings_connection(),
        SettingsClick::CopyMcp => ws.copy_mcp_config(),
        SettingsClick::OpenConfigToml => {
            close_settings(ws);
            if ws.open_config_toml_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusOpenConfigFailed).to_owned());
            }
        }
    }
}
