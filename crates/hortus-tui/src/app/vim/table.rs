// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Cell-scoped Vim motions and edits protecting GFM pipe and delimiter rows.

use super::motions::{
    WordClass, first_non_blank_col, line_graphemes, motion_word_backward, motion_word_end,
    motion_word_forward, word_backward_in_line, word_end_in_line, word_forward_in_line,
};
use super::{VimMode, VimOperator, VimRegister, store_register, store_yank_register};
use crate::doc::session::DocSession;
use crate::doc::{
    SourcePos, next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary,
};
use crate::workspace::Workspace;
use crossterm::event::KeyCode;

fn first_word_end_in_line(line: &str) -> usize {
    let gs = line_graphemes(line);
    if let Some(mut i) = gs.iter().position(|(_, _, c)| *c != WordClass::Space) {
        let cls = gs[i].2;
        while i + 1 < gs.len() && gs[i + 1].2 == cls {
            i += 1;
        }
        gs[i].0
    } else {
        0
    }
}

fn last_word_start_in_line(line: &str) -> usize {
    let gs = line_graphemes(line);
    if gs.is_empty() {
        return 0;
    }
    let mut i = gs.len() - 1;
    while i > 0 && gs[i].2 == WordClass::Space {
        i -= 1;
    }
    let cls = gs[i].2;
    while i > 0 && gs[i - 1].2 == cls {
        i -= 1;
    }
    gs[i].0
}

pub(super) fn table_word_move(session: &mut DocSession, count: usize, mode: char) {
    for _ in 0..count.max(1) {
        let Some((block, row, col)) = session.table_at_cursor() else {
            let parsed = session.parsed();
            session.cursor = match mode {
                'w' => motion_word_forward(&parsed, session.cursor, 1, false),
                'b' => motion_word_backward(&parsed, session.cursor, 1),
                _ => motion_word_end(&parsed, session.cursor, 1),
            };
            session.active_table_cell = None;
            session.pending_table_space = None;
            session.preferred_col = None;
            session.break_undo_group();
            continue;
        };
        let (disp, disp_cur) = session.current_table_cell_display(&block, row, col);
        let next = match mode {
            'w' => word_forward_in_line(&disp, disp_cur, 1, false),
            'b' => word_backward_in_line(&disp, disp_cur, 1),
            _ => word_end_in_line(&disp, disp_cur, 1),
        };
        let at_edge = next == disp_cur
            || (matches!(mode, 'w' | 'e')
                && next > disp_cur
                && disp.get(next..).is_some_and(|s| s.trim().is_empty()));
        if !at_edge {
            session.focus_table_cell_display_byte(&block, row, col, next);
            continue;
        }
        if mode == 'b' {
            if col > 0 {
                let prev_disp = block.model.display_cell(row, col - 1);
                let byte = last_word_start_in_line(&prev_disp);
                session.focus_table_cell_display_byte(&block, row, col - 1, byte);
            } else if row > 0 {
                let nc = block.model.col_count().saturating_sub(1);
                let prev_disp = block.model.display_cell(row - 1, nc);
                let byte = last_word_start_in_line(&prev_disp);
                session.focus_table_cell_display_byte(&block, row - 1, nc, byte);
            } else {
                let parsed = session.parsed();
                let prev_line = (0..block.start_line)
                    .rev()
                    .find(|&l| !parsed.line_role(l).is_protected());
                if let Some(pl) = prev_line {
                    if let Some(pt) = parsed.table_at_line(pl) {
                        let pts = pt.start_line;
                        let pr = pt.model.row_count().saturating_sub(1);
                        let pc = pt.model.col_count().saturating_sub(1);
                        drop(parsed);
                        session.focus_table_cell(pts, pr, pc, false);
                    } else {
                        let col_b = last_word_start_in_line(parsed.line_str(pl));
                        drop(parsed);
                        session.active_table_cell = None;
                        session.pending_table_space = None;
                        session.preferred_col = None;
                        session.cursor = SourcePos {
                            line: pl,
                            byte_col: col_b,
                        };
                        session.break_undo_group();
                    }
                } else {
                    drop(parsed);
                    session.focus_table_cell_display_byte(&block, row, col, 0);
                    break;
                }
            }
        } else if col + 1 < block.model.col_count() {
            let next_disp = block.model.display_cell(row, col + 1);
            let byte = if mode == 'e' {
                first_word_end_in_line(&next_disp)
            } else {
                first_non_blank_col(&next_disp)
            };
            session.focus_table_cell_display_byte(&block, row, col + 1, byte);
        } else if row + 1 < block.model.row_count() {
            let next_disp = block.model.display_cell(row + 1, 0);
            let byte = if mode == 'e' {
                first_word_end_in_line(&next_disp)
            } else {
                first_non_blank_col(&next_disp)
            };
            session.focus_table_cell_display_byte(&block, row + 1, 0, byte);
        } else {
            let parsed = session.parsed();
            let next_line = ((block.end_line + 1)..parsed.line_starts.len())
                .find(|&l| !parsed.line_role(l).is_protected());
            if let Some(nl) = next_line {
                if let Some(nt) = parsed.table_at_line(nl) {
                    let nts = nt.start_line;
                    drop(parsed);
                    session.focus_table_cell(nts, 0, 0, false);
                } else {
                    let line_text = parsed.line_str(nl);
                    let col_b = if mode == 'e' {
                        first_word_end_in_line(line_text)
                    } else {
                        first_non_blank_col(line_text)
                    };
                    drop(parsed);
                    session.active_table_cell = None;
                    session.pending_table_space = None;
                    session.preferred_col = None;
                    session.cursor = SourcePos {
                        line: nl,
                        byte_col: col_b,
                    };
                    session.break_undo_group();
                }
            } else {
                drop(parsed);
                session.focus_table_cell_display_byte(&block, row, col, next);
                break;
            }
        }
    }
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

pub(super) fn table_clear_cell(ws: &mut Workspace, delete: bool, enter_insert: bool) {
    let Some((block, row, col)) = ws.active_session().table_at_cursor() else {
        return;
    };
    let (disp, _) = ws
        .active_session()
        .current_table_cell_display(&block, row, col);
    if !delete {
        ws.toast = None;
        store_yank_register(
            ws,
            VimRegister {
                text: disp,
                linewise: false,
            },
        );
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
    let reg = VimRegister {
        text: format!("{row_text}\n"),
        linewise: true,
    };
    if delete {
        store_register(ws, reg);
        ws.toast = None;
    } else {
        ws.toast = None;
        store_yank_register(ws, reg);
    }
    if delete && row > 0 {
        let _ = ws
            .active_session_mut()
            .mutate_active_table_model(|b, r, c| b.model.delete_row(r, c));
    } else if delete && crate::doc::edit_blocks::is_empty_single_row_table(&block) {
        let _ = super::edits::delete_line_span_atomic(
            ws.active_session_mut(),
            block.start_line,
            block.end_line,
            true,
            false,
        );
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
    true
}
