// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! CommonMark inline concealment/reveal (`pulldown-cmark`), syntax wrapping, and tab expansion.

use super::inline_parse::analyze_inline;
use crate::doc::blocks::InlineMathSpan;
use crate::doc::layout::blocks::next_placement_id_for;
use crate::doc::layout::{
    ImagePlacement, PlacementKind, RowKind, Slot, SpanStyle, StyledSpan, VisualRow, display_width,
    grapheme_width,
};
use crate::graphics::math_ascii::latex_to_unicode;
use crate::graphics::{AssetKind, Rasterizer};
use crate::theme::Palette;
use crate::tty::{CellMetrics, ImageAssetKey, ImageRegistry, Proto};
use crate::ui::tab_stop_width;
use hortus_document::code_syntax::SyntaxSpan;
use unicode_segmentation::UnicodeSegmentation;

fn grapheme_display_and_width(g: &str, col: usize) -> (Option<String>, usize) {
    if g == "\t" {
        let tw = tab_stop_width(col);
        (Some(" ".repeat(tw)), tw)
    } else {
        (None, grapheme_width(g))
    }
}

pub(super) fn push_styled(
    spans: &mut Vec<StyledSpan>,
    text: &str,
    style: SpanStyle,
    width: usize,
    inline_image_idx: Option<usize>,
) {
    if inline_image_idx.is_none()
        && let Some(last) = spans.last_mut()
        && last.style == style
        && last.inline_image_idx.is_none()
    {
        last.text.push_str(text);
        last.width += width;
        return;
    }
    spans.push(StyledSpan {
        text: text.to_owned(),
        style,
        width,
        inline_image_idx,
    });
}

#[allow(clippy::too_many_arguments)]
fn flush_text_row(
    rows: &mut Vec<VisualRow>,
    line_idx: usize,
    spans: &mut Vec<StyledSpan>,
    slots: &mut Vec<Slot>,
    col: &mut usize,
    indent_cols: usize,
    in_drawer: bool,
    in_active_line: bool,
) {
    let mut row = VisualRow::new(RowKind::Text, Some(line_idx), *col);
    row.spans = std::mem::take(spans);
    row.slots = std::mem::take(slots);
    row.indent_cols = indent_cols;
    row.in_drawer = in_drawer;
    row.in_active_line = in_active_line;
    rows.push(row);
    *col = indent_cols;
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wrap_plain_line(
    line_idx: usize,
    line_text: &str,
    wrap_width: usize,
    indent_cols: usize,
    style: SpanStyle,
    in_drawer: bool,
    in_active_line: bool,
    rows: &mut Vec<VisualRow>,
) {
    let wrap_limit = indent_cols + wrap_width.max(4);
    let (mut spans, mut slots, mut col) = (Vec::new(), Vec::new(), indent_cols);
    for (b_start, g) in line_text.grapheme_indices(true) {
        let mut w = grapheme_display_and_width(g, col - indent_cols).1;
        if col > indent_cols && col + w > wrap_limit {
            flush_text_row(
                rows,
                line_idx,
                &mut spans,
                &mut slots,
                &mut col,
                indent_cols,
                in_drawer,
                in_active_line,
            );
            if g == "\t" {
                w = tab_stop_width(0);
            }
        }
        if g == "\t" {
            let spaces = " ".repeat(w);
            push_styled(&mut spans, &spaces, style, w, None);
        } else {
            push_styled(&mut spans, g, style, w, None);
        }
        slots.push(Slot {
            source_line: line_idx,
            byte_start: b_start,
            byte_end: b_start + g.len(),
            col,
            width: w,
            visible: true,
            table_cell: None,
            is_pending_space: false,
            is_cell_pad: false,
        });
        col += w;
    }
    flush_text_row(
        rows,
        line_idx,
        &mut spans,
        &mut slots,
        &mut col,
        indent_cols,
        in_drawer,
        in_active_line,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wrap_syntax_line(
    line_idx: usize,
    line_text: &str,
    first_row_wrap_width: usize,
    wrap_width: usize,
    indent_cols: usize,
    token_spans: &[SyntaxSpan],
    line_char_offset: usize,
    line_char_len: usize,
    byte_bias: usize,
    is_code_block: bool,
    in_active_line: bool,
    rows: &mut Vec<VisualRow>,
) {
    let mut wrap_limit = indent_cols + first_row_wrap_width.max(4);
    let body_wrap_limit = indent_cols + wrap_width.max(4);
    let line_end_char = line_char_offset + line_char_len;
    let mut tok_idx = token_spans.partition_point(|s| s.char_end <= line_char_offset);
    let (mut spans, mut slots, mut col, mut cur_char) =
        (Vec::new(), Vec::new(), indent_cols, line_char_offset);

    for (b_start, g) in line_text.grapheme_indices(true) {
        while tok_idx < token_spans.len()
            && token_spans[tok_idx].char_end <= cur_char
            && token_spans[tok_idx].char_start < line_end_char
        {
            tok_idx += 1;
        }
        let syntax = token_spans
            .get(tok_idx)
            .filter(|s| cur_char >= s.char_start && cur_char < s.char_end)
            .map(|s| s.kind);
        let style = SpanStyle {
            code_block: is_code_block,
            syntax,
            ..SpanStyle::default()
        };
        let mut w = grapheme_display_and_width(g, col - indent_cols).1;
        if col > indent_cols && col + w > wrap_limit {
            flush_text_row(
                rows,
                line_idx,
                &mut spans,
                &mut slots,
                &mut col,
                indent_cols,
                false,
                in_active_line,
            );
            wrap_limit = body_wrap_limit;
            if g == "\t" {
                w = tab_stop_width(0);
            }
        }
        if g == "\t" {
            let spaces = " ".repeat(w);
            push_styled(&mut spans, &spaces, style, w, None);
        } else {
            push_styled(&mut spans, g, style, w, None);
        }
        slots.push(Slot {
            source_line: line_idx,
            byte_start: byte_bias + b_start,
            byte_end: byte_bias + b_start + g.len(),
            col,
            width: w,
            visible: true,
            table_cell: None,
            is_pending_space: false,
            is_cell_pad: false,
        });
        col += w;
        cur_char += g.chars().count();
    }
    flush_text_row(
        rows,
        line_idx,
        &mut spans,
        &mut slots,
        &mut col,
        indent_cols,
        false,
        in_active_line,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_markdown_line(
    line_idx: usize,
    line_text: &str,
    reveal: bool,
    inline_math: &[&InlineMathSpan],
    wrap_width: usize,
    proto: Proto,
    cell_metrics: CellMetrics,
    image_registry: &mut ImageRegistry,
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let wrap_width = wrap_width.max(4);
    let analysis = analyze_inline(line_text, inline_math, reveal);

    let mut math_spans = Vec::new();
    let row_bg = if reveal {
        palette.focus_bg
    } else {
        palette.doc_bg
    };
    if !reveal {
        for (s, e, orig_idx) in &analysis.accepted_math {
            let m = inline_math[*orig_idx];
            let placement_idx = if proto.supports_images() && !palette.ansi {
                rasterizer
                    .rasterize_math_fitted_on_bg(
                        &m.latex,
                        false,
                        wrap_width,
                        1,
                        cell_metrics,
                        palette,
                        row_bg,
                    )
                    .ok()
                    .map(|(image, cols, _)| {
                        let image_id = image_registry.id_for(ImageAssetKey::new(
                            AssetKind::MathInline,
                            &m.latex,
                            image.width_px,
                            image.height_px,
                            0,
                            palette.cache_fingerprint(),
                        ));
                        let placement_id = next_placement_id_for(placements, image_id);
                        let idx = placements.len();
                        placements.push(ImagePlacement {
                            image_id,
                            placement_id,
                            kind: PlacementKind::InlineMath,
                            source_line: line_idx,
                            vrow_start: 0,
                            col_start: 0,
                            cols,
                            rows: 1,
                            image,
                        });
                        idx
                    })
            } else {
                None
            };
            math_spans.push((*s, *e, m.latex.as_str(), placement_idx));
        }
    }

    let (mut spans, mut slots, mut col, mut skip_until) = (Vec::new(), Vec::new(), 0usize, 0usize);
    for (raw_start, raw_g) in line_text.grapheme_indices(true) {
        let raw_end = raw_start + raw_g.len();
        let (b_start, g) = if raw_start < skip_until {
            if raw_end <= skip_until {
                continue;
            }
            let tail = &line_text[skip_until..raw_end];
            let ts = skip_until;
            skip_until = 0;
            (ts, tail)
        } else {
            (raw_start, raw_g)
        };
        let b_end = b_start + g.len();
        if !reveal
            && let Some((_, m_end, latex, img_idx)) =
                math_spans.iter().find(|(ms, _, _, _)| *ms == b_start)
        {
            let (disp_text, disp_width) = if let Some(idx) = img_idx {
                let cols = placements[*idx].cols as usize;
                (" ".repeat(cols), cols)
            } else {
                let u = latex_to_unicode(latex);
                let w = display_width(&u).max(1);
                (u, w)
            };
            if col > 0 && col + disp_width > wrap_width {
                flush_text_row(
                    rows, line_idx, &mut spans, &mut slots, &mut col, 0, false, reveal,
                );
            }
            if let Some(idx) = img_idx {
                placements[*idx].vrow_start = rows.len();
                placements[*idx].col_start = col;
            }
            push_styled(
                &mut spans,
                &disp_text,
                SpanStyle {
                    inline_math: true,
                    ..SpanStyle::default()
                },
                disp_width,
                *img_idx,
            );
            slots.push(Slot {
                source_line: line_idx,
                byte_start: b_start,
                byte_end: *m_end,
                col,
                width: disp_width,
                visible: true,
                table_cell: None,
                is_pending_space: false,
                is_cell_pad: false,
            });
            col += disp_width;
            skip_until = *m_end;
            continue;
        }
        if analysis.concealed[b_start] {
            let vis_off = g
                .char_indices()
                .find(|&(rel, _)| !analysis.concealed[b_start + rel])
                .map(|(rel, _)| rel);
            if let Some(rel) = vis_off {
                slots.push(Slot {
                    source_line: line_idx,
                    byte_start: b_start,
                    byte_end: b_start + rel,
                    col,
                    width: 0,
                    visible: false,
                    table_cell: None,
                    is_pending_space: false,
                    is_cell_pad: false,
                });
                let vis_tail = &g[rel..];
                let vis_start = b_start + rel;
                let w = grapheme_display_and_width(vis_tail, col).1;
                push_styled(&mut spans, vis_tail, analysis.styles[vis_start], w, None);
                slots.push(Slot {
                    source_line: line_idx,
                    byte_start: vis_start,
                    byte_end: b_end,
                    col,
                    width: w,
                    visible: true,
                    table_cell: None,
                    is_pending_space: false,
                    is_cell_pad: false,
                });
                col += w;
            } else {
                slots.push(Slot {
                    source_line: line_idx,
                    byte_start: b_start,
                    byte_end: b_end,
                    col,
                    width: 0,
                    visible: false,
                    table_cell: None,
                    is_pending_space: false,
                    is_cell_pad: false,
                });
            }
            continue;
        }
        let mut w = grapheme_display_and_width(g, col).1;
        if col > 0 && col + w > wrap_width {
            flush_text_row(
                rows, line_idx, &mut spans, &mut slots, &mut col, 0, false, reveal,
            );
            if g == "\t" {
                w = tab_stop_width(0);
            }
        }
        if g == "\t" {
            let spaces = " ".repeat(w);
            push_styled(&mut spans, &spaces, analysis.styles[b_start], w, None);
        } else {
            push_styled(&mut spans, g, analysis.styles[b_start], w, None);
        }
        slots.push(Slot {
            source_line: line_idx,
            byte_start: b_start,
            byte_end: b_end,
            col,
            width: w,
            visible: true,
            table_cell: None,
            is_pending_space: false,
            is_cell_pad: false,
        });
        col += w;
    }
    flush_text_row(
        rows, line_idx, &mut spans, &mut slots, &mut col, 0, false, reveal,
    );
}

/// Builds concealed plain display text and 2x-scaled `Slot`s for `OSC 66` H1 headings.
pub(super) fn layout_scaled_heading(
    line_idx: usize,
    line_text: &str,
    inline_math: &[&InlineMathSpan],
) -> (String, usize, Vec<Slot>) {
    let analysis = analyze_inline(line_text, inline_math, false);
    let mut out = String::new();
    let mut slots = Vec::new();
    let mut unscaled_col = 0usize;
    let mut skip_until = 0usize;

    for (raw_start, raw_g) in line_text.grapheme_indices(true) {
        let raw_end = raw_start + raw_g.len();
        let (b_start, g) = if raw_start < skip_until {
            if raw_end <= skip_until {
                continue;
            }
            let tail = &line_text[skip_until..raw_end];
            let ts = skip_until;
            skip_until = 0;
            (ts, tail)
        } else {
            (raw_start, raw_g)
        };
        let b_end = b_start + g.len();
        if let Some(&(_, m_end, orig_idx)) = analysis
            .accepted_math
            .iter()
            .find(|(ms, _, _)| *ms == b_start)
        {
            let u = latex_to_unicode(&inline_math[orig_idx].latex);
            let w = display_width(&u).max(1);
            out.push_str(&u);
            slots.push(Slot {
                source_line: line_idx,
                byte_start: b_start,
                byte_end: m_end,
                col: unscaled_col.saturating_mul(2),
                width: w.saturating_mul(2),
                visible: true,
                table_cell: None,
                is_pending_space: false,
                is_cell_pad: false,
            });
            unscaled_col += w;
            skip_until = m_end;
            continue;
        }
        if analysis.concealed[b_start] {
            let vis_off = g
                .char_indices()
                .find(|&(rel, _)| !analysis.concealed[b_start + rel])
                .map(|(rel, _)| rel);
            if let Some(rel) = vis_off {
                slots.push(Slot {
                    source_line: line_idx,
                    byte_start: b_start,
                    byte_end: b_start + rel,
                    col: unscaled_col.saturating_mul(2),
                    width: 0,
                    visible: false,
                    table_cell: None,
                    is_pending_space: false,
                    is_cell_pad: false,
                });
                let vis_tail = &g[rel..];
                let vis_start = b_start + rel;
                let w = grapheme_display_and_width(vis_tail, unscaled_col).1;
                out.push_str(vis_tail);
                slots.push(Slot {
                    source_line: line_idx,
                    byte_start: vis_start,
                    byte_end: b_end,
                    col: unscaled_col.saturating_mul(2),
                    width: w.saturating_mul(2),
                    visible: true,
                    table_cell: None,
                    is_pending_space: false,
                    is_cell_pad: false,
                });
                unscaled_col += w;
            } else {
                slots.push(Slot {
                    source_line: line_idx,
                    byte_start: b_start,
                    byte_end: b_end,
                    col: unscaled_col.saturating_mul(2),
                    width: 0,
                    visible: false,
                    table_cell: None,
                    is_pending_space: false,
                    is_cell_pad: false,
                });
            }
            continue;
        }
        let w = grapheme_display_and_width(g, unscaled_col).1;
        if g == "\t" {
            out.push_str(&" ".repeat(w));
        } else {
            out.push_str(g);
        }
        slots.push(Slot {
            source_line: line_idx,
            byte_start: b_start,
            byte_end: b_end,
            col: unscaled_col.saturating_mul(2),
            width: w.saturating_mul(2),
            visible: true,
            table_cell: None,
            is_pending_space: false,
            is_cell_pad: false,
        });
        unscaled_col += w;
    }
    (out, unscaled_col, slots)
}
