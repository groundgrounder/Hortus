// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings dialog state, unified `[tui]` patching, and non-blocking in-memory connection tests.

use crate::doc::Mode;
use crate::i18n::{Key, Lang, format_models_ok, localized_api_error, tr};
use crate::theme::{THEME_FAMILIES, resolve_theme};
use crate::tty::Proto;
use crate::ui::SingleLineInput;
use crate::workspace::agent::{canonical_api_profile_name, is_local_http_endpoint};
use crate::workspace::{Keymap, Workspace};
use hortus_agent::ProxyPolicy;
use hortus_agent::api::{
    ApiCancellation, ApiConnectionConfig, ApiError, ApiFormat, ApiTimeouts, list_api_models,
};
use hortus_config::{API_PROVIDER_PRESETS, ApiAgentProfile, TuiConfigPatch};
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

pub fn current_family_variant(slug: &str, dark: bool) -> &'static str {
    for (_, _, d, l) in THEME_FAMILIES {
        if slug == d || slug == l {
            return if dark { d } else { l };
        }
    }
    if dark {
        THEME_FAMILIES[0].2
    } else {
        THEME_FAMILIES[0].3
    }
}

impl Workspace {
    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.leave_vim_insert_and_seal_undo();
        self.settings.open = true;
        self.settings.tab = tab;
        self.settings.selected_row = 0;
        self.settings.editing_field = None;
        self.settings.feedback = None;
        self.reload_settings_profiles();
    }

    pub fn switch_settings_tab(&mut self, tab: SettingsTab) {
        match self.settings.editing_field.take() {
            Some(AgentField::BaseUrl) => self.settings.base_url_draft.rollback_edit(),
            Some(AgentField::ApiKey) => self.settings.api_key_draft.rollback_edit(),
            None => {}
        }
        self.settings.tab = tab;
        self.settings.selected_row = 0;
        self.settings.feedback = None;
        if self.settings.open && tab == SettingsTab::Agent {
            self.load_active_profile_drafts();
        }
    }

    pub fn reload_settings_profiles(&mut self) {
        let (saved_api, saved_cli, saved_default) = match self.read_agent_profiles_from_config() {
            Some(data) => data,
            None => {
                if self.config_store.is_some() && !self.settings.profiles.is_empty() {
                    if self.settings.open && self.settings.tab == SettingsTab::Agent {
                        self.load_active_profile_drafts();
                    }
                    return;
                }
                (Vec::new(), Vec::new(), None)
            }
        };

        let mut profiles = Vec::new();
        let mut seen_ids = std::collections::BTreeSet::new();
        // Present canonical order starting with Anthropic and OpenAI, then all remaining presets.
        let preset_order: Vec<&hortus_config::ApiProviderPreset> = ["anthropic", "openai"]
            .into_iter()
            .filter_map(|id| API_PROVIDER_PRESETS.iter().find(|p| p.id == id))
            .chain(
                API_PROVIDER_PRESETS
                    .iter()
                    .filter(|p| p.id != "anthropic" && p.id != "openai"),
            )
            .collect();
        for preset in preset_order {
            seen_ids.insert(preset.id);
            let saved = saved_api.iter().find(|p| p.id == preset.id);
            let name = match preset.id {
                "anthropic" => tr(self.lang, Key::SettingsProfileAnthropic).to_owned(),
                "openai" => tr(self.lang, Key::SettingsProfileOpenAi).to_owned(),
                _ => preset.display_name.to_owned(),
            };
            let format = match saved.map(|p| p.format.as_str()).unwrap_or(preset.format) {
                "anthropic" => ApiFormat::Anthropic,
                _ => ApiFormat::OpenAi,
            };
            profiles.push(SettingsAgentProfile {
                id: preset.id.into(),
                name,
                kind: SettingsProfileKind::Api {
                    format,
                    base_url: saved
                        .map(|p| p.base_url.clone())
                        .unwrap_or_else(|| preset.base_url.into()),
                    model: saved
                        .map(|p| p.model.clone())
                        .or_else(|| preset.models.first().map(|m| (*m).into()))
                        .unwrap_or_default(),
                },
            });
        }
        for extra in &saved_api {
            if seen_ids.contains(extra.id.as_str()) {
                continue;
            }
            let fmt = if extra.format == "anthropic" {
                ApiFormat::Anthropic
            } else {
                ApiFormat::OpenAi
            };
            profiles.push(SettingsAgentProfile {
                id: extra.id.clone(),
                name: extra.name.clone(),
                kind: SettingsProfileKind::Api {
                    format: fmt,
                    base_url: extra.base_url.clone(),
                    model: extra.model.clone(),
                },
            });
        }
        for cli in &saved_cli {
            profiles.push(SettingsAgentProfile {
                id: cli.id.clone(),
                name: cli.name.clone(),
                kind: SettingsProfileKind::Cli {
                    command: cli.command.clone(),
                },
            });
        }
        self.settings.profiles = profiles;
        if self.settings.active_profile_idx >= self.settings.profiles.len() {
            self.settings.active_profile_idx = 0;
        }
        if self.settings.open && self.settings.tab == SettingsTab::Agent {
            self.load_active_profile_drafts();
        }
        self.refresh_agent_catalog_from(saved_api, saved_cli, saved_default);
    }

    pub fn load_active_profile_drafts(&mut self) {
        let Some(profile) = self.settings.profiles.get(self.settings.active_profile_idx) else {
            self.settings.base_url_draft.clear();
            self.settings.api_key_draft.clear();
            return;
        };
        match &profile.kind {
            SettingsProfileKind::Api { base_url, .. } => {
                self.settings.base_url_draft.set(base_url.clone());
                let key = self
                    .secret_store
                    .read_key(&profile.id)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                self.settings.api_key_draft.set(key);
            }
            SettingsProfileKind::Cli { .. } => {
                self.settings.base_url_draft.clear();
                self.settings.api_key_draft.clear();
            }
        }
    }

    pub fn select_settings_profile(&mut self, idx: usize) {
        if idx < self.settings.profiles.len() {
            match self.settings.editing_field.take() {
                Some(AgentField::BaseUrl) => self.settings.base_url_draft.rollback_edit(),
                Some(AgentField::ApiKey) => self.settings.api_key_draft.rollback_edit(),
                None => {}
            }
            self.settings.cancel_connection_test();
            self.settings.active_profile_idx = idx;
            self.settings.feedback = None;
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
        self.palette = resolve_theme(Some(slug), self.config_dir.as_deref()).palette;
        self.pending_raster_clear = true;
        self.tui_config.theme = Some(slug.to_owned());
        self.patch_tui_config(TuiConfigPatch {
            theme: Some(slug.to_owned()),
            ..Default::default()
        });
    }

    pub fn toggle_theme_dark_light(&mut self, dark: bool) {
        if self.palette.ansi {
            self.settings.feedback = Some(tr(self.lang, Key::SettingsAnsiColorModeHint).to_owned());
            return;
        }
        self.apply_theme_slug(current_family_variant(&self.palette.slug, dark));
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

    pub fn save_settings_base_url(&mut self) -> bool {
        let Some(profile) = self
            .settings
            .profiles
            .get(self.settings.active_profile_idx)
            .cloned()
        else {
            return false;
        };
        let SettingsProfileKind::Api { format, model, .. } = profile.kind else {
            return false;
        };
        let url = self.settings.base_url_draft.as_str().trim().to_owned();
        let format_str = match format {
            ApiFormat::Anthropic => "anthropic",
            ApiFormat::OpenAi => "openai",
        };
        let api_profile = ApiAgentProfile {
            id: profile.id.clone(),
            name: canonical_api_profile_name(&profile.id, &profile.name),
            format: format_str.into(),
            base_url: url.clone(),
            model: model.clone(),
            proxy: None,
            reasoning_effort: None,
            temperature: None,
            max_tokens: None,
            max_steps: None,
        };
        if self.config_vault_isolated {
            self.settings.feedback = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return false;
        }
        let Some(store) = self.config_store.as_ref() else {
            self.settings.feedback = Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
            return false;
        };
        match store.update_api_agent_profile_base_url(&api_profile) {
            Ok(()) => {
                if let Some(slot) = self
                    .settings
                    .profiles
                    .get_mut(self.settings.active_profile_idx)
                {
                    slot.kind = SettingsProfileKind::Api {
                        format,
                        base_url: url.clone(),
                        model,
                    };
                }
                self.settings.base_url_draft.set(url);
                self.settings.base_url_draft.commit_edit();
                self.invalidate_agent_profile_backend(&profile.id);
                self.sync_agent_profiles_from_config();
                self.settings.feedback = Some(tr(self.lang, Key::SettingsSavedConfig).to_owned());
                true
            }
            Err(err) if err.to_string() == "agent.invalid_config" => {
                self.settings.feedback = Some(tr(self.lang, Key::SettingsInvalidUrl).to_owned());
                false
            }
            Err(_) => {
                self.settings.feedback =
                    Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
                false
            }
        }
    }

    pub fn save_settings_api_key(&mut self) -> bool {
        let Some(profile) = self.settings.profiles.get(self.settings.active_profile_idx) else {
            return false;
        };
        if !matches!(profile.kind, SettingsProfileKind::Api { .. }) {
            return false;
        }
        let id = profile.id.clone();
        let key = self.settings.api_key_draft.as_str().trim().to_owned();
        if key.is_empty() {
            return match self.secret_store.delete_key(&id) {
                Ok(()) => {
                    self.settings.api_key_draft.clear();
                    self.settings.api_key_draft.commit_edit();
                    self.invalidate_agent_profile_backend(&id);
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsKeyCleared).to_owned());
                    true
                }
                Err(_) => {
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsKeySaveFailed).to_owned());
                    false
                }
            };
        }
        match self.secret_store.save_key(&id, &key) {
            Ok(()) => {
                self.agent.record_secret(&key);
                self.settings.api_key_draft.set(key);
                self.settings.api_key_draft.commit_edit();
                self.invalidate_agent_profile_backend(&id);
                self.settings.feedback = Some(tr(self.lang, Key::SettingsSavedKey).to_owned());
                true
            }
            Err(_) => {
                self.settings.feedback = Some(tr(self.lang, Key::SettingsKeySaveFailed).to_owned());
                false
            }
        }
    }

    fn invalidate_agent_profile_backend(&mut self, profile_id: &str) {
        if self
            .agent
            .backend
            .as_ref()
            .is_some_and(|b| b.profile_id() == profile_id)
        {
            self.close_backend_and_finish_history();
        }
        if self
            .agent
            .cli_start
            .as_ref()
            .is_some_and(|p| p.profile_id == profile_id)
        {
            self.agent.cancel_pending_cli_start();
            self.finish_history_turn_if_running();
        }
        if self
            .agent
            .pending_models_refresh
            .as_ref()
            .is_some_and(|p| p.profile_id == profile_id)
        {
            self.agent.cancel_models_refresh();
        }
        if self.agent.selected_profile_id == profile_id {
            self.agent.models_refresh_gen = self.agent.models_refresh_gen.wrapping_add(1);
            self.agent.models_refreshed = false;
        }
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
        self.pending_clipboard_osc52 = Some(MCP_SNIPPET.to_owned());
        self.settings.feedback = Some(tr(self.lang, Key::SettingsMcpCopied).to_owned());
    }
}
