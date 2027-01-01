// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Atomic save, force-save, and vault-identity-checked open helpers for `DocSession`.

use crate::doc::session::{DocSession, FolderSessionInit};
use crate::doc::staging::{
    DirIdentity, choose_same_volume_staging, read_document, read_file_nofollow_bounded,
    verify_folder_note_path,
};
use crate::doc::{Mode, SaveError, SessionScope, SourcePos, WrapAffinity};
use hortus_document::code_syntax::label_for_extension;
use hortus_document::{Document, DocumentKind};
use hortus_vault::note::{DiskVersion, Format, atomic_replace, atomic_replace_standalone};
use hortus_vault::{FileKind, PLAIN_TEXT_MAX_BYTES, file_kind, standalone_file_kind};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn kind_and_lang(rel_path: &str) -> (DocumentKind, Option<String>) {
    let kind = match file_kind(rel_path) {
        Some(FileKind::Mermaid) => DocumentKind::Mermaid,
        Some(FileKind::PlainText) => DocumentKind::PlainText,
        _ => DocumentKind::Markdown,
    };
    let lang = if kind == DocumentKind::PlainText {
        Path::new(rel_path)
            .extension()
            .and_then(|e| e.to_str())
            .and_then(label_for_extension)
            .map(str::to_owned)
    } else {
        None
    };
    (kind, lang)
}

fn file_has_trailing_separator(path: &Path) -> bool {
    let raw = path.as_os_str().as_encoded_bytes();
    matches!(raw.last(), Some(b'/')) || (cfg!(windows) && matches!(raw.last(), Some(b'\\')))
}

impl DocSession {
    /// Opens an existing standalone file or creates an unsaved buffer bound to a valid new path.
    pub(crate) fn open_standalone_or_new(
        file: &Path,
        explicit_mode: Option<Mode>,
    ) -> io::Result<Self> {
        let abs = std::path::absolute(file)?;
        match fs::symlink_metadata(&abs) {
            Ok(_) => return Self::open_standalone(file, explicit_mode),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        if file_has_trailing_separator(file) {
            return Err(io::Error::other("document.not_file"));
        }
        let Some(raw_name) = abs.file_name() else {
            return Err(io::Error::other("document.invalid_name"));
        };
        let Some(name_str) = raw_name.to_str() else {
            return Err(io::Error::other("document.invalid_name"));
        };
        if name_str.is_empty()
            || name_str == "."
            || name_str == ".."
            || name_str.chars().any(char::is_control)
        {
            return Err(io::Error::other("document.invalid_name"));
        }
        let kind = match standalone_file_kind(&abs) {
            Some(FileKind::Markdown) => DocumentKind::Markdown,
            Some(FileKind::Mermaid) => DocumentKind::Mermaid,
            Some(FileKind::PlainText) => DocumentKind::PlainText,
            None => return Err(io::Error::other("document.unsupported_file")),
        };
        let Some(parent) = abs.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return Err(io::Error::other("note.missing_parent"));
        };
        let canonical_parent = fs::canonicalize(parent).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                io::Error::other("note.missing_parent")
            } else {
                err
            }
        })?;
        if !fs::metadata(&canonical_parent)?.is_dir() {
            return Err(io::Error::other("note.missing_parent"));
        }
        let canonical_path = canonical_parent.join(raw_name);
        match fs::symlink_metadata(&canonical_path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(io::Error::other("note.symlink"));
            }
            Ok(_) => return Err(io::Error::other("note.already_exists")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let syntax_lang = if kind == DocumentKind::PlainText {
            Path::new(name_str)
                .extension()
                .and_then(|e| e.to_str())
                .and_then(label_for_extension)
                .map(str::to_owned)
        } else {
            None
        };
        let display_name = name_str.to_owned();
        let mode = explicit_mode.unwrap_or(Mode::Edit);
        let read_only = !hortus_vault::note::writable_directory(&canonical_parent);
        let mut session = Self {
            open_path: Some(canonical_path.clone()),
            scope: SessionScope::Standalone {
                canonical_path,
                display_path: abs,
            },
            doc: Document::new(""),
            doc_epoch: 0,
            format: Format::default(),
            baseline: None,
            dirty: false,
            read_only,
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
            undo: crate::doc::undo::UndoStack::default(),
            cache: std::cell::RefCell::new(None),
        };
        let _ = session.ensure_parsed_mut();
        session.cursor = SourcePos::default();
        session.cursor_affinity = WrapAffinity::Downstream;
        Ok(session)
    }

    /// Creates an empty folder session pinned to an already-verified vault root identity.
    pub(crate) fn empty_folder_with_identity(
        root: PathBuf,
        root_id: Option<DirIdentity>,
        mode: Mode,
    ) -> Self {
        Self::build_folder_session(FolderSessionInit {
            root,
            root_id,
            doc: Document::new(""),
            format: Format::default(),
            baseline: None,
            open_path: None,
            display_name: String::new(),
            kind: DocumentKind::Markdown,
            syntax_lang: None,
            mode,
        })
    }

    /// Opens a folder note after re-verifying the vault root identity and rejecting symlinks.
    pub(crate) fn open_folder_file_with_identity(
        root: &Path,
        root_id: Option<DirIdentity>,
        rel_path: &str,
        mode: Mode,
    ) -> io::Result<Self> {
        let verified_id = crate::doc::staging::verify_vault_root(root, root_id)?;
        let full = hortus_vault::note::note_path(root, rel_path)?;
        let (doc, format, baseline) = read_document(&full)?;
        let (kind, syntax_lang) = kind_and_lang(rel_path);
        let mut session = Self::build_folder_session(FolderSessionInit {
            root: root.to_path_buf(),
            root_id: Some(verified_id),
            doc,
            format,
            baseline,
            open_path: Some(full),
            display_name: rel_path.to_owned(),
            kind,
            syntax_lang,
            mode,
        });
        let _ = session.ensure_parsed_mut();
        session.sanitize_edit_cursor_landing();
        Ok(session)
    }

    pub(crate) fn upgrade_to_folder_with_identity(
        &mut self,
        root: PathBuf,
        root_id: DirIdentity,
        rel_path: String,
    ) {
        self.apply_folder_target(root, Some(root_id), &rel_path);
    }

    pub(crate) fn retarget_folder_file_with_identity(
        &mut self,
        root: PathBuf,
        root_id: DirIdentity,
        rel_path: &str,
    ) {
        self.apply_folder_target(root, Some(root_id), rel_path);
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
        self.doc_epoch = self.doc_epoch.wrapping_add(1);
        self.format = format;
        self.baseline = baseline;
        self.dirty = false;
        self.read_only = compute_read_only(Some(&path));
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

    /// Saves atomically using `hortus-vault` without leaving hidden or temp files inside vaults.
    pub fn save(&mut self) -> Result<(), SaveError> {
        self.save_inner(false, None)
    }

    pub fn save_with_cache(&mut self, cache_dir: Option<&Path>) -> Result<(), SaveError> {
        self.save_inner(false, cache_dir)
    }

    pub fn save_force(&mut self) -> Result<(), SaveError> {
        self.save_inner(true, None)
    }

    pub fn save_force_with_cache(&mut self, cache_dir: Option<&Path>) -> Result<(), SaveError> {
        self.save_inner(true, cache_dir)
    }

    fn save_inner(&mut self, force: bool, cache_dir: Option<&Path>) -> Result<(), SaveError> {
        self.pending_table_space = None;
        let bytes = self.format.encode(&self.text());
        match self.scope.clone() {
            SessionScope::Folder { root, root_id } => {
                if self.display_name.is_empty() {
                    return Ok(());
                }
                if bytes.len() as u64 > PLAIN_TEXT_MAX_BYTES {
                    return Err(SaveError::TooLarge);
                }
                let path = verify_folder_note_path(&root, root_id, &self.display_name)
                    .map_err(SaveError::Io)?;
                if self.open_path.as_deref() != Some(path.as_path()) {
                    return Err(SaveError::Io(io::Error::other("note.scope_mismatch")));
                }
                let effective_baseline = if force {
                    read_baseline_for_force(&path).map_err(SaveError::Io)?
                } else {
                    self.baseline.clone()
                };
                let staging = choose_same_volume_staging(&path, Some(&root), cache_dir)
                    .ok_or_else(|| SaveError::Io(io::Error::other("note.staging_unavailable")))?;
                let next = atomic_replace(
                    &path,
                    &bytes,
                    effective_baseline.as_ref(),
                    &staging.dir,
                    &root,
                    None,
                )?;
                self.baseline = Some(next);
                self.dirty = false;
                self.read_only = false;
                self.undo.clear_top_pending_table_space();
                self.undo.mark_saved();
                Ok(())
            }
            SessionScope::Standalone { canonical_path, .. } => {
                let Some(path) = self.open_path.clone() else {
                    return Ok(());
                };
                if path != canonical_path {
                    return Err(SaveError::Io(io::Error::other("note.scope_mismatch")));
                }
                if bytes.len() as u64 > PLAIN_TEXT_MAX_BYTES {
                    return Err(SaveError::TooLarge);
                }
                match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        return Err(SaveError::Io(io::Error::other("note.symlink")));
                    }
                    Ok(meta) if !meta.is_file() => {
                        return Err(SaveError::Io(io::Error::other("note.not_file")));
                    }
                    Ok(_) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(SaveError::Io(err)),
                }
                let effective_baseline = if force {
                    read_baseline_for_force(&path).map_err(SaveError::Io)?
                } else {
                    self.baseline.clone()
                };
                let staging = choose_same_volume_staging(&path, None, cache_dir);
                let next = atomic_replace_standalone(
                    &path,
                    &bytes,
                    effective_baseline.as_ref(),
                    staging.as_ref().map(|s| s.dir.as_path()),
                    None,
                )?;
                self.baseline = Some(next);
                self.dirty = false;
                self.read_only = false;
                self.undo.clear_top_pending_table_space();
                self.undo.mark_saved();
                Ok(())
            }
        }
    }
}

fn read_baseline_for_force(path: &Path) -> io::Result<Option<DiskVersion>> {
    match read_file_nofollow_bounded(path) {
        Ok(bytes) => Ok(Some(DiskVersion::new(bytes))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub(crate) fn compute_read_only(path: Option<&Path>) -> bool {
    let Some(path) = path else {
        return false;
    };
    match fs::symlink_metadata(path) {
        Ok(_) => !hortus_vault::note::writable(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => path
            .parent()
            .is_some_and(|parent| !hortus_vault::note::writable_directory(parent)),
        Err(_) => true,
    }
}
