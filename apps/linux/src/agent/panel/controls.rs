// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::widgets::{
    build_checkable_popover_item, build_checkable_popover_item_with_meta, build_popover_empty_label,
};
use super::{
    AgentPanel, COMPACT_PERMISSION_WIDTH, MODEL_SEARCH_THRESHOLD, ModelMenuEntry,
    NARROW_MERGE_CONTROLS_WIDTH, RetryAction, model_option_label, model_provider_prefix,
    raw_thought_level_label,
};
use crate::agent::api_session_bridge::{
    PanelProfile, build_api_connection_config, build_api_session_controls,
    is_retryable_api_error_code, normalize_effort_level_id, normalized_models,
    resolve_api_key_for_request,
};
use crate::agent::context_chips::{
    add_active_note_chip, add_selection_chip, chip_compact_label, chip_icon_name, chip_tooltip,
};
use crate::agent::protocol_bridge::parse_profile_adapter;
use crate::agent::session_controller::{PanelSessionPhase, SessionStartMode};
use crate::i18n::{Key, tr};
use crate::knowledge::widgets::clear_box;
use crate::services::ui_prefs::AgentChoices;
use crate::settings::agent_profile_form::localize_api_error_key;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{PermissionMode, SessionControls};
use hortus_ffi::ApiRequestCancellation;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

impl AgentPanel {
    pub fn set_permission_mode(&self, mode: PermissionMode) {
        let Some(profile) = self.selected_profile() else {
            self.inner.state.borrow_mut().selected_permission_mode = mode;
            self.sync_permission_ui();
            return;
        };
        if profile.is_api() {
            let mut st = self.inner.state.borrow_mut();
            if mode == st.selected_permission_mode || st.pending_permission {
                return;
            }
            if let Some(client) = st.active_client.as_ref() {
                if !client.set_permission_mode(mode) {
                    drop(st);
                    self.show_error_banner(tr(Key::AgentErrTransportClosed));
                    return;
                }
                st.pending_permission = true;
                drop(st);
                self.sync_phase_ui();
                return;
            }
            st.selected_permission_mode = mode;
            st.session_permission_mode = mode;
            drop(st);
            self.sync_permission_ui();
            return;
        }
        let can_resume = self.can_resume();
        let mut st = self.inner.state.borrow_mut();
        if mode == st.selected_permission_mode || st.pending_permission {
            return;
        }
        let rebuild = mode == PermissionMode::ReadOnly
            || st.selected_permission_mode == PermissionMode::ReadOnly;
        if rebuild
            && matches!(
                st.phase,
                PanelSessionPhase::Running
                    | PanelSessionPhase::AwaitingApproval
                    | PanelSessionPhase::Cancelling
            )
        {
            drop(st);
            self.show_error_banner(tr(Key::AgentStopBeforePermission));
            return;
        }
        if mode == PermissionMode::ReadOnly
            && profile.as_cli().is_some_and(|p| {
                parse_profile_adapter(p.adapter.as_deref()) == Some(hortus_agent::Adapter::Acp)
            })
        {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrUnsupportedReadOnly));
            return;
        }
        let bound = st.has_bound_session();
        if rebuild && bound && !can_resume {
            drop(st);
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        }
        if !rebuild && let Some(client) = st.active_client.as_ref() {
            if !client.set_permission_mode(mode) {
                drop(st);
                self.show_error_banner(tr(Key::AgentErrTransportClosed));
                return;
            }
            st.pending_permission = true;
            drop(st);
            self.sync_phase_ui();
            return;
        }
        st.selected_permission_mode = mode;
        let was_warm = st.warm_preconnect;
        let has_client = st.active_client.is_some();
        let snapshotting = st.snapshot_cancel_flag.is_some();
        let prepared = st.prepared_local_id.clone();
        let title = st.active_session_title.clone();
        drop(st);
        self.sync_permission_ui();
        if was_warm {
            // 未发言预连切换需重建的权限模式时，先清理旧暖机与空快照，再按新权限自动预连。
            self.cancel_snapshot();
            self.detach_client();
            self.restore_pending_first_turn_draft();
            self.inner.state.borrow_mut().phase = PanelSessionPhase::Idle;
            self.sync_phase_ui();
            self.preconnect_if_needed();
            return;
        }
        if !has_client {
            return;
        }
        if snapshotting {
            self.detach_client();
        } else if bound {
            self.resume_bound(profile, false);
        } else if let Some(local_id) = prepared {
            self.start_panel_session_actor(profile, SessionStartMode::Start { local_id, title });
        }
    }

    pub(super) fn apply_composer_breakpoints(&self, width: i32) {
        let narrow_merge = width > 0 && width <= NARROW_MERGE_CONTROLS_WIDTH;
        let compact_perm = width > 0 && width <= COMPACT_PERMISSION_WIDTH;
        let (controls_changed, perm_changed) = {
            let mut st = self.inner.state.borrow_mut();
            let c_changed = st.narrow_merge_controls != narrow_merge;
            let p_changed = st.compact_perm_button != compact_perm;
            st.narrow_merge_controls = narrow_merge;
            st.compact_perm_button = compact_perm;
            (c_changed, p_changed)
        };
        if controls_changed {
            self.sync_controls_ui();
        }
        if perm_changed {
            self.sync_permission_ui();
        }
    }

    pub(super) fn sync_permission_ui(&self) {
        let (mode, compact) = {
            let st = self.inner.state.borrow();
            (st.selected_permission_mode, st.compact_perm_button)
        };
        let (short_label, menu_label) = match mode {
            PermissionMode::Interactive => {
                (tr(Key::AgentPanelPermAsk), tr(Key::AgentPanelPermMenuAsk))
            }
            PermissionMode::AutoApprove => {
                (tr(Key::AgentPanelPermAuto), tr(Key::AgentPanelPermMenuAuto))
            }
            PermissionMode::ReadOnly => (
                tr(Key::AgentPanelPermReadOnly),
                tr(Key::AgentPanelPermMenuReadOnly),
            ),
        };
        self.inner.perm_icon.set_visible(compact);
        self.inner.perm_label.set_text(short_label);
        self.inner.perm_label.set_visible(!compact);
        self.inner.perm_chevron.set_visible(!compact);
        if compact {
            self.inner
                .perm_btn
                .add_css_class("hortus-agent-perm-compact");
        } else {
            self.inner
                .perm_btn
                .remove_css_class("hortus-agent-perm-compact");
        }
        self.inner
            .perm_btn
            .remove_css_class("hortus-agent-perm-auto");
        self.inner
            .perm_btn
            .remove_css_class("hortus-agent-perm-readonly");
        match mode {
            PermissionMode::Interactive => {}
            PermissionMode::AutoApprove => {
                self.inner.perm_btn.add_css_class("hortus-agent-perm-auto");
            }
            PermissionMode::ReadOnly => {
                self.inner
                    .perm_btn
                    .add_css_class("hortus-agent-perm-readonly");
            }
        }
        self.inner.perm_btn.set_tooltip_text(Some(&format!(
            "{} · {menu_label}",
            tr(Key::AgentPanelPermTooltip)
        )));
        self.inner
            .perm_ask_check
            .set_opacity(if mode == PermissionMode::Interactive {
                1.0
            } else {
                0.0
            });
        self.inner
            .perm_auto_check
            .set_opacity(if mode == PermissionMode::AutoApprove {
                1.0
            } else {
                0.0
            });
        self.inner
            .perm_readonly_check
            .set_opacity(if mode == PermissionMode::ReadOnly {
                1.0
            } else {
                0.0
            });
    }

    pub(super) fn refresh_attach_popover_tags(&self) {
        let active_note = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_note))
            .and_then(|cb| cb());
        if let Some(relpath) = active_note {
            let short = std::path::Path::new(&relpath)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&relpath);
            self.inner.add_note_tag.set_text(short);
            self.inner.add_note_tag.set_visible(true);
        } else {
            self.inner.add_note_tag.set_text("");
            self.inner.add_note_tag.set_visible(false);
        }
    }

    pub fn request_set_model(&self, model_id: String) {
        self.change_control(model_id, true, true);
    }

    pub fn request_set_thought_level(&self, level_id: String) {
        self.change_control(level_id, false, true);
    }

    fn change_control(&self, id: String, model: bool, user: bool) {
        let selected_profile = self.selected_profile();
        let no_client = self.inner.state.borrow().active_client.is_none();
        if user
            && no_client
            && let Some(PanelProfile::Api(api)) = selected_profile
        {
            let mut st = self.inner.state.borrow_mut();
            if st.phase.is_busy() {
                drop(st);
                self.show_error_banner(tr(Key::AgentErrTurnBusy));
                return;
            }
            let entry = st.api_idle_choices.entry(api.id.clone()).or_default();
            if model {
                entry.model = Some(id.clone());
            } else {
                entry.thought = Some(normalize_effort_level_id(Some(&id)));
            }
            let saved_choices = entry.clone();
            let cached = st.api_models_cache.as_ref().and_then(|c| c.models(&api.id));
            st.session_controls = build_api_session_controls(
                &api,
                cached.as_deref(),
                saved_choices.model.as_deref(),
                saved_choices.thought.as_deref(),
            );
            let core_opt = st.core.clone();
            drop(st);
            if let Some(core) = core_opt {
                let persistence = self.ensure_persistence();
                persistence.save_preferences(core, api.id.clone(), saved_choices);
            }
            self.sync_controls_ui();
            return;
        }
        let mut st = self.inner.state.borrow_mut();
        if st.controls_busy || (user && st.phase != PanelSessionPhase::Ready) {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return;
        }
        if user {
            st.restore = AgentChoices::default();
        }
        let sent = st.active_client.as_ref().is_some_and(|c| {
            if model {
                c.set_model(id)
            } else {
                c.set_thought_level(id)
            }
        });
        if !sent {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTransportClosed));
            return;
        }
        st.controls_busy = true;
        st.remember_control = user;
        drop(st);
        self.sync_controls_ui();
    }

    pub(super) fn refresh_api_models_controls(&self) {
        let Some(PanelProfile::Api(api)) = self.selected_profile() else {
            return;
        };
        {
            let mut st = self.inner.state.borrow_mut();
            let cached = st.api_models_cache.as_ref().and_then(|c| c.models(&api.id));
            let idle_choice = st.api_idle_choices.get(&api.id).cloned();
            let same_live_profile = st.active_client.is_some()
                && st.active_session_profile_id.as_deref() == Some(api.id.as_str());
            let cur_model = idle_choice
                .as_ref()
                .and_then(|c| c.model.clone())
                .or_else(|| {
                    same_live_profile
                        .then(|| st.session_controls.current_model_id.clone())
                        .flatten()
                });
            let cur_effort = idle_choice
                .as_ref()
                .and_then(|c| c.thought.clone())
                .or_else(|| {
                    same_live_profile
                        .then(|| st.session_controls.current_thought_level_id.clone())
                        .flatten()
                });
            st.session_controls = build_api_session_controls(
                &api,
                cached.as_deref(),
                cur_model.as_deref(),
                cur_effort.as_deref(),
            );
        }
        self.sync_controls_ui();
    }

    /// 后台回读 `ui_prefs` 中已持久化的 API 配置档模型与思考强度偏好，回填至空闲控件。
    pub(super) fn load_api_idle_preferences_async(&self) {
        let (core, api_ids, persistence, load_gen) = {
            let mut st = self.inner.state.borrow_mut();
            let Some(core) = st.core.clone() else {
                return;
            };
            let api_ids: Vec<String> = st
                .profiles
                .iter()
                .filter_map(|p| match p {
                    PanelProfile::Api(api) => Some(api.id.clone()),
                    PanelProfile::Cli(_) => None,
                })
                .collect();
            if api_ids.is_empty() {
                return;
            }
            st.api_prefs_load_gen = st.api_prefs_load_gen.wrapping_add(1);
            (core, api_ids, st.persistence.clone(), st.api_prefs_load_gen)
        };
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let loaded = gio::spawn_blocking(move || {
                if let Some(p) = persistence {
                    p.flush_sync();
                }
                let Some(path) = crate::services::ui_prefs::linux_prefs_path_with_core(&core)
                else {
                    return HashMap::new();
                };
                let mut map = HashMap::new();
                for id in api_ids {
                    let choices = crate::services::ui_prefs::load_agent_choices(&path, &id);
                    if choices.model.is_some() || choices.thought.is_some() {
                        map.insert(id, choices);
                    }
                }
                map
            })
            .await
            .unwrap_or_default();

            if loaded.is_empty() {
                return;
            }
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            let should_refresh = {
                let mut st = this.inner.state.borrow_mut();
                if st.api_prefs_load_gen != load_gen {
                    return;
                }
                for (id, choices) in loaded {
                    st.api_idle_choices.entry(id).or_insert(choices);
                }
                st.active_client.is_none()
                    && st
                        .selected_profile_id
                        .as_deref()
                        .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                        .is_some_and(PanelProfile::is_api)
            };
            if should_refresh {
                this.refresh_api_models_controls();
            }
        });
    }

    pub(super) fn cancel_api_models_refreshes(&self, clear_cache_for: Option<&str>) {
        let (refresh_changed, cache_to_clear) = {
            let mut st = self.inner.state.borrow_mut();
            if let Some(cancel) = st.api_models_refresh_cancel.take() {
                cancel.cancel();
            }
            st.api_models_refresh_gen = st.api_models_refresh_gen.wrapping_add(1);
            let was_refreshing = std::mem::replace(&mut st.api_models_refreshing, false);

            let cache = if let Some(pid) = clear_cache_for {
                st.api_models_cache.clone().map(|c| (c, pid.to_string()))
            } else {
                None
            };
            (was_refreshing, cache)
        };
        if let Some((cache, pid)) = cache_to_clear {
            cache.remove_profile(&pid);
        }
        if refresh_changed {
            self.sync_controls_ui();
        }
    }

    fn apply_fetched_api_models(&self, profile_id: &str, models: Vec<String>) {
        let cleaned = normalized_models(&models);
        if cleaned.is_empty() {
            return;
        }
        let (cache, active_client, still_selected, api_profile) = {
            let st = self.inner.state.borrow();
            let still_selected = st.selected_profile_id.as_deref() == Some(profile_id);
            let api_profile = st.profiles.iter().find_map(|p| match p {
                PanelProfile::Api(api) if api.id == profile_id => Some(api.clone()),
                _ => None,
            });
            let active_client =
                if still_selected && st.active_session_profile_id.as_deref() == Some(profile_id) {
                    st.active_client
                        .as_ref()
                        .map(|c| c.update_api_models(cleaned.clone()))
                } else {
                    None
                };
            (
                st.api_models_cache.clone(),
                active_client,
                still_selected,
                api_profile,
            )
        };
        let _ = active_client;
        if let Some(cache) = cache {
            cache.set_models(profile_id, cleaned.clone());
        }
        if still_selected && let Some(api) = api_profile {
            let mut st = self.inner.state.borrow_mut();
            let cur_model = st.session_controls.current_model_id.clone().or_else(|| {
                st.api_idle_choices
                    .get(profile_id)
                    .and_then(|c| c.model.clone())
            });
            let cur_effort = st
                .session_controls
                .current_thought_level_id
                .clone()
                .or_else(|| {
                    st.api_idle_choices
                        .get(profile_id)
                        .and_then(|c| c.thought.clone())
                });
            st.session_controls = build_api_session_controls(
                &api,
                Some(&cleaned),
                cur_model.as_deref(),
                cur_effort.as_deref(),
            );
            drop(st);
            self.sync_controls_ui();
        }
    }

    /// 显式刷新当前 API 配置档的模型列表（从模型菜单底部按钮触发）。
    pub fn refresh_api_models(&self) {
        let Some(PanelProfile::Api(api)) = self.selected_profile() else {
            return;
        };
        self.cancel_api_models_refreshes(None);
        let (secrets, login_proxy_env, factory) = {
            let st = self.inner.state.borrow();
            (
                st.api_secrets.clone(),
                st.login_proxy_env.clone(),
                Arc::clone(&st.api_runtime_factory),
            )
        };
        let Some(secrets) = secrets else {
            self.show_error_banner(tr(Key::SettingsApiKeyReadFailed));
            return;
        };

        let cancel = ApiRequestCancellation::new();
        let (gen_id, profile_id) = {
            let mut st = self.inner.state.borrow_mut();
            st.api_models_refresh_gen = st.api_models_refresh_gen.wrapping_add(1);
            st.api_models_refreshing = true;
            st.api_models_refresh_cancel = Some(Arc::clone(&cancel));
            (st.api_models_refresh_gen, api.id.clone())
        };
        self.sync_controls_ui();

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let cancel_bg = Arc::clone(&cancel);
            let outcome: Result<Vec<String>, (Key, bool)> = gio::spawn_blocking(move || {
                let api_key =
                    resolve_api_key_for_request(&api, secrets.as_ref()).map_err(|k| (k, false))?;
                let config = build_api_connection_config(&api, api_key, &login_proxy_env)
                    .map_err(|k| (k, false))?;
                let runtime = factory.build().map_err(|err| {
                    let code = err.to_string();
                    (
                        localize_api_error_key(&code),
                        is_retryable_api_error_code(&code),
                    )
                })?;
                let res = runtime.list_api_models(config, cancel_bg).map_err(|err| {
                    let code = err.to_string();
                    (
                        localize_api_error_key(&code),
                        is_retryable_api_error_code(&code),
                    )
                })?;
                Ok(res.models)
            })
            .await
            .unwrap_or(Err((Key::AgentApiErrNetworkError, true)));

            let Some(inner) = weak.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            let is_current = {
                let mut st = this.inner.state.borrow_mut();
                if st.api_models_refresh_gen != gen_id {
                    false
                } else {
                    st.api_models_refreshing = false;
                    st.api_models_refresh_cancel = None;
                    true
                }
            };
            if !is_current {
                return;
            }
            match outcome {
                Ok(models) if !models.is_empty() => {
                    this.clear_error_banner();
                    this.apply_fetched_api_models(&profile_id, models);
                }
                Ok(_) => {
                    this.sync_controls_ui();
                }
                Err((err_key, retryable)) => {
                    let action = if retryable {
                        RetryAction::RefreshApiModels
                    } else {
                        RetryAction::None
                    };
                    this.show_error_banner_with_action(tr(err_key), action);
                    this.sync_controls_ui();
                }
            }
        });
    }

    pub(super) fn restore_controls(&self) {
        let mut st = self.inner.state.borrow_mut();
        if !st.protocol_ready
            || st.controls_busy
            || !matches!(
                st.phase,
                PanelSessionPhase::Ready | PanelSessionPhase::Connecting
            )
        {
            return;
        }
        if let Some(id) = st.restore.model.clone() {
            if st.session_controls.models.is_empty() {
                return;
            }
            st.restore.model = None;
            if !st.session_controls.models.iter().any(|m| m.id == id) {
                st.restore.thought = None;
                return;
            }
            if st.session_controls.current_model_id.as_ref() != Some(&id) {
                drop(st);
                self.change_control(id, true, false);
                return;
            }
        }
        // 模型列表和思考档可能分帧到达。未收到档位时保留待恢复值。
        if !st.session_controls.thought_levels.is_empty()
            && let Some(id) = st.restore.thought.take()
            && st.session_controls.current_thought_level_id.as_ref() != Some(&id)
            && st
                .session_controls
                .thought_levels
                .iter()
                .any(|t| t.id == id)
        {
            drop(st);
            self.change_control(id, false, false);
        }
    }

    pub(super) fn sync_controls_ui(&self) {
        let is_api = self.selected_profile().is_some_and(|p| p.is_api());
        let (phase, controls, session_model, narrow_merge, refreshing) = {
            let st = self.inner.state.borrow();
            (
                st.phase,
                st.session_controls.clone(),
                st.session_model
                    .as_ref()
                    .map(|m| m.0.trim().to_string())
                    .filter(|s| !s.is_empty()),
                st.narrow_merge_controls,
                st.api_models_refreshing,
            )
        };
        let model_display = resolve_current_model_display(&controls, session_model.as_deref());
        let (is_user_busy, controls_busy, warm_idle, has_profiles) = {
            let st = self.inner.state.borrow();
            (
                st.is_user_busy(),
                st.controls_busy,
                st.warm_preconnect && st.pending_first_turn_draft.is_none(),
                !st.profiles.is_empty(),
            )
        };
        let enabled = if is_api {
            !is_user_busy && !controls_busy
        } else {
            phase == PanelSessionPhase::Ready && !controls_busy
        };
        let has_thoughts = !controls.thought_levels.is_empty();
        self.inner.profile_combo.set_sensitive(
            has_profiles
                && !is_user_busy
                && (is_api
                    || warm_idle
                    || !matches!(phase, PanelSessionPhase::Failed | PanelSessionPhase::Exited))
                && (!controls_busy || warm_idle),
        );
        let refresh_label = if refreshing {
            tr(Key::AgentControlRefreshingModels)
        } else {
            tr(Key::AgentControlRefreshModels)
        };
        for (sep, btn) in [
            (&self.inner.model_refresh_sep, &self.inner.model_refresh_btn),
            (
                &self.inner.combined_mt_refresh_sep,
                &self.inner.combined_mt_refresh_btn,
            ),
        ] {
            sep.set_visible(is_api);
            btn.set_visible(is_api);
            if is_api {
                btn.set_label(refresh_label);
                btn.set_sensitive(!refreshing);
                if let Some(child) = btn.child().and_then(|w| w.downcast::<gtk4::Label>().ok()) {
                    child.set_xalign(0.0);
                }
            }
        }
        let thought_display = if has_thoughts {
            resolve_current_thought_display(&controls)
        } else {
            None
        };
        let is_connecting = matches!(
            phase,
            PanelSessionPhase::Connecting | PanelSessionPhase::Snapshotting
        );

        let (model_text, model_muted, model_tip) = if let Some(ref name) = model_display {
            (
                name.clone(),
                false,
                format!("{} · {name}", tr(Key::AgentControlSwitchModelTooltip)),
            )
        } else if is_connecting {
            (
                tr(Key::AgentPanelStatusConnecting).to_string(),
                true,
                tr(Key::AgentPanelStatusConnecting).to_string(),
            )
        } else {
            (
                tr(Key::AgentControlModelLabel).to_string(),
                true,
                tr(Key::AgentControlSwitchModelTooltip).to_string(),
            )
        };

        self.inner.model_label.set_text(&model_text);
        self.inner.model_btn.set_tooltip_text(Some(&model_tip));
        if model_muted {
            self.inner.model_btn.add_css_class("hortus-agent-mt-muted");
        } else {
            self.inner
                .model_btn
                .remove_css_class("hortus-agent-mt-muted");
        }
        self.inner
            .model_btn
            .set_sensitive(enabled && (is_api || !controls.models.is_empty()));

        if let Some(ref thought) = thought_display {
            self.inner.thought_label.set_text(thought);
            self.inner.thought_btn.set_tooltip_text(Some(&format!(
                "{} · {thought}",
                tr(Key::AgentControlSwitchThoughtTooltip)
            )));
            self.inner.thought_btn.set_sensitive(enabled);
        } else {
            self.inner.thought_label.set_text(if has_thoughts {
                tr(Key::AgentControlThoughtLabel)
            } else {
                ""
            });
            self.inner
                .thought_btn
                .set_tooltip_text(Some(tr(Key::AgentControlSwitchThoughtTooltip)));
            self.inner
                .thought_btn
                .set_sensitive(enabled && has_thoughts);
        }

        let combined_text = match (&model_display, &thought_display) {
            (Some(m), Some(t)) if !t.is_empty() => format!("{m} · {t}"),
            _ => model_text.clone(),
        };
        self.inner.combined_mt_label.set_text(&combined_text);
        if model_muted && !has_thoughts {
            self.inner
                .combined_mt_btn
                .add_css_class("hortus-agent-mt-muted");
        } else {
            self.inner
                .combined_mt_btn
                .remove_css_class("hortus-agent-mt-muted");
        }
        self.inner
            .combined_mt_btn
            .set_sensitive(enabled && (is_api || !controls.models.is_empty() || has_thoughts));
        let combined_tip = if let Some(ref m) = model_display {
            if let Some(ref t) = thought_display {
                format!("{} · {m} · {t}", tr(Key::AgentControlCombinedTooltip))
            } else {
                format!("{} · {m}", tr(Key::AgentControlCombinedTooltip))
            }
        } else {
            tr(Key::AgentControlCombinedTooltip).to_string()
        };
        self.inner
            .combined_mt_btn
            .set_tooltip_text(Some(&combined_tip));

        if narrow_merge {
            self.inner.model_btn.set_visible(false);
            self.inner.thought_btn.set_visible(false);
            self.inner.combined_mt_btn.set_visible(true);
        } else {
            self.inner.model_btn.set_visible(true);
            self.inner.thought_btn.set_visible(has_thoughts);
            self.inner.combined_mt_btn.set_visible(false);
        }

        let should_rebuild = {
            let st = self.inner.state.borrow();
            st.last_rendered_controls.as_ref() != Some(&controls)
        };
        if should_rebuild {
            self.rebuild_control_popovers(&controls);
            self.inner.state.borrow_mut().last_rendered_controls = Some(controls);
        }
    }

    pub(super) fn rebuild_control_popovers(&self, controls: &SessionControls) {
        let label_counts = count_duplicate_model_labels(&controls.models);
        let mut model_entries = Vec::with_capacity(controls.models.len());

        clear_box(&self.inner.model_menu_box);
        let model_hdr = gtk4::Label::new(Some(tr(Key::AgentControlModelLabel)));
        model_hdr.add_css_class("hortus-agent-popover-section");
        model_hdr.set_xalign(0.0);
        self.inner.model_menu_box.append(&model_hdr);
        for opt in &controls.models {
            let label = model_option_label(opt);
            let selected = controls.current_model_id.as_deref() == Some(opt.id.as_str());
            let provider_tag = if label_counts.get(label).copied().unwrap_or(0) > 1 {
                model_provider_prefix(&opt.id)
            } else {
                None
            };
            let tooltip = {
                let id_trimmed = opt.id.trim();
                if id_trimmed.is_empty() {
                    label
                } else {
                    id_trimmed
                }
            };
            let (btn, _) = build_checkable_popover_item_with_meta(
                label,
                provider_tag,
                Some(tooltip),
                selected,
            );
            let weak = Rc::downgrade(&self.inner);
            let pop_weak = self.inner.model_popover.downgrade();
            let target_id = opt.id.clone();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak.upgrade() {
                    (AgentPanel { inner }).request_set_model(target_id.clone());
                }
            });
            self.inner.model_menu_box.append(&btn);
            model_entries.push(ModelMenuEntry {
                button: btn,
                name_lower: label.to_lowercase(),
                id_lower: opt.id.trim().to_lowercase(),
                selected,
            });
        }
        let model_empty_label = if !controls.models.is_empty() {
            let empty = build_popover_empty_label(tr(Key::AgentControlNoMatchingModels));
            self.inner.model_menu_box.append(&empty);
            Some(empty)
        } else {
            None
        };

        clear_box(&self.inner.thought_menu_box);
        let thought_hdr = gtk4::Label::new(Some(tr(Key::AgentControlThoughtLabel)));
        thought_hdr.add_css_class("hortus-agent-popover-section");
        thought_hdr.set_xalign(0.0);
        self.inner.thought_menu_box.append(&thought_hdr);
        for opt in &controls.thought_levels {
            // 100% 透传引擎原始思考档位名，绝不私自翻译或硬编码映射。
            let label = raw_thought_level_label(opt);
            let selected = controls.current_thought_level_id.as_deref() == Some(opt.id.as_str());
            let (btn, _) = build_checkable_popover_item(label, selected);
            let weak = Rc::downgrade(&self.inner);
            let pop_weak = self.inner.thought_popover.downgrade();
            let target_id = opt.id.clone();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak.upgrade() {
                    (AgentPanel { inner }).request_set_thought_level(target_id.clone());
                }
            });
            self.inner.thought_menu_box.append(&btn);
        }

        let mut combined_model_entries = Vec::with_capacity(controls.models.len());
        let mut combined_model_empty_label = None;
        clear_box(&self.inner.combined_mt_menu_box);
        if !controls.models.is_empty() {
            let hdr = gtk4::Label::new(Some(tr(Key::AgentControlModelLabel)));
            hdr.add_css_class("hortus-agent-popover-section");
            hdr.set_xalign(0.0);
            self.inner.combined_mt_menu_box.append(&hdr);
            for opt in &controls.models {
                let label = model_option_label(opt);
                let selected = controls.current_model_id.as_deref() == Some(opt.id.as_str());
                let provider_tag = if label_counts.get(label).copied().unwrap_or(0) > 1 {
                    model_provider_prefix(&opt.id)
                } else {
                    None
                };
                let tooltip = {
                    let id_trimmed = opt.id.trim();
                    if id_trimmed.is_empty() {
                        label
                    } else {
                        id_trimmed
                    }
                };
                let (btn, _) = build_checkable_popover_item_with_meta(
                    label,
                    provider_tag,
                    Some(tooltip),
                    selected,
                );
                let weak = Rc::downgrade(&self.inner);
                let pop_weak = self.inner.combined_mt_popover.downgrade();
                let target_id = opt.id.clone();
                btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_weak.upgrade() {
                        pop.popdown();
                    }
                    if let Some(inner) = weak.upgrade() {
                        (AgentPanel { inner }).request_set_model(target_id.clone());
                    }
                });
                self.inner.combined_mt_menu_box.append(&btn);
                combined_model_entries.push(ModelMenuEntry {
                    button: btn,
                    name_lower: label.to_lowercase(),
                    id_lower: opt.id.trim().to_lowercase(),
                    selected,
                });
            }
            let empty = build_popover_empty_label(tr(Key::AgentControlNoMatchingModels));
            self.inner.combined_mt_menu_box.append(&empty);
            combined_model_empty_label = Some(empty);
        }
        if !controls.thought_levels.is_empty() {
            if !controls.models.is_empty() {
                let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                sep.add_css_class("hortus-agent-popover-sep");
                self.inner.combined_mt_menu_box.append(&sep);
            }
            let hdr = gtk4::Label::new(Some(tr(Key::AgentControlThoughtLabel)));
            hdr.add_css_class("hortus-agent-popover-section");
            hdr.set_xalign(0.0);
            self.inner.combined_mt_menu_box.append(&hdr);
            for opt in &controls.thought_levels {
                let label = raw_thought_level_label(opt);
                let selected =
                    controls.current_thought_level_id.as_deref() == Some(opt.id.as_str());
                let (btn, _) = build_checkable_popover_item(label, selected);
                let weak = Rc::downgrade(&self.inner);
                let pop_weak = self.inner.combined_mt_popover.downgrade();
                let target_id = opt.id.clone();
                btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_weak.upgrade() {
                        pop.popdown();
                    }
                    if let Some(inner) = weak.upgrade() {
                        (AgentPanel { inner }).request_set_thought_level(target_id.clone());
                    }
                });
                self.inner.combined_mt_menu_box.append(&btn);
            }
        }

        {
            let mut st = self.inner.state.borrow_mut();
            st.model_menu_entries = model_entries;
            st.model_empty_label = model_empty_label;
            st.combined_model_menu_entries = combined_model_entries;
            st.combined_model_empty_label = combined_model_empty_label;
        }

        let show_search = controls.models.len() >= MODEL_SEARCH_THRESHOLD;
        for (combined, entry) in [
            (false, &self.inner.model_search_entry),
            (true, &self.inner.combined_mt_search_entry),
        ] {
            entry.set_visible(show_search);
            if !show_search {
                if !entry.text().is_empty() {
                    entry.set_text("");
                }
            } else {
                let current_query = entry.text().to_string();
                if !current_query.trim().is_empty() {
                    self.apply_model_popover_filter(combined, &current_query);
                }
            }
        }
    }

    pub(super) fn apply_model_popover_filter(&self, combined: bool, query: &str) {
        let q = query.trim().to_lowercase();
        let (entries, empty_label) = {
            let st = self.inner.state.borrow();
            if combined {
                (
                    st.combined_model_menu_entries.clone(),
                    st.combined_model_empty_label.clone(),
                )
            } else {
                (st.model_menu_entries.clone(), st.model_empty_label.clone())
            }
        };
        let mut visible_count = 0usize;
        for entry in &entries {
            let matched =
                q.is_empty() || entry.name_lower.contains(&q) || entry.id_lower.contains(&q);
            entry.button.set_visible(matched);
            if matched {
                visible_count += 1;
            }
        }
        if let Some(empty_lbl) = empty_label {
            empty_lbl.set_visible(!entries.is_empty() && visible_count == 0);
        }
        let scroll = if combined {
            &self.inner.combined_mt_scroll
        } else {
            &self.inner.model_scroll
        };
        let adj = scroll.vadjustment();
        adj.set_value(adj.lower());
    }

    pub(super) fn on_model_popover_show(&self, combined: bool) {
        let (search_entry, scroll) = if combined {
            (
                &self.inner.combined_mt_search_entry,
                &self.inner.combined_mt_scroll,
            )
        } else {
            (&self.inner.model_search_entry, &self.inner.model_scroll)
        };
        if !search_entry.text().is_empty() {
            search_entry.set_text("");
        } else {
            self.apply_model_popover_filter(combined, "");
        }
        let adj = scroll.vadjustment();
        adj.set_value(adj.lower());

        let weak = Rc::downgrade(&self.inner);
        glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            let entry = if combined {
                &this.inner.combined_mt_search_entry
            } else {
                &this.inner.model_search_entry
            };
            let popover = if combined {
                &this.inner.combined_mt_popover
            } else {
                &this.inner.model_popover
            };
            if popover.is_visible() && entry.is_visible() {
                entry.grab_focus();
            }
            if !this.scroll_selected_model_into_view(combined) {
                let target_scroll = if combined {
                    &this.inner.combined_mt_scroll
                } else {
                    &this.inner.model_scroll
                };
                let weak_tick = Rc::downgrade(&this.inner);
                let remaining = Cell::new(8u8);
                target_scroll.add_tick_callback(move |_, _| {
                    let left = remaining.get();
                    if left == 0 {
                        return glib::ControlFlow::Break;
                    }
                    remaining.set(left - 1);
                    let Some(inner) = weak_tick.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    if (AgentPanel { inner }).scroll_selected_model_into_view(combined) {
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
        });
    }

    fn scroll_selected_model_into_view(&self, combined: bool) -> bool {
        let (popover, search_entry, scroll, menu_box) = if combined {
            (
                &self.inner.combined_mt_popover,
                &self.inner.combined_mt_search_entry,
                &self.inner.combined_mt_scroll,
                &self.inner.combined_mt_menu_box,
            )
        } else {
            (
                &self.inner.model_popover,
                &self.inner.model_search_entry,
                &self.inner.model_scroll,
                &self.inner.model_menu_box,
            )
        };
        if !popover.is_visible() || !search_entry.text().trim().is_empty() {
            return true;
        }
        let selected_btn = {
            let st = self.inner.state.borrow();
            let entries = if combined {
                &st.combined_model_menu_entries
            } else {
                &st.model_menu_entries
            };
            entries
                .iter()
                .find(|e| e.selected && e.button.is_visible())
                .map(|e| e.button.clone())
        };
        let Some(btn) = selected_btn else {
            return true;
        };
        let adj = scroll.vadjustment();
        let page = adj.page_size();
        let upper = adj.upper();
        if page <= 0.0 || upper <= 0.0 {
            return false;
        }
        if upper <= page {
            return true;
        }
        let Some(bounds) = btn.compute_bounds(menu_box) else {
            return false;
        };
        let item_h = f64::from(bounds.height());
        if item_h <= 0.0 {
            return false;
        }
        let item_top = f64::from(bounds.y());
        let item_bottom = item_top + item_h;
        let max_val = (upper - page).max(adj.lower());
        if item_top < adj.value() || item_bottom > adj.value() + page {
            let target = (item_top - (page - item_h) * 0.5).clamp(adj.lower(), max_val);
            adj.set_value(target);
        }
        true
    }

    pub fn attach_active_note_from_window(&self) -> bool {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_note));
        let Some(relpath) = cb.and_then(|f| f()) else {
            self.emit_toast(tr(Key::ToastNoNoteOpen));
            return false;
        };
        let added = add_active_note_chip(&mut self.inner.state.borrow_mut().context_chips, relpath);
        if added {
            self.rebuild_context_chips_ui();
        }
        added
    }

    pub fn attach_active_selection_from_window(&self) -> bool {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_selection));
        let Some(crate::agent::context_chips::NoteSelection {
            source_path,
            lines,
            text,
        }) = cb.and_then(|f| f())
        else {
            self.emit_toast(tr(Key::AgentContextNoSelectionToast));
            return false;
        };
        if text.trim().is_empty() {
            self.emit_toast(tr(Key::AgentContextNoSelectionToast));
            return false;
        }
        let changed = add_selection_chip(
            &mut self.inner.state.borrow_mut().context_chips,
            source_path,
            lines,
            text,
        );
        if changed {
            self.rebuild_context_chips_ui();
        }
        changed
    }

    pub fn remove_context_chip(&self, index: usize) {
        let removed = {
            let mut st = self.inner.state.borrow_mut();
            if index < st.context_chips.len() {
                st.context_chips.remove(index);
                true
            } else {
                false
            }
        };
        if removed {
            self.rebuild_context_chips_ui();
        }
    }

    pub fn clear_context_chips(&self) {
        self.inner.state.borrow_mut().context_chips.clear();
        self.rebuild_context_chips_ui();
    }

    pub(super) fn rebuild_context_chips_ui(&self) {
        let flow = &self.inner.context_chips_flow;
        while let Some(child) = flow.first_child() {
            flow.remove(&child);
        }
        let chips = self.inner.state.borrow().context_chips.clone();
        if chips.is_empty() {
            flow.set_visible(false);
            return;
        }
        for (idx, chip) in chips.iter().enumerate() {
            let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            pill.add_css_class("hortus-agent-context-chip");
            pill.set_tooltip_text(Some(&chip_tooltip(chip)));

            let icon = gtk4::Image::from_icon_name(chip_icon_name(chip));
            icon.set_pixel_size(12);

            let label = gtk4::Label::new(Some(&chip_compact_label(chip)));
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            label.set_max_width_chars(18);

            let remove_btn = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(tr(Key::AgentContextRemoveChipTooltip))
                .build();
            remove_btn.add_css_class("flat");
            remove_btn.add_css_class("hortus-agent-chip-remove-btn");
            let weak_rem = Rc::downgrade(&self.inner);
            remove_btn.connect_clicked(move |_| {
                if let Some(inner) = weak_rem.upgrade() {
                    (AgentPanel { inner }).remove_context_chip(idx);
                }
            });

            pill.append(&icon);
            pill.append(&label);
            pill.append(&remove_btn);
            flow.append(&pill);
            if let Some(child) = flow.child_at_index(idx as i32) {
                child.set_focusable(false);
            }
        }
        flow.set_visible(true);
    }
}

fn resolve_current_model_display(
    controls: &SessionControls,
    fallback_model: Option<&str>,
) -> Option<String> {
    if let Some(cur_id) = controls
        .current_model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(opt) = controls.models.iter().find(|m| m.id == cur_id) {
            let label = model_option_label(opt);
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        return Some(cur_id.to_string());
    }
    fallback_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn resolve_current_thought_display(controls: &SessionControls) -> Option<String> {
    if let Some(cur_id) = controls
        .current_thought_level_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(opt) = controls.thought_levels.iter().find(|t| t.id == cur_id) {
            let label = raw_thought_level_label(opt);
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        return Some(cur_id.to_string());
    }
    None
}

fn count_duplicate_model_labels(models: &[hortus_agent::ModelOption]) -> HashMap<String, usize> {
    let mut counts = HashMap::with_capacity(models.len());
    for opt in models {
        let label = model_option_label(opt);
        if !label.is_empty() {
            *counts.entry(label.to_string()).or_insert(0) += 1;
        }
    }
    counts
}
