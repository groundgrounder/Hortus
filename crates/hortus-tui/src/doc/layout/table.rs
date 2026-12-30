// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Booktabs horizontal-rule table layout and cell slot mapping (zero vertical dividers).

use crate::doc::layout::{
    RowKind, Slot, SpanStyle, StyledSpan, VisualRow, display_width, grapheme_width,
};
use crate::doc::{Mode, PendingTableSpace, SourcePos};
use hortus_document::table_model::{
    TableAlign, TableBlock, column_at_byte, display_byte_to_source_byte, source_cell_byte_span,
    unescape_cell_for_display,
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug)]
struct WrappedCellLine {
    text: String,
    width: usize,
    graphemes: Vec<(usize, usize, usize)>, // (disp_byte_start, disp_byte_end, width)
}

fn wrap_cell_text(disp: &str, max_width: usize) -> Vec<WrappedCellLine> {
    let max_width = max_width.max(1);
    let mut out = Vec::new();
    let mut disp_byte = 0usize;
    let segments: Vec<&str> = disp.split('\n').collect();
    for (seg_idx, seg) in segments.iter().enumerate() {
        let (mut cur_text, mut cur_w, mut cur_g) = (String::new(), 0usize, Vec::new());
        for (rel_b, g) in seg.grapheme_indices(true) {
            let w = grapheme_width(g);
            if cur_w > 0 && cur_w + w > max_width {
                out.push(WrappedCellLine {
                    text: std::mem::take(&mut cur_text),
                    width: cur_w,
                    graphemes: std::mem::take(&mut cur_g),
                });
                cur_w = 0;
            }
            let abs_b = disp_byte + rel_b;
            cur_g.push((abs_b, abs_b + g.len(), w));
            cur_text.push_str(g);
            cur_w += w;
        }
        out.push(WrappedCellLine {
            text: cur_text,
            width: cur_w,
            graphemes: cur_g,
        });
        disp_byte += seg.len() + usize::from(seg_idx + 1 < segments.len());
    }
    if out.is_empty() {
        out.push(WrappedCellLine {
            text: String::new(),
            width: 0,
            graphemes: Vec::new(),
        });
    }
    out
}

fn compute_booktabs_col_widths(displays: &[Vec<String>], content_width: usize) -> Vec<usize> {
    let col_count = displays.first().map_or(0, Vec::len);
    if col_count == 0 {
        return Vec::new();
    }
    let available = content_width
        .saturating_sub(col_count.saturating_sub(1) * 2)
        .max(col_count);
    let mut natural = vec![3usize; col_count];
    for row in displays {
        for (c, cell) in row.iter().enumerate() {
            natural[c] = natural[c].max(cell.split('\n').map(display_width).max().unwrap_or(0));
        }
    }
    let nat_sum: usize = natural.iter().sum();
    if nat_sum <= available {
        return natural;
    }
    let min_col = (available / col_count).clamp(1, 6);
    let mut widths: Vec<usize> = natural
        .iter()
        .map(|&w| ((w * available) / nat_sum).max(min_col))
        .collect();
    let mut cur_sum: usize = widths.iter().sum();
    while cur_sum > available {
        let Some(idx) = widths
            .iter()
            .enumerate()
            .filter(|&(_, &w)| w > min_col)
            .max_by_key(|&(_, &w)| w)
            .map(|(i, _)| i)
        else {
            break;
        };
        widths[idx] -= 1;
        cur_sum -= 1;
    }
    widths
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_booktabs_table(
    table: &TableBlock,
    lines: &[&str],
    mode: Mode,
    cursor: SourcePos,
    pending_space: Option<PendingTableSpace>,
    content_width: usize,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
) {
    let (row_count, col_count) = (table.model.row_count(), table.model.col_count());
    if row_count == 0 || col_count == 0 {
        return;
    }
    let focus =
        (mode == Mode::Edit && cursor.line >= table.start_line && cursor.line <= table.end_line)
            .then(|| {
                let fr = if cursor.line <= table.start_line + 1 {
                    0
                } else {
                    (cursor.line - table.start_line - 1).min(row_count - 1)
                };
                let fc = column_at_byte(
                    lines.get(cursor.line).copied().unwrap_or(""),
                    cursor.byte_col,
                )
                .min(col_count - 1);
                (fr, fc)
            });

    let mut displays = Vec::with_capacity(row_count);
    let mut raw_cells = Vec::with_capacity(row_count);
    for r in 0..row_count {
        let (mut drow, mut rrow) = (Vec::with_capacity(col_count), Vec::with_capacity(col_count));
        for c in 0..col_count {
            let raw = table.model.cell(r, c).to_owned();
            let mut disp = unescape_cell_for_display(&raw);
            if mode == Mode::Edit
                && let Some(p) = pending_space
                && p.table_start_line == table.start_line
                && p.row == r
                && p.col == c
            {
                disp.push_str(&" ".repeat(p.count));
            }
            drow.push(disp);
            rrow.push(raw);
        }
        displays.push(drow);
        raw_cells.push(rrow);
    }

    let col_widths = compute_booktabs_col_widths(&displays, content_width);
    let total_table_w = col_widths.iter().sum::<usize>() + col_count.saturating_sub(1) * 2;
    let push_pad = |spans: &mut Vec<StyledSpan>, style: SpanStyle, n: usize| {
        if n > 0 {
            spans.push(StyledSpan {
                text: " ".repeat(n),
                style,
                width: n,
                inline_image_idx: None,
            });
        }
    };

    for r in 0..row_count {
        let is_header = r == 0;
        let src_line = if is_header {
            table.start_line
        } else {
            (table.start_line + 1 + r).min(table.end_line)
        };
        let row_first = rows.len();
        if src_line < line_to_first_vrow.len() {
            line_to_first_vrow[src_line] = row_first;
        }
        if is_header && table.start_line + 1 < line_to_first_vrow.len() {
            line_to_first_vrow[table.start_line + 1] = row_first;
        }
        let wrapped: Vec<_> = (0..col_count)
            .map(|c| wrap_cell_text(&displays[r][c], col_widths[c]))
            .collect();
        let max_lines = wrapped.iter().map(Vec::len).max().unwrap_or(1);
        let src_text = lines.get(src_line).copied().unwrap_or("");
        let cell_starts: Vec<usize> = (0..col_count)
            .map(|c| source_cell_byte_span(src_text, c).map_or(0, |(b, _)| b))
            .collect();

        for sub in 0..max_lines {
            let (mut spans, mut slots, mut col_x) = (Vec::new(), Vec::new(), 0usize);
            for c in 0..col_count {
                if c > 0 {
                    push_pad(&mut spans, SpanStyle::default(), 2);
                    col_x += 2;
                }
                let cell_style = SpanStyle {
                    bold: is_header,
                    focused_cell: focus == Some((r, c)),
                    ..SpanStyle::default()
                };
                let wl = wrapped[c].get(sub);
                let pad_total = col_widths[c].saturating_sub(wl.map_or(0, |l| l.width));
                let (pad_l, pad_r) = match table.model.alignment(c) {
                    TableAlign::Left => (0, pad_total),
                    TableAlign::Center => (pad_total / 2, pad_total - pad_total / 2),
                    TableAlign::Right => (pad_total, 0),
                };
                push_pad(&mut spans, cell_style, pad_l);
                col_x += pad_l;
                let text_start_x = col_x;
                if let Some(wl) = wl {
                    if !wl.text.is_empty() {
                        spans.push(StyledSpan {
                            text: wl.text.clone(),
                            style: cell_style,
                            width: wl.width,
                            inline_image_idx: None,
                        });
                    }
                    let raw = &raw_cells[r][c];
                    let raw_disp_len = unescape_cell_for_display(raw).len();
                    for &(db_s, db_e, gw) in &wl.graphemes {
                        slots.push(Slot {
                            source_line: src_line,
                            byte_start: cell_starts[c]
                                + display_byte_to_source_byte(raw, db_s.min(raw_disp_len)),
                            byte_end: cell_starts[c]
                                + display_byte_to_source_byte(raw, db_e.min(raw_disp_len)),
                            col: col_x,
                            width: gw,
                            visible: true,
                        });
                        col_x += gw;
                    }
                    if wl.graphemes.is_empty() && sub == 0 {
                        slots.push(Slot {
                            source_line: src_line,
                            byte_start: cell_starts[c],
                            byte_end: cell_starts[c],
                            col: text_start_x,
                            width: 0,
                            visible: true,
                        });
                    }
                }
                push_pad(&mut spans, cell_style, pad_r);
                col_x += pad_r;
            }
            let mut row = VisualRow::new(RowKind::TableRow { is_header }, Some(src_line), col_x);
            row.spans = spans;
            row.slots = slots;
            rows.push(row);
        }

        if is_header {
            let mut rule = VisualRow::new(RowKind::TableRule, None, total_table_w);
            rule.spans.push(StyledSpan {
                text: "─".repeat(total_table_w),
                style: SpanStyle {
                    marker: true,
                    ..SpanStyle::default()
                },
                width: total_table_w,
                inline_image_idx: None,
            });
            rows.push(rule);
        }
    }
}
