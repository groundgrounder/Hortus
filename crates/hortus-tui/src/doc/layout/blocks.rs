// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Block layout emitters: frontmatter summary, Mermaid/math visuals & drawers, code surfaces.

use crate::doc::blocks::{CodeBlockInfo, DiagramBlockInfo, MathBlockInfo};
use crate::doc::layout::inline::wrap_plain_line;
use crate::doc::layout::inline::wrap_syntax_line;
use crate::doc::layout::{
    ImagePlacement, PlacementKind, RowKind, Slot, SpanStyle, StyledSpan, VisualRow, display_width,
};
use crate::graphics::diagram_ascii::render_mermaid_ascii_localized;
use crate::graphics::math_ascii::latex_to_unicode;
use crate::graphics::{AssetKind, RasterImage, Rasterizer};
use crate::i18n::{Key, Lang, tr};
use crate::theme::Palette;
use crate::tty::{CellMetrics, ImageAssetKey, ImageRegistry, Proto};
use hortus_document::code_syntax::scan_code_tokens;

pub(super) fn summarize_frontmatter(body: &[&str], lang: Lang) -> String {
    let mut parts = Vec::new();
    let mut date = None;
    for line in body {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("tags:") {
            let cleaned = rest
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\''))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !cleaned.is_empty() {
                parts.push(cleaned);
            }
        } else if let Some(rest) = trimmed.strip_prefix("title:") {
            let cleaned = rest.trim().trim_matches('"').trim_matches('\'');
            if !cleaned.is_empty() && parts.is_empty() {
                parts.push(cleaned.to_owned());
            }
        } else if let Some(rest) = trimmed.strip_prefix("date:") {
            let cleaned = rest.trim().trim_matches('"').trim_matches('\'');
            if !cleaned.is_empty() {
                date = Some(cleaned.to_owned());
            }
        }
    }
    if let Some(d) = date {
        parts.push(d);
    }
    if parts.is_empty() {
        tr(lang, Key::DrawerHeaderFrontmatter).to_owned()
    } else {
        parts.join("  ·  ")
    }
}

/// Shared right-edge reservation for an optional code-block language tag on the first row.
///
/// Consumed by both layout wrapping (`emit_code_surface`) and rendering (`render/document.rs`)
/// so the caret, mouse hit testing, and wrapped code lines stay aligned.
pub fn code_surface_tag_reserve(content_width: usize, lang: Option<&str>) -> usize {
    if let Some(tag) = lang {
        let tw = display_width(tag);
        if content_width > tw + 8 {
            return tw + 2;
        }
    }
    1
}

pub(super) fn emit_code_surface(
    cblock: &CodeBlockInfo,
    lines: &[&str],
    content_width: usize,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
    map_opener_to_body: bool,
) {
    let body_start = (cblock.start_line + 1).min(lines.len());
    let body_end_excl = if cblock.has_closing_fence {
        cblock.end_line
    } else {
        (cblock.end_line + 1).min(lines.len())
    };
    let body_lines = if body_start < body_end_excl {
        &lines[body_start..body_end_excl]
    } else {
        &[]
    };
    let lang_opt = (!cblock.lang.is_empty()).then_some(cblock.lang.as_str());
    if map_opener_to_body {
        line_to_first_vrow[cblock.start_line] = rows.len();
    }
    let indent_cols = 1usize;

    if body_lines.is_empty() {
        let target_line = (cblock.start_line + 1).min(cblock.end_line);
        if target_line < line_to_first_vrow.len() {
            line_to_first_vrow[target_line] = rows.len();
        }
        let mut row = VisualRow::new(
            RowKind::CodeSurface {
                lang: lang_opt.map(str::to_owned),
            },
            Some(target_line),
            indent_cols,
        );
        row.indent_cols = indent_cols;
        row.slots.push(Slot {
            source_line: target_line,
            byte_start: 0,
            byte_end: 0,
            col: indent_cols,
            width: 0,
            visible: true,
            table_cell: None,
            is_pending_space: false,
            is_cell_pad: false,
        });
        rows.push(row);
    } else {
        let open_raw = lines.get(cblock.start_line).copied().unwrap_or("");
        let (quote_depth, open_q_prefix) =
            hortus_document::code_syntax::blockquote_depth_and_prefix(open_raw);
        let open_line = &open_raw[open_q_prefix.len()..];
        let open_indent_len = open_line.bytes().take_while(|&b| b == b' ').count();
        let unquoted_lines: Vec<(&str, usize)> = body_lines
            .iter()
            .map(|l| {
                if quote_depth == 0 {
                    (*l, 0)
                } else if let Some(q_len) =
                    hortus_document::code_syntax::strip_n_quote_levels(l, quote_depth)
                {
                    (&l[q_len..], q_len)
                } else {
                    let q_len = hortus_document::code_syntax::strip_blockquote_prefix_len(l);
                    (&l[q_len..], q_len)
                }
            })
            .collect();
        let body_indent = if (1..=3).contains(&open_indent_len)
            && unquoted_lines
                .iter()
                .all(|(l, _)| l.is_empty() || l.starts_with(&open_line[..open_indent_len]))
        {
            &open_line[..open_indent_len]
        } else {
            ""
        };
        let stripped_lines: Vec<&str> = if body_indent.is_empty() {
            unquoted_lines.iter().map(|(l, _)| *l).collect()
        } else {
            unquoted_lines
                .iter()
                .map(|(l, _)| l.strip_prefix(body_indent).unwrap_or(l))
                .collect()
        };
        let token_spans = scan_code_tokens(&stripped_lines.join("\n"), lang_opt);
        let right_pad = code_surface_tag_reserve(content_width, lang_opt);
        let first_wrap_w = content_width.saturating_sub(indent_cols + right_pad).max(4);
        let body_wrap_w = content_width.saturating_sub(indent_cols + 1).max(4);
        let mut line_char_offset = 0usize;
        let mut emitted_lang = false;
        for (rel_idx, ((raw_unquoted, q_len), body_line)) in
            unquoted_lines.iter().zip(stripped_lines.iter()).enumerate()
        {
            let l = body_start + rel_idx;
            let byte_bias = q_len
                + if !body_indent.is_empty() && raw_unquoted.starts_with(body_indent) {
                    body_indent.len()
                } else {
                    0
                };
            line_to_first_vrow[l] = rows.len();
            let line_chars = body_line.chars().count();
            let before = rows.len();
            let line_first_w = if !emitted_lang {
                first_wrap_w
            } else {
                body_wrap_w
            };
            wrap_syntax_line(
                l,
                body_line,
                line_first_w,
                body_wrap_w,
                indent_cols,
                &token_spans,
                line_char_offset,
                line_chars,
                byte_bias,
                true,
                false,
                rows,
            );
            for r in &mut rows[before..] {
                r.kind = RowKind::CodeSurface { lang: None };
                r.indent_cols = indent_cols;
            }
            if !emitted_lang
                && let Some(first) = rows.get_mut(before)
                && let RowKind::CodeSurface { ref mut lang } = first.kind
            {
                *lang = lang_opt.map(str::to_owned);
                emitted_lang = true;
            }
            line_char_offset += line_chars + 1;
        }
    }
    if cblock.has_closing_fence && cblock.end_line < line_to_first_vrow.len() {
        line_to_first_vrow[cblock.end_line] = rows.len().saturating_sub(1);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_diagram_drawer(
    lines: &[&str],
    start_line: usize,
    end_line: usize,
    content_width: usize,
    lang: Lang,
    cursor_line: Option<usize>,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
) {
    let mut cap = VisualRow::new(
        RowKind::DrawerCaption {
            left: tr(lang, Key::DrawerHeaderDiagram).into(),
            right: tr(lang, Key::DrawerCloseHint).into(),
        },
        None,
        content_width,
    );
    cap.in_drawer = true;
    rows.push(cap);
    for l in start_line..=end_line {
        if l >= lines.len() {
            break;
        }
        line_to_first_vrow[l] = rows.len();
        let trimmed = lines[l].trim_start();
        let style = SpanStyle {
            marker: trimmed.starts_with("```") || trimmed.starts_with("~~~"),
            code_block: true,
            ..SpanStyle::default()
        };
        wrap_plain_line(
            l,
            lines[l],
            content_width.saturating_sub(2).max(4),
            1,
            style,
            true,
            cursor_line == Some(l),
            rows,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_math_drawer(
    lines: &[&str],
    start_line: usize,
    end_line: usize,
    content_width: usize,
    lang: Lang,
    cursor_line: usize,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
) {
    let mut cap = VisualRow::new(
        RowKind::DrawerCaption {
            left: tr(lang, Key::DrawerHeaderMath).into(),
            right: tr(lang, Key::DrawerCloseHint).into(),
        },
        None,
        content_width,
    );
    cap.in_drawer = true;
    rows.push(cap);
    for l in start_line..=end_line {
        if l >= lines.len() {
            break;
        }
        line_to_first_vrow[l] = rows.len();
        let style = SpanStyle {
            inline_math: true,
            marker: lines[l].trim() == "$$",
            ..SpanStyle::default()
        };
        wrap_plain_line(
            l,
            lines[l],
            content_width.saturating_sub(2).max(4),
            1,
            style,
            true,
            l == cursor_line,
            rows,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_diagram_visual(
    block: &DiagramBlockInfo,
    content_width: usize,
    proto: Proto,
    lang: Lang,
    cell_metrics: CellMetrics,
    image_registry: &mut ImageRegistry,
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    is_expanded_preview: bool,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let base_vrow = rows.len();
    let preview_source_line = (!is_expanded_preview).then_some(block.start_line);
    if !is_expanded_preview {
        let max_line = line_to_first_vrow.len() - 1;
        line_to_first_vrow[block.start_line..=block.end_line.min(max_line)].fill(base_vrow);
    }
    if proto.supports_images() && !palette.ansi {
        let logical_w =
            (content_width as f64 * (f64::from(cell_metrics.width_px) * 0.5)).clamp(260.0, 960.0);
        match rasterizer.rasterize_mermaid_fitted(
            &block.source,
            logical_w,
            content_width,
            20,
            cell_metrics,
            palette,
        ) {
            Ok((image, cols, img_rows)) => {
                push_block_image(
                    image,
                    cols,
                    img_rows,
                    PlacementKind::Mermaid,
                    AssetKind::Diagram,
                    &block.source,
                    logical_w.round() as u32,
                    block.start_line,
                    preview_source_line,
                    base_vrow,
                    content_width,
                    image_registry,
                    palette,
                    rows,
                    placements,
                );
                return;
            }
            Err(err) => {
                let msg = crate::i18n::format_diagram_error(lang, &err);
                rows.push(error_row(preview_source_line, &msg));
                return;
            }
        }
    }

    match render_mermaid_ascii_localized(&block.source, lang) {
        Ok(ascii_lines) => {
            for line in ascii_lines {
                let w = display_width(&line);
                let mut row = VisualRow::new(RowKind::AsciiDiagram, preview_source_line, w);
                row.indent_cols = 1;
                row.spans.push(StyledSpan {
                    text: line,
                    style: SpanStyle {
                        code_block: true,
                        ..SpanStyle::default()
                    },
                    width: w,
                    inline_image_idx: None,
                });
                rows.push(row);
            }
        }
        Err(_) => rows.push(error_row(
            preview_source_line,
            tr(lang, Key::UnsupportedDiagram),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_display_math_visual(
    block: &MathBlockInfo,
    content_width: usize,
    proto: Proto,
    lang: Lang,
    cell_metrics: CellMetrics,
    image_registry: &mut ImageRegistry,
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    is_expanded_preview: bool,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let base_vrow = rows.len();
    let preview_source_line = (!is_expanded_preview).then_some(block.start_line);
    if !is_expanded_preview {
        let max_line = line_to_first_vrow.len() - 1;
        line_to_first_vrow[block.start_line..=block.end_line.min(max_line)].fill(base_vrow);
    }
    if proto.supports_images() && !palette.ansi {
        match rasterizer.rasterize_math_fitted(
            &block.latex,
            true,
            content_width,
            6,
            cell_metrics,
            palette,
        ) {
            Ok((image, cols, img_rows)) => {
                push_block_image(
                    image,
                    cols,
                    img_rows,
                    PlacementKind::DisplayMath,
                    AssetKind::MathDisplay,
                    &block.latex,
                    1,
                    block.start_line,
                    preview_source_line,
                    base_vrow,
                    content_width,
                    image_registry,
                    palette,
                    rows,
                    placements,
                );
                return;
            }
            Err(err) => {
                let msg = crate::i18n::format_math_error(lang, &err);
                rows.push(error_row(preview_source_line, &msg));
                return;
            }
        }
    }
    let unicode = latex_to_unicode(&block.latex);
    let w = display_width(&unicode);
    let col_start = content_width.saturating_sub(w) / 2;
    let mut row = VisualRow::new(RowKind::AsciiMath, preview_source_line, w);
    row.indent_cols = col_start;
    row.spans.push(StyledSpan {
        text: unicode,
        style: SpanStyle {
            inline_math: true,
            ..SpanStyle::default()
        },
        width: w,
        inline_image_idx: None,
    });
    rows.push(row);
}

#[allow(clippy::too_many_arguments)]
fn push_block_image(
    image: std::sync::Arc<RasterImage>,
    cols: u16,
    img_rows: u16,
    kind: PlacementKind,
    asset_kind: AssetKind,
    content: &str,
    logical_width_key: u32,
    placement_source_line: usize,
    row_source_line: Option<usize>,
    base_vrow: usize,
    content_width: usize,
    image_registry: &mut ImageRegistry,
    palette: &Palette,
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let image_id = image_registry.id_for(ImageAssetKey::new(
        asset_kind,
        content,
        image.width_px,
        image.height_px,
        logical_width_key,
        palette.cache_fingerprint(),
    ));
    let placement_id = next_placement_id_for(placements, image_id);
    let placement_idx = placements.len();
    let col_start = content_width.saturating_sub(cols as usize) / 2;
    placements.push(ImagePlacement {
        image_id,
        placement_id,
        kind,
        source_line: placement_source_line,
        vrow_start: base_vrow,
        col_start,
        cols,
        rows: img_rows,
        image,
    });
    for r in 0..img_rows as usize {
        let mut row = VisualRow::new(
            RowKind::ImageSlice {
                placement_idx,
                img_row: r,
            },
            row_source_line,
            cols as usize,
        );
        row.indent_cols = col_start;
        rows.push(row);
    }
}

pub(super) fn next_placement_id_for(placements: &[ImagePlacement], image_id: u32) -> u32 {
    let count = placements.iter().filter(|p| p.image_id == image_id).count() as u32;
    count + 1
}

fn error_row(source_line: Option<usize>, msg: &str) -> VisualRow {
    let w = display_width(msg);
    let mut row = VisualRow::new(RowKind::Text, source_line, w);
    row.spans.push(StyledSpan {
        text: msg.to_owned(),
        style: SpanStyle {
            error: true,
            ..SpanStyle::default()
        },
        width: w,
        inline_image_idx: None,
    });
    row
}
