// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Non-blocking runtime filesystem watchers for folder and standalone scopes.

use crate::doc::staging::{
    read_file_nofollow_bounded, read_file_nofollow_bounded_limit, verify_folder_note_path,
    verify_vault_root,
};
use crate::i18n::{Key, tr};
use crate::ui::SelectableList;
use crate::workspace::index::{open_error_key, sort_folder_files, upsert_indexes};
use crate::workspace::{BufferTab, LeftTab, RightTab, TabKind, Workspace, WorkspaceScope};
use hortus_vault::note::{DiskVersion, Format};
use hortus_vault::{Batch, PLAIN_TEXT_SEARCH_MAX_BYTES, StandaloneFileWatcher, Vault, file_kind};
use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

pub(crate) struct FolderWatcher {
    vault: Arc<Vault>,
    rx: mpsc::Receiver<Batch>,
    worker: Option<JoinHandle<()>>,
}

impl FolderWatcher {
    pub(crate) fn spawn(vault: Vault) -> io::Result<Self> {
        let vault = Arc::new(vault);
        let worker_vault = Arc::clone(&vault);
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("hortus-tui-vault-watch".into())
            .spawn(move || {
                loop {
                    let batches = worker_vault.wait_for_batches();
                    if batches.is_empty() {
                        break;
                    }
                    for batch in batches {
                        if tx.send(batch).is_err() {
                            return;
                        }
                    }
                }
            })?;
        Ok(Self {
            vault,
            rx,
            worker: Some(worker),
        })
    }

    pub(crate) fn drain_batches(&self) -> Vec<Batch> {
        self.rx.try_iter().collect()
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.vault.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(crate) struct StandaloneWatcher {
    watcher: Arc<StandaloneFileWatcher>,
    rx: mpsc::Receiver<()>,
    worker: Option<JoinHandle<()>>,
}

impl StandaloneWatcher {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let watcher = Arc::new(StandaloneFileWatcher::open(path)?);
        let worker_watcher = Arc::clone(&watcher);
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("hortus-tui-solo-watch".into())
            .spawn(move || {
                while worker_watcher.wait_for_change() {
                    if tx.send(()).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            watcher,
            rx,
            worker: Some(worker),
        })
    }

    pub(crate) fn drain_changed(&self) -> bool {
        let mut changed = false;
        while self.rx.try_recv().is_ok() {
            changed = true;
        }
        changed
    }
}

impl Drop for StandaloneWatcher {
    fn drop(&mut self) {
        self.watcher.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Workspace {
    pub(crate) fn attach_standalone_watcher_if_exists(&mut self) {
        if self.standalone_watcher.is_some() {
            return;
        }
        let path = match &self.scope {
            WorkspaceScope::Standalone { canonical_path, .. } => canonical_path.clone(),
            WorkspaceScope::Folder { .. } => return,
        };
        if path.exists() {
            self.standalone_watcher = StandaloneWatcher::open(&path).ok();
        }
    }

    /// Consumes non-blocking external filesystem change batches and refreshes workspace state.
    pub fn poll_fs_events(&mut self) -> bool {
        match &self.scope {
            WorkspaceScope::Folder { .. } => self.poll_folder_fs_events(),
            WorkspaceScope::Standalone { .. } => self.poll_standalone_fs_events(),
        }
    }

    fn poll_folder_fs_events(&mut self) -> bool {
        let batches = match self.folder_watcher.as_ref() {
            Some(w) => w.drain_batches(),
            None => return false,
        };
        if batches.is_empty() {
            return false;
        }
        let (root, root_id) = match &self.scope {
            WorkspaceScope::Folder { root, root_id, .. } => (root.clone(), *root_id),
            WorkspaceScope::Standalone { .. } => return false,
        };
        let mut removed_raw = BTreeSet::new();
        let mut upserted_paths = BTreeSet::new();
        let mut upserted_dirs = BTreeSet::new();
        for batch in batches {
            for rel in batch.removed {
                removed_raw.insert(rel);
            }
            for entry in batch.upserted {
                if entry.directory {
                    if !entry.path.is_empty() {
                        upserted_dirs.insert(entry.path);
                    }
                } else if file_kind(&entry.path).is_some() {
                    upserted_paths.insert(entry.path);
                }
            }
        }
        if removed_raw.is_empty() && upserted_paths.is_empty() && upserted_dirs.is_empty() {
            return false;
        }
        for rel in &upserted_paths {
            removed_raw.remove(rel);
        }
        for rel in &upserted_dirs {
            removed_raw.remove(rel);
        }

        let Ok(verified_id) = verify_vault_root(&root, Some(root_id)) else {
            return false;
        };
        let mut files_changed = false;
        let mut index_changed = false;
        let mut ui_changed = false;
        let mut toast_override: Option<String> = None;

        // Expand removed directories to all known files beneath them.
        let mut removed_files = BTreeSet::new();
        if let WorkspaceScope::Folder { files, .. } = &mut self.scope {
            let before_len = files.len();
            files.retain(|f| {
                let hit = removed_raw
                    .iter()
                    .any(|rem| f == rem || f.starts_with(&format!("{rem}/")));
                if hit {
                    removed_files.insert(f.clone());
                }
                !hit
            });
            if files.len() != before_len {
                files_changed = true;
            }
        }
        let dirs_before = self.folder_dirs.len();
        self.folder_dirs.retain(|d| {
            !removed_raw
                .iter()
                .any(|rem| d == rem || d.starts_with(&format!("{rem}/")))
        });
        if self.folder_dirs.len() != dirs_before {
            files_changed = true;
        }
        for rel in &upserted_dirs {
            if !self.folder_dirs.iter().any(|d| d == rel) {
                self.folder_dirs.push(rel.clone());
                files_changed = true;
            }
        }
        if !upserted_dirs.is_empty() {
            crate::workspace::file_tree::sort_folder_dirs(&mut self.folder_dirs);
        }
        for rem in &removed_raw {
            removed_files.insert(rem.clone());
        }

        if !removed_files.is_empty() {
            self.pending_index_files
                .retain(|p| !removed_files.contains(p));
            for rel in &removed_files {
                self.search_index.remove(rel);
                self.knowledge_index.remove(rel);
                index_changed = true;
            }
            let active_idx = self.active_tab;
            let mut to_close = Vec::new();
            for (idx, tab) in self.tabs.iter_mut().enumerate() {
                let TabKind::VaultNote { rel_path } = &tab.kind else {
                    continue;
                };
                if rel_path.is_empty() || !removed_files.contains(rel_path) {
                    continue;
                }
                if tab.session.dirty {
                    tab.session.baseline = None;
                    toast_override =
                        Some(tr(self.lang, Key::StatusExternalDeletedDirty).to_owned());
                    ui_changed = true;
                } else {
                    to_close.push(idx);
                }
            }
            if !to_close.is_empty() {
                let active_closed = to_close.contains(&active_idx);
                for idx in to_close.into_iter().rev() {
                    self.tabs.remove(idx);
                    if idx < self.active_tab {
                        self.active_tab -= 1;
                    }
                }
                if self.tabs.is_empty() {
                    let id = self.next_tab_id;
                    self.next_tab_id += 1;
                    let mode = self.default_note_mode();
                    let mut replacement = None;
                    for candidate in self.folder_files() {
                        if removed_files.contains(candidate) {
                            continue;
                        }
                        if let Ok(session) =
                            crate::doc::session::DocSession::open_folder_file_with_identity(
                                &root,
                                Some(verified_id),
                                candidate,
                                mode,
                            )
                        {
                            replacement = Some(BufferTab {
                                id,
                                kind: TabKind::VaultNote {
                                    rel_path: candidate.clone(),
                                },
                                display_name: candidate.clone(),
                                session,
                            });
                            break;
                        }
                    }
                    self.tabs.push(replacement.unwrap_or_else(|| BufferTab {
                        id,
                        kind: TabKind::VaultNote {
                            rel_path: String::new(),
                        },
                        display_name: String::new(),
                        session: crate::doc::session::DocSession::empty_folder_with_identity(
                            root.clone(),
                            Some(verified_id),
                            mode,
                        ),
                    }));
                    self.active_tab = 0;
                } else if self.active_tab >= self.tabs.len() {
                    self.active_tab = self.tabs.len() - 1;
                }
                if active_closed {
                    self.leave_vim_insert_and_seal_undo();
                }
                self.pending_close_tab = None;
                self.pending_force_save = None;
                self.clamp_right_selected();
                toast_override = Some(tr(self.lang, Key::StatusExternalDeleted).to_owned());
                ui_changed = true;
            }
        }

        if !upserted_paths.is_empty() {
            let mut added_any = false;
            if let WorkspaceScope::Folder { files, .. } = &mut self.scope {
                for rel in &upserted_paths {
                    if !files.iter().any(|f| f == rel) {
                        files.push(rel.clone());
                        added_any = true;
                    }
                }
                if added_any {
                    sort_folder_files(files);
                    files_changed = true;
                }
            }
            for rel in &upserted_paths {
                self.pending_index_files.retain(|p| p != rel);
                let Ok(full) = verify_folder_note_path(&root, Some(verified_id), rel) else {
                    continue;
                };
                if let Ok(bytes) =
                    read_file_nofollow_bounded_limit(&full, PLAIN_TEXT_SEARCH_MAX_BYTES)
                {
                    let (_, text, _) = Format::decode(&bytes);
                    upsert_indexes(
                        &mut self.search_index,
                        &mut self.knowledge_index,
                        rel,
                        &text,
                    );
                    index_changed = true;
                }
                for (idx, tab) in self.tabs.iter_mut().enumerate() {
                    if !matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == rel) {
                        continue;
                    }
                    match read_file_nofollow_bounded(&full) {
                        Ok(bytes) => {
                            let disk = DiskVersion::new(bytes);
                            let differs = tab
                                .session
                                .baseline
                                .as_ref()
                                .is_none_or(|b| !b.matches(&disk));
                            if differs {
                                if tab.session.dirty {
                                    toast_override = Some(
                                        tr(self.lang, Key::AgentStatusDiskUpdatedDirty).to_owned(),
                                    );
                                    ui_changed = true;
                                } else if tab.session.reload_from_disk().is_ok() {
                                    if idx == self.active_tab {
                                        self.pending_force_save = None;
                                    }
                                    ui_changed = true;
                                }
                            }
                        }
                        Err(err) => {
                            if tab.session.dirty {
                                tab.session.baseline = None;
                            }
                            toast_override = Some(tr(self.lang, open_error_key(&err)).to_owned());
                            ui_changed = true;
                        }
                    }
                }
            }
        }

        if index_changed && !self.search_query.as_str().trim().is_empty() {
            self.update_search_hits();
        }
        if files_changed || index_changed {
            let left_len = match self.left_tab {
                LeftTab::Files => self.filtered_files().len(),
                LeftTab::Search => self.search_hits.len(),
                LeftTab::Tags => self.tags().len(),
            };
            SelectableList::clamp(&mut self.left_selected, left_len);
            if self.quick_open.open {
                self.rebuild_quick_open_entries();
            }
            if self.history_session_id.is_some() {
                self.history_coord.changes_dirty = true;
                if self.right_tab == RightTab::Changes {
                    self.refresh_changes_async();
                }
            }
            ui_changed = true;
        }
        if let Some(msg) = toast_override {
            self.toast = Some(msg);
        }
        ui_changed
    }

    fn poll_standalone_fs_events(&mut self) -> bool {
        let changed = match self.standalone_watcher.as_ref() {
            Some(w) => w.drain_changed(),
            None => return false,
        };
        if !changed {
            return false;
        }
        let Some(path) = self.active_session().open_path.clone() else {
            return false;
        };
        match read_file_nofollow_bounded(&path) {
            Ok(bytes) => {
                let disk = DiskVersion::new(bytes);
                let differs = self
                    .active_session()
                    .baseline
                    .as_ref()
                    .is_none_or(|b| !b.matches(&disk));
                if !differs {
                    return false;
                }
                if self.active_session().dirty {
                    self.toast = Some(tr(self.lang, Key::AgentStatusDiskUpdatedDirty).to_owned());
                    true
                } else {
                    match self.active_session_mut().reload_from_disk() {
                        Ok(()) => {
                            self.pending_force_save = None;
                            true
                        }
                        Err(err) => {
                            self.toast = Some(tr(self.lang, open_error_key(&err)).to_owned());
                            true
                        }
                    }
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let dirty = self.active_session().dirty;
                self.active_session_mut().baseline = None;
                self.toast = Some(
                    tr(
                        self.lang,
                        if dirty {
                            Key::StatusExternalDeletedDirty
                        } else {
                            Key::StatusExternalDeleted
                        },
                    )
                    .to_owned(),
                );
                true
            }
            Err(err) => {
                self.toast = Some(tr(self.lang, open_error_key(&err)).to_owned());
                true
            }
        }
    }
}
