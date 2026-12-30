// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim Visual character and Visual line key dispatch.

use super::edits::{
    operate_byte_range, operate_line_range, paste_register, visual_selection_bytes,
};
use super::motions::{
    editable_line_text, first_non_blank_col, motion_word_backward, motion_word_end,
    motion_word_forward,
};
use super::table::{table_first_non_blank, table_word_move};
use super::{
    VimMode, VisualSelection, is_escape_key, jump_to_line_edit, store_register,
    target_editable_line,
};
use crate::app::doc_keys::move_vertical_doc;
use crate::doc::layout::VisualLayout;
use crate::workspace::Workspace;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub(super) fn handle_visual_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    viewport_rows: usize,
) {
    if is_escape_key(key) {
        ws.vim.reset_to_normal();
        return;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl {
        match key.code {
            KeyCode::Char('d') => {
                let step = (viewport_rows / 2).max(1) as isize;
                move_vertical_doc(ws.active_session_mut(), layout, step);
                ws.vim.clear_pending();
            }
            KeyCode::Char('u') => {
                let step = (viewport_rows / 2).max(1) as isize;
                move_vertical_doc(ws.active_session_mut(), layout, -step);
                ws.vim.clear_pending();
            }
            _ => {}
        }
        return;
    }
    if key.modifiers.intersects(
        KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META,
    ) {
        return;
    }
    if ws.vim.pending_g {
        ws.vim.pending_g = false;
        match key.code {
            KeyCode::Char('g') => {
                let count = ws.vim.take_raw_count();
                let target = target_editable_line(ws.active_session(), count, true);
                jump_to_line_edit(ws.active_session_mut(), target);
            }
            KeyCode::Char('j') => {
                let count = ws.vim.take_total_count() as isize;
                move_vertical_doc(ws.active_session_mut(), layout, count);
            }
            KeyCode::Char('k') => {
                let count = ws.vim.take_total_count() as isize;
                move_vertical_doc(ws.active_session_mut(), layout, -count);
            }
            _ => ws.vim.clear_pending(),
        }
        return;
    }
    if let KeyCode::Char(d @ '1'..='9') = key.code {
        ws.vim.push_digit((d as u8 - b'0') as usize);
        return;
    }
    if key.code == KeyCode::Char('0') && ws.vim.pending_count.is_some() {
        ws.vim.push_digit(0);
        return;
    }
    let in_table = ws.active_session().table_at_cursor().is_some();
    match key.code {
        KeyCode::Char('g') => ws.vim.pending_g = true,
        KeyCode::Char('G') => {
            let count = ws.vim.take_raw_count();
            let target = target_editable_line(ws.active_session(), count, false);
            jump_to_line_edit(ws.active_session_mut(), target);
        }
        KeyCode::Char('v') if ws.vim.mode == VimMode::VisualChar => ws.vim.reset_to_normal(),
        KeyCode::Char('V') if ws.vim.mode == VimMode::VisualLine => ws.vim.reset_to_normal(),
        KeyCode::Char('v') => {
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::VisualChar;
        }
        KeyCode::Char('V') => {
            ws.vim.clear_pending();
            ws.vim.mode = VimMode::VisualLine;
        }
        KeyCode::Char('h') | KeyCode::Left => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            for _ in 0..count {
                s.move_left();
            }
        }
        KeyCode::Char('l') | KeyCode::Right => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            for _ in 0..count {
                s.move_right();
            }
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
            }
        }
        KeyCode::Char('$') | KeyCode::End => {
            ws.vim.clear_pending();
            ws.active_session_mut().move_end();
        }
        KeyCode::Char('d') | KeyCode::Char('x') => apply_visual_op(ws, true, false, false),
        KeyCode::Char('D') => apply_visual_op(ws, true, false, true),
        KeyCode::Char('c') => apply_visual_op(ws, true, true, false),
        KeyCode::Char('C') | KeyCode::Char('S') => apply_visual_op(ws, true, true, true),
        KeyCode::Char('y') => apply_visual_op(ws, false, false, false),
        KeyCode::Char('Y') => apply_visual_op(ws, false, false, true),
        KeyCode::Char('p') => apply_visual_paste(ws),
        _ => ws.vim.clear_pending(),
    }
}

fn apply_visual_op(ws: &mut Workspace, delete: bool, enter_insert: bool, force_linewise: bool) {
    let Some(sel) = ws.vim.visual_selection(ws.active_session().cursor) else {
        ws.vim.reset_to_normal();
        return;
    };
    let parsed = ws.active_session().parsed();
    let reg = if force_linewise {
        let (s_line, e_line) = match sel {
            VisualSelection::Line {
                start_line,
                end_line,
            } => (start_line, end_line),
            VisualSelection::Char { start, end } => (start.line, end.line),
        };
        operate_line_range(
            ws.active_session_mut(),
            s_line,
            e_line,
            delete,
            enter_insert,
        )
    } else {
        match visual_selection_bytes(&parsed, sel) {
            Some((s, e, true)) => {
                operate_line_range(ws.active_session_mut(), s, e, delete, enter_insert)
            }
            Some((s, e, false)) => operate_byte_range(ws.active_session_mut(), s, e, delete),
            None => None,
        }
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

fn apply_visual_paste(ws: &mut Workspace) {
    let Some(new_reg) = ws.vim.register.clone() else {
        ws.vim.reset_to_normal();
        return;
    };
    let Some(sel) = ws.vim.visual_selection(ws.active_session().cursor) else {
        ws.vim.reset_to_normal();
        return;
    };
    let parsed = ws.active_session().parsed();
    let deleted = match visual_selection_bytes(&parsed, sel) {
        Some((s, e, true)) => operate_line_range(ws.active_session_mut(), s, e, true, true),
        Some((s, e, false)) => operate_byte_range(ws.active_session_mut(), s, e, true),
        None => None,
    };
    if let Some(old) = deleted {
        let _ = paste_register(ws.active_session_mut(), &new_reg, 1, false);
        store_register(ws, old);
        ws.toast = None;
    }
    ws.vim.reset_to_normal();
}
