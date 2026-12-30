// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Fence-safe Vim line/char editing, register paste, and visual byte span helpers.

use super::motions::{
    LineFenceRole, byte_to_pos, classify_line, first_non_blank_col, line_byte_starts, pos_to_byte,
};
use super::{VimRegister, VisualSelection};
use crate::doc::session::DocSession;
use crate::doc::{
    SourcePos, next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary,
};

/// Inserts a blank line strictly inside hidden code/drawer fences when executing `o` or `O`.
pub(super) fn open_line(session: &mut DocSession, above: bool) -> bool {
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let line = session.cursor.line.min(lines.len().saturating_sub(1));
    let role = classify_line(session, &text, &lines, line);
    let (insert_byte, next_line) = match role {
        LineFenceRole::CodeBody {
            block_end,
            is_empty: true,
            ..
        } => (starts[block_end], block_end),
        LineFenceRole::HiddenCodeFence {
            block_start,
            block_end,
        }
        | LineFenceRole::DrawerFence {
            block_start,
            block_end,
        } => {
            if line == block_start {
                (
                    starts[block_start] + lines[block_start].len(),
                    block_start + 1,
                )
            } else {
                (starts[block_end], block_end)
            }
        }
        LineFenceRole::Editable
        | LineFenceRole::CodeBody { .. }
        | LineFenceRole::DrawerBody { .. } => {
            if above {
                (starts[line], line)
            } else {
                (starts[line] + lines[line].len(), line + 1)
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
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let start_line = session.cursor.line.min(lines.len().saturating_sub(1));
    if classify_line(session, &text, &lines, start_line).is_protected() {
        return false;
    }
    let joins = count.max(1);
    let mut end_line = start_line;
    for _ in 0..joins {
        let next = end_line + 1;
        if next >= lines.len() || classify_line(session, &text, &lines, next).is_protected() {
            break;
        }
        end_line = next;
    }
    if end_line == start_line {
        return false;
    }
    let mut joined = lines[start_line].to_owned();
    let mut last_join_col = joined.len();
    for &raw in &lines[(start_line + 1)..=end_line] {
        let trimmed = raw.trim_start();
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
    let start_b = starts[start_line];
    let end_b = starts[end_line] + lines[end_line].len();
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
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.is_empty() {
        return None;
    }
    let lo = raw_start.min(raw_end).min(lines.len() - 1);
    let hi = raw_start.max(raw_end).min(lines.len() - 1);
    let anchor = session.cursor.line.clamp(lo, hi);
    if classify_line(session, &text, &lines, anchor).is_protected() {
        return None;
    }
    // Trim fence lines out so operators never eat opening or closing fences.
    let mut safe_lo = anchor;
    while safe_lo > lo && !classify_line(session, &text, &lines, safe_lo - 1).is_protected() {
        safe_lo -= 1;
    }
    let mut safe_hi = anchor;
    while safe_hi < hi && !classify_line(session, &text, &lines, safe_hi + 1).is_protected() {
        safe_hi += 1;
    }

    let yanked = format!("{}\n", lines[safe_lo..=safe_hi].join("\n"));
    let reg = VimRegister {
        text: yanked,
        linewise: true,
    };
    if !delete {
        return Some(reg);
    }

    let starts = line_byte_starts(&text);
    let role_lo = classify_line(session, &text, &lines, safe_lo);
    let role_hi = classify_line(session, &text, &lines, safe_hi);
    let sole_block_body = match (role_lo, role_hi) {
        (
            LineFenceRole::CodeBody {
                block_start,
                block_end,
                ..
            },
            LineFenceRole::CodeBody { .. },
        )
        | (
            LineFenceRole::DrawerBody {
                block_start,
                block_end,
            },
            LineFenceRole::DrawerBody { .. },
        ) => safe_lo == block_start + 1 && safe_hi + 1 == block_end,
        _ => false,
    };

    if clear_for_change || sole_block_body || (safe_lo == 0 && safe_hi + 1 == lines.len()) {
        let s_byte = starts[safe_lo];
        let e_byte = starts[safe_hi] + lines[safe_hi].len();
        session.replace_doc_byte_range_atomic(
            s_byte,
            e_byte,
            "",
            SourcePos {
                line: safe_lo,
                byte_col: 0,
            },
        );
        return Some(reg);
    }

    if safe_hi + 1 < lines.len()
        && !classify_line(session, &text, &lines, safe_hi + 1).is_hidden_fence()
    {
        let s_byte = starts[safe_lo];
        let e_byte = starts[safe_hi + 1];
        let next_col = first_non_blank_col(lines[safe_hi + 1]);
        session.replace_doc_byte_range_atomic(
            s_byte,
            e_byte,
            "",
            SourcePos {
                line: safe_lo,
                byte_col: next_col,
            },
        );
    } else if safe_lo > 0 && !classify_line(session, &text, &lines, safe_lo - 1).is_hidden_fence() {
        let s_byte = starts[safe_lo - 1] + lines[safe_lo - 1].len();
        let e_byte = starts[safe_hi] + lines[safe_hi].len();
        let prev_line = safe_lo - 1;
        let next_col = first_non_blank_col(lines[prev_line]);
        session.replace_doc_byte_range_atomic(
            s_byte,
            e_byte,
            "",
            SourcePos {
                line: prev_line,
                byte_col: next_col,
            },
        );
    } else {
        // Surrounded by hidden fences: clear line body without deleting either fence line.
        let s_byte = starts[safe_lo];
        let e_byte = starts[safe_hi] + lines[safe_hi].len();
        session.replace_doc_byte_range_atomic(
            s_byte,
            e_byte,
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
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let s = start_byte.min(text.len());
    let e = end_byte.min(text.len());
    let s_pos = byte_to_pos(&text, &starts, s);
    let e_pos = byte_to_pos(&text, &starts, e.saturating_sub(1).max(s));
    for line in s_pos.line..=e_pos.line {
        if classify_line(session, &text, &lines, line).is_protected() {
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
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let line = session.cursor.line.min(lines.len().saturating_sub(1));
    if classify_line(session, &text, &lines, line).is_protected() {
        return None;
    }
    let line_text = lines[line];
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
    operate_byte_range(session, starts[line] + s_col, starts[line] + e_col, true)
}

pub(super) fn replace_grapheme_at_cursor(session: &mut DocSession, ch: char, count: usize) -> bool {
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let line = session.cursor.line.min(lines.len().saturating_sub(1));
    if classify_line(session, &text, &lines, line).is_protected() {
        return false;
    }
    let line_text = lines[line];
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
    session.replace_doc_byte_range_atomic(
        starts[line] + col,
        starts[line] + end_col,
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
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let starts = line_byte_starts(&text);
    let cur_line = session.cursor.line.min(lines.len().saturating_sub(1));
    let role = classify_line(session, &text, &lines, cur_line);

    if reg.linewise {
        let unit = reg.text.strip_suffix('\n').unwrap_or(&reg.text);
        let payload = std::iter::repeat_n(unit, reps)
            .collect::<Vec<_>>()
            .join("\n");
        let first_line_col = first_non_blank_col(unit);
        let (ins_byte, ins_text, next_line) = match role {
            LineFenceRole::CodeBody {
                block_end,
                is_empty: true,
                ..
            } => (starts[block_end], format!("{payload}\n"), block_end),
            LineFenceRole::HiddenCodeFence {
                block_start,
                block_end,
            }
            | LineFenceRole::DrawerFence {
                block_start,
                block_end,
            } => {
                if cur_line == block_start {
                    (
                        starts[block_start] + lines[block_start].len(),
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
                        starts[cur_line] + lines[cur_line].len(),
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
    if matches!(role, LineFenceRole::CodeBody { is_empty: true, .. }) {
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
    let line_text = lines[cur_line];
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
    text: &str,
    sel: VisualSelection,
) -> Option<(usize, usize, bool)> {
    let starts = line_byte_starts(text);
    let lines: Vec<&str> = text.split('\n').collect();
    match sel {
        VisualSelection::Line {
            start_line,
            end_line,
        } => Some((start_line, end_line, true)),
        VisualSelection::Char { start, end } => {
            let s_b = pos_to_byte(text, &starts, start);
            let e_line = lines.get(end.line).copied().unwrap_or("");
            let e_col =
                next_grapheme_boundary(e_line, snap_to_grapheme_boundary(e_line, end.byte_col));
            let e_b = starts[end.line.min(starts.len() - 1)] + e_col;
            (e_b > s_b).then_some((s_b, e_b, false))
        }
    }
}
