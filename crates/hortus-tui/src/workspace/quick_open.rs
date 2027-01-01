// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Quick Open command/note palette and diagram viewer state.

use crate::i18n::{Key, Lang, tr};
use crate::ui::SingleLineInput;
use crate::workspace::{SettingsTab, Workspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickOpenCmd {
    OpenFolder,
    NewNote,
    NewFolder,
    RenameNote,
    Save,
    CloseTab,
    CopyNote,
    ToggleMouse,
    OpenSettings,
    EditConfigToml,
    EditExternal,
    ReloadFromDisk,
}

#[derive(Clone, Debug)]
pub enum QuickOpenEntry {
    Command {
        cmd: QuickOpenCmd,
        label: Key,
        hint: Key,
    },
    Note {
        path: String,
        title: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct QuickOpenState {
    pub open: bool,
    pub query: SingleLineInput,
    pub selected: usize,
    pub entries: Vec<QuickOpenEntry>,
}

#[derive(Clone, Debug)]
pub struct DiagramViewerState {
    pub open: bool,
    pub diagram_idx: usize,
    pub source: String,
    pub zoom: f64,
    pub pan_x: isize,
    pub pan_y: isize,
    pub max_pan_x: isize,
    pub max_pan_y: isize,
}

impl Default for DiagramViewerState {
    fn default() -> Self {
        Self {
            open: false,
            diagram_idx: 0,
            source: String::new(),
            zoom: 1.0,
            pan_x: 0,
            pan_y: 0,
            max_pan_x: 0,
            max_pan_y: 0,
        }
    }
}

impl DiagramViewerState {
    pub fn set_pan_bounds(&mut self, max_pan_x: isize, max_pan_y: isize) {
        self.max_pan_x = max_pan_x.max(0);
        self.max_pan_y = max_pan_y.max(0);
        self.clamp_pan();
    }

    pub fn clamp_pan(&mut self) {
        self.pan_x = self.pan_x.clamp(0, self.max_pan_x);
        self.pan_y = self.pan_y.clamp(0, self.max_pan_y);
    }

    pub fn pan_by(&mut self, dx: isize, dy: isize) {
        self.pan_x = self.pan_x.saturating_add(dx).clamp(0, self.max_pan_x);
        self.pan_y = self.pan_y.saturating_add(dy).clamp(0, self.max_pan_y);
    }

    pub fn zoom_by(&mut self, delta: f64) {
        self.zoom = (self.zoom + delta).clamp(0.6, 2.0);
        self.clamp_pan();
    }
}

impl Workspace {
    pub fn open_quick_open(&mut self, initial_query: &str) {
        self.leave_vim_insert_and_seal_undo();
        self.quick_open.open = true;
        self.quick_open.query.set(initial_query);
        self.quick_open.selected = 0;
        self.rebuild_quick_open_entries();
    }

    pub fn rebuild_quick_open_entries(&mut self) {
        let q = self.quick_open.query.as_str().trim();
        let lower = q.to_ascii_lowercase();
        let cmd_prefix = q.starts_with('>') || q.starts_with(':');
        let clean_cmd = q.trim_start_matches(['>', ':']).trim().to_ascii_lowercase();
        let mut entries = Vec::new();

        let commands: &[(QuickOpenCmd, Key, Key, &str, bool)] = &[
            (
                QuickOpenCmd::OpenFolder,
                Key::QuickOpenCmdOpenFolder,
                Key::QuickOpenCmdOpenFolderHint,
                "open folder switch directory cd ctrl+o",
                true,
            ),
            (
                QuickOpenCmd::NewNote,
                Key::QuickOpenCmdNewNote,
                Key::QuickOpenCmdNewNoteHint,
                "new note create file add",
                self.is_folder(),
            ),
            (
                QuickOpenCmd::NewFolder,
                Key::QuickOpenCmdNewFolder,
                Key::QuickOpenCmdNewFolderHint,
                "new folder create directory mkdir",
                self.is_folder(),
            ),
            (
                QuickOpenCmd::RenameNote,
                Key::QuickOpenCmdRename,
                Key::QuickOpenCmdRenameHint,
                "rename move note file",
                self.is_folder()
                    && matches!(&self.active_tab_ref().kind, crate::workspace::TabKind::VaultNote { rel_path } if !rel_path.is_empty()),
            ),
            (
                QuickOpenCmd::Save,
                Key::QuickOpenCmdSave,
                Key::QuickOpenCmdSaveHint,
                "save write ctrl+s",
                true,
            ),
            (
                QuickOpenCmd::CloseTab,
                Key::QuickOpenCmdCloseTab,
                Key::QuickOpenCmdCloseTabHint,
                "close tab ctrl+w",
                self.is_folder() && self.tabs.len() > 1,
            ),
            (
                QuickOpenCmd::CopyNote,
                Key::QuickOpenCmdCopyNote,
                Key::QuickOpenCmdCopyNoteHint,
                "copy note clipboard yank",
                true,
            ),
            (
                QuickOpenCmd::ToggleMouse,
                Key::QuickOpenCmdToggleMouse,
                Key::QuickOpenCmdToggleMouseHint,
                "toggle mouse capture select",
                true,
            ),
            (
                QuickOpenCmd::OpenSettings,
                Key::QuickOpenCmdSettings,
                Key::QuickOpenCmdSettingsHint,
                "settings config f2",
                true,
            ),
            (
                QuickOpenCmd::EditConfigToml,
                Key::QuickOpenCmdConfig,
                Key::QuickOpenCmdConfigHint,
                "config.toml edit config",
                true,
            ),
            (
                QuickOpenCmd::EditExternal,
                Key::QuickOpenCmdExternal,
                Key::QuickOpenCmdExternalHint,
                "external editor visual edit ctrl+g",
                true,
            ),
            (
                QuickOpenCmd::ReloadFromDisk,
                Key::QuickOpenCmdReload,
                Key::QuickOpenCmdReloadHint,
                "reload disk refresh revert e!",
                true,
            ),
        ];
        for &(cmd, label, hint, aliases, enabled) in commands {
            if !enabled {
                continue;
            }
            let label_en = tr(Lang::En, label).to_ascii_lowercase();
            let label_zh = tr(Lang::Zh, label);
            let show = q.is_empty()
                || (cmd_prefix && clean_cmd.is_empty())
                || label_en.contains(&clean_cmd)
                || label_zh.contains(clean_cmd.as_str())
                || aliases.contains(&clean_cmd)
                || label_en.contains(&lower)
                || label_zh.contains(q);
            if show {
                entries.push(QuickOpenEntry::Command { cmd, label, hint });
            }
        }

        if self.is_folder() && !cmd_prefix {
            let query_owned = (!q.is_empty()).then(|| q.to_owned());
            if query_owned.is_some() {
                self.flush_pending_index();
            }
            let hits = self
                .search_index
                .quick_open(query_owned.as_deref().unwrap_or(""), 24);
            if !hits.is_empty() {
                for hit in hits {
                    entries.push(QuickOpenEntry::Note {
                        path: hit.path,
                        title: hit.title,
                    });
                }
            } else if query_owned.is_none() {
                for file in self.folder_files().iter().take(24) {
                    entries.push(QuickOpenEntry::Note {
                        path: file.clone(),
                        title: file.clone(),
                    });
                }
            }
        }
        self.quick_open.entries = entries;
        if self.quick_open.selected >= self.quick_open.entries.len() {
            self.quick_open.selected = 0;
        }
    }

    pub fn execute_quick_open_selected(&mut self) -> bool {
        let Some(entry) = self
            .quick_open
            .entries
            .get(self.quick_open.selected)
            .cloned()
        else {
            self.quick_open.open = false;
            return false;
        };
        self.quick_open.open = false;
        self.quick_open.query.clear();
        match entry {
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::OpenFolder,
                ..
            } => {
                if self.is_folder() {
                    self.open_folder_dialog();
                } else if self.upgrade_standalone_to_folder().is_err() && self.toast.is_none() {
                    self.toast = Some(tr(self.lang, Key::StatusUpgradeFailed).to_owned());
                }
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::NewNote,
                ..
            } => {
                let parent = self.selected_dir_target();
                self.open_new_note_dialog(parent);
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::NewFolder,
                ..
            } => {
                let parent = self.selected_dir_target();
                self.open_new_folder_dialog(parent);
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::RenameNote,
                ..
            } => {
                if let crate::workspace::TabKind::VaultNote { rel_path } =
                    self.active_tab_ref().kind.clone()
                    && !rel_path.is_empty()
                {
                    self.open_rename_dialog(rel_path, false);
                }
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::Save,
                ..
            } => {
                crate::app::doc_keys::handle_save_key(self);
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::CloseTab,
                ..
            } => {
                self.close_active_tab();
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::CopyNote,
                ..
            } => {
                self.copy_active_note();
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::ToggleMouse,
                ..
            } => {
                self.toggle_mouse_capture();
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::OpenSettings,
                ..
            } => {
                self.open_settings(SettingsTab::Appearance);
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::EditConfigToml,
                ..
            } => {
                if self.open_config_toml_tab().is_err() {
                    self.toast = Some(tr(self.lang, Key::StatusOpenConfigFailed).to_owned());
                }
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::EditExternal,
                ..
            } => {
                let _ = self.queue_external_editor();
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::ReloadFromDisk,
                ..
            } => {
                self.reload_active_tab_from_disk();
                true
            }
            QuickOpenEntry::Note { path, .. } => match self.open_note_tab(&path, None) {
                Ok(()) => true,
                Err(err) => {
                    self.toast = Some(
                        tr(self.lang, crate::workspace::index::open_error_key(&err)).to_owned(),
                    );
                    false
                }
            },
        }
    }

    pub fn open_diagram_viewer(&mut self, diagram_idx: usize, source: String) {
        self.leave_vim_insert_and_seal_undo();
        self.diagram_viewer = DiagramViewerState {
            open: true,
            diagram_idx,
            source,
            zoom: 1.0,
            pan_x: 0,
            pan_y: 0,
            max_pan_x: 0,
            max_pan_y: 0,
        };
    }
}
