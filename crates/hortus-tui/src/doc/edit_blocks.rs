// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Table cell and fenced code block editing operations on `DocSession`.

use crate::doc::session::DocSession;
use crate::doc::undo::UndoGroupKind;
use crate::doc::{
    Mode, PendingTableSpace, SourcePos, WrapAffinity, next_grapheme_boundary,
    prev_grapheme_boundary, snap_to_grapheme_boundary,
};
use hortus_document::DocumentKind;
use hortus_document::code_syntax::{FencedCodeModel, leading_indent_prefix};
use hortus_document::table_model::{
    TableBlock, column_at_byte, display_byte_to_source_byte, source_byte_to_display_byte,
    source_cell_byte_span, unescape_cell_for_display,
};

impl DocSession {
    /// Returns `(table_block, model_row, col)` when in `Edit` mode inside a GFM table.
    /// Reads directly from the revision-cached `ParsedDoc` so boundaries match layout.
    pub(crate) fn table_at_cursor(&self) -> Option<(TableBlock, usize, usize)> {
        if self.mode != Mode::Edit || self.kind != DocumentKind::Markdown {
            return None;
        }
        let parsed = self.parsed();
        let block = parsed.table_at_line(self.cursor.line)?.clone();
        let row = if self.cursor.line <= block.start_line + 1 {
            0
        } else {
            (self.cursor.line - block.start_line - 1).min(block.model.row_count().saturating_sub(1))
        };
        let col = if let Some((tbl, ar, ac)) = self.active_table_cell
            && tbl == block.start_line
            && ar == row
            && ac < block.model.col_count()
        {
            ac
        } else {
            column_at_byte(parsed.line_str(self.cursor.line), self.cursor.byte_col)
                .min(block.model.col_count().saturating_sub(1))
        };
        Some((block, row, col))
    }

    /// Returns `(start_line, end_line, model)` when in `Edit` mode inside a non-Mermaid fenced code block.
    fn code_block_at_cursor(&self) -> Option<(usize, usize, FencedCodeModel)> {
        if self.mode != Mode::Edit || self.kind != DocumentKind::Markdown {
            return None;
        }
        let parsed = self.parsed();
        let c = parsed
            .scanned
            .code_blocks
            .iter()
            .find(|c| self.cursor.line >= c.start_line && self.cursor.line <= c.end_line)?;
        if self.cursor.line == c.start_line && !c.has_closing_fence {
            return None;
        }
        let raw = parsed.lines()[c.start_line..=c.end_line].join("\n");
        let model = FencedCodeModel::parse(&raw)?;
        Some((c.start_line, c.end_line, model))
    }

    fn replace_line_range(
        &mut self,
        start_line: usize,
        end_line: usize,
        replacement: &str,
    ) -> bool {
        let parsed = self.ensure_parsed_mut();
        if end_line >= parsed.line_starts.len() {
            return false;
        }
        let end_len = parsed.line_str(end_line).len();
        let start_u16 = parsed.pos_to_utf16(SourcePos {
            line: start_line,
            byte_col: 0,
        });
        let end_u16 = parsed.pos_to_utf16(SourcePos {
            line: end_line,
            byte_col: end_len,
        });
        if self
            .doc
            .replace(start_u16, end_u16.saturating_sub(start_u16), replacement)
            .is_ok()
        {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn active_pending_spaces(
        &self,
        start_line: usize,
        row: usize,
        col: usize,
    ) -> (usize, usize) {
        self.pending_table_space
            .filter(|p| p.table_start_line == start_line && p.row == row && p.col == col)
            .map_or((0, 0), |p| (p.leading, p.trailing))
    }

    pub(crate) fn focus_table_cell(
        &mut self,
        table_start_line: usize,
        row: usize,
        col: usize,
        at_end: bool,
    ) {
        let parsed = self.ensure_parsed_mut();
        let target_line = if row == 0 {
            table_start_line
        } else {
            table_start_line + 1 + row
        };
        let line_text = parsed.line_str(target_line);
        let byte_col = if let Some((cell_start, raw_cell)) = source_cell_byte_span(line_text, col) {
            if at_end {
                cell_start + raw_cell.len()
            } else {
                cell_start
            }
        } else {
            // Short row missing column `col`: keep virtual identity explicitly instead of `byte_col = 0`.
            line_text.len()
        };
        self.cursor = SourcePos {
            line: target_line,
            byte_col,
        };
        self.cursor_affinity = WrapAffinity::Downstream;
        self.active_table_cell = Some((table_start_line, row, col));
        self.preferred_col = None;
        self.pending_table_space = None;
    }

    fn commit_table_cell_edit(
        &mut self,
        mut block: TableBlock,
        row: usize,
        col: usize,
        new_display: &str,
        new_disp_cursor: usize,
    ) {
        let trimmed_all = new_display.trim_matches([' ', '\t']);
        let (keep_leading, keep_trailing, adjusted_cursor) = if trimmed_all.is_empty() {
            let spaces = new_display.len();
            (0, spaces, new_disp_cursor.min(spaces))
        } else {
            let lead_spaces = new_display
                .bytes()
                .take_while(|&b| matches!(b, b' ' | b'\t'))
                .count();
            let trail_spaces = new_display
                .bytes()
                .rev()
                .take_while(|&b| matches!(b, b' ' | b'\t'))
                .count();
            let keep_lead = if lead_spaces > 0 && new_disp_cursor <= lead_spaces {
                lead_spaces
            } else {
                0
            };
            let keep_trail =
                if trail_spaces > 0 && new_disp_cursor >= new_display.len() - trail_spaces {
                    trail_spaces
                } else {
                    0
                };
            let adj = new_disp_cursor.saturating_sub(lead_spaces);
            (keep_lead, keep_trail, adj)
        };
        block.model.set_cell(row, col, new_display);
        block.model.line_ending = "\n".into();
        block.model.trailing_newline = false;
        let serialized = block.model.serialize();
        if !self.replace_line_range(block.start_line, block.end_line, &serialized) {
            return;
        }
        let target_line = if row == 0 {
            block.start_line
        } else {
            block.start_line + 1 + row
        };
        let parsed = self.ensure_parsed_mut();
        let line_text = parsed.line_str(target_line);
        let (cell_start, new_raw) = source_cell_byte_span(line_text, col).unwrap_or((0, ""));
        let new_disp_stored = unescape_cell_for_display(new_raw);
        let clamped_disp =
            snap_to_grapheme_boundary(&new_disp_stored, adjusted_cursor.min(new_disp_stored.len()));
        let raw_off = display_byte_to_source_byte(new_raw, clamped_disp);
        self.cursor = SourcePos {
            line: target_line,
            byte_col: cell_start + raw_off,
        };
        self.cursor_affinity = WrapAffinity::Downstream;
        self.active_table_cell = Some((block.start_line, row, col));
        self.preferred_col = None;
        self.pending_table_space =
            (keep_leading > 0 || keep_trailing > 0).then_some(PendingTableSpace {
                table_start_line: block.start_line,
                row,
                col,
                leading: keep_leading,
                trailing: keep_trailing,
            });
    }

    pub(crate) fn current_table_cell_display(
        &self,
        block: &TableBlock,
        row: usize,
        col: usize,
    ) -> (String, usize) {
        let parsed = self.parsed();
        let src_line = if row == 0 {
            block.start_line
        } else {
            block.start_line + 1 + row
        };
        let line_text = parsed.line_str(src_line);
        let (pending_lead, pending_trail) = self.active_pending_spaces(block.start_line, row, col);
        let Some((cell_start, raw_cell)) = source_cell_byte_span(line_text, col) else {
            let disp = " ".repeat(pending_lead + pending_trail);
            let cursor = disp.len();
            return (disp, cursor);
        };
        let base_disp = unescape_cell_for_display(raw_cell);
        let raw_off = self
            .cursor
            .byte_col
            .saturating_sub(cell_start)
            .min(raw_cell.len());
        let mut disp_cursor = source_byte_to_display_byte(raw_cell, raw_off);
        let mut disp = String::with_capacity(pending_lead + base_disp.len() + pending_trail);
        if pending_lead > 0 {
            disp.push_str(&" ".repeat(pending_lead));
            disp_cursor += pending_lead;
        }
        disp.push_str(&base_disp);
        if pending_trail > 0 {
            let base_end = pending_lead + base_disp.len();
            disp.push_str(&" ".repeat(pending_trail));
            if disp_cursor >= base_end && (pending_lead == 0 || base_disp.is_empty()) {
                disp_cursor = disp.len();
            }
        }
        let snapped = snap_to_grapheme_boundary(&disp, disp_cursor);
        (disp, snapped)
    }

    /// Handles `Tab` / `Shift+Tab` inside a GFM table cell.
    ///
    /// Pressing `Tab` on the final cell appends a new empty row below and focuses its first cell.
    pub fn table_tab(&mut self, reverse: bool) -> bool {
        let Some((mut block, row, col)) = self.table_at_cursor() else {
            return false;
        };
        self.undo.break_group();
        self.pending_table_space = None;
        let row_count = block.model.row_count();
        let col_count = block.model.col_count();
        if reverse {
            let (nr, nc) = if col > 0 {
                (row, col - 1)
            } else if row > 0 {
                (row - 1, col_count.saturating_sub(1))
            } else {
                (0, 0)
            };
            self.focus_table_cell(block.start_line, nr, nc, false);
        } else if col + 1 < col_count {
            self.focus_table_cell(block.start_line, row, col + 1, false);
        } else if row + 1 < row_count {
            self.focus_table_cell(block.start_line, row + 1, 0, false);
        } else if let Some((nr, _)) = block.model.insert_row_below(row, col) {
            let before = self.snapshot_for_undo_mut();
            block.model.line_ending = "\n".into();
            block.model.trailing_newline = false;
            let serialized = block.model.serialize();
            if self.replace_line_range(block.start_line, block.end_line, &serialized) {
                self.focus_table_cell(block.start_line, nr, 0, false);
                self.record_undo(before, UndoGroupKind::Atomic);
            }
        }
        true
    }

    /// Handles `Enter` inside a GFM table cell by advancing to the row below (appending if last).
    pub fn table_enter(&mut self) -> bool {
        let Some((mut block, row, col)) = self.table_at_cursor() else {
            return false;
        };
        self.undo.break_group();
        self.pending_table_space = None;
        if row + 1 < block.model.row_count() {
            self.focus_table_cell(block.start_line, row + 1, col, false);
        } else if let Some((nr, nc)) = block.model.insert_row_below(row, col) {
            let before = self.snapshot_for_undo_mut();
            block.model.line_ending = "\n".into();
            block.model.trailing_newline = false;
            let serialized = block.model.serialize();
            if self.replace_line_range(block.start_line, block.end_line, &serialized) {
                self.focus_table_cell(block.start_line, nr, nc, false);
                self.record_undo(before, UndoGroupKind::Atomic);
            }
        }
        true
    }

    /// Handles `Up` / `Down` inside a GFM table, keeping column index and exiting cleanly at edges.
    pub fn move_table_vertical(&mut self, delta: isize) -> bool {
        let Some((block, row, col)) = self.table_at_cursor() else {
            return false;
        };
        self.undo.break_group();
        self.pending_table_space = None;
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        if delta < 0 {
            if row > 0 {
                self.focus_table_cell(block.start_line, row - 1, col, false);
            } else if block.start_line > 0 {
                self.active_table_cell = None;
                let parsed = self.parsed();
                let prev = block.start_line - 1;
                if let Some(target) = parsed.hidden_fence_skip_target(prev, -1) {
                    self.cursor = target;
                } else {
                    self.cursor = SourcePos {
                        line: prev,
                        byte_col: 0,
                    };
                }
                self.preferred_col = None;
            }
        } else if delta > 0 {
            if row + 1 < block.model.row_count() {
                self.focus_table_cell(block.start_line, row + 1, col, false);
            } else {
                let parsed = self.parsed();
                if block.end_line + 1 < parsed.line_starts.len() {
                    self.active_table_cell = None;
                    let next = block.end_line + 1;
                    if let Some(target) = parsed.hidden_fence_skip_target(next, 1) {
                        self.cursor = target;
                    } else {
                        self.cursor = SourcePos {
                            line: next,
                            byte_col: 0,
                        };
                    }
                    self.preferred_col = None;
                }
            }
        }
        true
    }

    fn code_body_cursor_byte(&self, start_line: usize, model: &FencedCodeModel) -> usize {
        let body = model.body();
        if body.is_empty() && model.had_zero_body_lines() {
            return 0;
        }
        if self.cursor.line <= start_line {
            return 0;
        }
        let body_line_idx = self.cursor.line - start_line - 1;
        let body_lines: Vec<&str> = body.split('\n').collect();
        if body_line_idx >= body_lines.len() {
            return body.len();
        }
        let indent_len = if !body_lines[body_line_idx].is_empty() {
            model.body_indent().len()
        } else {
            0
        };
        let mut off = 0usize;
        for line in &body_lines[..body_line_idx] {
            off += line.len() + 1;
        }
        let local = self.cursor.byte_col.saturating_sub(indent_len);
        off + snap_to_grapheme_boundary(body_lines[body_line_idx], local)
    }

    fn apply_code_body_edit(
        &mut self,
        start_line: usize,
        end_line: usize,
        mut model: FencedCodeModel,
        new_body: String,
        new_body_cursor_byte: usize,
    ) {
        let clamped_byte = snap_to_grapheme_boundary(&new_body, new_body_cursor_byte);
        let new_body_char_off = new_body[..clamped_byte].chars().count();
        model.set_body(&new_body);
        let serialized = model.serialize();
        if !self.replace_line_range(start_line, end_line, &serialized) {
            return;
        }
        if model.body().is_empty() && model.had_zero_body_lines() && model.has_closing_fence() {
            // Virtual empty-body insertion point sits on the closing fence line, not the opening fence.
            self.cursor = SourcePos {
                line: start_line + 1,
                byte_col: 0,
            };
            self.cursor_affinity = WrapAffinity::Downstream;
            self.preferred_col = None;
            return;
        }
        let src_char_off = model.body_char_offset_to_source_offset(new_body_char_off);
        let src_byte_off = serialized
            .char_indices()
            .nth(src_char_off)
            .map_or(serialized.len(), |(b, _)| b);
        let prefix = &serialized[..src_byte_off];
        let line_delta = prefix.bytes().filter(|&b| b == b'\n').count();
        let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
        let byte_col = src_byte_off - line_start;
        self.cursor = SourcePos {
            line: start_line + line_delta,
            byte_col,
        };
        self.cursor_affinity = WrapAffinity::Downstream;
        self.preferred_col = None;
    }

    pub fn insert_text(&mut self, insertion: &str) {
        if insertion.is_empty() || self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        let normalized = insertion.replace("\r\n", "\n").replace('\r', "\n");
        let before = self.snapshot_for_undo_mut();
        let is_single_char = normalized.chars().count() == 1
            && normalized
                .chars()
                .next()
                .is_some_and(|c| c != '\n' && !c.is_control());

        if let Some((block, row, col)) = self.table_at_cursor() {
            let group_kind = if is_single_char {
                UndoGroupKind::InsertChar {
                    line: before.cursor.line,
                    table_cell: Some((block.start_line, row, col)),
                }
            } else {
                UndoGroupKind::Atomic
            };
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            disp.insert_str(disp_cursor, &normalized);
            let next_cursor = disp_cursor + normalized.len();
            self.commit_table_cell_edit(block, row, col, &disp, next_cursor);
            self.record_undo(before, group_kind);
            return;
        }

        let group_kind = if is_single_char {
            UndoGroupKind::InsertChar {
                line: before.cursor.line,
                table_cell: None,
            }
        } else {
            UndoGroupKind::Atomic
        };

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            let mut new_body = model.body().to_owned();
            new_body.insert_str(body_cursor, &normalized);
            self.apply_code_body_edit(
                start_line,
                end_line,
                model,
                new_body,
                body_cursor + normalized.len(),
            );
            self.record_undo(before, group_kind);
            return;
        }

        let parsed = self.ensure_parsed_mut();
        let u16_pos = parsed.pos_to_utf16(self.cursor);
        if self.doc.replace(u16_pos, 0, &normalized).is_err() {
            return;
        }
        self.dirty = true;
        self.preferred_col = None;
        let new_u16 = u16_pos + normalized.encode_utf16().count();
        let updated = self.ensure_parsed_mut();
        self.cursor = updated.utf16_to_pos(new_u16);
        self.record_undo(before, group_kind);
    }

    pub fn insert_newline(&mut self) {
        if self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;

        if self.table_enter() {
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let before_snap = self.snapshot_for_undo_mut();
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            let before = &model.body()[..body_cursor];
            let line_start = before.rfind('\n').map_or(0, |i| i + 1);
            let indent = leading_indent_prefix(&before[line_start..]);
            let insertion = format!("\n{indent}");
            let mut new_body = model.body().to_owned();
            new_body.insert_str(body_cursor, &insertion);
            self.apply_code_body_edit(
                start_line,
                end_line,
                model,
                new_body,
                body_cursor + insertion.len(),
            );
            self.record_undo(before_snap, UndoGroupKind::Atomic);
            return;
        }

        if self.kind == DocumentKind::PlainText && self.syntax_lang.is_some() {
            let parsed = self.parsed();
            let line_text = parsed.line_str(self.cursor.line);
            let before = &line_text[..self.cursor.byte_col.min(line_text.len())];
            let indent = leading_indent_prefix(before).to_owned();
            self.insert_text(&format!("\n{indent}"));
            return;
        }

        self.insert_text("\n");
    }

    pub fn backspace(&mut self) {
        if self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            if disp_cursor == 0 {
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let prev = prev_grapheme_boundary(&disp, disp_cursor);
            disp.replace_range(prev..disp_cursor, "");
            self.commit_table_cell_edit(block, row, col, &disp, prev);
            self.record_undo(before, UndoGroupKind::Atomic);
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            if body_cursor == 0 {
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let mut new_body = model.body().to_owned();
            let prev = prev_grapheme_boundary(&new_body, body_cursor);
            new_body.replace_range(prev..body_cursor, "");
            self.apply_code_body_edit(start_line, end_line, model, new_body, prev);
            self.record_undo(before, UndoGroupKind::Atomic);
            return;
        }

        let parsed = self.ensure_parsed_mut();
        let line_text = parsed.line_str(self.cursor.line);
        if self.cursor.byte_col > 0 {
            let prev = prev_grapheme_boundary(line_text, self.cursor.byte_col);
            let start_u16 = parsed.pos_to_utf16(SourcePos {
                line: self.cursor.line,
                byte_col: prev,
            });
            let end_u16 = parsed.pos_to_utf16(self.cursor);
            if end_u16 > start_u16 {
                let before = self.snapshot_for_undo();
                if self.doc.replace(start_u16, end_u16 - start_u16, "").is_ok() {
                    self.cursor.byte_col = prev;
                    self.dirty = true;
                    self.preferred_col = None;
                    self.record_undo(before, UndoGroupKind::Atomic);
                }
            }
        } else if self.cursor.line > 0 {
            let prev_line_idx = self.cursor.line - 1;
            if parsed.line_role(prev_line_idx).is_protected() {
                self.undo.break_group();
                return;
            }
            let prev_line_len = parsed.line_str(prev_line_idx).len();
            let end_u16 = parsed.pos_to_utf16(self.cursor);
            let start_u16 = end_u16.saturating_sub(1);
            let before = self.snapshot_for_undo();
            if self.doc.replace(start_u16, 1, "").is_ok() {
                self.cursor = SourcePos {
                    line: prev_line_idx,
                    byte_col: prev_line_len,
                };
                self.dirty = true;
                self.preferred_col = None;
                self.record_undo(before, UndoGroupKind::Atomic);
            }
        }
    }

    pub fn delete_forward(&mut self) {
        if self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            if disp_cursor >= disp.len() {
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let next = next_grapheme_boundary(&disp, disp_cursor);
            disp.replace_range(disp_cursor..next, "");
            self.commit_table_cell_edit(block, row, col, &disp, disp_cursor);
            self.record_undo(before, UndoGroupKind::Atomic);
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            let mut new_body = model.body().to_owned();
            if body_cursor >= new_body.len() {
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let next = next_grapheme_boundary(&new_body, body_cursor);
            new_body.replace_range(body_cursor..next, "");
            self.apply_code_body_edit(start_line, end_line, model, new_body, body_cursor);
            self.record_undo(before, UndoGroupKind::Atomic);
            return;
        }

        let parsed = self.ensure_parsed_mut();
        let line_text = parsed.line_str(self.cursor.line);
        if self.cursor.byte_col < line_text.len() {
            let next = next_grapheme_boundary(line_text, self.cursor.byte_col);
            let start_u16 = parsed.pos_to_utf16(self.cursor);
            let end_u16 = parsed.pos_to_utf16(SourcePos {
                line: self.cursor.line,
                byte_col: next,
            });
            if end_u16 > start_u16 {
                let before = self.snapshot_for_undo();
                if self.doc.replace(start_u16, end_u16 - start_u16, "").is_ok() {
                    self.dirty = true;
                    self.preferred_col = None;
                    self.record_undo(before, UndoGroupKind::Atomic);
                }
            }
        } else if self.cursor.line + 1 < parsed.line_starts.len() {
            if parsed.line_role(self.cursor.line + 1).is_protected() {
                self.undo.break_group();
                return;
            }
            let start_u16 = parsed.pos_to_utf16(self.cursor);
            let before = self.snapshot_for_undo();
            if self.doc.replace(start_u16, 1, "").is_ok() {
                self.dirty = true;
                self.preferred_col = None;
                self.record_undo(before, UndoGroupKind::Atomic);
            }
        }
    }

    pub(crate) fn focus_table_cell_display_byte(
        &mut self,
        block: &TableBlock,
        row: usize,
        col: usize,
        disp_byte: usize,
    ) {
        let src_line = if row == 0 {
            block.start_line
        } else {
            block.start_line + 1 + row
        };
        let lead = self.active_pending_spaces(block.start_line, row, col).0;
        let parsed = self.parsed();
        if let Some((cell_start, raw_cell)) = source_cell_byte_span(parsed.line_str(src_line), col)
        {
            let raw_off = display_byte_to_source_byte(raw_cell, disp_byte.saturating_sub(lead));
            self.cursor = SourcePos {
                line: src_line,
                byte_col: cell_start + raw_off,
            };
            self.active_table_cell = Some((block.start_line, row, col));
            self.cursor_affinity = WrapAffinity::Downstream;
            self.preferred_col = None;
        } else {
            self.focus_table_cell(block.start_line, row, col, false);
        }
        self.undo.break_group();
    }

    pub(crate) fn mutate_table_cell_display<R>(
        &mut self,
        f: impl FnOnce(&str, usize) -> Option<(String, usize, R)>,
    ) -> Option<R> {
        let (block, row, col) = self.table_at_cursor()?;
        let (disp, disp_cur) = self.current_table_cell_display(&block, row, col);
        let (next_disp, next_cur, result) = f(&disp, disp_cur)?;
        let before = self.snapshot_for_undo_mut();
        self.commit_table_cell_edit(block, row, col, &next_disp, next_cur);
        self.record_undo(before, UndoGroupKind::Atomic);
        Some(result)
    }

    pub(crate) fn mutate_active_table_model(
        &mut self,
        f: impl FnOnce(&mut TableBlock, usize, usize) -> Option<(usize, usize)>,
    ) -> bool {
        let Some((mut block, row, col)) = self.table_at_cursor() else {
            return false;
        };
        let Some((nr, nc)) = f(&mut block, row, col) else {
            return false;
        };
        let before = self.snapshot_for_undo_mut();
        block.model.line_ending = "\n".into();
        block.model.trailing_newline = false;
        let serialized = block.model.serialize();
        if !self.replace_line_range(block.start_line, block.end_line, &serialized) {
            return false;
        }
        self.focus_table_cell(block.start_line, nr, nc, false);
        self.record_undo(before, UndoGroupKind::Atomic);
        true
    }
}
