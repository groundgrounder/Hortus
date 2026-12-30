// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Document session, folder/standalone modes, grapheme-safe editing,
//! lossless table-cell and fenced-code editing, and atomic save.

use hortus_document::code_syntax::{FencedCodeModel, label_for_extension, leading_indent_prefix};
use hortus_document::table_model::{
    TableBlock, column_at_byte, detect_tables, display_byte_to_source_byte,
    source_byte_to_display_byte, source_cell_byte_span, unescape_cell_for_display,
};
use hortus_document::{Document, DocumentKind};
use hortus_vault::note::{
    DiskVersion, Format, WriteFailure, atomic_replace, atomic_replace_standalone,
    resolve_standalone_path,
};
use hortus_vault::{FileKind, Vault, compare_names, file_kind, standalone_file_kind};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Read,
    Edit,
    Source,
}

impl Mode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "read" | "reading" => Ok(Self::Read),
            "edit" | "live" => Ok(Self::Edit),
            "source" | "src" => Ok(Self::Source),
            other => Err(format!(
                "invalid --mode value {other}; expected read, edit, or source"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SourcePos {
    /// 0-based logical line index.
    pub line: usize,
    /// UTF-8 byte offset within the logical line (always on a grapheme boundary).
    pub byte_col: usize,
}

/// Preserves trailing horizontal spaces typed at the end of an active GFM table cell
/// until the next character, navigation, mode switch, or save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingTableSpace {
    pub table_start_line: usize,
    pub row: usize,
    pub col: usize,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub enum SessionScope {
    Folder {
        root: PathBuf,
        files: Vec<String>,
        active_index: usize,
    },
    Standalone {
        canonical_path: PathBuf,
        display_path: PathBuf,
        kind: FileKind,
    },
}

#[derive(Debug)]
pub enum SaveError {
    Changed,
    Missing,
    Io(io::Error),
}

impl From<WriteFailure> for SaveError {
    fn from(value: WriteFailure) -> Self {
        match value {
            WriteFailure::Changed => Self::Changed,
            WriteFailure::Missing => Self::Missing,
            WriteFailure::Io(err) => Self::Io(err),
        }
    }
}

pub struct DocSession {
    pub scope: SessionScope,
    pub doc: Document,
    pub format: Format,
    pub baseline: Option<DiskVersion>,
    pub dirty: bool,
    pub mode: Mode,
    pub cursor: SourcePos,
    pub preferred_col: Option<usize>,
    pub scroll_row: usize,
    pub pending_scroll_to_cursor: bool,
    pub diagram_drawer_collapsed: Option<usize>,
    pub pending_table_space: Option<PendingTableSpace>,
    pub open_path: Option<PathBuf>,
    pub display_name: String,
    pub is_mmd: bool,
    pub kind: DocumentKind,
    pub syntax_lang: Option<String>,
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

impl DocSession {
    pub fn open(target: &Path, explicit_mode: Option<Mode>) -> io::Result<Self> {
        let abs = std::path::absolute(target)?;
        let meta = fs::metadata(&abs)?;
        if meta.is_dir() {
            Self::open_folder(&abs, explicit_mode)
        } else if meta.is_file() {
            Self::open_standalone(&abs, explicit_mode)
        } else {
            Err(io::Error::other(
                "target path is neither a file nor a directory",
            ))
        }
    }

    pub fn open_folder(dir: &Path, explicit_mode: Option<Mode>) -> io::Result<Self> {
        let vault = Vault::open(dir)?;
        let root = vault.root().to_path_buf();
        let mut files = Vec::new();
        loop {
            let batches = vault.wait_for_batches();
            if batches.is_empty() {
                break;
            }
            let mut done = false;
            for batch in batches {
                for entry in batch.upserted {
                    if !entry.directory && file_kind(&entry.path).is_some() {
                        files.push(entry.path);
                    }
                }
                if batch.scan_complete {
                    done = true;
                }
            }
            if done {
                break;
            }
        }
        vault.close();
        drop(vault);

        files.sort_by(|a, b| {
            let rank = |p: &str| match file_kind(p) {
                Some(FileKind::Markdown) => 0u8,
                Some(FileKind::Mermaid) => 1u8,
                _ => 2u8,
            };
            rank(a).cmp(&rank(b)).then_with(|| compare_names(a, b))
        });
        files.dedup();

        let mode = explicit_mode.unwrap_or(Mode::Read);
        if let Some(first) = files.first().cloned() {
            let full = root.join(&first);
            let (doc, format, baseline) = read_document(&full)?;
            let kind = file_kind_to_document_kind(file_kind(&first));
            let is_mmd = kind == DocumentKind::Mermaid;
            let syntax_lang = syntax_lang_for_name(&first, kind);
            Ok(Self {
                scope: SessionScope::Folder {
                    root,
                    files,
                    active_index: 0,
                },
                doc,
                format,
                baseline,
                dirty: false,
                mode,
                cursor: SourcePos::default(),
                preferred_col: None,
                scroll_row: 0,
                pending_scroll_to_cursor: false,
                diagram_drawer_collapsed: None,
                pending_table_space: None,
                open_path: Some(full),
                display_name: first,
                is_mmd,
                kind,
                syntax_lang,
            })
        } else {
            Ok(Self {
                scope: SessionScope::Folder {
                    root,
                    files,
                    active_index: 0,
                },
                doc: Document::new(""),
                format: Format::default(),
                baseline: None,
                dirty: false,
                mode,
                cursor: SourcePos::default(),
                preferred_col: None,
                scroll_row: 0,
                pending_scroll_to_cursor: false,
                diagram_drawer_collapsed: None,
                pending_table_space: None,
                open_path: None,
                display_name: String::new(),
                is_mmd: false,
                kind: DocumentKind::Markdown,
                syntax_lang: None,
            })
        }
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
        let is_mmd = kind == DocumentKind::Mermaid;
        let syntax_lang = syntax_lang_for_name(&display_name, kind);
        let mode = explicit_mode.unwrap_or(Mode::Edit);
        Ok(Self {
            open_path: Some(target.canonical_path.clone()),
            scope: SessionScope::Standalone {
                canonical_path: target.canonical_path,
                display_path: target.display_path,
                kind: target.kind,
            },
            doc,
            format,
            baseline,
            dirty: false,
            mode,
            cursor: SourcePos::default(),
            preferred_col: None,
            scroll_row: 0,
            pending_scroll_to_cursor: false,
            diagram_drawer_collapsed: None,
            pending_table_space: None,
            display_name,
            is_mmd,
            kind,
            syntax_lang,
        })
    }

    /// Opens an external configuration or theme file (e.g. `config.toml`) in standalone mode.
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

    pub fn root_path(&self) -> Option<&Path> {
        match &self.scope {
            SessionScope::Folder { root, .. } => Some(root.as_path()),
            SessionScope::Standalone { .. } => None,
        }
    }

    pub fn standalone_path(&self) -> Option<&Path> {
        match &self.scope {
            SessionScope::Folder { .. } => None,
            SessionScope::Standalone { canonical_path, .. } => Some(canonical_path.as_path()),
        }
    }

    /// Upgrades a standalone document session into a folder-scoped session in place,
    /// preserving unsaved edits, mode, cursor, and scroll state.
    pub fn upgrade_to_folder(&mut self, root: PathBuf, files: Vec<String>, rel_path: String) {
        self.retarget_folder_file(root, files, &rel_path);
    }

    /// Rebinds a folder-backed session to its current relative path and folder listing.
    pub fn retarget_folder_file(&mut self, root: PathBuf, files: Vec<String>, rel_path: &str) {
        let active_index = files.iter().position(|f| f == rel_path).unwrap_or(0);
        let full = root.join(rel_path);
        self.scope = SessionScope::Folder {
            root,
            files,
            active_index,
        };
        self.open_path = Some(full);
        self.kind = file_kind_to_document_kind(file_kind(rel_path));
        self.is_mmd = self.kind == DocumentKind::Mermaid;
        self.syntax_lang = syntax_lang_for_name(rel_path, self.kind);
        self.display_name = rel_path.to_owned();
    }

    /// Reloads the backing file from disk, clearing dirty state and clamping cursor.
    pub fn reload_from_disk(&mut self) -> io::Result<()> {
        let Some(path) = self.open_path.clone() else {
            return Ok(());
        };
        let (doc, format, baseline) = read_document(&path)?;
        self.doc = doc;
        self.format = format;
        self.baseline = baseline;
        self.dirty = false;
        self.pending_table_space = None;
        self.pending_scroll_to_cursor = false;
        self.diagram_drawer_collapsed = None;
        self.clamp_cursor();
        Ok(())
    }

    /// Returns the UTF-8 byte offset of the current cursor inside `self.text()`.
    pub fn byte_offset_of_cursor(&self) -> usize {
        let text = self.text();
        let mut offset = 0usize;
        for (idx, line) in text.split('\n').enumerate() {
            if idx == self.cursor.line {
                let col = snap_to_grapheme_boundary(line, self.cursor.byte_col);
                return offset + col;
            }
            offset += line.len() + 1;
        }
        text.len()
    }

    /// Converts a UTF-8 byte offset into a grapheme-aligned `SourcePos`.
    pub fn source_pos_from_byte_offset(text: &str, byte_offset: usize) -> SourcePos {
        let target = byte_offset.min(text.len());
        let mut offset = 0usize;
        let lines: Vec<&str> = text.split('\n').collect();
        for (line_idx, line) in lines.iter().enumerate() {
            let line_end = offset + line.len();
            if target <= line_end {
                let local = snap_to_grapheme_boundary(line, target - offset);
                return SourcePos {
                    line: line_idx,
                    byte_col: local,
                };
            }
            offset = line_end + 1;
        }
        let last = lines.len().saturating_sub(1);
        SourcePos {
            line: last,
            byte_col: lines.get(last).map_or(0, |l| l.len()),
        }
    }

    /// Opens a specific relative path inside a folder root.
    pub fn open_folder_file(
        root: &Path,
        files: Vec<String>,
        rel_path: &str,
        mode: Mode,
    ) -> io::Result<Self> {
        let full = root.join(rel_path);
        let (doc, format, baseline) = read_document(&full)?;
        let active_index = files.iter().position(|f| f == rel_path).unwrap_or(0);
        let kind = file_kind_to_document_kind(file_kind(rel_path));
        let is_mmd = kind == DocumentKind::Mermaid;
        let syntax_lang = syntax_lang_for_name(rel_path, kind);
        Ok(Self {
            scope: SessionScope::Folder {
                root: root.to_path_buf(),
                files,
                active_index,
            },
            doc,
            format,
            baseline,
            dirty: false,
            mode,
            cursor: SourcePos::default(),
            preferred_col: None,
            scroll_row: 0,
            pending_scroll_to_cursor: false,
            diagram_drawer_collapsed: None,
            pending_table_space: None,
            open_path: Some(full),
            display_name: rel_path.to_owned(),
            is_mmd,
            kind,
            syntax_lang,
        })
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.scope, SessionScope::Folder { .. })
    }

    pub fn folder_files(&self) -> &[String] {
        match &self.scope {
            SessionScope::Folder { files, .. } => files,
            SessionScope::Standalone { .. } => &[],
        }
    }

    pub fn switch_file(&mut self, index: usize) -> io::Result<bool> {
        let (root, rel) = match &mut self.scope {
            SessionScope::Folder {
                root,
                files,
                active_index,
            } => {
                let Some(rel) = files.get(index).cloned() else {
                    return Ok(false);
                };
                *active_index = index;
                (root.clone(), rel)
            }
            SessionScope::Standalone { .. } => return Ok(false),
        };
        let full = root.join(&rel);
        let (doc, format, baseline) = read_document(&full)?;
        self.doc = doc;
        self.format = format;
        self.baseline = baseline;
        self.dirty = false;
        self.cursor = SourcePos::default();
        self.preferred_col = None;
        self.scroll_row = 0;
        self.pending_scroll_to_cursor = false;
        self.diagram_drawer_collapsed = None;
        self.pending_table_space = None;
        self.open_path = Some(full);
        self.kind = file_kind_to_document_kind(file_kind(&rel));
        self.is_mmd = self.kind == DocumentKind::Mermaid;
        self.syntax_lang = syntax_lang_for_name(&rel, self.kind);
        self.display_name = rel;
        Ok(true)
    }

    pub fn text(&self) -> String {
        self.doc.text().unwrap_or_default()
    }

    pub fn line_count(&self) -> usize {
        let text = self.text();
        text.split('\n').count().max(1)
    }

    pub fn set_cursor_1based(&mut self, line_1: usize, col_1: usize) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line = line_1.saturating_sub(1).min(lines.len().saturating_sub(1));
        let line_text = lines.get(line).copied().unwrap_or("");
        let target_chars = col_1.saturating_sub(1);
        let byte_col = line_text
            .char_indices()
            .nth(target_chars)
            .map(|(b, _)| b)
            .unwrap_or(line_text.len());
        self.cursor = SourcePos {
            line,
            byte_col: snap_to_grapheme_boundary(line_text, byte_col),
        };
        self.preferred_col = None;
        self.pending_table_space = None;
    }

    pub fn clamp_cursor(&mut self) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        if lines.is_empty() {
            self.cursor = SourcePos::default();
            return;
        }
        let line = self.cursor.line.min(lines.len() - 1);
        let line_text = lines[line];
        self.cursor = SourcePos {
            line,
            byte_col: snap_to_grapheme_boundary(line_text, self.cursor.byte_col),
        };
    }

    pub fn source_to_utf16(&self, pos: SourcePos) -> usize {
        let text = self.text();
        source_pos_to_utf16(&text, pos)
    }

    /// Returns `(table_block, model_row, col)` when in `Edit` mode inside a GFM table.
    fn table_at_cursor(&self) -> Option<(TableBlock, usize, usize)> {
        if self.mode != Mode::Edit || self.kind != DocumentKind::Markdown {
            return None;
        }
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let block = detect_tables(&text)
            .into_iter()
            .find(|t| self.cursor.line >= t.start_line && self.cursor.line <= t.end_line)?;
        let row = if self.cursor.line <= block.start_line + 1 {
            0
        } else {
            (self.cursor.line - block.start_line - 1).min(block.model.row_count().saturating_sub(1))
        };
        let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
        let col = column_at_byte(line_text, self.cursor.byte_col)
            .min(block.model.col_count().saturating_sub(1));
        Some((block, row, col))
    }

    /// Returns `(start_line, end_line, model)` when in `Edit` mode inside a non-Mermaid fenced code block.
    fn code_block_at_cursor(&self) -> Option<(usize, usize, FencedCodeModel)> {
        if self.mode != Mode::Edit || self.kind != DocumentKind::Markdown {
            return None;
        }
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let (start_line, end_line) = find_fenced_code_block_at_line(&lines, self.cursor.line)?;
        let raw = lines[start_line..=end_line].join("\n");
        let model = FencedCodeModel::parse(&raw)?;
        Some((start_line, end_line, model))
    }

    fn replace_line_range(
        &mut self,
        start_line: usize,
        end_line: usize,
        replacement: &str,
    ) -> bool {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let Some(end_text) = lines.get(end_line).copied() else {
            return false;
        };
        let start_u16 = source_pos_to_utf16(
            &text,
            SourcePos {
                line: start_line,
                byte_col: 0,
            },
        );
        let end_u16 = source_pos_to_utf16(
            &text,
            SourcePos {
                line: end_line,
                byte_col: end_text.len(),
            },
        );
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

    fn active_pending_spaces(&self, start_line: usize, row: usize, col: usize) -> usize {
        self.pending_table_space
            .filter(|p| p.table_start_line == start_line && p.row == row && p.col == col)
            .map_or(0, |p| p.count)
    }

    fn focus_table_cell(&mut self, table_start_line: usize, row: usize, col: usize, at_end: bool) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let target_line = if row == 0 {
            table_start_line
        } else {
            table_start_line + 1 + row
        };
        let line_text = lines.get(target_line).copied().unwrap_or("");
        let (cell_start, raw_cell) = source_cell_byte_span(line_text, col).unwrap_or((0, ""));
        let byte_col = if at_end {
            cell_start + raw_cell.len()
        } else {
            cell_start
        };
        self.cursor = SourcePos {
            line: target_line,
            byte_col,
        };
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
        let trailing_spaces = new_display.bytes().rev().take_while(|&b| b == b' ').count();
        let keep_trailing = if trailing_spaces > 0
            && new_disp_cursor >= new_display.len().saturating_sub(trailing_spaces)
        {
            trailing_spaces
        } else {
            0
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
        let updated = self.text();
        let lines: Vec<&str> = updated.split('\n').collect();
        let line_text = lines.get(target_line).copied().unwrap_or("");
        let (cell_start, new_raw) = source_cell_byte_span(line_text, col).unwrap_or((0, ""));
        let new_disp_stored = unescape_cell_for_display(new_raw);
        let clamped_disp =
            snap_to_grapheme_boundary(&new_disp_stored, new_disp_cursor.min(new_disp_stored.len()));
        let raw_off = display_byte_to_source_byte(new_raw, clamped_disp);
        self.cursor = SourcePos {
            line: target_line,
            byte_col: cell_start + raw_off,
        };
        self.preferred_col = None;
        self.pending_table_space = (keep_trailing > 0).then_some(PendingTableSpace {
            table_start_line: block.start_line,
            row,
            col,
            count: keep_trailing,
        });
    }

    fn current_table_cell_display(
        &self,
        block: &TableBlock,
        row: usize,
        col: usize,
    ) -> (String, usize) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let src_line = if row == 0 {
            block.start_line
        } else {
            block.start_line + 1 + row
        };
        let line_text = lines.get(src_line).copied().unwrap_or("");
        let (cell_start, raw_cell) = source_cell_byte_span(line_text, col).unwrap_or((0, ""));
        let mut disp = unescape_cell_for_display(raw_cell);
        let raw_off = self
            .cursor
            .byte_col
            .saturating_sub(cell_start)
            .min(raw_cell.len());
        let mut disp_cursor = source_byte_to_display_byte(raw_cell, raw_off);
        let pending = self.active_pending_spaces(block.start_line, row, col);
        if pending > 0 {
            let base_len = disp.len();
            disp.push_str(&" ".repeat(pending));
            if disp_cursor >= base_len {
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
            block.model.line_ending = "\n".into();
            block.model.trailing_newline = false;
            let serialized = block.model.serialize();
            if self.replace_line_range(block.start_line, block.end_line, &serialized) {
                self.focus_table_cell(block.start_line, nr, 0, false);
            }
        }
        true
    }

    /// Handles `Enter` inside a GFM table cell by advancing to the row below (appending if last).
    pub fn table_enter(&mut self) -> bool {
        let Some((mut block, row, col)) = self.table_at_cursor() else {
            return false;
        };
        self.pending_table_space = None;
        if row + 1 < block.model.row_count() {
            self.focus_table_cell(block.start_line, row + 1, col, false);
        } else if let Some((nr, nc)) = block.model.insert_row_below(row, col) {
            block.model.line_ending = "\n".into();
            block.model.trailing_newline = false;
            let serialized = block.model.serialize();
            if self.replace_line_range(block.start_line, block.end_line, &serialized) {
                self.focus_table_cell(block.start_line, nr, nc, false);
            }
        }
        true
    }

    /// Handles `Up` / `Down` inside a GFM table, keeping column index and exiting cleanly at edges.
    pub fn move_table_vertical(&mut self, delta: isize) -> bool {
        let Some((block, row, col)) = self.table_at_cursor() else {
            return false;
        };
        self.pending_table_space = None;
        if delta < 0 {
            if row > 0 {
                self.focus_table_cell(block.start_line, row - 1, col, false);
            } else if block.start_line > 0 {
                self.cursor = SourcePos {
                    line: block.start_line - 1,
                    byte_col: 0,
                };
                self.preferred_col = None;
            }
        } else if delta > 0 {
            if row + 1 < block.model.row_count() {
                self.focus_table_cell(block.start_line, row + 1, col, false);
            } else {
                let total_lines = self.line_count();
                if block.end_line + 1 < total_lines {
                    self.cursor = SourcePos {
                        line: block.end_line + 1,
                        byte_col: 0,
                    };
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
        self.preferred_col = None;
    }

    pub fn insert_text(&mut self, insertion: &str) {
        if insertion.is_empty() || self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
        let normalized = insertion.replace("\r\n", "\n").replace('\r', "\n");

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            disp.insert_str(disp_cursor, &normalized);
            let next_cursor = disp_cursor + normalized.len();
            self.commit_table_cell_edit(block, row, col, &disp, next_cursor);
            return;
        }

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
            return;
        }

        let text = self.text();
        let u16_pos = source_pos_to_utf16(&text, self.cursor);
        if self.doc.replace(u16_pos, 0, &normalized).is_err() {
            return;
        }
        self.dirty = true;
        self.preferred_col = None;
        let new_u16 = u16_pos + normalized.encode_utf16().count();
        let updated = self.text();
        self.cursor = utf16_to_source_pos(&updated, new_u16);
    }

    pub fn insert_newline(&mut self) {
        if self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();

        if self.table_enter() {
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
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
            return;
        }

        if self.kind == DocumentKind::PlainText && self.syntax_lang.is_some() {
            let text = self.text();
            let lines: Vec<&str> = text.split('\n').collect();
            let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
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

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            if disp_cursor == 0 {
                return;
            }
            let prev = prev_grapheme_boundary(&disp, disp_cursor);
            disp.replace_range(prev..disp_cursor, "");
            self.commit_table_cell_edit(block, row, col, &disp, prev);
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            if body_cursor == 0 {
                return;
            }
            let mut new_body = model.body().to_owned();
            let prev = prev_grapheme_boundary(&new_body, body_cursor);
            new_body.replace_range(prev..body_cursor, "");
            self.apply_code_body_edit(start_line, end_line, model, new_body, prev);
            return;
        }

        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
        if self.cursor.byte_col > 0 {
            let prev = prev_grapheme_boundary(line_text, self.cursor.byte_col);
            let start_u16 = source_pos_to_utf16(
                &text,
                SourcePos {
                    line: self.cursor.line,
                    byte_col: prev,
                },
            );
            let end_u16 = source_pos_to_utf16(&text, self.cursor);
            if end_u16 > start_u16 && self.doc.replace(start_u16, end_u16 - start_u16, "").is_ok() {
                self.cursor.byte_col = prev;
                self.dirty = true;
                self.preferred_col = None;
            }
        } else if self.cursor.line > 0 {
            let prev_line_idx = self.cursor.line - 1;
            let prev_line_len = lines.get(prev_line_idx).map_or(0, |l| l.len());
            let end_u16 = source_pos_to_utf16(&text, self.cursor);
            let start_u16 = end_u16.saturating_sub(1);
            if self.doc.replace(start_u16, 1, "").is_ok() {
                self.cursor = SourcePos {
                    line: prev_line_idx,
                    byte_col: prev_line_len,
                };
                self.dirty = true;
                self.preferred_col = None;
            }
        }
    }

    pub fn delete_forward(&mut self) {
        if self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();

        if let Some((block, row, col)) = self.table_at_cursor() {
            let (mut disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            if disp_cursor >= disp.len() {
                return;
            }
            let next = next_grapheme_boundary(&disp, disp_cursor);
            disp.replace_range(disp_cursor..next, "");
            self.commit_table_cell_edit(block, row, col, &disp, disp_cursor);
            return;
        }

        if let Some((start_line, end_line, model)) = self.code_block_at_cursor() {
            let body_cursor = self.code_body_cursor_byte(start_line, &model);
            let mut new_body = model.body().to_owned();
            if body_cursor >= new_body.len() {
                return;
            }
            let next = next_grapheme_boundary(&new_body, body_cursor);
            new_body.replace_range(body_cursor..next, "");
            self.apply_code_body_edit(start_line, end_line, model, new_body, body_cursor);
            return;
        }

        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
        if self.cursor.byte_col < line_text.len() {
            let next = next_grapheme_boundary(line_text, self.cursor.byte_col);
            let start_u16 = source_pos_to_utf16(&text, self.cursor);
            let end_u16 = source_pos_to_utf16(
                &text,
                SourcePos {
                    line: self.cursor.line,
                    byte_col: next,
                },
            );
            if end_u16 > start_u16 && self.doc.replace(start_u16, end_u16 - start_u16, "").is_ok() {
                self.dirty = true;
                self.preferred_col = None;
            }
        } else if self.cursor.line + 1 < lines.len() {
            let start_u16 = source_pos_to_utf16(&text, self.cursor);
            if self.doc.replace(start_u16, 1, "").is_ok() {
                self.dirty = true;
                self.preferred_col = None;
            }
        }
    }

    pub fn move_left(&mut self) {
        self.clamp_cursor();
        if let Some((block, row, col)) = self.table_at_cursor() {
            let (disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            self.pending_table_space = None;
            if disp_cursor > 0 {
                let prev = prev_grapheme_boundary(&disp, disp_cursor);
                let text = self.text();
                let lines: Vec<&str> = text.split('\n').collect();
                let src_line = if row == 0 {
                    block.start_line
                } else {
                    block.start_line + 1 + row
                };
                let (cell_start, raw_cell) =
                    source_cell_byte_span(lines.get(src_line).copied().unwrap_or(""), col)
                        .unwrap_or((0, ""));
                let raw_off = display_byte_to_source_byte(raw_cell, prev);
                self.cursor = SourcePos {
                    line: src_line,
                    byte_col: cell_start + raw_off,
                };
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
        self.pending_table_space = None;
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
        if self.cursor.byte_col > 0 {
            self.cursor.byte_col = prev_grapheme_boundary(line_text, self.cursor.byte_col);
        } else if self.cursor.line > 0 {
            let prev = self.cursor.line - 1;
            self.cursor = SourcePos {
                line: prev,
                byte_col: lines.get(prev).map_or(0, |l| l.len()),
            };
        }
        self.preferred_col = None;
    }

    pub fn move_right(&mut self) {
        self.clamp_cursor();
        if let Some((block, row, col)) = self.table_at_cursor() {
            let (disp, disp_cursor) = self.current_table_cell_display(&block, row, col);
            let pending = self.active_pending_spaces(block.start_line, row, col);
            self.pending_table_space = None;
            let raw_disp_len = disp.len().saturating_sub(pending);
            if disp_cursor < raw_disp_len {
                let next = next_grapheme_boundary(&disp[..raw_disp_len], disp_cursor);
                let text = self.text();
                let lines: Vec<&str> = text.split('\n').collect();
                let src_line = if row == 0 {
                    block.start_line
                } else {
                    block.start_line + 1 + row
                };
                let (cell_start, raw_cell) =
                    source_cell_byte_span(lines.get(src_line).copied().unwrap_or(""), col)
                        .unwrap_or((0, ""));
                let raw_off = display_byte_to_source_byte(raw_cell, next);
                self.cursor = SourcePos {
                    line: src_line,
                    byte_col: cell_start + raw_off,
                };
            } else if col + 1 < block.model.col_count() {
                self.focus_table_cell(block.start_line, row, col + 1, false);
            } else if row + 1 < block.model.row_count() {
                self.focus_table_cell(block.start_line, row + 1, 0, false);
            }
            self.preferred_col = None;
            return;
        }
        self.pending_table_space = None;
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
        if self.cursor.byte_col < line_text.len() {
            self.cursor.byte_col = next_grapheme_boundary(line_text, self.cursor.byte_col);
        } else if self.cursor.line + 1 < lines.len() {
            self.cursor = SourcePos {
                line: self.cursor.line + 1,
                byte_col: 0,
            };
        }
        self.preferred_col = None;
    }

    pub fn move_home(&mut self) {
        self.pending_table_space = None;
        if let Some((block, row, col)) = self.table_at_cursor() {
            self.focus_table_cell(block.start_line, row, col, false);
            return;
        }
        self.cursor.byte_col = 0;
        self.preferred_col = None;
    }

    pub fn move_end(&mut self) {
        self.pending_table_space = None;
        if let Some((block, row, col)) = self.table_at_cursor() {
            self.focus_table_cell(block.start_line, row, col, true);
            return;
        }
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        self.cursor.byte_col = lines.get(self.cursor.line).map_or(0, |l| l.len());
        self.preferred_col = None;
    }

    /// Saves atomically using `hortus-vault` without leaving hidden or temp files inside vaults.
    pub fn save(&mut self) -> Result<(), SaveError> {
        self.pending_table_space = None;
        let Some(path) = self.open_path.clone() else {
            return Ok(());
        };
        let bytes = self.format.encode(&self.text());
        match &self.scope {
            SessionScope::Folder { root, .. } => {
                let staging = choose_same_volume_staging(&path, Some(root))
                    .ok_or_else(|| SaveError::Io(io::Error::other("note.staging_unavailable")))?;
                let next = atomic_replace(
                    &path,
                    &bytes,
                    self.baseline.as_ref(),
                    &staging.dir,
                    root,
                    None,
                )?;
                self.baseline = Some(next);
                self.dirty = false;
                Ok(())
            }
            SessionScope::Standalone { .. } => {
                let staging = choose_same_volume_staging(&path, None);
                let next = atomic_replace_standalone(
                    &path,
                    &bytes,
                    self.baseline.as_ref(),
                    staging.as_ref().map(|s| s.dir.as_path()),
                    None,
                )?;
                self.baseline = Some(next);
                self.dirty = false;
                Ok(())
            }
        }
    }

    pub fn cursor_1based_display(&self) -> (usize, usize) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line_text = lines.get(self.cursor.line).copied().unwrap_or("");
        let clamped = snap_to_grapheme_boundary(line_text, self.cursor.byte_col);
        let char_col = line_text[..clamped].chars().count();
        (self.cursor.line + 1, char_col + 1)
    }
}

fn find_fenced_code_block_at_line(lines: &[&str], target_line: usize) -> Option<(usize, usize)> {
    let fm_end = if lines.first().map(|l| l.trim_end_matches('\r')) == Some("---") {
        lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, l)| matches!(l.trim_end_matches('\r'), "---" | "..."))
            .map(|(idx, _)| idx)
    } else {
        None
    };
    let mut i = fm_end.map_or(0, |e| e + 1);
    while i < lines.len() {
        let line = lines[i].trim_end_matches('\r');
        let indent = line.bytes().take_while(|&b| b == b' ').count();
        if indent <= 3 {
            let rest = &line[indent..];
            let first = rest.chars().next();
            if matches!(first, Some('`' | '~')) {
                let sym = first.unwrap();
                let width = rest.bytes().take_while(|&b| b == sym as u8).count();
                if width >= 3 {
                    let info = &rest[width..];
                    if !(sym == '`' && info.contains('`')) {
                        let lang = info
                            .trim()
                            .split(|c: char| {
                                c.is_ascii_whitespace() || matches!(c, ',' | ';' | '{')
                            })
                            .next()
                            .unwrap_or("");
                        let mut end = lines.len().saturating_sub(1);
                        for (j, cand) in lines.iter().enumerate().skip(i + 1) {
                            let c = cand.trim_end_matches('\r');
                            let ci = c.bytes().take_while(|&b| b == b' ').count();
                            if ci <= 3 {
                                let cr = &c[ci..];
                                let count = cr.bytes().take_while(|&b| b == sym as u8).count();
                                if count >= width && cr[count..].trim().is_empty() {
                                    end = j;
                                    break;
                                }
                            }
                        }
                        if target_line >= i && target_line <= end {
                            return (!lang.eq_ignore_ascii_case("mermaid")).then_some((i, end));
                        }
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    None
}

struct StagingGuard {
    dir: PathBuf,
    _tempdir: Option<tempfile::TempDir>,
}

pub fn choose_same_volume_staging_dir(target: &Path, vault_root: Option<&Path>) -> Option<PathBuf> {
    choose_same_volume_staging(target, vault_root).map(|mut g| {
        let p = g.dir.clone();
        g._tempdir.take().map(|td| td.keep()).unwrap_or(p)
    })
}

fn choose_same_volume_staging(target: &Path, vault_root: Option<&Path>) -> Option<StagingGuard> {
    let parent = target.parent()?;
    let vault_canon = vault_root.and_then(|r| fs::canonicalize(r).ok());
    let mut candidates = vec![std::env::temp_dir()];
    if let Some(dir) = std::env::var_os("HORTUS_CACHE_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(dir).join("staging"));
    }
    if let Some(home) = std::env::home_dir() {
        if cfg!(target_os = "macos") {
            candidates.push(home.join("Library/Caches/Hortus/staging"));
        } else {
            let xdg = std::env::var_os("XDG_CACHE_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".cache"));
            candidates.push(xdg.join("hortus/staging"));
        }
    }

    for candidate in candidates {
        let existed = candidate.exists();
        if !existed && fs::create_dir_all(&candidate).is_err() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&candidate) else {
            if !existed {
                let _ = fs::remove_dir_all(&candidate);
            }
            continue;
        };
        let inside_vault = vault_canon
            .as_ref()
            .is_some_and(|root| canon.starts_with(root));
        if inside_vault || !same_filesystem(parent, &canon) {
            if !existed {
                let _ = fs::remove_dir_all(&candidate);
            }
            continue;
        }
        if let Ok(td) = tempfile::Builder::new()
            .prefix("hortus-tui-stage-")
            .tempdir_in(&canon)
        {
            return Some(StagingGuard {
                dir: td.path().to_path_buf(),
                _tempdir: Some(td),
            });
        }
    }
    None
}

fn same_filesystem(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((fs::metadata(a), fs::metadata(b)), (Ok(ma), Ok(mb)) if ma.dev() == mb.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}

fn read_document(path: &Path) -> io::Result<(Document, Format, Option<DiskVersion>)> {
    let bytes = fs::read(path)?;
    let baseline = Some(DiskVersion::new(bytes.clone()));
    let (format, text, _) = Format::decode(&bytes);
    Ok((Document::new(&text), format, baseline))
}

pub fn snap_to_grapheme_boundary(line: &str, byte_col: usize) -> usize {
    let target = byte_col.min(line.len());
    let mut best = 0;
    for (idx, _) in line.grapheme_indices(true) {
        if idx <= target {
            best = idx;
        } else {
            break;
        }
    }
    if target == line.len() {
        line.len()
    } else {
        best
    }
}

pub fn prev_grapheme_boundary(line: &str, byte_col: usize) -> usize {
    let target = byte_col.min(line.len());
    let mut prev = 0;
    for (idx, _) in line.grapheme_indices(true) {
        if idx < target {
            prev = idx;
        } else {
            break;
        }
    }
    prev
}

pub fn next_grapheme_boundary(line: &str, byte_col: usize) -> usize {
    let target = byte_col.min(line.len());
    for (idx, g) in line.grapheme_indices(true) {
        if idx == target {
            return idx + g.len();
        }
        if idx > target {
            return idx;
        }
    }
    line.len()
}

pub fn source_pos_to_utf16(text: &str, pos: SourcePos) -> usize {
    let mut offset_u16 = 0;
    for (idx, line) in text.split('\n').enumerate() {
        if idx == pos.line {
            let b = snap_to_grapheme_boundary(line, pos.byte_col);
            return offset_u16 + line[..b].encode_utf16().count();
        }
        offset_u16 += line.encode_utf16().count() + 1;
    }
    text.encode_utf16().count()
}

pub fn utf16_to_source_pos(text: &str, target_u16: usize) -> SourcePos {
    let mut acc_u16 = 0;
    let lines: Vec<&str> = text.split('\n').collect();
    for (line_idx, line) in lines.iter().enumerate() {
        let line_u16 = line.encode_utf16().count();
        if target_u16 <= acc_u16 + line_u16 {
            let local_u16 = target_u16 - acc_u16;
            let mut cur_u16 = 0;
            let mut byte_col = 0;
            for (idx, g) in line.grapheme_indices(true) {
                if cur_u16 >= local_u16 {
                    byte_col = idx;
                    break;
                }
                cur_u16 += g.encode_utf16().count();
                byte_col = idx + g.len();
            }
            return SourcePos {
                line: line_idx,
                byte_col,
            };
        }
        acc_u16 += line_u16 + 1;
    }
    let last = lines.len().saturating_sub(1);
    SourcePos {
        line: last,
        byte_col: lines.get(last).map_or(0, |l| l.len()),
    }
}
