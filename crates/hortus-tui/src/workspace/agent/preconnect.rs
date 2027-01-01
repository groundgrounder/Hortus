// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Background snapshot-gated CLI Agent preconnect, start outcomes, and orphan cleanup.

use crate::doc::staging::{
    DirIdentity, path_inside_vault, state_subpath_overlaps_vault, verify_vault_root,
};
use crate::i18n::{Key, tr};
use crate::workspace::agent::catalog::match_cli_thought_level;
use crate::workspace::agent::{
    ActiveBackend, AgentMessage, ConfiguredProfile, ConnectionFingerprint,
    build_cli_session_config, localized_runtime_error, redact_secrets,
};
use crate::workspace::{RightTab, SnapshotState, Workspace};
use hortus_agent::{AgentRuntime, PermissionMode, RuntimeError, SessionHandle, TurnInput};
use hortus_config::{AgentProfile, Directories, Store};
use hortus_history::{HistoryStore, SessionState};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

pub(crate) enum SnapshotPlan {
    Reuse {
        session_id: String,
        data_dir: PathBuf,
        vault_root: PathBuf,
        vault_root_id: Option<DirIdentity>,
        config_dirs: Option<Directories>,
    },
    Create {
        data_dir: PathBuf,
        vault_root: PathBuf,
        vault_root_id: Option<DirIdentity>,
        config_dirs: Option<Directories>,
    },
    Unavailable(Key),
}

pub(crate) enum CliStartResult {
    Ready(SessionHandle),
    SnapshotFailed(Key),
    StartFailed(RuntimeError),
    Cancelled,
}

pub(crate) struct CliStartOutcome {
    pub(crate) snapshot_session_id: Option<String>,
    pub(crate) snapshot_created_by_self: bool,
    pub(crate) result: CliStartResult,
}

impl CliStartOutcome {
    pub(crate) fn reap(self, data_dir: Option<&Path>, cleanup_empty_snapshot: bool) {
        if let CliStartResult::Ready(handle) = self.result {
            let _ = handle.close();
        }
        if cleanup_empty_snapshot
            && self.snapshot_created_by_self
            && let (Some(dir), Some(sid)) = (data_dir, self.snapshot_session_id.as_deref())
        {
            cleanup_empty_snapshot_on_disk(&HistoryStore::new(dir.to_path_buf()), sid);
        }
    }
}

pub(crate) struct PendingCliStart {
    pub(crate) generation: u64,
    pub(crate) profile_id: String,
    pub(crate) fingerprint: ConnectionFingerprint,
    pub(crate) permission_mode: PermissionMode,
    pub(crate) prompt_text: Option<String>,
    pub(crate) is_preconnect: bool,
    pub(crate) creates_snapshot: bool,
    pub(crate) cleanup_data_dir: Option<PathBuf>,
    pub(crate) cancel_flag: Arc<AtomicBool>,
    pub(crate) rx: Receiver<CliStartOutcome>,
    pub(crate) join: Option<JoinHandle<()>>,
}

/// Deletes a `Ready` snapshot that has no transcript and zero recorded vault edits.
/// Preserves the snapshot whenever `review` finds any modification (even from CLI startup)
/// or returns an error.
pub(crate) fn cleanup_empty_snapshot_on_disk(store: &HistoryStore, sid: &str) {
    if let Ok(rec) = store.record(sid)
        && rec.state == SessionState::Ready
        && !store.has_transcript(sid)
        && store
            .review(sid, None)
            .is_ok_and(|summary| summary.entries.is_empty())
    {
        let _ = store.delete_session(sid);
    }
}

fn prepare_snapshot_for_cli(
    plan: SnapshotPlan,
    cancel: &AtomicBool,
) -> Result<(PathBuf, String, bool), CliStartResult> {
    if cancel.load(Ordering::Acquire) {
        return Err(CliStartResult::Cancelled);
    }
    let (reuse_sid, data_dir, vault_root, vault_root_id, config_dirs) = match plan {
        SnapshotPlan::Unavailable(key) => return Err(CliStartResult::SnapshotFailed(key)),
        SnapshotPlan::Reuse {
            session_id,
            data_dir,
            vault_root,
            vault_root_id,
            config_dirs,
        } => (
            Some(session_id),
            data_dir,
            vault_root,
            vault_root_id,
            config_dirs,
        ),
        SnapshotPlan::Create {
            data_dir,
            vault_root,
            vault_root_id,
            config_dirs,
        } => (None, data_dir, vault_root, vault_root_id, config_dirs),
    };
    if verify_vault_root(&vault_root, vault_root_id).is_err() {
        return Err(CliStartResult::SnapshotFailed(
            Key::StatusSnapshotUnavailable,
        ));
    }
    if path_inside_vault(&data_dir, &vault_root)
        || state_subpath_overlaps_vault(&data_dir.join("agent-sessions"), &vault_root)
    {
        return Err(CliStartResult::SnapshotFailed(
            Key::StatusHistorySkippedVault,
        ));
    }
    if let Some(dirs) = config_dirs {
        let store = Store { directories: dirs };
        if store.validate_vault(&vault_root).is_err() {
            return Err(CliStartResult::SnapshotFailed(
                Key::StatusHistorySkippedVault,
            ));
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err(CliStartResult::Cancelled);
    }
    let hs = HistoryStore::new(data_dir.clone());
    if let Some(sid) = reuse_sid {
        if hs.record(&sid).is_ok_and(|rec| rec.state.usable()) {
            return Ok((data_dir, sid, false));
        }
        return Err(CliStartResult::SnapshotFailed(
            Key::StatusSnapshotUnavailable,
        ));
    }
    let canonical = fs::canonicalize(&vault_root)
        .map_err(|_| CliStartResult::SnapshotFailed(Key::StatusSnapshotUnavailable))?;
    match hs.begin(&canonical, Some(cancel)) {
        Ok(rec) => {
            if cancel.load(Ordering::Acquire) {
                cleanup_empty_snapshot_on_disk(&hs, &rec.id);
                return Err(CliStartResult::Cancelled);
            }
            if !rec.state.usable() {
                cleanup_empty_snapshot_on_disk(&hs, &rec.id);
                return Err(CliStartResult::SnapshotFailed(
                    Key::StatusSnapshotUnavailable,
                ));
            }
            Ok((data_dir, rec.id, true))
        }
        Err(_) if cancel.load(Ordering::Acquire) => Err(CliStartResult::Cancelled),
        Err(_) => Err(CliStartResult::SnapshotFailed(
            Key::StatusSnapshotUnavailable,
        )),
    }
}

pub(crate) fn run_cli_start_worker(
    plan: SnapshotPlan,
    runtime_factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync>,
    cfg: hortus_agent::SessionConfig,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<CliStartOutcome>,
) {
    let (data_dir, sid, created_by_self) = match prepare_snapshot_for_cli(plan, &cancel) {
        Ok(ok) => ok,
        Err(result) => {
            let _ = tx.send(CliStartOutcome {
                snapshot_session_id: None,
                snapshot_created_by_self: false,
                result,
            });
            return;
        }
    };
    let hs = HistoryStore::new(data_dir);
    if cancel.load(Ordering::Acquire) {
        if created_by_self {
            cleanup_empty_snapshot_on_disk(&hs, &sid);
        }
        let _ = tx.send(CliStartOutcome {
            snapshot_session_id: None,
            snapshot_created_by_self: false,
            result: CliStartResult::Cancelled,
        });
        return;
    }
    let runtime = runtime_factory();
    match runtime.start_cancellable(cfg, Arc::clone(&cancel)) {
        Ok(handle) => {
            if cancel.load(Ordering::Acquire) {
                let _ = handle.close();
                if created_by_self {
                    cleanup_empty_snapshot_on_disk(&hs, &sid);
                }
                return;
            }
            let outcome = CliStartOutcome {
                snapshot_session_id: Some(sid.clone()),
                snapshot_created_by_self: created_by_self,
                result: CliStartResult::Ready(handle),
            };
            if let Err(err) = tx.send(outcome) {
                if let CliStartResult::Ready(handle) = err.0.result {
                    let _ = handle.close();
                }
                if created_by_self {
                    cleanup_empty_snapshot_on_disk(&hs, &sid);
                }
            }
        }
        Err(err) => {
            let outcome = CliStartOutcome {
                snapshot_session_id: Some(sid.clone()),
                snapshot_created_by_self: created_by_self,
                result: CliStartResult::StartFailed(err),
            };
            if tx.send(outcome).is_err() && created_by_self {
                cleanup_empty_snapshot_on_disk(&hs, &sid);
            }
        }
    }
}

impl Workspace {
    pub(crate) fn cli_start_creates_snapshot(&self) -> bool {
        self.agent
            .cli_start
            .as_ref()
            .is_some_and(|pending| pending.creates_snapshot)
    }

    pub(crate) fn build_cli_snapshot_plan(&self, root: &Path) -> SnapshotPlan {
        let root_id = self.folder_root_id();
        if verify_vault_root(root, root_id).is_err() {
            return SnapshotPlan::Unavailable(Key::StatusSnapshotUnavailable);
        }
        let Some(store) = self.history_store.as_ref() else {
            return SnapshotPlan::Unavailable(
                self.history_note.unwrap_or(Key::StatusSnapshotUnavailable),
            );
        };
        let data_dir = store.data_root().to_path_buf();
        let config_dirs = self.config_store.as_ref().map(|c| c.directories.clone());
        if let Some(sid) = self.history_session_id.clone()
            && store.record(&sid).is_ok_and(|rec| rec.state.usable())
        {
            return SnapshotPlan::Reuse {
                session_id: sid,
                data_dir,
                vault_root: root.to_path_buf(),
                vault_root_id: root_id,
                config_dirs,
            };
        }
        SnapshotPlan::Create {
            data_dir,
            vault_root: root.to_path_buf(),
            vault_root_id: root_id,
            config_dirs,
        }
    }

    pub fn maybe_preconnect_agent(&mut self) {
        self.maybe_preconnect_agent_for_width(self.last_frame_width);
    }

    pub(crate) fn maybe_preconnect_agent_for_width(&mut self, term_width: u16) {
        if !self.agent.auto_preconnect_enabled
            || !self.right_rail_visible(term_width)
            || self.right_tab != RightTab::Agent
            || !self.is_folder()
            || self.agent.backend.is_some()
            || self.agent.cli_start.is_some()
            || self.agent.active_turn.is_some()
            || self.history_snapshot_pending()
        {
            return;
        }
        let Some(ConfiguredProfile::Cli(cli)) = self.agent.active_profile().cloned() else {
            return;
        };
        let fingerprint = ConnectionFingerprint::from_cli(&cli);
        if self.agent.preconnect_failed_fp.as_ref() == Some(&fingerprint) {
            return;
        }
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return;
        };
        if let SnapshotPlan::Unavailable(key) = self.build_cli_snapshot_plan(&root) {
            self.history_note = Some(key);
            self.agent.preconnect_failed_fp = Some(fingerprint);
            return;
        }
        let _ = self.spawn_cli_start_inner(cli, root, None, false, true);
    }

    pub(super) fn spawn_cli_start_inner(
        &mut self,
        cli: AgentProfile,
        root: PathBuf,
        prompt_text: Option<String>,
        append_messages: bool,
        is_preconnect: bool,
    ) -> bool {
        let all_secrets = self.collect_all_known_secrets();
        let plan = self.build_cli_snapshot_plan(&root);
        let creates_snapshot = matches!(plan, SnapshotPlan::Create { .. });
        let cleanup_data_dir = self
            .history_store
            .as_ref()
            .map(|s| s.data_root().to_path_buf());
        let runtime_factory = Arc::clone(&self.cli_runtime_factory);
        let fingerprint = ConnectionFingerprint::from_cli(&cli);
        let permission_mode = self.agent.permission_mode;
        let mut cfg = build_cli_session_config(&cli, root);
        cfg.permission_mode = permission_mode;
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel_flag);
        let (tx, rx) = mpsc::channel();
        let spawn_res = std::thread::Builder::new()
            .name("hortus-tui-cli-start".into())
            .spawn(move || {
                run_cli_start_worker(plan, runtime_factory, cfg, cancel_worker, tx);
            });
        let Ok(join) = spawn_res else {
            if is_preconnect {
                self.agent.preconnect_failed_fp = Some(fingerprint);
            } else {
                self.finish_history_turn_if_running();
                let msg = tr(self.lang, Key::AgentErrSpawnFailed).to_owned();
                self.agent
                    .messages
                    .push(AgentMessage::notice(msg.clone(), false));
                self.toast = Some(msg);
            }
            return false;
        };
        if append_messages && let Some(text) = prompt_text.as_deref() {
            if self.agent.draft.as_str().trim() == text.trim() {
                self.agent.draft.clear();
            }
            self.agent.picker = None;
            let redacted_user = redact_secrets(text, all_secrets.iter().map(String::as_str));
            self.agent.messages.push(AgentMessage::user(redacted_user));
            let short = self.agent.current_model_short();
            self.agent
                .messages
                .push(AgentMessage::assistant(short, self.agent.effort, None));
            self.agent.scroll_from_bottom = 0;
        }
        self.agent.cli_start_gen = self.agent.cli_start_gen.wrapping_add(1);
        let generation = self.agent.cli_start_gen;
        self.agent.cli_start = Some(PendingCliStart {
            generation,
            profile_id: cli.id.clone(),
            fingerprint,
            permission_mode,
            prompt_text,
            is_preconnect,
            creates_snapshot,
            cleanup_data_dir,
            cancel_flag,
            rx,
            join: Some(join),
        });
        true
    }

    pub(super) fn apply_cli_start_outcome(
        &mut self,
        mut pending: PendingCliStart,
        outcome: CliStartOutcome,
    ) {
        if let Some(join) = pending.join.take() {
            let _ = join.join();
        }
        let current_fp = self
            .agent
            .active_profile()
            .map(ConnectionFingerprint::from_profile);
        let stale = pending.generation != self.agent.cli_start_gen
            || pending.profile_id != self.agent.selected_profile_id
            || current_fp.as_ref() != Some(&pending.fingerprint);
        if stale {
            outcome.reap(
                pending.cleanup_data_dir.as_deref(),
                !self.history_turn_started,
            );
            self.finish_history_turn_if_running();
            self.cleanup_empty_ready_history_session();
            return;
        }
        if outcome.snapshot_created_by_self
            && let Some(sid) = outcome.snapshot_session_id.clone()
        {
            self.history_session_id = Some(sid);
            self.history_session_created_by_self = true;
            self.history_turn_started = false;
            self.history_note = None;
            self.history_coord.snapshot_dirty_by_save = false;
            self.history_coord.snapshot = SnapshotState::Ready;
            self.history_coord.changes_dirty = true;
            self.history_coord.cli_attached = true;
            if self.toast.as_deref() == Some(tr(self.lang, Key::StatusSnapshotPreparing)) {
                self.toast = None;
            }
            if self.right_tab == RightTab::Changes {
                self.refresh_changes_async();
            }
        } else if matches!(outcome.result, CliStartResult::Ready(_))
            && outcome.snapshot_session_id.is_some()
        {
            self.history_coord.cli_attached = true;
        }
        match outcome.result {
            CliStartResult::Ready(handle) => {
                if pending.permission_mode != self.agent.permission_mode {
                    let _ = handle.close();
                    if let (Some(ConfiguredProfile::Cli(cli)), Some(root)) = (
                        self.agent.active_profile().cloned(),
                        self.folder_root().map(Path::to_path_buf),
                    ) {
                        let _ = self.spawn_cli_start(
                            cli,
                            root,
                            pending.prompt_text,
                            false,
                            pending.is_preconnect,
                        );
                    } else {
                        self.finish_history_turn_if_running();
                        self.cleanup_empty_ready_history_session();
                    }
                } else {
                    self.agent.preconnect_failed_fp = None;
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
                        && controls.current_model_id.as_deref() != Some(requested_model.as_str())
                        && handle.set_model(requested_model).is_err()
                        && let Some(cur) = controls.current_model_id.clone()
                    {
                        self.agent.selected_model_id = cur;
                    }
                    if let Some(level_id) = match_cli_thought_level(
                        &controls,
                        &self.agent.selected_model_id,
                        self.agent.effort,
                    ) && controls.current_thought_level_id.as_deref() != Some(level_id.as_str())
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
                    if let Some(prompt_text) = pending.prompt_text {
                        let sid = outcome
                            .snapshot_session_id
                            .or_else(|| self.history_session_id.clone());
                        let resumed = sid.as_deref().is_some_and(|s| self.resume_history_turn(s));
                        if resumed {
                            let submit_res = match self.agent.backend.as_ref() {
                                Some(ActiveBackend::Cli { handle, .. }) => {
                                    handle.submit(TurnInput { text: prompt_text })
                                }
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
            }
            CliStartResult::SnapshotFailed(key) => {
                self.history_note = Some(key);
                if self.history_session_id.is_none() {
                    self.history_coord.snapshot = SnapshotState::Failed {
                        error: tr(self.lang, key).to_owned(),
                    };
                }
                self.agent.preconnect_failed_fp = Some(pending.fingerprint);
                if !pending.is_preconnect {
                    self.finish_history_turn_if_running();
                    let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                    self.agent
                        .messages
                        .push(AgentMessage::notice(msg.clone(), false));
                    self.toast = Some(msg);
                } else if self.toast.as_deref() == Some(tr(self.lang, Key::StatusSnapshotPreparing))
                {
                    self.toast = Some(tr(self.lang, Key::AgentSnapshotRequired).to_owned());
                }
            }
            CliStartResult::StartFailed(err) => {
                self.finish_history_turn_if_running();
                self.cleanup_empty_ready_history_session();
                self.agent.preconnect_failed_fp = Some(pending.fingerprint);
                if !pending.is_preconnect {
                    let secrets = self.agent.all_active_secrets();
                    let msg = redact_secrets(
                        localized_runtime_error(self.lang, &err),
                        secrets.iter().map(String::as_str),
                    );
                    self.agent
                        .messages
                        .push(AgentMessage::notice(msg.clone(), false));
                    self.toast = Some(msg);
                }
            }
            CliStartResult::Cancelled => {
                self.finish_history_turn_if_running();
                self.cleanup_empty_ready_history_session();
            }
        }
    }

    pub(super) fn handle_cli_start_disconnected(&mut self, mut pending: PendingCliStart) {
        if let Some(join) = pending.join.take() {
            let _ = join.join();
        }
        self.agent.preconnect_failed_fp = Some(pending.fingerprint);
        if !pending.is_preconnect {
            self.finish_history_turn_if_running();
            let msg = tr(self.lang, Key::AgentErrSpawnFailed).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
        }
        self.cleanup_empty_ready_history_session();
    }
}
