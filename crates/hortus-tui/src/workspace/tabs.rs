// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Tab lifecycle, standalone-to-folder upgrade, saving, external config/theme tabs, and reload.

use crate::doc::session::DocSession;
use crate::doc::{Mode, SaveError, SourcePos};
use crate::i18n::{Key, tr};
use crate::theme::{custom_theme_toml_for_palette, resolve_theme_from_config};
use crate::workspace::history::init_history_session;
use crate::workspace::index::{scan_folder_and_index, upsert_indexes};
use crate::workspace::{
    BufferTab, FocusPane, LeftTab, RightTab, TabKind, Workspace, WorkspaceScope,
    resolve_effective_osc66, resolve_effective_proto, resolve_keymap, resolve_language,
};
use hortus_config::TuiConfigPatch;
use std::fs;
use std::io;
use std::path::Path;

impl Workspace {
    pub fn open_note_tab(&mut self, rel_path: &str, target_line: Option<usize>) -> io::Result<()> {
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return Ok(());
        };
        if let Some(pos) = self.tabs.iter().position(
            |t| matches!(&t.kind, TabKind::VaultNote { rel_path: existing } if existing == rel_path),
        ) {
            self.active_tab = pos;
        } else {
            let mode = self.default_note_mode();
            let session = DocSession::open_folder_file(&root, rel_path, mode)?;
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
        self.focus = FocusPane::Center;
        self.narrow_overlay_pane = None;
        self.vim.reset_to_normal();
        Ok(())
    }

    pub fn switch_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.active_tab = idx;
            self.pending_close_tab = None;
            self.focus = FocusPane::Center;
            self.vim.reset_to_normal();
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
            self.toast = Some(tr(self.lang, Key::StatusCloseDirtyPrompt).to_owned());
            return false;
        }
        self.tabs.remove(idx);
        self.pending_close_tab = None;
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.vim.reset_to_normal();
        self.toast = None;
        true
    }

    pub fn upgrade_standalone_to_folder(&mut self) -> io::Result<bool> {
        let canonical = match &self.scope {
            WorkspaceScope::Standalone { canonical_path, .. } => canonical_path.clone(),
            WorkspaceScope::Folder { .. } => return Ok(false),
        };
        let Some(parent) = canonical.parent() else {
            return Ok(false);
        };
        let (root, files, search_index, knowledge_index) = scan_folder_and_index(parent)?;
        let rel = canonical
            .strip_prefix(&root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .or_else(|| {
                canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_default();

        let current_text = self.active_session().text();
        let tab = self.active_tab_mut();
        tab.session.upgrade_to_folder(root.clone(), rel.clone());
        tab.kind = TabKind::VaultNote {
            rel_path: rel.clone(),
        };
        tab.display_name = rel.clone();

        let (hs, sid, note) = init_history_session(
            &root,
            self.data_dir.as_deref(),
            self.config_store.as_ref(),
            true,
        );
        self.scope = WorkspaceScope::Folder { root, files };
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;
        upsert_indexes(
            &mut self.search_index,
            &mut self.knowledge_index,
            &rel,
            &current_text,
        );
        self.history_store = hs;
        self.history_session_id = sid;
        self.history_note = note;
        self.left_tab = LeftTab::Files;
        self.right_tab = RightTab::Changes;
        self.focus = FocusPane::Center;
        self.refresh_changes();
        self.rebuild_quick_open_entries();
        self.toast = Some(tr(self.lang, Key::StatusUpgradedFolder).to_owned());
        Ok(true)
    }

    pub fn save_active_tab(&mut self) -> Result<(), SaveError> {
        let kind = self.active_tab_ref().kind.clone();
        self.active_session_mut().save()?;
        let updated_text = self.active_session().text();
        self.pending_close_tab = None;
        self.pending_quit_confirm = None;
        match kind {
            TabKind::VaultNote { rel_path } if !rel_path.is_empty() => {
                upsert_indexes(
                    &mut self.search_index,
                    &mut self.knowledge_index,
                    &rel_path,
                    &updated_text,
                );
                if self.is_folder() {
                    self.refresh_changes();
                }
                self.rebuild_quick_open_entries();
                self.toast = Some(tr(self.lang, Key::StatusSaved).to_owned());
            }
            TabKind::ConfigToml { .. } => {
                self.toast = Some(match self.reload_config_and_theme(true) {
                    Ok(Some(warn)) => warn,
                    Ok(None) => tr(self.lang, Key::StatusReloadedConfig).to_owned(),
                    Err(()) => tr(self.lang, Key::StatusConfigInvalid).to_owned(),
                });
            }
            TabKind::CustomThemeToml { .. } => {
                self.cli_theme_override = None;
                let patch = TuiConfigPatch {
                    theme: Some("custom".into()),
                    ..Default::default()
                };
                if let Some(store) = self.config_store.as_ref() {
                    match store.save_tui_config(&patch) {
                        Ok(saved) => {
                            self.tui_config = saved;
                            let warning = self.reload_config_and_theme(false).ok().flatten();
                            self.toast = Some(warning.unwrap_or_else(|| {
                                tr(self.lang, Key::StatusReloadedTheme).to_owned()
                            }));
                        }
                        Err(_) => {
                            let resolved = resolve_theme_from_config(
                                Some("custom"),
                                None,
                                self.config_dir.as_deref(),
                            );
                            if resolved.palette != self.palette {
                                self.palette = resolved.palette;
                                self.pending_raster_clear = true;
                            }
                            self.toast =
                                Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
                        }
                    }
                } else {
                    self.tui_config.theme = Some("custom".into());
                    let resolved =
                        resolve_theme_from_config(Some("custom"), None, self.config_dir.as_deref());
                    if resolved.palette != self.palette {
                        self.palette = resolved.palette;
                        self.pending_raster_clear = true;
                    }
                    self.toast = Some(
                        tr(
                            self.lang,
                            if resolved.warning.is_some() {
                                Key::StatusThemeWarning
                            } else {
                                Key::StatusReloadedTheme
                            },
                        )
                        .to_owned(),
                    );
                }
            }
            _ => {
                self.toast = Some(tr(self.lang, Key::StatusSaved).to_owned());
            }
        }
        Ok(())
    }

    pub fn open_config_toml_tab(&mut self) -> io::Result<()> {
        let Some(store) = self.config_store.as_ref() else {
            return Err(io::Error::other("config directory unavailable"));
        };
        let path = store.ensure_config_file()?;
        self.open_external_tab(
            TabKind::ConfigToml { path: path.clone() },
            "config.toml",
            &path,
        )
    }

    pub fn open_custom_theme_tab(&mut self) -> io::Result<()> {
        let Some(dir) = self.config_dir.as_deref() else {
            return Err(io::Error::other("config directory unavailable"));
        };
        let themes_dir = dir.join("themes");
        fs::create_dir_all(&themes_dir)?;
        let path = themes_dir.join("custom.toml");
        if !path.exists() {
            hortus_config::atomic_write(
                &path,
                custom_theme_toml_for_palette(&self.palette).as_bytes(),
            )?;
        }
        self.open_external_tab(
            TabKind::CustomThemeToml { path: path.clone() },
            "themes/custom.toml",
            &path,
        )
    }

    fn open_external_tab(
        &mut self,
        kind: TabKind,
        display_name: &str,
        path: &Path,
    ) -> io::Result<()> {
        if let Some(pos) = self.tabs.iter().position(|t| t.kind == kind) {
            self.active_tab = pos;
            self.focus = FocusPane::Center;
            self.narrow_overlay_pane = None;
            self.vim.reset_to_normal();
            return Ok(());
        }
        let session = DocSession::open_external_file(path, display_name, Mode::Source)?;
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(BufferTab {
            id,
            kind,
            display_name: display_name.to_owned(),
            session,
        });
        self.active_tab = self.tabs.len() - 1;
        self.focus = FocusPane::Center;
        self.narrow_overlay_pane = None;
        self.vim.reset_to_normal();
        Ok(())
    }

    pub fn reload_config_and_theme(
        &mut self,
        prefer_config_over_cli: bool,
    ) -> Result<Option<String>, ()> {
        let Some(dir) = self.config_dir.as_deref() else {
            return Ok(None);
        };
        let cfg = hortus_config::read_tui_config_from_config(dir).map_err(|_| ())?;
        self.tui_config = cfg;
        if prefer_config_over_cli {
            if self.tui_config.language.is_some() {
                self.cli_lang_override = None;
            }
            if self.tui_config.keymap.is_some() {
                self.cli_keymap_override = None;
            }
            self.cli_theme_override = None;
            self.cli_proto_override = None;
        }
        let next_lang = resolve_language(self.cli_lang_override, &self.tui_config);
        if next_lang != self.lang {
            self.lang = next_lang;
        }
        let next_keymap = resolve_keymap(self.cli_keymap_override, &self.tui_config);
        if next_keymap != self.keymap {
            self.keymap = next_keymap;
            self.vim.reset_for_keymap(next_keymap);
        }
        let resolved = resolve_theme_from_config(
            self.cli_theme_override.as_deref(),
            self.tui_config.theme.as_deref(),
            Some(dir),
        );
        let warning = resolved
            .warning
            .map(|_| tr(self.lang, Key::StatusThemeWarning).to_owned());
        if resolved.palette != self.palette {
            self.palette = resolved.palette;
            self.pending_raster_clear = true;
        }
        let next_osc = resolve_effective_osc66(self.cli_proto_override, &self.tui_config);
        if next_osc != self.osc66_enabled {
            self.osc66_enabled = next_osc;
            self.pending_raster_clear = true;
        }
        let next_proto = resolve_effective_proto(self.cli_proto_override, &self.tui_config);
        if next_proto != self.proto {
            self.proto = next_proto;
            self.pending_raster_clear = true;
        }
        self.reload_settings_profiles();
        self.rebuild_quick_open_entries();
        Ok(warning)
    }
}
