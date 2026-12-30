// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Document session lifecycle, folder/standalone modes, cursor navigation, and atomic save.

use crate::doc::{
    Mode, PendingTableSpace, SaveError, SessionScope, SourcePos, next_grapheme_boundary,
    prev_grapheme_boundary, snap_to_grapheme_boundary,
};
use hortus_document::code_syntax::label_for_extension;
use hortus_document::table_model::{display_byte_to_source_byte, source_cell_byte_span};
use hortus_document::{Document, DocumentKind};
use hortus_vault::note::{
    DiskVersion, Format, atomic_replace, atomic_replace_standalone, resolve_standalone_path,
};
use hortus_vault::{FileKind, file_kind, standalone_file_kind};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
    /// Creates an empty in-memory folder session without rescanning the vault directory.
    pub fn empty_folder(root: PathBuf, mode: Mode) -> Self {
        Self {
            scope: SessionScope::Folder { root },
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
        }
    }

    /// Opens a specific relative path inside a folder root.
    pub fn open_folder_file(root: &Path, rel_path: &str, mode: Mode) -> io::Result<Self> {
        let full = root.join(rel_path);
        let (doc, format, baseline) = read_document(&full)?;
        let kind = file_kind_to_document_kind(file_kind(rel_path));
        let is_mmd = kind == DocumentKind::Mermaid;
        let syntax_lang = syntax_lang_for_name(rel_path, kind);
        Ok(Self {
            scope: SessionScope::Folder {
                root: root.to_path_buf(),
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

    pub fn upgrade_to_folder(&mut self, root: PathBuf, rel_path: String) {
        self.retarget_folder_file(root, &rel_path);
    }

    pub fn retarget_folder_file(&mut self, root: PathBuf, rel_path: &str) {
        let full = root.join(rel_path);
        self.scope = SessionScope::Folder { root };
        self.open_path = Some(full);
        self.kind = file_kind_to_document_kind(file_kind(rel_path));
        self.is_mmd = self.kind == DocumentKind::Mermaid;
        self.syntax_lang = syntax_lang_for_name(rel_path, self.kind);
        self.display_name = rel_path.to_owned();
    }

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

    pub fn byte_offset_of_cursor(&self) -> usize {
        let text = self.text();
        let mut offset = 0usize;
        for (idx, line) in text.split('\n').enumerate() {
            if idx == self.cursor.line {
                return offset + snap_to_grapheme_boundary(line, self.cursor.byte_col);
            }
            offset += line.len() + 1;
        }
        text.len()
    }

    pub fn text(&self) -> String {
        self.doc.text().unwrap_or_default()
    }

    pub fn line_count(&self) -> usize {
        self.text().split('\n').count().max(1)
    }

    pub fn set_cursor_1based(&mut self, line_1: usize, col_1: usize) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let line = line_1.saturating_sub(1).min(lines.len().saturating_sub(1));
        let line_text = lines.get(line).copied().unwrap_or("");
        let byte_col = line_text
            .char_indices()
            .nth(col_1.saturating_sub(1))
            .map_or(line_text.len(), |(b, _)| b);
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
        self.cursor = SourcePos {
            line,
            byte_col: snap_to_grapheme_boundary(lines[line], self.cursor.byte_col),
        };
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

struct StagingGuard {
    dir: PathBuf,
    _tempdir: Option<tempfile::TempDir>,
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
