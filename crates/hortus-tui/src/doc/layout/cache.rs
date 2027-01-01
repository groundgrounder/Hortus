// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Invariant-keyed `VisualLayout` cache with incremental two-line cursor patches.

use crate::doc::layout::inline::{layout_markdown_line, wrap_plain_line};
use crate::doc::layout::{RowKind, SpanStyle, VisualLayout, VisualRow};
use crate::doc::session::DocSession;
use crate::doc::{DrawerId, Mode, PendingTableSpace};
use crate::graphics::Rasterizer;
use crate::i18n::Lang;
use crate::theme::Palette;
use crate::tty::{CellMetrics, ImageRegistry, Proto};
use hortus_document::DocumentKind;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutCacheKey {
    pub tab_id: u64,
    pub doc_revision: u64,
    pub doc_epoch: u64,
    pub mode: Mode,
    pub proto: Proto,
    pub lang: Lang,
    pub content_width: usize,
    pub osc66_enabled: bool,
    pub vim_drawer_opt_in: bool,
    pub collapsed_drawer: Option<DrawerId>,
    pub expanded_drawer: Option<DrawerId>,
    pub active_table_cell: Option<(usize, usize, usize)>,
    pub pending_table_space: Option<PendingTableSpace>,
    pub palette_fingerprint: u64,
    pub palette_ansi: bool,
    pub cell_metrics: CellMetrics,
    pub cursor_line: Option<usize>,
}

impl LayoutCacheKey {
    pub(crate) fn same_except_cursor_line(&self, other: &Self) -> bool {
        self.tab_id == other.tab_id
            && self.doc_revision == other.doc_revision
            && self.doc_epoch == other.doc_epoch
            && self.mode == other.mode
            && self.proto == other.proto
            && self.lang == other.lang
            && self.content_width == other.content_width
            && self.osc66_enabled == other.osc66_enabled
            && self.vim_drawer_opt_in == other.vim_drawer_opt_in
            && self.collapsed_drawer == other.collapsed_drawer
            && self.expanded_drawer == other.expanded_drawer
            && self.active_table_cell == other.active_table_cell
            && self.pending_table_space == other.pending_table_space
            && self.palette_fingerprint == other.palette_fingerprint
            && self.palette_ansi == other.palette_ansi
            && self.cell_metrics == other.cell_metrics
    }
}

#[derive(Default)]
pub struct VisualLayoutCache {
    key: Option<LayoutCacheKey>,
    layout: Option<Arc<VisualLayout>>,
}

impl VisualLayoutCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.key = None;
        self.layout = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn get_or_build(
        &mut self,
        tab_id: u64,
        session: &mut DocSession,
        proto: Proto,
        lang: Lang,
        osc66_enabled: bool,
        vim_drawer_opt_in: bool,
        palette: &Palette,
        cell_metrics: CellMetrics,
        image_registry: &mut ImageRegistry,
        rasterizer: &mut Rasterizer,
        content_width: usize,
        cold_builder: impl FnOnce(
            &mut DocSession,
            Proto,
            Lang,
            bool,
            bool,
            &Palette,
            CellMetrics,
            &mut ImageRegistry,
            &mut Rasterizer,
            usize,
        ) -> VisualLayout,
    ) -> (Arc<VisualLayout>, bool) {
        if vim_drawer_opt_in {
            session.sync_expanded_drawer_for_cursor();
        } else {
            session.expanded_drawer = None;
        }
        let cursor_line = (session.mode != Mode::Read).then_some(session.cursor.line);
        let next_key = LayoutCacheKey {
            tab_id,
            doc_revision: session.doc.revision(),
            doc_epoch: session.doc_epoch,
            mode: session.mode,
            proto,
            lang,
            content_width: content_width.max(4),
            osc66_enabled,
            vim_drawer_opt_in,
            collapsed_drawer: session.collapsed_drawer,
            expanded_drawer: session.expanded_drawer,
            active_table_cell: session.active_table_cell,
            pending_table_space: session.pending_table_space,
            palette_fingerprint: palette.cache_fingerprint(),
            palette_ansi: palette.ansi,
            cell_metrics,
            cursor_line,
        };

        if let (Some(prev_key), Some(prev_layout)) = (self.key.as_ref(), self.layout.as_ref()) {
            if *prev_key == next_key {
                return (Arc::clone(prev_layout), true);
            }
            if prev_key.same_except_cursor_line(&next_key)
                && let (Some(old_line), Some(new_line)) =
                    (prev_key.cursor_line, next_key.cursor_line)
                && old_line != new_line
            {
                let mut cloned = (**prev_layout).clone();
                if try_patch_cursor_line(
                    &mut cloned,
                    session,
                    old_line,
                    new_line,
                    next_key.content_width,
                    proto,
                    osc66_enabled,
                    cell_metrics,
                    image_registry,
                    palette,
                    rasterizer,
                ) {
                    let arc = Arc::new(cloned);
                    self.key = Some(next_key);
                    self.layout = Some(Arc::clone(&arc));
                    return (arc, true);
                }
            }
        }

        let built = Arc::new(cold_builder(
            session,
            proto,
            lang,
            osc66_enabled,
            vim_drawer_opt_in,
            palette,
            cell_metrics,
            image_registry,
            rasterizer,
            content_width,
        ));
        self.key = Some(next_key);
        self.layout = Some(Arc::clone(&built));
        (built, false)
    }
}

fn line_range_for(layout: &VisualLayout, line: usize) -> Option<(usize, usize)> {
    let start = *layout.line_to_first_vrow.get(line)?;
    let mut end = start;
    while end < layout.rows.len() && layout.rows[end].source_line == Some(line) {
        end += 1;
    }
    if end == start {
        return None;
    }
    Some((start, end))
}

fn line_is_patchable_markdown(layout: &VisualLayout, session: &DocSession, line: usize) -> bool {
    let parsed = session.parsed();
    if parsed.kind != DocumentKind::Markdown {
        return false;
    }
    if parsed.scanned.frontmatter_end.is_some_and(|e| line <= e) {
        return false;
    }
    if parsed
        .scanned
        .diagrams
        .iter()
        .any(|b| line >= b.start_line && line <= b.end_line)
    {
        return false;
    }
    if parsed
        .scanned
        .display_math
        .iter()
        .any(|b| line >= b.start_line && line <= b.end_line)
    {
        return false;
    }
    if parsed
        .scanned
        .code_blocks
        .iter()
        .any(|b| line >= b.start_line && line <= b.end_line)
    {
        return false;
    }
    if parsed
        .tables
        .iter()
        .any(|t| line >= t.start_line && line <= t.end_line)
    {
        return false;
    }
    if parsed.scanned.inline_math.iter().any(|m| m.line == line) {
        return false;
    }
    let Some((s, e)) = line_range_for(layout, line) else {
        return false;
    };
    !layout.rows[s..e].iter().any(|r| {
        !matches!(r.kind, RowKind::Text)
            || r.in_drawer
            || r.spans.iter().any(|sp| sp.inline_image_idx.is_some())
    })
}

fn splice_line_rows(layout: &mut VisualLayout, line: usize, new_rows: Vec<VisualRow>) -> bool {
    let Some((old_start, old_end)) = line_range_for(layout, line) else {
        return false;
    };
    let old_len = old_end - old_start;
    let new_len = new_rows.len();
    layout.rows.splice(old_start..old_end, new_rows);
    if new_len != old_len {
        let delta = new_len as isize - old_len as isize;
        let shift = |v: &mut usize| {
            if delta >= 0 {
                *v = v.saturating_add(delta as usize);
            } else {
                *v = v.saturating_sub(delta.unsigned_abs());
            }
        };
        for v in layout.line_to_first_vrow.iter_mut().skip(line + 1) {
            shift(v);
        }
        for fb in &mut layout.foldables {
            if fb.start_line > line {
                shift(&mut fb.vrow_start);
                shift(&mut fb.vrow_end);
            }
        }
        for pl in &mut layout.placements {
            if pl.source_line > line {
                shift(&mut pl.vrow_start);
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn try_patch_cursor_line(
    layout: &mut VisualLayout,
    session: &DocSession,
    old_line: usize,
    new_line: usize,
    content_width: usize,
    proto: Proto,
    osc66_enabled: bool,
    cell_metrics: CellMetrics,
    image_registry: &mut ImageRegistry,
    palette: &Palette,
    rasterizer: &mut Rasterizer,
) -> bool {
    if session.mode == Mode::Source {
        if let Some((s, e)) = line_range_for(layout, old_line) {
            for r in &mut layout.rows[s..e] {
                r.in_active_line = false;
            }
        } else {
            return false;
        }
        if let Some((s, e)) = line_range_for(layout, new_line) {
            for r in &mut layout.rows[s..e] {
                r.in_active_line = true;
            }
        } else {
            return false;
        }
        return true;
    }

    if session.mode != Mode::Edit || session.kind != DocumentKind::Markdown {
        if session.kind == DocumentKind::PlainText && session.syntax_lang.is_none() {
            let parsed = session.parsed();
            if old_line >= parsed.line_starts.len() || new_line >= parsed.line_starts.len() {
                return false;
            }
            for (line, active) in [(old_line, false), (new_line, true)] {
                let mut rows = Vec::new();
                wrap_plain_line(
                    line,
                    parsed.line_str(line),
                    content_width,
                    0,
                    SpanStyle::default(),
                    false,
                    active,
                    &mut rows,
                );
                if !splice_line_rows(layout, line, rows) {
                    return false;
                }
            }
            return true;
        }
        return false;
    }

    if osc66_enabled && proto.supports_osc66() {
        let parsed = session.parsed();
        for line in [old_line, new_line] {
            if line < parsed.line_starts.len()
                && parsed.line_str(line).trim_start().starts_with("# ")
            {
                return false;
            }
        }
    }

    if !line_is_patchable_markdown(layout, session, old_line)
        || !line_is_patchable_markdown(layout, session, new_line)
    {
        return false;
    }

    let parsed = session.parsed();
    for (line, reveal) in [(old_line, false), (new_line, true)] {
        let mut new_rows = Vec::new();
        let mut dummy_placements = Vec::new();
        layout_markdown_line(
            line,
            parsed.line_str(line),
            reveal,
            &[],
            content_width,
            proto,
            cell_metrics,
            image_registry,
            palette,
            rasterizer,
            &mut new_rows,
            &mut dummy_placements,
        );
        if !dummy_placements.is_empty() || !splice_line_rows(layout, line, new_rows) {
            return false;
        }
    }
    true
}
