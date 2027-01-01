// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim operator-pending dispatch (`d`/`c`/`y`, `f`/`t`/`F`/`T`, `iw`/`aw`).

use super::edits::{
    delete_line_span_atomic, empty_block_shell_at_line, is_empty_code_body, operate_byte_range,
    operate_line_range,
};
use super::motions::{
    editable_line_text, first_non_blank_col, motion_word_backward, motion_word_end,
    motion_word_forward,
};
use super::table::{table_operate_cell_span, table_operator_motion};
use super::text_obj::{VimFind, find_char_in_line, word_object_range};
use super::{VimMode, VimOperator, store_register, store_yank_register, target_editable_line};
use crate::doc::layout::VisualLayout;
use crate::doc::{next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary};
use crate::workspace::Workspace;
use crossterm::event::KeyCode;

pub(super) fn handle_operator_pending(
    op: VimOperator,
    code: KeyCode,
    ws: &mut Workspace,
    layout: &VisualLayout,
) -> bool {
    if op == VimOperator::Delete
        && let Some(fb) = super::drawers::collapsed_foldable_at_cursor(ws.active_session(), layout)
    {
        ws.vim.clear_pending();
        if code == KeyCode::Char('d')
            && let Some(reg) = delete_line_span_atomic(
                ws.active_session_mut(),
                fb.start_line,
                fb.end_line,
                true,
                false,
            )
        {
            store_register(ws, reg);
            ws.toast = None;
        }
        return true;
    }
    if code == KeyCode::Char('g') {
        ws.vim.pending_g = true;
        return true;
    }
    if code == KeyCode::Char('i') {
        ws.vim.pending_text_obj = Some(true);
        return true;
    }
    if code == KeyCode::Char('a') {
        ws.vim.pending_text_obj = Some(false);
        return true;
    }
    if let Some(find) = match code {
        KeyCode::Char('f') => Some(VimFind {
            forward: true,
            till: false,
        }),
        KeyCode::Char('t') => Some(VimFind {
            forward: true,
            till: true,
        }),
        KeyCode::Char('F') => Some(VimFind {
            forward: false,
            till: false,
        }),
        KeyCode::Char('T') => Some(VimFind {
            forward: false,
            till: true,
        }),
        _ => None,
    } {
        ws.vim.pending_find = Some(find);
        return true;
    }
    if code == KeyCode::Char('G') {
        if op == VimOperator::Change {
            if let Some(true) = super::drawers::prepare_collapsed_change_target(ws, layout) {
                ws.vim.clear_pending();
                ws.vim.mode = VimMode::Insert;
                return true;
            }
            if super::drawers::ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
                ws.active_session_mut().undo.begin_compound_group();
                ws.vim.clear_pending();
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
                return true;
            }
        }
        let raw_count = ws.vim.take_raw_count();
        ws.vim.pending_op = None;
        let target = target_editable_line(ws.active_session(), raw_count, false);
        apply_line_operator(ws, op, target);
        return true;
    }
    if op == VimOperator::Change
        && matches!(
            code,
            KeyCode::Char('c' | 'j' | 'k' | 'h' | 'l' | '$' | '0' | '^' | 'w' | 'b' | 'e')
                | KeyCode::Down
                | KeyCode::Up
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::End
                | KeyCode::Home
        )
    {
        if let Some(true) = super::drawers::prepare_collapsed_change_target(ws, layout) {
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::Insert;
            return true;
        }
        if super::drawers::ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
            ws.active_session_mut().undo.begin_compound_group();
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::Insert;
            ws.toast = None;
            return true;
        }
    }
    if op == VimOperator::Delete
        && code == KeyCode::Char('d')
        && let Some((bs, be)) = {
            let s = ws.active_session();
            empty_block_shell_at_line(&s.parsed(), s.cursor.line)
        }
    {
        ws.vim.clear_pending();
        if let Some(reg) = delete_line_span_atomic(ws.active_session_mut(), bs, be, true, false) {
            store_register(ws, reg);
            ws.toast = None;
        }
        return true;
    }
    let count = ws.vim.take_total_count();
    ws.vim.pending_op = None;
    if ws.active_session().table_at_cursor().is_some() && table_operator_motion(op, code, count, ws)
    {
        return true;
    }
    let cur_line = ws.active_session().cursor.line;
    match (op, code) {
        (VimOperator::Delete, KeyCode::Char('d'))
        | (VimOperator::Change, KeyCode::Char('c'))
        | (VimOperator::Yank, KeyCode::Char('y')) => {
            apply_line_operator(ws, op, cur_line + count.saturating_sub(1));
        }
        (_, KeyCode::Char('j')) | (_, KeyCode::Down) => {
            apply_line_operator(ws, op, cur_line.saturating_add(count));
        }
        (_, KeyCode::Char('k')) | (_, KeyCode::Up) => {
            apply_line_operator(ws, op, cur_line.saturating_sub(count));
        }
        (_, KeyCode::Char('h')) | (_, KeyCode::Left) => apply_horiz_op(ws, op, count, true),
        (_, KeyCode::Char('l')) | (_, KeyCode::Right) => apply_horiz_op(ws, op, count, false),
        (_, KeyCode::Char('$')) | (_, KeyCode::End) => apply_to_line_end(ws, op),
        (_, KeyCode::Char('0')) | (_, KeyCode::Home) => apply_to_line_start(ws, op, false),
        (_, KeyCode::Char('^')) => apply_to_line_start(ws, op, true),
        (_, KeyCode::Char('w')) => {
            let parsed = ws.active_session().parsed();
            let cur = ws.active_session().cursor;
            let end_pos = if op == VimOperator::Change {
                let mut e = motion_word_end(&parsed, cur, count);
                let el = parsed.line_str(e.line);
                if e.line == cur.line && e.byte_col < el.len() {
                    e.byte_col = next_grapheme_boundary(el, e.byte_col);
                }
                e
            } else {
                motion_word_forward(&parsed, cur, count, true)
            };
            let s_b = parsed.pos_to_byte(cur);
            let e_b = parsed.pos_to_byte(end_pos);
            finish_byte_op(ws, op, s_b, e_b);
        }
        (_, KeyCode::Char('b')) => {
            let parsed = ws.active_session().parsed();
            let cur = ws.active_session().cursor;
            let start_pos = motion_word_backward(&parsed, cur, count);
            let s_b = parsed.pos_to_byte(start_pos);
            let e_b = parsed.pos_to_byte(cur);
            finish_byte_op(ws, op, s_b, e_b);
        }
        (_, KeyCode::Char('e')) => {
            let parsed = ws.active_session().parsed();
            let cur = ws.active_session().cursor;
            let mut end_pos = motion_word_end(&parsed, cur, count);
            let el = parsed.line_str(end_pos.line);
            end_pos.byte_col =
                next_grapheme_boundary(el, snap_to_grapheme_boundary(el, end_pos.byte_col));
            let s_b = parsed.pos_to_byte(cur);
            let e_b = parsed.pos_to_byte(end_pos);
            finish_byte_op(ws, op, s_b, e_b);
        }
        _ => {
            let _ = layout;
            ws.vim.clear_pending();
        }
    }
    true
}

pub(super) fn apply_find_motion_or_op(
    ws: &mut Workspace,
    layout: &VisualLayout,
    ch: char,
    count: usize,
    find: VimFind,
    op: Option<VimOperator>,
) {
    if op == Some(VimOperator::Delete)
        && super::drawers::collapsed_foldable_at_cursor(ws.active_session(), layout).is_some()
    {
        ws.vim.clear_pending();
        return;
    }
    if op == Some(VimOperator::Change) {
        if let Some(true) = super::drawers::prepare_collapsed_change_target(ws, layout) {
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::Insert;
            return;
        }
        if super::drawers::ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
            ws.active_session_mut().undo.begin_compound_group();
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::Insert;
            ws.toast = None;
            return;
        }
    }
    if let Some((block, row, col)) = ws.active_session().table_at_cursor() {
        let (disp, cur) = ws
            .active_session()
            .current_table_cell_display(&block, row, col);
        let Some((land, op_s, op_e)) = find_char_in_line(&disp, cur, ch, count, find) else {
            return;
        };
        if let Some(op) = op {
            finish_table_op(ws, op, op_s, op_e);
        } else {
            ws.active_session_mut()
                .focus_table_cell_display_byte(&block, row, col, land);
        }
        return;
    }
    let parsed = ws.active_session().parsed();
    let cur = ws.active_session().cursor;
    let line = editable_line_text(&parsed, cur.line);
    let Some((land, op_s, op_e)) = find_char_in_line(line, cur.byte_col, ch, count, find) else {
        return;
    };
    if let Some(op) = op {
        let line_start = parsed.line_starts[cur.line.min(parsed.line_starts.len() - 1)];
        finish_byte_op(ws, op, line_start + op_s, line_start + op_e);
    } else {
        let s = ws.active_session_mut();
        s.cursor.byte_col = land;
        s.preferred_col = None;
        s.break_undo_group();
    }
}

pub(super) fn apply_word_object_op(
    ws: &mut Workspace,
    layout: &VisualLayout,
    op: VimOperator,
    inner: bool,
) {
    if op == VimOperator::Delete
        && super::drawers::collapsed_foldable_at_cursor(ws.active_session(), layout).is_some()
    {
        ws.vim.clear_pending();
        return;
    }
    if op == VimOperator::Change {
        if let Some(true) = super::drawers::prepare_collapsed_change_target(ws, layout) {
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::Insert;
            return;
        }
        if super::drawers::ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
            ws.active_session_mut().undo.begin_compound_group();
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::Insert;
            ws.toast = None;
            return;
        }
    }
    if let Some((block, row, col)) = ws.active_session().table_at_cursor() {
        let (disp, cur) = ws
            .active_session()
            .current_table_cell_display(&block, row, col);
        let Some((lo, hi)) = word_object_range(&disp, cur, inner) else {
            return;
        };
        finish_table_op(ws, op, lo, hi);
        return;
    }
    let parsed = ws.active_session().parsed();
    let cur = ws.active_session().cursor;
    let line = editable_line_text(&parsed, cur.line);
    let Some((lo, hi)) = word_object_range(line, cur.byte_col, inner) else {
        return;
    };
    let line_start = parsed.line_starts[cur.line.min(parsed.line_starts.len() - 1)];
    finish_byte_op(ws, op, line_start + lo, line_start + hi);
}

pub(super) fn apply_line_operator(ws: &mut Workspace, op: VimOperator, target_line: usize) {
    if op == VimOperator::Change && is_empty_code_body(ws.active_session()) {
        ws.active_session_mut().break_undo_group();
        ws.vim.mode = VimMode::Insert;
        return;
    }
    let cur_line = ws.active_session().cursor.line;
    let delete = op != VimOperator::Yank;
    let clear_for_change = op == VimOperator::Change;
    let before_rev = ws.active_session().doc.revision();
    if let Some(reg) = operate_line_range(
        ws.active_session_mut(),
        cur_line,
        target_line,
        delete,
        clear_for_change,
    ) {
        let had_toast = if op == VimOperator::Yank {
            ws.toast = None;
            store_yank_register(ws, reg);
            true
        } else {
            store_register(ws, reg);
            ws.toast = None;
            false
        };
        let _ = had_toast;
        if op == VimOperator::Change {
            if ws.active_session().doc.revision() != before_rev {
                ws.active_session_mut().undo.begin_compound_group();
            } else {
                ws.active_session_mut().break_undo_group();
            }
            ws.vim.mode = VimMode::Insert;
        }
    }
}

pub(super) fn apply_to_line_end(ws: &mut Workspace, op: VimOperator) {
    let parsed = ws.active_session().parsed();
    let cur = ws.active_session().cursor;
    let line_len = parsed.line_str(cur.line).len();
    let s_b = parsed.pos_to_byte(cur);
    let e_b = parsed.line_starts[cur.line.min(parsed.line_starts.len() - 1)] + line_len;
    finish_byte_op(ws, op, s_b, e_b);
}

fn apply_to_line_start(ws: &mut Workspace, op: VimOperator, non_blank: bool) {
    let parsed = ws.active_session().parsed();
    let cur = ws.active_session().cursor;
    let col = if non_blank {
        first_non_blank_col(parsed.line_str(cur.line))
    } else {
        0
    };
    let s_b = parsed.line_starts[cur.line.min(parsed.line_starts.len() - 1)] + col;
    let e_b = parsed.pos_to_byte(cur);
    let (lo, hi) = if s_b <= e_b { (s_b, e_b) } else { (e_b, s_b) };
    finish_byte_op(ws, op, lo, hi);
}

fn apply_horiz_op(ws: &mut Workspace, op: VimOperator, count: usize, backward: bool) {
    let parsed = ws.active_session().parsed();
    let cur = ws.active_session().cursor;
    let line_text = parsed.line_str(cur.line);
    let col = snap_to_grapheme_boundary(line_text, cur.byte_col);
    let (lo_col, hi_col) = if backward {
        let mut s = col;
        for _ in 0..count.max(1) {
            if s == 0 {
                break;
            }
            s = prev_grapheme_boundary(line_text, s);
        }
        (s, col)
    } else {
        let mut e = col;
        for _ in 0..count.max(1) {
            if e >= line_text.len() {
                break;
            }
            e = next_grapheme_boundary(line_text, e);
        }
        (col, e)
    };
    let line_start = parsed.line_starts[cur.line.min(parsed.line_starts.len() - 1)];
    finish_byte_op(ws, op, line_start + lo_col, line_start + hi_col);
}

fn finish_byte_op(ws: &mut Workspace, op: VimOperator, s_b: usize, e_b: usize) {
    let delete = op != VimOperator::Yank;
    let before_rev = ws.active_session().doc.revision();
    if let Some(reg) = operate_byte_range(ws.active_session_mut(), s_b, e_b, delete) {
        if op == VimOperator::Yank {
            ws.toast = None;
            store_yank_register(ws, reg);
        } else {
            store_register(ws, reg);
            ws.toast = None;
        }
    }
    if op == VimOperator::Change {
        let protected = {
            let s = ws.active_session();
            s.parsed().line_role(s.cursor.line).is_protected()
        };
        if ws.active_session().doc.revision() != before_rev {
            ws.active_session_mut().undo.begin_compound_group();
            ws.vim.mode = VimMode::Insert;
        } else if !protected || is_empty_code_body(ws.active_session()) {
            ws.active_session_mut().break_undo_group();
            ws.vim.mode = VimMode::Insert;
        }
    } else if op == VimOperator::Delete {
        super::drawers::clamp_normal_cursor_eol(ws.active_session_mut());
    }
}

fn finish_table_op(ws: &mut Workspace, op: VimOperator, lo: usize, hi: usize) {
    let delete = op != VimOperator::Yank;
    let before_rev = ws.active_session().doc.revision();
    if let Some(reg) = table_operate_cell_span(ws.active_session_mut(), lo, hi, delete) {
        if op == VimOperator::Yank {
            ws.toast = None;
            store_yank_register(ws, reg);
        } else {
            store_register(ws, reg);
            ws.toast = None;
        }
    }
    if op == VimOperator::Change {
        if ws.active_session().doc.revision() != before_rev {
            ws.active_session_mut().undo.begin_compound_group();
        } else {
            ws.active_session_mut().break_undo_group();
        }
        ws.vim.mode = VimMode::Insert;
    }
}
