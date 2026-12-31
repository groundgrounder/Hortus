// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Cell-scoped Vim motions and edits protecting GFM pipe and delimiter rows.

use super::motions::{
    first_non_blank_col, word_backward_in_line, word_end_in_line, word_forward_in_line,
};
use super::{VimMode, VimOperator, VimRegister, store_register};
use crate::doc::session::DocSession;
use crate::doc::{
    SourcePos, next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary,
};
use crate::workspace::Workspace;
use crossterm::event::KeyCode;

pub(super) fn table_word_move(session: &mut DocSession, count: usize, mode: char) {
    let Some((block, row, col)) = session.table_at_cursor() else {
        return;
    };
    let (disp, disp_cur) = session.current_table_cell_display(&block, row, col);
    let next = match mode {
        'w' => word_forward_in_line(&disp, disp_cur, count, false),
        'b' => word_backward_in_line(&disp, disp_cur, count),
        _ => word_end_in_line(&disp, disp_cur, count),
    };
    session.focus_table_cell_display_byte(&block, row, col, next);
}

pub(super) fn table_first_non_blank(session: &mut DocSession) {
    let Some((block, row, col)) = session.table_at_cursor() else {
        return;
    };
    let (disp, _) = session.current_table_cell_display(&block, row, col);
    let target = first_non_blank_col(&disp);
    session.focus_table_cell_display_byte(&block, row, col, target);
}

pub(super) fn table_operate_cell_span(
    session: &mut DocSession,
    start_disp: usize,
    end_disp: usize,
    delete: bool,
) -> Option<VimRegister> {
    if !delete {
        let (block, row, col) = session.table_at_cursor()?;
        let (disp, _) = session.current_table_cell_display(&block, row, col);
        let lo = snap_to_grapheme_boundary(&disp, start_disp.min(end_disp));
        let hi = snap_to_grapheme_boundary(&disp, start_disp.max(end_disp));
        return (hi > lo).then(|| VimRegister {
            text: disp[lo..hi].to_owned(),
            linewise: false,
        });
    }
    session.mutate_table_cell_display(|disp, _| {
        let lo = snap_to_grapheme_boundary(disp, start_disp.min(end_disp));
        let hi = snap_to_grapheme_boundary(disp, start_disp.max(end_disp));
        if hi <= lo {
            return None;
        }
        let yanked = disp[lo..hi].to_owned();
        let mut next = disp.to_owned();
        next.replace_range(lo..hi, "");
        Some((
            next,
            lo,
            VimRegister {
                text: yanked,
                linewise: false,
            },
        ))
    })
}

pub(super) fn table_delete_graphemes(
    session: &mut DocSession,
    count: usize,
    backward: bool,
) -> Option<VimRegister> {
    session.mutate_table_cell_display(|disp, cur| {
        let (lo, hi) = if backward {
            let mut s = cur;
            for _ in 0..count.max(1) {
                if s == 0 {
                    break;
                }
                s = prev_grapheme_boundary(disp, s);
            }
            (s, cur)
        } else {
            let mut e = cur;
            for _ in 0..count.max(1) {
                if e >= disp.len() {
                    break;
                }
                e = next_grapheme_boundary(disp, e);
            }
            (cur, e)
        };
        if hi <= lo {
            return None;
        }
        let yanked = disp[lo..hi].to_owned();
        let mut next = disp.to_owned();
        next.replace_range(lo..hi, "");
        Some((
            next,
            lo,
            VimRegister {
                text: yanked,
                linewise: false,
            },
        ))
    })
}

pub(super) fn table_replace_grapheme(session: &mut DocSession, ch: char, count: usize) -> bool {
    session
        .mutate_table_cell_display(|disp, cur| {
            if cur >= disp.len() {
                return None;
            }
            let mut end = cur;
            let mut replaced = 0usize;
            for _ in 0..count.max(1) {
                if end >= disp.len() {
                    break;
                }
                end = next_grapheme_boundary(disp, end);
                replaced += 1;
            }
            let mut buf = [0u8; 4];
            let rep = ch.encode_utf8(&mut buf).repeat(replaced);
            let mut next = disp.to_owned();
            next.replace_range(cur..end, &rep);
            Some((next, cur, ()))
        })
        .is_some()
}

pub(super) fn table_apply_to_end(ws: &mut Workspace, op: VimOperator) {
    let Some((block, row, col)) = ws.active_session().table_at_cursor() else {
        return;
    };
    let (disp, cur) = ws
        .active_session()
        .current_table_cell_display(&block, row, col);
    let delete = op != VimOperator::Yank;
    let before_rev = ws.active_session().doc.revision();
    if let Some(reg) = table_operate_cell_span(ws.active_session_mut(), cur, disp.len(), delete) {
        store_register(ws, reg);
        ws.toast = None;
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

pub(super) fn table_clear_cell(ws: &mut Workspace, delete: bool, enter_insert: bool) {
    let Some((block, row, col)) = ws.active_session().table_at_cursor() else {
        return;
    };
    let (disp, _) = ws
        .active_session()
        .current_table_cell_display(&block, row, col);
    if !delete {
        store_register(
            ws,
            VimRegister {
                text: disp,
                linewise: false,
            },
        );
        ws.toast = None;
        return;
    }
    let before_rev = ws.active_session().doc.revision();
    if let Some(reg) = table_operate_cell_span(ws.active_session_mut(), 0, disp.len(), true) {
        store_register(ws, reg);
        ws.toast = None;
    }
    if enter_insert {
        if ws.active_session().doc.revision() != before_rev {
            ws.active_session_mut().undo.begin_compound_group();
        } else {
            ws.active_session_mut().break_undo_group();
        }
        ws.vim.mode = VimMode::Insert;
    }
}

pub(super) fn table_delete_or_yank_row(ws: &mut Workspace, delete: bool) {
    let Some((block, row, _col)) = ws.active_session().table_at_cursor() else {
        return;
    };
    let row_text = (0..block.model.col_count())
        .map(|c| block.model.display_cell(row, c))
        .collect::<Vec<_>>()
        .join("  ");
    store_register(
        ws,
        VimRegister {
            text: format!("{row_text}\n"),
            linewise: true,
        },
    );
    ws.toast = None;
    if delete && row > 0 {
        let _ = ws
            .active_session_mut()
            .mutate_active_table_model(|b, r, c| b.model.delete_row(r, c));
    }
}

pub(super) fn table_open_row(session: &mut DocSession, above: bool) -> bool {
    let Some((block, row, _col)) = session.table_at_cursor() else {
        return false;
    };
    if above && row == 0 {
        let parsed = session.parsed();
        let ins_byte = parsed.line_starts[block.start_line];
        return session.replace_doc_byte_range_atomic(
            ins_byte,
            ins_byte,
            "\n",
            SourcePos {
                line: block.start_line,
                byte_col: 0,
            },
        );
    }
    session.mutate_active_table_model(|b, r, c| {
        if above {
            b.model.insert_row_above(r, c).map(|(nr, _)| (nr, 0))
        } else {
            b.model.insert_row_below(r, c).map(|(nr, _)| (nr, 0))
        }
    })
}

pub(super) fn table_paste_register(
    session: &mut DocSession,
    reg: &VimRegister,
    count: usize,
    after: bool,
) -> bool {
    if reg.linewise {
        return false;
    }
    let payload = reg.text.repeat(count.max(1));
    session
        .mutate_table_cell_display(|disp, cur| {
            let ins_col = if after && cur < disp.len() {
                next_grapheme_boundary(disp, cur)
            } else {
                cur
            };
            let mut next = disp.to_owned();
            next.insert_str(ins_col, &payload);
            let next_cur = if payload.contains('\n') {
                ins_col
            } else {
                ins_col + prev_grapheme_boundary(&payload, payload.len())
            };
            Some((next, next_cur, ()))
        })
        .is_some()
}

pub(super) fn table_operator_motion(
    op: VimOperator,
    code: KeyCode,
    count: usize,
    ws: &mut Workspace,
) -> bool {
    let Some((block, row, col)) = ws.active_session().table_at_cursor() else {
        return false;
    };
    let (disp, cur) = ws
        .active_session()
        .current_table_cell_display(&block, row, col);
    let delete = op != VimOperator::Yank;
    let span = match code {
        KeyCode::Char('$') | KeyCode::End => (cur, disp.len()),
        KeyCode::Char('0') | KeyCode::Home => (0, cur),
        KeyCode::Char('^') => (first_non_blank_col(&disp), cur),
        KeyCode::Char('w') => {
            let end = if op == VimOperator::Change {
                let e = word_end_in_line(&disp, cur, count);
                if e < disp.len() {
                    next_grapheme_boundary(&disp, e)
                } else {
                    disp.len()
                }
            } else {
                word_forward_in_line(&disp, cur, count, true)
            };
            (cur, end)
        }
        KeyCode::Char('b') => (word_backward_in_line(&disp, cur, count), cur),
        KeyCode::Char('e') => {
            let e = word_end_in_line(&disp, cur, count);
            let end = if e < disp.len() {
                next_grapheme_boundary(&disp, e)
            } else {
                disp.len()
            };
            (cur, end)
        }
        KeyCode::Char('h') | KeyCode::Left => {
            let mut s = cur;
            for _ in 0..count.max(1) {
                if s == 0 {
                    break;
                }
                s = prev_grapheme_boundary(&disp, s);
            }
            (s, cur)
        }
        KeyCode::Char('l') | KeyCode::Right => {
            let mut e = cur;
            for _ in 0..count.max(1) {
                if e >= disp.len() {
                    break;
                }
                e = next_grapheme_boundary(&disp, e);
            }
            (cur, e)
        }
        KeyCode::Char('d') if op == VimOperator::Delete => {
            table_delete_or_yank_row(ws, true);
            return true;
        }
        KeyCode::Char('y') if op == VimOperator::Yank => {
            table_delete_or_yank_row(ws, false);
            return true;
        }
        KeyCode::Char('c') if op == VimOperator::Change => {
            table_clear_cell(ws, true, true);
            return true;
        }
        _ => return false,
    };
    let before_rev = ws.active_session().doc.revision();
    if let Some(reg) = table_operate_cell_span(ws.active_session_mut(), span.0, span.1, delete) {
        store_register(ws, reg);
        ws.toast = None;
    }
    if op == VimOperator::Change {
        if ws.active_session().doc.revision() != before_rev {
            ws.active_session_mut().undo.begin_compound_group();
        } else {
            ws.active_session_mut().break_undo_group();
        }
        ws.vim.mode = VimMode::Insert;
    }
    true
}
