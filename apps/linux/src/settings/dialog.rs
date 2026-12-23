// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生设置对话框（`adw::PreferencesDialog`）：外观阅读、终端、单页分组 Agent 设置、MCP 配置复制、
//! 外部修改冲突保护与保存成功自动关闭。

use crate::agent::protocol_bridge::{
    ProcessRuntimeFactory, RuntimeFactory, build_probe_session_config, current_process_proxy_env,
    localize_runtime_error,
};
use crate::core::ColorSchemeChoice;
use crate::i18n::{Key, fmt1, tr};
use crate::platform::body_font::{probe_font_catalog, resolve_body_font};
use crate::platform::monospace::{resolve_code_font, resolve_terminal_font};
use crate::services::AppServices;
use crate::services::config_service::{
    FONT_SIZE_MAX, FONT_SIZE_MIN, editor_config_info, load_editable_config,
};
use crate::services::mcp_helper::mcp_config_json_for_vault;
use crate::settings::agent_profile_form::{
    ProtocolAgentPreset, adapter_from_protocol_index, build_proxy_for_ui,
    finalize_profiles_for_save, format_arguments, format_env_overrides, format_env_unset,
    format_profile_subtitle, is_detected_agent_configured, make_unique_profile_id,
    normalize_protocol_adapter, parse_arguments, parse_env_overrides, parse_env_unset,
    partition_protocol_and_legacy_profiles, protocol_index_from_adapter, proxy_combo_index,
    proxy_url_text, validate_proxy_url,
};
use crate::settings::font_picker::{
    FontOption, FontPickerRows, build_body_font_options, build_monospace_font_options,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{Adapter, ProbeOutcome, RuntimeError, Timeouts};
use hortus_config::{
    AgentProfile, AgentProxyConfig, EditableConfig, EditableConfigInput, ExternalEditorConfig,
    Settings, ViewMode, validate_external_editor_config,
};
use hortus_ffi::{
    AgentProbeInfo, DiscoveredProtocolAgentInfo, EditableConfigInputInfo, ExternalEditorPresetInfo,
    StructuredAgentProfileInfo,
};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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

struct SettingsState {
    services: Arc<AppServices>,
    login_path: Option<String>,
    login_proxy_env: BTreeMap<String, String>,
    runtime_factory: Arc<dyn RuntimeFactory>,
    conn_timeout_ms: u64,
    conn_test_gen: u64,
    conn_testing: bool,
    conn_cancel: Option<Arc<AtomicBool>>,
    conn_result: Option<ConnTestFeedback>,
    digest: String,
    probe_gen: u64,
    presented: bool,
    last_conflict: bool,
    #[cfg(test)]
    saved_and_closed: bool,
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
    profiles: Vec<AgentProfile>,
    preserved_legacy_profiles: Vec<AgentProfile>,
    legacy_default_profile: Option<String>,
    legacy_agent_command: Option<String>,
    legacy_agent_args: Vec<String>,
    default_profile: Option<String>,
    selected_profile: Option<usize>,
    last_probe: Option<Arc<AgentProbeInfo>>,
    conflict_dialog: glib::WeakRef<adw::AlertDialog>,
}

struct SettingsInner {
    dialog: adw::PreferencesDialog,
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
    add_menu_btn: gtk4::MenuButton,
    discovered_group: adw::PreferencesGroup,
    discovered_rows: RefCell<Vec<adw::ActionRow>>,
    detail_group: adw::PreferencesGroup,
    detail_default_badge: gtk4::Label,
    detail_set_default_btn: gtk4::Button,
    profile_name_entry: adw::EntryRow,
    proto_acp_btn: gtk4::ToggleButton,
    proto_codex_btn: gtk4::ToggleButton,
    command_entry: adw::EntryRow,
    probe_row: adw::PreferencesRow,
    probe_icon: gtk4::Image,
    probe_detail: gtk4::Label,
    args_entry: adw::EntryRow,
    proxy_mode_combo: adw::ComboRow,
    proxy_url_entry: adw::EntryRow,
    env_expander: adw::ExpanderRow,
    env_buffer: gtk4::TextBuffer,
    env_unset_buffer: gtk4::TextBuffer,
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
        Self::new_with_runtime_factory(
            services,
            login_path,
            login_proxy_env,
            Arc::new(ProcessRuntimeFactory),
            initial_scheme,
            on_toast,
            on_scheme,
            current_vault_root,
        )
    }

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
        let dialog = adw::PreferencesDialog::builder()
            .title(tr(Key::SettingsTitle))
            .content_width(660)
            .content_height(700)
            .build();

        // 1. 外观与阅读页
        let appearance_page = adw::PreferencesPage::builder()
            .title(tr(Key::SettingsPageGeneral))
            .name(SettingsPage::Appearance.name())
            .icon_name("applications-graphics-symbolic")
            .build();

        let reading_group = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(tr(Key::SettingsGroupReading)))
            .build();

        let font_adj = gtk4::Adjustment::new(15.0, FONT_SIZE_MIN, FONT_SIZE_MAX, 0.5, 1.0, 0.0);
        let font_spin = adw::SpinRow::builder()
            .title(tr(Key::SettingsFontSize))
            .adjustment(&font_adj)
            .digits(1)
            .build();

        let view_items =
            gtk4::StringList::new(&[tr(Key::SettingsViewReading), tr(Key::SettingsViewEditing)]);
        let default_view_combo = adw::ComboRow::builder()
            .title(tr(Key::SettingsDefaultView))
            .model(&view_items)
            .build();

        let scheme_items = gtk4::StringList::new(&[
            tr(Key::ThemeSystem),
            tr(Key::ThemeLight),
            tr(Key::ThemeDark),
        ]);
        let scheme_combo = adw::ComboRow::builder()
            .title(tr(Key::SettingsColorScheme))
            .model(&scheme_items)
            .selected(match initial_scheme {
                ColorSchemeChoice::System => 0,
                ColorSchemeChoice::Light => 1,
                ColorSchemeChoice::Dark => 2,
            })
            .build();

        reading_group.add(&font_spin);
        reading_group.add(&default_view_combo);
        reading_group.add(&scheme_combo);
        appearance_page.add(&reading_group);
        let editor = ExternalEditorRows::new(&appearance_page);

        let fonts_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupFonts))
            .build();
        let body_font_picker = FontPickerRows::new(
            tr(Key::SettingsBodyFont),
            tr(Key::SettingsBodyFontPreviewSample),
        );
        body_font_picker.add_to_group(&fonts_group);
        let code_font_picker = FontPickerRows::new(
            tr(Key::SettingsCodeFont),
            tr(Key::SettingsTerminalFontPreviewSample),
        );
        code_font_picker.add_to_group(&fonts_group);
        appearance_page.add(&fonts_group);

        let config_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupConfig))
            .build();
        let config_path_row = adw::ActionRow::builder()
            .title(tr(Key::SettingsConfigPathTitle))
            .subtitle(tr(Key::SettingsLoading))
            .subtitle_selectable(true)
            .build();
        config_group.add(&config_path_row);
        let save_row_app = Self::build_save_row();
        config_group.add(&save_row_app.0);

        let save_status = gtk4::Label::new(Some(""));
        save_status.add_css_class("caption");
        save_status.add_css_class("dim-label");
        save_status.set_xalign(0.0);
        let status_row = adw::PreferencesRow::new();
        status_row.set_child(Some(&save_status));
        status_row.set_activatable(false);
        config_group.add(&status_row);
        appearance_page.add(&config_group);

        // 2. 终端页
        let terminal_page = adw::PreferencesPage::builder()
            .title(tr(Key::SettingsPageTerminal))
            .name(SettingsPage::Terminal.name())
            .icon_name("utilities-terminal-symbolic")
            .build();

        let term_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupTerminal))
            .build();
        let terminal_font_picker = FontPickerRows::new(
            tr(Key::SettingsTerminalFont),
            tr(Key::SettingsTerminalFontPreviewSample),
        );
        terminal_font_picker.add_to_group(&term_group);

        let save_row_term = Self::build_save_row();
        term_group.add(&save_row_term.0);
        terminal_page.add(&term_group);

        // 3. Agent 单页分组设置页（对齐定稿样张单页分组布局）
        let agent_page = adw::PreferencesPage::builder()
            .title(tr(Key::SettingsPageAgent))
            .name(SettingsPage::Agent.name())
            .icon_name("system-run-symbolic")
            .build();

        // 分组 1：已配置
        let profiles_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupProfiles))
            .build();
        let add_popover = gtk4::Popover::new();
        add_popover.add_css_class("hortus-settings-add-popover");
        add_popover.set_autohide(true);
        add_popover.set_has_arrow(true);
        let add_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let add_presets_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let mut preset_buttons = Vec::new();
        for preset in ProtocolAgentPreset::all() {
            let btn = Self::build_add_menu_item(preset.display_name());
            add_presets_box.append(&btn);
            preset_buttons.push((preset, btn));
        }
        let add_presets_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(320)
            .child(&add_presets_box)
            .build();
        let add_sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
        add_sep.set_margin_top(2);
        add_sep.set_margin_bottom(2);
        let add_custom_btn = Self::build_add_menu_item(tr(Key::SettingsProfileAddCustom));
        add_pop_box.append(&add_presets_scroll);
        add_pop_box.append(&add_sep);
        add_pop_box.append(&add_custom_btn);
        add_popover.set_child(Some(&add_pop_box));

        let add_btn_content = adw::ButtonContent::builder()
            .icon_name("list-add-symbolic")
            .label(tr(Key::SettingsProfileAddBtn))
            .build();
        let add_profile_btn = gtk4::MenuButton::builder()
            .child(&add_btn_content)
            .popover(&add_popover)
            .build();
        add_profile_btn.add_css_class("flat");
        profiles_group.set_header_suffix(Some(&add_profile_btn));
        agent_page.add(&profiles_group);

        // 分组 2：本机已安装（仅显示未添加的官方协议 CLI；为空时自动隐藏）
        let discovered_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupDetectedAgents))
            .visible(false)
            .build();
        let refresh_discover_btn = gtk4::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(tr(Key::SettingsRescanAgentsTooltip))
            .build();
        refresh_discover_btn.add_css_class("flat");
        discovered_group.set_header_suffix(Some(&refresh_discover_btn));
        agent_page.add(&discovered_group);

        // 分组 3：当前选中配置档详情（5 项清晰人话控件 + 折叠环境变量）
        let detail_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsProfileUntitled))
            .visible(false)
            .build();
        let detail_header_suffix = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        detail_header_suffix.set_valign(gtk4::Align::Center);
        let detail_default_badge =
            gtk4::Label::new(Some(tr(Key::SettingsProfileDefaultAgentBadge)));
        detail_default_badge.add_css_class("hortus-settings-default-pill");
        detail_default_badge.set_visible(false);
        let detail_set_default_btn =
            gtk4::Button::with_label(tr(Key::SettingsProfileSetDefaultBtn));
        detail_set_default_btn.add_css_class("flat");
        detail_set_default_btn.set_visible(false);
        detail_header_suffix.append(&detail_default_badge);
        detail_header_suffix.append(&detail_set_default_btn);
        detail_group.set_header_suffix(Some(&detail_header_suffix));

        // 3.1 名称
        let profile_name_entry = adw::EntryRow::builder()
            .title(tr(Key::SettingsProfileNameTitle))
            .build();
        detail_group.add(&profile_name_entry);

        // 3.2 协议（ACP / Codex 双态切换条）
        let proto_row = adw::ActionRow::builder()
            .title(tr(Key::SettingsProfileModeTitle))
            .build();
        let proto_toggle_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        proto_toggle_box.add_css_class("linked");
        proto_toggle_box.add_css_class("hortus-settings-proto-toggle");
        proto_toggle_box.set_valign(gtk4::Align::Center);
        let proto_acp_btn = gtk4::ToggleButton::with_label(tr(Key::SettingsProfileModeAcp));
        proto_acp_btn.set_active(true);
        let proto_codex_btn = gtk4::ToggleButton::with_label(tr(Key::SettingsProfileModeCodex));
        proto_codex_btn.set_group(Some(&proto_acp_btn));
        proto_toggle_box.append(&proto_acp_btn);
        proto_toggle_box.append(&proto_codex_btn);
        proto_row.add_suffix(&proto_toggle_box);
        detail_group.add(&proto_row);

        // 3.3 命令 + 选择… 按钮 + 下方内联可执行路径探测反馈
        let command_entry = adw::EntryRow::builder()
            .title(tr(Key::SettingsAgentCmdTitle))
            .build();
        command_entry.add_css_class("monospace");
        let choose_cmd_btn = gtk4::Button::with_label(tr(Key::SettingsChooseCmdBtn));
        choose_cmd_btn.set_valign(gtk4::Align::Center);
        command_entry.add_suffix(&choose_cmd_btn);
        detail_group.add(&command_entry);

        let probe_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        probe_box.add_css_class("hortus-settings-probe-box");
        let probe_icon = gtk4::Image::from_icon_name("object-select-symbolic");
        probe_icon.set_pixel_size(14);
        probe_icon.set_valign(gtk4::Align::Center);
        let probe_detail = gtk4::Label::new(None);
        probe_detail.add_css_class("caption");
        probe_detail.add_css_class("monospace");
        probe_detail.set_xalign(0.0);
        probe_detail.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        probe_detail.set_hexpand(true);
        probe_box.append(&probe_icon);
        probe_box.append(&probe_detail);
        let probe_row = adw::PreferencesRow::new();
        probe_row.add_css_class("hortus-settings-probe-row");
        probe_row.set_child(Some(&probe_box));
        probe_row.set_activatable(false);
        probe_row.set_visible(false);
        detail_group.add(&probe_row);

        // 3.4 参数（单行等宽输入框）
        let args_entry = adw::EntryRow::builder()
            .title(tr(Key::SettingsAgentArgsTitle))
            .build();
        args_entry.add_css_class("monospace");
        detail_group.add(&args_entry);

        // 3.5 代理 + 条件显示代理地址
        let proxy_items = gtk4::StringList::new(&[
            tr(Key::SettingsProxyFollow),
            tr(Key::SettingsProxyDirect),
            tr(Key::SettingsProxyCustom),
        ]);
        let proxy_mode_combo = adw::ComboRow::builder()
            .title(tr(Key::SettingsProxyModeTitle))
            .model(&proxy_items)
            .selected(0)
            .build();
        detail_group.add(&proxy_mode_combo);

        let proxy_url_entry = adw::EntryRow::builder()
            .title(tr(Key::SettingsProxyUrlTitle))
            .visible(false)
            .build();
        proxy_url_entry.add_css_class("monospace");
        detail_group.add(&proxy_url_entry);

        // 3.6 环境变量（默认折叠）
        let env_expander = adw::ExpanderRow::builder()
            .title(tr(Key::SettingsEnvGroupTitle))
            .expanded(false)
            .build();
        let env_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        env_box.set_margin_top(8);
        env_box.set_margin_bottom(8);
        env_box.set_margin_start(12);
        env_box.set_margin_end(12);
        let env_overrides_label = gtk4::Label::new(Some(tr(Key::SettingsEnvOverridesLabel)));
        env_overrides_label.set_xalign(0.0);
        env_overrides_label.add_css_class("caption");
        env_overrides_label.add_css_class("dim-label");
        let env_buffer = gtk4::TextBuffer::new(None);
        let env_view = gtk4::TextView::builder()
            .buffer(&env_buffer)
            .monospace(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .height_request(64)
            .build();
        let env_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .child(&env_view)
            .min_content_height(64)
            .build();
        let env_frame = gtk4::Frame::new(None);
        env_frame.set_child(Some(&env_scroll));

        let env_unset_label = gtk4::Label::new(Some(tr(Key::SettingsEnvUnsetLabel)));
        env_unset_label.set_xalign(0.0);
        env_unset_label.add_css_class("caption");
        env_unset_label.add_css_class("dim-label");
        let env_unset_buffer = gtk4::TextBuffer::new(None);
        let env_unset_view = gtk4::TextView::builder()
            .buffer(&env_unset_buffer)
            .monospace(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .height_request(52)
            .build();
        let env_unset_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .child(&env_unset_view)
            .min_content_height(52)
            .build();
        let env_unset_frame = gtk4::Frame::new(None);
        env_unset_frame.set_child(Some(&env_unset_scroll));

        env_box.append(&env_overrides_label);
        env_box.append(&env_frame);
        env_box.append(&env_unset_label);
        env_box.append(&env_unset_frame);
        let env_row = adw::PreferencesRow::new();
        env_row.set_child(Some(&env_box));
        env_row.set_activatable(false);
        env_expander.add_row(&env_row);
        detail_group.add(&env_expander);

        // 3.7 显式按需连接测试（绝不随输入或切换自动启动外部进程）
        let conn_container = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        conn_container.add_css_class("hortus-settings-conn-box");
        let conn_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        conn_actions.set_valign(gtk4::Align::Center);
        let conn_test_btn = gtk4::Button::with_label(tr(Key::SettingsTestConnBtn));
        conn_test_btn.set_valign(gtk4::Align::Center);
        conn_test_btn.set_sensitive(false);
        let conn_spinner = gtk4::Spinner::new();
        conn_spinner.set_valign(gtk4::Align::Center);
        conn_spinner.set_visible(false);
        let conn_testing_label = gtk4::Label::new(Some(tr(Key::SettingsTestConnTesting)));
        conn_testing_label.add_css_class("caption");
        conn_testing_label.add_css_class("dim-label");
        conn_testing_label.set_valign(gtk4::Align::Center);
        conn_testing_label.set_visible(false);
        let conn_cancel_btn = gtk4::Button::with_label(tr(Key::Cancel));
        conn_cancel_btn.add_css_class("flat");
        conn_cancel_btn.set_valign(gtk4::Align::Center);
        conn_cancel_btn.set_visible(false);
        conn_actions.append(&conn_test_btn);
        conn_actions.append(&conn_spinner);
        conn_actions.append(&conn_testing_label);
        conn_actions.append(&conn_cancel_btn);

        let conn_result_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        conn_result_box.set_visible(false);
        let conn_result_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let conn_result_icon = gtk4::Image::from_icon_name("object-select-symbolic");
        conn_result_icon.set_pixel_size(14);
        conn_result_icon.set_valign(gtk4::Align::Center);
        let conn_result_label = gtk4::Label::new(None);
        conn_result_label.add_css_class("caption");
        conn_result_label.set_xalign(0.0);
        conn_result_label.set_wrap(true);
        conn_result_label.set_hexpand(true);
        conn_result_header.append(&conn_result_icon);
        conn_result_header.append(&conn_result_label);
        let conn_caps_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        conn_caps_box.set_visible(false);
        conn_result_box.append(&conn_result_header);
        conn_result_box.append(&conn_caps_box);

        conn_container.append(&conn_actions);
        conn_container.append(&conn_result_box);
        let conn_row = adw::PreferencesRow::new();
        conn_row.set_child(Some(&conn_container));
        conn_row.set_activatable(false);
        detail_group.add(&conn_row);
        agent_page.add(&detail_group);

        // 分组 4：MCP 配置一键复制
        let mcp_group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupMcp))
            .build();
        let mcp_row = adw::ActionRow::builder()
            .title(tr(Key::SettingsCopyMcpTitle))
            .subtitle(tr(Key::SettingsCopyMcpSubtitle))
            .build();
        let copy_mcp_btn = gtk4::Button::with_label(tr(Key::SettingsCopyMcpBtn));
        copy_mcp_btn.set_valign(gtk4::Align::Center);
        mcp_row.add_suffix(&copy_mcp_btn);
        mcp_row.set_activatable_widget(Some(&copy_mcp_btn));
        mcp_group.add(&mcp_row);
        agent_page.add(&mcp_group);

        // 保存行与内联错误提示
        let agent_save_group = adw::PreferencesGroup::new();
        let save_row_agent = Self::build_save_row();
        agent_save_group.add(&save_row_agent.0);
        let agent_save_status = gtk4::Label::new(Some(""));
        agent_save_status.add_css_class("caption");
        agent_save_status.add_css_class("hortus-settings-error-label");
        agent_save_status.set_xalign(0.0);
        agent_save_status.set_wrap(true);
        agent_save_status.set_margin_top(6);
        agent_save_status.set_margin_bottom(6);
        agent_save_status.set_margin_start(12);
        agent_save_status.set_margin_end(12);
        let agent_save_status_row = adw::PreferencesRow::new();
        agent_save_status_row.set_child(Some(&agent_save_status));
        agent_save_status_row.set_activatable(false);
        agent_save_status_row.set_visible(false);
        agent_save_group.add(&agent_save_status_row);
        agent_page.add(&agent_save_group);

        dialog.add(&appearance_page);
        dialog.add(&terminal_page);
        dialog.add(&agent_page);

        let inner = Rc::new(SettingsInner {
            dialog,
            appearance_page,
            terminal_page,
            agent_page,
            font_spin,
            default_view_combo,
            scheme_combo,
            body_font_picker,
            code_font_picker,
            config_path_row,
            editor,
            terminal_font_picker,
            profiles_group,
            profile_rows: RefCell::new(Vec::new()),
            #[cfg(test)]
            add_preset_buttons: preset_buttons.clone(),
            #[cfg(test)]
            add_menu_btn: add_profile_btn.clone(),
            discovered_group,
            discovered_rows: RefCell::new(Vec::new()),
            detail_group,
            detail_default_badge,
            detail_set_default_btn,
            profile_name_entry,
            proto_acp_btn,
            proto_codex_btn,
            command_entry,
            probe_row,
            probe_icon,
            probe_detail,
            args_entry,
            proxy_mode_combo,
            proxy_url_entry,
            env_expander,
            env_buffer,
            env_unset_buffer,
            conn_test_btn,
            conn_spinner,
            conn_testing_label,
            conn_cancel_btn,
            conn_result_box,
            conn_result_icon,
            conn_result_label,
            conn_caps_box,
            save_status,
            agent_save_status_row,
            agent_save_status,
            state: RefCell::new(SettingsState {
                services,
                login_path,
                login_proxy_env,
                runtime_factory,
                conn_timeout_ms: DEFAULT_CONN_TEST_TIMEOUT_MS,
                conn_test_gen: 0,
                conn_testing: false,
                conn_cancel: None,
                conn_result: None,
                digest: String::new(),
                probe_gen: 0,
                presented: false,
                last_conflict: false,
                #[cfg(test)]
                saved_and_closed: false,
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
                preserved_legacy_profiles: Vec::new(),
                legacy_default_profile: None,
                legacy_agent_command: None,
                legacy_agent_args: Vec::new(),
                default_profile: None,
                selected_profile: None,
                last_probe: None,
                conflict_dialog: glib::WeakRef::new(),
            }),
        });

        Self::bind_signals(
            &inner,
            &[save_row_app.1, save_row_term.1, save_row_agent.1],
            &copy_mcp_btn,
            &add_popover,
            &preset_buttons,
            &add_custom_btn,
            &choose_cmd_btn,
            &refresh_discover_btn,
        );
        ExternalEditorRows::bind(&inner);
        Self::render_profiles(&inner);
        Self::reload_all(&inner);
        let weak = Rc::downgrade(&inner);
        inner.dialog.connect_closed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.state.borrow_mut().presented = false;
                Self::cancel_connection_test(&this);
            }
        });
        Self { inner }
    }

    fn build_add_menu_item(title: &str) -> gtk4::Button {
        let lbl = gtk4::Label::new(Some(title));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        let btn = gtk4::Button::builder().child(&lbl).build();
        btn.add_css_class("flat");
        btn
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

    #[allow(clippy::too_many_arguments)]
    fn bind_signals(
        inner: &Rc<SettingsInner>,
        save_buttons: &[gtk4::Button],
        copy_mcp_btn: &gtk4::Button,
        add_popover: &gtk4::Popover,
        preset_buttons: &[(ProtocolAgentPreset, gtk4::Button)],
        add_custom_btn: &gtk4::Button,
        choose_cmd_btn: &gtk4::Button,
        refresh_discover: &gtk4::Button,
    ) {
        for btn in save_buttons {
            let weak = Rc::downgrade(inner);
            btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::save_config_impl(&this, false);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            copy_mcp_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::copy_mcp_config_impl(&this);
                }
            });
        }

        for (preset, btn) in preset_buttons {
            let weak = Rc::downgrade(inner);
            let pop_weak = add_popover.downgrade();
            let preset = *preset;
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(this) = weak.upgrade() {
                    Self::add_preset_profile_impl(&this, preset);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            let pop_weak = add_popover.downgrade();
            add_custom_btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(this) = weak.upgrade() {
                    Self::add_custom_profile_impl(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.detail_set_default_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::set_selected_as_default(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            choose_cmd_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::choose_command_executable(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.scheme_combo.connect_selected_notify(move |combo| {
                let Some(this) = weak.upgrade() else { return };
                if this.state.borrow().suppress_scheme {
                    return;
                }
                let choice = match combo.selected() {
                    1 => ColorSchemeChoice::Light,
                    2 => ColorSchemeChoice::Dark,
                    _ => ColorSchemeChoice::System,
                };
                let cb = this.state.borrow().on_scheme.clone();
                let digests = cb(choice);
                Self::advance_digest_if_matching(
                    &this,
                    digests.as_ref().map(|(b, a)| (b.as_str(), a.as_str())),
                );
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner
                .body_font_picker
                .combo
                .connect_selected_notify(move |combo| {
                    let Some(this) = weak.upgrade() else { return };
                    let next_val = {
                        let st = this.state.borrow();
                        if st.suppress_body_font {
                            return;
                        }
                        match st.body_font_options.get(combo.selected() as usize) {
                            Some(FontOption::SystemDefault) | None => None,
                            Some(FontOption::Installed(fam)) => Some(fam.clone()),
                            Some(FontOption::CustomRetained(raw)) => Some(raw.clone()),
                        }
                    };
                    this.state.borrow_mut().body_font_value = next_val;
                    Self::update_body_font_feedback(&this);
                });
        }

        {
            let weak = Rc::downgrade(inner);
            inner
                .code_font_picker
                .combo
                .connect_selected_notify(move |combo| {
                    let Some(this) = weak.upgrade() else { return };
                    let next_val = {
                        let st = this.state.borrow();
                        if st.suppress_code_font {
                            return;
                        }
                        match st.code_font_options.get(combo.selected() as usize) {
                            Some(FontOption::SystemDefault) | None => None,
                            Some(FontOption::Installed(fam)) => Some(fam.clone()),
                            Some(FontOption::CustomRetained(raw)) => Some(raw.clone()),
                        }
                    };
                    this.state.borrow_mut().code_font_value = next_val;
                    Self::update_code_font_feedback(&this);
                });
        }

        {
            let weak = Rc::downgrade(inner);
            inner
                .terminal_font_picker
                .combo
                .connect_selected_notify(move |combo| {
                    let Some(this) = weak.upgrade() else { return };
                    let next_val = {
                        let st = this.state.borrow();
                        if st.suppress_terminal_font {
                            return;
                        }
                        match st.terminal_font_options.get(combo.selected() as usize) {
                            Some(FontOption::SystemDefault) | None => None,
                            Some(FontOption::Installed(fam)) => Some(fam.clone()),
                            Some(FontOption::CustomRetained(raw)) => Some(raw.clone()),
                        }
                    };
                    this.state.borrow_mut().terminal_font_value = next_val;
                    Self::update_terminal_font_feedback(&this);
                });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.proto_acp_btn.connect_toggled(move |btn| {
                if btn.is_active()
                    && let Some(this) = weak.upgrade()
                {
                    Self::handle_protocol_changed(&this);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.proto_codex_btn.connect_toggled(move |btn| {
                if btn.is_active()
                    && let Some(this) = weak.upgrade()
                {
                    Self::handle_protocol_changed(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.proxy_mode_combo.connect_selected_notify(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::sync_proxy_visibility(&this);
                    if !this.state.borrow().suppress_profile_sync {
                        Self::cancel_connection_test(&this);
                    }
                    Self::sync_selected_profile_from_fields(&this, false);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.proxy_url_entry.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    if !this.state.borrow().suppress_profile_sync {
                        Self::cancel_connection_test(&this);
                    }
                    Self::sync_selected_profile_from_fields(&this, false);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.env_buffer.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    if !this.state.borrow().suppress_profile_sync {
                        Self::cancel_connection_test(&this);
                    }
                    Self::sync_selected_profile_from_fields(&this, false);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.env_unset_buffer.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    if !this.state.borrow().suppress_profile_sync {
                        Self::cancel_connection_test(&this);
                    }
                    Self::sync_selected_profile_from_fields(&this, false);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.profile_name_entry.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::sync_selected_profile_from_fields(&this, true);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.command_entry.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    if !this.state.borrow().suppress_profile_sync {
                        Self::cancel_connection_test(&this);
                    }
                    Self::sync_selected_profile_from_fields(&this, true);
                    Self::render_discovered_agents_current(&this);
                    Self::probe_agent_async(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.args_entry.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    if !this.state.borrow().suppress_profile_sync {
                        Self::cancel_connection_test(&this);
                    }
                    Self::sync_selected_profile_from_fields(&this, false);
                    Self::probe_agent_async(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.conn_test_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::start_connection_test_impl(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            inner.conn_cancel_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::cancel_connection_test(&this);
                }
            });
        }

        {
            let weak = Rc::downgrade(inner);
            refresh_discover.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::discover_protocol_agents_async(&this);
                }
            });
        }
    }

    fn selected_protocol_index(inner: &SettingsInner) -> u32 {
        if inner.proto_codex_btn.is_active() {
            1
        } else {
            0
        }
    }

    fn set_selected_protocol_index(inner: &SettingsInner, idx: u32) {
        if idx == 1 {
            inner.proto_codex_btn.set_active(true);
        } else {
            inner.proto_acp_btn.set_active(true);
        }
    }

    fn choose_command_executable(inner: &Rc<SettingsInner>) {
        let dialog = gtk4::FileDialog::builder()
            .title(tr(Key::SettingsChooseCmdDialogTitle))
            .modal(true)
            .build();
        let parent = inner
            .dialog
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok());
        let weak = Rc::downgrade(inner);
        dialog.open(parent.as_ref(), gio::Cancellable::NONE, move |res| {
            if let Ok(file) = res
                && let Some(path) = file.path()
                && let Some(this) = weak.upgrade()
            {
                this.command_entry.set_text(&path.to_string_lossy());
            }
        });
    }

    fn advance_digest_if_matching(inner: &Rc<SettingsInner>, digests: Option<(&str, &str)>) {
        if let Some((before, after)) = digests {
            let mut st = inner.state.borrow_mut();
            if st.digest == before {
                st.digest = after.to_string();
            }
        }
    }

    fn copy_mcp_config_impl(inner: &Rc<SettingsInner>) -> String {
        let vault_root = (inner.state.borrow().current_vault_root)();
        let json = mcp_config_json_for_vault(vault_root.as_deref());
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&json);
        }
        (inner.state.borrow().on_toast)(tr(Key::ToastCopiedMcpConfig).into());
        json
    }

    fn buffer_text(buffer: &gtk4::TextBuffer) -> String {
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string()
    }

    fn sync_proxy_visibility(inner: &Rc<SettingsInner>) {
        inner
            .proxy_url_entry
            .set_visible(inner.proxy_mode_combo.selected() == 2);
    }

    fn sync_detail_header(inner: &Rc<SettingsInner>) {
        let st = inner.state.borrow();
        let Some(idx) = st.selected_profile else {
            inner.detail_group.set_visible(false);
            return;
        };
        let Some(profile) = st.profiles.get(idx) else {
            inner.detail_group.set_visible(false);
            return;
        };
        inner.detail_group.set_visible(true);
        let display_title = if profile.name.trim().is_empty() {
            tr(Key::SettingsProfileUntitled)
        } else {
            profile.name.as_str()
        };
        inner
            .detail_group
            .set_title(&glib::markup_escape_text(display_title));
        let is_default = st.default_profile.as_deref() == Some(profile.id.as_str());
        inner.detail_default_badge.set_visible(is_default);
        inner.detail_set_default_btn.set_visible(!is_default);
    }

    fn set_selected_as_default(inner: &Rc<SettingsInner>) {
        let changed = {
            let mut st = inner.state.borrow_mut();
            if let Some(idx) = st.selected_profile
                && let Some(profile) = st.profiles.get(idx)
            {
                let id = profile.id.clone();
                if st.default_profile.as_deref() != Some(id.as_str()) {
                    st.default_profile = Some(id);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            Self::render_profiles(inner);
            Self::sync_detail_header(inner);
        }
    }

    fn handle_protocol_changed(inner: &Rc<SettingsInner>) {
        if inner.state.borrow().suppress_profile_sync {
            return;
        }
        Self::cancel_connection_test(inner);
        Self::sync_selected_profile_from_fields(inner, true);
        Self::render_discovered_agents_current(inner);
        Self::probe_agent_async(inner);
    }

    /// 追加新协议配置档并选中（绝不覆盖当前正在编辑的配置档）。
    fn append_and_select_profile(inner: &Rc<SettingsInner>, profile: AgentProfile) {
        Self::cancel_connection_test(inner);
        Self::sync_selected_profile_from_fields(inner, false);
        let idx = {
            let mut st = inner.state.borrow_mut();
            let id = profile.id.clone();
            st.profiles.push(profile);
            if st.default_profile.is_none() {
                st.default_profile = Some(id);
            }
            let idx = st.profiles.len() - 1;
            st.selected_profile = Some(idx);
            idx
        };
        Self::clear_inline_save_error(inner);
        Self::render_profiles(inner);
        Self::render_discovered_agents_current(inner);
        Self::load_selected_profile_into_fields(inner, idx);
    }

    fn add_preset_profile_impl(inner: &Rc<SettingsInner>, preset: ProtocolAgentPreset) {
        let profile = {
            let st = inner.state.borrow();
            let detected = st.discovered.iter().find(|d| {
                d.binary_name == preset.command()
                    && normalize_protocol_adapter(Some(d.adapter.as_str()))
                        == Some(preset.adapter())
            });
            let id = make_unique_profile_id(
                preset.id_base(),
                &st.profiles,
                &st.preserved_legacy_profiles,
            );
            AgentProfile {
                id,
                name: preset.display_name().to_string(),
                command: detected
                    .map(|d| d.executable.clone())
                    .unwrap_or_else(|| preset.command().to_string()),
                args: detected
                    .map(|d| d.suggested_args.clone())
                    .unwrap_or_else(|| preset.args().iter().map(|s| (*s).to_string()).collect()),
                adapter: Some(preset.adapter().to_string()),
                home_mode: Some("native".to_string()),
                ..AgentProfile::default()
            }
        };
        Self::append_and_select_profile(inner, profile);
    }

    fn add_custom_profile_impl(inner: &Rc<SettingsInner>) {
        let profile = {
            let st = inner.state.borrow();
            let id = make_unique_profile_id("custom", &st.profiles, &st.preserved_legacy_profiles);
            AgentProfile {
                id,
                name: tr(Key::SettingsProfileCustomName).to_string(),
                command: String::new(),
                args: Vec::new(),
                adapter: Some("acp".to_string()),
                home_mode: Some("native".to_string()),
                ..AgentProfile::default()
            }
        };
        Self::append_and_select_profile(inner, profile);
    }

    fn add_detected_agent_impl(inner: &Rc<SettingsInner>, agent: &DiscoveredProtocolAgentInfo) {
        let profile = {
            let st = inner.state.borrow();
            let id = make_unique_profile_id(&agent.id, &st.profiles, &st.preserved_legacy_profiles);
            let adapter = normalize_protocol_adapter(Some(agent.adapter.as_str())).unwrap_or("acp");
            AgentProfile {
                id,
                name: agent.display_name.clone(),
                command: agent.executable.clone(),
                args: agent.suggested_args.clone(),
                adapter: Some(adapter.to_string()),
                home_mode: Some("native".to_string()),
                ..AgentProfile::default()
            }
        };
        Self::append_and_select_profile(inner, profile);
    }

    fn sync_selected_profile_from_fields(inner: &Rc<SettingsInner>, refresh_rows: bool) {
        let updated = {
            let mut st = inner.state.borrow_mut();
            if st.suppress_profile_sync {
                return;
            }
            let Some(idx) = st.selected_profile else {
                return;
            };
            let Some(profile) = st.profiles.get_mut(idx) else {
                return;
            };
            let new_name = inner.profile_name_entry.text().to_string();
            let new_cmd = inner.command_entry.text().to_string();
            let new_args = parse_arguments(&inner.args_entry.text());
            let new_adapter =
                Some(adapter_from_protocol_index(Self::selected_protocol_index(inner)).to_string());
            let meta_changed = profile.name != new_name
                || profile.command != new_cmd
                || profile.adapter != new_adapter;
            profile.name = new_name;
            profile.command = new_cmd;
            profile.args = new_args;
            profile.adapter = new_adapter;
            if profile
                .home_mode
                .as_deref()
                .is_none_or(|m| m.trim().is_empty())
            {
                profile.home_mode = Some("native".to_string());
            }
            let proxy_idx = inner.proxy_mode_combo.selected();
            let proxy_url = inner.proxy_url_entry.text().to_string();
            profile.proxy = build_proxy_for_ui(proxy_idx, &proxy_url, profile.proxy.as_ref());
            if let Ok(env) = parse_env_overrides(&Self::buffer_text(&inner.env_buffer)) {
                profile.env = env;
            }
            if let Ok(unset) = parse_env_unset(&Self::buffer_text(&inner.env_unset_buffer)) {
                profile.env_unset = unset;
            }
            meta_changed
        };
        if refresh_rows && updated {
            Self::update_profile_row_labels(inner);
            Self::sync_detail_header(inner);
        }
    }

    fn update_profile_row_labels(inner: &Rc<SettingsInner>) {
        let rows = inner.profile_rows.borrow();
        let st = inner.state.borrow();
        for (idx, profile) in st.profiles.iter().enumerate() {
            if let Some(row) = rows.get(idx) {
                let title = if profile.name.trim().is_empty() {
                    tr(Key::SettingsProfileUntitled)
                } else {
                    profile.name.as_str()
                };
                row.set_title(&glib::markup_escape_text(title));
                row.set_subtitle(&glib::markup_escape_text(&format_profile_subtitle(profile)));
            }
        }
    }

    fn load_selected_profile_into_fields(inner: &Rc<SettingsInner>, idx: usize) {
        Self::cancel_connection_test(inner);
        let profile = {
            let mut st = inner.state.borrow_mut();
            st.selected_profile = Some(idx);
            st.suppress_probe = true;
            st.suppress_profile_sync = true;
            st.profiles.get(idx).cloned()
        };
        if let Some(p) = profile {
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
        }
        Self::sync_proxy_visibility(inner);
        Self::sync_detail_header(inner);
        {
            let mut st = inner.state.borrow_mut();
            st.suppress_profile_sync = false;
            st.suppress_probe = false;
        }
        Self::sync_conn_test_ui(inner);
        Self::probe_agent_async(inner);
    }

    fn clear_detail_fields(inner: &Rc<SettingsInner>) {
        Self::cancel_connection_test(inner);
        {
            let mut st = inner.state.borrow_mut();
            st.suppress_probe = true;
            st.suppress_profile_sync = true;
            st.last_probe = None;
        }
        inner.profile_name_entry.set_text("");
        Self::set_selected_protocol_index(inner, 0);
        inner.command_entry.set_text("");
        inner.args_entry.set_text("");
        inner.proxy_mode_combo.set_selected(0);
        inner.proxy_url_entry.set_text("");
        inner.env_buffer.set_text("");
        inner.env_unset_buffer.set_text("");
        inner.env_expander.set_expanded(false);
        inner.probe_row.set_visible(false);
        Self::sync_proxy_visibility(inner);
        Self::sync_detail_header(inner);
        {
            let mut st = inner.state.borrow_mut();
            st.suppress_profile_sync = false;
            st.suppress_probe = false;
        }
        Self::sync_conn_test_ui(inner);
    }

    fn render_profiles(inner: &Rc<SettingsInner>) {
        {
            let mut rows = inner.profile_rows.borrow_mut();
            for row in rows.drain(..) {
                inner.profiles_group.remove(&row);
            }
        }
        let (profiles, default_id, selected_idx) = {
            let st = inner.state.borrow();
            (
                st.profiles.clone(),
                st.default_profile.clone(),
                st.selected_profile,
            )
        };
        if profiles.is_empty() {
            let row = adw::ActionRow::builder()
                .title(tr(Key::SettingsProfileEmpty))
                .subtitle(tr(Key::SettingsProfileEmptySubtitle))
                .build();
            inner.profiles_group.add(&row);
            inner.profile_rows.borrow_mut().push(row);
            Self::sync_detail_header(inner);
            return;
        }
        for (idx, profile) in profiles.iter().enumerate() {
            let is_default = default_id.as_deref() == Some(profile.id.as_str());
            let is_selected = selected_idx == Some(idx);
            let title = if profile.name.trim().is_empty() {
                tr(Key::SettingsProfileUntitled)
            } else {
                profile.name.as_str()
            };
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(title))
                .subtitle(glib::markup_escape_text(&format_profile_subtitle(profile)))
                .activatable(true)
                .build();
            if is_selected {
                row.add_css_class("hortus-settings-selected-row");
            }

            let dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            dot.add_css_class("hortus-settings-radio-dot");
            if is_selected {
                dot.add_css_class("selected");
            }
            dot.set_valign(gtk4::Align::Center);
            row.add_prefix(&dot);

            {
                let weak = Rc::downgrade(inner);
                row.connect_activated(move |_| {
                    if let Some(this) = weak.upgrade() {
                        Self::sync_selected_profile_from_fields(&this, false);
                        Self::load_selected_profile_into_fields(&this, idx);
                        Self::render_profiles(&this);
                    }
                });
            }

            if is_default {
                let badge = gtk4::Label::new(Some(tr(Key::SettingsProfileDefaultBadge)));
                badge.add_css_class("hortus-settings-default-pill");
                badge.set_valign(gtk4::Align::Center);
                row.add_suffix(&badge);
            }

            let del_btn = gtk4::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text(tr(Key::SettingsProfileDeleteBtn))
                .valign(gtk4::Align::Center)
                .build();
            del_btn.add_css_class("flat");
            {
                let weak = Rc::downgrade(inner);
                let pid = profile.id.clone();
                del_btn.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        Self::delete_profile_impl(&this, &pid);
                    }
                });
            }
            row.add_suffix(&del_btn);
            inner.profiles_group.add(&row);
            inner.profile_rows.borrow_mut().push(row);
        }
        Self::sync_detail_header(inner);
    }

    fn delete_profile_impl(inner: &Rc<SettingsInner>, profile_id: &str) {
        Self::cancel_connection_test(inner);
        Self::sync_selected_profile_from_fields(inner, false);
        let next_sel = {
            let mut st = inner.state.borrow_mut();
            let removed_idx = st.profiles.iter().position(|p| p.id == profile_id);
            st.profiles.retain(|p| p.id != profile_id);
            if st.default_profile.as_deref() == Some(profile_id) {
                st.default_profile = st.profiles.first().map(|p| p.id.clone());
            }
            if st.profiles.is_empty() {
                st.selected_profile = None;
                None
            } else {
                let next_idx = match (st.selected_profile, removed_idx) {
                    (Some(sel), Some(rem)) if sel == rem => {
                        rem.min(st.profiles.len().saturating_sub(1))
                    }
                    (Some(sel), Some(rem)) if sel > rem => sel - 1,
                    (Some(sel), _) => sel.min(st.profiles.len().saturating_sub(1)),
                    (None, _) => 0,
                };
                st.selected_profile = Some(next_idx);
                Some(next_idx)
            }
        };
        Self::render_profiles(inner);
        Self::render_discovered_agents_current(inner);
        if let Some(idx) = next_sel {
            Self::load_selected_profile_into_fields(inner, idx);
        } else {
            Self::clear_detail_fields(inner);
        }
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

    pub fn sync_color_scheme_with_digests(
        &self,
        choice: ColorSchemeChoice,
        digests: Option<(&str, &str)>,
    ) {
        Self::advance_digest_if_matching(&self.inner, digests);
        let target = match choice {
            ColorSchemeChoice::System => 0,
            ColorSchemeChoice::Light => 1,
            ColorSchemeChoice::Dark => 2,
        };
        if self.inner.scheme_combo.selected() == target {
            return;
        }
        self.inner.state.borrow_mut().suppress_scheme = true;
        self.inner.scheme_combo.set_selected(target);
        self.inner.state.borrow_mut().suppress_scheme = false;
    }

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
            .map(|p| p.id.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn discovered_group_visible_for_test(&self) -> bool {
        self.inner.discovered_group.is_visible()
    }

    #[cfg(test)]
    pub(crate) fn unadded_discovered_ids_for_test(&self) -> Vec<String> {
        let st = self.inner.state.borrow();
        st.discovered
            .iter()
            .filter(|a| !is_detected_agent_configured(a, &st.profiles))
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
        Self::cancel_connection_test(&self.inner);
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

    #[cfg(feature = "automation")]
    pub fn close(&self) {
        self.dismiss_conflict_dialog();
        Self::cancel_connection_test(&self.inner);
        if self.inner.state.borrow().presented {
            let _ = self.inner.dialog.close();
        }
    }

    pub fn force_close(&self) {
        self.dismiss_conflict_dialog();
        Self::cancel_connection_test(&self.inner);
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

    /// 后台单次异步扫描：复用同一 `PangoFT2FontMap` 一次完成正文字体、真等宽字体与系统默认家族解析。
    fn load_fonts_async(inner: &Rc<SettingsInner>) {
        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(probe_font_catalog).await.ok();
            let (Some(this), Some(catalog)) = (weak.upgrade(), res) else {
                return;
            };
            {
                let mut st = this.state.borrow_mut();
                st.installed_body_families = catalog.body_families;
                st.installed_mono_families = catalog.mono_families;
                st.system_default_body = catalog.default_body_family;
                st.system_default_mono = Some(catalog.default_mono_family);
                st.fonts_loaded = true;
            }
            Self::rebuild_body_font_combo(&this);
            Self::rebuild_code_font_combo(&this);
            Self::rebuild_terminal_font_combo(&this);
        });
    }

    fn rebuild_body_font_combo(inner: &Rc<SettingsInner>) {
        let (installed, sys_default, current_val) = {
            let st = inner.state.borrow();
            (
                st.installed_body_families.clone(),
                st.system_default_body.clone(),
                st.body_font_value.clone(),
            )
        };
        let (labels, options, selected_idx) =
            build_body_font_options(&installed, sys_default.as_deref(), current_val.as_deref());
        {
            let mut st = inner.state.borrow_mut();
            st.body_font_options = options;
            st.suppress_body_font = true;
        }
        inner.body_font_picker.apply_model(&labels, selected_idx);
        inner.state.borrow_mut().suppress_body_font = false;
        Self::update_body_font_feedback(inner);
    }

    fn rebuild_code_font_combo(inner: &Rc<SettingsInner>) {
        let (installed, sys_default, current_val) = {
            let st = inner.state.borrow();
            (
                st.installed_mono_families.clone(),
                st.system_default_mono.clone(),
                st.code_font_value.clone(),
            )
        };
        let (labels, options, selected_idx) = build_monospace_font_options(
            &installed,
            sys_default.as_deref(),
            current_val.as_deref(),
            resolve_code_font,
        );
        {
            let mut st = inner.state.borrow_mut();
            st.code_font_options = options;
            st.suppress_code_font = true;
        }
        inner.code_font_picker.apply_model(&labels, selected_idx);
        inner.state.borrow_mut().suppress_code_font = false;
        Self::update_code_font_feedback(inner);
    }

    fn rebuild_terminal_font_combo(inner: &Rc<SettingsInner>) {
        let (installed, sys_default, current_val) = {
            let st = inner.state.borrow();
            (
                st.installed_mono_families.clone(),
                st.system_default_mono.clone(),
                st.terminal_font_value.clone(),
            )
        };
        let (labels, options, selected_idx) = build_monospace_font_options(
            &installed,
            sys_default.as_deref(),
            current_val.as_deref(),
            resolve_terminal_font,
        );
        {
            let mut st = inner.state.borrow_mut();
            st.terminal_font_options = options;
            st.suppress_terminal_font = true;
        }
        inner
            .terminal_font_picker
            .apply_model(&labels, selected_idx);
        inner.state.borrow_mut().suppress_terminal_font = false;
        Self::update_terminal_font_feedback(inner);
    }

    fn update_body_font_feedback(inner: &Rc<SettingsInner>) {
        let current_val = inner.state.borrow().body_font_value.clone();
        let resolved = resolve_body_font(current_val.as_deref());
        inner.body_font_picker.apply_body_feedback(&resolved);
    }

    fn update_code_font_feedback(inner: &Rc<SettingsInner>) {
        let current_val = inner.state.borrow().code_font_value.clone();
        let resolved = resolve_code_font(current_val.as_deref());
        inner.code_font_picker.apply_monospace_feedback(&resolved);
    }

    fn update_terminal_font_feedback(inner: &Rc<SettingsInner>) {
        let current_val = inner.state.borrow().terminal_font_value.clone();
        let resolved = resolve_terminal_font(current_val.as_deref());
        inner
            .terminal_font_picker
            .apply_monospace_feedback(&resolved);
    }

    fn reload_config_async(inner: &Rc<SettingsInner>) {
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

    fn cancel_connection_test(inner: &Rc<SettingsInner>) {
        {
            let mut st = inner.state.borrow_mut();
            if let Some(flag) = st.conn_cancel.take() {
                flag.store(true, Ordering::Release);
            }
            st.conn_test_gen = st.conn_test_gen.wrapping_add(1);
            st.conn_testing = false;
            st.conn_result = None;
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

    fn sync_conn_test_ui(inner: &Rc<SettingsInner>) {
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

    fn start_connection_test_impl(inner: &Rc<SettingsInner>) {
        Self::cancel_connection_test(inner);
        Self::sync_selected_profile_from_fields(inner, false);

        let selected_profile = {
            let st = inner.state.borrow();
            st.selected_profile
                .and_then(|idx| st.profiles.get(idx).cloned())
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

    fn discover_protocol_agents_async(inner: &Rc<SettingsInner>) {
        let weak = Rc::downgrade(inner);
        let (core, login_path) = {
            let st = inner.state.borrow();
            (Arc::clone(&st.services.core), st.login_path.clone())
        };
        glib::MainContext::default().spawn_local(async move {
            let agents = gio::spawn_blocking(move || core.discover_protocol_agents(login_path))
                .await
                .unwrap_or_default();
            let Some(this) = weak.upgrade() else { return };
            this.state.borrow_mut().discovered = agents.into_iter().map(Arc::new).collect();
            Self::render_discovered_agents_current(&this);
        });
    }

    fn render_discovered_agents_current(inner: &Rc<SettingsInner>) {
        {
            let mut rows = inner.discovered_rows.borrow_mut();
            for row in rows.drain(..) {
                inner.discovered_group.remove(&row);
            }
        }
        let unadded: Vec<Arc<DiscoveredProtocolAgentInfo>> = {
            let st = inner.state.borrow();
            st.discovered
                .iter()
                .filter(|agent| !is_detected_agent_configured(agent, &st.profiles))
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

    fn probe_agent_async(inner: &Rc<SettingsInner>) {
        let (core, login_path, p_gen, has_selection) = {
            let mut st = inner.state.borrow_mut();
            if st.suppress_probe {
                return;
            }
            st.probe_gen = st.probe_gen.wrapping_add(1);
            (
                Arc::clone(&st.services.core),
                st.login_path.clone(),
                st.probe_gen,
                st.selected_profile.is_some(),
            )
        };
        if !has_selection {
            inner.probe_row.set_visible(false);
            inner.state.borrow_mut().last_probe = None;
            return;
        }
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
            if this.state.borrow().probe_gen != p_gen {
                return;
            }
            let status_arc = Arc::new(AgentProbeInfo {
                available: status.available,
                executable: status.executable,
                error: status.error,
            });
            this.state.borrow_mut().last_probe = Some(Arc::clone(&status_arc));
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

    fn save_config_impl(inner: &Rc<SettingsInner>, force_overwrite: bool) {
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
            st.profiles = profiles;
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

pub(crate) fn external_editor_error_key(error: &str) -> Key {
    match error {
        "external_editor.command_missing" => Key::SettingsEditorMissingCommand,
        "external_editor.command_not_absolute" => Key::SettingsEditorAbsoluteCommand,
        "external_editor.file_placeholder_missing" => Key::SettingsEditorFilePlaceholder,
        "external_editor.not_found" => Key::SettingsEditorUnavailable,
        "external_editor.not_executable" => Key::SettingsEditorNotExecutable,
        _ => Key::SettingsEditorInvalid,
    }
}

struct ExternalEditorRows {
    presets: Vec<ExternalEditorPresetInfo>,
    choice: adw::ComboRow,
    customize: adw::SwitchRow,
    command: adw::EntryRow,
    arguments: adw::EntryRow,
    hint: adw::ActionRow,
    status: adw::ActionRow,
    loading: Cell<bool>,
    probe_generation: Cell<u64>,
}

impl ExternalEditorRows {
    fn new(page: &adw::PreferencesPage) -> Self {
        let group = adw::PreferencesGroup::builder()
            .title(tr(Key::SettingsGroupExternalEditor))
            .build();
        let presets = hortus_ffi::external_editor_presets();
        let mut names = vec![tr(Key::SettingsEditorSystem)];
        names.extend(presets.iter().map(|preset| preset.display_name.as_str()));
        names.push(tr(Key::SettingsProxyCustom));
        let choice = adw::ComboRow::builder()
            .title(tr(Key::SettingsEditor))
            .model(&gtk4::StringList::new(&names))
            .build();
        let customize = adw::SwitchRow::builder()
            .title(tr(Key::SettingsEditorOverride))
            .visible(false)
            .build();
        let command = adw::EntryRow::builder()
            .title(tr(Key::SettingsEditorCommand))
            .visible(false)
            .build();
        let arguments = adw::EntryRow::builder()
            .title(tr(Key::SettingsAgentArgsTitle))
            .visible(false)
            .build();
        command.add_css_class("monospace");
        arguments.add_css_class("monospace");
        let hint = adw::ActionRow::builder()
            .subtitle(tr(Key::SettingsEditorArguments))
            .visible(false)
            .build();
        let status = adw::ActionRow::builder()
            .subtitle(tr(Key::SettingsEditorFallback))
            .subtitle_selectable(true)
            .build();
        group.add(&choice);
        group.add(&customize);
        group.add(&command);
        group.add(&arguments);
        group.add(&hint);
        group.add(&status);
        page.add(&group);
        Self {
            presets,
            choice,
            customize,
            command,
            arguments,
            hint,
            status,
            loading: Cell::new(false),
            probe_generation: Cell::new(0),
        }
    }

    fn preset(&self) -> Option<&ExternalEditorPresetInfo> {
        let index = self.choice.selected().checked_sub(1)?;
        self.presets.get(index as usize)
    }

    fn custom_selected(&self) -> bool {
        self.choice.selected() as usize == self.presets.len() + 1
    }

    fn config(&self) -> ExternalEditorConfig {
        let preset = self.preset().map(|preset| preset.id.clone());
        if self.custom_selected() || (preset.is_some() && self.customize.is_active()) {
            ExternalEditorConfig {
                preset: preset.or_else(|| Some("custom".into())),
                command: Some(self.command.text().into()),
                args: parse_arguments(&self.arguments.text()),
            }
        } else {
            ExternalEditorConfig {
                preset,
                ..ExternalEditorConfig::default()
            }
        }
    }

    fn load(&self, config: &ExternalEditorConfig) {
        self.loading.set(true);
        let preset_index = self.presets.iter().position(|preset| {
            config
                .preset
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(&preset.id))
        });
        let index = if !config.is_configured() {
            0
        } else {
            preset_index.map_or(self.presets.len() + 1, |index| index + 1)
        };
        self.choice.set_selected(index as u32);
        let overrides = self.preset().is_some_and(|preset| {
            config
                .command
                .as_ref()
                .is_some_and(|command| *command != preset.command)
                || (!config.args.is_empty() && config.args != preset.args)
        });
        self.customize.set_active(overrides);
        self.command.set_text(
            config
                .command
                .as_deref()
                .unwrap_or_else(|| self.preset().map_or("", |preset| &preset.command)),
        );
        self.arguments
            .set_text(&format_arguments(if config.args.is_empty() {
                self.preset().map_or(&[], |preset| preset.args.as_slice())
            } else {
                &config.args
            }));
        self.loading.set(false);
        self.update_visibility();
    }

    fn update_visibility(&self) {
        let preset = self.preset().is_some();
        let editable = self.custom_selected() || (preset && self.customize.is_active());
        self.customize.set_visible(preset);
        self.command.set_visible(editable);
        self.arguments.set_visible(editable);
        self.hint.set_visible(editable);
    }

    fn bind(inner: &Rc<SettingsInner>) {
        let weak = Rc::downgrade(inner);
        inner.editor.choice.connect_selected_notify(move |_| {
            let Some(inner) = weak.upgrade() else { return };
            let rows = &inner.editor;
            if rows.loading.get() {
                return;
            }
            rows.loading.set(true);
            rows.customize.set_active(false);
            rows.command
                .set_text(rows.preset().map_or("", |preset| &preset.command));
            rows.arguments.set_text(&format_arguments(
                rows.preset().map_or(&[], |preset| preset.args.as_slice()),
            ));
            rows.loading.set(false);
            rows.update_visibility();
            Self::probe(&inner);
        });
        let weak = Rc::downgrade(inner);
        inner.editor.customize.connect_active_notify(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.editor.update_visibility();
                Self::probe(&inner);
            }
        });
        for row in [&inner.editor.command, &inner.editor.arguments] {
            let weak = Rc::downgrade(inner);
            row.connect_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::probe(&inner);
                }
            });
        }
    }

    fn probe(inner: &Rc<SettingsInner>) {
        let rows = &inner.editor;
        if rows.loading.get() {
            return;
        }
        let generation = rows.probe_generation.get().wrapping_add(1);
        rows.probe_generation.set(generation);
        let config = rows.config();
        if !config.is_configured() {
            rows.status.set_subtitle(tr(Key::SettingsEditorFallback));
            return;
        }
        rows.status.set_subtitle(tr(Key::SettingsLoading));
        let (core, login_path) = {
            let state = inner.state.borrow();
            (Arc::clone(&state.services.core), state.login_path.clone())
        };
        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let status = gio::spawn_blocking(move || {
                core.probe_external_editor(editor_config_info(config), login_path)
            })
            .await
            .ok();
            let Some(inner) = weak.upgrade() else { return };
            if inner.editor.probe_generation.get() != generation {
                return;
            }
            let message = match status {
                Some(status) if status.available => fmt1(
                    Key::SettingsEditorAvailable,
                    status.executable.unwrap_or_default(),
                ),
                Some(status) => tr(external_editor_error_key(
                    status.error.as_deref().unwrap_or_default(),
                ))
                .into(),
                None => tr(Key::SettingsEditorInvalid).into(),
            };
            inner
                .editor
                .status
                .set_subtitle(&glib::markup_escape_text(&message));
        });
    }
}

#[cfg(test)]
impl SettingsDialog {
    pub(crate) fn editor_rows_for_test(
        &self,
    ) -> (adw::ComboRow, adw::EntryRow, adw::EntryRow, adw::ActionRow) {
        let editor = &self.inner.editor;
        (
            editor.choice.clone(),
            editor.command.clone(),
            editor.arguments.clone(),
            editor.status.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::config_service::ConfigService;
    use crate::services::vault_registry::VaultRegistry;
    use crate::services::window_registry::WindowRegistry;
    use hortus_ffi::WorkspaceCore;

    #[test]
    fn settings_dialog_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "settings_dialog_drops_without_reference_cycle",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let services = make_test_services(&tmp);
                let dlg = SettingsDialog::new(
                    services,
                    None,
                    BTreeMap::new(),
                    ColorSchemeChoice::System,
                    Rc::new(|_| {}),
                    Rc::new(|_| None),
                    Rc::new(|| None),
                );
                let weak = Rc::downgrade(&dlg.inner);
                assert_eq!(weak.strong_count(), 1);
                drop(dlg);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    fn make_test_services(tmp: &tempfile::TempDir) -> Arc<AppServices> {
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .unwrap();
        let windows = Arc::new(WindowRegistry::new());
        let config = ConfigService::new(Arc::clone(&core), Arc::clone(&windows));
        Arc::new(AppServices {
            core,
            diagram_engine: hortus_ffi::DiagramEngine::new().unwrap(),
            math_service: Arc::new(crate::render::math::MathRenderService::new()),
            vaults: Arc::new(VaultRegistry::new()),
            windows,
            config,
        })
    }

    fn pump_until(timeout_ms: u64, cond: impl Fn() -> bool) -> bool {
        let ctx = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        while std::time::Instant::now() < deadline {
            while ctx.iteration(false) {}
            if cond() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        while ctx.iteration(false) {}
        cond()
    }

    #[test]
    fn legacy_agent_config_is_hidden_in_ui_and_preserved_losslessly_on_save() {
        crate::platform::style::run_on_gtk_test_thread(
            "legacy_agent_config_is_hidden_in_ui_and_preserved_losslessly_on_save",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let services = make_test_services(&tmp);
                let cfg_path =
                    std::path::PathBuf::from(services.core.editable_config().unwrap().config_path);
                std::fs::write(
                    &cfg_path,
                    "font_size = 15.0\ndefault_view = \"reading\"\n\n[agent]\ncommand = \"/usr/local/bin/claude\"\nargs = [\"--print\", \"{guide}\"]\n",
                )
                .unwrap();

                let dlg = SettingsDialog::new(
                    Arc::clone(&services),
                    None,
                    BTreeMap::new(),
                    ColorSchemeChoice::System,
                    Rc::new(|_| {}),
                    Rc::new(|_| None),
                    Rc::new(|| None),
                );
                assert!(
                    pump_until(2000, || dlg.config_loaded_for_test()),
                    "settings dialog should load legacy 1.4.0 config cleanly"
                );
                // UI 不暴露旧终端 [agent] 配置项
                assert!(dlg.visible_profile_ids_for_test().is_empty());
                assert!(!dlg.detail_fields_visibility_for_test().0);

                // 仅调整外观字号保存，旧 [agent] 单命令原样保留不丢失
                dlg.set_font_size_for_test(17.0);
                dlg.save_config_for_test(false);
                assert!(
                    pump_until(2500, || {
                        services
                            .core
                            .editable_config_full()
                            .is_ok_and(|c| (c.settings.font_size - 17.0).abs() < 0.01)
                    }),
                    "saving font size must succeed"
                );
                let saved = services.core.editable_config_full().unwrap();
                assert!(saved.diagnostics.is_empty(), "{:?}", saved.diagnostics);
                assert_eq!(
                    saved.agent_command.as_deref(),
                    Some("/usr/local/bin/claude")
                );
                assert_eq!(saved.agent_args, vec!["--print", "{guide}"]);
            },
        );
    }

    #[test]
    fn color_scheme_switch_preserves_external_conflict_and_allows_clean_saves() {
        crate::platform::style::run_on_gtk_test_thread(
            "color_scheme_switch_preserves_external_conflict_and_allows_clean_saves",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let services = make_test_services(&tmp);
                let core_scheme = Arc::clone(&services.core);
                let dlg = SettingsDialog::new(
                    Arc::clone(&services),
                    None,
                    BTreeMap::new(),
                    ColorSchemeChoice::System,
                    Rc::new(|_| {}),
                    Rc::new(move |choice| {
                        crate::services::ui_prefs::save_color_scheme_with_digests(
                            &core_scheme,
                            choice,
                        )
                        .ok()
                    }),
                    Rc::new(|| None),
                );
                assert!(
                    pump_until(2000, || !dlg.inner.state.borrow().digest.is_empty()),
                    "settings dialog should load initial config"
                );

                dlg.select_color_scheme(ColorSchemeChoice::Dark);
                dlg.select_color_scheme(ColorSchemeChoice::Light);
                dlg.inner.font_spin.set_value(17.0);
                SettingsDialog::save_config_impl(&dlg.inner, false);
                assert!(
                    pump_until(2500, || {
                        services
                            .core
                            .editable_config()
                            .is_ok_and(|c| (c.font_size - 17.0).abs() < 0.01)
                    }),
                    "clean save after repeated scheme switches should succeed"
                );
                assert!(!dlg.last_conflict_for_test());
                assert_eq!(services.core.color_scheme().unwrap(), "light");

                let cfg_path =
                    std::path::PathBuf::from(services.core.editable_config().unwrap().config_path);
                let raw = std::fs::read_to_string(&cfg_path).unwrap();
                let external_b = raw.replace("font_size = 17", "font_size = 19");
                assert_ne!(raw, external_b);
                std::fs::write(&cfg_path, &external_b).unwrap();

                dlg.select_color_scheme(ColorSchemeChoice::Dark);
                let menu_digests = crate::services::ui_prefs::save_color_scheme_with_digests(
                    &services.core,
                    ColorSchemeChoice::System,
                )
                .ok();
                dlg.sync_color_scheme_with_digests(
                    ColorSchemeChoice::System,
                    menu_digests.as_ref().map(|(b, a)| (b.as_str(), a.as_str())),
                );

                dlg.inner.font_spin.set_value(15.0);
                SettingsDialog::save_config_impl(&dlg.inner, false);
                assert!(
                    pump_until(2500, || dlg.last_conflict_for_test()),
                    "external modification before scheme switch must still trigger conflict"
                );
                let on_disk = services.core.editable_config().unwrap();
                assert!(
                    (on_disk.font_size - 19.0).abs() < 0.01,
                    "external config B must remain intact on disk, got {}",
                    on_disk.font_size
                );
                dlg.force_close();
            },
        );
    }

    #[test]
    fn protocol_agent_profiles_discovery_non_overwrite_proxy_env_and_legacy_roundtrip() {
        crate::platform::style::run_on_gtk_test_thread(
            "protocol_agent_profiles_discovery_non_overwrite_proxy_env_and_legacy_roundtrip",
            || {
                use std::os::unix::fs::PermissionsExt;

                let tmp = tempfile::tempdir().unwrap();
                let bin = tmp.path().join("bin");
                std::fs::create_dir_all(&bin).unwrap();
                let mock_acp = bin.join("agy");
                let mock_omp = bin.join("omp");
                let mock_codex = bin.join("codex");
                for path in [&mock_acp, &mock_omp, &mock_codex] {
                    std::fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
                }

                let services = make_test_services(&tmp);
                let cfg_path = std::path::PathBuf::from(
                    services.core.editable_config_full().unwrap().config_path,
                );
                std::fs::write(
                    &cfg_path,
                    "# L29A-EXTERNAL-COMMENT\nfont_size = 15.0\ndefault_view = \"reading\"\n\n[[agent.profiles]]\nid = \"legacy-term\"\nname = \"Legacy Terminal\"\ncommand = \"/bin/sh\"\nargs = [\"{guide}\"]\n",
                )
                .unwrap();

                let dlg = SettingsDialog::new(
                    Arc::clone(&services),
                    Some(bin.to_string_lossy().into_owned()),
                    BTreeMap::new(),
                    ColorSchemeChoice::System,
                    Rc::new(|_| {}),
                    Rc::new(|_| None),
                    Rc::new(|| None),
                );
                assert!(pump_until(2500, || {
                    dlg.config_loaded_for_test() && dlg.unadded_discovered_ids_for_test().len() == 3
                }));

                // 旧终端配置档不在 UI 暴露；本机已安装自动显示 3 项官方协议 CLI
                assert!(dlg.visible_profile_ids_for_test().is_empty());
                assert!(dlg.discovered_group_visible_for_test());
                assert!(!dlg.detail_fields_visibility_for_test().0);

                // 点击本机已安装添加 agy，再修改其名称后继续添加 omp/codex，绝不覆盖前一项
                assert!(dlg.add_detected_agent_for_test("agy"));
                assert_eq!(dlg.visible_profile_ids_for_test(), vec!["agy"]);
                assert_eq!(dlg.unadded_discovered_ids_for_test().len(), 2);
                let (name, proto_idx, cmd, args, _, _) = dlg.profile_form_snapshot_for_test();
                assert_eq!(name, "Antigravity CLI");
                assert_eq!(proto_idx, 0);
                assert!(cmd.ends_with("/agy"));
                assert_eq!(args, vec!["acp", "--stdio"]);
                assert!(
                    pump_until(2500, || {
                        dlg.last_probe_for_test()
                            .is_some_and(|p| p.available && p.error.is_none())
                    }),
                    "detected ACP profile must probe available"
                );
                dlg.set_profile_fields_for_test(
                    Some("My Antigravity"),
                    0,
                    &cmd,
                    "acp --stdio --label \"my workspace\"",
                );

                // 追加 OMP 与 Codex 后，本机已安装组全部已添加 -> 自动隐藏
                assert!(dlg.add_detected_agent_for_test("omp"));
                dlg.set_proxy_for_test(1, ""); // Direct -> force_direct
                assert!(dlg.add_detected_agent_for_test("codex"));
                assert!(dlg.unadded_discovered_ids_for_test().is_empty());
                assert!(!dlg.discovered_group_visible_for_test());

                // 额外验证预设/自定义追加不覆盖且可删除，以及 MCP 复制输出完整 JSON
                dlg.add_preset_profile_for_test(ProtocolAgentPreset::by_id("codex").unwrap());
                assert_eq!(dlg.visible_profile_ids_for_test().len(), 4);
                let added_preset_id = dlg.visible_profile_ids_for_test().pop().unwrap();
                assert_ne!(added_preset_id, "codex");
                dlg.add_custom_profile_for_test();
                let added_custom_id = dlg.visible_profile_ids_for_test().pop().unwrap();
                assert_eq!(added_custom_id, "custom");
                dlg.delete_profile_for_test(&added_custom_id);
                dlg.delete_profile_for_test(&added_preset_id);
                assert_eq!(dlg.visible_profile_ids_for_test().len(), 3);
                let mcp_json = dlg.copy_mcp_config_for_test();
                assert!(mcp_json.contains("\"mcpServers\"") && mcp_json.contains("\"hortus\""));

                // 确认第一个配置档未被后续添加覆盖
                dlg.select_profile_for_test(0);
                let (kept_name, _, _, kept_args, _, _) = dlg.profile_form_snapshot_for_test();
                assert_eq!(kept_name, "My Antigravity");
                assert_eq!(kept_args, vec!["acp", "--stdio", "--label", "my workspace"]);

                // 切回 Codex 配置自定义代理与环境变量并设为默认
                dlg.select_profile_for_test(2);
                dlg.set_selected_as_default_for_test();
                dlg.set_proxy_for_test(2, "http://127.0.0.1:7890");
                assert_eq!(dlg.detail_fields_visibility_for_test(), (true, true, false));

                // 非法环境变量阻止写盘并保持未关闭
                dlg.set_env_for_test("BROKEN_ENV_LINE", "DROP_ME");
                dlg.save_config_for_test(false);
                assert!(!dlg.save_status_text_for_test().is_empty());
                assert!(!dlg.saved_and_closed_for_test());
                assert_eq!(
                    services
                        .core
                        .editable_config_full()
                        .unwrap()
                        .agent_profiles
                        .len(),
                    1
                );

                // 修正后保存：旧终端档无损保留、3 个协议档完整落盘、默认指向 codex、外部注释保留
                dlg.set_env_for_test("NO_COLOR=1\nCUSTOM_FLAG=yes", "OLD_PROXY\nTEMP_VAR");
                dlg.save_config_for_test(false);
                assert!(
                    pump_until(2500, || {
                        services.config.snapshot().agent_profiles_full.len() == 4
                    }),
                    "protocol profiles and preserved legacy profile must save cleanly"
                );
                assert!(dlg.saved_and_closed_for_test());
                let reloaded = services.core.editable_config_full().unwrap();
                assert!(
                    reloaded.diagnostics.is_empty(),
                    "{:?}",
                    reloaded.diagnostics
                );
                assert_eq!(reloaded.agent_default_profile.as_deref(), Some("codex"));
                assert_eq!(reloaded.agent_profiles[0].id, "legacy-term");
                assert_eq!(reloaded.agent_profiles[0].adapter, None);
                assert_eq!(reloaded.agent_profiles[1].name, "My Antigravity");
                assert_eq!(
                    reloaded.agent_profiles[1].args,
                    vec!["acp", "--stdio", "--label", "my workspace"]
                );
                assert_eq!(
                    reloaded.agent_profiles[2]
                        .proxy
                        .as_ref()
                        .map(|p| p.mode.as_str()),
                    Some("force_direct")
                );
                let codex_saved = &reloaded.agent_profiles[3];
                assert_eq!(codex_saved.adapter.as_deref(), Some("codex"));
                assert_eq!(
                    codex_saved.proxy.as_ref().map(|p| p.mode.as_str()),
                    Some("force_proxy")
                );
                assert_eq!(
                    codex_saved.proxy.as_ref().and_then(|p| p.url.as_deref()),
                    Some("http://127.0.0.1:7890")
                );
                assert_eq!(
                    codex_saved.env.get("NO_COLOR").map(String::as_str),
                    Some("1")
                );
                assert_eq!(codex_saved.env_unset, vec!["OLD_PROXY", "TEMP_VAR"]);

                let raw = std::fs::read_to_string(&cfg_path).unwrap();
                assert!(raw.contains("# L29A-EXTERNAL-COMMENT"));
                dlg.force_close();
            },
        );
    }
}
