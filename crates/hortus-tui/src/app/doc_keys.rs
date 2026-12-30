// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Center document keyboard editing, drawer toggle/reopen, and anchor-preserving mode switch.

use crate::app::sync_scroll_for_mode;
use crate::doc::layout::{LayoutParams, VisualLayout, build_visual_layout, preserve_anchor_scroll};
use crate::doc::{DrawerId, Mode, SourcePos, WrapAffinity};
use crate::graphics::Rasterizer;
use crate::tty::{CellMetrics, ImageRegistry};
use crate::workspace::Workspace;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn drawer_containing_line(layout: &VisualLayout, line: usize) -> Option<DrawerId> {
    if let Some(diag_idx) = layout.diagram_index_at_line(line) {
        return Some(DrawerId::Diagram(diag_idx));
    }
    if let Some(math_idx) = layout
        .math_blocks
        .iter()
        .position(|m| line >= m.start_line && line <= m.end_line)
    {
        return Some(DrawerId::Math(math_idx));
    }
    if layout.frontmatter_end.is_some_and(|e| line <= e) {
        return Some(DrawerId::Frontmatter);
    }
    None
}

pub(super) fn handle_document_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    viewport_rows: usize,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let mut clear_toast = false;
    {
        let session = ws.active_session_mut();
        match key.code {
            KeyCode::Esc => {
                if session.mode == Mode::Edit
                    && let Some(drawer_id) = layout.active_drawer
                {
                    session.collapsed_drawer = Some(drawer_id);
                }
            }
            KeyCode::Tab if session.mode == Mode::Edit => {
                session.free_scroll = false;
                if session.table_tab(key.modifiers.contains(KeyModifiers::SHIFT)) {
                    clear_toast = true;
                }
            }
            KeyCode::BackTab if session.mode == Mode::Edit => {
                session.free_scroll = false;
                if session.table_tab(true) {
                    clear_toast = true;
                }
            }
            KeyCode::Up => {
                session.free_scroll = false;
                session.break_undo_group();
                if session.mode == Mode::Read {
                    session.scroll_row = session.scroll_row.saturating_sub(1);
                } else if !session.move_table_vertical(-1) {
                    session.active_table_cell = None;
                    session.pending_table_space = None;
                    let prev_drawer = drawer_containing_line(layout, session.cursor.line);
                    let mut pref = session.preferred_col;
                    let mut aff = session.cursor_affinity;
                    session.cursor =
                        layout.move_vertical_with_affinity(session.cursor, &mut aff, -1, &mut pref);
                    session.cursor_affinity = aff;
                    session.preferred_col = pref;
                    if drawer_containing_line(layout, session.cursor.line) != prev_drawer {
                        session.collapsed_drawer = None;
                    }
                }
            }
            KeyCode::Down => {
                session.free_scroll = false;
                session.break_undo_group();
                if session.mode == Mode::Read {
                    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                    session.scroll_row = (session.scroll_row + 1).min(max_scroll);
                } else if !session.move_table_vertical(1) {
                    session.active_table_cell = None;
                    session.pending_table_space = None;
                    let prev_drawer = drawer_containing_line(layout, session.cursor.line);
                    let mut pref = session.preferred_col;
                    let mut aff = session.cursor_affinity;
                    session.cursor =
                        layout.move_vertical_with_affinity(session.cursor, &mut aff, 1, &mut pref);
                    session.cursor_affinity = aff;
                    session.preferred_col = pref;
                    if drawer_containing_line(layout, session.cursor.line) != prev_drawer {
                        session.collapsed_drawer = None;
                    }
                }
            }
            KeyCode::PageUp => {
                session.free_scroll = false;
                session.break_undo_group();
                let step = viewport_rows.saturating_sub(2).max(1) as isize;
                if session.mode == Mode::Read {
                    session.scroll_row = session.scroll_row.saturating_sub(step as usize);
                } else {
                    session.active_table_cell = None;
                    session.pending_table_space = None;
                    let prev_drawer = drawer_containing_line(layout, session.cursor.line);
                    let mut pref = session.preferred_col;
                    let mut aff = session.cursor_affinity;
                    session.cursor = layout.move_vertical_with_affinity(
                        session.cursor,
                        &mut aff,
                        -step,
                        &mut pref,
                    );
                    session.cursor_affinity = aff;
                    session.preferred_col = pref;
                    if drawer_containing_line(layout, session.cursor.line) != prev_drawer {
                        session.collapsed_drawer = None;
                    }
                }
            }
            KeyCode::PageDown => {
                session.free_scroll = false;
                session.break_undo_group();
                let step = viewport_rows.saturating_sub(2).max(1) as isize;
                if session.mode == Mode::Read {
                    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                    session.scroll_row = (session.scroll_row + step as usize).min(max_scroll);
                } else {
                    session.active_table_cell = None;
                    session.pending_table_space = None;
                    let prev_drawer = drawer_containing_line(layout, session.cursor.line);
                    let mut pref = session.preferred_col;
                    let mut aff = session.cursor_affinity;
                    session.cursor = layout.move_vertical_with_affinity(
                        session.cursor,
                        &mut aff,
                        step,
                        &mut pref,
                    );
                    session.cursor_affinity = aff;
                    session.preferred_col = pref;
                    if drawer_containing_line(layout, session.cursor.line) != prev_drawer {
                        session.collapsed_drawer = None;
                    }
                }
            }
            KeyCode::Left if session.mode != Mode::Read => session.move_left(),
            KeyCode::Right if session.mode != Mode::Read => session.move_right(),
            KeyCode::Home if session.mode != Mode::Read => session.move_home(),
            KeyCode::End if session.mode != Mode::Read => session.move_end(),
            KeyCode::Enter if session.mode != Mode::Read => {
                session.free_scroll = false;
                if session.table_enter() {
                    ws.toast = None;
                    return;
                }
                let reopen_drawer = session.collapsed_drawer.is_some_and(|drawer_id| {
                    layout
                        .block_range_for_drawer(drawer_id)
                        .is_some_and(|(s, e)| session.cursor.line >= s && session.cursor.line <= e)
                });
                session.collapsed_drawer = None;
                if !reopen_drawer {
                    session.insert_newline();
                    clear_toast = true;
                }
            }
            KeyCode::Backspace if session.mode != Mode::Read => {
                session.backspace();
                clear_toast = true;
            }
            KeyCode::Delete if session.mode != Mode::Read => {
                session.delete_forward();
                clear_toast = true;
            }
            KeyCode::Char(ch) if session.mode != Mode::Read && !ctrl => {
                let mut buf = [0u8; 4];
                session.insert_text(ch.encode_utf8(&mut buf));
                clear_toast = true;
            }
            _ => {}
        }
    }
    if clear_toast {
        ws.toast = None;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn switch_workspace_mode(
    ws: &mut Workspace,
    old_layout: &VisualLayout,
    next_mode: Mode,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    content_w: usize,
    viewport_rows: usize,
) {
    let proto = ws.proto;
    let lang = ws.lang;
    let osc66_heading_scale = ws.osc66_enabled;
    let palette = ws.palette.clone();
    let session = ws.active_session_mut();
    let from_read = session.mode == Mode::Read;
    let anchor_line = if from_read {
        old_layout
            .rows
            .get(session.scroll_row)
            .and_then(|r| r.source_line)
            .unwrap_or(session.cursor.line)
    } else {
        session.cursor.line
    };
    if from_read {
        let cursor_vrow = old_layout
            .source_to_visual_with_affinity(session.cursor, session.cursor_affinity)
            .vrow;
        let visible_end = session.scroll_row.saturating_add(viewport_rows);
        if cursor_vrow < session.scroll_row || cursor_vrow >= visible_end {
            session.cursor = SourcePos {
                line: anchor_line,
                byte_col: 0,
            };
            session.cursor_affinity = WrapAffinity::Downstream;
            session.preferred_col = None;
        }
    }
    session.mode = next_mode;
    session.collapsed_drawer = None;
    session.active_table_cell = None;
    session.pending_table_space = None;
    session.free_scroll = false;
    session.cursor_affinity = WrapAffinity::Downstream;
    let text = session.text();
    let new_layout = build_visual_layout(LayoutParams {
        text: &text,
        mode: next_mode,
        proto,
        lang,
        cursor: session.cursor,
        is_mmd: session.is_mmd,
        syntax_lang: session.syntax_lang.as_deref(),
        active_table_cell: None,
        pending_table_space: None,
        content_width: content_w,
        collapsed_drawer: None,
        osc66_heading_scale,
        cell_metrics,
        image_registry,
        palette: &palette,
        rasterizer,
    });
    session.scroll_row = preserve_anchor_scroll(
        old_layout,
        session.scroll_row,
        anchor_line,
        &new_layout,
        viewport_rows,
    );
    sync_scroll_for_mode(&new_layout, session, viewport_rows);
}
