// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings Agent profile ordering, active selection/persistence, and endpoint/key saving.

use crate::i18n::{Key, tr};
use crate::workspace::agent::{ConfiguredProfile, EffortLevel, canonical_api_profile_name};
use crate::workspace::{
    AgentField, SettingsAgentProfile, SettingsProfileKind, SettingsTab, Workspace,
};
use hortus_agent::api::ApiFormat;
use hortus_config::{API_PROVIDER_PRESETS, ApiAgentProfile};

impl Workspace {
    pub(crate) fn sync_settings_profile_idx_to_active(&mut self) {
        if let Some(pos) = self
            .settings
            .profiles
            .iter()
            .position(|p| p.id == self.agent.selected_profile_id)
        {
            self.settings.active_profile_idx = pos;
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

        // User-configured profiles always appear first (deduplicated across pools).
        for cli in &saved_cli {
            if seen_ids.insert(cli.id.clone()) {
                profiles.push(SettingsAgentProfile {
                    id: cli.id.clone(),
                    name: cli.name.clone(),
                    configured: true,
                    kind: SettingsProfileKind::Cli {
                        command: cli.command.clone(),
                    },
                });
            }
        }
        for saved in &saved_api {
            if !seen_ids.insert(saved.id.clone()) {
                continue;
            }
            let name = match saved.id.as_str() {
                "anthropic" => tr(self.lang, Key::SettingsProfileAnthropic).to_owned(),
                "openai" => tr(self.lang, Key::SettingsProfileOpenAi).to_owned(),
                _ => saved.name.clone(),
            };
            let format = if saved.format == "anthropic" {
                ApiFormat::Anthropic
            } else {
                ApiFormat::OpenAi
            };
            profiles.push(SettingsAgentProfile {
                id: saved.id.clone(),
                name,
                configured: true,
                kind: SettingsProfileKind::Api {
                    format,
                    base_url: saved.base_url.clone(),
                    model: saved.model.clone(),
                },
            });
        }

        // Unconfigured built-in API presets follow after configured profiles.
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
            if seen_ids.contains(preset.id) {
                continue;
            }
            seen_ids.insert(preset.id.to_owned());
            let name = match preset.id {
                "anthropic" => tr(self.lang, Key::SettingsProfileAnthropic).to_owned(),
                "openai" => tr(self.lang, Key::SettingsProfileOpenAi).to_owned(),
                _ => preset.display_name.to_owned(),
            };
            let format = match preset.format {
                "anthropic" => ApiFormat::Anthropic,
                _ => ApiFormat::OpenAi,
            };
            profiles.push(SettingsAgentProfile {
                id: preset.id.into(),
                name,
                configured: false,
                kind: SettingsProfileKind::Api {
                    format,
                    base_url: preset.base_url.into(),
                    model: preset
                        .models
                        .first()
                        .map(|m| (*m).into())
                        .unwrap_or_default(),
                },
            });
        }

        self.settings.profiles = profiles;
        self.refresh_agent_catalog_from(saved_api, saved_cli, saved_default);
        if self.settings.open && self.settings.tab == SettingsTab::Agent {
            self.sync_settings_profile_idx_to_active();
        }
        if self.settings.active_profile_idx >= self.settings.profiles.len() {
            self.settings.active_profile_idx = 0;
        }
        if self.settings.open && self.settings.tab == SettingsTab::Agent {
            self.load_active_profile_drafts();
        }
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
        let Some(profile) = self.settings.profiles.get(idx).cloned() else {
            return;
        };
        match self.settings.editing_field.take() {
            Some(AgentField::BaseUrl) => self.settings.base_url_draft.rollback_edit(),
            Some(AgentField::ApiKey) => self.settings.api_key_draft.rollback_edit(),
            None => {}
        }
        self.settings.cancel_connection_test();
        self.settings.active_profile_idx = idx;
        self.settings.feedback = None;
        self.load_active_profile_drafts();
        if profile.configured {
            self.activate_agent_profile(&profile.id);
        }
    }

    pub(crate) fn persist_agent_default_profile(&mut self, profile_id: &str) {
        if self.config_vault_isolated {
            return;
        }
        if let Some(store) = self.config_store.as_ref() {
            let _ = store.save_agent_default_profile(profile_id);
        }
        self.config_watch_fingerprint = self.capture_config_watch_fingerprint();
    }

    pub fn activate_agent_profile(&mut self, profile_id: &str) {
        let prev_profile = self.agent.selected_profile_id.clone();
        self.agent.selected_profile_id = profile_id.to_owned();
        if let Some(profile) = self
            .agent
            .profiles
            .iter()
            .find(|p| p.id() == profile_id)
            .cloned()
        {
            match profile {
                ConfiguredProfile::Api(api) => {
                    self.agent.selected_model_id = api.model;
                    self.agent.effort = EffortLevel::from_option(api.reasoning_effort.as_deref());
                }
                ConfiguredProfile::Cli(cli) => {
                    self.agent.selected_model_id = self
                        .agent
                        .cli_controls
                        .get(&cli.id)
                        .and_then(|ctrl| {
                            ctrl.current_model_id
                                .clone()
                                .or_else(|| ctrl.models.first().map(|m| m.id.clone()))
                        })
                        .unwrap_or_default();
                }
            }
        }
        if prev_profile != profile_id {
            self.cancel_pending_snapshot(true, false);
            self.agent.cancel_models_refresh();
            self.agent.models_refreshed = false;
            self.agent.preconnect_failed_fp = None;
            self.close_backend_and_finish_history();
            self.cleanup_empty_ready_history_session();
        }
        self.persist_agent_default_profile(profile_id);
        self.sync_settings_profile_idx_to_active();
        if prev_profile != profile_id {
            self.maybe_preconnect_agent();
        }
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
                    slot.configured = true;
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
                self.activate_agent_profile(&profile.id);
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
        let Some(profile) = self
            .settings
            .profiles
            .get(self.settings.active_profile_idx)
            .cloned()
        else {
            return false;
        };
        let SettingsProfileKind::Api {
            format,
            base_url,
            model,
        } = profile.kind.clone()
        else {
            return false;
        };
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
                if !profile.configured
                    && !self.config_vault_isolated
                    && let Some(store) = self.config_store.as_ref()
                {
                    let draft_url = self.settings.base_url_draft.as_str().trim();
                    let effective_url = if draft_url.is_empty() {
                        base_url
                    } else {
                        draft_url.to_owned()
                    };
                    let api_profile = ApiAgentProfile {
                        id: id.clone(),
                        name: canonical_api_profile_name(&id, &profile.name),
                        format: match format {
                            ApiFormat::Anthropic => "anthropic",
                            ApiFormat::OpenAi => "openai",
                        }
                        .into(),
                        base_url: effective_url,
                        model,
                        proxy: None,
                        reasoning_effort: None,
                        temperature: None,
                        max_tokens: None,
                        max_steps: None,
                    };
                    if store
                        .update_api_agent_profile_base_url(&api_profile)
                        .is_ok()
                    {
                        if let Some(slot) = self
                            .settings
                            .profiles
                            .get_mut(self.settings.active_profile_idx)
                        {
                            slot.configured = true;
                        }
                        self.sync_agent_profiles_from_config();
                        self.activate_agent_profile(&id);
                    }
                } else if profile.configured {
                    self.activate_agent_profile(&id);
                }
                self.settings.feedback = Some(tr(self.lang, Key::SettingsSavedKey).to_owned());
                true
            }
            Err(_) => {
                self.settings.feedback = Some(tr(self.lang, Key::SettingsKeySaveFailed).to_owned());
                false
            }
        }
    }

    pub(crate) fn invalidate_agent_profile_backend(&mut self, profile_id: &str) {
        if self
            .agent
            .backend
            .as_ref()
            .is_some_and(|b| b.profile_id() == profile_id)
        {
            self.close_backend_and_finish_history();
            self.cleanup_empty_ready_history_session();
        }
        if self
            .agent
            .cli_start
            .as_ref()
            .is_some_and(|p| p.profile_id == profile_id)
        {
            self.agent.cancel_pending_cli_start();
            self.finish_history_turn_if_running();
            self.cleanup_empty_ready_history_session();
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
            self.agent.preconnect_failed_fp = None;
        }
    }
}
