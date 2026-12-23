// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置对话框 Agent 单页分组：控件装配、专属信号绑定与配置档表单管理/同步。

use super::{SettingsDialog, SettingsInner, SettingsPage};
use crate::i18n::{Key, tr};
use crate::services::mcp_helper::mcp_config_json_for_vault;
use crate::settings::agent_profile_form::{
    ProtocolAgentPreset, adapter_from_protocol_index, build_proxy_for_ui, format_arguments,
    format_env_overrides, format_env_unset, format_profile_subtitle, make_unique_profile_id,
    normalize_protocol_adapter, parse_arguments, parse_env_overrides, parse_env_unset,
    protocol_index_from_adapter, proxy_combo_index, proxy_url_text,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::AgentProfile;
use hortus_ffi::DiscoveredProtocolAgentInfo;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;

pub(super) struct AgentPageWidgets {
    pub(super) page: adw::PreferencesPage,
    pub(super) profiles_group: adw::PreferencesGroup,
    pub(super) add_popover: gtk4::Popover,
    pub(super) preset_buttons: Vec<(ProtocolAgentPreset, gtk4::Button)>,
    pub(super) add_custom_btn: gtk4::Button,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) add_profile_btn: gtk4::MenuButton,
    pub(super) discovered_group: adw::PreferencesGroup,
    pub(super) refresh_discover_btn: gtk4::Button,
    pub(super) detail_group: adw::PreferencesGroup,
    pub(super) detail_default_badge: gtk4::Label,
    pub(super) detail_set_default_btn: gtk4::Button,
    pub(super) profile_name_entry: adw::EntryRow,
    pub(super) proto_acp_btn: gtk4::ToggleButton,
    pub(super) proto_codex_btn: gtk4::ToggleButton,
    pub(super) command_entry: adw::EntryRow,
    pub(super) choose_cmd_btn: gtk4::Button,
    pub(super) probe_row: adw::PreferencesRow,
    pub(super) probe_icon: gtk4::Image,
    pub(super) probe_detail: gtk4::Label,
    pub(super) args_entry: adw::EntryRow,
    pub(super) proxy_mode_combo: adw::ComboRow,
    pub(super) proxy_url_entry: adw::EntryRow,
    pub(super) env_expander: adw::ExpanderRow,
    pub(super) env_buffer: gtk4::TextBuffer,
    pub(super) env_unset_buffer: gtk4::TextBuffer,
    pub(super) conn_test_btn: gtk4::Button,
    pub(super) conn_spinner: gtk4::Spinner,
    pub(super) conn_testing_label: gtk4::Label,
    pub(super) conn_cancel_btn: gtk4::Button,
    pub(super) conn_result_box: gtk4::Box,
    pub(super) conn_result_icon: gtk4::Image,
    pub(super) conn_result_label: gtk4::Label,
    pub(super) conn_caps_box: gtk4::Box,
    pub(super) copy_mcp_btn: gtk4::Button,
    pub(super) save_btn: gtk4::Button,
    pub(super) agent_save_status_row: adw::PreferencesRow,
    pub(super) agent_save_status: gtk4::Label,
}

fn build_add_menu_item(title: &str) -> gtk4::Button {
    let lbl = gtk4::Label::new(Some(title));
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    let btn = gtk4::Button::builder().child(&lbl).build();
    btn.add_css_class("flat");
    btn
}

pub(super) fn build_agent_page() -> AgentPageWidgets {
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
        let btn = build_add_menu_item(preset.display_name());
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
    let add_custom_btn = build_add_menu_item(tr(Key::SettingsProfileAddCustom));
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
    let detail_default_badge = gtk4::Label::new(Some(tr(Key::SettingsProfileDefaultAgentBadge)));
    detail_default_badge.add_css_class("hortus-settings-default-pill");
    detail_default_badge.set_visible(false);
    let detail_set_default_btn = gtk4::Button::with_label(tr(Key::SettingsProfileSetDefaultBtn));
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
    let save_row_agent = SettingsDialog::build_save_row();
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

    AgentPageWidgets {
        page: agent_page,
        profiles_group,
        add_popover,
        preset_buttons,
        add_custom_btn,
        add_profile_btn,
        discovered_group,
        refresh_discover_btn,
        detail_group,
        detail_default_badge,
        detail_set_default_btn,
        profile_name_entry,
        proto_acp_btn,
        proto_codex_btn,
        command_entry,
        choose_cmd_btn,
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
        copy_mcp_btn,
        save_btn: save_row_agent.1,
        agent_save_status_row,
        agent_save_status,
    }
}

impl SettingsDialog {
    pub(super) fn bind_agent_action_signals(
        inner: &Rc<SettingsInner>,
        copy_mcp_btn: &gtk4::Button,
        add_popover: &gtk4::Popover,
        preset_buttons: &[(ProtocolAgentPreset, gtk4::Button)],
        add_custom_btn: &gtk4::Button,
        choose_cmd_btn: &gtk4::Button,
    ) {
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
    }

    pub(super) fn bind_agent_form_signals(
        inner: &Rc<SettingsInner>,
        refresh_discover: &gtk4::Button,
    ) {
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

    pub(super) fn selected_protocol_index(inner: &SettingsInner) -> u32 {
        if inner.proto_codex_btn.is_active() {
            1
        } else {
            0
        }
    }

    pub(super) fn set_selected_protocol_index(inner: &SettingsInner, idx: u32) {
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

    pub(super) fn copy_mcp_config_impl(inner: &Rc<SettingsInner>) -> String {
        let vault_root = (inner.state.borrow().current_vault_root)();
        let json = mcp_config_json_for_vault(vault_root.as_deref());
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&json);
        }
        (inner.state.borrow().on_toast)(tr(Key::ToastCopiedMcpConfig).into());
        json
    }

    pub(super) fn sync_proxy_visibility(inner: &Rc<SettingsInner>) {
        inner
            .proxy_url_entry
            .set_visible(inner.proxy_mode_combo.selected() == 2);
    }

    pub(super) fn sync_detail_header(inner: &Rc<SettingsInner>) {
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

    pub(super) fn set_selected_as_default(inner: &Rc<SettingsInner>) {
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

    pub(super) fn add_preset_profile_impl(inner: &Rc<SettingsInner>, preset: ProtocolAgentPreset) {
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

    pub(super) fn add_custom_profile_impl(inner: &Rc<SettingsInner>) {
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

    pub(super) fn add_detected_agent_impl(
        inner: &Rc<SettingsInner>,
        agent: &DiscoveredProtocolAgentInfo,
    ) {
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

    pub(super) fn sync_selected_profile_from_fields(inner: &Rc<SettingsInner>, refresh_rows: bool) {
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

    pub(super) fn load_selected_profile_into_fields(inner: &Rc<SettingsInner>, idx: usize) {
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

    pub(super) fn clear_detail_fields(inner: &Rc<SettingsInner>) {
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

    pub(super) fn render_profiles(inner: &Rc<SettingsInner>) {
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

    pub(super) fn delete_profile_impl(inner: &Rc<SettingsInner>, profile_id: &str) {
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
}
