// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim drawer expansion, fence escape, outside paste, and Normal-mode EOL clamping.

use super::VimRegister;
use super::motions::first_non_blank_col;
use super::text_obj::last_grapheme_col;
use crate::doc::cache::LineRole;
use crate::doc::layout::{FoldableBlock, VisualLayout};
use crate::doc::session::DocSession;
use crate::doc::{Mode, SourcePos, WrapAffinity};
use crate::workspace::Workspace;

pub(super) fn collapsed_foldable_at_cursor(
    session: &DocSession,
    layout: &VisualLayout,
) -> Option<FoldableBlock> {
    if session.mode != Mode::Edit {
        return None;
    }
    layout.foldables.iter().copied().find(|f| {
        f.collapsed
            && session.expanded_drawer != Some(f.id)
            && session.cursor.line >= f.start_line
            && session.cursor.line <= f.end_line
    })
}

pub(super) fn single_line_math_edit_col(line: &str, cur_col: usize) -> usize {
    let Some(open) = line.find("$$") else {
        return cur_col.min(line.len());
    };
    let after_open = open + 2;
    let close = line[after_open..]
        .rfind("$$")
        .map_or(line.len(), |rel| after_open + rel);
    if cur_col >= after_open && cur_col < close {
        cur_col
    } else {
        after_open.min(line.len())
    }
}

pub(super) fn expand_drawer_to_body(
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
    if fb.start_line == fb.end_line {
        let parsed = session.parsed();
        let line = parsed.line_str(fb.start_line);
        let col = single_line_math_edit_col(line, session.cursor.byte_col);
        drop(parsed);
        session.cursor = SourcePos {
            line: fb.start_line,
            byte_col: col,
        };
        session.clamp_cursor();
        false
    } else if fb.end_line > fb.start_line + 1 {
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

/// Moves the cursor off an expanded drawer's `DrawerFence` line before entering `Insert`.
/// Returns `true` when an empty 2-line drawer received a new body line.
pub(super) fn ensure_cursor_off_drawer_fence(session: &mut DocSession, at_end: bool) -> bool {
    let parsed = session.parsed();
    let LineRole::DrawerFence {
        block_start,
        block_end,
    } = parsed.line_role(session.cursor.line)
    else {
        return false;
    };
    if parsed.is_editable_unclosed_opener(session.cursor.line) {
        return false;
    }
    if block_end > block_start + 1 {
        let target_line = if session.cursor.line <= block_start {
            block_start + 1
        } else {
            block_end - 1
        };
        let col = if at_end {
            parsed.line_str(target_line).len()
        } else {
            0
        };
        drop(parsed);
        session.cursor = SourcePos {
            line: target_line,
            byte_col: col,
        };
        session.preferred_col = None;
        session.clamp_cursor();
        false
    } else {
        let ins_byte = parsed.line_starts[block_start] + parsed.line_str(block_start).len();
        drop(parsed);
        session.replace_doc_byte_range_atomic(
            ins_byte,
            ins_byte,
            "\n",
            SourcePos {
                line: block_start + 1,
                byte_col: 0,
            },
        )
    }
}

/// Pastes strictly outside a collapsed drawer (`fb.end_line + 1` or `fb.start_line`).
pub(super) fn paste_outside_collapsed_drawer(
    session: &mut DocSession,
    fb: FoldableBlock,
    reg: &VimRegister,
    count: usize,
    after: bool,
) -> bool {
    let reps = count.max(1);
    let unit = reg.text.strip_suffix('\n').unwrap_or(&reg.text);
    let payload = std::iter::repeat_n(unit, reps)
        .collect::<Vec<_>>()
        .join("\n");
    let first_col = first_non_blank_col(unit);
    let parsed = session.parsed();
    let last_line = parsed.line_starts.len().saturating_sub(1);
    let (ins_byte, ins_text, next_line) = if after {
        let end_line = fb.end_line.min(last_line);
        (
            parsed.line_starts[end_line] + parsed.line_str(end_line).len(),
            format!("\n{payload}"),
            end_line + 1,
        )
    } else {
        let start_line = fb.start_line.min(last_line);
        (
            parsed.line_starts[start_line],
            format!("{payload}\n"),
            start_line,
        )
    };
    session.replace_doc_byte_range_atomic(
        ins_byte,
        ins_byte,
        &ins_text,
        SourcePos {
            line: next_line,
            byte_col: first_col,
        },
    )
}

/// Clamps a Normal-mode cursor on an editable line to `last_grapheme_col`
/// (including within a `<br>` sub-line inside a table cell so `x`/`r` never eats `<br>`).
pub(super) fn clamp_normal_cursor_eol(session: &mut DocSession) {
    if let Some((block, row, col)) = session.table_at_cursor() {
        let (disp, disp_col) = session.current_table_cell_display(&block, row, col);
        let sub_start = disp[..disp_col.min(disp.len())]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let sub_end = disp[sub_start..]
            .find('\n')
            .map_or(disp.len(), |i| sub_start + i);
        let sub_line = &disp[sub_start..sub_end];
        let max_disp = if sub_line.is_empty() {
            sub_start
        } else {
            sub_start + last_grapheme_col(sub_line)
        };
        if disp_col > max_disp {
            session.focus_table_cell_display_byte(&block, row, col, max_disp);
        }
        return;
    }
    let parsed = session.parsed();
    if parsed.line_role(session.cursor.line).is_protected() {
        return;
    }
    let line = parsed.line_str(session.cursor.line);
    let min_col = parsed.code_body_indent_len(session.cursor.line);
    let max_col = last_grapheme_col(line).max(min_col);
    if session.cursor.byte_col > max_col {
        drop(parsed);
        session.cursor.byte_col = max_col;
    }
}

/// Handles deferred expansion of a collapsed drawer once a valid Vim `c` motion is confirmed.
///
/// Returns `Some(true)` when expansion already placed the user in an empty body or single-line
/// math drawer ready for direct `Insert`, `Some(false)` when a non-empty multi-line drawer was
/// expanded so the caller should run its normal change operator, and `None` when not collapsed.
pub(super) fn prepare_collapsed_change_target(
    ws: &mut Workspace,
    layout: &VisualLayout,
) -> Option<bool> {
    let fb = collapsed_foldable_at_cursor(ws.active_session(), layout)?;
    if fb.start_line == fb.end_line {
        expand_drawer_to_body(ws.active_session_mut(), fb, false);
        Some(true)
    } else if fb.end_line <= fb.start_line + 1 {
        let inserted = expand_drawer_to_body(ws.active_session_mut(), fb, true);
        if inserted {
            ws.active_session_mut().undo.begin_compound_group();
            ws.toast = None;
        }
        Some(true)
    } else {
        expand_drawer_to_body(ws.active_session_mut(), fb, false);
        Some(false)
    }
}

/// Handles Vim `o`/`O` with drawer expansion preservation and table-row insertion.
pub(super) fn handle_open_line_key(
    ws: &mut Workspace,
    collapsed_fb: Option<FoldableBlock>,
    in_table: bool,
    above: bool,
) {
    ws.vim.clear_pending();
    let mut opened_drawer = collapsed_fb
        .map(|fb| fb.id)
        .or(ws.active_session().expanded_drawer);
    let ok = if let Some(fb) = collapsed_fb {
        let s = ws.active_session_mut();
        if fb.start_line == fb.end_line {
            opened_drawer = None;
            super::edits::open_line(s, above)
        } else if fb.end_line == fb.start_line + 1 {
            expand_drawer_to_body(s, fb, true)
        } else {
            s.expanded_drawer = Some(fb.id);
            s.collapsed_drawer = None;
            super::edits::open_line(s, above)
        }
    } else if in_table {
        super::table::table_open_row(ws.active_session_mut(), above)
    } else {
        super::edits::open_line(ws.active_session_mut(), above)
    };
    if ok {
        let s = ws.active_session_mut();
        if let Some(id) = opened_drawer {
            s.expanded_drawer = Some(id);
        }
        s.undo.begin_compound_group();
        ws.vim.mode = super::VimMode::Insert;
        ws.toast = None;
    }
}
