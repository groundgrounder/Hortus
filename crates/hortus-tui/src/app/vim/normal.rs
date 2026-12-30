// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim Normal, Insert, Visual, and operator-pending key dispatch.

use super::edits::{
    delete_graphemes_at_cursor, join_lines, open_line, operate_byte_range, operate_line_range,
    paste_register, replace_grapheme_at_cursor, visual_selection_bytes,
};
use super::motions::{
    editable_line_text, first_non_blank_col, line_byte_starts, motion_word_backward,
    motion_word_end, motion_word_forward, pos_to_byte,
};
use super::{
    VimMode, VimOperator, VimPrompt, VimPromptKind, is_escape_key, is_redo_key, jump_to_line_edit,
    move_vertical_doc, repeat_search, store_register, target_editable_line,
};
use crate::app::doc_keys::handle_document_key;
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
        s.commit_undo_group();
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
    let text = session.text();
    let line_text = text.split('\n').nth(session.cursor.line).unwrap_or("");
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
            && replace_grapheme_at_cursor(ws.active_session_mut(), ch, count)
        {
            ws.toast = None;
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
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            s.cursor = motion_word_forward(s, &text, &lines, s.cursor, count, false);
            s.active_table_cell = None;
            s.preferred_col = None;
            s.break_undo_group();
        }
        KeyCode::Char('b') => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            s.cursor = motion_word_backward(s, &text, &lines, s.cursor, count);
            s.active_table_cell = None;
            s.preferred_col = None;
            s.break_undo_group();
        }
        KeyCode::Char('e') => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            s.cursor = motion_word_end(s, &text, &lines, s.cursor, count);
            s.active_table_cell = None;
            s.preferred_col = None;
            s.break_undo_group();
        }
        KeyCode::Char('0') | KeyCode::Home => {
            ws.vim.clear_pending();
            ws.active_session_mut().move_home();
        }
        KeyCode::Char('^') => {
            ws.vim.clear_pending();
            let s = ws.active_session_mut();
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            let line = editable_line_text(s, &text, &lines, s.cursor.line);
            s.cursor.byte_col = first_non_blank_col(line);
            s.preferred_col = None;
            s.break_undo_group();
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
                let text = s.text();
                let lines: Vec<&str> = text.split('\n').collect();
                let line = editable_line_text(s, &text, &lines, s.cursor.line);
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
                let text = s.text();
                let lines: Vec<&str> = text.split('\n').collect();
                let line = editable_line_text(s, &text, &lines, s.cursor.line);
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
            if open_line(ws.active_session_mut(), false) {
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            }
        }
        KeyCode::Char('O') => {
            ws.vim.clear_pending();
            if open_line(ws.active_session_mut(), true) {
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
            if let Some(reg) = delete_graphemes_at_cursor(ws.active_session_mut(), count, false) {
                store_register(ws, reg);
                ws.toast = None;
            }
        }
        KeyCode::Char('X') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = delete_graphemes_at_cursor(ws.active_session_mut(), count, true) {
                store_register(ws, reg);
                ws.toast = None;
            }
        }
        KeyCode::Char('s') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = delete_graphemes_at_cursor(ws.active_session_mut(), count, false) {
                store_register(ws, reg);
                ws.toast = None;
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('S') => {
            let count = ws.vim.take_total_count();
            let cur_line = ws.active_session().cursor.line;
            apply_line_operator(ws, VimOperator::Change, cur_line + count.saturating_sub(1));
        }
        KeyCode::Char('D') => {
            ws.vim.clear_pending();
            apply_to_line_end(ws, VimOperator::Delete);
        }
        KeyCode::Char('C') => {
            ws.vim.clear_pending();
            apply_to_line_end(ws, VimOperator::Change);
        }
        KeyCode::Char('Y') => {
            let count = ws.vim.take_total_count();
            let cur_line = ws.active_session().cursor.line;
            apply_line_operator(ws, VimOperator::Yank, cur_line + count.saturating_sub(1));
        }
        KeyCode::Char('r') => {
            ws.vim.pending_replace = true;
        }
        KeyCode::Char('J') => {
            let count = ws.vim.take_total_count();
            if join_lines(ws.active_session_mut(), count) {
                ws.toast = None;
            }
        }
        KeyCode::Char('p') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = ws.vim.register.clone()
                && paste_register(ws.active_session_mut(), &reg, count, true)
            {
                ws.toast = None;
            }
        }
        KeyCode::Char('P') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = ws.vim.register.clone()
                && paste_register(ws.active_session_mut(), &reg, count, false)
            {
                ws.toast = None;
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
    let count = ws.vim.take_total_count();
    ws.vim.pending_op = None;
    let cur_line = ws.active_session().cursor.line;
    match (op, code) {
        (VimOperator::Delete, KeyCode::Char('d'))
        | (VimOperator::Change, KeyCode::Char('c'))
        | (VimOperator::Yank, KeyCode::Char('y')) => {
            apply_line_operator(ws, op, cur_line + count.saturating_sub(1));
        }
        (_, KeyCode::Char('j')) => {
            apply_line_operator(ws, op, cur_line.saturating_add(count));
        }
        (_, KeyCode::Char('k')) => {
            apply_line_operator(ws, op, cur_line.saturating_sub(count));
        }
        (_, KeyCode::Char('G')) => {
            let line_count = ws.active_session().line_count();
            apply_line_operator(ws, op, line_count.saturating_sub(1));
        }
        (_, KeyCode::Char('$')) => apply_to_line_end(ws, op),
        (_, KeyCode::Char('0')) => apply_to_line_start(ws, op, false),
        (_, KeyCode::Char('^')) => apply_to_line_start(ws, op, true),
        (_, KeyCode::Char('w')) => {
            let text = ws.active_session().text();
            let lines: Vec<&str> = text.split('\n').collect();
            let starts = line_byte_starts(&text);
            let cur = ws.active_session().cursor;
            let end_pos = if op == VimOperator::Change {
                let mut e = motion_word_end(ws.active_session(), &text, &lines, cur, count);
                let el = lines.get(e.line).copied().unwrap_or("");
                if e.line == cur.line && e.byte_col < el.len() {
                    e.byte_col = next_grapheme_boundary(el, e.byte_col);
                }
                e
            } else {
                motion_word_forward(ws.active_session(), &text, &lines, cur, count, true)
            };
            let s_b = pos_to_byte(&text, &starts, cur);
            let e_b = pos_to_byte(&text, &starts, end_pos);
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
            let text = ws.active_session().text();
            let lines: Vec<&str> = text.split('\n').collect();
            let starts = line_byte_starts(&text);
            let cur = ws.active_session().cursor;
            let start_pos = motion_word_backward(ws.active_session(), &text, &lines, cur, count);
            let s_b = pos_to_byte(&text, &starts, start_pos);
            let e_b = pos_to_byte(&text, &starts, cur);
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
            let text = ws.active_session().text();
            let lines: Vec<&str> = text.split('\n').collect();
            let starts = line_byte_starts(&text);
            let cur = ws.active_session().cursor;
            let mut end_pos = motion_word_end(ws.active_session(), &text, &lines, cur, count);
            let el = lines.get(end_pos.line).copied().unwrap_or("");
            end_pos.byte_col =
                next_grapheme_boundary(el, snap_to_grapheme_boundary(el, end_pos.byte_col));
            let s_b = pos_to_byte(&text, &starts, cur);
            let e_b = pos_to_byte(&text, &starts, end_pos);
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
    let text = ws.active_session().text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let cur = ws.active_session().cursor;
    let line_len = lines.get(cur.line).map_or(0, |l| l.len());
    let s_b = pos_to_byte(&text, &starts, cur);
    let e_b = starts[cur.line.min(starts.len() - 1)] + line_len;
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
    let text = ws.active_session().text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let cur = ws.active_session().cursor;
    let col = if non_blank {
        first_non_blank_col(lines.get(cur.line).copied().unwrap_or(""))
    } else {
        0
    };
    let s_b = starts[cur.line.min(starts.len() - 1)] + col;
    let e_b = pos_to_byte(&text, &starts, cur);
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

pub(super) fn handle_visual_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    _viewport_rows: usize,
) {
    if is_escape_key(key) {
        ws.vim.reset_to_normal();
        return;
    }
    match key.code {
        KeyCode::Char('v') if ws.vim.mode == VimMode::VisualChar => ws.vim.reset_to_normal(),
        KeyCode::Char('V') if ws.vim.mode == VimMode::VisualLine => ws.vim.reset_to_normal(),
        KeyCode::Char('v') => ws.vim.mode = VimMode::VisualChar,
        KeyCode::Char('V') => ws.vim.mode = VimMode::VisualLine,
        KeyCode::Char('h') | KeyCode::Left => ws.active_session_mut().move_left(),
        KeyCode::Char('l') | KeyCode::Right => ws.active_session_mut().move_right(),
        KeyCode::Char('j') | KeyCode::Down => move_vertical_doc(ws.active_session_mut(), layout, 1),
        KeyCode::Char('k') | KeyCode::Up => move_vertical_doc(ws.active_session_mut(), layout, -1),
        KeyCode::Char('w') => {
            let s = ws.active_session_mut();
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            s.cursor = motion_word_forward(s, &text, &lines, s.cursor, 1, false);
        }
        KeyCode::Char('b') => {
            let s = ws.active_session_mut();
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            s.cursor = motion_word_backward(s, &text, &lines, s.cursor, 1);
        }
        KeyCode::Char('e') => {
            let s = ws.active_session_mut();
            let text = s.text();
            let lines: Vec<&str> = text.split('\n').collect();
            s.cursor = motion_word_end(s, &text, &lines, s.cursor, 1);
        }
        KeyCode::Char('0') | KeyCode::Home => ws.active_session_mut().move_home(),
        KeyCode::Char('$') | KeyCode::End => ws.active_session_mut().move_end(),
        KeyCode::Char('d') | KeyCode::Char('x') => apply_visual_op(ws, true, false),
        KeyCode::Char('c') => apply_visual_op(ws, true, true),
        KeyCode::Char('y') => apply_visual_op(ws, false, false),
        _ => {}
    }
}

fn apply_visual_op(ws: &mut Workspace, delete: bool, enter_insert: bool) {
    let Some(sel) = ws.vim.visual_selection(ws.active_session().cursor) else {
        ws.vim.reset_to_normal();
        return;
    };
    let text = ws.active_session().text();
    let reg = match visual_selection_bytes(&text, sel) {
        Some((s, e, true)) => {
            operate_line_range(ws.active_session_mut(), s, e, delete, enter_insert)
        }
        Some((s, e, false)) => operate_byte_range(ws.active_session_mut(), s, e, delete),
        None => None,
    };
    if let Some(reg) = reg {
        store_register(ws, reg);
        ws.toast = None;
    }
    ws.vim.reset_to_normal();
    if enter_insert {
        ws.vim.mode = VimMode::Insert;
    }
}
