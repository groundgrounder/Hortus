// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent 结构化配置档的表单辅助逻辑：模式/预设/代理/环境变量解析、格式化与保存前校验。

use crate::i18n::{Key, fmt1, tr};
use hortus_config::{AgentProfile, AgentProxyConfig};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructuredAgentPreset {
    Antigravity,
    Omp,
    Codex,
}

impl StructuredAgentPreset {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Antigravity => tr(Key::SettingsPresetAntigravity),
            Self::Omp => tr(Key::SettingsPresetOmp),
            Self::Codex => tr(Key::SettingsPresetCodex),
        }
    }

    pub fn adapter_combo_index(self) -> u32 {
        match self {
            Self::Antigravity | Self::Omp => 1,
            Self::Codex => 2,
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::Omp => "omp",
            Self::Codex => "codex",
        }
    }

    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::Antigravity => &["acp", "--stdio"],
            Self::Omp => &["--mode=acp"],
            Self::Codex => &["app-server", "--stdio"],
        }
    }
}

pub fn adapter_from_combo_index(idx: u32) -> Option<String> {
    match idx {
        1 => Some("acp".to_string()),
        2 => Some("codex".to_string()),
        _ => None,
    }
}

pub fn combo_index_from_adapter(adapter: Option<&str>) -> u32 {
    match adapter
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("acp") => 1,
        Some("codex") => 2,
        _ => 0,
    }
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
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains(['\0', '\r', '\n'])
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(());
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
    let tag = match profile
        .adapter
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("acp") => Some(tr(Key::SettingsProfileModeAcp)),
        Some("codex") => Some(tr(Key::SettingsProfileModeCodex)),
        _ => None,
    };
    let cmd = profile.command.trim();
    match (tag, cmd.is_empty()) {
        (Some(t), false) => format!("{t} · {cmd}"),
        (Some(t), true) => t.to_string(),
        (None, _) => profile.command.clone(),
    }
}

/// 保存前严格校验当前选中档的文本缓冲区与全量配置档，并按实际选中模式清洗字段。
pub fn finalize_profiles_for_save(
    profiles: &[AgentProfile],
    selected_idx: Option<usize>,
    active_env_text: &str,
    active_env_unset_text: &str,
    active_proxy_mode_idx: u32,
    active_proxy_url: &str,
) -> Result<Vec<AgentProfile>, String> {
    let mut out = profiles.to_vec();
    if let Some(idx) = selected_idx
        && let Some(active) = out.get_mut(idx)
        && active.adapter.is_some()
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

    for profile in &mut out {
        if let Some(adapter) = profile.adapter.as_deref() {
            let normalized = adapter.trim().to_ascii_lowercase();
            profile.adapter = Some(normalized);
            if profile.home_mode.is_none() {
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
        } else {
            profile.home_mode = None;
            profile.proxy = None;
            profile.env.clear();
            profile.env_unset.clear();
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_parsing_validates_format_and_preserves_values_with_equals() {
        let parsed =
            parse_env_overrides("NO_COLOR=1\nTOKEN=abc=def==\n  \nKEY_2=hello world\n").unwrap();
        assert_eq!(parsed.get("NO_COLOR").map(String::as_str), Some("1"));
        assert_eq!(parsed.get("TOKEN").map(String::as_str), Some("abc=def=="));
        assert_eq!(
            parsed.get("KEY_2").map(String::as_str),
            Some("hello world")
        );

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
    fn finalize_clears_structured_fields_for_terminal_and_validates_proxy() {
        let terminal = AgentProfile {
            id: "t1".into(),
            name: "Term".into(),
            command: "/bin/sh".into(),
            args: vec!["{guide}".into()],
            adapter: None,
            home_mode: Some("native".into()),
            env: BTreeMap::from([("A".into(), "1".into())]),
            env_unset: vec!["B".into()],
            proxy: Some(AgentProxyConfig {
                mode: "force_direct".into(),
                url: None,
                profile: None,
            }),
        };
        let cleaned = finalize_profiles_for_save(&[terminal], Some(0), "", "", 0, "").unwrap();
        assert_eq!(cleaned[0].home_mode, None);
        assert!(cleaned[0].env.is_empty());
        assert!(cleaned[0].env_unset.is_empty());
        assert_eq!(cleaned[0].proxy, None);

        let structured = AgentProfile {
            id: "s1".into(),
            name: "ACP".into(),
            command: "agy".into(),
            args: vec!["acp".into(), "--stdio".into()],
            adapter: Some("acp".into()),
            ..Default::default()
        };
        assert!(
            finalize_profiles_for_save(
                std::slice::from_ref(&structured),
                Some(0),
                "",
                "",
                2,
                "  "
            )
            .is_err()
        );
        let saved = finalize_profiles_for_save(
            &[structured],
            Some(0),
            "FOO=bar",
            "OLD_VAR",
            2,
            "http://127.0.0.1:7890",
        )
        .unwrap();
        assert_eq!(saved[0].home_mode.as_deref(), Some("native"));
        assert_eq!(saved[0].env.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(saved[0].env_unset, vec!["OLD_VAR"]);
        assert_eq!(
            saved[0].proxy,
            Some(AgentProxyConfig {
                mode: "force_proxy".into(),
                url: Some("http://127.0.0.1:7890".into()),
                profile: None,
            })
        );
    }
}
