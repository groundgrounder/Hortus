//! CLI Agent presets, executable resolution, guide management, and launch preparation.

use crate::api_agent;
use crate::atomic_io::{
    atomic_write, prune_launch_guides, set_array, set_value, write_launch_guide,
};
use crate::{AGENT_GUIDE, Store};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct AgentLaunch {
    pub executable: String,
    pub args: Vec<String>,
}

/// 单个命名 Agent 配置档；对应 `config.toml` 中的 `[[agent.profiles]]`。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_mode: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_unset: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<AgentProxyConfig>,
}

impl AgentProfile {
    /// When a key appears in both TOML fields, the explicit removal takes precedence.
    pub fn environment_overrides(
        &self,
    ) -> BTreeMap<std::ffi::OsString, Option<std::ffi::OsString>> {
        self.env
            .iter()
            .map(|(key, value)| (key.into(), Some(value.into())))
            .chain(self.env_unset.iter().map(|key| (key.into(), None)))
            .collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AgentProxyConfig {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// 自定义命令启动 Agent 的内核规格；多行指南写入缓存只读文件并通过环境变量注入。
#[derive(Clone, Debug, PartialEq)]
pub struct CustomAgentLaunch {
    pub executable: String,
    pub args: Vec<String>,
    pub guide_file: String,
    pub path: String,
}

pub(super) const CUSTOM_AGENT_HISTORY_LIMIT: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct AgentCommandStatus {
    pub available: bool,
    pub executable: Option<String>,
    pub error: Option<String>,
}

/// 内置 Agent 预设：只描述命令名与交互启动参数，不执行任何文件。
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPreset {
    pub id: &'static str,
    pub display_name: &'static str,
    pub binary_name: &'static str,
    pub suggested_args: &'static [&'static str],
}

/// 设置界面按此顺序展示；参数都可被用户修改后保存。
pub const AGENT_PRESETS: &[AgentPreset] = &[
    AgentPreset {
        id: "omp",
        display_name: "OMP",
        binary_name: "omp",
        suggested_args: &["--append-system-prompt={guide}"],
    },
    AgentPreset {
        id: "codex",
        display_name: "Codex",
        binary_name: "codex",
        suggested_args: &["{guide}"],
    },
    AgentPreset {
        id: "claude",
        display_name: "Claude Code",
        binary_name: "claude",
        suggested_args: &["--append-system-prompt", "{guide}"],
    },
    AgentPreset {
        id: "gemini",
        display_name: "Gemini CLI",
        binary_name: "gemini",
        suggested_args: &["-i", "{guide}"],
    },
    AgentPreset {
        id: "opencode",
        display_name: "opencode",
        binary_name: "opencode",
        suggested_args: &["--prompt", "{guide}"],
    },
    AgentPreset {
        id: "aider",
        display_name: "Aider",
        binary_name: "aider",
        suggested_args: &["--message", "{guide}"],
    },
    AgentPreset {
        id: "goose",
        display_name: "Goose",
        binary_name: "goose",
        suggested_args: &["run", "--text", "{guide}"],
    },
];

/// 本机实际存在的预设 Agent；`executable` 已规范化为绝对路径。
#[derive(Clone, Debug, PartialEq)]
pub struct DiscoveredAgent {
    pub id: String,
    pub display_name: String,
    pub binary_name: String,
    pub executable: String,
    pub suggested_args: Vec<String>,
}

/// A protocol CLI preset that can open a native Agent session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProtocolPreset {
    pub id: &'static str,
    pub display_name: &'static str,
    pub binary_name: &'static str,
    pub adapter: &'static str,
    pub suggested_args: &'static [&'static str],
}

pub const AGENT_PROTOCOL_PRESETS: &[AgentProtocolPreset] = &[
    AgentProtocolPreset {
        id: "agy",
        display_name: "Antigravity CLI",
        binary_name: "agy",
        adapter: "acp",
        suggested_args: &["acp", "--stdio"],
    },
    AgentProtocolPreset {
        id: "omp",
        display_name: "OMP",
        binary_name: "omp",
        adapter: "acp",
        suggested_args: &["--mode=acp"],
    },
    AgentProtocolPreset {
        id: "codex",
        display_name: "Codex",
        binary_name: "codex",
        adapter: "codex",
        suggested_args: &["app-server", "--stdio"],
    },
    AgentProtocolPreset {
        id: "claude-code",
        display_name: "Claude Code",
        binary_name: "claude-agent-acp",
        adapter: "acp",
        suggested_args: &[],
    },
    AgentProtocolPreset {
        id: "opencode",
        display_name: "OpenCode",
        binary_name: "opencode",
        adapter: "acp",
        suggested_args: &["acp"],
    },
    AgentProtocolPreset {
        id: "hermes",
        display_name: "Hermes",
        binary_name: "hermes",
        adapter: "acp",
        suggested_args: &["acp"],
    },
    AgentProtocolPreset {
        id: "pi",
        display_name: "Pi",
        binary_name: "pi-acp",
        adapter: "acp",
        suggested_args: &[],
    },
    AgentProtocolPreset {
        id: "gemini",
        display_name: "Gemini CLI",
        binary_name: "gemini",
        adapter: "acp",
        suggested_args: &["--acp"],
    },
    AgentProtocolPreset {
        id: "copilot",
        display_name: "GitHub Copilot",
        binary_name: "copilot",
        adapter: "acp",
        suggested_args: &["--acp"],
    },
    AgentProtocolPreset {
        id: "kimi",
        display_name: "Kimi CLI",
        binary_name: "kimi",
        adapter: "acp",
        suggested_args: &["acp"],
    },
    AgentProtocolPreset {
        id: "qwen",
        display_name: "Qwen Code",
        binary_name: "qwen",
        adapter: "acp",
        suggested_args: &["--acp"],
    },
    AgentProtocolPreset {
        id: "goose",
        display_name: "Goose",
        binary_name: "goose",
        adapter: "acp",
        suggested_args: &["acp"],
    },
    AgentProtocolPreset {
        id: "kiro",
        display_name: "Kiro CLI",
        binary_name: "kiro-cli",
        adapter: "acp",
        suggested_args: &["acp"],
    },
];

pub fn protocol_agent_presets() -> &'static [AgentProtocolPreset] {
    AGENT_PROTOCOL_PRESETS
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredProtocolAgent {
    pub id: String,
    pub display_name: String,
    pub binary_name: String,
    pub executable: String,
    pub adapter: String,
    pub suggested_args: Vec<String>,
}

/// 有效指南及其来源，供设置界面审阅、覆盖和恢复。
#[derive(Clone, Debug, PartialEq)]
pub struct GuideState {
    pub text: String,
    pub overridden: bool,
    pub path: String,
    pub default_text: String,
}

/// 与 `agent_launch` 一致的结构校验；不解析可执行文件，也不读取指南。
pub(crate) fn validate_agent_template(command: &str, args: &[String]) -> Result<(), &'static str> {
    validate_agent_command(command, args, true)
}

pub(crate) fn validate_agent_command(
    command: &str,
    args: &[String],
    needs_guide: bool,
) -> Result<(), &'static str> {
    if command.trim().is_empty() {
        return Err("agent.command_missing");
    }
    if needs_guide && !args.iter().any(|argument| argument.contains("{guide}")) {
        return Err("agent.guide_missing");
    }
    if command.contains('\0') || args.iter().any(|argument| argument.contains('\0')) {
        return Err("agent.invalid_argument");
    }
    if command.contains('/') && !Path::new(command).is_absolute() {
        return Err("agent.command_not_absolute");
    }
    Ok(())
}

pub(crate) fn resolve_custom_agent_shell(env_shell: Option<&str>) -> String {
    #[cfg(target_os = "macos")]
    const FALLBACK_SHELL: &str = "/bin/zsh";
    #[cfg(not(target_os = "macos"))]
    const FALLBACK_SHELL: &str = "/bin/sh";

    env_shell
        .map(str::trim)
        .filter(|value| {
            let path = Path::new(value);
            path.is_absolute() && verified_executable(path).is_ok()
        })
        .map(str::to_string)
        .unwrap_or_else(|| FALLBACK_SHELL.to_string())
}

pub(crate) fn set_profile_position(table: &mut toml_edit::Table, position: usize) {
    table.set_position(position);
    // 档内子表要跟随所属配置档输出，否则 TOML 会将其关联到前一个同名数组表。
    for (_, item) in table.iter_mut() {
        match item {
            toml_edit::Item::Table(child) => set_profile_position(child, position),
            toml_edit::Item::ArrayOfTables(children) => {
                for child in children.iter_mut() {
                    set_profile_position(child, position);
                }
            }
            _ => {}
        }
    }
}

pub(super) fn update_profile_extensions(entry: &mut toml_edit::Table, profile: &AgentProfile) {
    fn set_optional(table: &mut dyn toml_edit::TableLike, key: &str, value: Option<&str>) {
        if table.get(key).and_then(toml_edit::Item::as_str) == value {
            return;
        }
        if let Some(value) = value {
            set_value(table, key, toml_edit::Value::from(value));
        } else {
            table.remove(key);
        }
    }

    fn subtable<'a>(
        entry: &'a mut toml_edit::Table,
        key: &str,
    ) -> &'a mut dyn toml_edit::TableLike {
        if !entry.get(key).is_some_and(toml_edit::Item::is_table_like) {
            entry[key] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        entry[key].as_table_like_mut().unwrap()
    }

    let previous = RawProfileExtensions::from_table(entry).into_profile(&mut Vec::new());
    if previous.adapter != profile.adapter {
        set_optional(entry, "adapter", profile.adapter.as_deref());
    }
    if previous.home_mode != profile.home_mode {
        set_optional(entry, "home_mode", profile.home_mode.as_deref());
    }
    if previous.env_unset != profile.env_unset {
        if profile.env_unset.is_empty() {
            entry.remove("env_unset");
        } else {
            set_array(entry, "env_unset", &profile.env_unset);
        }
    }
    if previous.env != profile.env {
        if profile.env.is_empty() {
            entry.remove("env");
        } else {
            let env = subtable(entry, "env");
            for key in previous
                .env
                .keys()
                .filter(|key| !profile.env.contains_key(*key))
            {
                env.remove(key);
            }
            for (key, value) in &profile.env {
                set_optional(env, key, Some(value));
            }
        }
    }
    if previous.proxy != profile.proxy {
        if let Some(proxy) = &profile.proxy {
            let table = subtable(entry, "proxy");
            set_optional(table, "mode", Some(&proxy.mode));
            set_optional(table, "url", proxy.url.as_deref());
            set_optional(table, "profile", proxy.profile.as_deref());
        } else {
            entry.remove("proxy");
        }
    }
}

pub(crate) fn update_agent_profiles(table: &mut toml_edit::Table, profiles: &[AgentProfile]) {
    fn profile_id(entry: &toml_edit::Table) -> Option<&str> {
        entry
            .get("id")
            .and_then(toml_edit::Item::as_str)
            .map(str::trim)
    }

    let original = table
        .get_mut("profiles")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    let reordered = original
        .iter()
        .map(profile_id)
        .ne(profiles.iter().map(|profile| Some(profile.id.as_str())));
    let positions: Vec<_> = original
        .iter()
        .filter_map(toml_edit::Table::position)
        .collect();
    let mut by_id = BTreeMap::new();
    for entry in original {
        if let Some(id) = profile_id(&entry) {
            by_id.entry(id.to_owned()).or_insert(entry);
        }
    }

    let mut entries = toml_edit::ArrayOfTables::new();
    for (index, profile) in profiles.iter().enumerate() {
        let mut entry = by_id.remove(&profile.id).unwrap_or_default();
        for (key, value) in [
            ("id", profile.id.as_str()),
            ("name", profile.name.as_str()),
            ("command", profile.command.as_str()),
        ] {
            if entry.get(key).and_then(toml_edit::Item::as_str) != Some(value) {
                set_value(&mut entry, key, toml_edit::Value::from(value));
            }
        }
        set_array(&mut entry, "args", &profile.args);
        update_profile_extensions(&mut entry, profile);
        if reordered && let Some(&position) = positions.get(index).or_else(|| positions.last()) {
            set_profile_position(&mut entry, position);
        }
        entries.push(entry);
    }
    table["profiles"] = toml_edit::Item::ArrayOfTables(entries);
}

#[derive(serde::Deserialize)]
struct RawConfig {
    #[serde(default)]
    agent: Option<RawAgent>,
}

#[derive(serde::Deserialize, Default)]
struct RawAgent {
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    default_profile: Option<String>,
    #[serde(default)]
    profiles: Option<Vec<RawAgentProfile>>,
}

#[derive(serde::Deserialize, Default)]
struct RawAgentProfile {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Option<Vec<String>>,
}

// Terminal-only callers continue to accept profiles with malformed structured fields.
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum ProfileField<T> {
    Value(T),
    Invalid(serde::de::IgnoredAny),
    #[serde(skip)]
    #[default]
    Missing,
}

impl<T> ProfileField<T> {
    fn read(self, diagnostics: &mut Vec<String>, key: &str) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Invalid(_) => {
                diagnostics.push(key.into());
                None
            }
            Self::Missing => None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawProfileExtensions {
    adapter: ProfileField<String>,
    home_mode: ProfileField<String>,
    env: ProfileField<BTreeMap<String, String>>,
    env_unset: ProfileField<Vec<String>>,
    proxy: ProfileField<AgentProxyConfig>,
}

impl RawProfileExtensions {
    pub(crate) fn from_table(table: &toml_edit::Table) -> Self {
        use serde::de::IntoDeserializer;
        let value = toml_edit::Value::InlineTable(table.clone().into_inline_table());
        Self::deserialize(value.into_deserializer()).unwrap_or_default()
    }

    pub(crate) fn into_profile(self, diagnostics: &mut Vec<String>) -> AgentProfile {
        let adapter = self.adapter.read(diagnostics, "agent.adapter_invalid");
        let home_mode = self.home_mode.read(diagnostics, "agent.home_mode_invalid");
        let proxy = self.proxy.read(diagnostics, "agent.proxy_invalid");
        if adapter
            .as_deref()
            .is_some_and(|value| !matches!(value, "acp" | "codex"))
        {
            diagnostics.push("agent.adapter_invalid".into());
        }
        if home_mode.as_deref().is_some_and(|value| value != "native") {
            diagnostics.push("agent.home_mode_invalid".into());
        }
        if proxy.as_ref().is_some_and(|proxy| {
            !matches!(
                proxy.mode.as_str(),
                "follow" | "force_proxy" | "force_direct"
            )
        }) {
            diagnostics.push("agent.proxy_mode_invalid".into());
        }
        AgentProfile {
            adapter,
            home_mode,
            env: self
                .env
                .read(diagnostics, "agent.env_invalid")
                .unwrap_or_default(),
            env_unset: self
                .env_unset
                .read(diagnostics, "agent.env_unset_invalid")
                .unwrap_or_default(),
            proxy,
            ..AgentProfile::default()
        }
    }
}

/// 有效指南：`<config>/agent-guide.md` 整篇覆盖内置文本，读取失败不静默回退。
mod resolve;
#[cfg(test)]
pub(crate) use resolve::resolve_executable_with_paths;
pub use resolve::{build_search_paths, effective_guide};
pub(crate) use resolve::{
    default_search_paths, resolve_executable_in, validate_cli_profile_extensions,
    verified_executable,
};
