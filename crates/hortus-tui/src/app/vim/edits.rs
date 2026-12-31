// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Fence-safe Vim line/char editing, register paste, and visual byte span helpers.

use super::motions::first_non_blank_col;
use super::{VimRegister, VisualSelection};
use crate::doc::cache::{LineRole, ParsedDoc};
use crate::doc::session::DocSession;
use crate::doc::{
    SourcePos, next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary,
};

fn is_vim_guarded_line(parsed: &ParsedDoc, line: usize) -> bool {
    parsed.line_role(line).is_protected() || parsed.table_at_line(line).is_some()
}

pub(super) fn is_empty_code_body(session: &DocSession) -> bool {
    matches!(
        session.parsed().line_role(session.cursor.line),
        LineRole::CodeBody { is_empty: true, .. }
    )
}

pub(super) fn empty_block_shell_at_line(parsed: &ParsedDoc, line: usize) -> Option<(usize, usize)> {
    if let LineRole::CodeBody {
        block_start,
        block_end,
        is_empty: true,
    } = parsed.line_role(line)
    {
        return Some((block_start, block_end));
    }
    if let Some(range) = crate::doc::edit_blocks::empty_drawer_shell_range(parsed, line) {
        return Some(range);
    }
    parsed
        .table_at_line(line)
        .filter(|t| crate::doc::edit_blocks::is_empty_single_row_table(t))
        .map(|t| (t.start_line, t.end_line))
}

pub(super) fn visual_line_covers_complete_blocks(parsed: &ParsedDoc, lo: usize, hi: usize) -> bool {
    let mut has_block = false;
    let mut check_block = |s: usize, e: usize| -> bool {
        if lo <= e && s <= hi {
            has_block = true;
            lo <= s && e <= hi
        } else {
            true
        }
    };
    if let Some(fm_end) = parsed.scanned.frontmatter_end
        && !check_block(0, fm_end)
    {
        return false;
    }
    for d in &parsed.scanned.diagrams {
        if !check_block(d.start_line, d.end_line) {
            return false;
        }
    }
    for m in &parsed.scanned.display_math {
        if !check_block(m.start_line, m.end_line) {
            return false;
        }
    }
    for c in &parsed.scanned.code_blocks {
        if !check_block(c.start_line, c.end_line) {
            return false;
        }
    }
    for t in &parsed.tables {
        if !check_block(t.start_line, t.end_line) {
            return false;
        }
    }
    has_block
}

/// Atomically deletes/yanks/changes an arbitrary inclusive line range `[raw_start..=raw_end]`.
/// Callers must verify that the range either represents a complete block/shell or safe lines.
pub(super) fn delete_line_span_atomic(
    session: &mut DocSession,
    raw_start: usize,
    raw_end: usize,
    delete: bool,
    clear_for_change: bool,
) -> Option<VimRegister> {
    let parsed = session.parsed();
    let line_count = parsed.line_starts.len();
    if line_count == 0 {
        return None;
    }
    let lo = raw_start.min(raw_end).min(line_count - 1);
    let hi = raw_start.max(raw_end).min(line_count - 1);
    let starts = &parsed.line_starts;
    let slice_start = starts[lo];
    let slice_end = starts[hi] + parsed.line_str(hi).len();
    let reg = VimRegister {
        text: format!("{}\n", &parsed.text[slice_start..slice_end]),
        linewise: true,
    };
    if !delete {
        return Some(reg);
    }
    let (del_s, del_e, next_cursor) = if clear_for_change || (lo == 0 && hi + 1 == line_count) {
        (
            slice_start,
            slice_end,
            SourcePos {
                line: lo,
                byte_col: 0,
            },
        )
    } else if hi + 1 < line_count {
        let next_col = if is_vim_guarded_line(&parsed, hi + 1) {
            0
        } else {
            first_non_blank_col(parsed.line_str(hi + 1))
        };
        (
            slice_start,
            starts[hi + 1],
            SourcePos {
                line: lo,
                byte_col: next_col,
            },
        )
    } else {
        let prev_line = lo - 1;
        let prev_str = parsed.line_str(prev_line);
        let next_col = if is_vim_guarded_line(&parsed, prev_line) {
            0
        } else {
            first_non_blank_col(prev_str)
        };
        (
            starts[prev_line] + prev_str.len(),
            slice_end,
            SourcePos {
                line: prev_line,
                byte_col: next_col,
            },
        )
    };
    drop(parsed);
    session.replace_doc_byte_range_atomic(del_s, del_e, "", next_cursor);
    session.expanded_drawer = None;
    session.collapsed_drawer = None;
    session.sanitize_edit_cursor_landing();
    session.sync_expanded_drawer_for_cursor();
    Some(reg)
}

/// Inserts a blank line strictly inside hidden code/drawer fences when executing `o` or `O`.
pub(super) fn open_line(session: &mut DocSession, above: bool) -> bool {
    let parsed = session.parsed();
    let line_count = parsed.line_starts.len();
    let line = session.cursor.line.min(line_count.saturating_sub(1));
    if parsed.table_at_line(line).is_some() {
        return false;
    }
    let starts = &parsed.line_starts;
    let role = parsed.line_role(line);
    let (insert_byte, next_line) = match role {
        LineRole::CodeBody {
            block_end,
            is_empty: true,
            ..
        } => (starts[block_end], block_end),
        LineRole::HiddenCodeFence {
            block_start,
            block_end,
        }
        | LineRole::DrawerFence {
            block_start,
            block_end,
        } => {
            if line == block_start {
                (
                    starts[block_start] + parsed.line_str(block_start).len(),
                    block_start + 1,
                )
            } else {
                (starts[block_end], block_end)
            }
        }
        LineRole::Editable
        | LineRole::CodeBody { .. }
        | LineRole::DrawerBody { .. }
        | LineRole::SingleLineMath { .. } => {
            if above {
                (starts[line], line)
            } else {
                (starts[line] + parsed.line_str(line).len(), line + 1)
            }
        }
    };
    session.replace_doc_byte_range_atomic(
        insert_byte,
        insert_byte,
        "\n",
        SourcePos {
            line: next_line,
            byte_col: 0,
        },
    )
}

/// Joins up to `count` editable lines without crossing hidden code or drawer fences.
pub(super) fn join_lines(session: &mut DocSession, count: usize) -> bool {
    let parsed = session.parsed();
    let line_count = parsed.line_starts.len();
    let start_line = session.cursor.line.min(line_count.saturating_sub(1));
    if is_vim_guarded_line(&parsed, start_line) {
        return false;
    }
    let joins = count.max(1);
    let mut end_line = start_line;
    for _ in 0..joins {
        let next = end_line + 1;
        if next >= line_count || is_vim_guarded_line(&parsed, next) {
            break;
        }
        end_line = next;
    }
    if end_line == start_line {
        return false;
    }
    let mut joined = parsed.line_str(start_line).to_owned();
    let mut last_join_col = joined.len();
    for line_idx in (start_line + 1)..=end_line {
        let trimmed = parsed.line_str(line_idx).trim_start();
        if !trimmed.is_empty() {
            if !joined.is_empty() && !joined.ends_with([' ', '\t']) {
                last_join_col = joined.len();
                joined.push(' ');
            } else {
                last_join_col = joined.len();
            }
            joined.push_str(trimmed);
        }
    }
    let start_b = parsed.line_starts[start_line];
    let end_b = parsed.line_starts[end_line] + parsed.line_str(end_line).len();
    session.replace_doc_byte_range_atomic(
        start_b,
        end_b,
        &joined,
        SourcePos {
            line: start_line,
            byte_col: last_join_col,
        },
    )
}

/// Deletes/yanks/changes a contiguous safe range of whole lines without deleting fence lines.
pub(super) fn operate_line_range(
    session: &mut DocSession,
    raw_start: usize,
    raw_end: usize,
    delete: bool,
    clear_for_change: bool,
) -> Option<VimRegister> {
    let parsed = session.parsed();
    let line_count = parsed.line_starts.len();
    if line_count == 0 {
        return None;
    }
    let lo = raw_start.min(raw_end).min(line_count - 1);
    let hi = raw_start.max(raw_end).min(line_count - 1);
    let anchor = session.cursor.line.clamp(lo, hi);
    if is_vim_guarded_line(&parsed, anchor) {
        return None;
    }
    let mut safe_lo = anchor;
    while safe_lo > lo && !is_vim_guarded_line(&parsed, safe_lo - 1) {
        safe_lo -= 1;
    }
    let mut safe_hi = anchor;
    while safe_hi < hi && !is_vim_guarded_line(&parsed, safe_hi + 1) {
        safe_hi += 1;
    }

    let starts = &parsed.line_starts;
    let slice_start = starts[safe_lo];
    let slice_end = starts[safe_hi] + parsed.line_str(safe_hi).len();
    let yanked = format!("{}\n", &parsed.text[slice_start..slice_end]);
    let reg = VimRegister {
        text: yanked,
        linewise: true,
    };
    if !delete {
        return Some(reg);
    }

    let role_lo = parsed.line_role(safe_lo);
    let role_hi = parsed.line_role(safe_hi);
    let sole_block_body = match (role_lo, role_hi) {
        (
            LineRole::CodeBody {
                block_start,
                block_end,
                ..
            },
            LineRole::CodeBody { .. },
        )
        | (
            LineRole::DrawerBody {
                block_start,
                block_end,
            },
            LineRole::DrawerBody { .. },
        ) => safe_lo == block_start + 1 && safe_hi + 1 == block_end,
        _ => false,
    };

    if clear_for_change || sole_block_body || (safe_lo == 0 && safe_hi + 1 == line_count) {
        session.replace_doc_byte_range_atomic(
            slice_start,
            slice_end,
            "",
            SourcePos {
                line: safe_lo,
                byte_col: 0,
            },
        );
        return Some(reg);
    }

    if safe_hi + 1 < line_count {
        let e_byte = starts[safe_hi + 1];
        let next_col = if is_vim_guarded_line(&parsed, safe_hi + 1) {
            0
        } else {
            first_non_blank_col(parsed.line_str(safe_hi + 1))
        };
        session.replace_doc_byte_range_atomic(
            slice_start,
            e_byte,
            "",
            SourcePos {
                line: safe_lo,
                byte_col: next_col,
            },
        );
    } else if safe_lo > 0 && !is_vim_guarded_line(&parsed, safe_lo - 1) {
        let prev_line = safe_lo - 1;
        let prev_str = parsed.line_str(prev_line);
        let s_byte = starts[prev_line] + prev_str.len();
        let next_col = first_non_blank_col(prev_str);
        session.replace_doc_byte_range_atomic(
            s_byte,
            slice_end,
            "",
            SourcePos {
                line: prev_line,
                byte_col: next_col,
            },
        );
    } else {
        session.replace_doc_byte_range_atomic(
            slice_start,
            slice_end,
            "",
            SourcePos {
                line: safe_lo,
                byte_col: 0,
            },
        );
    }
    Some(reg)
}

/// Deletes/yanks/changes a charwise `[start_byte..end_byte)` span, refusing spans touching fences.
pub(super) fn operate_byte_range(
    session: &mut DocSession,
    start_byte: usize,
    end_byte: usize,
    delete: bool,
) -> Option<VimRegister> {
    if start_byte >= end_byte {
        return None;
    }
    let parsed = session.parsed();
    let text = parsed.text.as_ref();
    let s = start_byte.min(text.len());
    let e = end_byte.min(text.len());
    let s_pos = parsed.byte_to_pos(s);
    let e_pos = parsed.byte_to_pos(e.saturating_sub(1).max(s));
    for line in s_pos.line..=e_pos.line {
        if is_vim_guarded_line(&parsed, line) {
            return None;
        }
    }
    let reg = VimRegister {
        text: text[s..e].to_owned(),
        linewise: false,
    };
    if delete {
        session.replace_doc_byte_range_atomic(s, e, "", s_pos);
    }
    Some(reg)
}

pub(super) fn delete_graphemes_at_cursor(
    session: &mut DocSession,
    count: usize,
    backward: bool,
) -> Option<VimRegister> {
    let parsed = session.parsed();
    let line = session
        .cursor
        .line
        .min(parsed.line_starts.len().saturating_sub(1));
    if is_vim_guarded_line(&parsed, line) {
        return None;
    }
    let line_text = parsed.line_str(line);
    let col = snap_to_grapheme_boundary(line_text, session.cursor.byte_col);
    let (s_col, e_col) = if backward {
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
    if s_col >= e_col {
        return None;
    }
    let line_start = parsed.line_starts[line];
    operate_byte_range(session, line_start + s_col, line_start + e_col, true)
}

pub(super) fn replace_grapheme_at_cursor(session: &mut DocSession, ch: char, count: usize) -> bool {
    let parsed = session.parsed();
    let line = session
        .cursor
        .line
        .min(parsed.line_starts.len().saturating_sub(1));
    if is_vim_guarded_line(&parsed, line) {
        return false;
    }
    let line_text = parsed.line_str(line);
    let col = snap_to_grapheme_boundary(line_text, session.cursor.byte_col);
    if col >= line_text.len() {
        return false;
    }
    let mut end_col = col;
    let mut replaced = 0usize;
    for _ in 0..count.max(1) {
        if end_col >= line_text.len() {
            break;
        }
        end_col = next_grapheme_boundary(line_text, end_col);
        replaced += 1;
    }
    let mut buf = [0u8; 4];
    let rep = ch.encode_utf8(&mut buf).repeat(replaced);
    let line_start = parsed.line_starts[line];
    session.replace_doc_byte_range_atomic(
        line_start + col,
        line_start + end_col,
        &rep,
        SourcePos {
            line,
            byte_col: col,
        },
    )
}

/// Pastes `reg` `count` times after (`after == true`) or before cursor without splitting fences.
pub(super) fn paste_register(
    session: &mut DocSession,
    reg: &VimRegister,
    count: usize,
    after: bool,
) -> bool {
    let reps = count.max(1);
    let parsed = session.parsed();
    let starts = &parsed.line_starts;
    let cur_line = session.cursor.line.min(starts.len().saturating_sub(1));
    if parsed.table_at_line(cur_line).is_some() {
        return false;
    }
    let role = parsed.line_role(cur_line);

    if reg.linewise {
        let unit = reg.text.strip_suffix('\n').unwrap_or(&reg.text);
        let payload = std::iter::repeat_n(unit, reps)
            .collect::<Vec<_>>()
            .join("\n");
        let first_line_col = first_non_blank_col(unit);
        if let Some(cblock) = match role {
            LineRole::CodeBody { block_start, .. }
            | LineRole::HiddenCodeFence { block_start, .. } => parsed
                .scanned
                .code_blocks
                .iter()
                .find(|c| c.start_line == block_start && c.has_closing_fence),
            _ => None,
        } {
            let raw = parsed.lines()[cblock.start_line..=cblock.end_line].join("\n");
            if let Some(mut model) = hortus_document::code_syntax::FencedCodeModel::parse(&raw) {
                let mut body_lines: Vec<String> =
                    if model.body().is_empty() && model.had_zero_body_lines() {
                        Vec::new()
                    } else {
                        model.body().split('\n').map(str::to_owned).collect()
                    };
                let insert_at = if body_lines.is_empty() || cur_line == cblock.start_line {
                    0
                } else if cur_line >= cblock.end_line {
                    body_lines.len()
                } else {
                    let body_idx = cur_line - cblock.start_line - 1;
                    if after {
                        (body_idx + 1).min(body_lines.len())
                    } else {
                        body_idx.min(body_lines.len())
                    }
                };
                let pasted_lines: Vec<String> = payload.split('\n').map(str::to_owned).collect();
                let target_line = cblock.start_line + 1 + insert_at;
                body_lines.splice(insert_at..insert_at, pasted_lines);
                let new_body = body_lines.join("\n");
                let start_b = starts[cblock.start_line];
                let end_b = starts[cblock.end_line] + parsed.line_str(cblock.end_line).len();
                let target_col =
                    model.quote_prefix().len() + model.body_indent().len() + first_line_col;
                model.set_body(&new_body);
                let serialized = model.serialize();
                return session.replace_doc_byte_range_atomic(
                    start_b,
                    end_b,
                    &serialized,
                    SourcePos {
                        line: target_line,
                        byte_col: target_col,
                    },
                );
            }
        }
        let (ins_byte, ins_text, next_line) = match role {
            LineRole::CodeBody {
                block_end,
                is_empty: true,
                ..
            } => (starts[block_end], format!("{payload}\n"), block_end),
            LineRole::HiddenCodeFence {
                block_start,
                block_end,
            }
            | LineRole::DrawerFence {
                block_start,
                block_end,
            } => {
                if cur_line == block_start {
                    (
                        starts[block_start] + parsed.line_str(block_start).len(),
                        format!("\n{payload}"),
                        block_start + 1,
                    )
                } else {
                    (starts[block_end], format!("{payload}\n"), block_end)
                }
            }
            _ => {
                if after {
                    (
                        starts[cur_line] + parsed.line_str(cur_line).len(),
                        format!("\n{payload}"),
                        cur_line + 1,
                    )
                } else {
                    (starts[cur_line], format!("{payload}\n"), cur_line)
                }
            }
        };
        return session.replace_doc_byte_range_atomic(
            ins_byte,
            ins_byte,
            &ins_text,
            SourcePos {
                line: next_line,
                byte_col: first_line_col,
            },
        );
    }

    if role.is_fence() {
        return false;
    }
    if matches!(role, LineRole::CodeBody { is_empty: true, .. }) {
        let payload = reg.text.repeat(reps);
        let ins_byte = starts[cur_line];
        return session.replace_doc_byte_range_atomic(
            ins_byte,
            ins_byte,
            &format!("{payload}\n"),
            SourcePos {
                line: cur_line,
                byte_col: prev_grapheme_boundary(&payload, payload.len()),
            },
        );
    }
    let line_text = parsed.line_str(cur_line);
    let col = snap_to_grapheme_boundary(line_text, session.cursor.byte_col);
    let ins_col = if after && col < line_text.len() {
        next_grapheme_boundary(line_text, col)
    } else {
        col
    };
    let payload = reg.text.repeat(reps);
    let ins_byte = starts[cur_line] + ins_col;
    let updated_cursor = if payload.contains('\n') {
        SourcePos {
            line: cur_line,
            byte_col: ins_col,
        }
    } else {
        let end_col = prev_grapheme_boundary(&payload, payload.len());
        SourcePos {
            line: cur_line,
            byte_col: ins_col + end_col,
        }
    };
    session.replace_doc_byte_range_atomic(ins_byte, ins_byte, &payload, updated_cursor)
}

pub(super) fn visual_selection_bytes(
    parsed: &ParsedDoc,
    sel: VisualSelection,
) -> Option<(usize, usize, bool)> {
    match sel {
        VisualSelection::Line {
            start_line,
            end_line,
        } => Some((start_line, end_line, true)),
        VisualSelection::Char { start, end } => {
            let s_b = parsed.pos_to_byte(start);
            let e_line = parsed.line_str(end.line);
            let e_col =
                next_grapheme_boundary(e_line, snap_to_grapheme_boundary(e_line, end.byte_col));
            let line_idx = end.line.min(parsed.line_starts.len().saturating_sub(1));
            let e_b = parsed.line_starts[line_idx] + e_col;
            (e_b > s_b).then_some((s_b, e_b, false))
        }
    }
}
