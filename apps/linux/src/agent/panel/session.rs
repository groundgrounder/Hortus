// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    AgentPanel, LIVE_SNAPSHOTS, PendingTurnDraft, RetryAction, SnapshotGuard, derive_session_title,
};
use crate::agent::api_session_bridge::{
    PanelProfile, api_connection_changed, normalize_panel_adapter, resolve_api_key_for_request,
};
use crate::agent::context_chips::compose_prompt_with_context;
use crate::agent::history_popover::short_session_id;
use crate::agent::protocol_bridge::{is_structured_profile, parse_profile_adapter};
use crate::agent::session_controller::{
    ApiSessionStartRequest, CommandKind, ControllerEvent, PanelSessionPhase, SessionStartMode,
    SessionStartRequest, cleanup_warm_snapshot, spawn_api_session_actor, spawn_session_actor,
};
use crate::agent::transcript::{
    first_user_title_from_transcript, transcript_from_replayed_entries,
};
use crate::i18n::{Key, fmt1, localize_core_error, tr};
use crate::knowledge::widgets::clear_box;
use crate::services::ui_prefs::AgentChoices;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{AgentEvent, PermissionMode, SessionControls};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_ffi::AgentSessionDetailInfo;
use libadwaita as adw;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn same_vault_path(left: Option<&str>, right: &str) -> bool {
    let Some(left) = left else {
        return false;
    };
    let l = std::path::Path::new(left);
    let r = std::path::Path::new(right);
    std::fs::canonicalize(l).unwrap_or_else(|_| l.to_path_buf())
        == std::fs::canonicalize(r).unwrap_or_else(|_| r.to_path_buf())
}

fn is_standard_acp_profile(profile: &PanelProfile) -> bool {
    profile.as_cli().is_some_and(|p| {
        parse_profile_adapter(p.adapter.as_deref()) == Some(hortus_agent::Adapter::Acp)
    })
}

impl AgentPanel {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_profiles(&self, profiles: Vec<AgentProfile>, default_profile: Option<String>) {
        self.set_all_profiles(profiles, Vec::new(), default_profile);
    }

    pub fn set_all_profiles(
        &self,
        cli_profiles: Vec<AgentProfile>,
        api_profiles: Vec<ApiAgentProfile>,
        default_profile: Option<String>,
    ) {
        if self.has_active_turn() {
            self.inner.state.borrow_mut().deferred_profiles =
                Some((cli_profiles, api_profiles, default_profile));
            return;
        }
        let filtered_cli: Vec<AgentProfile> = cli_profiles
            .into_iter()
            .filter(is_structured_profile)
            .collect();
        let mut combined: Vec<PanelProfile> =
            Vec::with_capacity(filtered_cli.len() + api_profiles.len());
        combined.extend(filtered_cli.into_iter().map(PanelProfile::Cli));
        combined.extend(api_profiles.iter().cloned().map(PanelProfile::Api));

        let (selected_idx, should_reset_idle_session, cancel_refresh, is_next_api) = {
            let mut st = self.inner.state.borrow_mut();
            let prev_selected = st
                .selected_profile_id
                .as_deref()
                .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                .cloned();
            st.profiles = combined;
            let keep = st
                .selected_profile_id
                .as_deref()
                .and_then(|cur| st.profiles.iter().position(|p| p.id() == cur));
            let idx = keep
                .or_else(|| {
                    default_profile
                        .as_deref()
                        .and_then(|def| st.profiles.iter().position(|p| p.id() == def))
                })
                .or_else(|| (!st.profiles.is_empty()).then_some(0));
            let next_selected = idx.and_then(|i| st.profiles.get(i)).cloned();
            st.selected_profile_id = next_selected.as_ref().map(|p| p.id().to_string());
            st.suppress_profile_combo = true;

            let cancel_refresh = match (prev_selected.as_ref(), next_selected.as_ref()) {
                (Some(PanelProfile::Api(prev)), Some(PanelProfile::Api(next)))
                    if prev.id == next.id =>
                {
                    let (any_conn, endpoint) = api_connection_changed(prev, next);
                    any_conn.then(|| endpoint.then(|| prev.id.clone()))
                }
                (Some(PanelProfile::Api(_)), _) => Some(None),
                _ => None,
            };
            let is_next_api = next_selected.as_ref().is_some_and(PanelProfile::is_api);
            (
                idx,
                prev_selected != next_selected,
                cancel_refresh,
                is_next_api,
            )
        };

        if let Some(clear_for) = cancel_refresh {
            self.cancel_api_models_refreshes(clear_for.as_deref());
        }

        let (labels, profile_names): (Vec<String>, HashMap<String, String>) = {
            let st = self.inner.state.borrow();
            let mut names = HashMap::with_capacity(st.profiles.len());
            let mut list = Vec::with_capacity(st.profiles.len());
            for p in &st.profiles {
                let display = p.display_name();
                names.insert(p.id().to_string(), display.clone());
                list.push(display);
            }
            (list, names)
        };
        self.inner.history_popover.set_profile_names(profile_names);
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let model = gtk4::StringList::new(&refs);
        self.inner.profile_combo.set_model(Some(&model));
        if let Some(idx) = selected_idx {
            self.inner.profile_combo.set_selected(idx as u32);
        }
        self.inner.state.borrow_mut().suppress_profile_combo = false;
        let no_client = self.inner.state.borrow().active_client.is_none();
        if should_reset_idle_session {
            self.profile_changed();
        } else if is_next_api && no_client {
            self.refresh_api_models_controls();
        } else {
            self.reset_readonly_if_standard_acp(self.selected_profile().as_ref());
            self.sync_controls_ui();
        }
        self.load_api_idle_preferences_async();
        self.sync_stack_page();
        self.preconnect_if_needed();
    }

    pub(super) fn reset_readonly_if_standard_acp(&self, profile: Option<&PanelProfile>) {
        if !profile.is_some_and(is_standard_acp_profile) {
            return;
        }
        let reset = {
            let mut st = self.inner.state.borrow_mut();
            if st.selected_permission_mode == PermissionMode::ReadOnly {
                st.selected_permission_mode = PermissionMode::Interactive;
                st.session_permission_mode = PermissionMode::Interactive;
                true
            } else {
                false
            }
        };
        if reset {
            self.sync_permission_ui();
        }
    }

    pub(super) fn profile_changed(&self) {
        self.cancel_api_models_refreshes(None);
        self.persist_active_transcript();
        self.cancel_snapshot();
        self.detach_client();
        self.clear_error_banner();
        let (bound, selected_profile) = {
            let mut st = self.inner.state.borrow_mut();
            st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
            // 若此前仅是恢复失败且尚未加载任何历史对话，切到正常配置档时解除该失败绑定以允许直接发起新会话。
            if st.phase == PanelSessionPhase::Failed && !st.has_messages {
                st.active_local_session_id = None;
                st.active_external_session_id = None;
                st.active_session_profile_id = None;
                st.active_adapter = None;
                st.active_session_title = None;
                st.needs_resume = false;
                st.resume_blocked = false;
            }
            let bound = st.has_bound_session();
            st.phase = if bound {
                PanelSessionPhase::Exited
            } else {
                PanelSessionPhase::Idle
            };
            st.pending_api_key = None;
            st.last_api_turn_prompt = None;
            st.restore = AgentChoices::default();
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            let selected = st
                .selected_profile_id
                .as_deref()
                .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                .cloned();
            (bound, selected)
        };
        self.reset_readonly_if_standard_acp(selected_profile.as_ref());
        if selected_profile.as_ref().is_some_and(PanelProfile::is_api) {
            self.refresh_api_models_controls();
        }
        if bound && !self.can_resume() {
            let st = self.inner.state.borrow();
            let missing = !st.profiles.iter().any(|profile| {
                Some(profile.id()) == st.active_session_profile_id.as_deref()
                    && profile.adapter_str() == st.active_adapter.as_deref()
            });
            drop(st);
            self.show_resume_block(tr(if missing {
                Key::AgentErrProfileMissing
            } else {
                Key::AgentErrResumeUnavailable
            }));
        }
        self.sync_phase_ui();
        if !bound {
            self.preconnect_if_needed();
        }
    }

    pub fn focus_input(&self) {
        if self.inner.stack.visible_child_name().as_deref() == Some("chat") {
            self.inner.input_view.grab_focus();
        }
    }

    /// 切换文件夹前主动关闭活跃会话并清空当前对话状态，避免跨库写入或线程泄漏。
    pub fn reset_for_vault_switch(&self) {
        self.cancel_api_models_refreshes(None);
        self.persist_active_transcript();
        self.close_active_session_internal();
        {
            let mut st = self.inner.state.borrow_mut();
            st.vault_root = None;
            st.handle = None;
            if let Some(src) = st.resize_relayout_source.take() {
                src.remove();
            }
            st.phase = PanelSessionPhase::Idle;
            st.active_local_session_id = None;
            st.active_session_title = None;
            st.pending_api_key = None;
            st.last_api_turn_prompt = None;
            st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
            st.api_prefs_load_gen = st.api_prefs_load_gen.wrapping_add(1);
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.pending_first_turn_draft = None;
            st.last_error = None;
        }
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();
        self.popdown_all_popovers();
        self.inner.history_popover.clear_for_vault_switch();
        self.sync_phase_ui();
        self.sync_stack_page();
    }

    /// 窗口关闭/销毁时非阻塞终止后台会话线程并解除全部回调与引用环。
    pub fn teardown(&self) {
        self.cancel_api_models_refreshes(None);
        self.persist_active_transcript();
        self.close_active_session_internal();
        let (handlers, resize_src) = {
            let mut st = self.inner.state.borrow_mut();
            (
                std::mem::take(&mut st.style_handlers),
                st.resize_relayout_source.take(),
            )
        };
        if let Some(src) = resize_src {
            src.remove();
        }
        if !handlers.is_empty() {
            let style_mgr = adw::StyleManager::default();
            for id in handlers {
                style_mgr.disconnect(id);
            }
        }
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.popdown_all_popovers();
        clear_box(&self.inner.model_menu_box);
        clear_box(&self.inner.thought_menu_box);
        clear_box(&self.inner.combined_mt_menu_box);
        self.inner.history_popover.teardown();
        let mut st = self.inner.state.borrow_mut();
        st.callbacks = None;
        st.core = None;
        st.api_secrets = None;
        st.api_models_cache = None;
        st.windows = None;
        st.pending_api_key = None;
        st.last_api_turn_prompt = None;
        st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
        st.api_prefs_load_gen = st.api_prefs_load_gen.wrapping_add(1);
        st.retry_action = RetryAction::None;
        if let Some(handle) = st.persistence.take() {
            // 最后一个句柄会等待队列排空，移到后台释放。
            gtk4::gio::spawn_blocking(move || drop(handle));
        }
        st.vault_root = None;
        st.handle = None;
        st.diagram_engine = None;
        st.math_service = None;
        st.parent_window = None;
        st.active_local_session_id = None;
        st.active_session_title = None;
        st.session_controls = SessionControls::default();
        st.last_rendered_controls = None;
        st.model_menu_entries.clear();
        st.model_empty_label = None;
        st.combined_model_menu_entries.clear();
        st.combined_model_empty_label = None;
        st.pending_first_turn_draft = None;
        st.phase = PanelSessionPhase::Idle;
    }

    pub(super) fn popdown_all_popovers(&self) {
        self.inner.more_popover.popdown();
        self.inner.model_popover.popdown();
        self.inner.thought_popover.popdown();
        self.inner.combined_mt_popover.popdown();
        self.inner.attach_popover.popdown();
        self.inner.perm_popover.popdown();
    }

    pub fn new_session(&self) {
        self.cancel_api_models_refreshes(None);
        self.persist_active_transcript();
        self.close_active_session_internal();
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();
        let is_api = {
            let mut st = self.inner.state.borrow_mut();
            st.phase = PanelSessionPhase::Idle;
            st.active_local_session_id = None;
            st.active_session_title = None;
            st.pending_api_key = None;
            st.last_api_turn_prompt = None;
            st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.pending_first_turn_draft = None;
            st.last_error = None;
            st.selected_profile_id
                .as_deref()
                .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                .is_some_and(PanelProfile::is_api)
        };
        if is_api {
            self.refresh_api_models_controls();
        }
        self.sync_stack_page();
        self.sync_phase_ui();
        self.preconnect_if_needed();
    }

    /// 重命名当前展示的历史会话时同步更新内存中的会话标题。
    pub fn apply_renamed_current_session_title_if_needed(&self, id: &str, title: Option<&str>) {
        let mut st = self.inner.state.borrow_mut();
        if st.active_local_session_id.as_deref() == Some(id) {
            st.active_session_title = title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    /// 删除的会话若包含当前面板正在展示的已结束会话，则干净复位至空闲态且不留悬空引用。
    pub fn reset_displayed_session_after_deletion(&self, deleted_ids: &[String]) {
        let should_reset = {
            let st = self.inner.state.borrow();
            let displayed_is_live = self.live_session_id().as_deref()
                == st.active_local_session_id.as_deref()
                && st.active_local_session_id.is_some();
            !displayed_is_live
                && !st.phase.is_busy()
                && st
                    .active_local_session_id
                    .as_deref()
                    .is_some_and(|cur| deleted_ids.iter().any(|id| id == cur))
        };
        if !should_reset {
            return;
        }
        self.cancel_api_models_refreshes(None);
        self.close_active_session_internal();
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();
        let is_api = {
            let mut st = self.inner.state.borrow_mut();
            st.phase = PanelSessionPhase::Idle;
            st.active_session_title = None;
            st.pending_api_key = None;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.pending_first_turn_draft = None;
            st.last_error = None;
            st.selected_profile_id
                .as_deref()
                .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                .is_some_and(PanelProfile::is_api)
        };
        if is_api {
            self.refresh_api_models_controls();
        }
        self.sync_stack_page();
        self.sync_phase_ui();
    }

    pub fn submit_from_composer(&self) {
        let buf = self.inner.input_view.buffer();
        let (start, end) = buf.bounds();
        let text = buf.text(&start, &end, true).to_string();
        if text.trim().is_empty() {
            return;
        }
        if self.submit_prompt_text(text) {
            buf.set_text("");
        }
    }

    /// 当面板可见、已打开文件夹且当前选中 CLI 配置档处于空闲未绑定态时，
    /// 后台自动触发带全库快照硬闸门的预连接；API 配置档与失败/退出态绝不触发。
    pub fn preconnect_if_needed(&self) {
        let should_start = {
            let st = self.inner.state.borrow();
            if !st.auto_preconnect_enabled
                || !st.panel_visible
                || st.core.is_none()
                || st.vault_root.is_none()
                || st.phase != PanelSessionPhase::Idle
                || st.active_client.is_some()
                || st.snapshot_cancel_flag.is_some()
                || st.prepared_local_id.is_some()
                || st.active_local_session_id.is_some()
                || st.pending_first_turn_draft.is_some()
                || st.warm_preconnect
            {
                false
            } else {
                st.selected_profile_id
                    .as_deref()
                    .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                    .or_else(|| st.profiles.first())
                    .is_some_and(|p| !p.is_api())
            }
        };
        if should_start {
            self.begin_snapshot(true);
        }
    }

    pub fn submit_prompt_text(&self, text: String) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let Some(profile) = self.selected_profile() else {
            self.show_resume_block(tr(Key::AgentErrNoProfileSelected));
            return false;
        };
        let st = self.inner.state.borrow();
        if st.core.is_none() || st.vault_root.is_none() {
            return false;
        }
        let phase = st.phase;
        let ready_live =
            phase == PanelSessionPhase::Ready && st.protocol_ready && st.active_client.is_some();
        let warm_in_flight = st.warm_preconnect
            && matches!(
                phase,
                PanelSessionPhase::Snapshotting | PanelSessionPhase::Connecting
            )
            && st.pending_first_turn_draft.is_none();
        let warm_ready = st.warm_preconnect
            && ready_live
            && st.prepared_local_id.is_some()
            && st.pending_first_turn_draft.is_none();
        let warm_compatible = !profile.is_api()
            && st.warm_profile_id.as_deref() == Some(profile.id())
            && st.warm_permission_mode == st.selected_permission_mode;
        if (warm_in_flight || warm_ready) && warm_compatible {
            drop(st);
            self.clear_error_banner();
            let mut st = self.inner.state.borrow_mut();
            let chips = std::mem::take(&mut st.context_chips);
            st.pending_first_turn_draft = Some(PendingTurnDraft {
                raw_text: text,
                chips,
            });
            drop(st);
            self.inner.welcome_box.set_visible(false);
            self.rebuild_context_chips_ui();
            if warm_ready {
                self.advance_pending();
            } else {
                self.sync_phase_ui();
            }
            return true;
        }
        if (warm_in_flight || warm_ready) && !warm_compatible {
            drop(st);
            self.cancel_snapshot();
            self.detach_client();
            self.inner.state.borrow_mut().phase = PanelSessionPhase::Idle;
        } else if st.is_user_busy() || st.pending_first_turn_draft.is_some() {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return false;
        } else {
            drop(st);
        }
        let st = self.inner.state.borrow();
        let phase = st.phase;
        let bound = st.has_bound_session();
        let ready_live =
            phase == PanelSessionPhase::Ready && st.protocol_ready && st.active_client.is_some();
        let resume = bound && (!ready_live || st.needs_resume);
        drop(st);
        if resume && !self.can_resume() {
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return false;
        }
        if let PanelProfile::Api(ref api) = profile
            && (!ready_live || resume)
        {
            let secrets = self.inner.state.borrow().api_secrets.clone();
            let Some(secrets) = secrets else {
                self.show_error_banner(tr(Key::SettingsApiKeyReadFailed));
                return false;
            };
            self.clear_error_banner();
            let lookup_gen = {
                let mut st = self.inner.state.borrow_mut();
                let chips = std::mem::take(&mut st.context_chips);
                st.pending_first_turn_draft = Some(PendingTurnDraft {
                    raw_text: text,
                    chips,
                });
                st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
                st.phase = PanelSessionPhase::Connecting;
                st.api_key_lookup_gen
            };
            self.inner.welcome_box.set_visible(false);
            self.rebuild_context_chips_ui();
            self.sync_phase_ui();

            let api_bg = api.clone();
            let weak = Rc::downgrade(&self.inner);
            glib::MainContext::default().spawn_local(async move {
                let res = gtk4::gio::spawn_blocking(move || {
                    resolve_api_key_for_request(&api_bg, secrets.as_ref())
                })
                .await
                .unwrap_or(Err(Key::SettingsApiKeyReadFailed));
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let panel = AgentPanel { inner };
                if panel.inner.state.borrow().api_key_lookup_gen != lookup_gen {
                    return;
                }
                match res {
                    Ok(key) => {
                        panel.inner.state.borrow_mut().pending_api_key = Some(key);
                        if resume {
                            panel.resume_bound(profile, false);
                        } else {
                            panel.begin_snapshot(false);
                        }
                    }
                    Err(err_key) => {
                        {
                            let mut st = panel.inner.state.borrow_mut();
                            st.pending_api_key = None;
                            st.phase = if resume {
                                PanelSessionPhase::Failed
                            } else {
                                PanelSessionPhase::Idle
                            };
                        }
                        panel.restore_pending_first_turn_draft();
                        panel.show_error_banner(tr(err_key));
                        panel.sync_phase_ui();
                    }
                }
            });
            return true;
        }
        self.clear_error_banner();
        let mut st = self.inner.state.borrow_mut();
        let chips = std::mem::take(&mut st.context_chips);
        st.pending_first_turn_draft = Some(PendingTurnDraft {
            raw_text: text,
            chips,
        });
        drop(st);
        self.inner.welcome_box.set_visible(false);
        self.rebuild_context_chips_ui();
        if resume {
            self.resume_bound(profile, false);
        } else if ready_live {
            self.advance_pending();
        } else {
            self.begin_snapshot(false);
        }
        true
    }

    // 仅在建链、快照和权限确认后提交。收到 TurnStarted 前不改旧标题或时间线。
    pub(super) fn advance_pending(&self) {
        let mut st = self.inner.state.borrow_mut();
        let Some(draft) = st.pending_first_turn_draft.as_ref() else {
            return;
        };
        if st.pending_permission
            || st.controls_busy
            || !st.protocol_ready
            || st.snapshot_cancel_flag.is_some()
            || st.phase == PanelSessionPhase::Running
        {
            return;
        }
        if st.active_local_session_id.is_none() {
            if st.warm_preconnect && st.prepared_local_id.is_some() {
                let title = Some(derive_session_title(&draft.raw_text));
                let prompt = compose_prompt_with_context(&draft.chips, &draft.raw_text);
                st.active_session_title = title.clone();
                let sent = st
                    .active_client
                    .as_ref()
                    .is_some_and(|c| c.promote_and_submit(title, prompt));
                if sent {
                    st.warm_preconnect = false;
                    st.warm_profile_id = None;
                    st.phase = PanelSessionPhase::Running;
                    drop(st);
                } else {
                    drop(st);
                    self.connect_failed(tr(Key::AgentErrTransportClosed), true);
                }
                self.sync_phase_ui();
                return;
            }
            drop(st);
            self.begin_snapshot(false);
            return;
        }
        let prompt = compose_prompt_with_context(&draft.chips, &draft.raw_text);
        let is_api = st
            .selected_profile_id
            .as_deref()
            .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
            .is_some_and(PanelProfile::is_api);
        if is_api {
            st.last_api_turn_prompt = Some(prompt.clone());
        }
        if st.active_client.as_ref().is_some_and(|c| c.submit(prompt)) {
            st.phase = PanelSessionPhase::Running;
            drop(st);
        } else {
            drop(st);
            self.connect_failed(tr(Key::AgentErrTransportClosed), true);
        }
        self.sync_phase_ui();
    }

    fn begin_snapshot(&self, preconnect: bool) {
        let Some(initial_profile) = self.selected_profile() else {
            return;
        };
        if preconnect && initial_profile.is_api() {
            return;
        }
        let mut st = self.inner.state.borrow_mut();
        let (Some(core), Some(vault)) = (st.core.clone(), st.vault_root.clone()) else {
            return;
        };
        let flag = Arc::new(AtomicBool::new(false));
        st.snapshot_cancel_flag = Some(flag.clone());
        st.phase = PanelSessionPhase::Snapshotting;
        if preconnect {
            st.warm_preconnect = true;
            st.warm_profile_id = Some(initial_profile.id().to_string());
            st.warm_permission_mode = st.selected_permission_mode;
        } else {
            st.warm_preconnect = false;
            st.warm_profile_id = None;
        }
        drop(st);
        self.sync_phase_ui();
        let weak = Rc::downgrade(&self.inner);
        LIVE_SNAPSHOTS.fetch_add(1, Ordering::Release);
        let guard = SnapshotGuard;
        glib::MainContext::default().spawn_local(async move {
            let _guard = guard;
            let cancel = flag.clone();
            let worker = core.clone();
            let result = gtk4::gio::spawn_blocking(move || {
                worker.begin_agent_session_cancellable(vault, cancel)
            })
            .await
            .map_err(|_| tr(Key::ErrThread).to_owned())
            .and_then(|r| r.map_err(|e| localize_core_error(&e.to_string())));
            let inner = weak.upgrade();
            let cancelled = flag.load(Ordering::Acquire) || inner.is_none();
            if let Ok(record) = &result
                && (cancelled || record.state != hortus_history::SessionState::Ready)
            {
                let id = record.id.clone();
                if preconnect && record.state == hortus_history::SessionState::Ready {
                    let _ = gtk4::gio::spawn_blocking(move || {
                        cleanup_warm_snapshot(&core, None, &id);
                    })
                    .await;
                } else {
                    let _ = gtk4::gio::spawn_blocking(move || {
                        core.mark_agent_session(id, "cancelled".into(), None)
                    })
                    .await;
                }
            }
            if cancelled || flag.load(Ordering::Acquire) {
                return;
            }
            let panel = AgentPanel {
                inner: inner.unwrap(),
            };
            let mut st = panel.inner.state.borrow_mut();
            st.snapshot_cancel_flag = None;
            match result {
                Ok(record) if record.state == hortus_history::SessionState::Ready => {
                    let local_id = record.id;
                    let has_draft = st.pending_first_turn_draft.is_some();
                    st.prepared_local_id = Some(local_id.clone());
                    st.phase = PanelSessionPhase::Connecting;
                    if preconnect && !has_draft {
                        st.warm_preconnect = true;
                        st.active_session_title = None;
                        drop(st);
                        if let Some(profile) = panel.selected_profile() {
                            panel.start_panel_session_actor(
                                profile,
                                SessionStartMode::Preconnect { local_id },
                            );
                        }
                    } else {
                        st.warm_preconnect = false;
                        st.warm_profile_id = None;
                        let title = st
                            .pending_first_turn_draft
                            .as_ref()
                            .map(|draft| derive_session_title(&draft.raw_text));
                        st.active_session_title = title.clone();
                        drop(st);
                        if let Some(profile) = panel.selected_profile() {
                            panel.start_panel_session_actor(
                                profile,
                                SessionStartMode::Start { local_id, title },
                            );
                        }
                    }
                }
                failure => {
                    st.pending_api_key = None;
                    st.warm_preconnect = false;
                    st.warm_profile_id = None;
                    st.phase = PanelSessionPhase::Failed;
                    drop(st);
                    panel.restore_pending_first_turn_draft();
                    let error = failure
                        .err()
                        .unwrap_or_else(|| tr(Key::AgentErrResumeUnavailable).into());
                    panel.show_error_banner(&fmt1(Key::AgentErrSnapshotFailed, error));
                    panel.sync_phase_ui();
                }
            }
        });
    }

    pub(super) fn can_resume(&self) -> bool {
        let st = self.inner.state.borrow();
        !st.resume_blocked
            && st.active_external_session_id.is_some()
            && st.active_session_profile_id == st.selected_profile_id
            && self
                .selected_profile()
                .is_some_and(|p| p.adapter_str() == st.active_adapter.as_deref())
    }

    pub(super) fn resume_bound(&self, profile: PanelProfile, load_history: bool) {
        if !self.can_resume() {
            self.cancel_snapshot();
            self.detach_client();
            self.restore_pending_first_turn_draft();
            {
                let mut st = self.inner.state.borrow_mut();
                st.pending_api_key = None;
                st.phase = PanelSessionPhase::Failed;
            }
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            self.sync_phase_ui();
            return;
        }
        if let PanelProfile::Api(ref api) = profile {
            let need_key = self.inner.state.borrow().pending_api_key.is_none();
            if need_key {
                let secrets = self.inner.state.borrow().api_secrets.clone();
                let Some(secrets) = secrets else {
                    self.detach_client();
                    {
                        let mut st = self.inner.state.borrow_mut();
                        st.pending_api_key = None;
                        st.needs_resume = true;
                        st.phase = PanelSessionPhase::Failed;
                    }
                    self.restore_pending_first_turn_draft();
                    self.show_error_banner(tr(Key::SettingsApiKeyReadFailed));
                    self.sync_phase_ui();
                    return;
                };
                self.detach_client();
                let lookup_gen = {
                    let mut st = self.inner.state.borrow_mut();
                    st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
                    st.phase = PanelSessionPhase::Connecting;
                    st.api_key_lookup_gen
                };
                self.sync_phase_ui();
                let api_bg = api.clone();
                let weak = Rc::downgrade(&self.inner);
                glib::MainContext::default().spawn_local(async move {
                    let res = gtk4::gio::spawn_blocking(move || {
                        resolve_api_key_for_request(&api_bg, secrets.as_ref())
                    })
                    .await
                    .unwrap_or(Err(Key::SettingsApiKeyReadFailed));
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    let panel = AgentPanel { inner };
                    if panel.inner.state.borrow().api_key_lookup_gen != lookup_gen {
                        return;
                    }
                    match res {
                        Ok(key) => {
                            let mode = {
                                let mut st = panel.inner.state.borrow_mut();
                                let (Some(local_id), Some(external_session_id)) = (
                                    st.active_local_session_id.clone(),
                                    st.active_external_session_id.clone(),
                                ) else {
                                    st.pending_api_key = None;
                                    st.phase = PanelSessionPhase::Failed;
                                    return;
                                };
                                st.pending_api_key = Some(key);
                                SessionStartMode::Resume {
                                    local_id,
                                    external_session_id,
                                    load_history: load_history || !st.has_messages,
                                }
                            };
                            panel.start_panel_session_actor(profile, mode);
                        }
                        Err(err_key) => {
                            {
                                let mut st = panel.inner.state.borrow_mut();
                                st.pending_api_key = None;
                                st.needs_resume = true;
                                st.phase = PanelSessionPhase::Failed;
                            }
                            panel.restore_pending_first_turn_draft();
                            panel.show_error_banner(tr(err_key));
                            panel.sync_phase_ui();
                        }
                    }
                });
                return;
            }
        }
        let st = self.inner.state.borrow();
        let mode = SessionStartMode::Resume {
            local_id: st.active_local_session_id.clone().unwrap(),
            external_session_id: st.active_external_session_id.clone().unwrap(),
            load_history: load_history || !st.has_messages,
        };
        drop(st);
        self.start_panel_session_actor(profile, mode);
    }

    pub fn resume_session(&self, detail: AgentSessionDetailInfo) {
        if self.has_active_turn() {
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return;
        }
        if !detail.base.usable
            || !same_vault_path(
                self.inner.state.borrow().vault_root.as_deref(),
                &detail.base.vault,
            )
        {
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        }
        let Some(ext_id) = detail
            .external_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        };

        let requested_profile_id = detail
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // 优先严格按 `profile_id` 匹配（同属 `acp` 或 `openai` 的不同配置档绝不串引擎）；
        // 仅当旧记录无 `profile_id` 时才回退按 `adapter` 匹配。
        let target_adapter = normalize_panel_adapter(detail.adapter.as_deref());
        let matched = if let Some(ref pid) = requested_profile_id {
            let st = self.inner.state.borrow();
            st.profiles
                .iter()
                .enumerate()
                .find(|(_, p)| p.id() == *pid && p.adapter_str() == target_adapter)
                .map(|(idx, p)| (idx, p.clone()))
        } else {
            let Some(target_adapter) = target_adapter else {
                self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
                return;
            };
            let st = self.inner.state.borrow();
            let cur_matches = st
                .selected_profile_id
                .as_deref()
                .and_then(|id| st.profiles.iter().enumerate().find(|(_, p)| p.id() == id))
                .filter(|(_, p)| p.adapter_str() == Some(target_adapter));
            cur_matches
                .or_else(|| {
                    st.profiles
                        .iter()
                        .enumerate()
                        .find(|(_, p)| p.adapter_str() == Some(target_adapter))
                })
                .map(|(idx, p)| (idx, p.clone()))
        };

        let Some((idx, profile)) = matched else {
            if requested_profile_id.is_some() {
                self.show_resume_block(tr(Key::AgentErrProfileMissing));
            } else {
                self.show_error_banner(tr(Key::AgentErrNoProfileSelected));
            }
            return;
        };

        self.cancel_api_models_refreshes(None);
        self.persist_active_transcript();
        self.close_active_session_internal();

        // 切换目标配置档前统一清空上一配置档作用域状态（模型、思考档、待用密钥），杜绝跨档串台。
        {
            let mut st = self.inner.state.borrow_mut();
            st.pending_api_key = None;
            st.last_api_turn_prompt = None;
            st.restore = AgentChoices::default();
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.selected_profile_id = Some(profile.id().to_string());
            st.suppress_profile_combo = true;
        }
        self.inner.profile_combo.set_selected(idx as u32);
        self.inner.state.borrow_mut().suppress_profile_combo = false;
        self.reset_readonly_if_standard_acp(Some(&profile));

        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();

        if profile.is_api() {
            self.refresh_api_models_controls();
        }

        {
            let mut st = self.inner.state.borrow_mut();
            st.active_local_session_id = Some(detail.base.id);
            st.active_session_profile_id = Some(profile.id().to_string());
            st.active_adapter = profile.adapter_str().map(str::to_string);
            st.active_external_session_id = Some(ext_id.clone());
            st.active_session_title = detail.title.filter(|t| !t.trim().is_empty());
        }
        self.emit_toast(&fmt1(
            Key::AgentHistoryResumingToast,
            short_session_id(&ext_id),
        ));
        self.resume_bound(profile, true);
    }

    pub fn stop_or_cancel(&self) {
        let mut st = self.inner.state.borrow_mut();
        match st.phase {
            PanelSessionPhase::Snapshotting | PanelSessionPhase::Connecting => {
                let bound = st.active_local_session_id.is_some();
                st.pending_api_key = None;
                st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
                drop(st);
                self.cancel_snapshot();
                self.persist_active_transcript();
                self.detach_client();
                self.restore_pending_first_turn_draft();
                self.inner.state.borrow_mut().phase = if bound {
                    PanelSessionPhase::Exited
                } else {
                    PanelSessionPhase::Idle
                };
            }
            PanelSessionPhase::Running | PanelSessionPhase::AwaitingApproval => {
                st.pending_api_key = None;
                if st.active_client.is_none() {
                    st.phase = PanelSessionPhase::Idle;
                    drop(st);
                    self.sync_phase_ui();
                    return;
                }
                if let Some(turn) = st.active_turn {
                    if !st.active_client.as_ref().is_some_and(|c| c.cancel(turn)) {
                        drop(st);
                        self.show_error_banner(tr(Key::AgentErrTransportClosed));
                        return;
                    }
                } else {
                    st.pending_cancel = true;
                }
                st.phase = PanelSessionPhase::Cancelling;
                drop(st);
            }
            _ => return,
        }
        self.sync_phase_ui();
    }

    pub(super) fn start_panel_session_actor(&self, profile: PanelProfile, mode: SessionStartMode) {
        match profile {
            PanelProfile::Cli(cli) => self.start_session_actor(cli, mode),
            PanelProfile::Api(api) => self.start_api_session_actor(api, mode),
        }
    }

    pub(super) fn start_api_session_actor(&self, profile: ApiAgentProfile, mode: SessionStartMode) {
        if let SessionStartMode::Start { local_id, .. } = &mode {
            let persistence = self.ensure_persistence();
            let st = self.inner.state.borrow();
            persistence.claim_session(local_id, st.session_gen.wrapping_add(1));
        }
        self.detach_client();
        let permission_mode = self.selected_permission_mode();
        let persistence = self.ensure_persistence();
        let (
            gen_id,
            core,
            vault_root,
            login_proxy_env,
            api_runtime_factory,
            api_key,
            initial_model,
            initial_effort,
            available_models,
        ) = {
            let mut st = self.inner.state.borrow_mut();
            let (Some(core), Some(vault_root)) = (st.core.clone(), st.vault_root.clone()) else {
                return;
            };
            let api_key = st.pending_api_key.take().unwrap_or_default();
            let cached = st
                .api_models_cache
                .as_ref()
                .and_then(|c| c.models(&profile.id));
            let idle_choice = st.api_idle_choices.get(&profile.id).cloned();
            let initial_model = idle_choice
                .as_ref()
                .and_then(|c| c.model.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| profile.model.clone());
            let initial_effort = idle_choice
                .as_ref()
                .and_then(|c| c.thought.clone())
                .or_else(|| profile.reasoning_effort.clone());
            let available_models = crate::agent::api_session_bridge::resolved_api_model_ids(
                &profile,
                cached.as_deref(),
                Some(initial_model.as_str()),
            );
            st.session_gen = st.session_gen.wrapping_add(1);
            st.phase = PanelSessionPhase::Connecting;
            st.restore = AgentChoices::default();
            st.session_permission_mode = permission_mode;
            st.active_session_profile_id = Some(profile.id.clone());
            st.active_adapter = Some(
                crate::agent::api_session_bridge::api_adapter_str(&profile.format).to_string(),
            );
            st.active_text_seg = None;
            st.active_thought_seg = None;
            st.active_trace_group = None;
            st.active_trace_timeline_idx = None;
            st.last_assistant_by_turn.clear();
            st.thought_cards.clear();
            st.thought_order.clear();
            st.tool_cards.clear();
            st.tool_order.clear();
            st.tool_groups.clear();
            st.approval_cards.clear();
            st.approval_order.clear();
            st.hidden_auto_approvals.clear();
            st.active_turn = None;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.last_changes_notify = None;
            (
                st.session_gen,
                core,
                vault_root,
                st.login_proxy_env.clone(),
                Arc::clone(&st.api_runtime_factory),
                api_key,
                initial_model,
                initial_effort,
                available_models,
            )
        };
        self.sync_phase_ui();

        let (client, queue) = spawn_api_session_actor(ApiSessionStartRequest {
            session_lock: self.inner.state.borrow().session_lock.clone(),
            gen_id,
            core,
            persistence,
            runtime_factory: api_runtime_factory,
            vault_root,
            login_proxy_env,
            profile,
            api_key,
            initial_model,
            initial_effort,
            available_models,
            permission_mode,
            mode,
        });
        self.inner.state.borrow_mut().active_client = Some(client);

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            while let Some(ev) = queue.next().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                (AgentPanel { inner }).handle_controller_event(ev);
            }
        });
    }

    pub(super) fn start_session_actor(&self, profile: AgentProfile, mode: SessionStartMode) {
        if let SessionStartMode::Start { local_id, .. }
        | SessionStartMode::Preconnect { local_id } = &mode
        {
            // 权限重建可能恰逢旧进程绑定完成，先转交快照，忽略迟到的旧退出状态。
            let persistence = self.ensure_persistence();
            let st = self.inner.state.borrow();
            persistence.claim_session(local_id, st.session_gen.wrapping_add(1));
        }
        self.detach_client();
        let permission_mode = self.selected_permission_mode();
        let persistence = self.ensure_persistence();
        let (
            gen_id,
            core,
            vault_root,
            login_path,
            login_proxy_env,
            runtime_factory,
            hortus_cli_command,
        ) = {
            let mut st = self.inner.state.borrow_mut();
            let (Some(core), Some(vault_root)) = (st.core.clone(), st.vault_root.clone()) else {
                if matches!(mode, SessionStartMode::Preconnect { .. }) {
                    st.prepared_local_id = None;
                }
                return;
            };
            st.session_gen = st.session_gen.wrapping_add(1);
            st.phase = PanelSessionPhase::Connecting;
            st.restore = AgentChoices::default();
            st.session_permission_mode = permission_mode;
            if let SessionStartMode::Preconnect { local_id } = &mode {
                // `detach_client()` 会清空暖机字段；Preconnect 启动必须恢复并绑定新快照 ID。
                st.warm_preconnect = true;
                st.warm_profile_id = Some(profile.id.clone());
                st.warm_permission_mode = permission_mode;
                st.prepared_local_id = Some(local_id.clone());
                st.active_local_session_id = None;
                st.active_external_session_id = None;
                st.active_session_title = None;
            } else {
                st.warm_preconnect = false;
                st.warm_profile_id = None;
            }
            st.active_session_profile_id = Some(profile.id.clone());
            st.active_adapter =
                crate::agent::protocol_bridge::parse_profile_adapter(profile.adapter.as_deref())
                    .map(|a| crate::agent::protocol_bridge::adapter_name(a).to_string());
            st.active_text_seg = None;
            st.active_thought_seg = None;
            st.active_trace_group = None;
            st.active_trace_timeline_idx = None;
            st.last_assistant_by_turn.clear();
            st.thought_cards.clear();
            st.thought_order.clear();
            st.tool_cards.clear();
            st.tool_order.clear();
            st.tool_groups.clear();
            st.approval_cards.clear();
            st.approval_order.clear();
            st.hidden_auto_approvals.clear();
            st.active_turn = None;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.last_changes_notify = None;
            #[cfg(test)]
            let cli_override = st.hortus_cli_command_override.clone().unwrap_or_default();
            #[cfg(not(test))]
            let cli_override = String::new();
            (
                st.session_gen,
                core,
                vault_root,
                st.login_path.clone(),
                st.login_proxy_env.clone(),
                Arc::clone(&st.runtime_factory),
                cli_override,
            )
        };
        self.sync_phase_ui();

        let (client, queue) = spawn_session_actor(SessionStartRequest {
            session_lock: self.inner.state.borrow().session_lock.clone(),
            gen_id,
            core,
            persistence,
            runtime_factory,
            vault_root,
            login_path,
            login_proxy_env,
            profile,
            permission_mode,
            mode,
            hortus_cli_command,
        });
        self.inner.state.borrow_mut().active_client = Some(client);

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            while let Some(ev) = queue.next().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                (AgentPanel { inner }).handle_controller_event(ev);
            }
        });
    }

    pub(super) fn handle_controller_event(&self, event: ControllerEvent) {
        let ev_gen = match &event {
            ControllerEvent::Preferences { gen_id, .. }
            | ControllerEvent::SnapshotBound { gen_id, .. }
            | ControllerEvent::History { gen_id, .. }
            | ControllerEvent::ControlChanged { gen_id, .. }
            | ControllerEvent::PermissionChanged { gen_id, .. }
            | ControllerEvent::ConnectFailed { gen_id, .. }
            | ControllerEvent::ReplayedHistory { gen_id, .. }
            | ControllerEvent::Agent { gen_id, .. }
            | ControllerEvent::CommandError { gen_id, .. }
            | ControllerEvent::TurnError { gen_id, .. } => *gen_id,
        };
        if self.inner.state.borrow().session_gen != ev_gen {
            return;
        }

        match event {
            ControllerEvent::Preferences { choices, .. } => {
                self.inner.state.borrow_mut().restore = choices;
            }
            ControllerEvent::SnapshotBound {
                local_session_id,
                external_session_id,
                ..
            } => {
                let mut st = self.inner.state.borrow_mut();
                st.active_local_session_id = Some(local_session_id);
                st.active_external_session_id = Some(external_session_id);
                st.prepared_local_id = None;
                drop(st);
                self.emit_changes_dirty();
            }
            ControllerEvent::History { transcript, .. } => {
                self.render_persisted_transcript(&transcript)
            }
            ControllerEvent::ConnectFailed {
                error, retryable, ..
            } => self.connect_failed(&error, retryable),
            ControllerEvent::PermissionChanged { mode, .. } => {
                let mut st = self.inner.state.borrow_mut();
                st.session_permission_mode = mode;
                st.selected_permission_mode = mode;
                if st.warm_preconnect {
                    st.warm_permission_mode = mode;
                }
                st.pending_permission = false;
                drop(st);
                self.sync_permission_ui();
                if mode != PermissionMode::AutoApprove {
                    self.reveal_hidden();
                }
                self.after_control_change();
            }
            ControllerEvent::ControlChanged { controls, .. } => {
                let mut st = self.inner.state.borrow_mut();
                st.controls_busy = false;
                if let Some(ref pid) = st.active_session_profile_id
                    && st
                        .profiles
                        .iter()
                        .any(|p| p.id() == pid.as_str() && p.is_api())
                {
                    let pid = pid.clone();
                    st.api_idle_choices.insert(
                        pid,
                        AgentChoices {
                            model: controls.current_model_id.clone(),
                            thought: controls.current_thought_level_id.clone(),
                        },
                    );
                }
                if std::mem::take(&mut st.remember_control)
                    && let (Some(core), Some(id)) = (&st.core, &st.active_session_profile_id)
                    && let Some(h) = &st.persistence
                {
                    let choices = AgentChoices {
                        model: controls.current_model_id.clone(),
                        thought: controls.current_thought_level_id.clone(),
                    };
                    h.save_preferences(core.clone(), id.clone(), choices);
                }
                drop(st);
                self.handle_agent_event(AgentEvent::ControlsUpdated(controls));
                self.after_control_change();
            }
            ControllerEvent::ReplayedHistory { entries, .. } => {
                let transcript = transcript_from_replayed_entries(&entries);
                if transcript.items.is_empty() {
                    return;
                }
                let should_render = !self.inner.state.borrow().has_messages;
                if should_render {
                    self.render_persisted_transcript(&transcript);
                }
                // 回写本地持久化 `transcript.json`，并在旧记录尚无标题时补齐首句标题。
                let derived_title = first_user_title_from_transcript(&transcript);
                let title_update = {
                    let mut st = self.inner.state.borrow_mut();
                    if st.active_session_title.is_none()
                        && let Some(title) = derived_title
                    {
                        st.active_session_title = Some(title.clone());
                        match (
                            st.core.clone(),
                            st.active_local_session_id.clone(),
                            st.persistence.clone(),
                        ) {
                            (Some(core), Some(local_id), Some(persistence)) => {
                                Some((core, local_id, st.session_gen, persistence, title))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                };
                if let Some((core, local_id, gen_id, persistence, title)) = title_update {
                    persistence.update_title(core, local_id, gen_id, title);
                }
                self.persist_active_transcript();
            }
            ControllerEvent::CommandError {
                kind,
                error,
                retryable,
                ..
            } => {
                match kind {
                    CommandKind::Control => {
                        let mut st = self.inner.state.borrow_mut();
                        st.controls_busy = false;
                        st.restore = AgentChoices::default();
                        drop(st);
                        self.after_control_change();
                    }
                    CommandKind::Submit => {
                        self.restore_pending_first_turn_draft();
                        let mut st = self.inner.state.borrow_mut();
                        st.pending_cancel = false;
                        st.needs_resume = true;
                        st.phase = PanelSessionPhase::Ready;
                    }
                    CommandKind::Cancel => {
                        let mut st = self.inner.state.borrow_mut();
                        if st.phase == PanelSessionPhase::Cancelling {
                            st.phase = if st.active_turn.is_none() {
                                PanelSessionPhase::Ready
                            } else if st
                                .approval_cards
                                .values()
                                .any(|c| !c.is_resolved() && c.root().is_visible())
                            {
                                PanelSessionPhase::AwaitingApproval
                            } else {
                                PanelSessionPhase::Running
                            };
                        }
                    }
                    CommandKind::Permission => {
                        let mut st = self.inner.state.borrow_mut();
                        st.pending_permission = false;
                        st.selected_permission_mode = st.session_permission_mode;
                        drop(st);
                        self.sync_permission_ui();
                        self.reveal_hidden();
                        self.restore_pending_first_turn_draft();
                        let mut st = self.inner.state.borrow_mut();
                        if st.phase == PanelSessionPhase::Connecting
                            && st.protocol_ready
                            && st.prepared_local_id.is_none()
                        {
                            st.phase = PanelSessionPhase::Ready;
                        }
                    }
                    CommandKind::Decide(id) if retryable => {
                        if let Some(card) = self.inner.state.borrow().approval_cards.get(&id) {
                            card.unlock_decision();
                        }
                    }
                    _ => {}
                }
                self.show_error_banner(&error);
                self.sync_phase_ui();
            }
            ControllerEvent::TurnError {
                error, retryable, ..
            } => {
                let action = if retryable {
                    let st = self.inner.state.borrow();
                    let is_api_live = st.active_client.is_some()
                        && st.protocol_ready
                        && st
                            .selected_profile_id
                            .as_deref()
                            .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
                            .is_some_and(PanelProfile::is_api);
                    if is_api_live {
                        RetryAction::RetryApiTurn
                    } else if st.active_local_session_id.is_some() {
                        RetryAction::ReconnectSession
                    } else {
                        RetryAction::None
                    }
                } else {
                    RetryAction::None
                };
                self.show_error_banner_with_action(&error, action);
                self.sync_phase_ui();
            }
            ControllerEvent::Agent { event, .. } => self.handle_agent_event(event),
        }
    }

    fn connect_failed(&self, error: &str, retryable: bool) {
        self.cancel_snapshot();
        self.detach_client();
        self.restore_pending_first_turn_draft();
        let mut st = self.inner.state.borrow_mut();
        st.phase = PanelSessionPhase::Failed;
        st.pending_api_key = None;
        st.warm_preconnect = false;
        st.warm_profile_id = None;
        let bound = st.active_local_session_id.is_some();
        if !bound {
            st.active_session_profile_id = None;
            st.active_external_session_id = None;
            st.active_session_title = None;
        } else if !retryable {
            st.resume_blocked = true;
        }
        drop(st);
        if bound && !retryable {
            self.show_resume_block(error);
        } else {
            let action = if retryable && bound {
                RetryAction::ReconnectSession
            } else {
                RetryAction::None
            };
            self.show_error_banner_with_action(error, action);
        }
        self.sync_phase_ui();
    }

    pub(super) fn after_control_change(&self) {
        let st = self.inner.state.borrow();
        let advance = st.pending_first_turn_draft.is_some()
            && matches!(
                st.phase,
                PanelSessionPhase::Connecting | PanelSessionPhase::Ready
            )
            && ((st.active_local_session_id.is_some() && st.prepared_local_id.is_none())
                || (st.warm_preconnect && st.prepared_local_id.is_some()));
        drop(st);
        if advance {
            self.advance_pending();
        }
        self.sync_phase_ui();
    }

    pub(super) fn selected_profile(&self) -> Option<PanelProfile> {
        let st = self.inner.state.borrow();
        st.selected_profile_id
            .as_deref()
            .and_then(|id| st.profiles.iter().find(|p| p.id() == id))
            .or_else(|| st.profiles.first())
            .cloned()
    }

    pub(super) fn cancel_snapshot(&self) {
        let mut st = self.inner.state.borrow_mut();
        if let Some(flag) = st.snapshot_cancel_flag.take() {
            flag.store(true, Ordering::Release);
        }
        let prepared_id = st.prepared_local_id.take();
        let was_warm = st.warm_preconnect;
        let has_client = st.active_client.is_some();
        if let Some(id) = prepared_id {
            if was_warm && has_client {
                // 活跃预连 actor 在退出时会先关闭 CLI，再复核改动并删除空快照；
                // 此处绝不能提前标记 cancelled，否则 reviewable_record 会拒绝复核。
                return;
            }
            if was_warm {
                if let Some(core) = st.core.clone() {
                    let persistence = st.persistence.clone();
                    LIVE_SNAPSHOTS.fetch_add(1, Ordering::Release);
                    let guard = SnapshotGuard;
                    drop(st);
                    glib::MainContext::default().spawn_local(async move {
                        let _guard = guard;
                        let _ = gtk4::gio::spawn_blocking(move || {
                            cleanup_warm_snapshot(&core, persistence.as_ref(), &id);
                        })
                        .await;
                    });
                }
            } else if let (Some(core), Some(h)) = (&st.core, &st.persistence) {
                h.mark_state(core.clone(), id, st.session_gen, "cancelled".into(), None);
            }
        }
    }

    pub(super) fn close_active_session_internal(&self) {
        self.cancel_snapshot();
        self.detach_client();
        self.inner.truncated_banner.set_visible(false);
        let mut st = self.inner.state.borrow_mut();
        st.truncated = false;
        st.active_local_session_id = None;
        st.active_external_session_id = None;
        st.active_session_profile_id = None;
        st.active_adapter = None;
        st.pending_api_key = None;
        st.last_api_turn_prompt = None;
        st.retry_action = RetryAction::None;
        st.needs_resume = false;
        st.resume_blocked = false;
        st.deferred_profiles = None;
        st.phase = PanelSessionPhase::Idle;
    }

    pub(super) fn detach_client(&self) {
        let mut st = self.inner.state.borrow_mut();
        st.session_gen = st.session_gen.wrapping_add(1);
        st.api_key_lookup_gen = st.api_key_lookup_gen.wrapping_add(1);
        st.active_turn = None;
        st.pending_cancel = false;
        st.pending_permission = false;
        st.protocol_ready = false;
        st.controls_busy = false;
        st.warm_preconnect = false;
        st.warm_profile_id = None;
        st.active_client.take();
        if matches!(
            st.phase,
            PanelSessionPhase::Ready
                | PanelSessionPhase::Running
                | PanelSessionPhase::AwaitingApproval
                | PanelSessionPhase::Cancelling
        ) {
            st.phase = if st.active_local_session_id.is_some() {
                PanelSessionPhase::Exited
            } else {
                PanelSessionPhase::Idle
            };
        }
    }

    pub(super) fn restore_pending_first_turn_draft(&self) {
        let draft = self
            .inner
            .state
            .borrow_mut()
            .pending_first_turn_draft
            .take();
        let Some(draft) = draft else {
            return;
        };
        self.inner
            .welcome_box
            .set_visible(!self.inner.state.borrow().has_messages);
        let buf = self.inner.input_view.buffer();
        let (s, e) = buf.bounds();
        if buf.text(&s, &e, true).trim().is_empty() && !draft.raw_text.trim().is_empty() {
            buf.set_text(&draft.raw_text);
        }
        if !draft.chips.is_empty() {
            let mut st = self.inner.state.borrow_mut();
            if st.context_chips.is_empty() {
                st.context_chips = draft.chips;
                drop(st);
                self.rebuild_context_chips_ui();
            }
        }
    }
}
