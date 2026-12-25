mod replay;

use crate::protocol::controls::{self, AcpControls, Control};
use crate::protocol::{self, Approval, ApprovalRoute, Choice, Finish, Protocol, Update, allowed};
use crate::wire::{self, Lines, Message};
use crate::*;
use replay::Replay;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(10);
const MAX_COMMANDS: usize = 16;
const MAX_EVENTS: usize = 128;
const MAX_APPROVALS: usize = 8;
const MAX_ITEMS: usize = 4096;
const MAX_TEXT: usize = 16 * 1024 * 1024;
const MAX_DELTA_BATCH: usize = 64 * 1024;

/// A monotonic clock, replaceable for deterministic timeout tests.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

pub struct AgentRuntime {
    factory: Mutex<Box<dyn TransportFactory>>,
    clock: Arc<dyn Clock>,
    timeouts: Timeouts,
}

impl Default for AgentRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentRuntime {
    pub fn new() -> Self {
        Self::with_transport_factory(ProcessTransport::spawn)
    }

    pub fn with_transport_factory(factory: impl TransportFactory + 'static) -> Self {
        Self {
            factory: Mutex::new(Box::new(factory)),
            clock: Arc::new(SystemClock),
            timeouts: Timeouts::default(),
        }
    }

    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    pub fn probe(&self, config: SessionConfig) -> RuntimeResult<ProbeOutcome> {
        self.probe_inner(config, None)
    }

    pub fn probe_cancellable(
        &self,
        config: SessionConfig,
        cancel: Arc<AtomicBool>,
    ) -> RuntimeResult<ProbeOutcome> {
        self.probe_inner(config, Some(cancel.as_ref()))
    }

    fn probe_inner(
        &self,
        config: SessionConfig,
        cancel: Option<&AtomicBool>,
    ) -> RuntimeResult<ProbeOutcome> {
        check_open_cancel(cancel)?;
        let protocol = Protocol::new(&config)?;
        let transport = lock(&self.factory).spawn(&config)?;
        let (mut worker, _events) =
            Worker::new(protocol, transport, self.clock.clone(), self.timeouts);
        let result = worker.probe(cancel);
        let result = check_open_cancel(cancel).and(result);
        if result
            .as_ref()
            .is_err_and(|error| *error == closed("cancelled"))
        {
            worker.timeouts.exit_grace = Duration::from_millis(20);
            worker.timeouts.term_grace = Duration::from_millis(60);
        }
        worker.terminate(true, None);
        lock(&worker.shared.info).close_result.clone()?;
        result
    }

    /// Open and negotiate a session. Call this on a worker if the host owns a UI thread.
    pub fn start(&self, config: SessionConfig) -> RuntimeResult<SessionHandle> {
        self.open(config, None, None)
    }

    /// Negotiate a fresh process for the supplied engine identity.
    pub fn resume(
        &self,
        config: SessionConfig,
        external_id: EngineSessionId,
    ) -> RuntimeResult<SessionHandle> {
        self.resume_with_cancel(config, external_id, None)
    }

    pub fn start_cancellable(
        &self,
        config: SessionConfig,
        cancel: Arc<AtomicBool>,
    ) -> RuntimeResult<SessionHandle> {
        self.open(config, None, Some(&cancel))
    }

    pub fn resume_cancellable(
        &self,
        config: SessionConfig,
        external_id: EngineSessionId,
        cancel: Arc<AtomicBool>,
    ) -> RuntimeResult<SessionHandle> {
        self.resume_with_cancel(config, external_id, Some(&cancel))
    }

    fn resume_with_cancel(
        &self,
        config: SessionConfig,
        external_id: EngineSessionId,
        cancel: Option<&AtomicBool>,
    ) -> RuntimeResult<SessionHandle> {
        if external_id.0.trim().is_empty() {
            return Err(RuntimeError::new(ErrorCode::InvalidInput, "resume_id"));
        }
        self.open(config, Some(external_id), cancel)
    }

    fn open(
        &self,
        config: SessionConfig,
        resume: Option<EngineSessionId>,
        cancel: Option<&AtomicBool>,
    ) -> RuntimeResult<SessionHandle> {
        check_open_cancel(cancel)?;
        let protocol = Protocol::new(&config)?;
        let transport = lock(&self.factory).spawn(&config)?;
        let (mut worker, events) =
            Worker::new(protocol, transport, self.clock.clone(), self.timeouts);
        let shared = worker.shared.clone();
        let (commands, receive_command) = mpsc::sync_channel(MAX_COMMANDS);
        if let Err(error) = worker.open(resume.as_ref(), cancel) {
            let error = check_open_cancel(cancel).err().unwrap_or(error);
            if error == closed("cancelled") {
                worker.timeouts.exit_grace = Duration::from_millis(20);
                worker.timeouts.term_grace = Duration::from_millis(60);
                worker.terminate(true, None);
            } else {
                worker.terminate(false, Some(error.clone()));
            }
            return Err(error);
        }
        let join_state = Arc::new((
            Mutex::new(WorkerJoin {
                handle: None,
                thread_id: None,
                exited: false,
            }),
            Condvar::new(),
        ));
        let exiting = join_state.clone();
        let join = thread::Builder::new()
            .name("agent-session".into())
            .spawn(move || {
                struct ExitSignal(Arc<(Mutex<WorkerJoin>, Condvar)>);
                impl Drop for ExitSignal {
                    fn drop(&mut self) {
                        let mut state = lock(&self.0.0);
                        state.exited = true;
                        self.0.1.notify_all();
                    }
                }
                let _exit_signal = ExitSignal(exiting);
                worker.run(&receive_command);
            })
            .map_err(|_| RuntimeError::new(ErrorCode::SpawnFailed, "session_worker"))?;
        let thread_id = join.thread().id();
        {
            let mut state = lock(&join_state.0);
            state.thread_id = Some(thread_id);
            state.handle = Some(join);
        }
        Ok(SessionHandle {
            control: SessionControl {
                commands,
                shared,
                join: join_state,
            },
            events,
        })
    }
}

struct Info {
    state: SessionState,
    identity: Option<SessionIdentity>,
    controls: SessionControls,
    replay: Vec<ReplayedEntry>,
    close_result: RuntimeResult<()>,
}

struct Shared {
    info: Mutex<Info>,
    closing: AtomicBool,
}

pub struct SessionHandle {
    control: SessionControl,
    events: Receiver<AgentEvent>,
}

struct WorkerJoin {
    handle: Option<JoinHandle<()>>,
    thread_id: Option<ThreadId>,
    exited: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

/// Command and lifecycle access independent of the session's event receiver.
pub struct SessionControl {
    commands: SyncSender<Command>,
    shared: Arc<Shared>,
    join: Arc<(Mutex<WorkerJoin>, Condvar)>,
}

type Reply<T> = SyncSender<RuntimeResult<T>>;

enum Command {
    Submit(TurnInput, Reply<TurnId>),
    Cancel(TurnId, Reply<()>),
    Decide(ApprovalId, ApprovalDecision, Reply<()>),
    SetControl(Control, String, Reply<()>),
    SetPermissionMode(PermissionMode, Reply<()>),
}

impl SessionHandle {
    pub fn submit(&self, input: TurnInput) -> RuntimeResult<TurnId> {
        self.control.submit(input)
    }

    pub fn cancel(&self, turn: TurnId) -> RuntimeResult<()> {
        self.control.cancel(turn)
    }

    pub fn decide(&self, id: ApprovalId, decision: ApprovalDecision) -> RuntimeResult<()> {
        self.control.decide(id, decision)
    }

    pub fn close(&self) -> RuntimeResult<()> {
        self.control.close()
    }

    pub fn events(&self) -> &Receiver<AgentEvent> {
        &self.events
    }

    pub fn identity(&self) -> SessionIdentity {
        self.control.identity()
    }

    pub fn controls(&self) -> SessionControls {
        self.control.controls()
    }

    pub fn set_model(&self, model_id: impl Into<String>) -> RuntimeResult<()> {
        self.control.set_model(model_id)
    }

    pub fn set_thought_level(&self, level_id: impl Into<String>) -> RuntimeResult<()> {
        self.control.set_thought_level(level_id)
    }

    pub fn set_permission_mode(&self, mode: PermissionMode) -> RuntimeResult<()> {
        self.control.set_permission_mode(mode)
    }

    pub fn replayed_entries(&self) -> Vec<ReplayedEntry> {
        self.control.replayed_entries()
    }

    pub fn state(&self) -> SessionState {
        self.control.state()
    }

    pub fn split(self) -> (SessionControl, Receiver<AgentEvent>) {
        (self.control, self.events)
    }
}

impl SessionControl {
    pub fn submit(&self, input: TurnInput) -> RuntimeResult<TurnId> {
        self.call(|reply| Command::Submit(input, reply))
    }

    pub fn cancel(&self, turn: TurnId) -> RuntimeResult<()> {
        self.call(|reply| Command::Cancel(turn, reply))
    }

    pub fn decide(&self, id: ApprovalId, decision: ApprovalDecision) -> RuntimeResult<()> {
        self.call(|reply| Command::Decide(id, decision, reply))
    }

    pub fn request_close(&self) {
        self.shared.closing.store(true, Ordering::Release);
    }

    pub fn close(&self) -> RuntimeResult<()> {
        self.request_close();
        let current = thread::current().id();
        let (lock_state, done) = &*self.join;
        let handle = {
            let mut state = lock(lock_state);
            if state.thread_id == Some(current) {
                return lock(&self.shared.info).close_result.clone();
            }
            state.handle.take()
        };
        if let Some(join) = handle {
            let joined = join.join();
            let mut state = lock(lock_state);
            state.exited = true;
            done.notify_all();
            joined.map_err(|_| closed("session_worker"))?;
        } else {
            let mut state = lock(lock_state);
            while !state.exited {
                state = done.wait(state).unwrap_or_else(|error| error.into_inner());
            }
        }
        lock(&self.shared.info).close_result.clone()
    }

    fn identity(&self) -> SessionIdentity {
        lock(&self.shared.info)
            .identity
            .clone()
            .expect("opened session")
    }

    pub fn controls(&self) -> SessionControls {
        lock(&self.shared.info).controls.clone()
    }

    pub fn set_model(&self, model_id: impl Into<String>) -> RuntimeResult<()> {
        self.call(|reply| Command::SetControl(Control::Model, model_id.into(), reply))
    }

    pub fn set_thought_level(&self, level_id: impl Into<String>) -> RuntimeResult<()> {
        self.call(|reply| Command::SetControl(Control::ThoughtLevel, level_id.into(), reply))
    }

    pub fn set_permission_mode(&self, mode: PermissionMode) -> RuntimeResult<()> {
        self.call(|reply| Command::SetPermissionMode(mode, reply))
    }

    pub fn replayed_entries(&self) -> Vec<ReplayedEntry> {
        lock(&self.shared.info).replay.clone()
    }

    fn state(&self) -> SessionState {
        lock(&self.shared.info).state
    }

    fn call<T>(&self, build: impl FnOnce(Reply<T>) -> Command) -> RuntimeResult<T> {
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(closed("session"));
        }
        let (reply, result) = mpsc::sync_channel(1);
        match self.commands.try_send(build(reply)) {
            Ok(()) => loop {
                match result.recv_timeout(POLL) {
                    Ok(reply) => return reply,
                    Err(RecvTimeoutError::Timeout)
                        if !self.shared.closing.load(Ordering::Acquire) => {}
                    Err(_) => return Err(closed("session")),
                }
            },
            Err(TrySendError::Full(_)) => Err(RuntimeError::new(ErrorCode::QueueFull, "command")),
            Err(TrySendError::Disconnected(_)) => Err(closed("session")),
        }
    }
}

impl Drop for SessionControl {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

struct Worker {
    protocol: Protocol,
    transport: Box<dyn Transport>,
    clock: Arc<dyn Clock>,
    timeouts: Timeouts,
    shared: Arc<Shared>,
    events: Publisher,
    lines: Lines,
    incoming: VecDeque<RuntimeResult<Message>>,
    deferred: VecDeque<Command>,
    rpc_serial: u64,
    turn_serial: u64,
    item_serial: u64,
    approval_serial: u64,
    active: Option<Active>,
    previous_turns: VecDeque<String>,
    identity: Option<SessionIdentity>,
    caps: Capabilities,
    controls: SessionControls,
    acp_controls: AcpControls,
    codex_model_list: Option<u64>,
    codex_model_pages: usize,
    codex_override: bool,
}

struct Active {
    id: TurnId,
    prompt: u64,
    interrupt: Option<u64>,
    external: Option<String>,
    begun: Instant,
    last_activity: Instant,
    timed_out: bool,
    text_bytes: usize,
    heard: bool,
    cancelling: Option<Instant>,
    usage: Option<TurnUsage>,
    session_usage: Option<TurnUsage>,
    unspecified_usage: Option<TurnUsage>,
    approvals: BTreeMap<ApprovalId, PendingApproval>,
    answered: Vec<Value>,
    items: BTreeMap<String, Item>,
    error_emitted: bool,
}

impl Active {
    fn activity(&mut self, now: Instant) {
        self.last_activity = now;
        self.heard = true;
    }
}

struct Item {
    id: ItemId,
    kind: Option<String>,
    title: Option<String>,
    status: Option<String>,
}

enum WaitMode<'a> {
    Open(Option<&'a AtomicBool>),
    Probe(Option<&'a AtomicBool>),
    Control(&'a Receiver<Command>),
    Close,
}

struct PendingApproval {
    wire_id: Value,
    approval: Approval,
    begun: Instant,
}

impl Worker {
    fn new(
        protocol: Protocol,
        transport: Box<dyn Transport>,
        clock: Arc<dyn Clock>,
        timeouts: Timeouts,
    ) -> (Self, Receiver<AgentEvent>) {
        let (sender, events) = mpsc::sync_channel(32);
        let shared = Arc::new(Shared {
            info: Mutex::new(Info {
                state: SessionState::Starting,
                identity: None,
                controls: SessionControls::default(),
                replay: Vec::new(),
                close_result: Ok(()),
            }),
            closing: AtomicBool::new(false),
        });
        (
            Self {
                protocol,
                transport,
                clock,
                timeouts,
                shared,
                events: Publisher {
                    sender,
                    pending: VecDeque::new(),
                    overflow: false,
                },
                lines: Lines::default(),
                incoming: VecDeque::new(),
                deferred: VecDeque::new(),
                rpc_serial: 0,
                turn_serial: 0,
                item_serial: 0,
                approval_serial: 0,
                active: None,
                previous_turns: VecDeque::new(),
                identity: None,
                caps: Capabilities::default(),
                controls: SessionControls::default(),
                acp_controls: AcpControls::default(),
                codex_model_list: None,
                codex_model_pages: 0,
                codex_override: false,
            },
            events,
        )
    }

    fn handshake(
        &mut self,
        cancel: Option<&AtomicBool>,
        mode: WaitMode<'_>,
    ) -> RuntimeResult<Value> {
        check_open_cancel(cancel)?;
        let request = self.request("initialize", self.protocol.initialize())?;
        let result = self
            .wait_response(
                request,
                self.timeouts.handshake,
                "initialize",
                mode,
                |_, _, _| {},
            )?
            .map_err(|code| {
                open_error(
                    self.protocol.adapter,
                    ErrorCode::ProtocolError,
                    "initialize",
                    code,
                )
            })?;
        check_open_cancel(cancel)?;
        Ok(result)
    }

    fn probe(&mut self, cancel: Option<&AtomicBool>) -> RuntimeResult<ProbeOutcome> {
        let result = self.handshake(cancel, WaitMode::Probe(cancel))?;
        let capabilities = self.protocol.capabilities(&result)?;
        let server = if self.protocol.adapter == Adapter::Acp {
            AgentServerInfo {
                name: bounded_info(result["agentInfo"]["name"].as_str()),
                version: bounded_info(result["agentInfo"]["version"].as_str()),
                title: bounded_info(result["agentInfo"]["title"].as_str()),
            }
        } else {
            let user_agent = result["userAgent"].as_str().unwrap_or("");
            let (agent_name, agent_version) =
                user_agent.split_once('/').unwrap_or((user_agent, ""));
            AgentServerInfo {
                name: bounded_info(result["serverInfo"]["name"].as_str())
                    .or_else(|| bounded_info(Some(agent_name))),
                version: bounded_info(result["serverInfo"]["version"].as_str())
                    .or_else(|| bounded_info(Some(agent_version))),
                title: bounded_info(result["serverInfo"]["title"].as_str()),
            }
        };
        let auth_methods = result["authMethods"]
            .as_array()
            .into_iter()
            .flatten()
            .take(16)
            .filter_map(|method| {
                bounded_info(method["name"].as_str())
                    .or_else(|| bounded_info(method["id"].as_str()))
            })
            .collect();
        Ok(ProbeOutcome {
            adapter: self.protocol.adapter,
            server,
            capabilities,
            auth_methods,
        })
    }

    fn open(
        &mut self,
        resume: Option<&EngineSessionId>,
        cancel: Option<&AtomicBool>,
    ) -> RuntimeResult<()> {
        self.set_state(SessionState::Handshaking);
        let result = self.handshake(cancel, WaitMode::Open(cancel))?;
        self.caps = self.protocol.capabilities(&result)?;
        if self.protocol.adapter == Adapter::Codex {
            self.send(json!({"method":"initialized"}))?;
        }
        self.set_state(SessionState::Opening);
        let (method, params) = self.protocol.open(resume, &self.caps)?;
        let open = self.request(method, params)?;
        let mut replay = Replay::default();
        let mut opening_controls: BTreeMap<String, AcpControls> = BTreeMap::new();
        let result = self
            .wait_response(
                open,
                self.timeouts.opening,
                method,
                WaitMode::Open(cancel),
                |worker, name, params| {
                    if worker.protocol.adapter != Adapter::Acp || name != "session/update" {
                        return;
                    }
                    let Some(session) = worker.protocol.session_of(params) else {
                        return;
                    };
                    if let Some(id) = resume {
                        if session == id.0 {
                            worker.acp_controls.notification(params);
                            replay.capture(&params["update"]);
                        }
                    } else if let Some(controls) = opening_controls.get_mut(session) {
                        controls.notification(params);
                    } else if opening_controls.len() < MAX_APPROVALS {
                        let mut controls = AcpControls::default();
                        if controls.notification(params) {
                            opening_controls.insert(session.to_owned(), controls);
                        }
                    }
                },
            )?
            .map_err(|code| {
                let kind = if resume.is_some() {
                    ErrorCode::ResumeUnavailable
                } else {
                    ErrorCode::ProtocolError
                };
                open_error(self.protocol.adapter, kind, method, code)
            })?;
        let mut identity = self.protocol.identity(&result, resume)?;
        match self.protocol.adapter {
            Adapter::Acp => {
                if let Some(controls) = opening_controls.remove(&identity.engine_session_id.0) {
                    self.acp_controls = controls;
                }
                self.acp_controls.read(&result);
                self.controls = self.acp_controls.controls();
                identity.model.session_confirmed =
                    self.controls.current_model_id.clone().map(ModelId);
            }
            Adapter::Codex => {
                if resume.is_some() {
                    replay.capture_codex(&result["thread"]["turns"]);
                }
                self.controls.current_model_id = identity
                    .model
                    .session_confirmed
                    .as_ref()
                    .map(|id| id.0.clone());
                self.controls.current_thought_level_id =
                    result["reasoningEffort"].as_str().map(str::to_owned);
            }
        }
        check_open_cancel(cancel)?;
        {
            let mut info = lock(&self.shared.info);
            info.identity = Some(identity.clone());
            info.controls = self.controls.clone();
            info.replay = replay.entries;
        }
        self.identity = Some(identity.clone());
        self.set_state(SessionState::Ready);
        self.events.emit(AgentEvent::Ready {
            identity,
            capabilities: self.caps.clone(),
        });
        Ok(())
    }

    fn run(&mut self, commands: &Receiver<Command>) {
        let result = self.run_until_exit(commands);
        let requested = result.is_ok() && self.shared.closing.load(Ordering::Acquire);
        self.terminate(requested, result.err());
    }

    fn run_until_exit(&mut self, commands: &Receiver<Command>) -> RuntimeResult<()> {
        if self.protocol.adapter == Adapter::Codex && !self.shared.closing.load(Ordering::Acquire) {
            self.codex_model_list = self.request("model/list", json!({})).ok();
            self.codex_model_pages = 1;
        }
        loop {
            self.events.flush();
            if self.shared.closing.load(Ordering::Acquire) {
                return Ok(());
            }
            if self.events.overflow {
                return Err(RuntimeError::new(ErrorCode::QueueFull, "events"));
            }
            if let Some(command) = self
                .deferred
                .pop_front()
                .or_else(|| commands.try_recv().ok())
            {
                self.command(command, commands);
            }
            self.check_deadlines()?;
            let received = self.receive(POLL).map_err(|error| {
                if self.active.as_ref().is_some_and(|turn| turn.timed_out) {
                    timeout("turn")
                } else {
                    error
                }
            })?;
            if let Some(result) = received {
                match result {
                    Ok(message) => self.message(message)?,
                    Err(error) => self.events.emit(AgentEvent::Error(error)),
                }
            }
        }
    }

    fn command(&mut self, command: Command, commands: &Receiver<Command>) {
        match command {
            Command::Submit(input, reply) => {
                let _ = reply.send(self.submit(input));
            }
            Command::Cancel(turn, reply) => {
                let _ = reply.send(self.cancel(turn));
            }
            Command::Decide(id, decision, reply) => {
                let _ = reply.send(self.decide(id, decision));
            }
            Command::SetControl(control, value, reply) => {
                let _ = reply.send(self.set_control(control, value, commands));
            }
            Command::SetPermissionMode(mode, reply) => {
                let _ = reply.send(self.set_permission_mode(mode));
            }
        }
    }

    fn set_permission_mode(&mut self, mode: PermissionMode) -> RuntimeResult<()> {
        if self.protocol.mode == mode {
            return Ok(());
        }
        if !matches!(
            (self.protocol.mode, mode),
            (PermissionMode::Interactive, PermissionMode::AutoApprove)
                | (PermissionMode::AutoApprove, PermissionMode::Interactive)
        ) {
            return Err(RuntimeError::new(
                ErrorCode::UnsupportedCapability,
                "set_permission_mode",
            ));
        }
        self.protocol.mode = mode;
        if mode == PermissionMode::AutoApprove {
            let now = self.clock.now();
            let pending_ids: Vec<ApprovalId> = self
                .active
                .as_ref()
                .filter(|active| active.cancelling.is_none())
                .map(|active| {
                    active
                        .approvals
                        .iter()
                        .filter(|(_, pending)| {
                            !approval_expired(now, pending, self.timeouts.approval)
                                && has_allow_once(&pending.approval)
                        })
                        .map(|(id, _)| *id)
                        .collect()
                })
                .unwrap_or_default();
            for id in pending_ids {
                self.decide(id, ApprovalDecision::AllowOnce)?;
            }
        }
        Ok(())
    }

    fn set_control(
        &mut self,
        control: Control,
        value: String,
        commands: &Receiver<Command>,
    ) -> RuntimeResult<()> {
        if self.active.is_some() {
            return Err(RuntimeError::new(ErrorCode::TurnBusy, control.stage()));
        }
        match self.protocol.adapter {
            Adapter::Acp => {
                let (method, params) =
                    self.acp_controls.request(control, self.session(), &value)?;
                let config_id = params["configId"].as_str().map(str::to_owned);
                let id = self.request(method, params)?;
                let mut config_reported = false;
                let result = self
                    .wait_response(
                        id,
                        self.timeouts.handshake,
                        method,
                        WaitMode::Control(commands),
                        |worker, name, params| {
                            if worker.acp_controls_notification(name, params)
                                && let Some(config_id) = &config_id
                            {
                                config_reported |= params["update"]["configOptions"]
                                    .as_array()
                                    .is_some_and(|options| {
                                        options.iter().any(|option| {
                                            option["id"] == config_id.as_str()
                                                && option["currentValue"].is_string()
                                        })
                                    });
                            }
                        },
                    )?
                    .map_err(|code| {
                        let kind = if code == -32601 {
                            ErrorCode::UnsupportedCapability
                        } else {
                            ErrorCode::ProtocolError
                        };
                        remote_error(kind, method, code)
                    })?;
                if method == "session/set_model" {
                    self.acp_controls.set_legacy_model(value);
                } else if result.get("configOptions").is_none()
                    && !config_reported
                    && let Some(config_id) = &config_id
                {
                    self.acp_controls.set_current(control, config_id, value);
                }
                self.acp_controls.read(&result);
                self.publish_controls(self.acp_controls.controls());
            }
            Adapter::Codex => {
                let mut controls = self.controls.clone();
                match control {
                    Control::Model => {
                        controls::check_choice(
                            controls.models.iter().map(|model| model.id.as_str()),
                            control,
                            &value,
                        )?;
                        let changed = controls.current_model_id.as_ref() != Some(&value);
                        controls.current_model_id = Some(value);
                        controls::codex_thought_levels(&mut controls, changed);
                    }
                    Control::ThoughtLevel => {
                        controls::check_choice(
                            controls
                                .thought_levels
                                .iter()
                                .map(|level| level.id.as_str()),
                            control,
                            &value,
                        )?;
                        controls.current_thought_level_id = Some(value);
                    }
                }
                self.codex_override = true;
                self.publish_controls(controls);
            }
        }
        Ok(())
    }

    fn publish_controls(&mut self, controls: SessionControls) {
        if self.controls == controls {
            return;
        }
        self.controls = controls.clone();
        {
            let mut info = lock(&self.shared.info);
            info.controls = controls.clone();
            if self.protocol.adapter == Adapter::Acp {
                let identity = self.identity.as_mut().unwrap();
                identity.model.session_confirmed = controls.current_model_id.clone().map(ModelId);
                info.identity = Some(identity.clone());
            }
        }
        self.events.emit(AgentEvent::ControlsUpdated(controls));
    }

    fn acp_controls_notification(&mut self, method: &str, params: &Value) -> bool {
        if method == "session/update"
            && self.protocol.session_of(params) == Some(self.session().0.as_str())
            && self.acp_controls.notification(params)
        {
            self.publish_controls(self.acp_controls.controls());
            return true;
        }
        false
    }

    fn submit(&mut self, input: TurnInput) -> RuntimeResult<TurnId> {
        if self.active.is_some() {
            return Err(RuntimeError::new(ErrorCode::TurnBusy, "submit"));
        }
        if input.text.trim().is_empty() || input.text.len() > wire::MAX_FRAME {
            return Err(RuntimeError::new(ErrorCode::InvalidInput, "prompt"));
        }
        let (method, mut params) = self.protocol.prompt(self.session(), input);
        if self.codex_override {
            if let Some(model) = &self.controls.current_model_id {
                params["model"] = json!(model);
            }
            if let Some(effort) = &self.controls.current_thought_level_id {
                params["effort"] = json!(effort);
            }
        }
        let prompt = self.request(method, params)?;
        self.turn_serial += 1;
        let id = TurnId(self.turn_serial);
        let now = self.clock.now();
        self.active = Some(Active {
            id,
            prompt,
            interrupt: None,
            external: None,
            begun: now,
            last_activity: now,
            timed_out: false,
            text_bytes: 0,
            heard: false,
            cancelling: None,
            usage: None,
            session_usage: None,
            unspecified_usage: None,
            approvals: BTreeMap::new(),
            answered: Vec::new(),
            items: BTreeMap::new(),
            error_emitted: false,
        });
        self.turn_model(None);
        self.set_state(SessionState::Running);
        self.events.emit(AgentEvent::TurnStarted { turn: id });
        Ok(id)
    }

    fn cancel(&mut self, id: TurnId) -> RuntimeResult<()> {
        let active = self
            .active
            .as_mut()
            .filter(|turn| turn.id == id)
            .ok_or_else(|| RuntimeError::new(ErrorCode::InvalidInput, "cancel_turn"))?;
        if active.cancelling.is_some() {
            return Ok(());
        }
        active.cancelling = Some(self.clock.now());
        self.set_state(SessionState::Cancelling);
        let rejected = self.reject_approvals(ApprovalDisposition::Cancelled, true);
        let interrupted = match self.protocol.adapter {
            Adapter::Acp => self
                .send(json!({"method":"session/cancel","params":{"sessionId":self.session().0}})),
            Adapter::Codex => self.interrupt(),
        };
        rejected.and(interrupted)
    }

    fn interrupt(&mut self) -> RuntimeResult<()> {
        let Some(active) = self.active.as_ref() else {
            return Ok(());
        };
        if active.interrupt.is_some() || active.cancelling.is_none() {
            return Ok(());
        }
        if let Some(external) = &active.external {
            let id = self.request(
                "turn/interrupt",
                json!({"threadId":self.session().0,"turnId":external}),
            )?;
            self.active.as_mut().unwrap().interrupt = Some(id);
        }
        Ok(())
    }

    fn decide(&mut self, id: ApprovalId, decision: ApprovalDecision) -> RuntimeResult<()> {
        let active = self.active.as_ref().ok_or_else(expired)?;
        let pending = active.approvals.get(&id).ok_or_else(expired)?;
        if active.cancelling.is_some()
            || approval_expired(self.clock.now(), pending, self.timeouts.approval)
        {
            return Err(expired());
        }
        let choices = &pending.approval.choices;
        let choice = match decision {
            ApprovalDecision::Select(index) => Some(
                choices
                    .get(index)
                    .ok_or_else(|| RuntimeError::new(ErrorCode::InvalidInput, "approval_option"))?,
            ),
            ApprovalDecision::AllowOnce => Some(option(choices, ApprovalOptionKind::AllowOnce)?),
            ApprovalDecision::AllowAlways => {
                Some(option(choices, ApprovalOptionKind::AllowAlways)?)
            }
            ApprovalDecision::Deny => denial(choices),
        };
        let result = pending.approval.route.result(choice);
        let disposition = if choice.is_some_and(allowed) {
            ApprovalDisposition::Allowed
        } else {
            ApprovalDisposition::Denied
        };
        let wire_id = pending.wire_id.clone();
        self.respond(&wire_id, result)?;
        self.resolve(id, disposition);
        Ok(())
    }

    fn resolve(&mut self, id: ApprovalId, disposition: ApprovalDisposition) {
        let active = self.active.as_mut().unwrap();
        if let Some(pending) = active.approvals.remove(&id) {
            active.answered.push(pending.wire_id);
            let now = self.clock.now();
            active.last_activity = now;
            if !active.heard {
                active.begun = now;
            }
            self.events
                .emit(AgentEvent::ApprovalResolved { id, disposition });
        }
        if active.approvals.is_empty() && self.state() == SessionState::AwaitingApproval {
            self.set_state(SessionState::Running);
        }
    }

    fn reject(
        &mut self,
        id: ApprovalId,
        disposition: ApprovalDisposition,
        write: bool,
    ) -> RuntimeResult<()> {
        let pending = &self.active.as_ref().unwrap().approvals[&id];
        let wire_id = pending.wire_id.clone();
        let route = pending.approval.route;
        let choice = match (disposition, route) {
            (ApprovalDisposition::Cancelled, ApprovalRoute::AcpPermission) => None,
            _ => denial(&pending.approval.choices),
        };
        let result = route.result(choice);
        let sent = if write {
            self.respond(&wire_id, result)
        } else {
            Ok(())
        };
        self.resolve(id, disposition);
        sent
    }

    fn reject_approvals(
        &mut self,
        disposition: ApprovalDisposition,
        write: bool,
    ) -> RuntimeResult<()> {
        let ids = self
            .active
            .as_ref()
            .map(|active| active.approvals.keys().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        let mut result = Ok(());
        for id in ids {
            result = self.reject(id, disposition, write).and(result);
        }
        result
    }

    fn check_deadlines(&mut self) -> RuntimeResult<()> {
        let Some(active) = self.active.as_ref() else {
            return Ok(());
        };
        let now = self.clock.now();
        if let Some(cancelled) = active.cancelling {
            if now.duration_since(cancelled) >= self.timeouts.cancel {
                return Err(timeout(if active.timed_out { "turn" } else { "cancel" }));
            }
            return Ok(());
        }
        let expired = active
            .approvals
            .iter()
            .filter(|(_, pending)| approval_expired(now, pending, self.timeouts.approval))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in expired {
            self.reject(id, ApprovalDisposition::Expired, true)?;
        }
        let active = self.active.as_mut().unwrap();
        if !active.approvals.is_empty() {
            return Ok(());
        }
        if !active.heard
            && now.saturating_duration_since(active.begun) >= self.timeouts.first_response
        {
            return Err(timeout("first_response"));
        }
        if active.heard && now.saturating_duration_since(active.last_activity) >= self.timeouts.turn
        {
            active.timed_out = true;
            let turn = active.id;
            self.cancel(turn).map_err(|_| timeout("turn"))?;
        }
        Ok(())
    }

    fn message(&mut self, message: Message) -> RuntimeResult<()> {
        match message {
            Message::Response {
                id: Some(id),
                result,
            } => self.response(id, result),
            Message::Response {
                id: None,
                result: Err(code),
            } => {
                self.events.emit(AgentEvent::Error(remote_error(
                    ErrorCode::ProtocolError,
                    "response",
                    code,
                )));
                Ok(())
            }
            Message::Response { .. } => Ok(()),
            Message::Request { id, method, params } => self.inbound_request(id, &method, &params),
            Message::Notification { method, params } => self.notification(&method, &params),
        }
    }

    fn response(&mut self, id: u64, result: Result<Value, i64>) -> RuntimeResult<()> {
        if self.codex_model_list == Some(id) {
            self.codex_model_list = None;
            if let Ok(result) = result {
                if let Some(models) = controls::codex_models(&result) {
                    let mut controls = self.controls.clone();
                    let mut seen: HashSet<_> = controls
                        .models
                        .iter()
                        .map(|model| model.id.clone())
                        .collect();
                    controls.models.extend(
                        models
                            .into_iter()
                            .filter(|model| seen.insert(model.id.clone())),
                    );
                    controls::codex_thought_levels(&mut controls, false);
                    self.publish_controls(controls);
                }
                if self.codex_model_pages < 16
                    && let Some(cursor) = result["nextCursor"]
                        .as_str()
                        .filter(|cursor| !cursor.is_empty())
                {
                    self.codex_model_list =
                        self.request("model/list", json!({"cursor":cursor})).ok();
                    self.codex_model_pages += 1;
                }
            }
            return Ok(());
        }
        let Some(active) = self.active.as_mut() else {
            return Ok(());
        };
        if active.interrupt == Some(id) {
            if let Err(code) = result {
                self.events.emit(AgentEvent::Error(remote_error(
                    ErrorCode::ProtocolError,
                    "interrupt",
                    code,
                )));
            }
            return Ok(());
        }
        if id != active.prompt {
            return Ok(());
        }
        active.activity(self.clock.now());
        match (self.protocol.adapter, result) {
            (_, Err(code)) => {
                self.events.emit(AgentEvent::Error(remote_error(
                    ErrorCode::ProtocolError,
                    "prompt",
                    code,
                )));
                self.finish(
                    Finish {
                        status: TurnStatus::Failed,
                        usage: None,
                        model: None,
                    },
                    true,
                )
            }
            (Adapter::Acp, Ok(result)) => self.finish(protocol::acp_finished(&result)?, true),
            (Adapter::Codex, Ok(result)) => {
                let id = result["turn"]["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| protocol::error("turn_identity"))?;
                if active
                    .external
                    .as_deref()
                    .is_some_and(|current| current != id)
                    || self.previous_turns.iter().any(|past| past == id)
                {
                    return Err(protocol::error("turn_identity"));
                }
                active.external = Some(id.into());
                self.interrupt()
            }
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> RuntimeResult<()> {
        if self.protocol.session_of(params) != Some(self.session().0.as_str()) {
            return Ok(());
        }
        let mut updates = match self.protocol.adapter {
            Adapter::Acp if method == "session/update" => {
                if self.acp_controls_notification(method, params)
                    && let Some(active) = self.active.as_mut()
                {
                    active.activity(self.clock.now());
                }
                protocol::acp_updates(params)
            }
            Adapter::Acp => return Ok(()),
            Adapter::Codex => {
                let Some(active) = self.active.as_mut() else {
                    return Ok(());
                };
                let id = if matches!(method, "turn/started" | "turn/completed") {
                    params["turn"]["id"].as_str()
                } else {
                    params["turnId"].as_str()
                };
                let Some(id) = id else {
                    return Ok(());
                };
                if method == "turn/started"
                    && active.external.is_none()
                    && !self.previous_turns.iter().any(|past| past == id)
                {
                    active.external = Some(id.into());
                    active.activity(self.clock.now());
                    return self.interrupt();
                }
                if active.external.as_deref() != Some(id) {
                    return Ok(());
                }
                if method == "error" {
                    active.activity(self.clock.now());
                    if params["willRetry"].as_bool() == Some(true) {
                        return Ok(());
                    }
                    let stage = codex_error_stage(&params["error"]);
                    active.error_emitted = true;
                    self.events.emit(AgentEvent::Error(protocol::error(stage)));
                    return Ok(());
                }
                if method == "turn/completed"
                    && params["turn"]["status"].as_str() == Some("failed")
                    && !active.error_emitted
                    && is_non_empty_json_error(&params["turn"]["error"])
                {
                    let stage = codex_error_stage(&params["turn"]["error"]);
                    active.error_emitted = true;
                    self.events.emit(AgentEvent::Error(protocol::error(stage)));
                }
                protocol::codex_updates(method, params)?
            }
        };
        if !updates.is_empty()
            && let Some(active) = self.active.as_mut()
        {
            active.activity(self.clock.now());
        }
        for update in updates.drain(..) {
            self.update(update)?;
        }
        Ok(())
    }

    fn inbound_request(&mut self, id: Value, method: &str, params: &Value) -> RuntimeResult<()> {
        let route = match (self.protocol.adapter, method) {
            (Adapter::Acp, "elicitation/create") => ApprovalRoute::AcpForm,
            (Adapter::Acp, "session/request_permission") => ApprovalRoute::AcpPermission,
            (
                Adapter::Codex,
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval",
            ) => ApprovalRoute::Codex,
            _ => return self.unsupported(&id),
        };
        if self.protocol.session_of(params) != Some(self.session().0.as_str()) {
            return self.respond(&id, route.result(None));
        }
        let Some(active) = self.active.as_mut() else {
            return self.respond(&id, route.result(None));
        };
        if self.protocol.adapter == Adapter::Codex
            && (active.external.is_none()
                || params["turnId"].as_str() != active.external.as_deref())
        {
            return self.respond(&id, route.result(None));
        }
        if active.answered.contains(&id)
            || active
                .approvals
                .values()
                .any(|pending| pending.wire_id == id)
        {
            return Ok(());
        }
        if active.answered.len() >= MAX_ITEMS {
            self.respond(&id, route.result(None))?;
            return Err(RuntimeError::new(ErrorCode::QueueFull, "approval_history"));
        }
        let Some(approval) = self.protocol.approval(method, params) else {
            active.answered.push(id.clone());
            return self.respond(&id, route.result(None));
        };
        active.activity(self.clock.now());
        let can_allow = approval.choices.iter().any(allowed);
        let auto_allow =
            self.protocol.mode == PermissionMode::AutoApprove && has_allow_once(&approval);
        if !can_allow
            || active.cancelling.is_some()
            || active.approvals.len() >= MAX_APPROVALS
            || self.protocol.mode == PermissionMode::ReadOnly
        {
            active.answered.push(id.clone());
            return self.respond(&id, route.result(denial(&approval.choices)));
        }
        self.approval_serial += 1;
        let approval_id = ApprovalId(self.approval_serial);
        let turn = active.id;
        let item = approval
            .item
            .as_ref()
            .map(|raw| self.item(raw).map(|item| item.id))
            .transpose()?;
        let request = ApprovalRequest {
            id: approval_id,
            turn,
            item,
            title: approval.title.clone(),
            options: approval
                .choices
                .iter()
                .map(|choice| choice.option.clone())
                .collect(),
        };
        self.active.as_mut().unwrap().approvals.insert(
            approval_id,
            PendingApproval {
                wire_id: id,
                approval,
                begun: self.clock.now(),
            },
        );
        self.set_state(SessionState::AwaitingApproval);
        self.events.emit(AgentEvent::ApprovalRequested(request));
        if auto_allow {
            self.decide(approval_id, ApprovalDecision::AllowOnce)?;
        }
        Ok(())
    }

    fn update(&mut self, update: Update) -> RuntimeResult<()> {
        match update {
            Update::Usage(usage) => self.usage(usage),
            _ if self.active.is_none() => {}
            Update::Text {
                item,
                text,
                thought,
            } => {
                let active = self.active.as_mut().unwrap();
                active.text_bytes += text.len();
                if active.text_bytes > MAX_TEXT {
                    return Err(RuntimeError::new(ErrorCode::QueueFull, "text"));
                }
                let turn = active.id;
                let item = self.item(&item)?.id;
                self.events.emit(if thought {
                    AgentEvent::ThoughtDelta { turn, item, text }
                } else {
                    AgentEvent::TextDelta { turn, item, text }
                });
            }
            Update::Tool { item, tool } => {
                let turn = self.active.as_ref().unwrap().id;
                let item = self.item(&item)?;
                item.kind = tool.kind.or(item.kind.take());
                item.title = tool.title.or(item.title.take());
                item.status = tool.status.or(item.status.take());
                let update = ToolUpdate {
                    turn,
                    item: item.id,
                    kind: item.kind.clone(),
                    title: item.title.clone(),
                    status: item.status.clone(),
                    structured_content: tool.structured,
                    content: tool.content,
                };
                self.events.emit(AgentEvent::ToolUpdated(update));
            }
            Update::Finished(finish) => self.finish(finish, true)?,
        }
        Ok(())
    }

    fn item(&mut self, raw: &str) -> RuntimeResult<&mut Item> {
        let items = &mut self.active.as_mut().unwrap().items;
        if items.len() >= MAX_ITEMS && !items.contains_key(raw) {
            return Err(RuntimeError::new(ErrorCode::QueueFull, "items"));
        }
        Ok(items.entry(raw.into()).or_insert_with(|| {
            self.item_serial += 1;
            Item {
                id: ItemId(self.item_serial),
                kind: None,
                title: None,
                status: None,
            }
        }))
    }

    fn usage(&mut self, mut usage: TurnUsage) {
        if let Some(cost) = usage.cost.as_ref()
            && cost.scope != usage.scope
        {
            let mut reported = TurnUsage::empty(cost.scope);
            reported.cost = usage.cost.take();
            self.merge_usage(reported);
        }
        if !usage.is_empty() {
            self.merge_usage(usage);
        }
    }

    fn merge_usage(&mut self, usage: TurnUsage) {
        let Some(active) = self.active.as_mut() else {
            if usage.scope != UsageScope::Turn {
                self.events
                    .emit(AgentEvent::UsageUpdated { turn: None, usage });
            }
            return;
        };
        let source = match usage.scope {
            UsageScope::Turn => &mut active.usage,
            UsageScope::Session => &mut active.session_usage,
            UsageScope::Unspecified => &mut active.unspecified_usage,
        };
        let mut merged = source
            .clone()
            .unwrap_or_else(|| TurnUsage::empty(usage.scope));
        merged.merge(usage);
        if source.as_ref() != Some(&merged) {
            *source = Some(merged.clone());
            self.events.emit(AgentEvent::UsageUpdated {
                turn: Some(active.id),
                usage: merged,
            });
        }
    }

    fn finish(&mut self, finish: Finish, write: bool) -> RuntimeResult<()> {
        let rejected = self.reject_approvals(ApprovalDisposition::Cancelled, write);
        if let Some(usage) = finish.usage {
            self.usage(usage);
        }
        if let Some(active) = self.active.take() {
            if let Some(external) = active.external {
                if self.previous_turns.len() == MAX_EVENTS {
                    self.previous_turns.pop_front();
                }
                self.previous_turns.push_back(external);
            }
            self.turn_model(finish.model.clone());
            if self.state() != SessionState::Closing {
                self.set_state(SessionState::Ready);
                if active.timed_out {
                    self.events.emit(AgentEvent::Error(timeout("turn")));
                }
            }
            self.events.emit(AgentEvent::TurnFinished {
                turn: active.id,
                status: if active.timed_out {
                    TurnStatus::Failed
                } else {
                    finish.status
                },
                usage: active.usage,
                resolved_model: finish.model,
            });
        }
        rejected
    }

    fn terminate(&mut self, requested: bool, error: Option<RuntimeError>) {
        self.set_state(SessionState::Closing);
        let mut close_result = Ok(());
        if self.active.is_some() {
            let status = if requested {
                TurnStatus::Cancelled
            } else {
                TurnStatus::Failed
            };
            close_result = self.finish(
                Finish {
                    status,
                    usage: None,
                    model: None,
                },
                requested,
            );
        }
        if requested && self.caps.close_session && self.identity.is_some() {
            close_result = self.close_protocol().and(close_result);
        }
        if let Some(error) = error {
            self.events.emit(AgentEvent::Error(error));
        }
        let mut outcome = match self.transport.shutdown(&self.timeouts) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.events.emit(AgentEvent::Error(error.clone()));
                close_result = Err(error);
                ExitOutcome::default()
            }
        };
        if let Err(error) = &close_result
            && error.stage != "reap_group"
            && error.stage != "reap"
        {
            self.events.emit(AgentEvent::Error(error.clone()));
        }
        outcome.requested = requested;
        {
            let mut info = lock(&self.shared.info);
            info.state = SessionState::Exited;
            info.close_result = close_result;
        }
        self.events.emit(AgentEvent::Exited(outcome));
        self.events.complete();
    }

    fn close_protocol(&mut self) -> RuntimeResult<()> {
        let id = self.request("session/close", json!({"sessionId":self.session().0}))?;
        self.wait_response(
            id,
            self.timeouts.protocol_close,
            "session/close",
            WaitMode::Close,
            |_, _, _| {},
        )?
        .map_err(|code| remote_error(ErrorCode::ProtocolError, "session/close", code))?;
        Ok(())
    }

    fn wait_response(
        &mut self,
        id: u64,
        duration: Duration,
        stage: &'static str,
        mode: WaitMode<'_>,
        mut on_notification: impl FnMut(&mut Self, &str, &Value),
    ) -> RuntimeResult<Result<Value, i64>> {
        let start = self.clock.now();
        loop {
            match mode {
                WaitMode::Open(cancel) | WaitMode::Probe(cancel) => check_open_cancel(cancel)?,
                WaitMode::Control(commands) => {
                    if self.shared.closing.load(Ordering::Acquire) {
                        return Err(closed(stage));
                    }
                    if let Ok(command) = commands.try_recv() {
                        match command {
                            Command::Submit(_, _) | Command::SetControl(_, _, _)
                                if self.deferred.len() < MAX_COMMANDS =>
                            {
                                self.deferred.push_back(command);
                            }
                            Command::Submit(_, reply) => {
                                let _ = reply
                                    .send(Err(RuntimeError::new(ErrorCode::QueueFull, "command")));
                            }
                            Command::SetControl(_, _, reply) => {
                                let _ = reply
                                    .send(Err(RuntimeError::new(ErrorCode::QueueFull, "command")));
                            }
                            command => self.command(command, commands),
                        }
                    }
                }
                WaitMode::Close => {}
            }
            self.events.flush();
            if self.events.overflow {
                return Err(RuntimeError::new(ErrorCode::QueueFull, "events"));
            }
            let elapsed = self.clock.now().duration_since(start);
            if elapsed >= duration {
                return Err(timeout(stage));
            }
            if let Some(message) = self.receive(POLL.min(duration.saturating_sub(elapsed)))? {
                match message {
                    Ok(Message::Response {
                        id: Some(response),
                        result,
                    }) if response == id => return Ok(result),
                    Ok(Message::Response {
                        id: None,
                        result: Err(code),
                    }) => {
                        self.events.emit(AgentEvent::Error(remote_error(
                            ErrorCode::ProtocolError,
                            stage,
                            code,
                        )));
                    }
                    Ok(Message::Request { .. }) if matches!(mode, WaitMode::Probe(_)) => {}
                    Ok(Message::Request { id, method, .. }) => {
                        let refusal = match method.as_str() {
                            "elicitation/create" => ApprovalRoute::AcpForm,
                            "session/request_permission" => ApprovalRoute::AcpPermission,
                            "item/commandExecution/requestApproval"
                            | "item/fileChange/requestApproval" => ApprovalRoute::Codex,
                            _ => {
                                self.unsupported(&id)?;
                                continue;
                            }
                        };
                        self.respond(&id, refusal.result(None))?;
                    }
                    Ok(Message::Notification { method, params }) => {
                        on_notification(self, &method, &params);
                    }
                    Ok(_) => {}
                    Err(error) => self.events.emit(AgentEvent::Error(error)),
                }
            }
            self.events.flush();
        }
    }

    fn receive(&mut self, wait: Duration) -> RuntimeResult<Option<RuntimeResult<Message>>> {
        if let Some(message) = self.incoming.pop_front() {
            return Ok(Some(message));
        }
        match self.transport.receive(wait)? {
            Some(TransportEvent::Bytes(bytes)) => {
                let adapter = self.protocol.adapter;
                self.lines.push(&bytes, |line| {
                    self.incoming
                        .push_back(line.and_then(|line| wire::parse(adapter, line)))
                });
                Ok(self.incoming.pop_front())
            }
            Some(TransportEvent::Eof) => {
                if self.lines.truncated() {
                    self.events.emit(AgentEvent::Error(wire::invalid()));
                }
                Err(closed("eof"))
            }
            None => Ok(None),
        }
    }

    fn request(&mut self, method: &str, params: Value) -> RuntimeResult<u64> {
        self.rpc_serial += 1;
        let id = self.rpc_serial;
        self.send(json!({"id":id,"method":method,"params":params}))?;
        Ok(id)
    }

    fn respond(&mut self, id: &Value, result: Value) -> RuntimeResult<()> {
        self.send(json!({"id":id,"result":result}))
    }

    fn unsupported(&mut self, id: &Value) -> RuntimeResult<()> {
        self.send(json!({"id":id,"error":{"code":-32601,"message":"Host method unavailable"}}))
    }

    fn send(&mut self, value: Value) -> RuntimeResult<()> {
        wire::send(self.protocol.adapter, self.transport.as_mut(), value)
    }

    fn session(&self) -> &EngineSessionId {
        &self.identity.as_ref().unwrap().engine_session_id
    }

    fn state(&self) -> SessionState {
        lock(&self.shared.info).state
    }

    fn set_state(&self, state: SessionState) {
        lock(&self.shared.info).state = state;
    }

    fn turn_model(&mut self, model: Option<ModelId>) {
        if let Some(identity) = self.identity.as_mut() {
            identity.model.turn_confirmed = model;
            lock(&self.shared.info).identity = Some(identity.clone());
        }
    }
}

fn bounded_info(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    let end = value.floor_char_boundary(value.len().min(256));
    Some(value[..end].to_owned())
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.state() != SessionState::Exited {
            let _ = self.transport.shutdown(&self.timeouts);
        }
    }
}

fn check_open_cancel(cancel: Option<&AtomicBool>) -> RuntimeResult<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(closed("cancelled"));
    }
    Ok(())
}

fn approval_expired(now: Instant, pending: &PendingApproval, limit: Option<Duration>) -> bool {
    limit.is_some_and(|limit| now.saturating_duration_since(pending.begun) >= limit)
}

fn has_allow_once(approval: &Approval) -> bool {
    approval
        .choices
        .iter()
        .any(|choice| choice.option.kind == ApprovalOptionKind::AllowOnce)
}

fn timeout(stage: &'static str) -> RuntimeError {
    RuntimeError::new(ErrorCode::Timeout, stage)
}
fn closed(stage: &'static str) -> RuntimeError {
    RuntimeError::new(ErrorCode::TransportClosed, stage)
}
fn expired() -> RuntimeError {
    RuntimeError::new(ErrorCode::ApprovalExpired, "decision")
}

fn open_error(adapter: Adapter, kind: ErrorCode, stage: &'static str, code: i64) -> RuntimeError {
    if adapter == Adapter::Acp && code == -32000 {
        return RuntimeError::protocol(ErrorCode::ProtocolError, "auth_required", Some(code));
    }
    remote_error(kind, stage, code)
}

fn remote_error(kind: ErrorCode, stage: &'static str, code: i64) -> RuntimeError {
    RuntimeError::protocol(kind, stage, Some(code))
}

fn is_non_empty_json_error(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

fn codex_error_stage(error: &Value) -> &'static str {
    if is_codex_network_error(error) {
        "codex_network"
    } else {
        "codex_notification"
    }
}

fn is_codex_network_error(error: &Value) -> bool {
    if let Some(text) = error.as_str() {
        return matches_codex_network_kind(text) || matches_network_text(text);
    }
    let Some(map) = error.as_object() else {
        return false;
    };
    for key in ["codexErrorInfo", "codex_error_info"] {
        if let Some(info) = map.get(key)
            && codex_error_info_is_network(info)
        {
            return true;
        }
    }
    for key in ["additionalDetails", "additional_details", "message"] {
        if let Some(text) = map.get(key).and_then(Value::as_str)
            && matches_network_text(text)
        {
            return true;
        }
    }
    false
}

fn codex_error_info_is_network(info: &Value) -> bool {
    match info {
        Value::String(kind) => matches_codex_network_kind(kind) || matches_network_text(kind),
        Value::Object(map) => {
            if map.keys().any(|key| matches_codex_network_kind(key)) {
                return true;
            }
            for key in ["type", "kind", "code", "reason"] {
                if let Some(kind) = map.get(key).and_then(Value::as_str)
                    && matches_codex_network_kind(kind)
                {
                    return true;
                }
            }
            map.values().any(|value| match value {
                Value::String(text) => {
                    matches_codex_network_kind(text) || matches_network_text(text)
                }
                Value::Object(_) => codex_error_info_is_network(value),
                _ => false,
            })
        }
        _ => false,
    }
}

fn matches_codex_network_kind(raw: &str) -> bool {
    let normalized: String = raw
        .chars()
        .filter(|ch| *ch != '_' && *ch != '-' && !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    [
        "responsestreamdisconnected",
        "httpconnectionfailed",
        "connectionfailed",
        "streamdisconnected",
        "networkerror",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn matches_network_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "connection reset",
        "timed out",
        "dns",
        "proxy",
        "network",
        "websocket",
        "failed to connect",
        "connection refused",
        "broken pipe",
        "stream disconnected",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn option(choices: &[Choice], kind: ApprovalOptionKind) -> RuntimeResult<&Choice> {
    choices
        .iter()
        .find(|choice| choice.option.kind == kind)
        .ok_or_else(|| RuntimeError::new(ErrorCode::InvalidInput, "approval_option"))
}

fn denial(choices: &[Choice]) -> Option<&Choice> {
    choices
        .iter()
        .find(|choice| choice.option.kind == ApprovalOptionKind::RejectOnce)
}

struct Publisher {
    sender: SyncSender<AgentEvent>,
    pending: VecDeque<AgentEvent>,
    overflow: bool,
}

impl Publisher {
    fn emit(&mut self, event: AgentEvent) {
        self.flush();
        if self
            .pending
            .back_mut()
            .is_some_and(|last| merge_delta(last, &event))
        {
            return;
        }
        if self.pending.len() >= MAX_EVENTS {
            if !essential(&event) {
                return;
            }
            if self.pending.len() >= MAX_EVENTS + MAX_APPROVALS + 8 {
                self.overflow = true;
                return;
            }
        }
        self.pending.push_back(event);
        self.flush();
    }

    fn flush(&mut self) {
        while let Some(event) = self.pending.pop_front() {
            match self.sender.try_send(event) {
                Ok(()) => {}
                Err(TrySendError::Full(event)) => {
                    self.pending.push_front(event);
                    break;
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.pending.clear();
                    break;
                }
            }
        }
    }

    fn complete(&mut self) {
        let deadline = Instant::now() + Duration::from_millis(125);
        while !self.pending.is_empty() {
            self.flush();
            if self.pending.is_empty() || Instant::now() >= deadline {
                break;
            }
            thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
        }
        self.pending.clear();
    }
}

fn essential(event: &AgentEvent) -> bool {
    matches!(
        event,
        AgentEvent::ApprovalRequested(_)
            | AgentEvent::ApprovalResolved { .. }
            | AgentEvent::TurnFinished { .. }
            | AgentEvent::Error(_)
            | AgentEvent::Exited(_)
    )
}

fn merge_delta(left: &mut AgentEvent, right: &AgentEvent) -> bool {
    match (left, right) {
        (
            AgentEvent::TextDelta {
                turn: a,
                item: b,
                text,
            },
            AgentEvent::TextDelta {
                turn: c,
                item: d,
                text: next,
            },
        )
        | (
            AgentEvent::ThoughtDelta {
                turn: a,
                item: b,
                text,
            },
            AgentEvent::ThoughtDelta {
                turn: c,
                item: d,
                text: next,
            },
        ) if a == c && b == d && text.len() + next.len() <= MAX_DELTA_BATCH => {
            text.push_str(next);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publisher_recovers_after_saturation_and_completes_with_a_stalled_receiver() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut publisher = Publisher {
            sender,
            pending: VecDeque::new(),
            overflow: false,
        };
        let delta = |item| AgentEvent::TextDelta {
            turn: TurnId(1),
            item: ItemId(item),
            text: "x".into(),
        };
        for item in 0..=MAX_EVENTS as u64 {
            publisher.emit(delta(item));
        }
        assert_eq!(publisher.pending.len(), MAX_EVENTS);
        publisher.emit(delta(MAX_EVENTS as u64));
        assert!(
            matches!(publisher.pending.back(), Some(AgentEvent::TextDelta { text, .. }) if text == "xx")
        );
        publisher.emit(delta(MAX_EVENTS as u64 + 1));
        assert!(!publisher.overflow);
        for _ in 0..=MAX_EVENTS {
            receiver.try_recv().unwrap();
            publisher.flush();
        }
        assert!(publisher.pending.is_empty());
        publisher.emit(AgentEvent::Exited(ExitOutcome::default()));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            AgentEvent::Exited(_)
        ));
        for _ in 0..=MAX_EVENTS + MAX_APPROVALS + 8 {
            publisher.emit(AgentEvent::Error(closed("test")));
        }
        assert!(!publisher.overflow);
        publisher.emit(AgentEvent::Error(closed("test")));
        assert!(publisher.overflow);
        let started = Instant::now();
        publisher.complete();
        assert!(started.elapsed() < Duration::from_millis(250));
        drop(publisher);
        assert!(matches!(receiver.try_recv().unwrap(), AgentEvent::Error(_)));
        assert_eq!(receiver.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }
}
