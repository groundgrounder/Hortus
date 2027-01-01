// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim Visual character and Visual line key dispatch.

use super::edits::{
    delete_line_span_atomic, operate_byte_range, operate_line_range, paste_register,
    visual_line_covers_complete_blocks, visual_selection_bytes,
};
use super::motions::{
    editable_line_text, first_non_blank_col, motion_word_backward, motion_word_end,
    motion_word_forward,
};
use super::table::{
    table_first_non_blank, table_operate_cell_span, table_paste_register, table_word_move,
};
use super::text_obj::{VimFind, find_char_in_line, last_grapheme_col, word_object_range};
use super::{
    VimMode, VimRegister, VisualSelection, is_escape_key, jump_to_line_edit, store_register,
    store_yank_register, target_editable_line,
};
use crate::app::doc_keys::move_vertical_doc;
use crate::doc::layout::VisualLayout;
use crate::doc::next_grapheme_boundary;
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
    if let Some(find) = ws.vim.pending_find.take() {
        let count = ws.vim.take_total_count();
        if let KeyCode::Char(ch) = key.code {
            let s = ws.active_session_mut();
            if let Some((block, row, col)) = s.table_at_cursor() {
                let (disp, cur) = s.current_table_cell_display(&block, row, col);
                if let Some((land, _, _)) = find_char_in_line(&disp, cur, ch, count, find) {
                    s.focus_table_cell_display_byte(&block, row, col, land);
                }
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                if let Some((land, _, _)) =
                    find_char_in_line(line, s.cursor.byte_col, ch, count, find)
                {
                    s.cursor.byte_col = land;
                    s.preferred_col = None;
                }
            }
        }
        return;
    }
    if let Some(inner) = ws.vim.pending_text_obj.take() {
        ws.vim.clear_pending();
        if key.code != KeyCode::Char('w') {
            ws.vim.mode = VimMode::Normal;
            ws.vim.visual_anchor = None;
            return;
        }
        if key.code == KeyCode::Char('w') {
            let next_anchor = {
                let s = ws.active_session_mut();
                if let Some((block, row, col)) = s.table_at_cursor() {
                    let (disp, cur) = s.current_table_cell_display(&block, row, col);
                    if let Some((lo, hi)) = word_object_range(&disp, cur, inner) {
                        s.focus_table_cell_display_byte(&block, row, col, lo);
                        let anchor = s.cursor;
                        let end_disp = last_grapheme_col(&disp[..hi]);
                        s.focus_table_cell_display_byte(&block, row, col, end_disp);
                        Some(anchor)
                    } else {
                        None
                    }
                } else {
                    let parsed = s.parsed();
                    let line = editable_line_text(&parsed, s.cursor.line);
                    if let Some((lo, hi)) = word_object_range(line, s.cursor.byte_col, inner) {
                        let line_idx = s.cursor.line;
                        let end_col = last_grapheme_col(&line[..hi]);
                        drop(parsed);
                        s.cursor.byte_col = end_col;
                        Some(crate::doc::SourcePos {
                            line: line_idx,
                            byte_col: lo,
                        })
                    } else {
                        None
                    }
                }
            };
            if let Some(anchor) = next_anchor {
                ws.vim.visual_anchor = Some(anchor);
                ws.vim.mode = VimMode::VisualChar;
            }
        }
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
            if in_table {
                for _ in 0..count {
                    s.move_right();
                }
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                let max_col = last_grapheme_col(line);
                for _ in 0..count {
                    if s.cursor.byte_col < max_col {
                        s.cursor.byte_col =
                            next_grapheme_boundary(line, s.cursor.byte_col).min(max_col);
                    }
                }
                s.preferred_col = None;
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
            let s = ws.active_session_mut();
            if let Some((block, row, col)) = s.table_at_cursor() {
                let (disp, _) = s.current_table_cell_display(&block, row, col);
                s.focus_table_cell_display_byte(&block, row, col, last_grapheme_col(&disp));
            } else {
                let parsed = s.parsed();
                let line = editable_line_text(&parsed, s.cursor.line);
                s.cursor.byte_col = last_grapheme_col(line);
                s.preferred_col = None;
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
        KeyCode::Char('i') => ws.vim.pending_text_obj = Some(true),
        KeyCode::Char('a') => ws.vim.pending_text_obj = Some(false),
        KeyCode::Char('d') | KeyCode::Char('x') => apply_visual_op(ws, layout, true, false, false),
        KeyCode::Char('D') => apply_visual_op(ws, layout, true, false, true),
        KeyCode::Char('c') => apply_visual_op(ws, layout, true, true, false),
        KeyCode::Char('C') | KeyCode::Char('S') => apply_visual_op(ws, layout, true, true, true),
        KeyCode::Char('y') => apply_visual_op(ws, layout, false, false, false),
        KeyCode::Char('Y') => apply_visual_op(ws, layout, false, false, true),
        KeyCode::Char('p') | KeyCode::Char('P') => apply_visual_paste(ws, layout),
        _ => ws.vim.clear_pending(),
    }
}

fn same_table_cell(
    parsed: &crate::doc::cache::ParsedDoc,
    sel: VisualSelection,
) -> Option<(usize, usize, usize, usize, usize)> {
    let VisualSelection::Char { start, end } = sel else {
        return None;
    };
    if start.line != end.line {
        return None;
    }
    let tbl = parsed.table_at_line(start.line)?;
    let row = if start.line <= tbl.start_line + 1 {
        0
    } else {
        (start.line - tbl.start_line - 1).min(tbl.model.row_count().saturating_sub(1))
    };
    let line = parsed.line_str(start.line);
    let col_s = hortus_document::table_model::column_at_byte(line, start.byte_col);
    let col_e = hortus_document::table_model::column_at_byte(line, end.byte_col);
    if col_s != col_e {
        return None;
    }
    let (cell_start, raw_cell) = hortus_document::table_model::source_cell_byte_span(line, col_s)?;
    let d_s = hortus_document::table_model::source_byte_to_display_byte(
        raw_cell,
        start
            .byte_col
            .saturating_sub(cell_start)
            .min(raw_cell.len()),
    );
    let disp = hortus_document::table_model::unescape_cell_for_display(raw_cell);
    let raw_e = end.byte_col.saturating_sub(cell_start).min(raw_cell.len());
    let d_e_raw = hortus_document::table_model::source_byte_to_display_byte(raw_cell, raw_e);
    let d_e = if d_e_raw < disp.len() {
        next_grapheme_boundary(&disp, d_e_raw)
    } else {
        disp.len()
    };
    Some((tbl.start_line, row, col_s, d_s, d_e))
}

fn expand_visual_line_for_collapsed(lo: usize, hi: usize, layout: &VisualLayout) -> (usize, usize) {
    let (mut s, mut e) = (lo, hi);
    for fb in &layout.foldables {
        if fb.collapsed && s <= fb.end_line && fb.start_line <= e {
            s = s.min(fb.start_line);
            e = e.max(fb.end_line);
        }
    }
    (s, e)
}

fn apply_visual_op(
    ws: &mut Workspace,
    layout: &VisualLayout,
    delete: bool,
    enter_insert: bool,
    force_linewise: bool,
) {
    let Some(sel) = ws.vim.visual_selection(ws.active_session().cursor) else {
        ws.vim.reset_to_normal();
        return;
    };
    let linewise_expanded = match sel {
        VisualSelection::Line {
            start_line,
            end_line,
        } => {
            let (lo, hi) = expand_visual_line_for_collapsed(
                start_line.min(end_line),
                start_line.max(end_line),
                layout,
            );
            let parsed = ws.active_session().parsed();
            visual_line_covers_complete_blocks(&parsed, lo, hi).then_some((lo, hi))
        }
        VisualSelection::Char { .. } => None,
    };
    if delete
        && linewise_expanded.is_none()
        && super::drawers::collapsed_foldable_at_cursor(ws.active_session(), layout).is_some()
    {
        ws.vim.reset_to_normal();
        return;
    }
    let before_rev = ws.active_session().doc.revision();
    let parsed = ws.active_session().parsed();
    let reg = if let Some((lo, hi)) = linewise_expanded {
        drop(parsed);
        delete_line_span_atomic(ws.active_session_mut(), lo, hi, delete, enter_insert)
    } else if !force_linewise && let Some((tbl_s, r, c, d_s, d_e)) = same_table_cell(&parsed, sel) {
        let s = ws.active_session_mut();
        s.active_table_cell = Some((tbl_s, r, c));
        table_operate_cell_span(s, d_s, d_e, delete)
    } else if force_linewise {
        let (s_line, e_line) = match sel {
            VisualSelection::Line {
                start_line,
                end_line,
            } => (start_line, end_line),
            VisualSelection::Char { start, end } => (start.line, end.line),
        };
        if !delete {
            let lo = s_line
                .min(e_line)
                .min(parsed.line_starts.len().saturating_sub(1));
            let hi = s_line
                .max(e_line)
                .min(parsed.line_starts.len().saturating_sub(1));
            let slice_start = parsed.line_starts[lo];
            let slice_end = parsed.line_starts[hi] + parsed.line_str(hi).len();
            Some(VimRegister {
                text: format!("{}\n", &parsed.text[slice_start..slice_end]),
                linewise: true,
            })
        } else {
            operate_line_range(ws.active_session_mut(), s_line, e_line, true, enter_insert)
        }
    } else {
        match visual_selection_bytes(&parsed, sel) {
            Some((s, e, true)) if !delete => {
                let lo = s.min(e).min(parsed.line_starts.len().saturating_sub(1));
                let hi = s.max(e).min(parsed.line_starts.len().saturating_sub(1));
                let slice_start = parsed.line_starts[lo];
                let slice_end = parsed.line_starts[hi] + parsed.line_str(hi).len();
                Some(VimRegister {
                    text: format!("{}\n", &parsed.text[slice_start..slice_end]),
                    linewise: true,
                })
            }
            Some((s, e, false)) if !delete => {
                let lo = s.min(parsed.text.len());
                let hi = e.min(parsed.text.len());
                (hi > lo).then(|| VimRegister {
                    text: parsed.text[lo..hi].to_owned(),
                    linewise: false,
                })
            }
            Some((s, e, true)) => {
                operate_line_range(ws.active_session_mut(), s, e, true, enter_insert)
            }
            Some((s, e, false)) => operate_byte_range(ws.active_session_mut(), s, e, true),
            None => None,
        }
    };
    let changed = reg.is_some() && ws.active_session().doc.revision() != before_rev;
    if let Some(reg) = reg {
        if delete {
            store_register(ws, reg);
            ws.toast = None;
        } else {
            ws.toast = None;
            store_yank_register(ws, reg);
        }
    }
    ws.vim.reset_to_normal();
    if enter_insert && changed {
        ws.active_session_mut().undo.begin_compound_group();
        ws.vim.mode = VimMode::Insert;
    }
}

fn apply_visual_paste(ws: &mut Workspace, layout: &VisualLayout) {
    let Some(new_reg) = ws.vim.register.clone() else {
        ws.vim.reset_to_normal();
        return;
    };
    let Some(sel) = ws.vim.visual_selection(ws.active_session().cursor) else {
        ws.vim.reset_to_normal();
        return;
    };
    let linewise_expanded = match sel {
        VisualSelection::Line {
            start_line,
            end_line,
        } => {
            let (lo, hi) = expand_visual_line_for_collapsed(
                start_line.min(end_line),
                start_line.max(end_line),
                layout,
            );
            let parsed = ws.active_session().parsed();
            visual_line_covers_complete_blocks(&parsed, lo, hi).then_some((lo, hi))
        }
        VisualSelection::Char { .. } => None,
    };
    if linewise_expanded.is_none()
        && super::drawers::collapsed_foldable_at_cursor(ws.active_session(), layout).is_some()
    {
        ws.vim.reset_to_normal();
        return;
    }
    let parsed = ws.active_session().parsed();
    if let Some((tbl_s, r, c, d_s, d_e)) = same_table_cell(&parsed, sel) {
        drop(parsed);
        let s = ws.active_session_mut();
        s.active_table_cell = Some((tbl_s, r, c));
        let before_rev = s.doc.revision();
        if let Some(old) = table_operate_cell_span(s, d_s, d_e, true) {
            if s.doc.revision() != before_rev {
                s.undo.begin_compound_group();
            }
            let _ = table_paste_register(s, &new_reg, 1, false);
            s.break_undo_group();
            store_register(ws, old);
            ws.toast = None;
        }
        ws.vim.reset_to_normal();
        return;
    }
    if let Some((lo, hi)) = linewise_expanded {
        if new_reg.linewise && !parsed.line_starts.is_empty() {
            let lo = lo.min(parsed.line_starts.len() - 1);
            let hi = hi.min(parsed.line_starts.len() - 1);
            let s_b = parsed.line_starts[lo];
            let e_b = parsed.line_starts[hi] + parsed.line_str(hi).len();
            let unit = new_reg.text.strip_suffix('\n').unwrap_or(&new_reg.text);
            let old = VimRegister {
                text: format!("{}\n", &parsed.text[s_b..e_b]),
                linewise: true,
            };
            drop(parsed);
            let s = ws.active_session_mut();
            if s.replace_doc_byte_range_atomic(
                s_b,
                e_b,
                unit,
                crate::doc::SourcePos {
                    line: lo,
                    byte_col: first_non_blank_col(unit),
                },
            ) {
                s.expanded_drawer = None;
                s.collapsed_drawer = None;
                s.sanitize_edit_cursor_landing();
                s.sync_expanded_drawer_for_cursor();
                store_register(ws, old);
                ws.toast = None;
            }
            ws.vim.reset_to_normal();
            return;
        }
        drop(parsed);
        let before_rev = ws.active_session().doc.revision();
        if let Some(old) = delete_line_span_atomic(ws.active_session_mut(), lo, hi, true, true) {
            if ws.active_session().doc.revision() != before_rev {
                ws.active_session_mut().undo.begin_compound_group();
            }
            let _ = paste_register(ws.active_session_mut(), &new_reg, 1, false);
            ws.active_session_mut().break_undo_group();
            store_register(ws, old);
            ws.toast = None;
        }
        ws.vim.reset_to_normal();
        return;
    }
    match visual_selection_bytes(&parsed, sel) {
        Some((s, e, true)) => {
            if new_reg.linewise
                && !parsed.line_starts.is_empty()
                && (s.min(e)..=s.max(e).min(parsed.line_starts.len() - 1)).all(|l| {
                    !parsed.line_role(l).is_protected() && parsed.table_at_line(l).is_none()
                })
            {
                let lo = s.min(e).min(parsed.line_starts.len() - 1);
                let hi = s.max(e).min(parsed.line_starts.len() - 1);
                let s_b = parsed.line_starts[lo];
                let e_b = parsed.line_starts[hi] + parsed.line_str(hi).len();
                let unit = new_reg.text.strip_suffix('\n').unwrap_or(&new_reg.text);
                let old = VimRegister {
                    text: format!("{}\n", &parsed.text[s_b..e_b]),
                    linewise: true,
                };
                drop(parsed);
                if ws.active_session_mut().replace_doc_byte_range_atomic(
                    s_b,
                    e_b,
                    unit,
                    crate::doc::SourcePos {
                        line: lo,
                        byte_col: first_non_blank_col(unit),
                    },
                ) {
                    store_register(ws, old);
                    ws.toast = None;
                }
            } else {
                drop(parsed);
                let before_rev = ws.active_session().doc.revision();
                if let Some(old) = operate_line_range(ws.active_session_mut(), s, e, true, true) {
                    if ws.active_session().doc.revision() != before_rev {
                        ws.active_session_mut().undo.begin_compound_group();
                    }
                    let _ = paste_register(ws.active_session_mut(), &new_reg, 1, false);
                    ws.active_session_mut().break_undo_group();
                    store_register(ws, old);
                    ws.toast = None;
                }
            }
        }
        Some((s, e, false)) => {
            let s_clamped = s.min(parsed.text.len());
            let e_clamped = e.min(parsed.text.len());
            let s_pos = parsed.byte_to_pos(s_clamped);
            let e_pos = parsed.byte_to_pos(e_clamped.saturating_sub(1).max(s_clamped));
            let guarded = (s_pos.line..=e_pos.line)
                .any(|l| parsed.line_role(l).is_protected() || parsed.table_at_line(l).is_some());
            if !guarded && !new_reg.linewise && e_clamped > s_clamped {
                let old = VimRegister {
                    text: parsed.text[s_clamped..e_clamped].to_owned(),
                    linewise: false,
                };
                let next_cur = if new_reg.text.contains('\n') {
                    s_pos
                } else {
                    let end_off = s_clamped
                        + crate::doc::prev_grapheme_boundary(&new_reg.text, new_reg.text.len());
                    let off = if new_reg.text.is_empty() {
                        s_clamped
                    } else {
                        end_off
                    };
                    let mut pos = s_pos;
                    if !new_reg.text.is_empty() {
                        let line_delta = off.saturating_sub(s_clamped);
                        pos.byte_col = s_pos.byte_col + line_delta;
                    }
                    pos
                };
                drop(parsed);
                if ws.active_session_mut().replace_doc_byte_range_atomic(
                    s_clamped,
                    e_clamped,
                    &new_reg.text,
                    next_cur,
                ) {
                    store_register(ws, old);
                    ws.toast = None;
                }
            } else {
                drop(parsed);
                let before_rev = ws.active_session().doc.revision();
                if let Some(old) = operate_byte_range(ws.active_session_mut(), s, e, true) {
                    if ws.active_session().doc.revision() != before_rev {
                        ws.active_session_mut().undo.begin_compound_group();
                    }
                    let _ = paste_register(ws.active_session_mut(), &new_reg, 1, false);
                    ws.active_session_mut().break_undo_group();
                    store_register(ws, old);
                    ws.toast = None;
                }
            }
        }
        None => {}
    }
    ws.vim.reset_to_normal();
}
