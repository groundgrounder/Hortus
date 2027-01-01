// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Async cancellable history snapshot coordinator, background `Changes` review, and `recover()`.

use crate::i18n::{Key, tr};
use crate::ui::SelectableList;
use crate::workspace::agent::ConnectionFingerprint;
use crate::workspace::history::{ChangeItem, compute_changes};
use crate::workspace::{RightTab, Workspace};
use hortus_history::{HistoryStore, SessionRecord, SessionState};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread::JoinHandle;

#[derive(Clone, Debug)]
pub(crate) struct PendingAgentTurn {
    pub(crate) text: String,
    pub(crate) profile_id: String,
    pub(crate) fingerprint: ConnectionFingerprint,
}

pub(crate) struct SnapshotOutcome {
    pub(crate) generation: u64,
    pub(crate) result: Result<SessionRecord, String>,
}

pub(crate) enum SnapshotState {
    Idle,
    Pending {
        generation: u64,
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<SnapshotOutcome>,
        join: Option<JoinHandle<()>>,
        pending_agent_prompt: Option<Box<PendingAgentTurn>>,
    },
    Ready,
    Failed {
        #[allow(dead_code)]
        error: String,
    },
}

pub(crate) struct ReviewOutcome {
    pub(crate) generation: u64,
    pub(crate) session_id: String,
    pub(crate) result: Result<Vec<ChangeItem>, String>,
}

pub(crate) enum ReviewState {
    Idle,
    Pending {
        generation: u64,
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<ReviewOutcome>,
        join: Option<JoinHandle<()>>,
    },
    Ready,
    Failed,
}

pub(crate) struct HistoryCoordinator {
    pub(crate) snapshot: SnapshotState,
    pub(crate) snapshot_gen: u64,
    pub(crate) review: ReviewState,
    pub(crate) review_gen: u64,
    pub(crate) changes_dirty: bool,
    pub(crate) snapshot_dirty_by_save: bool,
    pub(crate) cli_attached: bool,
    pub(crate) reapers: Vec<JoinHandle<()>>,
    pub(crate) recover_started: bool,
    pub(crate) recover_join: Option<JoinHandle<()>>,
}

impl Default for HistoryCoordinator {
    fn default() -> Self {
        Self {
            snapshot: SnapshotState::Idle,
            snapshot_gen: 0,
            review: ReviewState::Idle,
            review_gen: 0,
            changes_dirty: false,
            snapshot_dirty_by_save: false,
            cli_attached: false,
            reapers: Vec::new(),
            recover_started: false,
            recover_join: None,
        }
    }
}

fn delete_unused_ready_session(data_root: &Path, session_id: &str) {
    let store = HistoryStore::new(data_root.to_path_buf());
    if let Ok(rec) = store.record(session_id)
        && rec.state == SessionState::Ready
        && !store.has_transcript(session_id)
    {
        let _ = store.delete_session(session_id);
    }
}

impl Workspace {
    pub(crate) fn spawn_history_recover_once(&mut self) {
        if self.history_coord.recover_started || !self.create_history_snapshot {
            return;
        }
        let Some(store) = self.history_store.as_ref() else {
            return;
        };
        let data_root = store.data_root().to_path_buf();
        self.history_coord.recover_started = true;
        if let Ok(handle) = std::thread::Builder::new()
            .name("hortus-tui-hist-recover".into())
            .spawn(move || {
                let _ = HistoryStore::new(data_root).recover();
            })
        {
            self.history_coord.recover_join = Some(handle);
        }
    }

    pub fn history_snapshot_pending(&self) -> bool {
        matches!(self.history_coord.snapshot, SnapshotState::Pending { .. })
    }

    pub(crate) fn snapshot_has_pending_agent_prompt(&self) -> bool {
        matches!(
            self.history_coord.snapshot,
            SnapshotState::Pending {
                pending_agent_prompt: Some(_),
                ..
            }
        )
    }

    pub fn changes_refresh_pending(&self) -> bool {
        matches!(self.history_coord.review, ReviewState::Pending { .. })
    }

    pub(crate) fn reap_finished_history_workers(&mut self) {
        self.history_coord.reapers.retain(|h| !h.is_finished());
        if self
            .history_coord
            .recover_join
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(h) = self.history_coord.recover_join.take()
        {
            let _ = h.join();
        }
    }

    pub(crate) fn join_history_reapers(&mut self) {
        for reaper in self.history_coord.reapers.drain(..) {
            let _ = reaper.join();
        }
        if self
            .history_coord
            .recover_join
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(h) = self.history_coord.recover_join.take()
        {
            let _ = h.join();
        }
    }

    /// Starts a background cancellable history snapshot for the Changes rail.
    pub fn start_history_tracking(&mut self) -> bool {
        self.start_async_history_snapshot(None)
    }

    pub(crate) fn start_async_history_snapshot(
        &mut self,
        pending_turn: Option<PendingAgentTurn>,
    ) -> bool {
        if let SnapshotState::Pending {
            pending_agent_prompt,
            ..
        } = &mut self.history_coord.snapshot
        {
            if let Some(turn) = pending_turn
                && pending_agent_prompt.is_none()
            {
                *pending_agent_prompt = Some(Box::new(turn));
                self.toast = Some(tr(self.lang, Key::StatusSnapshotPreparing).to_owned());
                return true;
            }
            return false;
        }
        if self.cli_start_creates_snapshot() {
            if pending_turn.is_none() {
                self.toast = Some(tr(self.lang, Key::StatusSnapshotPreparing).to_owned());
                return true;
            }
            return false;
        }
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return false;
        };
        if crate::doc::staging::verify_vault_root(&root, self.folder_root_id()).is_err() {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            self.toast = Some(tr(self.lang, Key::StatusSnapshotUnavailable).to_owned());
            return false;
        }
        if let Some(cfg) = self.config_store.as_ref()
            && cfg.validate_vault(&root).is_err()
        {
            self.history_note = Some(Key::StatusHistorySkippedVault);
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return false;
        }
        let Some(store) = self.history_store.as_ref() else {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            self.toast = Some(tr(self.lang, Key::StatusSnapshotUnavailable).to_owned());
            return false;
        };
        let Ok(canonical) = fs::canonicalize(&root) else {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            self.toast = Some(tr(self.lang, Key::StatusSnapshotUnavailable).to_owned());
            return false;
        };
        let data_root: PathBuf = store.data_root().to_path_buf();
        self.history_coord.snapshot_gen = self.history_coord.snapshot_gen.wrapping_add(1);
        let generation = self.history_coord.snapshot_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let spawn_res = std::thread::Builder::new()
            .name("hortus-tui-snapshot".into())
            .spawn(move || {
                let worker_store = HistoryStore::new(data_root);
                let result = worker_store
                    .begin(&canonical, Some(&cancel_worker))
                    .map_err(|e| e.to_string());
                let _ = tx.send(SnapshotOutcome { generation, result });
            });
        let Ok(join) = spawn_res else {
            self.history_note = Some(Key::StatusSnapshotUnavailable);
            self.history_coord.snapshot = SnapshotState::Failed {
                error: "spawn failed".into(),
            };
            self.toast = Some(tr(self.lang, Key::StatusSnapshotUnavailable).to_owned());
            return false;
        };
        self.history_note = None;
        self.history_coord.snapshot = SnapshotState::Pending {
            generation,
            cancel,
            rx,
            join: Some(join),
            pending_agent_prompt: pending_turn.map(Box::new),
        };
        self.toast = Some(tr(self.lang, Key::StatusSnapshotPreparing).to_owned());
        true
    }

    pub fn cancel_pending_snapshot(&mut self, restore_draft: bool, join_sync: bool) -> bool {
        self.reap_finished_history_workers();
        let prev = std::mem::replace(&mut self.history_coord.snapshot, SnapshotState::Idle);
        let SnapshotState::Pending {
            cancel,
            rx,
            join,
            pending_agent_prompt,
            ..
        } = prev
        else {
            self.history_coord.snapshot = prev;
            return false;
        };
        self.history_coord.snapshot_gen = self.history_coord.snapshot_gen.wrapping_add(1);
        cancel.store(true, Ordering::Release);
        if restore_draft
            && let Some(turn) = pending_agent_prompt
            && self.agent.draft.as_str().trim().is_empty()
        {
            self.agent.draft.set(&turn.text);
        }
        let data_root = self
            .history_store
            .as_ref()
            .map(|s| s.data_root().to_path_buf());
        let reap = move || {
            if let Some(handle) = join {
                let _ = handle.join();
            }
            while let Ok(outcome) = rx.try_recv() {
                if let Ok(rec) = outcome.result
                    && let Some(ref root) = data_root
                {
                    delete_unused_ready_session(root, &rec.id);
                }
            }
        };
        if join_sync {
            reap();
        } else if let Ok(reaper) = std::thread::Builder::new()
            .name("hortus-tui-snap-reap".into())
            .spawn(reap)
        {
            self.history_coord.reapers.push(reaper);
        }
        true
    }

    pub fn refresh_changes_async(&mut self) {
        self.cancel_pending_review(false);
        let (Some(store), Some(session_id)) =
            (self.history_store.as_ref(), self.history_session_id.clone())
        else {
            self.changes.clear();
            self.history_coord.changes_dirty = false;
            return;
        };
        let data_root = store.data_root().to_path_buf();
        let worker_sid = session_id.clone();
        self.history_coord.review_gen = self.history_coord.review_gen.wrapping_add(1);
        let generation = self.history_coord.review_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let spawn_res = std::thread::Builder::new()
            .name("hortus-tui-review".into())
            .spawn(move || {
                let worker_store = HistoryStore::new(data_root);
                let result = compute_changes(&worker_store, &worker_sid, Some(&cancel_worker));
                let _ = tx.send(ReviewOutcome {
                    generation,
                    session_id: worker_sid,
                    result,
                });
            });
        if let Ok(join) = spawn_res {
            self.history_coord.changes_dirty = false;
            self.history_coord.review = ReviewState::Pending {
                generation,
                cancel,
                rx,
                join: Some(join),
            };
        } else {
            self.history_coord.review = ReviewState::Failed;
        }
    }

    pub(crate) fn cancel_pending_review(&mut self, join_sync: bool) {
        self.reap_finished_history_workers();
        let prev = std::mem::replace(&mut self.history_coord.review, ReviewState::Idle);
        let ReviewState::Pending {
            cancel, rx, join, ..
        } = prev
        else {
            self.history_coord.review = prev;
            return;
        };
        self.history_coord.review_gen = self.history_coord.review_gen.wrapping_add(1);
        cancel.store(true, Ordering::Release);
        let reap = move || {
            drop(rx);
            if let Some(handle) = join {
                let _ = handle.join();
            }
        };
        if join_sync {
            reap();
        } else if let Ok(reaper) = std::thread::Builder::new()
            .name("hortus-tui-rev-reap".into())
            .spawn(reap)
        {
            self.history_coord.reapers.push(reaper);
        }
    }

    pub fn poll_history_events(&mut self) -> bool {
        self.reap_finished_history_workers();
        let mut changed = false;

        let snap_poll = match &self.history_coord.snapshot {
            SnapshotState::Pending { rx, .. } => Some(rx.try_recv()),
            _ => None,
        };
        match snap_poll {
            Some(Ok(outcome)) => {
                let prev = std::mem::replace(&mut self.history_coord.snapshot, SnapshotState::Idle);
                if let SnapshotState::Pending {
                    generation: pending_gen,
                    mut join,
                    pending_agent_prompt,
                    ..
                } = prev
                {
                    if let Some(handle) = join.take() {
                        let _ = handle.join();
                    }
                    changed = true;
                    if outcome.generation != pending_gen
                        || outcome.generation != self.history_coord.snapshot_gen
                    {
                        if let Ok(rec) = outcome.result
                            && let Some(store) = self.history_store.as_ref()
                        {
                            delete_unused_ready_session(store.data_root(), &rec.id);
                        }
                    } else {
                        match outcome.result {
                            Ok(rec) => {
                                let sid = rec.id.clone();
                                self.history_session_id = Some(rec.id);
                                self.history_session_created_by_self = true;
                                self.history_turn_started = false;
                                self.history_note = None;
                                self.history_coord.snapshot_dirty_by_save = false;
                                self.history_coord.cli_attached = false;
                                self.history_coord.snapshot = SnapshotState::Ready;
                                self.history_coord.changes_dirty = true;
                                if self.toast.as_deref()
                                    == Some(tr(self.lang, Key::StatusSnapshotPreparing))
                                {
                                    self.toast = None;
                                }
                                if self.right_tab == RightTab::Changes {
                                    self.refresh_changes_async();
                                }
                                if let Some(turn) = pending_agent_prompt {
                                    let current_fp = self
                                        .agent
                                        .active_profile()
                                        .map(ConnectionFingerprint::from_profile);
                                    if turn.profile_id == self.agent.selected_profile_id
                                        && current_fp.as_ref() == Some(&turn.fingerprint)
                                    {
                                        self.dispatch_agent_message_with_session(turn.text, &sid);
                                    } else if self.agent.draft.as_str().trim().is_empty() {
                                        self.agent.draft.set(&turn.text);
                                    }
                                } else {
                                    self.maybe_preconnect_agent();
                                }
                            }
                            Err(err) => {
                                if err == "history.cancelled" {
                                    self.history_coord.snapshot = SnapshotState::Idle;
                                    self.toast = Some(
                                        tr(self.lang, Key::StatusSnapshotCancelled).to_owned(),
                                    );
                                } else {
                                    self.history_coord.snapshot =
                                        SnapshotState::Failed { error: err };
                                    self.history_note = Some(Key::StatusSnapshotUnavailable);
                                    let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                                    if pending_agent_prompt.is_some() {
                                        self.agent.messages.push(
                                            crate::workspace::agent::AgentMessage::notice(
                                                msg.clone(),
                                                false,
                                            ),
                                        );
                                        self.agent.scroll_from_bottom = 0;
                                    }
                                    self.toast = Some(msg);
                                }
                                if let Some(turn) = pending_agent_prompt
                                    && self.agent.draft.as_str().trim().is_empty()
                                {
                                    self.agent.draft.set(&turn.text);
                                }
                            }
                        }
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                let prev = std::mem::replace(&mut self.history_coord.snapshot, SnapshotState::Idle);
                if let SnapshotState::Pending {
                    mut join,
                    pending_agent_prompt,
                    ..
                } = prev
                {
                    if let Some(handle) = join.take() {
                        let _ = handle.join();
                    }
                    self.history_coord.snapshot = SnapshotState::Failed {
                        error: "worker disconnected".into(),
                    };
                    self.history_note = Some(Key::StatusSnapshotUnavailable);
                    self.toast = Some(tr(self.lang, Key::AgentSnapshotRequired).to_owned());
                    if let Some(turn) = pending_agent_prompt
                        && self.agent.draft.as_str().trim().is_empty()
                    {
                        self.agent.draft.set(&turn.text);
                    }
                    changed = true;
                }
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }

        let review_poll = match &self.history_coord.review {
            ReviewState::Pending { rx, .. } => Some(rx.try_recv()),
            _ => None,
        };
        match review_poll {
            Some(Ok(outcome)) => {
                let prev = std::mem::replace(&mut self.history_coord.review, ReviewState::Idle);
                if let ReviewState::Pending {
                    generation: pending_gen,
                    mut join,
                    ..
                } = prev
                {
                    if let Some(handle) = join.take() {
                        let _ = handle.join();
                    }
                    if outcome.generation == pending_gen
                        && outcome.generation == self.history_coord.review_gen
                        && self.history_session_id.as_deref() == Some(outcome.session_id.as_str())
                    {
                        match outcome.result {
                            Ok(items) => {
                                self.changes = items;
                                if self.right_tab == RightTab::Changes {
                                    SelectableList::clamp(
                                        &mut self.right_selected,
                                        self.changes.len(),
                                    );
                                }
                                self.history_coord.review = ReviewState::Ready;
                            }
                            Err(_) => {
                                self.history_coord.review = ReviewState::Failed;
                            }
                        }
                        changed = true;
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                let prev = std::mem::replace(&mut self.history_coord.review, ReviewState::Idle);
                if let ReviewState::Pending { mut join, .. } = prev {
                    if let Some(handle) = join.take() {
                        let _ = handle.join();
                    }
                    self.history_coord.review = ReviewState::Failed;
                    changed = true;
                }
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }

        changed
    }
}
