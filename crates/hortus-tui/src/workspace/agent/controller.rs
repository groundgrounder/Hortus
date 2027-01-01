// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Dual-pool Agent catalog sync, history snapshot gating, and turn submission (`S1`).

use crate::i18n::{Key, tr};
use crate::workspace::Workspace;
use crate::workspace::agent::catalog::{collect_cli_sensitive_env_values, match_cli_thought_level};
use crate::workspace::agent::{
    ActiveBackend, AgentMessage, ConfiguredProfile, ConnectionFingerprint, EffortLevel,
    build_api_connection, build_model_options, is_local_http_endpoint, localized_api_error,
    localized_runtime_error, merge_configured_profiles, redact_secrets,
};
use hortus_agent::TurnInput;
use hortus_agent::api::{ApiError, ApiSessionConfig};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_history::SessionState;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

impl Workspace {
    pub(crate) fn collect_all_known_secrets(&mut self) -> Vec<String> {
        let mut extra = Vec::new();
        for profile in &self.agent.profiles {
            match profile {
                ConfiguredProfile::Api(api) => {
                    if let Ok(Some(k)) = self.secret_store.read_key(&api.id)
                        && !k.trim().is_empty()
                    {
                        extra.push(k);
                    }
                }
                ConfiguredProfile::Cli(cli) => {
                    extra.extend(collect_cli_sensitive_env_values(cli));
                }
            }
        }
        for s in extra {
            self.agent.record_secret(&s);
        }
        self.agent.all_active_secrets()
    }

    pub(crate) fn refresh_agent_catalog_from(
        &mut self,
        saved_api: Vec<ApiAgentProfile>,
        saved_cli: Vec<AgentProfile>,
        saved_default: Option<String>,
    ) {
        let prev_selected = self.agent.selected_profile_id.clone();
        let had_selection = self
            .agent
            .profiles
            .iter()
            .any(|p| p.id() == self.agent.selected_profile_id);
        let profiles = merge_configured_profiles(saved_api, saved_cli);
        let cached = self.models_store.read_all().unwrap_or_default();
        let options = build_model_options(&profiles, &cached, &self.agent.cli_controls);

        let keep_existing = had_selection
            && profiles
                .iter()
                .any(|p| p.id() == self.agent.selected_profile_id);
        if !keep_existing {
            let chosen = saved_default
                .as_deref()
                .and_then(|id| profiles.iter().find(|p| p.id() == id))
                .or_else(|| profiles.first());
            if let Some(profile) = chosen {
                self.agent.selected_profile_id = profile.id().to_owned();
                match profile {
                    ConfiguredProfile::Api(api) => {
                        self.agent.selected_model_id = api.model.clone();
                        self.agent.effort =
                            EffortLevel::from_option(api.reasoning_effort.as_deref());
                    }
                    ConfiguredProfile::Cli(cli) => {
                        self.agent.selected_model_id = self
                            .agent
                            .cli_controls
                            .get(&cli.id)
                            .filter(|ctrl| !ctrl.models.is_empty())
                            .and_then(|ctrl| {
                                ctrl.current_model_id
                                    .clone()
                                    .filter(|id| ctrl.models.iter().any(|m| &m.id == id))
                                    .or_else(|| Some(ctrl.models[0].id.clone()))
                            })
                            .unwrap_or_default();
                    }
                }
            }
        } else if let Some(ConfiguredProfile::Api(api)) = profiles
            .iter()
            .find(|p| p.id() == self.agent.selected_profile_id)
            && !options
                .iter()
                .any(|o| o.profile_id == api.id && o.model_id == self.agent.selected_model_id)
        {
            self.agent.selected_model_id = api.model.clone();
        }
        self.agent.profiles = profiles;
        self.agent.model_options = options;

        let selection_changed = self.agent.selected_profile_id != prev_selected;
        if selection_changed {
            self.cancel_pending_snapshot(true, false);
        }
        let backend_stale = self.agent.backend.as_ref().is_some_and(|backend| {
            let Some(new_profile) = self
                .agent
                .profiles
                .iter()
                .find(|p| p.id() == backend.profile_id())
            else {
                return true;
            };
            if ConnectionFingerprint::from_profile(new_profile) != *backend.fingerprint() {
                return true;
            }
            if matches!(backend, ActiveBackend::Api { .. }) {
                let live_key = self
                    .secret_store
                    .read_key(backend.profile_id())
                    .ok()
                    .flatten()
                    .filter(|k| !k.trim().is_empty())
                    .unwrap_or_default();
                return live_key != backend.secret_key();
            }
            false
        });
        if backend_stale {
            self.close_backend_and_finish_history();
            self.cleanup_empty_ready_history_session();
        }

        let cli_start_stale = self.agent.cli_start.as_ref().is_some_and(|pending| {
            let Some(new_profile) = self
                .agent
                .profiles
                .iter()
                .find(|p| p.id() == pending.profile_id)
            else {
                return true;
            };
            ConnectionFingerprint::from_profile(new_profile) != pending.fingerprint
        });
        if cli_start_stale {
            self.agent.cancel_pending_cli_start();
            self.finish_history_turn_if_running();
            self.cleanup_empty_ready_history_session();
        }

        if let Some(failed_fp) = self.agent.preconnect_failed_fp.as_ref() {
            let current_fp = self
                .agent
                .active_profile()
                .map(ConnectionFingerprint::from_profile);
            if selection_changed || current_fp.as_ref() != Some(failed_fp) {
                self.agent.preconnect_failed_fp = None;
            }
        }

        let refresh_stale = selection_changed
            || self
                .agent
                .pending_models_refresh
                .as_ref()
                .is_some_and(|pending| {
                    let Some(new_profile) = self
                        .agent
                        .profiles
                        .iter()
                        .find(|p| p.id() == pending.profile_id)
                    else {
                        return true;
                    };
                    ConnectionFingerprint::from_profile(new_profile) != pending.fingerprint
                        || self.live_api_key_digest(new_profile) != Some(pending.secret_digest)
                });
        if refresh_stale {
            self.agent.cancel_models_refresh();
            self.agent.models_refreshed = false;
        }
        self.maybe_preconnect_agent();
    }

    pub(crate) fn read_agent_profiles_from_config(
        &self,
    ) -> Option<(Vec<ApiAgentProfile>, Vec<AgentProfile>, Option<String>)> {
        let store = self.config_store.as_ref()?;
        let saved_api = store.api_agent_profiles().ok()?;
        let editable = store.editable_config().ok()?;
        let saved_default = editable.agent_default_profile.clone();
        let saved_cli = editable.agent_profiles;
        Some((saved_api, saved_cli, saved_default))
    }

    pub(crate) fn sync_agent_profiles_from_config(&mut self) {
        if let Some((saved_api, saved_cli, saved_default)) = self.read_agent_profiles_from_config()
        {
            self.refresh_agent_catalog_from(saved_api, saved_cli, saved_default);
        }
    }

    pub(super) fn rebuild_agent_model_options(&mut self) {
        let cached: BTreeMap<_, _> = self.models_store.read_all().unwrap_or_default();
        self.agent.model_options =
            build_model_options(&self.agent.profiles, &cached, &self.agent.cli_controls);
    }

    pub fn ensure_usable_history_snapshot(&mut self) -> Option<String> {
        let root = self.folder_root().map(Path::to_path_buf)?;
        let root_id = self.folder_root_id();
        if crate::doc::staging::verify_vault_root(&root, root_id).is_err() {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            return None;
        }
        let store = self.history_store.as_ref()?;
        if let Some(sid) = self.history_session_id.clone()
            && let Ok(rec) = store.record(&sid)
            && rec.state.usable()
        {
            return Some(sid);
        }
        if let Some(cfg) = self.config_store.as_ref()
            && cfg.validate_vault(&root).is_err()
        {
            self.history_note = Some(Key::StatusHistorySkippedVault);
            return None;
        }
        let canonical = fs::canonicalize(&root).ok()?;
        match store.begin(&canonical, None) {
            Ok(rec) => {
                self.history_session_id = Some(rec.id.clone());
                self.history_session_created_by_self = true;
                self.history_turn_started = false;
                self.history_note = None;
                Some(rec.id)
            }
            Err(_) => {
                self.history_note = Some(Key::StatusSnapshotUnavailable);
                None
            }
        }
    }

    /// Reads the live API secret *before* finishing/saving the redacted transcript (`S1`).
    pub(crate) fn finish_history_turn_if_running(&mut self) {
        if !self.agent.history_turn_running {
            return;
        }
        self.agent.history_turn_running = false;
        if let (Some(store), Some(sid)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
        ) {
            let secret = self
                .agent
                .backend
                .as_ref()
                .map_or("", ActiveBackend::secret_key);
            let json = self.agent.transcript_json(secret);
            let _ = store.save_transcript_bounded(sid, &json);
            let _ = store.finish(sid, SessionState::Exited, Some(0));
        }
    }

    /// Finalizes the redacted transcript before dropping/closing the backend (`S1` + `W6`).
    pub(crate) fn close_backend_and_finish_history(&mut self) {
        self.agent.cancel_pending_cli_start();
        self.agent.cancel_models_refresh();
        self.agent.finalize_all_thought_timers();
        self.finish_history_turn_if_running();
        self.agent.active_turn = None;
        self.agent.pending_approval = None;
        if let Some(old) = self.agent.backend.take() {
            old.close();
        }
    }

    pub(super) fn spawn_cli_start(
        &mut self,
        cli: AgentProfile,
        root: std::path::PathBuf,
        prompt_text: Option<String>,
        append_messages: bool,
        is_preconnect: bool,
    ) -> bool {
        self.spawn_cli_start_inner(cli, root, prompt_text, append_messages, is_preconnect)
    }

    pub fn send_agent_message(&mut self, raw_text: String) -> bool {
        let text = raw_text.trim().to_owned();
        if text.is_empty() {
            return false;
        }
        if self.agent.active_turn.is_some() || self.snapshot_has_pending_agent_prompt() {
            self.toast = Some(tr(self.lang, Key::AgentErrTurnBusy).to_owned());
            return false;
        }
        if self
            .agent
            .cli_start
            .as_ref()
            .is_some_and(|pending| !pending.is_preconnect || pending.prompt_text.is_some())
        {
            self.toast = Some(tr(self.lang, Key::AgentErrTurnBusy).to_owned());
            return false;
        }
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return false;
        };
        // Preflight profile and API key BEFORE starting any vault snapshot copy.
        let Some(profile) = self.agent.active_profile().cloned() else {
            let msg = tr(self.lang, Key::AgentNoProfile).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), true));
            self.toast = Some(msg);
            return false;
        };
        if let ConfiguredProfile::Api(ref api) = profile {
            let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
            let is_local_keyless = super::catalog::api_format_from_str(&api.format)
                == hortus_agent::api::ApiFormat::OpenAi
                && is_local_http_endpoint(&api.base_url);
            if key_opt.filter(|k| !k.trim().is_empty()).is_none() && !is_local_keyless {
                let notice = tr(self.lang, Key::AgentMissingApiKey).to_owned();
                self.agent
                    .messages
                    .push(AgentMessage::notice(notice.clone(), true));
                self.toast = Some(notice);
                self.agent.scroll_from_bottom = 0;
                return false;
            }
        }
        let target_fp = ConnectionFingerprint::from_profile(&profile);

        // Seamlessly attach the first message to an in-flight compatible CLI preconnect.
        if let ConfiguredProfile::Cli(ref cli) = profile
            && self.agent.cli_start.is_some()
        {
            let compatible = self.agent.cli_start.as_ref().is_some_and(|pending| {
                pending.is_preconnect
                    && pending.prompt_text.is_none()
                    && pending.profile_id == cli.id
                    && pending.fingerprint == target_fp
                    && pending.permission_mode == self.agent.permission_mode
            });
            if compatible {
                if self.history_session_id.is_some()
                    && crate::doc::staging::verify_vault_root(&root, self.folder_root_id()).is_err()
                {
                    self.history_note = Some(Key::StatusSnapshotUnavailable);
                    let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                    self.agent
                        .messages
                        .push(AgentMessage::notice(msg.clone(), false));
                    self.toast = Some(msg);
                    self.agent.scroll_from_bottom = 0;
                    return false;
                }
                let all_secrets = self.collect_all_known_secrets();
                if let Some(pending) = self.agent.cli_start.as_mut() {
                    pending.prompt_text = Some(text.clone());
                    pending.is_preconnect = false;
                }
                if self.agent.draft.as_str().trim() == text.trim() {
                    self.agent.draft.clear();
                }
                self.agent.picker = None;
                let redacted_user = redact_secrets(&text, all_secrets.iter().map(String::as_str));
                self.agent.messages.push(AgentMessage::user(redacted_user));
                let short = self.agent.current_model_short();
                self.agent
                    .messages
                    .push(AgentMessage::assistant(short, self.agent.effort, None));
                self.agent.scroll_from_bottom = 0;
                return true;
            }
            self.agent.cancel_pending_cli_start();
            self.cleanup_empty_ready_history_session();
        } else if self.agent.cli_start.is_some() {
            self.agent.cancel_pending_cli_start();
            self.cleanup_empty_ready_history_session();
        }

        if crate::doc::staging::verify_vault_root(&root, self.folder_root_id()).is_err() {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            self.agent.scroll_from_bottom = 0;
            return false;
        }
        if let Some(cfg) = self.config_store.as_ref()
            && cfg.validate_vault(&root).is_err()
        {
            self.history_note = Some(Key::StatusHistorySkippedVault);
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            self.agent.scroll_from_bottom = 0;
            return false;
        }
        let Some(store) = self.history_store.as_ref() else {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            self.agent.scroll_from_bottom = 0;
            return false;
        };
        if let Some(sid) = self.history_session_id.clone()
            && store.record(&sid).is_ok_and(|rec| rec.state.usable())
        {
            return self.dispatch_agent_message_with_session(text, &sid);
        }
        if let ConfiguredProfile::Cli(ref cli) = profile
            && !self.history_snapshot_pending()
        {
            if let super::preconnect::SnapshotPlan::Unavailable(key) =
                self.build_cli_snapshot_plan(&root)
            {
                self.history_note = Some(key);
                let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                self.agent
                    .messages
                    .push(AgentMessage::notice(msg.clone(), false));
                self.toast = Some(msg);
                self.agent.scroll_from_bottom = 0;
                return false;
            }
            return self.spawn_cli_start(cli.clone(), root, Some(text), true, false);
        }
        let queued = self.start_async_history_snapshot(Some(crate::workspace::PendingAgentTurn {
            text,
            profile_id: profile.id().to_owned(),
            fingerprint: target_fp,
        }));
        if !queued {
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            self.agent.scroll_from_bottom = 0;
        }
        queued
    }

    pub(crate) fn dispatch_agent_message_with_session(
        &mut self,
        text: String,
        session_id: &str,
    ) -> bool {
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return false;
        };
        let Some(profile) = self.agent.active_profile().cloned() else {
            let msg = tr(self.lang, Key::AgentNoProfile).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), true));
            self.toast = Some(msg);
            return false;
        };

        let target_fp = ConnectionFingerprint::from_profile(&profile);
        let backend_mismatch = self
            .agent
            .backend
            .as_ref()
            .is_some_and(|b| b.profile_id() != profile.id() || *b.fingerprint() != target_fp);
        if backend_mismatch {
            self.close_backend_and_finish_history();
        }

        let all_secrets = self.collect_all_known_secrets();

        match profile {
            ConfiguredProfile::Api(api) => {
                let model = if !self.agent.selected_model_id.trim().is_empty() {
                    self.agent.selected_model_id.trim().to_owned()
                } else {
                    api.model.clone()
                };
                let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
                let is_local_keyless = super::catalog::api_format_from_str(&api.format)
                    == hortus_agent::api::ApiFormat::OpenAi
                    && is_local_http_endpoint(&api.base_url);
                let live_key = match key_opt.filter(|k| !k.trim().is_empty()) {
                    Some(k) => Some(k),
                    None if is_local_keyless => Some(String::new()),
                    None => None,
                };
                if let Some(ActiveBackend::Api { secret_key, .. }) = self.agent.backend.as_ref()
                    && live_key.as_deref() != Some(secret_key.as_str())
                {
                    self.close_backend_and_finish_history();
                }
                if self.agent.backend.is_none() {
                    let Some(api_key) = live_key else {
                        let notice = tr(self.lang, Key::AgentMissingApiKey).to_owned();
                        self.agent
                            .messages
                            .push(AgentMessage::notice(notice.clone(), true));
                        self.toast = Some(notice);
                        self.agent.scroll_from_bottom = 0;
                        return false;
                    };
                    self.agent.record_secret(&api_key);
                    let mut history_secrets = all_secrets;
                    if !api_key.is_empty() && !history_secrets.contains(&api_key) {
                        history_secrets.push(api_key.clone());
                    }
                    let cfg = ApiSessionConfig {
                        connection: build_api_connection(&api, api_key.clone()),
                        vault_root: root,
                        model: model.clone(),
                        reasoning_effort: self.agent.effort.as_api_str().map(str::to_owned),
                        temperature: api.temperature,
                        max_tokens: api.max_tokens,
                        max_steps: api.max_steps,
                        permission_mode: self.agent.permission_mode,
                        initial_messages: self
                            .agent
                            .build_api_history_with_secrets(&history_secrets),
                    };
                    match self.api_runtime.start(cfg) {
                        Ok(handle) => {
                            self.agent.backend = Some(ActiveBackend::Api {
                                profile_id: api.id.clone(),
                                fingerprint: target_fp,
                                secret_key: api_key,
                                handle,
                            });
                        }
                        Err(err) => {
                            let msg = localized_api_error(self.lang, err).to_owned();
                            self.agent.messages.push(AgentMessage::notice(
                                msg.clone(),
                                err == ApiError::AuthRequired,
                            ));
                            self.toast = Some(msg);
                            return false;
                        }
                    }
                } else if let Some(ActiveBackend::Api { handle, .. }) = self.agent.backend.as_ref()
                {
                    let _ = handle.set_model(model);
                    let _ = handle
                        .set_reasoning_effort(self.agent.effort.as_api_str().map(str::to_owned));
                    let _ = handle.set_permission_mode(self.agent.permission_mode);
                }
                if !self.resume_history_turn(session_id) {
                    return false;
                }
                let res = match self.agent.backend.as_ref() {
                    Some(ActiveBackend::Api { handle, .. }) => {
                        handle.send_turn(TurnInput { text: text.clone() })
                    }
                    _ => return false,
                };
                self.finish_send_result(text, res.map_err(|e| localized_api_error(self.lang, e)))
            }
            ConfiguredProfile::Cli(cli) => {
                if let Some(ActiveBackend::Cli { handle, .. }) = self.agent.backend.as_ref()
                    && handle
                        .set_permission_mode(self.agent.permission_mode)
                        .is_err()
                {
                    self.close_backend_and_finish_history();
                }
                if self.agent.backend.is_none() {
                    return self.spawn_cli_start(cli, root, Some(text), true, false);
                } else if let Some(ActiveBackend::Cli {
                    handle, controls, ..
                }) = self.agent.backend.as_ref()
                {
                    if !self.agent.selected_model_id.is_empty()
                        && controls.current_model_id.as_deref()
                            != Some(self.agent.selected_model_id.as_str())
                    {
                        let _ = handle.set_model(self.agent.selected_model_id.clone());
                    }
                    if let Some(level_id) = match_cli_thought_level(
                        controls,
                        &self.agent.selected_model_id,
                        self.agent.effort,
                    ) && controls.current_thought_level_id.as_deref() != Some(level_id.as_str())
                    {
                        let _ = handle.set_thought_level(level_id);
                    }
                }
                if !self.resume_history_turn(session_id) {
                    return false;
                }
                let res = match self.agent.backend.as_ref() {
                    Some(ActiveBackend::Cli { handle, .. }) => {
                        handle.submit(TurnInput { text: text.clone() })
                    }
                    _ => return false,
                };
                self.finish_send_result(
                    text,
                    res.map_err(|e| localized_runtime_error(self.lang, &e)),
                )
            }
        }
    }

    pub(super) fn resume_history_turn(&mut self, session_id: &str) -> bool {
        if let Some(root) = self.folder_root()
            && crate::doc::staging::verify_vault_root(root, self.folder_root_id()).is_err()
        {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            return false;
        }
        if let Some(store) = self.history_store.as_ref() {
            if store.resume_session(session_id).is_err() {
                let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                self.agent
                    .messages
                    .push(AgentMessage::notice(msg.clone(), false));
                self.toast = Some(msg);
                return false;
            }
            self.agent.history_turn_running = true;
            self.history_turn_started = true;
        }
        true
    }

    fn finish_send_result(
        &mut self,
        text: String,
        res: Result<hortus_agent::TurnId, &'static str>,
    ) -> bool {
        match res {
            Ok(turn_id) => {
                let secrets = self.agent.all_active_secrets();
                let redacted_user = redact_secrets(&text, secrets.iter().map(String::as_str));
                if self.agent.draft.as_str().trim() == text.trim() {
                    self.agent.draft.clear();
                }
                self.agent.picker = None;
                self.agent.messages.push(AgentMessage::user(redacted_user));
                let short = self.agent.current_model_short();
                self.agent.messages.push(AgentMessage::assistant(
                    short,
                    self.agent.effort,
                    Some(turn_id.0),
                ));
                self.agent.active_turn = Some(turn_id);
                self.agent.scroll_from_bottom = 0;
                true
            }
            Err(err_msg) => {
                self.finish_history_turn_if_running();
                let msg = err_msg.to_owned();
                self.agent
                    .messages
                    .push(AgentMessage::notice(msg.clone(), false));
                self.toast = Some(msg);
                false
            }
        }
    }
}
