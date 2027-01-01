// Hortus - Linux GTK4 + libadwaita
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::agent::protocol_bridge::RuntimeFactory;
use crate::core::{CliOptions, StaticToolKind};
use crate::services::AppServices;
use crate::test_support::{pump_ms, pump_until_ms, wait_for_note};
use crate::window::HortusWindow;
use hortus_config::{AgentProfile, AgentProxyConfig, EditableConfigInput};
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

pub fn configure_agent_profiles(
    core: &Arc<WorkspaceCore>,
    profiles: Vec<AgentProfile>,
    default_id: &str,
) {
    let full = core.editable_config_full().expect("editable_config_full");
    let input = EditableConfigInput {
        settings: full.settings,
        agent_command: full.agent_command,
        agent_args: full.agent_args,
    };
    core.save_editable_config_full(input, profiles, Some(default_id.into()), Some(full.digest))
        .expect("save_editable_config_full");
}

pub fn acp_profile_with(id: &str, name: &str, command: &str, args: &[&str]) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: command.into(),
        args: args.iter().map(|s| (*s).to_string()).collect(),
        adapter: Some("acp".into()),
        home_mode: Some("native".into()),
        env: BTreeMap::new(),
        env_unset: Vec::new(),
        proxy: Some(AgentProxyConfig {
            mode: "follow".into(),
            url: None,
            profile: None,
        }),
    }
}

pub fn codex_profile(id: &str, name: &str) -> AgentProfile {
    AgentProfile {
        id: id.into(),
        name: name.into(),
        command: "codex".into(),
        args: vec!["app-server".into(), "--stdio".into()],
        adapter: Some("codex".into()),
        home_mode: Some("native".into()),
        env: BTreeMap::new(),
        env_unset: Vec::new(),
        proxy: Some(AgentProxyConfig {
            mode: "follow".into(),
            url: None,
            profile: None,
        }),
    }
}

pub struct AgentWindowConfig<'a> {
    pub cfg_dir: &'a Path,
    pub data_dir: &'a Path,
    pub vault_dir: &'a Path,
    pub profiles: Vec<AgentProfile>,
    pub default_profile: &'a str,
    pub width: i32,
    pub height: i32,
    pub activate_agent_tool: bool,
    pub auto_preconnect: bool,
    pub factory: Option<Arc<dyn RuntimeFactory>>,
    pub login_proxy_env: BTreeMap<String, String>,
}

impl<'a> AgentWindowConfig<'a> {
    pub fn new(
        cfg_dir: &'a Path,
        data_dir: &'a Path,
        vault_dir: &'a Path,
        profiles: Vec<AgentProfile>,
        default_profile: &'a str,
    ) -> Self {
        Self {
            cfg_dir,
            data_dir,
            vault_dir,
            profiles,
            default_profile,
            width: 1360,
            height: 920,
            activate_agent_tool: false,
            auto_preconnect: false,
            factory: None,
            login_proxy_env: BTreeMap::new(),
        }
    }
}

pub fn open_agent_test_window(
    app: &adw::Application,
    cfg: AgentWindowConfig<'_>,
) -> (Arc<WorkspaceCore>, HortusWindow) {
    let cache_dir = cfg.data_dir.join("cache");
    std::fs::create_dir_all(cfg.cfg_dir).expect("create cfg_dir");
    std::fs::create_dir_all(&cache_dir).expect("create cache_dir");
    let core = WorkspaceCore::in_directories_with_data(
        cfg.cfg_dir.to_string_lossy().into_owned(),
        cache_dir.to_string_lossy().into_owned(),
        cfg.data_dir.to_string_lossy().into_owned(),
    )
    .expect("workspace core");
    configure_agent_profiles(&core, cfg.profiles, cfg.default_profile);
    let services = AppServices::init_for_test(Arc::clone(&core));
    let win = HortusWindow::new_with_services(
        app,
        CliOptions {
            width: Some(cfg.width),
            height: Some(cfg.height),
            ..CliOptions::default()
        },
        Some(services),
    );
    win.inner
        .panels()
        .agent_panel
        .set_auto_preconnect_enabled_for_test(cfg.auto_preconnect);
    if let Some(factory) = cfg.factory {
        win.inner.panels().agent_panel.set_runtime_factory(factory);
    }
    win.present();
    win.inner.open_vault_path(cfg.vault_dir.to_path_buf());
    assert!(
        pump_until_ms(5000, || {
            win.inner.state.borrow().scan_complete
                && win.inner.panels().agent_panel.visible_stack_page() == "chat"
        }),
        "vault scan and agent panel initialization should converge"
    );
    if !cfg.login_proxy_env.is_empty() {
        let (vault_root, vault_handle, login_path) = {
            let mut st = win.inner.state.borrow_mut();
            st.login_proxy_env = cfg.login_proxy_env.clone();
            (st.vault_root(), st.vault_handle(), st.login_path.clone())
        };
        win.inner.panels().agent_panel.set_vault_context(
            Arc::clone(&core),
            vault_root,
            vault_handle,
            login_path,
            cfg.login_proxy_env,
        );
    }
    if cfg.activate_agent_tool {
        win.inner.activate_static_tool(StaticToolKind::Agent);
        pump_ms(80);
    }
    (core, win)
}

pub fn open_and_wait_note(win: &HortusWindow, relpath: &str) {
    win.inner.open_note_at(relpath, None);
    wait_for_note(&win.inner, relpath);
}
