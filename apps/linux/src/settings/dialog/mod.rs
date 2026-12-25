// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生设置对话框（`adw::PreferencesDialog`）：外观阅读、终端、单页分组 Agent 设置、MCP 配置复制、
//! 外部修改冲突保护与保存成功自动关闭。

mod agent_page;
mod agent_probe;
mod api_requests;
mod appearance;
#[cfg(test)]
mod dialog_tests;
mod external_editor;
mod persistence;
#[cfg(any(test, feature = "automation"))]
mod test_hooks;

pub use api_requests::{ApiRuntimeFactory, LiveApiRuntimeFactory};
pub(crate) use external_editor::external_editor_error_key;

use crate::agent::protocol_bridge::{ProcessRuntimeFactory, RuntimeFactory};
use crate::core::ColorSchemeChoice;
use crate::i18n::{Key, tr};
use crate::services::AppServices;
use crate::settings::agent_profile_form::EditableProfile;
#[cfg(test)]
use crate::settings::agent_profile_form::ProtocolAgentPreset;
use crate::settings::font_picker::{FontOption, FontPickerRows};
use api_requests::ApiProbeFeedback;
use external_editor::ExternalEditorRows;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{ProbeOutcome, RuntimeError};
use hortus_config::{AgentProfile, ApiAgentProfile, EditableConfigInput, ExternalEditorConfig};
#[cfg(any(test, feature = "automation"))]
use hortus_ffi::AgentProbeInfo;
use hortus_ffi::{ApiRequestCancellation, DiscoveredProtocolAgentInfo};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const DEFAULT_CONN_TEST_TIMEOUT_MS: u64 = 8_000;

#[derive(Clone, Debug)]
enum ConnTestFeedback {
    Success(ProbeOutcome),
    RuntimeError(RuntimeError),
    ValidationError(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Terminal,
    Agent,
}

impl SettingsPage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Terminal => "terminal",
            Self::Agent => "agent",
        }
    }
}

#[derive(PartialEq)]
struct SavePayloadSignature {
    input: EditableConfigInput,
    cli_profiles: Vec<AgentProfile>,
    api_profiles: Vec<ApiAgentProfile>,
    default_profile: Option<String>,
    editor: ExternalEditorConfig,
    deleted_api_ids: Vec<String>,
    key_drafts: BTreeMap<String, String>,
    key_removals: BTreeSet<String>,
    force_overwrite: bool,
}

struct SettingsState {
    services: Arc<AppServices>,
    login_path: Option<String>,
    login_proxy_env: BTreeMap<String, String>,
    runtime_factory: Arc<dyn RuntimeFactory>,
    api_runtime_factory: Arc<dyn ApiRuntimeFactory>,
    conn_timeout_ms: u64,
    conn_test_gen: u64,
    conn_testing: bool,
    conn_cancel: Option<Arc<AtomicBool>>,
    conn_result: Option<ConnTestFeedback>,
    api_probe_gen: u64,
    api_probe_testing: bool,
    api_probe_cancel: Option<Arc<ApiRequestCancellation>>,
    api_probe_result: Option<ApiProbeFeedback>,
    api_models_gen: u64,
    api_models_loading: bool,
    api_models_cancel: Option<Arc<ApiRequestCancellation>>,
    api_models_list: BTreeMap<String, Vec<String>>,
    api_models_empty: BTreeMap<String, bool>,
    api_models_error: BTreeMap<String, String>,
    api_models_popover_items: Vec<String>,
    api_popup_source: Option<glib::SourceId>,
    api_key_drafts: BTreeMap<String, String>,
    api_key_removals: BTreeSet<String>,
    pending_api_key_deletes: BTreeSet<String>,
    api_key_status_gen: u64,
    api_key_stored_cache: BTreeMap<String, Result<bool, ()>>,
    suppress_api_provider: bool,
    digest: String,
    saving: bool,
    in_flight_save_signature: Option<SavePayloadSignature>,
    pending_save_force_overwrite: Option<bool>,
    pending_digest_transitions: Vec<(String, String)>,
    reload_gen: u64,
    discover_gen: u64,
    probe_gen: u64,
    presented: bool,
    last_conflict: bool,
    #[cfg(test)]
    saved_and_closed: bool,
    #[cfg(test)]
    api_probe_cancel_triggered: bool,
    on_toast: Rc<dyn Fn(String)>,
    on_scheme: Rc<dyn Fn(ColorSchemeChoice) -> Option<(String, String)>>,
    current_vault_root: Rc<dyn Fn() -> Option<String>>,
    suppress_probe: bool,
    suppress_scheme: bool,
    suppress_profile_sync: bool,
    suppress_body_font: bool,
    suppress_code_font: bool,
    suppress_terminal_font: bool,
    fonts_loaded: bool,
    installed_body_families: Vec<String>,
    installed_mono_families: Vec<String>,
    system_default_body: Option<String>,
    system_default_mono: Option<String>,
    body_font_value: Option<String>,
    code_font_value: Option<String>,
    terminal_font_value: Option<String>,
    body_font_options: Vec<FontOption>,
    code_font_options: Vec<FontOption>,
    terminal_font_options: Vec<FontOption>,
    discovered: Vec<Arc<DiscoveredProtocolAgentInfo>>,
    profiles: Vec<EditableProfile>,
    initial_api_profile_ids: BTreeSet<String>,
    preserved_legacy_profiles: Vec<AgentProfile>,
    legacy_default_profile: Option<String>,
    legacy_agent_command: Option<String>,
    legacy_agent_args: Vec<String>,
    default_profile: Option<String>,
    selected_profile: Option<usize>,
    #[cfg(any(test, feature = "automation"))]
    last_probe: Option<Arc<AgentProbeInfo>>,
    conflict_dialog: glib::WeakRef<adw::AlertDialog>,
}

struct SettingsInner {
    dialog: adw::PreferencesDialog,
    save_buttons: [gtk4::Button; 3],
    appearance_page: adw::PreferencesPage,
    terminal_page: adw::PreferencesPage,
    agent_page: adw::PreferencesPage,
    font_spin: adw::SpinRow,
    default_view_combo: adw::ComboRow,
    scheme_combo: adw::ComboRow,
    body_font_picker: FontPickerRows,
    code_font_picker: FontPickerRows,
    config_path_row: adw::ActionRow,
    editor: ExternalEditorRows,
    terminal_font_picker: FontPickerRows,
    profiles_group: adw::PreferencesGroup,
    profile_rows: RefCell<Vec<adw::ActionRow>>,
    #[cfg(test)]
    add_preset_buttons: Vec<(ProtocolAgentPreset, gtk4::Button)>,
    #[cfg(test)]
    add_custom_api_btn: gtk4::Button,
    #[cfg(test)]
    add_custom_cmd_btn: gtk4::Button,
    #[cfg(test)]
    add_menu_btn: gtk4::MenuButton,
    discovered_group: adw::PreferencesGroup,
    discovered_rows: RefCell<Vec<adw::ActionRow>>,
    detail_group: adw::PreferencesGroup,
    detail_default_badge: gtk4::Label,
    detail_set_default_btn: gtk4::Button,
    profile_name_entry: adw::EntryRow,
    proto_acp_btn: gtk4::ToggleButton,
    proto_codex_btn: gtk4::ToggleButton,
    proto_api_btn: gtk4::ToggleButton,
    command_entry: adw::EntryRow,
    probe_row: adw::PreferencesRow,
    probe_icon: gtk4::Image,
    probe_detail: gtk4::Label,
    args_entry: adw::EntryRow,
    api_provider_combo: adw::ComboRow,
    api_format_row: adw::ActionRow,
    api_format_openai_btn: gtk4::ToggleButton,
    api_format_anthropic_btn: gtk4::ToggleButton,
    api_base_url_entry: adw::EntryRow,
    api_key_entry: adw::PasswordEntryRow,
    api_key_status_row: adw::PreferencesRow,
    api_key_status_label: gtk4::Label,
    api_key_clear_btn: gtk4::Button,
    api_model_entry: adw::EntryRow,
    api_model_suffix: gtk4::Box,
    api_fetch_models_btn: gtk4::Button,
    api_models_spinner: gtk4::Spinner,
    api_models_cancel_btn: gtk4::Button,
    api_models_popover: gtk4::Popover,
    api_models_search: gtk4::SearchEntry,
    api_models_list_box: gtk4::Box,
    api_model_status_row: adw::PreferencesRow,
    api_loaded_models_btn: gtk4::Button,
    api_model_hint_label: gtk4::Label,
    proxy_mode_combo: adw::ComboRow,
    proxy_url_entry: adw::EntryRow,
    env_expander: adw::ExpanderRow,
    env_buffer: gtk4::TextBuffer,
    env_unset_buffer: gtk4::TextBuffer,
    api_advanced_expander: adw::ExpanderRow,
    api_effort_combo: adw::ComboRow,
    api_temp_entry: adw::EntryRow,
    api_max_tokens_entry: adw::EntryRow,
    api_max_steps_entry: adw::EntryRow,
    conn_test_btn: gtk4::Button,
    conn_spinner: gtk4::Spinner,
    conn_testing_label: gtk4::Label,
    conn_cancel_btn: gtk4::Button,
    conn_result_box: gtk4::Box,
    conn_result_icon: gtk4::Image,
    conn_result_label: gtk4::Label,
    conn_caps_box: gtk4::Box,
    save_status: gtk4::Label,
    agent_save_status_row: adw::PreferencesRow,
    agent_save_status: gtk4::Label,
    state: RefCell<SettingsState>,
}

#[derive(Clone)]
pub struct SettingsDialog {
    inner: Rc<SettingsInner>,
}

impl SettingsDialog {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        services: Arc<AppServices>,
        login_path: Option<String>,
        login_proxy_env: BTreeMap<String, String>,
        initial_scheme: ColorSchemeChoice,
        on_toast: Rc<dyn Fn(String)>,
        on_scheme: Rc<dyn Fn(ColorSchemeChoice) -> Option<(String, String)>>,
        current_vault_root: Rc<dyn Fn() -> Option<String>>,
    ) -> Self {
        Self::build_dialog(
            services,
            login_path,
            login_proxy_env,
            Arc::new(ProcessRuntimeFactory),
            Arc::new(LiveApiRuntimeFactory),
            initial_scheme,
            on_toast,
            on_scheme,
            current_vault_root,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_runtime_factory(
        services: Arc<AppServices>,
        login_path: Option<String>,
        login_proxy_env: BTreeMap<String, String>,
        runtime_factory: Arc<dyn RuntimeFactory>,
        initial_scheme: ColorSchemeChoice,
        on_toast: Rc<dyn Fn(String)>,
        on_scheme: Rc<dyn Fn(ColorSchemeChoice) -> Option<(String, String)>>,
        current_vault_root: Rc<dyn Fn() -> Option<String>>,
    ) -> Self {
        Self::build_dialog(
            services,
            login_path,
            login_proxy_env,
            runtime_factory,
            Arc::new(LiveApiRuntimeFactory),
            initial_scheme,
            on_toast,
            on_scheme,
            current_vault_root,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_factories(
        services: Arc<AppServices>,
        login_path: Option<String>,
        login_proxy_env: BTreeMap<String, String>,
        runtime_factory: Arc<dyn RuntimeFactory>,
        api_runtime_factory: Arc<dyn ApiRuntimeFactory>,
        initial_scheme: ColorSchemeChoice,
        on_toast: Rc<dyn Fn(String)>,
        on_scheme: Rc<dyn Fn(ColorSchemeChoice) -> Option<(String, String)>>,
        current_vault_root: Rc<dyn Fn() -> Option<String>>,
    ) -> Self {
        Self::build_dialog(
            services,
            login_path,
            login_proxy_env,
            runtime_factory,
            api_runtime_factory,
            initial_scheme,
            on_toast,
            on_scheme,
            current_vault_root,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_dialog(
        services: Arc<AppServices>,
        login_path: Option<String>,
        login_proxy_env: BTreeMap<String, String>,
        runtime_factory: Arc<dyn RuntimeFactory>,
        api_runtime_factory: Arc<dyn ApiRuntimeFactory>,
        initial_scheme: ColorSchemeChoice,
        on_toast: Rc<dyn Fn(String)>,
        on_scheme: Rc<dyn Fn(ColorSchemeChoice) -> Option<(String, String)>>,
        current_vault_root: Rc<dyn Fn() -> Option<String>>,
    ) -> Self {
        let dialog = adw::PreferencesDialog::builder()
            .title(tr(Key::SettingsTitle))
            .content_width(660)
            .content_height(700)
            .build();

        let app_widgets = appearance::build_appearance_page(initial_scheme);
        let term_widgets = appearance::build_terminal_page();
        let agent_widgets = agent_page::build_agent_page();

        dialog.add(&app_widgets.page);
        dialog.add(&term_widgets.page);
        dialog.add(&agent_widgets.page);

        let save_buttons = [
            app_widgets.save_btn,
            term_widgets.save_btn,
            agent_widgets.save_btn,
        ];
        let copy_mcp_btn = agent_widgets.copy_mcp_btn;
        let add_popover = agent_widgets.add_popover;
        let preset_buttons = agent_widgets.preset_buttons;
        let add_custom_api_btn = agent_widgets.add_custom_api_btn;
        let add_custom_cmd_btn = agent_widgets.add_custom_cmd_btn;
        let choose_cmd_btn = agent_widgets.choose_cmd_btn;
        let refresh_discover_btn = agent_widgets.refresh_discover_btn;

        let inner = Rc::new(SettingsInner {
            dialog,
            save_buttons: save_buttons.clone(),
            appearance_page: app_widgets.page,
            terminal_page: term_widgets.page,
            agent_page: agent_widgets.page,
            font_spin: app_widgets.font_spin,
            default_view_combo: app_widgets.default_view_combo,
            scheme_combo: app_widgets.scheme_combo,
            body_font_picker: app_widgets.body_font_picker,
            code_font_picker: app_widgets.code_font_picker,
            config_path_row: app_widgets.config_path_row,
            editor: app_widgets.editor,
            terminal_font_picker: term_widgets.terminal_font_picker,
            profiles_group: agent_widgets.profiles_group,
            profile_rows: RefCell::new(Vec::new()),
            #[cfg(test)]
            add_preset_buttons: preset_buttons.clone(),
            #[cfg(test)]
            add_custom_api_btn: add_custom_api_btn.clone(),
            #[cfg(test)]
            add_custom_cmd_btn: add_custom_cmd_btn.clone(),
            #[cfg(test)]
            add_menu_btn: agent_widgets.add_profile_btn.clone(),
            discovered_group: agent_widgets.discovered_group,
            discovered_rows: RefCell::new(Vec::new()),
            detail_group: agent_widgets.detail_group,
            detail_default_badge: agent_widgets.detail_default_badge,
            detail_set_default_btn: agent_widgets.detail_set_default_btn,
            profile_name_entry: agent_widgets.profile_name_entry,
            proto_acp_btn: agent_widgets.proto_acp_btn,
            proto_codex_btn: agent_widgets.proto_codex_btn,
            proto_api_btn: agent_widgets.proto_api_btn,
            command_entry: agent_widgets.command_entry,
            probe_row: agent_widgets.probe_row,
            probe_icon: agent_widgets.probe_icon,
            probe_detail: agent_widgets.probe_detail,
            args_entry: agent_widgets.args_entry,
            api_provider_combo: agent_widgets.api_provider_combo,
            api_format_row: agent_widgets.api_format_row,
            api_format_openai_btn: agent_widgets.api_format_openai_btn,
            api_format_anthropic_btn: agent_widgets.api_format_anthropic_btn,
            api_base_url_entry: agent_widgets.api_base_url_entry,
            api_key_entry: agent_widgets.api_key_entry,
            api_key_status_row: agent_widgets.api_key_status_row,
            api_key_status_label: agent_widgets.api_key_status_label,
            api_key_clear_btn: agent_widgets.api_key_clear_btn,
            api_model_entry: agent_widgets.api_model_entry,
            api_model_suffix: agent_widgets.api_model_suffix,
            api_fetch_models_btn: agent_widgets.api_fetch_models_btn,
            api_models_spinner: agent_widgets.api_models_spinner,
            api_models_cancel_btn: agent_widgets.api_models_cancel_btn,
            api_models_popover: agent_widgets.api_models_popover,
            api_models_search: agent_widgets.api_models_search,
            api_models_list_box: agent_widgets.api_models_list_box,
            api_model_status_row: agent_widgets.api_model_status_row,
            api_loaded_models_btn: agent_widgets.api_loaded_models_btn,
            api_model_hint_label: agent_widgets.api_model_hint_label,
            proxy_mode_combo: agent_widgets.proxy_mode_combo,
            proxy_url_entry: agent_widgets.proxy_url_entry,
            env_expander: agent_widgets.env_expander,
            env_buffer: agent_widgets.env_buffer,
            env_unset_buffer: agent_widgets.env_unset_buffer,
            api_advanced_expander: agent_widgets.api_advanced_expander,
            api_effort_combo: agent_widgets.api_effort_combo,
            api_temp_entry: agent_widgets.api_temp_entry,
            api_max_tokens_entry: agent_widgets.api_max_tokens_entry,
            api_max_steps_entry: agent_widgets.api_max_steps_entry,
            conn_test_btn: agent_widgets.conn_test_btn,
            conn_spinner: agent_widgets.conn_spinner,
            conn_testing_label: agent_widgets.conn_testing_label,
            conn_cancel_btn: agent_widgets.conn_cancel_btn,
            conn_result_box: agent_widgets.conn_result_box,
            conn_result_icon: agent_widgets.conn_result_icon,
            conn_result_label: agent_widgets.conn_result_label,
            conn_caps_box: agent_widgets.conn_caps_box,
            save_status: app_widgets.save_status,
            agent_save_status_row: agent_widgets.agent_save_status_row,
            agent_save_status: agent_widgets.agent_save_status,
            state: RefCell::new(SettingsState {
                services,
                login_path,
                login_proxy_env,
                runtime_factory,
                api_runtime_factory,
                conn_timeout_ms: DEFAULT_CONN_TEST_TIMEOUT_MS,
                conn_test_gen: 0,
                conn_testing: false,
                conn_cancel: None,
                conn_result: None,
                api_probe_gen: 0,
                api_probe_testing: false,
                api_probe_cancel: None,
                api_probe_result: None,
                api_models_gen: 0,
                api_models_loading: false,
                api_models_cancel: None,
                api_models_list: BTreeMap::new(),
                api_models_empty: BTreeMap::new(),
                api_models_error: BTreeMap::new(),
                api_models_popover_items: Vec::new(),
                api_popup_source: None,
                api_key_drafts: BTreeMap::new(),
                api_key_removals: BTreeSet::new(),
                pending_api_key_deletes: BTreeSet::new(),
                api_key_status_gen: 0,
                api_key_stored_cache: BTreeMap::new(),
                suppress_api_provider: false,
                digest: String::new(),
                saving: false,
                in_flight_save_signature: None,
                pending_save_force_overwrite: None,
                pending_digest_transitions: Vec::new(),
                reload_gen: 0,
                discover_gen: 0,
                probe_gen: 0,
                presented: false,
                last_conflict: false,
                #[cfg(test)]
                saved_and_closed: false,
                #[cfg(test)]
                api_probe_cancel_triggered: false,
                on_toast,
                on_scheme,
                current_vault_root,
                suppress_probe: false,
                suppress_scheme: false,
                suppress_profile_sync: false,
                suppress_body_font: false,
                suppress_code_font: false,
                suppress_terminal_font: false,
                fonts_loaded: false,
                installed_body_families: Vec::new(),
                installed_mono_families: Vec::new(),
                system_default_body: None,
                system_default_mono: None,
                body_font_value: None,
                code_font_value: None,
                terminal_font_value: None,
                body_font_options: vec![FontOption::SystemDefault],
                code_font_options: vec![FontOption::SystemDefault],
                terminal_font_options: vec![FontOption::SystemDefault],
                discovered: Vec::new(),
                profiles: Vec::new(),
                initial_api_profile_ids: BTreeSet::new(),
                preserved_legacy_profiles: Vec::new(),
                legacy_default_profile: None,
                legacy_agent_command: None,
                legacy_agent_args: Vec::new(),
                default_profile: None,
                selected_profile: None,
                #[cfg(any(test, feature = "automation"))]
                last_probe: None,
                conflict_dialog: glib::WeakRef::new(),
            }),
        });

        Self::bind_save_signals(&inner, &save_buttons);
        Self::bind_agent_action_signals(
            &inner,
            &copy_mcp_btn,
            &add_popover,
            &preset_buttons,
            &add_custom_api_btn,
            &add_custom_cmd_btn,
            &choose_cmd_btn,
        );
        Self::bind_appearance_signals(&inner);
        Self::bind_agent_form_signals(&inner, &refresh_discover_btn);
        ExternalEditorRows::bind(&inner);
        Self::render_profiles(&inner);
        Self::reload_all(&inner);
        let weak = Rc::downgrade(&inner);
        inner.dialog.connect_closed(move |_| {
            if let Some(this) = weak.upgrade() {
                {
                    let mut st = this.state.borrow_mut();
                    st.presented = false;
                    st.api_key_drafts.clear();
                    st.api_key_removals.clear();
                    st.pending_api_key_deletes.clear();
                    st.api_key_stored_cache.clear();
                    st.api_key_status_gen = st.api_key_status_gen.wrapping_add(1);
                    st.pending_save_force_overwrite = None;
                    st.pending_digest_transitions.clear();
                }
                Self::cancel_connection_test(&this);
                Self::cancel_all_api_requests(&this, None);
            }
        });
        Self { inner }
    }

    fn emit_toast(inner: &Rc<SettingsInner>, msg: String) {
        let on_toast = Rc::clone(&inner.state.borrow().on_toast);
        on_toast(msg);
    }

    fn build_save_row() -> (adw::ActionRow, gtk4::Button) {
        let row = adw::ActionRow::builder()
            .title(tr(Key::SettingsSaveRowTitle))
            .build();
        let btn = gtk4::Button::with_label(tr(Key::SettingsSaveBtn));
        btn.add_css_class("suggested-action");
        btn.set_valign(gtk4::Align::Center);
        row.add_suffix(&btn);
        row.set_activatable_widget(Some(&btn));
        (row, btn)
    }

    fn bind_save_signals(inner: &Rc<SettingsInner>, save_buttons: &[gtk4::Button]) {
        for btn in save_buttons {
            let weak = Rc::downgrade(inner);
            btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::save_config_impl(&this, false);
                }
            });
        }
    }

    fn advance_digest_if_matching(inner: &Rc<SettingsInner>, digests: Option<(&str, &str)>) {
        let Some((before, after)) = digests else {
            return;
        };
        let mut st = inner.state.borrow_mut();
        if st.saving {
            st.pending_digest_transitions
                .push((before.to_string(), after.to_string()));
        } else if st.digest == before {
            st.digest = after.to_string();
        }
    }

    fn buffer_text(buffer: &gtk4::TextBuffer) -> String {
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string()
    }

    pub fn present(&self, parent: &impl IsA<gtk4::Widget>, page: Option<SettingsPage>) {
        if let Some(page) = page {
            self.select_page(page);
        }
        self.inner.state.borrow_mut().presented = true;
        self.inner.dialog.present(Some(parent));
    }

    pub fn same_instance(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    pub fn connect_closed(&self, cb: impl Fn(&Self) + 'static) {
        let weak = Rc::downgrade(&self.inner);
        self.inner.dialog.connect_closed(move |_| {
            if let Some(inner) = weak.upgrade() {
                cb(&Self { inner });
            }
        });
    }

    #[cfg(feature = "automation")]
    pub fn close(&self) {
        self.dismiss_conflict_dialog();
        {
            let mut st = self.inner.state.borrow_mut();
            st.api_key_drafts.clear();
            st.api_key_removals.clear();
            st.pending_api_key_deletes.clear();
            st.api_key_stored_cache.clear();
            st.api_key_status_gen = st.api_key_status_gen.wrapping_add(1);
            st.pending_save_force_overwrite = None;
            st.pending_digest_transitions.clear();
        }
        Self::cancel_connection_test(&self.inner);
        Self::cancel_all_api_requests(&self.inner, None);
        if self.inner.state.borrow().presented {
            let _ = self.inner.dialog.close();
        }
    }

    pub fn force_close(&self) {
        self.dismiss_conflict_dialog();
        {
            let mut st = self.inner.state.borrow_mut();
            st.api_key_drafts.clear();
            st.api_key_removals.clear();
            st.pending_api_key_deletes.clear();
            st.api_key_stored_cache.clear();
            st.api_key_status_gen = st.api_key_status_gen.wrapping_add(1);
            st.pending_save_force_overwrite = None;
            st.pending_digest_transitions.clear();
        }
        Self::cancel_connection_test(&self.inner);
        Self::cancel_all_api_requests(&self.inner, None);
        if self.inner.state.borrow().presented {
            self.inner.dialog.force_close();
        }
    }

    fn dismiss_conflict_dialog(&self) {
        let alert = {
            let mut st = self.inner.state.borrow_mut();
            st.last_conflict = false;
            let a = st.conflict_dialog.upgrade();
            st.conflict_dialog.set(None);
            a
        };
        if let Some(alert) = alert {
            alert.force_close();
        }
    }

    pub fn select_page(&self, page: SettingsPage) {
        let target = match page {
            SettingsPage::Appearance => &self.inner.appearance_page,
            SettingsPage::Terminal => &self.inner.terminal_page,
            SettingsPage::Agent => &self.inner.agent_page,
        };
        self.inner.dialog.set_visible_page(target);
    }

    fn reload_all(inner: &Rc<SettingsInner>) {
        Self::load_fonts_async(inner);
        Self::reload_config_async(inner);
        Self::discover_protocol_agents_async(inner);
    }

    fn clear_inline_save_error(inner: &Rc<SettingsInner>) {
        inner.agent_save_status.set_label("");
        inner.agent_save_status_row.set_visible(false);
    }

    fn show_inline_save_error(inner: &Rc<SettingsInner>, msg: &str) {
        inner.save_status.set_label(msg);
        inner.agent_save_status.set_label(msg);
        inner.agent_save_status_row.set_visible(!msg.is_empty());
    }
}

impl Drop for SettingsInner {
    fn drop(&mut self) {
        if let Some(src) = self.state.get_mut().api_popup_source.take() {
            src.remove();
        }
        if let Some(cancel) = self.state.get_mut().api_probe_cancel.take() {
            cancel.cancel();
        }
        if let Some(cancel) = self.state.get_mut().api_models_cancel.take() {
            cancel.cancel();
        }
        if self.api_models_popover.parent().is_some() {
            self.api_models_popover.unparent();
        }
    }
}
