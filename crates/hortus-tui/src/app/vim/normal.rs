// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim Normal and Insert mode key dispatch.

use super::drawers::{
    clamp_normal_cursor_eol, collapsed_foldable_at_cursor, ensure_cursor_off_drawer_fence,
    expand_drawer_to_body, handle_open_line_key, paste_outside_collapsed_drawer,
    prepare_collapsed_change_target,
};
use super::edits::{
    delete_graphemes_at_cursor, join_lines, paste_register, replace_grapheme_at_cursor,
};
use super::motions::{
    editable_line_text, first_non_blank_col, motion_word_backward, motion_word_end,
    motion_word_forward,
};
use super::operators::{
    apply_find_motion_or_op, apply_line_operator, apply_to_line_end, apply_word_object_op,
    handle_operator_pending,
};
use super::table::{
    table_apply_to_end, table_clear_cell, table_delete_graphemes, table_delete_or_yank_row,
    table_first_non_blank, table_paste_register, table_replace_grapheme, table_word_move,
};
use super::text_obj::{VimFind, last_grapheme_col};
use super::{
    VimMode, VimOperator, VimPrompt, VimPromptKind, is_escape_key, is_redo_key, jump_to_line_edit,
    repeat_search, store_register, target_editable_line,
};
use crate::app::doc_keys::{handle_document_key, move_vertical_doc};
use crate::doc::layout::VisualLayout;
use crate::doc::{Mode, next_grapheme_boundary, prev_grapheme_boundary};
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
        ws.leave_vim_insert_and_seal_undo();
        return;
    }
    if ctrl
        && !key.modifiers.contains(KeyModifiers::ALT)
        && key.code == KeyCode::Char('z')
        && !key.modifiers.contains(KeyModifiers::SHIFT)
    {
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
    if matches!(
        key.code,
        KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
    ) && let Some(fb) = collapsed_foldable_at_cursor(ws.active_session(), layout)
        && expand_drawer_to_body(ws.active_session_mut(), fb, true)
    {
        ws.active_session_mut().undo.begin_compound_group();
        ws.toast = None;
    }
}

pub(crate) fn step_back_on_insert_exit(session: &mut crate::doc::session::DocSession) {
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
    let min_col = parsed.code_body_indent_len(session.cursor.line);
    if session.cursor.byte_col > min_col {
        session.cursor.byte_col =
            prev_grapheme_boundary(line_text, session.cursor.byte_col).max(min_col);
    }
}

pub(super) fn handle_normal_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    viewport_rows: usize,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let bad_mod = key.modifiers.intersects(
        KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META,
    );
    if is_escape_key(key) {
        if ws.vim.has_pending() {
            ws.vim.clear_pending();
        } else if ws.active_session().mode == Mode::Edit
            && ws.active_session().expanded_drawer.is_some()
        {
            ws.active_session_mut().expanded_drawer = None;
        } else if ws.narrow_overlay_pane.is_some() {
            ws.narrow_overlay_pane = None;
        }
        return false;
    }

    if ws.vim.pending_replace {
        ws.vim.pending_replace = false;
        let count = ws.vim.take_total_count();
        if !ctrl
            && !bad_mod
            && let KeyCode::Char(ch) = key.code
            && !ch.is_control()
        {
            if collapsed_foldable_at_cursor(ws.active_session(), layout).is_some() {
                return false;
            }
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

    if let Some(find) = ws.vim.pending_find.take() {
        let op = ws.vim.pending_op.take();
        let count = ws.vim.take_total_count();
        if !ctrl
            && !bad_mod
            && let KeyCode::Char(ch) = key.code
            && !ch.is_control()
        {
            apply_find_motion_or_op(ws, layout, ch, count, find, op);
        } else {
            ws.vim.clear_pending();
        }
        return false;
    }

    if let Some(inner) = ws.vim.pending_text_obj.take() {
        let op = ws.vim.pending_op.take();
        ws.vim.clear_pending();
        if let Some(op) = op
            && !ctrl
            && !bad_mod
            && key.code == KeyCode::Char('w')
        {
            apply_word_object_op(ws, layout, op, inner);
        }
        return false;
    }

    if ctrl {
        if bad_mod {
            return false;
        }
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
                clamp_normal_cursor_eol(ws.active_session_mut());
                ws.vim.clear_pending();
                return false;
            }
            KeyCode::Char('u') => {
                let step = (viewport_rows / 2).max(1) as isize;
                move_vertical_doc(ws.active_session_mut(), layout, -step);
                clamp_normal_cursor_eol(ws.active_session_mut());
                ws.vim.clear_pending();
                return false;
            }
            _ => return false,
        }
    }

    if bad_mod {
        return false;
    }

    // Handle `pending_g` (`gg`, `[count]gg`, `[count]gj`, `[count]gk`).
    if ws.vim.pending_g {
        ws.vim.pending_g = false;
        match key.code {
            KeyCode::Char('g') => {
                let op = ws.vim.pending_op.take();
                if op == Some(VimOperator::Delete)
                    && collapsed_foldable_at_cursor(ws.active_session(), layout).is_some()
                {
                    ws.vim.clear_pending();
                    return false;
                }
                if op == Some(VimOperator::Change) {
                    if let Some(true) = prepare_collapsed_change_target(ws, layout) {
                        ws.vim.clear_pending();
                        ws.vim.mode = VimMode::Insert;
                        return false;
                    }
                    if ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
                        ws.active_session_mut().undo.begin_compound_group();
                        ws.vim.clear_pending();
                        ws.vim.mode = VimMode::Insert;
                        ws.toast = None;
                        return false;
                    }
                }
                let count = ws.vim.take_raw_count();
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
                clamp_normal_cursor_eol(ws.active_session_mut());
            }
            KeyCode::Char('k') if ws.vim.pending_op.is_none() => {
                let count = ws.vim.take_total_count() as isize;
                move_vertical_doc(ws.active_session_mut(), layout, -count);
                clamp_normal_cursor_eol(ws.active_session_mut());
            }
            KeyCode::Char('t') if ws.vim.pending_op.is_none() => {
                let raw_count = ws.vim.take_raw_count();
                if ws.is_folder() && !ws.tabs.is_empty() {
                    if let Some(n) = raw_count {
                        if n >= 1 && n <= ws.tabs.len() {
                            ws.switch_tab(n - 1);
                        }
                    } else {
                        let next = (ws.active_tab + 1) % ws.tabs.len();
                        ws.switch_tab(next);
                    }
                }
            }
            KeyCode::Char('T') if ws.vim.pending_op.is_none() => {
                let count = ws.vim.take_total_count();
                if ws.is_folder() && !ws.tabs.is_empty() {
                    let len = ws.tabs.len();
                    let back = count % len;
                    ws.switch_tab((ws.active_tab + len - back) % len);
                }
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
    let collapsed_fb = collapsed_foldable_at_cursor(ws.active_session(), layout);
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
                let parsed = s.parsed();
                let line = parsed.line_str(s.cursor.line);
                let min_col = parsed.code_body_indent_len(s.cursor.line);
                for _ in 0..count {
                    if s.cursor.byte_col > min_col {
                        s.cursor.byte_col =
                            prev_grapheme_boundary(line, s.cursor.byte_col).max(min_col);
                    } else {
                        break;
                    }
                }
                s.preferred_col = None;
                s.break_undo_group();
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
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                let max_col = last_grapheme_col(line);
                for _ in 0..count {
                    if s.cursor.byte_col < max_col {
                        s.cursor.byte_col =
                            next_grapheme_boundary(line, s.cursor.byte_col).min(max_col);
                    } else {
                        break;
                    }
                }
                s.preferred_col = None;
                s.break_undo_group();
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
            clamp_normal_cursor_eol(ws.active_session_mut());
        }
        KeyCode::Char('k') | KeyCode::Up => {
            let count = ws.vim.take_total_count() as isize;
            move_vertical_doc(ws.active_session_mut(), layout, -count);
            clamp_normal_cursor_eol(ws.active_session_mut());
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
            let s = ws.active_session_mut();
            if let Some((block, row, col)) = s.table_at_cursor() {
                let (disp, _) = s.current_table_cell_display(&block, row, col);
                s.focus_table_cell_display_byte(&block, row, col, last_grapheme_col(&disp));
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                s.cursor.byte_col = last_grapheme_col(line);
                s.preferred_col = None;
                s.break_undo_group();
            }
        }
        KeyCode::Char('f') => {
            ws.vim.pending_find = Some(VimFind {
                forward: true,
                till: false,
            });
        }
        KeyCode::Char('t') => {
            ws.vim.pending_find = Some(VimFind {
                forward: true,
                till: true,
            });
        }
        KeyCode::Char('F') => {
            ws.vim.pending_find = Some(VimFind {
                forward: false,
                till: false,
            });
        }
        KeyCode::Char('T') => {
            ws.vim.pending_find = Some(VimFind {
                forward: false,
                till: true,
            });
        }
        KeyCode::Char('i') => {
            ws.vim.clear_pending();
            let inserted = if let Some(fb) = collapsed_fb {
                expand_drawer_to_body(ws.active_session_mut(), fb, true)
            } else {
                ws.active_session_mut().break_undo_group();
                ensure_cursor_off_drawer_fence(ws.active_session_mut(), false)
            };
            if inserted {
                ws.active_session_mut().undo.begin_compound_group();
                ws.toast = None;
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('I') => {
            ws.vim.clear_pending();
            let s = ws.active_session_mut();
            if let Some(fb) = collapsed_fb {
                if expand_drawer_to_body(s, fb, true) {
                    s.undo.begin_compound_group();
                    ws.toast = None;
                } else if fb.start_line != fb.end_line {
                    let parsed = s.parsed();
                    let line = editable_line_text(&parsed, s.cursor.line);
                    s.cursor.byte_col = first_non_blank_col(line);
                }
            } else if ensure_cursor_off_drawer_fence(s, false) {
                s.undo.begin_compound_group();
                ws.toast = None;
            } else if let Some((block, row, col)) = s.table_at_cursor() {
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
            if let Some(fb) = collapsed_fb {
                if expand_drawer_to_body(s, fb, true) {
                    s.undo.begin_compound_group();
                    ws.toast = None;
                } else if fb.start_line != fb.end_line {
                    let parsed = s.parsed();
                    let line = editable_line_text(&parsed, s.cursor.line);
                    if line.is_empty() {
                        s.cursor.byte_col = 0;
                    } else if s.cursor.byte_col < line.len() {
                        s.cursor.byte_col = next_grapheme_boundary(line, s.cursor.byte_col);
                    }
                }
            } else if ensure_cursor_off_drawer_fence(s, true) {
                s.undo.begin_compound_group();
                ws.toast = None;
            } else if in_table {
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
            let s = ws.active_session_mut();
            if let Some(fb) = collapsed_fb {
                if expand_drawer_to_body(s, fb, true) {
                    s.undo.begin_compound_group();
                    ws.toast = None;
                } else if fb.start_line != fb.end_line {
                    s.move_end();
                }
            } else if ensure_cursor_off_drawer_fence(s, true) {
                s.undo.begin_compound_group();
                ws.toast = None;
            } else {
                s.move_end();
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('o') => handle_open_line_key(ws, collapsed_fb, in_table, false),
        KeyCode::Char('O') => handle_open_line_key(ws, collapsed_fb, in_table, true),
        KeyCode::Enter => {
            ws.vim.clear_pending();
            if in_table {
                ws.active_session_mut().break_undo_group();
                ws.vim.mode = VimMode::Insert;
            } else if let Some(fb) = collapsed_fb {
                expand_drawer_to_body(ws.active_session_mut(), fb, false);
            }
        }
        KeyCode::Char('x') => {
            let count = ws.vim.take_total_count();
            if collapsed_fb.is_some() {
                return false;
            }
            let reg = if in_table {
                table_delete_graphemes(ws.active_session_mut(), count, false)
            } else {
                delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
            };
            if let Some(reg) = reg {
                store_register(ws, reg);
                clamp_normal_cursor_eol(ws.active_session_mut());
                ws.toast = None;
            }
        }
        KeyCode::Char('X') => {
            let count = ws.vim.take_total_count();
            if collapsed_fb.is_some() {
                return false;
            }
            let reg = if in_table {
                table_delete_graphemes(ws.active_session_mut(), count, true)
            } else {
                delete_graphemes_at_cursor(ws.active_session_mut(), count, true)
            };
            if let Some(reg) = reg {
                store_register(ws, reg);
                clamp_normal_cursor_eol(ws.active_session_mut());
                ws.toast = None;
            }
        }
        KeyCode::Char('s') => {
            let count = ws.vim.take_total_count();
            if let Some(fb) = collapsed_fb {
                if fb.start_line == fb.end_line {
                    expand_drawer_to_body(ws.active_session_mut(), fb, false);
                } else if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.toast = None;
                } else {
                    let before_rev = ws.active_session().doc.revision();
                    if let Some(reg) =
                        delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
                    {
                        store_register(ws, reg);
                        if ws.active_session().doc.revision() != before_rev {
                            ws.active_session_mut().undo.begin_compound_group();
                        }
                        ws.toast = None;
                    }
                }
                ws.vim.mode = VimMode::Insert;
            } else if ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
                ws.active_session_mut().undo.begin_compound_group();
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            } else {
                let before_rev = ws.active_session().doc.revision();
                let reg = if in_table {
                    table_delete_graphemes(ws.active_session_mut(), count, false)
                } else {
                    delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
                };
                if let Some(reg) = reg {
                    store_register(ws, reg);
                    if ws.active_session().doc.revision() != before_rev {
                        ws.active_session_mut().undo.begin_compound_group();
                    }
                    ws.toast = None;
                } else {
                    ws.active_session_mut().break_undo_group();
                }
                ws.vim.mode = VimMode::Insert;
            }
        }
        KeyCode::Char('S') => {
            let count = ws.vim.take_total_count();
            if let Some(fb) = collapsed_fb {
                if fb.start_line == fb.end_line {
                    expand_drawer_to_body(ws.active_session_mut(), fb, false);
                    ws.vim.mode = VimMode::Insert;
                } else if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.vim.mode = VimMode::Insert;
                    ws.toast = None;
                } else {
                    let cur_line = ws.active_session().cursor.line;
                    apply_line_operator(
                        ws,
                        VimOperator::Change,
                        cur_line + count.saturating_sub(1),
                    );
                }
            } else if ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
                ws.active_session_mut().undo.begin_compound_group();
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            } else if in_table {
                table_clear_cell(ws, true, true);
            } else {
                let cur_line = ws.active_session().cursor.line;
                apply_line_operator(ws, VimOperator::Change, cur_line + count.saturating_sub(1));
            }
        }
        KeyCode::Char('D') => {
            ws.vim.clear_pending();
            if collapsed_fb.is_some() {
                return false;
            }
            if in_table {
                table_apply_to_end(ws, VimOperator::Delete);
            } else {
                apply_to_line_end(ws, VimOperator::Delete);
            }
            clamp_normal_cursor_eol(ws.active_session_mut());
        }
        KeyCode::Char('C') => {
            ws.vim.clear_pending();
            if let Some(fb) = collapsed_fb {
                if fb.start_line == fb.end_line {
                    expand_drawer_to_body(ws.active_session_mut(), fb, false);
                    ws.vim.mode = VimMode::Insert;
                } else if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.vim.mode = VimMode::Insert;
                    ws.toast = None;
                } else {
                    apply_to_line_end(ws, VimOperator::Change);
                }
            } else if ensure_cursor_off_drawer_fence(ws.active_session_mut(), false) {
                ws.active_session_mut().undo.begin_compound_group();
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            } else if in_table {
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
        KeyCode::Char('r') => ws.vim.pending_replace = true,
        KeyCode::Char('J') => {
            let count = ws.vim.take_total_count();
            if collapsed_fb.is_none() && !in_table && join_lines(ws.active_session_mut(), count) {
                ws.toast = None;
            }
        }
        KeyCode::Char('p') => {
            let count = ws.vim.take_total_count();
            if let Some(reg) = ws.vim.register.clone() {
                let ok = if let Some(fb) = collapsed_fb {
                    paste_outside_collapsed_drawer(ws.active_session_mut(), fb, &reg, count, true)
                } else if in_table {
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
                let ok = if let Some(fb) = collapsed_fb {
                    paste_outside_collapsed_drawer(ws.active_session_mut(), fb, &reg, count, false)
                } else if in_table {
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
