// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Atomic save, force-save, and vault-identity-checked open helpers for `DocSession`.

use crate::doc::session::{DocSession, FolderSessionInit};
use crate::doc::staging::{
    DirIdentity, choose_same_volume_staging, read_document, read_file_nofollow_bounded,
    verify_folder_note_path,
};
use crate::doc::{Mode, SaveError, SessionScope};
use hortus_document::code_syntax::label_for_extension;
use hortus_document::{Document, DocumentKind};
use hortus_vault::note::{DiskVersion, Format, atomic_replace, atomic_replace_standalone};
use hortus_vault::{FileKind, PLAIN_TEXT_MAX_BYTES, file_kind};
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

impl DocSession {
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
