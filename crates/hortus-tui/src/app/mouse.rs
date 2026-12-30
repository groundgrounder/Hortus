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

pub fn handle_workspace_mouse(
    mouse: MouseEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    overlay: &RenderOverlay,
    viewport_rows: usize,
    term_width: u16,
) {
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
                    return;
                }
            }
            if overlay.settings_close_trigger.is_some_and(contains) {
                cancel_settings_edit(ws);
                ws.settings.open = false;
                return;
            }
            for &(rect, action) in &overlay.settings_controls {
                if contains(rect) {
                    apply_settings_click(ws, action);
                    return;
                }
            }
            return;
        }
        if ws.diagram_viewer.open {
            for &(rect, action) in &overlay.diagram_viewer_controls {
                if contains(rect) {
                    match action {
                        DiagramViewerClick::ZoomOut => {
                            ws.diagram_viewer.zoom =
                                (ws.diagram_viewer.zoom - 0.15).clamp(0.6, 2.0);
                        }
                        DiagramViewerClick::ZoomIn => {
                            ws.diagram_viewer.zoom =
                                (ws.diagram_viewer.zoom + 0.15).clamp(0.6, 2.0);
                        }
                        DiagramViewerClick::Close => ws.diagram_viewer.open = false,
                    }
                    return;
                }
            }
            return;
        }
        if ws.quick_open.open {
            if overlay.quick_open_close_trigger.is_some_and(contains) {
                ws.quick_open.open = false;
                ws.quick_open.query.clear();
            }
            return;
        }
        if overlay.status_theme_trigger.is_some_and(contains) {
            ws.open_settings(SettingsTab::Appearance);
            return;
        }
        if overlay.status_settings_trigger.is_some_and(contains) {
            ws.open_settings(ws.settings.tab);
            return;
        }
        if overlay.upgrade_folder_trigger.is_some_and(contains) {
            let _ = ws.upgrade_standalone_to_folder();
            return;
        }
        if overlay.quick_open_trigger.is_some_and(contains) {
            ws.open_quick_open("");
            return;
        }
        for &(rect, idx) in &overlay.doc_tabs {
            if contains(rect) {
                ws.switch_tab(idx);
                return;
            }
        }
        for &(rect, tab) in &overlay.left_tabs {
            if contains(rect) {
                ws.select_left_tab(tab, term_width);
                return;
            }
        }
        if overlay.clear_tag_rect.is_some_and(contains) {
            ws.active_tag_filter = None;
            return;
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
                return;
            }
        }
        for &(rect, tab) in &overlay.right_tabs {
            if contains(rect) {
                ws.select_right_tab(tab, term_width);
                return;
            }
        }
        if overlay.agent_open_settings_trigger.is_some_and(contains) {
            ws.open_settings(SettingsTab::Agent);
            return;
        }
        if ws.right_tab == RightTab::Agent {
            if overlay.agent_refresh_models_trigger.is_some_and(contains) {
                ws.refresh_agent_models();
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_effort_collapse_trigger.is_some_and(contains) {
                ws.agent.picker = None;
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_model_trigger.is_some_and(contains) {
                ws.toggle_agent_picker(AgentPicker::Model);
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_effort_trigger.is_some_and(contains) {
                ws.toggle_agent_picker(AgentPicker::Effort);
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_perm_trigger.is_some_and(contains) {
                ws.cycle_agent_permission_mode();
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_input_rect.is_some_and(contains) {
                ws.focus = FocusPane::Right;
                return;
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
                    return;
                }
            }
            for &(rect, msg_idx) in &overlay.agent_thought_toggles {
                if contains(rect) {
                    ws.agent.toggle_thought_at(msg_idx);
                    ws.focus = FocusPane::Right;
                    return;
                }
            }
            for &(rect, decision) in &overlay.agent_approval_buttons {
                if contains(rect) {
                    ws.resolve_agent_approval(decision);
                    ws.focus = FocusPane::Right;
                    return;
                }
            }
        }
        for &(rect, idx) in &overlay.restore_buttons {
            if contains(rect) {
                ws.restore_change(idx);
                return;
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
                return;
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
                    return;
                }
            }
        }
    }

    if ws.settings.open || ws.diagram_viewer.open || ws.quick_open.open {
        return;
    }

    if matches!(
        mouse.kind,
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    ) && ws.right_tab == RightTab::Agent
        && ws.right_rail_visible(term_width)
        && mouse.column >= overlay.content_origin_x + overlay.content_width
    {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(3);
            }
            MouseEventKind::ScrollDown => {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(3);
            }
            _ => {}
        }
        return;
    }
    let session = ws.active_session_mut();
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            session.scroll_row = session.scroll_row.saturating_sub(3);
        }
        MouseEventKind::ScrollDown => {
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            session.scroll_row = (session.scroll_row + 3).min(max_scroll);
        }
        MouseEventKind::Down(_) => {
            if mouse.row < overlay.content_origin_y
                || mouse.row >= overlay.content_origin_y + overlay.viewport_rows
                || mouse.column < overlay.content_origin_x
                || mouse.column >= overlay.content_origin_x + overlay.content_width
            {
                return;
            }
            let rel_row = mouse.row - overlay.content_origin_y;
            let vrow = session.scroll_row + rel_row as usize;
            let col = (mouse.column - overlay.content_origin_x) as usize;
            let target = layout.visual_to_source(VisualPos { vrow, col });
            session.cursor = target;
            session.preferred_col = None;
            session.pending_table_space = None;
            session.diagram_drawer_collapsed = None;
            ws.focus = FocusPane::Center;
            let off = ws.active_session().byte_offset_of_cursor();
            let _ = ws.follow_wikilink_at(off);
        }
        _ => {}
    }
}

fn apply_settings_click(ws: &mut Workspace, action: SettingsClick) {
    match action {
        SettingsClick::SelectTheme(slug) => ws.apply_theme_slug(slug),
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
