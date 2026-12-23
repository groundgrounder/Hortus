// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 内置 API Agent 会话桥接层：统一 `PanelProfile`、模型目录解析与归一化、
//! 四档思考强度选项、同文件系统安全暂存目录、多轮历史提取以及 `ApiAgentEventInfo` 映射。

use crate::agent::protocol_bridge::{current_process_proxy_env, parse_profile_adapter};
use crate::agent::transcript::{PersistedTranscript, TranscriptEntry};
use crate::i18n::{Key, tr};
use crate::services::api_secret_store::ApiSecretStore;
use crate::settings::agent_profile_form::{
    api_provider_for_url, is_local_api_base_url, normalize_base_url_for_match,
    resolve_api_proxy_for_request, validate_api_base_url,
};
use hortus_agent::{
    Adapter, AgentEvent, ApprovalDisposition, ApprovalId, ApprovalOption, ApprovalOptionKind,
    ApprovalRequest, Capabilities, EngineSessionId, ExitOutcome, ItemId, ModelId, ModelOption,
    ModelProvenance, PermissionMode, ReportedCost, SessionControls, SessionIdentity,
    ThoughtLevelOption, ToolUpdate, TurnId, TurnStatus, TurnUsage, UsageScope,
};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_ffi::{
    AgentApprovalOptionInfo, AgentApprovalOptionKind, AgentCapabilitiesInfo, AgentPermissionMode,
    AgentUsageInfo, ApiAgentEventInfo, ApiConnectionConfigInfo, ApiHistoryMessageInfo,
    ApiProviderFormat,
};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// 对话面板统一配置档抽象（CLI 协议与内置 API 双池）。
#[derive(Clone, Debug, PartialEq)]
pub enum PanelProfile {
    Cli(AgentProfile),
    Api(ApiAgentProfile),
}

impl PanelProfile {
    pub fn id(&self) -> &str {
        match self {
            Self::Cli(p) => p.id.as_str(),
            Self::Api(p) => p.id.as_str(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Cli(p) => p.name.as_str(),
            Self::Api(p) => p.name.as_str(),
        }
    }

    pub fn display_name(&self) -> String {
        let trimmed = self.name().trim();
        if trimmed.is_empty() {
            self.id().to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn adapter_str(&self) -> Option<&'static str> {
        match self {
            Self::Cli(p) => match parse_profile_adapter(p.adapter.as_deref()) {
                Some(Adapter::Acp) => Some("acp"),
                Some(Adapter::Codex) => Some("codex"),
                None => None,
            },
            Self::Api(p) => Some(api_adapter_str(&p.format)),
        }
    }

    pub fn is_api(&self) -> bool {
        matches!(self, Self::Api(_))
    }

    pub fn as_cli(&self) -> Option<&AgentProfile> {
        match self {
            Self::Cli(p) => Some(p),
            Self::Api(_) => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_api(&self) -> Option<&ApiAgentProfile> {
        match self {
            Self::Cli(_) => None,
            Self::Api(p) => Some(p),
        }
    }
}

pub fn api_adapter_str(format: &str) -> &'static str {
    if format.trim().eq_ignore_ascii_case("anthropic") {
        "anthropic"
    } else {
        "openai"
    }
}

pub fn api_provider_format(format: &str) -> ApiProviderFormat {
    if format.trim().eq_ignore_ascii_case("anthropic") {
        ApiProviderFormat::Anthropic
    } else {
        ApiProviderFormat::OpenAi
    }
}

pub fn normalize_panel_adapter(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("acp") => Some("acp"),
        Some("codex") => Some("codex"),
        Some("openai") => Some("openai"),
        Some("anthropic") => Some("anthropic"),
        _ => None,
    }
}

#[allow(dead_code)]
pub fn is_api_adapter(raw: Option<&str>) -> bool {
    matches!(normalize_panel_adapter(raw), Some("openai" | "anthropic"))
}

/// 比较同 ID API 配置档的连接字段变化，返回 `(any_conn_changed, endpoint_changed)`。
pub fn api_connection_changed(prev: &ApiAgentProfile, next: &ApiAgentProfile) -> (bool, bool) {
    let endpoint_changed = api_adapter_str(&prev.format) != api_adapter_str(&next.format)
        || normalize_base_url_for_match(&prev.base_url)
            != normalize_base_url_for_match(&next.base_url);
    let norm_proxy = |p: &ApiAgentProfile| -> (String, Option<String>) {
        match p.proxy.as_ref() {
            Some(cfg) => (
                cfg.mode.trim().to_ascii_lowercase(),
                cfg.url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            ),
            None => (String::new(), None),
        }
    };
    let proxy_changed = norm_proxy(prev) != norm_proxy(next);
    (endpoint_changed || proxy_changed, endpoint_changed)
}

/// 顺序去重并修剪模型 ID 列表。
pub fn normalized_models(models: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in models {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// 计算空闲态与会话态展示的 API 模型列表（缓存优先，否则回退匹配预设，并合并已选与配置档默认模型）。
pub fn resolved_api_model_ids(
    profile: &ApiAgentProfile,
    cached_models: Option<&[String]>,
    selected_model: Option<&str>,
) -> Vec<String> {
    let cached = cached_models.map(normalized_models).unwrap_or_default();
    let mut candidates = if cached.is_empty() {
        api_provider_for_url(&profile.base_url)
            .map(|preset| {
                let list: Vec<String> = preset.models.iter().map(|s| (*s).to_string()).collect();
                normalized_models(&list)
            })
            .unwrap_or_default()
    } else {
        cached
    };
    if let Some(selected) = selected_model.map(str::trim).filter(|s| !s.is_empty())
        && !candidates.iter().any(|m| m == selected)
    {
        candidates.push(selected.to_string());
    }
    let profile_model = profile.model.trim();
    if !profile_model.is_empty() && !candidates.iter().any(|m| m == profile_model) {
        candidates.push(profile_model.to_string());
    }
    candidates
}

pub fn api_thought_levels() -> Vec<ThoughtLevelOption> {
    [
        ("default", Key::SettingsApiEffortDefault),
        ("low", Key::SettingsApiEffortLow),
        ("medium", Key::SettingsApiEffortMedium),
        ("high", Key::SettingsApiEffortHigh),
    ]
    .into_iter()
    .map(|(id, key)| ThoughtLevelOption {
        id: id.to_string(),
        name: tr(key).to_string(),
        description: None,
    })
    .collect()
}

pub fn normalize_effort_level_id(raw: Option<&str>) -> String {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("low") => "low".to_string(),
        Some("medium") => "medium".to_string(),
        Some("high") => "high".to_string(),
        _ => "default".to_string(),
    }
}

pub fn effort_param_from_level_id(level_id: &str) -> Option<String> {
    match level_id.trim().to_ascii_lowercase().as_str() {
        "low" => Some("low".to_string()),
        "medium" => Some("medium".to_string()),
        "high" => Some("high".to_string()),
        _ => None,
    }
}

pub fn build_api_model_options(
    available_models: &[String],
    current_model: &str,
    thought_levels: &[ThoughtLevelOption],
) -> Vec<ModelOption> {
    let mut models = normalized_models(available_models);
    let trimmed_current = current_model.trim();
    if !trimmed_current.is_empty() && !models.iter().any(|m| m == trimmed_current) {
        models.push(trimmed_current.to_string());
    }
    models
        .into_iter()
        .map(|model| ModelOption {
            id: model.clone(),
            name: model,
            description: None,
            thought_levels: thought_levels.to_vec(),
            default_thought_level_id: None,
        })
        .collect()
}

pub fn build_api_session_controls(
    profile: &ApiAgentProfile,
    cached_models: Option<&[String]>,
    selected_model: Option<&str>,
    selected_effort: Option<&str>,
) -> SessionControls {
    let thought_levels = api_thought_levels();
    let model_ids = resolved_api_model_ids(profile, cached_models, selected_model);
    let current_model = selected_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let m = profile.model.trim();
            (!m.is_empty()).then_some(m)
        })
        .or_else(|| model_ids.first().map(String::as_str))
        .unwrap_or_default()
        .to_string();
    let models = build_api_model_options(&model_ids, &current_model, &thought_levels);
    let current_effort =
        normalize_effort_level_id(selected_effort.or(profile.reasoning_effort.as_deref()));
    SessionControls {
        models,
        thought_levels,
        current_model_id: (!current_model.is_empty()).then_some(current_model),
        current_thought_level_id: Some(current_effort),
        model_config_id: None,
        thought_level_config_id: None,
    }
}

/// 读取 API 配置档密钥；非本地地址空密钥直接返回本地化错误键，本地地址允许空密钥。
pub fn resolve_api_key_for_request(
    profile: &ApiAgentProfile,
    secrets: &dyn ApiSecretStore,
) -> Result<String, Key> {
    match secrets.read_key(&profile.id) {
        Err(_) => Err(Key::SettingsApiKeyReadFailed),
        Ok(Some(key)) if !key.trim().is_empty() => Ok(key.trim().to_string()),
        Ok(_) if is_local_api_base_url(&profile.base_url) => Ok(String::new()),
        Ok(_) => Err(Key::AgentApiErrKeyMissing),
    }
}

pub fn build_api_connection_config(
    profile: &ApiAgentProfile,
    api_key: String,
    login_proxy_env: &BTreeMap<String, String>,
) -> Result<ApiConnectionConfigInfo, Key> {
    let base_url =
        validate_api_base_url(&profile.base_url).map_err(|()| Key::SettingsApiValidationBaseUrl)?;
    let process_env = current_process_proxy_env();
    let (proxy_mode, proxy_url) = resolve_api_proxy_for_request(
        profile.proxy.as_ref(),
        &base_url,
        &process_env,
        login_proxy_env,
    )?;
    Ok(ApiConnectionConfigInfo {
        format: api_provider_format(&profile.format),
        base_url,
        api_key,
        proxy_mode,
        proxy_url,
        connect_timeout_ms: None,
        first_byte_timeout_ms: None,
        idle_timeout_ms: None,
    })
}

pub fn to_ffi_permission_mode(mode: PermissionMode) -> AgentPermissionMode {
    match mode {
        PermissionMode::Interactive => AgentPermissionMode::Interactive,
        PermissionMode::AutoApprove => AgentPermissionMode::AutoApprove,
        PermissionMode::ReadOnly => AgentPermissionMode::ReadOnly,
    }
}

pub fn is_retryable_api_error_code(code: &str) -> bool {
    matches!(
        code.trim(),
        "agent.rate_limited" | "agent.network_error" | "agent.timeout" | "agent.protocol_error"
    )
}

/// 从持久化对话记录提取多轮 API 历史消息，合并相邻 `Assistant` 段落。
pub fn extract_initial_messages(transcript: &PersistedTranscript) -> Vec<ApiHistoryMessageInfo> {
    let mut messages = Vec::new();
    for entry in &transcript.items {
        match entry {
            TranscriptEntry::User { text, .. } if !text.trim().is_empty() => {
                messages.push(ApiHistoryMessageInfo::User { text: text.clone() });
            }
            TranscriptEntry::Assistant { text, .. } if !text.trim().is_empty() => {
                if let Some(ApiHistoryMessageInfo::Assistant { text: previous }) =
                    messages.last_mut()
                {
                    previous.push('\n');
                    previous.push_str(text);
                } else {
                    messages.push(ApiHistoryMessageInfo::Assistant { text: text.clone() });
                }
            }
            _ => {}
        }
    }
    messages
}

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static STAGING_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// 同文件系统、库外、私有 `0700` 暂存目录，随会话生命周期确定性清理。
pub struct ApiStagingDir {
    path: PathBuf,
}

impl ApiStagingDir {
    pub fn new(vault_root: &Path, data_dir: Option<&Path>) -> io::Result<Self> {
        let canonical_root = fs::canonicalize(vault_root)?;
        let root_dev = fs::metadata(&canonical_root)?.dev();

        let mut candidates: Vec<(PathBuf, bool)> = Vec::with_capacity(3);
        if let Some(dir) = data_dir {
            candidates.push((dir.join("staging"), true));
        }
        candidates.push((std::env::temp_dir(), false));
        if let Some(parent) = canonical_root.parent() {
            candidates.push((parent.to_path_buf(), false));
        }

        for (candidate, may_create) in candidates {
            if let Some(path) =
                try_create_staging_in(&candidate, &canonical_root, root_dev, may_create)
            {
                return Ok(Self { path });
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "agent.invalid_config",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ApiStagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn try_create_staging_in(
    parent: &Path,
    canonical_root: &Path,
    root_dev: u64,
    may_create: bool,
) -> Option<PathBuf> {
    if may_create && !parent.exists() {
        let ancestor = parent.parent()?;
        let ancestor_canon = fs::canonicalize(ancestor).ok()?;
        if ancestor_canon.starts_with(canonical_root) {
            return None;
        }
        if fs::metadata(&ancestor_canon).ok()?.dev() != root_dev {
            return None;
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .ok()?;
    }
    let parent_canon = fs::canonicalize(parent).ok()?;
    if parent_canon.starts_with(canonical_root) {
        return None;
    }
    if fs::metadata(&parent_canon).ok()?.dev() != root_dev {
        return None;
    }
    let pid = std::process::id();
    for _ in 0..32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = STAGING_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent_canon.join(format!(".hortus-api-staging-{pid}-{nanos}-{seq}"));
        match fs::DirBuilder::new().mode(0o700).create(&candidate) {
            Ok(()) => {
                let _ = fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700));
                let Ok(created_canon) = fs::canonicalize(&candidate) else {
                    let _ = fs::remove_dir_all(&candidate);
                    return None;
                };
                let Ok(created_meta) = fs::metadata(&created_canon) else {
                    let _ = fs::remove_dir_all(&candidate);
                    return None;
                };
                if created_canon.starts_with(canonical_root) || created_meta.dev() != root_dev {
                    let _ = fs::remove_dir_all(&candidate);
                    return None;
                }
                return Some(created_canon);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// 映射 `ApiAgentEventInfo` 到现有 `AgentEvent` 流水线（`Error` 单独走本地化通道）。
pub enum MappedApiEvent {
    Agent(AgentEvent),
    Error { code: String },
}

pub fn map_api_event(
    event: ApiAgentEventInfo,
    local_session_id: &str,
    current_model: Option<&str>,
) -> MappedApiEvent {
    match event {
        ApiAgentEventInfo::Ready { capabilities, .. } => MappedApiEvent::Agent(AgentEvent::Ready {
            identity: SessionIdentity {
                // `AgentPanel` tracks real adapter string ("openai"/"anthropic") separately;
                // this placeholder only satisfies `SessionIdentity`.
                adapter: Adapter::Acp,
                engine_session_id: EngineSessionId(local_session_id.to_string()),
                model: ModelProvenance {
                    session_confirmed: current_model
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| ModelId(s.to_string())),
                    turn_confirmed: None,
                },
            },
            capabilities: map_capabilities(capabilities),
        }),
        ApiAgentEventInfo::TurnStarted { turn_id } => {
            MappedApiEvent::Agent(AgentEvent::TurnStarted {
                turn: TurnId(turn_id),
            })
        }
        ApiAgentEventInfo::TextDelta { turn_id, text } => {
            MappedApiEvent::Agent(AgentEvent::TextDelta {
                turn: TurnId(turn_id),
                item: ItemId(0),
                text,
            })
        }
        ApiAgentEventInfo::ThoughtDelta { turn_id, text } => {
            MappedApiEvent::Agent(AgentEvent::ThoughtDelta {
                turn: TurnId(turn_id),
                item: ItemId(0),
                text,
            })
        }
        ApiAgentEventInfo::ToolUpdated {
            turn_id,
            item_id,
            kind,
            title,
            status,
            content,
        } => MappedApiEvent::Agent(AgentEvent::ToolUpdated(ToolUpdate {
            turn: TurnId(turn_id),
            item: ItemId(item_id),
            kind,
            title,
            status,
            structured_content: Vec::new(),
            content,
        })),
        ApiAgentEventInfo::ApprovalRequested {
            approval_id,
            turn_id,
            item_id,
            title,
            options,
        } => MappedApiEvent::Agent(AgentEvent::ApprovalRequested(ApprovalRequest {
            id: ApprovalId(approval_id),
            turn: TurnId(turn_id),
            item: item_id.map(ItemId),
            title,
            options: options.into_iter().map(map_approval_option).collect(),
        })),
        ApiAgentEventInfo::ApprovalResolved {
            approval_id,
            disposition,
        } => MappedApiEvent::Agent(AgentEvent::ApprovalResolved {
            id: ApprovalId(approval_id),
            disposition: parse_approval_disposition(&disposition),
        }),
        ApiAgentEventInfo::UsageUpdated { turn_id, usage } => {
            MappedApiEvent::Agent(AgentEvent::UsageUpdated {
                turn: Some(TurnId(turn_id)),
                usage: map_usage(usage),
            })
        }
        ApiAgentEventInfo::TurnFinished { turn_id, status } => {
            MappedApiEvent::Agent(AgentEvent::TurnFinished {
                turn: TurnId(turn_id),
                status: parse_turn_status(&status),
                usage: None,
                resolved_model: None,
            })
        }
        ApiAgentEventInfo::Error { code, .. } => MappedApiEvent::Error { code },
        ApiAgentEventInfo::Exited => MappedApiEvent::Agent(AgentEvent::Exited(ExitOutcome {
            code: None,
            signal: None,
            requested: false,
            group_reaped: true,
        })),
    }
}

fn map_capabilities(info: AgentCapabilitiesInfo) -> Capabilities {
    Capabilities {
        load_session: info.load_session,
        resume_session: info.resume_session,
        close_session: info.close_session,
        mcp_stdio: info.mcp_stdio,
        mcp_http: info.mcp_http,
        mcp_sse: info.mcp_sse,
        interactive_approval: info.interactive_approval,
        read_only: info.read_only,
    }
}

fn map_approval_option(option: AgentApprovalOptionInfo) -> ApprovalOption {
    ApprovalOption {
        kind: match option.kind {
            AgentApprovalOptionKind::AllowOnce => ApprovalOptionKind::AllowOnce,
            AgentApprovalOptionKind::AllowAlways => ApprovalOptionKind::AllowAlways,
            AgentApprovalOptionKind::RejectOnce => ApprovalOptionKind::RejectOnce,
            AgentApprovalOptionKind::RejectAlways => ApprovalOptionKind::RejectAlways,
        },
        label: option.label,
    }
}

fn parse_approval_disposition(raw: &str) -> ApprovalDisposition {
    match raw.trim().to_ascii_lowercase().as_str() {
        "allowed" => ApprovalDisposition::Allowed,
        "denied" => ApprovalDisposition::Denied,
        "expired" => ApprovalDisposition::Expired,
        _ => ApprovalDisposition::Cancelled,
    }
}

fn parse_turn_status(raw: &str) -> TurnStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" => TurnStatus::Completed,
        "cancelled" => TurnStatus::Cancelled,
        _ => TurnStatus::Failed,
    }
}

fn map_usage(info: AgentUsageInfo) -> TurnUsage {
    let scope = match info.scope.trim().to_ascii_lowercase().as_str() {
        "turn" => UsageScope::Turn,
        "session" => UsageScope::Session,
        _ => UsageScope::Unspecified,
    };
    let cost = info
        .cost_amount
        .zip(info.cost_currency)
        .map(|(amount, currency)| ReportedCost {
            amount,
            currency,
            scope,
        });
    TurnUsage {
        input: info.input,
        output: info.output,
        cache_read: info.cache_read,
        cache_write: info.cache_write,
        reasoning: info.reasoning,
        total: info.total,
        cost,
        scope,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::transcript::{TRANSCRIPT_VERSION, TranscriptTraceStep};
    use crate::services::InMemoryApiSecretStore;
    use crate::settings::agent_profile_form::localize_api_error_key;
    use hortus_config::AgentProxyConfig;

    fn sample_api_profile(base_url: &str, model: &str) -> ApiAgentProfile {
        ApiAgentProfile {
            id: "api-1".into(),
            name: "DeepSeek".into(),
            format: "openai".into(),
            base_url: base_url.into(),
            model: model.into(),
            proxy: None,
            reasoning_effort: None,
            temperature: None,
            max_tokens: None,
            max_steps: Some(16),
        }
    }

    #[test]
    fn resolved_models_prefers_cache_then_preset_and_merges_selected_and_profile_model() {
        let profile = sample_api_profile("https://api.deepseek.com/v1", "deepseek-chat");
        let preset_ids = resolved_api_model_ids(&profile, None, Some("custom-pick"));
        assert!(preset_ids.contains(&"deepseek-chat".to_string()));
        assert!(preset_ids.contains(&"custom-pick".to_string()));

        let cached = vec![
            "  alpha  ".to_string(),
            "".to_string(),
            "beta".to_string(),
            "alpha".to_string(),
        ];
        let merged = resolved_api_model_ids(&profile, Some(&cached), Some("gamma"));
        assert_eq!(merged, vec!["alpha", "beta", "gamma", "deepseek-chat"]);
    }

    #[test]
    fn staging_dir_stays_outside_vault_same_filesystem_and_cleans_on_drop() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let data = root.path().join("data");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&data).unwrap();

        let staging = ApiStagingDir::new(&vault, Some(&data)).unwrap();
        let path = staging.path().to_path_buf();
        let vault_canon = fs::canonicalize(&vault).unwrap();
        let staging_canon = fs::canonicalize(&path).unwrap();
        assert!(!staging_canon.starts_with(&vault_canon));
        assert_eq!(
            fs::metadata(&staging_canon).unwrap().dev(),
            fs::metadata(&vault_canon).unwrap().dev()
        );
        assert_eq!(
            fs::metadata(&staging_canon).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(staging);
        assert!(!path.exists());
    }

    #[test]
    fn extract_initial_messages_merges_consecutive_assistant_segments() {
        let transcript = PersistedTranscript {
            version: TRANSCRIPT_VERSION,
            truncated: false,
            items: vec![
                TranscriptEntry::User {
                    text: "Hello".into(),
                    context_badges: vec![],
                },
                TranscriptEntry::TraceGroup {
                    steps: vec![TranscriptTraceStep::Thought {
                        text: "thinking".into(),
                    }],
                },
                TranscriptEntry::Assistant {
                    text: "Part 1".into(),
                    meta: String::new(),
                },
                TranscriptEntry::Approval {
                    title: "Write note".into(),
                    disposition: "allowed".into(),
                },
                TranscriptEntry::Assistant {
                    text: "Part 2".into(),
                    meta: String::new(),
                },
                TranscriptEntry::Assistant {
                    text: "   ".into(),
                    meta: "done".into(),
                },
                TranscriptEntry::User {
                    text: "Next".into(),
                    context_badges: vec![],
                },
            ],
        };
        let msgs = extract_initial_messages(&transcript);
        assert_eq!(
            msgs,
            vec![
                ApiHistoryMessageInfo::User {
                    text: "Hello".into()
                },
                ApiHistoryMessageInfo::Assistant {
                    text: "Part 1\nPart 2".into()
                },
                ApiHistoryMessageInfo::User {
                    text: "Next".into()
                },
            ]
        );
    }

    #[test]
    fn missing_key_blocks_remote_allows_local_and_reports_read_errors() {
        let store = InMemoryApiSecretStore::new();
        let remote = sample_api_profile("https://api.deepseek.com/v1", "deepseek-chat");
        assert_eq!(
            resolve_api_key_for_request(&remote, &store),
            Err(Key::AgentApiErrKeyMissing)
        );
        let local = sample_api_profile("http://127.0.0.1:11434/v1", "llama3");
        assert_eq!(
            resolve_api_key_for_request(&local, &store),
            Ok(String::new())
        );
        store.set_fail_reads(true);
        assert_eq!(
            resolve_api_key_for_request(&local, &store),
            Err(Key::SettingsApiKeyReadFailed)
        );
    }

    #[test]
    fn connection_changed_detects_format_url_and_proxy_changes() {
        let base = sample_api_profile("https://api.deepseek.com/v1", "m1");
        let mut same_norm = base.clone();
        same_norm.base_url = "https://api.deepseek.com/v1/".into();
        same_norm.model = "m2".into();
        assert_eq!(api_connection_changed(&base, &same_norm), (false, false));

        let mut proxy_diff = base.clone();
        proxy_diff.proxy = Some(AgentProxyConfig {
            mode: "force_proxy".into(),
            url: Some("http://127.0.0.1:8080".into()),
            profile: None,
        });
        assert_eq!(api_connection_changed(&base, &proxy_diff), (true, false));

        let mut url_diff = base.clone();
        url_diff.base_url = "https://api.openai.com/v1".into();
        assert_eq!(api_connection_changed(&base, &url_diff), (true, true));

        let mut fmt_diff = base.clone();
        fmt_diff.format = "anthropic".into();
        assert_eq!(api_connection_changed(&base, &fmt_diff), (true, true));
    }

    #[test]
    fn all_twelve_api_error_keys_map_to_distinct_localized_keys() {
        let codes = [
            "agent.auth_required",
            "agent.rate_limited",
            "agent.network_error",
            "agent.timeout",
            "agent.invalid_config",
            "agent.tools_unsupported",
            "agent.protocol_error",
            "agent.turn_busy",
            "agent.approval_expired",
            "agent.step_limit",
            "agent.cancelled",
            "agent.closed",
        ];
        let keys: HashSet<_> = codes.iter().map(|c| localize_api_error_key(c)).collect();
        assert_eq!(keys.len(), 12);
    }

    #[test]
    fn map_api_event_covers_all_variants() {
        let ready = map_api_event(
            ApiAgentEventInfo::Ready {
                guide: hortus_ffi::ApiGuideStatusInfo {
                    loaded: true,
                    truncated: false,
                    bytes_used: 10,
                },
                capabilities: AgentCapabilitiesInfo {
                    load_session: true,
                    resume_session: true,
                    close_session: true,
                    mcp_stdio: false,
                    mcp_http: false,
                    mcp_sse: false,
                    interactive_approval: true,
                    read_only: true,
                },
            },
            "local-1",
            Some("deepseek-chat"),
        );
        assert!(matches!(
            ready,
            MappedApiEvent::Agent(AgentEvent::Ready { .. })
        ));
        assert!(matches!(
            map_api_event(
                ApiAgentEventInfo::Error {
                    turn_id: Some(1),
                    code: "agent.rate_limited".into()
                },
                "local-1",
                None
            ),
            MappedApiEvent::Error { code } if code == "agent.rate_limited"
        ));
        assert!(matches!(
            map_api_event(ApiAgentEventInfo::Exited, "local-1", None),
            MappedApiEvent::Agent(AgentEvent::Exited(_))
        ));
    }
}
