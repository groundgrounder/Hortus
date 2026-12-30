// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim Normal, Insert, Visual, and operator-pending key dispatch.

use super::edits::{
    delete_graphemes_at_cursor, join_lines, open_line, operate_byte_range, operate_line_range,
    paste_register, replace_grapheme_at_cursor,
};
use super::motions::{
    editable_line_text, first_non_blank_col, motion_word_backward, motion_word_end,
    motion_word_forward,
};
use super::table::{
    table_apply_to_end, table_clear_cell, table_delete_graphemes, table_delete_or_yank_row,
    table_first_non_blank, table_open_row, table_operator_motion, table_paste_register,
    table_replace_grapheme, table_word_move,
};
use super::{
    VimMode, VimOperator, VimPrompt, VimPromptKind, is_escape_key, is_redo_key, jump_to_line_edit,
    repeat_search, store_register, target_editable_line,
};
use crate::app::doc_keys::{handle_document_key, move_vertical_doc};
use crate::doc::layout::VisualLayout;
use crate::doc::{Mode, next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary};
use crate::ui::SingleLineInput;
use crate::workspace::Workspace;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub(super) fn handle_insert_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    viewport_rows: usize,
) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if is_escape_key(key) {
        let s = ws.active_session_mut();
        s.break_undo_group();
        step_back_on_insert_exit(s);
        ws.vim.reset_to_normal();
        return;
    }
    if ctrl && key.code == KeyCode::Char('z') && !key.modifiers.contains(KeyModifiers::SHIFT) {
        if ws.active_session_mut().undo() {
            ws.toast = None;
        }
        return;
    }
    if is_redo_key(key) {
        if ws.active_session_mut().redo() {
            ws.toast = None;
        }
        return;
    }
    handle_document_key(key, ws, layout, viewport_rows);
}

fn step_back_on_insert_exit(session: &mut crate::doc::session::DocSession) {
    if let Some((block, row, col)) = session.table_at_cursor() {
        let (_disp, disp_cur) = session.current_table_cell_display(&block, row, col);
        let lead = session.active_pending_spaces(block.start_line, row, col).0;
        if disp_cur > lead {
            session.move_left();
        }
        return;
    }
    let parsed = session.parsed();
    let line_text = parsed.line_str(session.cursor.line);
    if session.cursor.byte_col > 0 {
        session.cursor.byte_col = prev_grapheme_boundary(line_text, session.cursor.byte_col);
    }
}

pub(super) fn handle_normal_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    viewport_rows: usize,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if is_escape_key(key) {
        if ws.vim.has_pending() {
            ws.vim.clear_pending();
        } else if ws.active_session().mode == Mode::Edit
            && let Some(drawer_id) = layout.active_drawer
        {
            ws.active_session_mut().collapsed_drawer = Some(drawer_id);
        } else if ws.narrow_overlay_pane.is_some() {
            ws.narrow_overlay_pane = None;
        }
        return false;
    }

    if ws.vim.pending_replace {
        ws.vim.pending_replace = false;
        let count = ws.vim.take_total_count();
        if !ctrl
            && let KeyCode::Char(ch) = key.code
        {
            let ok = if ws.active_session().table_at_cursor().is_some() {
                table_replace_grapheme(ws.active_session_mut(), ch, count)
            } else {
                replace_grapheme_at_cursor(ws.active_session_mut(), ch, count)
            };
            if ok {
                ws.toast = None;
            }
        }
        return false;
    }

    if ctrl {
        match key.code {
            KeyCode::Char('r') => {
                let count = ws.vim.take_total_count();
                ws.vim.clear_pending();
                if ws.active_session_mut().redo_steps(count) > 0 {
                    ws.toast = None;
                }
                return false;
            }
            KeyCode::Char('d') => {
                let step = (viewport_rows / 2).max(1) as isize;
                move_vertical_doc(ws.active_session_mut(), layout, step);
                ws.vim.clear_pending();
                return false;
            }
            KeyCode::Char('u') => {
                let step = (viewport_rows / 2).max(1) as isize;
                move_vertical_doc(ws.active_session_mut(), layout, -step);
                ws.vim.clear_pending();
                return false;
            }
            _ => return false,
        }
    }

    // Handle `pending_g` (`gg`, `[count]gg`, `[count]gj`, `[count]gk`).
    if ws.vim.pending_g {
        ws.vim.pending_g = false;
        match key.code {
            KeyCode::Char('g') => {
                let count = ws.vim.take_raw_count();
                let op = ws.vim.pending_op.take();
                let target_line = target_editable_line(ws.active_session(), count, true);
                if let Some(op) = op {
                    apply_line_operator(ws, op, target_line);
                } else {
                    jump_to_line_edit(ws.active_session_mut(), target_line);
                }
            }
            KeyCode::Char('j') if ws.vim.pending_op.is_none() => {
                let count = ws.vim.take_total_count() as isize;
                move_vertical_doc(ws.active_session_mut(), layout, count);
            }
            KeyCode::Char('k') if ws.vim.pending_op.is_none() => {
                let count = ws.vim.take_total_count() as isize;
                move_vertical_doc(ws.active_session_mut(), layout, -count);
            }
            _ => ws.vim.clear_pending(),
        }
        return false;
    }

    // Digits: `[count]` prefix (bare `0` with no count is line-start motion).
    if let KeyCode::Char(d @ '1'..='9') = key.code {
        ws.vim.push_digit((d as u8 - b'0') as usize);
        return false;
    }
    if key.code == KeyCode::Char('0') && ws.vim.pending_count.is_some() {
        ws.vim.push_digit(0);
        return false;
    }

    // Operator-pending dispatch (`d`/`c`/`y` + `d`/`c`/`y` or motion).
    if let Some(op) = ws.vim.pending_op
        && handle_operator_pending(op, key.code, ws, layout)
    {
        return false;
    }

    let in_table = ws.active_session().table_at_cursor().is_some();
    match key.code {
        KeyCode::Char('d') => {
            ws.vim.op_count = ws.vim.pending_count.take();
            ws.vim.pending_op = Some(VimOperator::Delete);
        }
        KeyCode::Char('c') => {
            ws.vim.op_count = ws.vim.pending_count.take();
            ws.vim.pending_op = Some(VimOperator::Change);
        }
        KeyCode::Char('y') => {
            ws.vim.op_count = ws.vim.pending_count.take();
            ws.vim.pending_op = Some(VimOperator::Yank);
        }
        KeyCode::Char('g') => ws.vim.pending_g = true,
        KeyCode::Char('G') => {
            let count = ws.vim.take_raw_count();
            let target = target_editable_line(ws.active_session(), count, false);
            jump_to_line_edit(ws.active_session_mut(), target);
        }
        KeyCode::Char('h') | KeyCode::Left => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            if in_table {
                for _ in 0..count {
                    if let Some((block, row, col)) = s.table_at_cursor()
                        && col > 0
                    {
                        s.focus_table_cell(block.start_line, row, col - 1, false);
                    }
                }
            } else {
                for _ in 0..count {
                    s.move_left();
                }
            }
        }
        KeyCode::Char('l') | KeyCode::Right => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            if in_table {
                for _ in 0..count {
                    if let Some((block, row, col)) = s.table_at_cursor()
                        && col + 1 < block.model.col_count()
                    {
                        s.focus_table_cell(block.start_line, row, col + 1, false);
                    }
                }
            } else {
                for _ in 0..count {
                    s.move_right();
                }
            }
        }
        KeyCode::Tab if ws.active_session().mode == Mode::Edit => {
            ws.vim.clear_pending();
            let _ = ws
                .active_session_mut()
                .table_tab(key.modifiers.contains(KeyModifiers::SHIFT));
        }
        KeyCode::BackTab if ws.active_session().mode == Mode::Edit => {
            ws.vim.clear_pending();
            let _ = ws.active_session_mut().table_tab(true);
        }
        KeyCode::Char('j') | KeyCode::Down => {
            let count = ws.vim.take_total_count() as isize;
            move_vertical_doc(ws.active_session_mut(), layout, count);
        }
        KeyCode::Char('k') | KeyCode::Up => {
            let count = ws.vim.take_total_count() as isize;
            move_vertical_doc(ws.active_session_mut(), layout, -count);
        }
        KeyCode::Char('w') => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            if in_table {
                table_word_move(s, count, 'w');
            } else {
                let parsed = s.parsed();
                s.cursor = motion_word_forward(&parsed, s.cursor, count, false);
                s.active_table_cell = None;
                s.pending_table_space = None;
                s.preferred_col = None;
                s.break_undo_group();
            }
        }
        KeyCode::Char('b') => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            if in_table {
                table_word_move(s, count, 'b');
            } else {
                let parsed = s.parsed();
                s.cursor = motion_word_backward(&parsed, s.cursor, count);
                s.active_table_cell = None;
                s.pending_table_space = None;
                s.preferred_col = None;
                s.break_undo_group();
            }
        }
        KeyCode::Char('e') => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            if in_table {
                table_word_move(s, count, 'e');
            } else {
                let parsed = s.parsed();
                s.cursor = motion_word_end(&parsed, s.cursor, count);
                s.active_table_cell = None;
                s.pending_table_space = None;
                s.preferred_col = None;
                s.break_undo_group();
            }
        }
        KeyCode::Char('0') | KeyCode::Home => {
            ws.vim.clear_pending();
            ws.active_session_mut().move_home();
        }
        KeyCode::Char('^') => {
            ws.vim.clear_pending();
            let s = ws.active_session_mut();
            if in_table {
                table_first_non_blank(s);
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                s.cursor.byte_col = first_non_blank_col(line);
                s.preferred_col = None;
                s.break_undo_group();
            }
        }
        KeyCode::Char('$') | KeyCode::End => {
            ws.vim.clear_pending();
            ws.active_session_mut().move_end();
        }
        KeyCode::Char('i') => {
            ws.vim.clear_pending();
            ws.active_session_mut().break_undo_group();
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('I') => {
            ws.vim.clear_pending();
            let s = ws.active_session_mut();
            if let Some((block, row, col)) = s.table_at_cursor() {
                s.focus_table_cell(block.start_line, row, col, false);
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                s.cursor.byte_col = first_non_blank_col(line);
                s.break_undo_group();
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('a') => {
            ws.vim.clear_pending();
            let s = ws.active_session_mut();
            if in_table {
                if let Some((block, row, col)) = s.table_at_cursor() {
                    s.focus_table_cell(block.start_line, row, col, true);
                }
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                if line.is_empty() {
                    s.cursor.byte_col = 0;
                } else if s.cursor.byte_col < line.len() {
                    s.cursor.byte_col = next_grapheme_boundary(line, s.cursor.byte_col);
                }
                s.break_undo_group();
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('A') => {
            ws.vim.clear_pending();
            ws.active_session_mut().move_end();
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('o') => {
            ws.vim.clear_pending();
            let ok = if in_table {
                table_open_row(ws.active_session_mut(), false)
            } else {
                open_line(ws.active_session_mut(), false)
            };
            if ok {
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            }
        }
        KeyCode::Char('O') => {
            ws.vim.clear_pending();
            let ok = if in_table {
                table_open_row(ws.active_session_mut(), true)
            } else {
                open_line(ws.active_session_mut(), true)
            };
            if ok {
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            }
        }
        KeyCode::Enter => {
            ws.vim.clear_pending();
            if in_table {
                ws.active_session_mut().break_undo_group();
                ws.vim.mode = VimMode::Insert;
            } else {
                let s = ws.active_session_mut();
                let reopen = s.collapsed_drawer.is_some_and(|drawer_id| {
                    layout
                        .block_range_for_drawer(drawer_id)
                        .is_some_and(|(st, en)| s.cursor.line >= st && s.cursor.line <= en)
                });
                if reopen {
                    s.collapsed_drawer = None;
                }
            }
        }
        KeyCode::Char('x') => {
            let count = ws.vim.take_total_count();
            let reg = if in_table {
                table_delete_graphemes(ws.active_session_mut(), count, false)
            } else {
                delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
            };
            if let Some(reg) = reg {
                store_register(ws, reg);
                ws.toast = None;
            }
        }
        KeyCode::Char('X') => {
            let count = ws.vim.take_total_count();
            let reg = if in_table {
                table_delete_graphemes(ws.active_session_mut(), count, true)
            } else {
                delete_graphemes_at_cursor(ws.active_session_mut(), count, true)
            };
            if let Some(reg) = reg {
                store_register(ws, reg);
                ws.toast = None;
            }
        }
        KeyCode::Char('s') => {
            let count = ws.vim.take_total_count();
            let reg = if in_table {
                table_delete_graphemes(ws.active_session_mut(), count, false)
            } else {
                delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
            };
            if let Some(reg) = reg {
                store_register(ws, reg);
                ws.toast = None;
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('S') => {
            let count = ws.vim.take_total_count();
            if in_table {
                table_clear_cell(ws, true, true);
            } else {
                let cur_line = ws.active_session().cursor.line;
                apply_line_operator(ws, VimOperator::Change, cur_line + count.saturating_sub(1));
            }
        }
        KeyCode::Char('D') => {
            ws.vim.clear_pending();
            if in_table {
                table_apply_to_end(ws, VimOperator::Delete);
            } else {
                apply_to_line_end(ws, VimOperator::Delete);
            }
        }
        KeyCode::Char('C') => {
            ws.vim.clear_pending();
            if in_table {
                table_apply_to_end(ws, VimOperator::Change);
            } else {
                apply_to_line_end(ws, VimOperator::Change);
            }
        }
        KeyCode::Char('Y') => {
            let count = ws.vim.take_total_count();
            if in_table {
                table_delete_or_yank_row(ws, false);
            } else {
                let cur_line = ws.active_session().cursor.line;
                apply_line_operator(ws, VimOperator::Yank, cur_line + count.saturating_sub(1));
            }
        }
        KeyCode::Char('r') => {
            ws.vim.pending_replace = true;
        }
        KeyCode::Char('J') => {
            let count = ws.vim.take_total_count();
            if !in_table && join_lines(ws.active_session_mut(), count) {
                ws.toast = None;
            }
        }
        KeyCode::Char('p') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = ws.vim.register.clone() {
                let ok = if in_table {
                    table_paste_register(ws.active_session_mut(), &reg, count, true)
                } else {
                    paste_register(ws.active_session_mut(), &reg, count, true)
                };
                if ok {
                    ws.toast = None;
                }
            }
        }
        KeyCode::Char('P') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = ws.vim.register.clone() {
                let ok = if in_table {
                    table_paste_register(ws.active_session_mut(), &reg, count, false)
                } else {
                    paste_register(ws.active_session_mut(), &reg, count, false)
                };
                if ok {
                    ws.toast = None;
                }
            }
        }
        KeyCode::Char('u') => {
            let count = ws.vim.take_total_count();
            if ws.active_session_mut().undo_steps(count) > 0 {
                ws.toast = None;
            }
        }
        KeyCode::Char('v') => {
            ws.vim.clear_pending();
            ws.vim.visual_anchor = Some(ws.active_session().cursor);
            ws.vim.mode = VimMode::VisualChar;
        }
        KeyCode::Char('V') => {
            ws.vim.clear_pending();
            ws.vim.visual_anchor = Some(ws.active_session().cursor);
            ws.vim.mode = VimMode::VisualLine;
        }
        KeyCode::Char('/') => {
            ws.vim.clear_pending();
            ws.vim.prompt = Some(VimPrompt {
                kind: VimPromptKind::Search,
                input: SingleLineInput::default(),
            });
        }
        KeyCode::Char('?') => {
            ws.vim.clear_pending();
            ws.vim.prompt = Some(VimPrompt {
                kind: VimPromptKind::SearchBackward,
                input: SingleLineInput::default(),
            });
        }
        KeyCode::Char(':') => {
            ws.vim.clear_pending();
            ws.vim.prompt = Some(VimPrompt {
                kind: VimPromptKind::Command,
                input: SingleLineInput::default(),
            });
        }
        KeyCode::Char('n') => {
            ws.vim.clear_pending();
            repeat_search(ws, true);
        }
        KeyCode::Char('N') => {
            ws.vim.clear_pending();
            repeat_search(ws, false);
        }
        _ => ws.vim.clear_pending(),
    }
    false
}

fn handle_operator_pending(
    op: VimOperator,
    code: KeyCode,
    ws: &mut Workspace,
    layout: &VisualLayout,
) -> bool {
    if code == KeyCode::Char('g') {
        ws.vim.pending_g = true;
        return true;
    }
    if code == KeyCode::Char('G') {
        let raw_count = ws.vim.take_raw_count();
        ws.vim.pending_op = None;
        let target = target_editable_line(ws.active_session(), raw_count, false);
        apply_line_operator(ws, op, target);
        return true;
    }
    let count = ws.vim.take_total_count();
    ws.vim.pending_op = None;
    if ws.active_session().table_at_cursor().is_some()
        && table_operator_motion(op, code, count, ws)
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
            let delete = op != VimOperator::Yank;
            if let Some(reg) = operate_byte_range(ws.active_session_mut(), s_b, e_b, delete) {
                store_register(ws, reg);
                ws.toast = None;
            }
            if op == VimOperator::Change {
                ws.vim.mode = VimMode::Insert;
            }
        }
        (_, KeyCode::Char('b')) => {
            let parsed = ws.active_session().parsed();
            let cur = ws.active_session().cursor;
            let start_pos = motion_word_backward(&parsed, cur, count);
            let s_b = parsed.pos_to_byte(start_pos);
            let e_b = parsed.pos_to_byte(cur);
            let delete = op != VimOperator::Yank;
            if let Some(reg) = operate_byte_range(ws.active_session_mut(), s_b, e_b, delete) {
                store_register(ws, reg);
                ws.toast = None;
            }
            if op == VimOperator::Change {
                ws.vim.mode = VimMode::Insert;
            }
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
            let delete = op != VimOperator::Yank;
            if let Some(reg) = operate_byte_range(ws.active_session_mut(), s_b, e_b, delete) {
                store_register(ws, reg);
                ws.toast = None;
            }
            if op == VimOperator::Change {
                ws.vim.mode = VimMode::Insert;
            }
        }
        _ => {
            let _ = layout;
            ws.vim.clear_pending();
        }
    }
    true
}

fn apply_line_operator(ws: &mut Workspace, op: VimOperator, target_line: usize) {
    let cur_line = ws.active_session().cursor.line;
    let delete = op != VimOperator::Yank;
    let clear_for_change = op == VimOperator::Change;
    if let Some(reg) = operate_line_range(
        ws.active_session_mut(),
        cur_line,
        target_line,
        delete,
        clear_for_change,
    ) {
        store_register(ws, reg);
        ws.toast = None;
        if op == VimOperator::Change {
            ws.vim.mode = VimMode::Insert;
        }
    }
}

fn apply_to_line_end(ws: &mut Workspace, op: VimOperator) {
    let parsed = ws.active_session().parsed();
    let cur = ws.active_session().cursor;
    let line_len = parsed.line_str(cur.line).len();
    let s_b = parsed.pos_to_byte(cur);
    let e_b = parsed.line_starts[cur.line.min(parsed.line_starts.len() - 1)] + line_len;
    let delete = op != VimOperator::Yank;
    if let Some(reg) = operate_byte_range(ws.active_session_mut(), s_b, e_b, delete) {
        store_register(ws, reg);
        ws.toast = None;
    }
    if op == VimOperator::Change {
        ws.vim.mode = VimMode::Insert;
    }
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
    let delete = op != VimOperator::Yank;
    if let Some(reg) = operate_byte_range(ws.active_session_mut(), lo, hi, delete) {
        store_register(ws, reg);
        ws.toast = None;
    }
    if op == VimOperator::Change {
        ws.vim.mode = VimMode::Insert;
    }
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
    let delete = op != VimOperator::Yank;
    if let Some(reg) = operate_byte_range(
        ws.active_session_mut(),
        line_start + lo_col,
        line_start + hi_col,
        delete,
    ) {
        store_register(ws, reg);
        ws.toast = None;
    }
    if op == VimOperator::Change {
        ws.vim.mode = VimMode::Insert;
    }
}
