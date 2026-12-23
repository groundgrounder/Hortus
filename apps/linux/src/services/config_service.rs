// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 配置快照管理、`config.toml` 目录监听防抖与跨窗口热重载广播。

use crate::platform::body_font::resolve_body_font;
use crate::platform::monospace::resolve_code_font;
use crate::platform::style::update_editor_typography_css;
use crate::services::window_registry::WindowRegistry;
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use hortus_config::{
    AgentProfile, AgentProxyConfig, ApiAgentProfile, EditableConfig, ExternalEditorConfig, ViewMode,
};
use hortus_ffi::{
    AgentProxyMode, ApiAgentProfileInfo, ApiProviderFormat, CoreError, ExternalEditorConfigInfo,
    WorkspaceCore,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, Weak};
use std::time::Duration;

pub const FONT_SIZE_MIN: f64 = 9.0;
pub const FONT_SIZE_MAX: f64 = 40.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProfileSummary {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigSnapshot {
    pub config_path: String,
    pub font_size: f64,
    pub default_view: String,
    pub body_font: Option<String>,
    pub code_font: Option<String>,
    pub terminal_font: Option<String>,
    pub agent_configured: bool,
    pub agent_command: Option<String>,
    pub agent_args: Vec<String>,
    pub agent_profiles: Vec<AgentProfileSummary>,
    pub agent_profiles_full: Vec<AgentProfile>,
    pub api_profiles: Vec<ApiAgentProfile>,
    pub agent_default_profile: Option<String>,
    pub external_editor: ExternalEditorConfig,
}

impl Default for ConfigSnapshot {
    fn default() -> Self {
        Self {
            config_path: String::new(),
            font_size: 15.0,
            default_view: "reading".to_string(),
            body_font: None,
            code_font: None,
            terminal_font: None,
            agent_configured: false,
            agent_command: None,
            agent_args: Vec::new(),
            agent_profiles: Vec::new(),
            agent_profiles_full: Vec::new(),
            api_profiles: Vec::new(),
            agent_default_profile: None,
            external_editor: ExternalEditorConfig::default(),
        }
    }
}

impl From<&EditableConfig> for ConfigSnapshot {
    fn from(info: &EditableConfig) -> Self {
        Self {
            config_path: info.config_path.clone(),
            font_size: if info.settings.font_size.is_finite()
                && (FONT_SIZE_MIN..=FONT_SIZE_MAX).contains(&info.settings.font_size)
            {
                info.settings.font_size
            } else {
                15.0
            },
            default_view: match info.settings.default_view {
                ViewMode::Editing => "editing".to_string(),
                ViewMode::Reading => "reading".to_string(),
            },
            body_font: info
                .settings
                .body_font
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            code_font: info
                .settings
                .code_font
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            terminal_font: info
                .settings
                .terminal_font
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            agent_configured: info.agent_configured,
            agent_command: info.agent_command.clone(),
            agent_args: info.agent_args.clone(),
            agent_profiles: info
                .agent_profiles
                .iter()
                .map(|p| AgentProfileSummary {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    command: p.command.clone(),
                    args: p.args.clone(),
                })
                .collect(),
            agent_profiles_full: info.agent_profiles.clone(),
            api_profiles: Vec::new(),
            agent_default_profile: info.agent_default_profile.clone(),
            external_editor: ExternalEditorConfig::default(),
        }
    }
}

pub(crate) fn api_profile_from_info(info: ApiAgentProfileInfo) -> ApiAgentProfile {
    let format = match info.format {
        ApiProviderFormat::OpenAi => "openai",
        ApiProviderFormat::Anthropic => "anthropic",
    };
    let proxy = info.proxy_mode.map(|mode| AgentProxyConfig {
        mode: match mode {
            AgentProxyMode::Follow => "follow",
            AgentProxyMode::ForceDirect => "force_direct",
            AgentProxyMode::ForceProxy => "force_proxy",
        }
        .to_string(),
        url: info.proxy_url,
        profile: info.proxy_profile,
    });
    ApiAgentProfile {
        id: info.id,
        name: info.name,
        format: format.to_string(),
        base_url: info.base_url,
        model: info.model,
        proxy,
        reasoning_effort: info.reasoning_effort,
        temperature: info.temperature,
        max_tokens: info.max_tokens,
        max_steps: info.max_steps,
    }
}

pub(crate) fn api_profile_to_info(profile: &ApiAgentProfile) -> ApiAgentProfileInfo {
    let format = match profile.format.as_str() {
        "anthropic" => ApiProviderFormat::Anthropic,
        _ => ApiProviderFormat::OpenAi,
    };
    let (proxy_mode, proxy_url, proxy_profile) = match profile.proxy.as_ref() {
        Some(proxy) => {
            let mode = match proxy.mode.as_str() {
                "force_direct" => AgentProxyMode::ForceDirect,
                "force_proxy" => AgentProxyMode::ForceProxy,
                _ => AgentProxyMode::Follow,
            };
            (Some(mode), proxy.url.clone(), proxy.profile.clone())
        }
        None => (None, None, None),
    };
    ApiAgentProfileInfo {
        id: profile.id.clone(),
        name: profile.name.clone(),
        format,
        base_url: profile.base_url.clone(),
        model: profile.model.clone(),
        proxy_mode,
        proxy_url,
        proxy_profile,
        reasoning_effort: profile.reasoning_effort.clone(),
        temperature: profile.temperature,
        max_tokens: profile.max_tokens,
        max_steps: profile.max_steps,
    }
}

pub(crate) fn load_editable_config(
    core: &WorkspaceCore,
) -> Result<(EditableConfig, Vec<ApiAgentProfile>, ExternalEditorConfig), CoreError> {
    let info = core.editable_config_full()?;
    let api_profiles = core
        .api_agent_profiles()?
        .into_iter()
        .map(api_profile_from_info)
        .collect();
    let editor = core
        .external_editor_config()
        .map(|editor| ExternalEditorConfig {
            preset: editor.preset,
            command: editor.command,
            args: editor.args,
        })
        .unwrap_or_default();
    Ok((info, api_profiles, editor))
}

fn build_snapshot(
    info: &EditableConfig,
    api_profiles: Vec<ApiAgentProfile>,
    external_editor: ExternalEditorConfig,
) -> ConfigSnapshot {
    let agent_configured =
        !info.agent_profiles.is_empty() || !api_profiles.is_empty() || info.agent_configured;
    ConfigSnapshot {
        agent_configured,
        api_profiles,
        external_editor,
        ..ConfigSnapshot::from(info)
    }
}

pub(crate) fn editor_config_info(editor: ExternalEditorConfig) -> ExternalEditorConfigInfo {
    ExternalEditorConfigInfo {
        configured: editor.is_configured(),
        preset: editor.preset,
        command: editor.command,
        args: editor.args,
    }
}

struct MonitorState {
    owner: Weak<ConfigService>,
    _monitor: gio::FileMonitor,
    debounce: Option<glib::SourceId>,
}

thread_local! {
    static CONFIG_MONITORS: RefCell<HashMap<usize, MonitorState>> = RefCell::new(HashMap::new());
}

pub struct ConfigService {
    core: Arc<WorkspaceCore>,
    windows: Arc<WindowRegistry>,
    snapshot: RwLock<ConfigSnapshot>,
    reload_generation: AtomicU64,
}

impl ConfigService {
    pub fn new(core: Arc<WorkspaceCore>, windows: Arc<WindowRegistry>) -> Arc<Self> {
        let initial = load_editable_config(&core)
            .map(|(info, api_profiles, external_editor)| {
                build_snapshot(&info, api_profiles, external_editor)
            })
            .unwrap_or_default();
        Arc::new(Self {
            core,
            windows,
            snapshot: RwLock::new(initial),
            reload_generation: AtomicU64::new(0),
        })
    }

    pub fn snapshot(&self) -> ConfigSnapshot {
        self.snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 主线程应用当前字号、正文字体与代码真等宽字体 CSS 并启动 `config.toml` 监听（幂等）。
    pub fn ensure_monitor_and_css(self: &Arc<Self>) {
        let snap = self.snapshot();
        let resolved_body = resolve_body_font(snap.body_font.as_deref());
        let resolved_code = resolve_code_font(snap.code_font.as_deref());
        update_editor_typography_css(
            snap.font_size,
            resolved_body.resolved_family.as_deref(),
            &resolved_code.code_family,
        );

        let key = Arc::as_ptr(self) as usize;
        let already = CONFIG_MONITORS.with(|monitors| {
            let mut monitors = monitors.borrow_mut();
            monitors.retain(|_, monitor| {
                if monitor.owner.strong_count() > 0 {
                    return true;
                }
                if let Some(timer) = monitor.debounce.take() {
                    timer.remove();
                }
                false
            });
            monitors.contains_key(&key)
        });
        if already || snap.config_path.is_empty() {
            return;
        }
        let config_path = Path::new(&snap.config_path);
        let Some(parent_dir) = config_path.parent() else {
            return;
        };
        let target_name = config_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.toml")
            .to_string();
        let dir_file = gio::File::for_path(parent_dir);
        let Ok(monitor) =
            dir_file.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        else {
            return;
        };
        let svc_weak = Arc::downgrade(self);
        monitor.connect_changed(move |_, file, other_file, event| {
            let matches_name = |f: &gio::File| {
                f.basename()
                    .and_then(|n| n.into_os_string().into_string().ok())
                    .is_some_and(|name| name == target_name)
            };
            let relevant = matches_name(file) || other_file.is_some_and(matches_name);
            if !relevant {
                return;
            }
            if !matches!(
                event,
                gio::FileMonitorEvent::Changed
                    | gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::Renamed
                    | gio::FileMonitorEvent::MovedIn
            ) {
                return;
            }
            let Some(svc) = svc_weak.upgrade() else {
                return;
            };
            CONFIG_MONITORS.with(|monitors| {
                let mut monitors = monitors.borrow_mut();
                let Some(state) = monitors.get_mut(&key) else {
                    return;
                };
                if let Some(old) = state.debounce.take() {
                    old.remove();
                }
                let svc_deb = Arc::downgrade(&svc);
                let src = glib::timeout_add_local_once(Duration::from_millis(120), move || {
                    CONFIG_MONITORS.with(|monitors| {
                        if let Some(s) = monitors.borrow_mut().get_mut(&key) {
                            s.debounce = None;
                        }
                    });
                    if let Some(svc_now) = svc_deb.upgrade() {
                        svc_now.reload_from_disk_async();
                    }
                });
                state.debounce = Some(src);
            });
        });

        CONFIG_MONITORS.with(|monitors| {
            monitors.borrow_mut().insert(
                key,
                MonitorState {
                    owner: Arc::downgrade(self),
                    _monitor: monitor,
                    debounce: None,
                },
            );
        });
    }

    pub fn reload_from_disk_async(self: &Arc<Self>) {
        let generation = self
            .reload_generation
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let svc_weak = Arc::downgrade(self);
        let core = Arc::clone(&self.core);
        glib::MainContext::default().spawn_local(async move {
            let loaded = gio::spawn_blocking(move || load_editable_config(&core))
                .await
                .ok()
                .and_then(Result::ok);
            let Some((info, api_profiles, editor)) = loaded else {
                return;
            };
            let Some(svc) = svc_weak.upgrade() else {
                return;
            };
            if svc.reload_generation.load(Ordering::Relaxed) == generation {
                svc.apply_full_if_changed(&info, api_profiles, editor, false);
            }
        });
    }

    #[cfg(test)]
    pub fn apply_saved_full(&self, info: &EditableConfig) {
        let current = self.snapshot();
        self.apply_full_if_changed(info, current.api_profiles, current.external_editor, true);
    }

    pub(crate) fn apply_saved_with_editor(
        &self,
        info: &EditableConfig,
        api_profiles: Vec<ApiAgentProfile>,
        editor: ExternalEditorConfig,
    ) {
        self.reload_generation.fetch_add(1, Ordering::Relaxed);
        self.apply_full_if_changed(info, api_profiles, editor, true);
    }

    fn apply_full_if_changed(
        &self,
        info: &EditableConfig,
        api_profiles: Vec<ApiAgentProfile>,
        external_editor: ExternalEditorConfig,
        force_broadcast: bool,
    ) {
        let next = build_snapshot(info, api_profiles, external_editor);
        let changed = {
            let mut guard = self.snapshot.write().unwrap_or_else(|e| e.into_inner());
            if !force_broadcast && *guard == next {
                false
            } else {
                *guard = next.clone();
                true
            }
        };
        if changed {
            let resolved_body = resolve_body_font(next.body_font.as_deref());
            let resolved_code = resolve_code_font(next.code_font.as_deref());
            update_editor_typography_css(
                next.font_size,
                resolved_body.resolved_family.as_deref(),
                &resolved_code.code_family,
            );
            self.windows.broadcast_config_changed(&next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_load_external_editor_and_api_profiles() {
        let temp = tempfile::tempdir().unwrap();
        let core = WorkspaceCore::in_directories(
            temp.path().join("config").to_string_lossy().into_owned(),
            temp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let core_path = core.editable_config_full().unwrap().config_path;
        std::fs::write(
            &core_path,
            r#"[external_editor]
preset = "zed"
command = "editor"
args = ["{file}:{line}"]

[agent]
default_profile = "ds"

[[agent.api_profiles]]
id = "ds"
name = "DeepSeek"
format = "openai"
base_url = "https://api.deepseek.com/v1"
model = "deepseek-flash"
"#,
        )
        .unwrap();
        let service = ConfigService::new(core, Arc::new(WindowRegistry::new()));
        let snap = service.snapshot();
        assert!(snap.agent_configured);
        assert_eq!(snap.api_profiles.len(), 1);
        assert_eq!(snap.api_profiles[0].id, "ds");
        assert_eq!(snap.api_profiles[0].model, "deepseek-flash");
        assert_eq!(
            snap.external_editor,
            ExternalEditorConfig {
                preset: Some("zed".into()),
                command: Some("editor".into()),
                args: vec!["{file}:{line}".into()],
            }
        );
    }
}
