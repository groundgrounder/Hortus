// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置对话框配置读写、应用、保存校验与外部修改冲突弹窗。

use super::external_editor::{ExternalEditorRows, external_editor_error_key};
use super::{SettingsDialog, SettingsInner};
use crate::i18n::{Key, fmt1, tr};
use crate::services::config_service::{
    FONT_SIZE_MAX, FONT_SIZE_MIN, editor_config_info, load_editable_config,
};
use crate::settings::agent_profile_form::{
    finalize_profiles_for_save, format_arguments, format_env_overrides, format_env_unset,
    partition_protocol_and_legacy_profiles, protocol_index_from_adapter, proxy_combo_index,
    proxy_url_text,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::{
    AgentProfile, EditableConfig, EditableConfigInput, Settings, ViewMode,
    validate_external_editor_config,
};
use hortus_ffi::{EditableConfigInputInfo, StructuredAgentProfileInfo};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use std::sync::Arc;

impl SettingsDialog {
    pub(super) fn reload_config_async(inner: &Rc<SettingsInner>) {
        let weak = Rc::downgrade(inner);
        let core = Arc::clone(&inner.state.borrow().services.core);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || load_editable_config(&core))
                .await
                .unwrap_or_else(|_| {
                    Err(hortus_ffi::CoreError::Failure {
                        kind: "settings.thread_error".into(),
                    })
                });
            let Some(this) = weak.upgrade() else { return };
            match res {
                Ok((info, editor)) => {
                    this.editor.load(&editor);
                    Self::apply_editable_config(&this, &info, true);
                    ExternalEditorRows::probe(&this);
                }
                Err(err) => this
                    .config_path_row
                    .set_subtitle(&fmt1(Key::SettingsReadFailed, err)),
            }
        });
    }

    fn apply_editable_config(inner: &Rc<SettingsInner>, info: &EditableConfig, run_probe: bool) {
        Self::cancel_connection_test(inner);
        let selected_idx = {
            let mut st = inner.state.borrow_mut();
            st.digest = info.digest.clone();
            st.suppress_probe = true;
            st.suppress_profile_sync = true;
            let (protocol_profiles, legacy_profiles) =
                partition_protocol_and_legacy_profiles(&info.agent_profiles);
            // 仅当原配置不含 [[agent.profiles]] 时保留旧单 [agent] 命令，防止删除全部协议档时触发旧 {guide} 校验。
            if info.agent_profiles.is_empty()
                && (info.agent_command.is_some() || !info.agent_args.is_empty())
            {
                st.legacy_agent_command = info.agent_command.clone();
                st.legacy_agent_args = info.agent_args.clone();
            } else {
                st.legacy_agent_command = None;
                st.legacy_agent_args.clear();
            }
            st.legacy_default_profile = info
                .agent_default_profile
                .as_deref()
                .filter(|id| legacy_profiles.iter().any(|p| p.id == *id))
                .map(str::to_string)
                .or_else(|| legacy_profiles.first().map(|p| p.id.clone()));
            st.preserved_legacy_profiles = legacy_profiles;
            st.profiles = protocol_profiles;
            st.default_profile = info
                .agent_default_profile
                .as_deref()
                .filter(|id| st.profiles.iter().any(|p| p.id == *id))
                .map(str::to_string)
                .or_else(|| st.profiles.first().map(|p| p.id.clone()));
            let sel = if st.profiles.is_empty() {
                None
            } else {
                let def_idx = st
                    .default_profile
                    .as_deref()
                    .and_then(|id| st.profiles.iter().position(|p| p.id == id))
                    .unwrap_or(0);
                Some(def_idx)
            };
            st.selected_profile = sel;
            sel
        };
        inner.config_path_row.set_subtitle(&info.config_path);
        inner
            .font_spin
            .set_value(info.settings.font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX));
        inner
            .default_view_combo
            .set_selected(match info.settings.default_view {
                ViewMode::Editing => 1,
                ViewMode::Reading => 0,
            });
        {
            let mut st = inner.state.borrow_mut();
            st.body_font_value = info
                .settings
                .body_font
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            st.code_font_value = info
                .settings
                .code_font
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            st.terminal_font_value = info
                .settings
                .terminal_font
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        Self::rebuild_body_font_combo(inner);
        Self::rebuild_code_font_combo(inner);
        Self::rebuild_terminal_font_combo(inner);
        Self::render_profiles(inner);
        Self::render_discovered_agents_current(inner);
        if let Some(idx) = selected_idx {
            let p = inner.state.borrow().profiles[idx].clone();
            inner.profile_name_entry.set_text(&p.name);
            Self::set_selected_protocol_index(
                inner,
                protocol_index_from_adapter(p.adapter.as_deref()),
            );
            inner.command_entry.set_text(&p.command);
            inner.args_entry.set_text(&format_arguments(&p.args));
            inner
                .proxy_mode_combo
                .set_selected(proxy_combo_index(p.proxy.as_ref()));
            inner
                .proxy_url_entry
                .set_text(&proxy_url_text(p.proxy.as_ref()));
            inner.env_buffer.set_text(&format_env_overrides(&p.env));
            inner
                .env_unset_buffer
                .set_text(&format_env_unset(&p.env_unset));
            inner.env_expander.set_expanded(false);
            Self::sync_proxy_visibility(inner);
            Self::sync_detail_header(inner);
            {
                let mut st = inner.state.borrow_mut();
                st.suppress_profile_sync = false;
                st.suppress_probe = false;
            }
            Self::sync_conn_test_ui(inner);
            if run_probe {
                Self::probe_agent_async(inner);
            }
        } else {
            Self::clear_detail_fields(inner);
        }
    }

    fn build_input(
        inner: &Rc<SettingsInner>,
    ) -> Result<(EditableConfigInput, Vec<AgentProfile>, Option<String>), String> {
        Self::sync_selected_profile_from_fields(inner, false);
        let font_size =
            ((inner.font_spin.value() * 2.0).round() / 2.0).clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        let default_view = if inner.default_view_combo.selected() == 1 {
            ViewMode::Editing
        } else {
            ViewMode::Reading
        };
        let (
            body_font,
            code_font,
            terminal_font,
            raw_profiles,
            preserved_legacy,
            default_profile,
            legacy_default_profile,
            legacy_agent_command,
            legacy_agent_args,
            selected_profile,
        ) = {
            let st = inner.state.borrow();
            let norm = |opt: &Option<String>| {
                opt.as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            (
                norm(&st.body_font_value),
                norm(&st.code_font_value),
                norm(&st.terminal_font_value),
                st.profiles.clone(),
                st.preserved_legacy_profiles.clone(),
                st.default_profile.clone(),
                st.legacy_default_profile.clone(),
                st.legacy_agent_command.clone(),
                st.legacy_agent_args.clone(),
                st.selected_profile,
            )
        };
        let profiles = finalize_profiles_for_save(
            &raw_profiles,
            &preserved_legacy,
            selected_profile,
            &Self::buffer_text(&inner.env_buffer),
            &Self::buffer_text(&inner.env_unset_buffer),
            inner.proxy_mode_combo.selected(),
            &inner.proxy_url_entry.text(),
        )?;
        let default_profile_to_save = if !raw_profiles.is_empty() {
            default_profile
                .filter(|id| raw_profiles.iter().any(|p| p.id == *id))
                .or_else(|| raw_profiles.first().map(|p| p.id.clone()))
        } else if !preserved_legacy.is_empty() {
            legacy_default_profile.or_else(|| preserved_legacy.first().map(|p| p.id.clone()))
        } else {
            None
        };
        let (agent_command, agent_args) = if profiles.is_empty() {
            (legacy_agent_command, legacy_agent_args)
        } else {
            (None, Vec::new())
        };
        Ok((
            EditableConfigInput {
                settings: Settings {
                    font_size,
                    default_view,
                    body_font,
                    code_font,
                    terminal_font,
                },
                agent_command,
                agent_args,
            },
            profiles,
            default_profile_to_save,
        ))
    }

    pub(super) fn save_config_impl(inner: &Rc<SettingsInner>, force_overwrite: bool) {
        let (input, profiles, default_profile) = match Self::build_input(inner) {
            Ok(built) => built,
            Err(validation_err) => {
                let status = fmt1(Key::SettingsSaveFailedStatus, &validation_err);
                Self::show_inline_save_error(inner, &status);
                (inner.state.borrow().on_toast)(fmt1(Key::SettingsSaveFailedToast, validation_err));
                return;
            }
        };
        if inner.state.borrow().digest.is_empty() {
            return;
        }
        let editor = match validate_external_editor_config(&inner.editor.config()) {
            Ok(editor) => editor,
            Err(error) => {
                let message = tr(external_editor_error_key(error));
                Self::show_inline_save_error(inner, &fmt1(Key::SettingsSaveFailedStatus, message));
                (inner.state.borrow().on_toast)(fmt1(Key::SettingsSaveFailedToast, message));
                return;
            }
        };
        Self::clear_inline_save_error(inner);
        let (services, expected_digest) = {
            let st = inner.state.borrow();
            (
                Arc::clone(&st.services),
                if force_overwrite {
                    None
                } else {
                    Some(st.digest.clone())
                },
            )
        };
        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let svc = Arc::clone(&services);
            let res = gio::spawn_blocking(move || {
                let input = EditableConfigInputInfo {
                    font_size: input.settings.font_size,
                    default_view: match input.settings.default_view {
                        ViewMode::Reading => "reading",
                        ViewMode::Editing => "editing",
                    }
                    .into(),
                    body_font: input.settings.body_font,
                    code_font: input.settings.code_font,
                    terminal_font: input.settings.terminal_font,
                    agent_command: input.agent_command,
                    agent_args: input.agent_args,
                };
                let profiles = profiles
                    .into_iter()
                    .map(|profile| StructuredAgentProfileInfo {
                        id: profile.id,
                        name: profile.name,
                        command: profile.command,
                        args: profile.args,
                        adapter: profile.adapter,
                        home_mode: profile.home_mode,
                        env: profile.env.into_iter().collect(),
                        env_unset: profile.env_unset,
                        proxy_mode: profile.proxy.as_ref().map(|proxy| proxy.mode.clone()),
                        proxy_url: profile.proxy.as_ref().and_then(|proxy| proxy.url.clone()),
                        proxy_profile: profile.proxy.and_then(|proxy| proxy.profile),
                    })
                    .collect();
                svc.core.save_editable_config_with_editor(
                    input,
                    profiles,
                    default_profile,
                    editor_config_info(editor),
                    expected_digest,
                )?;
                load_editable_config(&svc.core)
            })
            .await
            .unwrap_or_else(|_| {
                Err(hortus_ffi::CoreError::Failure {
                    kind: "config.thread_error".into(),
                })
            });
            if let Ok((saved, editor)) = &res {
                services
                    .config
                    .apply_saved_with_editor(saved, editor.clone());
            }
            let Some(this) = weak.upgrade() else { return };
            match res {
                Ok((saved, editor)) => {
                    let alert = {
                        let mut st = this.state.borrow_mut();
                        st.last_conflict = false;
                        #[cfg(test)]
                        {
                            st.saved_and_closed = true;
                        }
                        let a = st.conflict_dialog.upgrade();
                        st.conflict_dialog.set(None);
                        a
                    };
                    if let Some(alert) = alert {
                        alert.force_close();
                    }
                    Self::clear_inline_save_error(&this);
                    this.editor.load(&editor);
                    Self::apply_editable_config(&this, &saved, false);
                    this.save_status.set_label(tr(Key::SettingsSavedStatus));
                    (this.state.borrow().on_toast)(tr(Key::SettingsSavedToast).into());
                    if this.state.borrow().presented {
                        let _ = this.dialog.close();
                    }
                }
                Err(err) if err.to_string() == "config.externally_modified" => {
                    this.state.borrow_mut().last_conflict = true;
                    Self::show_inline_save_error(&this, tr(Key::SettingsConflictStatus));
                    Self::prompt_external_conflict(&this);
                }
                Err(err) => {
                    let status = fmt1(Key::SettingsSaveFailedStatus, &err);
                    Self::show_inline_save_error(&this, &status);
                    (this.state.borrow().on_toast)(fmt1(Key::SettingsSaveFailedToast, err));
                }
            }
        });
    }

    fn prompt_external_conflict(inner: &Rc<SettingsInner>) {
        let alert = adw::AlertDialog::builder()
            .heading(tr(Key::SettingsConflictHeading))
            .body(tr(Key::SettingsConflictBody))
            .build();
        alert.add_response("reload", tr(Key::SettingsConflictReloadBtn));
        alert.add_response("overwrite", tr(Key::SettingsConflictOverwriteBtn));
        alert.set_response_appearance("overwrite", adw::ResponseAppearance::Destructive);
        alert.set_default_response(Some("reload"));
        alert.set_close_response("reload");
        let weak = Rc::downgrade(inner);
        alert.connect_response(None, move |_, response| {
            let Some(this) = weak.upgrade() else { return };
            let still_active = {
                let st = this.state.borrow();
                st.conflict_dialog.set(None);
                st.last_conflict
            };
            if !still_active {
                return;
            }
            if response == "overwrite" {
                Self::save_config_impl(&this, true);
            } else {
                this.state.borrow_mut().last_conflict = false;
                Self::clear_inline_save_error(&this);
                Self::reload_config_async(&this);
                this.save_status.set_label(tr(Key::SettingsReloadedStatus));
            }
        });
        inner.state.borrow().conflict_dialog.set(Some(&alert));
        alert.present(Some(&inner.dialog));
    }
}
