// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 窗口级终端、Agent 启动闸门、「本次会话改动」面板、统一工具区回调与设置对话框协调。

use crate::agent::{
    AgentLaunchCallbacks, AgentLaunchTarget, AgentPanelCallbacks, ChangesCallbacks,
    CustomAgentDialog, launch_agent_with_snapshot_gate,
};
use crate::core::{PanelRegion, StaticToolKind};
use crate::dock::DockCallbacks;
use crate::services::ConfigSnapshot;
use crate::settings::{SettingsDialog, SettingsPage};
use crate::terminal::TerminalHostCallbacks;
use crate::window::actions::{apply_color_scheme, build_primary_menu};
use crate::window::commands::WindowCommand;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

fn resolve_profile_from_snapshot<'a>(
    snap: &'a ConfigSnapshot,
    target: &AgentLaunchTarget,
) -> Option<&'a hortus_config::AgentProfile> {
    match target {
        AgentLaunchTarget::DefaultProfile => {
            if let Some(def_id) = snap
                .agent_default_profile
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                snap.agent_profiles_full
                    .iter()
                    .find(|p| p.id == def_id)
                    .or_else(|| snap.agent_profiles_full.first())
            } else {
                snap.agent_profiles_full.first()
            }
        }
        AgentLaunchTarget::Profile { id, .. } => {
            snap.agent_profiles_full.iter().find(|p| p.id == *id)
        }
        AgentLaunchTarget::CustomCommand(_) => None,
    }
}

impl WindowInner {
    pub fn init_terminal_and_changes_panels(self: &Rc<Self>) {
        let weak_create = Rc::downgrade(self);
        let weak_update = Rc::downgrade(self);
        let weak_select = Rc::downgrade(self);
        let weak_close = Rc::downgrade(self);
        let weak_exit = Rc::downgrade(self);
        self.terminal_host.set_callbacks(TerminalHostCallbacks {
            on_tab_created: Rc::new(move |id, region, widget, title, icon| {
                if let Some(win) = weak_create.upgrade() {
                    win.tool_dock
                        .insert_terminal_tab(id, region, &widget, &title, icon);
                }
            }),
            on_tab_updated: Rc::new(move |id, title, icon| {
                if let Some(win) = weak_update.upgrade() {
                    win.tool_dock.update_terminal_tab(id, &title, icon);
                }
            }),
            on_request_select_tab: Rc::new(move |id| {
                if let Some(win) = weak_select.upgrade() {
                    win.tool_dock.select_terminal_tab(id);
                }
            }),
            on_request_close_tab: Rc::new(move |id| {
                if let Some(win) = weak_close.upgrade() {
                    win.tool_dock.close_terminal_tab(id);
                }
            }),
            on_agent_ended: Rc::new(move |sid, state, code| {
                if let Some(win) = weak_exit.upgrade() {
                    win.handle_agent_process_ended(sid, state, code);
                }
            }),
        });

        let weak_close_t = Rc::downgrade(self);
        let weak_emptied = Rc::downgrade(self);
        let weak_reveal = Rc::downgrade(self);
        let weak_collapse = Rc::downgrade(self);
        let weak_term_sel = Rc::downgrade(self);
        let weak_term_mov = Rc::downgrade(self);
        let weak_chg = Rc::downgrade(self);
        let weak_layout = Rc::downgrade(self);
        self.tool_dock.set_callbacks(DockCallbacks {
            on_request_close_terminal: Rc::new(move |tid| {
                if let Some(win) = weak_close_t.upgrade() {
                    win.terminal_host.close_tab_from_dock(tid);
                }
            }),
            on_region_emptied: Rc::new(move |region| {
                if let Some(win) = weak_emptied.upgrade() {
                    win.set_region_revealed(region, false);
                }
            }),
            on_region_reveal: Rc::new(move |region| {
                if let Some(win) = weak_reveal.upgrade() {
                    win.set_region_revealed(region, true);
                }
            }),
            on_region_collapse: Rc::new(move |region| {
                if let Some(win) = weak_collapse.upgrade() {
                    win.set_region_revealed(region, false);
                }
            }),
            on_terminal_selected: Rc::new(move |tid| {
                if let Some(win) = weak_term_sel.upgrade() {
                    win.terminal_host.mark_active_tab(tid);
                }
            }),
            on_terminal_moved: Rc::new(move |tid, region| {
                if let Some(win) = weak_term_mov.upgrade() {
                    win.terminal_host.set_tab_region(tid, region);
                }
            }),
            on_static_tool_shown: Rc::new(move |kind| {
                if let Some(win) = weak_chg.upgrade() {
                    win.handle_static_tool_shown(kind);
                }
            }),
            on_layout_changed: Rc::new(move || {
                if let Some(win) = weak_layout.upgrade() {
                    win.schedule_layout_save();
                }
            }),
        });

        let weak_open = Rc::downgrade(self);
        let weak_rb = Rc::downgrade(self);
        let weak_c_toast = Rc::downgrade(self);
        let weak_win = Rc::downgrade(self);
        self.changes_panel.set_callbacks(ChangesCallbacks {
            on_open_note: Rc::new(move |relpath| {
                if let Some(win) = weak_open.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath,
                        heading: None,
                    });
                }
            }),
            on_rolled_back: Rc::new(move |paths: Vec<String>| {
                if let Some(win) = weak_rb.upgrade() {
                    win.handle_changes_rolled_back(&paths);
                }
            }),
            on_toast: Rc::new(move |msg: String| {
                if let Some(win) = weak_c_toast.upgrade() {
                    win.show_toast(&msg);
                }
            }),
            parent_window: Rc::new(move || weak_win.upgrade().map(|w| w.window.clone())),
        });

        let weak_ag_settings = Rc::downgrade(self);
        let weak_ag_changes = Rc::downgrade(self);
        let weak_ag_term = Rc::downgrade(self);
        let weak_ag_dirty = Rc::downgrade(self);
        let weak_ag_settled = Rc::downgrade(self);
        let weak_ag_toast = Rc::downgrade(self);
        let weak_ag_note = Rc::downgrade(self);
        let weak_ag_tag = Rc::downgrade(self);
        let weak_ag_ext = Rc::downgrade(self);
        let weak_ag_exp = Rc::downgrade(self);
        let weak_ag_query_note = Rc::downgrade(self);
        let weak_ag_query_sel = Rc::downgrade(self);
        let weak_ag_insert = Rc::downgrade(self);
        self.agent_panel.set_callbacks(AgentPanelCallbacks {
            on_open_settings: Rc::new(move || {
                if let Some(win) = weak_ag_settings.upgrade() {
                    win.send_command(WindowCommand::OpenSettings(Some(SettingsPage::Agent)));
                }
            }),
            on_open_changes: Rc::new(move || {
                if let Some(win) = weak_ag_changes.upgrade() {
                    win.activate_static_tool(StaticToolKind::Changes);
                }
            }),
            on_open_terminal_fallback: Rc::new(move || {
                if let Some(win) = weak_ag_term.upgrade() {
                    win.open_agent_terminal_fallback();
                }
            }),
            on_changes_dirty: Rc::new(move || {
                if let Some(win) = weak_ag_dirty.upgrade() {
                    win.changes_panel.refresh();
                }
            }),
            on_turn_settled: Rc::new(move || {
                if let Some(win) = weak_ag_settled.upgrade() {
                    win.changes_panel.refresh();
                    win.refresh_vault_tabs_and_broadcast();
                }
            }),
            on_toast: Rc::new(move |msg: String| {
                if let Some(win) = weak_ag_toast.upgrade() {
                    win.show_toast(&msg);
                }
            }),
            on_open_note: Rc::new(move |target: String, heading: Option<String>| {
                if let Some(win) = weak_ag_note.upgrade() {
                    win.send_command(WindowCommand::ResolveWikilink {
                        source_note: crate::agent::message_renderer::VIRTUAL_AGENT_DOC_ID
                            .to_string(),
                        raw_target: target,
                        heading,
                    });
                }
            }),
            on_open_tag: Rc::new(move |tag: String| {
                if let Some(win) = weak_ag_tag.upgrade() {
                    win.send_command(WindowCommand::OpenTagFromReading(tag));
                }
            }),
            on_open_external: Rc::new(move |url: String| {
                if let Some(win) = weak_ag_ext.upgrade()
                    && (url.starts_with("http://") || url.starts_with("https://"))
                {
                    let launcher = gtk4::UriLauncher::new(&url);
                    launcher.launch(Some(&win.window), gio::Cancellable::NONE, |_| {});
                }
            }),
            on_export_diagram: Rc::new(move |kind, meta| {
                if let Some(win) = weak_ag_exp.upgrade() {
                    win.prompt_and_export_diagram(kind, meta);
                }
            }),
            on_query_active_note: Rc::new(move || {
                weak_ag_query_note
                    .upgrade()
                    .and_then(|win| win.active_tab_path())
            }),
            on_query_active_selection: Rc::new(move || {
                let win = weak_ag_query_sel.upgrade()?;
                let text = win.active_note_selection()?;
                Some((win.active_tab_path(), text))
            }),
            on_insert_reply: Rc::new(move |raw_md: String| {
                if let Some(win) = weak_ag_insert.upgrade() {
                    let _ = win.insert_text_at_active_editor_cursor(&raw_md);
                }
            }),
        });
    }

    pub fn send_path_to_terminal(self: &Rc<Self>) {
        let Some(relpath) = self.active_tab_path() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSendPathNoNote));
            return;
        };
        let fallback = self.tool_dock.preferred_terminal_region();
        let (_id, region, quoted) = self.terminal_host.send_note_path(&relpath, fallback);
        self.set_region_revealed(region, true);
        self.show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastSentPath, quoted));
    }

    pub fn active_note_selection(&self) -> Option<String> {
        let active_path = self.active_tab_path()?;
        let st = self.state.borrow();
        let tab = st.tabs.get(&active_path)?;
        if tab.editing {
            let (start, end) = tab.edit_buffer.selection_bounds()?;
            let txt = tab.edit_buffer.text(&start, &end, true).to_string();
            if txt.is_empty() { None } else { Some(txt) }
        } else {
            let reading = tab.reading.as_ref()?;
            let mut parts = Vec::new();
            for (_tv, buf) in reading.text_views() {
                if let Some((start, end)) = buf.selection_bounds() {
                    let s = start.text(&end).to_string();
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
    }

    pub fn send_selection_to_terminal(self: &Rc<Self>) {
        let Some(text) = self.active_note_selection() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSendSelEmpty));
            return;
        };
        let fallback = self.tool_dock.preferred_terminal_region();
        if let Some((_id, region, _)) = self.terminal_host.send_selection(&text, fallback) {
            self.set_region_revealed(region, true);
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSentSelection));
        } else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSelControlOnly));
        }
    }

    pub fn launch_agent_action(self: &Rc<Self>) {
        let region = self.preferred_region_for_agent_target(&AgentLaunchTarget::DefaultProfile);
        self.launch_agent_in_region(region);
    }

    pub fn launch_agent_profile_action(self: &Rc<Self>, profile_id: &str) {
        let target = AgentLaunchTarget::Profile {
            id: profile_id.to_string(),
            name: String::new(),
        };
        let region = self.preferred_region_for_agent_target(&target);
        self.launch_agent_profile_in_region(region, profile_id);
    }

    fn preferred_region_for_agent_target(&self, target: &AgentLaunchTarget) -> PanelRegion {
        let is_structured = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| s.config.snapshot())
            .is_some_and(|snap| {
                resolve_profile_from_snapshot(&snap, target)
                    .is_some_and(crate::agent::protocol_bridge::is_structured_profile)
            });
        if is_structured {
            self.tool_dock
                .static_tool_region(StaticToolKind::Agent)
                .unwrap_or_else(|| StaticToolKind::Agent.default_region())
        } else {
            self.tool_dock.preferred_terminal_region()
        }
    }

    /// Agent 面板「在终端打开」兜底入口：优先启动旧式非结构化终端配置档，
    /// 否则直接打开干净交互式终端并展开区域，避免回环或误弹 `{guide}` 告警。
    pub fn open_agent_terminal_fallback(self: &Rc<Self>) {
        let services = self.state.borrow().services.clone();
        let Some(services) = services else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCoreNotReady));
            return;
        };
        let snap = services.config.snapshot();
        let region = self.tool_dock.preferred_terminal_region();
        let is_legacy_terminal_profile = |p: &hortus_config::AgentProfile| {
            !crate::agent::protocol_bridge::is_structured_profile(p)
                && !p.command.trim().is_empty()
                && p.args.iter().any(|arg| arg.contains("{guide}"))
        };

        if let Some(default_prof) =
            resolve_profile_from_snapshot(&snap, &AgentLaunchTarget::DefaultProfile)
            && is_legacy_terminal_profile(default_prof)
        {
            self.launch_terminal_agent_with_gate(
                services,
                region,
                AgentLaunchTarget::Profile {
                    id: default_prof.id.clone(),
                    name: default_prof.name.clone(),
                },
            );
            return;
        }
        if let Some(legacy_prof) = snap
            .agent_profiles_full
            .iter()
            .find(|p| is_legacy_terminal_profile(p))
        {
            self.launch_terminal_agent_with_gate(
                services,
                region,
                AgentLaunchTarget::Profile {
                    id: legacy_prof.id.clone(),
                    name: legacy_prof.name.clone(),
                },
            );
            return;
        }
        if snap.agent_profiles_full.is_empty()
            && snap
                .agent_command
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty())
            && snap.agent_args.iter().any(|arg| arg.contains("{guide}"))
        {
            self.launch_terminal_agent_with_gate(
                services,
                region,
                AgentLaunchTarget::DefaultProfile,
            );
            return;
        }

        self.terminal_host.open_shell_in_region(region);
        self.set_region_revealed(region, true);
    }

    pub fn launch_agent_in_region(self: &Rc<Self>, target_region: PanelRegion) {
        self.launch_agent_target_in_region(target_region, AgentLaunchTarget::DefaultProfile);
    }

    pub fn launch_agent_profile_in_region(
        self: &Rc<Self>,
        target_region: PanelRegion,
        profile_id: &str,
    ) {
        let profile_name = self
            .state
            .borrow()
            .services
            .as_ref()
            .and_then(|s| {
                s.config
                    .snapshot()
                    .agent_profiles
                    .into_iter()
                    .find(|p| p.id == profile_id)
                    .map(|p| p.name)
            })
            .unwrap_or_default();
        self.launch_agent_target_in_region(
            target_region,
            AgentLaunchTarget::Profile {
                id: profile_id.to_string(),
                name: profile_name,
            },
        );
    }

    pub fn launch_custom_agent_in_region(
        self: &Rc<Self>,
        target_region: PanelRegion,
        command: String,
    ) {
        self.launch_agent_target_in_region(
            target_region,
            AgentLaunchTarget::CustomCommand(command),
        );
    }

    pub fn open_custom_agent_dialog(self: &Rc<Self>, target_region: Option<PanelRegion>) {
        let core = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| Arc::clone(&s.core));
        let Some(core) = core else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCoreNotReady));
            return;
        };
        let old = self.state.borrow_mut().custom_agent_dialog.take();
        if let Some(old) = old {
            old.force_close();
        }
        let region = target_region.unwrap_or_else(|| self.tool_dock.preferred_terminal_region());
        let weak_launch = Rc::downgrade(self);
        let dlg = CustomAgentDialog::new(
            core,
            Rc::new(move |cmd| {
                if let Some(win) = weak_launch.upgrade() {
                    win.launch_custom_agent_in_region(region, cmd);
                }
            }),
        );
        let weak_close = Rc::downgrade(self);
        dlg.connect_closed(move |closed_dlg| {
            if let Some(win) = weak_close.upgrade() {
                let mut st = win.state.borrow_mut();
                if st
                    .custom_agent_dialog
                    .as_ref()
                    .is_some_and(|cur| cur.same_instance(closed_dlg))
                {
                    st.custom_agent_dialog = None;
                }
            }
        });
        self.state.borrow_mut().custom_agent_dialog = Some(dlg.clone());
        dlg.present(&self.window);
    }

    #[cfg(feature = "automation")]
    pub fn custom_agent_dialog(&self) -> Option<CustomAgentDialog> {
        self.state.borrow().custom_agent_dialog.clone()
    }

    pub fn sync_agent_profiles_menus(&self, cfg: &ConfigSnapshot) {
        if self.is_standalone() {
            self.primary_menu_button
                .set_menu_model(Some(&crate::window::menu::build_standalone_primary_menu()));
            return;
        }
        self.primary_menu_button
            .set_menu_model(Some(&build_primary_menu(&cfg.agent_profiles)));
        let items: Vec<(String, String)> = cfg
            .agent_profiles
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        self.tool_dock.set_agent_profiles(items);
        self.agent_panel.set_profiles(
            cfg.agent_profiles_full.clone(),
            cfg.agent_default_profile.clone(),
        );
    }

    fn launch_agent_target_in_region(
        self: &Rc<Self>,
        target_region: PanelRegion,
        target: AgentLaunchTarget,
    ) {
        let services = self.state.borrow().services.clone();
        let Some(services) = services else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCoreNotReady));
            return;
        };
        let snap = services.config.snapshot();
        if let Some(profile) = resolve_profile_from_snapshot(&snap, &target)
            && crate::agent::protocol_bridge::is_structured_profile(profile)
        {
            if !self.is_standalone() {
                self.tool_dock
                    .open_or_move_static_tool(StaticToolKind::Agent, target_region, true);
                if !self.agent_panel.select_profile_by_id(&profile.id) {
                    self.agent_panel.set_profiles(
                        snap.agent_profiles_full.clone(),
                        snap.agent_default_profile.clone(),
                    );
                    let _ = self.agent_panel.select_profile_by_id(&profile.id);
                }
                self.agent_panel.focus_input();
            }
            return;
        }
        self.launch_terminal_agent_with_gate(services, target_region, target);
    }

    fn launch_terminal_agent_with_gate(
        self: &Rc<Self>,
        services: Arc<crate::services::AppServices>,
        target_region: PanelRegion,
        target: AgentLaunchTarget,
    ) {
        let login_path = self.state.borrow().login_path.clone();
        let weak_toast = Rc::downgrade(self);
        let weak_settings = Rc::downgrade(self);
        let weak_changed = Rc::downgrade(self);
        let weak_alert = Rc::downgrade(self);
        let weak_vault = Rc::downgrade(self);
        let weak_disp = Rc::downgrade(self);
        launch_agent_with_snapshot_gate(
            &self.window,
            services,
            self.terminal_host.clone(),
            target_region,
            login_path,
            target,
            AgentLaunchCallbacks {
                on_toast: Rc::new(move |msg| {
                    if let Some(win) = weak_toast.upgrade() {
                        win.show_toast(&msg);
                    }
                }),
                on_open_agent_settings: Rc::new(move || {
                    if let Some(win) = weak_settings.upgrade() {
                        win.send_command(WindowCommand::OpenSettings(Some(SettingsPage::Agent)));
                    }
                }),
                on_session_changed: Rc::new(move || {
                    if let Some(win) = weak_changed.upgrade() {
                        win.changes_panel.refresh();
                    }
                }),
                on_alert: Rc::new(move |dlg: adw::AlertDialog| {
                    if let Some(win) = weak_alert.upgrade() {
                        let mut st = win.state.borrow_mut();
                        st.last_alert = Some(dlg.heading().unwrap_or_default().to_string());
                        st.last_alert_dialog.set(Some(&dlg));
                    }
                }),
                current_vault_root: Rc::new(move || {
                    weak_vault
                        .upgrade()
                        .and_then(|w| w.state.borrow().vault_root())
                }),
                is_disposing: Rc::new(move || {
                    weak_disp
                        .upgrade()
                        .is_none_or(|w| w.state.borrow().disposing)
                }),
            },
        );
    }

    pub fn build_settings_dialog(self: &Rc<Self>) -> Option<SettingsDialog> {
        let (services, login_path) = {
            let st = self.state.borrow();
            (st.services.clone(), st.login_path.clone())
        };
        let Some(services) = services else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCoreNotReady));
            return None;
        };
        let scheme = crate::window::actions::current_color_scheme();
        let weak_toast = Rc::downgrade(self);
        let weak_scheme = Rc::downgrade(self);
        let weak_vault = Rc::downgrade(self);
        let core_scheme = Arc::clone(&services.core);
        Some(SettingsDialog::new(
            services,
            login_path,
            scheme,
            Rc::new(move |msg| {
                if let Some(win) = weak_toast.upgrade() {
                    win.show_toast(&msg);
                }
            }),
            Rc::new(move |choice| {
                apply_color_scheme(choice);
                let digests =
                    crate::services::ui_prefs::save_color_scheme_with_digests(&core_scheme, choice)
                        .ok();
                if let Some(win) = weak_scheme.upgrade() {
                    win.sync_color_scheme_action_with_digests(choice, digests.as_ref());
                }
                digests
            }),
            Rc::new(move || {
                weak_vault
                    .upgrade()
                    .and_then(|w| w.state.borrow().vault_root())
            }),
        ))
    }

    pub fn open_settings_dialog(self: &Rc<Self>, page: Option<SettingsPage>) {
        let old = self.state.borrow_mut().settings_dialog.take();
        if let Some(old) = old {
            old.force_close();
        }
        if let Some(dlg) = self.build_settings_dialog() {
            let weak = Rc::downgrade(self);
            dlg.connect_closed(move |closed_dlg| {
                if let Some(win) = weak.upgrade() {
                    let mut st = win.state.borrow_mut();
                    if st
                        .settings_dialog
                        .as_ref()
                        .is_some_and(|cur| cur.same_instance(closed_dlg))
                    {
                        st.settings_dialog = None;
                    }
                }
            });
            self.state.borrow_mut().settings_dialog = Some(dlg.clone());
            dlg.present(&self.window, page);
        }
    }

    #[cfg(feature = "automation")]
    pub fn settings_dialog(&self) -> Option<SettingsDialog> {
        self.state.borrow().settings_dialog.clone()
    }

    pub fn apply_config_update(self: &Rc<Self>, cfg: &ConfigSnapshot) {
        let resolved_body = crate::platform::body_font::resolve_body_font(cfg.body_font.as_deref());
        let resolved_code = crate::platform::monospace::resolve_code_font(cfg.code_font.as_deref());
        crate::platform::style::update_editor_typography_css(
            cfg.font_size,
            resolved_body.resolved_family.as_deref(),
            &resolved_code.code_family,
        );
        self.terminal_host.apply_font(cfg.terminal_font.clone());
        self.agent_panel
            .apply_typography(cfg.font_size, &resolved_code.code_family);
        self.sync_agent_profiles_menus(cfg);
        let (live_previews, live_blocks, edit_tables, readings) = {
            let st = self.state.borrow();
            let lps: Vec<_> = st.tabs.values().map(|t| t.live_preview.clone()).collect();
            let lbs: Vec<_> = st
                .tabs
                .values()
                .map(|t| t.live_preview_blocks.clone())
                .collect();
            let mut tables = Vec::new();
            let mut readings = Vec::new();
            for tab in st.tabs.values() {
                tables.push(tab.edit_buffer.tag_table());
                if let Some(ref reading) = tab.reading {
                    readings.push(reading.clone());
                }
            }
            (lps, lbs, tables, readings)
        };
        for table in edit_tables {
            crate::platform::style::apply_tag_table_monospace_family(
                &table,
                &resolved_code.code_family,
            );
        }
        for reading in readings {
            reading.apply_code_font(&resolved_code.code_family);
        }
        for lb in live_blocks {
            lb.refresh_typography(cfg.font_size, &resolved_code.code_family);
        }
        for lp in live_previews {
            lp.refresh_typography(cfg.font_size);
        }
        self.refresh_all_reading_tabs();
    }

    fn handle_agent_process_ended(
        self: &Rc<Self>,
        sid: String,
        state: &'static str,
        code: Option<i32>,
    ) {
        let core = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| Arc::clone(&s.core));
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            if let Some(core_bg) = core {
                let _ = gio::spawn_blocking(move || {
                    core_bg.mark_agent_session(sid, state.into(), code)
                })
                .await;
            }
            let Some(win) = weak.upgrade() else {
                return;
            };
            if win.state.borrow().disposing {
                return;
            }
            win.changes_panel.refresh();
            win.refresh_vault_tabs_and_broadcast();
            if state == "exited"
                && let Some(exit_code) = code
            {
                win.show_toast(&crate::i18n::fmt1(
                    crate::i18n::Key::ToastAgentExited,
                    exit_code,
                ));
            }
        });
    }

    fn handle_changes_rolled_back(self: &Rc<Self>, paths: &[String]) {
        self.sync_paths_with_disk(paths, true);
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows.notify_vault_written(reg_id, &root, paths);
        }
    }

    pub(crate) fn refresh_vault_tabs_and_broadcast(self: &Rc<Self>) {
        let open_paths: Vec<String> = self.state.borrow().tabs.keys().cloned().collect();
        self.sync_paths_with_disk(&open_paths, false);
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows
                .notify_vault_written(reg_id, &root, &open_paths);
        }
    }

    pub(crate) fn sync_paths_with_disk(
        self: &Rc<Self>,
        paths: &[String],
        close_clean_missing: bool,
    ) {
        let Some(vault_root) = self.state.borrow().vault_root() else {
            return;
        };
        let targets: Vec<String> = if paths.is_empty() {
            self.state.borrow().tabs.keys().cloned().collect()
        } else {
            paths.to_vec()
        };
        self.flush_inline_editors_for_paths(&targets, false);
        let mut to_close = Vec::new();
        let mut to_refresh = Vec::new();
        {
            let st = self.state.borrow();
            for rel in targets {
                let Some(tab) = st.tabs.get(&rel) else {
                    continue;
                };
                let abs = Path::new(&vault_root).join(&rel);
                if abs.exists() {
                    to_refresh.push(rel);
                } else if close_clean_missing
                    && !tab.edit_state.borrow().dirty
                    && !(tab.editing && tab.live_preview_blocks.is_inline_editing())
                    && tab.session.as_ref().is_some_and(|s| {
                        s.persistence() == hortus_ffi::DocumentPersistence::Persisted
                    })
                {
                    to_close.push(rel);
                } else {
                    to_refresh.push(rel);
                }
            }
        }
        if !to_close.is_empty() {
            let mut st = self.state.borrow_mut();
            for rel in &to_close {
                st.force_close.insert(rel.clone());
            }
        }
        for rel in &to_close {
            self.close_tab_by_path(rel);
        }
        for rel in &to_refresh {
            self.refresh_document_tab(rel);
        }
        self.refresh_knowledge_after_write();
    }

    pub fn notify_sibling_windows_written(&self, paths: &[String]) {
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows.notify_vault_written(reg_id, &root, paths);
        }
    }

    pub fn notify_sibling_windows_renamed(&self, renames: &[(String, String)]) {
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows.notify_vault_renamed(reg_id, &root, renames);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::CliOptions;
    use crate::window::HortusWindow;
    use std::cell::RefCell;

    #[test]
    fn reopening_settings_and_custom_agent_dialogs_avoids_refcell_panic_and_cycles() {
        crate::platform::style::run_on_gtk_test_thread(
            "reopening_settings_and_custom_agent_dialogs_avoids_refcell_panic_and_cycles",
            || {
                let app = adw::Application::builder()
                    .application_id("org.hortus.test.ReopenDialogs")
                    .flags(gio::ApplicationFlags::NON_UNIQUE)
                    .build();
                let weak_slot: Rc<RefCell<Option<std::rc::Weak<WindowInner>>>> =
                    Rc::new(RefCell::new(None));
                let weak_slot_act = Rc::clone(&weak_slot);
                app.connect_activate(move |app| {
                    let win = HortusWindow::new(app, CliOptions::default());
                    if let Ok((services, _)) = crate::services::AppServices::init_blocking() {
                        win.inner.state.borrow_mut().services = Some(services);
                    }
                    *weak_slot_act.borrow_mut() = Some(win.downgrade());
                    win.present();

                    // 连续两次打开设置弹窗：旧弹窗关闭、新弹窗可用且无 RefCell 重入 panic
                    win.inner
                        .open_settings_dialog(Some(SettingsPage::Appearance));
                    let first_settings = win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("first settings dialog");
                    win.inner.open_settings_dialog(Some(SettingsPage::Agent));
                    let second_settings = win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("second settings dialog");
                    assert!(
                        !first_settings.same_instance(&second_settings),
                        "second settings dialog should replace the first"
                    );
                    second_settings.select_page(SettingsPage::Terminal);
                    drop(first_settings);
                    drop(second_settings);

                    // 连续两次打开自定义 Agent 弹窗：旧弹窗关闭、新弹窗可用且无 RefCell 重入 panic
                    win.inner
                        .open_custom_agent_dialog(Some(PanelRegion::Bottom));
                    let first_custom = win
                        .inner
                        .state
                        .borrow()
                        .custom_agent_dialog
                        .clone()
                        .expect("first custom dialog");
                    win.inner.open_custom_agent_dialog(Some(PanelRegion::Right));
                    let second_custom = win
                        .inner
                        .state
                        .borrow()
                        .custom_agent_dialog
                        .clone()
                        .expect("second custom dialog");
                    assert!(
                        !first_custom.same_instance(&second_custom),
                        "second custom dialog should replace the first"
                    );
                    drop(first_custom);
                    drop(second_custom);

                    let gtk_win = win.inner.window.clone();
                    drop(win);
                    let app_on_close = app.clone();
                    let app_timeout = app.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(3000),
                        move || {
                            app_timeout.quit();
                        },
                    );
                    glib::idle_add_local_once(move || {
                        // libadwaita 1.9+ 的 AdwDialogHost 会拦截前序 close-request 逐层关闭活动 AdwDialog，
                        // 随后再次 close() 进入 handle_window_close() -> teardown() 并销毁主窗。
                        gtk_win.close();
                        let gtk_win_2 = gtk_win.clone();
                        let app_2 = app_on_close.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(350),
                            move || {
                                for _ in 0..3 {
                                    if gtk_win_2.is_visible() {
                                        gtk_win_2.close();
                                    }
                                }
                                if gtk_win_2.is_visible() {
                                    gtk_win_2.destroy();
                                }
                                glib::idle_add_local_once(move || app_2.quit());
                            },
                        );
                    });
                });
                app.run_with_args(&Vec::<String>::new());
                let weak = weak_slot
                    .borrow()
                    .as_ref()
                    .expect("activate should construct HortusWindow")
                    .clone();
                assert_eq!(
                    weak.strong_count(),
                    0,
                    "WindowInner remained strongly referenced after reopening dialogs and closing"
                );
            },
        );
    }
}
