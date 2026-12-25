use crate::{
    ApprovalDisposition, ApprovalId, ApprovalRequest, Capabilities, PermissionMode, ProxyPolicy,
    ToolUpdate, TurnId, TurnStatus, TurnUsage,
};
use std::{fmt, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiFormat {
    OpenAi,
    Anthropic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiHistoryMessage {
    User { text: String },
    Assistant { text: String },
}

#[derive(Clone)]
pub struct ApiConnectionConfig {
    pub format: ApiFormat,
    pub base_url: String,
    pub api_key: String,
    pub proxy: ProxyPolicy,
    pub timeouts: ApiTimeouts,
}

impl fmt::Debug for ApiConnectionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiConnectionConfig")
            .field("format", &self.format)
            .field("api_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct ApiSessionConfig {
    pub connection: ApiConnectionConfig,
    pub vault_root: PathBuf,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub max_steps: Option<u32>,
    pub permission_mode: PermissionMode,
    pub initial_messages: Vec<ApiHistoryMessage>,
}

impl fmt::Debug for ApiSessionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiSessionConfig")
            .field("connection", &self.connection)
            .field("permission_mode", &self.permission_mode)
            .field("max_steps", &self.max_steps)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ApiTimeouts {
    pub connect: Duration,
    pub first_byte: Duration,
    pub idle: Duration,
}

impl Default for ApiTimeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            first_byte: Duration::from_secs(60),
            idle: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApiGuideStatus {
    pub loaded: bool,
    pub truncated: bool,
    pub bytes_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiProbeResult {
    pub elapsed_ms: u64,
    pub model: String,
    pub capabilities: Capabilities,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiModelListResult {
    pub models: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ApiAgentEvent {
    Ready {
        guide: ApiGuideStatus,
        capabilities: Capabilities,
    },
    TurnStarted {
        turn: TurnId,
    },
    TextDelta {
        turn: TurnId,
        delta: String,
    },
    ThoughtDelta {
        turn: TurnId,
        delta: String,
    },
    ToolUpdated(ToolUpdate),
    ApprovalRequested(ApprovalRequest),
    ApprovalResolved {
        id: ApprovalId,
        disposition: ApprovalDisposition,
    },
    UsageUpdated {
        turn: TurnId,
        usage: TurnUsage,
    },
    TurnFinished {
        turn: TurnId,
        status: TurnStatus,
    },
    Error {
        turn: Option<TurnId>,
        error: ApiError,
    },
    Exited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiError {
    AuthRequired,
    RateLimited,
    NetworkError,
    Timeout,
    InvalidConfig,
    ToolsUnsupported,
    ProtocolError,
    TurnBusy,
    ApprovalExpired,
    Cancelled,
    Closed,
    StepLimit,
}

impl ApiError {
    pub fn key(self) -> &'static str {
        match self {
            Self::AuthRequired => "agent.auth_required",
            Self::RateLimited => "agent.rate_limited",
            Self::NetworkError => "agent.network_error",
            Self::Timeout => "agent.timeout",
            Self::InvalidConfig => "agent.invalid_config",
            Self::ToolsUnsupported => "agent.tools_unsupported",
            Self::ProtocolError => "agent.protocol_error",
            Self::TurnBusy => "agent.turn_busy",
            Self::ApprovalExpired => "agent.approval_expired",
            Self::Cancelled => "agent.cancelled",
            Self::Closed => "agent.closed",
            Self::StepLimit => "agent.step_limit",
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

impl std::error::Error for ApiError {}

pub type ApiResult<T> = Result<T, ApiError>;

pub(super) const CAPABILITIES: Capabilities = Capabilities {
    load_session: true,
    resume_session: true,
    close_session: true,
    mcp_stdio: false,
    mcp_http: false,
    mcp_sse: false,
    interactive_approval: true,
    read_only: true,
};

pub(super) fn valid_effort(effort: &str) -> bool {
    matches!(effort, "low" | "medium" | "high")
}

pub(super) fn redact(text: &str, key: &str) -> String {
    if key.is_empty() {
        text.to_owned()
    } else {
        text.replace(key, "<redacted>")
    }
}

pub(super) fn redact_value(value: &mut serde_json::Value, key: &str) {
    use serde_json::Value;
    match value {
        Value::String(text) => *text = redact(text, key),
        Value::Array(items) => items.iter_mut().for_each(|item| redact_value(item, key)),
        Value::Object(entries) => {
            *entries = std::mem::take(entries)
                .into_iter()
                .map(|(name, mut item)| {
                    redact_value(&mut item, key);
                    (redact(&name, key), item)
                })
                .collect();
        }
        _ => {}
    }
}

/// Keep a possible key prefix private until later deltas disambiguate it.
pub(super) fn redact_delta(pending: &mut String, delta: &str, key: &str, flush: bool) -> String {
    pending.push_str(delta);
    if key.is_empty() {
        return std::mem::take(pending);
    }
    let mut safe = String::new();
    while let Some(start) = pending.find(key) {
        safe.push_str(&pending[..start]);
        safe.push_str("<redacted>");
        pending.drain(..start + key.len());
    }
    if flush {
        let min_prefix = key.len().min(4);
        if let Some((start, _)) = pending.char_indices().find(|(start, _)| {
            let suffix = &pending[*start..];
            suffix.len() < key.len() && suffix.len() >= min_prefix && key.starts_with(suffix)
        }) {
            safe.push_str(&pending[..start]);
            safe.push_str("[REDACTED]");
            pending.clear();
        } else {
            safe.push_str(pending);
            pending.clear();
        }
        return safe;
    }
    let tail = pending
        .char_indices()
        .find(|(start, _)| key.starts_with(&pending[*start..]))
        .map_or(0, |(start, _)| pending.len() - start);
    safe.extend(pending.drain(..pending.len() - tail));
    safe
}
