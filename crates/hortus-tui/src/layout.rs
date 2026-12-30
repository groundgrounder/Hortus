// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Single-column live preview layout with exact bidirectional cursor mapping.
//!
//! Maps `SourcePos (line, byte_col) <-> VisualPos (vrow, display_col)` across
//! concealed/revealed Markdown markers, CJK double-width characters, Emoji
//! grapheme clusters (UTF-16 surrogate pairs), soft wraps, inline/display math,
//! and Mermaid diagram blocks with an in-place source editing drawer.

use crate::diagram_ascii::render_mermaid_ascii;
use crate::i18n::{Key, Lang, tr};
use crate::math_ascii::latex_to_unicode;
use crate::protocol::Proto;
use crate::raster::{RasterImage, Rasterizer};
use crate::session::{Mode, PendingTableSpace, SourcePos};
use crate::theme::Palette;
use hortus_diagram::mermaid_blocks;
use hortus_document::code_syntax::{
    SyntaxSpan, SyntaxTokenKind, extract_fence_language, scan_code_tokens,
};
use hortus_document::math as doc_math;
use hortus_document::table_model::{
    TableAlign, TableBlock, column_at_byte, detect_tables_in_lines, display_byte_to_source_byte,
    source_cell_byte_span, unescape_cell_for_display,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Nominal 2x Retina cell size used to map rasterized PNG pixels onto terminal cells.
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
    pub drawer: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSpan {
    pub text: String,
    pub style: SpanStyle,
    pub width: usize,
    /// When set, cells inside this span carry an inline Kitty image placeholder.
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
    Spacer,
    /// First row of an `OSC 66` scaled H1 heading (`s=2`).
    ScaledHeading {
        text: String,
        level: u8,
    },
    /// Reserved second row directly beneath an `OSC 66` scaled H1 heading.
    ScaledHeadingContinuation,
    /// Row inside a block-level Kitty image placement.
    ImageSlice {
        placement_idx: usize,
        img_row: usize,
    },
    /// Row belonging to a frameless code surface (`mantle_bg` tint).
    CodeSurface {
        lang: Option<String>,
    },
    /// Booktabs table data or header row (zero vertical dividers or outer cage).
    TableRow {
        is_header: bool,
    },
    /// Single horizontal rule `─` immediately beneath a Booktabs table header row.
    TableRule,
    /// Non-editable drawer caption row above an expanded Mermaid source drawer.
    DrawerCaption {
        left: String,
        right: String,
    },
    /// Collapsed single-line YAML frontmatter summary.
    FrontmatterSummary {
        summary: String,
    },
    /// ASCII fallback diagram row.
    AsciiDiagram,
    /// Centered Unicode display math row.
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
    pub centered: bool,
    pub block_end_line: bool,
}

impl VisualRow {
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            out.push_str(&span.text);
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct ImagePlacement {
    pub image_id: u32,
    pub placement_id: u32,
    pub kind: PlacementKind,
    pub source_line: usize,
    /// 0-based document visual row where row 0 of the image starts.
    pub vrow_start: usize,
    /// 0-based column inside the document content area.
    pub col_start: usize,
    pub cols: u16,
    pub rows: u16,
    pub inline: bool,
    pub image: Arc<RasterImage>,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementKind {
    Mermaid,
    DisplayMath,
    InlineMath,
}

#[derive(Clone, Debug)]
pub struct DiagramBlockInfo {
    pub block_index: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub source: String,
}

#[derive(Clone, Debug)]
pub struct MathBlockInfo {
    pub start_line: usize,
    pub end_line: usize,
    pub latex: String,
}

#[derive(Clone, Debug)]
pub struct CodeBlockInfo {
    pub start_line: usize,
    pub end_line: usize,
    pub lang: String,
    pub has_closing_fence: bool,
}

pub struct VisualLayout {
    pub rows: Vec<VisualRow>,
    pub placements: Vec<ImagePlacement>,
    pub line_to_first_vrow: Vec<usize>,
    pub diagrams: Vec<DiagramBlockInfo>,
    pub content_width: usize,
    pub mode: Mode,
    pub proto: Proto,
    pub active_line_revealed: bool,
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

    /// Maps any logical `SourcePos` to its canonical `VisualPos` in the laid-out document.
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

    /// Maps a visual grid coordinate `(vrow, display_col)` back to a valid `SourcePos`.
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

    /// Moves the cursor vertically in visual rows (preserving preferred display column).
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
                    RowKind::Spacer
                        | RowKind::ScaledHeadingContinuation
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
    let mut rows: Vec<VisualRow> = Vec::new();
    let mut placements: Vec<ImagePlacement> = Vec::new();
    let mut line_to_first_vrow: Vec<usize> = vec![0; line_count];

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
            active_line_revealed: true,
            active_diagram_drawer: None,
        };
    }

    // Standalone .mmd files render as a single Mermaid block.
    if params.is_mmd {
        let block = DiagramBlockInfo {
            block_index: 0,
            start_line: 0,
            end_line: line_count.saturating_sub(1),
            source: text.to_owned(),
        };
        let mut active_drawer = None;
        let show_drawer = params.mode == Mode::Edit && params.diagram_drawer_collapsed != Some(0);
        if show_drawer {
            active_drawer = Some(0);
            emit_diagram_drawer(
                &lines,
                0,
                line_count.saturating_sub(1),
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
            active_line_revealed: show_drawer,
            active_diagram_drawer: active_drawer,
        };
    }

    // Companion plain-text files (.toml, .json, .yaml, .yml, .sh, ...) use code_syntax.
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
            active_line_revealed: params.mode == Mode::Edit,
            active_diagram_drawer: None,
        };
    }

    let line_starts = compute_line_byte_starts(text);
    let frontmatter_end = detect_frontmatter_end(&lines);
    let diagrams = detect_diagrams(text, &line_starts);
    let (display_math, inline_math) = detect_math(text, &line_starts);
    let code_blocks = detect_code_blocks(&lines, frontmatter_end, &diagrams, &display_math);
    let mut table_excluded = vec![false; lines.len()];
    if let Some(fm_end) = frontmatter_end {
        table_excluded[..=fm_end.min(lines.len().saturating_sub(1))].fill(true);
    }
    for d in &diagrams {
        let e = d.end_line.min(lines.len().saturating_sub(1));
        table_excluded[d.start_line..=e].fill(true);
    }
    for m in &display_math {
        let e = m.end_line.min(lines.len().saturating_sub(1));
        table_excluded[m.start_line..=e].fill(true);
    }
    for c in &code_blocks {
        let e = c.end_line.min(lines.len().saturating_sub(1));
        table_excluded[c.start_line..=e].fill(true);
    }
    let tables = detect_tables_in_lines(&lines, &table_excluded);

    let mut active_line_revealed = false;
    let mut active_diagram_drawer: Option<usize> = None;
    let mut line_idx = 0usize;

    while line_idx < lines.len() {
        // 1. YAML Frontmatter
        if line_idx == 0
            && let Some(fm_end) = frontmatter_end
        {
            let cursor_in_fm = params.mode == Mode::Edit && params.cursor.line <= fm_end;
            if cursor_in_fm {
                active_line_revealed = true;
                for l in 0..=fm_end {
                    line_to_first_vrow[l] = rows.len();
                    let style = SpanStyle {
                        frontmatter: true,
                        marker: lines[l].trim() == "---" || lines[l].trim() == "...",
                        drawer: true,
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
                let vrow_idx = rows.len();
                for slot in &mut line_to_first_vrow[0..=fm_end] {
                    *slot = vrow_idx;
                }
                rows.push(VisualRow {
                    kind: RowKind::FrontmatterSummary {
                        summary: summary.clone(),
                    },
                    source_line: Some(0),
                    spans: vec![StyledSpan {
                        text: summary.clone(),
                        style: SpanStyle {
                            frontmatter: true,
                            marker: true,
                            ..SpanStyle::default()
                        },
                        width: display_width(&summary),
                        inline_image_idx: None,
                    }],
                    slots: vec![Slot {
                        source_line: 0,
                        byte_start: 0,
                        byte_end: lines[0].len(),
                        col: 0,
                        width: display_width(&summary).max(1),
                        visible: true,
                    }],
                    total_width: display_width(&summary),
                    indent_cols: 0,
                    in_drawer: false,
                    in_active_line: false,
                    centered: false,
                    block_end_line: false,
                });
            }
            line_idx = fm_end + 1;
            continue;
        }

        // 2. Mermaid block
        if let Some((diag_idx, block)) = diagrams
            .iter()
            .enumerate()
            .find(|(_, b)| b.start_line == line_idx)
        {
            let cursor_in_block =
                params.cursor.line >= block.start_line && params.cursor.line <= block.end_line;
            let show_drawer = params.mode == Mode::Edit
                && cursor_in_block
                && params.diagram_drawer_collapsed != Some(diag_idx);
            if show_drawer {
                active_line_revealed = true;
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

        // 3. Display math block ($$...$$)
        if let Some(mblock) = display_math.iter().find(|m| m.start_line == line_idx) {
            let cursor_in_block =
                params.cursor.line >= mblock.start_line && params.cursor.line <= mblock.end_line;
            let show_source = params.mode == Mode::Edit && cursor_in_block;
            if show_source {
                active_line_revealed = true;
                rows.push(VisualRow {
                    kind: RowKind::DrawerCaption {
                        left: tr(params.lang, Key::DrawerHeaderMath).into(),
                        right: tr(params.lang, Key::DrawerCloseHint).into(),
                    },
                    source_line: None,
                    spans: Vec::new(),
                    slots: Vec::new(),
                    total_width: content_width,
                    indent_cols: 0,
                    in_drawer: true,
                    in_active_line: false,
                    centered: false,
                    block_end_line: false,
                });
                for l in mblock.start_line..=mblock.end_line {
                    line_to_first_vrow[l] = rows.len();
                    let style = SpanStyle {
                        inline_math: true,
                        marker: lines[l].trim() == "$$",
                        drawer: true,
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

        // 4. Fenced code block (non-Mermaid): fences remain hidden in Read & Edit modes.
        if let Some(cblock) = code_blocks.iter().find(|c| c.start_line == line_idx) {
            let body_start = (cblock.start_line + 1).min(lines.len());
            let body_end_excl = if cblock.has_closing_fence {
                cblock.end_line
            } else {
                (cblock.end_line + 1).min(lines.len())
            };
            let body_lines: Vec<&str> = if body_start < body_end_excl {
                lines[body_start..body_end_excl].to_vec()
            } else {
                Vec::new()
            };
            let body_text = body_lines.join("\n");
            let lang_opt = (!cblock.lang.is_empty()).then_some(cblock.lang.as_str());
            let token_spans = scan_code_tokens(&body_text, lang_opt);

            let base_vrow = rows.len();
            line_to_first_vrow[cblock.start_line] = base_vrow;
            let wrap_w = content_width.saturating_sub(2).max(12);
            let mut emitted_lang = false;

            if body_lines.is_empty() {
                let target_line = (cblock.start_line + 1).min(cblock.end_line);
                if target_line < line_to_first_vrow.len() {
                    line_to_first_vrow[target_line] = rows.len();
                }
                rows.push(VisualRow {
                    kind: RowKind::CodeSurface {
                        lang: lang_opt.map(str::to_owned),
                    },
                    source_line: Some(target_line),
                    spans: Vec::new(),
                    slots: Vec::new(),
                    total_width: 0,
                    indent_cols: 0,
                    in_drawer: false,
                    in_active_line: false,
                    centered: false,
                    block_end_line: true,
                });
            } else {
                let mut line_char_offset = 0usize;
                for (rel_idx, body_line) in body_lines.iter().enumerate() {
                    let l = body_start + rel_idx;
                    line_to_first_vrow[l] = rows.len();
                    let line_chars = body_line.chars().count();
                    let row_before = rows.len();
                    wrap_syntax_line(
                        l,
                        body_line,
                        wrap_w,
                        &token_spans,
                        line_char_offset,
                        line_chars,
                        true,
                        false,
                        &mut rows,
                    );
                    for r in &mut rows[row_before..] {
                        r.kind = RowKind::CodeSurface { lang: None };
                    }
                    if !emitted_lang
                        && let Some(first) = rows.get_mut(row_before)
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
            line_idx = cblock.end_line + 1;
            continue;
        }

        // 4b. GFM table rendered as frameless Booktabs horizontal-rule table in Read & Edit.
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

        // 5. Normal Markdown line (paragraph, heading, list, task, quote, blank)
        let is_cursor_line = params.mode == Mode::Edit && line_idx == params.cursor.line;
        if is_cursor_line {
            active_line_revealed = true;
        }
        line_to_first_vrow[line_idx] = rows.len();
        let line_text = lines[line_idx];
        let line_inline_math: Vec<&InlineMathSpan> =
            inline_math.iter().filter(|m| m.line == line_idx).collect();

        // Check if this is an H1 heading eligible for OSC 66 scaling (non-cursor or Read mode).
        if !is_cursor_line
            && params.osc66_heading_scale
            && params.proto.supports_osc66()
            && let Some((level, prefix_len)) = heading_prefix(line_text)
            && level == 1
        {
            let inner = &line_text[prefix_len..];
            let w = display_width(inner);
            rows.push(VisualRow {
                kind: RowKind::ScaledHeading {
                    text: inner.to_owned(),
                    level,
                },
                source_line: Some(line_idx),
                spans: vec![StyledSpan {
                    text: inner.to_owned(),
                    style: SpanStyle {
                        heading: level,
                        bold: true,
                        ..SpanStyle::default()
                    },
                    width: w,
                    inline_image_idx: None,
                }],
                slots: build_plain_slots(line_idx, line_text, prefix_len),
                total_width: w,
                indent_cols: 0,
                in_drawer: false,
                in_active_line: false,
                centered: false,
                block_end_line: true,
            });
            rows.push(VisualRow {
                kind: RowKind::ScaledHeadingContinuation,
                source_line: Some(line_idx),
                spans: Vec::new(),
                slots: Vec::new(),
                total_width: 0,
                indent_cols: 0,
                in_drawer: false,
                in_active_line: false,
                centered: false,
                block_end_line: false,
            });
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
        rows.push(VisualRow {
            kind: RowKind::Text,
            source_line: Some(0),
            spans: Vec::new(),
            slots: Vec::new(),
            total_width: 0,
            indent_cols: 0,
            in_drawer: false,
            in_active_line: true,
            centered: false,
            block_end_line: true,
        });
    }

    VisualLayout {
        rows,
        placements,
        line_to_first_vrow,
        diagrams,
        content_width,
        mode: params.mode,
        proto: params.proto,
        active_line_revealed,
        active_diagram_drawer,
    }
}

fn compute_line_byte_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn byte_to_line(line_starts: &[usize], byte: usize) -> usize {
    match line_starts.binary_search(&byte) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

fn detect_frontmatter_end(lines: &[&str]) -> Option<usize> {
    if lines.first().map(|l| l.trim_end_matches('\r')) != Some("---") {
        return None;
    }
    for (idx, line) in lines.iter().enumerate().skip(1) {
        let t = line.trim_end_matches('\r');
        if t == "---" || t == "..." {
            return Some(idx);
        }
    }
    None
}

fn summarize_frontmatter(body: &[&str], lang: Lang) -> String {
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

fn detect_diagrams(text: &str, line_starts: &[usize]) -> Vec<DiagramBlockInfo> {
    mermaid_blocks(text)
        .into_iter()
        .enumerate()
        .map(|(idx, block)| {
            let start_line = byte_to_line(line_starts, block.fence_range.start);
            let end_byte = block.fence_range.end.saturating_sub(1);
            let end_line = byte_to_line(line_starts, end_byte);
            DiagramBlockInfo {
                block_index: idx,
                start_line,
                end_line,
                source: block.source.into_owned(),
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
struct InlineMathSpan {
    line: usize,
    start: usize,
    end: usize,
    latex: String,
}

fn detect_math(text: &str, line_starts: &[usize]) -> (Vec<MathBlockInfo>, Vec<InlineMathSpan>) {
    let mut display = Vec::new();
    let mut inline = Vec::new();
    for f in doc_math::scan(text) {
        let start_line = byte_to_line(line_starts, f.source.start);
        let end_byte = f.source.end.saturating_sub(1);
        let end_line = byte_to_line(line_starts, end_byte);
        if f.block {
            display.push(MathBlockInfo {
                start_line,
                end_line,
                latex: f.latex,
            });
        } else if start_line == end_line {
            let line_base = line_starts[start_line];
            let local_start = f.source.start.saturating_sub(line_base);
            let local_end = f.source.end.saturating_sub(line_base);
            if local_end > local_start {
                inline.push(InlineMathSpan {
                    line: start_line,
                    start: local_start,
                    end: local_end,
                    latex: f.latex,
                });
            }
        }
    }
    (display, inline)
}

fn detect_code_blocks(
    lines: &[&str],
    frontmatter_end: Option<usize>,
    diagrams: &[DiagramBlockInfo],
    display_math: &[MathBlockInfo],
) -> Vec<CodeBlockInfo> {
    let mut result = Vec::new();
    let start_at = frontmatter_end.map_or(0, |e| e + 1);
    let mut i = start_at;
    while i < lines.len() {
        if diagrams
            .iter()
            .any(|d| i >= d.start_line && i <= d.end_line)
            || display_math
                .iter()
                .any(|m| i >= m.start_line && i <= m.end_line)
        {
            i += 1;
            continue;
        }
        let line_raw = lines[i].trim_end_matches('\r');
        let indent = line_raw.bytes().take_while(|&b| b == b' ').count();
        let fence_info = if indent <= 3 {
            let trimmed = &line_raw[indent..];
            if let Some(rest) = trimmed.strip_prefix("```") {
                let backticks = 3 + rest.bytes().take_while(|&b| b == b'`').count();
                let info = &rest[backticks - 3..];
                if info.contains('`') {
                    None
                } else {
                    let lang = extract_fence_language(trimmed).unwrap_or_default();
                    Some(('`', backticks, lang))
                }
            } else if let Some(rest) = trimmed.strip_prefix("~~~") {
                let tildes = 3 + rest.bytes().take_while(|&b| b == b'~').count();
                let lang = extract_fence_language(trimmed).unwrap_or_default();
                Some(('~', tildes, lang))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((sym, width, lang)) = fence_info
            && !lang.eq_ignore_ascii_case("mermaid")
        {
            let mut end = lines.len().saturating_sub(1);
            let mut has_closing_fence = false;
            for (j, cand) in lines.iter().enumerate().skip(i + 1) {
                let c_raw = cand.trim_end_matches('\r');
                let ci = c_raw.bytes().take_while(|&b| b == b' ').count();
                if ci <= 3 {
                    let ct = &c_raw[ci..];
                    let count = ct.bytes().take_while(|&b| b == sym as u8).count();
                    if count >= width && ct[count..].trim().is_empty() {
                        end = j;
                        has_closing_fence = true;
                        break;
                    }
                }
            }
            result.push(CodeBlockInfo {
                start_line: i,
                end_line: end,
                lang,
                has_closing_fence,
            });
            i = end + 1;
            continue;
        }
        i += 1;
    }
    result
}

fn emit_diagram_drawer(
    lines: &[&str],
    start_line: usize,
    end_line: usize,
    content_width: usize,
    lang: Lang,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
) {
    rows.push(VisualRow {
        kind: RowKind::DrawerCaption {
            left: tr(lang, Key::DrawerHeaderDiagram).into(),
            right: tr(lang, Key::DrawerCloseHint).into(),
        },
        source_line: None,
        spans: Vec::new(),
        slots: Vec::new(),
        total_width: content_width,
        indent_cols: 0,
        in_drawer: true,
        in_active_line: false,
        centered: false,
        block_end_line: false,
    });
    for l in start_line..=end_line {
        if l >= lines.len() {
            break;
        }
        line_to_first_vrow[l] = rows.len();
        let trimmed = lines[l].trim_start();
        let is_fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        let style = SpanStyle {
            drawer: true,
            marker: is_fence,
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
fn emit_diagram_visual(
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
        for slot in line_to_first_vrow
            .iter_mut()
            .take(block.end_line + 1)
            .skip(block.start_line)
        {
            *slot = base_vrow;
        }
    }
    if proto.supports_images() {
        let logical_w = (content_width as f64 * 8.0).clamp(260.0, 960.0);
        match rasterizer.rasterize_mermaid(&block.source, logical_w, palette) {
            Ok(image) => {
                let (cols, img_rows) = fit_block_cells(&image, content_width, 20);
                let image_id = stable_image_id("mermaid", &block.source);
                let placement_idx = placements.len();
                let col_start = content_width.saturating_sub(cols as usize) / 2;
                placements.push(ImagePlacement {
                    image_id,
                    placement_id: (placement_idx as u32) + 1,
                    kind: PlacementKind::Mermaid,
                    source_line: block.start_line,
                    vrow_start: base_vrow,
                    col_start,
                    cols,
                    rows: img_rows,
                    inline: false,
                    image,
                    label: "diagram".into(),
                });
                for r in 0..img_rows as usize {
                    rows.push(VisualRow {
                        kind: RowKind::ImageSlice {
                            placement_idx,
                            img_row: r,
                        },
                        source_line: Some(block.start_line),
                        spans: Vec::new(),
                        slots: vec![Slot {
                            source_line: block.start_line,
                            byte_start: 0,
                            byte_end: 0,
                            col: col_start,
                            width: cols as usize,
                            visible: true,
                        }],
                        total_width: cols as usize,
                        indent_cols: col_start,
                        in_drawer: false,
                        in_active_line: false,
                        centered: true,
                        block_end_line: r + 1 == img_rows as usize,
                    });
                }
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

    // Pure character fallback (ASCII/Unicode tree/flowchart)
    match render_mermaid_ascii(&block.source) {
        Ok(ascii_lines) => {
            for (idx, line) in ascii_lines.iter().enumerate() {
                let w = display_width(line);
                rows.push(VisualRow {
                    kind: RowKind::AsciiDiagram,
                    source_line: Some(block.start_line),
                    spans: vec![StyledSpan {
                        text: line.clone(),
                        style: SpanStyle {
                            code_block: true,
                            ..SpanStyle::default()
                        },
                        width: w,
                        inline_image_idx: None,
                    }],
                    slots: vec![Slot {
                        source_line: block.start_line,
                        byte_start: 0,
                        byte_end: 0,
                        col: 0,
                        width: w.max(1),
                        visible: true,
                    }],
                    total_width: w,
                    indent_cols: 0,
                    in_drawer: false,
                    in_active_line: false,
                    centered: false,
                    block_end_line: idx + 1 == ascii_lines.len(),
                });
            }
        }
        Err(_) => {
            let msg = tr(lang, Key::UnsupportedDiagram);
            rows.push(error_row(block.start_line, msg));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_display_math_visual(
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
        for slot in line_to_first_vrow
            .iter_mut()
            .take(block.end_line + 1)
            .skip(block.start_line)
        {
            *slot = base_vrow;
        }
    }
    if proto.supports_images() {
        match rasterizer.rasterize_math(&block.latex, true, palette) {
            Ok(image) => {
                let (cols, img_rows) = fit_block_cells(&image, content_width, 6);
                let image_id = stable_image_id("math-d", &block.latex);
                let placement_idx = placements.len();
                let col_start = content_width.saturating_sub(cols as usize) / 2;
                placements.push(ImagePlacement {
                    image_id,
                    placement_id: (placement_idx as u32) + 1,
                    kind: PlacementKind::DisplayMath,
                    source_line: block.start_line,
                    vrow_start: base_vrow,
                    col_start,
                    cols,
                    rows: img_rows,
                    inline: false,
                    image,
                    label: block.latex.clone(),
                });
                for r in 0..img_rows as usize {
                    rows.push(VisualRow {
                        kind: RowKind::ImageSlice {
                            placement_idx,
                            img_row: r,
                        },
                        source_line: Some(block.start_line),
                        spans: Vec::new(),
                        slots: vec![Slot {
                            source_line: block.start_line,
                            byte_start: 0,
                            byte_end: 0,
                            col: col_start,
                            width: cols as usize,
                            visible: true,
                        }],
                        total_width: cols as usize,
                        indent_cols: col_start,
                        in_drawer: false,
                        in_active_line: false,
                        centered: true,
                        block_end_line: r + 1 == img_rows as usize,
                    });
                }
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
    rows.push(VisualRow {
        kind: RowKind::AsciiMath,
        source_line: Some(block.start_line),
        spans: vec![StyledSpan {
            text: unicode.clone(),
            style: SpanStyle {
                inline_math: true,
                ..SpanStyle::default()
            },
            width: w,
            inline_image_idx: None,
        }],
        slots: vec![Slot {
            source_line: block.start_line,
            byte_start: 0,
            byte_end: 0,
            col: col_start,
            width: w.max(1),
            visible: true,
        }],
        total_width: w,
        indent_cols: col_start,
        in_drawer: false,
        in_active_line: false,
        centered: true,
        block_end_line: true,
    });
}

fn error_row(line: usize, msg: &str) -> VisualRow {
    let w = display_width(msg);
    VisualRow {
        kind: RowKind::Text,
        source_line: Some(line),
        spans: vec![StyledSpan {
            text: msg.to_owned(),
            style: SpanStyle {
                error: true,
                ..SpanStyle::default()
            },
            width: w,
            inline_image_idx: None,
        }],
        slots: vec![Slot {
            source_line: line,
            byte_start: 0,
            byte_end: 0,
            col: 0,
            width: w.max(1),
            visible: true,
        }],
        total_width: w,
        indent_cols: 0,
        in_drawer: false,
        in_active_line: false,
        centered: false,
        block_end_line: true,
    }
}

fn wrap_plain_line(
    line_idx: usize,
    line_text: &str,
    wrap_width: usize,
    style: SpanStyle,
    in_drawer: bool,
    in_active_line: bool,
    rows: &mut Vec<VisualRow>,
) {
    let wrap_width = wrap_width.max(4);
    let mut cur_text = String::new();
    let mut cur_col = 0usize;
    let mut cur_slots = Vec::new();
    for (b_start, g) in line_text.grapheme_indices(true) {
        let w = grapheme_width(g);
        if cur_col > 0 && cur_col + w > wrap_width {
            rows.push(VisualRow {
                kind: RowKind::Text,
                source_line: Some(line_idx),
                spans: vec![StyledSpan {
                    text: std::mem::take(&mut cur_text),
                    style,
                    width: cur_col,
                    inline_image_idx: None,
                }],
                slots: std::mem::take(&mut cur_slots),
                total_width: cur_col,
                indent_cols: 0,
                in_drawer,
                in_active_line,
                centered: false,
                block_end_line: false,
            });
            cur_col = 0;
        }
        cur_slots.push(Slot {
            source_line: line_idx,
            byte_start: b_start,
            byte_end: b_start + g.len(),
            col: cur_col,
            width: w,
            visible: true,
        });
        cur_text.push_str(g);
        cur_col += w;
    }
    rows.push(VisualRow {
        kind: RowKind::Text,
        source_line: Some(line_idx),
        spans: if cur_text.is_empty() {
            Vec::new()
        } else {
            vec![StyledSpan {
                text: cur_text,
                style,
                width: cur_col,
                inline_image_idx: None,
            }]
        },
        slots: cur_slots,
        total_width: cur_col,
        indent_cols: 0,
        in_drawer,
        in_active_line,
        centered: false,
        block_end_line: true,
    });
}

#[allow(clippy::too_many_arguments)]
fn wrap_syntax_line(
    line_idx: usize,
    line_text: &str,
    wrap_width: usize,
    token_spans: &[SyntaxSpan],
    line_char_offset: usize,
    line_char_len: usize,
    is_code_block: bool,
    in_active_line: bool,
    rows: &mut Vec<VisualRow>,
) {
    let wrap_width = wrap_width.max(4);
    let line_end_char = line_char_offset + line_char_len;
    let first_tok = token_spans.partition_point(|s| s.char_end <= line_char_offset);
    let mut tok_idx = first_tok;

    let mut cur_spans: Vec<StyledSpan> = Vec::new();
    let mut cur_slots: Vec<Slot> = Vec::new();
    let mut cur_col = 0usize;
    let mut cur_char = line_char_offset;

    for (b_start, g) in line_text.grapheme_indices(true) {
        let g_chars = g.chars().count();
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
        if cur_col > 0 && cur_col + w > wrap_width {
            rows.push(VisualRow {
                kind: RowKind::Text,
                source_line: Some(line_idx),
                spans: std::mem::take(&mut cur_spans),
                slots: std::mem::take(&mut cur_slots),
                total_width: cur_col,
                indent_cols: 0,
                in_drawer: false,
                in_active_line,
                centered: false,
                block_end_line: false,
            });
            cur_col = 0;
        }
        if let Some(last) = cur_spans.last_mut()
            && last.style == style
            && last.inline_image_idx.is_none()
        {
            last.text.push_str(g);
            last.width += w;
        } else {
            cur_spans.push(StyledSpan {
                text: g.to_owned(),
                style,
                width: w,
                inline_image_idx: None,
            });
        }
        cur_slots.push(Slot {
            source_line: line_idx,
            byte_start: b_start,
            byte_end: b_start + g.len(),
            col: cur_col,
            width: w,
            visible: true,
        });
        cur_col += w;
        cur_char += g_chars;
    }

    rows.push(VisualRow {
        kind: RowKind::Text,
        source_line: Some(line_idx),
        spans: cur_spans,
        slots: cur_slots,
        total_width: cur_col,
        indent_cols: 0,
        in_drawer: false,
        in_active_line,
        centered: false,
        block_end_line: true,
    });
}

#[derive(Clone, Debug)]
struct WrappedCellLine {
    text: String,
    width: usize,
    graphemes: Vec<(usize, usize, String, usize)>,
}

fn wrap_cell_text(disp: &str, max_width: usize) -> Vec<WrappedCellLine> {
    let max_width = max_width.max(1);
    let mut out = Vec::new();
    let mut disp_byte = 0usize;
    let segments: Vec<&str> = disp.split('\n').collect();
    for (seg_idx, seg) in segments.iter().enumerate() {
        let mut cur_text = String::new();
        let mut cur_w = 0usize;
        let mut cur_g = Vec::new();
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
            cur_g.push((abs_b, abs_b + g.len(), g.to_owned(), w));
            cur_text.push_str(g);
            cur_w += w;
        }
        out.push(WrappedCellLine {
            text: cur_text,
            width: cur_w,
            graphemes: cur_g,
        });
        disp_byte += seg.len();
        if seg_idx + 1 < segments.len() {
            disp_byte += 1;
        }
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
    let gap_total = col_count.saturating_sub(1) * 2;
    let available = content_width.saturating_sub(gap_total).max(col_count);
    let mut natural = vec![3usize; col_count];
    for row in displays {
        for (c, cell) in row.iter().enumerate() {
            let max_line = cell.split('\n').map(display_width).max().unwrap_or(0);
            natural[c] = natural[c].max(max_line);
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
        if let Some(idx) = widths
            .iter()
            .enumerate()
            .filter(|&(_, &w)| w > min_col)
            .max_by_key(|&(_, &w)| w)
            .map(|(i, _)| i)
        {
            widths[idx] -= 1;
            cur_sum -= 1;
        } else {
            break;
        }
    }
    widths
}

#[allow(clippy::too_many_arguments)]
fn emit_booktabs_table(
    table: &TableBlock,
    lines: &[&str],
    mode: Mode,
    cursor: SourcePos,
    pending_space: Option<PendingTableSpace>,
    content_width: usize,
    line_to_first_vrow: &mut [usize],
    rows: &mut Vec<VisualRow>,
) {
    let row_count = table.model.row_count();
    let col_count = table.model.col_count();
    if row_count == 0 || col_count == 0 {
        return;
    }

    let focus =
        if mode == Mode::Edit && cursor.line >= table.start_line && cursor.line <= table.end_line {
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
            Some((fr, fc))
        } else {
            None
        };

    let mut displays: Vec<Vec<String>> = Vec::with_capacity(row_count);
    let mut raw_cells: Vec<Vec<String>> = Vec::with_capacity(row_count);
    for r in 0..row_count {
        let mut drow = Vec::with_capacity(col_count);
        let mut rrow = Vec::with_capacity(col_count);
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

    for r in 0..row_count {
        let is_header = r == 0;
        let src_line = if is_header {
            table.start_line
        } else {
            (table.start_line + 1 + r).min(table.end_line)
        };
        let row_first_vrow = rows.len();
        if src_line < line_to_first_vrow.len() {
            line_to_first_vrow[src_line] = row_first_vrow;
        }
        if is_header && table.start_line + 1 < line_to_first_vrow.len() {
            line_to_first_vrow[table.start_line + 1] = row_first_vrow;
        }

        let wrapped_cols: Vec<Vec<WrappedCellLine>> = (0..col_count)
            .map(|c| wrap_cell_text(&displays[r][c], col_widths[c]))
            .collect();
        let max_lines = wrapped_cols.iter().map(Vec::len).max().unwrap_or(1);

        let src_line_text = lines.get(src_line).copied().unwrap_or("");
        let cell_starts: Vec<usize> = (0..col_count)
            .map(|c| source_cell_byte_span(src_line_text, c).map_or(0, |(b, _)| b))
            .collect();

        for sub in 0..max_lines {
            let mut spans = Vec::new();
            let mut slots = Vec::new();
            let mut col_x = 0usize;

            for c in 0..col_count {
                if c > 0 {
                    spans.push(StyledSpan {
                        text: "  ".into(),
                        style: SpanStyle::default(),
                        width: 2,
                        inline_image_idx: None,
                    });
                    col_x += 2;
                }
                let col_w = col_widths[c];
                let is_focused = focus == Some((r, c));
                let cell_style = SpanStyle {
                    bold: is_header,
                    focused_cell: is_focused,
                    ..SpanStyle::default()
                };
                let wline = wrapped_cols[c].get(sub);
                let text_w = wline.map_or(0, |l| l.width);
                let pad_total = col_w.saturating_sub(text_w);
                let (pad_left, pad_right) = match table.model.alignment(c) {
                    TableAlign::Left => (0, pad_total),
                    TableAlign::Center => (pad_total / 2, pad_total - pad_total / 2),
                    TableAlign::Right => (pad_total, 0),
                };
                if pad_left > 0 {
                    spans.push(StyledSpan {
                        text: " ".repeat(pad_left),
                        style: cell_style,
                        width: pad_left,
                        inline_image_idx: None,
                    });
                    col_x += pad_left;
                }
                let text_start_x = col_x;
                if let Some(wl) = wline {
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
                    for (db_s, db_e, _, gw) in &wl.graphemes {
                        let sb_s = cell_starts[c]
                            + display_byte_to_source_byte(raw, (*db_s).min(raw_disp_len));
                        let sb_e = cell_starts[c]
                            + display_byte_to_source_byte(raw, (*db_e).min(raw_disp_len));
                        slots.push(Slot {
                            source_line: src_line,
                            byte_start: sb_s,
                            byte_end: sb_e,
                            col: col_x,
                            width: *gw,
                            visible: true,
                        });
                        col_x += *gw;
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
                if pad_right > 0 {
                    spans.push(StyledSpan {
                        text: " ".repeat(pad_right),
                        style: cell_style,
                        width: pad_right,
                        inline_image_idx: None,
                    });
                    col_x += pad_right;
                }
            }

            rows.push(VisualRow {
                kind: RowKind::TableRow { is_header },
                source_line: Some(src_line),
                spans,
                slots,
                total_width: col_x,
                indent_cols: 0,
                in_drawer: false,
                in_active_line: false,
                centered: false,
                block_end_line: sub + 1 == max_lines,
            });
        }

        if is_header {
            rows.push(VisualRow {
                kind: RowKind::TableRule,
                source_line: None,
                spans: vec![StyledSpan {
                    text: "─".repeat(total_table_w),
                    style: SpanStyle {
                        marker: true,
                        ..SpanStyle::default()
                    },
                    width: total_table_w,
                    inline_image_idx: None,
                }],
                slots: Vec::new(),
                total_width: total_table_w,
                indent_cols: 0,
                in_drawer: false,
                in_active_line: false,
                centered: false,
                block_end_line: false,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_markdown_line(
    line_idx: usize,
    line_text: &str,
    reveal: bool,
    inline_math: &[&InlineMathSpan],
    wrap_width: usize,
    proto: Proto,
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    rows: &mut Vec<VisualRow>,
    placements: &mut Vec<ImagePlacement>,
) {
    let wrap_width = wrap_width.max(4);
    let len = line_text.len();
    let mut concealed = vec![false; len];
    let mut styles = vec![SpanStyle::default(); len];

    // 1. Heading prefix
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

    // 2. Inline code spans first so markers inside backticks stay literal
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

    // 3. Inline math replacements
    let mut math_spans: Vec<(usize, usize, String, Option<usize>)> = Vec::new();
    for m in inline_math {
        let s = m.start.min(len);
        let e = m.end.min(len);
        if s >= e || protected[s..e].iter().any(|&p| p) {
            continue;
        }
        protected[s..e].fill(true);
        for st in &mut styles[s..e] {
            st.inline_math = true;
        }
        if reveal {
            // Highlight opening/closing '$' delimiters subtly when revealed
            if line_text.as_bytes().get(s) == Some(&b'$') {
                styles[s].marker = true;
            }
            if e > s && line_text.as_bytes().get(e - 1) == Some(&b'$') {
                styles[e - 1].marker = true;
            }
        } else {
            let placement_idx = if proto.supports_images() {
                rasterizer
                    .rasterize_math(&m.latex, false, palette)
                    .ok()
                    .map(|image| {
                        let cols = fit_inline_math_cols(&image, wrap_width);
                        let image_id = stable_image_id("math-i", &m.latex);
                        let idx = placements.len();
                        placements.push(ImagePlacement {
                            image_id,
                            placement_id: (idx as u32) + 1,
                            kind: PlacementKind::InlineMath,
                            source_line: line_idx,
                            vrow_start: 0, // populated when emitting row
                            col_start: 0,
                            cols,
                            rows: 1,
                            inline: true,
                            image,
                            label: m.latex.clone(),
                        });
                        idx
                    })
            } else {
                None
            };
            math_spans.push((s, e, m.latex.clone(), placement_idx));
        }
    }

    // 4. Bold (**...**)
    for (s, e) in find_delimited_pairs(line_text, "**", "**", &protected) {
        for st in &mut styles[s..e] {
            st.bold = true;
        }
        for st in &mut styles[s..s + 2] {
            st.marker = true;
        }
        for st in &mut styles[e - 2..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + 2].fill(true);
            concealed[e - 2..e].fill(true);
        }
    }

    // 5. Italic (*...*) avoiding already-marked bold delimiters
    for (s, e) in find_single_star_pairs(line_text, &protected, &styles) {
        for st in &mut styles[s..e] {
            st.italic = true;
        }
        styles[s].marker = true;
        styles[e - 1].marker = true;
        if !reveal {
            concealed[s] = true;
            concealed[e - 1] = true;
        }
    }

    // 6. Strikethrough (~~...~~)
    for (s, e) in find_delimited_pairs(line_text, "~~", "~~", &protected) {
        for st in &mut styles[s..e] {
            st.strike = true;
        }
        for st in &mut styles[s..s + 2] {
            st.marker = true;
        }
        for st in &mut styles[e - 2..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + 2].fill(true);
            concealed[e - 2..e].fill(true);
        }
    }

    // 7. Highlight (==...==)
    for (s, e) in find_delimited_pairs(line_text, "==", "==", &protected) {
        for st in &mut styles[s..e] {
            st.highlight = true;
        }
        for st in &mut styles[s..s + 2] {
            st.marker = true;
        }
        for st in &mut styles[e - 2..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + 2].fill(true);
            concealed[e - 2..e].fill(true);
        }
    }

    // 8. Wiki-links ([[Target]] or [[Target|Alias]])
    for (s, e) in find_delimited_pairs(line_text, "[[", "]]", &protected) {
        for st in &mut styles[s..e] {
            st.wiki_link = true;
        }
        for st in &mut styles[s..s + 2] {
            st.marker = true;
        }
        for st in &mut styles[e - 2..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + 2].fill(true);
            concealed[e - 2..e].fill(true);
            if let Some(pipe_rel) = line_text[s + 2..e - 2].find('|') {
                concealed[s + 2..s + 2 + pipe_rel + 1].fill(true);
            }
        }
    }

    // Emit wrapped VisualRows with exact Slot records
    let mut cur_spans: Vec<StyledSpan> = Vec::new();
    let mut cur_slots: Vec<Slot> = Vec::new();
    let mut cur_col = 0usize;

    let flush_row = |rows: &mut Vec<VisualRow>,
                     cur_spans: &mut Vec<StyledSpan>,
                     cur_slots: &mut Vec<Slot>,
                     cur_col: &mut usize,
                     end: bool| {
        rows.push(VisualRow {
            kind: RowKind::Text,
            source_line: Some(line_idx),
            spans: std::mem::take(cur_spans),
            slots: std::mem::take(cur_slots),
            total_width: *cur_col,
            indent_cols: 0,
            in_drawer: false,
            in_active_line: reveal,
            centered: false,
            block_end_line: end,
        });
        *cur_col = 0;
    };

    let push_styled = |cur_spans: &mut Vec<StyledSpan>,
                       text: &str,
                       style: SpanStyle,
                       width: usize,
                       inline_image_idx: Option<usize>| {
        if inline_image_idx.is_none()
            && let Some(last) = cur_spans.last_mut()
            && last.style == style
            && last.inline_image_idx.is_none()
        {
            last.text.push_str(text);
            last.width += width;
            return;
        }
        cur_spans.push(StyledSpan {
            text: text.to_owned(),
            style,
            width,
            inline_image_idx,
        });
    };

    let mut skip_until = 0usize;
    for (b_start, g) in line_text.grapheme_indices(true) {
        if b_start < skip_until {
            continue;
        }
        let b_end = b_start + g.len();

        // Check inline math replacement starting at b_start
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
            if cur_col > 0 && cur_col + disp_width > wrap_width {
                flush_row(rows, &mut cur_spans, &mut cur_slots, &mut cur_col, false);
            }
            if let Some(idx) = img_idx {
                placements[*idx].vrow_start = rows.len();
                placements[*idx].col_start = cur_col;
            }
            push_styled(
                &mut cur_spans,
                &disp_text,
                SpanStyle {
                    inline_math: true,
                    ..SpanStyle::default()
                },
                disp_width,
                *img_idx,
            );
            cur_slots.push(Slot {
                source_line: line_idx,
                byte_start: b_start,
                byte_end: *m_end,
                col: cur_col,
                width: disp_width,
                visible: true,
            });
            cur_col += disp_width;
            skip_until = *m_end;
            continue;
        }

        if concealed[b_start] {
            cur_slots.push(Slot {
                source_line: line_idx,
                byte_start: b_start,
                byte_end: b_end,
                col: cur_col,
                width: 0,
                visible: false,
            });
            continue;
        }

        let w = grapheme_width(g);
        if cur_col > 0 && cur_col + w > wrap_width {
            flush_row(rows, &mut cur_spans, &mut cur_slots, &mut cur_col, false);
        }
        push_styled(&mut cur_spans, g, styles[b_start], w, None);
        cur_slots.push(Slot {
            source_line: line_idx,
            byte_start: b_start,
            byte_end: b_end,
            col: cur_col,
            width: w,
            visible: true,
        });
        cur_col += w;
    }

    flush_row(rows, &mut cur_spans, &mut cur_slots, &mut cur_col, true);
}

fn heading_prefix(line: &str) -> Option<(u8, usize)> {
    let bytes = line.as_bytes();
    let hashes = bytes.iter().take_while(|&&b| b == b'#').count();
    if (1..=6).contains(&hashes) && bytes.get(hashes) == Some(&b' ') {
        Some((hashes as u8, hashes + 1))
    } else {
        None
    }
}

fn build_plain_slots(line_idx: usize, line_text: &str, start_byte: usize) -> Vec<Slot> {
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
            });
        } else {
            let w = grapheme_width(g);
            slots.push(Slot {
                source_line: line_idx,
                byte_start: b,
                byte_end: b + g.len(),
                col,
                width: w,
                visible: true,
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
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + open.len() <= bytes.len() {
        if protected[i] {
            i += 1;
            continue;
        }
        if line[i..].starts_with(open)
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
        if protected[i] || styles[i].marker {
            i += 1;
            continue;
        }
        if bytes[i] == b'*' && bytes.get(i + 1) != Some(&b'*') && (i == 0 || bytes[i - 1] != b'*') {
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

fn fit_block_cells(image: &RasterImage, max_cols: usize, max_rows: u16) -> (u16, u16) {
    let nat_cols = (image.width_px as f32 / CELL_PX_W).ceil().max(1.0);
    let nat_rows = (image.height_px as f32 / CELL_PX_H).ceil().max(1.0);
    let mut scale = 1.0_f32;
    let max_c = max_cols.max(8) as f32;
    let max_r = max_rows.max(1) as f32;
    if nat_cols > max_c {
        scale = scale.min(max_c / nat_cols);
    }
    if nat_rows * scale > max_r {
        scale = scale.min(max_r / nat_rows);
    }
    let cols = (nat_cols * scale).round().clamp(1.0, max_c) as u16;
    let rows = (nat_rows * scale).round().clamp(1.0, max_r) as u16;
    (cols, rows)
}

fn fit_inline_math_cols(image: &RasterImage, max_cols: usize) -> u16 {
    let aspect = image.width_px as f32 / image.height_px.max(1) as f32;
    // A single terminal cell is ~1:2 (width:height).
    let cols = (aspect * 2.0).ceil().max(2.0) as usize;
    cols.min(max_cols.max(2)) as u16
}

fn stable_image_id(kind: &str, content: &str) -> u32 {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    content.hash(&mut hasher);
    let raw = (hasher.finish() & 0x00FF_FFFF) as u32;
    raw.max(1)
}

pub fn grapheme_width(g: &str) -> usize {
    if g.contains('\u{200d}') || g.chars().any(is_emoji_base) {
        return 2;
    }
    UnicodeWidthStr::width(g)
}

fn is_emoji_base(ch: char) -> bool {
    matches!(ch as u32, 0x1F300..=0x1FAFF | 0x2600..=0x27BF)
}

pub fn display_width(text: &str) -> usize {
    text.graphemes(true).map(grapheme_width).sum()
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}

/// Ensures cursor's visual row is visible inside a viewport of height `viewport_rows`.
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

/// Preserves the viewport anchor line when switching modes (`Read <-> Edit <-> Source`).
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
mod tests {
    use super::*;
    use crate::theme::CATPPUCCIN_MOCHA;

    const SAMPLE_DOC: &str = "\
---
title: Architecture Note
tags: [arch, tui]
date: 2026-12-30
---
# 标题一级 Heading One

## 二级标题 Subheading

中英文混排 **加粗重点** 与 `inline_code` 以及 [[目标文档]] 和 $x^2 + 1$ 行内公式。

这是一段非常长非常长的中文与 English 混合软折行测试段落包含 Emoji 😀🚀 用来验证双向坐标映射在折行与代理对处绝不会发生越界或崩溃。

```rust
let rendered = true;
```

```mermaid
flowchart LR
  A[输入] --> B[渲染]
```

$$
L(\\theta) = \\sum_{i=1}^{n} w_i
$$
";

    #[test]
    fn conceal_and_reveal_toggle_and_round_trip_every_grapheme() {
        let mut raster = Rasterizer::new();
        let line_idx = 9usize; // mixed CJK + **bold** + `code` + [[link]] + $math$
        let lines: Vec<&str> = SAMPLE_DOC.split('\n').collect();
        let target_line = lines[line_idx];
        assert!(target_line.contains("[[目标文档]]"));

        // Cursor on line 5: line 9 is concealed
        let concealed_layout = build_visual_layout(LayoutParams {
            text: SAMPLE_DOC,
            mode: Mode::Edit,
            proto: Proto::Ascii,
            lang: Lang::Zh,
            cursor: SourcePos {
                line: 5,
                byte_col: 0,
            },
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 60,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let vrow9 = concealed_layout.line_to_first_vrow[line_idx];
        let rendered9 = concealed_layout.rows[vrow9].plain_text();
        assert!(
            !rendered9.contains("**"),
            "bold markers must hide: {rendered9}"
        );
        assert!(
            !rendered9.contains("[["),
            "wikilink brackets must hide: {rendered9}"
        );
        assert!(
            !rendered9.contains("]]"),
            "wikilink brackets must hide: {rendered9}"
        );
        assert!(
            !rendered9.contains('`'),
            "code ticks must hide: {rendered9}"
        );
        assert!(
            !rendered9.contains('$'),
            "math delimiters must hide: {rendered9}"
        );

        // Frontmatter collapsed to one line
        assert!(matches!(
            concealed_layout.rows[0].kind,
            RowKind::FrontmatterSummary { .. }
        ));

        // Cursor enters line 9: markers expand in place & every grapheme round-trips 100%
        let revealed_layout = build_visual_layout(LayoutParams {
            text: SAMPLE_DOC,
            mode: Mode::Edit,
            proto: Proto::Ascii,
            lang: Lang::Zh,
            cursor: SourcePos {
                line: line_idx,
                byte_col: 0,
            },
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 60,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let rev_vrow9 = revealed_layout.line_to_first_vrow[line_idx];
        let rev_rendered9: String = revealed_layout.rows[rev_vrow9..]
            .iter()
            .take_while(|r| r.source_line == Some(line_idx))
            .map(VisualRow::plain_text)
            .collect();
        assert!(rev_rendered9.contains("**加粗重点**"));
        assert!(rev_rendered9.contains("`inline_code`"));
        assert!(rev_rendered9.contains("[[目标文档]]"));
        assert!(rev_rendered9.contains("$x^2 + 1$"));

        // Verify 100% round-trip on line 9 (markers, CJK, ASCII) AND line 11 (soft wrap + Emoji!)
        for test_line in [line_idx, 11usize] {
            let line_str = lines[test_line];
            let lyt = build_visual_layout(LayoutParams {
                text: SAMPLE_DOC,
                mode: Mode::Edit,
                proto: Proto::Ascii,
                lang: Lang::Zh,
                cursor: SourcePos {
                    line: test_line,
                    byte_col: 0,
                },
                is_mmd: false,
                syntax_lang: None,
                pending_table_space: None,
                content_width: 32, // forces multiple soft wraps
                diagram_drawer_collapsed: None,
                osc66_heading_scale: true,
                palette: &CATPPUCCIN_MOCHA,
                rasterizer: &mut raster,
            });
            for (byte_col, g) in line_str.grapheme_indices(true) {
                let s = SourcePos {
                    line: test_line,
                    byte_col,
                };
                let v = lyt.source_to_visual(s);
                let back = lyt.visual_to_source(v);
                assert_eq!(
                    back, s,
                    "round-trip mismatch at line {test_line} byte {byte_col} ({g:?}): v={v:?}"
                );
            }
            // End-of-line round-trip
            let eol = SourcePos {
                line: test_line,
                byte_col: line_str.len(),
            };
            let v_eol = lyt.source_to_visual(eol);
            assert_eq!(lyt.visual_to_source(v_eol), eol);
        }
    }

    #[test]
    fn mermaid_drawer_opens_above_diagram_and_mode_switch_preserves_anchor() {
        let mut raster = Rasterizer::new();
        let mermaid_line = 18usize;
        let lyt_edit_drawer = build_visual_layout(LayoutParams {
            text: SAMPLE_DOC,
            mode: Mode::Edit,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos {
                line: mermaid_line,
                byte_col: 0,
            },
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        assert_eq!(lyt_edit_drawer.active_diagram_drawer, Some(0));
        let caption_pos = lyt_edit_drawer
            .rows
            .iter()
            .position(|r| matches!(r.kind, RowKind::DrawerCaption { .. }))
            .expect("drawer caption");
        let img_pos = lyt_edit_drawer
            .rows
            .iter()
            .position(|r| matches!(r.kind, RowKind::ImageSlice { .. }))
            .expect("diagram image below drawer");
        assert!(caption_pos < img_pos, "drawer must render above diagram");

        // Mode switch anchor preservation: Read -> Edit -> Source
        let lyt_read = build_visual_layout(LayoutParams {
            text: SAMPLE_DOC,
            mode: Mode::Read,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos {
                line: 9,
                byte_col: 0,
            },
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let read_scroll = lyt_read.line_to_first_vrow[9].saturating_sub(4);
        let read_offset = lyt_read.line_to_first_vrow[9] - read_scroll;

        let lyt_src = build_visual_layout(LayoutParams {
            text: SAMPLE_DOC,
            mode: Mode::Source,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos {
                line: 9,
                byte_col: 0,
            },
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let src_scroll = preserve_anchor_scroll(&lyt_read, read_scroll, 9, &lyt_src, 12);
        let src_offset = lyt_src.line_to_first_vrow[9].saturating_sub(src_scroll);
        assert!(
            src_offset.abs_diff(read_offset) <= 1,
            "anchor shifted too far: read={read_offset}, src={src_offset}"
        );
    }
}
