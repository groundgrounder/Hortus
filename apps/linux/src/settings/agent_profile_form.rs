// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent 协议配置档表单辅助逻辑：协议归一化、单行参数引号解析/格式化、本机已安装去重匹配、
//! 1.4.0 旧配置无损分离与回写、代理/环境变量解析与保存前校验。

use crate::i18n::{Key, fmt1, tr};
use hortus_config::{
    AgentProfile, AgentProtocolPreset, AgentProxyConfig, ApiAgentProfile, ApiProviderPreset,
};
use hortus_ffi::{AgentProxyMode, DiscoveredProtocolAgentInfo};
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv6Addr;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolAgentPreset(&'static AgentProtocolPreset);

impl ProtocolAgentPreset {
    pub fn all() -> Vec<Self> {
        hortus_config::protocol_agent_presets()
            .iter()
            .map(Self)
            .collect()
    }

    #[cfg(test)]
    pub fn by_id(id: &str) -> Option<Self> {
        hortus_config::protocol_agent_presets()
            .iter()
            .find(|preset| preset.id == id)
            .map(Self)
    }

    pub fn id_base(self) -> &'static str {
        self.0.id
    }

    pub fn display_name(self) -> &'static str {
        self.0.display_name
    }

    pub fn adapter(self) -> &'static str {
        self.0.adapter
    }

    pub fn command(self) -> &'static str {
        self.0.binary_name
    }

    pub fn args(self) -> &'static [&'static str] {
        self.0.suggested_args
    }
}

pub fn normalize_protocol_adapter(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("acp") => Some("acp"),
        Some("codex") => Some("codex"),
        _ => None,
    }
}

pub fn protocol_index_from_adapter(adapter: Option<&str>) -> u32 {
    match normalize_protocol_adapter(adapter) {
        Some("codex") => 1,
        _ => 0,
    }
}

pub fn adapter_from_protocol_index(idx: u32) -> &'static str {
    match idx {
        1 => "codex",
        _ => "acp",
    }
}

pub const DEFAULT_API_MAX_STEPS: u32 = 16;

#[derive(Clone, Debug, PartialEq)]
pub enum EditableProfile {
    Cli(AgentProfile),
    Api(ApiAgentProfile),
}

impl EditableProfile {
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

    pub fn proxy(&self) -> Option<&AgentProxyConfig> {
        match self {
            Self::Cli(p) => p.proxy.as_ref(),
            Self::Api(p) => p.proxy.as_ref(),
        }
    }

    pub fn set_proxy(&mut self, proxy: Option<AgentProxyConfig>) {
        match self {
            Self::Cli(p) => p.proxy = proxy,
            Self::Api(p) => p.proxy = proxy,
        }
    }

    pub fn mode_index(&self) -> u32 {
        match self {
            Self::Cli(p) => protocol_index_from_adapter(p.adapter.as_deref()),
            Self::Api(_) => 2,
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

    pub fn as_api(&self) -> Option<&ApiAgentProfile> {
        match self {
            Self::Cli(_) => None,
            Self::Api(p) => Some(p),
        }
    }

    /// 在 ACP(0) / Codex(1) / API(2) 间切换，保留 `id`、`name` 与代理设置。
    pub fn convert_to_mode(&mut self, mode_idx: u32) {
        match mode_idx {
            2 => {
                if self.is_api() {
                    return;
                }
                let id = self.id().to_string();
                let name = self.name().to_string();
                let proxy = self.proxy().cloned();
                let mut api = default_api_profile(id);
                if !name.trim().is_empty() {
                    api.name = name;
                }
                api.proxy = proxy;
                *self = Self::Api(api);
            }
            0 | 1 => {
                let adapter = adapter_from_protocol_index(mode_idx).to_string();
                match self {
                    Self::Cli(p) => {
                        p.adapter = Some(adapter);
                        if p.home_mode.as_deref().is_none_or(|m| m.trim().is_empty()) {
                            p.home_mode = Some("native".to_string());
                        }
                    }
                    Self::Api(api) => {
                        *self = Self::Cli(AgentProfile {
                            id: api.id.clone(),
                            name: api.name.clone(),
                            command: String::new(),
                            args: Vec::new(),
                            adapter: Some(adapter),
                            home_mode: Some("native".to_string()),
                            proxy: api.proxy.clone(),
                            ..AgentProfile::default()
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn default_api_profile(id: String) -> ApiAgentProfile {
    let preset = &hortus_config::api_provider_presets()[0];
    ApiAgentProfile {
        id,
        name: preset.display_name.to_string(),
        format: preset.format.to_string(),
        base_url: preset.base_url.to_string(),
        model: preset
            .models
            .first()
            .copied()
            .unwrap_or_default()
            .to_string(),
        proxy: None,
        reasoning_effort: None,
        temperature: None,
        max_tokens: None,
        max_steps: Some(DEFAULT_API_MAX_STEPS),
    }
}

pub fn api_provider_presets() -> &'static [ApiProviderPreset] {
    hortus_config::api_provider_presets()
}

pub fn normalize_base_url_for_match(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_ascii_lowercase()
}

pub fn api_provider_for_url(base_url: &str) -> Option<&'static ApiProviderPreset> {
    let needle = normalize_base_url_for_match(base_url);
    if needle.is_empty() {
        return None;
    }
    api_provider_presets()
        .iter()
        .find(|preset| normalize_base_url_for_match(preset.base_url) == needle)
}

pub fn api_provider_id_for_url(base_url: &str) -> &'static str {
    api_provider_for_url(base_url)
        .map(|preset| preset.id)
        .unwrap_or("custom")
}

pub fn api_provider_combo_index_for_url(base_url: &str) -> u32 {
    let presets = api_provider_presets();
    api_provider_for_url(base_url)
        .and_then(|matched| presets.iter().position(|p| p.id == matched.id))
        .unwrap_or(presets.len()) as u32
}

pub fn is_default_or_preset_api_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == tr(Key::SettingsProfileCustomName)
        || trimmed == tr(Key::SettingsProfileAddCustomApi)
        || trimmed == tr(Key::SettingsApiProviderCustom)
        || trimmed == "Custom API"
        || trimmed == "Custom"
    {
        return true;
    }
    api_provider_presets()
        .iter()
        .any(|preset| preset.display_name == trimmed)
}

pub fn extract_url_host(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let (_, rest) = trimmed.split_once("://")?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let hostport = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if let Some(after_open) = hostport.strip_prefix('[') {
        let (ipv6, _) = after_open.split_once(']')?;
        (!ipv6.is_empty()).then_some(ipv6)
    } else {
        let host = hostport.split_once(':').map(|(h, _)| h).unwrap_or(hostport);
        (!host.is_empty()).then_some(host)
    }
}

pub fn is_local_api_base_url(base_url: &str) -> bool {
    let Some(host) = extract_url_host(base_url) else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" {
        return true;
    }
    if let Ok(ipv4) = lower.parse::<std::net::Ipv4Addr>() {
        return ipv4.is_loopback();
    }
    if let Ok(ipv6) = lower.parse::<Ipv6Addr>() {
        return ipv6.is_loopback();
    }
    false
}

pub fn validate_api_base_url(raw: &str) -> Result<String, ()> {
    if raw.contains(['\0', '\r', '\n']) {
        return Err(());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Err(());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(());
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(scheme_lower.as_str(), "http" | "https") {
        return Err(());
    }
    if rest.contains(['?', '#']) {
        return Err(());
    }
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(());
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return Err(());
        };
        if ipv6.parse::<Ipv6Addr>().is_err() {
            return Err(());
        }
        if !tail.is_empty() {
            let Some(port_str) = tail.strip_prefix(':') else {
                return Err(());
            };
            if !port_str.is_empty() && port_str.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return Err(());
            }
        }
    } else {
        let (host, port_opt) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        if host.is_empty() || host.contains(['[', ']']) {
            return Err(());
        }
        if let Some(port_str) = port_opt {
            if port_str.contains(':') {
                return Err(());
            }
            if !port_str.is_empty() && port_str.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return Err(());
            }
        }
    }
    Ok(trimmed.to_string())
}

pub fn parse_optional_temperature(raw: &str) -> Result<Option<f64>, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: f64 = trimmed.parse().map_err(|_| ())?;
    if !value.is_finite() || !(0.0..=2.0).contains(&value) {
        return Err(());
    }
    Ok(Some(value))
}

pub fn parse_optional_max_tokens(raw: &str) -> Result<Option<u32>, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: u32 = trimmed.parse().map_err(|_| ())?;
    if value == 0 {
        return Err(());
    }
    Ok(Some(value))
}

pub fn parse_optional_max_steps(raw: &str) -> Result<Option<u32>, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: u32 = trimmed.parse().map_err(|_| ())?;
    if !(1..=32).contains(&value) {
        return Err(());
    }
    Ok(Some(value))
}

pub fn reasoning_effort_from_index(idx: u32) -> Option<String> {
    match idx {
        1 => Some("low".to_string()),
        2 => Some("medium".to_string()),
        3 => Some("high".to_string()),
        _ => None,
    }
}

pub fn reasoning_effort_to_index(effort: Option<&str>) -> u32 {
    match effort
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("low") => 1,
        Some("medium") => 2,
        Some("high") => 3,
        _ => 0,
    }
}

pub fn localize_api_error_key(code: &str) -> Key {
    match code.trim() {
        "agent.auth_required" => Key::AgentApiErrAuthRequired,
        "agent.rate_limited" => Key::AgentApiErrRateLimited,
        "agent.network_error" => Key::AgentApiErrNetworkError,
        "agent.timeout" => Key::AgentApiErrTimeout,
        "agent.invalid_config" => Key::AgentApiErrInvalidConfig,
        "agent.tools_unsupported" => Key::AgentApiErrToolsUnsupported,
        "agent.protocol_error" => Key::AgentApiErrProtocolError,
        "agent.turn_busy" => Key::AgentErrTurnBusy,
        "agent.approval_expired" => Key::AgentErrApprovalExpired,
        "agent.step_limit" => Key::AgentApiErrStepLimit,
        "agent.cancelled" => Key::AgentApiErrCancelled,
        "agent.closed" => Key::AgentApiErrClosed,
        _ => Key::AgentApiErrProtocolError,
    }
}

pub fn format_api_probe_elapsed(elapsed_ms: u64) -> String {
    format!("{:.2} s", elapsed_ms as f64 / 1000.0)
}

pub fn resolve_api_proxy_for_request(
    proxy: Option<&AgentProxyConfig>,
    base_url: &str,
    process_env: &BTreeMap<String, String>,
    login_proxy_env: &BTreeMap<String, String>,
) -> Result<(AgentProxyMode, Option<String>), Key> {
    let mode_str = proxy
        .map(|p| p.mode.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match mode_str.as_str() {
        "force_direct" | "direct" => Ok((AgentProxyMode::ForceDirect, None)),
        "force_proxy" | "proxy" => {
            let raw = proxy.and_then(|p| p.url.as_deref()).unwrap_or_default();
            let valid =
                validate_proxy_url(raw).map_err(|()| Key::SettingsValidationProxyUrlMissing)?;
            Ok((AgentProxyMode::ForceProxy, Some(valid)))
        }
        _ => {
            let has_proc_proxy = process_env.iter().any(|(k, v)| {
                matches!(
                    k.to_ascii_lowercase().as_str(),
                    "http_proxy" | "https_proxy" | "all_proxy"
                ) && !v.trim().is_empty()
            });
            if has_proc_proxy || is_local_api_base_url(base_url) {
                return Ok((AgentProxyMode::Follow, None));
            }
            let lookup = |name: &str| {
                login_proxy_env.iter().find_map(|(k, v)| {
                    if k.eq_ignore_ascii_case(name) && !v.trim().is_empty() {
                        Some(v.trim().to_string())
                    } else {
                        None
                    }
                })
            };
            let is_https = base_url.trim().to_ascii_lowercase().starts_with("https://");
            let candidate = if is_https {
                lookup("HTTPS_PROXY")
                    .or_else(|| lookup("ALL_PROXY"))
                    .or_else(|| lookup("HTTP_PROXY"))
            } else {
                lookup("HTTP_PROXY").or_else(|| lookup("ALL_PROXY"))
            };
            if let Some(url) = candidate
                && validate_proxy_url(&url).is_ok()
            {
                return Ok((AgentProxyMode::ForceProxy, Some(url)));
            }
            Ok((AgentProxyMode::Follow, None))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileValidationError {
    pub profile_idx: Option<usize>,
    pub message: String,
    pub is_advanced: bool,
}

impl ProfileValidationError {
    pub fn general(message: String) -> Self {
        Self {
            profile_idx: None,
            message,
            is_advanced: false,
        }
    }

    pub fn api(profile_idx: usize, key: Key, is_advanced: bool) -> Self {
        Self {
            profile_idx: Some(profile_idx),
            message: tr(key).to_string(),
            is_advanced,
        }
    }
}

pub fn make_unique_editable_profile_id(
    base: &str,
    profiles: &[EditableProfile],
    preserved_legacy: &[AgentProfile],
) -> String {
    let existing: BTreeSet<&str> = profiles
        .iter()
        .map(EditableProfile::id)
        .chain(preserved_legacy.iter().map(|p| p.id.as_str()))
        .collect();
    let base = base.trim();
    let base = if base.is_empty() { "custom" } else { base };
    if !existing.contains(base) {
        return base.to_string();
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing.contains(candidate.as_str()) {
            return candidate;
        }
        suffix += 1;
    }
}

pub fn format_editable_profile_subtitle(profile: &EditableProfile) -> String {
    match profile {
        EditableProfile::Cli(cli) => format_profile_subtitle(cli),
        EditableProfile::Api(api) => {
            let model = api.model.trim();
            let detail = if !model.is_empty() {
                model
            } else if let Some(host) = extract_url_host(&api.base_url) {
                host
            } else if api.format == "anthropic" {
                tr(Key::SettingsApiFormatAnthropic)
            } else {
                tr(Key::SettingsApiFormatOpenAi)
            };
            format!("{} · {detail}", tr(Key::SettingsProfileModeApi))
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ApiAdvancedText<'a> {
    pub temperature: &'a str,
    pub max_tokens: &'a str,
    pub max_steps: &'a str,
}

#[allow(clippy::too_many_arguments)]
pub fn finalize_all_profiles_for_save(
    profiles: &[EditableProfile],
    preserved_legacy: &[AgentProfile],
    selected_idx: Option<usize>,
    active_env_text: &str,
    active_env_unset_text: &str,
    active_proxy_mode_idx: u32,
    active_proxy_url: &str,
    active_api_advanced: ApiAdvancedText<'_>,
) -> Result<(Vec<AgentProfile>, Vec<ApiAgentProfile>), ProfileValidationError> {
    let mut working = profiles.to_vec();
    if let Some(idx) = selected_idx
        && let Some(active) = working.get_mut(idx)
    {
        if active_proxy_mode_idx == 2 {
            let valid_url =
                validate_proxy_url(active_proxy_url).map_err(|()| ProfileValidationError {
                    profile_idx: Some(idx),
                    message: tr(Key::SettingsValidationProxyUrlMissing).to_string(),
                    is_advanced: false,
                })?;
            let existing_profile = active.proxy().and_then(|p| p.profile.clone());
            active.set_proxy(Some(AgentProxyConfig {
                mode: "force_proxy".to_string(),
                url: Some(valid_url),
                profile: existing_profile,
            }));
        } else {
            let next_proxy =
                build_proxy_for_ui(active_proxy_mode_idx, active_proxy_url, active.proxy());
            active.set_proxy(next_proxy);
        }

        match active {
            EditableProfile::Cli(cli) => {
                cli.env = parse_env_overrides(active_env_text).map_err(|line| {
                    ProfileValidationError::general(fmt1(Key::SettingsValidationEnvInvalid, line))
                })?;
                cli.env_unset = parse_env_unset(active_env_unset_text).map_err(|line| {
                    ProfileValidationError::general(fmt1(
                        Key::SettingsValidationEnvUnsetInvalid,
                        line,
                    ))
                })?;
            }
            EditableProfile::Api(api) => {
                api.temperature = parse_optional_temperature(active_api_advanced.temperature)
                    .map_err(|()| {
                        ProfileValidationError::api(
                            idx,
                            Key::SettingsApiValidationTemperature,
                            true,
                        )
                    })?;
                api.max_tokens = parse_optional_max_tokens(active_api_advanced.max_tokens)
                    .map_err(|()| {
                        ProfileValidationError::api(idx, Key::SettingsApiValidationMaxTokens, true)
                    })?;
                api.max_steps =
                    parse_optional_max_steps(active_api_advanced.max_steps).map_err(|()| {
                        ProfileValidationError::api(idx, Key::SettingsApiValidationMaxSteps, true)
                    })?;
            }
        }
    }

    let mut cli_out = preserved_legacy.to_vec();
    let mut api_out = Vec::new();
    for (idx, item) in working.into_iter().enumerate() {
        match item {
            EditableProfile::Cli(mut profile) => {
                profile.name = profile.name.trim().to_string();
                profile.command = profile.command.trim().to_string();
                if profile.name.is_empty() {
                    return Err(ProfileValidationError {
                        profile_idx: Some(idx),
                        message: tr(Key::SettingsValidationProfileNameMissing).to_string(),
                        is_advanced: false,
                    });
                }
                if profile.command.is_empty() {
                    return Err(ProfileValidationError {
                        profile_idx: Some(idx),
                        message: tr(Key::SettingsValidationProfileCmdMissing).to_string(),
                        is_advanced: false,
                    });
                }
                let adapter =
                    normalize_protocol_adapter(profile.adapter.as_deref()).unwrap_or("acp");
                profile.adapter = Some(adapter.to_string());
                if profile
                    .home_mode
                    .as_deref()
                    .is_none_or(|m| m.trim().is_empty())
                {
                    profile.home_mode = Some("native".to_string());
                }
                if let Some(ref mut proxy) = profile.proxy {
                    let mode_norm = match proxy.mode.trim().to_ascii_lowercase().as_str() {
                        "force_direct" | "direct" => "force_direct",
                        "force_proxy" | "proxy" => "force_proxy",
                        _ => "follow",
                    };
                    proxy.mode = mode_norm.to_string();
                    if mode_norm == "force_proxy" {
                        let valid = validate_proxy_url(proxy.url.as_deref().unwrap_or_default())
                            .map_err(|()| ProfileValidationError {
                                profile_idx: Some(idx),
                                message: tr(Key::SettingsValidationProxyUrlMissing).to_string(),
                                is_advanced: false,
                            })?;
                        proxy.url = Some(valid);
                    } else {
                        proxy.url = None;
                    }
                }
                cli_out.push(profile);
            }
            EditableProfile::Api(mut api) => {
                api.id = api.id.trim().to_string();
                api.name = api.name.trim().to_string();
                api.base_url = api.base_url.trim().to_string();
                api.model = api.model.trim().to_string();
                if api.name.is_empty() {
                    return Err(ProfileValidationError {
                        profile_idx: Some(idx),
                        message: tr(Key::SettingsValidationProfileNameMissing).to_string(),
                        is_advanced: false,
                    });
                }
                if !matches!(api.format.as_str(), "openai" | "anthropic") {
                    api.format = "openai".to_string();
                }
                validate_api_base_url(&api.base_url).map_err(|()| {
                    ProfileValidationError::api(idx, Key::SettingsApiValidationBaseUrl, false)
                })?;
                if api.model.is_empty() || api.model.contains(['\0', '\r', '\n']) {
                    return Err(ProfileValidationError::api(
                        idx,
                        Key::SettingsApiValidationModelMissing,
                        false,
                    ));
                }
                if api
                    .temperature
                    .is_some_and(|v| !v.is_finite() || !(0.0..=2.0).contains(&v))
                {
                    return Err(ProfileValidationError::api(
                        idx,
                        Key::SettingsApiValidationTemperature,
                        true,
                    ));
                }
                if api.max_tokens == Some(0) {
                    return Err(ProfileValidationError::api(
                        idx,
                        Key::SettingsApiValidationMaxTokens,
                        true,
                    ));
                }
                if api.max_steps.is_some_and(|v| !(1..=32).contains(&v)) {
                    return Err(ProfileValidationError::api(
                        idx,
                        Key::SettingsApiValidationMaxSteps,
                        true,
                    ));
                }
                if let Some(ref mut proxy) = api.proxy {
                    let mode_norm = match proxy.mode.trim().to_ascii_lowercase().as_str() {
                        "force_direct" | "direct" => "force_direct",
                        "force_proxy" | "proxy" => "force_proxy",
                        _ => "follow",
                    };
                    proxy.mode = mode_norm.to_string();
                    if mode_norm == "force_proxy" {
                        let valid = validate_proxy_url(proxy.url.as_deref().unwrap_or_default())
                            .map_err(|()| ProfileValidationError {
                                profile_idx: Some(idx),
                                message: tr(Key::SettingsValidationProxyUrlMissing).to_string(),
                                is_advanced: false,
                            })?;
                        proxy.url = Some(valid);
                    } else {
                        proxy.url = None;
                    }
                }
                api_out.push(api);
            }
        }
    }
    Ok((cli_out, api_out))
}

/// 分离可在 UI 编辑的协议配置档与 1.4.0 旧终端配置档（静默保留、不在 UI 暴露）。
pub fn partition_protocol_and_legacy_profiles(
    all: &[AgentProfile],
) -> (Vec<AgentProfile>, Vec<AgentProfile>) {
    let mut protocol = Vec::new();
    let mut legacy = Vec::new();
    for profile in all {
        if let Some(adapter) = normalize_protocol_adapter(profile.adapter.as_deref()) {
            let mut normalized = profile.clone();
            normalized.adapter = Some(adapter.to_string());
            if normalized
                .home_mode
                .as_deref()
                .is_none_or(|m| m.trim().is_empty())
            {
                normalized.home_mode = Some("native".to_string());
            }
            protocol.push(normalized);
        } else {
            legacy.push(profile.clone());
        }
    }
    (protocol, legacy)
}

/// 判断本机检测到的官方协议 CLI 是否已出现在「已配置」列表中（同协议且命令/二进制名/符号链接目标匹配）。
pub fn is_detected_agent_configured(
    agent: &DiscoveredProtocolAgentInfo,
    profiles: &[AgentProfile],
) -> bool {
    let target_adapter = normalize_protocol_adapter(Some(agent.adapter.as_str()));
    let target_exec = std::fs::canonicalize(&agent.executable)
        .unwrap_or_else(|_| Path::new(&agent.executable).to_path_buf());
    profiles.iter().any(|profile| {
        if normalize_protocol_adapter(profile.adapter.as_deref()) != target_adapter {
            return false;
        }
        let cmd = profile.command.trim();
        if cmd.is_empty() {
            return false;
        }
        if cmd == agent.executable || cmd == agent.binary_name {
            return true;
        }
        if Path::new(cmd)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|base| base == agent.binary_name)
        {
            return true;
        }
        if let Ok(resolved) = std::fs::canonicalize(cmd) {
            return resolved == target_exec;
        }
        false
    })
}

/// 将参数数组格式化为单行可编辑字符串；含空白、引号或反斜杠的参数自动加双引号转义。
pub fn format_arguments(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() {
                return "\"\"".to_string();
            }
            let needs_quote = arg
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'));
            if !needs_quote {
                return arg.clone();
            }
            let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 解析单行参数字符串为参数数组（支持空格分隔、单/双引号与反斜杠转义，绝不调用子进程）。
pub fn parse_arguments(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaping = false;
    let mut has_token = false;

    for ch in raw.chars() {
        if escaping {
            current.push(ch);
            escaping = false;
            has_token = true;
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            has_token = true;
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            } else if ch == '\\' {
                escaping = true;
            } else {
                current.push(ch);
            }
            has_token = true;
            continue;
        }
        if ch == '\\' {
            escaping = true;
            has_token = true;
        } else if ch == '\'' {
            in_single = true;
            has_token = true;
        } else if ch == '"' {
            in_double = true;
            has_token = true;
        } else if ch.is_whitespace() {
            if has_token {
                result.push(std::mem::take(&mut current));
                has_token = false;
            }
        } else {
            current.push(ch);
            has_token = true;
        }
    }
    if escaping {
        current.push('\\');
    }
    if has_token {
        result.push(current);
    }
    result
}

pub fn proxy_combo_index(proxy: Option<&AgentProxyConfig>) -> u32 {
    let Some(proxy) = proxy else {
        return 0;
    };
    match proxy.mode.trim().to_ascii_lowercase().as_str() {
        "force_direct" | "direct" => 1,
        "force_proxy" | "proxy" => 2,
        _ => 0,
    }
}

pub fn proxy_url_text(proxy: Option<&AgentProxyConfig>) -> String {
    proxy
        .and_then(|p| p.url.as_deref())
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

pub fn build_proxy_for_ui(
    combo_idx: u32,
    url_raw: &str,
    existing: Option<&AgentProxyConfig>,
) -> Option<AgentProxyConfig> {
    let existing_profile = existing.and_then(|p| p.profile.clone());
    match combo_idx {
        1 => Some(AgentProxyConfig {
            mode: "force_direct".to_string(),
            url: None,
            profile: None,
        }),
        2 => {
            let trimmed = url_raw.trim();
            Some(AgentProxyConfig {
                mode: "force_proxy".to_string(),
                url: (!trimmed.is_empty()).then(|| trimmed.to_string()),
                profile: existing_profile,
            })
        }
        _ => {
            if existing.is_some_and(|p| p.mode == "follow" || p.profile.is_some()) {
                Some(AgentProxyConfig {
                    mode: "follow".to_string(),
                    url: None,
                    profile: existing_profile,
                })
            } else {
                None
            }
        }
    }
}

pub fn validate_proxy_url(raw: &str) -> Result<String, ()> {
    if raw.contains(['\0', '\r', '\n']) {
        return Err(());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Err(());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(());
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(
        scheme_lower.as_str(),
        "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
    ) {
        return Err(());
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(());
    }
    let hostport = match authority.rsplit_once('@') {
        Some((_, hp)) => hp,
        None => authority,
    };
    if hostport.is_empty() {
        return Err(());
    }
    if let Some(after_open) = hostport.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return Err(());
        };
        if ipv6.parse::<Ipv6Addr>().is_err() {
            return Err(());
        }
        if !tail.is_empty() {
            let Some(port_str) = tail.strip_prefix(':') else {
                return Err(());
            };
            if !port_str.is_empty() && port_str.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return Err(());
            }
        }
    } else {
        let (host, port_opt) = match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        };
        if host.is_empty() || host.contains(['[', ']']) {
            return Err(());
        }
        if let Some(port_str) = port_opt {
            if port_str.contains(':') {
                return Err(());
            }
            if !port_str.is_empty() && port_str.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return Err(());
            }
        }
    }
    Ok(trimmed.to_string())
}

pub fn format_env_overrides(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_env_unset(unset: &[String]) -> String {
    unset.join("\n")
}

pub fn parse_env_overrides(raw: &str) -> Result<BTreeMap<String, String>, usize> {
    let mut map = BTreeMap::new();
    for (idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            return Err(idx + 1);
        };
        let key = raw_key.trim();
        if key.is_empty()
            || key.contains(['\0', '\r', '\n'])
            || key.chars().any(char::is_whitespace)
            || raw_val.contains(['\0', '\r', '\n'])
        {
            return Err(idx + 1);
        }
        map.insert(key.to_string(), raw_val.to_string());
    }
    Ok(map)
}

pub fn parse_env_unset(raw: &str) -> Result<Vec<String>, usize> {
    let mut out = Vec::new();
    for (idx, raw_line) in raw.lines().enumerate() {
        let key = raw_line.trim();
        if key.is_empty() {
            continue;
        }
        if key.contains(['=', '\0', '\r', '\n']) || key.chars().any(char::is_whitespace) {
            return Err(idx + 1);
        }
        if !out.iter().any(|existing| existing == key) {
            out.push(key.to_string());
        }
    }
    Ok(out)
}

pub fn format_profile_subtitle(profile: &AgentProfile) -> String {
    let tag = match normalize_protocol_adapter(profile.adapter.as_deref()) {
        Some("codex") => tr(Key::SettingsProfileModeCodex),
        _ => tr(Key::SettingsProfileModeAcp),
    };
    let cmd = profile.command.trim();
    if cmd.is_empty() {
        format!("{tag} · {}", tr(Key::SettingsProfileCommandUnset))
    } else {
        format!("{tag} · {cmd}")
    }
}

/// 保存前严格校验当前选中档与全量协议配置档，并将 1.4.0 旧配置档无损拼回写盘。
#[cfg(test)]
pub fn finalize_profiles_for_save(
    protocol_profiles: &[AgentProfile],
    preserved_legacy: &[AgentProfile],
    selected_idx: Option<usize>,
    active_env_text: &str,
    active_env_unset_text: &str,
    active_proxy_mode_idx: u32,
    active_proxy_url: &str,
) -> Result<Vec<AgentProfile>, String> {
    let mut working = protocol_profiles.to_vec();
    if let Some(idx) = selected_idx
        && let Some(active) = working.get_mut(idx)
    {
        active.env = parse_env_overrides(active_env_text)
            .map_err(|line| fmt1(Key::SettingsValidationEnvInvalid, line))?;
        active.env_unset = parse_env_unset(active_env_unset_text)
            .map_err(|line| fmt1(Key::SettingsValidationEnvUnsetInvalid, line))?;
        if active_proxy_mode_idx == 2 {
            let valid_url = validate_proxy_url(active_proxy_url)
                .map_err(|()| tr(Key::SettingsValidationProxyUrlMissing).to_string())?;
            let existing_profile = active.proxy.as_ref().and_then(|p| p.profile.clone());
            active.proxy = Some(AgentProxyConfig {
                mode: "force_proxy".to_string(),
                url: Some(valid_url),
                profile: existing_profile,
            });
        } else {
            active.proxy = build_proxy_for_ui(
                active_proxy_mode_idx,
                active_proxy_url,
                active.proxy.as_ref(),
            );
        }
    }

    let mut out = preserved_legacy.to_vec();
    out.reserve(working.len());
    for mut profile in working {
        profile.name = profile.name.trim().to_string();
        profile.command = profile.command.trim().to_string();
        if profile.name.is_empty() {
            return Err(tr(Key::SettingsValidationProfileNameMissing).to_string());
        }
        if profile.command.is_empty() {
            return Err(tr(Key::SettingsValidationProfileCmdMissing).to_string());
        }
        let adapter = normalize_protocol_adapter(profile.adapter.as_deref()).unwrap_or("acp");
        profile.adapter = Some(adapter.to_string());
        if profile
            .home_mode
            .as_deref()
            .is_none_or(|m| m.trim().is_empty())
        {
            profile.home_mode = Some("native".to_string());
        }
        if let Some(ref mut proxy) = profile.proxy {
            let mode_norm = match proxy.mode.trim().to_ascii_lowercase().as_str() {
                "force_direct" | "direct" => "force_direct",
                "force_proxy" | "proxy" => "force_proxy",
                _ => "follow",
            };
            proxy.mode = mode_norm.to_string();
            if mode_norm == "force_proxy" {
                let valid = validate_proxy_url(proxy.url.as_deref().unwrap_or_default())
                    .map_err(|()| tr(Key::SettingsValidationProxyUrlMissing).to_string())?;
                proxy.url = Some(valid);
            } else {
                proxy.url = None;
            }
        }
        out.push(profile);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_parse_and_format_support_quotes_spaces_and_escapes() {
        assert_eq!(
            parse_arguments("app-server --stdio"),
            vec!["app-server", "--stdio"]
        );
        assert_eq!(
            parse_arguments(r#"--prompt "hello \"world\"" --tag 'my note' --empty """#),
            vec![
                "--prompt",
                r#"hello "world""#,
                "--tag",
                "my note",
                "--empty",
                ""
            ]
        );
        assert_eq!(parse_arguments("   "), Vec::<String>::new());

        let args = vec![
            "acp".to_string(),
            "--note".to_string(),
            "folder/my note.md".to_string(),
            "a\"b".to_string(),
            "".to_string(),
        ];
        let formatted = format_arguments(&args);
        assert_eq!(parse_arguments(&formatted), args);
    }

    #[test]
    fn env_parsing_validates_format_and_preserves_values_with_equals() {
        let parsed =
            parse_env_overrides("NO_COLOR=1\nTOKEN=abc=def==\n  \nKEY_2=hello world\n").unwrap();
        assert_eq!(parsed.get("NO_COLOR").map(String::as_str), Some("1"));
        assert_eq!(parsed.get("TOKEN").map(String::as_str), Some("abc=def=="));
        assert_eq!(parsed.get("KEY_2").map(String::as_str), Some("hello world"));

        assert_eq!(parse_env_overrides("MISSING_EQ"), Err(1));
        assert_eq!(parse_env_overrides("OK=1\n=empty_key"), Err(2));
        assert_eq!(parse_env_overrides("BAD KEY=1"), Err(1));
        assert_eq!(parse_env_overrides("BAD=val\0nul"), Err(1));
    }

    #[test]
    fn env_unset_parsing_deduplicates_and_rejects_invalid_names() {
        let parsed = parse_env_unset("HTTP_PROXY\n\nHTTPS_PROXY\nHTTP_PROXY\n").unwrap();
        assert_eq!(parsed, vec!["HTTP_PROXY", "HTTPS_PROXY"]);
        assert_eq!(parse_env_unset("FOO=bar"), Err(1));
        assert_eq!(parse_env_unset("GOOD\nBAD NAME"), Err(2));
        assert_eq!(parse_env_unset("BAD\0NAME"), Err(1));
    }

    #[test]
    fn partition_and_finalize_preserve_legacy_profiles_losslessly() {
        let legacy = AgentProfile {
            id: "legacy-term".into(),
            name: "Legacy".into(),
            command: "/bin/sh".into(),
            args: vec!["{guide}".into()],
            adapter: None,
            ..Default::default()
        };
        let codex = AgentProfile {
            id: "codex".into(),
            name: "Codex".into(),
            command: "codex".into(),
            args: vec!["app-server".into(), "--stdio".into()],
            adapter: Some("codex".into()),
            ..Default::default()
        };
        let (proto, preserved) = partition_protocol_and_legacy_profiles(&[legacy.clone(), codex]);
        assert_eq!(proto.len(), 1);
        assert_eq!(proto[0].id, "codex");
        assert_eq!(preserved, vec![legacy]);

        assert!(finalize_profiles_for_save(&proto, &preserved, Some(0), "", "", 2, "  ").is_err());
        let saved = finalize_profiles_for_save(
            &proto,
            &preserved,
            Some(0),
            "FOO=bar",
            "OLD_VAR",
            2,
            "http://127.0.0.1:7890",
        )
        .unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].id, "legacy-term");
        assert_eq!(saved[0].adapter, None);
        assert_eq!(saved[1].id, "codex");
        assert_eq!(saved[1].home_mode.as_deref(), Some("native"));
        assert_eq!(saved[1].env.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(saved[1].env_unset, vec!["OLD_VAR"]);
        assert_eq!(
            saved[1].proxy,
            Some(AgentProxyConfig {
                mode: "force_proxy".into(),
                url: Some("http://127.0.0.1:7890".into()),
                profile: None,
            })
        );
    }

    #[test]
    fn detected_agent_matching_checks_adapter_and_binary_or_path() {
        let detected = DiscoveredProtocolAgentInfo {
            id: "codex".into(),
            display_name: "Codex".into(),
            binary_name: "codex".into(),
            executable: "/usr/local/bin/codex".into(),
            adapter: "codex".into(),
            suggested_args: vec!["app-server".into(), "--stdio".into()],
        };
        let wrong_adapter = AgentProfile {
            id: "p1".into(),
            name: "Codex".into(),
            command: "codex".into(),
            adapter: Some("acp".into()),
            ..Default::default()
        };
        assert!(!is_detected_agent_configured(&detected, &[wrong_adapter]));

        let bare_cmd = AgentProfile {
            id: "p2".into(),
            name: "Codex".into(),
            command: "codex".into(),
            adapter: Some("codex".into()),
            ..Default::default()
        };
        assert!(is_detected_agent_configured(&detected, &[bare_cmd]));

        let abs_cmd = AgentProfile {
            id: "p3".into(),
            name: "Codex".into(),
            command: "/opt/bin/codex".into(),
            adapter: Some("codex".into()),
            ..Default::default()
        };
        assert!(is_detected_agent_configured(&detected, &[abs_cmd]));
    }

    #[test]
    fn protocol_agent_presets_match_single_source_core_list() {
        let core_presets = hortus_config::protocol_agent_presets();
        let ui_presets = ProtocolAgentPreset::all();
        assert_eq!(core_presets.len(), 13);
        assert_eq!(ui_presets.len(), core_presets.len());
        for (ui, core) in ui_presets.iter().zip(core_presets.iter()) {
            assert_eq!(ui.id_base(), core.id);
            assert_eq!(ui.display_name(), core.display_name);
            assert_eq!(ui.command(), core.binary_name);
            assert_eq!(ui.adapter(), core.adapter);
            assert_eq!(ui.args(), core.suggested_args);
            assert_eq!(ProtocolAgentPreset::by_id(core.id), Some(*ui));
        }
        assert_eq!(ProtocolAgentPreset::by_id("unknown-cli"), None);
        for id in [
            "agy",
            "omp",
            "codex",
            "claude-code",
            "opencode",
            "hermes",
            "pi",
            "gemini",
            "copilot",
            "kimi",
            "qwen",
            "goose",
            "kiro",
        ] {
            assert!(ProtocolAgentPreset::by_id(id).is_some(), "missing {id}");
        }
    }

    #[test]
    fn validate_proxy_url_requires_supported_scheme_and_non_empty_host() {
        for valid in [
            "http://127.0.0.1:7890",
            "HTTPS://proxy.example.com:8443/path",
            "socks4://127.0.0.1:1080",
            "socks4a://127.0.0.1:1080",
            "socks5://user:pass@127.0.0.1:1080",
            "SOCKS5H://[::1]:1080",
            "http://proxy.internal",
            "  http://127.0.0.1:7890  ",
        ] {
            assert!(validate_proxy_url(valid).is_ok(), "should accept {valid}");
        }
        for invalid in [
            "",
            "   ",
            "127.0.0.1:7890",
            "ftp://127.0.0.1:21",
            "http://",
            "http://:7890",
            "http://user:pass@",
            "http://[::1",
            "http://[]",
            "http://not-ipv6]/path",
            "http://127.0.0.1:7890 extra",
            "http://127.0.0.1:99999",
            "http://127.0.0.1:0",
            "http://bad:port:123",
            "http://127.0.0.1:7890\n",
        ] {
            assert!(
                validate_proxy_url(invalid).is_err(),
                "should reject {invalid}"
            );
        }
    }

    #[test]
    fn api_helpers_validate_presets_urls_and_all_12_error_keys() {
        assert_eq!(api_provider_presets().len(), 7);
        assert_eq!(
            api_provider_combo_index_for_url("https://api.deepseek.com/v1/"),
            0
        );
        assert_eq!(
            api_provider_combo_index_for_url("https://api.anthropic.com/v1"),
            2
        );
        assert_eq!(
            api_provider_combo_index_for_url("http://127.0.0.1:11434/v1"),
            6
        );
        assert_eq!(
            api_provider_combo_index_for_url("https://custom.example/v1"),
            7
        );
        assert!(is_local_api_base_url("http://127.0.0.1:11434/v1"));
        assert!(is_local_api_base_url("http://localhost:8080/v1"));
        assert!(is_local_api_base_url("http://[::1]:8080/v1"));
        assert!(!is_local_api_base_url("https://api.openai.com/v1"));

        assert!(validate_api_base_url("https://api.deepseek.com/v1").is_ok());
        assert!(validate_api_base_url("http://[::1]:11434/v1").is_ok());
        for bad in [
            "",
            "file:///tmp/x",
            "https://user:pass@api.example.com/v1",
            "https://api.example.com/v1?key=1",
            "https://api.example.com/v1#frag",
            "https://",
        ] {
            assert!(validate_api_base_url(bad).is_err(), "should reject {bad}");
        }

        assert_eq!(parse_optional_temperature(""), Ok(None));
        assert_eq!(parse_optional_temperature("0.7"), Ok(Some(0.7)));
        assert!(parse_optional_temperature("2.5").is_err());
        assert!(parse_optional_temperature("NaN").is_err());
        assert_eq!(parse_optional_max_tokens(""), Ok(None));
        assert!(parse_optional_max_tokens("0").is_err());
        assert_eq!(parse_optional_max_tokens("512"), Ok(Some(512)));
        assert!(parse_optional_max_steps("0").is_err());
        assert!(parse_optional_max_steps("33").is_err());
        assert_eq!(parse_optional_max_steps("16"), Ok(Some(16)));

        assert_eq!(format_api_probe_elapsed(1234), "1.23 s");

        for code in [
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
        ] {
            assert!(!tr(localize_api_error_key(code)).is_empty(), "{code}");
        }
    }
}
