//! Additive UniFFI types for the built-in API agent.

use crate::{
    AgentApprovalDecisionInput, AgentApprovalOptionInfo, AgentCapabilitiesInfo,
    AgentPermissionMode, AgentProxyMode, AgentUsageInfo, CoreError, EditableConfigFullInfo,
    EditableConfigInputInfo, ExternalEditorConfigInfo, StructuredAgentProfileInfo, WorkspaceCore,
    agent::{
        convert_approval_option_kind, convert_capabilities, convert_decision,
        convert_permission_mode, convert_usage,
    },
    convert_structured_profile, editable_config_full_info,
    source_nav::convert_external_editor_config,
};
use hortus_agent::{
    ApprovalDisposition, ApprovalId, ProxyEndpoint, ProxyPolicy, SessionState, TurnId, TurnInput,
    TurnStatus,
    api::{
        ApiAgentEvent, ApiAgentRuntime, ApiCancellation, ApiConnectionConfig, ApiError, ApiFormat,
        ApiGuideStatus, ApiHistoryMessage, ApiSessionConfig, ApiSessionHandle, ApiTimeouts,
    },
};
use hortus_config::{AgentProxyConfig, ApiAgentProfile, EditableConfigInput, Settings, ViewMode};
use std::{fmt, sync::Arc, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ApiProviderFormat {
    OpenAi,
    Anthropic,
}

impl ApiProviderFormat {
    fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    fn parse(value: &str) -> Result<Self, CoreError> {
        match value {
            "openai" => Ok(Self::OpenAi),
            "anthropic" => Ok(Self::Anthropic),
            _ => Err(api_error(ApiError::InvalidConfig)),
        }
    }
}

impl From<ApiProviderFormat> for ApiFormat {
    fn from(value: ApiProviderFormat) -> Self {
        match value {
            ApiProviderFormat::OpenAi => Self::OpenAi,
            ApiProviderFormat::Anthropic => Self::Anthropic,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ApiProviderPresetInfo {
    pub id: String,
    pub display_name: String,
    pub format: ApiProviderFormat,
    pub base_url: String,
    pub models: Vec<String>,
    pub is_local: bool,
}

#[uniffi::export]
pub fn api_provider_presets() -> Vec<ApiProviderPresetInfo> {
    hortus_config::api_provider_presets()
        .iter()
        .map(|preset| ApiProviderPresetInfo {
            id: preset.id.into(),
            display_name: preset.display_name.into(),
            format: ApiProviderFormat::parse(preset.format).expect("built-in provider format"),
            base_url: preset.base_url.into(),
            models: preset.models.iter().map(|model| (*model).into()).collect(),
            is_local: preset.is_local,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ApiAgentProfileInfo {
    pub id: String,
    pub name: String,
    pub format: ApiProviderFormat,
    pub base_url: String,
    pub model: String,
    pub proxy_mode: Option<AgentProxyMode>,
    pub proxy_url: Option<String>,
    pub proxy_profile: Option<String>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub max_steps: Option<u32>,
}

impl TryFrom<ApiAgentProfile> for ApiAgentProfileInfo {
    type Error = CoreError;

    fn try_from(profile: ApiAgentProfile) -> Result<Self, CoreError> {
        let (proxy_mode, proxy_url, proxy_profile) = match profile.proxy {
            Some(proxy) => {
                let mode = match proxy.mode.as_str() {
                    "follow" => AgentProxyMode::Follow,
                    "force_direct" => AgentProxyMode::ForceDirect,
                    "force_proxy" => AgentProxyMode::ForceProxy,
                    _ => return Err(api_error(ApiError::InvalidConfig)),
                };
                (Some(mode), proxy.url, proxy.profile)
            }
            None => (None, None, None),
        };
        Ok(Self {
            id: profile.id,
            name: profile.name,
            format: ApiProviderFormat::parse(&profile.format)?,
            base_url: profile.base_url,
            model: profile.model,
            proxy_mode,
            proxy_url,
            proxy_profile,
            reasoning_effort: profile.reasoning_effort,
            temperature: profile.temperature,
            max_tokens: profile.max_tokens,
            max_steps: profile.max_steps,
        })
    }
}

impl TryFrom<ApiAgentProfileInfo> for ApiAgentProfile {
    type Error = CoreError;

    fn try_from(profile: ApiAgentProfileInfo) -> Result<Self, CoreError> {
        if profile.proxy_mode.is_none()
            && (profile.proxy_url.is_some() || profile.proxy_profile.is_some())
        {
            return Err(api_error(ApiError::InvalidConfig));
        }
        Ok(Self {
            id: profile.id,
            name: profile.name,
            format: profile.format.as_str().into(),
            base_url: profile.base_url,
            model: profile.model,
            proxy: profile.proxy_mode.map(|mode| AgentProxyConfig {
                mode: match mode {
                    AgentProxyMode::Follow => "follow",
                    AgentProxyMode::ForceDirect => "force_direct",
                    AgentProxyMode::ForceProxy => "force_proxy",
                }
                .into(),
                url: profile.proxy_url,
                profile: profile.proxy_profile,
            }),
            reasoning_effort: profile.reasoning_effort,
            temperature: profile.temperature,
            max_tokens: profile.max_tokens,
            max_steps: profile.max_steps,
        })
    }
}

#[uniffi::export]
impl WorkspaceCore {
    pub fn api_agent_profiles(&self) -> Result<Vec<ApiAgentProfileInfo>, CoreError> {
        self.store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .api_agent_profiles()?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    pub fn save_editable_config_with_all_profiles(
        &self,
        input: EditableConfigInputInfo,
        agent_profiles: Vec<StructuredAgentProfileInfo>,
        api_profiles: Vec<ApiAgentProfileInfo>,
        agent_default_profile: Option<String>,
        external_editor: Option<ExternalEditorConfigInfo>,
        expected_digest: Option<String>,
    ) -> Result<EditableConfigFullInfo, CoreError> {
        let default_view = match input.default_view.as_str() {
            "reading" => ViewMode::Reading,
            "editing" => ViewMode::Editing,
            _ => return Err(CoreError::failure("config.default_view_invalid")),
        };
        let profiles = agent_profiles
            .into_iter()
            .map(convert_structured_profile)
            .collect::<Result<Vec<_>, _>>()?;
        let api_profiles = api_profiles
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;
        let editor = external_editor.map(convert_external_editor_config);
        let saved = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .save_config_with_all_profiles(
                &EditableConfigInput {
                    settings: Settings {
                        font_size: input.font_size,
                        default_view,
                        body_font: input.body_font,
                        code_font: input.code_font,
                        terminal_font: input.terminal_font,
                    },
                    agent_command: input.agent_command,
                    agent_args: input.agent_args,
                },
                &profiles,
                &api_profiles,
                agent_default_profile.as_deref(),
                editor.as_ref(),
                expected_digest.as_deref(),
            )?;
        Ok(editable_config_full_info(saved))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ApiHistoryMessageInfo {
    User { text: String },
    Assistant { text: String },
}

#[derive(Clone, uniffi::Record)]
pub struct ApiConnectionConfigInfo {
    pub format: ApiProviderFormat,
    pub base_url: String,
    pub api_key: String,
    pub proxy_mode: AgentProxyMode,
    pub proxy_url: Option<String>,
    pub connect_timeout_ms: Option<u32>,
    pub first_byte_timeout_ms: Option<u32>,
    pub idle_timeout_ms: Option<u32>,
}

impl fmt::Debug for ApiConnectionConfigInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiConnectionConfigInfo")
            .field("format", &self.format)
            .field("api_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl TryFrom<ApiConnectionConfigInfo> for ApiConnectionConfig {
    type Error = CoreError;

    fn try_from(config: ApiConnectionConfigInfo) -> Result<Self, CoreError> {
        let proxy = match config.proxy_mode {
            AgentProxyMode::Follow => ProxyPolicy::Follow,
            AgentProxyMode::ForceDirect => ProxyPolicy::ForceDirect,
            AgentProxyMode::ForceProxy => {
                let url = config
                    .proxy_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty() && !value.contains(['\0', '\r', '\n']))
                    .ok_or_else(|| api_error(ApiError::InvalidConfig))?;
                ProxyPolicy::ForceProxy(ProxyEndpoint::new(url))
            }
        };
        let mut timeouts = ApiTimeouts::default();
        for (duration, value) in [
            (&mut timeouts.connect, config.connect_timeout_ms),
            (&mut timeouts.first_byte, config.first_byte_timeout_ms),
            (&mut timeouts.idle, config.idle_timeout_ms),
        ] {
            if let Some(milliseconds) = value {
                if milliseconds == 0 {
                    return Err(api_error(ApiError::InvalidConfig));
                }
                *duration = Duration::from_millis(u64::from(milliseconds));
            }
        }
        Ok(Self {
            format: config.format.into(),
            base_url: config.base_url,
            api_key: config.api_key,
            proxy,
            timeouts,
        })
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ApiSessionStartConfig {
    pub connection: ApiConnectionConfigInfo,
    pub vault_root: String,
    pub temporary: Option<String>,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub max_steps: Option<u32>,
    pub permission_mode: AgentPermissionMode,
    pub initial_messages: Vec<ApiHistoryMessageInfo>,
}

impl fmt::Debug for ApiSessionStartConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiSessionStartConfig")
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ApiGuideStatusInfo {
    pub loaded: bool,
    pub truncated: bool,
    pub bytes_used: u64,
}

impl From<ApiGuideStatus> for ApiGuideStatusInfo {
    fn from(status: ApiGuideStatus) -> Self {
        Self {
            loaded: status.loaded,
            truncated: status.truncated,
            bytes_used: status.bytes_used,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ApiProbeResultInfo {
    pub elapsed_ms: u64,
    pub model: String,
    pub capabilities: AgentCapabilitiesInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ApiModelListResultInfo {
    pub models: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum ApiAgentEventInfo {
    Ready {
        guide: ApiGuideStatusInfo,
        capabilities: AgentCapabilitiesInfo,
    },
    TurnStarted {
        turn_id: u64,
    },
    TextDelta {
        turn_id: u64,
        text: String,
    },
    ThoughtDelta {
        turn_id: u64,
        text: String,
    },
    ToolUpdated {
        turn_id: u64,
        item_id: u64,
        kind: Option<String>,
        title: Option<String>,
        status: Option<String>,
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
        turn_id: u64,
        usage: AgentUsageInfo,
    },
    TurnFinished {
        turn_id: u64,
        status: String,
    },
    Error {
        turn_id: Option<u64>,
        code: String,
    },
    Exited,
}

impl From<ApiAgentEvent> for ApiAgentEventInfo {
    fn from(event: ApiAgentEvent) -> Self {
        match event {
            ApiAgentEvent::Ready {
                guide,
                capabilities,
            } => Self::Ready {
                guide: guide.into(),
                capabilities: convert_capabilities(capabilities),
            },
            ApiAgentEvent::TurnStarted { turn } => Self::TurnStarted { turn_id: turn.0 },
            ApiAgentEvent::TextDelta { turn, delta } => Self::TextDelta {
                turn_id: turn.0,
                text: delta,
            },
            ApiAgentEvent::ThoughtDelta { turn, delta } => Self::ThoughtDelta {
                turn_id: turn.0,
                text: delta,
            },
            ApiAgentEvent::ToolUpdated(update) => Self::ToolUpdated {
                turn_id: update.turn.0,
                item_id: update.item.0,
                kind: update.kind,
                title: update.title,
                status: update.status,
                content: update.content,
            },
            ApiAgentEvent::ApprovalRequested(request) => Self::ApprovalRequested {
                approval_id: request.id.0,
                turn_id: request.turn.0,
                item_id: request.item.map(|item| item.0),
                title: request.title,
                options: request
                    .options
                    .into_iter()
                    .map(|option| AgentApprovalOptionInfo {
                        kind: convert_approval_option_kind(option.kind),
                        label: option.label,
                    })
                    .collect(),
            },
            ApiAgentEvent::ApprovalResolved { id, disposition } => Self::ApprovalResolved {
                approval_id: id.0,
                disposition: match disposition {
                    ApprovalDisposition::Allowed => "allowed",
                    ApprovalDisposition::Denied => "denied",
                    ApprovalDisposition::Cancelled => "cancelled",
                    ApprovalDisposition::Expired => "expired",
                }
                .into(),
            },
            ApiAgentEvent::UsageUpdated { turn, usage } => Self::UsageUpdated {
                turn_id: turn.0,
                usage: convert_usage(usage),
            },
            ApiAgentEvent::TurnFinished { turn, status } => Self::TurnFinished {
                turn_id: turn.0,
                status: match status {
                    TurnStatus::Completed => "completed",
                    TurnStatus::Cancelled => "cancelled",
                    TurnStatus::Failed => "failed",
                }
                .into(),
            },
            ApiAgentEvent::Error { turn, error } => Self::Error {
                turn_id: turn.map(|turn| turn.0),
                code: error.key().into(),
            },
            ApiAgentEvent::Exited => Self::Exited,
        }
    }
}

fn api_error(error: ApiError) -> CoreError {
    CoreError::failure(error.key())
}

#[derive(uniffi::Object)]
pub struct ApiRequestCancellation {
    cancel: ApiCancellation,
}

#[uniffi::export]
impl ApiRequestCancellation {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancel: ApiCancellation::new(),
        })
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

#[derive(uniffi::Object)]
pub struct ApiAgentRuntimeHandle {
    runtime: ApiAgentRuntime,
}

#[uniffi::export]
impl ApiAgentRuntimeHandle {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            runtime: ApiAgentRuntime::new(),
        })
    }

    pub fn start(
        &self,
        config: ApiSessionStartConfig,
    ) -> Result<Arc<ApiAgentSessionHandle>, CoreError> {
        let handle = self
            .runtime
            .start_with_staging(
                ApiSessionConfig {
                    connection: config.connection.try_into()?,
                    vault_root: config.vault_root.into(),
                    model: config.model,
                    reasoning_effort: config.reasoning_effort,
                    temperature: config.temperature,
                    max_tokens: config.max_tokens,
                    max_steps: config.max_steps,
                    permission_mode: convert_permission_mode(config.permission_mode),
                    initial_messages: config
                        .initial_messages
                        .into_iter()
                        .map(|message| match message {
                            ApiHistoryMessageInfo::User { text } => {
                                ApiHistoryMessage::User { text }
                            }
                            ApiHistoryMessageInfo::Assistant { text } => {
                                ApiHistoryMessage::Assistant { text }
                            }
                        })
                        .collect(),
                },
                config.temporary.map(Into::into),
            )
            .map_err(api_error)?;
        Ok(Arc::new(ApiAgentSessionHandle { handle }))
    }

    pub fn probe_api(
        &self,
        config: ApiConnectionConfigInfo,
        model: String,
        cancellation: Arc<ApiRequestCancellation>,
    ) -> Result<ApiProbeResultInfo, CoreError> {
        let result = self
            .runtime
            .probe_api(config.try_into()?, model, cancellation.cancel.clone())
            .map_err(api_error)?;
        Ok(ApiProbeResultInfo {
            elapsed_ms: result.elapsed_ms,
            model: result.model,
            capabilities: convert_capabilities(result.capabilities),
        })
    }

    pub fn list_api_models(
        &self,
        config: ApiConnectionConfigInfo,
        cancellation: Arc<ApiRequestCancellation>,
    ) -> Result<ApiModelListResultInfo, CoreError> {
        let result = self
            .runtime
            .list_api_models(config.try_into()?, cancellation.cancel.clone())
            .map_err(api_error)?;
        Ok(ApiModelListResultInfo {
            models: result.models,
        })
    }
}

#[cfg(feature = "test-mocks")]
#[uniffi::export]
impl ApiAgentRuntimeHandle {
    #[uniffi::constructor]
    pub fn new_mock(script_json: String) -> Result<Arc<Self>, CoreError> {
        Self::new_mock_inner(script_json)
    }
}

#[cfg(any(test, feature = "test-mocks"))]
impl ApiAgentRuntimeHandle {
    fn new_mock_inner(script_json: String) -> Result<Arc<Self>, CoreError> {
        Ok(Arc::new(Self {
            runtime: ApiAgentRuntime::new_mock(&script_json).map_err(api_error)?,
        }))
    }

    #[cfg(all(test, not(feature = "test-mocks")))]
    pub(crate) fn new_mock(script_json: String) -> Result<Arc<Self>, CoreError> {
        Self::new_mock_inner(script_json)
    }
}

#[derive(uniffi::Object)]
pub struct ApiAgentSessionHandle {
    handle: ApiSessionHandle,
}

#[uniffi::export]
impl ApiAgentSessionHandle {
    pub fn send_turn(&self, text: String) -> Result<u64, CoreError> {
        self.handle
            .send_turn(TurnInput { text })
            .map(|turn| turn.0)
            .map_err(api_error)
    }

    pub fn resolve_approval(
        &self,
        id: u64,
        decision: AgentApprovalDecisionInput,
    ) -> Result<(), CoreError> {
        self.handle
            .resolve_approval(ApprovalId(id), convert_decision(decision))
            .map_err(api_error)
    }

    pub fn cancel_turn(&self, turn_id: u64) -> Result<(), CoreError> {
        self.handle.cancel_turn(TurnId(turn_id)).map_err(api_error)
    }

    pub fn set_permission_mode(&self, mode: AgentPermissionMode) -> Result<(), CoreError> {
        self.handle
            .set_permission_mode(convert_permission_mode(mode))
            .map_err(api_error)
    }

    pub fn set_model(&self, model: String) -> Result<(), CoreError> {
        self.handle.set_model(model).map_err(api_error)
    }

    pub fn set_reasoning_effort(&self, effort: Option<String>) -> Result<(), CoreError> {
        self.handle.set_reasoning_effort(effort).map_err(api_error)
    }

    pub fn close(&self) -> Result<(), CoreError> {
        self.handle.close().map_err(api_error)
    }

    pub fn state(&self) -> String {
        match self.handle.state() {
            SessionState::Starting => "starting",
            SessionState::Handshaking => "handshaking",
            SessionState::Opening => "opening",
            SessionState::Ready => "ready",
            SessionState::Running => "running",
            SessionState::AwaitingApproval => "awaiting_approval",
            SessionState::Cancelling => "cancelling",
            SessionState::Closing => "closing",
            SessionState::Exited => "exited",
        }
        .into()
    }

    pub fn capabilities(&self) -> AgentCapabilitiesInfo {
        convert_capabilities(self.handle.capabilities())
    }

    pub fn guide_status(&self) -> ApiGuideStatusInfo {
        self.handle.guide_status().into()
    }

    pub fn poll_event(&self, timeout_ms: u32) -> Option<ApiAgentEventInfo> {
        self.handle
            .poll_event(Duration::from_millis(u64::from(timeout_ms)))
            .map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentHistorySearchQueryInfo, ReviewCancellation};
    use hortus_config::{Directories, Store};
    use serde_json::json;
    use std::{fs, sync::Mutex};

    fn core(root: &std::path::Path) -> WorkspaceCore {
        WorkspaceCore {
            store: Mutex::new(
                Store::open(Directories {
                    config: root.join("config"),
                    cache: root.join("cache"),
                    data: root.join("data"),
                })
                .unwrap(),
            ),
        }
    }

    #[test]
    fn exports_presets_and_digest_guarded_api_profiles() {
        let root = tempfile::tempdir().unwrap();
        let core = core(root.path());
        let presets = api_provider_presets();
        assert_eq!(presets.len(), 7);
        assert_eq!(presets[2].format, ApiProviderFormat::Anthropic);
        assert_eq!(presets.iter().filter(|preset| preset.is_local).count(), 1);
        assert!(core.api_agent_profiles().unwrap().is_empty());
        let before = core.editable_config().unwrap();
        let input = || EditableConfigInputInfo {
            font_size: before.font_size,
            default_view: before.default_view.clone(),
            body_font: before.body_font.clone(),
            code_font: before.code_font.clone(),
            terminal_font: before.terminal_font.clone(),
            agent_command: None,
            agent_args: vec![],
        };
        let profile = ApiAgentProfileInfo {
            id: "example".into(),
            name: "Example".into(),
            format: ApiProviderFormat::Anthropic,
            base_url: presets[2].base_url.clone(),
            model: presets[2].models[0].clone(),
            proxy_mode: Some(AgentProxyMode::ForceProxy),
            proxy_url: Some("socks5h://127.0.0.1:1080".into()),
            proxy_profile: None,
            reasoning_effort: None,
            temperature: Some(0.7),
            max_tokens: Some(1024),
            max_steps: Some(12),
        };
        let saved = core
            .save_editable_config_with_all_profiles(
                input(),
                vec![],
                vec![profile.clone()],
                Some("example".into()),
                None,
                Some(before.digest.clone()),
            )
            .unwrap();
        assert_eq!(saved.agent_default_profile.as_deref(), Some("example"));
        assert_eq!(
            core.api_agent_profiles().unwrap(),
            std::slice::from_ref(&profile)
        );
        let error = core
            .save_editable_config_with_all_profiles(
                input(),
                vec![],
                vec![profile],
                None,
                None,
                Some(before.digest),
            )
            .unwrap_err();
        assert_eq!(error.to_string(), "config.externally_modified");
    }

    #[test]
    fn mock_runtime_exports_session_and_probe_events_with_stable_errors() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("AGENTS.md"), "Guide").unwrap();
        let body = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"model":"confirmed","choices":[{"delta":{"content":"你好🌿"},"finish_reason":"stop"}]})
        );
        let script = json!([
            {"body":body,"chunk_bytes":1,"expect_path":"/v1/chat/completions"},
            {"body":body,"chunk_bytes":1},
            {"body":"{\"data\":[{\"id\":\"alpha\"},{\"id\":\"alpha\"}]}","expect_path":"/v1/models"},
            {"status":401,"body":"test-key"},
        ]);
        let runtime = ApiAgentRuntimeHandle::new_mock(script.to_string()).unwrap();
        let connection = ApiConnectionConfigInfo {
            format: ApiProviderFormat::OpenAi,
            base_url: "https://offline.invalid/v1".into(),
            api_key: "test-key".into(),
            proxy_mode: AgentProxyMode::ForceDirect,
            proxy_url: None,
            connect_timeout_ms: None,
            first_byte_timeout_ms: None,
            idle_timeout_ms: None,
        };
        assert!(!format!("{connection:?}").contains("test-key"));
        let probe = runtime
            .probe_api(
                connection.clone(),
                "example".into(),
                ApiRequestCancellation::new(),
            )
            .unwrap();
        assert_eq!(probe.model, "confirmed");
        let session = runtime
            .start(ApiSessionStartConfig {
                connection: connection.clone(),
                vault_root: root.path().to_string_lossy().into_owned(),
                temporary: None,
                model: "example".into(),
                reasoning_effort: None,
                temperature: None,
                max_tokens: None,
                max_steps: None,
                permission_mode: AgentPermissionMode::ReadOnly,
                initial_messages: vec![],
            })
            .unwrap();
        assert_eq!(session.state(), "ready");
        assert!(matches!(
            session.poll_event(1000),
            Some(ApiAgentEventInfo::Ready {
                guide: ApiGuideStatusInfo {
                    loaded: true,
                    truncated: false,
                    bytes_used: 5
                },
                ..
            })
        ));
        let turn_id = session.send_turn("test".into()).unwrap();
        assert_eq!(
            session.poll_event(1000),
            Some(ApiAgentEventInfo::TurnStarted { turn_id })
        );
        assert_eq!(
            session.poll_event(1000),
            Some(ApiAgentEventInfo::TextDelta {
                turn_id,
                text: "你好🌿".into()
            })
        );
        assert_eq!(
            session.poll_event(1000),
            Some(ApiAgentEventInfo::TurnFinished {
                turn_id,
                status: "completed".into()
            })
        );
        session.close().unwrap();
        assert_eq!(session.poll_event(1000), Some(ApiAgentEventInfo::Exited));
        assert_eq!(
            runtime
                .list_api_models(connection.clone(), ApiRequestCancellation::new())
                .unwrap()
                .models,
            ["alpha"]
        );
        assert_eq!(
            runtime
                .list_api_models(connection, ApiRequestCancellation::new())
                .unwrap_err()
                .to_string(),
            "agent.auth_required"
        );
    }

    #[test]
    fn persisted_api_adapter_ids_round_trip_and_filter_in_existing_history() {
        let root = tempfile::tempdir().unwrap();
        let workspace = core(root.path());
        let vault = root.path().join("vault");
        fs::create_dir(&vault).unwrap();
        fs::write(vault.join("note.md"), "# Test\n").unwrap();
        let vault = vault.to_string_lossy().into_owned();
        let records: Vec<_> = ["openai", "anthropic"]
            .into_iter()
            .map(|adapter| {
                let record = workspace.begin_agent_session(vault.clone()).unwrap();
                workspace
                    .bind_agent_session_meta(
                        record.id.clone(),
                        adapter.into(),
                        format!("{adapter}-fixture"),
                        Some("example".into()),
                        Some("API history".into()),
                    )
                    .unwrap();
                workspace
                    .mark_agent_session(record.id.clone(), "running".into(), None)
                    .unwrap();
                workspace
                    .mark_agent_session(record.id.clone(), "exited".into(), Some(0))
                    .unwrap();
                (adapter, record.id)
            })
            .collect();
        let reopened = core(root.path());
        let all = reopened
            .list_agent_sessions_full(Some(vault.clone()))
            .unwrap();
        assert_eq!(all.len(), 2);
        for (adapter, id) in records {
            assert!(
                all.iter()
                    .any(|record| record.id == id && record.adapter.as_deref() == Some(adapter))
            );
            let hits = reopened
                .search_agent_history(
                    AgentHistorySearchQueryInfo {
                        vault: Some(vault.clone()),
                        query: "api history".into(),
                        adapter: Some(adapter.to_ascii_uppercase()),
                        states: vec!["exited".into()],
                        only_recoverable: false,
                        limit: Some(10),
                    },
                    ReviewCancellation::new(),
                )
                .unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].detail.base.id, id);
        }
    }
}
