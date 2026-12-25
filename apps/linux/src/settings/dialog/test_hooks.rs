// Hortus - Linux GTK4 + libadwaita test/automation hooks
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

#[cfg(test)]
use super::ConnTestFeedback;
use super::SettingsDialog;
use crate::core::ColorSchemeChoice;
#[cfg(not(test))]
#[cfg(feature = "automation")]
use crate::settings::agent_profile_form::EditableProfile;
#[cfg(test)]
use crate::settings::agent_profile_form::{
    EditableProfile, ProtocolAgentPreset, is_detected_agent_configured, parse_arguments,
};
#[cfg(test)]
use gtk4::prelude::*;
#[cfg(test)]
use hortus_agent::ProbeOutcome;
#[cfg(feature = "automation")]
use hortus_config::AgentProfile;
use hortus_ffi::AgentProbeInfo;
#[cfg(test)]
use libadwaita as adw;
use libadwaita::prelude::*;
#[cfg(test)]
use std::rc::Rc;
use std::sync::Arc;

impl SettingsDialog {
    #[cfg(any(test, feature = "automation"))]
    pub fn select_color_scheme(&self, choice: ColorSchemeChoice) {
        let target = match choice {
            ColorSchemeChoice::System => 0,
            ColorSchemeChoice::Light => 1,
            ColorSchemeChoice::Dark => 2,
        };
        self.inner.scheme_combo.set_selected(target);
    }

    #[cfg(test)]
    pub(crate) fn set_body_font_spec(&self, font: &str) {
        let trimmed = font.trim();
        self.inner.state.borrow_mut().body_font_value = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        Self::rebuild_body_font_combo(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn set_code_font_spec(&self, font: &str) {
        let trimmed = font.trim();
        self.inner.state.borrow_mut().code_font_value = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        Self::rebuild_code_font_combo(&self.inner);
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn set_terminal_font_spec(&self, font: &str) {
        let trimmed = font.trim();
        self.inner.state.borrow_mut().terminal_font_value = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        Self::rebuild_terminal_font_combo(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn fonts_loaded(&self) -> bool {
        self.inner.state.borrow().fonts_loaded
    }

    #[cfg(test)]
    pub(crate) fn terminal_fonts_loaded(&self) -> bool {
        self.fonts_loaded()
    }

    #[cfg(test)]
    pub(crate) fn body_font_items(&self) -> Vec<String> {
        self.inner.body_font_picker.items()
    }

    #[cfg(test)]
    pub(crate) fn body_font_selected_index(&self) -> u32 {
        self.inner.body_font_picker.selected_index()
    }

    #[cfg(test)]
    pub(crate) fn body_font_selected_label(&self) -> Option<String> {
        self.inner.body_font_picker.selected_label()
    }

    #[cfg(test)]
    pub(crate) fn select_body_font_index(&self, idx: u32) {
        self.inner.body_font_picker.select_index(idx);
    }

    #[cfg(test)]
    pub(crate) fn body_font_search_enabled(&self) -> bool {
        self.inner.body_font_picker.is_search_enabled()
    }

    #[cfg(test)]
    pub(crate) fn body_font_fallback_visible(&self) -> bool {
        self.inner.body_font_picker.fallback_visible()
    }

    #[cfg(test)]
    pub(crate) fn body_font_fallback_text(&self) -> String {
        self.inner.body_font_picker.fallback_text()
    }

    #[cfg(test)]
    pub(crate) fn body_font_preview_family(&self) -> Option<String> {
        self.inner.body_font_picker.preview_family()
    }

    #[cfg(test)]
    pub(crate) fn code_font_items(&self) -> Vec<String> {
        self.inner.code_font_picker.items()
    }

    #[cfg(test)]
    pub(crate) fn code_font_selected_index(&self) -> u32 {
        self.inner.code_font_picker.selected_index()
    }

    #[cfg(test)]
    pub(crate) fn code_font_selected_label(&self) -> Option<String> {
        self.inner.code_font_picker.selected_label()
    }

    #[cfg(test)]
    pub(crate) fn select_code_font_index(&self, idx: u32) {
        self.inner.code_font_picker.select_index(idx);
    }

    #[cfg(test)]
    pub(crate) fn code_font_search_enabled(&self) -> bool {
        self.inner.code_font_picker.is_search_enabled()
    }

    #[cfg(test)]
    pub(crate) fn code_font_fallback_visible(&self) -> bool {
        self.inner.code_font_picker.fallback_visible()
    }

    #[cfg(test)]
    pub(crate) fn code_font_fallback_text(&self) -> String {
        self.inner.code_font_picker.fallback_text()
    }

    #[cfg(test)]
    pub(crate) fn code_font_preview_family(&self) -> Option<String> {
        self.inner.code_font_picker.preview_family()
    }

    #[cfg(test)]
    pub(crate) fn terminal_font_items(&self) -> Vec<String> {
        self.inner.terminal_font_picker.items()
    }

    #[cfg(test)]
    pub(crate) fn terminal_font_selected_index(&self) -> u32 {
        self.inner.terminal_font_picker.selected_index()
    }

    #[cfg(test)]
    pub(crate) fn terminal_font_selected_label(&self) -> Option<String> {
        self.inner.terminal_font_picker.selected_label()
    }

    #[cfg(test)]
    pub(crate) fn select_terminal_font_index(&self, idx: u32) {
        self.inner.terminal_font_picker.select_index(idx);
    }

    #[cfg(test)]
    pub(crate) fn terminal_font_fallback_visible(&self) -> bool {
        self.inner.terminal_font_picker.fallback_visible()
    }

    #[cfg(test)]
    pub(crate) fn terminal_font_fallback_text(&self) -> String {
        self.inner.terminal_font_picker.fallback_text()
    }

    #[cfg(test)]
    pub(crate) fn terminal_font_preview_family(&self) -> Option<String> {
        self.inner.terminal_font_picker.preview_family()
    }

    #[cfg(test)]
    pub(crate) fn save_config_for_test(&self, force_overwrite: bool) {
        Self::save_config_impl(&self.inner, force_overwrite);
    }

    #[cfg(test)]
    pub(crate) fn save_buttons_sensitive_for_test(&self) -> [bool; 3] {
        [
            self.inner.save_buttons[0].is_sensitive(),
            self.inner.save_buttons[1].is_sensitive(),
            self.inner.save_buttons[2].is_sensitive(),
        ]
    }

    #[cfg(test)]
    pub(crate) fn config_loaded_for_test(&self) -> bool {
        !self.inner.state.borrow().digest.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn add_preset_profile_for_test(&self, preset: ProtocolAgentPreset) {
        Self::add_preset_profile_impl(&self.inner, preset);
    }

    #[cfg(test)]
    pub(crate) fn add_custom_profile_for_test(&self) {
        Self::add_custom_profile_impl(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn add_detected_agent_for_test(&self, id: &str) -> bool {
        let found = self
            .inner
            .state
            .borrow()
            .discovered
            .iter()
            .find(|a| a.id == id || a.binary_name == id)
            .cloned();
        let Some(agent) = found else {
            return false;
        };
        Self::add_detected_agent_impl(&self.inner, &agent);
        true
    }

    #[cfg(test)]
    pub(crate) fn set_selected_as_default_for_test(&self) {
        Self::set_selected_as_default(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn delete_profile_for_test(&self, profile_id: &str) {
        Self::delete_profile_impl(&self.inner, profile_id);
    }

    #[cfg(test)]
    pub(crate) fn select_profile_for_test(&self, idx: usize) {
        Self::sync_selected_profile_from_fields(&self.inner, false);
        Self::load_selected_profile_into_fields(&self.inner, idx);
        Self::render_profiles(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn set_profile_fields_for_test(
        &self,
        name: Option<&str>,
        protocol_idx: u32,
        command: &str,
        args_raw: &str,
    ) {
        if let Some(name) = name {
            self.inner.profile_name_entry.set_text(name);
        }
        Self::set_selected_protocol_index(&self.inner, protocol_idx);
        self.inner.command_entry.set_text(command);
        self.inner.args_entry.set_text(args_raw);
    }

    #[cfg(test)]
    pub(crate) fn set_proxy_for_test(&self, mode_idx: u32, url: &str) {
        self.inner.proxy_mode_combo.set_selected(mode_idx);
        self.inner.proxy_url_entry.set_text(url);
    }

    #[cfg(test)]
    pub(crate) fn set_env_for_test(&self, overrides: &str, unset: &str) {
        self.inner.env_buffer.set_text(overrides);
        self.inner.env_unset_buffer.set_text(unset);
    }

    #[cfg(test)]
    pub(crate) fn set_font_size_for_test(&self, size: f64) {
        self.inner.font_spin.set_value(size);
    }

    #[cfg(test)]
    pub(crate) fn visible_profile_ids_for_test(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .profiles
            .iter()
            .map(|p| p.id().to_string())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn discovered_group_visible_for_test(&self) -> bool {
        self.inner.discovered_group.is_visible()
    }

    #[cfg(test)]
    pub(crate) fn unadded_discovered_ids_for_test(&self) -> Vec<String> {
        let st = self.inner.state.borrow();
        let cli_profiles: Vec<hortus_config::AgentProfile> = st
            .profiles
            .iter()
            .filter_map(EditableProfile::as_cli)
            .cloned()
            .collect();
        st.discovered
            .iter()
            .filter(|a| !is_detected_agent_configured(a, &cli_profiles))
            .map(|a| a.id.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn detail_fields_visibility_for_test(&self) -> (bool, bool, bool) {
        (
            self.inner.detail_group.is_visible(),
            self.inner.proxy_url_entry.is_visible(),
            self.inner.env_expander.is_expanded(),
        )
    }

    #[cfg(test)]
    pub(crate) fn last_probe_for_test(&self) -> Option<Arc<AgentProbeInfo>> {
        self.inner.state.borrow().last_probe.clone()
    }

    #[cfg(test)]
    pub(crate) fn trigger_cli_probe_for_test(&self) {
        Self::probe_agent_async(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn probe_row_visible_for_test(&self) -> bool {
        self.inner.probe_row.is_visible()
    }

    #[cfg(test)]
    pub(crate) fn last_conflict_for_test(&self) -> bool {
        self.inner.state.borrow().last_conflict
    }

    #[cfg(test)]
    pub(crate) fn saved_and_closed_for_test(&self) -> bool {
        self.inner.state.borrow().saved_and_closed
    }

    #[cfg(test)]
    pub(crate) fn save_status_text_for_test(&self) -> String {
        self.inner.save_status.text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn copy_mcp_config_for_test(&self) -> String {
        Self::copy_mcp_config_impl(&self.inner)
    }

    #[cfg(test)]
    pub(crate) fn profile_form_snapshot_for_test(
        &self,
    ) -> (String, u32, String, Vec<String>, u32, String) {
        (
            self.inner.profile_name_entry.text().to_string(),
            Self::selected_protocol_index(&self.inner),
            self.inner.command_entry.text().to_string(),
            parse_arguments(&self.inner.args_entry.text()),
            self.inner.proxy_mode_combo.selected(),
            self.inner.proxy_url_entry.text().to_string(),
        )
    }

    #[cfg(test)]
    pub(crate) fn refresh_discovery_for_test(&self) {
        Self::discover_protocol_agents_async(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn set_probe_timeout_ms_for_test(&self, timeout_ms: u64) {
        self.inner.state.borrow_mut().conn_timeout_ms = timeout_ms;
    }

    #[cfg(test)]
    pub(crate) fn start_connection_test_for_test(&self) {
        Self::start_connection_test_impl(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn cancel_connection_test_for_test(&self) {
        if Self::selected_api_profile(&self.inner).is_some() {
            Self::cancel_api_probe(&self.inner);
        } else {
            Self::cancel_connection_test(&self.inner);
        }
    }

    #[cfg(test)]
    pub(crate) fn api_probe_cancel_triggered_for_test(&self) -> bool {
        self.inner.state.borrow().api_probe_cancel_triggered
    }

    #[cfg(test)]
    pub(crate) fn pending_api_key_deletes_for_test(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .pending_api_key_deletes
            .iter()
            .cloned()
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn apply_probe_outcome_for_test(&self, outcome: ProbeOutcome) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.conn_testing = false;
            st.conn_result = Some(ConnTestFeedback::Success(outcome));
        }
        Self::sync_conn_test_ui(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn conn_test_state_for_test(&self) -> (bool, bool, bool, String, Vec<String>, bool) {
        let st = self.inner.state.borrow();
        let mut caps = Vec::new();
        let mut child = self.inner.conn_caps_box.first_child();
        while let Some(widget) = child {
            if let Ok(lbl) = widget.clone().downcast::<gtk4::Label>() {
                caps.push(lbl.text().to_string());
            }
            child = widget.next_sibling();
        }
        (
            st.conn_testing,
            self.inner.conn_test_btn.is_sensitive(),
            self.inner.conn_result_box.is_visible(),
            self.inner.conn_result_label.text().to_string(),
            caps,
            self.inner.conn_caps_box.is_visible(),
        )
    }

    #[cfg(test)]
    pub(crate) fn add_preset_labels_for_test(&self) -> Vec<String> {
        let mut labels = Vec::new();
        for (_, btn) in &self.inner.add_preset_buttons {
            if let Some(lbl) = btn.child().and_then(|c| c.downcast::<gtk4::Label>().ok()) {
                labels.push(lbl.text().to_string());
            }
        }
        labels
    }

    #[cfg(test)]
    pub(crate) fn popup_add_presets_menu_for_test(&self) {
        self.inner.add_menu_btn.popup();
    }

    #[cfg(test)]
    pub(crate) fn popdown_add_presets_menu_for_test(&self) {
        self.inner.add_menu_btn.popdown();
    }

    #[cfg(test)]
    pub(crate) fn add_menu_btn_for_test(&self) -> &gtk4::MenuButton {
        &self.inner.add_menu_btn
    }

    #[cfg(test)]
    pub(crate) fn add_popover_for_test(&self) -> Option<gtk4::Popover> {
        self.inner.add_menu_btn.popover()
    }

    #[cfg(test)]
    pub(crate) fn strong_count_probe(&self) -> Box<dyn Fn() -> usize> {
        let weak = Rc::downgrade(&self.inner);
        Box::new(move || weak.strong_count())
    }

    #[cfg(test)]
    pub(crate) fn add_custom_api_profile_for_test(&self) {
        Self::add_custom_api_profile_impl(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn add_menu_custom_labels_for_test(&self) -> (String, String) {
        let text_of = |btn: &gtk4::Button| {
            btn.child()
                .and_then(|c| c.downcast::<gtk4::Label>().ok())
                .map(|l| l.text().to_string())
                .unwrap_or_default()
        };
        (
            text_of(&self.inner.add_custom_api_btn),
            text_of(&self.inner.add_custom_cmd_btn),
        )
    }

    #[cfg(test)]
    pub(crate) fn set_protocol_mode_for_test(&self, idx: u32) {
        Self::set_selected_protocol_index(&self.inner, idx);
    }

    #[cfg(test)]
    pub(crate) fn select_api_provider_for_test(&self, idx: u32) {
        self.inner.api_provider_combo.set_selected(idx);
    }

    #[cfg(test)]
    pub(crate) fn api_provider_selected_for_test(&self) -> u32 {
        self.inner.api_provider_combo.selected()
    }

    #[cfg(test)]
    pub(crate) fn set_api_format_for_test(&self, anthropic: bool) {
        if anthropic {
            self.inner.api_format_anthropic_btn.set_active(true);
        } else {
            self.inner.api_format_openai_btn.set_active(true);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_api_base_url_for_test(&self, url: &str) {
        self.inner.api_base_url_entry.set_text(url);
    }

    #[cfg(test)]
    pub(crate) fn set_api_key_for_test(&self, key: &str) {
        self.inner.api_key_entry.set_text(key);
    }

    #[cfg(test)]
    pub(crate) fn click_api_key_clear_for_test(&self) {
        self.inner.api_key_clear_btn.emit_clicked();
    }

    #[cfg(test)]
    pub(crate) fn api_key_status_for_test(&self) -> (String, bool) {
        (
            self.inner.api_key_status_label.text().to_string(),
            self.inner.api_key_clear_btn.is_visible(),
        )
    }

    #[cfg(test)]
    pub(crate) fn set_api_model_for_test(&self, model: &str) {
        self.inner.api_model_entry.set_text(model);
    }

    #[cfg(test)]
    pub(crate) fn set_api_advanced_for_test(
        &self,
        effort_idx: u32,
        temp: &str,
        max_tokens: &str,
        max_steps: &str,
    ) {
        self.inner.api_effort_combo.set_selected(effort_idx);
        self.inner.api_temp_entry.set_text(temp);
        self.inner.api_max_tokens_entry.set_text(max_tokens);
        self.inner.api_max_steps_entry.set_text(max_steps);
    }

    #[cfg(test)]
    pub(crate) fn set_api_advanced_expanded_for_test(&self, expanded: bool) {
        self.inner.api_advanced_expander.set_expanded(expanded);
    }

    #[cfg(test)]
    pub(crate) fn api_advanced_expanded_for_test(&self) -> bool {
        self.inner.api_advanced_expander.is_expanded()
    }

    #[cfg(test)]
    pub(crate) fn api_visibility_for_test(&self) -> (bool, bool, bool, bool, bool) {
        (
            self.inner.api_provider_combo.is_visible(),
            self.inner.api_base_url_entry.is_visible(),
            self.inner.api_model_entry.is_visible(),
            self.inner.command_entry.is_visible(),
            self.inner.env_expander.is_visible(),
        )
    }

    #[cfg(test)]
    pub(crate) fn start_api_models_fetch_for_test(&self) {
        Self::start_api_models_fetch_impl(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn cancel_api_models_fetch_for_test(&self) {
        self.inner.api_models_cancel_btn.emit_clicked();
    }

    #[cfg(test)]
    pub(crate) fn click_loaded_models_btn_for_test(&self) {
        self.inner.api_loaded_models_btn.emit_clicked();
    }

    #[cfg(test)]
    pub(crate) fn api_models_state_for_test(&self) -> (bool, bool, String, bool, String, bool) {
        let st = self.inner.state.borrow();
        (
            st.api_models_loading,
            self.inner.api_loaded_models_btn.is_visible(),
            self.inner
                .api_loaded_models_btn
                .label()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            self.inner.api_model_hint_label.is_visible(),
            self.inner.api_model_hint_label.text().to_string(),
            self.inner.api_models_popover.is_visible(),
        )
    }

    #[cfg(test)]
    pub(crate) fn api_probe_state_for_test(&self) -> (bool, bool, String, Vec<String>, bool) {
        let st = self.inner.state.borrow();
        let mut caps = Vec::new();
        let mut child = self.inner.conn_caps_box.first_child();
        while let Some(widget) = child {
            if let Ok(lbl) = widget.clone().downcast::<gtk4::Label>() {
                caps.push(lbl.text().to_string());
            }
            child = widget.next_sibling();
        }
        (
            st.api_probe_testing,
            self.inner.conn_result_box.is_visible(),
            self.inner.conn_result_label.text().to_string(),
            caps,
            self.inner.conn_caps_box.is_visible(),
        )
    }

    #[cfg(test)]
    pub(crate) fn api_profile_snapshot_for_test(&self) -> Option<hortus_config::ApiAgentProfile> {
        Self::selected_api_profile(&self.inner).map(|(_, api)| api)
    }

    #[cfg(test)]
    pub(crate) fn agent_save_status_text_for_test(&self) -> String {
        self.inner.agent_save_status.text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn scroll_agent_page_to_bottom_for_test(&self) {
        fn find_scrolled(widget: &gtk4::Widget) -> Option<gtk4::ScrolledWindow> {
            if let Ok(sw) = widget.clone().downcast::<gtk4::ScrolledWindow>() {
                return Some(sw);
            }
            let mut child = widget.first_child();
            while let Some(c) = child {
                if let Some(found) = find_scrolled(&c) {
                    return Some(found);
                }
                child = c.next_sibling();
            }
            None
        }
        if let Some(sw) = find_scrolled(self.inner.agent_page.upcast_ref()) {
            let adj = sw.vadjustment();
            adj.set_value((adj.upper() - adj.page_size()).max(0.0));
        }
    }

    #[cfg(test)]
    pub(crate) fn clear_agent_focus_for_test(&self) {
        if let Some(root) = self.inner.dialog.root() {
            gtk4::prelude::GtkWindowExt::set_focus(
                &root.downcast::<gtk4::Window>().unwrap(),
                gtk4::Widget::NONE,
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn editor_rows_for_test(
        &self,
    ) -> (adw::ComboRow, adw::EntryRow, adw::EntryRow, adw::ActionRow) {
        self.inner.editor.test_rows()
    }
}

#[cfg(feature = "automation")]
impl SettingsDialog {
    pub fn set_font_size(&self, size: f64) {
        self.inner.font_spin.set_value(size);
    }

    pub fn set_terminal_font(&self, font: &str) {
        self.set_terminal_font_spec(font);
    }

    pub fn set_default_view(&self, editing: bool) {
        self.inner
            .default_view_combo
            .set_selected(if editing { 1 } else { 0 });
    }

    pub fn set_protocol_profiles(
        &self,
        profiles: Vec<AgentProfile>,
        default_profile: Option<String>,
    ) {
        let sel = if profiles.is_empty() {
            None
        } else {
            let def_idx = default_profile
                .as_deref()
                .and_then(|id| profiles.iter().position(|p| p.id == id))
                .unwrap_or(0);
            Some(def_idx)
        };
        {
            let mut st = self.inner.state.borrow_mut();
            st.profiles = profiles.into_iter().map(EditableProfile::Cli).collect();
            st.default_profile = default_profile;
            st.selected_profile = sel;
        }
        SettingsDialog::render_profiles(&self.inner);
        SettingsDialog::render_discovered_agents_current(&self.inner);
        if let Some(idx) = sel {
            SettingsDialog::load_selected_profile_into_fields(&self.inner, idx);
        } else {
            SettingsDialog::clear_detail_fields(&self.inner);
        }
    }

    pub fn copy_mcp_config_now(&self) -> String {
        SettingsDialog::copy_mcp_config_impl(&self.inner)
    }

    pub fn add_discovered_agent(&self, id: &str) -> bool {
        let found = self
            .inner
            .state
            .borrow()
            .discovered
            .iter()
            .find(|a| a.id == id || a.binary_name == id)
            .cloned();
        let Some(agent) = found else {
            return false;
        };
        SettingsDialog::add_detected_agent_impl(&self.inner, &agent);
        true
    }

    pub fn discovered_ids(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .discovered
            .iter()
            .map(|a| a.id.clone())
            .collect()
    }

    pub fn last_probe(&self) -> Option<Arc<AgentProbeInfo>> {
        self.inner.state.borrow().last_probe.clone()
    }

    pub fn save_config_now(&self, force_overwrite: bool) {
        SettingsDialog::save_config_impl(&self.inner, force_overwrite);
    }

    pub fn last_conflict(&self) -> bool {
        self.inner.state.borrow().last_conflict
    }

    pub fn config_path_subtitle(&self) -> String {
        self.inner
            .config_path_row
            .subtitle()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }
}
