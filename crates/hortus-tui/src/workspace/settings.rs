// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings dialog state, unified `[tui]` patching, and non-blocking in-memory connection tests.

use crate::doc::Mode;
use crate::i18n::{Key, Lang, format_models_ok, format_theme_warning, localized_api_error, tr};
use crate::theme::{THEME_FAMILIES, resolve_theme};
use crate::tty::Proto;
use crate::ui::SingleLineInput;
use crate::workspace::agent::is_local_http_endpoint;
use crate::workspace::{Keymap, Workspace};
use hortus_agent::ProxyPolicy;
use hortus_agent::api::{
    ApiCancellation, ApiConnectionConfig, ApiError, ApiFormat, ApiTimeouts, list_api_models,
};
use hortus_config::TuiConfigPatch;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const MCP_SNIPPET: &str = r#"{"mcpServers":{"hortus":{"command":"hortus","args":["mcp"]}}}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Editor,
    Agent,
}

impl SettingsTab {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "appearance" => Ok(Self::Appearance),
            "editor" => Ok(Self::Editor),
            "agent" => Ok(Self::Agent),
            other => Err(format!(
                "invalid --open-settings value {other}; expected appearance, editor, or agent"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentField {
    BaseUrl,
    ApiKey,
}

#[derive(Clone, Debug)]
pub enum SettingsProfileKind {
    Api {
        format: ApiFormat,
        base_url: String,
        model: String,
    },
    Cli {
        command: String,
    },
}

#[derive(Clone, Debug)]
pub struct SettingsAgentProfile {
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub kind: SettingsProfileKind,
}

pub struct ConnTestOutcome {
    pub test_gen: u64,
    pub result: Result<usize, ApiError>,
}

pub struct PendingConnTest {
    pub test_gen: u64,
    pub cancel: ApiCancellation,
    pub rx: Receiver<ConnTestOutcome>,
}

pub struct SettingsState {
    pub open: bool,
    pub tab: SettingsTab,
    pub selected_row: usize,
    pub scroll_offset: usize,
    pub editing_field: Option<AgentField>,
    pub show_api_key: bool,
    pub active_profile_idx: usize,
    pub profiles: Vec<SettingsAgentProfile>,
    pub base_url_draft: SingleLineInput,
    pub api_key_draft: SingleLineInput,
    pub feedback: Option<String>,
    pub next_conn_test_gen: u64,
    pub pending_conn_test: Option<PendingConnTest>,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            open: false,
            tab: SettingsTab::Appearance,
            selected_row: 0,
            scroll_offset: 0,
            editing_field: None,
            show_api_key: false,
            active_profile_idx: 0,
            profiles: Vec::new(),
            base_url_draft: SingleLineInput::default(),
            api_key_draft: SingleLineInput::default(),
            feedback: None,
            next_conn_test_gen: 0,
            pending_conn_test: None,
        }
    }
}

impl SettingsState {
    pub fn cancel_connection_test(&mut self) {
        if let Some(pending) = self.pending_conn_test.take() {
            pending.cancel.cancel();
        }
    }

    pub fn is_testing_connection(&self) -> bool {
        self.pending_conn_test.is_some()
    }
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        self.cancel_connection_test();
    }
}

pub trait ApiConnectionTester: Send + Sync {
    fn test_connection(
        &self,
        connection: ApiConnectionConfig,
        model: String,
        cancel: ApiCancellation,
    ) -> Result<usize, ApiError>;
}

pub struct LiveApiConnectionTester;

impl ApiConnectionTester for LiveApiConnectionTester {
    fn test_connection(
        &self,
        mut connection: ApiConnectionConfig,
        _model: String,
        cancel: ApiCancellation,
    ) -> Result<usize, ApiError> {
        if is_local_http_endpoint(&connection.base_url) {
            connection.proxy = ProxyPolicy::ForceDirect;
        }
        list_api_models(connection, cancel).map(|res| res.models.len())
    }
}

pub fn current_family_variant(slug: &str, dark: bool) -> Option<&'static str> {
    for (_, _, d, l) in THEME_FAMILIES {
        if slug == d || slug == l {
            return Some(if dark { d } else { l });
        }
    }
    None
}

impl Workspace {
    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.leave_vim_insert_and_seal_undo();
        self.settings.open = true;
        self.settings.tab = tab;
        self.settings.selected_row = 0;
        self.settings.scroll_offset = 0;
        self.settings.editing_field = None;
        self.settings.feedback = None;
        self.refresh_custom_theme_stems();
        self.reload_settings_profiles();
        if tab == SettingsTab::Agent {
            self.sync_settings_profile_idx_to_active();
            self.load_active_profile_drafts();
        }
    }

    pub fn switch_settings_tab(&mut self, tab: SettingsTab) {
        match self.settings.editing_field.take() {
            Some(AgentField::BaseUrl) => self.settings.base_url_draft.rollback_edit(),
            Some(AgentField::ApiKey) => self.settings.api_key_draft.rollback_edit(),
            None => {}
        }
        self.settings.tab = tab;
        self.settings.selected_row = 0;
        self.settings.scroll_offset = 0;
        self.settings.feedback = None;
        if self.settings.open && tab == SettingsTab::Agent {
            self.sync_settings_profile_idx_to_active();
            self.load_active_profile_drafts();
        }
    }

    fn patch_tui_config(&mut self, patch: TuiConfigPatch) {
        if self.config_vault_isolated {
            self.settings.feedback = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return;
        }
        if let Some(store) = self.config_store.as_ref() {
            self.settings.feedback = match store.save_tui_config(&patch) {
                Ok(saved) => {
                    self.tui_config = saved;
                    Some(tr(self.lang, Key::SettingsSavedConfig).to_owned())
                }
                Err(_) => Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned()),
            };
        }
    }

    pub fn apply_theme_slug(&mut self, slug: &str) {
        self.cli_theme_override = None;
        let resolved = resolve_theme(Some(slug), self.config_dir.as_deref());
        self.palette = resolved.palette;
        self.pending_raster_clear = true;
        self.tui_config.theme = Some(slug.to_owned());
        self.patch_tui_config(TuiConfigPatch {
            theme: Some(slug.to_owned()),
            ..Default::default()
        });
        if let Some(detail) = resolved.warning.as_deref() {
            self.settings.feedback = Some(format_theme_warning(self.lang, detail));
        }
        self.config_watch_fingerprint = self.capture_config_watch_fingerprint();
    }

    pub fn step_settings_theme(&mut self, dir: isize) {
        let total = THEME_FAMILIES.len() + 1 + self.custom_theme_stems.len();
        if total == 0 {
            return;
        }
        let cur = if self.palette.ansi {
            THEME_FAMILIES.len()
        } else if let Some(stem) = self.active_custom_theme_stem() {
            self.custom_theme_stems
                .iter()
                .position(|s| s.eq_ignore_ascii_case(&stem))
                .map(|idx| THEME_FAMILIES.len() + 1 + idx)
                .unwrap_or(0)
        } else {
            THEME_FAMILIES
                .iter()
                .position(|(_, _, d, l)| self.palette.slug == *d || self.palette.slug == *l)
                .unwrap_or(0)
        };
        let next = ((cur as isize + dir).rem_euclid(total as isize)) as usize;
        if next < THEME_FAMILIES.len() {
            let (_, _, d, l) = THEME_FAMILIES[next];
            self.apply_theme_slug(if self.palette.dark { d } else { l });
        } else if next == THEME_FAMILIES.len() {
            self.apply_theme_slug("ansi");
        } else {
            let custom_idx = next - THEME_FAMILIES.len() - 1;
            if let Some(stem) = self.custom_theme_stems.get(custom_idx).cloned() {
                self.apply_theme_slug(&stem);
            }
        }
    }

    pub fn toggle_theme_dark_light(&mut self, dark: bool) {
        if self.palette.ansi {
            self.settings.feedback = Some(tr(self.lang, Key::SettingsAnsiColorModeHint).to_owned());
            return;
        }
        if self.active_custom_theme_stem().is_some() {
            if let Some(paired) = self.find_paired_custom_theme(dark) {
                self.apply_theme_slug(&paired);
            } else if self.palette.dark != dark {
                self.settings.feedback =
                    Some(tr(self.lang, Key::SettingsCustomThemeNoVariants).to_owned());
            }
            return;
        }
        if let Some(variant) = current_family_variant(&self.palette.slug, dark) {
            self.apply_theme_slug(variant);
        }
    }

    pub fn apply_default_mode(&mut self, mode: Mode) {
        let mode = crate::workspace::normalize_mode_for_keymap(mode, self.keymap);
        let key = match mode {
            Mode::Read => "read",
            Mode::Edit => "edit",
            Mode::Source => "source",
        };
        self.cli_mode_override = None;
        self.leave_vim_insert_and_seal_undo();
        let is_raw_config = matches!(
            self.active_tab_ref().kind,
            crate::workspace::TabKind::ConfigToml { .. }
                | crate::workspace::TabKind::CustomThemeToml { .. }
        );
        if !is_raw_config {
            let s = self.active_session_mut();
            s.mode = mode;
            s.collapsed_drawer = None;
            s.expanded_drawer = None;
            s.active_table_cell = None;
            s.free_scroll = false;
            s.pending_table_space = None;
            if mode == Mode::Edit {
                s.sanitize_edit_cursor_landing();
            }
        }
        self.tui_config.default_mode = Some(key.to_owned());
        self.patch_tui_config(TuiConfigPatch {
            default_mode: Some(key.to_owned()),
            ..Default::default()
        });
    }

    pub fn apply_graphics_protocol(&mut self, proto: Proto) {
        let key = match proto {
            Proto::Kitty => "kitty_unicode",
            Proto::Ascii => "ascii",
        };
        self.cli_proto_override = None;
        self.proto = proto;
        self.pending_raster_clear = true;
        self.tui_config.graphics_protocol = Some(key.to_owned());
        self.patch_tui_config(TuiConfigPatch {
            graphics_protocol: Some(key.to_owned()),
            ..Default::default()
        });
    }

    pub fn apply_osc66_scale(&mut self, enabled: bool) {
        self.osc66_enabled = enabled;
        self.pending_raster_clear = true;
        self.tui_config.osc66_heading_scale = Some(enabled);
        self.patch_tui_config(TuiConfigPatch {
            osc66_heading_scale: Some(enabled),
            ..Default::default()
        });
    }

    pub fn apply_keymap(&mut self, keymap: Keymap) {
        let value = keymap.as_config_str();
        self.leave_vim_insert_and_seal_undo();
        self.keymap = keymap;
        self.cli_keymap_override = None;
        self.vim.reset_for_keymap(keymap);
        self.normalize_tabs_for_keymap();
        self.tui_config.keymap = Some(value.to_owned());
        self.patch_tui_config(TuiConfigPatch {
            keymap: Some(value.to_owned()),
            ..Default::default()
        });
    }

    pub fn apply_language(&mut self, lang: Lang) {
        let value = match lang {
            Lang::En => "en",
            Lang::Zh => "zh",
        };
        self.lang = lang;
        self.cli_lang_override = None;
        self.tui_config.language = Some(value.to_owned());
        self.patch_tui_config(TuiConfigPatch {
            language: Some(value.to_owned()),
            ..Default::default()
        });
        self.reload_settings_profiles();
        self.rebuild_quick_open_entries();
    }

    pub fn toggle_language(&mut self) {
        let next = match self.lang {
            Lang::En => Lang::Zh,
            Lang::Zh => Lang::En,
        };
        self.apply_language(next);
    }

    /// Starts a non-blocking background connection test against the in-memory drafts.
    /// Never persists or overwrites `secret_store`.
    pub fn test_settings_connection(&mut self) {
        let Some(profile) = self
            .settings
            .profiles
            .get(self.settings.active_profile_idx)
            .cloned()
        else {
            return;
        };
        let SettingsProfileKind::Api {
            format,
            base_url,
            model,
        } = profile.kind
        else {
            return;
        };
        self.settings.cancel_connection_test();
        let draft_url = self.settings.base_url_draft.as_str().trim();
        let url_to_test = if draft_url.is_empty() {
            base_url
        } else {
            draft_url.to_owned()
        };
        let api_key = self.settings.api_key_draft.as_str().trim().to_owned();
        let conn = ApiConnectionConfig {
            format,
            base_url: url_to_test,
            api_key,
            proxy: ProxyPolicy::Follow,
            timeouts: ApiTimeouts::default(),
        };
        self.settings.next_conn_test_gen += 1;
        let test_gen = self.settings.next_conn_test_gen;
        let cancel = ApiCancellation::new();
        let cancel_worker = cancel.clone();
        let tester = Arc::clone(&self.api_tester);
        let (tx, rx) = mpsc::channel();
        self.settings.pending_conn_test = Some(PendingConnTest {
            test_gen,
            cancel,
            rx,
        });
        self.settings.feedback = Some(tr(self.lang, Key::SettingsTestingConnection).to_owned());

        let spawn_res = std::thread::Builder::new()
            .name("hortus-tui-conn-test".into())
            .spawn(move || {
                let result = tester.test_connection(conn, model, cancel_worker);
                let _ = tx.send(ConnTestOutcome { test_gen, result });
            });
        if spawn_res.is_err() {
            self.settings.pending_conn_test = None;
            self.settings.feedback =
                Some(localized_api_error(self.lang, ApiError::NetworkError).to_owned());
        }
    }

    /// Non-blockingly polls any active Settings connection test; returns `true` if updated.
    pub fn poll_settings_connection(&mut self) -> bool {
        let Some(pending) = self.settings.pending_conn_test.as_ref() else {
            return false;
        };
        let active_gen = pending.test_gen;
        match pending.rx.try_recv() {
            Ok(outcome) => {
                self.settings.pending_conn_test = None;
                if outcome.test_gen == active_gen {
                    self.settings.feedback = Some(match outcome.result {
                        Ok(count) => format_models_ok(self.lang, count),
                        Err(err) => localized_api_error(self.lang, err).to_owned(),
                    });
                    return true;
                }
                false
            }
            Err(TryRecvError::Disconnected) => {
                self.settings.pending_conn_test = None;
                self.settings.feedback =
                    Some(localized_api_error(self.lang, ApiError::NetworkError).to_owned());
                true
            }
            Err(TryRecvError::Empty) => false,
        }
    }

    pub fn copy_mcp_config(&mut self) {
        let ok = self.copy_to_clipboard(MCP_SNIPPET);
        self.settings.feedback = Some(
            tr(
                self.lang,
                if ok {
                    Key::SettingsMcpCopied
                } else {
                    Key::StatusClipboardTruncated
                },
            )
            .to_owned(),
        );
    }
}
