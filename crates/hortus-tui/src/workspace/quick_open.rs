// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Quick Open command/note palette and diagram viewer state.

use crate::i18n::{Key, Lang, tr};
use crate::ui::SingleLineInput;
use crate::workspace::{SettingsTab, Workspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickOpenCmd {
    OpenSettings,
    EditConfigToml,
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
        }
    }
}

impl Workspace {
    pub fn open_quick_open(&mut self, initial_query: &str) {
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

        for (cmd, label, hint, aliases) in [
            (
                QuickOpenCmd::OpenSettings,
                Key::QuickOpenCmdSettings,
                Key::QuickOpenCmdSettingsHint,
                "settings config",
            ),
            (
                QuickOpenCmd::EditConfigToml,
                Key::QuickOpenCmdConfig,
                Key::QuickOpenCmdConfigHint,
                "config.toml edit config",
            ),
        ] {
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
            let hits = self.search_index.quick_open(q, 24);
            if !hits.is_empty() {
                for hit in hits {
                    entries.push(QuickOpenEntry::Note {
                        path: hit.path,
                        title: hit.title,
                    });
                }
            } else if q.is_empty() {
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
            QuickOpenEntry::Note { path, .. } => self.open_note_tab(&path, None).is_ok(),
        }
    }

    pub fn open_diagram_viewer(&mut self, diagram_idx: usize, source: String) {
        self.diagram_viewer = DiagramViewerState {
            open: true,
            diagram_idx,
            source,
            zoom: 1.0,
            pan_x: 0,
            pan_y: 0,
        };
    }
}
