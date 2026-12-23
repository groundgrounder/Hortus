// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 协议桥接纯函数：将 `hortus-config` 结构化配置档与宿主上下文转换为 `hortus-agent` `SessionConfig`，
//! 并提供可注入的 `RuntimeFactory` 接缝以支持离线确定性 Mock 测试。

use crate::i18n::{Key, fmt1, tr};
use crate::terminal::process::PROXY_ENV_KEYS;
use hortus_agent::{
    Adapter, AgentRuntime, ErrorCode, HomeMode, McpServer, PermissionMode, ProxyEndpoint,
    ProxyPolicy, RuntimeError, SessionConfig,
};
use hortus_config::{AgentProfile, AgentProxyConfig};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

/// 协议运行时工厂接缝：生产环境默认创建真实子进程运行时，单测可注入离线 Mock 传输。
pub trait RuntimeFactory: Send + Sync {
    fn build(&self) -> AgentRuntime;
}

/// 生产默认运行时工厂：复用 `hortus_agent::AgentRuntime::new()`（基于 `ProcessTransport`）。
pub struct ProcessRuntimeFactory;

impl RuntimeFactory for ProcessRuntimeFactory {
    fn build(&self) -> AgentRuntime {
        AgentRuntime::new()
    }
}

pub fn parse_profile_adapter(raw: Option<&str>) -> Option<Adapter> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("acp") => Some(Adapter::Acp),
        Some("codex") => Some(Adapter::Codex),
        _ => None,
    }
}

pub fn adapter_name(adapter: Adapter) -> &'static str {
    match adapter {
        Adapter::Acp => "acp",
        Adapter::Codex => "codex",
    }
}

pub fn is_structured_profile(profile: &AgentProfile) -> bool {
    parse_profile_adapter(profile.adapter.as_deref()).is_some()
}

pub fn resolve_proxy_policy(proxy: Option<&AgentProxyConfig>) -> Result<ProxyPolicy, String> {
    let Some(proxy) = proxy else {
        return Ok(ProxyPolicy::Follow);
    };
    match proxy.mode.trim().to_ascii_lowercase().as_str() {
        "" | "follow" => Ok(ProxyPolicy::Follow),
        "force_direct" | "direct" => Ok(ProxyPolicy::ForceDirect),
        "force_proxy" | "proxy" => {
            let raw = proxy.url.as_deref().unwrap_or_default();
            let valid = crate::settings::agent_profile_form::validate_proxy_url(raw)
                .map_err(|()| tr(Key::AgentErrProxyUrlMissing).to_string())?;
            Ok(ProxyPolicy::ForceProxy(ProxyEndpoint::new(valid)))
        }
        _ => Err(fmt1(Key::AgentErrInvalidConfig, "proxy_mode")),
    }
}

/// 组装 `hortus-agent` 会话配置：自动注入登录 `PATH`（不覆盖用户显式 `PATH`）、
/// `ProxyPolicy::Follow` 下按需回落登录 Shell 代理变量（尊重进程环境与用户配置），并挂载内置 `hortus` stdio MCP。
#[cfg(test)]
pub fn build_session_config(
    profile: &AgentProfile,
    resolved_executable: Option<&str>,
    vault_root: &str,
    effective_path: &str,
    hortus_cli_command: &str,
    permission_mode: PermissionMode,
) -> Result<SessionConfig, String> {
    let empty_proxy = BTreeMap::new();
    build_session_config_with_proxy_fallback(
        profile,
        resolved_executable,
        vault_root,
        effective_path,
        &empty_proxy,
        &current_process_proxy_env(),
        hortus_cli_command,
        permission_mode,
    )
}

pub fn current_process_proxy_env() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(key, value)| {
            let key = key.to_str()?;
            if !PROXY_ENV_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key)) {
                return None;
            }
            let value = value.to_str()?.trim();
            (!value.is_empty()).then(|| (key.to_string(), value.to_string()))
        })
        .collect()
}

// 仅读取桌面本地手动配置。无可用 schema 或 PAC 自动模式时不发起探测。
fn desktop_proxy_env() -> BTreeMap<String, String> {
    use gtk4::gio::{Settings, SettingsSchemaSource, prelude::*};
    let mut env = BTreeMap::new();
    let Some(source) = SettingsSchemaSource::default() else {
        return env;
    };
    let root = "org.gnome.system.proxy";
    let Some(schema) = source.lookup(root, true) else {
        return env;
    };
    if !schema.has_key("mode") {
        return env;
    }
    let settings = Settings::new(root);
    if settings.string("mode") != "manual" {
        return env;
    }
    for (kind, key, scheme) in [
        ("http", "http_proxy", "http"),
        ("https", "https_proxy", "http"),
        ("socks", "all_proxy", "socks5"),
    ] {
        let name = format!("{root}.{kind}");
        let Some(schema) = source.lookup(&name, true) else {
            continue;
        };
        if !schema.has_key("host") || !schema.has_key("port") {
            continue;
        }
        let child = Settings::new(&name);
        let raw = child.string("host");
        let host = raw.trim();
        let port = child.int("port");
        if host.is_empty()
            || host.contains(['@', '/', '\r', '\n', ' '])
            || !(1..=65535).contains(&port)
        {
            continue;
        }
        let host = if host.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("[{host}]")
        } else {
            host.into()
        };
        env.insert(key.into(), format!("{scheme}://{host}:{port}"));
    }
    if !env.is_empty() && schema.has_key("ignore-hosts") {
        let ignored = settings.strv("ignore-hosts");
        env.insert(
            "no_proxy".into(),
            ignored
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    env
}

pub(crate) fn proxy_fallback(
    process: &BTreeMap<String, String>,
    login: &BTreeMap<String, String>,
    desktop: impl FnOnce() -> BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    if process.iter().chain(login).any(|(k, v)| {
        PROXY_ENV_KEYS.iter().any(|p| k.eq_ignore_ascii_case(p)) && !v.trim().is_empty()
    }) {
        login.clone()
    } else {
        desktop()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_session_config_with_proxy_fallback(
    profile: &AgentProfile,
    resolved_executable: Option<&str>,
    vault_root: &str,
    effective_path: &str,
    login_proxy_env: &BTreeMap<String, String>,
    process_env: &BTreeMap<String, String>,
    hortus_cli_command: &str,
    permission_mode: PermissionMode,
) -> Result<SessionConfig, String> {
    let adapter = parse_profile_adapter(profile.adapter.as_deref())
        .ok_or_else(|| fmt1(Key::AgentErrInvalidConfig, "adapter"))?;
    let raw_command = profile.command.trim();
    if raw_command.is_empty() || raw_command.contains('\0') {
        return Err(fmt1(Key::AgentErrInvalidConfig, "command"));
    }
    let command = resolved_executable
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(raw_command));
    let args: Vec<OsString> = profile.args.iter().map(OsString::from).collect();
    let proxy = resolve_proxy_policy(profile.proxy.as_ref())?;

    let mut env = profile.environment_overrides();
    let user_touches_path =
        profile.env.contains_key("PATH") || profile.env_unset.iter().any(|k| k == "PATH");
    if !user_touches_path && !effective_path.trim().is_empty() {
        env.insert(OsString::from("PATH"), Some(OsString::from(effective_path)));
    }

    if matches!(proxy, ProxyPolicy::Follow) {
        let fallback = proxy_fallback(process_env, login_proxy_env, desktop_proxy_env);
        for inherited in process_env.keys() {
            if PROXY_ENV_KEYS
                .iter()
                .any(|k| inherited.eq_ignore_ascii_case(k))
                && profile
                    .env
                    .keys()
                    .chain(profile.env_unset.iter())
                    .any(|k| k.eq_ignore_ascii_case(inherited))
            {
                env.entry(OsString::from(inherited)).or_insert(None);
            }
        }
        for key in PROXY_ENV_KEYS {
            let user_touches = profile
                .env
                .keys()
                .chain(profile.env_unset.iter())
                .any(|k| k.eq_ignore_ascii_case(key));
            if user_touches {
                continue;
            }
            let process_has_value = process_env
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case(key) && !v.trim().is_empty());
            if process_has_value {
                continue;
            }
            if let Some(val) = fallback
                .get(key)
                .map(|v| v.trim())
                .filter(|v| !v.is_empty() && !v.contains(['\0', '\r', '\n']))
            {
                env.insert(OsString::from(key), Some(OsString::from(val)));
            }
        }
    }

    let mcp_cmd = hortus_cli_command.trim();
    let mcp = if mcp_cmd.is_empty() {
        Vec::new()
    } else {
        vec![McpServer::Stdio {
            name: "hortus".to_string(),
            command: PathBuf::from(mcp_cmd),
            args: vec![
                OsString::from("mcp"),
                OsString::from("--vault"),
                OsString::from(vault_root),
            ],
            env: BTreeMap::new(),
        }]
    };

    Ok(SessionConfig {
        adapter,
        command,
        args,
        cwd: PathBuf::from(vault_root),
        env,
        proxy,
        home_mode: HomeMode::Native,
        permission_mode,
        mcp,
    })
}

/// 组装设置页显式「测试连接」探针配置：强制使用中立临时工作目录且不挂载 `hortus mcp`。
pub fn build_probe_session_config(
    profile: &AgentProfile,
    resolved_executable: Option<&str>,
    effective_path: &str,
    login_proxy_env: &BTreeMap<String, String>,
    process_env: &BTreeMap<String, String>,
) -> Result<SessionConfig, String> {
    let neutral_cwd = std::env::temp_dir().to_string_lossy().into_owned();
    build_session_config_with_proxy_fallback(
        profile,
        resolved_executable,
        &neutral_cwd,
        effective_path,
        login_proxy_env,
        process_env,
        "",
        PermissionMode::Interactive,
    )
}

/// 将 `hortus-agent` 错误模型映射为克制的本地化界面提示；绝不输出敏感环境变量或代理凭据。
pub fn localize_runtime_error(err: &RuntimeError) -> String {
    match err.code {
        ErrorCode::UnsupportedCapability if err.stage == "acp_read_only" => {
            tr(Key::AgentErrUnsupportedReadOnly).to_string()
        }
        ErrorCode::UnsupportedCapability => tr(Key::AgentErrUnsupportedCapability).to_string(),
        ErrorCode::ResumeUnavailable => tr(Key::AgentErrResumeUnavailable).to_string(),
        ErrorCode::SpawnFailed => tr(Key::AgentErrSpawnFailed).to_string(),
        ErrorCode::Timeout => tr(Key::AgentErrTimeout).to_string(),
        ErrorCode::TransportClosed => tr(Key::AgentErrTransportClosed).to_string(),
        ErrorCode::TurnBusy => tr(Key::AgentErrTurnBusy).to_string(),
        ErrorCode::ApprovalExpired => tr(Key::AgentErrApprovalExpired).to_string(),
        ErrorCode::InvalidInput => tr(Key::AgentInvalidInput).to_string(),
        ErrorCode::InvalidConfig => fmt1(Key::AgentErrInvalidConfig, err.stage),
        ErrorCode::ProtocolError if err.stage == "auth_required" => {
            tr(Key::AgentErrAuthRequired).to_string()
        }
        ErrorCode::ProtocolError if err.stage == "codex_network" => {
            tr(Key::AgentErrCodexNetwork).to_string()
        }
        ErrorCode::ProtocolError | ErrorCode::InvalidFrame | ErrorCode::QueueFull => {
            fmt1(Key::AgentErrProtocol, err.stage)
        }
    }
}

/// 判断运行时错误是否适合向用户展示内联「重试连接」按钮。
pub fn is_retryable_runtime_error(err: &RuntimeError) -> bool {
    matches!(
        err.code,
        ErrorCode::SpawnFailed | ErrorCode::Timeout | ErrorCode::TransportClosed
    ) || (err.code == ErrorCode::ProtocolError
        && (err.stage == "codex_network"
            || (err.stage == "initialize" && err.protocol_code == Some(-32000))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_session_config_injects_path_mcp_and_respects_user_path_override() {
        let profile = AgentProfile {
            id: "acp-1".into(),
            name: "ACP".into(),
            command: "agy".into(),
            args: vec!["acp".into(), "--stdio".into()],
            adapter: Some("acp".into()),
            home_mode: Some("native".into()),
            env: BTreeMap::from([("SECRET_TOKEN".into(), "top-secret-value".into())]),
            env_unset: vec!["DROP_ME".into()],
            proxy: Some(AgentProxyConfig {
                mode: "force_proxy".into(),
                url: Some("http://user:pass@127.0.0.1:7890".into()),
                profile: None,
            }),
        };

        let cfg = build_session_config(
            &profile,
            Some("/usr/local/bin/agy"),
            "/tmp/my-folder",
            "/usr/local/bin:/usr/bin",
            "/opt/hortus/bin/hortus",
            PermissionMode::Interactive,
        )
        .unwrap();

        assert_eq!(cfg.adapter, Adapter::Acp);
        assert_eq!(cfg.command, PathBuf::from("/usr/local/bin/agy"));
        assert_eq!(
            cfg.args,
            vec![OsString::from("acp"), OsString::from("--stdio")]
        );
        assert_eq!(cfg.cwd, PathBuf::from("/tmp/my-folder"));
        assert_eq!(
            cfg.env.get(&OsString::from("PATH")),
            Some(&Some(OsString::from("/usr/local/bin:/usr/bin")))
        );
        assert_eq!(cfg.env.get(&OsString::from("DROP_ME")), Some(&None));
        assert_eq!(cfg.mcp.len(), 1);
        let McpServer::Stdio {
            name,
            command,
            args,
            env,
        } = &cfg.mcp[0];
        assert_eq!(name, "hortus");
        assert_eq!(command, &PathBuf::from("/opt/hortus/bin/hortus"));
        assert_eq!(
            args,
            &vec![
                OsString::from("mcp"),
                OsString::from("--vault"),
                OsString::from("/tmp/my-folder"),
            ]
        );
        assert!(env.is_empty());

        // Explicit PATH in profile.env must not be overwritten.
        let mut custom_path = profile.clone();
        custom_path.env.insert("PATH".into(), "/custom/bin".into());
        let cfg2 = build_session_config(
            &custom_path,
            None,
            "/tmp/my-folder",
            "/usr/local/bin:/usr/bin",
            "hortus",
            PermissionMode::AutoApprove,
        )
        .unwrap();
        assert_eq!(
            cfg2.env.get(&OsString::from("PATH")),
            Some(&Some(OsString::from("/custom/bin")))
        );
    }

    #[test]
    fn localize_runtime_error_never_leaks_credentials_and_handles_acp_readonly() {
        let ro_err = RuntimeError::new(ErrorCode::UnsupportedCapability, "acp_read_only");
        let ro_msg = localize_runtime_error(&ro_err);
        assert!(!ro_msg.is_empty());

        let missing_proxy = AgentProxyConfig {
            mode: "force_proxy".into(),
            url: Some("  ".into()),
            profile: None,
        };
        assert!(resolve_proxy_policy(Some(&missing_proxy)).is_err());

        let codex_net = RuntimeError::new(ErrorCode::ProtocolError, "codex_network");
        let codex_msg = localize_runtime_error(&codex_net);
        assert!(codex_msg.contains("Codex"));
        assert!(!codex_msg.contains("http://") && !codex_msg.contains("pass"));
        assert!(is_retryable_runtime_error(&codex_net));
        assert!(!is_retryable_runtime_error(&RuntimeError::new(
            ErrorCode::TurnBusy,
            "submit"
        )));
    }

    #[test]
    fn proxy_follow_uses_login_shell_fallback_and_respects_process_and_profile_overrides() {
        let mut profile = AgentProfile {
            id: "codex-1".into(),
            name: "Codex".into(),
            command: "codex".into(),
            args: vec!["app-server".into(), "--stdio".into()],
            adapter: Some("codex".into()),
            home_mode: Some("native".into()),
            env: BTreeMap::from([("HTTP_PROXY".into(), "http://127.0.0.1:9000".into())]),
            env_unset: vec!["ALL_PROXY".into()],
            proxy: Some(AgentProxyConfig {
                mode: "follow".into(),
                url: None,
                profile: None,
            }),
        };
        let login_proxy = BTreeMap::from([
            ("HTTP_PROXY".into(), "http://127.0.0.1:7890".into()),
            ("HTTPS_PROXY".into(), "http://127.0.0.1:7890".into()),
            ("ALL_PROXY".into(), "socks5://127.0.0.1:7891".into()),
            ("https_proxy".into(), "http://127.0.0.1:7890".into()),
            ("NO_PROXY".into(), "localhost,.corp".into()),
        ]);
        let process_env = BTreeMap::from([("https_proxy".into(), "http://127.0.0.1:8888".into())]);

        let cfg = build_session_config_with_proxy_fallback(
            &profile,
            None,
            "/tmp/vault",
            "/usr/bin",
            &login_proxy,
            &process_env,
            "",
            PermissionMode::Interactive,
        )
        .expect("follow config");

        // Explicit profile.env wins over login shell fallback.
        assert_eq!(
            cfg.env.get(&OsString::from("HTTP_PROXY")),
            Some(&Some(OsString::from("http://127.0.0.1:9000")))
        );
        // Explicit profile.env_unset wins over login shell fallback.
        assert_eq!(cfg.env.get(&OsString::from("ALL_PROXY")), Some(&None));
        // The lowercase process override covers uppercase login keys too.
        assert!(!cfg.env.contains_key(&OsString::from("HTTPS_PROXY")));
        assert_eq!(
            cfg.env.get(&OsString::from("NO_PROXY")),
            Some(&Some(OsString::from("localhost,.corp")))
        );
        // Present in GUI process env -> NOT overridden by login shell fallback.
        assert!(!cfg.env.contains_key(&OsString::from("https_proxy")));

        // ForceDirect must not inject login shell proxy fallback.
        profile.proxy = Some(AgentProxyConfig {
            mode: "force_direct".into(),
            url: None,
            profile: None,
        });
        let direct_cfg = build_session_config_with_proxy_fallback(
            &profile,
            None,
            "/tmp/vault",
            "/usr/bin",
            &login_proxy,
            &BTreeMap::new(),
            "",
            PermissionMode::Interactive,
        )
        .expect("direct config");
        assert!(!direct_cfg.env.contains_key(&OsString::from("HTTPS_PROXY")));
        assert!(!direct_cfg.env.contains_key(&OsString::from("NO_PROXY")));
    }

    #[test]
    fn auth_required_maps_to_login_guidance_and_is_not_retryable() {
        let auth_err =
            RuntimeError::protocol(ErrorCode::ProtocolError, "auth_required", Some(-32000));
        let msg = localize_runtime_error(&auth_err);
        assert_eq!(msg, tr(Key::AgentErrAuthRequired));
        assert!(!is_retryable_runtime_error(&auth_err));
        assert_eq!(
            crate::i18n::localize_core_error_for(crate::i18n::Lang::En, "agent.auth_required"),
            "Authentication required. Sign in with this CLI tool first."
        );
        assert_eq!(
            crate::i18n::localize_core_error_for(crate::i18n::Lang::ZhHans, "agent.auth_required"),
            "需要登录认证，请先在该命令行工具中完成登录。"
        );
    }

    #[test]
    fn build_probe_session_config_uses_neutral_cwd_no_mcp_and_validates_proxy() {
        let mut profile = AgentProfile {
            id: "acp-probe".into(),
            name: "Probe".into(),
            command: "agy".into(),
            args: vec!["acp".into(), "--stdio".into()],
            adapter: Some("acp".into()),
            home_mode: Some("native".into()),
            proxy: Some(AgentProxyConfig {
                mode: "follow".into(),
                url: None,
                profile: None,
            }),
            ..Default::default()
        };
        let login_proxy = BTreeMap::from([("HTTPS_PROXY".into(), "http://127.0.0.1:7890".into())]);
        let cfg = build_probe_session_config(
            &profile,
            Some("/usr/local/bin/agy"),
            "/usr/local/bin:/usr/bin",
            &login_proxy,
            &BTreeMap::new(),
        )
        .expect("probe config");
        assert_eq!(cfg.cwd, std::env::temp_dir());
        assert_eq!(cfg.permission_mode, PermissionMode::Interactive);
        assert!(cfg.mcp.is_empty());
        assert_eq!(
            cfg.env.get(&OsString::from("HTTPS_PROXY")),
            Some(&Some(OsString::from("http://127.0.0.1:7890")))
        );

        // Missing scheme / host must be rejected.
        profile.proxy = Some(AgentProxyConfig {
            mode: "force_proxy".into(),
            url: Some("127.0.0.1:7890".into()),
            profile: None,
        });
        assert!(
            build_probe_session_config(
                &profile,
                None,
                "/usr/bin",
                &BTreeMap::new(),
                &BTreeMap::new(),
            )
            .is_err()
        );
    }
}
