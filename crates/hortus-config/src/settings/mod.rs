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

mod store;
