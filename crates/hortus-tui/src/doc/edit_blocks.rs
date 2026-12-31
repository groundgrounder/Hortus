// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Code block, drawer protection, and text editing operations on `DocSession`.

use crate::doc::session::DocSession;
use crate::doc::undo::UndoGroupKind;
use crate::doc::{
    Mode, SourcePos, WrapAffinity, next_grapheme_boundary, prev_grapheme_boundary,
    snap_to_grapheme_boundary,
};
use hortus_document::DocumentKind;
use hortus_document::code_syntax::{FencedCodeModel, leading_indent_prefix};

pub(crate) fn drawer_range_in_parsed(
    parsed: &crate::doc::cache::ParsedDoc,
    drawer_id: crate::doc::DrawerId,
) -> Option<(usize, usize)> {
    match drawer_id {
        crate::doc::DrawerId::Frontmatter => parsed.scanned.frontmatter_end.map(|e| (0, e)),
        crate::doc::DrawerId::Diagram(idx) => parsed
            .scanned
            .diagrams
            .get(idx)
            .map(|b| (b.start_line, b.end_line)),
        crate::doc::DrawerId::Math(idx) => parsed
            .scanned
            .display_math
            .get(idx)
            .map(|b| (b.start_line, b.end_line)),
    }
}

impl DocSession {
    /// Returns `(start_line, end_line, model)` when in `Edit` mode inside a closed non-Mermaid fenced code block.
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
        if !c.has_closing_fence {
            return None;
        }
        let raw = parsed.lines()[c.start_line..=c.end_line].join("\n");
        let model = FencedCodeModel::parse(&raw)?;
        Some((c.start_line, c.end_line, model))
    }

    fn collapsed_drawer_at_cursor(&self) -> bool {
        let Some(drawer_id) = self.collapsed_drawer else {
            return false;
        };
        let parsed = self.parsed();
        drawer_range_in_parsed(&parsed, drawer_id)
            .is_some_and(|(s, e)| self.cursor.line >= s && self.cursor.line <= e)
    }

    fn on_protected_drawer_fence(&self) -> bool {
        if self.mode != Mode::Edit || self.kind != DocumentKind::Markdown {
            return false;
        }
        let parsed = self.parsed();
        matches!(
            parsed.line_role(self.cursor.line),
            crate::doc::cache::LineRole::DrawerFence { .. }
        ) && !parsed.is_editable_unclosed_opener(self.cursor.line)
    }

    pub(super) fn replace_line_range(
        &mut self,
        start_line: usize,
        end_line: usize,
        replacement: &str,
    ) -> bool {
        let parsed = self.ensure_parsed_mut();
        if end_line >= parsed.line_starts.len() {
            return false;
        }
        let start_byte = parsed.line_starts[start_line];
        let end_byte = parsed.line_starts[end_line] + parsed.line_str(end_line).len();
        if parsed.text.get(start_byte..end_byte) == Some(replacement) {
            return true;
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
        let q_len = model.quote_prefix().len();
        let indent_len = if !body_lines[body_line_idx].is_empty() {
            model.body_indent().len()
        } else {
            0
        };
        let mut off = 0usize;
        for line in &body_lines[..body_line_idx] {
            off += line.len() + 1;
        }
        let prefix_len = if self.cursor.byte_col >= q_len {
            q_len + indent_len
        } else {
            let trimmed_q = model.quote_prefix().trim_end().len();
            if self.cursor.byte_col >= trimmed_q {
                trimmed_q + indent_len
            } else {
                0
            }
        };
        let local = self.cursor.byte_col.saturating_sub(prefix_len);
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
        if self.collapsed_drawer_at_cursor() {
            self.collapsed_drawer = None;
            return;
        }
        if self.on_protected_drawer_fence() {
            return;
        }
        self.collapsed_drawer = None;
        let normalized = crate::ui::sanitize_doc_text(insertion);
        if normalized.is_empty() {
            return;
        }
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
        if self.collapsed_drawer_at_cursor() {
            self.collapsed_drawer = None;
            return;
        }
        if self.on_protected_drawer_fence() {
            return;
        }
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
        if self.collapsed_drawer_at_cursor() {
            self.collapsed_drawer = None;
            return;
        }
        if self.on_protected_drawer_fence() {
            self.undo.break_group();
            return;
        }
        self.collapsed_drawer = None;

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            if disp_cursor == 0 {
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let line = before.cursor.line;
            let table_start = block.start_line;
            let prev = prev_grapheme_boundary(&disp, disp_cursor);
            disp.replace_range(prev..disp_cursor, "");
            self.commit_table_cell_edit(block, row, col, &disp, prev);
            self.record_undo(
                before,
                UndoGroupKind::DeleteBackward {
                    line,
                    table_cell: Some((table_start, row, col)),
                },
            );
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            if body_cursor == 0 {
                if model.body().is_empty()
                    && model.had_zero_body_lines()
                    && model.has_closing_fence()
                {
                    let before = self.snapshot_for_undo_mut();
                    if self.replace_line_range(start_line, end_line, "") {
                        self.cursor = SourcePos {
                            line: start_line,
                            byte_col: 0,
                        };
                        self.preferred_col = None;
                        self.record_undo(before, UndoGroupKind::Atomic);
                    }
                    return;
                }
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let line = before.cursor.line;
            let mut new_body = model.body().to_owned();
            let prev = prev_grapheme_boundary(&new_body, body_cursor);
            new_body.replace_range(prev..body_cursor, "");
            self.apply_code_body_edit(start_line, end_line, model, new_body, prev);
            self.record_undo(
                before,
                UndoGroupKind::DeleteBackward {
                    line,
                    table_cell: None,
                },
            );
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
                    let line = self.cursor.line;
                    self.cursor.byte_col = prev;
                    self.dirty = true;
                    self.preferred_col = None;
                    self.record_undo(
                        before,
                        UndoGroupKind::DeleteBackward {
                            line,
                            table_cell: None,
                        },
                    );
                }
            }
        } else if self.cursor.line > 0 {
            let prev_line_idx = self.cursor.line - 1;
            if parsed.line_role(prev_line_idx).is_protected()
                && !parsed.is_editable_unclosed_opener(prev_line_idx)
            {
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
        if self.collapsed_drawer_at_cursor() {
            self.collapsed_drawer = None;
            return;
        }
        if self.on_protected_drawer_fence() {
            self.undo.break_group();
            return;
        }
        self.collapsed_drawer = None;

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            if disp_cursor >= disp.len() {
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let line = before.cursor.line;
            let table_start = block.start_line;
            let next = next_grapheme_boundary(&disp, disp_cursor);
            disp.replace_range(disp_cursor..next, "");
            self.commit_table_cell_edit(block, row, col, &disp, disp_cursor);
            self.record_undo(
                before,
                UndoGroupKind::DeleteForward {
                    line,
                    table_cell: Some((table_start, row, col)),
                },
            );
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            let mut new_body = model.body().to_owned();
            if body_cursor >= new_body.len() {
                if model.body().is_empty()
                    && model.had_zero_body_lines()
                    && model.has_closing_fence()
                {
                    let before = self.snapshot_for_undo_mut();
                    if self.replace_line_range(start_line, end_line, "") {
                        self.cursor = SourcePos {
                            line: start_line,
                            byte_col: 0,
                        };
                        self.preferred_col = None;
                        self.record_undo(before, UndoGroupKind::Atomic);
                    }
                    return;
                }
                self.undo.break_group();
                return;
            }
            let before = self.snapshot_for_undo_mut();
            let line = before.cursor.line;
            let next = next_grapheme_boundary(&new_body, body_cursor);
            new_body.replace_range(body_cursor..next, "");
            self.apply_code_body_edit(start_line, end_line, model, new_body, body_cursor);
            self.record_undo(
                before,
                UndoGroupKind::DeleteForward {
                    line,
                    table_cell: None,
                },
            );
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
                    let line = self.cursor.line;
                    self.dirty = true;
                    self.preferred_col = None;
                    self.record_undo(
                        before,
                        UndoGroupKind::DeleteForward {
                            line,
                            table_cell: None,
                        },
                    );
                }
            }
        } else if self.cursor.line + 1 < parsed.line_starts.len() {
            if parsed.line_role(self.cursor.line + 1).is_protected()
                && !parsed.is_editable_unclosed_opener(self.cursor.line + 1)
            {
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
}
