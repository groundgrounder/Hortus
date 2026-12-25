//! 原生 Agent 协议运行时 UniFFI 边界（ACP / Codex app-server）与离线确定性 Mock 剧本工厂。
//!
//! 仅暴露扁平值类型与句柄对象，绝不导出 `usize`、`hortus-agent` 内部类型或敏感环境变量内容。
use crate::CoreError;
use hortus_agent::{
    Adapter, AgentEvent, AgentRuntime, ApprovalDecision, ApprovalDisposition, ApprovalId,
    ApprovalOptionKind, Capabilities, EngineSessionId, ErrorCode, HomeMode, ItemId, McpServer,
    PermissionMode, ProxyEndpoint, ProxyPolicy, ReplayedEntry, ReplayedEntryKind, RuntimeError,
    SessionConfig, SessionControl, SessionControls, SessionHandle, ThoughtLevelOption, Timeouts,
    TurnId, TurnInput, TurnStatus, TurnUsage, UsageScope,
};
#[cfg(any(test, feature = "test-mocks"))]
use hortus_agent::{ExitOutcome, RuntimeResult, Transport, TransportEvent};
#[cfg(any(test, feature = "test-mocks"))]
use serde_json::Value;
#[cfg(any(test, feature = "test-mocks"))]
use std::collections::VecDeque;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;
#[cfg(any(test, feature = "test-mocks"))]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
#[cfg(any(test, feature = "test-mocks"))]
use std::thread;
use std::time::{Duration, Instant};

const POLL_SLICE: Duration = Duration::from_millis(4);
const MAX_BATCH_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentAdapterKind {
    Acp,
    Codex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentPermissionMode {
    Interactive,
    AutoApprove,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentProxyMode {
    Follow,
    ForceDirect,
    ForceProxy,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentMcpStdioSpec {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentSessionStartConfig {
    pub adapter: AgentAdapterKind,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env_set: HashMap<String, String>,
    pub env_unset: Vec<String>,
    pub proxy_mode: AgentProxyMode,
    pub proxy_url: Option<String>,
    pub permission_mode: AgentPermissionMode,
    pub mcp: Vec<AgentMcpStdioSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentCapabilitiesInfo {
    pub load_session: bool,
    pub resume_session: bool,
    pub close_session: bool,
    pub mcp_stdio: bool,
    pub mcp_http: bool,
    pub mcp_sse: bool,
    pub interactive_approval: bool,
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentProtocolProbeInfo {
    pub adapter: AgentAdapterKind,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub capabilities: AgentCapabilitiesInfo,
    pub auth_methods: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentApprovalOptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentApprovalOptionInfo {
    pub kind: AgentApprovalOptionKind,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentApprovalDecisionInput {
    AllowOnce,
    AllowAlways,
    Deny,
    Select { index: u32 },
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AgentUsageInfo {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub reasoning: Option<u64>,
    pub total: Option<u64>,
    pub cost_amount: Option<f64>,
    pub cost_currency: Option<String>,
    pub cost_scope: Option<String>,
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentThoughtLevelOptionInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentModelOptionInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub thought_levels: Vec<AgentThoughtLevelOptionInfo>,
    pub default_thought_level_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentSessionControlsInfo {
    pub models: Vec<AgentModelOptionInfo>,
    pub thought_levels: Vec<AgentThoughtLevelOptionInfo>,
    pub current_model_id: Option<String>,
    pub current_thought_level_id: Option<String>,
    pub model_config_id: Option<String>,
    pub thought_level_config_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentReplayedEntryInfo {
    pub kind: String,
    pub id: String,
    pub text: Option<String>,
    pub tool_kind: Option<String>,
    pub title: Option<String>,
    pub status: Option<String>,
    pub content: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum AgentEventInfo {
    Ready {
        adapter: AgentAdapterKind,
        external_session_id: String,
        session_model: Option<String>,
        turn_model: Option<String>,
        capabilities: AgentCapabilitiesInfo,
    },
    TurnStarted {
        turn_id: u64,
    },
    TextDelta {
        turn_id: u64,
        item_id: u64,
        text: String,
    },
    ThoughtDelta {
        turn_id: u64,
        item_id: u64,
        text: String,
    },
    ToolUpdated {
        turn_id: u64,
        item_id: u64,
        kind: Option<String>,
        title: Option<String>,
        status: Option<String>,
        structured_content: Vec<String>,
        content: Vec<String>,
    },
    ApprovalRequested {
        approval_id: u64,
        turn_id: u64,
        item_id: Option<u64>,
        title: Option<String>,
        options: Vec<AgentApprovalOptionInfo>,
    },
    ApprovalResolved {
        approval_id: u64,
        disposition: String,
    },
    UsageUpdated {
        turn_id: Option<u64>,
        usage: AgentUsageInfo,
    },
    TurnFinished {
        turn_id: u64,
        status: String,
        usage: Option<AgentUsageInfo>,
        resolved_model: Option<String>,
    },
    Error {
        code: String,
        stage: String,
        protocol_code: Option<i64>,
    },
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
        requested: bool,
        group_reaped: bool,
    },
    ControlsUpdated {
        controls: AgentSessionControlsInfo,
    },
}

impl From<ThoughtLevelOption> for AgentThoughtLevelOptionInfo {
    fn from(option: ThoughtLevelOption) -> Self {
        Self {
            id: option.id,
            name: option.name,
            description: option.description,
        }
    }
}

impl From<SessionControls> for AgentSessionControlsInfo {
    fn from(controls: SessionControls) -> Self {
        Self {
            models: controls
                .models
                .into_iter()
                .map(|model| AgentModelOptionInfo {
                    id: model.id,
                    name: model.name,
                    description: model.description,
                    thought_levels: model.thought_levels.into_iter().map(Into::into).collect(),
                    default_thought_level_id: model.default_thought_level_id,
                })
                .collect(),
            thought_levels: controls
                .thought_levels
                .into_iter()
                .map(Into::into)
                .collect(),
            current_model_id: controls.current_model_id,
            current_thought_level_id: controls.current_thought_level_id,
            model_config_id: controls.model_config_id,
            thought_level_config_id: controls.thought_level_config_id,
        }
    }
}

impl From<ReplayedEntry> for AgentReplayedEntryInfo {
    fn from(entry: ReplayedEntry) -> Self {
        Self {
            kind: match entry.kind {
                ReplayedEntryKind::UserMessage => "user_message",
                ReplayedEntryKind::AgentMessage => "agent_message",
                ReplayedEntryKind::AgentThought => "agent_thought",
                ReplayedEntryKind::Tool => "tool",
            }
            .into(),
            id: entry.id,
            text: entry.text,
            tool_kind: entry.tool_kind,
            title: entry.title,
            status: entry.status,
            content: entry.content,
        }
    }
}

fn runtime_error_key(error: &RuntimeError) -> &'static str {
    match error.code {
        ErrorCode::UnsupportedCapability if error.stage == "acp_read_only" => {
            "agent.unsupported_read_only"
        }
        ErrorCode::UnsupportedCapability => "agent.unsupported_capability",
        ErrorCode::ResumeUnavailable => "agent.resume_unavailable",
        ErrorCode::SpawnFailed => "agent.spawn_failed",
        ErrorCode::Timeout => "agent.timeout",
        ErrorCode::TransportClosed => "agent.transport_closed",
        ErrorCode::TurnBusy => "agent.turn_busy",
        ErrorCode::ApprovalExpired => "agent.approval_expired",
        ErrorCode::InvalidConfig => "agent.invalid_config",
        ErrorCode::InvalidInput => "agent.invalid_input",
        ErrorCode::ProtocolError if error.stage == "codex_network" => "agent.network_error",
        ErrorCode::ProtocolError if error.stage == "auth_required" => "agent.auth_required",
        ErrorCode::ProtocolError | ErrorCode::InvalidFrame | ErrorCode::QueueFull => {
            "agent.protocol_error"
        }
    }
}

fn map_runtime_error(error: RuntimeError) -> CoreError {
    CoreError::failure(runtime_error_key(&error))
}

fn convert_adapter(kind: AgentAdapterKind) -> Adapter {
    match kind {
        AgentAdapterKind::Acp => Adapter::Acp,
        AgentAdapterKind::Codex => Adapter::Codex,
    }
}

fn convert_adapter_back(adapter: Adapter) -> AgentAdapterKind {
    match adapter {
        Adapter::Acp => AgentAdapterKind::Acp,
        Adapter::Codex => AgentAdapterKind::Codex,
    }
}

pub(crate) fn convert_permission_mode(mode: AgentPermissionMode) -> PermissionMode {
    match mode {
        AgentPermissionMode::Interactive => PermissionMode::Interactive,
        AgentPermissionMode::AutoApprove => PermissionMode::AutoApprove,
        AgentPermissionMode::ReadOnly => PermissionMode::ReadOnly,
    }
}

pub(crate) fn convert_capabilities(caps: Capabilities) -> AgentCapabilitiesInfo {
    AgentCapabilitiesInfo {
        load_session: caps.load_session,
        resume_session: caps.resume_session,
        close_session: caps.close_session,
        mcp_stdio: caps.mcp_stdio,
        mcp_http: caps.mcp_http,
        mcp_sse: caps.mcp_sse,
        interactive_approval: caps.interactive_approval,
        read_only: caps.read_only,
    }
}

fn usage_scope_str(scope: UsageScope) -> String {
    match scope {
        UsageScope::Turn => "turn",
        UsageScope::Session => "session",
        UsageScope::Unspecified => "unspecified",
    }
    .into()
}

pub(crate) fn convert_usage(usage: TurnUsage) -> AgentUsageInfo {
    let (cost_amount, cost_currency, cost_scope) = match usage.cost {
        Some(cost) => (
            Some(cost.amount),
            Some(cost.currency),
            Some(usage_scope_str(cost.scope)),
        ),
        None => (None, None, None),
    };
    AgentUsageInfo {
        input: usage.input,
        output: usage.output,
        cache_read: usage.cache_read,
        cache_write: usage.cache_write,
        reasoning: usage.reasoning,
        total: usage.total,
        cost_amount,
        cost_currency,
        cost_scope,
        scope: usage_scope_str(usage.scope),
    }
}

pub(crate) fn convert_approval_option_kind(kind: ApprovalOptionKind) -> AgentApprovalOptionKind {
    match kind {
        ApprovalOptionKind::AllowOnce => AgentApprovalOptionKind::AllowOnce,
        ApprovalOptionKind::AllowAlways => AgentApprovalOptionKind::AllowAlways,
        ApprovalOptionKind::RejectOnce => AgentApprovalOptionKind::RejectOnce,
        ApprovalOptionKind::RejectAlways => AgentApprovalOptionKind::RejectAlways,
    }
}

pub(crate) fn convert_decision(decision: AgentApprovalDecisionInput) -> ApprovalDecision {
    match decision {
        AgentApprovalDecisionInput::AllowOnce => ApprovalDecision::AllowOnce,
        AgentApprovalDecisionInput::AllowAlways => ApprovalDecision::AllowAlways,
        AgentApprovalDecisionInput::Deny => ApprovalDecision::Deny,
        AgentApprovalDecisionInput::Select { index } => ApprovalDecision::Select(index as usize),
    }
}

fn convert_event(event: AgentEvent) -> AgentEventInfo {
    match event {
        AgentEvent::Ready {
            identity,
            capabilities,
        } => AgentEventInfo::Ready {
            adapter: convert_adapter_back(identity.adapter),
            external_session_id: identity.engine_session_id.0,
            session_model: identity.model.session_confirmed.map(|m| m.0),
            turn_model: identity.model.turn_confirmed.map(|m| m.0),
            capabilities: convert_capabilities(capabilities),
        },
        AgentEvent::ControlsUpdated(controls) => AgentEventInfo::ControlsUpdated {
            controls: controls.into(),
        },
        AgentEvent::TurnStarted { turn } => AgentEventInfo::TurnStarted { turn_id: turn.0 },
        AgentEvent::TextDelta { turn, item, text } => AgentEventInfo::TextDelta {
            turn_id: turn.0,
            item_id: item.0,
            text,
        },
        AgentEvent::ThoughtDelta { turn, item, text } => AgentEventInfo::ThoughtDelta {
            turn_id: turn.0,
            item_id: item.0,
            text,
        },
        AgentEvent::ToolUpdated(update) => AgentEventInfo::ToolUpdated {
            turn_id: update.turn.0,
            item_id: update.item.0,
            kind: update.kind,
            title: update.title,
            status: update.status,
            structured_content: update.structured_content.into_iter().map(|c| c.0).collect(),
            content: update.content,
        },
        AgentEvent::ApprovalRequested(request) => AgentEventInfo::ApprovalRequested {
            approval_id: request.id.0,
            turn_id: request.turn.0,
            item_id: request.item.map(|item| item.0),
            title: request.title,
            options: request
                .options
                .into_iter()
                .map(|opt| AgentApprovalOptionInfo {
                    kind: convert_approval_option_kind(opt.kind),
                    label: opt.label,
                })
                .collect(),
        },
        AgentEvent::ApprovalResolved { id, disposition } => AgentEventInfo::ApprovalResolved {
            approval_id: id.0,
            disposition: match disposition {
                ApprovalDisposition::Allowed => "allowed",
                ApprovalDisposition::Denied => "denied",
                ApprovalDisposition::Cancelled => "cancelled",
                ApprovalDisposition::Expired => "expired",
            }
            .into(),
        },
        AgentEvent::UsageUpdated { turn, usage } => AgentEventInfo::UsageUpdated {
            turn_id: turn.map(|t| t.0),
            usage: convert_usage(usage),
        },
        AgentEvent::TurnFinished {
            turn,
            status,
            usage,
            resolved_model,
        } => AgentEventInfo::TurnFinished {
            turn_id: turn.0,
            status: match status {
                TurnStatus::Completed => "completed",
                TurnStatus::Cancelled => "cancelled",
                TurnStatus::Failed => "failed",
            }
            .into(),
            usage: usage.map(convert_usage),
            resolved_model: resolved_model.map(|m| m.0),
        },
        AgentEvent::Error(error) => AgentEventInfo::Error {
            code: runtime_error_key(&error).into(),
            stage: error.stage.into(),
            protocol_code: error.protocol_code,
        },
        AgentEvent::Exited(outcome) => AgentEventInfo::Exited {
            code: outcome.code,
            signal: outcome.signal,
            requested: outcome.requested,
            group_reaped: outcome.group_reaped,
        },
    }
}

fn build_session_config(config: AgentSessionStartConfig) -> Result<SessionConfig, CoreError> {
    let command = config.command.trim();
    if command.is_empty() || command.contains('\0') {
        return Err(CoreError::failure("agent.invalid_config"));
    }
    if config.args.iter().any(|arg| arg.contains('\0')) {
        return Err(CoreError::failure("agent.invalid_config"));
    }
    let cwd = config.cwd;
    if cwd.is_empty() || cwd.contains('\0') {
        return Err(CoreError::failure("agent.invalid_config"));
    }

    let proxy = match config.proxy_mode {
        AgentProxyMode::Follow => ProxyPolicy::Follow,
        AgentProxyMode::ForceDirect => ProxyPolicy::ForceDirect,
        AgentProxyMode::ForceProxy => {
            let url = config
                .proxy_url
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.contains(['\0', '\r', '\n']))
                .ok_or_else(|| CoreError::failure("agent.invalid_config"))?;
            ProxyPolicy::ForceProxy(ProxyEndpoint::new(url))
        }
    };

    // 使用 BTreeMap 保证顺序稳定；同名键同时出现在 env_unset 时以显式移除优先。
    let mut env: BTreeMap<OsString, Option<OsString>> = BTreeMap::new();
    for (key, value) in config.env_set {
        let key = key.trim();
        if key.is_empty() || key.contains(['=', '\0', '\r', '\n']) || value.contains('\0') {
            return Err(CoreError::failure("agent.invalid_config"));
        }
        env.insert(OsString::from(key), Some(OsString::from(value)));
    }
    for key in config.env_unset {
        let key = key.trim();
        if key.is_empty() || key.contains(['=', '\0', '\r', '\n']) {
            return Err(CoreError::failure("agent.invalid_config"));
        }
        env.insert(OsString::from(key), None);
    }

    let mut mcp = Vec::with_capacity(config.mcp.len());
    for spec in config.mcp {
        let name = spec.name.trim().to_string();
        let mcp_command = spec.command.trim().to_string();
        if name.is_empty()
            || mcp_command.is_empty()
            || mcp_command.contains('\0')
            || spec.args.iter().any(|arg| arg.contains('\0'))
        {
            return Err(CoreError::failure("agent.invalid_config"));
        }
        let mut mcp_env: BTreeMap<OsString, OsString> = BTreeMap::new();
        for (key, value) in spec.env {
            let key = key.trim();
            if key.is_empty() || key.contains(['=', '\0', '\r', '\n']) || value.contains('\0') {
                return Err(CoreError::failure("agent.invalid_config"));
            }
            mcp_env.insert(OsString::from(key), OsString::from(value));
        }
        mcp.push(McpServer::Stdio {
            name,
            command: PathBuf::from(mcp_command),
            args: spec.args.into_iter().map(OsString::from).collect(),
            env: mcp_env,
        });
    }

    Ok(SessionConfig {
        adapter: convert_adapter(config.adapter),
        command: PathBuf::from(command),
        args: config.args.into_iter().map(OsString::from).collect(),
        cwd: PathBuf::from(cwd),
        env,
        proxy,
        home_mode: HomeMode::Native,
        permission_mode: convert_permission_mode(config.permission_mode),
        mcp,
    })
}

#[derive(uniffi::Object)]
pub struct AgentSessionHandle {
    control: SessionControl,
    events: Mutex<Receiver<AgentEvent>>,
    closing: AtomicBool,
    disconnected: AtomicBool,
}

impl AgentSessionHandle {
    fn new(session: SessionHandle) -> Arc<Self> {
        let (control, events) = session.split();
        Arc::new(Self {
            control,
            events: Mutex::new(events),
            closing: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
        })
    }
}

fn recv_once(
    events: &Receiver<AgentEvent>,
    timeout: Duration,
) -> Result<AgentEvent, RecvTimeoutError> {
    if timeout.is_zero() {
        events.try_recv().map_err(|error| match error {
            std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
            std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
        })
    } else {
        events.recv_timeout(timeout)
    }
}

#[uniffi::export]
impl AgentSessionHandle {
    pub fn controls(&self) -> AgentSessionControlsInfo {
        self.control.controls().into()
    }

    pub fn set_model(&self, model_id: String) -> Result<(), CoreError> {
        self.control.set_model(model_id).map_err(map_runtime_error)
    }

    pub fn set_thought_level(&self, level_id: String) -> Result<(), CoreError> {
        self.control
            .set_thought_level(level_id)
            .map_err(map_runtime_error)
    }

    pub fn set_permission_mode(&self, mode: AgentPermissionMode) -> Result<(), CoreError> {
        self.control
            .set_permission_mode(convert_permission_mode(mode))
            .map_err(map_runtime_error)
    }

    pub fn replayed_entries(&self) -> Vec<AgentReplayedEntryInfo> {
        self.control
            .replayed_entries()
            .into_iter()
            .map(Into::into)
            .collect()
    }

    pub fn submit_turn(&self, text: String) -> Result<u64, CoreError> {
        self.control
            .submit(TurnInput { text })
            .map(|turn| turn.0)
            .map_err(map_runtime_error)
    }

    pub fn cancel_turn(&self, turn_id: u64) -> Result<(), CoreError> {
        self.control
            .cancel(TurnId(turn_id))
            .map_err(map_runtime_error)
    }

    pub fn decide_approval(
        &self,
        approval_id: u64,
        decision: AgentApprovalDecisionInput,
    ) -> Result<(), CoreError> {
        self.control
            .decide(ApprovalId(approval_id), convert_decision(decision))
            .map_err(map_runtime_error)
    }

    /// 阻塞等待首个事件最多 `max_wait_ms`；若为文本/思考增量则在 `batch_window_ms` 内合并同 `(turn_id, item_id)`
    /// 相邻增量，遇到非增量或不同变体立即附入批尾并返回。
    pub fn poll_events(&self, max_wait_ms: u32, batch_window_ms: u32) -> Vec<AgentEventInfo> {
        let events = self
            .events
            .lock()
            .unwrap_or_else(|error| error.into_inner());

        let first = {
            let deadline = Instant::now() + Duration::from_millis(u64::from(max_wait_ms));
            loop {
                let closing = self.closing.load(Ordering::Acquire);
                let remaining = if closing {
                    Duration::ZERO
                } else {
                    deadline.saturating_duration_since(Instant::now())
                };
                let wait = remaining.min(POLL_SLICE);
                match recv_once(&events, wait) {
                    Ok(event) => break Some(event),
                    Err(RecvTimeoutError::Disconnected) => {
                        self.disconnected.store(true, Ordering::Release);
                        break None;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if closing || Instant::now() >= deadline {
                            break None;
                        }
                    }
                }
            }
        };

        let Some(first) = first else {
            return Vec::new();
        };

        let batch_window = Duration::from_millis(u64::from(batch_window_ms));
        if batch_window.is_zero() {
            return vec![convert_event(first)];
        }

        enum PendingDelta {
            Text {
                turn: TurnId,
                item: ItemId,
                text: String,
            },
            Thought {
                turn: TurnId,
                item: ItemId,
                text: String,
            },
        }

        let mut pending = match first {
            AgentEvent::TextDelta { turn, item, text } => PendingDelta::Text { turn, item, text },
            AgentEvent::ThoughtDelta { turn, item, text } => {
                PendingDelta::Thought { turn, item, text }
            }
            other => return vec![convert_event(other)],
        };

        let batch_deadline = Instant::now() + batch_window;
        let mut tail: Option<AgentEvent> = None;

        while Instant::now() < batch_deadline {
            let current_len = match &pending {
                PendingDelta::Text { text, .. } | PendingDelta::Thought { text, .. } => text.len(),
            };
            if current_len >= MAX_BATCH_BYTES {
                break;
            }
            let closing = self.closing.load(Ordering::Acquire);
            let remaining = if closing {
                Duration::ZERO
            } else {
                batch_deadline.saturating_duration_since(Instant::now())
            };
            let wait = remaining.min(POLL_SLICE);
            match recv_once(&events, wait) {
                Ok(AgentEvent::TextDelta { turn, item, text }) => {
                    if let PendingDelta::Text {
                        turn: cur_turn,
                        item: cur_item,
                        text: cur_text,
                    } = &mut pending
                        && *cur_turn == turn
                        && *cur_item == item
                        && cur_text.len() + text.len() <= MAX_BATCH_BYTES
                    {
                        cur_text.push_str(&text);
                        continue;
                    }
                    tail = Some(AgentEvent::TextDelta { turn, item, text });
                    break;
                }
                Ok(AgentEvent::ThoughtDelta { turn, item, text }) => {
                    if let PendingDelta::Thought {
                        turn: cur_turn,
                        item: cur_item,
                        text: cur_text,
                    } = &mut pending
                        && *cur_turn == turn
                        && *cur_item == item
                        && cur_text.len() + text.len() <= MAX_BATCH_BYTES
                    {
                        cur_text.push_str(&text);
                        continue;
                    }
                    tail = Some(AgentEvent::ThoughtDelta { turn, item, text });
                    break;
                }
                Ok(other) => {
                    tail = Some(other);
                    break;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.disconnected.store(true, Ordering::Release);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if closing {
                        break;
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(if tail.is_some() { 2 } else { 1 });
        out.push(match pending {
            PendingDelta::Text { turn, item, text } => AgentEventInfo::TextDelta {
                turn_id: turn.0,
                item_id: item.0,
                text,
            },
            PendingDelta::Thought { turn, item, text } => AgentEventInfo::ThoughtDelta {
                turn_id: turn.0,
                item_id: item.0,
                text,
            },
        });
        if let Some(other) = tail {
            out.push(convert_event(other));
        }
        out
    }

    pub fn is_closed(&self) -> bool {
        self.closing.load(Ordering::Acquire) || self.disconnected.load(Ordering::Acquire)
    }

    /// 显式命名避免与 Kotlin `AutoCloseable.close` 冲突。
    pub fn close_session(&self) -> Result<(), CoreError> {
        self.closing.store(true, Ordering::Release);
        self.control.request_close();
        self.control.close().map_err(map_runtime_error)
    }
}

// MARK: - 离线确定性 Mock 剧本传输

#[cfg(any(test, feature = "test-mocks"))]
mod mock {
    use super::*;

    #[derive(Clone, Debug)]
    pub(super) struct MockEmission {
        payload: MockPayload,
        delay_ms: u64,
    }

    #[derive(Clone, Debug)]
    enum MockPayload {
        Json(Value),
        Raw(String),
        Eof,
    }

    #[derive(Clone, Debug)]
    struct MockRule {
        method: Option<String>,
        response_id: Option<Value>,
        contains: Option<String>,
        session_index: Option<u32>,
        max_matches: Option<u32>,
        emissions: Vec<MockEmission>,
    }

    #[derive(Clone, Debug)]
    pub(super) struct MockScript {
        rules: Vec<MockRule>,
        initial_emissions: Vec<MockEmission>,
        exit_code: Option<i32>,
        exit_signal: Option<i32>,
        group_reaped: bool,
        spawn_error: bool,
    }

    pub(super) struct MockRecorder {
        pub(super) outbound_lines: Mutex<Vec<String>>,
        pub(super) spawn_count: AtomicU32,
        pub(super) shutdown_count: AtomicU32,
    }

    impl MockRecorder {
        pub(super) fn new() -> Arc<Self> {
            Arc::new(Self {
                outbound_lines: Mutex::new(Vec::new()),
                spawn_count: AtomicU32::new(0),
                shutdown_count: AtomicU32::new(0),
            })
        }
    }

    struct MockTransport {
        session_index: u32,
        script: MockScript,
        rule_hits: Vec<u32>,
        method_ids: HashMap<String, Value>,
        queue: VecDeque<(Instant, TransportEvent)>,
        recorder: Arc<MockRecorder>,
    }

    impl MockTransport {
        fn new(session_index: u32, script: MockScript, recorder: Arc<MockRecorder>) -> Self {
            let rule_hits = vec![0; script.rules.len()];
            let mut transport = Self {
                session_index,
                script: script.clone(),
                rule_hits,
                method_ids: HashMap::new(),
                queue: VecDeque::new(),
                recorder,
            };
            let now = Instant::now();
            transport.enqueue_emissions(&script.initial_emissions, &Value::Null, now);
            transport
        }

        fn enqueue_emissions(
            &mut self,
            emissions: &[MockEmission],
            outbound: &Value,
            base: Instant,
        ) {
            let mut cursor = base;
            for emission in emissions {
                cursor += Duration::from_millis(emission.delay_ms);
                match &emission.payload {
                    MockPayload::Json(template) => {
                        let resolved = self.resolve_placeholders(template, outbound);
                        if let Ok(mut bytes) = serde_json::to_vec(&resolved) {
                            bytes.push(b'\n');
                            self.queue.push_back((cursor, TransportEvent::Bytes(bytes)));
                        }
                    }
                    MockPayload::Raw(raw) => {
                        self.queue
                            .push_back((cursor, TransportEvent::Bytes(raw.as_bytes().to_vec())));
                    }
                    MockPayload::Eof => {
                        self.queue.push_back((cursor, TransportEvent::Eof));
                    }
                }
            }
        }

        fn resolve_placeholders(&self, value: &Value, outbound: &Value) -> Value {
            match value {
                Value::String(s) if s == "$id" => {
                    outbound.get("id").cloned().unwrap_or(Value::Null)
                }
                Value::String(s) if s == "$param_session_id" => outbound
                    .get("params")
                    .and_then(|p| p.get("sessionId"))
                    .cloned()
                    .unwrap_or(Value::Null),
                Value::String(s) if s == "$param_thread_id" => outbound
                    .get("params")
                    .and_then(|p| p.get("threadId"))
                    .cloned()
                    .unwrap_or(Value::Null),
                Value::String(s) if s.starts_with("$method_id:") => {
                    let key = &s["$method_id:".len()..];
                    self.method_ids.get(key).cloned().unwrap_or(Value::Null)
                }
                Value::Array(items) => Value::Array(
                    items
                        .iter()
                        .map(|item| self.resolve_placeholders(item, outbound))
                        .collect(),
                ),
                Value::Object(map) => Value::Object(
                    map.iter()
                        .map(|(k, v)| (k.clone(), self.resolve_placeholders(v, outbound)))
                        .collect(),
                ),
                other => other.clone(),
            }
        }
    }

    impl Transport for MockTransport {
        fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
            let line = String::from_utf8_lossy(&frame)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            self.recorder
                .outbound_lines
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(line.clone());

            let parsed = serde_json::from_str::<Value>(&line).unwrap_or(Value::Null);
            let method = parsed.get("method").and_then(Value::as_str);
            if let (Some(method), Some(id)) = (method, parsed.get("id")) {
                self.method_ids.insert(method.to_string(), id.clone());
            }

            let now = Instant::now();
            let rules_len = self.script.rules.len();
            for idx in 0..rules_len {
                let rule = &self.script.rules[idx];
                if let Some(target_session) = rule.session_index
                    && target_session != self.session_index
                {
                    continue;
                }
                if let Some(max) = rule.max_matches
                    && self.rule_hits[idx] >= max
                {
                    continue;
                }
                if let Some(expected_method) = &rule.method
                    && method != Some(expected_method.as_str())
                {
                    continue;
                }
                if let Some(expected_response_id) = &rule.response_id
                    && (method.is_some() || parsed.get("id") != Some(expected_response_id))
                {
                    continue;
                }
                if let Some(needle) = &rule.contains
                    && !line.contains(needle.as_str())
                {
                    continue;
                }
                self.rule_hits[idx] += 1;
                let emissions = self.script.rules[idx].emissions.clone();
                self.enqueue_emissions(&emissions, &parsed, now);
                break;
            }
            Ok(())
        }

        fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
            let Some((deliver_at, _)) = self.queue.front() else {
                if !timeout.is_zero() {
                    thread::sleep(timeout.min(Duration::from_millis(8)));
                }
                return Ok(None);
            };
            let now = Instant::now();
            if *deliver_at <= now {
                return Ok(self.queue.pop_front().map(|(_, event)| event));
            }
            let remaining = deliver_at.saturating_duration_since(now);
            let wait = timeout.min(remaining);
            if !wait.is_zero() {
                thread::sleep(wait);
            }
            if self
                .queue
                .front()
                .is_some_and(|(due, _)| *due <= Instant::now())
            {
                Ok(self.queue.pop_front().map(|(_, event)| event))
            } else {
                Ok(None)
            }
        }

        fn shutdown(&mut self, _timeouts: &Timeouts) -> RuntimeResult<ExitOutcome> {
            self.recorder.shutdown_count.fetch_add(1, Ordering::AcqRel);
            Ok(ExitOutcome {
                code: self.script.exit_code,
                signal: self.script.exit_signal,
                requested: false,
                group_reaped: self.script.group_reaped,
            })
        }
    }

    fn parse_emissions(
        items: &[Value],
        default_delay_ms: u64,
    ) -> Result<Vec<MockEmission>, CoreError> {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            match item {
                Value::String(raw) => out.push(MockEmission {
                    payload: MockPayload::Raw(raw.clone()),
                    delay_ms: default_delay_ms,
                }),
                Value::Object(map)
                    if map.contains_key("frame")
                        || map.contains_key("raw")
                        || map.contains_key("eof") =>
                {
                    let delay_ms = map
                        .get("delay_ms")
                        .and_then(Value::as_u64)
                        .unwrap_or(default_delay_ms);
                    if map.get("eof").and_then(Value::as_bool) == Some(true) {
                        out.push(MockEmission {
                            payload: MockPayload::Eof,
                            delay_ms,
                        });
                    } else if let Some(raw) = map.get("raw").and_then(Value::as_str) {
                        out.push(MockEmission {
                            payload: MockPayload::Raw(raw.to_string()),
                            delay_ms,
                        });
                    } else if let Some(frame) = map.get("frame") {
                        out.push(MockEmission {
                            payload: MockPayload::Json(frame.clone()),
                            delay_ms,
                        });
                    } else {
                        return Err(CoreError::failure("agent.invalid_config"));
                    }
                }
                Value::Object(_) => out.push(MockEmission {
                    payload: MockPayload::Json(item.clone()),
                    delay_ms: default_delay_ms,
                }),
                _ => return Err(CoreError::failure("agent.invalid_config")),
            }
        }
        Ok(out)
    }

    pub(super) fn parse_mock_script(script_json: &str) -> Result<MockScript, CoreError> {
        let root: Value = serde_json::from_str(script_json)?;
        let obj = root
            .as_object()
            .ok_or_else(|| CoreError::failure("agent.invalid_config"))?;

        let exit_code = match obj.get("exit_code") {
            Some(Value::Null) => None,
            Some(val) => Some(
                val.as_i64()
                    .and_then(|v| i32::try_from(v).ok())
                    .ok_or_else(|| CoreError::failure("agent.invalid_config"))?,
            ),
            None => Some(0),
        };
        let exit_signal = match obj.get("exit_signal") {
            Some(Value::Null) | None => None,
            Some(val) => Some(
                val.as_i64()
                    .and_then(|v| i32::try_from(v).ok())
                    .ok_or_else(|| CoreError::failure("agent.invalid_config"))?,
            ),
        };
        let group_reaped = obj
            .get("group_reaped")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let spawn_error = obj
            .get("spawn_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let initial_emissions = match obj.get("initial_frames") {
            Some(Value::Array(items)) => parse_emissions(items, 0)?,
            None => Vec::new(),
            _ => return Err(CoreError::failure("agent.invalid_config")),
        };

        let mut rules = Vec::new();
        if let Some(raw_rules) = obj.get("rules") {
            let array = raw_rules
                .as_array()
                .ok_or_else(|| CoreError::failure("agent.invalid_config"))?;
            for raw_rule in array {
                let map = raw_rule
                    .as_object()
                    .ok_or_else(|| CoreError::failure("agent.invalid_config"))?;
                let method = map
                    .get("method")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let response_id = map.get("response_id").cloned();
                let contains = map
                    .get("contains")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let session_index = map
                    .get("session_index")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok());
                let max_matches = if let Some(max) = map
                    .get("max_matches")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                {
                    Some(max)
                } else if map.get("once").and_then(Value::as_bool) == Some(true) {
                    Some(1)
                } else {
                    None
                };
                let default_delay_ms = map.get("delay_ms").and_then(Value::as_u64).unwrap_or(0);
                let mut emissions = Vec::new();
                if let Some(single) = map.get("reply") {
                    emissions.extend(parse_emissions(
                        std::slice::from_ref(single),
                        default_delay_ms,
                    )?);
                }
                if let Some(frames) = map.get("frames").and_then(Value::as_array) {
                    emissions.extend(parse_emissions(frames, default_delay_ms)?);
                }
                if map.get("eof").and_then(Value::as_bool) == Some(true) {
                    emissions.push(MockEmission {
                        payload: MockPayload::Eof,
                        delay_ms: default_delay_ms,
                    });
                }
                rules.push(MockRule {
                    method,
                    response_id,
                    contains,
                    session_index,
                    max_matches,
                    emissions,
                });
            }
        }

        Ok(MockScript {
            rules,
            initial_emissions,
            exit_code,
            exit_signal,
            group_reaped,
            spawn_error,
        })
    }

    pub(super) fn mock_runtime(script: MockScript, recorder: Arc<MockRecorder>) -> AgentRuntime {
        AgentRuntime::with_transport_factory(move |_config: &SessionConfig| {
            let idx = recorder.spawn_count.fetch_add(1, Ordering::AcqRel);
            if script.spawn_error {
                return Err(RuntimeError::new(ErrorCode::SpawnFailed, "mock_spawn"));
            }
            Ok(Box::new(MockTransport::new(
                idx,
                script.clone(),
                Arc::clone(&recorder),
            )) as Box<dyn Transport>)
        })
    }
}

#[derive(uniffi::Object)]
pub struct AgentOpenCancellation {
    flag: Arc<AtomicBool>,
}

#[uniffi::export]
impl AgentOpenCancellation {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            flag: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

#[derive(uniffi::Object)]
pub struct AgentRuntimeHandle {
    runtime: AgentRuntime,
    #[cfg(any(test, feature = "test-mocks"))]
    recorder: Option<Arc<mock::MockRecorder>>,
    #[cfg(any(test, feature = "test-mocks"))]
    mock_script: Option<mock::MockScript>,
}

#[uniffi::export]
impl AgentRuntimeHandle {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            runtime: AgentRuntime::new(),
            #[cfg(any(test, feature = "test-mocks"))]
            recorder: None,
            #[cfg(any(test, feature = "test-mocks"))]
            mock_script: None,
        })
    }

    pub fn start_session(
        &self,
        config: AgentSessionStartConfig,
    ) -> Result<Arc<AgentSessionHandle>, CoreError> {
        let session_config = build_session_config(config)?;
        let handle = self
            .runtime
            .start(session_config)
            .map_err(map_runtime_error)?;
        Ok(AgentSessionHandle::new(handle))
    }

    pub fn resume_session(
        &self,
        config: AgentSessionStartConfig,
        external_session_id: String,
    ) -> Result<Arc<AgentSessionHandle>, CoreError> {
        let session_config = build_session_config(config)?;
        let handle = self
            .runtime
            .resume(session_config, EngineSessionId(external_session_id))
            .map_err(map_runtime_error)?;
        Ok(AgentSessionHandle::new(handle))
    }

    pub fn start_session_cancellable(
        &self,
        config: AgentSessionStartConfig,
        cancellation: Arc<AgentOpenCancellation>,
    ) -> Result<Arc<AgentSessionHandle>, CoreError> {
        let config = build_session_config(config)?;
        self.runtime
            .start_cancellable(config, Arc::clone(&cancellation.flag))
            .map(AgentSessionHandle::new)
            .map_err(map_runtime_error)
    }

    pub fn resume_session_cancellable(
        &self,
        config: AgentSessionStartConfig,
        external_session_id: String,
        cancellation: Arc<AgentOpenCancellation>,
    ) -> Result<Arc<AgentSessionHandle>, CoreError> {
        let config = build_session_config(config)?;
        self.runtime
            .resume_cancellable(
                config,
                EngineSessionId(external_session_id),
                Arc::clone(&cancellation.flag),
            )
            .map(AgentSessionHandle::new)
            .map_err(map_runtime_error)
    }

    pub fn probe_protocol(
        &self,
        config: AgentSessionStartConfig,
        timeout_ms: Option<u32>,
        cancellation: Option<Arc<AgentOpenCancellation>>,
    ) -> Result<AgentProtocolProbeInfo, CoreError> {
        let duration = Duration::from_millis(timeout_ms.unwrap_or(8_000).clamp(500, 30_000) as u64);
        let config = build_session_config(config)?;
        #[cfg(any(test, feature = "test-mocks"))]
        let base_runtime = match (&self.mock_script, &self.recorder) {
            (Some(script), Some(recorder)) => {
                mock::mock_runtime(script.clone(), Arc::clone(recorder))
            }
            _ => AgentRuntime::new(),
        };
        #[cfg(not(any(test, feature = "test-mocks")))]
        let base_runtime = AgentRuntime::new();
        let runtime = base_runtime.with_timeouts(Timeouts {
            handshake: duration,
            ..Timeouts::default()
        });
        run_probe(runtime, config, cancellation)
    }
}

#[cfg(feature = "test-mocks")]
#[uniffi::export]
impl AgentRuntimeHandle {
    #[uniffi::constructor]
    pub fn new_mock(script_json: String) -> Result<Arc<Self>, CoreError> {
        Self::new_mock_inner(script_json)
    }

    pub fn mock_outbound_lines(&self) -> Vec<String> {
        self.recorder
            .as_ref()
            .map(|r| {
                r.outbound_lines
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone()
            })
            .unwrap_or_default()
    }

    pub fn mock_spawn_count(&self) -> u32 {
        self.recorder
            .as_ref()
            .map(|r| r.spawn_count.load(Ordering::Acquire))
            .unwrap_or(0)
    }

    pub fn mock_shutdown_count(&self) -> u32 {
        self.recorder
            .as_ref()
            .map(|r| r.shutdown_count.load(Ordering::Acquire))
            .unwrap_or(0)
    }
}

#[cfg(any(test, feature = "test-mocks"))]
impl AgentRuntimeHandle {
    fn new_mock_inner(script_json: String) -> Result<Arc<Self>, CoreError> {
        let script = mock::parse_mock_script(&script_json)?;
        let recorder = mock::MockRecorder::new();
        let runtime = mock::mock_runtime(script.clone(), Arc::clone(&recorder));
        Ok(Arc::new(Self {
            runtime,
            recorder: Some(recorder),
            mock_script: Some(script),
        }))
    }

    #[cfg(all(test, not(feature = "test-mocks")))]
    pub(crate) fn new_mock(script_json: String) -> Result<Arc<Self>, CoreError> {
        Self::new_mock_inner(script_json)
    }
}

fn run_probe(
    runtime: AgentRuntime,
    config: SessionConfig,
    cancellation: Option<Arc<AgentOpenCancellation>>,
) -> Result<AgentProtocolProbeInfo, CoreError> {
    let result = if let Some(cancellation) = cancellation {
        runtime.probe_cancellable(config, Arc::clone(&cancellation.flag))
    } else {
        runtime.probe(config)
    }
    .map_err(map_runtime_error)?;
    Ok(AgentProtocolProbeInfo {
        adapter: convert_adapter_back(result.adapter),
        server_name: result.server.name.or(result.server.title),
        server_version: result.server.version,
        capabilities: convert_capabilities(result.capabilities),
        auth_methods: result.auth_methods,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_error_key_maps_codex_network_separately_from_protocol_error() {
        let net = RuntimeError::new(ErrorCode::ProtocolError, "codex_network");
        assert_eq!(runtime_error_key(&net), "agent.network_error");

        let other = RuntimeError::new(ErrorCode::ProtocolError, "codex_notification");
        assert_eq!(runtime_error_key(&other), "agent.protocol_error");
        let auth = RuntimeError::protocol(ErrorCode::ProtocolError, "auth_required", Some(-32000));
        assert_eq!(runtime_error_key(&auth), "agent.auth_required");
    }

    #[test]
    fn preset_records_expose_all_protocol_adapters() {
        let presets = crate::protocol_agent_presets();
        assert_eq!(presets.len(), 13);
        assert_eq!(presets[2].adapter, "codex");
        assert_eq!(presets[3].binary_name, "claude-agent-acp");
    }

    #[test]
    fn mock_codex_retry_suppressed_and_network_error_maps_to_network_key() {
        let script = serde_json::json!({
            "rules": [
                {
                    "method": "initialize",
                    "reply": { "id": "$id", "result": {} }
                },
                {
                    "method": "thread/start",
                    "reply": { "id": "$id", "result": { "thread": { "id": "codex-net-1" } } }
                },
                {
                    "method": "turn/start",
                    "contains": "retry-ok",
                    "once": true,
                    "frames": [
                        { "id": "$id", "result": { "turn": { "id": "t-ok" } } },
                        {
                            "method": "error",
                            "params": {
                                "threadId": "codex-net-1",
                                "turnId": "t-ok",
                                "willRetry": true,
                                "error": {
                                    "message": "Reconnecting... 1/5",
                                    "codexErrorInfo": "responseStreamDisconnected",
                                    "additionalDetails": "Connection reset by peer"
                                }
                            }
                        },
                        {
                            "method": "item/agentMessage/delta",
                            "params": {
                                "threadId": "codex-net-1",
                                "turnId": "t-ok",
                                "itemId": "m-1",
                                "delta": "Recovered."
                            }
                        },
                        {
                            "method": "turn/completed",
                            "params": {
                                "threadId": "codex-net-1",
                                "turn": { "id": "t-ok", "status": "completed" }
                            }
                        }
                    ]
                },
                {
                    "method": "turn/start",
                    "contains": "net-fail",
                    "once": true,
                    "frames": [
                        { "id": "$id", "result": { "turn": { "id": "t-fail" } } },
                        {
                            "method": "error",
                            "params": {
                                "threadId": "codex-net-1",
                                "turnId": "t-fail",
                                "willRetry": false,
                                "error": {
                                    "message": "Stream disconnected",
                                    "codexErrorInfo": "httpConnectionFailed",
                                    "additionalDetails": "Connection reset by peer"
                                }
                            }
                        },
                        {
                            "method": "turn/completed",
                            "params": {
                                "threadId": "codex-net-1",
                                "turn": {
                                    "id": "t-fail",
                                    "status": "failed",
                                    "error": { "codexErrorInfo": "httpConnectionFailed" }
                                }
                            }
                        }
                    ]
                }
            ]
        });

        let runtime = AgentRuntimeHandle::new_mock(script.to_string()).unwrap();
        let session = runtime
            .start_session(AgentSessionStartConfig {
                adapter: AgentAdapterKind::Codex,
                command: "codex".into(),
                args: vec!["app-server".into(), "--stdio".into()],
                cwd: std::env::temp_dir().to_string_lossy().into_owned(),
                env_set: HashMap::new(),
                env_unset: vec![],
                proxy_mode: AgentProxyMode::Follow,
                proxy_url: None,
                permission_mode: AgentPermissionMode::Interactive,
                mcp: vec![],
            })
            .unwrap();

        let mut drained = Vec::new();
        for _ in 0..10 {
            let batch = session.poll_events(50, 0);
            let saw_ready = batch
                .iter()
                .any(|e| matches!(e, AgentEventInfo::Ready { .. }));
            drained.extend(batch);
            if saw_ready {
                break;
            }
        }
        assert!(
            drained
                .iter()
                .any(|e| matches!(e, AgentEventInfo::Ready { .. }))
        );

        let _ = session.submit_turn("retry-ok".into()).unwrap();
        let mut turn1_events = Vec::new();
        for _ in 0..40 {
            let batch = session.poll_events(50, 0);
            let finished = batch
                .iter()
                .any(|e| matches!(e, AgentEventInfo::TurnFinished { .. }));
            turn1_events.extend(batch);
            if finished {
                break;
            }
        }
        assert!(
            !turn1_events
                .iter()
                .any(|e| matches!(e, AgentEventInfo::Error { .. })),
            "transient willRetry:true must not emit Error: {turn1_events:?}"
        );
        assert!(turn1_events.iter().any(|e| matches!(
            e,
            AgentEventInfo::TurnFinished { status, .. } if status == "completed"
        )));

        let _ = session.submit_turn("net-fail".into()).unwrap();
        let mut turn2_events = Vec::new();
        for _ in 0..40 {
            let batch = session.poll_events(50, 0);
            let finished = batch
                .iter()
                .any(|e| matches!(e, AgentEventInfo::TurnFinished { .. }));
            turn2_events.extend(batch);
            if finished {
                break;
            }
        }
        let errors: Vec<_> = turn2_events
            .iter()
            .filter_map(|e| match e {
                AgentEventInfo::Error { code, stage, .. } => Some((code.as_str(), stage.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(errors, vec![("agent.network_error", "codex_network")]);
        session.close_session().unwrap();
    }
}
