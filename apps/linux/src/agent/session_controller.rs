// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生 Agent 面板会话控制器：独立后台会话线程串联快照硬闸门、协议建链/恢复、
//! 35 ms 增量合流与命令异步派发，确保 GTK 主线程零阻塞且退出零线程/子进程残留。

use crate::agent::api_session_bridge::{
    ApiStagingDir, MappedApiEvent, api_adapter_str, api_thought_levels,
    build_api_connection_config, build_api_model_options, effort_param_from_level_id,
    extract_initial_messages, is_retryable_api_error_code, map_api_event,
    normalize_effort_level_id, normalized_models, to_ffi_permission_mode,
};
use crate::agent::protocol_bridge::{
    RuntimeFactory, adapter_name, build_session_config_with_proxy_fallback,
    current_process_proxy_env, is_retryable_runtime_error, localize_runtime_error,
};
use crate::agent::transcript::{AgentPersistenceHandle, PersistedTranscript, parse_transcript};
use crate::core::NotifyQueue;
use crate::i18n::{Key, localize_core_error, tr};
use crate::services::ui_prefs::{self, AgentChoices};
use crate::settings::agent_profile_form::localize_api_error_key;
use crate::settings::dialog::ApiRuntimeFactory;
use hortus_agent::{
    AgentEvent, ApprovalDecision, ApprovalId, EngineSessionId, ExitOutcome, ItemId, PermissionMode,
    ReplayedEntry, SessionControls, TurnId, TurnInput,
};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_ffi::{
    AgentApprovalDecisionInput, ApiAgentEventInfo, ApiSessionStartConfig, WorkspaceCore,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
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

pub fn live_agent_session_threads() -> usize {
    LIVE_AGENT_SESSION_THREADS.load(Ordering::Acquire)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSessionPhase {
    Idle,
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

    /// 当前阶段是否对应可能仍有活跃客户端/子进程绑定的存活会话（含 `Ready`），严禁删除其本地记录与快照。
    pub fn is_live_session(self) -> bool {
        matches!(
            self,
            Self::Snapshotting
                | Self::Connecting
                | Self::Ready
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
    Start {
        title: Option<String>,
        local_id: String,
    },
    Preconnect {
        local_id: String,
    },
    Resume {
        local_id: String,
        external_session_id: String,
        load_history: bool,
    },
}

#[derive(Clone, Debug)]
pub enum CommandKind {
    Submit,
    Control,
    Permission,
    Cancel,
    Decide(ApprovalId),
}

#[derive(Clone, Debug)]
pub enum ControllerEvent {
    Preferences {
        gen_id: u64,
        choices: AgentChoices,
    },
    SnapshotBound {
        gen_id: u64,
        local_session_id: String,
        external_session_id: String,
    },
    ConnectFailed {
        gen_id: u64,
        error: String,
        retryable: bool,
    },
    History {
        gen_id: u64,
        transcript: PersistedTranscript,
    },
    ReplayedHistory {
        gen_id: u64,
        entries: Vec<ReplayedEntry>,
    },
    Agent {
        gen_id: u64,
        event: AgentEvent,
    },
    PermissionChanged {
        gen_id: u64,
        mode: PermissionMode,
    },
    ControlChanged {
        gen_id: u64,
        controls: hortus_agent::SessionControls,
    },
    CommandError {
        gen_id: u64,
        kind: CommandKind,
        error: String,
        retryable: bool,
    },
    TurnError {
        gen_id: u64,
        error: String,
        retryable: bool,
    },
}

enum ActorCmd {
    Submit(TurnInput),
    PromoteAndSubmit {
        title: Option<String>,
        input: TurnInput,
    },
    SetModel(String),
    SetThoughtLevel(String),
    UpdateApiModels(Vec<String>),
    SetPermissionMode(PermissionMode),
    Cancel(TurnId),
    Decide(ApprovalId, ApprovalDecision),
    Close,
}

pub struct ApiSessionStartRequest {
    pub session_lock: Arc<Mutex<()>>,
    pub gen_id: u64,
    pub core: Arc<WorkspaceCore>,
    pub persistence: AgentPersistenceHandle,
    pub runtime_factory: Arc<dyn ApiRuntimeFactory>,
    pub vault_root: String,
    pub login_proxy_env: BTreeMap<String, String>,
    pub profile: ApiAgentProfile,
    pub api_key: String,
    pub initial_model: String,
    pub initial_effort: Option<String>,
    pub available_models: Vec<String>,
    pub permission_mode: PermissionMode,
    pub mode: SessionStartMode,
}

pub struct SessionStartRequest {
    pub session_lock: Arc<Mutex<()>>,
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

    queue: Arc<NotifyQueue<ControllerEvent>>,
}

impl ActiveSessionClient {
    pub fn submit(&self, text: String) -> bool {
        self.cmd_tx
            .send(ActorCmd::Submit(TurnInput { text }))
            .is_ok()
    }

    /// 将未发言预连会话就地晋升为正式绑定会话并提交首轮消息（零重拍快照、零重启 CLI）。
    pub fn promote_and_submit(&self, title: Option<String>, text: String) -> bool {
        self.cmd_tx
            .send(ActorCmd::PromoteAndSubmit {
                title,
                input: TurnInput { text },
            })
            .is_ok()
    }

    pub fn set_permission_mode(&self, mode: PermissionMode) -> bool {
        self.cmd_tx.send(ActorCmd::SetPermissionMode(mode)).is_ok()
    }

    pub fn set_model(&self, model_id: String) -> bool {
        self.cmd_tx.send(ActorCmd::SetModel(model_id)).is_ok()
    }

    pub fn set_thought_level(&self, level_id: String) -> bool {
        self.cmd_tx
            .send(ActorCmd::SetThoughtLevel(level_id))
            .is_ok()
    }

    pub fn update_api_models(&self, models: Vec<String>) -> bool {
        self.cmd_tx.send(ActorCmd::UpdateApiModels(models)).is_ok()
    }

    pub fn cancel(&self, turn: TurnId) -> bool {
        self.cmd_tx.send(ActorCmd::Cancel(turn)).is_ok()
    }

    pub fn decide(&self, id: ApprovalId, decision: ApprovalDecision) -> bool {
        self.cmd_tx.send(ActorCmd::Decide(id, decision)).is_ok()
    }

    /// 非阻塞通知后台线程取消快照或关闭协议会话并回收子进程。
    pub fn request_close(&self) {
        self.stop_flag.store(true, Ordering::Release);

        let _ = self.cmd_tx.send(ActorCmd::Close);
        self.queue.close();
    }
}

impl Drop for ActiveSessionClient {
    fn drop(&mut self) {
        self.request_close();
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

    let (cmd_tx, cmd_rx) = mpsc::channel();

    let queue_bg = Arc::clone(&queue);
    let stop_bg = Arc::clone(&stop_flag);

    let gen_id = req.gen_id;

    LIVE_AGENT_SESSION_THREADS.fetch_add(1, Ordering::Release);
    let spawned = thread::Builder::new()
        .name("hortus-agent-session".to_string())
        .spawn(move || {
            let _guard = SessionThreadGuard;
            // 每个面板独立串行回收。等待旧进程只发生在后台，不阻塞其他窗口。
            let _lease = req.session_lock.lock().unwrap_or_else(|e| e.into_inner());
            run_session_actor(&req, cmd_rx, &stop_bg, &queue_bg);
            queue_bg.close();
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

        queue: Arc::clone(&queue),
    };
    (client, queue)
}

/// 在独立后台线程启动内置 API Agent 会话循环，复用 `ActiveSessionClient` 与 35 ms 增量合流。
pub fn spawn_api_session_actor(
    req: ApiSessionStartRequest,
) -> (ActiveSessionClient, Arc<NotifyQueue<ControllerEvent>>) {
    let queue = NotifyQueue::new();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let queue_bg = Arc::clone(&queue);
    let stop_bg = Arc::clone(&stop_flag);
    let gen_id = req.gen_id;

    LIVE_AGENT_SESSION_THREADS.fetch_add(1, Ordering::Release);
    let spawned = thread::Builder::new()
        .name("hortus-api-agent-session".to_string())
        .spawn(move || {
            let _guard = SessionThreadGuard;
            let _lease = req.session_lock.lock().unwrap_or_else(|e| e.into_inner());
            run_api_session_actor(&req, cmd_rx, &stop_bg, &queue_bg);
            queue_bg.close();
        });
    if spawned.is_err() {
        LIVE_AGENT_SESSION_THREADS.fetch_sub(1, Ordering::Release);
        queue.push(ControllerEvent::ConnectFailed {
            gen_id,
            error: tr(Key::ErrThread).to_string(),
            retryable: true,
        });
        queue.close();
    }

    let client = ActiveSessionClient {
        cmd_tx,
        stop_flag,
        queue: Arc::clone(&queue),
    };
    (client, queue)
}

/// 清理未发言预连快照：先排空持久化队列，再复核库内改动；
/// 仅当 review 成功且 `entries.is_empty()` 时彻底删除空快照目录，
/// 若检测到库内改动或 review 失败则保留快照并标为 `exited` 供改动面板审阅回滚。
pub(crate) fn cleanup_warm_snapshot(
    core: &WorkspaceCore,
    persistence: Option<&AgentPersistenceHandle>,
    local_id: &str,
) {
    if let Some(p) = persistence {
        p.flush_sync();
    }
    let cancel = hortus_ffi::ReviewCancellation::new();
    let is_clean = core
        .review_agent_session(local_id.to_owned(), cancel)
        .is_ok_and(|summary| summary.entries.is_empty());
    if is_clean {
        if core.delete_agent_session(local_id.to_owned()).is_err() {
            let _ = core.mark_agent_session(local_id.to_owned(), "exited".into(), None);
        }
    } else {
        let _ = core.mark_agent_session(local_id.to_owned(), "exited".into(), None);
    }
}

fn run_api_session_actor(
    req: &ApiSessionStartRequest,
    cmd_rx: mpsc::Receiver<ActorCmd>,
    stop_flag: &Arc<AtomicBool>,
    queue: &NotifyQueue<ControllerEvent>,
) {
    let gen_id = req.gen_id;
    let is_stopped = || stop_flag.load(Ordering::Acquire);
    let fail = |error: String, retryable: bool| {
        queue.push(ControllerEvent::ConnectFailed {
            gen_id,
            error,
            retryable,
        });
    };
    if is_stopped() {
        return;
    }
    req.persistence.flush_sync();
    if is_stopped() {
        return;
    }

    let (local_id, initial_messages) = match &req.mode {
        SessionStartMode::Start { local_id, .. } => (local_id.clone(), Vec::new()),
        SessionStartMode::Preconnect { .. } => {
            fail(tr(Key::AgentApiErrInvalidConfig).to_string(), false);
            return;
        }
        SessionStartMode::Resume {
            local_id,
            load_history,
            ..
        } => {
            let mut history_messages = Vec::new();
            match req.core.load_agent_transcript(local_id.clone()) {
                Ok(Some(raw)) => {
                    if let Some(transcript) = parse_transcript(&raw) {
                        history_messages = extract_initial_messages(&transcript);
                        if *load_history {
                            queue.push(ControllerEvent::History { gen_id, transcript });
                        }
                    }
                }
                Ok(None) => {}
                Err(err) if err.to_string().contains("history.invalid_transcript") => {}
                Err(err) => {
                    fail(localize_core_error(&err.to_string()), false);
                    return;
                }
            }
            if let Err(err) = req.core.resume_local_agent_session(local_id.clone()) {
                fail(localize_core_error(&err.to_string()), false);
                return;
            }
            (local_id.clone(), history_messages)
        }
    };

    let mark = |id: &str, state: &str, code| {
        req.persistence
            .mark_state(req.core.clone(), id.to_owned(), gen_id, state.into(), code);
    };
    let cancelled = || {
        if !is_stopped() {
            return false;
        }
        if matches!(req.mode, SessionStartMode::Resume { .. }) {
            mark(&local_id, "exited", None);
        }
        true
    };
    let fail_open = |error: String, retryable: bool| {
        if !cancelled() {
            mark(
                &local_id,
                if matches!(req.mode, SessionStartMode::Resume { .. }) {
                    "interrupted"
                } else {
                    "failed"
                },
                None,
            );
            fail(error, retryable);
        }
    };

    let connection = match build_api_connection_config(
        &req.profile,
        req.api_key.clone(),
        &req.login_proxy_env,
    ) {
        Ok(cfg) => cfg,
        Err(key) => {
            fail_open(tr(key).to_string(), false);
            return;
        }
    };
    if cancelled() {
        return;
    }

    let data_dir = std::path::PathBuf::from(req.core.data_directory());
    let staging = match ApiStagingDir::new(
        std::path::Path::new(&req.vault_root),
        Some(data_dir.as_path()),
    ) {
        Ok(dir) => dir,
        Err(_) => {
            fail_open(tr(Key::AgentApiErrInvalidConfig).to_string(), false);
            return;
        }
    };
    let runtime = match req.runtime_factory.build() {
        Ok(rt) => rt,
        Err(err) => {
            let code = err.to_string();
            fail_open(
                tr(localize_api_error_key(&code)).to_string(),
                is_retryable_api_error_code(&code),
            );
            return;
        }
    };
    let resolved_model = {
        let trimmed = req.initial_model.trim();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            req.profile.model.trim().to_string()
        }
    };
    let start_effort = req
        .initial_effort
        .as_deref()
        .and_then(effort_param_from_level_id);
    let session = match runtime.start(ApiSessionStartConfig {
        connection,
        vault_root: req.vault_root.clone(),
        temporary: Some(staging.path().to_string_lossy().into_owned()),
        model: resolved_model.clone(),
        reasoning_effort: start_effort.clone(),
        temperature: req.profile.temperature,
        max_tokens: req.profile.max_tokens,
        max_steps: req.profile.max_steps,
        permission_mode: to_ffi_permission_mode(req.permission_mode),
        initial_messages,
    }) {
        Ok(handle) => handle,
        Err(err) => {
            let code = err.to_string();
            fail_open(
                tr(localize_api_error_key(&code)).to_string(),
                is_retryable_api_error_code(&code),
            );
            return;
        }
    };

    if is_stopped() {
        let _ = session.close();
        cancelled();
        return;
    }

    let real_adapter = api_adapter_str(&req.profile.format);
    let title = match &req.mode {
        SessionStartMode::Start { title, .. } => title.clone(),
        _ => None,
    };
    if let Err(err) = req.persistence.bind_meta(
        req.core.clone(),
        local_id.clone(),
        gen_id,
        real_adapter.to_string(),
        local_id.clone(),
        Some(req.profile.id.clone()),
        title,
    ) {
        fail_open(localize_core_error(&err), false);
        let _ = session.close();
        return;
    }
    queue.push(ControllerEvent::SnapshotBound {
        gen_id,
        local_session_id: local_id.clone(),
        external_session_id: local_id.clone(),
    });

    let thought_levels = api_thought_levels();
    let shared_models = Arc::new(Mutex::new(normalized_models(&req.available_models)));
    let current_model = Arc::new(Mutex::new(resolved_model.clone()));
    let current_effort = Arc::new(Mutex::new(normalize_effort_level_id(
        start_effort.as_deref(),
    )));
    let snapshot_controls =
        |models: &Mutex<Vec<String>>, cur_model: &Mutex<String>, cur_effort: &Mutex<String>| {
            let list = models.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let cur_m = cur_model.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let cur_e = cur_effort.lock().unwrap_or_else(|e| e.into_inner()).clone();
            SessionControls {
                models: build_api_model_options(&list, &cur_m, &thought_levels),
                thought_levels: thought_levels.clone(),
                current_model_id: (!cur_m.is_empty()).then_some(cur_m),
                current_thought_level_id: Some(cur_e),
                model_config_id: None,
                thought_level_config_id: None,
            }
        };

    let emit = |event: AgentEvent| queue.push(ControllerEvent::Agent { gen_id, event });
    emit(AgentEvent::ControlsUpdated(snapshot_controls(
        &shared_models,
        &current_model,
        &current_effort,
    )));

    let finished = AtomicBool::new(false);
    thread::scope(|scope| {
        let reader_session = Arc::clone(&session);
        let reader_model = Arc::clone(&current_model);
        let reader_local_id = local_id.clone();
        let finished_ref = &finished;
        let reader = scope.spawn(move || {
            let mut coalescer = DeltaCoalescer::default();
            loop {
                if is_stopped() {
                    return;
                }
                let now = Instant::now();
                coalescer.flush_if_due(now, &mut |ev| emit(ev));
                let wait_ms = coalescer.poll_timeout(now).as_millis().clamp(1, 50) as u32;
                let Some(raw) = reader_session.poll_event(wait_ms) else {
                    continue;
                };
                if matches!(raw, ApiAgentEventInfo::Exited) {
                    coalescer.flush_all(&mut |ev| emit(ev));
                    finished_ref.store(true, Ordering::Release);
                    return;
                }
                let cur_m = reader_model
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                match map_api_event(raw, &reader_local_id, Some(cur_m.as_str())) {
                    MappedApiEvent::Agent(AgentEvent::TextDelta { turn, item, text }) => {
                        coalescer.push_text(turn, item, text, now, emit);
                    }
                    MappedApiEvent::Agent(AgentEvent::ThoughtDelta { turn, item, text }) => {
                        coalescer.push_thought(turn, item, text, now, emit);
                    }
                    MappedApiEvent::Agent(ev) => {
                        coalescer.flush_all(&mut |e| emit(e));
                        emit(ev);
                    }
                    MappedApiEvent::Error { code } => {
                        coalescer.flush_all(&mut |e| emit(e));
                        queue.push(ControllerEvent::TurnError {
                            gen_id,
                            error: tr(localize_api_error_key(&code)).to_string(),
                            retryable: is_retryable_api_error_code(&code),
                        });
                    }
                }
            }
        });

        while !is_stopped() && !finished.load(Ordering::Acquire) {
            let cmd = match cmd_rx.recv_timeout(COMMAND_POLL_SLICE) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let (kind, result): (CommandKind, Result<(), String>) = match cmd {
                ActorCmd::UpdateApiModels(models) => {
                    let cleaned = normalized_models(&models);
                    if !cleaned.is_empty() {
                        *shared_models.lock().unwrap_or_else(|e| e.into_inner()) = cleaned;
                    }
                    continue;
                }
                ActorCmd::PromoteAndSubmit { .. } => continue,
                ActorCmd::Submit(input) => {
                    if let Err(err) =
                        req.core
                            .mark_agent_session(local_id.clone(), "running".into(), None)
                    {
                        fail(localize_core_error(&err.to_string()), false);
                        break;
                    }
                    if is_stopped() {
                        break;
                    }
                    (
                        CommandKind::Submit,
                        session
                            .send_turn(input.text)
                            .map(|_| ())
                            .map_err(|e| e.to_string()),
                    )
                }
                ActorCmd::SetModel(id) => {
                    let res = session.set_model(id.clone()).map_err(|e| e.to_string());
                    if res.is_ok() {
                        *current_model.lock().unwrap_or_else(|e| e.into_inner()) = id;
                    }
                    (CommandKind::Control, res)
                }
                ActorCmd::SetThoughtLevel(id) => {
                    let norm = normalize_effort_level_id(Some(&id));
                    let res = session
                        .set_reasoning_effort(effort_param_from_level_id(&norm))
                        .map_err(|e| e.to_string());
                    if res.is_ok() {
                        *current_effort.lock().unwrap_or_else(|e| e.into_inner()) = norm;
                    }
                    (CommandKind::Control, res)
                }
                ActorCmd::SetPermissionMode(mode) => {
                    let res = session
                        .set_permission_mode(to_ffi_permission_mode(mode))
                        .map_err(|e| e.to_string());
                    if res.is_ok() {
                        queue.push(ControllerEvent::PermissionChanged { gen_id, mode });
                    }
                    (CommandKind::Permission, res)
                }
                ActorCmd::Cancel(turn) => (
                    CommandKind::Cancel,
                    session.cancel_turn(turn.0).map_err(|e| e.to_string()),
                ),
                ActorCmd::Decide(id, decision) => {
                    let ffi_decision = match decision {
                        ApprovalDecision::AllowOnce => AgentApprovalDecisionInput::AllowOnce,
                        ApprovalDecision::AllowAlways => AgentApprovalDecisionInput::AllowAlways,
                        ApprovalDecision::Deny => AgentApprovalDecisionInput::Deny,
                        ApprovalDecision::Select(index) => AgentApprovalDecisionInput::Select {
                            index: u32::try_from(index).unwrap_or(u32::MAX),
                        },
                    };
                    (
                        CommandKind::Decide(id),
                        session
                            .resolve_approval(id.0, ffi_decision)
                            .map_err(|e| e.to_string()),
                    )
                }
                ActorCmd::Close => break,
            };
            match result {
                Err(code) => queue.push(ControllerEvent::CommandError {
                    gen_id,
                    kind,
                    error: tr(localize_api_error_key(&code)).to_string(),
                    retryable: is_retryable_api_error_code(&code),
                }),
                Ok(()) if matches!(kind, CommandKind::Control) => {
                    queue.push(ControllerEvent::ControlChanged {
                        gen_id,
                        controls: snapshot_controls(
                            &shared_models,
                            &current_model,
                            &current_effort,
                        ),
                    });
                }
                _ => {}
            }
        }
        let _ = session.close();
        let _ = reader.join();
        mark(&local_id, "exited", None);
        if !is_stopped() {
            emit(AgentEvent::Exited(ExitOutcome {
                code: None,
                signal: None,
                requested: false,
                group_reaped: true,
            }));
        }
    });
    // `staging` drops here after `session.close()` finishes.
    drop(staging);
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

fn run_session_actor(
    req: &SessionStartRequest,
    cmd_rx: mpsc::Receiver<ActorCmd>,
    stop_flag: &Arc<AtomicBool>,
    queue: &NotifyQueue<ControllerEvent>,
) {
    let gen_id = req.gen_id;
    let is_stopped = || stop_flag.load(Ordering::Acquire);
    let fail = |error, retryable| {
        queue.push(ControllerEvent::ConnectFailed {
            gen_id,
            error,
            retryable,
        })
    };
    if is_stopped() {
        return;
    }
    // 先排空上一个连接的设置与记录写入，读取一律留在后台。
    req.persistence.flush_sync();
    if is_stopped() {
        return;
    }
    let choices = ui_prefs::linux_prefs_path_with_core(&req.core)
        .map(|path| ui_prefs::load_agent_choices(&path, &req.profile.id))
        .unwrap_or_default();
    queue.push(ControllerEvent::Preferences { gen_id, choices });
    let mut replay = false;
    let mut warm = matches!(req.mode, SessionStartMode::Preconnect { .. });
    let local_id = match &req.mode {
        SessionStartMode::Start { local_id, .. } | SessionStartMode::Preconnect { local_id } => {
            local_id
        }
        SessionStartMode::Resume {
            local_id,
            load_history,
            ..
        } => {
            if *load_history {
                match req.core.load_agent_transcript(local_id.clone()) {
                    Ok(Some(raw)) => match parse_transcript(&raw) {
                        Some(transcript) => {
                            queue.push(ControllerEvent::History { gen_id, transcript })
                        }
                        None => replay = true,
                    },
                    Ok(None) => replay = true,
                    Err(err) if err.to_string().contains("history.invalid_transcript") => {
                        replay = true
                    }
                    Err(err) => {
                        fail(localize_core_error(&err.to_string()), false);
                        return;
                    }
                }
            }
            if let Err(err) = req.core.resume_local_agent_session(local_id.clone()) {
                fail(localize_core_error(&err.to_string()), false);
                return;
            }
            local_id
        }
    };
    let mark = |id: &str, state: &str, code| {
        req.persistence
            .mark_state(req.core.clone(), id.to_owned(), gen_id, state.into(), code);
    };
    // 恢复已把本地记录置为 running；预连接需复核改动并删除空快照。
    // 冷启动的未绑定快照由面板取消或交给新权限重新建链。
    let cancelled = |warm_active: bool| {
        if !is_stopped() {
            return false;
        }
        if let SessionStartMode::Resume { local_id, .. } = &req.mode {
            mark(local_id, "exited", None);
        } else if warm_active {
            cleanup_warm_snapshot(&req.core, Some(&req.persistence), local_id);
        }
        true
    };
    let fail_open = |error, retryable, warm_active: bool| {
        if !cancelled(warm_active) {
            if warm_active {
                cleanup_warm_snapshot(&req.core, Some(&req.persistence), local_id);
            } else {
                mark(
                    local_id,
                    if matches!(req.mode, SessionStartMode::Resume { .. }) {
                        "interrupted"
                    } else {
                        "failed"
                    },
                    None,
                );
            }
            fail(error, retryable);
        }
    };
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
            fail_open(error, false, warm);
            return;
        }
    };
    if cancelled(warm) {
        return;
    }
    let runtime = req.runtime_factory.build();
    let opened = match &req.mode {
        SessionStartMode::Resume {
            external_session_id,
            ..
        } => runtime.resume_cancellable(
            config,
            EngineSessionId(external_session_id.clone()),
            stop_flag.clone(),
        ),
        _ => runtime.start_cancellable(config, stop_flag.clone()),
    };
    let handle = match opened {
        Ok(handle) => handle,
        Err(err) => {
            fail_open(
                localize_runtime_error(&err),
                is_retryable_runtime_error(&err),
                warm,
            );
            return;
        }
    };
    let identity = handle.identity();
    let (control, events) = handle.split();
    let bind = |id: &str, title: Option<String>| {
        req.persistence.bind_meta(
            req.core.clone(),
            id.into(),
            gen_id,
            adapter_name(identity.adapter).into(),
            identity.engine_session_id.0.clone(),
            Some(req.profile.id.clone()),
            title,
        )?;
        queue.push(ControllerEvent::SnapshotBound {
            gen_id,
            local_session_id: id.into(),
            external_session_id: identity.engine_session_id.0.clone(),
        });
        Ok::<_, String>(())
    };
    if is_stopped() {
        let _ = control.close();
        cancelled(warm);
        return;
    }
    if !warm
        && let Err(err) = bind(
            local_id,
            match &req.mode {
                SessionStartMode::Start { title, .. } => title.clone(),
                SessionStartMode::Preconnect { .. } | SessionStartMode::Resume { .. } => None,
            },
        )
    {
        fail_open(localize_core_error(&err), false, warm);
        let _ = control.close();
        return;
    }
    if replay {
        let entries = control.replayed_entries();
        if !entries.is_empty() {
            queue.push(ControllerEvent::ReplayedHistory { gen_id, entries });
        }
    }
    let emit = |event| queue.push(ControllerEvent::Agent { gen_id, event });
    emit(AgentEvent::ControlsUpdated(control.controls()));
    let active_id = local_id.clone();
    let finished = AtomicBool::new(false);
    let warm_flag = AtomicBool::new(warm);
    // 事件接收与同步 RPC 分离。即使控件请求尚未返回，仍可合流、接收退出或中断 RPC。
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let outcome = receive_events(events, &control, stop_flag, &warm_flag, emit);
            finished.store(true, Ordering::Release);
            control.request_close();
            outcome
        });
        while !is_stopped() && !finished.load(Ordering::Acquire) {
            let cmd = match cmd_rx.recv_timeout(COMMAND_POLL_SLICE) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let (kind, result) = match cmd {
                ActorCmd::PromoteAndSubmit { title, input } => {
                    if warm {
                        if let Err(err) = bind(local_id, title) {
                            fail(localize_core_error(&err), false);
                            break;
                        }
                        warm = false;
                        warm_flag.store(false, Ordering::Release);
                    } else if let Err(err) =
                        req.core
                            .mark_agent_session(active_id.clone(), "running".into(), None)
                    {
                        fail(localize_core_error(&err.to_string()), false);
                        break;
                    }
                    if is_stopped() {
                        break;
                    }
                    (CommandKind::Submit, control.submit(input).map(|_| ()))
                }
                ActorCmd::Submit(input) => {
                    // 续发前也要验证基线仍在运行，拒绝迟到的终态写入。
                    if let Err(err) =
                        req.core
                            .mark_agent_session(active_id.clone(), "running".into(), None)
                    {
                        fail(localize_core_error(&err.to_string()), false);
                        break;
                    }
                    if is_stopped() {
                        break;
                    }
                    (CommandKind::Submit, control.submit(input).map(|_| ()))
                }
                ActorCmd::SetModel(id) => (CommandKind::Control, control.set_model(id)),
                ActorCmd::SetThoughtLevel(id) => {
                    (CommandKind::Control, control.set_thought_level(id))
                }
                ActorCmd::SetPermissionMode(mode) => {
                    let result = control.set_permission_mode(mode);
                    if result.is_ok() {
                        queue.push(ControllerEvent::PermissionChanged { gen_id, mode });
                    }
                    (CommandKind::Permission, result)
                }
                ActorCmd::Cancel(turn) => (CommandKind::Cancel, control.cancel(turn)),
                ActorCmd::Decide(id, decision) => {
                    (CommandKind::Decide(id), control.decide(id, decision))
                }
                ActorCmd::UpdateApiModels(_) => continue,
                ActorCmd::Close => break,
            };
            match result {
                Err(err) => queue.push(ControllerEvent::CommandError {
                    gen_id,
                    kind,
                    error: localize_runtime_error(&err),
                    retryable: !matches!(
                        err.code,
                        hortus_agent::ErrorCode::ApprovalExpired
                            | hortus_agent::ErrorCode::TransportClosed
                    ),
                }),
                Ok(()) if matches!(kind, CommandKind::Control) => {
                    queue.push(ControllerEvent::ControlChanged {
                        gen_id,
                        controls: control.controls(),
                    })
                }
                _ => {}
            }
        }
        let _ = control.close();
        let outcome = reader.join().unwrap_or_default();
        if warm {
            cleanup_warm_snapshot(&req.core, Some(&req.persistence), &active_id);
        } else {
            mark(&active_id, "exited", outcome.code);
        }
        if !is_stopped() {
            emit(AgentEvent::Exited(outcome));
        }
    });
}

fn receive_events(
    events: mpsc::Receiver<AgentEvent>,
    control: &hortus_agent::SessionControl,
    stop: &AtomicBool,
    warm: &AtomicBool,
    mut emit: impl FnMut(AgentEvent),
) -> ExitOutcome {
    let mut coalescer = DeltaCoalescer::default();
    loop {
        if stop.load(Ordering::Acquire) {
            control.request_close();
            return ExitOutcome::default();
        }
        let now = Instant::now();
        coalescer.flush_if_due(now, &mut emit);
        match events.recv_timeout(coalescer.poll_timeout(now)) {
            Ok(AgentEvent::TextDelta { turn, item, text }) => {
                coalescer.push_text(turn, item, text, now, &mut emit)
            }
            Ok(AgentEvent::ThoughtDelta { turn, item, text }) => {
                coalescer.push_thought(turn, item, text, now, &mut emit)
            }
            Ok(AgentEvent::ApprovalRequested(req)) if warm.load(Ordering::Acquire) => {
                coalescer.flush_all(&mut emit);
                let _ = control.decide(req.id, ApprovalDecision::Deny);
            }
            Ok(AgentEvent::ApprovalResolved { .. }) if warm.load(Ordering::Acquire) => {}
            Ok(AgentEvent::Exited(outcome)) => {
                coalescer.flush_all(&mut emit);
                return outcome;
            }
            Ok(event) => {
                coalescer.flush_all(&mut emit);
                emit(event);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                coalescer.flush_all(&mut emit);
                return ExitOutcome::default();
            }
        }
    }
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
