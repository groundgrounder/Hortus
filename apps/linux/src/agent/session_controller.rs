// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生 Agent 面板会话控制器：独立后台会话线程串联快照硬闸门、协议建链/恢复、
//! 35 ms 增量合流与命令异步派发，确保 GTK 主线程零阻塞且退出零线程/子进程残留。

use crate::agent::protocol_bridge::{
    RuntimeFactory, adapter_name, build_session_config_with_proxy_fallback,
    current_process_proxy_env, localize_runtime_error,
};
use crate::agent::transcript::AgentPersistenceHandle;
use crate::core::NotifyQueue;
use hortus_agent::{
    AgentEvent, ApprovalDecision, ApprovalId, EngineSessionId, ExitOutcome, ItemId, PermissionMode,
    ReplayedEntry, TurnId, TurnInput,
};
use hortus_config::AgentProfile;
use hortus_ffi::WorkspaceCore;
use hortus_history::SessionState as HistorySessionState;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const DELTA_COALESCE_WINDOW: Duration = Duration::from_millis(35);
const COMMAND_POLL_SLICE: Duration = Duration::from_millis(10);
const MAX_COALESCED_BYTES: usize = 16 * 1024;

static LIVE_AGENT_SESSION_THREADS: AtomicUsize = AtomicUsize::new(0);

struct SessionThreadGuard;

impl Drop for SessionThreadGuard {
    fn drop(&mut self) {
        LIVE_AGENT_SESSION_THREADS.fetch_sub(1, Ordering::Release);
    }
}

#[cfg(test)]
pub fn live_agent_session_threads() -> usize {
    LIVE_AGENT_SESSION_THREADS.load(Ordering::Acquire)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSessionPhase {
    Idle,
    Preconnecting,
    Snapshotting,
    Connecting,
    Ready,
    Running,
    AwaitingApproval,
    Cancelling,
    Exited,
    Failed,
}

impl PanelSessionPhase {
    /// 当前是否存在活跃中的 Agent 轮次或用户触发的建链/快照任务。
    /// 后台无待发消息的纯预连接（`Preconnecting`）不视为活跃任务，不触发关闭确认或 `Esc` 中止。
    pub fn has_active_turn(self) -> bool {
        matches!(
            self,
            Self::Snapshotting
                | Self::Connecting
                | Self::Running
                | Self::AwaitingApproval
                | Self::Cancelling
        )
    }

    /// 当前阶段是否允许通过 `Esc` 触发中止（`Cancelling` 不重复触发）。
    pub fn can_cancel_with_escape(self) -> bool {
        self.has_active_turn() && self != Self::Cancelling
    }

    pub fn is_busy(self) -> bool {
        self.has_active_turn()
    }
}

#[derive(Clone, Debug)]
pub enum SessionStartMode {
    /// 面板可见后台预连接：0 快照、无待发消息、意外审批自动拒绝。
    Preconnect,
    /// 冷启动发送首条消息：先过全库快照硬闸门，达 Ready 后建链并提交。
    ColdStartWithPrompt { prompt: String, title: String },
    /// 恢复历史会话：快照有效时原位复用既有本地会话与快照（0 增殖），无效时回退新建快照。
    Resume {
        external_session_id: String,
        reuse_local_session_id: Option<String>,
        snapshot_valid: bool,
        title: Option<String>,
        need_replay_fallback: bool,
    },
}

#[derive(Clone, Debug)]
pub enum ControllerEvent {
    SnapshotReady {
        gen_id: u64,
    },
    SnapshotBound {
        gen_id: u64,
        local_session_id: String,
        #[allow(dead_code)]
        external_session_id: String,
        #[allow(dead_code)]
        adapter: String,
    },
    SnapshotFailed {
        gen_id: u64,
        error: String,
        keep_preconnected: bool,
    },
    SnapshotCancelled {
        gen_id: u64,
        keep_preconnected: bool,
    },
    ConnectFailed {
        gen_id: u64,
        error: String,
        retryable: bool,
    },
    ReplayedHistory {
        gen_id: u64,
        entries: Vec<ReplayedEntry>,
    },
    Agent {
        gen_id: u64,
        event: AgentEvent,
    },
    CommandError {
        gen_id: u64,
        error: String,
    },
}

enum ActorCmd {
    Submit(TurnInput),
    EnsureSnapshotAndSubmit { input: TurnInput, title: String },
    SetModel(String),
    SetThoughtLevel(String),
    Cancel(TurnId),
    Decide(ApprovalId, ApprovalDecision),
    Close,
}

pub struct SessionStartRequest {
    pub gen_id: u64,
    pub core: Arc<WorkspaceCore>,
    pub persistence: AgentPersistenceHandle,
    pub runtime_factory: Arc<dyn RuntimeFactory>,
    pub vault_root: String,
    pub login_path: Option<String>,
    pub login_proxy_env: BTreeMap<String, String>,
    pub profile: AgentProfile,
    pub permission_mode: PermissionMode,
    pub mode: SessionStartMode,
    pub hortus_cli_command: String,
}

/// 主线程持有的轻量异步会话客户端；所有操作严格非阻塞。
pub struct ActiveSessionClient {
    cmd_tx: mpsc::Sender<ActorCmd>,
    stop_flag: Arc<AtomicBool>,
    snapshot_cancel_flag: Arc<AtomicBool>,
    queue: Arc<NotifyQueue<ControllerEvent>>,
}

impl ActiveSessionClient {
    pub fn submit(&self, text: String) -> bool {
        self.cmd_tx
            .send(ActorCmd::Submit(TurnInput { text }))
            .is_ok()
    }

    pub fn ensure_snapshot_and_submit(&self, text: String, title: String) -> bool {
        self.snapshot_cancel_flag.store(false, Ordering::Release);
        self.cmd_tx
            .send(ActorCmd::EnsureSnapshotAndSubmit {
                input: TurnInput { text },
                title,
            })
            .is_ok()
    }

    pub fn set_model(&self, model_id: String) -> bool {
        self.cmd_tx.send(ActorCmd::SetModel(model_id)).is_ok()
    }

    pub fn set_thought_level(&self, level_id: String) -> bool {
        self.cmd_tx
            .send(ActorCmd::SetThoughtLevel(level_id))
            .is_ok()
    }

    pub fn cancel(&self, turn: TurnId) -> bool {
        self.cmd_tx.send(ActorCmd::Cancel(turn)).is_ok()
    }

    pub fn decide(&self, id: ApprovalId, decision: ApprovalDecision) -> bool {
        self.cmd_tx.send(ActorCmd::Decide(id, decision)).is_ok()
    }

    /// 取消预连接句柄上正在进行的首条消息前快照，但保留已就绪的预连接会话以便重试。
    pub fn cancel_pending_snapshot(&self) {
        self.snapshot_cancel_flag.store(true, Ordering::Release);
    }

    /// 非阻塞通知后台线程取消快照或关闭协议会话并回收子进程。
    pub fn request_close(&self) {
        self.stop_flag.store(true, Ordering::Release);
        self.snapshot_cancel_flag.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(ActorCmd::Close);
        self.queue.close();
    }
}

/// 增量事件合流器：在 35 ms 窗口内合并相邻同 `(turn, item)` 的文本/思考增量，
/// 非增量事件到达时立即冲刷，保证严格因果顺序。
#[derive(Default)]
struct DeltaCoalescer {
    pending_text: Option<(TurnId, ItemId, String)>,
    pending_thought: Option<(TurnId, ItemId, String)>,
    flush_deadline: Option<Instant>,
}

impl DeltaCoalescer {
    fn push_text(
        &mut self,
        turn: TurnId,
        item: ItemId,
        text: String,
        now: Instant,
        mut emit: impl FnMut(AgentEvent),
    ) {
        self.flush_thought(&mut emit);
        let can_append = self.pending_text.as_ref().is_some_and(|(t, i, buf)| {
            *t == turn && *i == item && buf.len() + text.len() <= MAX_COALESCED_BYTES
        });
        if can_append {
            if let Some((_, _, ref mut buf)) = self.pending_text {
                buf.push_str(&text);
            }
        } else {
            self.flush_text(&mut emit);
            self.pending_text = Some((turn, item, text));
            self.flush_deadline = Some(now + DELTA_COALESCE_WINDOW);
        }
        if self
            .pending_text
            .as_ref()
            .is_some_and(|(_, _, buf)| buf.len() >= MAX_COALESCED_BYTES)
        {
            self.flush_text(&mut emit);
        }
    }

    fn push_thought(
        &mut self,
        turn: TurnId,
        item: ItemId,
        text: String,
        now: Instant,
        mut emit: impl FnMut(AgentEvent),
    ) {
        self.flush_text(&mut emit);
        let can_append = self.pending_thought.as_ref().is_some_and(|(t, i, buf)| {
            *t == turn && *i == item && buf.len() + text.len() <= MAX_COALESCED_BYTES
        });
        if can_append {
            if let Some((_, _, ref mut buf)) = self.pending_thought {
                buf.push_str(&text);
            }
        } else {
            self.flush_thought(&mut emit);
            self.pending_thought = Some((turn, item, text));
            self.flush_deadline = Some(now + DELTA_COALESCE_WINDOW);
        }
        if self
            .pending_thought
            .as_ref()
            .is_some_and(|(_, _, buf)| buf.len() >= MAX_COALESCED_BYTES)
        {
            self.flush_thought(&mut emit);
        }
    }

    fn flush_text(&mut self, emit: &mut impl FnMut(AgentEvent)) {
        if let Some((turn, item, text)) = self.pending_text.take() {
            emit(AgentEvent::TextDelta { turn, item, text });
            if self.pending_thought.is_none() {
                self.flush_deadline = None;
            }
        }
    }

    fn flush_thought(&mut self, emit: &mut impl FnMut(AgentEvent)) {
        if let Some((turn, item, text)) = self.pending_thought.take() {
            emit(AgentEvent::ThoughtDelta { turn, item, text });
            if self.pending_text.is_none() {
                self.flush_deadline = None;
            }
        }
    }

    fn flush_all(&mut self, emit: &mut impl FnMut(AgentEvent)) {
        self.flush_thought(emit);
        self.flush_text(emit);
    }

    fn flush_if_due(&mut self, now: Instant, emit: &mut impl FnMut(AgentEvent)) {
        if self.flush_deadline.is_some_and(|deadline| now >= deadline) {
            self.flush_all(emit);
        }
    }

    fn poll_timeout(&self, now: Instant) -> Duration {
        match self.flush_deadline {
            Some(deadline) => COMMAND_POLL_SLICE.min(deadline.saturating_duration_since(now)),
            None => COMMAND_POLL_SLICE,
        }
    }
}

/// 在独立后台线程启动快照闸门 + 协议会话循环，返回非阻塞客户端与零轮询 `NotifyQueue`。
pub fn spawn_session_actor(
    req: SessionStartRequest,
) -> (ActiveSessionClient, Arc<NotifyQueue<ControllerEvent>>) {
    let queue = NotifyQueue::new();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let snapshot_cancel_flag = Arc::new(AtomicBool::new(false));
    let (cmd_tx, cmd_rx) = mpsc::channel();

    let queue_bg = Arc::clone(&queue);
    let stop_bg = Arc::clone(&stop_flag);
    let snap_cancel_bg = Arc::clone(&snapshot_cancel_flag);
    let gen_id = req.gen_id;

    LIVE_AGENT_SESSION_THREADS.fetch_add(1, Ordering::Release);
    let spawned = thread::Builder::new()
        .name("hortus-agent-session".to_string())
        .spawn(move || {
            let _guard = SessionThreadGuard;
            run_session_actor(req, cmd_rx, stop_bg, snap_cancel_bg, queue_bg);
        });
    if spawned.is_err() {
        LIVE_AGENT_SESSION_THREADS.fetch_sub(1, Ordering::Release);
        queue.push(ControllerEvent::ConnectFailed {
            gen_id,
            error: crate::i18n::tr(crate::i18n::Key::ErrThread).to_string(),
            retryable: true,
        });
        queue.close();
    }

    let client = ActiveSessionClient {
        cmd_tx,
        stop_flag,
        snapshot_cancel_flag,
        queue: Arc::clone(&queue),
    };
    (client, queue)
}

fn resolve_session_hortus_cli_command(
    explicit: &str,
    cli_dir: Option<std::path::PathBuf>,
    effective_path: &str,
) -> String {
    let trimmed = explicit.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    crate::services::mcp_helper::resolve_existing_hortus_cli_command_with(
        cli_dir,
        Some(std::ffi::OsStr::new(effective_path)),
    )
    .unwrap_or_default()
}

fn create_snapshot_hard_gate(
    core: &Arc<WorkspaceCore>,
    persistence: &AgentPersistenceHandle,
    gen_id: u64,
    vault_root: &str,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<String, Result<(), String>> {
    if cancel_flag.load(Ordering::Acquire) {
        return Err(Ok(()));
    }
    match core.begin_agent_session_cancellable(vault_root.to_string(), Arc::clone(cancel_flag)) {
        Ok(record)
            if record.state == HistorySessionState::Ready
                && !cancel_flag.load(Ordering::Acquire) =>
        {
            persistence.claim_session(&record.id, gen_id);
            Ok(record.id)
        }
        Ok(record) => {
            persistence.claim_session(&record.id, gen_id);
            persistence.mark_state(
                Arc::clone(core),
                record.id,
                gen_id,
                "cancelled".to_string(),
                None,
            );
            if cancel_flag.load(Ordering::Acquire) {
                Err(Ok(()))
            } else {
                Err(Err("history.snapshot_not_ready".to_string()))
            }
        }
        Err(err) => {
            if cancel_flag.load(Ordering::Acquire) {
                Err(Ok(()))
            } else {
                Err(Err(err.to_string()))
            }
        }
    }
}

fn run_session_actor(
    req: SessionStartRequest,
    cmd_rx: mpsc::Receiver<ActorCmd>,
    stop_flag: Arc<AtomicBool>,
    snapshot_cancel_flag: Arc<AtomicBool>,
    queue: Arc<NotifyQueue<ControllerEvent>>,
) {
    let gen_id = req.gen_id;
    let is_stopped = |flag: &AtomicBool, rx: &mpsc::Receiver<ActorCmd>| -> bool {
        if flag.load(Ordering::Acquire) {
            return true;
        }
        matches!(rx.try_recv(), Ok(ActorCmd::Close))
    };

    let (
        mut local_session_id,
        reused_in_place,
        resume_external_id,
        mut pending_initial,
        initial_title,
        need_replay_fallback,
    ) = match req.mode {
        SessionStartMode::Preconnect => (None, false, None, None, None, false),
        SessionStartMode::ColdStartWithPrompt { prompt, title } => {
            if is_stopped(&stop_flag, &cmd_rx) {
                queue.push(ControllerEvent::SnapshotCancelled {
                    gen_id,
                    keep_preconnected: false,
                });
                queue.close();
                return;
            }
            let local_id = match create_snapshot_hard_gate(
                &req.core,
                &req.persistence,
                gen_id,
                &req.vault_root,
                &stop_flag,
            ) {
                Ok(id) => id,
                Err(Ok(())) => {
                    queue.push(ControllerEvent::SnapshotCancelled {
                        gen_id,
                        keep_preconnected: false,
                    });
                    queue.close();
                    return;
                }
                Err(Err(error)) => {
                    queue.push(ControllerEvent::SnapshotFailed {
                        gen_id,
                        error,
                        keep_preconnected: false,
                    });
                    queue.close();
                    return;
                }
            };
            if is_stopped(&stop_flag, &cmd_rx) {
                req.persistence.mark_state(
                    Arc::clone(&req.core),
                    local_id,
                    gen_id,
                    "cancelled".to_string(),
                    None,
                );
                queue.push(ControllerEvent::SnapshotCancelled {
                    gen_id,
                    keep_preconnected: false,
                });
                queue.close();
                return;
            }
            queue.push(ControllerEvent::SnapshotReady { gen_id });
            (
                Some(local_id),
                false,
                None,
                Some(prompt),
                Some(title),
                false,
            )
        }
        SessionStartMode::Resume {
            external_session_id,
            reuse_local_session_id,
            snapshot_valid,
            title,
            need_replay_fallback,
        } => {
            if is_stopped(&stop_flag, &cmd_rx) {
                queue.push(ControllerEvent::SnapshotCancelled {
                    gen_id,
                    keep_preconnected: false,
                });
                queue.close();
                return;
            }
            // 原位恢复前先冲刷串行持久化队列，确保先前落盘全部完成后再复用 session.json。
            req.persistence.flush_sync();
            let mut reused = false;
            let local_id = if snapshot_valid
                && let Some(ref reuse_id) = reuse_local_session_id
                && let Ok(detail) = req.core.resume_local_agent_session(reuse_id.clone())
            {
                req.persistence.claim_session(&detail.base.id, gen_id);
                reused = true;
                detail.base.id
            } else {
                match create_snapshot_hard_gate(
                    &req.core,
                    &req.persistence,
                    gen_id,
                    &req.vault_root,
                    &stop_flag,
                ) {
                    Ok(id) => id,
                    Err(Ok(())) => {
                        queue.push(ControllerEvent::SnapshotCancelled {
                            gen_id,
                            keep_preconnected: false,
                        });
                        queue.close();
                        return;
                    }
                    Err(Err(error)) => {
                        queue.push(ControllerEvent::SnapshotFailed {
                            gen_id,
                            error,
                            keep_preconnected: false,
                        });
                        queue.close();
                        return;
                    }
                }
            };
            if is_stopped(&stop_flag, &cmd_rx) {
                let state = if reused { "exited" } else { "cancelled" };
                req.persistence.mark_state(
                    Arc::clone(&req.core),
                    local_id,
                    gen_id,
                    state.to_string(),
                    None,
                );
                queue.push(ControllerEvent::SnapshotCancelled {
                    gen_id,
                    keep_preconnected: false,
                });
                queue.close();
                return;
            }
            queue.push(ControllerEvent::SnapshotReady { gen_id });
            (
                Some(local_id),
                reused,
                Some(external_session_id),
                None,
                title,
                need_replay_fallback,
            )
        }
    };

    // 阶段 2：构建 SessionConfig（含登录 Shell 代理兜底）并启动/恢复协议会话。
    let effective_path = req.core.effective_agent_path(req.login_path.clone());
    let probed_exec = req
        .core
        .probe_agent_profile_with_path(
            req.profile.command.clone(),
            req.profile.args.clone(),
            req.profile.adapter.clone(),
            req.login_path.clone(),
        )
        .executable;
    let hortus_cli_command = resolve_session_hortus_cli_command(
        &req.hortus_cli_command,
        crate::terminal::process::discover_hortus_cli_dir(),
        &effective_path,
    );
    let process_proxy_env = current_process_proxy_env();
    let config = match build_session_config_with_proxy_fallback(
        &req.profile,
        probed_exec.as_deref(),
        &req.vault_root,
        &effective_path,
        &req.login_proxy_env,
        &process_proxy_env,
        &hortus_cli_command,
        req.permission_mode,
    ) {
        Ok(cfg) => cfg,
        Err(error) => {
            if let Some(ref local_id) = local_session_id {
                let fail_state = if reused_in_place {
                    "interrupted"
                } else {
                    "failed"
                };
                req.persistence.mark_state(
                    Arc::clone(&req.core),
                    local_id.clone(),
                    gen_id,
                    fail_state.to_string(),
                    None,
                );
            }
            queue.push(ControllerEvent::ConnectFailed {
                gen_id,
                error,
                retryable: false,
            });
            queue.close();
            return;
        }
    };

    if is_stopped(&stop_flag, &cmd_rx) {
        if let Some(ref local_id) = local_session_id {
            let cancel_state = if reused_in_place {
                "exited"
            } else {
                "cancelled"
            };
            req.persistence.mark_state(
                Arc::clone(&req.core),
                local_id.clone(),
                gen_id,
                cancel_state.to_string(),
                None,
            );
        }
        queue.push(ControllerEvent::SnapshotCancelled {
            gen_id,
            keep_preconnected: false,
        });
        queue.close();
        return;
    }

    let runtime = req.runtime_factory.build();
    let handle_res = match resume_external_id {
        Some(external_id) => runtime.resume(config, EngineSessionId(external_id)),
        None => runtime.start(config),
    };
    let handle = match handle_res {
        Ok(handle) => handle,
        Err(err) => {
            if let Some(ref local_id) = local_session_id {
                let fail_state = if reused_in_place {
                    "interrupted"
                } else {
                    "failed"
                };
                req.persistence.mark_state(
                    Arc::clone(&req.core),
                    local_id.clone(),
                    gen_id,
                    fail_state.to_string(),
                    None,
                );
            }
            queue.push(ControllerEvent::ConnectFailed {
                gen_id,
                error: localize_runtime_error(&err),
                retryable: true,
            });
            queue.close();
            return;
        }
    };

    if stop_flag.load(Ordering::Acquire) {
        let _ = handle.close();
        if let Some(ref local_id) = local_session_id {
            let cancel_state = if reused_in_place {
                "exited"
            } else {
                "cancelled"
            };
            req.persistence.mark_state(
                Arc::clone(&req.core),
                local_id.clone(),
                gen_id,
                cancel_state.to_string(),
                None,
            );
        }
        queue.close();
        return;
    }

    let identity = handle.identity();
    let adapter_str = adapter_name(identity.adapter).to_string();
    let external_id_str = identity.engine_session_id.0.clone();

    if let Some(ref local_id) = local_session_id {
        req.persistence.bind_meta(
            Arc::clone(&req.core),
            local_id.clone(),
            gen_id,
            adapter_str.clone(),
            external_id_str.clone(),
            Some(req.profile.id.clone()),
            initial_title.clone(),
        );
        req.persistence.mark_state(
            Arc::clone(&req.core),
            local_id.clone(),
            gen_id,
            "running".to_string(),
            None,
        );
        req.persistence.flush_sync();
        queue.push(ControllerEvent::SnapshotBound {
            gen_id,
            local_session_id: local_id.clone(),
            external_session_id: external_id_str.clone(),
            adapter: adapter_str.clone(),
        });
    }

    // 建链完成后立即推送初始 SessionControls（含当前模型与思考档位）。
    queue.push(ControllerEvent::Agent {
        gen_id,
        event: AgentEvent::ControlsUpdated(handle.controls()),
    });

    if need_replay_fallback {
        let entries = handle.replayed_entries();
        if !entries.is_empty() {
            queue.push(ControllerEvent::ReplayedHistory { gen_id, entries });
        }
    }

    // 阶段 3：单线程事件合流 + 命令异步派发主循环。
    let mut coalescer = DeltaCoalescer::default();
    let mut should_close = false;
    let mut auto_denied_approvals: HashSet<ApprovalId> = HashSet::new();

    let emit_agent = |queue: &NotifyQueue<ControllerEvent>, event: AgentEvent| {
        queue.push(ControllerEvent::Agent { gen_id, event });
    };

    loop {
        if stop_flag.load(Ordering::Acquire) {
            should_close = true;
        }
        while !should_close {
            match cmd_rx.try_recv() {
                Ok(ActorCmd::Submit(input)) => {
                    if let Err(err) = handle.submit(input) {
                        queue.push(ControllerEvent::CommandError {
                            gen_id,
                            error: localize_runtime_error(&err),
                        });
                    }
                }
                Ok(ActorCmd::EnsureSnapshotAndSubmit { input, title }) => {
                    if local_session_id.is_none() {
                        match create_snapshot_hard_gate(
                            &req.core,
                            &req.persistence,
                            gen_id,
                            &req.vault_root,
                            &snapshot_cancel_flag,
                        ) {
                            Ok(local_id) => {
                                if stop_flag.load(Ordering::Acquire) {
                                    req.persistence.mark_state(
                                        Arc::clone(&req.core),
                                        local_id,
                                        gen_id,
                                        "cancelled".to_string(),
                                        None,
                                    );
                                    should_close = true;
                                    break;
                                }
                                req.persistence.bind_meta(
                                    Arc::clone(&req.core),
                                    local_id.clone(),
                                    gen_id,
                                    adapter_str.clone(),
                                    external_id_str.clone(),
                                    Some(req.profile.id.clone()),
                                    Some(title),
                                );
                                req.persistence.mark_state(
                                    Arc::clone(&req.core),
                                    local_id.clone(),
                                    gen_id,
                                    "running".to_string(),
                                    None,
                                );
                                req.persistence.flush_sync();
                                local_session_id = Some(local_id.clone());
                                queue.push(ControllerEvent::SnapshotBound {
                                    gen_id,
                                    local_session_id: local_id,
                                    external_session_id: external_id_str.clone(),
                                    adapter: adapter_str.clone(),
                                });
                            }
                            Err(Ok(())) => {
                                if stop_flag.load(Ordering::Acquire) {
                                    should_close = true;
                                    break;
                                }
                                queue.push(ControllerEvent::SnapshotCancelled {
                                    gen_id,
                                    keep_preconnected: true,
                                });
                                continue;
                            }
                            Err(Err(error)) => {
                                queue.push(ControllerEvent::SnapshotFailed {
                                    gen_id,
                                    error,
                                    keep_preconnected: true,
                                });
                                continue;
                            }
                        }
                    }
                    if let Err(err) = handle.submit(input) {
                        queue.push(ControllerEvent::CommandError {
                            gen_id,
                            error: localize_runtime_error(&err),
                        });
                    }
                }
                Ok(ActorCmd::SetModel(model_id)) => match handle.set_model(model_id) {
                    Ok(()) => {
                        emit_agent(&queue, AgentEvent::ControlsUpdated(handle.controls()));
                    }
                    Err(err) => {
                        queue.push(ControllerEvent::CommandError {
                            gen_id,
                            error: localize_runtime_error(&err),
                        });
                    }
                },
                Ok(ActorCmd::SetThoughtLevel(level_id)) => {
                    match handle.set_thought_level(level_id) {
                        Ok(()) => {
                            emit_agent(&queue, AgentEvent::ControlsUpdated(handle.controls()));
                        }
                        Err(err) => {
                            queue.push(ControllerEvent::CommandError {
                                gen_id,
                                error: localize_runtime_error(&err),
                            });
                        }
                    }
                }
                Ok(ActorCmd::Cancel(turn)) => {
                    if let Err(err) = handle.cancel(turn) {
                        queue.push(ControllerEvent::CommandError {
                            gen_id,
                            error: localize_runtime_error(&err),
                        });
                    }
                }
                Ok(ActorCmd::Decide(id, decision)) => {
                    if let Err(err) = handle.decide(id, decision) {
                        queue.push(ControllerEvent::CommandError {
                            gen_id,
                            error: localize_runtime_error(&err),
                        });
                    }
                }
                Ok(ActorCmd::Close) | Err(mpsc::TryRecvError::Disconnected) => {
                    should_close = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }

        if should_close {
            coalescer.flush_all(&mut |ev| emit_agent(&queue, ev));
            let _ = handle.close();
            let mut exit_outcome = None;
            while let Ok(ev) = handle.events().try_recv() {
                if let AgentEvent::Exited(outcome) = ev {
                    exit_outcome = Some(outcome);
                }
            }
            let code = exit_outcome.and_then(|o| o.code);
            if let Some(ref local_id) = local_session_id {
                req.persistence.mark_state(
                    Arc::clone(&req.core),
                    local_id.clone(),
                    gen_id,
                    "exited".to_string(),
                    code,
                );
            }
            break;
        }

        let now = Instant::now();
        coalescer.flush_if_due(now, &mut |ev| emit_agent(&queue, ev));
        let wait = coalescer.poll_timeout(Instant::now());

        match handle.events().recv_timeout(wait) {
            Ok(AgentEvent::TextDelta { turn, item, text }) => {
                coalescer.push_text(turn, item, text, Instant::now(), |ev| {
                    emit_agent(&queue, ev)
                });
            }
            Ok(AgentEvent::ThoughtDelta { turn, item, text }) => {
                coalescer.push_thought(turn, item, text, Instant::now(), |ev| {
                    emit_agent(&queue, ev)
                });
            }
            Ok(AgentEvent::ApprovalRequested(req_approval)) if local_session_id.is_none() => {
                // 纯预连接期间收到意外审批请求：后台线程直接自动拒绝，绝不推送 UI 审批卡片。
                auto_denied_approvals.insert(req_approval.id);
                let _ = handle.decide(req_approval.id, ApprovalDecision::Deny);
            }
            Ok(AgentEvent::ApprovalResolved { id, .. }) if auto_denied_approvals.remove(&id) => {}
            Ok(AgentEvent::Ready {
                identity,
                capabilities,
            }) => {
                coalescer.flush_all(&mut |ev| emit_agent(&queue, ev));
                emit_agent(
                    &queue,
                    AgentEvent::Ready {
                        identity,
                        capabilities,
                    },
                );
                if let Some(text) = pending_initial.take()
                    && let Err(err) = handle.submit(TurnInput { text })
                {
                    queue.push(ControllerEvent::CommandError {
                        gen_id,
                        error: localize_runtime_error(&err),
                    });
                }
            }
            Ok(AgentEvent::Exited(outcome)) => {
                coalescer.flush_all(&mut |ev| emit_agent(&queue, ev));
                if let Some(ref local_id) = local_session_id {
                    req.persistence.mark_state(
                        Arc::clone(&req.core),
                        local_id.clone(),
                        gen_id,
                        "exited".to_string(),
                        outcome.code,
                    );
                }
                emit_agent(&queue, AgentEvent::Exited(outcome));
                break;
            }
            Ok(other) => {
                coalescer.flush_all(&mut |ev| emit_agent(&queue, ev));
                emit_agent(&queue, other);
            }
            Err(RecvTimeoutError::Timeout) => {
                coalescer.flush_if_due(Instant::now(), &mut |ev| emit_agent(&queue, ev));
            }
            Err(RecvTimeoutError::Disconnected) => {
                coalescer.flush_all(&mut |ev| emit_agent(&queue, ev));
                if let Some(ref local_id) = local_session_id {
                    req.persistence.mark_state(
                        Arc::clone(&req.core),
                        local_id.clone(),
                        gen_id,
                        "exited".to_string(),
                        None,
                    );
                }
                emit_agent(&queue, AgentEvent::Exited(ExitOutcome::default()));
                break;
            }
        }
    }

    queue.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::protocol_bridge::build_session_config;

    #[test]
    fn delta_coalescer_batches_same_item_and_flushes_on_boundary_or_deadline() {
        let mut coalescer = DeltaCoalescer::default();
        let mut out = Vec::new();
        let t0 = Instant::now();
        coalescer.push_text(TurnId(1), ItemId(1), "Hel".into(), t0, |e| out.push(e));
        coalescer.push_text(
            TurnId(1),
            ItemId(1),
            "lo".into(),
            t0 + Duration::from_millis(10),
            |e| out.push(e),
        );
        assert!(out.is_empty());

        coalescer.flush_if_due(t0 + Duration::from_millis(20), &mut |e| out.push(e));
        assert!(out.is_empty());

        coalescer.flush_if_due(t0 + Duration::from_millis(40), &mut |e| out.push(e));
        assert_eq!(
            out,
            vec![AgentEvent::TextDelta {
                turn: TurnId(1),
                item: ItemId(1),
                text: "Hello".into(),
            }]
        );

        out.clear();
        coalescer.push_thought(TurnId(1), ItemId(2), "A".into(), t0, |e| out.push(e));
        coalescer.push_text(TurnId(1), ItemId(1), "B".into(), t0, |e| out.push(e));
        assert_eq!(
            out,
            vec![AgentEvent::ThoughtDelta {
                turn: TurnId(1),
                item: ItemId(2),
                text: "A".into(),
            }]
        );
        coalescer.flush_all(&mut |e| out.push(e));
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn session_mcp_omits_hortus_when_binary_missing_and_mounts_abs_path_when_present() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let empty_dir = tmp.path().join("empty");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&empty_dir).expect("mkdir empty");
        std::fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let hortus_bin = bin_dir.join("hortus");
        std::fs::write(&hortus_bin, "#!/bin/sh\nexit 0\n").expect("write stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hortus_bin, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }

        let profile = AgentProfile {
            id: "acp-mcp".into(),
            name: "ACP".into(),
            command: "demo-acp".into(),
            args: vec!["acp".into()],
            adapter: Some("acp".into()),
            home_mode: Some("native".into()),
            ..AgentProfile::default()
        };

        // 1. 磁盘与 PATH 均无真实可执行 hortus：不挂载空壳 MCP
        let missing_cmd = resolve_session_hortus_cli_command(
            "",
            Some(empty_dir.clone()),
            &empty_dir.to_string_lossy(),
        );
        assert!(missing_cmd.is_empty(), "missing hortus must resolve empty");
        let cfg_missing = build_session_config(
            &profile,
            None,
            "/tmp/demo-vault",
            &empty_dir.to_string_lossy(),
            &missing_cmd,
            PermissionMode::Interactive,
        )
        .expect("build config without mcp");
        assert!(
            cfg_missing.mcp.is_empty(),
            "missing hortus binary must omit hortus MCP server"
        );

        // 2. 通过 cli_dir 找到真实可执行 hortus：使用绝对路径挂载 stdio MCP
        let found_dir_cmd = resolve_session_hortus_cli_command(
            "",
            Some(bin_dir.clone()),
            &empty_dir.to_string_lossy(),
        );
        assert_eq!(found_dir_cmd, hortus_bin.to_string_lossy());
        let cfg_found = build_session_config(
            &profile,
            None,
            "/tmp/demo-vault",
            &empty_dir.to_string_lossy(),
            &found_dir_cmd,
            PermissionMode::Interactive,
        )
        .expect("build config with mcp");
        assert_eq!(cfg_found.mcp.len(), 1);
        let hortus_agent::McpServer::Stdio { name, command, .. } = &cfg_found.mcp[0];
        assert_eq!(name, "hortus");
        assert_eq!(command, &hortus_bin);
        assert!(command.is_absolute());

        // 3. cli_dir 为空但 effective_path 含真实可执行 hortus：同样解析出绝对路径
        let found_path_cmd =
            resolve_session_hortus_cli_command("", None, &bin_dir.to_string_lossy());
        assert_eq!(found_path_cmd, hortus_bin.to_string_lossy());

        // 4. 测试显式注入优先
        let explicit_cmd = resolve_session_hortus_cli_command(
            &hortus_bin.to_string_lossy(),
            None,
            &empty_dir.to_string_lossy(),
        );
        assert_eq!(explicit_cmd, hortus_bin.to_string_lossy());
    }
}
