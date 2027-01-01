// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent runtime lifecycle polling, async CLI start completion, model refresh, and FS sync.

use crate::i18n::{
    Key, format_cli_effort_unsupported, format_effort_switched, format_model_switched,
    format_perm_switched, tr,
};
use crate::workspace::agent::catalog::{match_cli_thought_level, redact_secrets};
use crate::workspace::agent::{
    ActiveBackend, AgentMessage, AgentPicker, ConfiguredProfile, ConnectionFingerprint,
    EffortLevel, ModelsRefreshOutcome, PendingModelsRefresh, api_key_digest, apply_api_event,
    apply_cli_event, build_api_connection, canonical_api_profile_name, cycle_permission_mode,
    is_local_http_endpoint, localized_runtime_error, permission_label_key,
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
    pub(super) fn live_api_key_digest(&self, profile: &ConfiguredProfile) -> Option<(u64, u64)> {
        let ConfiguredProfile::Api(api) = profile else {
            return None;
        };
        let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
        match key_opt.filter(|k| !k.trim().is_empty()) {
            Some(k) => Some(api_key_digest(&k)),
            None if super::catalog::api_format_from_str(&api.format)
                == hortus_agent::api::ApiFormat::OpenAi
                && is_local_http_endpoint(&api.base_url) =>
            {
                Some(api_key_digest(""))
            }
            None => None,
        }
    }

    pub fn poll_agent_events(&mut self) -> bool {
        let mut changed = self.poll_history_events();
        let mut need_fs_sync = false;
        let mut turn_finished = false;
        let mut controls_updated = false;
        let mut backend_exited = false;

        let cli_start_state = self.agent.cli_start.as_ref().map(|p| p.rx.try_recv());
        match cli_start_state {
            Some(Ok(Ok(handle))) => {
                if let Some(mut pending) = self.agent.cli_start.take() {
                    if let Some(join) = pending.join.take() {
                        let _ = join.join();
                    }
                    changed = true;
                    let current_fp = self
                        .agent
                        .active_profile()
                        .map(ConnectionFingerprint::from_profile);
                    let stale = pending.generation != self.agent.cli_start_gen
                        || pending.profile_id != self.agent.selected_profile_id
                        || current_fp.as_ref() != Some(&pending.fingerprint);
                    if stale {
                        let _ = handle.close();
                        self.finish_history_turn_if_running();
                    } else if pending.permission_mode != self.agent.permission_mode {
                        let _ = handle.close();
                        if let (Some(ConfiguredProfile::Cli(cli)), Some(root)) = (
                            self.agent.active_profile().cloned(),
                            self.folder_root().map(std::path::Path::to_path_buf),
                        ) {
                            let _ = self.spawn_cli_start(cli, root, pending.prompt_text, false);
                        } else {
                            self.finish_history_turn_if_running();
                        }
                    } else {
                        let controls = handle.controls();
                        let requested_model = self.agent.selected_model_id.clone();
                        if !controls.models.is_empty() {
                            let valid = !self.agent.selected_model_id.is_empty()
                                && controls
                                    .models
                                    .iter()
                                    .any(|m| m.id == self.agent.selected_model_id);
                            if !valid {
                                self.agent.selected_model_id = controls
                                    .current_model_id
                                    .clone()
                                    .filter(|id| controls.models.iter().any(|m| &m.id == id))
                                    .unwrap_or_else(|| controls.models[0].id.clone());
                            }
                        }
                        if !requested_model.is_empty()
                            && controls.current_model_id.as_deref()
                                != Some(requested_model.as_str())
                            && handle.set_model(requested_model).is_err()
                            && let Some(cur) = controls.current_model_id.clone()
                        {
                            self.agent.selected_model_id = cur;
                        }
                        if let Some(level_id) = match_cli_thought_level(
                            &controls,
                            &self.agent.selected_model_id,
                            self.agent.effort,
                        ) && controls.current_thought_level_id.as_deref()
                            != Some(level_id.as_str())
                        {
                            let _ = handle.set_thought_level(level_id);
                        }
                        self.agent
                            .cli_controls
                            .insert(pending.profile_id.clone(), controls.clone());
                        self.agent.backend = Some(ActiveBackend::Cli {
                            profile_id: pending.profile_id,
                            fingerprint: pending.fingerprint,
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
            }
            Some(Ok(Err(err))) => {
                if let Some(mut pending) = self.agent.cli_start.take()
                    && let Some(join) = pending.join.take()
                {
                    let _ = join.join();
                }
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
                if let Some(mut pending) = self.agent.cli_start.take()
                    && let Some(join) = pending.join.take()
                {
                    let _ = join.join();
                }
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
        let refresh_state = self
            .agent
            .pending_models_refresh
            .as_ref()
            .map(|p| (p.generation, p.rx.try_recv()));
        match refresh_state {
            Some((pending_gen, Ok(outcome))) => {
                self.agent.pending_models_refresh = None;
                self.agent.refreshing_models = false;
                let active = self.agent.active_profile();
                let current_fp = active.map(ConnectionFingerprint::from_profile);
                let current_key_digest = active.and_then(|p| self.live_api_key_digest(p));
                if pending_gen == self.agent.models_refresh_gen
                    && outcome.generation == pending_gen
                    && outcome.profile_id == self.agent.selected_profile_id
                    && current_fp.as_ref() == Some(&outcome.fingerprint)
                    && current_key_digest == Some(outcome.secret_digest)
                {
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
            Some((_, Err(TryRecvError::Disconnected))) => {
                self.agent.pending_models_refresh = None;
                self.agent.refreshing_models = false;
                self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
                changed = true;
            }
            Some((_, Err(TryRecvError::Empty))) | None => {}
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
        let res: Result<(), String> = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => handle
                .resolve_approval(approval.id, decision)
                .map_err(|e| crate::i18n::localized_api_error(self.lang, e).to_owned()),
            Some(ActiveBackend::Cli { handle, .. }) => handle
                .decide(approval.id, decision)
                .map_err(|e| localized_runtime_error(self.lang, &e).to_owned()),
            None => Err(tr(self.lang, Key::AgentErrClosed).to_owned()),
        };
        match res {
            Ok(()) => {
                self.agent.pending_approval = None;
                true
            }
            Err(msg) => {
                self.toast = Some(msg);
                false
            }
        }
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
        if prev_profile != opt.profile_id {
            self.agent.selected_profile_id = opt.profile_id.clone();
            self.agent.selected_model_id = opt.model_id.clone();
            self.agent.picker = None;
            self.cancel_pending_snapshot(true, false);
            self.agent.cancel_models_refresh();
            self.agent.models_refreshed = false;
            self.close_backend_and_finish_history();
            self.persist_agent_default_profile(&opt.profile_id);
            self.sync_settings_profile_idx_to_active();
        } else {
            if !opt.model_id.is_empty() {
                let err_msg = match self.agent.backend.as_ref() {
                    Some(ActiveBackend::Api { handle, .. }) => handle
                        .set_model(opt.model_id.clone())
                        .err()
                        .map(|e| crate::i18n::localized_api_error(self.lang, e).to_owned()),
                    Some(ActiveBackend::Cli { handle, .. }) => handle
                        .set_model(opt.model_id.clone())
                        .err()
                        .map(|e| localized_runtime_error(self.lang, &e).to_owned()),
                    None => None,
                };
                if let Some(msg) = err_msg {
                    self.agent.picker = None;
                    self.toast = Some(msg);
                    return false;
                }
            }
            self.agent.selected_model_id = opt.model_id.clone();
            self.agent.picker = None;
        }
        if !opt.is_cli {
            self.persist_active_api_model_and_effort();
        }
        self.toast = Some(format_model_switched(self.lang, &opt.display_full));
        true
    }

    pub fn set_agent_effort(&mut self, effort: EffortLevel) -> bool {
        if !self.agent.supports_effort() {
            if self
                .agent
                .active_profile()
                .is_some_and(ConfiguredProfile::is_cli)
            {
                self.toast = Some(format_cli_effort_unsupported(
                    self.lang,
                    tr(self.lang, effort.label_key()),
                ));
            }
            return false;
        }
        let is_cli = self
            .agent
            .active_profile()
            .is_some_and(ConfiguredProfile::is_cli);
        if is_cli {
            match self.agent.backend.as_ref() {
                Some(ActiveBackend::Cli {
                    handle, controls, ..
                }) => {
                    if let Some(level_id) =
                        match_cli_thought_level(controls, &self.agent.selected_model_id, effort)
                    {
                        if handle.set_thought_level(level_id).is_err() {
                            self.toast = Some(format_cli_effort_unsupported(
                                self.lang,
                                tr(self.lang, effort.label_key()),
                            ));
                            return false;
                        }
                    } else if effort != EffortLevel::Default {
                        self.toast = Some(format_cli_effort_unsupported(
                            self.lang,
                            tr(self.lang, effort.label_key()),
                        ));
                        return false;
                    }
                }
                _ => {
                    if let Some(controls) =
                        self.agent.cli_controls.get(&self.agent.selected_profile_id)
                        && match_cli_thought_level(controls, &self.agent.selected_model_id, effort)
                            .is_none()
                        && effort != EffortLevel::Default
                    {
                        self.toast = Some(format_cli_effort_unsupported(
                            self.lang,
                            tr(self.lang, effort.label_key()),
                        ));
                        return false;
                    }
                }
            }
        } else if let Some(ActiveBackend::Api { handle, .. }) = self.agent.backend.as_ref() {
            let _ = handle.set_reasoning_effort(effort.as_api_str().map(str::to_owned));
        }
        self.agent.effort = effort;
        self.agent.picker = None;
        if !is_cli {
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
        if self
            .agent
            .cli_start
            .as_ref()
            .is_some_and(|pending| pending.permission_mode != mode)
        {
            let prompt_text = self.agent.cli_start.as_ref().map(|p| p.prompt_text.clone());
            let pending_pid = self.agent.cli_start.as_ref().map(|p| p.profile_id.clone());
            self.agent.cancel_pending_cli_start();
            let renegotiated = if let (Some(pid), Some(prompt), Some(root)) = (
                pending_pid,
                prompt_text,
                self.folder_root().map(std::path::Path::to_path_buf),
            ) && pid == self.agent.selected_profile_id
                && let Some(ConfiguredProfile::Cli(cli)) =
                    self.agent.profiles.iter().find(|p| p.id() == pid).cloned()
            {
                self.spawn_cli_start(cli, root, prompt, false)
            } else {
                false
            };
            if !renegotiated {
                self.finish_history_turn_if_running();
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
        let Some(ConfiguredProfile::Api(api)) = self.agent.active_profile().cloned() else {
            self.toast = Some(tr(self.lang, Key::AgentRefreshModelsCliHint).to_owned());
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
        let fingerprint = ConnectionFingerprint::from_api(&api);
        let secret_digest = api_key_digest(&api_key);
        let conn = build_api_connection(&api, api_key);
        let fetcher = Arc::clone(&self.models_fetcher);
        let profile_id = api.id.clone();
        let worker_fp = fingerprint.clone();
        self.agent.models_refresh_gen = self.agent.models_refresh_gen.wrapping_add(1);
        let generation = self.agent.models_refresh_gen;
        let cancel = ApiCancellation::new();
        let cancel_worker = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.agent.refreshing_models = true;
        self.agent.pending_models_refresh = Some(PendingModelsRefresh {
            generation,
            profile_id: profile_id.clone(),
            fingerprint,
            secret_digest,
            cancel,
            rx,
        });
        if std::thread::Builder::new()
            .name("hortus-tui-models".into())
            .spawn(move || {
                let result = fetcher.fetch_models(conn, cancel_worker);
                let _ = tx.send(ModelsRefreshOutcome {
                    generation,
                    profile_id,
                    fingerprint: worker_fp,
                    secret_digest,
                    result,
                });
            })
            .is_err()
        {
            self.agent.refreshing_models = false;
            self.agent.pending_models_refresh = None;
            self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
            return false;
        }
        true
    }

    pub fn clear_agent_conversation(&mut self) {
        self.cancel_pending_snapshot(false, false);
        self.cancel_pending_review(false);
        self.close_backend_and_finish_history();
        self.agent.messages.clear();
        self.agent.scroll_from_bottom = 0;
        self.agent.picker = None;
        self.agent.draft.clear();
        if self.history_session_created_by_self
            && !self.history_turn_started
            && let (Some(store), Some(sid)) = (
                self.history_store.as_ref(),
                self.history_session_id.as_deref(),
            )
            && store.record(sid).is_ok_and(|rec| {
                rec.state == hortus_history::SessionState::Ready && !store.has_transcript(sid)
            })
        {
            let _ = store.delete_session(sid);
        }
        self.changes.clear();
        self.pending_restore_confirm = None;
        self.history_session_id = None;
        self.history_session_created_by_self = false;
        self.history_turn_started = false;
        self.history_coord.snapshot = crate::workspace::SnapshotState::Idle;
        self.history_coord.changes_dirty = false;
        self.history_coord.snapshot_dirty_by_save = false;
        if self.right_tab == crate::workspace::RightTab::Changes {
            self.right_selected = 0;
        }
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
            self.leave_vim_insert_and_seal_undo();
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
        if self.history_session_id.is_some() {
            self.history_coord.changes_dirty = true;
            if self.right_tab == crate::workspace::RightTab::Changes {
                self.refresh_changes_async();
            }
        }
        self.rebuild_quick_open_entries();
        if dirty_disk_updated {
            self.toast = Some(tr(self.lang, Key::AgentStatusDiskUpdatedDirty).to_owned());
        }
    }
}
