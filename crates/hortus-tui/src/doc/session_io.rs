// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Atomic save and force-save routines for `DocSession`.

use crate::doc::SaveError;
use crate::doc::SessionScope;
use crate::doc::session::DocSession;
use crate::doc::staging::{choose_same_volume_staging, read_file_nofollow_bounded};
use hortus_vault::note::{DiskVersion, atomic_replace, atomic_replace_standalone};
use std::io;
use std::path::Path;

impl DocSession {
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
            SessionScope::Folder { root } => {
                if self.display_name.is_empty() {
                    return Ok(());
                }
                let path = hortus_vault::note::note_path(&root, &self.display_name)
                    .map_err(SaveError::Io)?;
                self.open_path = Some(path.clone());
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
            SessionScope::Standalone { .. } => {
                let Some(path) = self.open_path.clone() else {
                    return Ok(());
                };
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
