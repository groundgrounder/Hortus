// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Dual-pool Agent controller on `Workspace` (redaction ordering `S1`, refresh `W4`, switch `W6`).

use crate::i18n::{
    Key, Lang, format_effort_switched, format_model_switched, format_perm_switched, tr,
};
use crate::workspace::agent::catalog::match_cli_thought_level;
use crate::workspace::agent::{
    ActiveBackend, AgentMessage, AgentPicker, ConfiguredProfile, EffortLevel, ModelsRefreshOutcome,
    SlashCmd, apply_api_event, apply_cli_event, build_api_connection, build_cli_session_config,
    build_model_options, canonical_api_profile_name, cycle_permission_mode, is_local_http_endpoint,
    localized_api_error, localized_runtime_error, merge_configured_profiles, permission_label_key,
};
use crate::workspace::index::{scan_folder_and_index, upsert_indexes};
use crate::workspace::{SettingsTab, TabKind, Workspace, WorkspaceScope};
use hortus_agent::api::{ApiCancellation, ApiError, ApiSessionConfig};
use hortus_agent::{ApprovalDecision, PermissionMode, TurnInput};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_history::SessionState;
use hortus_vault::note::DiskVersion;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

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

    pub(crate) fn sync_agent_profiles_from_config(&mut self) {
        let saved_api = self
            .config_store
            .as_ref()
            .and_then(|s| s.api_agent_profiles().ok())
            .unwrap_or_default();
        let editable = self
            .config_store
            .as_ref()
            .and_then(|s| s.editable_config().ok());
        let saved_default = editable
            .as_ref()
            .and_then(|c| c.agent_default_profile.clone());
        let saved_cli = editable.map(|c| c.agent_profiles).unwrap_or_default();
        self.refresh_agent_catalog_from(saved_api, saved_cli, saved_default);
    }

    fn rebuild_agent_model_options(&mut self) {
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
    fn finish_history_turn_if_running(&mut self) {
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
        if self.agent.active_turn.is_some() {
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
                    let is_local = is_local_http_endpoint(&api.base_url);
                    let api_key = match key_opt.filter(|k| !k.trim().is_empty()) {
                        Some(k) => k,
                        None if is_local => String::new(),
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
                if self.agent.backend.is_none() {
                    let runtime = (self.cli_runtime_factory)();
                    let mut cfg = build_cli_session_config(&cli, root);
                    cfg.permission_mode = self.agent.permission_mode;
                    match runtime.start(cfg) {
                        Ok(handle) => {
                            let controls = handle.controls();
                            self.agent
                                .cli_controls
                                .insert(cli.id.clone(), controls.clone());
                            self.agent.backend = Some(ActiveBackend::Cli {
                                profile_id: cli.id.clone(),
                                handle,
                                controls,
                            });
                            self.rebuild_agent_model_options();
                        }
                        Err(err) => {
                            let msg = localized_runtime_error(self.lang, &err).to_owned();
                            self.agent
                                .messages
                                .push(AgentMessage::notice(msg.clone(), false));
                            self.toast = Some(msg);
                            return false;
                        }
                    }
                } else if let Some(ActiveBackend::Cli { handle, .. }) = self.agent.backend.as_ref()
                {
                    let _ = handle.set_permission_mode(self.agent.permission_mode);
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

    pub fn poll_agent_events(&mut self) -> bool {
        let mut changed = false;
        let mut need_fs_sync = false;
        let mut turn_finished = false;
        let mut controls_updated = false;
        let mut backend_exited = false;

        let mut api_events = Vec::new();
        let mut cli_events = Vec::new();
        match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                while let Some(ev) = handle.poll_event(Duration::ZERO) {
                    api_events.push(ev);
                }
            }
            Some(ActiveBackend::Cli { handle, .. }) => {
                while let Ok(ev) = handle.events().try_recv() {
                    cli_events.push(ev);
                }
            }
            None => {}
        }

        for ev in api_events {
            if matches!(ev, hortus_agent::api::ApiAgentEvent::Exited) {
                backend_exited = true;
            }
            let (fs_c, done) = apply_api_event(&mut self.agent, ev, self.lang);
            need_fs_sync |= fs_c;
            turn_finished |= done;
            changed = true;
        }
        for ev in cli_events {
            if matches!(ev, hortus_agent::AgentEvent::Exited(_)) {
                backend_exited = true;
            }
            let (fs_c, done, ctrl_c) = apply_cli_event(&mut self.agent, ev, self.lang);
            need_fs_sync |= fs_c;
            turn_finished |= done;
            controls_updated |= ctrl_c;
            changed = true;
        }

        if controls_updated {
            self.rebuild_agent_model_options();
        }
        if need_fs_sync && self.is_folder() {
            self.sync_after_agent_fs_change();
        }
        // Always redact & persist transcript BEFORE taking/closing the backend (`S1`).
        if backend_exited {
            self.close_backend_and_finish_history();
        } else if turn_finished {
            self.finish_history_turn_if_running();
        }

        // Distinguish `Empty` from `Disconnected` so a crashed worker never wedges busy (`W4`).
        let refresh_state = self.agent.refresh_rx.as_ref().map(|rx| rx.try_recv());
        match refresh_state {
            Some(Ok(outcome)) => {
                self.agent.refresh_rx = None;
                self.agent.refreshing_models = false;
                changed = true;
                match outcome.result {
                    Ok(models) => {
                        if self
                            .models_store
                            .save_models(&outcome.profile_id, models)
                            .is_err()
                        {
                            self.toast =
                                Some(tr(self.lang, Key::AgentStatusModelsCacheFailed).to_owned());
                        } else {
                            self.agent.models_refreshed = true;
                            self.toast = Some(tr(self.lang, Key::AgentPickerRefreshed).to_owned());
                        }
                        self.rebuild_agent_model_options();
                    }
                    Err(_) => {
                        self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.agent.refresh_rx = None;
                self.agent.refreshing_models = false;
                self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
                changed = true;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        changed
    }

    pub fn cancel_agent_turn(&mut self) -> bool {
        let Some(turn) = self.agent.active_turn else {
            return false;
        };
        let res = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => handle.cancel_turn(turn).is_ok(),
            Some(ActiveBackend::Cli { handle, .. }) => handle.cancel(turn).is_ok(),
            None => false,
        };
        if !res {
            self.agent.active_turn = None;
            self.agent.pending_approval = None;
            self.finish_history_turn_if_running();
        }
        true
    }

    pub fn resolve_agent_approval(&mut self, decision: ApprovalDecision) -> bool {
        let Some(approval) = self.agent.pending_approval.clone() else {
            return false;
        };
        let ok = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                handle.resolve_approval(approval.id, decision).is_ok()
            }
            Some(ActiveBackend::Cli { handle, .. }) => handle.decide(approval.id, decision).is_ok(),
            None => false,
        };
        self.agent.pending_approval = None;
        ok
    }

    pub fn toggle_agent_picker(&mut self, picker: AgentPicker) {
        if self.agent.picker == Some(picker) {
            self.agent.picker = None;
            return;
        }
        self.agent.picker = Some(picker);
        self.agent.picker_selected = match picker {
            AgentPicker::Model => self
                .agent
                .model_options
                .iter()
                .position(|o| {
                    o.profile_id == self.agent.selected_profile_id
                        && o.model_id == self.agent.selected_model_id
                })
                .unwrap_or(0),
            AgentPicker::Effort => EffortLevel::ALL
                .iter()
                .position(|&l| l == self.agent.effort)
                .unwrap_or(0),
            AgentPicker::Slash => 0,
        };
    }

    pub fn select_agent_model_option(&mut self, idx: usize) -> bool {
        let Some(opt) = self.agent.model_options.get(idx).cloned() else {
            return false;
        };
        let prev_profile = self.agent.selected_profile_id.clone();
        self.agent.selected_profile_id = opt.profile_id.clone();
        self.agent.selected_model_id = opt.model_id.clone();
        self.agent.picker = None;

        if prev_profile != opt.profile_id {
            // Finishes redacted transcript AND clears `active_turn`/`pending_approval` (`S1` + `W6`).
            self.close_backend_and_finish_history();
        } else if !opt.model_id.is_empty() {
            match self.agent.backend.as_ref() {
                Some(ActiveBackend::Api { handle, .. }) => {
                    let _ = handle.set_model(opt.model_id.clone());
                }
                Some(ActiveBackend::Cli { handle, .. }) => {
                    let _ = handle.set_model(opt.model_id.clone());
                }
                None => {}
            }
        }
        if !opt.is_cli {
            self.persist_active_api_model_and_effort();
        }
        self.toast = Some(format_model_switched(self.lang, &opt.display_full));
        true
    }

    pub fn set_agent_effort(&mut self, effort: EffortLevel) -> bool {
        if !self.agent.supports_effort() {
            return false;
        }
        self.agent.effort = effort;
        self.agent.picker = None;
        match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                let _ = handle.set_reasoning_effort(effort.as_api_str().map(str::to_owned));
            }
            Some(ActiveBackend::Cli {
                handle, controls, ..
            }) => {
                if let Some(level_id) = match_cli_thought_level(controls, effort) {
                    let _ = handle.set_thought_level(level_id);
                }
            }
            None => {}
        }
        if self.agent.active_profile().is_some_and(|p| !p.is_cli()) {
            self.persist_active_api_model_and_effort();
        }
        self.toast = Some(format_effort_switched(
            self.lang,
            tr(self.lang, effort.label_key()),
        ));
        true
    }

    pub fn cycle_agent_effort(&mut self) -> bool {
        self.set_agent_effort(self.agent.effort.cycle_next())
    }

    pub fn set_agent_permission_mode(&mut self, mode: PermissionMode) {
        self.agent.permission_mode = mode;
        if mode == PermissionMode::ReadOnly
            && let Some(approval) = self.agent.pending_approval.take()
            && let Some(ActiveBackend::Cli { handle, .. }) = self.agent.backend.as_ref()
        {
            let _ = handle.decide(approval.id, ApprovalDecision::Deny);
        }
        match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                let _ = handle.set_permission_mode(mode);
            }
            Some(ActiveBackend::Cli { handle, .. }) => {
                let _ = handle.set_permission_mode(mode);
            }
            None => {}
        }
        self.toast = Some(format_perm_switched(
            self.lang,
            tr(self.lang, permission_label_key(mode)),
        ));
    }

    pub fn cycle_agent_permission_mode(&mut self) -> PermissionMode {
        let next = cycle_permission_mode(self.agent.permission_mode);
        self.set_agent_permission_mode(next);
        next
    }

    pub fn refresh_agent_models(&mut self) -> bool {
        if self.agent.refreshing_models {
            return false;
        }
        let target_api = match self.agent.active_profile() {
            Some(ConfiguredProfile::Api(api)) => Some(api.clone()),
            _ => self.agent.profiles.iter().find_map(|p| match p {
                ConfiguredProfile::Api(api) => Some(api.clone()),
                ConfiguredProfile::Cli(_) => None,
            }),
        };
        let Some(api) = target_api else {
            return false;
        };
        let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
        let api_key = match key_opt.filter(|k| !k.trim().is_empty()) {
            Some(k) => k,
            None if is_local_http_endpoint(&api.base_url) => String::new(),
            None => {
                self.toast = Some(tr(self.lang, Key::AgentMissingApiKey).to_owned());
                return false;
            }
        };
        let conn = build_api_connection(&api, api_key);
        let fetcher = Arc::clone(&self.models_fetcher);
        let profile_id = api.id.clone();
        let (tx, rx) = mpsc::channel();
        self.agent.refreshing_models = true;
        self.agent.refresh_rx = Some(rx);
        if std::thread::Builder::new()
            .name("hortus-tui-models".into())
            .spawn(move || {
                let result = fetcher.fetch_models(conn, ApiCancellation::new());
                let _ = tx.send(ModelsRefreshOutcome { profile_id, result });
            })
            .is_err()
        {
            self.agent.refreshing_models = false;
            self.agent.refresh_rx = None;
            self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
            return false;
        }
        true
    }

    pub fn execute_agent_slash_command(&mut self, input: &str) -> bool {
        let mut parts = input.split_whitespace();
        let Some(cmd) = parts.next() else {
            return false;
        };
        let arg = parts.next().map(str::to_ascii_lowercase);
        self.agent.draft.clear();
        self.agent.picker = None;
        match cmd.to_ascii_lowercase().as_str() {
            "/model" => {
                self.toggle_agent_picker(AgentPicker::Model);
                true
            }
            "/think" | "/effort" => {
                match arg.as_deref() {
                    Some(a) if a == "default" || a == tr(Lang::Zh, Key::AgentEffortDefault) => {
                        self.set_agent_effort(EffortLevel::Default);
                    }
                    Some(a) if a == "low" || a == tr(Lang::Zh, Key::AgentEffortLow) => {
                        self.set_agent_effort(EffortLevel::Low);
                    }
                    Some(a) if a == "medium" || a == tr(Lang::Zh, Key::AgentEffortMedium) => {
                        self.set_agent_effort(EffortLevel::Medium);
                    }
                    Some(a) if a == "high" || a == tr(Lang::Zh, Key::AgentEffortHigh) => {
                        self.set_agent_effort(EffortLevel::High);
                    }
                    _ => self.toggle_agent_picker(AgentPicker::Effort),
                }
                true
            }
            "/mode" => {
                match arg.as_deref() {
                    Some(a)
                        if matches!(a, "ask" | "interactive")
                            || a == tr(Lang::Zh, Key::AgentPermAsk) =>
                    {
                        self.set_agent_permission_mode(PermissionMode::Interactive);
                    }
                    Some(a)
                        if matches!(a, "readonly" | "read-only" | "read")
                            || a == tr(Lang::Zh, Key::AgentPermReadOnly) =>
                    {
                        self.set_agent_permission_mode(PermissionMode::ReadOnly);
                    }
                    Some(a) if a == "auto" || a == tr(Lang::Zh, Key::AgentPermAuto) => {
                        self.set_agent_permission_mode(PermissionMode::AutoApprove);
                    }
                    _ => {
                        self.cycle_agent_permission_mode();
                    }
                }
                true
            }
            "/clear" => {
                self.clear_agent_conversation();
                true
            }
            "/settings" => {
                self.open_settings(SettingsTab::Agent);
                true
            }
            _ => false,
        }
    }

    pub fn execute_agent_slash_spec(&mut self, cmd: SlashCmd) {
        self.agent.draft.clear();
        self.agent.picker = None;
        match cmd {
            SlashCmd::Model => self.toggle_agent_picker(AgentPicker::Model),
            SlashCmd::Think => self.toggle_agent_picker(AgentPicker::Effort),
            SlashCmd::Mode => {
                self.cycle_agent_permission_mode();
            }
            SlashCmd::Clear => self.clear_agent_conversation(),
            SlashCmd::Settings => self.open_settings(SettingsTab::Agent),
        }
    }

    pub fn clear_agent_conversation(&mut self) {
        self.close_backend_and_finish_history();
        self.agent.messages.clear();
        self.agent.scroll_from_bottom = 0;
        self.agent.picker = None;
        self.agent.draft.clear();
        self.toast = Some(tr(self.lang, Key::AgentStatusCleared).to_owned());
    }

    fn persist_active_api_model_and_effort(&mut self) {
        let Some(store) = self.config_store.as_ref() else {
            return;
        };
        let Some(ConfiguredProfile::Api(api)) = self.agent.active_profile().cloned() else {
            return;
        };
        let model = if self.agent.selected_model_id.trim().is_empty() {
            api.model.clone()
        } else {
            self.agent.selected_model_id.trim().to_owned()
        };
        let updated = ApiAgentProfile {
            id: api.id.clone(),
            name: canonical_api_profile_name(&api.id, &api.name),
            format: api.format.clone(),
            base_url: api.base_url.clone(),
            model: model.clone(),
            proxy: api.proxy.clone(),
            reasoning_effort: self.agent.effort.as_api_str().map(str::to_owned),
            temperature: api.temperature,
            max_tokens: api.max_tokens,
            max_steps: api.max_steps,
        };
        if store
            .update_api_agent_profile_model_and_effort(&updated)
            .is_ok()
            && let Some(ConfiguredProfile::Api(slot)) =
                self.agent.profiles.iter_mut().find(|p| p.id() == api.id)
        {
            slot.model = model;
            slot.reasoning_effort = updated.reasoning_effort;
        }
    }

    pub fn sync_after_agent_fs_change(&mut self) {
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return;
        };
        let Ok((scanned_root, files, search_index, knowledge_index)) = scan_folder_and_index(&root)
        else {
            return;
        };
        if let WorkspaceScope::Folder {
            root: scope_root,
            files: scope_files,
        } = &mut self.scope
        {
            *scope_root = scanned_root.clone();
            *scope_files = files;
        }
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;

        let mut dirty_disk_updated = false;
        for tab in &mut self.tabs {
            let TabKind::VaultNote { rel_path } = &tab.kind else {
                continue;
            };
            let rel_path = rel_path.clone();
            if rel_path.is_empty() {
                continue;
            }
            tab.session
                .retarget_folder_file(scanned_root.clone(), &rel_path);
            let Ok(bytes) = fs::read(scanned_root.join(&rel_path)) else {
                continue;
            };
            let disk = DiskVersion::new(bytes);
            if tab
                .session
                .baseline
                .as_ref()
                .is_none_or(|b| !b.matches(&disk))
            {
                if tab.session.dirty {
                    dirty_disk_updated = true;
                } else {
                    let _ = tab.session.reload_from_disk();
                }
            }
        }
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let TabKind::VaultNote { rel_path } = &tab.kind
            && !rel_path.is_empty()
            && tab.session.dirty
        {
            upsert_indexes(
                &mut self.search_index,
                &mut self.knowledge_index,
                rel_path,
                &tab.session.text(),
            );
        }
        self.refresh_changes();
        self.rebuild_quick_open_entries();
        if dirty_disk_updated {
            self.toast = Some(tr(self.lang, Key::AgentStatusDiskUpdatedDirty).to_owned());
        }
    }
}
