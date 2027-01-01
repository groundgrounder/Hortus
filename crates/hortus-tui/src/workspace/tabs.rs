// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Tab lifecycle, standalone-to-folder upgrade, saving, external config/theme tabs, and reload.

use crate::doc::session::DocSession;
use crate::doc::{Mode, SaveError, SourcePos};
use crate::i18n::{Key, format_theme_warning, tr};
use crate::theme::resolve_theme_from_config;
use crate::workspace::history::{init_history_session, init_history_store_lazy};
use crate::workspace::index::{
    open_error_key, scan_folder_and_index_with_watcher, sort_folder_files, upsert_indexes,
};
use crate::workspace::startup::{is_forbidden_folder_root, record_last_opened_folder};
use crate::workspace::{
    BufferTab, FocusPane, LeftTab, RightTab, TabKind, Workspace, WorkspaceScope,
};
use hortus_config::TuiConfigPatch;
use std::fs;
use std::io;
use std::path::Path;

impl Workspace {
    pub fn open_note_tab(&mut self, rel_path: &str, target_line: Option<usize>) -> io::Result<()> {
        let (Some(root), root_id) = (
            self.folder_root().map(Path::to_path_buf),
            self.folder_root_id(),
        ) else {
            return Ok(());
        };
        self.leave_vim_insert_and_seal_undo();
        if let Some(pos) = self.tabs.iter().position(
            |t| matches!(&t.kind, TabKind::VaultNote { rel_path: existing } if existing == rel_path),
        ) {
            self.active_tab = pos;
        } else {
            let mode = self.default_note_mode();
            let session = DocSession::open_folder_file_with_identity(&root, root_id, rel_path, mode)?;
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(BufferTab {
                id,
                kind: TabKind::VaultNote {
                    rel_path: rel_path.to_owned(),
                },
                display_name: rel_path.to_owned(),
                session,
            });
            self.active_tab = self.tabs.len() - 1;
        }
        if let Some(line) = target_line {
            let session = self.active_session_mut();
            session.jump_to_pos(SourcePos { line, byte_col: 0 }, true);
        }
        self.pending_close_tab = None;
        self.pending_force_save = None;
        self.clamp_right_selected();
        self.focus = FocusPane::Center;
        self.narrow_overlay_pane = None;
        Ok(())
    }

    pub fn switch_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.leave_vim_insert_and_seal_undo();
            self.active_tab = idx;
            self.pending_close_tab = None;
            self.pending_force_save = None;
            self.clamp_right_selected();
            self.focus = FocusPane::Center;
            self.narrow_overlay_pane = None;
        }
    }

    pub fn close_active_tab(&mut self) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let idx = self.active_tab;
        let tab_snap = (self.tabs[idx].id, self.tabs[idx].session.doc.revision());
        if self.tabs[idx].session.dirty && self.pending_close_tab != Some(tab_snap) {
            self.pending_close_tab = Some(tab_snap);
            let prompt_key = if self.keymap == crate::workspace::Keymap::Vim {
                Key::StatusCloseDirtyPromptVim
            } else {
                Key::StatusCloseDirtyPrompt
            };
            self.toast = Some(tr(self.lang, prompt_key).to_owned());
            return false;
        }
        self.leave_vim_insert_and_seal_undo();
        self.tabs.remove(idx);
        self.pending_close_tab = None;
        self.pending_force_save = None;
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.clamp_right_selected();
        self.toast = None;
        true
    }

    pub fn upgrade_standalone_to_folder(&mut self) -> io::Result<bool> {
        let canonical = match &self.scope {
            WorkspaceScope::Standalone { canonical_path, .. } => canonical_path.clone(),
            WorkspaceScope::Folder { .. } => return Ok(false),
        };
        let Some(standalone_idx) = self.tabs.iter().position(|t| {
            matches!(&t.kind, TabKind::StandaloneFile { path } if path == &canonical)
                && matches!(
                    &t.session.scope,
                    crate::doc::SessionScope::Standalone { canonical_path, .. }
                        if canonical_path == &canonical
                )
                && t.session.open_path.as_deref() == Some(canonical.as_path())
        }) else {
            return Ok(false);
        };
        let Some(parent) = canonical.parent() else {
            return Ok(false);
        };
        let canonical_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if is_forbidden_folder_root(&canonical_parent) {
            self.toast = Some(tr(self.lang, Key::StatusUpgradeForbiddenRoot).to_owned());
            return Err(io::Error::other("vault.forbidden_root"));
        }
        if canonical
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
        {
            self.toast = Some(tr(self.lang, Key::StatusUpgradeHiddenFile).to_owned());
            return Err(io::Error::other("note.hidden_file"));
        }
        let (scan, watcher) = scan_folder_and_index_with_watcher(&canonical_parent, None)?;
        let (root, root_id, files, dirs, search_index, knowledge_index, pending_index_files) = (
            scan.root,
            scan.root_id,
            scan.files,
            scan.dirs,
            scan.search_index,
            scan.knowledge_index,
            scan.pending_index_files,
        );
        let rel = canonical
            .strip_prefix(&root)
            .ok()
            .map(|p| {
                #[cfg(windows)]
                {
                    p.to_string_lossy().replace('\\', "/")
                }
                #[cfg(not(windows))]
                {
                    p.to_string_lossy().into_owned()
                }
            })
            .or_else(|| {
                canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        let rebuilt = crate::doc::staging::verify_folder_note_path(&root, Some(root_id), &rel)?;
        match fs::symlink_metadata(&canonical) {
            Ok(orig_meta) => {
                let rebuilt_canon = fs::canonicalize(&rebuilt)?;
                if rebuilt_canon != canonical {
                    return Err(io::Error::other("note.path_mismatch"));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    let rebuilt_meta = fs::symlink_metadata(&rebuilt_canon)?;
                    if orig_meta.file_type().is_symlink()
                        || rebuilt_meta.file_type().is_symlink()
                        || orig_meta.dev() != rebuilt_meta.dev()
                        || orig_meta.ino() != rebuilt_meta.ino()
                    {
                        return Err(io::Error::other("note.identity_mismatch"));
                    }
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // Allow upgrading an unsaved brand-new standalone note; first Ctrl+S publishes it.
                if rebuilt != canonical {
                    return Err(io::Error::other("note.path_mismatch"));
                }
                match fs::symlink_metadata(&rebuilt) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Ok(meta) if meta.file_type().is_symlink() => {
                        return Err(io::Error::other("note.symlink"));
                    }
                    Ok(_) => return Err(io::Error::other("note.identity_mismatch")),
                    Err(e) => return Err(e),
                }
            }
            Err(err) => return Err(err),
        }
        self.leave_vim_insert_and_seal_undo();

        let current_text = self.tabs[standalone_idx].session.text();
        let keymap = self.keymap;
        let tab = &mut self.tabs[standalone_idx];
        tab.session
            .upgrade_to_folder_with_identity(root.clone(), root_id, rel.clone());
        tab.session.mode = crate::workspace::normalize_mode_for_keymap(tab.session.mode, keymap);
        tab.kind = TabKind::VaultNote {
            rel_path: rel.clone(),
        };
        tab.display_name = rel.clone();

        let (config_inside, data_inside, cache_inside) =
            crate::doc::staging::check_state_dirs_against_vault(
                self.config_dir.as_deref(),
                self.data_dir.as_deref(),
                self.cache_dir.as_deref(),
                &root,
            );
        if config_inside {
            self.config_vault_isolated = true;
            self.config_store = None;
        }
        if data_inside {
            self.data_dir = None;
            self.secret_store = std::sync::Arc::new(hortus_config::InMemoryApiSecretStore::new());
            self.models_store = std::sync::Arc::new(hortus_config::InMemoryApiModelsStore::new());
        }
        if cache_inside {
            self.cache_dir = None;
        }
        let (hs, sid, note, created_by_self) = if data_inside {
            (None, None, Some(Key::StatusHistorySkippedVault), false)
        } else if self.create_history_snapshot {
            let (hs, note) = init_history_store_lazy(
                &root,
                self.data_dir.as_deref(),
                self.config_store.as_ref(),
            );
            (hs, None, note, false)
        } else {
            init_history_session(
                &root,
                self.data_dir.as_deref(),
                self.config_store.as_ref(),
                false,
            )
        };
        if !cache_inside {
            record_last_opened_folder(self.cache_dir.as_deref(), &root);
        }
        self.standalone_watcher = None;
        self.folder_watcher = watcher;
        self.scope = WorkspaceScope::Folder {
            root,
            root_id,
            files,
        };
        self.folder_dirs = dirs;
        self.collapsed_dirs.clear();
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;
        self.pending_index_files = pending_index_files;
        upsert_indexes(
            &mut self.search_index,
            &mut self.knowledge_index,
            &rel,
            &current_text,
        );
        self.history_store = hs;
        self.history_session_id = sid;
        self.history_note = note;
        self.history_session_created_by_self = created_by_self;
        self.history_turn_started = false;
        self.history_coord.snapshot = crate::workspace::SnapshotState::Idle;
        self.history_coord.changes_dirty = self.history_session_id.is_some();
        self.history_coord.cli_attached = false;
        self.agent.preconnect_failed_fp = None;
        self.changes.clear();
        self.left_tab = LeftTab::Files;
        self.right_tab = RightTab::Outline;
        self.focus = FocusPane::Center;
        if self.create_history_snapshot {
            self.spawn_history_recover_once();
        }
        self.rebuild_quick_open_entries();
        self.maybe_preconnect_agent();
        self.toast = Some(tr(self.lang, Key::StatusUpgradedFolder).to_owned());
        Ok(true)
    }

    pub fn save_active_tab(&mut self) -> Result<(), SaveError> {
        self.save_active_tab_inner(false)
    }

    pub fn save_active_tab_force(&mut self) -> Result<(), SaveError> {
        self.save_active_tab_inner(true)
    }

    pub(crate) fn state_tab_blocked_by_vault(&self, kind: &TabKind, open_path: &Path) -> bool {
        let tab_path = match kind {
            TabKind::ConfigToml { path } | TabKind::CustomThemeToml { path, .. } => path.as_path(),
            _ => return false,
        };
        let Some(root) = self.folder_root() else {
            return false;
        };
        if self.config_vault_isolated {
            return true;
        }
        let mut blocked = crate::doc::staging::path_inside_vault(tab_path, root)
            || crate::doc::staging::path_inside_vault(open_path, root);
        if let Some(dir) = self.config_dir.as_deref() {
            blocked = blocked
                || crate::doc::staging::path_inside_vault(dir, root)
                || match kind {
                    TabKind::ConfigToml { .. } => {
                        crate::doc::staging::path_inside_vault(&dir.join("config.toml"), root)
                    }
                    TabKind::CustomThemeToml { stem, .. } => {
                        crate::doc::staging::path_inside_vault(&dir.join("themes"), root)
                            || crate::doc::staging::path_inside_vault(
                                &dir.join("themes").join(format!("{stem}.toml")),
                                root,
                            )
                    }
                    _ => false,
                };
        }
        blocked
    }

    fn save_active_tab_inner(&mut self, force: bool) -> Result<(), SaveError> {
        let kind = self.active_tab_ref().kind.clone();
        let scope_ok = match (&kind, &self.active_session().scope) {
            (TabKind::VaultNote { rel_path }, crate::doc::SessionScope::Folder { .. }) => {
                self.active_session().display_name == *rel_path
            }
            (
                TabKind::StandaloneFile { path }
                | TabKind::ConfigToml { path }
                | TabKind::CustomThemeToml { path, .. },
                crate::doc::SessionScope::Standalone {
                    canonical_path,
                    display_path,
                },
            ) => {
                (canonical_path == path || display_path == path)
                    && self.active_session().open_path.as_deref() == Some(canonical_path.as_path())
            }
            _ => false,
        };
        if !scope_ok {
            return Err(SaveError::Io(io::Error::other("note.scope_mismatch")));
        }
        if let Some(open_path) = self.active_session().open_path.clone()
            && self.state_tab_blocked_by_vault(&kind, &open_path)
        {
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return Err(SaveError::Io(io::Error::other("config.inside_vault")));
        }
        let cache_dir = self.cache_dir.clone();
        if force {
            self.active_session_mut()
                .save_force_with_cache(cache_dir.as_deref())?;
        } else {
            self.active_session_mut()
                .save_with_cache(cache_dir.as_deref())?;
        }
        let updated_text = self.active_session().text();
        self.pending_close_tab = None;
        self.pending_quit_confirm = None;
        self.pending_force_save = None;
        match kind {
            TabKind::VaultNote { rel_path } if !rel_path.is_empty() => {
                if let WorkspaceScope::Folder { files, .. } = &mut self.scope
                    && !files.iter().any(|f| f == &rel_path)
                {
                    files.push(rel_path.clone());
                    sort_folder_files(files);
                }
                upsert_indexes(
                    &mut self.search_index,
                    &mut self.knowledge_index,
                    &rel_path,
                    &updated_text,
                );
                if self.history_session_id.is_some() {
                    self.history_coord.snapshot_dirty_by_save = true;
                    self.history_coord.changes_dirty = true;
                    if self.right_tab == RightTab::Changes {
                        self.refresh_changes_async();
                    }
                }
                self.rebuild_quick_open_entries();
                self.toast = Some(tr(self.lang, Key::StatusSaved).to_owned());
            }
            TabKind::ConfigToml { .. } => {
                self.toast = Some(match self.reload_config_and_theme(true) {
                    Ok(Some(warn)) => warn,
                    Ok(None) => tr(self.lang, Key::StatusReloadedConfig).to_owned(),
                    Err(_) => tr(self.lang, Key::StatusConfigInvalid).to_owned(),
                });
            }
            TabKind::CustomThemeToml { stem, .. } => {
                self.cli_theme_override = None;
                self.refresh_custom_theme_stems();
                let patch = TuiConfigPatch {
                    theme: Some(stem.clone()),
                    ..Default::default()
                };
                if let Some(store) = self.config_store.as_ref() {
                    match store.save_tui_config(&patch) {
                        Ok(saved) => {
                            self.tui_config = saved;
                            self.toast = Some(match self.reload_config_and_theme(false) {
                                Ok(Some(warn)) => warn,
                                Ok(None) => tr(self.lang, Key::StatusReloadedTheme).to_owned(),
                                Err(_) => tr(self.lang, Key::StatusConfigInvalid).to_owned(),
                            });
                        }
                        Err(_) => {
                            let resolved = resolve_theme_from_config(
                                Some(&stem),
                                None,
                                self.config_dir.as_deref(),
                            );
                            if resolved.palette != self.palette {
                                self.palette = resolved.palette;
                                self.pending_raster_clear = true;
                            }
                            self.config_watch_fingerprint = self.capture_config_watch_fingerprint();
                            self.toast =
                                Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
                        }
                    }
                } else {
                    self.tui_config.theme = Some(stem.clone());
                    let resolved =
                        resolve_theme_from_config(Some(&stem), None, self.config_dir.as_deref());
                    if resolved.palette != self.palette {
                        self.palette = resolved.palette;
                        self.pending_raster_clear = true;
                    }
                    self.config_watch_fingerprint = self.capture_config_watch_fingerprint();
                    self.toast = Some(match resolved.warning.as_deref() {
                        Some(detail) => format_theme_warning(self.lang, detail),
                        None => tr(self.lang, Key::StatusReloadedTheme).to_owned(),
                    });
                }
            }
            TabKind::VaultNote { rel_path } if rel_path.is_empty() => {
                self.toast = Some(tr(self.lang, Key::EmptyFolder).to_owned());
            }
            _ => {
                self.attach_standalone_watcher_if_exists();
                self.toast = Some(tr(self.lang, Key::StatusSaved).to_owned());
            }
        }
        Ok(())
    }

    pub fn reload_active_tab_from_disk(&mut self) -> bool {
        self.leave_vim_insert_and_seal_undo();
        let kind = self.active_tab_ref().kind.clone();
        match self.active_session_mut().reload_from_disk() {
            Ok(()) => {
                self.pending_force_save = None;
                self.pending_close_tab = None;
                self.pending_quit_confirm = None;
                let text = self.active_session().text();
                match kind {
                    TabKind::VaultNote { rel_path } if !rel_path.is_empty() => {
                        upsert_indexes(
                            &mut self.search_index,
                            &mut self.knowledge_index,
                            &rel_path,
                            &text,
                        );
                        if self.history_session_id.is_some() {
                            self.history_coord.changes_dirty = true;
                            if self.right_tab == RightTab::Changes {
                                self.refresh_changes_async();
                            }
                        }
                    }
                    TabKind::ConfigToml { .. } => {
                        let _ = self.reload_config_and_theme(true);
                    }
                    TabKind::CustomThemeToml { .. } => {
                        let _ = self.reload_config_and_theme(false);
                    }
                    _ => {}
                }
                self.toast = Some(tr(self.lang, Key::StatusExternalReloaded).to_owned());
                true
            }
            Err(err) => {
                self.toast = Some(tr(self.lang, open_error_key(&err)).to_owned());
                false
            }
        }
    }

    pub(crate) fn normalize_tabs_for_keymap(&mut self) {
        let keymap = self.keymap;
        for tab in &mut self.tabs {
            let is_raw_config = matches!(
                tab.kind,
                TabKind::ConfigToml { .. } | TabKind::CustomThemeToml { .. }
            );
            if is_raw_config {
                continue;
            }
            let s = &mut tab.session;
            s.expanded_drawer = None;
            if keymap == crate::workspace::Keymap::Vim && s.mode == Mode::Read {
                if s.last_viewport_rows > 0 && s.scroll_row == s.last_scroll_row {
                    if !s.last_cursor_in_viewport {
                        let max_line = s.line_count().saturating_sub(1);
                        s.cursor = SourcePos {
                            line: s.last_scroll_anchor_line.min(max_line),
                            byte_col: 0,
                        };
                        s.cursor_affinity = crate::doc::WrapAffinity::Downstream;
                        s.preferred_col = None;
                    }
                } else if s.scroll_row > 0 {
                    let max_line = s.line_count().saturating_sub(1);
                    let anchor = s.scroll_row.min(max_line);
                    let vp = s.last_viewport_rows;
                    let out_of_vp = s.cursor.line < anchor
                        || (vp > 0 && s.cursor.line >= anchor.saturating_add(vp));
                    if out_of_vp {
                        s.cursor = SourcePos {
                            line: anchor,
                            byte_col: 0,
                        };
                        s.cursor_affinity = crate::doc::WrapAffinity::Downstream;
                        s.preferred_col = None;
                    }
                }
                s.mode = Mode::Edit;
                s.collapsed_drawer = None;
                s.active_table_cell = None;
                s.pending_table_space = None;
                s.free_scroll = false;
                s.break_undo_group();
                s.clamp_cursor();
                s.sanitize_edit_cursor_landing();
            }
        }
    }

    /// Re-validates all open folder note tabs against disk using `note_path` + `O_NOFOLLOW`.
    /// Clean dangling tabs (deleted, symlinked, non-regular, or oversized) are closed;
    /// dirty tabs keep their in-memory content with `baseline` invalidated.
    pub(crate) fn sync_or_close_folder_tabs(
        &mut self,
        scanned_root: &Path,
        skip_idx: Option<usize>,
    ) -> (bool, bool) {
        let mut dirty_disk_updated = false;
        let mut reloaded_or_closed_active = false;
        let mut to_close = Vec::new();
        let active_idx = self.active_tab;
        let expected_root_id = self.folder_root_id();
        let Ok(verified_root_id) =
            crate::doc::staging::verify_vault_root(scanned_root, expected_root_id)
        else {
            for tab in &mut self.tabs {
                if matches!(tab.kind, TabKind::VaultNote { .. }) && tab.session.dirty {
                    tab.session.baseline = None;
                    dirty_disk_updated = true;
                }
            }
            return (dirty_disk_updated, false);
        };

        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if Some(idx) == skip_idx {
                continue;
            }
            let TabKind::VaultNote { rel_path } = &tab.kind else {
                continue;
            };
            let rel_path = rel_path.clone();
            if rel_path.is_empty() {
                continue;
            }
            let checked = crate::doc::staging::verify_folder_note_path(
                scanned_root,
                Some(verified_root_id),
                &rel_path,
            )
            .and_then(|p| crate::doc::staging::read_file_nofollow_bounded(&p));
            match checked {
                Ok(bytes) => {
                    tab.session.retarget_folder_file_with_identity(
                        scanned_root.to_path_buf(),
                        verified_root_id,
                        &rel_path,
                    );
                    let disk = hortus_vault::note::DiskVersion::new(bytes);
                    if tab
                        .session
                        .baseline
                        .as_ref()
                        .is_none_or(|b| !b.matches(&disk))
                    {
                        if tab.session.dirty {
                            dirty_disk_updated = true;
                        } else if tab.session.reload_from_disk().is_ok() && idx == active_idx {
                            reloaded_or_closed_active = true;
                        }
                    }
                }
                Err(_) => {
                    if tab.session.dirty {
                        tab.session.retarget_folder_file_with_identity(
                            scanned_root.to_path_buf(),
                            verified_root_id,
                            &rel_path,
                        );
                        tab.session.baseline = None;
                        dirty_disk_updated = true;
                    } else {
                        to_close.push(idx);
                    }
                }
            }
        }

        if !to_close.is_empty() {
            let active_removed = to_close.contains(&active_idx);
            let closed_rels: std::collections::BTreeSet<String> = to_close
                .iter()
                .filter_map(|&idx| match &self.tabs[idx].kind {
                    TabKind::VaultNote { rel_path } if !rel_path.is_empty() => {
                        Some(rel_path.clone())
                    }
                    _ => None,
                })
                .collect();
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
                    if closed_rels.contains(candidate) {
                        continue;
                    }
                    if let Ok(session) = DocSession::open_folder_file_with_identity(
                        scanned_root,
                        Some(verified_root_id),
                        candidate,
                        mode,
                    ) {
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
                    session: DocSession::empty_folder_with_identity(
                        scanned_root.to_path_buf(),
                        Some(verified_root_id),
                        mode,
                    ),
                }));
                self.active_tab = 0;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
            if active_removed {
                reloaded_or_closed_active = true;
            }
            self.pending_close_tab = None;
            self.pending_force_save = None;
            self.clamp_right_selected();
        }
        (dirty_disk_updated, reloaded_or_closed_active)
    }
}
