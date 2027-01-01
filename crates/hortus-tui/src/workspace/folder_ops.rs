// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! In-app folder switching modal, file-management prompts, clipboard, mouse toggle, and clamps.

use crate::doc::session::DocSession;
use crate::i18n::{Key, format_opened_folder, tr};
use crate::tty::{MAX_CLIPBOARD_BYTES, truncate_clipboard_utf8};
use crate::ui::{SelectableList, SingleLineInput};
use crate::workspace::file_tree::vault_op_error_key;
use crate::workspace::history::init_history_store_lazy;
use crate::workspace::index::{open_error_key, scan_folder_and_index_with_watcher};
use crate::workspace::startup::{
    is_forbidden_folder_root, list_recent_folders, record_last_opened_folder,
};
use crate::workspace::{
    BufferTab, FocusPane, LeftTab, RightTab, SnapshotState, TabKind, Workspace, WorkspaceScope,
};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FolderDialogKind {
    #[default]
    OpenFolder,
    NewNote {
        parent: String,
    },
    NewFolder {
        parent: String,
    },
    Rename {
        rel_path: String,
        is_dir: bool,
    },
}

#[derive(Clone, Debug, Default)]
pub struct FolderDialogState {
    pub open: bool,
    pub kind: FolderDialogKind,
    pub input: SingleLineInput,
    pub selected: usize,
    pub recent: Vec<PathBuf>,
    pub feedback: Option<String>,
}

impl Workspace {
    pub fn open_folder_dialog(&mut self) {
        self.leave_vim_insert_and_seal_undo();
        self.quick_open.open = false;
        self.diagram_viewer.open = false;
        let recent = list_recent_folders(self.cache_dir.as_deref());
        self.folder_dialog = FolderDialogState {
            open: true,
            kind: FolderDialogKind::OpenFolder,
            input: SingleLineInput::default(),
            selected: 0,
            recent,
            feedback: None,
        };
    }

    pub fn open_new_note_dialog(&mut self, parent: String) {
        if !self.is_folder() {
            self.toast = Some(tr(self.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
            return;
        }
        self.leave_vim_insert_and_seal_undo();
        self.quick_open.open = false;
        self.folder_dialog = FolderDialogState {
            open: true,
            kind: FolderDialogKind::NewNote { parent },
            input: SingleLineInput::default(),
            selected: 0,
            recent: Vec::new(),
            feedback: None,
        };
    }

    pub fn open_new_folder_dialog(&mut self, parent: String) {
        if !self.is_folder() {
            self.toast = Some(tr(self.lang, Key::StatusFolderOnlyShortcutHint).to_owned());
            return;
        }
        self.leave_vim_insert_and_seal_undo();
        self.quick_open.open = false;
        self.folder_dialog = FolderDialogState {
            open: true,
            kind: FolderDialogKind::NewFolder { parent },
            input: SingleLineInput::default(),
            selected: 0,
            recent: Vec::new(),
            feedback: None,
        };
    }

    pub fn open_rename_dialog(&mut self, rel_path: String, is_dir: bool) {
        if !self.is_folder() || rel_path.is_empty() {
            return;
        }
        self.leave_vim_insert_and_seal_undo();
        self.quick_open.open = false;
        let leaf = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_owned();
        self.folder_dialog = FolderDialogState {
            open: true,
            kind: FolderDialogKind::Rename { rel_path, is_dir },
            input: SingleLineInput::new(leaf),
            selected: 0,
            recent: Vec::new(),
            feedback: None,
        };
    }

    pub fn close_folder_dialog(&mut self) {
        self.folder_dialog.open = false;
        self.folder_dialog.feedback = None;
        self.folder_dialog.input.clear();
        self.pending_switch_folder_confirm = None;
    }

    pub fn submit_folder_dialog(&mut self) -> bool {
        let kind = self.folder_dialog.kind.clone();
        let raw = self.folder_dialog.input.as_str().trim().to_owned();
        match kind {
            FolderDialogKind::OpenFolder => {
                let target_str = if !raw.is_empty() {
                    raw
                } else if let Some(path) =
                    self.folder_dialog.recent.get(self.folder_dialog.selected)
                {
                    path.to_string_lossy().into_owned()
                } else {
                    self.folder_dialog.feedback =
                        Some(tr(self.lang, Key::StatusFolderMissing).to_owned());
                    return false;
                };
                match self.switch_folder_input(&target_str) {
                    Ok(true) => {
                        self.folder_dialog.open = false;
                        self.folder_dialog.feedback = None;
                        self.folder_dialog.input.clear();
                        true
                    }
                    Ok(false) => {
                        // Pending dirty confirmation prompt stays visible inside the modal.
                        self.folder_dialog.feedback =
                            Some(tr(self.lang, Key::StatusSwitchFolderDirtyPrompt).to_owned());
                        false
                    }
                    Err(_) => {
                        self.folder_dialog.feedback = self.toast.clone();
                        false
                    }
                }
            }
            FolderDialogKind::NewNote { parent } => {
                if raw.is_empty() {
                    self.folder_dialog.feedback =
                        Some(tr(self.lang, Key::StatusNameInvalid).to_owned());
                    return false;
                }
                match self.create_note_in_folder(&parent, &raw) {
                    Ok(_) => {
                        self.folder_dialog.open = false;
                        self.folder_dialog.input.clear();
                        self.folder_dialog.feedback = None;
                        true
                    }
                    Err(err) => {
                        let msg = tr(self.lang, vault_op_error_key(&err)).to_owned();
                        self.folder_dialog.feedback = Some(msg.clone());
                        self.toast = Some(msg);
                        false
                    }
                }
            }
            FolderDialogKind::NewFolder { parent } => {
                if raw.is_empty() {
                    self.folder_dialog.feedback =
                        Some(tr(self.lang, Key::StatusNameInvalid).to_owned());
                    return false;
                }
                match self.create_folder_in_folder(&parent, &raw) {
                    Ok(_) => {
                        self.folder_dialog.open = false;
                        self.folder_dialog.input.clear();
                        self.folder_dialog.feedback = None;
                        true
                    }
                    Err(err) => {
                        let msg = tr(self.lang, vault_op_error_key(&err)).to_owned();
                        self.folder_dialog.feedback = Some(msg.clone());
                        self.toast = Some(msg);
                        false
                    }
                }
            }
            FolderDialogKind::Rename { rel_path, .. } => {
                if raw.is_empty() {
                    self.folder_dialog.feedback =
                        Some(tr(self.lang, Key::StatusNameInvalid).to_owned());
                    return false;
                }
                match self.rename_entry_in_folder(&rel_path, &raw) {
                    Ok(_) => {
                        self.folder_dialog.open = false;
                        self.folder_dialog.input.clear();
                        self.folder_dialog.feedback = None;
                        true
                    }
                    Err(err) => {
                        let msg = tr(self.lang, vault_op_error_key(&err)).to_owned();
                        self.folder_dialog.feedback = Some(msg.clone());
                        self.toast = Some(msg);
                        false
                    }
                }
            }
        }
    }

    pub fn switch_folder_input(&mut self, raw: &str) -> io::Result<bool> {
        let expanded = crate::workspace::startup::expand_tilde(raw);
        self.switch_folder_path(&expanded)
    }

    /// Smoothly switches the workspace to another folder with root guard, canonicalization,
    /// dirty-tab confirmation, clean watcher teardown, zero eager snapshot, and `session.toml` update.
    pub fn switch_folder_path(&mut self, raw_path: &Path) -> io::Result<bool> {
        let raw_str = raw_path.to_string_lossy();
        let target = match Self::validate_switch_target(&raw_str) {
            Ok(canon) => canon,
            Err(err) => {
                self.toast = Some(tr(self.lang, Key::StatusFolderMissing).to_owned());
                return Err(err);
            }
        };
        if is_forbidden_folder_root(&target) {
            self.toast = Some(tr(self.lang, Key::StatusUpgradeForbiddenRoot).to_owned());
            return Err(io::Error::other("vault.forbidden_root"));
        }

        let dirty_snap = self.dirty_tabs_snapshot();
        if !dirty_snap.is_empty() {
            let confirm_key = (target.clone(), dirty_snap.clone());
            if self.pending_switch_folder_confirm.as_ref() != Some(&confirm_key) {
                self.pending_switch_folder_confirm = Some(confirm_key);
                self.toast = Some(tr(self.lang, Key::StatusSwitchFolderDirtyPrompt).to_owned());
                return Ok(false);
            }
        }
        self.pending_switch_folder_confirm = None;

        // Open and scan the destination before tearing down the current workspace on error.
        let (scan, new_watcher) = scan_folder_and_index_with_watcher(&target, None)?;
        let (root, root_id, files, dirs, search_index, knowledge_index, pending_index_files) = (
            scan.root,
            scan.root_id,
            scan.files,
            scan.dirs,
            scan.search_index,
            scan.knowledge_index,
            scan.pending_index_files,
        );

        let default_mode = crate::workspace::types::effective_mode(
            self.cli_mode_override,
            &self.tui_config,
            true,
            self.keymap,
        );
        let mut opened = None;
        let mut open_warning = None;
        for candidate in &files {
            match DocSession::open_folder_file_with_identity(
                &root,
                Some(root_id),
                candidate,
                default_mode,
            ) {
                Ok(session) => {
                    opened = Some((candidate.clone(), session));
                    break;
                }
                Err(err) => {
                    open_warning
                        .get_or_insert_with(|| tr(self.lang, open_error_key(&err)).to_owned());
                }
            }
        }
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let first_tab = if let Some((rel, session)) = opened {
            BufferTab {
                id: tab_id,
                kind: TabKind::VaultNote {
                    rel_path: rel.clone(),
                },
                display_name: rel,
                session,
            }
        } else {
            BufferTab {
                id: tab_id,
                kind: TabKind::VaultNote {
                    rel_path: String::new(),
                },
                display_name: String::new(),
                session: DocSession::empty_folder_with_identity(
                    root.clone(),
                    Some(root_id),
                    default_mode,
                ),
            }
        };

        // Gracefully tear down previous watchers, backend, and history workers.
        self.leave_vim_insert_and_seal_undo();
        self.cancel_pending_review(true);
        self.cancel_pending_snapshot(false, true);
        self.close_backend_and_finish_history();
        self.agent.join_cli_reapers();
        self.cleanup_empty_ready_history_session();
        self.join_history_reapers();
        self.folder_watcher = None;
        self.standalone_watcher = None;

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
        let (hs, note) = if data_inside {
            (None, Some(Key::StatusHistorySkippedVault))
        } else if self.create_history_snapshot {
            init_history_store_lazy(&root, self.data_dir.as_deref(), self.config_store.as_ref())
        } else {
            (None, None)
        };
        if !cache_inside {
            record_last_opened_folder(self.cache_dir.as_deref(), &root);
        }

        self.folder_watcher = new_watcher;
        self.scope = WorkspaceScope::Folder {
            root: root.clone(),
            root_id,
            files,
        };
        self.folder_dirs = dirs;
        self.collapsed_dirs.clear();
        self.tabs = vec![first_tab];
        self.active_tab = 0;
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;
        self.pending_index_files = pending_index_files;
        self.history_store = hs;
        self.history_session_id = None;
        self.history_note = note;
        self.history_session_created_by_self = false;
        self.history_turn_started = false;
        self.history_coord.snapshot = SnapshotState::Idle;
        self.history_coord.changes_dirty = false;
        self.history_coord.snapshot_dirty_by_save = false;
        self.history_coord.cli_attached = false;
        self.agent.preconnect_failed_fp = None;
        self.changes.clear();
        self.active_tag_filter = None;
        self.active_tag_raw = None;
        self.search_query.clear();
        self.search_hits.clear();
        self.left_selected = 0;
        self.right_selected = 0;
        self.left_tab = LeftTab::Files;
        self.right_tab = RightTab::Outline;
        self.focus = FocusPane::Center;
        self.narrow_overlay_pane = None;
        self.clear_pending_confirms();
        if self.create_history_snapshot {
            self.spawn_history_recover_once();
        }
        self.rebuild_quick_open_entries();
        self.maybe_preconnect_agent();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".into());
        self.toast = open_warning.or_else(|| Some(format_opened_folder(self.lang, &name)));
        Ok(true)
    }

    pub fn copy_to_clipboard(&mut self, text: &str) -> bool {
        let (capped, truncated) = truncate_clipboard_utf8(text);
        self.pending_clipboard_osc52 = Some(capped.to_owned());
        self.toast = Some(
            tr(
                self.lang,
                if truncated {
                    Key::StatusClipboardTruncated
                } else {
                    Key::StatusCopied
                },
            )
            .to_owned(),
        );
        let _ = MAX_CLIPBOARD_BYTES;
        !truncated
    }

    pub fn copy_active_line(&mut self) {
        let text = {
            let s = self.active_session();
            let parsed = s.parsed();
            parsed.line_str(s.cursor.line).to_owned()
        };
        let _ = self.copy_to_clipboard(&text);
    }

    pub fn copy_active_note(&mut self) {
        let text = self.active_session().text();
        let _ = self.copy_to_clipboard(&text);
    }

    pub fn toggle_mouse_capture(&mut self) {
        let next = !self.mouse_enabled;
        self.mouse_enabled = next;
        self.pending_mouse_toggle = Some(next);
        self.tui_config.mouse = Some(next);
        if !self.config_vault_isolated
            && let Some(store) = self.config_store.as_ref()
            && let Ok(saved) = store.save_tui_config(&hortus_config::TuiConfigPatch {
                mouse: Some(next),
                ..Default::default()
            })
        {
            self.tui_config = saved;
            self.config_watch_fingerprint = self.capture_config_watch_fingerprint();
        }
        self.toast = Some(
            tr(
                self.lang,
                if next {
                    Key::StatusMouseEnabled
                } else {
                    Key::StatusMouseDisabled
                },
            )
            .to_owned(),
        );
    }

    pub fn clamp_left_selected(&mut self) {
        let len = match self.left_tab {
            LeftTab::Files => self.file_tree_rows().len(),
            LeftTab::Search => self.search_hits.len(),
            LeftTab::Tags => self.tags().len(),
        };
        SelectableList::clamp(&mut self.left_selected, len);
    }

    pub fn clamp_right_selected(&mut self) {
        let len = match self.right_tab {
            RightTab::Outline => self.outline_items().len(),
            RightTab::Backlinks => self.backlinks().len(),
            RightTab::Changes => self.changes.len(),
            RightTab::Agent => 0,
        };
        SelectableList::clamp(&mut self.right_selected, len);
    }
}
