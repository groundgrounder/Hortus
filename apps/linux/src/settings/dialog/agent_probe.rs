// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置对话框 Agent 静态发现、可执行路径探测与显式按需连接测试。

use super::{ConnTestFeedback, SettingsDialog, SettingsInner};
use crate::agent::protocol_bridge::{
    build_probe_session_config, current_process_proxy_env, localize_runtime_error,
};
use crate::i18n::{Key, fmt1, tr};
use crate::settings::agent_profile_form::{
    EditableProfile, adapter_from_protocol_index, build_proxy_for_ui, is_detected_agent_configured,
    parse_arguments, parse_env_overrides, parse_env_unset, validate_proxy_url,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{Adapter, ProbeOutcome, Timeouts};
use hortus_config::AgentProxyConfig;
use hortus_ffi::{AgentProbeInfo, DiscoveredProtocolAgentInfo};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

impl SettingsDialog {
    pub(super) fn cancel_connection_test(inner: &Rc<SettingsInner>) {
        {
            let mut st = inner.state.borrow_mut();
            if let Some(flag) = st.conn_cancel.take() {
                flag.store(true, Ordering::Release);
            }
            st.conn_test_gen = st.conn_test_gen.wrapping_add(1);
            st.probe_gen = st.probe_gen.wrapping_add(1);
            st.conn_testing = false;
            st.conn_result = None;
            #[cfg(any(test, feature = "automation"))]
            {
                st.last_probe = None;
            }
        }
        Self::sync_conn_test_ui(inner);
    }

    fn format_probe_server_title(outcome: &ProbeOutcome) -> String {
        let name = outcome
            .server
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                outcome
                    .server
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(match outcome.adapter {
                Adapter::Acp => "ACP",
                Adapter::Codex => "Codex",
            });
        match outcome
            .server
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(version) => format!("{name} · {version}"),
            None => name.to_string(),
        }
    }

    pub(super) fn sync_conn_test_ui(inner: &Rc<SettingsInner>) {
        if Self::selected_api_profile(inner).is_some() {
            Self::sync_api_conn_test_ui(inner);
            return;
        }
        let (testing, result, has_selection) = {
            let st = inner.state.borrow();
            (
                st.conn_testing,
                st.conn_result.clone(),
                st.selected_profile.is_some(),
            )
        };
        let cmd_non_empty = !inner.command_entry.text().trim().is_empty();
        inner
            .conn_test_btn
            .set_sensitive(has_selection && cmd_non_empty && !testing);
        inner.conn_spinner.set_visible(testing);
        inner.conn_spinner.set_spinning(testing);
        inner.conn_testing_label.set_visible(testing);
        inner.conn_cancel_btn.set_visible(testing);

        while let Some(child) = inner.conn_caps_box.first_child() {
            inner.conn_caps_box.remove(&child);
        }
        inner.conn_caps_box.set_visible(false);

        for cls in [
            "hortus-settings-probe-ok",
            "hortus-settings-conn-warn",
            "hortus-settings-probe-err",
        ] {
            inner.conn_result_icon.remove_css_class(cls);
            inner.conn_result_label.remove_css_class(cls);
        }

        let Some(feedback) = result else {
            inner.conn_result_box.set_visible(false);
            inner.conn_result_label.set_label("");
            return;
        };

        inner.conn_result_box.set_visible(true);
        match feedback {
            ConnTestFeedback::Success(outcome) => {
                inner
                    .conn_result_icon
                    .set_icon_name(Some("object-select-symbolic"));
                inner
                    .conn_result_icon
                    .add_css_class("hortus-settings-probe-ok");
                inner
                    .conn_result_label
                    .add_css_class("hortus-settings-probe-ok");
                inner
                    .conn_result_label
                    .set_label(&Self::format_probe_server_title(&outcome));

                let mut chips = Vec::new();
                if outcome.capabilities.load_session || outcome.capabilities.resume_session {
                    chips.push(tr(Key::SettingsCapabilityResume));
                }
                if outcome.capabilities.mcp_stdio {
                    chips.push(tr(Key::SettingsCapabilityMcp));
                }
                if outcome.capabilities.interactive_approval {
                    chips.push(tr(Key::SettingsCapabilityApproval));
                }
                if outcome.capabilities.read_only {
                    chips.push(tr(Key::SettingsCapabilityReadOnly));
                }
                if !chips.is_empty() {
                    for text in chips {
                        let chip = gtk4::Label::new(Some(text));
                        chip.add_css_class("hortus-settings-cap-chip");
                        inner.conn_caps_box.append(&chip);
                    }
                    inner.conn_caps_box.set_visible(true);
                }
            }
            ConnTestFeedback::RuntimeError(err) => {
                inner
                    .conn_result_icon
                    .set_icon_name(Some("dialog-warning-symbolic"));
                inner
                    .conn_result_icon
                    .add_css_class("hortus-settings-conn-warn");
                inner
                    .conn_result_label
                    .add_css_class("hortus-settings-conn-warn");
                inner
                    .conn_result_label
                    .set_label(&localize_runtime_error(&err));
            }
            ConnTestFeedback::ValidationError(msg) => {
                inner
                    .conn_result_icon
                    .set_icon_name(Some("dialog-warning-symbolic"));
                inner
                    .conn_result_icon
                    .add_css_class("hortus-settings-probe-err");
                inner
                    .conn_result_label
                    .add_css_class("hortus-settings-probe-err");
                inner.conn_result_label.set_label(&msg);
            }
        }
    }

    pub(super) fn start_connection_test_impl(inner: &Rc<SettingsInner>) {
        if Self::selected_api_profile(inner).is_some() {
            Self::start_api_connection_test_impl(inner);
            return;
        }
        Self::cancel_connection_test(inner);
        Self::sync_selected_profile_from_fields(inner, false);

        let selected_profile = {
            let st = inner.state.borrow();
            st.selected_profile
                .and_then(|idx| st.profiles.get(idx))
                .and_then(EditableProfile::as_cli)
                .cloned()
        };
        let Some(mut profile) = selected_profile else {
            return;
        };

        let command = inner.command_entry.text().trim().to_string();
        if command.is_empty() || command.contains('\0') {
            inner.state.borrow_mut().conn_result = Some(ConnTestFeedback::ValidationError(
                tr(Key::SettingsValidationProfileCmdMissing).to_string(),
            ));
            Self::sync_conn_test_ui(inner);
            return;
        }
        let env = match parse_env_overrides(&Self::buffer_text(&inner.env_buffer)) {
            Ok(env) => env,
            Err(line) => {
                inner.state.borrow_mut().conn_result = Some(ConnTestFeedback::ValidationError(
                    fmt1(Key::SettingsValidationEnvInvalid, line),
                ));
                Self::sync_conn_test_ui(inner);
                return;
            }
        };
        let env_unset = match parse_env_unset(&Self::buffer_text(&inner.env_unset_buffer)) {
            Ok(unset) => unset,
            Err(line) => {
                inner.state.borrow_mut().conn_result = Some(ConnTestFeedback::ValidationError(
                    fmt1(Key::SettingsValidationEnvUnsetInvalid, line),
                ));
                Self::sync_conn_test_ui(inner);
                return;
            }
        };
        let proxy_mode_idx = inner.proxy_mode_combo.selected();
        let proxy_url_raw = inner.proxy_url_entry.text().to_string();
        let proxy = if proxy_mode_idx == 2 {
            match validate_proxy_url(&proxy_url_raw) {
                Ok(valid_url) => {
                    let existing_profile = profile.proxy.as_ref().and_then(|p| p.profile.clone());
                    Some(AgentProxyConfig {
                        mode: "force_proxy".to_string(),
                        url: Some(valid_url),
                        profile: existing_profile,
                    })
                }
                Err(()) => {
                    inner.state.borrow_mut().conn_result = Some(ConnTestFeedback::ValidationError(
                        tr(Key::SettingsValidationProxyUrlMissing).to_string(),
                    ));
                    Self::sync_conn_test_ui(inner);
                    return;
                }
            }
        } else {
            build_proxy_for_ui(proxy_mode_idx, &proxy_url_raw, profile.proxy.as_ref())
        };

        profile.command = command;
        profile.args = parse_arguments(&inner.args_entry.text());
        profile.adapter =
            Some(adapter_from_protocol_index(Self::selected_protocol_index(inner)).to_string());
        profile.home_mode = Some("native".to_string());
        profile.env = env;
        profile.env_unset = env_unset;
        profile.proxy = proxy;

        let cancel = Arc::new(AtomicBool::new(false));
        let (core, login_path, login_proxy_env, runtime_factory, timeout_ms, test_gen) = {
            let mut st = inner.state.borrow_mut();
            st.conn_test_gen = st.conn_test_gen.wrapping_add(1);
            st.conn_testing = true;
            st.conn_cancel = Some(Arc::clone(&cancel));
            st.conn_result = None;
            (
                Arc::clone(&st.services.core),
                st.login_path.clone(),
                st.login_proxy_env.clone(),
                Arc::clone(&st.runtime_factory),
                st.conn_timeout_ms,
                st.conn_test_gen,
            )
        };
        Self::sync_conn_test_ui(inner);

        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let cancel_bg = Arc::clone(&cancel);
            let outcome = gio::spawn_blocking(move || {
                if cancel_bg.load(Ordering::Acquire) {
                    return None;
                }
                let effective_path = core.effective_agent_path(login_path.clone());
                let probed_exec = core
                    .probe_agent_profile_with_path(
                        profile.command.clone(),
                        profile.args.clone(),
                        profile.adapter.clone(),
                        login_path,
                    )
                    .executable;
                let process_env = current_process_proxy_env();
                let config = match build_probe_session_config(
                    &profile,
                    probed_exec.as_deref(),
                    &effective_path,
                    &login_proxy_env,
                    &process_env,
                ) {
                    Ok(cfg) => cfg,
                    Err(msg) => return Some(ConnTestFeedback::ValidationError(msg)),
                };
                if cancel_bg.load(Ordering::Acquire) {
                    return None;
                }
                let runtime = runtime_factory.build().with_timeouts(Timeouts {
                    handshake: Duration::from_millis(timeout_ms),
                    ..Timeouts::default()
                });
                match runtime.probe_cancellable(config, Arc::clone(&cancel_bg)) {
                    Ok(res) => Some(ConnTestFeedback::Success(res)),
                    Err(err) => Some(ConnTestFeedback::RuntimeError(err)),
                }
            })
            .await
            .ok()
            .flatten();

            let Some(this) = weak.upgrade() else { return };
            let is_current = {
                let st = this.state.borrow();
                st.conn_test_gen == test_gen && !cancel.load(Ordering::Acquire)
            };
            if !is_current {
                return;
            }
            {
                let mut st = this.state.borrow_mut();
                st.conn_testing = false;
                st.conn_cancel = None;
                st.conn_result = outcome;
            }
            Self::sync_conn_test_ui(&this);
        });
    }

    pub(super) fn discover_protocol_agents_async(inner: &Rc<SettingsInner>) {
        let weak = Rc::downgrade(inner);
        let (core, login_path, discover_gen) = {
            let mut st = inner.state.borrow_mut();
            st.discover_gen = st.discover_gen.wrapping_add(1);
            (
                Arc::clone(&st.services.core),
                st.login_path.clone(),
                st.discover_gen,
            )
        };
        glib::MainContext::default().spawn_local(async move {
            let agents = gio::spawn_blocking(move || core.discover_protocol_agents(login_path))
                .await
                .unwrap_or_default();
            let Some(this) = weak.upgrade() else { return };
            if this.state.borrow().discover_gen != discover_gen {
                return;
            }
            this.state.borrow_mut().discovered = agents.into_iter().map(Arc::new).collect();
            Self::render_discovered_agents_current(&this);
        });
    }

    pub(super) fn render_discovered_agents_current(inner: &Rc<SettingsInner>) {
        {
            let mut rows = inner.discovered_rows.borrow_mut();
            for row in rows.drain(..) {
                inner.discovered_group.remove(&row);
            }
        }
        let unadded: Vec<Arc<DiscoveredProtocolAgentInfo>> = {
            let st = inner.state.borrow();
            let cli_profiles: Vec<hortus_config::AgentProfile> = st
                .profiles
                .iter()
                .filter_map(EditableProfile::as_cli)
                .cloned()
                .collect();
            st.discovered
                .iter()
                .filter(|agent| !is_detected_agent_configured(agent, &cli_profiles))
                .cloned()
                .collect()
        };
        if unadded.is_empty() {
            inner.discovered_group.set_visible(false);
            return;
        }
        inner.discovered_group.set_visible(true);
        for agent in unadded {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&agent.display_name))
                .subtitle(glib::markup_escape_text(&agent.executable))
                .build();
            let add_btn = gtk4::Button::with_label(tr(Key::SettingsDetectedAddBtn));
            add_btn.set_valign(gtk4::Align::Center);
            let weak = Rc::downgrade(inner);
            let agent_cloned = Arc::clone(&agent);
            add_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::add_detected_agent_impl(&this, &agent_cloned);
                }
            });
            row.add_suffix(&add_btn);
            row.set_activatable_widget(Some(&add_btn));
            inner.discovered_group.add(&row);
            inner.discovered_rows.borrow_mut().push(row);
        }
    }

    pub(super) fn probe_agent_async(inner: &Rc<SettingsInner>) {
        let (core, login_path, p_gen, target_profile_id) = {
            let mut st = inner.state.borrow_mut();
            if st.suppress_probe {
                return;
            }
            st.probe_gen = st.probe_gen.wrapping_add(1);
            let cli_id = st
                .selected_profile
                .and_then(|idx| st.profiles.get(idx))
                .filter(|p| !p.is_api())
                .map(|p| p.id().to_string());
            (
                Arc::clone(&st.services.core),
                st.login_path.clone(),
                st.probe_gen,
                cli_id,
            )
        };
        let Some(target_profile_id) = target_profile_id else {
            inner.probe_row.set_visible(false);
            #[cfg(any(test, feature = "automation"))]
            {
                inner.state.borrow_mut().last_probe = None;
            }
            return;
        };
        let command = inner.command_entry.text().to_string();
        let args = parse_arguments(&inner.args_entry.text());
        let adapter =
            Some(adapter_from_protocol_index(Self::selected_protocol_index(inner)).to_string());
        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let status = gio::spawn_blocking(move || {
                core.probe_agent_profile_with_path(command, args, adapter, login_path)
            })
            .await
            .ok();
            let (Some(this), Some(status)) = (weak.upgrade(), status) else {
                return;
            };
            {
                let st = this.state.borrow();
                let still_matching_cli = st
                    .selected_profile
                    .and_then(|idx| st.profiles.get(idx))
                    .is_some_and(|p| !p.is_api() && p.id() == target_profile_id);
                if st.probe_gen != p_gen || !still_matching_cli {
                    return;
                }
            }
            let status_arc = Arc::new(AgentProbeInfo {
                available: status.available,
                executable: status.executable,
                error: status.error,
            });
            #[cfg(any(test, feature = "automation"))]
            {
                this.state.borrow_mut().last_probe = Some(Arc::clone(&status_arc));
            }
            this.probe_row.set_visible(true);
            if status_arc.available {
                this.probe_icon
                    .set_icon_name(Some("object-select-symbolic"));
                this.probe_icon
                    .remove_css_class("hortus-settings-probe-err");
                this.probe_icon.add_css_class("hortus-settings-probe-ok");
                this.probe_detail
                    .remove_css_class("hortus-settings-probe-err");
                this.probe_detail.add_css_class("hortus-settings-probe-ok");
                this.probe_detail.set_label(
                    status_arc
                        .executable
                        .as_deref()
                        .unwrap_or(tr(Key::SettingsProbeResolved)),
                );
            } else {
                this.probe_icon
                    .set_icon_name(Some("dialog-warning-symbolic"));
                this.probe_icon.remove_css_class("hortus-settings-probe-ok");
                this.probe_icon.add_css_class("hortus-settings-probe-err");
                this.probe_detail
                    .remove_css_class("hortus-settings-probe-ok");
                this.probe_detail.add_css_class("hortus-settings-probe-err");
                let msg = match status_arc.error.as_deref() {
                    Some("agent.command_missing") => tr(Key::SettingsProbeMissingCmd),
                    Some("agent.command_not_absolute") => tr(Key::SettingsProbeNotAbs),
                    Some("agent.not_found") => tr(Key::SettingsProbeNotFound),
                    Some("agent.not_executable") => tr(Key::SettingsProbeNotExec),
                    Some("agent.adapter_invalid") => tr(Key::SettingsProbeAdapterInvalid),
                    Some(other) => other,
                    None => tr(Key::SettingsProbeInvalid),
                };
                this.probe_detail.set_label(msg);
            }
        });
    }
}
