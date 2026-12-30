// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Single-column live preview layout with bidirectional `SourcePos <-> VisualPos` mapping.

mod blocks;
mod inline;
mod table;

pub use crate::doc::blocks::{CodeBlockInfo, DiagramBlockInfo, MathBlockInfo};
pub use crate::ui::{display_width, grapheme_width};

use crate::doc::blocks::ScannedBlocks;
use crate::doc::{Mode, PendingTableSpace, SourcePos};
use crate::graphics::Rasterizer;
use crate::i18n::{Key, Lang, tr};
use crate::theme::Palette;
use crate::tty::Proto;
use blocks::{
    emit_code_surface, emit_diagram_drawer, emit_diagram_visual, emit_display_math_visual,
    summarize_frontmatter,
};
use hortus_document::code_syntax::{SyntaxTokenKind, scan_code_tokens};
use hortus_document::table_model::detect_tables_in_lines;
use inline::{
    build_plain_slots, heading_prefix, layout_markdown_line, wrap_plain_line, wrap_syntax_line,
};
use std::sync::Arc;
use table::emit_booktabs_table;

pub const CELL_PX_W: f32 = 16.0;
pub const CELL_PX_H: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct VisualPos {
    pub vrow: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SpanStyle {
    pub heading: u8,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub inline_code: bool,
    pub wiki_link: bool,
    pub inline_math: bool,
    pub marker: bool,
    pub highlight: bool,
    pub code_block: bool,
    pub syntax: Option<SyntaxTokenKind>,
    pub focused_cell: bool,
    pub frontmatter: bool,
    pub error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSpan {
    pub text: String,
    pub style: SpanStyle,
    pub width: usize,
    pub inline_image_idx: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub source_line: usize,
    pub byte_start: usize,
    pub byte_end: usize,
    pub col: usize,
    pub width: usize,
    pub visible: bool,
}

#[derive(Clone, Debug)]
pub enum RowKind {
    Text,
    ScaledHeading {
        text: String,
        level: u8,
    },
    ScaledHeadingContinuation,
    ImageSlice {
        placement_idx: usize,
        img_row: usize,
    },
    CodeSurface {
        lang: Option<String>,
    },
    TableRow {
        is_header: bool,
    },
    TableRule,
    DrawerCaption {
        left: String,
        right: String,
    },
    FrontmatterSummary {
        summary: String,
    },
    AsciiDiagram,
    AsciiMath,
}

#[derive(Clone, Debug)]
pub struct VisualRow {
    pub kind: RowKind,
    pub source_line: Option<usize>,
    pub spans: Vec<StyledSpan>,
    pub slots: Vec<Slot>,
    pub total_width: usize,
    pub indent_cols: usize,
    pub in_drawer: bool,
    pub in_active_line: bool,
}

impl VisualRow {
    pub(crate) fn new(kind: RowKind, source_line: Option<usize>, total_width: usize) -> Self {
        Self {
            kind,
            source_line,
            spans: Vec::new(),
            slots: Vec::new(),
            total_width,
            indent_cols: 0,
            in_drawer: false,
            in_active_line: false,
        }
    }

    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

#[derive(Clone, Debug)]
pub struct ImagePlacement {
    pub image_id: u32,
    pub placement_id: u32,
    pub kind: PlacementKind,
    pub source_line: usize,
    pub vrow_start: usize,
    pub col_start: usize,
    pub cols: u16,
    pub rows: u16,
    pub inline: bool,
    pub image: Arc<crate::graphics::RasterImage>,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementKind {
    Mermaid,
    DisplayMath,
    InlineMath,
}

pub struct VisualLayout {
    pub rows: Vec<VisualRow>,
    pub placements: Vec<ImagePlacement>,
    pub line_to_first_vrow: Vec<usize>,
    pub diagrams: Vec<DiagramBlockInfo>,
    pub content_width: usize,
    pub mode: Mode,
    pub proto: Proto,
    pub active_diagram_drawer: Option<usize>,
}

impl VisualLayout {
    pub fn total_rows(&self) -> usize {
        self.rows.len()
    }

    pub fn diagram_index_at_line(&self, line: usize) -> Option<usize> {
        self.diagrams
            .iter()
            .position(|b| line >= b.start_line && line <= b.end_line)
    }

    pub fn source_to_visual(&self, pos: SourcePos) -> VisualPos {
        let line = pos
            .line
            .min(self.line_to_first_vrow.len().saturating_sub(1));
        let mut best_exact: Option<VisualPos> = None;
        let mut best_prefix: Option<(usize, VisualPos)> = None;
        let mut last_line_row: Option<(usize, usize)> = None;

        for (vrow, row) in self.rows.iter().enumerate() {
            if row.source_line == Some(line) && !matches!(row.kind, RowKind::DrawerCaption { .. }) {
                last_line_row = Some((vrow, row.total_width));
            }
            for slot in &row.slots {
                if slot.source_line != line {
                    continue;
                }
                if slot.visible && slot.byte_start == pos.byte_col {
                    return VisualPos {
                        vrow,
                        col: slot.col,
                    };
                }
                if slot.byte_start <= pos.byte_col && pos.byte_col < slot.byte_end {
                    best_exact = Some(VisualPos {
                        vrow,
                        col: slot.col,
                    });
                } else if slot.byte_end <= pos.byte_col {
                    let cand = (
                        slot.byte_end,
                        VisualPos {
                            vrow,
                            col: slot.col + slot.width,
                        },
                    );
                    if best_prefix.is_none_or(|(b, _)| cand.0 >= b) {
                        best_prefix = Some(cand);
                    }
                }
            }
        }
        if let Some(exact) = best_exact {
            return exact;
        }
        if let Some((_, prefix_pos)) = best_prefix {
            return prefix_pos;
        }
        if let Some((vrow, width)) = last_line_row {
            return VisualPos { vrow, col: width };
        }
        let fallback_vrow = self
            .line_to_first_vrow
            .get(line)
            .copied()
            .unwrap_or(0)
            .min(self.rows.len().saturating_sub(1));
        VisualPos {
            vrow: fallback_vrow,
            col: 0,
        }
    }

    pub fn visual_to_source(&self, vpos: VisualPos) -> SourcePos {
        if self.rows.is_empty() {
            return SourcePos::default();
        }
        let vrow = vpos.vrow.min(self.rows.len() - 1);
        let row = &self.rows[vrow];
        let mut best_visible: Option<&Slot> = None;
        for slot in &row.slots {
            if !slot.visible {
                continue;
            }
            if vpos.col >= slot.col && vpos.col < slot.col + slot.width.max(1) {
                return SourcePos {
                    line: slot.source_line,
                    byte_col: slot.byte_start,
                };
            }
            if slot.col <= vpos.col {
                best_visible = Some(slot);
            }
        }
        if let Some(slot) = best_visible {
            return SourcePos {
                line: slot.source_line,
                byte_col: slot.byte_end,
            };
        }
        if let Some(first) = row.slots.iter().find(|s| s.visible) {
            return SourcePos {
                line: first.source_line,
                byte_col: first.byte_start,
            };
        }
        SourcePos {
            line: row.source_line.unwrap_or(0),
            byte_col: 0,
        }
    }

    pub fn move_vertical(
        &self,
        cursor: SourcePos,
        delta: isize,
        preferred_col: &mut Option<usize>,
    ) -> SourcePos {
        if self.rows.is_empty() {
            return cursor;
        }
        let cur = self.source_to_visual(cursor);
        let target_col = *preferred_col.get_or_insert(cur.col);
        let mut next_vrow = if delta < 0 {
            cur.vrow.saturating_sub(delta.unsigned_abs())
        } else {
            cur.vrow
                .saturating_add(delta as usize)
                .min(self.rows.len() - 1)
        };
        let step: isize = if delta < 0 { -1 } else { 1 };
        while next_vrow != cur.vrow {
            let row = &self.rows[next_vrow];
            if row.source_line.is_some()
                && !matches!(
                    row.kind,
                    RowKind::ScaledHeadingContinuation
                        | RowKind::DrawerCaption { .. }
                        | RowKind::TableRule
                )
            {
                let mut pos = self.visual_to_source(VisualPos {
                    vrow: next_vrow,
                    col: target_col,
                });
                if matches!(
                    row.kind,
                    RowKind::ImageSlice { .. }
                        | RowKind::AsciiDiagram
                        | RowKind::AsciiMath
                        | RowKind::FrontmatterSummary { .. }
                ) {
                    pos.byte_col = 0;
                }
                return pos;
            }
            if step < 0 {
                if next_vrow == 0 {
                    break;
                }
                next_vrow -= 1;
            } else {
                if next_vrow + 1 >= self.rows.len() {
                    break;
                }
                next_vrow += 1;
            }
        }
        cursor
    }
}

pub struct LayoutParams<'a> {
    pub text: &'a str,
    pub mode: Mode,
    pub proto: Proto,
    pub lang: Lang,
    pub cursor: SourcePos,
    pub is_mmd: bool,
    pub syntax_lang: Option<&'a str>,
    pub pending_table_space: Option<PendingTableSpace>,
    pub content_width: usize,
    pub diagram_drawer_collapsed: Option<usize>,
    pub osc66_heading_scale: bool,
    pub palette: &'a Palette,
    pub rasterizer: &'a mut Rasterizer,
}

pub fn build_visual_layout(params: LayoutParams<'_>) -> VisualLayout {
    let text = params.text;
    let lines: Vec<&str> = text.split('\n').collect();
    let line_count = lines.len().max(1);
    let content_width = params.content_width.max(20);
    let mut rows = Vec::new();
    let mut placements = Vec::new();
    let mut line_to_first_vrow = vec![0; line_count];

    if params.mode == Mode::Source {
        for (line_idx, line_text) in lines.iter().enumerate() {
            line_to_first_vrow[line_idx] = rows.len();
            wrap_plain_line(
                line_idx,
                line_text,
                content_width,
                SpanStyle::default(),
                false,
                line_idx == params.cursor.line,
                &mut rows,
            );
        }
        return VisualLayout {
            rows,
            placements,
            line_to_first_vrow,
            diagrams: Vec::new(),
            content_width,
            mode: params.mode,
            proto: params.proto,
            active_diagram_drawer: None,
        };
    }

    if params.is_mmd {
        let block = DiagramBlockInfo {
            block_index: 0,
            start_line: 0,
            end_line: line_count.saturating_sub(1),
            source: text.to_owned(),
        };
        let show_drawer = params.mode == Mode::Edit && params.diagram_drawer_collapsed != Some(0);
        if show_drawer {
            emit_diagram_drawer(
                &lines,
                0,
                block.end_line,
                content_width,
                params.lang,
                &mut line_to_first_vrow,
                &mut rows,
            );
        }
        emit_diagram_visual(
            &block,
            content_width,
            params.proto,
            params.lang,
            params.palette,
            params.rasterizer,
            !show_drawer,
            &mut line_to_first_vrow,
            &mut rows,
            &mut placements,
        );
        return VisualLayout {
            rows,
            placements,
            line_to_first_vrow,
            diagrams: vec![block],
            content_width,
            mode: params.mode,
            proto: params.proto,
            active_diagram_drawer: show_drawer.then_some(0),
        };
    }

    if let Some(syntax_lang) = params.syntax_lang {
        let token_spans = scan_code_tokens(text, Some(syntax_lang));
        let mut line_char_offset = 0usize;
        for (line_idx, line_text) in lines.iter().enumerate() {
            line_to_first_vrow[line_idx] = rows.len();
            let line_chars = line_text.chars().count();
            wrap_syntax_line(
                line_idx,
                line_text,
                content_width,
                &token_spans,
                line_char_offset,
                line_chars,
                false,
                params.mode == Mode::Edit && line_idx == params.cursor.line,
                &mut rows,
            );
            line_char_offset += line_chars + 1;
        }
        return VisualLayout {
            rows,
            placements,
            line_to_first_vrow,
            diagrams: Vec::new(),
            content_width,
            mode: params.mode,
            proto: params.proto,
            active_diagram_drawer: None,
        };
    }

    let scanned = ScannedBlocks::scan(text, &lines);
    let table_excluded = scanned.table_excluded(lines.len());
    let tables = detect_tables_in_lines(&lines, &table_excluded);

    let mut active_diagram_drawer = None;
    let mut line_idx = 0usize;
    while line_idx < lines.len() {
        if line_idx == 0
            && let Some(fm_end) = scanned.frontmatter_end
        {
            if params.mode == Mode::Edit && params.cursor.line <= fm_end {
                for l in 0..=fm_end {
                    line_to_first_vrow[l] = rows.len();
                    let style = SpanStyle {
                        frontmatter: true,
                        marker: matches!(lines[l].trim(), "---" | "..."),
                        ..SpanStyle::default()
                    };
                    wrap_plain_line(
                        l,
                        lines[l],
                        content_width,
                        style,
                        true,
                        l == params.cursor.line,
                        &mut rows,
                    );
                }
            } else {
                let summary = summarize_frontmatter(&lines[1..fm_end], params.lang);
                let w = display_width(&summary);
                let vrow_idx = rows.len();
                line_to_first_vrow[0..=fm_end].fill(vrow_idx);
                let mut row = VisualRow::new(
                    RowKind::FrontmatterSummary {
                        summary: summary.clone(),
                    },
                    Some(0),
                    w,
                );
                row.spans.push(StyledSpan {
                    text: summary,
                    style: SpanStyle {
                        frontmatter: true,
                        marker: true,
                        ..SpanStyle::default()
                    },
                    width: w,
                    inline_image_idx: None,
                });
                row.slots.push(Slot {
                    source_line: 0,
                    byte_start: 0,
                    byte_end: lines[0].len(),
                    col: 0,
                    width: w.max(1),
                    visible: true,
                });
                rows.push(row);
            }
            line_idx = fm_end + 1;
            continue;
        }

        if let Some((diag_idx, block)) = scanned
            .diagrams
            .iter()
            .enumerate()
            .find(|(_, b)| b.start_line == line_idx)
        {
            let cursor_in =
                params.cursor.line >= block.start_line && params.cursor.line <= block.end_line;
            let show_drawer = params.mode == Mode::Edit
                && cursor_in
                && params.diagram_drawer_collapsed != Some(diag_idx);
            if show_drawer {
                active_diagram_drawer = Some(diag_idx);
                emit_diagram_drawer(
                    &lines,
                    block.start_line,
                    block.end_line,
                    content_width,
                    params.lang,
                    &mut line_to_first_vrow,
                    &mut rows,
                );
            }
            emit_diagram_visual(
                block,
                content_width,
                params.proto,
                params.lang,
                params.palette,
                params.rasterizer,
                !show_drawer,
                &mut line_to_first_vrow,
                &mut rows,
                &mut placements,
            );
            line_idx = block.end_line + 1;
            continue;
        }

        if let Some(mblock) = scanned
            .display_math
            .iter()
            .find(|m| m.start_line == line_idx)
        {
            let show_source = params.mode == Mode::Edit
                && params.cursor.line >= mblock.start_line
                && params.cursor.line <= mblock.end_line;
            if show_source {
                let mut cap = VisualRow::new(
                    RowKind::DrawerCaption {
                        left: tr(params.lang, Key::DrawerHeaderMath).into(),
                        right: tr(params.lang, Key::DrawerCloseHint).into(),
                    },
                    None,
                    content_width,
                );
                cap.in_drawer = true;
                rows.push(cap);
                for l in mblock.start_line..=mblock.end_line {
                    line_to_first_vrow[l] = rows.len();
                    let style = SpanStyle {
                        inline_math: true,
                        marker: lines[l].trim() == "$$",
                        ..SpanStyle::default()
                    };
                    wrap_plain_line(
                        l,
                        lines[l],
                        content_width,
                        style,
                        true,
                        l == params.cursor.line,
                        &mut rows,
                    );
                }
            }
            emit_display_math_visual(
                mblock,
                content_width,
                params.proto,
                params.lang,
                params.palette,
                params.rasterizer,
                !show_source,
                &mut line_to_first_vrow,
                &mut rows,
                &mut placements,
            );
            line_idx = mblock.end_line + 1;
            continue;
        }

        if let Some(cblock) = scanned
            .code_blocks
            .iter()
            .find(|c| c.start_line == line_idx)
        {
            emit_code_surface(
                cblock,
                &lines,
                content_width,
                &mut line_to_first_vrow,
                &mut rows,
            );
            line_idx = cblock.end_line + 1;
            continue;
        }

        if let Some(table) = tables.iter().find(|t| t.start_line == line_idx) {
            emit_booktabs_table(
                table,
                &lines,
                params.mode,
                params.cursor,
                params.pending_table_space,
                content_width,
                &mut line_to_first_vrow,
                &mut rows,
            );
            line_idx = table.end_line + 1;
            continue;
        }

        let is_cursor_line = params.mode == Mode::Edit && line_idx == params.cursor.line;
        line_to_first_vrow[line_idx] = rows.len();
        let line_text = lines[line_idx];
        let line_inline_math: Vec<_> = scanned
            .inline_math
            .iter()
            .filter(|m| m.line == line_idx)
            .collect();

        if !is_cursor_line
            && params.osc66_heading_scale
            && params.proto.supports_osc66()
            && let Some((level, prefix_len)) = heading_prefix(line_text)
            && level == 1
        {
            let inner = &line_text[prefix_len..];
            let w = display_width(inner);
            let mut row = VisualRow::new(
                RowKind::ScaledHeading {
                    text: inner.to_owned(),
                    level,
                },
                Some(line_idx),
                w,
            );
            row.spans.push(StyledSpan {
                text: inner.to_owned(),
                style: SpanStyle {
                    heading: level,
                    bold: true,
                    ..SpanStyle::default()
                },
                width: w,
                inline_image_idx: None,
            });
            row.slots = build_plain_slots(line_idx, line_text, prefix_len);
            rows.push(row);
            rows.push(VisualRow::new(
                RowKind::ScaledHeadingContinuation,
                Some(line_idx),
                0,
            ));
            line_idx += 1;
            continue;
        }

        layout_markdown_line(
            line_idx,
            line_text,
            is_cursor_line,
            &line_inline_math,
            content_width,
            params.proto,
            params.palette,
            params.rasterizer,
            &mut rows,
            &mut placements,
        );
        line_idx += 1;
    }

    if rows.is_empty() {
        let mut empty = VisualRow::new(RowKind::Text, Some(0), 0);
        empty.in_active_line = true;
        rows.push(empty);
    }

    VisualLayout {
        rows,
        placements,
        line_to_first_vrow,
        diagrams: scanned.diagrams,
        content_width,
        mode: params.mode,
        proto: params.proto,
        active_diagram_drawer,
    }
}

pub fn ensure_cursor_visible(
    layout: &VisualLayout,
    cursor: SourcePos,
    scroll_row: &mut usize,
    viewport_rows: usize,
) {
    if viewport_rows == 0 {
        return;
    }
    let cur = layout.source_to_visual(cursor);
    if cur.vrow < *scroll_row {
        *scroll_row = cur.vrow;
    } else if cur.vrow >= *scroll_row + viewport_rows {
        *scroll_row = cur.vrow + 1 - viewport_rows;
    }
    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
    *scroll_row = (*scroll_row).min(max_scroll);
}

pub fn preserve_anchor_scroll(
    old_layout: &VisualLayout,
    old_scroll: usize,
    anchor_line: usize,
    new_layout: &VisualLayout,
    viewport_rows: usize,
) -> usize {
    let old_vrow = old_layout
        .line_to_first_vrow
        .get(anchor_line)
        .copied()
        .unwrap_or(0);
    let screen_offset = old_vrow
        .saturating_sub(old_scroll)
        .min(viewport_rows.saturating_sub(1));
    let new_vrow = new_layout
        .line_to_first_vrow
        .get(anchor_line)
        .copied()
        .unwrap_or(0);
    let max_scroll = new_layout.total_rows().saturating_sub(viewport_rows.max(1));
    new_vrow.saturating_sub(screen_offset).min(max_scroll)
}

#[cfg(test)]
mod tests;
