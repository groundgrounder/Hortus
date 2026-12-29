// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Document session, folder/standalone modes, grapheme-safe editing, and atomic save.

use hortus_document::Document;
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
    pub diagram_drawer_collapsed: Option<usize>,
    pub open_path: Option<PathBuf>,
    pub display_name: String,
    pub is_mmd: bool,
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
            let is_mmd = file_kind(&first) == Some(FileKind::Mermaid);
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
                diagram_drawer_collapsed: None,
                open_path: Some(full),
                display_name: first,
                is_mmd,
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
                diagram_drawer_collapsed: None,
                open_path: None,
                display_name: String::new(),
                is_mmd: false,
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
        let is_mmd = standalone_file_kind(&target.canonical_path) == Some(FileKind::Mermaid);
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
            diagram_drawer_collapsed: None,
            display_name,
            is_mmd,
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
        self.diagram_drawer_collapsed = None;
        self.open_path = Some(full);
        self.is_mmd = file_kind(&rel) == Some(FileKind::Mermaid);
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

    pub fn insert_text(&mut self, insertion: &str) {
        if insertion.is_empty() || self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
        let normalized = insertion.replace("\r\n", "\n").replace('\r', "\n");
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
        self.insert_text("\n");
    }

    pub fn backspace(&mut self) {
        if self.open_path.is_none() {
            return;
        }
        self.clamp_cursor();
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
        self.cursor.byte_col = 0;
        self.preferred_col = None;
    }

    pub fn move_end(&mut self) {
        let text = self.text();
        let lines: Vec<&str> = text.split('\n').collect();
        self.cursor.byte_col = lines.get(self.cursor.line).map_or(0, |l| l.len());
        self.preferred_col = None;
    }

    /// Saves atomically using `hortus-vault` without leaving hidden or temp files inside vaults.
    pub fn save(&mut self) -> Result<(), SaveError> {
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
