// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Dual-pool Agent catalog sync, history snapshot gating, and turn submission (`S1`).

use crate::i18n::{Key, tr};
use crate::workspace::Workspace;
use crate::workspace::agent::catalog::{collect_cli_sensitive_env_values, match_cli_thought_level};
use crate::workspace::agent::{
    ActiveBackend, AgentMessage, ConfiguredProfile, EffortLevel, PendingCliStart,
    build_api_connection, build_cli_session_config, build_model_options, is_local_http_endpoint,
    localized_api_error, localized_runtime_error, merge_configured_profiles,
};
use hortus_agent::TurnInput;
use hortus_agent::api::{ApiError, ApiSessionConfig};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_history::SessionState;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

impl Workspace {
    pub(crate) fn refresh_agent_catalog_from(
        &mut self,
        saved_api: Vec<ApiAgentProfile>,
        saved_cli: Vec<AgentProfile>,
        saved_default: Option<String>,
    ) {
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
                    ConfiguredProfile::Cli(_) => self.agent.selected_model_id.clear(),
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
    pub(super) fn finish_history_turn_if_running(&mut self) {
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

    pub fn send_agent_message(&mut self, raw_text: String) -> bool {
        let text = raw_text.trim().to_owned();
        if text.is_empty() {
            return false;
        }
        if self.agent.active_turn.is_some() || self.agent.starting_cli() {
            self.toast = Some(tr(self.lang, Key::AgentErrTurnBusy).to_owned());
            return false;
        }
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return false;
        };
        let Some(session_id) = self.ensure_usable_history_snapshot() else {
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            self.agent.scroll_from_bottom = 0;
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

        if self
            .agent
            .backend
            .as_ref()
            .is_some_and(|b| b.profile_id() != profile.id())
        {
            self.close_backend_and_finish_history();
        }

        match profile {
            ConfiguredProfile::Api(api) => {
                let model = if !self.agent.selected_model_id.trim().is_empty() {
                    self.agent.selected_model_id.trim().to_owned()
                } else {
                    api.model.clone()
                };
                if self.agent.backend.is_none() {
                    let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
                    let is_local_keyless = super::catalog::api_format_from_str(&api.format)
                        == hortus_agent::api::ApiFormat::OpenAi
                        && is_local_http_endpoint(&api.base_url);
                    let api_key = match key_opt.filter(|k| !k.trim().is_empty()) {
                        Some(k) => k,
                        None if is_local_keyless => String::new(),
                        None => {
                            let notice = tr(self.lang, Key::AgentMissingApiKey).to_owned();
                            self.agent
                                .messages
                                .push(AgentMessage::notice(notice.clone(), true));
                            self.toast = Some(notice);
                            self.agent.scroll_from_bottom = 0;
                            return false;
                        }
                    };
                    let cfg = ApiSessionConfig {
                        connection: build_api_connection(&api, api_key.clone()),
                        vault_root: root,
                        model: model.clone(),
                        reasoning_effort: self.agent.effort.as_api_str().map(str::to_owned),
                        temperature: api.temperature,
                        max_tokens: api.max_tokens,
                        max_steps: api.max_steps,
                        permission_mode: self.agent.permission_mode,
                        initial_messages: self.agent.build_api_history(),
                    };
                    match self.api_runtime.start(cfg) {
                        Ok(handle) => {
                            self.agent.record_secret(&api_key);
                            self.agent.backend = Some(ActiveBackend::Api {
                                profile_id: api.id.clone(),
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
                if !self.resume_history_turn(&session_id) {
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
                    for secret in collect_cli_sensitive_env_values(&cli) {
                        self.agent.record_secret(&secret);
                    }
                    if !self.resume_history_turn(&session_id) {
                        return false;
                    }
                    let runtime_factory = Arc::clone(&self.cli_runtime_factory);
                    let mut cfg = build_cli_session_config(&cli, root);
                    cfg.permission_mode = self.agent.permission_mode;
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    let cancel_worker = Arc::clone(&cancel_flag);
                    let (tx, rx) = mpsc::channel();
                    let spawn_res = std::thread::Builder::new()
                        .name("hortus-tui-cli-start".into())
                        .spawn(move || {
                            let runtime = runtime_factory();
                            match runtime.start(cfg) {
                                Ok(handle) => {
                                    if cancel_worker.load(Ordering::Acquire) {
                                        let _ = handle.close();
                                        return;
                                    }
                                    let _ = tx.send(Ok(handle));
                                }
                                Err(err) => {
                                    let _ = tx.send(Err(err));
                                }
                            }
                        });
                    if spawn_res.is_err() {
                        self.finish_history_turn_if_running();
                        let msg = tr(self.lang, Key::AgentErrSpawnFailed).to_owned();
                        self.agent
                            .messages
                            .push(AgentMessage::notice(msg.clone(), false));
                        self.toast = Some(msg);
                        return false;
                    }
                    self.agent.draft.clear();
                    self.agent.picker = None;
                    self.agent.messages.push(AgentMessage::user(text.clone()));
                    let short = self.agent.current_model_short();
                    self.agent.messages.push(AgentMessage::assistant(
                        short,
                        self.agent.effort,
                        None,
                    ));
                    self.agent.scroll_from_bottom = 0;
                    self.agent.cli_start = Some(PendingCliStart {
                        profile_id: cli.id.clone(),
                        prompt_text: text,
                        cancel_flag,
                        rx,
                    });
                    return true;
                } else if let Some(ActiveBackend::Cli {
                    handle, controls, ..
                }) = self.agent.backend.as_ref()
                {
                    if !self.agent.selected_model_id.is_empty() {
                        let _ = handle.set_model(self.agent.selected_model_id.clone());
                    }
                    if let Some(level_id) = match_cli_thought_level(controls, self.agent.effort) {
                        let _ = handle.set_thought_level(level_id);
                    }
                }
                if !self.resume_history_turn(&session_id) {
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

    fn resume_history_turn(&mut self, session_id: &str) -> bool {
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
                self.agent.draft.clear();
                self.agent.picker = None;
                self.agent.messages.push(AgentMessage::user(text));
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
