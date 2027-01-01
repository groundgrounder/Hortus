// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Dual-pool Agent state, runtime handles, secret redaction, and picker/slash helpers.

mod catalog;
mod controller;
mod events;
mod lifecycle;
mod preconnect;
mod slash;
mod types;

pub use catalog::{
    api_format_from_str, build_api_connection, build_cli_session_config, build_model_options,
    canonical_api_profile_name, cycle_permission_mode, format_tool_title, is_local_http_endpoint,
    merge_configured_profiles, permission_label_key, proxy_policy_for, redact_secret,
    redact_secrets, short_model_name,
};
pub use events::{apply_api_event, apply_cli_event, localized_api_error, localized_runtime_error};
pub(crate) use preconnect::PendingCliStart;
pub use types::{
    AgentApprovalState, AgentMessage, AgentModelKind, AgentModelOption, AgentPicker, AgentRole,
    AgentToolTrace, ConfiguredProfile, EffortLevel, SLASH_COMMANDS, SlashCmd, SlashCmdSpec,
    ToolRunStatus,
};

use crate::ui::SingleLineInput;
use catalog::json_string;
use hortus_agent::api::{
    ApiAgentRuntime, ApiCancellation, ApiConnectionConfig, ApiError, ApiHistoryMessage,
    ApiSessionHandle, list_api_models,
};
use hortus_agent::{
    AgentRuntime, PermissionMode, ProxyPolicy, SessionControls, SessionHandle, TurnId,
};
use hortus_config::{AgentProfile, ApiAgentProfile};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::Receiver;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionFingerprint {
    Api {
        profile_id: String,
        format: String,
        base_url: String,
        proxy_mode: Option<String>,
        proxy_url: Option<String>,
        proxy_profile: Option<String>,
    },
    Cli {
        profile_id: String,
        adapter: Option<String>,
        home_mode: Option<String>,
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        env_unset: Vec<String>,
        proxy_mode: Option<String>,
        proxy_url: Option<String>,
        proxy_profile: Option<String>,
    },
}

impl ConnectionFingerprint {
    pub(crate) fn from_api(p: &ApiAgentProfile) -> Self {
        Self::Api {
            profile_id: p.id.clone(),
            format: p.format.clone(),
            base_url: p.base_url.clone(),
            proxy_mode: p.proxy.as_ref().map(|x| x.mode.clone()),
            proxy_url: p.proxy.as_ref().and_then(|x| x.url.clone()),
            proxy_profile: p.proxy.as_ref().and_then(|x| x.profile.clone()),
        }
    }

    pub(crate) fn from_cli(p: &AgentProfile) -> Self {
        Self::Cli {
            profile_id: p.id.clone(),
            adapter: p.adapter.clone(),
            home_mode: p.home_mode.clone(),
            command: p.command.clone(),
            args: p.args.clone(),
            env: p.env.clone(),
            env_unset: p.env_unset.clone(),
            proxy_mode: p.proxy.as_ref().map(|x| x.mode.clone()),
            proxy_url: p.proxy.as_ref().and_then(|x| x.url.clone()),
            proxy_profile: p.proxy.as_ref().and_then(|x| x.profile.clone()),
        }
    }

    pub(crate) fn from_profile(p: &ConfiguredProfile) -> Self {
        match p {
            ConfiguredProfile::Api(api) => Self::from_api(api),
            ConfiguredProfile::Cli(cli) => Self::from_cli(cli),
        }
    }
}

pub(crate) fn api_key_digest(key: &str) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    let mut h1 = std::collections::hash_map::DefaultHasher::new();
    0xA5A5_5A5A_u64.hash(&mut h1);
    key.len().hash(&mut h1);
    key.as_bytes().hash(&mut h1);
    let mut h2 = std::collections::hash_map::DefaultHasher::new();
    0x3C6E_F372_u64.hash(&mut h2);
    key.as_bytes().iter().rev().for_each(|b| b.hash(&mut h2));
    key.len().hash(&mut h2);
    (h1.finish(), h2.finish())
}

pub struct ModelsRefreshOutcome {
    pub generation: u64,
    pub profile_id: String,
    pub(crate) fingerprint: ConnectionFingerprint,
    pub(crate) secret_digest: (u64, u64),
    pub result: Result<Vec<String>, ApiError>,
}

pub(crate) struct PendingModelsRefresh {
    pub(crate) generation: u64,
    pub(crate) profile_id: String,
    pub(crate) fingerprint: ConnectionFingerprint,
    pub(crate) secret_digest: (u64, u64),
    pub(crate) cancel: ApiCancellation,
    pub(crate) rx: Receiver<ModelsRefreshOutcome>,
}

pub(crate) enum ActiveBackend {
    Api {
        profile_id: String,
        fingerprint: ConnectionFingerprint,
        secret_key: String,
        handle: ApiSessionHandle,
    },
    Cli {
        profile_id: String,
        fingerprint: ConnectionFingerprint,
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

    pub(crate) fn fingerprint(&self) -> &ConnectionFingerprint {
        match self {
            Self::Api { fingerprint, .. } | Self::Cli { fingerprint, .. } => fingerprint,
        }
    }

    pub(crate) fn secret_key(&self) -> &str {
        match self {
            Self::Api { secret_key, .. } => secret_key.as_str(),
            Self::Cli { .. } => "",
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
    pub draft: SingleLineInput,
    pub picker: Option<AgentPicker>,
    pub picker_selected: usize,
    pub pending_approval: Option<AgentApprovalState>,
    pub scroll_from_bottom: usize,
    pub models_refreshed: bool,
    pub refreshing_models: bool,
    pub active_turn: Option<TurnId>,
    pub history_turn_running: bool,
    pub auto_preconnect_enabled: bool,
    pub(crate) preconnect_failed_fp: Option<ConnectionFingerprint>,
    pub(crate) backend: Option<ActiveBackend>,
    pub(crate) cli_start: Option<PendingCliStart>,
    pub(crate) cli_start_gen: u64,
    cli_reapers: Vec<std::thread::JoinHandle<()>>,
    pub(crate) pending_models_refresh: Option<PendingModelsRefresh>,
    pub(crate) models_refresh_gen: u64,
    pub(crate) cli_controls: BTreeMap<String, SessionControls>,
    pub(crate) session_secrets: BTreeSet<String>,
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
            draft: SingleLineInput::default(),
            picker: None,
            picker_selected: 0,
            pending_approval: None,
            scroll_from_bottom: 0,
            models_refreshed: false,
            refreshing_models: false,
            active_turn: None,
            history_turn_running: false,
            auto_preconnect_enabled: true,
            preconnect_failed_fp: None,
            backend: None,
            cli_start: None,
            cli_start_gen: 0,
            cli_reapers: Vec::new(),
            pending_models_refresh: None,
            models_refresh_gen: 0,
            cli_controls: BTreeMap::new(),
            session_secrets: BTreeSet::new(),
        }
    }
}

impl Drop for AgentPanelState {
    fn drop(&mut self) {
        self.cancel_models_refresh();
        self.cancel_pending_cli_start();
        self.join_cli_reapers();
    }
}

impl AgentPanelState {
    pub fn has_active_backend(&self) -> bool {
        self.backend.is_some()
    }

    pub fn starting_cli(&self) -> bool {
        self.cli_start.is_some()
    }

    pub fn cancel_models_refresh(&mut self) {
        if let Some(pending) = self.pending_models_refresh.take() {
            pending.cancel.cancel();
        }
        self.models_refresh_gen = self.models_refresh_gen.wrapping_add(1);
        self.refreshing_models = false;
    }

    pub fn cancel_pending_cli_start(&mut self) {
        self.cancel_pending_cli_start_with_mode(true);
    }

    pub(crate) fn cancel_pending_cli_start_keep_snapshot(&mut self) {
        self.cancel_pending_cli_start_with_mode(false);
    }

    fn cancel_pending_cli_start_with_mode(&mut self, cleanup_empty_snapshot: bool) {
        self.cli_reapers.retain(|h| !h.is_finished());
        if let Some(mut pending) = self.cli_start.take() {
            self.cli_start_gen = self.cli_start_gen.wrapping_add(1);
            pending
                .cancel_flag
                .store(true, std::sync::atomic::Ordering::Release);
            let rx = pending.rx;
            let join = pending.join.take();
            let data_dir = pending.cleanup_data_dir;
            let reap = move || {
                // Join the worker first so no outcome can be sent between try_recv and drop(rx).
                if let Some(handle) = join {
                    let _ = handle.join();
                }
                while let Ok(outcome) = rx.try_recv() {
                    outcome.reap(data_dir.as_deref(), cleanup_empty_snapshot);
                }
            };
            if let Ok(reaper) = std::thread::Builder::new()
                .name("hortus-tui-cli-reap".into())
                .spawn(reap)
            {
                self.cli_reapers.push(reaper);
            }
        }
    }

    pub fn join_cli_reapers(&mut self) {
        for reaper in self.cli_reapers.drain(..) {
            let _ = reaper.join();
        }
    }

    pub fn active_thought_tenth_sec(&self) -> Option<u64> {
        self.messages
            .iter()
            .rev()
            .find(|m| m.thought_started.is_some())
            .map(|m| (m.thought_seconds() * 10.0) as u64)
    }

    pub fn record_secret(&mut self, secret: &str) {
        if !secret.is_empty() {
            self.session_secrets.insert(secret.to_owned());
        }
    }

    pub(crate) fn all_active_secrets(&self) -> Vec<String> {
        let mut set: BTreeSet<String> = self.session_secrets.clone();
        if let Some(ActiveBackend::Api { secret_key, .. }) = self.backend.as_ref()
            && !secret_key.is_empty()
        {
            set.insert(secret_key.clone());
        }
        set.into_iter().collect()
    }

    pub(crate) fn finalize_all_thought_timers(&mut self) {
        let secrets = self.all_active_secrets();
        for msg in &mut self.messages {
            events::flush_stream_tail(&mut msg.thought, &mut msg.thought_tail, &secrets);
            events::flush_stream_tail(&mut msg.text, &mut msg.text_tail, &secrets);
            msg.finalize_thought_timer();
        }
    }

    pub fn is_busy(&self) -> bool {
        self.active_turn.is_some() || self.refreshing_models || self.cli_start.is_some()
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

    /// Returns slash commands matching the current single-token `/...` prefix, or empty when none match.
    pub fn filtered_slash_commands(&self) -> Vec<SlashCmdSpec> {
        let trimmed = self.draft.as_str().trim().to_ascii_lowercase();
        if !trimmed.starts_with('/') || trimmed.contains(' ') {
            return Vec::new();
        }
        SLASH_COMMANDS
            .iter()
            .copied()
            .filter(|spec| spec.name.starts_with(&trimmed))
            .collect()
    }

    pub fn build_api_history(&self) -> Vec<ApiHistoryMessage> {
        let secrets = self.all_active_secrets();
        self.build_api_history_with_secrets(&secrets)
    }

    pub fn build_api_history_with_secrets(&self, secrets: &[String]) -> Vec<ApiHistoryMessage> {
        let mut out = Vec::new();
        for msg in &self.messages {
            if msg.text.trim().is_empty() || msg.show_open_settings || msg.error_note.is_some() {
                continue;
            }
            let text = redact_secrets(&msg.text, secrets.iter().map(String::as_str));
            match &msg.role {
                AgentRole::User => out.push(ApiHistoryMessage::User { text }),
                AgentRole::Assistant { model_short } if !model_short.is_empty() => {
                    out.push(ApiHistoryMessage::Assistant { text });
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

    pub fn sync_slash_picker(&mut self) {
        let trimmed = self.draft.as_str().trim();
        let has_matches = trimmed.starts_with('/')
            && !trimmed.contains(' ')
            && !self.filtered_slash_commands().is_empty();
        if has_matches && self.picker != Some(AgentPicker::Slash) {
            self.picker = Some(AgentPicker::Slash);
            self.picker_selected = 0;
        } else if !has_matches && self.picker == Some(AgentPicker::Slash) {
            self.picker = None;
            self.picker_selected = 0;
        } else if has_matches && self.picker_selected >= self.filtered_slash_commands().len() {
            self.picker_selected = 0;
        }
    }

    pub fn transcript_json(&self, secret_to_redact: &str) -> String {
        let mut all = self.all_active_secrets();
        if !secret_to_redact.is_empty() {
            all.push(secret_to_redact.to_owned());
        }
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let mut items = Vec::new();
        for msg in &self.messages {
            let mut steps = Vec::new();
            if !msg.thought.is_empty() {
                steps.push(format!(
                    r#"{{"step_kind":"thought","text":{}}}"#,
                    json_string(&redact_secrets(&msg.thought, refs.iter().copied()))
                ));
            }
            for trace in &msg.traces {
                steps.push(format!(
                    r#"{{"step_kind":"tool","title":{},"status":{},"output":{}}}"#,
                    json_string(&redact_secrets(&trace.title, refs.iter().copied())),
                    json_string(trace.status.as_str()),
                    json_string(&redact_secrets(&trace.output, refs.iter().copied()))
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
                    json_string(&redact_secrets(&msg.text, refs.iter().copied()))
                ));
            }
        }
        format!(r#"{{"version":1,"items":[{}]}}"#, items.join(","))
    }
}

pub fn default_api_runtime() -> ApiAgentRuntime {
    ApiAgentRuntime::new()
}

pub fn default_cli_runtime() -> AgentRuntime {
    AgentRuntime::new()
}
