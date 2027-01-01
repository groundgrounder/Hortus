// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Center document keyboard editing, drawer toggle/reopen, and anchor-preserving mode switch.

use crate::app::{build_session_layout, sync_scroll_for_mode};
use crate::doc::layout::{VisualLayout, preserve_anchor_scroll};
use crate::doc::session::DocSession;
use crate::doc::{DrawerId, Mode, SaveError, SourcePos, WrapAffinity};
use crate::graphics::Rasterizer;
use crate::i18n::{Key, tr};
use crate::tty::{CellMetrics, ImageRegistry};
use crate::ui::text_input::has_shortcut_modifier;
use crate::workspace::Workspace;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub(crate) fn save_io_error_key(err: &std::io::Error) -> Key {
    match err.to_string().as_str() {
        "note.staging_unavailable" => Key::StatusStagingUnavailable,
        "note.not_writable" => Key::StatusFileReadOnly,
        "note.directory_not_writable" => Key::StatusDirReadOnly,
        "note.symlink" | "vault.symlink_unsupported" => Key::StatusOpenSymlink,
        "vault.file_too_large" => Key::StatusFileTooLarge,
        _ if err.kind() == std::io::ErrorKind::PermissionDenied => Key::StatusPermissionDenied,
        _ => Key::StatusSaveFailed,
    }
}

pub(crate) fn handle_save_key(ws: &mut Workspace) {
    let snap = (ws.active_tab_ref().id, ws.active_session().doc.revision());
    let result = if ws.pending_force_save == Some(snap) {
        ws.save_active_tab_force()
    } else {
        ws.save_active_tab()
    };
    ws.toast = match result {
        Ok(()) => {
            ws.pending_force_save = None;
            ws.toast.clone()
        }
        Err(SaveError::Changed) => {
            ws.pending_force_save = Some(snap);
            Some(tr(ws.lang, Key::StatusConflictForcePrompt).to_owned())
        }
        Err(SaveError::Missing) => {
            ws.pending_force_save = Some(snap);
            Some(tr(ws.lang, Key::StatusMissingForcePrompt).to_owned())
        }
        Err(SaveError::TooLarge) => {
            ws.pending_force_save = None;
            Some(tr(ws.lang, Key::StatusFileTooLarge).to_owned())
        }
        Err(SaveError::Io(ref err)) => {
            ws.pending_force_save = None;
            Some(tr(ws.lang, save_io_error_key(err)).to_owned())
        }
    };
}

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

fn try_move_within_table_cell(
    session: &mut DocSession,
    layout: &VisualLayout,
    delta: isize,
) -> bool {
    let Some((block, row, col)) = session.table_at_cursor() else {
        return false;
    };
    let target_cell = (block.start_line, row, col);
    let src_line = if row == 0 {
        block.start_line
    } else {
        block.start_line + 1 + row
    };
    let cell_vrows: Vec<usize> = layout
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            matches!(r.kind, crate::doc::layout::RowKind::TableRow { .. })
                && r.source_line == Some(src_line)
                && r.slots
                    .iter()
                    .any(|s| s.table_cell == Some(target_cell) && !s.is_cell_pad)
        })
        .map(|(idx, _)| idx)
        .collect();
    if cell_vrows.len() <= 1 {
        return false;
    }
    let cur = layout.cursor_visual_pos(
        session.cursor,
        session.cursor_affinity,
        session.active_table_cell,
        session.pending_table_space,
    );
    let Some(pos) = cell_vrows.iter().position(|&vr| vr == cur.vrow) else {
        return false;
    };
    let next_idx = if delta > 0 {
        if pos + 1 >= cell_vrows.len() {
            return false;
        }
        pos + 1
    } else if pos == 0 {
        return false;
    } else {
        pos - 1
    };
    let target_vrow = cell_vrows[next_idx];
    let target_col = *session.preferred_col.get_or_insert(cur.col);
    let vrow_ref = &layout.rows[target_vrow];
    let mut best: Option<&crate::doc::layout::Slot> = None;
    let mut first: Option<&crate::doc::layout::Slot> = None;
    let mut exact: Option<&crate::doc::layout::Slot> = None;
    for slot in &vrow_ref.slots {
        if slot.table_cell != Some(target_cell) || slot.is_cell_pad || !slot.visible {
            continue;
        }
        if first.is_none() {
            first = Some(slot);
        }
        if slot.width > 0 && target_col >= slot.col && target_col < slot.col + slot.width {
            exact = Some(slot);
            break;
        }
        if slot.col <= target_col {
            best = Some(slot);
        }
    }
    let (next_byte_col, next_affinity) = if let Some(s) = exact {
        (s.byte_start, WrapAffinity::Downstream)
    } else if let Some(s) = best {
        // When `best.byte_end` equals the first slot `byte_start` on the next visual sub-row
        // (soft-wrap boundary without `<br>`), land on `best.byte_start` to avoid bouncing back down.
        let wraps_into_next = cell_vrows.get(next_idx + 1).is_some_and(|&nv| {
            layout.rows[nv]
                .slots
                .iter()
                .find(|ns| ns.table_cell == Some(target_cell) && !ns.is_cell_pad && ns.visible)
                .is_some_and(|ns| ns.byte_start == s.byte_end)
        });
        if wraps_into_next {
            (s.byte_start, WrapAffinity::Upstream)
        } else {
            (s.byte_end, WrapAffinity::Downstream)
        }
    } else if let Some(s) = first {
        (s.byte_start, WrapAffinity::Downstream)
    } else {
        return false;
    };
    session.cursor = SourcePos {
        line: src_line,
        byte_col: next_byte_col,
    };
    session.cursor_affinity = next_affinity;
    session.active_table_cell = Some(target_cell);
    session.pending_table_space = None;
    session.free_scroll = false;
    true
}

fn focus_bottom_subline_of_table_cell(session: &mut DocSession, layout: &VisualLayout) {
    let Some((block, row, col)) = session.table_at_cursor() else {
        return;
    };
    let target_cell = (block.start_line, row, col);
    let src_line = if row == 0 {
        block.start_line
    } else {
        block.start_line + 1 + row
    };
    let last_vrow = layout.rows.iter().rposition(|r| {
        matches!(r.kind, crate::doc::layout::RowKind::TableRow { .. })
            && r.source_line == Some(src_line)
            && r.slots
                .iter()
                .any(|s| s.table_cell == Some(target_cell) && !s.is_cell_pad && s.visible)
    });
    if let Some(vr) = last_vrow
        && let Some(first) = layout.rows[vr]
            .slots
            .iter()
            .find(|s| s.table_cell == Some(target_cell) && !s.is_cell_pad && s.visible)
    {
        session.cursor = SourcePos {
            line: src_line,
            byte_col: first.byte_start,
        };
        session.cursor_affinity = WrapAffinity::Downstream;
        session.active_table_cell = Some(target_cell);
        session.pending_table_space = None;
    }
}

pub(crate) fn move_vertical_doc(session: &mut DocSession, layout: &VisualLayout, delta: isize) {
    session.free_scroll = false;
    session.break_undo_group();
    if delta != 0 && session.table_at_cursor().is_some() {
        let step = delta.signum();
        let mut remaining = delta.unsigned_abs();
        while remaining > 0 {
            if session.table_at_cursor().is_none() {
                break;
            }
            if try_move_within_table_cell(session, layout, step) {
                remaining -= 1;
                continue;
            }
            let prev_cell = session
                .table_at_cursor()
                .map(|(b, r, c)| (b.start_line, r, c));
            if session.move_table_vertical(step) {
                if step < 0
                    && let Some(prev) = prev_cell
                    && let Some((nb, nr, nc)) = session.table_at_cursor()
                    && (nb.start_line, nr, nc) != prev
                {
                    focus_bottom_subline_of_table_cell(session, layout);
                }
                remaining -= 1;
                continue;
            }
            break;
        }
        if remaining == 0 {
            return;
        }
        let rem_delta = step * remaining as isize;
        let prev_pos = session.cursor;
        let prev_drawer = drawer_containing_line(layout, prev_pos.line);
        let mut pref = session.preferred_col;
        let (next_pos, next_aff, next_cell) =
            layout.move_vertical_target(prev_pos, session.cursor_affinity, rem_delta, &mut pref);
        session.cursor = next_pos;
        session.cursor_affinity = next_aff;
        session.active_table_cell = next_cell;
        session.preferred_col = pref;
        if next_pos != prev_pos && drawer_containing_line(layout, next_pos.line) != prev_drawer {
            session.collapsed_drawer = None;
            session.expanded_drawer = None;
        }
        return;
    }
    session.active_table_cell = None;
    session.pending_table_space = None;
    let prev_pos = session.cursor;
    let prev_drawer = drawer_containing_line(layout, prev_pos.line);
    let mut pref = session.preferred_col;
    let (next_pos, next_aff, next_cell) =
        layout.move_vertical_target(prev_pos, session.cursor_affinity, delta, &mut pref);
    session.cursor = next_pos;
    session.cursor_affinity = next_aff;
    session.active_table_cell = next_cell;
    session.preferred_col = pref;
    if next_pos != prev_pos && drawer_containing_line(layout, next_pos.line) != prev_drawer {
        session.collapsed_drawer = None;
        session.expanded_drawer = None;
    }
}

pub(super) fn handle_document_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    viewport_rows: usize,
) {
    let shortcut = has_shortcut_modifier(key.modifiers);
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
                if session.mode == Mode::Read {
                    session.scroll_row = session.scroll_row.saturating_sub(1);
                } else {
                    move_vertical_doc(session, layout, -1);
                }
            }
            KeyCode::Down => {
                if session.mode == Mode::Read {
                    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                    session.scroll_row = session.scroll_row.saturating_add(1).min(max_scroll);
                } else {
                    move_vertical_doc(session, layout, 1);
                }
            }
            KeyCode::PageUp => {
                let step = viewport_rows.saturating_sub(2).max(1);
                if session.mode == Mode::Read {
                    session.scroll_row = session.scroll_row.saturating_sub(step);
                } else {
                    move_vertical_doc(session, layout, -(step as isize));
                }
            }
            KeyCode::PageDown => {
                let step = viewport_rows.saturating_sub(2).max(1);
                if session.mode == Mode::Read {
                    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                    session.scroll_row = session.scroll_row.saturating_add(step).min(max_scroll);
                } else {
                    move_vertical_doc(session, layout, step as isize);
                }
            }
            KeyCode::Char('j') if session.mode == Mode::Read && !shortcut => {
                scroll_read_and_sync_cursor(session, layout, viewport_rows, 1);
            }
            KeyCode::Char('k') if session.mode == Mode::Read && !shortcut => {
                scroll_read_and_sync_cursor(session, layout, viewport_rows, -1);
            }
            KeyCode::Char(' ') if session.mode == Mode::Read && !shortcut => {
                let step = viewport_rows.saturating_sub(2).max(1) as isize;
                scroll_read_and_sync_cursor(session, layout, viewport_rows, step);
            }
            KeyCode::Char('b') if session.mode == Mode::Read && !shortcut => {
                let step = viewport_rows.saturating_sub(2).max(1) as isize;
                scroll_read_and_sync_cursor(session, layout, viewport_rows, -step);
            }
            KeyCode::Char('g') if session.mode == Mode::Read && !shortcut => {
                session.free_scroll = false;
                session.break_undo_group();
                session.scroll_row = 0;
                sync_read_cursor_to_viewport(session, layout, viewport_rows);
            }
            KeyCode::Char('G') if session.mode == Mode::Read && !shortcut => {
                session.free_scroll = false;
                session.break_undo_group();
                session.scroll_row = layout.total_rows().saturating_sub(viewport_rows);
                sync_read_cursor_to_viewport(session, layout, viewport_rows);
            }
            KeyCode::Left if session.mode != Mode::Read => session.move_left(),
            KeyCode::Right if session.mode != Mode::Read => session.move_right(),
            KeyCode::Home if session.mode != Mode::Read => session.move_home(),
            KeyCode::End if session.mode != Mode::Read => session.move_end(),
            KeyCode::Enter if session.mode != Mode::Read && !shortcut => {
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
            KeyCode::Char(ch) if session.mode != Mode::Read && !shortcut => {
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
    ws.leave_vim_insert_and_seal_undo();
    let proto = ws.proto;
    let lang = ws.lang;
    let osc66_heading_scale = ws.osc66_enabled;
    let vim_drawer_opt_in = ws.keymap == crate::workspace::Keymap::Vim;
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
    session.expanded_drawer = None;
    session.active_table_cell = None;
    session.pending_table_space = None;
    session.free_scroll = false;
    session.cursor_affinity = WrapAffinity::Downstream;
    session.sanitize_edit_cursor_landing();
    let new_layout = build_session_layout(
        session,
        proto,
        lang,
        osc66_heading_scale,
        vim_drawer_opt_in,
        &palette,
        cell_metrics,
        image_registry,
        rasterizer,
        content_w,
    );
    session.scroll_row = preserve_anchor_scroll(
        old_layout,
        session.scroll_row,
        anchor_line,
        &new_layout,
        viewport_rows,
    );
    sync_scroll_for_mode(&new_layout, session, viewport_rows);
}

fn scroll_read_and_sync_cursor(
    session: &mut DocSession,
    layout: &VisualLayout,
    viewport_rows: usize,
    delta: isize,
) {
    session.free_scroll = false;
    session.break_undo_group();
    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
    if delta < 0 {
        session.scroll_row = session.scroll_row.saturating_sub(delta.unsigned_abs());
    } else {
        session.scroll_row = session
            .scroll_row
            .saturating_add(delta as usize)
            .min(max_scroll);
    }
    sync_read_cursor_to_viewport(session, layout, viewport_rows);
}

fn sync_read_cursor_to_viewport(
    session: &mut DocSession,
    layout: &VisualLayout,
    viewport_rows: usize,
) {
    if layout.rows.is_empty() {
        return;
    }
    let vp_start = session.scroll_row.min(layout.rows.len().saturating_sub(1));
    let vp_end = vp_start
        .saturating_add(viewport_rows.max(1))
        .min(layout.rows.len());
    // Prefer the top visible source line; keep cursor untouched only if it already sits on vp_start.
    if let Some(target_line) = layout.rows[vp_start..vp_end]
        .iter()
        .find_map(|r| r.source_line)
    {
        session.cursor = SourcePos {
            line: target_line,
            byte_col: 0,
        };
        session.cursor_affinity = WrapAffinity::Downstream;
        session.preferred_col = None;
    }
}
