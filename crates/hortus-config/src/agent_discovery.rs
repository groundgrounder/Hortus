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

const CUSTOM_AGENT_HISTORY_LIMIT: usize = 12;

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

fn update_profile_extensions(entry: &mut toml_edit::Table, profile: &AgentProfile) {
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
pub fn effective_guide(config_directory: &Path) -> io::Result<String> {
    let path = config_directory.join("agent-guide.md");
    match fs::read(&path) {
        Ok(bytes) => {
            let text =
                String::from_utf8(bytes).map_err(|_| io::Error::other("guide.invalid_utf8"))?;
            if text.trim().is_empty() {
                return Err(io::Error::other("guide.empty"));
            }
            Ok(text)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(AGENT_GUIDE.to_string()),
        Err(_) => Err(io::Error::other("guide.read_failed")),
    }
}

/// 组合搜索路径：进程 PATH → 登录 shell PATH → 常见安装目录。
///
/// 只保留非空绝对目录，按首次出现去重；相对项与 POSIX 路径列表无法表示的
/// 含冒号目录被跳过。`login_path` 由调用方显式传入，本函数不启动任何进程。
pub fn build_search_paths(
    process_path: Option<&std::ffi::OsStr>,
    login_path: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
    include_common_dirs: bool,
) -> std::ffi::OsString {
    let mut directories: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |directory: PathBuf| {
        if directory.as_os_str().is_empty() || !directory.is_absolute() {
            return;
        }
        if !path_entry_is_listable(&directory) {
            return;
        }
        if seen.insert(directory.clone()) {
            directories.push(directory);
        }
    };
    for source in [process_path, login_path] {
        for directory in std::env::split_paths(source.unwrap_or_default()) {
            push(directory);
        }
    }
    if include_common_dirs {
        for directory in ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"] {
            push(PathBuf::from(directory));
        }
        if let Some(home) = home {
            for relative in [
                ".local/bin",
                ".cargo/bin",
                ".npm-global/bin",
                ".bun/bin",
                ".opencode/bin",
                ".volta/bin",
                ".claude/local",
                ".hermes/bin",
                ".mise/shims",
                ".asdf/shims",
                ".fnm/aliases/default/bin",
                ".pnpm",
            ] {
                push(home.join(relative));
            }
            #[cfg(target_os = "macos")]
            push(home.join("Library/pnpm"));
        }
    }
    std::env::join_paths(directories).unwrap_or_default()
}

/// POSIX 路径列表用冒号分隔；含冒号的目录无法原样表达，宁可跳过。
fn path_entry_is_listable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        !path.as_os_str().as_bytes().contains(&b':')
    }
    #[cfg(not(unix))]
    {
        !path.to_string_lossy().contains(':')
    }
}

/// 进程 PATH + 登录 shell PATH + 常见安装目录；`None` 时不启动外部 shell。
pub(crate) fn default_search_paths(login_path: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
    let home = std::env::home_dir();
    build_search_paths(
        std::env::var_os("PATH").as_deref(),
        login_path,
        home.as_deref(),
        true,
    )
}

/// 裸命令名按组合搜索路径逐项查找；返回可直接 execve 的绝对路径。
/// `search` 为空时退回进程 PATH + 常见安装目录，不启动外部 shell。
pub(crate) fn resolve_executable_with_paths(
    command: &str,
    search: Option<&std::ffi::OsStr>,
) -> io::Result<String> {
    match search.filter(|search| !search.is_empty()) {
        Some(search) => resolve_executable_in(command, Some(search)),
        None => {
            let search = default_search_paths(None);
            resolve_executable_in(command, Some(&search))
        }
    }
}

pub(crate) fn resolve_executable_in(
    command: &str,
    search: Option<&std::ffi::OsStr>,
) -> io::Result<String> {
    if command.contains('/') {
        let path = Path::new(command);
        if !path.is_absolute() {
            return Err(io::Error::other("agent.command_not_absolute"));
        }
        return verified_executable(path);
    }
    for directory in std::env::split_paths(search.unwrap_or_default()) {
        // 空项与相对 POSIX 项按进程 cwd 解析；子进程可能先 chdir 到库，
        // 校验对象和 exec 对象会不同，因此不采用。
        if !directory.is_absolute() {
            continue;
        }
        let candidate = directory.join(command);
        if let Ok(executable) = verified_executable(&candidate) {
            return Ok(executable);
        }
    }
    Err(io::Error::other("agent.not_found"))
}

/// 只接受常规可执行文件；返回规范化后的绝对路径，保证 exec 的就是校验过的对象。
pub(crate) fn verified_executable(path: &Path) -> io::Result<String> {
    let metadata = fs::metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::other("agent.not_found")
        } else {
            error
        }
    })?;
    if !metadata.is_file() || !is_executable(path) {
        return Err(io::Error::other("agent.not_executable"));
    }
    let resolved = fs::canonicalize(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::other("agent.not_found")
        } else {
            error
        }
    })?;
    Ok(resolved.to_string_lossy().into_owned())
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn access(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> std::ffi::c_int;
        }
        let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // X_OK = 1；access 还覆盖 ACL 与文件系统标志。
        unsafe { access(path.as_ptr(), 1) == 0 }
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

pub(crate) fn validate_cli_profile_extensions(profile: &mut AgentProfile) -> io::Result<()> {
    if let Some(adapter) = &profile.adapter {
        let trimmed = adapter.trim();
        if !matches!(trimmed, "acp" | "codex") {
            return Err(io::Error::other("agent.adapter_invalid"));
        }
        profile.adapter = Some(trimmed.to_owned());
    }
    if let Some(home_mode) = &profile.home_mode {
        let trimmed = home_mode.trim();
        if trimmed != "native" {
            return Err(io::Error::other("agent.home_mode_invalid"));
        }
        profile.home_mode = Some(trimmed.to_owned());
    }
    if let Some(proxy) = &mut profile.proxy {
        api_agent::validate_proxy(proxy)?;
    }
    for (key, value) in &profile.env {
        if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
            return Err(io::Error::other("agent.env_invalid"));
        }
    }
    for key in &profile.env_unset {
        if key.is_empty() || key.contains(['=', '\0']) {
            return Err(io::Error::other("agent.env_unset_invalid"));
        }
    }
    Ok(())
}

impl Store {
    /// 只检查模板结构与本机可执行文件解析；不启动进程、不读指南、不创建目录。
    pub fn probe_agent_command(&self, command: &str, args: &[String]) -> AgentCommandStatus {
        self.probe_agent_command_with_paths(command, args, None)
    }

    /// 探测时追加后台登录 shell 得到的 PATH；仍只做静态解析。
    pub fn probe_agent_command_with_paths(
        &self,
        command: &str,
        args: &[String],
        login_path: Option<&std::ffi::OsStr>,
    ) -> AgentCommandStatus {
        self.probe_agent_profile_with_paths(command, args, None, login_path)
    }

    /// 静态探测终端或结构化 Agent 配置档：`adapter` 为 `Some("acp" | "codex")` 时不强制 `{guide}`。
    pub fn probe_agent_profile_with_paths(
        &self,
        command: &str,
        args: &[String],
        adapter: Option<&str>,
        login_path: Option<&std::ffi::OsStr>,
    ) -> AgentCommandStatus {
        let needs_guide = match adapter {
            None => true,
            Some(raw) => {
                let normalized = raw.trim().to_ascii_lowercase();
                if matches!(normalized.as_str(), "acp" | "codex") {
                    false
                } else {
                    return AgentCommandStatus {
                        available: false,
                        executable: None,
                        error: Some("agent.adapter_invalid".into()),
                    };
                }
            }
        };
        let command = command.trim();
        if let Err(key) = validate_agent_command(command, args, needs_guide) {
            return AgentCommandStatus {
                available: false,
                executable: None,
                error: Some(key.into()),
            };
        }
        let search = default_search_paths(login_path);
        match resolve_executable_with_paths(command, Some(&search)) {
            Ok(executable) => AgentCommandStatus {
                available: true,
                executable: Some(executable),
                error: None,
            },
            Err(error) => AgentCommandStatus {
                available: false,
                executable: None,
                error: Some(error.to_string()),
            },
        }
    }

    /// 按预设顺序只读扫描默认组合路径；不启动任何目标二进制。
    pub fn discover_agents(&self) -> Vec<DiscoveredAgent> {
        let search = default_search_paths(None);
        self.discover_agents_in(Some(&search))
    }

    /// 显式搜索路径版本；单测与检查可完全隔离宿主机目录。
    pub fn discover_agents_in(&self, search: Option<&std::ffi::OsStr>) -> Vec<DiscoveredAgent> {
        let mut discovered: Vec<DiscoveredAgent> = Vec::new();
        for preset in AGENT_PRESETS {
            let Ok(executable) = resolve_executable_with_paths(preset.binary_name, search) else {
                continue;
            };
            // 同一真实文件只给第一个预设，避免符号链接造成重复行。
            if discovered
                .iter()
                .any(|agent| agent.executable == executable)
            {
                continue;
            }
            discovered.push(DiscoveredAgent {
                id: preset.id.into(),
                display_name: preset.display_name.into(),
                binary_name: preset.binary_name.into(),
                executable,
                suggested_args: preset
                    .suggested_args
                    .iter()
                    .map(|argument| (*argument).to_string())
                    .collect(),
            });
        }
        discovered
    }

    /// Find protocol CLIs in the default search paths without starting them.
    pub fn discover_protocol_agents(&self) -> Vec<DiscoveredProtocolAgent> {
        self.discover_protocol_agents_in(Some(&default_search_paths(None)))
    }

    pub fn discover_protocol_agents_in(
        &self,
        search: Option<&std::ffi::OsStr>,
    ) -> Vec<DiscoveredProtocolAgent> {
        let mut seen = BTreeSet::new();
        AGENT_PROTOCOL_PRESETS
            .iter()
            .filter_map(|preset| {
                let executable = resolve_executable_with_paths(preset.binary_name, search).ok()?;
                seen.insert(executable.clone())
                    .then(|| DiscoveredProtocolAgent {
                        id: preset.id.into(),
                        display_name: preset.display_name.into(),
                        binary_name: preset.binary_name.into(),
                        executable,
                        adapter: preset.adapter.into(),
                        suggested_args: preset
                            .suggested_args
                            .iter()
                            .map(|arg| (*arg).into())
                            .collect(),
                    })
            })
            .collect()
    }

    /// 子进程 PATH：发现、探测与启动共用同一份组合路径。
    pub fn effective_agent_path(&self, login_path: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
        default_search_paths(login_path)
    }

    pub fn guide_state(&self) -> io::Result<GuideState> {
        let path = self.directories.config.join("agent-guide.md");
        match fs::read(&path) {
            Ok(bytes) => {
                let text =
                    String::from_utf8(bytes).map_err(|_| io::Error::other("guide.invalid_utf8"))?;
                if text.trim().is_empty() {
                    return Err(io::Error::other("guide.empty"));
                }
                Ok(GuideState {
                    text,
                    overridden: true,
                    path: path.to_string_lossy().into_owned(),
                    default_text: AGENT_GUIDE.to_string(),
                })
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(GuideState {
                text: AGENT_GUIDE.to_string(),
                overridden: false,
                path: path.to_string_lossy().into_owned(),
                default_text: AGENT_GUIDE.to_string(),
            }),
            Err(_) => Err(io::Error::other("guide.read_failed")),
        }
    }

    pub fn save_agent_guide(&self, content: &str) -> io::Result<GuideState> {
        if content.trim().is_empty() {
            return Err(io::Error::other("guide.empty"));
        }
        fs::create_dir_all(&self.directories.config)?;
        atomic_write(
            &self.directories.config.join("agent-guide.md"),
            content.as_bytes(),
        )?;
        self.guide_state()
    }

    /// 只在覆盖文件存在时删除；已经不存在视同成功。
    pub fn reset_agent_guide(&self) -> io::Result<GuideState> {
        let path = self.directories.config.join("agent-guide.md");
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if metadata.is_dir() {
                    return Err(io::Error::other("guide.write_failed"));
                }
                fs::remove_file(&path)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.guide_state()
    }

    /// 只读取并校验模板，不创建目录、不启动进程。
    pub fn agent_launch(&self) -> io::Result<AgentLaunch> {
        self.agent_launch_for_profile_with_paths(None, None)
    }

    /// 启动解析追加后台登录 shell 得到的 PATH；仍不执行模板里的命令。
    pub fn agent_launch_with_paths(
        &self,
        login_path: Option<&std::ffi::OsStr>,
    ) -> io::Result<AgentLaunch> {
        self.agent_launch_for_profile_with_paths(None, login_path)
    }

    /// 按配置档解析 Agent 启动规格：`profile_id` 为 `None` 时优先使用默认配置档，
    /// 无 `[[agent.profiles]]` 时无缝回退至 `[agent]`。
    pub fn agent_launch_for_profile_with_paths(
        &self,
        profile_id: Option<&str>,
        login_path: Option<&std::ffi::OsStr>,
    ) -> io::Result<AgentLaunch> {
        let text = fs::read_to_string(self.config_path())?;
        let raw: RawConfig =
            toml_edit::de::from_str(&text).map_err(|_| io::Error::other("agent.config_invalid"))?;
        let agent = raw
            .agent
            .ok_or_else(|| io::Error::other("agent.not_configured"))?;
        let (command, args) = if let Some(profiles) = agent.profiles.filter(|p| !p.is_empty()) {
            let selected = if let Some(requested_id) = profile_id {
                profiles
                    .into_iter()
                    .find(|p| p.id.as_deref().map(str::trim) == Some(requested_id))
                    .ok_or_else(|| io::Error::other("agent.profile_not_found"))?
            } else if let Some(default_id) = agent
                .default_profile
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                let mut iter = profiles.into_iter();
                let first = iter.next().unwrap();
                if first.id.as_deref().map(str::trim) == Some(default_id) {
                    first
                } else {
                    iter.find(|p| p.id.as_deref().map(str::trim) == Some(default_id))
                        .unwrap_or(first)
                }
            } else {
                profiles.into_iter().next().unwrap()
            };
            (
                selected.command.unwrap_or_default(),
                selected.args.unwrap_or_default(),
            )
        } else {
            if profile_id.is_some() {
                return Err(io::Error::other("agent.profile_not_found"));
            }
            (
                agent.command.unwrap_or_default(),
                agent.args.unwrap_or_default(),
            )
        };
        if command.trim().is_empty() {
            return Err(io::Error::other("agent.command_missing"));
        }
        if args.is_empty() || !args.iter().any(|argument| argument.contains("{guide}")) {
            return Err(io::Error::other("agent.guide_missing"));
        }
        if command.contains('\0') || args.iter().any(|argument| argument.contains('\0')) {
            return Err(io::Error::other("agent.invalid_argument"));
        }
        let guide = effective_guide(&self.directories.config)?;
        let search = default_search_paths(login_path);
        let executable = resolve_executable_with_paths(&command, Some(&search))?;
        // 每个元素仍是一个 argv 元素；替换指南不会拆分或再解释内容。
        let args = args
            .iter()
            .map(|argument| argument.replace("{guide}", &guide))
            .collect();
        Ok(AgentLaunch { executable, args })
    }

    /// 准备自定义命令启动 Agent：将当前有效指南写入缓存目录只读文件，
    /// 返回 `$SHELL -lc <command>` 启动规格与只读指南路径，绝不将指南拼入命令行。
    pub fn prepare_custom_agent_launch(
        &self,
        command: &str,
        login_path: Option<&std::ffi::OsStr>,
    ) -> io::Result<CustomAgentLaunch> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err(io::Error::other("agent.command_missing"));
        }
        if trimmed.contains('\0') {
            return Err(io::Error::other("agent.invalid_argument"));
        }
        let guide = effective_guide(&self.directories.config)?;
        let guide_directory = self.directories.cache.join("agent-guides");
        fs::create_dir_all(&guide_directory)?;
        let guide_path = write_launch_guide(&guide_directory, guide.as_bytes())?;
        prune_launch_guides(&guide_directory);
        let shell = resolve_custom_agent_shell(std::env::var("SHELL").ok().as_deref());
        let path = self
            .effective_agent_path(login_path)
            .to_string_lossy()
            .into_owned();
        Ok(CustomAgentLaunch {
            executable: shell,
            args: vec!["-lc".to_string(), trimmed.to_string()],
            guide_file: guide_path.to_string_lossy().into_owned(),
            path,
        })
    }

    /// 读取系统缓存目录中的最近自定义 Agent 命令历史（最多 12 条）。
    pub fn custom_agent_history(&self) -> io::Result<Vec<String>> {
        let path = self.directories.cache.join("agent-custom-history.json");
        match fs::read(&path) {
            Ok(bytes) => {
                let items: Vec<String> = serde_json::from_slice(&bytes).unwrap_or_default();
                let mut deduped = Vec::with_capacity(items.len().min(CUSTOM_AGENT_HISTORY_LIMIT));
                for item in items {
                    let trimmed = item.trim();
                    if trimmed.is_empty() || trimmed.contains('\0') {
                        continue;
                    }
                    if !deduped.iter().any(|existing| existing == trimmed) {
                        deduped.push(trimmed.to_string());
                    }
                    if deduped.len() >= CUSTOM_AGENT_HISTORY_LIMIT {
                        break;
                    }
                }
                Ok(deduped)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// 记录一条自定义 Agent 命令至系统缓存目录（最近优先去重，上限 12 条）。
    pub fn record_custom_agent_command(&self, command: &str) -> io::Result<Vec<String>> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err(io::Error::other("agent.command_missing"));
        }
        if trimmed.contains('\0') {
            return Err(io::Error::other("agent.invalid_argument"));
        }
        fs::create_dir_all(&self.directories.cache)?;
        let mut history = self.custom_agent_history().unwrap_or_default();
        history.retain(|item| item != trimmed);
        history.insert(0, trimmed.to_string());
        history.truncate(CUSTOM_AGENT_HISTORY_LIMIT);
        let bytes = serde_json::to_vec_pretty(&history).map_err(io::Error::other)?;
        atomic_write(
            &self.directories.cache.join("agent-custom-history.json"),
            &bytes,
        )?;
        Ok(history)
    }
}
