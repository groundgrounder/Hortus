// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Single-column live preview layout with bidirectional `SourcePos <-> VisualPos` mapping.

mod blocks;
mod cache;
mod inline;
mod inline_parse;
mod nav;
mod table;

pub use crate::doc::blocks::{CodeBlockInfo, DiagramBlockInfo, MathBlockInfo};
pub use crate::ui::{display_width, grapheme_width};
pub use blocks::code_surface_tag_reserve;
pub use cache::{LayoutCacheKey, VisualLayoutCache};

use crate::doc::blocks::ScannedBlocks;
use crate::doc::cache::ParsedDoc;
use crate::doc::{DrawerId, Mode, PendingTableSpace, SourcePos};
use crate::graphics::Rasterizer;
use crate::i18n::Lang;
use crate::theme::Palette;
use crate::tty::{CellMetrics, ImageRegistry, Proto};
use blocks::{
    emit_code_surface, emit_diagram_drawer, emit_diagram_visual, emit_display_math_visual,
    emit_math_drawer, summarize_frontmatter,
};
use hortus_document::DocumentKind;
use hortus_document::code_syntax::{SyntaxTokenKind, scan_code_tokens};
use hortus_document::table_model::detect_tables_in_lines;
use inline::{layout_markdown_line, layout_scaled_heading, wrap_plain_line, wrap_syntax_line};
use inline_parse::heading_prefix;
use std::sync::Arc;
use table::emit_booktabs_table;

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
    pub table_cell: Option<(usize, usize, usize)>,
    pub is_pending_space: bool,
    pub is_cell_pad: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldableBlock {
    pub id: DrawerId,
    pub start_line: usize,
    pub end_line: usize,
    pub vrow_start: usize,
    pub vrow_end: usize,
    pub collapsed: bool,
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
    pub image: Arc<crate::graphics::RasterImage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementKind {
    Mermaid,
    DisplayMath,
    InlineMath,
}

#[derive(Clone)]
pub struct VisualLayout {
    pub rows: Vec<VisualRow>,
    pub placements: Vec<ImagePlacement>,
    pub line_to_first_vrow: Vec<usize>,
    pub diagrams: Vec<DiagramBlockInfo>,
    pub math_blocks: Vec<MathBlockInfo>,
    pub frontmatter_end: Option<usize>,
    pub foldables: Vec<FoldableBlock>,
    pub content_width: usize,
    pub active_drawer: Option<DrawerId>,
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

    pub fn block_range_for_drawer(&self, id: DrawerId) -> Option<(usize, usize)> {
        match id {
            DrawerId::Diagram(idx) => self.diagrams.get(idx).map(|b| (b.start_line, b.end_line)),
            DrawerId::Math(idx) => self
                .math_blocks
                .get(idx)
                .map(|b| (b.start_line, b.end_line)),
            DrawerId::Frontmatter => self.frontmatter_end.map(|e| (0, e)),
        }
    }
}

pub struct LayoutParams<'a> {
    pub text: &'a str,
    pub mode: Mode,
    pub proto: Proto,
    pub lang: Lang,
    pub cursor: SourcePos,
    pub kind: DocumentKind,
    pub syntax_lang: Option<&'a str>,
    pub active_table_cell: Option<(usize, usize, usize)>,
    pub pending_table_space: Option<PendingTableSpace>,
    pub content_width: usize,
    pub collapsed_drawer: Option<DrawerId>,
    pub vim_drawer_opt_in: bool,
    pub expanded_drawer: Option<DrawerId>,
    pub osc66_heading_scale: bool,
    pub cell_metrics: CellMetrics,
    pub image_registry: &'a mut ImageRegistry,
    pub palette: &'a Palette,
    pub rasterizer: &'a mut Rasterizer,
    pub parsed: Option<&'a ParsedDoc>,
}

pub fn build_visual_layout(params: LayoutParams<'_>) -> VisualLayout {
    let text = params.parsed.map_or(params.text, |p| p.text.as_ref());
    let lines: Vec<&str> = params
        .parsed
        .map_or_else(|| text.split('\n').collect(), ParsedDoc::lines);
    let line_count = lines.len().max(1);
    let content_width = params.content_width.max(4);
    let mut rows = Vec::new();
    let mut placements = Vec::new();
    let mut foldables = Vec::new();
    let mut line_to_first_vrow = vec![0; line_count];

    if params.mode == Mode::Source {
        for (line_idx, line_text) in lines.iter().enumerate() {
            line_to_first_vrow[line_idx] = rows.len();
            wrap_plain_line(
                line_idx,
                line_text,
                content_width,
                0,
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
            math_blocks: Vec::new(),
            frontmatter_end: None,
            foldables,
            content_width,
            active_drawer: None,
        };
    }

    if params.kind == DocumentKind::Mermaid {
        let block = DiagramBlockInfo {
            start_line: 0,
            end_line: line_count.saturating_sub(1),
            source: text.to_owned(),
            has_closing_fence: false,
        };
        let show_drawer = params.mode == Mode::Edit;
        if show_drawer {
            emit_diagram_drawer(
                &lines,
                0,
                block.end_line,
                content_width,
                params.lang,
                Some(params.cursor.line),
                &mut line_to_first_vrow,
                &mut rows,
            );
        }
        emit_diagram_visual(
            &block,
            content_width,
            params.proto,
            params.lang,
            params.cell_metrics,
            params.image_registry,
            params.palette,
            params.rasterizer,
            show_drawer,
            &mut line_to_first_vrow,
            &mut rows,
            &mut placements,
        );
        return VisualLayout {
            rows,
            placements,
            line_to_first_vrow,
            diagrams: vec![block],
            math_blocks: Vec::new(),
            frontmatter_end: None,
            foldables,
            content_width,
            active_drawer: None,
        };
    }

    if params.kind == DocumentKind::PlainText {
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
                    content_width,
                    0,
                    &token_spans,
                    line_char_offset,
                    line_chars,
                    0,
                    false,
                    params.mode == Mode::Edit && line_idx == params.cursor.line,
                    &mut rows,
                );
                line_char_offset += line_chars + 1;
            }
        } else {
            for (line_idx, line_text) in lines.iter().enumerate() {
                line_to_first_vrow[line_idx] = rows.len();
                wrap_plain_line(
                    line_idx,
                    line_text,
                    content_width,
                    0,
                    SpanStyle::default(),
                    false,
                    params.mode == Mode::Edit && line_idx == params.cursor.line,
                    &mut rows,
                );
            }
        }
        return VisualLayout {
            rows,
            placements,
            line_to_first_vrow,
            diagrams: Vec::new(),
            math_blocks: Vec::new(),
            frontmatter_end: None,
            foldables,
            content_width,
            active_drawer: None,
        };
    }

    let owned_scanned;
    let scanned = if let Some(p) = params.parsed
        && p.mode == params.mode
        && p.kind == params.kind
    {
        &p.scanned
    } else {
        owned_scanned = ScannedBlocks::scan(text, &lines);
        &owned_scanned
    };
    let owned_tables;
    let tables = if let Some(p) = params.parsed
        && p.mode == params.mode
        && p.kind == DocumentKind::Markdown
        && params.kind == DocumentKind::Markdown
    {
        p.tables.as_slice()
    } else {
        let table_excluded = scanned.table_excluded(lines.len());
        owned_tables = detect_tables_in_lines(&lines, &table_excluded);
        owned_tables.as_slice()
    };

    let mut active_drawer = None;
    let mut line_idx = 0usize;
    while line_idx < lines.len() {
        if line_idx == 0
            && let Some(fm_end) = scanned.frontmatter_end
        {
            let drawer_id = DrawerId::Frontmatter;
            let show_fm = params.mode == Mode::Edit
                && params.cursor.line <= fm_end
                && drawer_expanded(
                    params.vim_drawer_opt_in,
                    params.expanded_drawer,
                    params.collapsed_drawer,
                    drawer_id,
                );
            if show_fm {
                active_drawer = Some(drawer_id);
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
                        content_width.saturating_sub(2).max(4),
                        1,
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
                rows.push(row);
                foldables.push(FoldableBlock {
                    id: drawer_id,
                    start_line: 0,
                    end_line: fm_end,
                    vrow_start: vrow_idx,
                    vrow_end: vrow_idx,
                    collapsed: true,
                });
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
            if params.mode == Mode::Edit && !block.has_closing_fence {
                line_to_first_vrow[line_idx] = rows.len();
                let open_style = SpanStyle {
                    marker: true,
                    code_block: true,
                    ..SpanStyle::default()
                };
                wrap_plain_line(
                    line_idx,
                    lines[line_idx],
                    content_width,
                    0,
                    open_style,
                    true,
                    params.cursor.line == block.start_line,
                    &mut rows,
                );
                if block.end_line > block.start_line {
                    emit_diagram_drawer(
                        &lines,
                        block.start_line + 1,
                        block.end_line,
                        content_width,
                        params.lang,
                        Some(params.cursor.line),
                        &mut line_to_first_vrow,
                        &mut rows,
                    );
                }
                line_idx = block.end_line + 1;
                continue;
            }
            let drawer_id = DrawerId::Diagram(diag_idx);
            let cursor_in =
                params.cursor.line >= block.start_line && params.cursor.line <= block.end_line;
            let show_drawer = params.mode == Mode::Edit
                && cursor_in
                && drawer_expanded(
                    params.vim_drawer_opt_in,
                    params.expanded_drawer,
                    params.collapsed_drawer,
                    drawer_id,
                );
            let vstart = rows.len();
            if show_drawer {
                active_drawer = Some(drawer_id);
                emit_diagram_drawer(
                    &lines,
                    block.start_line,
                    block.end_line,
                    content_width,
                    params.lang,
                    Some(params.cursor.line),
                    &mut line_to_first_vrow,
                    &mut rows,
                );
            }
            emit_diagram_visual(
                block,
                content_width,
                params.proto,
                params.lang,
                params.cell_metrics,
                params.image_registry,
                params.palette,
                params.rasterizer,
                show_drawer,
                &mut line_to_first_vrow,
                &mut rows,
                &mut placements,
            );
            if !show_drawer && rows.len() > vstart {
                foldables.push(FoldableBlock {
                    id: drawer_id,
                    start_line: block.start_line,
                    end_line: block.end_line,
                    vrow_start: vstart,
                    vrow_end: rows.len() - 1,
                    collapsed: true,
                });
            }
            line_idx = block.end_line + 1;
            continue;
        }

        if let Some((math_idx, mblock)) = scanned
            .display_math
            .iter()
            .enumerate()
            .find(|(_, m)| m.start_line == line_idx)
        {
            let drawer_id = DrawerId::Math(math_idx);
            let cursor_in =
                params.cursor.line >= mblock.start_line && params.cursor.line <= mblock.end_line;
            let show_drawer = params.mode == Mode::Edit
                && cursor_in
                && drawer_expanded(
                    params.vim_drawer_opt_in,
                    params.expanded_drawer,
                    params.collapsed_drawer,
                    drawer_id,
                );
            let vstart = rows.len();
            if show_drawer {
                active_drawer = Some(drawer_id);
                emit_math_drawer(
                    &lines,
                    mblock.start_line,
                    mblock.end_line,
                    content_width,
                    params.lang,
                    params.cursor.line,
                    &mut line_to_first_vrow,
                    &mut rows,
                );
            }
            emit_display_math_visual(
                mblock,
                content_width,
                params.proto,
                params.lang,
                params.cell_metrics,
                params.image_registry,
                params.palette,
                params.rasterizer,
                show_drawer,
                &mut line_to_first_vrow,
                &mut rows,
                &mut placements,
            );
            if !show_drawer && rows.len() > vstart {
                foldables.push(FoldableBlock {
                    id: drawer_id,
                    start_line: mblock.start_line,
                    end_line: mblock.end_line,
                    vrow_start: vstart,
                    vrow_end: rows.len() - 1,
                    collapsed: true,
                });
            }
            line_idx = mblock.end_line + 1;
            continue;
        }

        if let Some(cblock) = scanned
            .code_blocks
            .iter()
            .find(|c| c.start_line == line_idx)
        {
            if params.mode == Mode::Edit && !cblock.has_closing_fence {
                line_to_first_vrow[line_idx] = rows.len();
                let open_style = SpanStyle {
                    marker: true,
                    code_block: true,
                    ..SpanStyle::default()
                };
                wrap_plain_line(
                    line_idx,
                    lines[line_idx],
                    content_width,
                    0,
                    open_style,
                    true,
                    params.cursor.line == cblock.start_line,
                    &mut rows,
                );
                if cblock.end_line > cblock.start_line {
                    emit_code_surface(
                        cblock,
                        &lines,
                        content_width,
                        &mut line_to_first_vrow,
                        &mut rows,
                        false,
                    );
                }
                line_idx = cblock.end_line + 1;
                continue;
            }
            emit_code_surface(
                cblock,
                &lines,
                content_width,
                &mut line_to_first_vrow,
                &mut rows,
                true,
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
                params.active_table_cell,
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
            && let Some((level, _prefix_len)) = heading_prefix(line_text)
            && level == 1
        {
            let (inner, w, slots) = layout_scaled_heading(line_idx, line_text, &line_inline_math);
            // Enable 2x OSC 66 only when doubled width fits cleanly inside `content_width`.
            if w > 0 && w.saturating_mul(2) <= content_width {
                let scaled_w = w.saturating_mul(2);
                let mut row = VisualRow::new(
                    RowKind::ScaledHeading {
                        text: inner.clone(),
                        level,
                    },
                    Some(line_idx),
                    scaled_w,
                );
                row.spans.push(StyledSpan {
                    text: inner,
                    style: SpanStyle {
                        heading: level,
                        bold: true,
                        ..SpanStyle::default()
                    },
                    width: w,
                    inline_image_idx: None,
                });
                row.slots = slots;
                rows.push(row);
                rows.push(VisualRow::new(
                    RowKind::ScaledHeadingContinuation,
                    Some(line_idx),
                    0,
                ));
                line_idx += 1;
                continue;
            }
        }

        layout_markdown_line(
            line_idx,
            line_text,
            is_cursor_line,
            &line_inline_math,
            content_width,
            params.proto,
            params.cell_metrics,
            params.image_registry,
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
        diagrams: scanned.diagrams.clone(),
        math_blocks: scanned.display_math.clone(),
        frontmatter_end: scanned.frontmatter_end,
        foldables,
        content_width,
        active_drawer,
    }
}

fn drawer_expanded(
    vim_opt_in: bool,
    expanded: Option<DrawerId>,
    collapsed: Option<DrawerId>,
    id: DrawerId,
) -> bool {
    if vim_opt_in {
        expanded == Some(id)
    } else {
        collapsed != Some(id)
    }
}

pub fn ensure_cursor_visible(
    layout: &VisualLayout,
    cursor: SourcePos,
    scroll_row: &mut usize,
    viewport_rows: usize,
) {
    ensure_visual_pos_visible(
        layout,
        layout.source_to_visual(cursor),
        scroll_row,
        viewport_rows,
    );
}

pub fn ensure_visual_pos_visible(
    layout: &VisualLayout,
    cur: VisualPos,
    scroll_row: &mut usize,
    viewport_rows: usize,
) {
    if viewport_rows == 0 {
        return;
    }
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
