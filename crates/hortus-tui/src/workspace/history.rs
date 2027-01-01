// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Session snapshots, change review, dirty-buffer-safe restore, and vault-isolated rollback temps.

use crate::doc::session::DocSession;
use crate::i18n::{Key, format_restored_file, tr};
use crate::workspace::{BufferTab, TabKind, Workspace};
use hortus_config::Store;
use hortus_history::HistoryStore;
use hortus_history::review::{ChangeKind, ReviewEntry};
use hortus_history::rollback::RollbackExpectation;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;

const MAX_DIFF_PREVIEW_LINES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffPreviewKind {
    Added,
    Removed,
}

#[derive(Clone, Debug)]
pub struct DiffPreviewLine {
    pub kind: DiffPreviewKind,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ChangeItem {
    pub entry: ReviewEntry,
    pub add_count: usize,
    pub del_count: usize,
    pub preview_lines: Vec<DiffPreviewLine>,
}

pub(crate) fn compute_changes(
    store: &HistoryStore,
    session_id: &str,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<ChangeItem>, String> {
    let summary = store
        .review(session_id, cancel)
        .map_err(|e| e.to_string())?;
    let mut items = Vec::with_capacity(summary.entries.len());
    for entry in summary.entries {
        if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire)) {
            return Err("history.cancelled".into());
        }
        let (mut add_count, mut del_count, mut preview_lines) = (0usize, 0usize, Vec::new());
        let path = entry.new_path.as_deref().unwrap_or(&entry.id);
        let old_path = (entry.change == ChangeKind::Renamed)
            .then_some(entry.old_path.as_deref())
            .flatten();
        if let Ok(detail) = store.review_entry(session_id, path, old_path, cancel) {
            for hunk in &detail.hunks {
                for line in &hunk.lines {
                    match line.kind.as_str() {
                        "added" => {
                            add_count += 1;
                            if preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
                                preview_lines.push(DiffPreviewLine {
                                    kind: DiffPreviewKind::Added,
                                    text: format!("+ {}", line.text),
                                });
                            }
                        }
                        "removed" => {
                            del_count += 1;
                            if preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
                                preview_lines.push(DiffPreviewLine {
                                    kind: DiffPreviewKind::Removed,
                                    text: format!("- {}", line.text),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        items.push(ChangeItem {
            entry,
            add_count,
            del_count,
            preview_lines,
        });
    }
    Ok(items)
}

pub(crate) fn restore_io_error_key(err: &io::Error) -> Key {
    match err.to_string().as_str() {
        "note.staging_unavailable" => Key::StatusStagingUnavailable,
        "note.not_writable" => Key::StatusFileReadOnly,
        "note.directory_not_writable" => Key::StatusDirReadOnly,
        "note.symlink" | "vault.symlink_unsupported" => Key::StatusOpenSymlink,
        "vault.file_too_large" => Key::StatusFileTooLarge,
        _ if err.kind() == io::ErrorKind::PermissionDenied => Key::StatusPermissionDenied,
        _ => Key::StatusRestoreFailed,
    }
}

impl Workspace {
    pub fn refresh_changes(&mut self) {
        self.cancel_pending_review(false);
        self.changes.clear();
        self.history_coord.changes_dirty = false;
        let (Some(store), Some(session_id)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
        ) else {
            return;
        };
        let Ok(items) = compute_changes(store, session_id, None) else {
            return;
        };
        self.changes = items;
        if self.right_tab == crate::workspace::RightTab::Changes {
            crate::ui::SelectableList::clamp(&mut self.right_selected, self.changes.len());
        }
    }

    /// Restores a reviewed change from the session snapshot.
    ///
    /// Protects unsaved in-memory edits with a `(tab_id, revision)` confirmation step,
    /// refuses rollback when no outside-vault temp directory is available (`S2`),
    /// and preserves the non-empty `self.tabs` invariant even if opening a replacement fails.
    pub fn restore_change(&mut self, index: usize) -> bool {
        let Some(item) = self.changes.get(index).cloned() else {
            return false;
        };
        let (Some(store), Some(session_id), Some(root)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
            self.folder_root().map(Path::to_path_buf),
        ) else {
            self.toast = Some(tr(self.lang, Key::StatusSnapshotUnavailable).to_owned());
            return false;
        };

        let rel_after = item.entry.new_path.as_deref().unwrap_or(&item.entry.id);
        let rel_before = item.entry.old_path.as_deref();
        let dirty_affected: Vec<(u64, u64)> = self
            .tabs
            .iter()
            .filter(|tab| {
                tab.session.dirty
                    && matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == rel_after || rel_before == Some(rel_path.as_str()))
            })
            .map(|tab| (tab.id, tab.session.doc.revision()))
            .collect();
        if !dirty_affected.is_empty()
            && self.pending_restore_confirm.as_ref() != Some(&(index, dirty_affected.clone()))
        {
            self.pending_restore_confirm = Some((index, dirty_affected));
            self.toast = Some(tr(self.lang, Key::StatusRestoreDirtyPrompt).to_owned());
            return false;
        }
        self.pending_restore_confirm = None;

        // Use controlled `.hortus-tmp-save` fallback only when no outside-vault same-volume
        // directory is writable, and remove it immediately when the guard drops.
        let Some(temp_holder) = make_rollback_staging(&root, self.cache_dir.as_deref()) else {
            self.toast = Some(tr(self.lang, Key::StatusStagingUnavailable).to_owned());
            return false;
        };
        let expectation = RollbackExpectation {
            path: item.entry.id.clone(),
            old_path: item.entry.old_path.clone(),
            new_path: item.entry.new_path.clone(),
            change: item.entry.change,
            expected_before: item.entry.before_digest.clone(),
            expected_after: item.entry.after_digest.clone(),
        };
        let rollback_res = store.rollback_entry(session_id, &expectation, &temp_holder.dir, None);
        drop(temp_holder);
        match rollback_res {
            Ok(()) => {
                let reloaded =
                    self.sync_after_restore(&root, rel_after, rel_before, item.entry.change);
                self.leave_vim_insert_and_seal_undo();
                self.history_coord.changes_dirty = true;
                self.refresh_changes_async();
                self.rebuild_quick_open_entries();
                self.toast = Some(if reloaded {
                    format_restored_file(self.lang, &item.entry.id)
                } else {
                    tr(self.lang, Key::StatusReloadFailed).to_owned()
                });
                true
            }
            Err(err) => {
                self.toast = Some(tr(self.lang, restore_io_error_key(&err)).to_owned());
                false
            }
        }
    }

    fn sync_after_restore(
        &mut self,
        _root: &Path,
        rel_after: &str,
        rel_before: Option<&str>,
        change: ChangeKind,
    ) -> bool {
        let Some(scanned_root) = self.rescan_folder_after_disk_change() else {
            return false;
        };
        let root_id = self.folder_root_id();

        let mut reload_failed = false;
        if change == ChangeKind::Added {
            let mut surviving = 0usize;
            for tab in &self.tabs {
                let removed =
                    matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == rel_after);
                if !removed {
                    surviving += 1;
                }
            }
            // Prepare replacement before mutating tabs so `self.tabs` is never empty.
            let replacement = if surviving == 0 {
                let mode = self.default_note_mode();
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                let tab = if let Some(first) = self.folder_files().first().cloned() {
                    match DocSession::open_folder_file_with_identity(
                        &scanned_root,
                        root_id,
                        &first,
                        mode,
                    ) {
                        Ok(session) => BufferTab {
                            id,
                            kind: TabKind::VaultNote {
                                rel_path: first.clone(),
                            },
                            display_name: first,
                            session,
                        },
                        Err(_) => {
                            reload_failed = true;
                            BufferTab {
                                id,
                                kind: TabKind::VaultNote {
                                    rel_path: String::new(),
                                },
                                display_name: String::new(),
                                session: DocSession::empty_folder_with_identity(
                                    scanned_root.clone(),
                                    root_id,
                                    mode,
                                ),
                            }
                        }
                    }
                } else {
                    BufferTab {
                        id,
                        kind: TabKind::VaultNote {
                            rel_path: String::new(),
                        },
                        display_name: String::new(),
                        session: DocSession::empty_folder_with_identity(
                            scanned_root.clone(),
                            root_id,
                            mode,
                        ),
                    }
                };
                Some(tab)
            } else {
                None
            };

            for idx in (0..self.tabs.len()).rev() {
                let matches = matches!(
                    &self.tabs[idx].kind,
                    TabKind::VaultNote { rel_path } if rel_path == rel_after
                );
                if matches {
                    self.tabs.remove(idx);
                    if idx < self.active_tab {
                        self.active_tab -= 1;
                    }
                }
            }
            if let Some(tab) = replacement {
                self.tabs.push(tab);
                self.active_tab = 0;
                self.pending_close_tab = None;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        }

        if change == ChangeKind::Renamed
            && let Some(old_path) = rel_before
            && old_path != rel_after
        {
            if let Some(old_idx) = self.tabs.iter().position(
                |tab| matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == old_path),
            ) {
                let active_was_after = self.tabs.get(self.active_tab).is_some_and(|tab| {
                    matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == rel_after)
                });
                let mut surviving_old = old_idx;
                for idx in (0..self.tabs.len()).rev() {
                    let is_after = matches!(
                        &self.tabs[idx].kind,
                        TabKind::VaultNote { rel_path } if rel_path == rel_after
                    );
                    if is_after {
                        self.tabs.remove(idx);
                        if idx < surviving_old {
                            surviving_old -= 1;
                        }
                        if idx < self.active_tab {
                            self.active_tab -= 1;
                        }
                    }
                }
                self.active_tab = if active_was_after {
                    surviving_old
                } else {
                    self.active_tab.min(self.tabs.len().saturating_sub(1))
                };
                self.pending_close_tab = None;
            } else {
                for tab in &mut self.tabs {
                    if matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == rel_after)
                    {
                        tab.kind = TabKind::VaultNote {
                            rel_path: old_path.to_owned(),
                        };
                        tab.display_name = old_path.to_owned();
                        if let Some(id) = root_id {
                            tab.session.retarget_folder_file_with_identity(
                                scanned_root.clone(),
                                id,
                                old_path,
                            );
                        } else {
                            tab.session
                                .retarget_folder_file(scanned_root.clone(), old_path);
                        }
                    }
                }
            }
        }

        for tab in &mut self.tabs {
            let TabKind::VaultNote { rel_path } = &tab.kind else {
                continue;
            };
            let rel_path = rel_path.clone();
            if rel_path.is_empty() {
                continue;
            }
            let should_reload = match change {
                ChangeKind::Added => false,
                ChangeKind::Renamed => rel_path == rel_before.unwrap_or(rel_after),
                _ => rel_path == rel_after || rel_before == Some(rel_path.as_str()),
            };
            if let Some(id) = root_id {
                tab.session
                    .retarget_folder_file_with_identity(scanned_root.clone(), id, &rel_path);
            } else {
                tab.session
                    .retarget_folder_file(scanned_root.clone(), &rel_path);
            }
            if should_reload && tab.session.reload_from_disk().is_err() {
                reload_failed = true;
            }
        }
        !reload_failed
    }
}

pub(crate) fn init_history_store_lazy(
    vault_root: &Path,
    data_dir: Option<&Path>,
    config_store: Option<&Store>,
) -> (Option<HistoryStore>, Option<Key>) {
    let Some(data_dir) = data_dir else {
        return (None, Some(Key::StatusSnapshotUnavailable));
    };
    if crate::doc::staging::path_inside_vault(data_dir, vault_root)
        || crate::doc::staging::state_subpath_overlaps_vault(
            &data_dir.join("agent-sessions"),
            vault_root,
        )
    {
        return (None, Some(Key::StatusHistorySkippedVault));
    }
    if let Some(store) = config_store
        && store.validate_vault(vault_root).is_err()
    {
        return (None, Some(Key::StatusHistorySkippedVault));
    }
    (Some(HistoryStore::new(data_dir.to_path_buf())), None)
}

pub(crate) fn init_history_session(
    vault_root: &Path,
    data_dir: Option<&Path>,
    config_store: Option<&Store>,
    create_new: bool,
) -> (Option<HistoryStore>, Option<String>, Option<Key>, bool) {
    let Some(data_dir) = data_dir else {
        return (None, None, Some(Key::StatusSnapshotUnavailable), false);
    };
    if crate::doc::staging::path_inside_vault(data_dir, vault_root)
        || crate::doc::staging::state_subpath_overlaps_vault(
            &data_dir.join("agent-sessions"),
            vault_root,
        )
    {
        return (None, None, Some(Key::StatusHistorySkippedVault), false);
    }
    if let Some(store) = config_store
        && store.validate_vault(vault_root).is_err()
    {
        return (None, None, Some(Key::StatusHistorySkippedVault), false);
    }
    let hs = HistoryStore::new(data_dir.to_path_buf());
    let Ok(canonical_vault) = fs::canonicalize(vault_root) else {
        return (Some(hs), None, Some(Key::StatusSnapshotUnavailable), false);
    };
    if create_new {
        match hs.begin(&canonical_vault, None) {
            Ok(rec) => (Some(hs), Some(rec.id), None, true),
            Err(_) => (Some(hs), None, Some(Key::StatusSnapshotUnavailable), false),
        }
    } else {
        let vault_str = canonical_vault.to_string_lossy().into_owned();
        let existing = hs
            .list(Some(&vault_str))
            .ok()
            .and_then(|records| {
                records
                    .into_iter()
                    .filter(|r| r.state.usable())
                    .max_by_key(|r| r.created_at_ms)
            })
            .map(|r| r.id);
        (Some(hs), existing, None, false)
    }
}

pub(crate) fn make_rollback_staging(
    vault_root: &Path,
    cache_dir: Option<&Path>,
) -> Option<crate::doc::staging::StagingGuard> {
    crate::doc::staging::choose_same_volume_temp(
        vault_root,
        Some(vault_root),
        cache_dir,
        "hortus-tui-rb-",
    )
}

pub fn make_rollback_temp(
    vault_root: &Path,
    cache_dir: Option<&Path>,
) -> Option<tempfile::TempDir> {
    crate::doc::staging::choose_same_volume_temp_outside_only(
        vault_root,
        Some(vault_root),
        cache_dir,
        "hortus-tui-rb-",
    )
    .map(crate::doc::staging::StagingGuard::into_tempdir)
}
