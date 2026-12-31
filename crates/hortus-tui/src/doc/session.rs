// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Document session lifecycle, folder/standalone modes, cursor navigation, and atomic save.

use crate::doc::cache::{ParsedDoc, outline_items_from_headings};
use crate::doc::staging::read_document;
use crate::doc::undo::{UndoGroupKind, UndoSnapshot, UndoStack};
use crate::doc::{
    DrawerId, Mode, PendingTableSpace, SessionScope, SourcePos, WrapAffinity,
    next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary,
};
use hortus_document::code_syntax::label_for_extension;
use hortus_document::table_model::{display_byte_to_source_byte, source_cell_byte_span};
use hortus_document::{Document, DocumentKind};
use hortus_vault::note::{DiskVersion, Format, resolve_standalone_path};
use hortus_vault::{FileKind, file_kind, standalone_file_kind};
use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct DocSession {
    pub scope: SessionScope,
    pub doc: Document,
    pub format: Format,
    pub baseline: Option<DiskVersion>,
    pub dirty: bool,
    pub mode: Mode,
    pub cursor: SourcePos,
    pub cursor_affinity: WrapAffinity,
    pub preferred_col: Option<usize>,
    pub scroll_row: usize,
    pub free_scroll: bool,
    pub pending_scroll_to_cursor: bool,
    pub collapsed_drawer: Option<DrawerId>,
    pub expanded_drawer: Option<DrawerId>,
    pub active_table_cell: Option<(usize, usize, usize)>,
    pub pending_table_space: Option<PendingTableSpace>,
    pub(crate) last_viewport_rows: usize,
    pub(crate) last_scroll_row: usize,
    pub(crate) last_scroll_anchor_line: usize,
    pub(crate) last_cursor_in_viewport: bool,
    pub open_path: Option<PathBuf>,
    pub display_name: String,
    pub kind: DocumentKind,
    pub syntax_lang: Option<String>,
    pub undo: UndoStack,
    pub(super) cache: RefCell<Option<Arc<ParsedDoc>>>,
}

fn file_kind_to_document_kind(kind: Option<FileKind>) -> DocumentKind {
    match kind {
        Some(FileKind::Mermaid) => DocumentKind::Mermaid,
        Some(FileKind::PlainText) => DocumentKind::PlainText,
        _ => DocumentKind::Markdown,
    }
}

fn syntax_lang_for_name(name: &str, kind: DocumentKind) -> Option<String> {
    if kind != DocumentKind::PlainText {
        return None;
    }
    let ext = Path::new(name).extension()?.to_str()?;
    label_for_extension(ext).map(str::to_owned)
}

pub(super) struct FolderSessionInit {
    pub(super) root: PathBuf,
    pub(super) root_id: Option<crate::doc::staging::DirIdentity>,
    pub(super) doc: Document,
    pub(super) format: Format,
    pub(super) baseline: Option<DiskVersion>,
    pub(super) open_path: Option<PathBuf>,
    pub(super) display_name: String,
    pub(super) kind: DocumentKind,
    pub(super) syntax_lang: Option<String>,
    pub(super) mode: Mode,
}

impl DocSession {
    /// Creates an empty in-memory folder session without rescanning the vault directory.
    pub fn empty_folder(root: PathBuf, mode: Mode) -> Self {
        let root_id = crate::doc::staging::dir_identity(&root).ok();
        Self::empty_folder_with_identity(root, root_id, mode)
    }

    /// Opens a specific relative path inside a folder root.
    pub fn open_folder_file(root: &Path, rel_path: &str, mode: Mode) -> io::Result<Self> {
        let root_id = crate::doc::staging::verify_vault_root(root, None)?;
        Self::open_folder_file_with_identity(root, Some(root_id), rel_path, mode)
    }

    pub fn open_standalone(file: &Path, explicit_mode: Option<Mode>) -> io::Result<Self> {
        let target = resolve_standalone_path(file)?;
        let (doc, format, baseline) = read_document(&target.canonical_path)?;
        let display_name = target
            .display_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| target.canonical_path.to_string_lossy().into_owned());
        let kind = file_kind_to_document_kind(standalone_file_kind(&target.canonical_path));
        let syntax_lang = syntax_lang_for_name(&display_name, kind);
        let mode = explicit_mode.unwrap_or(Mode::Edit);
        let mut session = Self {
            open_path: Some(target.canonical_path.clone()),
            scope: SessionScope::Standalone {
                canonical_path: target.canonical_path,
                display_path: target.display_path,
            },
            doc,
            format,
            baseline,
            dirty: false,
            mode,
            cursor: SourcePos::default(),
            cursor_affinity: WrapAffinity::Downstream,
            preferred_col: None,
            scroll_row: 0,
            free_scroll: false,
            pending_scroll_to_cursor: false,
            collapsed_drawer: None,
            expanded_drawer: None,
            active_table_cell: None,
            pending_table_space: None,
            last_viewport_rows: 0,
            last_scroll_row: 0,
            last_scroll_anchor_line: 0,
            last_cursor_in_viewport: true,
            display_name,
            kind,
            syntax_lang,
            undo: UndoStack::default(),
            cache: RefCell::new(None),
        };
        let _ = session.ensure_parsed_mut();
        session.sanitize_edit_cursor_landing();
        Ok(session)
    }

    pub fn open_external_file(
        file: &Path,
        display_name: impl Into<String>,
        mode: Mode,
    ) -> io::Result<Self> {
        let mut session = Self::open_standalone(file, Some(mode))?;
        let name = display_name.into();
        session.syntax_lang = syntax_lang_for_name(&name, session.kind);
        session.display_name = name;
        Ok(session)
    }

    pub fn standalone_path(&self) -> Option<&Path> {
        match &self.scope {
            SessionScope::Folder { .. } => None,
            SessionScope::Standalone { canonical_path, .. } => Some(canonical_path.as_path()),
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.scope, SessionScope::Folder { .. })
    }

    pub(super) fn build_folder_session(init: FolderSessionInit) -> Self {
        Self {
            scope: SessionScope::Folder {
                root: init.root,
                root_id: init.root_id,
            },
            doc: init.doc,
            format: init.format,
            baseline: init.baseline,
            dirty: false,
            mode: init.mode,
            cursor: SourcePos::default(),
            cursor_affinity: WrapAffinity::Downstream,
            preferred_col: None,
            scroll_row: 0,
            free_scroll: false,
            pending_scroll_to_cursor: false,
            collapsed_drawer: None,
            expanded_drawer: None,
            active_table_cell: None,
            pending_table_space: None,
            last_viewport_rows: 0,
            last_scroll_row: 0,
            last_scroll_anchor_line: 0,
            last_cursor_in_viewport: true,
            open_path: init.open_path,
            display_name: init.display_name,
            kind: init.kind,
            syntax_lang: init.syntax_lang,
            undo: UndoStack::default(),
            cache: RefCell::new(None),
        }
    }

    pub(super) fn apply_folder_target(
        &mut self,
        root: PathBuf,
        root_id: Option<crate::doc::staging::DirIdentity>,
        rel_path: &str,
    ) {
        let full = crate::doc::staging::verify_folder_note_path(&root, root_id, rel_path).ok();
        self.scope = SessionScope::Folder { root, root_id };
        self.open_path = full;
        self.kind = file_kind_to_document_kind(file_kind(rel_path));
        self.syntax_lang = syntax_lang_for_name(rel_path, self.kind);
        self.display_name = rel_path.to_owned();
        self.active_table_cell = None;
        self.pending_table_space = None;
        self.collapsed_drawer = None;
        self.expanded_drawer = None;
    }

    pub fn upgrade_to_folder(&mut self, root: PathBuf, rel_path: String) {
        let root_id = crate::doc::staging::dir_identity(&root).ok();
        self.apply_folder_target(root, root_id, &rel_path);
    }

    pub fn retarget_folder_file(&mut self, root: PathBuf, rel_path: &str) {
        let root_id = crate::doc::staging::dir_identity(&root).ok();
        self.apply_folder_target(root, root_id, rel_path);
    }

    pub(crate) fn sync_expanded_drawer_for_cursor(&mut self) {
        let Some(drawer_id) = self.expanded_drawer else {
            return;
        };
        let parsed = self.parsed();
        let in_range = crate::doc::edit_blocks::drawer_range_in_parsed(&parsed, drawer_id)
            .is_some_and(|(s, e)| self.cursor.line >= s && self.cursor.line <= e);
        if !in_range {
            self.expanded_drawer = None;
        }
    }

    /// Returns the revision-cached `ParsedDoc`, lazily rebuilding on `(revision, mode, kind)` miss.
    pub fn parsed(&self) -> Arc<ParsedDoc> {
        let rev = self.doc.revision();
        if let Some(cached) = self.cache.borrow().as_ref()
            && cached.revision == rev
            && cached.mode == self.mode
            && cached.kind == self.kind
        {
            return Arc::clone(cached);
        }
        let text: Arc<str> = Arc::from(self.doc.text().unwrap_or_default());
        let parsed = Arc::new(ParsedDoc::build(rev, self.mode, self.kind, text, None));
        *self.cache.borrow_mut() = Some(Arc::clone(&parsed));
        parsed
    }

    /// Refreshes the cache via `Document::cached_text()` and `Document::outline_kind()` so
    /// `Document`, `ParsedDoc`, and `UndoSnapshot` share the exact same `Arc<str>`.
    pub fn ensure_parsed_mut(&mut self) -> Arc<ParsedDoc> {
        let rev = self.doc.revision();
        let reuse_existing = self
            .cache
            .borrow()
            .as_ref()
            .filter(|c| c.revision == rev && c.mode == self.mode && c.kind == self.kind)
            .cloned();
        if let Some(existing) = reuse_existing {
            if existing.outline.is_some() {
                return existing;
            }
            // Populate outline without rescanning blocks, tables, or line roles.
            let outline = self.compute_outline_mut(
                &existing.text,
                &existing.line_starts,
                &existing.line_u16_starts,
            );
            let upgraded = Arc::new(ParsedDoc {
                revision: existing.revision,
                mode: existing.mode,
                kind: existing.kind,
                text: Arc::clone(&existing.text),
                line_starts: existing.line_starts.clone(),
                line_u16_starts: existing.line_u16_starts.clone(),
                total_u16_len: existing.total_u16_len,
                scanned: existing.scanned.clone(),
                tables: existing.tables.clone(),
                line_roles: existing.line_roles.clone(),
                outline: Some(outline),
            });
            *self.cache.borrow_mut() = Some(Arc::clone(&upgraded));
            return upgraded;
        }
        let text: Arc<str> = self.doc.cached_text().unwrap_or_else(|_| Arc::from(""));
        let (byte_starts, u16_starts, _) = crate::doc::cache::compute_line_starts(&text);
        let outline = self.compute_outline_mut(&text, &byte_starts, &u16_starts);
        let parsed = Arc::new(ParsedDoc::build(
            rev,
            self.mode,
            self.kind,
            text,
            Some(outline),
        ));
        *self.cache.borrow_mut() = Some(Arc::clone(&parsed));
        parsed
    }

    fn compute_outline_mut(
        &mut self,
        text: &str,
        byte_starts: &[usize],
        u16_starts: &[usize],
    ) -> Vec<crate::workspace::OutlineItem> {
        if self.kind != DocumentKind::Markdown {
            return Vec::new();
        }
        self.doc
            .outline_kind(self.kind)
            .ok()
            .map(|headings| outline_items_from_headings(text, byte_starts, u16_starts, headings))
            .unwrap_or_default()
    }

    pub fn reload_from_disk(&mut self) -> io::Result<()> {
        let path = match &self.scope {
            SessionScope::Folder { root, root_id } => {
                if self.display_name.is_empty() {
                    return Ok(());
                }
                let checked = crate::doc::staging::verify_folder_note_path(
                    root,
                    *root_id,
                    &self.display_name,
                )?;
                self.open_path = Some(checked.clone());
                checked
            }
            SessionScope::Standalone { .. } => {
                let Some(path) = self.open_path.clone() else {
                    return Ok(());
                };
                path
            }
        };
        let (doc, format, baseline) = read_document(&path)?;
        self.doc = doc;
        self.format = format;
        self.baseline = baseline;
        self.dirty = false;
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.pending_table_space = None;
        self.active_table_cell = None;
        self.pending_scroll_to_cursor = false;
        self.collapsed_drawer = None;
        self.expanded_drawer = None;
        self.undo.reset();
        *self.cache.borrow_mut() = None;
        let _ = self.ensure_parsed_mut();
        self.clamp_cursor();
        self.sanitize_edit_cursor_landing();
        Ok(())
    }

    pub(crate) fn snapshot_for_undo(&self) -> UndoSnapshot {
        UndoSnapshot {
            text: self.text(),
            cursor: self.cursor,
            cursor_affinity: self.cursor_affinity,
            active_table_cell: self.active_table_cell,
            pending_table_space: self.pending_table_space,
            version_id: self.undo.current_version(),
        }
    }

    pub(crate) fn snapshot_for_undo_mut(&mut self) -> UndoSnapshot {
        let text = Arc::clone(&self.ensure_parsed_mut().text);
        UndoSnapshot {
            text,
            cursor: self.cursor,
            cursor_affinity: self.cursor_affinity,
            active_table_cell: self.active_table_cell,
            pending_table_space: self.pending_table_space,
            version_id: self.undo.current_version(),
        }
    }

    pub(crate) fn record_undo(&mut self, before: UndoSnapshot, kind: UndoGroupKind) {
        let after = self.snapshot_for_undo_mut();
        self.undo.record(before, after, kind);
    }

    pub fn break_undo_group(&mut self) {
        self.undo.break_group();
    }

    fn apply_undo_snapshot(&mut self, snap: UndoSnapshot, clean: bool) -> bool {
        let parsed = self.ensure_parsed_mut();
        if parsed.text.as_ref() != snap.text.as_ref()
            && self
                .doc
                .replace(0, parsed.total_u16_len, &snap.text)
                .is_err()
        {
            return false;
        }
        self.cursor = snap.cursor;
        self.cursor_affinity = snap.cursor_affinity;
        self.active_table_cell = snap.active_table_cell;
        self.pending_table_space = snap.pending_table_space;
        self.preferred_col = None;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        self.dirty = !clean;
        self.clamp_cursor();
        self.sanitize_hidden_fence_after_edit(false);
        self.sync_expanded_drawer_for_cursor();
        let _ = self.ensure_parsed_mut();
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some((snap, clean)) = self.undo.pop_undo() else {
            return false;
        };
        self.apply_undo_snapshot(snap, clean)
    }

    pub fn redo(&mut self) -> bool {
        let Some((snap, clean)) = self.undo.pop_redo() else {
            return false;
        };
        self.apply_undo_snapshot(snap, clean)
    }

    pub fn undo_steps(&mut self, count: usize) -> usize {
        let mut applied = 0;
        for _ in 0..count.max(1) {
            if self.undo() {
                applied += 1;
            } else {
                break;
            }
        }
        applied
    }

    pub fn redo_steps(&mut self, count: usize) -> usize {
        let mut applied = 0;
        for _ in 0..count.max(1) {
            if self.redo() {
                applied += 1;
            } else {
                break;
            }
        }
        applied
    }

    pub fn replace_doc_byte_range_atomic(
        &mut self,
        start_byte: usize,
        end_byte: usize,
        replacement: &str,
        next_cursor: SourcePos,
    ) -> bool {
        if self.open_path.is_none() {
            return false;
        }
        let parsed = self.ensure_parsed_mut();
        let text = parsed.text.as_ref();
        let s = start_byte.min(text.len());
        let e = end_byte.max(s).min(text.len());
        if !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            return false;
        }
        if text.get(s..e) == Some(replacement) {
            self.cursor = next_cursor;
            self.cursor_affinity = WrapAffinity::Downstream;
            self.active_table_cell = None;
            self.pending_table_space = None;
            self.preferred_col = None;
            self.free_scroll = false;
            self.collapsed_drawer = None;
            self.clamp_cursor();
            self.sync_expanded_drawer_for_cursor();
            return true;
        }
        let before = self.snapshot_for_undo();
        let start_u16 = text[..s].encode_utf16().count();
        let del_u16 = text[s..e].encode_utf16().count();
        if self.doc.replace(start_u16, del_u16, replacement).is_err() {
            return false;
        }
        self.cursor = next_cursor;
        self.cursor_affinity = WrapAffinity::Downstream;
        self.active_table_cell = None;
        self.pending_table_space = None;
        self.preferred_col = None;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        self.dirty = true;
        self.clamp_cursor();
        self.sanitize_hidden_fence_after_edit(false);
        self.sync_expanded_drawer_for_cursor();
        self.record_undo(before, UndoGroupKind::Atomic);
        true
    }

    pub fn byte_offset_of_cursor(&self) -> usize {
        let parsed = self.parsed();
        if self.cursor.line >= parsed.line_starts.len() {
            return parsed.text.len();
        }
        parsed.pos_to_byte(self.cursor)
    }

    pub fn text(&self) -> Arc<str> {
        Arc::clone(&self.parsed().text)
    }

    pub fn line_count(&self) -> usize {
        self.parsed().line_count()
    }

    pub fn set_cursor_1based(&mut self, line_1: usize, col_1: usize) {
        let parsed = self.parsed();
        let line = line_1
            .saturating_sub(1)
            .min(parsed.line_starts.len().saturating_sub(1));
        let line_text = parsed.line_str(line);
        let byte_col = line_text
            .char_indices()
            .nth(col_1.saturating_sub(1))
            .map_or(line_text.len(), |(b, _)| b);
        self.jump_to_pos(SourcePos { line, byte_col }, false);
    }

    /// Canonical cursor jump clearing table cell, pending space, wrap affinity, and undo group.
    pub fn jump_to_pos(&mut self, pos: SourcePos, scroll_to_cursor: bool) {
        self.cursor = pos;
        self.cursor_affinity = WrapAffinity::Downstream;
        self.preferred_col = None;
        self.free_scroll = false;
        self.active_table_cell = None;
        self.pending_table_space = None;
        self.collapsed_drawer = None;
        if scroll_to_cursor {
            self.pending_scroll_to_cursor = true;
        }
        self.undo.break_group();
        self.clamp_cursor();
        self.sanitize_edit_cursor_landing();
        self.sync_expanded_drawer_for_cursor();
    }

    pub fn clamp_cursor(&mut self) {
        let parsed = self.ensure_parsed_mut();
        if parsed.line_starts.is_empty() {
            self.cursor = SourcePos::default();
            return;
        }
        let line = self.cursor.line.min(parsed.line_starts.len() - 1);
        let role = parsed.line_role(line);
        let byte_col = if matches!(
            role,
            crate::doc::cache::LineRole::CodeBody { is_empty: true, .. }
        ) {
            0
        } else {
            let indent = parsed.code_body_indent_len(line);
            snap_to_grapheme_boundary(parsed.line_str(line), self.cursor.byte_col.max(indent))
        };
        self.cursor = SourcePos { line, byte_col };
    }

    pub fn move_left(&mut self) {
        self.undo.break_group();
        self.clamp_cursor();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        if let Some((block, row, col)) = self.table_at_cursor() {
            let (disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            let pending_lead = self.active_pending_spaces(block.start_line, row, col).0;
            self.pending_table_space = None;
            if disp_cursor > pending_lead {
                let prev = prev_grapheme_boundary(&disp, disp_cursor);
                let parsed = self.parsed();
                let src_line = if row == 0 {
                    block.start_line
                } else {
                    block.start_line + 1 + row
                };
                if let Some((cell_start, raw_cell)) =
                    source_cell_byte_span(parsed.line_str(src_line), col)
                {
                    let raw_off = display_byte_to_source_byte(raw_cell, prev - pending_lead);
                    self.cursor = SourcePos {
                        line: src_line,
                        byte_col: cell_start + raw_off,
                    };
                    self.active_table_cell = Some((block.start_line, row, col));
                } else {
                    self.focus_table_cell(block.start_line, row, col, false);
                }
            } else if col > 0 {
                self.focus_table_cell(block.start_line, row, col - 1, true);
            } else if row > 0 {
                self.focus_table_cell(
                    block.start_line,
                    row - 1,
                    block.model.col_count().saturating_sub(1),
                    true,
                );
            }
            self.preferred_col = None;
            return;
        }
        self.active_table_cell = None;
        self.pending_table_space = None;
        let parsed = self.parsed();
        if let crate::doc::cache::LineRole::CodeBody {
            block_start,
            block_end,
            is_empty: true,
        } = parsed.line_role(self.cursor.line)
        {
            if block_start > 0 {
                let prev = block_start - 1;
                self.cursor = parsed
                    .hidden_fence_skip_target(prev, -1)
                    .unwrap_or_else(|| {
                        let prev_col = if matches!(
                            parsed.line_role(prev),
                            crate::doc::cache::LineRole::CodeBody { is_empty: true, .. }
                        ) {
                            0
                        } else {
                            parsed.line_str(prev).len()
                        };
                        SourcePos {
                            line: prev,
                            byte_col: prev_col,
                        }
                    });
            } else {
                self.cursor = SourcePos {
                    line: block_end.min(parsed.line_starts.len().saturating_sub(1)),
                    byte_col: 0,
                };
            }
            self.preferred_col = None;
            return;
        }
        if !parsed.is_editable_unclosed_opener(self.cursor.line)
            && let Some(target) = parsed.hidden_fence_skip_target(self.cursor.line, -1)
        {
            self.cursor = target;
            self.preferred_col = None;
            return;
        }
        let line_text = parsed.line_str(self.cursor.line);
        let min_col = parsed.code_body_indent_len(self.cursor.line);
        if self.cursor.byte_col > min_col {
            self.cursor.byte_col =
                prev_grapheme_boundary(line_text, self.cursor.byte_col).max(min_col);
        } else if self.cursor.line > 0 {
            let prev = self.cursor.line - 1;
            if let Some(target) = parsed.hidden_fence_skip_target(prev, -1) {
                self.cursor = target;
            } else if matches!(
                parsed.line_role(prev),
                crate::doc::cache::LineRole::CodeBody { is_empty: true, .. }
            ) {
                self.cursor = SourcePos {
                    line: prev,
                    byte_col: 0,
                };
            } else if !parsed.line_role(prev).is_hidden_code_fence()
                || parsed.is_editable_unclosed_opener(prev)
            {
                self.cursor = SourcePos {
                    line: prev,
                    byte_col: parsed.line_str(prev).len(),
                };
            }
        }
        self.preferred_col = None;
        self.sync_expanded_drawer_for_cursor();
    }

    pub fn move_right(&mut self) {
        self.undo.break_group();
        self.clamp_cursor();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        if let Some((block, row, col)) = self.table_at_cursor() {
            let (disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            let (pending_lead, pending_trail) =
                self.active_pending_spaces(block.start_line, row, col);
            self.pending_table_space = None;
            let raw_disp_end = disp.len().saturating_sub(pending_trail);
            if disp_cursor < raw_disp_end {
                let next = next_grapheme_boundary(&disp[..raw_disp_end], disp_cursor);
                let parsed = self.parsed();
                let src_line = if row == 0 {
                    block.start_line
                } else {
                    block.start_line + 1 + row
                };
                if let Some((cell_start, raw_cell)) =
                    source_cell_byte_span(parsed.line_str(src_line), col)
                {
                    let raw_off =
                        display_byte_to_source_byte(raw_cell, next.saturating_sub(pending_lead));
                    self.cursor = SourcePos {
                        line: src_line,
                        byte_col: cell_start + raw_off,
                    };
                    self.active_table_cell = Some((block.start_line, row, col));
                } else {
                    self.focus_table_cell(block.start_line, row, col, true);
                }
            } else if col + 1 < block.model.col_count() {
                self.focus_table_cell(block.start_line, row, col + 1, false);
            } else if row + 1 < block.model.row_count() {
                self.focus_table_cell(block.start_line, row + 1, 0, false);
            }
            self.preferred_col = None;
            return;
        }
        self.active_table_cell = None;
        self.pending_table_space = None;
        let parsed = self.parsed();
        if let crate::doc::cache::LineRole::CodeBody {
            block_end,
            is_empty: true,
            ..
        } = parsed.line_role(self.cursor.line)
        {
            if block_end + 1 < parsed.line_starts.len() {
                let next = block_end + 1;
                self.cursor = parsed
                    .hidden_fence_skip_target(next, 1)
                    .unwrap_or(SourcePos {
                        line: next,
                        byte_col: parsed.code_body_indent_len(next),
                    });
            } else {
                self.cursor = SourcePos {
                    line: block_end.min(parsed.line_starts.len().saturating_sub(1)),
                    byte_col: 0,
                };
            }
            self.preferred_col = None;
            return;
        }
        if !parsed.is_editable_unclosed_opener(self.cursor.line)
            && let Some(target) = parsed.hidden_fence_skip_target(self.cursor.line, 1)
        {
            self.cursor = target;
            self.preferred_col = None;
            return;
        }
        let line_text = parsed.line_str(self.cursor.line);
        if self.cursor.byte_col < line_text.len() {
            self.cursor.byte_col = next_grapheme_boundary(line_text, self.cursor.byte_col);
        } else if self.cursor.line + 1 < parsed.line_starts.len() {
            let next = self.cursor.line + 1;
            if let Some(target) = parsed.hidden_fence_skip_target(next, 1) {
                self.cursor = target;
            } else if !parsed.line_role(next).is_hidden_code_fence()
                || parsed.is_editable_unclosed_opener(next)
            {
                self.cursor = SourcePos {
                    line: next,
                    byte_col: parsed.code_body_indent_len(next),
                };
            }
        }
        self.preferred_col = None;
        self.sync_expanded_drawer_for_cursor();
    }

    pub fn move_home(&mut self) {
        self.undo.break_group();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        self.pending_table_space = None;
        if let Some((block, row, col)) = self.table_at_cursor() {
            self.focus_table_cell(block.start_line, row, col, false);
            return;
        }
        self.active_table_cell = None;
        let parsed = self.parsed();
        if matches!(
            parsed.line_role(self.cursor.line),
            crate::doc::cache::LineRole::CodeBody { is_empty: true, .. }
        ) {
            self.cursor.byte_col = 0;
        } else if !parsed.is_editable_unclosed_opener(self.cursor.line)
            && let Some(target) = parsed.hidden_fence_skip_target(self.cursor.line, 1)
        {
            self.cursor = target;
        } else {
            self.cursor.byte_col = parsed.code_body_indent_len(self.cursor.line);
        }
        self.preferred_col = None;
        self.sync_expanded_drawer_for_cursor();
    }

    pub fn move_end(&mut self) {
        self.undo.break_group();
        self.cursor_affinity = WrapAffinity::Downstream;
        self.free_scroll = false;
        self.collapsed_drawer = None;
        self.pending_table_space = None;
        if let Some((block, row, col)) = self.table_at_cursor() {
            self.focus_table_cell(block.start_line, row, col, true);
            return;
        }
        self.active_table_cell = None;
        let parsed = self.parsed();
        if matches!(
            parsed.line_role(self.cursor.line),
            crate::doc::cache::LineRole::CodeBody { is_empty: true, .. }
        ) {
            self.cursor.byte_col = 0;
        } else if !parsed.is_editable_unclosed_opener(self.cursor.line)
            && let Some(target) = parsed.hidden_fence_skip_target(self.cursor.line, -1)
        {
            self.cursor = target;
        } else {
            self.cursor.byte_col = parsed.line_str(self.cursor.line).len();
        }
        self.preferred_col = None;
        self.sync_expanded_drawer_for_cursor();
    }

    pub fn cursor_1based_display(&self) -> (usize, usize) {
        let parsed = self.parsed();
        let line_text = parsed.line_str(self.cursor.line);
        let clamped = snap_to_grapheme_boundary(line_text, self.cursor.byte_col);
        let char_col = line_text[..clamped].chars().count();
        (self.cursor.line + 1, char_col + 1)
    }
}
