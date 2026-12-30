// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent runtime lifecycle polling, async CLI start completion, model refresh, and FS sync.

use crate::i18n::{Key, format_effort_switched, format_model_switched, format_perm_switched, tr};
use crate::workspace::agent::catalog::{match_cli_thought_level, redact_secrets};
use crate::workspace::agent::{
    ActiveBackend, AgentMessage, AgentPicker, ConfiguredProfile, EffortLevel, ModelsRefreshOutcome,
    apply_api_event, apply_cli_event, build_api_connection, canonical_api_profile_name,
    cycle_permission_mode, is_local_http_endpoint, localized_runtime_error, permission_label_key,
};
use crate::workspace::index::upsert_indexes;
use crate::workspace::{TabKind, Workspace};
use hortus_agent::api::ApiCancellation;
use hortus_agent::{ApprovalDecision, PermissionMode, TurnInput};
use hortus_config::ApiAgentProfile;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

impl Workspace {
    pub fn poll_agent_events(&mut self) -> bool {
        let mut changed = false;
        let mut need_fs_sync = false;
        let mut turn_finished = false;
        let mut controls_updated = false;
        let mut backend_exited = false;

        let cli_start_state = self.agent.cli_start.as_ref().map(|p| p.rx.try_recv());
        match cli_start_state {
            Some(Ok(Ok(handle))) => {
                if let Some(pending) = self.agent.cli_start.take() {
                    changed = true;
                    let controls = handle.controls();
                    if !self.agent.selected_model_id.is_empty() {
                        let _ = handle.set_model(self.agent.selected_model_id.clone());
                    }
                    if let Some(level_id) = match_cli_thought_level(&controls, self.agent.effort) {
                        let _ = handle.set_thought_level(level_id);
                    }
                    self.agent
                        .cli_controls
                        .insert(pending.profile_id.clone(), controls.clone());
                    self.agent.backend = Some(ActiveBackend::Cli {
                        profile_id: pending.profile_id,
                        handle,
                        controls,
                    });
                    self.rebuild_agent_model_options();
                    let submit_res = match self.agent.backend.as_ref() {
                        Some(ActiveBackend::Cli { handle, .. }) => handle.submit(TurnInput {
                            text: pending.prompt_text,
                        }),
                        _ => unreachable!(),
                    };
                    match submit_res {
                        Ok(turn_id) => {
                            if let Some(msg) = self.agent.messages.last_mut()
                                && msg.turn_id.is_none()
                            {
                                msg.turn_id = Some(turn_id.0);
                            }
                            self.agent.active_turn = Some(turn_id);
                        }
                        Err(err) => {
                            self.finish_history_turn_if_running();
                            let msg = localized_runtime_error(self.lang, &err).to_owned();
                            self.agent
                                .messages
                                .push(AgentMessage::notice(msg.clone(), false));
                            self.toast = Some(msg);
                        }
                    }
                }
            }
            Some(Ok(Err(err))) => {
                self.agent.cli_start = None;
                self.finish_history_turn_if_running();
                let secrets = self.agent.all_active_secrets();
                let msg = redact_secrets(
                    localized_runtime_error(self.lang, &err),
                    secrets.iter().map(String::as_str),
                );
                self.agent
                    .messages
                    .push(AgentMessage::notice(msg.clone(), false));
                self.toast = Some(msg);
                changed = true;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.agent.cli_start = None;
                self.finish_history_turn_if_running();
                let msg = tr(self.lang, Key::AgentErrSpawnFailed).to_owned();
                self.agent
                    .messages
                    .push(AgentMessage::notice(msg.clone(), false));
                self.toast = Some(msg);
                changed = true;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }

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
                self.agent.refresh_cancel = None;
                self.agent.refreshing_models = false;
                if outcome.profile_id == self.agent.selected_profile_id {
                    changed = true;
                    match outcome.result {
                        Ok(models) => {
                            if self
                                .models_store
                                .save_models(&outcome.profile_id, models)
                                .is_err()
                            {
                                self.toast = Some(
                                    tr(self.lang, Key::AgentStatusModelsCacheFailed).to_owned(),
                                );
                            } else {
                                self.agent.models_refreshed = true;
                                self.toast =
                                    Some(tr(self.lang, Key::AgentPickerRefreshed).to_owned());
                            }
                            self.rebuild_agent_model_options();
                        }
                        Err(_) => {
                            self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
                        }
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.agent.refresh_rx = None;
                self.agent.refresh_cancel = None;
                self.agent.refreshing_models = false;
                self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
                changed = true;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        changed
    }

    pub fn cancel_agent_turn(&mut self) -> bool {
        if self.agent.starting_cli() {
            self.agent.cancel_pending_cli_start();
            self.agent.finalize_all_thought_timers();
            if let Some(msg) = self.agent.messages.last_mut()
                && msg.turn_id.is_none()
                && msg.error_note.is_none()
            {
                msg.error_note = Some(tr(self.lang, Key::AgentTurnCancelled).to_owned());
            }
            self.finish_history_turn_if_running();
            return true;
        }
        let Some(turn) = self.agent.active_turn else {
            return false;
        };
        let res = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => handle.cancel_turn(turn).is_ok(),
            Some(ActiveBackend::Cli { handle, .. }) => handle.cancel(turn).is_ok(),
            None => false,
        };
        self.agent.finalize_all_thought_timers();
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
        {
            match self.agent.backend.as_ref() {
                Some(ActiveBackend::Api { handle, .. }) => {
                    let _ = handle.resolve_approval(approval.id, ApprovalDecision::Deny);
                }
                Some(ActiveBackend::Cli { handle, .. }) => {
                    let _ = handle.decide(approval.id, ApprovalDecision::Deny);
                }
                None => {}
            }
        }
        let needs_cli_restart = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                let _ = handle.set_permission_mode(mode);
                false
            }
            Some(ActiveBackend::Cli { handle, .. }) => handle.set_permission_mode(mode).is_err(),
            None => false,
        };
        if needs_cli_restart {
            self.close_backend_and_finish_history();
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
            None if super::catalog::api_format_from_str(&api.format)
                == hortus_agent::api::ApiFormat::OpenAi
                && is_local_http_endpoint(&api.base_url) =>
            {
                String::new()
            }
            None => {
                self.toast = Some(tr(self.lang, Key::AgentMissingApiKey).to_owned());
                return false;
            }
        };
        let conn = build_api_connection(&api, api_key);
        let fetcher = Arc::clone(&self.models_fetcher);
        let profile_id = api.id.clone();
        let cancel = ApiCancellation::new();
        let cancel_worker = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.agent.refreshing_models = true;
        self.agent.refresh_rx = Some(rx);
        self.agent.refresh_cancel = Some(cancel);
        if std::thread::Builder::new()
            .name("hortus-tui-models".into())
            .spawn(move || {
                let result = fetcher.fetch_models(conn, cancel_worker);
                let _ = tx.send(ModelsRefreshOutcome { profile_id, result });
            })
            .is_err()
        {
            self.agent.refreshing_models = false;
            self.agent.refresh_rx = None;
            self.agent.refresh_cancel = None;
            self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
            return false;
        }
        true
    }

    pub fn clear_agent_conversation(&mut self) {
        self.close_backend_and_finish_history();
        self.agent.messages.clear();
        self.agent.scroll_from_bottom = 0;
        self.agent.picker = None;
        self.agent.draft.clear();
        self.cleanup_empty_ready_history_session();
        self.history_session_id = None;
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
        let Some(scanned_root) = self.rescan_folder_after_disk_change() else {
            return;
        };

        let (dirty_disk_updated, reloaded_active) =
            self.sync_or_close_folder_tabs(&scanned_root, None);
        if reloaded_active {
            self.vim.reset_to_normal();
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
