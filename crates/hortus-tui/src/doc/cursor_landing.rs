// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Unified `Mode::Edit` cursor landing sanitizer across open, jump, search, reload, and mode switches.

use crate::doc::cache::LineRole;
use crate::doc::edit_blocks::drawer_range_in_parsed;
use crate::doc::session::DocSession;
use crate::doc::{Mode, SourcePos};
use hortus_document::DocumentKind;
use hortus_document::table_model::column_at_byte;

impl DocSession {
    /// Ensures `self.cursor` in Markdown `Mode::Edit` does not rest on a `HiddenCodeFence`,
    /// a GFM table delimiter row (`| --- | --- |`), or an unexpanded multi-line `DrawerFence`
    /// that has an internal body line.
    pub(crate) fn sanitize_edit_cursor_landing(&mut self) {
        if self.mode != Mode::Edit || self.kind != DocumentKind::Markdown {
            return;
        }
        let parsed = self.ensure_parsed_mut();
        if parsed.line_starts.is_empty() {
            return;
        }
        let line = self.cursor.line.min(parsed.line_starts.len() - 1);
        let role = parsed.line_role(line);

        if role.is_hidden_code_fence() && !parsed.is_editable_unclosed_opener(line) {
            let line_count = parsed.line_starts.len();
            let is_hidden = |l: usize| {
                parsed.line_role(l).is_hidden_code_fence() && !parsed.is_editable_unclosed_opener(l)
            };
            let target_line = ((line + 1)..line_count)
                .find(|&l| !is_hidden(l))
                .or_else(|| (0..line).rev().find(|&l| !is_hidden(l)));
            if let Some(tline) = target_line {
                let col = if tline > line {
                    parsed.code_body_indent_len(tline)
                } else {
                    parsed.line_str(tline).len()
                };
                self.cursor = SourcePos {
                    line: tline,
                    byte_col: col,
                };
                self.active_table_cell = None;
                self.pending_table_space = None;
                self.preferred_col = None;
                return;
            }
        }

        if let Some(tbl) = parsed.table_at_line(line)
            && line == tbl.start_line + 1
        {
            let col = column_at_byte(parsed.line_str(line), self.cursor.byte_col)
                .min(tbl.model.col_count().saturating_sub(1));
            let tbl_start = tbl.start_line;
            drop(parsed);
            self.focus_table_cell(tbl_start, 0, col, false);
            return;
        }

        if let LineRole::DrawerFence {
            block_start,
            block_end,
        } = role
            && !parsed.is_editable_unclosed_opener(line)
            && block_end > block_start + 1
        {
            let is_expanded = self
                .expanded_drawer
                .and_then(|id| drawer_range_in_parsed(&parsed, id))
                == Some((block_start, block_end));
            if !is_expanded {
                let target_line = if line == block_end {
                    block_end - 1
                } else {
                    block_start + 1
                };
                self.cursor = SourcePos {
                    line: target_line,
                    byte_col: 0,
                };
                self.active_table_cell = None;
                self.pending_table_space = None;
                self.preferred_col = None;
            }
        }
    }
}
