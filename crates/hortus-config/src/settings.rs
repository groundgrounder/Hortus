//! User settings, layout state, session state, and config/external-editor persistence.

use crate::Store;
use crate::agent_discovery::{
    AgentProfile, RawProfileExtensions, update_agent_profiles, validate_agent_command,
    validate_agent_template, validate_cli_profile_extensions,
};
use crate::api_agent::{self, ApiAgentProfile};
use crate::atomic_io::{
    acquire_file_lock, read_toml, remove_font, session_write_guard, set_array, set_value,
    write_toml,
};
use crate::external_editor::{self, ExternalEditorConfig};
use crate::sha256;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub font_size: f64,
    #[serde(default)]
    pub default_view: ViewMode,
    /// 阅读和编辑正文，缺省跟随系统。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_font: Option<String>,
    /// 行内代码、代码块、伴随纯文本与改动对比，缺省跟随系统等宽字体。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_font: Option<String>,
    /// 终端等宽字体族；缺省或空白表示跟随系统 SF Mono。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_font: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Reading,
    Editing,
}

const KNOWN_LAYOUT_VIEWS: &[&str] = &[
    "files",
    "search",
    "tags",
    "outline",
    "backlinks",
    "terminal",
    "changes",
    "agent",
];

const KNOWN_LAYOUT_REGIONS: &[(&str, f64, f64, f64)] = &[
    ("left", 260.0, 180.0, 480.0),
    ("right", 250.0, 180.0, 480.0),
    ("bottom", 230.0, 120.0, 520.0),
];

fn default_unspecified_size() -> f64 {
    f64::NAN
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PanelGroup {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub tabs: Vec<String>,
    #[serde(default)]
    pub selected: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RegionLayout {
    #[serde(default)]
    pub groups: Vec<PanelGroup>,
    /// 仅供旧布局迁移；新布局不再存储窗口可见性。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default = "default_unspecified_size")]
    pub size: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LayoutState {
    #[serde(default)]
    pub regions: BTreeMap<String, RegionLayout>,
}

impl LayoutState {
    /// 读盘向前容错净化：忽略未来未知区域/面板与跨组重复项、丢弃空组、修复空或重复组 ID、
    /// 夹紧越界尺寸并补齐缺失区域；只作用于内存结果，绝不修改磁盘原文件。
    pub fn sanitize_for_load(mut self) -> LayoutState {
        let mut reserved_ids = BTreeSet::new();
        for &(region_name, _, _, _) in KNOWN_LAYOUT_REGIONS {
            if let Some(region) = self.regions.get(region_name) {
                for group in &region.groups {
                    if !group.id.trim().is_empty() {
                        reserved_ids.insert(group.id.clone());
                    }
                }
            }
        }

        let mut seen_views = BTreeSet::new();
        let mut seen_ids = BTreeSet::new();
        let mut next_generated_id: usize = 1;
        let mut sanitized = BTreeMap::new();

        for &(region_name, default_size, min_size, max_size) in KNOWN_LAYOUT_REGIONS {
            let Some(region) = self.regions.remove(region_name) else {
                sanitized.insert(
                    region_name.to_owned(),
                    RegionLayout {
                        groups: Vec::new(),
                        visible: None,
                        size: default_size,
                    },
                );
                continue;
            };

            let size = if region.size.is_finite() {
                region.size.clamp(min_size, max_size)
            } else {
                default_size
            };

            let mut groups = Vec::with_capacity(region.groups.len());
            for group in region.groups {
                let mut tabs = Vec::with_capacity(group.tabs.len());
                for tab in group.tabs {
                    if KNOWN_LAYOUT_VIEWS.contains(&tab.as_str()) && seen_views.insert(tab.clone())
                    {
                        tabs.push(tab);
                    }
                }
                if tabs.is_empty() {
                    continue;
                }
                let selected = if tabs.contains(&group.selected) {
                    group.selected
                } else {
                    tabs[0].clone()
                };
                let id = if !group.id.trim().is_empty() && seen_ids.insert(group.id.clone()) {
                    group.id
                } else {
                    loop {
                        let candidate = format!("group-{next_generated_id}");
                        next_generated_id += 1;
                        if !reserved_ids.contains(&candidate) && seen_ids.insert(candidate.clone())
                        {
                            break candidate;
                        }
                    }
                };
                groups.push(PanelGroup { id, tabs, selected });
            }

            sanitized.insert(
                region_name.to_owned(),
                RegionLayout {
                    groups,
                    visible: region.visible,
                    size,
                },
            );
        }

        LayoutState { regions: sanitized }
    }

    pub fn validate(&self) -> io::Result<()> {
        let mut seen = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for &(region, _, min_size, max_size) in KNOWN_LAYOUT_REGIONS {
            let r = self
                .regions
                .get(region)
                .ok_or_else(|| io::Error::other("config.layout_missing_region"))?;
            let bounds = min_size..=max_size;
            if !bounds.contains(&r.size) {
                return Err(io::Error::other("config.layout_invalid_size"));
            }
            for group in &r.groups {
                if group.id.is_empty()
                    || !ids.insert(&group.id)
                    || group.tabs.is_empty()
                    || !group.tabs.contains(&group.selected)
                {
                    return Err(io::Error::other("config.layout_invalid_group"));
                }
                for tab in &group.tabs {
                    if !KNOWN_LAYOUT_VIEWS.contains(&tab.as_str()) || !seen.insert(tab.as_str()) {
                        return Err(io::Error::other("config.layout_invalid_view"));
                    }
                }
            }
        }
        if self.regions.len() != KNOWN_LAYOUT_REGIONS.len() {
            return Err(io::Error::other("config.layout_incomplete"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct VaultState {
    pub path: String,
    pub tabs: Vec<String>,
    pub selected: Option<String>,
    #[serde(default)]
    pub views: BTreeMap<String, ViewMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<BTreeMap<String, bool>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WindowFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub screen: Option<String>,
}

/// 窗口身份独立于库路径，保留顺序并为后续同库窗口留出边界。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct WindowState {
    pub id: String,
    pub path: String,
    pub tabs: Vec<String>,
    pub selected: Option<String>,
    #[serde(default)]
    pub views: BTreeMap<String, ViewMode>,
    pub frame: Option<WindowFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<BTreeMap<String, bool>>,
    /// 每窗口工具布局；终端只用 "terminal" 占位，不写实例 UUID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutState>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DiagramState {
    pub vault: String,
    pub note: String,
    pub block: u32,
    #[serde(default)]
    pub collapsed: Vec<String>,
    /// 专注模式的缩放与平移；旧版 session.toml 没有这些字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_offset_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_offset_y: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagrams: Vec<DiagramState>,
    pub last_vault: Option<String>,
    #[serde(default)]
    pub recent: Vec<VaultState>,
    /// None 是旧格式，Some([]) 是明确没有打开的窗口。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<Vec<WindowState>>,
    #[serde(default)]
    pub default_visible: BTreeMap<String, bool>,
}

/// 设置界面的完整配置快照；`digest` 是 `config.toml` 原始字节的指纹。
#[derive(Clone, Debug, PartialEq)]
pub struct EditableConfig {
    pub config_path: String,
    pub digest: String,
    pub settings: Settings,
    /// `[agent]` 或 `[[agent.profiles]]` 是否已配置；未配置时 command/args 为空。
    pub agent_configured: bool,
    pub agent_command: Option<String>,
    pub agent_args: Vec<String>,
    pub agent_profiles: Vec<AgentProfile>,
    pub agent_default_profile: Option<String>,
    /// 稳定错误键；界面据此提示，不阻止读取其余可用字段。
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditableConfigInput {
    pub settings: Settings,
    pub agent_command: Option<String>,
    pub agent_args: Vec<String>,
}

pub(crate) fn invalid_font_size(size: f64) -> bool {
    !size.is_finite() || !(9.0..=40.0).contains(&size)
}

pub(crate) fn normalized_font(key: &str, value: Option<&str>) -> io::Result<Option<String>> {
    if value.is_some_and(|name| name.contains(['\0', '\r', '\n'])) {
        return Err(io::Error::other(format!("config.{key}_invalid")));
    }
    Ok(value
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned))
}

pub(crate) fn normalize_color_scheme(value: &str) -> io::Result<&'static str> {
    match value.trim() {
        "" | "system" => Ok("system"),
        "light" => Ok("light"),
        "dark" => Ok("dark"),
        _ => Err(io::Error::other("config.color_scheme_invalid")),
    }
}

impl Store {
    /// 读取设置界面的完整快照；语法损坏以外的字段问题返回诊断而不是整体失败。
    pub fn editable_config(&self) -> io::Result<EditableConfig> {
        self.editable_config_with_digest(None)
    }

    /// Check the editor fingerprint before parsing an externally changed file.
    pub fn editable_config_with_digest(
        &self,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        let path = self.config_path();
        let bytes = fs::read(&path)?;
        let digest = sha256::digest(&bytes);
        if expected_digest.is_some_and(|expected| expected != digest) {
            return Err(io::Error::other("config.externally_modified"));
        }
        let text = String::from_utf8(bytes).map_err(|_| io::Error::other("config.invalid_utf8"))?;
        let document = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| io::Error::other("config.invalid_toml"))?;
        let mut diagnostics: Vec<String> = Vec::new();
        let font_size = match document
            .get("font_size")
            .and_then(toml_edit::Item::as_value)
            .and_then(|value| {
                value
                    .as_float()
                    .or_else(|| value.as_integer().map(|integer| integer as f64))
            }) {
            Some(size) if size.is_finite() => {
                if invalid_font_size(size) {
                    diagnostics.push("config.font_size_invalid".into());
                }
                size
            }
            Some(_) => {
                diagnostics.push("config.font_size_invalid".into());
                15.0
            }
            None => {
                diagnostics.push("config.font_size_invalid".into());
                15.0
            }
        };
        let default_view = match document
            .get("default_view")
            .and_then(toml_edit::Item::as_str)
        {
            Some("reading") | None => ViewMode::Reading,
            Some("editing") => ViewMode::Editing,
            Some(_) => {
                diagnostics.push("config.default_view_invalid".into());
                ViewMode::Reading
            }
        };
        let mut read_font = |key: &str| {
            let item = document.get(key)?;
            if let Some(name) = item.as_str()
                && let Ok(font) = normalized_font(key, Some(name))
            {
                return font;
            }
            diagnostics.push(format!("config.{key}_invalid"));
            None
        };
        let body_font = read_font("body_font");
        let code_font = read_font("code_font");
        let terminal_font = read_font("terminal_font");
        let mut agent_configured = false;
        let mut agent_command = None;
        let mut agent_args = Vec::new();
        let mut agent_profiles = Vec::new();
        let mut agent_default_profile = None;
        if let Some(item) = document.get("agent") {
            match item.as_table() {
                Some(table) => {
                    if let Some(command) = table.get("command") {
                        match command.as_str() {
                            Some(value) => agent_command = Some(value.to_string()),
                            None => diagnostics.push("agent.config_invalid".into()),
                        }
                    }
                    if let Some(args) = table.get("args") {
                        match args.as_array() {
                            Some(values) => {
                                for value in values.iter() {
                                    match value.as_str() {
                                        Some(argument) => agent_args.push(argument.to_string()),
                                        None => diagnostics.push("agent.config_invalid".into()),
                                    }
                                }
                            }
                            None => diagnostics.push("agent.config_invalid".into()),
                        }
                    }
                    if let Some(default_item) = table.get("default_profile") {
                        match default_item.as_str() {
                            Some(value) if !value.trim().is_empty() => {
                                agent_default_profile = Some(value.trim().to_string());
                            }
                            _ => diagnostics.push("agent.config_invalid".into()),
                        }
                    }
                    if let Some(profiles_item) = table.get("profiles") {
                        match profiles_item.as_array_of_tables() {
                            Some(tables) => {
                                let mut seen_ids = BTreeSet::new();
                                for profile_table in tables.iter() {
                                    let id = profile_table
                                        .get("id")
                                        .and_then(toml_edit::Item::as_str)
                                        .unwrap_or_default()
                                        .trim()
                                        .to_string();
                                    let name = profile_table
                                        .get("name")
                                        .and_then(toml_edit::Item::as_str)
                                        .unwrap_or_default()
                                        .trim()
                                        .to_string();
                                    let command = profile_table
                                        .get("command")
                                        .and_then(toml_edit::Item::as_str)
                                        .unwrap_or_default()
                                        .trim()
                                        .to_string();
                                    let mut args = Vec::new();
                                    if let Some(args_item) = profile_table.get("args") {
                                        match args_item.as_array() {
                                            Some(values) => {
                                                for value in values.iter() {
                                                    match value.as_str() {
                                                        Some(arg) => args.push(arg.to_string()),
                                                        None => diagnostics
                                                            .push("agent.config_invalid".into()),
                                                    }
                                                }
                                            }
                                            None => diagnostics.push("agent.config_invalid".into()),
                                        }
                                    }
                                    if id.is_empty()
                                        || name.is_empty()
                                        || !seen_ids.insert(id.clone())
                                    {
                                        diagnostics.push("agent.profile_invalid".into());
                                    }
                                    let extensions =
                                        RawProfileExtensions::from_table(profile_table)
                                            .into_profile(&mut diagnostics);
                                    if let Err(key) = validate_agent_command(
                                        &command,
                                        &args,
                                        extensions.adapter.is_none(),
                                    ) {
                                        diagnostics.push(key.into());
                                    }
                                    agent_profiles.push(AgentProfile {
                                        id,
                                        name,
                                        command,
                                        args,
                                        ..extensions
                                    });
                                }
                            }
                            None if profiles_item
                                .as_array()
                                .is_some_and(toml_edit::Array::is_empty) => {}
                            None => diagnostics.push("agent.config_invalid".into()),
                        }
                    }
                    let has_api_profiles = table
                        .get("api_profiles")
                        .and_then(toml_edit::Item::as_array_of_tables)
                        .is_some_and(|profiles| !profiles.is_empty());
                    if !agent_profiles.is_empty() {
                        agent_configured = true;
                        let active = agent_default_profile
                            .as_deref()
                            .and_then(|id| agent_profiles.iter().find(|p| p.id == id))
                            .or_else(|| agent_profiles.first());
                        if let Some(active) = active {
                            if agent_command.is_none() && agent_args.is_empty() {
                                agent_command = Some(active.command.clone());
                                agent_args = active.args.clone();
                            }
                            if agent_default_profile.is_none() {
                                agent_default_profile = Some(active.id.clone());
                            }
                        }
                    } else if has_api_profiles {
                        agent_configured = true;
                    } else {
                        // 只有 command/args 组成启动模板；其它 [agent] 子键不算已配置。
                        agent_configured = agent_command.is_some() || !agent_args.is_empty();
                        if agent_configured
                            && let Err(key) = validate_agent_template(
                                agent_command.as_deref().unwrap_or_default(),
                                &agent_args,
                            )
                        {
                            diagnostics.push(key.into());
                        }
                    }
                }
                None => diagnostics.push("agent.config_invalid".into()),
            }
        }
        let mut seen = BTreeSet::new();
        diagnostics.retain(|key| seen.insert(key.clone()));
        Ok(EditableConfig {
            config_path: path.to_string_lossy().into_owned(),
            digest,
            settings: Settings {
                font_size,
                default_view,
                body_font,
                code_font,
                terminal_font,
            },
            agent_configured,
            agent_command,
            agent_args,
            agent_profiles,
            agent_default_profile,
            diagnostics,
        })
    }

    /// 原地保存已知键；外部手改与打开时的指纹不一致时拒绝覆盖。
    pub fn save_config(
        &self,
        input: &EditableConfigInput,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        self.save_config_with_profiles(input, &[], None, expected_digest)
    }

    /// 原地保存基础设置与 `[[agent.profiles]]` 多配置档，完整保留注释、未知键与 `[[vault]]`。
    pub fn save_config_with_profiles(
        &self,
        input: &EditableConfigInput,
        profiles: &[AgentProfile],
        default_profile: Option<&str>,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        self.save_config_inner(
            input,
            profiles,
            None,
            default_profile,
            None,
            expected_digest,
        )
    }

    /// 读取可选 `[external_editor]` 配置；缺省返回未配置默认值。
    pub fn external_editor(&self) -> io::Result<ExternalEditorConfig> {
        let bytes = fs::read(self.config_path())?;
        let text = String::from_utf8(bytes).map_err(|_| io::Error::other("config.invalid_utf8"))?;
        let document = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| io::Error::other("config.invalid_toml"))?;
        external_editor::read_external_editor_from_doc(&document)
    }

    /// 独立原地更新 `[external_editor]` 配置并校验乐观锁摘要，完整保留注释与未知键。
    pub fn save_external_editor(
        &self,
        config: &ExternalEditorConfig,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        self.mutate_config_document(false, expected_digest, |document, _| {
            external_editor::write_external_editor_to_doc(document, config)
        })?;
        self.editable_config()
    }

    /// 单次原子写入全部设置（基础设置、Agent 多配置档与外部编辑器），保留注释与乐观锁校验。
    pub fn save_config_with_profiles_and_editor(
        &self,
        input: &EditableConfigInput,
        profiles: &[AgentProfile],
        default_profile: Option<&str>,
        external_editor: &ExternalEditorConfig,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        self.save_config_inner(
            input,
            profiles,
            None,
            default_profile,
            Some(external_editor),
            expected_digest,
        )
    }

    pub(crate) fn save_config_inner(
        &self,
        input: &EditableConfigInput,
        profiles: &[AgentProfile],
        api_profiles: Option<&[ApiAgentProfile]>,
        default_profile: Option<&str>,
        external_editor: Option<&ExternalEditorConfig>,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        if invalid_font_size(input.settings.font_size) {
            return Err(io::Error::other("config.font_size_invalid"));
        }
        let fonts = [
            (
                "body_font",
                normalized_font("body_font", input.settings.body_font.as_deref())?,
            ),
            (
                "code_font",
                normalized_font("code_font", input.settings.code_font.as_deref())?,
            ),
            (
                "terminal_font",
                normalized_font("terminal_font", input.settings.terminal_font.as_deref())?,
            ),
        ];
        let mut normalized_profiles = Vec::with_capacity(profiles.len());
        let mut seen_ids = BTreeSet::new();
        for profile in profiles {
            let id = profile.id.trim().to_string();
            let name = profile.name.trim().to_string();
            let command = profile.command.trim().to_string();
            if id.is_empty()
                || name.is_empty()
                || id.contains('\0')
                || name.contains('\0')
                || !seen_ids.insert(id.clone())
            {
                return Err(io::Error::other("agent.profile_invalid"));
            }
            validate_agent_command(&command, &profile.args, profile.adapter.is_none())
                .map_err(io::Error::other)?;
            let mut normalized = AgentProfile {
                id,
                name,
                command,
                ..profile.clone()
            };
            validate_cli_profile_extensions(&mut normalized)?;
            normalized_profiles.push(normalized);
        }

        let command = input
            .agent_command
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_string();
        let args = &input.agent_args;
        let legacy_cleared =
            command.is_empty() && args.iter().all(|argument| argument.trim().is_empty());
        if normalized_profiles.is_empty() && !legacy_cleared {
            validate_agent_template(&command, args).map_err(io::Error::other)?;
        }

        self.mutate_config_document(false, expected_digest, |document, _| {
            let saved_api_default = api_agent::api_default(document);
            let explicit_default = default_profile.map(str::trim).filter(|id| !id.is_empty());
            if let Some(profiles) = api_profiles {
                let profiles = profiles
                    .iter()
                    .map(ApiAgentProfile::normalized)
                    .collect::<io::Result<Vec<_>>>()?;
                for profile in &profiles {
                    if !seen_ids.insert(profile.id.clone()) {
                        return Err(io::Error::other("agent.profile_invalid"));
                    }
                }
                if explicit_default.is_some_and(|id| !seen_ids.contains(id)) {
                    return Err(io::Error::other("agent.profile_invalid"));
                }
                api_agent::update_api_profiles(document, &profiles)?;
            } else if let Some(default_id) = explicit_default
                && !seen_ids.contains(default_id)
                && !api_agent::has_api_profile(document, default_id)
            {
                return Err(io::Error::other("agent.profile_invalid"));
            }
            let selected_api = if api_profiles.is_some() || explicit_default.is_some() {
                explicit_default.filter(|id| api_agent::has_api_profile(document, id))
            } else {
                saved_api_default.as_deref()
            };
            set_value(
                document.as_table_mut(),
                "font_size",
                toml_edit::Value::from(input.settings.font_size),
            );
            set_value(
                document.as_table_mut(),
                "default_view",
                toml_edit::Value::from(match input.settings.default_view {
                    ViewMode::Reading => "reading",
                    ViewMode::Editing => "editing",
                }),
            );
            for (key, font) in fonts {
                if let Some(font) = font {
                    set_value(document.as_table_mut(), key, toml_edit::Value::from(font));
                } else {
                    remove_font(document, key);
                }
            }

            if !normalized_profiles.is_empty() {
                if document.get("agent").is_none() {
                    document.insert("agent", toml_edit::Item::Table(toml_edit::Table::new()));
                }
                let table = document
                    .get_mut("agent")
                    .and_then(toml_edit::Item::as_table_mut)
                    .ok_or_else(|| io::Error::other("agent.config_invalid"))?;
                let active = explicit_default
                    .and_then(|id| normalized_profiles.iter().find(|p| p.id == id))
                    .unwrap_or(&normalized_profiles[0]);
                set_value(
                    table,
                    "default_profile",
                    toml_edit::Value::from(selected_api.unwrap_or(&active.id)),
                );
                set_value(
                    table,
                    "command",
                    toml_edit::Value::from(active.command.as_str()),
                );
                set_array(table, "args", &active.args);
                update_agent_profiles(table, &normalized_profiles);
            } else if legacy_cleared {
                if let Some(item) = document.get_mut("agent") {
                    let table = item
                        .as_table_mut()
                        .ok_or_else(|| io::Error::other("agent.config_invalid"))?;
                    table.remove("command");
                    table.remove("args");
                    if selected_api.is_none() {
                        table.remove("default_profile");
                    }
                    table.remove("profiles");
                }
                let empty = document
                    .get("agent")
                    .and_then(toml_edit::Item::as_table)
                    .is_some_and(toml_edit::Table::is_empty);
                if empty {
                    document.remove("agent");
                }
            } else {
                if document.get("agent").is_none() {
                    document.insert("agent", toml_edit::Item::Table(toml_edit::Table::new()));
                }
                let table = document
                    .get_mut("agent")
                    .and_then(toml_edit::Item::as_table_mut)
                    .ok_or_else(|| io::Error::other("agent.config_invalid"))?;
                if selected_api.is_none() {
                    table.remove("default_profile");
                }
                table.remove("profiles");
                set_value(table, "command", toml_edit::Value::from(command));
                set_array(table, "args", args);
            }
            if let Some(id) = selected_api {
                let table = document["agent"]
                    .as_table_mut()
                    .ok_or_else(|| io::Error::other("agent.config_invalid"))?;
                set_value(table, "default_profile", toml_edit::Value::from(id));
            }
            if let Some(editor) = external_editor {
                external_editor::write_external_editor_to_doc(document, editor)?;
            }
            Ok(())
        })?;
        self.editable_config()
    }
    pub fn layout(&self) -> io::Result<Option<LayoutState>> {
        let path = self.directories.config.join("layout.toml");
        if !path.exists() {
            return Ok(None);
        }
        let state: LayoutState = read_toml(&path)?;
        Ok(Some(state.sanitize_for_load()))
    }

    pub fn save_layout(&self, state: &LayoutState) -> io::Result<()> {
        state.validate()?;
        write_toml(&self.directories.config.join("layout.toml"), state)
    }

    pub fn session(&self) -> io::Result<SessionState> {
        let path = self.directories.cache.join("session.toml");
        if path.exists() {
            let mut state: SessionState = read_toml(&path)?;
            if state.windows.is_none() {
                state.windows = Some(
                    state
                        .last_vault
                        .as_ref()
                        .map(|path| {
                            let saved = state.recent.iter().find(|v| &v.path == path);
                            WindowState {
                                id: "legacy".into(),
                                path: path.clone(),
                                tabs: saved.map(|v| v.tabs.clone()).unwrap_or_default(),
                                selected: saved.and_then(|v| v.selected.clone()),
                                views: saved.map(|v| v.views.clone()).unwrap_or_default(),
                                frame: None,
                                visible: saved.and_then(|v| v.visible.clone()),
                                layout: None,
                            }
                        })
                        .into_iter()
                        .collect(),
                );
            }
            if let Some(windows) = &mut state.windows {
                for window in windows {
                    if let Some(layout) = window.layout.take() {
                        window.layout = Some(layout.sanitize_for_load());
                    }
                }
            }
            Ok(state)
        } else {
            Ok(SessionState::default())
        }
    }

    /// 应用级单一写入者提交完整窗口快照；图状态由进程内与跨进程锁保护并保留。
    pub fn save_windows(&self, snapshot: SessionState) -> io::Result<()> {
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut state = match self.session() {
            Ok(state) => state,
            Err(error) if error.kind() == io::ErrorKind::Other => SessionState::default(),
            Err(error) => return Err(error),
        };
        state.windows = Some(snapshot.windows.unwrap_or_default());
        state.default_visible = snapshot.default_visible;
        state.last_vault = snapshot.last_vault.or(state.last_vault);
        for vault in snapshot.recent.into_iter().rev() {
            state.recent.retain(|old| old.path != vault.path);
            state.recent.insert(0, vault);
        }
        state.recent.truncate(20);
        write_toml(&self.directories.cache.join("session.toml"), &state)
    }

    pub fn clear_recent(&self) -> io::Result<()> {
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut state = match self.session() {
            Ok(state) => state,
            Err(error) if error.kind() == io::ErrorKind::Other => SessionState::default(),
            Err(error) => return Err(error),
        };
        state.recent.clear();
        if state.windows.as_ref().is_none_or(Vec::is_empty) {
            state.last_vault = None;
        }
        write_toml(&self.directories.cache.join("session.toml"), &state)
    }

    pub fn remember(&self, state: VaultState) -> io::Result<SessionState> {
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut session = self.session()?;
        session.last_vault = Some(state.path.clone());
        session.recent.retain(|v| v.path != state.path);
        session.recent.insert(0, state);
        session.recent.truncate(20);
        write_toml(&self.directories.cache.join("session.toml"), &session)?;
        self.session()
    }

    /// 折叠状态与专注视图状态写同一条目；调用方只提交自己负责的字段。
    pub fn remember_diagram(&self, state: DiagramState) -> io::Result<()> {
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut session = self.session()?;
        let existing = session
            .diagrams
            .iter()
            .find(|s| s.vault == state.vault && s.note == state.note && s.block == state.block);
        let mut next = state;
        if next.focus_scale.is_none()
            && next.focus_offset_x.is_none()
            && next.focus_offset_y.is_none()
            && let Some(old) = existing
        {
            next.focus_scale = old.focus_scale;
            next.focus_offset_x = old.focus_offset_x;
            next.focus_offset_y = old.focus_offset_y;
        }
        session
            .diagrams
            .retain(|s| !(s.vault == next.vault && s.note == next.note && s.block == next.block));
        let has_focus = next.focus_scale.is_some()
            || next.focus_offset_x.is_some()
            || next.focus_offset_y.is_some();
        if !next.collapsed.is_empty() || has_focus {
            session.diagrams.push(next);
        }
        write_toml(&self.directories.cache.join("session.toml"), &session)
    }

    /// 重命名笔记或文件夹后迁移图缓存：精确路径与文件夹前缀一起搬到新路径。
    /// 目标图块已有记录时合并折叠节点，并优先采用迁移条目的专注视口。
    pub fn rename_diagram_state(
        &self,
        vault: &str,
        old_path: &str,
        new_path: &str,
        directory: bool,
    ) -> io::Result<()> {
        if old_path == new_path {
            return Ok(());
        }
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut session = self.session()?;
        let original = session.diagrams.clone();
        let prefix = directory.then(|| format!("{old_path}/"));
        let remapped = original
            .iter()
            .map(|state| {
                let mut next = state.clone();
                if state.vault == vault {
                    if state.note == old_path {
                        next.note = new_path.to_owned();
                    } else if let Some(prefix) = &prefix
                        && let Some(suffix) = state.note.strip_prefix(prefix)
                    {
                        next.note = format!("{new_path}/{suffix}");
                    }
                }
                next
            })
            .collect::<Vec<_>>();
        let mut merged: Vec<DiagramState> = Vec::with_capacity(remapped.len());
        for state in remapped {
            if let Some(existing) = merged
                .iter_mut()
                .find(|s| s.vault == state.vault && s.note == state.note && s.block == state.block)
            {
                existing.collapsed.extend(state.collapsed);
                existing.collapsed.sort();
                existing.collapsed.dedup();
                if state.focus_scale.is_some() {
                    existing.focus_scale = state.focus_scale;
                    existing.focus_offset_x = state.focus_offset_x;
                    existing.focus_offset_y = state.focus_offset_y;
                }
            } else {
                merged.push(state);
            }
        }
        if merged == original {
            return Ok(());
        }
        session.diagrams = merged;
        write_toml(&self.directories.cache.join("session.toml"), &session)
    }

    /// 笔记或文件夹进入废纸篓后清理图缓存：同时删除文件夹前缀下的全部条目。
    pub fn remove_diagram_state(&self, vault: &str, path: &str, directory: bool) -> io::Result<()> {
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut session = self.session()?;
        let prefix = directory.then(|| format!("{path}/"));
        let before = session.diagrams.len();
        session.diagrams.retain(|state| {
            if state.vault != vault {
                return true;
            }
            state.note != path
                && !prefix
                    .as_ref()
                    .is_some_and(|prefix| state.note.starts_with(prefix))
        });
        if session.diagrams.len() == before {
            return Ok(());
        }
        write_toml(&self.directories.cache.join("session.toml"), &session)
    }

    /// 只更新专注模式的缩放与平移，保留同一图块的折叠状态。
    pub fn remember_diagram_focus(
        &self,
        vault: String,
        note: String,
        block: u32,
        scale: Option<f64>,
        offset_x: Option<f64>,
        offset_y: Option<f64>,
    ) -> io::Result<()> {
        let _guard = session_write_guard();
        let _flock = acquire_file_lock(&self.directories.cache, ".session.lock")?;
        let mut session = self.session()?;
        let existing = session
            .diagrams
            .iter()
            .find(|s| s.vault == vault && s.note == note && s.block == block);
        let collapsed = existing.map(|s| s.collapsed.clone()).unwrap_or_default();
        session
            .diagrams
            .retain(|s| !(s.vault == vault && s.note == note && s.block == block));
        if !collapsed.is_empty() || scale.is_some() {
            session.diagrams.push(DiagramState {
                vault,
                note,
                block,
                collapsed,
                focus_scale: scale,
                focus_offset_x: offset_x,
                focus_offset_y: offset_y,
            });
        }
        write_toml(&self.directories.cache.join("session.toml"), &session)
    }
}
