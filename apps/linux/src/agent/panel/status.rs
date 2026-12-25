// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::{AgentPanel, RetryAction};
use crate::agent::session_controller::PanelSessionPhase;
use crate::i18n::{Key, tr};
use gtk4::prelude::*;

impl AgentPanel {
    pub(super) fn sync_stack_page(&self) {
        let (has_vault, has_profiles) = {
            let st = self.inner.state.borrow();
            (
                st.core.is_some() && st.vault_root.is_some(),
                !st.profiles.is_empty() || st.active_local_session_id.is_some(),
            )
        };
        let page = if !has_vault {
            "no_vault"
        } else if !has_profiles {
            "no_profile"
        } else {
            "chat"
        };
        self.inner.stack.set_visible_child_name(page);
    }

    pub(super) fn sync_phase_ui(&self) {
        let (phase, model_opt) = {
            let st = self.inner.state.borrow();
            (
                st.phase,
                st.session_model
                    .as_ref()
                    .map(|m| m.0.trim().to_string())
                    .filter(|s| !s.is_empty()),
            )
        };
        let (label_key, dot_cls, show_dot, show_hint) = match phase {
            PanelSessionPhase::Idle => (
                Key::AgentPanelStatusIdle,
                "hortus-agent-dot-idle",
                false,
                false,
            ),
            PanelSessionPhase::Snapshotting => (
                Key::AgentPanelStatusSnapshotting,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::Connecting => (
                Key::AgentPanelStatusConnecting,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::Ready => (
                Key::AgentPanelStatusReady,
                "hortus-agent-dot-ready",
                false,
                false,
            ),
            PanelSessionPhase::Running => (
                Key::AgentPanelStatusRunning,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::AwaitingApproval => (
                Key::AgentPanelStatusAwaitingApproval,
                "hortus-agent-dot-warn",
                true,
                true,
            ),
            PanelSessionPhase::Cancelling => (
                Key::AgentPanelStatusCancelling,
                "hortus-agent-dot-warn",
                true,
                true,
            ),
            PanelSessionPhase::Exited => (
                Key::AgentPanelStatusExited,
                "hortus-agent-dot-idle",
                true,
                true,
            ),
            PanelSessionPhase::Failed => (
                Key::AgentPanelStatusFailed,
                "hortus-agent-dot-err",
                true,
                true,
            ),
        };
        let phase_text = tr(label_key);
        for cls in [
            "hortus-agent-dot-idle",
            "hortus-agent-dot-ready",
            "hortus-agent-dot-running",
            "hortus-agent-dot-warn",
            "hortus-agent-dot-err",
        ] {
            self.inner.status_dot.remove_css_class(cls);
        }
        self.inner.status_dot.add_css_class(dot_cls);
        self.inner.status_dot.set_visible(show_dot);

        self.inner.phase_hint.set_text(phase_text);
        self.inner.phase_hint.set_visible(show_hint);

        let tooltip = match model_opt {
            Some(model) => format!("{phase_text} · {model}"),
            None => phase_text.to_string(),
        };
        self.inner.status_box.set_tooltip_text(Some(&tooltip));
        self.inner.profile_combo.set_tooltip_text(Some(&tooltip));
        self.inner
            .perm_btn
            .set_sensitive(!self.inner.state.borrow().pending_permission);
        self.sync_controls_ui();
        self.sync_composer_input_state();
        if !phase.has_active_turn() {
            let deferred = self.inner.state.borrow_mut().deferred_profiles.take();
            if let Some((cli, api, default)) = deferred {
                self.set_all_profiles(cli, api, default);
            }
        }
    }

    pub(super) fn sync_composer_input_state(&self) {
        let buf = self.inner.input_view.buffer();
        let (start, end) = buf.bounds();
        let text = buf.text(&start, &end, true);
        let has_any_char = !text.is_empty();
        let has_non_ws = !text.trim().is_empty();
        let show_placeholder = !has_any_char && !self.inner.ime_preediting.get();
        self.inner.placeholder_label.set_visible(show_placeholder);

        let busy = self.inner.state.borrow().phase.is_busy();
        if busy {
            self.inner
                .send_stop_btn
                .set_icon_name("media-playback-stop-symbolic");
            self.inner
                .send_stop_btn
                .set_tooltip_text(Some(tr(Key::AgentPanelStopTooltip)));
            self.inner
                .send_stop_btn
                .remove_css_class("suggested-action");
            self.inner
                .send_stop_btn
                .remove_css_class("hortus-agent-send-idle");
            self.inner.send_stop_btn.add_css_class("destructive-action");
        } else {
            self.inner.send_stop_btn.set_icon_name("go-up-symbolic");
            self.inner
                .send_stop_btn
                .set_tooltip_text(Some(tr(Key::AgentPanelSendTooltip)));
            self.inner
                .send_stop_btn
                .remove_css_class("destructive-action");
            if has_non_ws {
                self.inner
                    .send_stop_btn
                    .remove_css_class("hortus-agent-send-idle");
                self.inner.send_stop_btn.add_css_class("suggested-action");
            } else {
                self.inner
                    .send_stop_btn
                    .remove_css_class("suggested-action");
                self.inner
                    .send_stop_btn
                    .add_css_class("hortus-agent-send-idle");
            }
        }
    }

    /// 用户点击错误横幅「重试」后按显式记录的 `RetryAction` 执行精确动作（绝不无快照启动 CLI 或误拆活 API 会话）。
    pub fn retry_connection(&self) {
        if self.inner.stack.visible_child_name().as_deref() != Some("chat") {
            return;
        }
        let Some(profile) = self.selected_profile() else {
            self.show_error_banner(tr(Key::AgentErrNoProfileSelected));
            return;
        };
        if self.has_active_turn() {
            return;
        }
        let action = self.inner.state.borrow().retry_action;
        self.clear_error_banner();
        match action {
            RetryAction::RefreshApiModels => {
                if profile.is_api() {
                    self.refresh_api_models();
                }
            }
            RetryAction::RetryApiTurn => {
                let (live_ready, prompt_opt, has_bound) = {
                    let st = self.inner.state.borrow();
                    (
                        st.active_client.is_some()
                            && st.protocol_ready
                            && st.phase == PanelSessionPhase::Ready,
                        st.last_api_turn_prompt.clone(),
                        st.active_local_session_id.is_some(),
                    )
                };
                if live_ready {
                    if let Some(prompt) = prompt_opt {
                        let sent = {
                            let mut st = self.inner.state.borrow_mut();
                            if st.active_client.as_ref().is_some_and(|c| c.submit(prompt)) {
                                st.phase = PanelSessionPhase::Running;
                                true
                            } else {
                                false
                            }
                        };
                        if sent {
                            self.sync_phase_ui();
                        } else {
                            self.show_error_banner_with_action(
                                tr(Key::AgentErrTransportClosed),
                                if has_bound {
                                    RetryAction::ReconnectSession
                                } else {
                                    RetryAction::None
                                },
                            );
                        }
                    }
                } else if has_bound {
                    self.resume_bound(profile, false);
                }
            }
            RetryAction::ReconnectSession => {
                if self.inner.state.borrow().active_local_session_id.is_some() {
                    self.resume_bound(profile, false);
                }
            }
            RetryAction::None => {
                let can_reconnect = {
                    let st = self.inner.state.borrow();
                    st.active_local_session_id.is_some()
                        && (!st.protocol_ready || st.active_client.is_none() || st.needs_resume)
                };
                if can_reconnect && self.can_resume() {
                    self.resume_bound(profile, false);
                }
            }
        }
    }

    pub(super) fn show_resume_block(&self, text: &str) {
        self.show_error_banner(text);
        self.inner.start_new_btn.set_visible(true);
    }

    pub(super) fn show_error_banner(&self, text: &str) {
        self.show_error_banner_with_action(text, RetryAction::None);
    }

    pub(super) fn show_error_banner_with_action(&self, text: &str, action: RetryAction) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.last_error = Some(text.to_string());
            st.retry_action = action;
        }
        self.inner.error_label.set_text(text);
        self.inner.start_new_btn.set_visible(false);
        self.inner
            .retry_err_btn
            .set_visible(action != RetryAction::None);
        self.inner.error_revealer.set_reveal_child(true);
    }

    pub(super) fn clear_error_banner(&self) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.last_error = None;
            st.retry_action = RetryAction::None;
        }
        self.inner.error_label.set_text("");
        self.inner.start_new_btn.set_visible(false);
        self.inner.retry_err_btn.set_visible(false);
        self.inner.error_revealer.set_reveal_child(false);
    }
}
