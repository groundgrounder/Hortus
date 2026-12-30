// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Profile/model catalog building, API/CLI connection helpers, and secret redaction.

use crate::i18n::{Key, Lang, tr};
use crate::workspace::agent::{AgentModelKind, AgentModelOption, ConfiguredProfile};
use hortus_agent::api::{ApiConnectionConfig, ApiFormat, ApiTimeouts};
use hortus_agent::{
    Adapter, HomeMode, PermissionMode, ProxyEndpoint, ProxyPolicy, SessionConfig, SessionControls,
    ToolUpdate, build_environment,
};
use hortus_config::{API_PROVIDER_PRESETS, AgentProfile, AgentProxyConfig, ApiAgentProfile};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::PathBuf;

pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_owned()
    } else {
        text.replace(secret, "<redacted>")
    }
}

pub fn redact_secrets<'a>(text: &str, secrets: impl IntoIterator<Item = &'a str>) -> String {
    let mut unique: Vec<&str> = secrets.into_iter().filter(|s| !s.is_empty()).collect();
    if unique.is_empty() {
        return text.to_owned();
    }
    unique.sort_by_key(|s| std::cmp::Reverse(s.len()));
    unique.dedup();
    let mut out = text.to_owned();
    for secret in unique {
        if out.contains(secret) {
            out = out.replace(secret, "<redacted>");
        }
    }
    out
}

pub(super) fn collect_cli_sensitive_env_values(profile: &AgentProfile) -> Vec<String> {
    profile
        .environment_overrides()
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.to_string_lossy().to_ascii_uppercase();
            let sensitive = ["KEY", "TOKEN", "SECRET", "PASSWORD", "AUTH", "CREDENTIAL"]
                .iter()
                .any(|needle| key.contains(needle));
            if sensitive {
                let val = v?.to_string_lossy().into_owned();
                (!val.is_empty()).then_some(val)
            } else {
                None
            }
        })
        .collect()
}

pub(super) fn json_string(value: &str) -> String {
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
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|prefix| {
            lower.strip_prefix(prefix).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(':') || rest.starts_with('/')
            })
        })
}

pub fn proxy_policy_for(base_url: Option<&str>, cfg: Option<&AgentProxyConfig>) -> ProxyPolicy {
    if base_url.is_some_and(is_local_http_endpoint) {
        return ProxyPolicy::ForceDirect;
    }
    match cfg.map(|p| (p.mode.as_str(), p.url.as_deref())) {
        Some(("force_direct", _)) => ProxyPolicy::ForceDirect,
        Some(("force_proxy", Some(url))) => ProxyPolicy::ForceProxy(ProxyEndpoint::new(url)),
        _ => ProxyPolicy::Follow,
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
    match model_id.trim() {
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
    let (built_env, _) =
        build_environment(&parent_env, &profile.environment_overrides(), &proxy, None);
    let mut env: BTreeMap<OsString, Option<OsString>> = built_env
        .iter()
        .map(|(k, v)| (k.clone(), Some(v.clone())))
        .collect();
    for k in parent_env.keys() {
        env.entry(k.clone()).or_insert(None);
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
                    out.push(AgentModelOption {
                        profile_id: api.id.clone(),
                        profile_name: api.name.clone(),
                        model_id,
                        display_short: short.clone(),
                        display_full: short,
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
                        let display = if model.name.is_empty() {
                            (short_model_name(&model.id), model.id.clone())
                        } else {
                            (model.name.clone(), model.name.clone())
                        };
                        out.push(AgentModelOption {
                            profile_id: cli.id.clone(),
                            profile_name: cli.name.clone(),
                            model_id: model.id.clone(),
                            display_short: display.0,
                            display_full: display.1,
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
        if !seen_ids.contains(preset_id)
            && let Some(preset) = API_PROVIDER_PRESETS.iter().find(|p| p.id == preset_id)
        {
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

pub fn format_tool_title(update: &ToolUpdate, lang: Lang) -> String {
    if let Some(title) = update
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return title.to_owned();
    }
    if let Some(kind) = update
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return kind.to_owned();
    }
    tr(lang, Key::AgentToolFallback).to_owned()
}

pub(super) fn match_cli_thought_level(
    controls: &SessionControls,
    effort: crate::workspace::agent::EffortLevel,
) -> Option<String> {
    let target = effort.as_api_str()?;
    controls
        .thought_levels
        .iter()
        .find(|lvl| lvl.id.eq_ignore_ascii_case(target) || lvl.name.eq_ignore_ascii_case(target))
        .map(|lvl| lvl.id.clone())
}
