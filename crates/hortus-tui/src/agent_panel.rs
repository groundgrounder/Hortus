// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless dual-pool Agent panel state, runtime lifecycle, transcript redaction,
//! and right-rail rendering for built-in streaming API and external CLI (ACP/Codex) sessions.

use crate::i18n::{Key, Lang, format_agent_role, format_thought_header, tr};
use crate::layout::{display_width, grapheme_width};
use crate::render::{RenderOverlay, fill_band, put_str};
use crate::theme::Palette;
use hortus_agent::api::{
    ApiAgentEvent, ApiAgentRuntime, ApiCancellation, ApiConnectionConfig, ApiError, ApiFormat,
    ApiHistoryMessage, ApiSessionHandle, ApiTimeouts, list_api_models,
};
use hortus_agent::{
    Adapter, AgentEvent, AgentRuntime, ApprovalDecision, ApprovalId, HomeMode, PermissionMode,
    ProxyEndpoint, ProxyPolicy, SessionConfig, SessionControls, SessionHandle, ToolUpdate, TurnId,
    TurnStatus, build_environment,
};
use hortus_config::{API_PROVIDER_PRESETS, AgentProfile, AgentProxyConfig, ApiAgentProfile};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Instant;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EffortLevel {
    Default,
    Low,
    Medium,
    #[default]
    High,
}

impl EffortLevel {
    pub const ALL: [Self; 4] = [Self::Default, Self::Low, Self::Medium, Self::High];

    pub fn from_option(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("low") => Self::Low,
            Some("medium") => Self::Medium,
            Some("high") => Self::High,
            _ => Self::Default,
        }
    }

    pub fn as_api_str(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
        }
    }

    pub fn id_label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn label_key(self) -> Key {
        match self {
            Self::Default => Key::AgentEffortDefault,
            Self::Low => Key::AgentEffortLow,
            Self::Medium => Key::AgentEffortMedium,
            Self::High => Key::AgentEffortHigh,
        }
    }

    pub fn cycle_next(self) -> Self {
        match self {
            Self::Default => Self::Low,
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Default,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPicker {
    Model,
    Effort,
    Slash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashCmd {
    Model,
    Think,
    Mode,
    Clear,
    Settings,
}

#[derive(Clone, Copy, Debug)]
pub struct SlashCmdSpec {
    pub cmd: SlashCmd,
    pub name: &'static str,
    pub desc_key: Key,
}

pub const SLASH_COMMANDS: [SlashCmdSpec; 5] = [
    SlashCmdSpec {
        cmd: SlashCmd::Model,
        name: "/model",
        desc_key: Key::AgentSlashModelDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Think,
        name: "/think",
        desc_key: Key::AgentSlashThinkDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Mode,
        name: "/mode",
        desc_key: Key::AgentSlashModeDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Clear,
        name: "/clear",
        desc_key: Key::AgentSlashClearDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Settings,
        name: "/settings",
        desc_key: Key::AgentSlashSettingsDesc,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentModelKind {
    Local,
    Anthropic,
    OpenAi,
    Acp,
    Codex,
    Cli,
}

impl AgentModelKind {
    pub fn label_key(&self) -> Key {
        match self {
            Self::Local => Key::AgentModelKindLocal,
            Self::Anthropic => Key::AgentModelKindAnthropic,
            Self::OpenAi => Key::AgentModelKindOpenAi,
            Self::Acp => Key::AgentModelKindAcp,
            Self::Codex => Key::AgentModelKindCodex,
            Self::Cli => Key::AgentModelKindCli,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AgentModelOption {
    pub profile_id: String,
    pub profile_name: String,
    pub model_id: String,
    pub display_short: String,
    pub display_full: String,
    pub kind: AgentModelKind,
    pub is_cli: bool,
    pub supports_effort: bool,
}

#[derive(Clone, Debug)]
pub enum AgentRole {
    User,
    Assistant { model_short: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolRunStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl ToolRunStatus {
    pub fn from_wire(status: Option<&str>) -> Self {
        match status.unwrap_or("") {
            "completed" | "done" | "ok" => Self::Completed,
            "failed" | "error" | "denied" => Self::Failed,
            "in_progress" | "running" => Self::InProgress,
            _ => Self::Pending,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Pending => "○",
            Self::InProgress => "◐",
            Self::Completed => "✓",
            Self::Failed => "×",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AgentToolTrace {
    pub item_id: u64,
    pub title: String,
    pub status: ToolRunStatus,
    pub output: String,
}

#[derive(Clone, Debug)]
pub struct AgentMessage {
    pub role: AgentRole,
    pub thought: String,
    pub thought_open: bool,
    pub thought_effort: EffortLevel,
    pub thought_started: Option<Instant>,
    pub thought_elapsed_fixed: Option<f32>,
    pub text: String,
    pub traces: Vec<AgentToolTrace>,
    pub turn_id: Option<u64>,
    pub error_note: Option<String>,
    pub show_open_settings: bool,
}

impl AgentMessage {
    pub fn user(text: String) -> Self {
        Self {
            role: AgentRole::User,
            thought: String::new(),
            thought_open: false,
            thought_effort: EffortLevel::Default,
            thought_started: None,
            thought_elapsed_fixed: None,
            text,
            traces: Vec::new(),
            turn_id: None,
            error_note: None,
            show_open_settings: false,
        }
    }

    pub fn assistant(model_short: String, effort: EffortLevel, turn_id: Option<u64>) -> Self {
        Self {
            role: AgentRole::Assistant { model_short },
            thought: String::new(),
            thought_open: true,
            thought_effort: effort,
            thought_started: None,
            thought_elapsed_fixed: None,
            text: String::new(),
            traces: Vec::new(),
            turn_id,
            error_note: None,
            show_open_settings: false,
        }
    }

    pub fn notice(text: String, show_open_settings: bool) -> Self {
        Self {
            role: AgentRole::Assistant {
                model_short: String::new(),
            },
            thought: String::new(),
            thought_open: false,
            thought_effort: EffortLevel::Default,
            thought_started: None,
            thought_elapsed_fixed: None,
            text,
            traces: Vec::new(),
            turn_id: None,
            error_note: None,
            show_open_settings,
        }
    }

    pub fn thought_seconds(&self) -> f32 {
        if let Some(fixed) = self.thought_elapsed_fixed {
            return fixed;
        }
        self.thought_started
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0)
    }

    pub fn finalize_thought_timer(&mut self) {
        if self.thought_elapsed_fixed.is_none()
            && let Some(started) = self.thought_started.take()
        {
            self.thought_elapsed_fixed = Some(started.elapsed().as_secs_f32());
        }
    }
}

#[derive(Clone, Debug)]
pub struct AgentApprovalState {
    pub id: ApprovalId,
    pub title: String,
    pub selected: usize,
}

#[derive(Clone, Debug)]
pub enum ConfiguredProfile {
    Api(ApiAgentProfile),
    Cli(AgentProfile),
}

impl ConfiguredProfile {
    pub fn id(&self) -> &str {
        match self {
            Self::Api(p) => &p.id,
            Self::Cli(p) => &p.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Api(p) => &p.name,
            Self::Cli(p) => &p.name,
        }
    }

    pub fn is_cli(&self) -> bool {
        matches!(self, Self::Cli(_))
    }
}

pub trait ApiModelsFetcher: Send + Sync {
    fn fetch_models(
        &self,
        connection: ApiConnectionConfig,
        cancel: ApiCancellation,
    ) -> Result<Vec<String>, ApiError>;
}

pub struct LiveApiModelsFetcher;

impl ApiModelsFetcher for LiveApiModelsFetcher {
    fn fetch_models(
        &self,
        mut connection: ApiConnectionConfig,
        cancel: ApiCancellation,
    ) -> Result<Vec<String>, ApiError> {
        if is_local_http_endpoint(&connection.base_url) {
            connection.proxy = ProxyPolicy::ForceDirect;
        }
        list_api_models(connection, cancel).map(|res| res.models)
    }
}

pub struct ModelsRefreshOutcome {
    pub profile_id: String,
    pub result: Result<Vec<String>, ApiError>,
}

pub(crate) enum ActiveBackend {
    Api {
        profile_id: String,
        secret_key: String,
        handle: ApiSessionHandle,
    },
    Cli {
        profile_id: String,
        handle: SessionHandle,
        controls: SessionControls,
    },
}

impl ActiveBackend {
    pub(crate) fn profile_id(&self) -> &str {
        match self {
            Self::Api { profile_id, .. } | Self::Cli { profile_id, .. } => profile_id,
        }
    }

    pub(crate) fn close(self) {
        match self {
            Self::Api { handle, .. } => {
                let _ = handle.close();
            }
            Self::Cli { handle, .. } => {
                let _ = handle.close();
            }
        }
    }
}

pub struct AgentPanelState {
    pub profiles: Vec<ConfiguredProfile>,
    pub model_options: Vec<AgentModelOption>,
    pub selected_profile_id: String,
    pub selected_model_id: String,
    pub effort: EffortLevel,
    pub permission_mode: PermissionMode,
    pub messages: Vec<AgentMessage>,
    pub draft: String,
    pub picker: Option<AgentPicker>,
    pub picker_selected: usize,
    pub pending_approval: Option<AgentApprovalState>,
    pub scroll_from_bottom: usize,
    pub models_refreshed: bool,
    pub refreshing_models: bool,
    pub active_turn: Option<TurnId>,
    pub history_turn_running: bool,
    pub(crate) backend: Option<ActiveBackend>,
    pub(crate) refresh_rx: Option<Receiver<ModelsRefreshOutcome>>,
    pub(crate) cli_controls: BTreeMap<String, SessionControls>,
}

impl Default for AgentPanelState {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            model_options: Vec::new(),
            selected_profile_id: "anthropic".into(),
            selected_model_id: "claude-sonnet-4-6".into(),
            effort: EffortLevel::High,
            permission_mode: PermissionMode::Interactive,
            messages: Vec::new(),
            draft: String::new(),
            picker: None,
            picker_selected: 0,
            pending_approval: None,
            scroll_from_bottom: 0,
            models_refreshed: false,
            refreshing_models: false,
            active_turn: None,
            history_turn_running: false,
            backend: None,
            refresh_rx: None,
            cli_controls: BTreeMap::new(),
        }
    }
}

impl AgentPanelState {
    pub fn is_busy(&self) -> bool {
        self.active_turn.is_some() || self.refreshing_models
    }

    pub fn current_option(&self) -> Option<&AgentModelOption> {
        self.model_options
            .iter()
            .find(|o| {
                o.profile_id == self.selected_profile_id && o.model_id == self.selected_model_id
            })
            .or_else(|| {
                self.model_options
                    .iter()
                    .find(|o| o.profile_id == self.selected_profile_id)
            })
            .or_else(|| self.model_options.first())
    }

    pub fn current_model_short(&self) -> String {
        if let Some(opt) = self.current_option() {
            opt.display_short.clone()
        } else if !self.selected_model_id.is_empty() {
            short_model_name(&self.selected_model_id)
        } else {
            self.selected_profile_id.clone()
        }
    }

    pub fn supports_effort(&self) -> bool {
        self.current_option().is_none_or(|opt| opt.supports_effort)
    }

    pub fn active_profile(&self) -> Option<&ConfiguredProfile> {
        self.profiles
            .iter()
            .find(|p| p.id() == self.selected_profile_id)
            .or_else(|| self.profiles.first())
    }

    pub fn filtered_slash_commands(&self) -> Vec<SlashCmdSpec> {
        let trimmed = self.draft.trim().to_ascii_lowercase();
        if !trimmed.starts_with('/') || trimmed.contains(' ') {
            return SLASH_COMMANDS.to_vec();
        }
        let matches: Vec<_> = SLASH_COMMANDS
            .iter()
            .copied()
            .filter(|spec| spec.name.starts_with(&trimmed))
            .collect();
        if matches.is_empty() {
            SLASH_COMMANDS.to_vec()
        } else {
            matches
        }
    }

    pub fn build_api_history(&self) -> Vec<ApiHistoryMessage> {
        let mut out = Vec::new();
        for msg in &self.messages {
            if msg.text.trim().is_empty() || msg.show_open_settings || msg.error_note.is_some() {
                continue;
            }
            match &msg.role {
                AgentRole::User => out.push(ApiHistoryMessage::User {
                    text: msg.text.clone(),
                }),
                AgentRole::Assistant { model_short } if !model_short.is_empty() => {
                    out.push(ApiHistoryMessage::Assistant {
                        text: msg.text.clone(),
                    });
                }
                AgentRole::Assistant { .. } => {}
            }
        }
        out
    }

    pub fn toggle_latest_thought(&mut self) -> bool {
        if let Some(msg) = self
            .messages
            .iter_mut()
            .rev()
            .find(|m| !m.thought.is_empty())
        {
            msg.thought_open = !msg.thought_open;
            return true;
        }
        false
    }

    pub fn toggle_thought_at(&mut self, msg_idx: usize) -> bool {
        if let Some(msg) = self.messages.get_mut(msg_idx)
            && !msg.thought.is_empty()
        {
            msg.thought_open = !msg.thought_open;
            return true;
        }
        false
    }

    pub fn clear_conversation(&mut self) {
        if let Some(backend) = self.backend.take() {
            backend.close();
        }
        self.messages.clear();
        self.pending_approval = None;
        self.active_turn = None;
        self.scroll_from_bottom = 0;
        self.picker = None;
        self.draft.clear();
    }

    pub fn sync_slash_picker(&mut self) {
        let trimmed = self.draft.trim();
        let should_slash = trimmed.starts_with('/') && !trimmed.contains(' ');
        if should_slash && self.picker != Some(AgentPicker::Slash) {
            self.picker = Some(AgentPicker::Slash);
            self.picker_selected = 0;
        } else if !should_slash && self.picker == Some(AgentPicker::Slash) {
            self.picker = None;
            self.picker_selected = 0;
        } else if should_slash {
            let count = self.filtered_slash_commands().len();
            if self.picker_selected >= count {
                self.picker_selected = 0;
            }
        }
    }

    pub fn transcript_json(&self, secret_to_redact: &str) -> String {
        let mut items = Vec::new();
        for msg in &self.messages {
            let mut steps = Vec::new();
            if !msg.thought.is_empty() {
                steps.push(format!(
                    r#"{{"step_kind":"thought","text":{}}}"#,
                    json_string(&redact_secret(&msg.thought, secret_to_redact))
                ));
            }
            for trace in &msg.traces {
                steps.push(format!(
                    r#"{{"step_kind":"tool","title":{},"status":{},"output":{}}}"#,
                    json_string(&redact_secret(&trace.title, secret_to_redact)),
                    json_string(trace.status.as_str()),
                    json_string(&redact_secret(&trace.output, secret_to_redact))
                ));
            }
            if !steps.is_empty() {
                items.push(format!(
                    r#"{{"kind":"trace_group","steps":[{}]}}"#,
                    steps.join(",")
                ));
            }
            if !msg.text.is_empty() {
                let kind = match msg.role {
                    AgentRole::User => "user",
                    AgentRole::Assistant { .. } => "assistant",
                };
                items.push(format!(
                    r#"{{"kind":"{kind}","text":{}}}"#,
                    json_string(&redact_secret(&msg.text, secret_to_redact))
                ));
            }
        }
        format!(r#"{{"version":1,"items":[{}]}}"#, items.join(","))
    }
}

pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_owned()
    } else {
        text.replace(secret, "<redacted>")
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn is_local_http_endpoint(base_url: &str) -> bool {
    let lower = base_url.trim().to_ascii_lowercase();
    for prefix in ["http://127.0.0.1", "http://localhost", "http://[::1]"] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with(':') || rest.starts_with('/'))
        {
            return true;
        }
    }
    false
}

pub fn proxy_policy_for(base_url: Option<&str>, cfg: Option<&AgentProxyConfig>) -> ProxyPolicy {
    if base_url.is_some_and(is_local_http_endpoint) {
        return ProxyPolicy::ForceDirect;
    }
    match cfg {
        Some(proxy) => match proxy.mode.as_str() {
            "force_direct" => ProxyPolicy::ForceDirect,
            "force_proxy" => proxy
                .url
                .as_deref()
                .map(|url| ProxyPolicy::ForceProxy(ProxyEndpoint::new(url)))
                .unwrap_or(ProxyPolicy::Follow),
            _ => ProxyPolicy::Follow,
        },
        None => ProxyPolicy::Follow,
    }
}

pub fn api_format_from_str(format: &str) -> ApiFormat {
    if format.eq_ignore_ascii_case("anthropic") {
        ApiFormat::Anthropic
    } else {
        ApiFormat::OpenAi
    }
}

pub fn canonical_api_profile_name(profile_id: &str, fallback: &str) -> String {
    API_PROVIDER_PRESETS
        .iter()
        .find(|preset| preset.id == profile_id)
        .map(|preset| preset.display_name.to_owned())
        .unwrap_or_else(|| fallback.to_owned())
}

pub fn short_model_name(model_id: &str) -> String {
    let trimmed = model_id.trim();
    match trimmed {
        "claude-sonnet-4-6" => "Sonnet 4.6".into(),
        "claude-opus-4-6" => "Opus 4.6".into(),
        "claude-haiku-4-5" => "Haiku 4.5".into(),
        "gpt-5.2" => "GPT-5.2".into(),
        "gpt-5-mini" => "GPT-5 mini".into(),
        "o4-mini" => "o4-mini".into(),
        "deepseek-flash" => "DeepSeek".into(),
        "deepseek-v4-pro" => "DeepSeek Pro".into(),
        "deepseek-r1" => "DeepSeek R1".into(),
        other => other
            .rsplit_once('/')
            .map(|(_, tail)| tail.to_owned())
            .unwrap_or_else(|| other.to_owned()),
    }
}

pub fn permission_label_key(mode: PermissionMode) -> Key {
    match mode {
        PermissionMode::Interactive => Key::AgentPermAsk,
        PermissionMode::ReadOnly => Key::AgentPermReadOnly,
        PermissionMode::AutoApprove => Key::AgentPermAuto,
    }
}

pub fn cycle_permission_mode(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Interactive => PermissionMode::ReadOnly,
        PermissionMode::ReadOnly => PermissionMode::AutoApprove,
        PermissionMode::AutoApprove => PermissionMode::Interactive,
    }
}

pub fn build_api_connection(profile: &ApiAgentProfile, api_key: String) -> ApiConnectionConfig {
    ApiConnectionConfig {
        format: api_format_from_str(&profile.format),
        base_url: profile.base_url.clone(),
        api_key,
        proxy: proxy_policy_for(Some(&profile.base_url), profile.proxy.as_ref()),
        timeouts: ApiTimeouts::default(),
    }
}

pub fn build_cli_session_config(profile: &AgentProfile, cwd: PathBuf) -> SessionConfig {
    let adapter = if profile
        .adapter
        .as_deref()
        .is_some_and(|a| a.eq_ignore_ascii_case("codex"))
    {
        Adapter::Codex
    } else {
        Adapter::Acp
    };
    let proxy = proxy_policy_for(None, profile.proxy.as_ref());
    let parent_env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    let raw_overrides = profile.environment_overrides();
    let (built_env, _) = build_environment(&parent_env, &raw_overrides, &proxy, None);
    let mut env = BTreeMap::new();
    for (k, v) in &built_env {
        env.insert(k.clone(), Some(v.clone()));
    }
    for k in parent_env.keys() {
        if !built_env.contains_key(k) {
            env.insert(k.clone(), None);
        }
    }
    SessionConfig {
        adapter,
        command: PathBuf::from(&profile.command),
        args: profile.args.iter().map(OsString::from).collect(),
        cwd,
        env,
        proxy,
        home_mode: HomeMode::Native,
        permission_mode: PermissionMode::Interactive,
        mcp: Vec::new(),
    }
}

pub fn build_model_options(
    profiles: &[ConfiguredProfile],
    cached_models: &BTreeMap<String, Vec<String>>,
    cli_controls: &BTreeMap<String, SessionControls>,
) -> Vec<AgentModelOption> {
    let mut out = Vec::new();
    for profile in profiles {
        match profile {
            ConfiguredProfile::Api(api) => {
                let kind = if is_local_http_endpoint(&api.base_url) {
                    AgentModelKind::Local
                } else if api.format.eq_ignore_ascii_case("anthropic") {
                    AgentModelKind::Anthropic
                } else {
                    AgentModelKind::OpenAi
                };
                let mut seen = BTreeSet::new();
                let mut candidates = Vec::new();
                if !api.model.trim().is_empty() {
                    candidates.push(api.model.trim().to_owned());
                }
                if let Some(cached) = cached_models.get(&api.id) {
                    candidates.extend(cached.iter().cloned());
                }
                if let Some(preset) = API_PROVIDER_PRESETS.iter().find(|p| p.id == api.id) {
                    candidates.extend(preset.models.iter().map(|m| (*m).to_owned()));
                }
                for model_id in candidates {
                    if model_id.is_empty() || !seen.insert(model_id.clone()) {
                        continue;
                    }
                    let short = short_model_name(&model_id);
                    let full = if short == model_id {
                        model_id.clone()
                    } else {
                        short.clone()
                    };
                    out.push(AgentModelOption {
                        profile_id: api.id.clone(),
                        profile_name: api.name.clone(),
                        model_id,
                        display_short: short,
                        display_full: full,
                        kind: kind.clone(),
                        is_cli: false,
                        supports_effort: true,
                    });
                }
            }
            ConfiguredProfile::Cli(cli) => {
                let kind = match cli.adapter.as_deref() {
                    Some(a) if a.eq_ignore_ascii_case("codex") => AgentModelKind::Codex,
                    Some(a) if a.eq_ignore_ascii_case("acp") => AgentModelKind::Acp,
                    _ => AgentModelKind::Cli,
                };
                if let Some(ctrl) = cli_controls.get(&cli.id)
                    && !ctrl.models.is_empty()
                {
                    for model in &ctrl.models {
                        let supports_effort =
                            !model.thought_levels.is_empty() || !ctrl.thought_levels.is_empty();
                        out.push(AgentModelOption {
                            profile_id: cli.id.clone(),
                            profile_name: cli.name.clone(),
                            model_id: model.id.clone(),
                            display_short: if model.name.is_empty() {
                                short_model_name(&model.id)
                            } else {
                                model.name.clone()
                            },
                            display_full: if model.name.is_empty() {
                                model.id.clone()
                            } else {
                                model.name.clone()
                            },
                            kind: kind.clone(),
                            is_cli: true,
                            supports_effort,
                        });
                    }
                } else {
                    let supports_effort = cli_controls
                        .get(&cli.id)
                        .is_some_and(|ctrl| !ctrl.thought_levels.is_empty());
                    out.push(AgentModelOption {
                        profile_id: cli.id.clone(),
                        profile_name: cli.name.clone(),
                        model_id: String::new(),
                        display_short: cli.name.clone(),
                        display_full: cli.name.clone(),
                        kind,
                        is_cli: true,
                        supports_effort,
                    });
                }
            }
        }
    }
    out
}

pub fn merge_configured_profiles(
    saved_api: Vec<ApiAgentProfile>,
    saved_cli: Vec<AgentProfile>,
) -> Vec<ConfiguredProfile> {
    let mut profiles = Vec::new();
    let mut seen_ids = BTreeSet::new();

    for api in saved_api {
        seen_ids.insert(api.id.clone());
        profiles.push(ConfiguredProfile::Api(api));
    }
    for cli in saved_cli {
        seen_ids.insert(cli.id.clone());
        profiles.push(ConfiguredProfile::Cli(cli));
    }
    for preset_id in ["anthropic", "openai"] {
        if seen_ids.contains(preset_id) {
            continue;
        }
        if let Some(preset) = API_PROVIDER_PRESETS.iter().find(|p| p.id == preset_id) {
            profiles.push(ConfiguredProfile::Api(ApiAgentProfile {
                id: preset.id.into(),
                name: preset.display_name.into(),
                format: preset.format.into(),
                base_url: preset.base_url.into(),
                model: preset.models[0].into(),
                proxy: None,
                reasoning_effort: None,
                temperature: None,
                max_tokens: None,
                max_steps: None,
            }));
        }
    }
    profiles
}

pub fn format_tool_title(update: &ToolUpdate) -> String {
    if let Some(title) = update.title.as_deref()
        && !title.trim().is_empty()
    {
        return title.trim().to_owned();
    }
    if let Some(kind) = update.kind.as_deref()
        && !kind.trim().is_empty()
    {
        return kind.trim().to_owned();
    }
    "tool".into()
}

pub fn localized_api_error(lang: Lang, err: ApiError) -> &'static str {
    match err {
        ApiError::AuthRequired => tr(lang, Key::AgentErrAuthRequired),
        ApiError::RateLimited => tr(lang, Key::AgentErrRateLimited),
        ApiError::NetworkError => tr(lang, Key::AgentErrNetwork),
        ApiError::Timeout => tr(lang, Key::AgentErrTimeout),
        ApiError::InvalidConfig => tr(lang, Key::AgentErrInvalidConfig),
        ApiError::ToolsUnsupported => tr(lang, Key::AgentErrToolsUnsupported),
        ApiError::ProtocolError => tr(lang, Key::AgentErrProtocol),
        ApiError::TurnBusy => tr(lang, Key::AgentErrTurnBusy),
        ApiError::ApprovalExpired => tr(lang, Key::AgentErrApprovalExpired),
        ApiError::Cancelled => tr(lang, Key::AgentTurnCancelled),
        ApiError::Closed => tr(lang, Key::AgentErrClosed),
        ApiError::StepLimit => tr(lang, Key::AgentErrStepLimit),
    }
}

pub fn localized_runtime_error(lang: Lang, err: &hortus_agent::RuntimeError) -> &'static str {
    use hortus_agent::ErrorCode;
    match err.code {
        ErrorCode::UnsupportedCapability => tr(lang, Key::AgentErrUnsupported),
        ErrorCode::Timeout => tr(lang, Key::AgentErrTimeout),
        ErrorCode::TurnBusy => tr(lang, Key::AgentErrTurnBusy),
        ErrorCode::ApprovalExpired => tr(lang, Key::AgentErrApprovalExpired),
        ErrorCode::SpawnFailed => tr(lang, Key::AgentErrSpawnFailed),
        ErrorCode::InvalidConfig | ErrorCode::InvalidInput => tr(lang, Key::AgentErrInvalidConfig),
        ErrorCode::TransportClosed => tr(lang, Key::AgentErrClosed),
        _ => tr(lang, Key::AgentErrProtocol),
    }
}

pub fn apply_api_event(
    agent: &mut AgentPanelState,
    event: ApiAgentEvent,
    lang: Lang,
) -> (bool, bool) {
    // Returns (fs_may_have_changed, turn_finished)
    let mut fs_changed = false;
    let mut turn_finished = false;
    match event {
        ApiAgentEvent::Ready { .. } | ApiAgentEvent::UsageUpdated { .. } => {}
        ApiAgentEvent::TurnStarted { turn } => {
            agent.active_turn = Some(turn);
        }
        ApiAgentEvent::ThoughtDelta { turn, delta } => {
            let secret = current_secret(agent);
            let msg = ensure_assistant_message(agent, turn);
            if msg.thought_started.is_none() && msg.thought_elapsed_fixed.is_none() {
                msg.thought_started = Some(Instant::now());
            }
            msg.thought.push_str(&redact_secret(&delta, &secret));
        }
        ApiAgentEvent::TextDelta { turn, delta } => {
            let secret = current_secret(agent);
            let msg = ensure_assistant_message(agent, turn);
            msg.finalize_thought_timer();
            msg.text.push_str(&redact_secret(&delta, &secret));
        }
        ApiAgentEvent::ToolUpdated(update) => {
            let status = ToolRunStatus::from_wire(update.status.as_deref());
            let secret = current_secret(agent);
            let title = redact_secret(&format_tool_title(&update), &secret);
            let output = redact_secret(&update.content.join(" "), &secret);
            let msg = ensure_assistant_message(agent, update.turn);
            if let Some(existing) = msg.traces.iter_mut().find(|t| t.item_id == update.item.0) {
                existing.title = title;
                existing.status = status;
                existing.output = output;
            } else {
                msg.traces.push(AgentToolTrace {
                    item_id: update.item.0,
                    title,
                    status,
                    output,
                });
            }
            if matches!(status, ToolRunStatus::Completed | ToolRunStatus::Failed) {
                fs_changed = true;
            }
        }
        ApiAgentEvent::ApprovalRequested(req) => {
            let secret = current_secret(agent);
            let title = redact_secret(req.title.as_deref().unwrap_or("tool"), &secret);
            agent.pending_approval = Some(AgentApprovalState {
                id: req.id,
                title,
                selected: 0,
            });
        }
        ApiAgentEvent::ApprovalResolved { id, .. } => {
            if agent
                .pending_approval
                .as_ref()
                .is_some_and(|pending| pending.id == id)
            {
                agent.pending_approval = None;
            }
        }
        ApiAgentEvent::TurnFinished { turn, status } => {
            let msg = ensure_assistant_message(agent, turn);
            msg.finalize_thought_timer();
            if status == TurnStatus::Cancelled && msg.error_note.is_none() {
                msg.error_note = Some(tr(lang, Key::AgentTurnCancelled).to_owned());
            }
            agent.active_turn = None;
            agent.pending_approval = None;
            fs_changed = true;
            turn_finished = true;
        }
        ApiAgentEvent::Error { turn, error } => {
            let localized = localized_api_error(lang, error).to_owned();
            if let Some(turn_id) = turn {
                let msg = ensure_assistant_message(agent, turn_id);
                msg.finalize_thought_timer();
                msg.error_note = Some(localized);
            } else {
                agent.messages.push(AgentMessage::notice(localized, false));
            }
        }
        ApiAgentEvent::Exited => {
            agent.active_turn = None;
            agent.pending_approval = None;
            turn_finished = true;
        }
    }
    (fs_changed, turn_finished)
}

pub fn apply_cli_event(
    agent: &mut AgentPanelState,
    event: AgentEvent,
    lang: Lang,
) -> (bool, bool, bool) {
    // Returns (fs_may_have_changed, turn_finished, controls_updated)
    let mut fs_changed = false;
    let mut turn_finished = false;
    let mut controls_updated = false;
    match event {
        AgentEvent::Ready { .. } | AgentEvent::UsageUpdated { .. } => {}
        AgentEvent::ControlsUpdated(controls) => {
            if let Some(ActiveBackend::Cli {
                profile_id,
                controls: slot,
                ..
            }) = agent.backend.as_mut()
            {
                *slot = controls.clone();
                agent.cli_controls.insert(profile_id.clone(), controls);
                controls_updated = true;
            }
        }
        AgentEvent::TurnStarted { turn } => {
            agent.active_turn = Some(turn);
        }
        AgentEvent::ThoughtDelta { turn, text, .. } => {
            let msg = ensure_assistant_message(agent, turn);
            if msg.thought_started.is_none() && msg.thought_elapsed_fixed.is_none() {
                msg.thought_started = Some(Instant::now());
            }
            msg.thought.push_str(&text);
        }
        AgentEvent::TextDelta { turn, text, .. } => {
            let msg = ensure_assistant_message(agent, turn);
            msg.finalize_thought_timer();
            msg.text.push_str(&text);
        }
        AgentEvent::ToolUpdated(update) => {
            let status = ToolRunStatus::from_wire(update.status.as_deref());
            let title = format_tool_title(&update);
            let output = update.content.join(" ");
            let msg = ensure_assistant_message(agent, update.turn);
            if let Some(existing) = msg.traces.iter_mut().find(|t| t.item_id == update.item.0) {
                existing.title = title;
                existing.status = status;
                existing.output = output;
            } else {
                msg.traces.push(AgentToolTrace {
                    item_id: update.item.0,
                    title,
                    status,
                    output,
                });
            }
            if matches!(status, ToolRunStatus::Completed | ToolRunStatus::Failed) {
                fs_changed = true;
            }
        }
        AgentEvent::ApprovalRequested(req) => {
            agent.pending_approval = Some(AgentApprovalState {
                id: req.id,
                title: req.title.unwrap_or_else(|| "tool".into()),
                selected: 0,
            });
        }
        AgentEvent::ApprovalResolved { id, .. } => {
            if agent
                .pending_approval
                .as_ref()
                .is_some_and(|pending| pending.id == id)
            {
                agent.pending_approval = None;
            }
        }
        AgentEvent::TurnFinished { turn, status, .. } => {
            let msg = ensure_assistant_message(agent, turn);
            msg.finalize_thought_timer();
            if status == TurnStatus::Cancelled && msg.error_note.is_none() {
                msg.error_note = Some(tr(lang, Key::AgentTurnCancelled).to_owned());
            }
            agent.active_turn = None;
            agent.pending_approval = None;
            fs_changed = true;
            turn_finished = true;
        }
        AgentEvent::Error(err) => {
            let localized = localized_runtime_error(lang, &err).to_owned();
            if let Some(turn_id) = agent.active_turn {
                let msg = ensure_assistant_message(agent, turn_id);
                msg.finalize_thought_timer();
                msg.error_note = Some(localized);
            } else {
                agent.messages.push(AgentMessage::notice(localized, false));
            }
        }
        AgentEvent::Exited(_) => {
            agent.active_turn = None;
            agent.pending_approval = None;
            turn_finished = true;
        }
    }
    (fs_changed, turn_finished, controls_updated)
}

fn current_secret(agent: &AgentPanelState) -> String {
    match &agent.backend {
        Some(ActiveBackend::Api { secret_key, .. }) => secret_key.clone(),
        _ => String::new(),
    }
}

fn ensure_assistant_message(agent: &mut AgentPanelState, turn: TurnId) -> &mut AgentMessage {
    if let Some(pos) = agent
        .messages
        .iter()
        .rposition(|m| m.turn_id == Some(turn.0))
    {
        return &mut agent.messages[pos];
    }
    let model_short = agent.current_model_short();
    agent.messages.push(AgentMessage::assistant(
        model_short,
        agent.effort,
        Some(turn.0),
    ));
    agent.messages.last_mut().unwrap()
}

pub fn default_api_runtime() -> ApiAgentRuntime {
    ApiAgentRuntime::new()
}

pub fn default_cli_runtime() -> AgentRuntime {
    AgentRuntime::new()
}

// ============================================================================
// Frameless Right-Rail Rendering (zero box-drawing chars; `▏` thought guide)
// ============================================================================

#[derive(Clone)]
enum TimelineLine {
    Role { text: String, is_user: bool },
    ThoughtHeader { msg_idx: usize, text: String },
    ThoughtBody { text: String },
    Body { text: String },
    Trace { text: String },
    Notice { text: String },
    OpenSettingsAction { text: String },
    Blank,
}

#[allow(clippy::too_many_arguments)]
pub fn render_agent_rail(
    buf: &mut Buffer,
    rect: Rect,
    body_y: u16,
    agent: &AgentPanelState,
    focused: bool,
    modal_open: bool,
    lang: Lang,
    palette: &Palette,
    overlay: &mut RenderOverlay,
) {
    let bg = palette.mantle_bg_color();
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let link = Style::default().fg(palette.link_fg_color()).bg(bg);
    let rule_st = Style::default().fg(palette.rule_strong_color()).bg(bg);

    let pad_x = rect.x.saturating_add(1);
    let right_lim = rect.right().saturating_sub(1);
    let inner_w = right_lim.saturating_sub(pad_x) as usize;
    if inner_w < 8 || body_y >= rect.bottom() {
        return;
    }

    // Reserve composer height from bottom:
    // meta bar (1) + prompt row (1) + horizontal divider rule (1) + optional picker rows.
    let picker_rows = compute_picker_height(agent);
    let composer_h = (3 + picker_rows).min(rect.bottom().saturating_sub(body_y) as usize) as u16;
    let composer_top = rect.bottom().saturating_sub(composer_h);

    // Reserve optional inline approval block right above the composer divider.
    let approval_h: u16 = if let Some(approval) = agent.pending_approval.as_ref() {
        let title_lines = wrap_text(&approval.title, inner_w).len().min(2);
        (title_lines + 2) as u16
    } else {
        0
    };
    let timeline_bottom = composer_top.saturating_sub(approval_h);

    // 1. Render scrollable frameless timeline.
    if timeline_bottom > body_y {
        let lines = build_timeline_lines(agent, inner_w, lang);
        let avail = (timeline_bottom - body_y) as usize;
        let max_scroll = lines.len().saturating_sub(avail);
        let from_bottom = agent.scroll_from_bottom.min(max_scroll);
        let end = lines.len().saturating_sub(from_bottom);
        let start = end.saturating_sub(avail);
        for (dy, line) in lines[start..end].iter().enumerate() {
            let y = body_y + dy as u16;
            match line {
                TimelineLine::Blank => {}
                TimelineLine::Role { text, is_user } => {
                    let st = if *is_user {
                        muted.add_modifier(Modifier::BOLD)
                    } else {
                        accent.add_modifier(Modifier::BOLD)
                    };
                    put_str(buf, pad_x, y, right_lim, text, st);
                }
                TimelineLine::ThoughtHeader { msg_idx, text } => {
                    let ex = put_str(buf, pad_x, y, right_lim, text, muted);
                    overlay
                        .agent_thought_toggles
                        .push((Rect::new(pad_x, y, ex.saturating_sub(pad_x), 1), *msg_idx));
                }
                TimelineLine::ThoughtBody { text } => {
                    let gx = put_str(buf, pad_x, y, right_lim, "▏ ", rule_st);
                    put_str(buf, gx, y, right_lim, text, muted);
                }
                TimelineLine::Body { text } => {
                    put_str(buf, pad_x, y, right_lim, text, primary);
                }
                TimelineLine::Trace { text } => {
                    put_str(buf, pad_x, y, right_lim, text, muted);
                }
                TimelineLine::Notice { text } => {
                    put_str(buf, pad_x, y, right_lim, text, secondary);
                }
                TimelineLine::OpenSettingsAction { text } => {
                    let ex = put_str(buf, pad_x, y, right_lim, text, link);
                    overlay.agent_open_settings_trigger =
                        Some(Rect::new(pad_x, y, ex.saturating_sub(pad_x), 1));
                }
            }
        }
    }

    // 2. Render inline frameless approval actions directly above composer divider.
    if let Some(approval) = agent.pending_approval.as_ref()
        && approval_h > 0
        && timeline_bottom < composer_top
    {
        let mut ay = timeline_bottom;
        let wrapped = wrap_text(&approval.title, inner_w);
        for title_line in wrapped.iter().take(2) {
            if ay >= composer_top {
                break;
            }
            put_str(
                buf,
                pad_x,
                ay,
                right_lim,
                title_line,
                primary.add_modifier(Modifier::BOLD),
            );
            ay += 1;
        }
        if ay < composer_top {
            let mut ax = pad_x;
            for (idx, (label_key, decision)) in [
                (Key::AgentApprovalAllowOnce, ApprovalDecision::AllowOnce),
                (Key::AgentApprovalAllowAlways, ApprovalDecision::AllowAlways),
                (Key::AgentApprovalDeny, ApprovalDecision::Deny),
            ]
            .into_iter()
            .enumerate()
            {
                let lbl = tr(lang, label_key);
                let sel = approval.selected == idx;
                let st = if sel {
                    accent.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    secondary
                };
                let ex = put_str(buf, ax, ay, right_lim, lbl, st);
                overlay
                    .agent_approval_buttons
                    .push((Rect::new(ax, ay, ex.saturating_sub(ax), 1), decision));
                ax = ex + 2;
                if ax >= right_lim {
                    break;
                }
            }
        }
    }

    // 3. Render composer divider rule (single horizontal line `─`, zero vertical boxes).
    let mut cy = composer_top;
    if cy < rect.bottom() {
        let rule = "─".repeat(inner_w);
        put_str(buf, pad_x, cy, right_lim, &rule, rule_st);
        cy += 1;
    }

    // 4. Optional inline picker above `❯` prompt row.
    if let Some(picker) = agent.picker
        && picker_rows > 0
    {
        let picker_h = (picker_rows as u16).min(rect.bottom().saturating_sub(cy + 2));
        render_inline_picker(
            buf, pad_x, cy, right_lim, picker_h, picker, agent, lang, palette, overlay,
        );
        cy += picker_h;
    }

    // 5. Frameless `❯` prompt row.
    let meta_y = rect.bottom().saturating_sub(1);
    if cy < meta_y {
        let gx = put_str(
            buf,
            pad_x,
            cy,
            right_lim,
            "❯ ",
            accent.add_modifier(Modifier::BOLD),
        );
        let avail_cols = right_lim.saturating_sub(gx) as usize;
        if agent.draft.is_empty() {
            put_str(
                buf,
                gx,
                cy,
                right_lim,
                tr(lang, Key::AgentPromptPlaceholder),
                muted,
            );
            if focused && !modal_open {
                overlay.cursor_screen = Some((gx.min(right_lim.saturating_sub(1)), cy));
            }
        } else {
            let visible = tail_fit(&agent.draft, avail_cols.max(1));
            let ex = put_str(buf, gx, cy, right_lim, visible, primary);
            if focused && !modal_open {
                overlay.cursor_screen = Some((ex.min(right_lim.saturating_sub(1)), cy));
            }
        }
        overlay.agent_input_rect = Some(Rect::new(pad_x, cy, right_lim.saturating_sub(pad_x), 1));
    }

    // 6. Meta bar: `<模型> ▾ · 思考：<档位>` on left, `<询问|只读|自动>` on right.
    if meta_y < rect.bottom() && meta_y >= composer_top {
        let perm_lbl = tr(lang, permission_label_key(agent.permission_mode));
        let perm_w = display_width(perm_lbl) as u16;
        let perm_x = right_lim.saturating_sub(perm_w);
        put_str(buf, perm_x, meta_y, right_lim, perm_lbl, secondary);
        overlay.agent_perm_trigger = Some(Rect::new(perm_x, meta_y, perm_w, 1));

        let left_lim = perm_x.saturating_sub(1);
        let effort_text = if agent.supports_effort() {
            format!(
                "{}：{}",
                tr(lang, Key::AgentEffortLabel),
                tr(lang, agent.effort.label_key())
            )
        } else {
            tr(lang, Key::AgentEffortBuiltIn).to_owned()
        };
        let sep_and_effort = format!(" · {effort_text}");
        let eff_w = display_width(&sep_and_effort) as u16;
        let model_budget = left_lim.saturating_sub(pad_x + eff_w + 2) as usize;
        let model_short = truncate_with_ellipsis(&agent.current_model_short(), model_budget.max(4));
        let model_lbl = format!("{model_short} ▾");
        let model_st = if agent.picker == Some(AgentPicker::Model) {
            accent.add_modifier(Modifier::BOLD)
        } else {
            secondary
        };
        let mx_end = put_str(buf, pad_x, meta_y, left_lim, &model_lbl, model_st);
        overlay.agent_model_trigger =
            Some(Rect::new(pad_x, meta_y, mx_end.saturating_sub(pad_x), 1));
        if mx_end + 3 < left_lim {
            let sx = put_str(buf, mx_end, meta_y, left_lim, " · ", rule_st);
            let eff_st = if agent.supports_effort() {
                if agent.picker == Some(AgentPicker::Effort) {
                    accent.add_modifier(Modifier::BOLD)
                } else {
                    secondary
                }
            } else {
                muted
            };
            let ex = put_str(buf, sx, meta_y, left_lim, &effort_text, eff_st);
            if agent.supports_effort() {
                overlay.agent_effort_trigger =
                    Some(Rect::new(sx, meta_y, ex.saturating_sub(sx), 1));
            }
        }
    }
}

fn compute_picker_height(agent: &AgentPanelState) -> usize {
    match agent.picker {
        None => 0,
        Some(AgentPicker::Model) => 1 + agent.model_options.len().min(7) + 1,
        Some(AgentPicker::Effort) => 1 + EffortLevel::ALL.len() + 1,
        Some(AgentPicker::Slash) => agent.filtered_slash_commands().len().min(6) + 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inline_picker(
    buf: &mut Buffer,
    pad_x: u16,
    start_y: u16,
    right_lim: u16,
    height: u16,
    picker: AgentPicker,
    agent: &AgentPanelState,
    lang: Lang,
    palette: &Palette,
    overlay: &mut RenderOverlay,
) {
    let bg = palette.mantle_bg_color();
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let link = Style::default().fg(palette.link_fg_color()).bg(bg);
    let rule_st = Style::default().fg(palette.rule_strong_color()).bg(bg);
    let inner_w = right_lim.saturating_sub(pad_x) as usize;
    let bottom = start_y.saturating_add(height);
    let mut y = start_y;
    if height == 0 {
        return;
    }

    match picker {
        AgentPicker::Model => {
            put_str(
                buf,
                pad_x,
                y,
                right_lim,
                tr(lang, Key::AgentPickerModelTitle),
                muted,
            );
            let refresh_key = if agent.refreshing_models {
                Key::AgentPickerRefreshing
            } else if agent.models_refreshed {
                Key::AgentPickerRefreshed
            } else {
                Key::AgentPickerRefreshModels
            };
            let ref_lbl = tr(lang, refresh_key);
            let rw = display_width(ref_lbl) as u16;
            if right_lim > pad_x + rw + 6 {
                let rx = right_lim.saturating_sub(rw);
                put_str(buf, rx, y, right_lim, ref_lbl, link);
                overlay.agent_refresh_models_trigger = Some(Rect::new(rx, y, rw, 1));
            }
            y += 1;

            let max_items = bottom.saturating_sub(y + 1) as usize;
            let start = agent
                .picker_selected
                .saturating_sub(max_items.saturating_sub(1));
            for (dy, opt) in agent
                .model_options
                .iter()
                .skip(start)
                .take(max_items)
                .enumerate()
            {
                let idx = start + dy;
                let selected = idx == agent.picker_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, pad_x, y, inner_w as u16, row_bg);
                }
                let kind_lbl = tr(lang, opt.kind.label_key());
                let kw = display_width(kind_lbl) as u16;
                let prefix = if selected { "▸ " } else { "  " };
                let label_lim = right_lim.saturating_sub(kw + 1);
                let text_st = if selected {
                    accent.bg(row_bg).add_modifier(Modifier::BOLD)
                } else {
                    secondary.bg(row_bg)
                };
                put_str(
                    buf,
                    pad_x,
                    y,
                    label_lim,
                    &format!("{prefix}{}", opt.display_full),
                    text_st,
                );
                if right_lim > pad_x + kw + 6 {
                    put_str(
                        buf,
                        right_lim.saturating_sub(kw),
                        y,
                        right_lim,
                        kind_lbl,
                        muted.bg(row_bg),
                    );
                }
                overlay
                    .agent_picker_rows
                    .push((Rect::new(pad_x, y, inner_w as u16, 1), idx));
                y += 1;
            }
        }
        AgentPicker::Effort => {
            put_str(
                buf,
                pad_x,
                y,
                right_lim,
                tr(lang, Key::AgentPickerEffortTitle),
                muted,
            );
            let close_lbl = tr(lang, Key::AgentPickerCollapse);
            let cw = display_width(close_lbl) as u16;
            if right_lim > pad_x + cw + 6 {
                let cx = right_lim.saturating_sub(cw);
                put_str(buf, cx, y, right_lim, close_lbl, muted);
            }
            y += 1;

            for (idx, level) in EffortLevel::ALL.into_iter().enumerate() {
                if y + 1 >= bottom {
                    break;
                }
                let selected = idx == agent.picker_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, pad_x, y, inner_w as u16, row_bg);
                }
                let prefix = if selected { "▸ " } else { "  " };
                let label = format!("{prefix}{}", tr(lang, level.label_key()));
                let st = if selected {
                    accent.bg(row_bg).add_modifier(Modifier::BOLD)
                } else {
                    secondary.bg(row_bg)
                };
                put_str(buf, pad_x, y, right_lim, &label, st);
                let id_lbl = level.id_label();
                let iw = display_width(id_lbl) as u16;
                if right_lim > pad_x + iw + 6 {
                    put_str(
                        buf,
                        right_lim.saturating_sub(iw),
                        y,
                        right_lim,
                        id_lbl,
                        muted.bg(row_bg),
                    );
                }
                overlay
                    .agent_picker_rows
                    .push((Rect::new(pad_x, y, inner_w as u16, 1), idx));
                y += 1;
            }
        }
        AgentPicker::Slash => {
            let cmds = agent.filtered_slash_commands();
            let max_items = bottom.saturating_sub(y + 1) as usize;
            for (idx, spec) in cmds.iter().take(max_items).enumerate() {
                let selected = idx == agent.picker_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, pad_x, y, inner_w as u16, row_bg);
                }
                let st = if selected {
                    accent.bg(row_bg).add_modifier(Modifier::BOLD)
                } else {
                    secondary.bg(row_bg)
                };
                let ex = put_str(buf, pad_x, y, right_lim, spec.name, st);
                if ex + 2 < right_lim {
                    put_str(
                        buf,
                        ex + 2,
                        y,
                        right_lim,
                        tr(lang, spec.desc_key),
                        muted.bg(row_bg),
                    );
                }
                overlay
                    .agent_picker_rows
                    .push((Rect::new(pad_x, y, inner_w as u16, 1), idx));
                y += 1;
            }
        }
    }

    if y < bottom {
        put_str(buf, pad_x, y, right_lim, &"─".repeat(inner_w), rule_st);
    }
}

fn build_timeline_lines(agent: &AgentPanelState, width: usize, lang: Lang) -> Vec<TimelineLine> {
    if agent.messages.is_empty() {
        let mut lines = vec![
            TimelineLine::Role {
                text: tr(lang, Key::AgentReadyTitle).to_owned(),
                is_user: false,
            },
            TimelineLine::Blank,
        ];
        if let Some(opt) = agent.current_option() {
            lines.push(TimelineLine::Notice {
                text: format!("{} · {}", opt.profile_name, opt.display_full),
            });
        } else {
            lines.push(TimelineLine::Notice {
                text: tr(lang, Key::AgentNoProfile).to_owned(),
            });
        }
        lines.push(TimelineLine::Blank);
        for w in wrap_text(tr(lang, Key::AgentReadyNote), width) {
            lines.push(TimelineLine::Notice { text: w });
        }
        lines.push(TimelineLine::OpenSettingsAction {
            text: tr(lang, Key::AgentOpenSettingsAction).to_owned(),
        });
        return lines;
    }

    let mut lines = Vec::new();
    for (idx, msg) in agent.messages.iter().enumerate() {
        if idx > 0 {
            lines.push(TimelineLine::Blank);
        }
        match &msg.role {
            AgentRole::User => {
                lines.push(TimelineLine::Role {
                    text: tr(lang, Key::AgentRoleUser).to_owned(),
                    is_user: true,
                });
            }
            AgentRole::Assistant { model_short } => {
                let role_text = if model_short.is_empty() {
                    tr(lang, Key::AgentRoleAssistant).to_owned()
                } else {
                    format_agent_role(lang, model_short)
                };
                lines.push(TimelineLine::Role {
                    text: role_text,
                    is_user: false,
                });
            }
        }
        if !msg.thought.is_empty() {
            let eff = tr(lang, msg.thought_effort.label_key());
            let header = format_thought_header(lang, msg.thought_open, eff, msg.thought_seconds());
            lines.push(TimelineLine::ThoughtHeader {
                msg_idx: idx,
                text: header,
            });
            if msg.thought_open {
                let thought_w = width.saturating_sub(2).max(4);
                for w in wrap_text(&msg.thought, thought_w) {
                    lines.push(TimelineLine::ThoughtBody { text: w });
                }
            }
        }
        if !msg.text.is_empty() {
            for w in wrap_text(&msg.text, width) {
                lines.push(TimelineLine::Body { text: w });
            }
        }
        for trace in &msg.traces {
            let line = format!("· {} {}", trace.status.symbol(), trace.title);
            for w in wrap_text(&line, width) {
                lines.push(TimelineLine::Trace { text: w });
            }
        }
        if let Some(note) = &msg.error_note {
            for w in wrap_text(note, width) {
                lines.push(TimelineLine::Notice { text: w });
            }
        }
        if msg.show_open_settings {
            lines.push(TimelineLine::OpenSettingsAction {
                text: tr(lang, Key::AgentOpenSettingsAction).to_owned(),
            });
        }
    }
    lines
}

pub fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    let limit = max_width.max(4);
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim_end_matches('\r');
        if trimmed.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for g in trimmed.graphemes(true) {
            let gw = grapheme_width(g);
            if cur_w + gw > limit && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            cur.push_str(g);
            cur_w += gw;
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn truncate_with_ellipsis(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_owned();
    }
    if max_width <= 1 {
        return "…".into();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for g in text.graphemes(true) {
        let gw = grapheme_width(g);
        if w + gw + 1 > max_width {
            out.push('…');
            break;
        }
        out.push_str(g);
        w += gw;
    }
    out
}

fn tail_fit(text: &str, max_width: usize) -> &str {
    if display_width(text) <= max_width {
        return text;
    }
    let mut acc = 0usize;
    let mut byte_idx = text.len();
    for (idx, g) in text.grapheme_indices(true).rev() {
        let gw = grapheme_width(g);
        if acc + gw > max_width {
            break;
        }
        acc += gw;
        byte_idx = idx;
    }
    &text[byte_idx..]
}
