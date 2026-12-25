// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置对话框配置读写、应用、保存校验与外部修改冲突弹窗。

use super::external_editor::{ExternalEditorRows, external_editor_error_key};
use super::{SavePayloadSignature, SettingsDialog, SettingsInner};
use crate::i18n::{Key, fmt1, tr};
use crate::services::config_service::{
    FONT_SIZE_MAX, FONT_SIZE_MIN, api_profile_to_info, editor_config_info, load_editable_config,
};
use crate::settings::agent_profile_form::{
    ApiAdvancedText, EditableProfile, finalize_all_profiles_for_save,
    partition_protocol_and_legacy_profiles,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::{
    AgentProfile, AgentProxyConfig, ApiAgentProfile, EditableConfig, EditableConfigInput, Settings,
    ViewMode, validate_external_editor_config,
};
use hortus_ffi::{EditableConfigFullInfo, EditableConfigInputInfo, StructuredAgentProfileInfo};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

fn editable_config_from_full_info(info: EditableConfigFullInfo) -> EditableConfig {
    let agent_profiles = info
        .agent_profiles
        .into_iter()
        .map(|profile| {
            let StructuredAgentProfileInfo {
                id,
                name,
                command,
                args,
                adapter,
                home_mode,
                env,
                env_unset,
                proxy_mode,
                proxy_url,
                proxy_profile,
            } = profile;
            let proxy = proxy_mode.map(|mode| AgentProxyConfig {
                mode,
                url: proxy_url,
                profile: proxy_profile,
            });
            AgentProfile {
                id,
                name,
                command,
                args,
                adapter,
                home_mode,
                env: env.into_iter().collect(),
                env_unset,
                proxy,
            }
        })
        .collect();
    EditableConfig {
        config_path: info.config_path,
        digest: info.digest,
        settings: Settings {
            font_size: info.font_size,
            default_view: if info.default_view == "editing" {
                ViewMode::Editing
            } else {
                ViewMode::Reading
            },
            body_font: info.body_font,
            code_font: info.code_font,
            terminal_font: info.terminal_font,
        },
        agent_configured: info.agent_configured,
        agent_command: info.agent_command,
        agent_args: info.agent_args,
        agent_profiles,
        agent_default_profile: info.agent_default_profile,
        diagnostics: info.diagnostics,
    }
}

impl SettingsDialog {
    fn set_save_buttons_sensitive(inner: &Rc<SettingsInner>, sensitive: bool) {
        for btn in &inner.save_buttons {
            btn.set_sensitive(sensitive);
        }
    }

    pub(super) fn reload_config_async(inner: &Rc<SettingsInner>) {
        let weak = Rc::downgrade(inner);
        let (core, reload_gen) = {
            let mut st = inner.state.borrow_mut();
            st.reload_gen = st.reload_gen.wrapping_add(1);
            st.pending_save_force_overwrite = None;
            st.pending_digest_transitions.clear();
            (Arc::clone(&st.services.core), st.reload_gen)
        };
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || load_editable_config(&core))
                .await
                .unwrap_or_else(|_| {
                    Err(hortus_ffi::CoreError::Failure {
                        kind: "settings.thread_error".into(),
                    })
                });
            let Some(this) = weak.upgrade() else { return };
            if this.state.borrow().reload_gen != reload_gen {
                return;
            }
            match res {
                Ok((info, api_profiles, editor)) => {
                    this.editor.load(&editor);
                    Self::apply_editable_config(&this, &info, &api_profiles, true, true);
                    ExternalEditorRows::probe(&this);
                }
                Err(err) => this
                    .config_path_row
                    .set_subtitle(&fmt1(Key::SettingsReadFailed, err)),
            }
        });
    }

    fn apply_editable_config(
        inner: &Rc<SettingsInner>,
        info: &EditableConfig,
        api_profiles: &[ApiAgentProfile],
        run_probe: bool,
        clear_key_drafts: bool,
    ) {
        Self::cancel_connection_test(inner);
        Self::cancel_all_api_requests(inner, None);
        let selected_idx = {
            let mut st = inner.state.borrow_mut();
            st.digest = info.digest.clone();
            st.api_key_stored_cache.clear();
            st.api_key_status_gen = st.api_key_status_gen.wrapping_add(1);
            if clear_key_drafts {
                st.api_key_drafts.clear();
                st.api_key_removals.clear();
                st.pending_api_key_deletes.clear();
            }
            st.suppress_probe = true;
            st.suppress_profile_sync = true;
            st.suppress_api_provider = true;
            let (protocol_profiles, legacy_profiles) =
                partition_protocol_and_legacy_profiles(&info.agent_profiles);
            // 仅当原配置不含任何 [[agent.profiles]] 或 [[agent.api_profiles]] 时保留旧单 [agent] 命令。
            if info.agent_profiles.is_empty()
                && api_profiles.is_empty()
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
            st.initial_api_profile_ids = api_profiles.iter().map(|p| p.id.clone()).collect();
            let mut unified: Vec<EditableProfile> = protocol_profiles
                .into_iter()
                .map(EditableProfile::Cli)
                .collect();
            unified.extend(api_profiles.iter().cloned().map(EditableProfile::Api));
            st.profiles = unified;
            st.default_profile = info
                .agent_default_profile
                .as_deref()
                .filter(|id| st.profiles.iter().any(|p| p.id() == *id))
                .map(str::to_string)
                .or_else(|| st.profiles.first().map(|p| p.id().to_string()));
            let sel = if st.profiles.is_empty() {
                None
            } else {
                let def_idx = st
                    .default_profile
                    .as_deref()
                    .and_then(|id| st.profiles.iter().position(|p| p.id() == id))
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
            Self::load_selected_profile_into_fields(inner, idx);
            if !run_probe {
                Self::cancel_connection_test(inner);
            }
        } else {
            Self::clear_detail_fields(inner);
        }
    }

    #[allow(clippy::type_complexity)]
    fn build_input(
        inner: &Rc<SettingsInner>,
    ) -> Result<
        (
            EditableConfigInput,
            Vec<AgentProfile>,
            Vec<ApiAgentProfile>,
            Option<String>,
        ),
        crate::settings::agent_profile_form::ProfileValidationError,
    > {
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
        let temp_text = inner.api_temp_entry.text().to_string();
        let max_tokens_text = inner.api_max_tokens_entry.text().to_string();
        let max_steps_text = inner.api_max_steps_entry.text().to_string();
        let (cli_profiles, api_profiles) = finalize_all_profiles_for_save(
            &raw_profiles,
            &preserved_legacy,
            selected_profile,
            &Self::buffer_text(&inner.env_buffer),
            &Self::buffer_text(&inner.env_unset_buffer),
            inner.proxy_mode_combo.selected(),
            &inner.proxy_url_entry.text(),
            ApiAdvancedText {
                temperature: &temp_text,
                max_tokens: &max_tokens_text,
                max_steps: &max_steps_text,
            },
        )?;
        let default_profile_to_save = if !raw_profiles.is_empty() {
            default_profile
                .filter(|id| raw_profiles.iter().any(|p| p.id() == id.as_str()))
                .or_else(|| raw_profiles.first().map(|p| p.id().to_string()))
        } else if !preserved_legacy.is_empty() {
            legacy_default_profile.or_else(|| preserved_legacy.first().map(|p| p.id.clone()))
        } else {
            None
        };
        let (agent_command, agent_args) = if cli_profiles.is_empty() && api_profiles.is_empty() {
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
            cli_profiles,
            api_profiles,
            default_profile_to_save,
        ))
    }

    pub(super) fn save_config_impl(inner: &Rc<SettingsInner>, force_overwrite: bool) {
        let saving_in_flight = inner.state.borrow().saving;
        #[cfg(test)]
        if !saving_in_flight {
            inner.state.borrow_mut().saved_and_closed = false;
        }
        let (input, cli_profiles, api_profiles, default_profile) = match Self::build_input(inner) {
            Ok(built) => built,
            Err(validation_err) => {
                if let Some(target_idx) = validation_err.profile_idx
                    && inner.state.borrow().selected_profile != Some(target_idx)
                {
                    Self::load_selected_profile_into_fields(inner, target_idx);
                    Self::render_profiles(inner);
                }
                if validation_err.is_advanced {
                    inner.api_advanced_expander.set_expanded(true);
                }
                let status = fmt1(Key::SettingsSaveFailedStatus, &validation_err.message);
                Self::show_inline_save_error(inner, &status);
                Self::emit_toast(
                    inner,
                    fmt1(Key::SettingsSaveFailedToast, validation_err.message),
                );
                if !saving_in_flight {
                    Self::set_save_buttons_sensitive(inner, true);
                }
                return;
            }
        };
        let digest = inner.state.borrow().digest.clone();
        if digest.is_empty() {
            if !saving_in_flight {
                Self::set_save_buttons_sensitive(inner, true);
            }
            return;
        }
        let editor = match validate_external_editor_config(&inner.editor.config()) {
            Ok(editor) => editor,
            Err(error) => {
                let message = tr(external_editor_error_key(error));
                Self::show_inline_save_error(inner, &fmt1(Key::SettingsSaveFailedStatus, message));
                Self::emit_toast(inner, fmt1(Key::SettingsSaveFailedToast, message));
                if !saving_in_flight {
                    Self::set_save_buttons_sensitive(inner, true);
                }
                return;
            }
        };
        let kept_api_ids: BTreeSet<String> = api_profiles.iter().map(|p| p.id.clone()).collect();
        let (deleted_api_ids, key_drafts, key_removals) = {
            let st = inner.state.borrow();
            let mut deleted: BTreeSet<String> = st
                .initial_api_profile_ids
                .difference(&kept_api_ids)
                .cloned()
                .collect();
            deleted.extend(st.pending_api_key_deletes.iter().cloned());
            deleted.retain(|id| !kept_api_ids.contains(id));
            let deleted: Vec<String> = deleted.into_iter().collect();
            let drafts: BTreeMap<String, String> = st
                .api_key_drafts
                .iter()
                .filter(|(id, val)| kept_api_ids.contains(*id) && !val.trim().is_empty())
                .map(|(id, val)| (id.clone(), val.trim().to_string()))
                .collect();
            let removals: BTreeSet<String> = st
                .api_key_removals
                .iter()
                .filter(|id| kept_api_ids.contains(*id))
                .cloned()
                .collect();
            (deleted, drafts, removals)
        };
        let signature = SavePayloadSignature {
            input: input.clone(),
            cli_profiles: cli_profiles.clone(),
            api_profiles: api_profiles.clone(),
            default_profile: default_profile.clone(),
            editor: editor.clone(),
            deleted_api_ids: deleted_api_ids.clone(),
            key_drafts: key_drafts.clone(),
            key_removals: key_removals.clone(),
            force_overwrite,
        };
        if saving_in_flight {
            let mut st = inner.state.borrow_mut();
            if !force_overwrite && st.in_flight_save_signature.as_ref() == Some(&signature) {
                return;
            }
            let pending = st.pending_save_force_overwrite.get_or_insert(false);
            *pending |= force_overwrite;
            return;
        }
        Self::clear_inline_save_error(inner);
        let (services, expected_digest) = {
            let mut st = inner.state.borrow_mut();
            st.saving = true;
            st.in_flight_save_signature = Some(signature);
            st.pending_save_force_overwrite = None;
            (
                Arc::clone(&st.services),
                if force_overwrite { None } else { Some(digest) },
            )
        };
        Self::set_save_buttons_sensitive(inner, false);
        let attempted_drafts = key_drafts.clone();
        let attempted_removal_ids: Vec<String> = key_removals.iter().cloned().collect();
        let kept_for_cleanup = kept_api_ids.clone();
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
                let profiles = cli_profiles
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
                let api_infos = api_profiles.iter().map(api_profile_to_info).collect();
                let saved = svc.core.save_editable_config_with_all_profiles(
                    input,
                    profiles,
                    api_infos,
                    default_profile,
                    Some(editor_config_info(editor.clone())),
                    expected_digest,
                )?;
                let mut failed_deletes = BTreeSet::new();
                for id in &deleted_api_ids {
                    if svc.api_secrets.delete_key(id).is_err() {
                        failed_deletes.insert(id.clone());
                    }
                }
                let mut failed_removals = BTreeSet::new();
                for id in &key_removals {
                    if svc.api_secrets.delete_key(id).is_err() {
                        failed_removals.insert(id.clone());
                    }
                }
                let mut failed_drafts = BTreeSet::new();
                for (id, key) in &key_drafts {
                    if svc.api_secrets.save_key(id, key).is_err() {
                        failed_drafts.insert(id.clone());
                    }
                }
                let key_sync_failed = !failed_deletes.is_empty()
                    || !failed_removals.is_empty()
                    || !failed_drafts.is_empty();
                svc.api_models_cache.retain_profiles(&kept_api_ids);
                Ok::<_, hortus_ffi::CoreError>((
                    editable_config_from_full_info(saved),
                    api_profiles,
                    editor,
                    key_sync_failed,
                    failed_deletes,
                    failed_removals,
                    failed_drafts,
                ))
            })
            .await
            .unwrap_or_else(|_| {
                Err(hortus_ffi::CoreError::Failure {
                    kind: "config.thread_error".into(),
                })
            });
            if let Ok((saved, saved_api, editor, _, _, _, _)) = &res {
                services
                    .config
                    .apply_saved_with_editor(saved, saved_api.clone(), editor.clone());
            }
            let Some(this) = weak.upgrade() else { return };
            match res {
                Ok((
                    saved,
                    saved_api,
                    editor,
                    key_sync_failed,
                    failed_deletes,
                    failed_removals,
                    failed_drafts,
                )) => {
                    let (alert, next_pending, final_digest) = {
                        let mut st = this.state.borrow_mut();
                        st.saving = false;
                        st.in_flight_save_signature = None;
                        st.reload_gen = st.reload_gen.wrapping_add(1);
                        st.last_conflict = false;
                        st.pending_api_key_deletes = failed_deletes;
                        st.api_key_drafts
                            .retain(|id, _| kept_for_cleanup.contains(id));
                        st.api_key_removals
                            .retain(|id| kept_for_cleanup.contains(id));
                        for id in &attempted_removal_ids {
                            if !failed_removals.contains(id) {
                                st.api_key_removals.remove(id);
                            }
                        }
                        for (id, submitted_val) in &attempted_drafts {
                            if !failed_drafts.contains(id)
                                && st
                                    .api_key_drafts
                                    .get(id)
                                    .is_some_and(|cur| cur.trim() == submitted_val.as_str())
                            {
                                st.api_key_drafts.remove(id);
                            }
                        }
                        st.initial_api_profile_ids =
                            saved_api.iter().map(|p| p.id.clone()).collect();
                        let mut final_digest = saved.digest.clone();
                        let transitions = std::mem::take(&mut st.pending_digest_transitions);
                        for (before, after) in transitions {
                            if final_digest == before {
                                final_digest = after;
                            }
                        }
                        let next_pending = st.pending_save_force_overwrite.take();
                        #[cfg(test)]
                        if next_pending.is_none() {
                            st.saved_and_closed = !key_sync_failed;
                        }
                        let a = st.conflict_dialog.upgrade();
                        st.conflict_dialog.set(None);
                        (a, next_pending, final_digest)
                    };
                    if let Some(alert) = alert {
                        alert.force_close();
                    }
                    if let Some(next_force) = next_pending {
                        this.state.borrow_mut().digest = final_digest;
                        Self::save_config_impl(&this, next_force);
                        return;
                    }
                    this.editor.load(&editor);
                    Self::apply_editable_config(&this, &saved, &saved_api, false, false);
                    this.state.borrow_mut().digest = final_digest;
                    Self::set_save_buttons_sensitive(&this, true);
                    if key_sync_failed {
                        let msg = tr(Key::SettingsApiKeySaveFailed);
                        Self::show_inline_save_error(&this, msg);
                        Self::emit_toast(&this, msg.into());
                    } else {
                        Self::clear_inline_save_error(&this);
                        this.save_status.set_label(tr(Key::SettingsSavedStatus));
                        Self::emit_toast(&this, tr(Key::SettingsSavedToast).into());
                        if this.state.borrow().presented {
                            let _ = this.dialog.close();
                        }
                    }
                }
                Err(err) if err.to_string() == "config.externally_modified" => {
                    {
                        let mut st = this.state.borrow_mut();
                        st.saving = false;
                        st.in_flight_save_signature = None;
                        st.pending_save_force_overwrite = None;
                        st.pending_digest_transitions.clear();
                        st.last_conflict = true;
                    }
                    Self::set_save_buttons_sensitive(&this, true);
                    Self::show_inline_save_error(&this, tr(Key::SettingsConflictStatus));
                    Self::prompt_external_conflict(&this);
                }
                Err(err) => {
                    {
                        let mut st = this.state.borrow_mut();
                        st.saving = false;
                        st.in_flight_save_signature = None;
                        st.pending_save_force_overwrite = None;
                        st.pending_digest_transitions.clear();
                    }
                    Self::set_save_buttons_sensitive(&this, true);
                    let status = fmt1(Key::SettingsSaveFailedStatus, &err);
                    Self::show_inline_save_error(&this, &status);
                    Self::emit_toast(&this, fmt1(Key::SettingsSaveFailedToast, err));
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
