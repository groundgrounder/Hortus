// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim Normal and Insert mode key dispatch.

use super::edits::{
    delete_graphemes_at_cursor, join_lines, open_line, paste_register, replace_grapheme_at_cursor,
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
    table_first_non_blank, table_open_row, table_paste_register, table_replace_grapheme,
    table_word_move,
};
use super::text_obj::{VimFind, last_grapheme_col};
use super::{
    VimMode, VimOperator, VimPrompt, VimPromptKind, is_escape_key, is_redo_key, jump_to_line_edit,
    repeat_search, store_register, target_editable_line,
};
use crate::app::doc_keys::{handle_document_key, move_vertical_doc};
use crate::doc::layout::{FoldableBlock, VisualLayout};
use crate::doc::session::DocSession;
use crate::doc::{Mode, SourcePos, WrapAffinity, next_grapheme_boundary, prev_grapheme_boundary};
use crate::ui::SingleLineInput;
use crate::workspace::Workspace;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn collapsed_foldable_at_cursor(
    session: &DocSession,
    layout: &VisualLayout,
) -> Option<FoldableBlock> {
    if session.mode != Mode::Edit {
        return None;
    }
    layout.foldables.iter().copied().find(|f| {
        f.collapsed && session.cursor.line >= f.start_line && session.cursor.line <= f.end_line
    })
}

fn expand_drawer_to_body(
    session: &mut DocSession,
    fb: FoldableBlock,
    insert_if_empty: bool,
) -> bool {
    session.expanded_drawer = Some(fb.id);
    session.collapsed_drawer = None;
    session.cursor_affinity = WrapAffinity::Downstream;
    session.preferred_col = None;
    session.active_table_cell = None;
    session.pending_table_space = None;
    session.free_scroll = false;
    session.break_undo_group();
    if fb.end_line > fb.start_line + 1 {
        if session.cursor.line <= fb.start_line || session.cursor.line >= fb.end_line {
            session.cursor = SourcePos {
                line: fb.start_line + 1,
                byte_col: 0,
            };
        }
        session.clamp_cursor();
        false
    } else if insert_if_empty {
        let parsed = session.parsed();
        let ins_byte = parsed.line_starts[fb.start_line] + parsed.line_str(fb.start_line).len();
        session.replace_doc_byte_range_atomic(
            ins_byte,
            ins_byte,
            "\n",
            SourcePos {
                line: fb.start_line + 1,
                byte_col: 0,
            },
        )
    } else {
        session.cursor = SourcePos {
            line: fb.start_line,
            byte_col: 0,
        };
        session.clamp_cursor();
        false
    }
}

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
            apply_find_motion_or_op(ws, ch, count, find, op);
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
            apply_word_object_op(ws, op, inner);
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

    if bad_mod {
        return false;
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
    let collapsed_fb = collapsed_foldable_at_cursor(ws.active_session(), layout);
    match key.code {
        KeyCode::Char('d') => {
            ws.vim.op_count = ws.vim.pending_count.take();
            ws.vim.pending_op = Some(VimOperator::Delete);
        }
        KeyCode::Char('c') => {
            if let Some(fb) = collapsed_fb {
                ws.vim.clear_pending();
                if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.vim.mode = VimMode::Insert;
                    ws.toast = None;
                } else {
                    ws.vim.op_count = ws.vim.pending_count.take();
                    ws.vim.pending_op = Some(VimOperator::Change);
                }
            } else {
                ws.vim.op_count = ws.vim.pending_count.take();
                ws.vim.pending_op = Some(VimOperator::Change);
            }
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
            if let Some(fb) = collapsed_fb {
                let inserted = expand_drawer_to_body(ws.active_session_mut(), fb, true);
                if inserted {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.toast = None;
                }
            } else {
                ws.active_session_mut().break_undo_group();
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
                } else {
                    let parsed = s.parsed();
                    let line = editable_line_text(&parsed, s.cursor.line);
                    s.cursor.byte_col = first_non_blank_col(line);
                }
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
                } else {
                    let parsed = s.parsed();
                    let line = editable_line_text(&parsed, s.cursor.line);
                    if line.is_empty() {
                        s.cursor.byte_col = 0;
                    } else if s.cursor.byte_col < line.len() {
                        s.cursor.byte_col = next_grapheme_boundary(line, s.cursor.byte_col);
                    }
                }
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
                } else {
                    s.move_end();
                }
            } else {
                s.move_end();
            }
            ws.vim.mode = VimMode::Insert;
        }
        KeyCode::Char('o') => {
            ws.vim.clear_pending();
            let ok = if let Some(fb) = collapsed_fb {
                let s = ws.active_session_mut();
                if fb.end_line <= fb.start_line + 1 {
                    expand_drawer_to_body(s, fb, true)
                } else {
                    s.expanded_drawer = Some(fb.id);
                    s.collapsed_drawer = None;
                    open_line(s, false)
                }
            } else if in_table {
                table_open_row(ws.active_session_mut(), false)
            } else {
                open_line(ws.active_session_mut(), false)
            };
            if ok {
                ws.active_session_mut().undo.begin_compound_group();
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            }
        }
        KeyCode::Char('O') => {
            ws.vim.clear_pending();
            let ok = if let Some(fb) = collapsed_fb {
                let s = ws.active_session_mut();
                if fb.end_line <= fb.start_line + 1 {
                    expand_drawer_to_body(s, fb, true)
                } else {
                    s.expanded_drawer = Some(fb.id);
                    s.collapsed_drawer = None;
                    open_line(s, true)
                }
            } else if in_table {
                table_open_row(ws.active_session_mut(), true)
            } else {
                open_line(ws.active_session_mut(), true)
            };
            if ok {
                ws.active_session_mut().undo.begin_compound_group();
                ws.vim.mode = VimMode::Insert;
                ws.toast = None;
            }
        }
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
            if let Some(fb) = collapsed_fb {
                if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.toast = None;
                } else if let Some(reg) =
                    delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
                {
                    store_register(ws, reg);
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.toast = None;
                }
                ws.vim.mode = VimMode::Insert;
            } else {
                let reg = if in_table {
                    table_delete_graphemes(ws.active_session_mut(), count, false)
                } else {
                    delete_graphemes_at_cursor(ws.active_session_mut(), count, false)
                };
                if let Some(reg) = reg {
                    store_register(ws, reg);
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.toast = None;
                }
                ws.vim.mode = VimMode::Insert;
            }
        }
        KeyCode::Char('S') => {
            let count = ws.vim.take_total_count();
            if let Some(fb) = collapsed_fb {
                if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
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
            } else if in_table {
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
            if let Some(fb) = collapsed_fb {
                if expand_drawer_to_body(ws.active_session_mut(), fb, true) {
                    ws.active_session_mut().undo.begin_compound_group();
                    ws.vim.mode = VimMode::Insert;
                    ws.toast = None;
                } else {
                    apply_to_line_end(ws, VimOperator::Change);
                }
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
