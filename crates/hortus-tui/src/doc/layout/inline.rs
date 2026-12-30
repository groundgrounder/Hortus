// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Inline Markdown concealment/reveal, syntax-highlighted wrapping, and inline math placement.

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
use hortus_document::code_syntax::SyntaxSpan;
use unicode_segmentation::UnicodeSegmentation;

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
        let w = grapheme_width(g);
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
        }
        push_styled(&mut spans, g, style, w, None);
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
        let w = grapheme_width(g);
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
        }
        push_styled(&mut spans, g, style, w, None);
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
    let len = line_text.len();
    let mut concealed = vec![false; len];
    let mut styles = vec![SpanStyle::default(); len];

    if let Some((level, prefix_len)) = heading_prefix(line_text) {
        for st in &mut styles {
            st.heading = level;
            st.bold = level <= 2;
        }
        for st in &mut styles[..prefix_len.min(len)] {
            st.marker = true;
        }
        if !reveal {
            concealed[..prefix_len.min(len)].fill(true);
        }
    }

    let mut protected = vec![false; len];
    for (s, e) in find_delimited_pairs(line_text, "`", "`", &protected) {
        for st in &mut styles[s..e] {
            st.inline_code = true;
        }
        styles[s].marker = true;
        styles[e - 1].marker = true;
        if !reveal {
            concealed[s] = true;
            concealed[e - 1] = true;
        }
        protected[s..e].fill(true);
    }

    let mut math_spans = Vec::new();
    for m in inline_math {
        let (s, e) = (m.start.min(len), m.end.min(len));
        if s >= e || protected[s..e].iter().any(|&p| p) {
            continue;
        }
        protected[s..e].fill(true);
        for st in &mut styles[s..e] {
            st.inline_math = true;
        }
        if reveal {
            if line_text.as_bytes().get(s) == Some(&b'$') {
                styles[s].marker = true;
            }
            if e > s && line_text.as_bytes().get(e - 1) == Some(&b'$') {
                styles[e - 1].marker = true;
            }
        } else {
            let placement_idx = if proto.supports_images() {
                rasterizer
                    .rasterize_math_fitted(&m.latex, false, wrap_width, 1, cell_metrics, palette)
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
            math_spans.push((s, e, m.latex.as_str(), placement_idx));
        }
    }

    let mark_pair = |styles: &mut [SpanStyle],
                     concealed: &mut [bool],
                     s: usize,
                     e: usize,
                     delim: usize,
                     apply: fn(&mut SpanStyle)| {
        for st in &mut styles[s..e] {
            apply(st);
        }
        for st in &mut styles[s..s + delim] {
            st.marker = true;
        }
        for st in &mut styles[e - delim..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + delim].fill(true);
            concealed[e - delim..e].fill(true);
        }
    };
    for (s, e) in find_delimited_pairs(line_text, "**", "**", &protected) {
        mark_pair(&mut styles, &mut concealed, s, e, 2, |st| st.bold = true);
    }
    for (s, e) in find_single_star_pairs(line_text, &protected, &styles) {
        mark_pair(&mut styles, &mut concealed, s, e, 1, |st| st.italic = true);
    }
    for (s, e) in find_delimited_pairs(line_text, "~~", "~~", &protected) {
        mark_pair(&mut styles, &mut concealed, s, e, 2, |st| st.strike = true);
    }
    for (s, e) in find_delimited_pairs(line_text, "==", "==", &protected) {
        mark_pair(&mut styles, &mut concealed, s, e, 2, |st| {
            st.highlight = true
        });
    }
    for (s, e) in find_delimited_pairs(line_text, "[[", "]]", &protected) {
        mark_pair(&mut styles, &mut concealed, s, e, 2, |st| {
            st.wiki_link = true
        });
        if !reveal && let Some(pipe_rel) = line_text[s + 2..e - 2].find('|') {
            concealed[s + 2..s + 2 + pipe_rel + 1].fill(true);
        }
    }

    let (mut spans, mut slots, mut col, mut skip_until) = (Vec::new(), Vec::new(), 0usize, 0usize);
    for (b_start, g) in line_text.grapheme_indices(true) {
        if b_start < skip_until {
            continue;
        }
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
        if concealed[b_start] {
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
            continue;
        }
        let w = grapheme_width(g);
        if col > 0 && col + w > wrap_width {
            flush_text_row(
                rows, line_idx, &mut spans, &mut slots, &mut col, 0, false, reveal,
            );
        }
        push_styled(&mut spans, g, styles[b_start], w, None);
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

pub(super) fn heading_prefix(line: &str) -> Option<(u8, usize)> {
    let bytes = line.as_bytes();
    let hashes = bytes.iter().take_while(|&&b| b == b'#').count();
    ((1..=6).contains(&hashes) && bytes.get(hashes) == Some(&b' '))
        .then_some((hashes as u8, hashes + 1))
}

pub(super) fn build_plain_slots(
    line_idx: usize,
    line_text: &str,
    start_byte: usize,
    scale: usize,
) -> Vec<Slot> {
    let scale = scale.max(1);
    let mut slots = Vec::new();
    let mut col = 0usize;
    for (b, g) in line_text.grapheme_indices(true) {
        if b < start_byte {
            slots.push(Slot {
                source_line: line_idx,
                byte_start: b,
                byte_end: b + g.len(),
                col: 0,
                width: 0,
                visible: false,
                table_cell: None,
                is_pending_space: false,
                is_cell_pad: false,
            });
        } else {
            let w = grapheme_width(g).saturating_mul(scale);
            slots.push(Slot {
                source_line: line_idx,
                byte_start: b,
                byte_end: b + g.len(),
                col,
                width: w,
                visible: true,
                table_cell: None,
                is_pending_space: false,
                is_cell_pad: false,
            });
            col += w;
        }
    }
    slots
}

fn find_delimited_pairs(
    line: &str,
    open: &str,
    close: &str,
    protected: &[bool],
) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut i = 0;
    while i + open.len() <= line.len() {
        if !protected[i]
            && line[i..].starts_with(open)
            && let Some(rel) = line[i + open.len()..].find(close)
        {
            let inner_start = i + open.len();
            let inner_end = inner_start + rel;
            let end = inner_end + close.len();
            if inner_end > inner_start && !protected[i..end].iter().any(|&p| p) {
                pairs.push((i, end));
                i = end;
                continue;
            }
        }
        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }
    pairs
}

fn find_single_star_pairs(
    line: &str,
    protected: &[bool],
    styles: &[SpanStyle],
) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !protected[i]
            && !styles[i].marker
            && bytes[i] == b'*'
            && bytes.get(i + 1) != Some(&b'*')
            && (i == 0 || bytes[i - 1] != b'*')
        {
            let mut j = i + 1;
            let mut found = None;
            while j < bytes.len() {
                if !protected[j]
                    && !styles[j].marker
                    && bytes[j] == b'*'
                    && bytes.get(j + 1) != Some(&b'*')
                    && bytes[j - 1] != b'*'
                {
                    if j > i + 1 {
                        found = Some(j + 1);
                    }
                    break;
                }
                j += 1;
            }
            if let Some(end) = found {
                pairs.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    pairs
}
