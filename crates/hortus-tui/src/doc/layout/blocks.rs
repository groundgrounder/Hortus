// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Block layout emitters: frontmatter summary, Mermaid/math visuals & drawers, code surfaces.

use crate::doc::blocks::{CodeBlockInfo, DiagramBlockInfo, MathBlockInfo};
use crate::doc::layout::inline::{wrap_plain_line, wrap_syntax_line};
use crate::doc::layout::{
    CELL_PX_H, CELL_PX_W, ImagePlacement, PlacementKind, RowKind, Slot, SpanStyle, StyledSpan,
    VisualRow, display_width,
};
use crate::graphics::diagram_ascii::render_mermaid_ascii;
use crate::graphics::math_ascii::latex_to_unicode;
use crate::graphics::{RasterImage, Rasterizer};
use crate::i18n::{Key, Lang, tr};
use crate::theme::Palette;
use crate::tty::Proto;
use hortus_document::code_syntax::scan_code_tokens;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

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

pub(super) fn emit_code_surface(
    cblock: &CodeBlockInfo,
    lines: &[&str],
    content_width: usize,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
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
    line_to_first_vrow[cblock.start_line] = rows.len();

    if body_lines.is_empty() {
        let target_line = (cblock.start_line + 1).min(cblock.end_line);
        if target_line < line_to_first_vrow.len() {
            line_to_first_vrow[target_line] = rows.len();
        }
        rows.push(VisualRow::new(
            RowKind::CodeSurface {
                lang: lang_opt.map(str::to_owned),
            },
            Some(target_line),
            0,
        ));
    } else {
        let token_spans = scan_code_tokens(&body_lines.join("\n"), lang_opt);
        let wrap_w = content_width.saturating_sub(2).max(12);
        let mut line_char_offset = 0usize;
        let mut emitted_lang = false;
        for (rel_idx, body_line) in body_lines.iter().enumerate() {
            let l = body_start + rel_idx;
            line_to_first_vrow[l] = rows.len();
            let line_chars = body_line.chars().count();
            let before = rows.len();
            wrap_syntax_line(
                l,
                body_line,
                wrap_w,
                &token_spans,
                line_char_offset,
                line_chars,
                true,
                false,
                rows,
            );
            for r in &mut rows[before..] {
                r.kind = RowKind::CodeSurface { lang: None };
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
    if cblock.end_line < line_to_first_vrow.len() {
        line_to_first_vrow[cblock.end_line] = rows.len().saturating_sub(1);
    }
}

pub(super) fn emit_diagram_drawer(
    lines: &[&str],
    start_line: usize,
    end_line: usize,
    content_width: usize,
    lang: Lang,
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
            content_width.saturating_sub(2).max(12),
            style,
            true,
            false,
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
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    map_lines: bool,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let base_vrow = rows.len();
    if map_lines {
        let max_line = line_to_first_vrow.len() - 1;
        line_to_first_vrow[block.start_line..=block.end_line.min(max_line)].fill(base_vrow);
    }
    if proto.supports_images() {
        let logical_w = (content_width as f64 * 8.0).clamp(260.0, 960.0);
        match rasterizer.rasterize_mermaid(&block.source, logical_w, palette) {
            Ok(image) => {
                push_block_image(
                    image,
                    PlacementKind::Mermaid,
                    "mermaid",
                    &block.source,
                    block.start_line,
                    base_vrow,
                    content_width,
                    20,
                    "diagram",
                    rows,
                    placements,
                );
                return;
            }
            Err(err) => {
                let msg = format!(
                    "{}: {}",
                    tr(lang, Key::DiagramErrorPrefix),
                    first_line(&err)
                );
                rows.push(error_row(block.start_line, &msg));
                return;
            }
        }
    }

    match render_mermaid_ascii(&block.source) {
        Ok(ascii_lines) => {
            for line in ascii_lines {
                let w = display_width(&line);
                let mut row = VisualRow::new(RowKind::AsciiDiagram, Some(block.start_line), w);
                row.spans.push(StyledSpan {
                    text: line,
                    style: SpanStyle {
                        code_block: true,
                        ..SpanStyle::default()
                    },
                    width: w,
                    inline_image_idx: None,
                });
                row.slots.push(Slot {
                    source_line: block.start_line,
                    byte_start: 0,
                    byte_end: 0,
                    col: 0,
                    width: w.max(1),
                    visible: true,
                });
                rows.push(row);
            }
        }
        Err(_) => rows.push(error_row(
            block.start_line,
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
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    map_lines: bool,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let base_vrow = rows.len();
    if map_lines {
        let max_line = line_to_first_vrow.len() - 1;
        line_to_first_vrow[block.start_line..=block.end_line.min(max_line)].fill(base_vrow);
    }
    if proto.supports_images() {
        match rasterizer.rasterize_math(&block.latex, true, palette) {
            Ok(image) => {
                push_block_image(
                    image,
                    PlacementKind::DisplayMath,
                    "math-d",
                    &block.latex,
                    block.start_line,
                    base_vrow,
                    content_width,
                    6,
                    &block.latex,
                    rows,
                    placements,
                );
                return;
            }
            Err(err) => {
                let msg = format!("{}: {}", tr(lang, Key::MathErrorPrefix), first_line(&err));
                rows.push(error_row(block.start_line, &msg));
                return;
            }
        }
    }
    let unicode = latex_to_unicode(&block.latex);
    let w = display_width(&unicode);
    let col_start = content_width.saturating_sub(w) / 2;
    let mut row = VisualRow::new(RowKind::AsciiMath, Some(block.start_line), w);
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
    row.slots.push(Slot {
        source_line: block.start_line,
        byte_start: 0,
        byte_end: 0,
        col: col_start,
        width: w.max(1),
        visible: true,
    });
    rows.push(row);
}

#[allow(clippy::too_many_arguments)]
fn push_block_image(
    image: std::sync::Arc<RasterImage>,
    kind: PlacementKind,
    id_prefix: &str,
    hash_src: &str,
    source_line: usize,
    base_vrow: usize,
    content_width: usize,
    max_rows: u16,
    label: &str,
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let (cols, img_rows) = fit_block_cells(&image, content_width, max_rows);
    let placement_idx = placements.len();
    let col_start = content_width.saturating_sub(cols as usize) / 2;
    placements.push(ImagePlacement {
        image_id: stable_image_id(id_prefix, hash_src),
        placement_id: (placement_idx as u32) + 1,
        kind,
        source_line,
        vrow_start: base_vrow,
        col_start,
        cols,
        rows: img_rows,
        inline: false,
        image,
        label: label.to_owned(),
    });
    for r in 0..img_rows as usize {
        let mut row = VisualRow::new(
            RowKind::ImageSlice {
                placement_idx,
                img_row: r,
            },
            Some(source_line),
            cols as usize,
        );
        row.indent_cols = col_start;
        row.slots.push(Slot {
            source_line,
            byte_start: 0,
            byte_end: 0,
            col: col_start,
            width: cols as usize,
            visible: true,
        });
        rows.push(row);
    }
}

fn error_row(line: usize, msg: &str) -> VisualRow {
    let w = display_width(msg);
    let mut row = VisualRow::new(RowKind::Text, Some(line), w);
    row.spans.push(StyledSpan {
        text: msg.to_owned(),
        style: SpanStyle {
            error: true,
            ..SpanStyle::default()
        },
        width: w,
        inline_image_idx: None,
    });
    row.slots.push(Slot {
        source_line: line,
        byte_start: 0,
        byte_end: 0,
        col: 0,
        width: w.max(1),
        visible: true,
    });
    row
}

fn fit_block_cells(image: &RasterImage, max_cols: usize, max_rows: u16) -> (u16, u16) {
    let nat_cols = (image.width_px as f32 / CELL_PX_W).ceil().max(1.0);
    let nat_rows = (image.height_px as f32 / CELL_PX_H).ceil().max(1.0);
    let (max_c, max_r) = (max_cols.max(8) as f32, max_rows.max(1) as f32);
    let mut scale = 1.0_f32;
    if nat_cols > max_c {
        scale = scale.min(max_c / nat_cols);
    }
    if nat_rows * scale > max_r {
        scale = scale.min(max_r / nat_rows);
    }
    (
        (nat_cols * scale).round().clamp(1.0, max_c) as u16,
        (nat_rows * scale).round().clamp(1.0, max_r) as u16,
    )
}

pub(super) fn fit_inline_math_cols(image: &RasterImage, max_cols: usize) -> u16 {
    let aspect = image.width_px as f32 / image.height_px.max(1) as f32;
    ((aspect * 2.0).ceil().max(2.0) as usize).min(max_cols.max(2)) as u16
}

pub(super) fn stable_image_id(kind: &str, content: &str) -> u32 {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    content.hash(&mut hasher);
    ((hasher.finish() & 0x00FF_FFFF) as u32).max(1)
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}
