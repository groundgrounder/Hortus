// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Custom theme stem cache, external config/theme tab openers, hot reload, and mtime polling.

use crate::doc::Mode;
use crate::doc::session::DocSession;
use crate::i18n::{Key, format_theme_warning, tr};
use crate::theme::{custom_theme_toml_for_palette, resolve_theme_from_config};
use crate::workspace::{
    BufferTab, FocusPane, TabKind, Workspace, resolve_effective_osc66, resolve_effective_proto,
    resolve_keymap, resolve_language,
};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const MAX_WATCH_FILE_BYTES: u64 = 1024 * 1024;
const CONFIG_POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfigWatchFingerprint {
    pub(crate) config_dir: PathBuf,
    pub(crate) config_hash: Option<u64>,
    pub(crate) themes_entries: Vec<(String, u64, Option<SystemTime>)>,
    pub(crate) active_theme_stem: Option<String>,
    pub(crate) active_theme_hash: Option<u64>,
}

fn hash_regular_file_bounded(path: &Path, max_bytes: u64) -> Option<u64> {
    let bytes = crate::doc::staging::read_file_nofollow_bounded_limit(path, max_bytes).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    Some(h.finish())
}

impl Workspace {
    pub fn refresh_custom_theme_stems(&mut self) {
        if self.config_vault_isolated {
            self.custom_theme_stems.clear();
            return;
        }
        self.custom_theme_stems = self
            .config_dir
            .as_deref()
            .map(hortus_config::list_tui_theme_stems)
            .unwrap_or_default();
    }

    pub fn active_custom_theme_stem(&self) -> Option<String> {
        if self.palette.ansi || !self.palette.slug.ends_with(".toml") {
            return None;
        }
        hortus_config::normalize_tui_theme_stem(&self.palette.slug)
    }

    pub fn active_custom_theme_path(&self) -> Option<PathBuf> {
        let stem = self.active_custom_theme_stem()?;
        let dir = self.config_dir.as_deref()?;
        Some(dir.join("themes").join(format!("{stem}.toml")))
    }

    pub(crate) fn find_paired_custom_theme(&self, dark: bool) -> Option<String> {
        let current = self.active_custom_theme_stem()?;
        let cur_low = current.to_ascii_lowercase();
        let base = cur_low
            .strip_suffix("_dark")
            .or_else(|| cur_low.strip_suffix("_light"))
            .or_else(|| cur_low.strip_suffix("-dark"))
            .or_else(|| cur_low.strip_suffix("-light"))
            .unwrap_or(&cur_low);
        let suffixes = if dark {
            ["_dark", "-dark"]
        } else {
            ["_light", "-light"]
        };
        for suffix in suffixes {
            let target = format!("{base}{suffix}");
            if let Some(found) = self
                .custom_theme_stems
                .iter()
                .find(|stem| stem.eq_ignore_ascii_case(&target))
            {
                return Some(found.clone());
            }
        }
        None
    }

    pub(crate) fn capture_config_watch_fingerprint(&self) -> Option<ConfigWatchFingerprint> {
        if self.config_vault_isolated {
            return None;
        }
        let dir = self.config_dir.clone()?;
        let config_hash = hash_regular_file_bounded(&dir.join("config.toml"), MAX_WATCH_FILE_BYTES);
        let mut themes_entries = Vec::new();
        let themes_dir = dir.join("themes");
        if let Ok(dmeta) = fs::symlink_metadata(&themes_dir)
            && dmeta.file_type().is_dir()
            && let Ok(read_dir) = fs::read_dir(&themes_dir)
        {
            for entry in read_dir.flatten() {
                let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                if !meta.file_type().is_file() || meta.len() > MAX_WATCH_FILE_BYTES {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if name.len() > 5 && name[name.len() - 5..].eq_ignore_ascii_case(".toml") {
                    themes_entries.push((name, meta.len(), meta.modified().ok()));
                }
            }
            themes_entries.sort();
        }
        let active_theme_stem = self.active_custom_theme_stem().or_else(|| {
            self.cli_theme_override
                .as_deref()
                .or(self.tui_config.theme.as_deref())
                .and_then(hortus_config::normalize_tui_theme_stem)
                .filter(|stem| crate::theme::preset_by_slug(stem).is_none())
        });
        let active_theme_hash = active_theme_stem.as_deref().and_then(|stem| {
            hash_regular_file_bounded(
                &themes_dir.join(format!("{stem}.toml")),
                MAX_WATCH_FILE_BYTES,
            )
        });
        Some(ConfigWatchFingerprint {
            config_dir: dir,
            config_hash,
            themes_entries,
            active_theme_stem,
            active_theme_hash,
        })
    }

    pub fn poll_config_and_theme_changes_throttled(&mut self) -> bool {
        let now = Instant::now();
        if self
            .last_config_poll
            .is_some_and(|prev| now.duration_since(prev) < CONFIG_POLL_INTERVAL)
        {
            return false;
        }
        self.last_config_poll = Some(now);
        self.poll_config_and_theme_changes()
    }

    pub fn poll_config_and_theme_changes(&mut self) -> bool {
        let Some(next_fp) = self.capture_config_watch_fingerprint() else {
            return false;
        };
        let Some(prev_fp) = self.config_watch_fingerprint.as_ref() else {
            self.config_watch_fingerprint = Some(next_fp);
            return false;
        };
        if *prev_fp == next_fp {
            return false;
        }
        let config_changed = prev_fp.config_hash != next_fp.config_hash;
        self.config_watch_fingerprint = Some(next_fp);
        self.refresh_custom_theme_stems();
        match self.reload_config_and_theme(config_changed) {
            Ok(Some(warn)) => {
                self.toast = Some(warn);
            }
            Ok(None) => {
                let prefix = tr(self.lang, Key::StatusThemeWarning);
                if self.toast.as_deref().is_some_and(|t| t.starts_with(prefix)) {
                    self.toast = None;
                }
            }
            Err(_) => {
                if config_changed {
                    self.toast = Some(tr(self.lang, Key::StatusConfigInvalid).to_owned());
                }
            }
        }
        true
    }

    pub fn open_config_toml_tab(&mut self) -> io::Result<()> {
        if self.config_vault_isolated {
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return Err(io::Error::other("config.inside_vault"));
        }
        if let (Some(dir), Some(root)) = (self.config_dir.as_deref(), self.folder_root())
            && (crate::doc::staging::path_inside_vault(dir, root)
                || crate::doc::staging::path_inside_vault(&dir.join("config.toml"), root))
        {
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return Err(io::Error::other("config.inside_vault"));
        }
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
        if self.config_vault_isolated {
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return Err(io::Error::other("config.inside_vault"));
        }
        let Some(dir) = self.config_dir.as_deref() else {
            return Err(io::Error::other("config directory unavailable"));
        };
        let stem = self
            .active_custom_theme_stem()
            .unwrap_or_else(|| "custom".to_owned());
        let rel_display = format!("themes/{stem}.toml");
        let themes_dir = dir.join("themes");
        let path = themes_dir.join(format!("{stem}.toml"));
        if let Some(root) = self.folder_root()
            && (crate::doc::staging::path_inside_vault(&themes_dir, root)
                || crate::doc::staging::path_inside_vault(&path, root))
        {
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return Err(io::Error::other("config.theme_inside_vault"));
        }
        fs::create_dir_all(&themes_dir)?;
        if !path.exists() {
            hortus_config::atomic_write(
                &path,
                custom_theme_toml_for_palette(&self.palette).as_bytes(),
            )?;
            self.refresh_custom_theme_stems();
        }
        self.open_external_tab(
            TabKind::CustomThemeToml {
                path: path.clone(),
                stem,
            },
            &rel_display,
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
            self.leave_vim_insert_and_seal_undo();
            self.active_tab = pos;
            self.focus = FocusPane::Center;
            self.narrow_overlay_pane = None;
            return Ok(());
        }
        let session = DocSession::open_external_file(path, display_name, Mode::Source)?;
        self.leave_vim_insert_and_seal_undo();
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
        Ok(())
    }

    pub fn reload_config_and_theme(
        &mut self,
        prefer_config_over_cli: bool,
    ) -> io::Result<Option<String>> {
        let Some(dir) = self.config_dir.clone() else {
            return Ok(None);
        };
        self.refresh_custom_theme_stems();
        let cfg = hortus_config::read_tui_config_from_config(&dir)?;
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
        let needs_normalize =
            next_keymap != self.keymap || next_keymap == crate::workspace::Keymap::Vim;
        if next_keymap != self.keymap {
            self.leave_vim_insert_and_seal_undo();
            self.keymap = next_keymap;
            self.vim.reset_for_keymap(next_keymap);
        }
        let resolved = resolve_theme_from_config(
            self.cli_theme_override.as_deref(),
            self.tui_config.theme.as_deref(),
            Some(&dir),
        );
        if needs_normalize {
            self.normalize_tabs_for_keymap();
        }
        let warning = resolved
            .warning
            .as_deref()
            .map(|detail| format_theme_warning(self.lang, detail));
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
        let next_mouse = self.tui_config.mouse.unwrap_or(true);
        if next_mouse != self.mouse_enabled {
            self.mouse_enabled = next_mouse;
            self.pending_mouse_toggle = Some(next_mouse);
        }
        self.reload_settings_profiles();
        self.rebuild_quick_open_entries();
        self.config_watch_fingerprint = self.capture_config_watch_fingerprint();
        Ok(warning)
    }
}
