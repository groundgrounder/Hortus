// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Mouse hit testing for overlays, rails, Agent controls, and viewport scrolling.

use crate::app::keys::cancel_settings_edit;
use crate::doc::layout::{VisualLayout, VisualPos};
use crate::doc::{Mode, SourcePos};
use crate::i18n::{Key, tr};
use crate::render::{DiagramViewerClick, RenderOverlay, SettingsClick};
use crate::workspace::agent::{AgentPicker, EffortLevel};
use crate::workspace::{
    AgentField, FocusPane, LeftTab, RightTab, SettingsTab, Workspace, current_family_variant,
};
use crossterm::event::{MouseEvent, MouseEventKind};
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

    let contains = |rect: Rect| {
        mouse.column >= rect.x
            && mouse.column < rect.right()
            && mouse.row >= rect.y
            && mouse.row < rect.bottom()
    };

    if matches!(mouse.kind, MouseEventKind::Down(_)) {
        if ws.settings.open {
            for &(rect, tab) in &overlay.settings_tabs {
                if contains(rect) {
                    ws.switch_settings_tab(tab);
                    return true;
                }
            }
            if overlay.settings_close_trigger.is_some_and(contains) {
                cancel_settings_edit(ws);
                ws.settings.open = false;
                return true;
            }
            for &(rect, action) in &overlay.settings_controls {
                if contains(rect) {
                    apply_settings_click(ws, action);
                    return true;
                }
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
            return false;
        }
        if ws.quick_open.open {
            if overlay.quick_open_close_trigger.is_some_and(contains) {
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
            let _ = ws.upgrade_standalone_to_folder();
            return true;
        }
        if overlay.quick_open_trigger.is_some_and(contains) {
            ws.open_quick_open("");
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
            ws.active_tag_filter = None;
            return true;
        }
        for &(rect, idx) in &overlay.left_rows {
            if contains(rect) {
                ws.left_selected = idx;
                ws.focus = FocusPane::Left;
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
                return true;
            }
        }
        for &(rect, tab) in &overlay.right_tabs {
            if contains(rect) {
                ws.select_right_tab(tab, term_width);
                return true;
            }
        }
        if overlay.agent_open_settings_trigger.is_some_and(contains) {
            ws.open_settings(SettingsTab::Agent);
            return true;
        }
        if ws.right_tab == RightTab::Agent {
            if overlay.agent_refresh_models_trigger.is_some_and(contains) {
                ws.refresh_agent_models();
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_effort_collapse_trigger.is_some_and(contains) {
                ws.agent.picker = None;
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_model_trigger.is_some_and(contains) {
                ws.toggle_agent_picker(AgentPicker::Model);
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_effort_trigger.is_some_and(contains) {
                ws.toggle_agent_picker(AgentPicker::Effort);
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_perm_trigger.is_some_and(contains) {
                ws.cycle_agent_permission_mode();
                ws.focus = FocusPane::Right;
                return true;
            }
            if overlay.agent_input_rect.is_some_and(contains) {
                ws.focus = FocusPane::Right;
                return true;
            }
            for &(rect, idx) in &overlay.agent_picker_rows {
                if contains(rect) {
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
                    ws.agent.toggle_thought_at(msg_idx);
                    ws.focus = FocusPane::Right;
                    return true;
                }
            }
            for &(rect, decision) in &overlay.agent_approval_buttons {
                if contains(rect) {
                    ws.resolve_agent_approval(decision);
                    ws.focus = FocusPane::Right;
                    return true;
                }
            }
        }
        for &(rect, idx) in &overlay.restore_buttons {
            if contains(rect) {
                ws.restore_change(idx);
                return true;
            }
        }
        for &(rect, idx) in &overlay.right_rows {
            if contains(rect) {
                ws.right_selected = idx;
                ws.focus = FocusPane::Right;
                match ws.right_tab {
                    RightTab::Outline => {
                        if let Some(item) = ws.outline_items().get(idx) {
                            let line = item.line;
                            let session = ws.active_session_mut();
                            session.cursor = SourcePos { line, byte_col: 0 };
                            session.preferred_col = None;
                            session.pending_scroll_to_cursor = true;
                            ws.focus = FocusPane::Center;
                        }
                    }
                    RightTab::Backlinks => {
                        if let Some(bl) = ws.backlinks().get(idx).cloned() {
                            let _ = ws.open_note_tab(&bl.source, Some(bl.line));
                        }
                    }
                    _ => {}
                }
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
        }
    }

    if ws.settings.open || ws.diagram_viewer.open || ws.quick_open.open {
        return false;
    }

    if matches!(
        mouse.kind,
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    ) && ws.right_tab == RightTab::Agent
        && overlay.right_rail_rect.is_some_and(contains)
    {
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

    let prev_focus = ws.focus;
    let session = ws.active_session_mut();
    match mouse.kind {
        MouseEventKind::ScrollUp => {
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
        MouseEventKind::Down(_) => {
            if mouse.row < overlay.content_origin_y
                || mouse.row >= overlay.content_origin_y + overlay.viewport_rows
                || mouse.column < overlay.content_origin_x
                || mouse.column >= overlay.content_origin_x + overlay.content_width
            {
                return false;
            }
            let rel_row = mouse.row - overlay.content_origin_y;
            let vrow = session.scroll_row + rel_row as usize;
            let col = (mouse.column - overlay.content_origin_x) as usize;
            let vpos = VisualPos { vrow, col };
            let Some((target, affinity)) = layout.visual_to_source_with_affinity(vpos) else {
                return false;
            };
            let table_cell = layout.visual_to_table_cell(vpos);
            let prev_cursor = session.cursor;
            let prev_aff = session.cursor_affinity;
            let prev_cell = session.active_table_cell;
            let prev_collapsed = session.collapsed_drawer;
            session.cursor = target;
            session.cursor_affinity = affinity;
            session.active_table_cell = table_cell;
            session.preferred_col = None;
            session.pending_table_space = None;
            session.collapsed_drawer = None;
            session.free_scroll = false;
            session.break_undo_group();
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
                || prev_focus != FocusPane::Center
                || prev_cursor != target
                || prev_aff != affinity
                || prev_cell != table_cell
                || prev_collapsed.is_some()
        }
        _ => false,
    }
}

fn apply_settings_click(ws: &mut Workspace, action: SettingsClick) {
    match action {
        SettingsClick::SelectTheme(slug) => ws.apply_theme_slug(slug),
        SettingsClick::SetLanguage(lang) => ws.apply_language(lang),
        SettingsClick::SetDarkLight(dark) => {
            let next = current_family_variant(&ws.palette.slug, dark);
            ws.apply_theme_slug(next);
        }
        SettingsClick::OpenCustomTheme => {
            ws.settings.open = false;
            if ws.open_custom_theme_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::SettingsOpenCustomFailed).to_owned());
            }
        }
        SettingsClick::SetDefaultMode(mode) => ws.apply_default_mode(mode),
        SettingsClick::SetGraphics(proto) => ws.apply_graphics_protocol(proto),
        SettingsClick::SetOsc66(enabled) => ws.apply_osc66_scale(enabled),
        SettingsClick::SetKeymap(keymap) => ws.apply_keymap(keymap),
        SettingsClick::SelectProfile(idx) => ws.select_settings_profile(idx),
        SettingsClick::EditField(field) => {
            match field {
                AgentField::BaseUrl => ws.settings.base_url_draft.begin_edit(),
                AgentField::ApiKey => ws.settings.api_key_draft.begin_edit(),
            }
            ws.settings.editing_field = Some(field);
            ws.settings.selected_row = match field {
                AgentField::BaseUrl => 1,
                AgentField::ApiKey => 2,
            };
        }
        SettingsClick::ToggleShowKey => ws.settings.show_api_key = !ws.settings.show_api_key,
        SettingsClick::TestConnection => ws.test_settings_connection(),
        SettingsClick::CopyMcp => ws.copy_mcp_config(),
        SettingsClick::OpenConfigToml => {
            ws.settings.open = false;
            if ws.open_config_toml_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusOpenConfigFailed).to_owned());
            }
        }
    }
}
