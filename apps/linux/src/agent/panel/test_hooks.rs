// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::{AgentPanel, AgentPanelWeak};
use crate::agent::cards::{
    ApprovalCard, AssistantMessageCard, ThoughtCard, ToolCard, TraceGroup, UserMessageCard,
};
use crate::agent::context_chips::ContextChip;
use crate::agent::history_popover::HistoryPopover;
use crate::agent::session_controller::PanelSessionPhase;
use gtk4::prelude::*;
use hortus_agent::{PermissionMode, SessionControls};
use std::rc::Rc;

impl AgentPanel {
    pub fn strong_count(&self) -> usize {
        Rc::strong_count(&self.inner)
    }

    pub fn downgrade(&self) -> AgentPanelWeak {
        AgentPanelWeak(Rc::downgrade(&self.inner))
    }

    pub fn visible_stack_page(&self) -> String {
        self.inner
            .stack
            .visible_child_name()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    pub fn new_session_guidance_visible(&self) -> bool {
        self.inner.start_new_btn.is_visible() && self.error_banner_visible()
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.state.borrow().last_error.clone()
    }

    pub fn retry_connection_button(&self) -> &gtk4::Button {
        &self.inner.retry_err_btn
    }

    pub fn error_banner_visible(&self) -> bool {
        self.inner.error_revealer.reveals_child()
    }

    pub fn confirmed_model_text(&self) -> String {
        self.inner
            .state
            .borrow()
            .session_model
            .as_ref()
            .map(|m| m.0.trim().to_string())
            .unwrap_or_default()
    }

    pub fn selected_profile_id(&self) -> Option<String> {
        self.inner.state.borrow().selected_profile_id.clone()
    }

    pub fn set_hortus_cli_command_for_test(&self, cmd: String) {
        self.inner.state.borrow_mut().hortus_cli_command_override = Some(cmd);
    }

    pub fn trace_groups(&self) -> Vec<TraceGroup> {
        self.inner.state.borrow().trace_groups.clone()
    }

    pub fn reset_changes_dirty_debounce_for_test(&self) {
        self.inner.state.borrow_mut().last_changes_notify = None;
    }

    pub fn messages_box(&self) -> &gtk4::Box {
        &self.inner.messages_box
    }

    pub fn scroll_widget(&self) -> &gtk4::ScrolledWindow {
        &self.inner.scroll
    }

    pub fn flush_persistence_for_test(&self) {
        let st = self.inner.state.borrow();
        if st.active_client.is_none() {
            // 等已关闭的会话发出最后的状态写入，仅供测试断言。
            drop(st.session_lock.lock().unwrap());
        }
        if let Some(p) = self.inner.state.borrow().persistence.clone() {
            p.flush_sync();
        }
    }

    pub fn placeholder_visible(&self) -> bool {
        self.inner.placeholder_label.is_visible()
    }

    pub fn phase_hint_visible(&self) -> bool {
        self.inner.phase_hint.is_visible()
    }

    pub fn status_dot_visible(&self) -> bool {
        self.inner.status_dot.is_visible()
    }

    pub fn status_box(&self) -> &gtk4::Box {
        &self.inner.status_box
    }

    pub fn profile_combo(&self) -> &gtk4::DropDown {
        &self.inner.profile_combo
    }

    pub fn topbar_actions_box(&self) -> &gtk4::Box {
        &self.inner.topbar_actions
    }

    pub fn more_menu_button(&self) -> &gtk4::MenuButton {
        &self.inner.more_btn
    }

    pub fn more_menu_buttons(&self) -> (&gtk4::Button, &gtk4::Button) {
        (&self.inner.menu_changes_btn, &self.inner.menu_settings_btn)
    }

    pub fn input_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.input_scroll
    }

    pub fn welcome_box(&self) -> &gtk4::Box {
        &self.inner.welcome_box
    }

    pub fn set_phase_for_test(&self, phase: PanelSessionPhase) {
        self.inner.state.borrow_mut().phase = phase;
        self.sync_phase_ui();
    }

    pub fn set_permission_mode_for_test(&self, mode: PermissionMode) {
        self.set_permission_mode(mode);
    }

    pub fn apply_composer_breakpoints_for_test(&self, width: i32) {
        self.apply_composer_breakpoints(width);
    }

    pub fn session_controls(&self) -> SessionControls {
        self.inner.state.borrow().session_controls.clone()
    }

    pub fn model_button(&self) -> &gtk4::MenuButton {
        &self.inner.model_btn
    }

    pub fn model_label_text(&self) -> String {
        self.inner.model_label.text().to_string()
    }

    pub fn model_menu_box(&self) -> &gtk4::Box {
        &self.inner.model_menu_box
    }

    pub fn model_popover(&self) -> &gtk4::Popover {
        &self.inner.model_popover
    }

    pub fn model_search_entry(&self) -> &gtk4::SearchEntry {
        &self.inner.model_search_entry
    }

    pub fn model_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.model_scroll
    }

    pub fn model_refresh_button(&self) -> &gtk4::Button {
        &self.inner.model_refresh_btn
    }

    pub fn model_refresh_separator(&self) -> &gtk4::Separator {
        &self.inner.model_refresh_sep
    }

    pub fn combined_mt_refresh_button(&self) -> &gtk4::Button {
        &self.inner.combined_mt_refresh_btn
    }

    #[allow(dead_code)]
    pub fn combined_mt_refresh_separator(&self) -> &gtk4::Separator {
        &self.inner.combined_mt_refresh_sep
    }

    pub fn selected_adapter_for_test(&self) -> Option<String> {
        self.selected_profile()
            .and_then(|p| p.adapter_str().map(str::to_string))
    }

    pub fn api_models_refreshing_for_test(&self) -> bool {
        self.inner.state.borrow().api_models_refreshing
    }

    pub fn thought_button(&self) -> &gtk4::MenuButton {
        &self.inner.thought_btn
    }

    pub fn thought_label_text(&self) -> String {
        self.inner.thought_label.text().to_string()
    }

    pub fn thought_menu_box(&self) -> &gtk4::Box {
        &self.inner.thought_menu_box
    }

    pub fn thought_popover(&self) -> &gtk4::Popover {
        &self.inner.thought_popover
    }

    pub fn thought_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.thought_scroll
    }

    pub fn combined_mt_button(&self) -> &gtk4::MenuButton {
        &self.inner.combined_mt_btn
    }

    pub fn combined_mt_label_text(&self) -> String {
        self.inner.combined_mt_label.text().to_string()
    }

    pub fn combined_mt_menu_box(&self) -> &gtk4::Box {
        &self.inner.combined_mt_menu_box
    }

    pub fn combined_mt_popover(&self) -> &gtk4::Popover {
        &self.inner.combined_mt_popover
    }

    pub fn combined_mt_search_entry(&self) -> &gtk4::SearchEntry {
        &self.inner.combined_mt_search_entry
    }

    pub fn combined_mt_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.combined_mt_scroll
    }

    pub fn sync_phase_ui_for_test(&self) {
        self.sync_phase_ui();
    }

    pub fn attach_button(&self) -> &gtk4::MenuButton {
        &self.inner.attach_btn
    }

    pub fn perm_button(&self) -> &gtk4::MenuButton {
        &self.inner.perm_btn
    }

    pub fn perm_icon(&self) -> &gtk4::Image {
        &self.inner.perm_icon
    }

    pub fn perm_label(&self) -> &gtk4::Label {
        &self.inner.perm_label
    }

    pub fn perm_chevron(&self) -> &gtk4::Image {
        &self.inner.perm_chevron
    }

    pub fn perm_menu_buttons(&self) -> (&gtk4::Button, &gtk4::Button, &gtk4::Button) {
        (
            &self.inner.perm_ask_btn,
            &self.inner.perm_auto_btn,
            &self.inner.perm_readonly_btn,
        )
    }

    pub fn user_card_texts(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .user_cards
            .iter()
            .map(UserMessageCard::text)
            .collect()
    }

    pub fn user_cards(&self) -> Vec<UserMessageCard> {
        self.inner.state.borrow().user_cards.clone()
    }

    pub fn context_chips(&self) -> Vec<ContextChip> {
        self.inner.state.borrow().context_chips.clone()
    }

    pub fn add_note_button(&self) -> &gtk4::Button {
        &self.inner.add_note_btn
    }

    pub fn add_selection_button(&self) -> &gtk4::Button {
        &self.inner.add_selection_btn
    }

    pub fn assistant_cards_snapshot(&self) -> Vec<(String, String)> {
        let st = self.inner.state.borrow();
        st.assistant_order
            .iter()
            .filter_map(|k| st.assistant_cards.get(k))
            .map(|c| (c.raw_text(), c.meta_text()))
            .collect()
    }

    pub fn assistant_cards(&self) -> Vec<AssistantMessageCard> {
        let st = self.inner.state.borrow();
        st.assistant_order
            .iter()
            .filter_map(|k| st.assistant_cards.get(k).cloned())
            .collect()
    }

    pub fn thought_cards(&self) -> Vec<ThoughtCard> {
        let st = self.inner.state.borrow();
        st.thought_order
            .iter()
            .filter_map(|k| st.thought_cards.get(k).cloned())
            .collect()
    }

    pub fn tool_cards(&self) -> Vec<ToolCard> {
        let st = self.inner.state.borrow();
        st.tool_order
            .iter()
            .filter_map(|k| st.tool_cards.get(k).cloned())
            .collect()
    }

    pub fn approval_cards(&self) -> Vec<ApprovalCard> {
        let st = self.inner.state.borrow();
        st.approval_order
            .iter()
            .filter_map(|k| st.approval_cards.get(k).cloned())
            .collect()
    }

    pub fn history_popover(&self) -> &HistoryPopover {
        &self.inner.history_popover
    }

    pub fn history_button(&self) -> &gtk4::MenuButton {
        &self.inner.history_btn
    }

    pub fn active_session_title_for_test(&self) -> Option<String> {
        self.inner.state.borrow().active_session_title.clone()
    }

    pub fn active_local_session_id_for_test(&self) -> Option<String> {
        self.inner.state.borrow().active_local_session_id.clone()
    }

    pub fn bind_session_for_test(&self, id: &str, title: Option<&str>, phase: PanelSessionPhase) {
        let mut st = self.inner.state.borrow_mut();
        st.active_local_session_id = Some(id.to_string());
        st.active_session_title = title.map(str::to_string);
        st.phase = phase;
        st.has_messages = true;
        drop(st);
        self.sync_phase_ui();
    }

    pub fn send_stop_button(&self) -> &gtk4::Button {
        &self.inner.send_stop_btn
    }

    pub fn input_view(&self) -> &gtk4::TextView {
        &self.inner.input_view
    }

    pub fn placeholder_label(&self) -> &gtk4::Label {
        &self.inner.placeholder_label
    }

    pub fn more_popover(&self) -> &gtk4::Popover {
        &self.inner.more_popover
    }

    pub fn set_auto_preconnect_enabled_for_test(&self, enabled: bool) {
        self.inner.state.borrow_mut().auto_preconnect_enabled = enabled;
    }

    pub fn warm_preconnect_for_test(&self) -> bool {
        self.inner.state.borrow().warm_preconnect
    }

    pub fn set_ime_preediting_for_test(&self, active: bool) {
        self.inner.ime_preediting.set(active);
        self.sync_composer_input_state();
    }
}
