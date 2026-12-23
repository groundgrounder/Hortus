// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::widgets::{
    build_agent_more_menu_item, build_attach_menu_item, build_checkable_popover_item,
    build_empty_state_page, build_frameless_menu_trigger, install_ellipsized_dropdown_factory,
};
use super::{AgentPanel, AgentPanelInner, AgentPanelState, is_unmodified_escape};
use crate::agent::history_popover::{HistoryPopover, HistoryPopoverCallbacks};
use crate::i18n::{Key, tr};
use crate::platform::style::ThemeContext;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::PermissionMode;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

impl AgentPanel {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_vexpand(true);
        root.set_hexpand(true);

        // 单行舒展顶栏（min-height 40px）：左侧配置档选择 + 按需语义状态点，右侧 3 枚标准图标按钮。
        let topbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        topbar.add_css_class("hortus-agent-topbar");

        let profile_combo = gtk4::DropDown::from_strings(&[]);
        profile_combo.add_css_class("flat");
        profile_combo.add_css_class("hortus-agent-profile-combo");
        profile_combo.set_hexpand(false);
        profile_combo.set_valign(gtk4::Align::Center);
        profile_combo.set_tooltip_text(Some(tr(Key::AgentPanelStatusIdle)));
        install_ellipsized_dropdown_factory(&profile_combo, 1, 16);

        let status_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        status_box.set_valign(gtk4::Align::Center);
        status_box.set_halign(gtk4::Align::Fill);
        status_box.set_hexpand(true);
        status_box.set_tooltip_text(Some(tr(Key::AgentPanelStatusIdle)));

        let status_dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        status_dot.add_css_class("hortus-agent-status-dot");
        status_dot.add_css_class("hortus-agent-dot-idle");
        status_dot.set_valign(gtk4::Align::Center);
        status_dot.set_halign(gtk4::Align::Center);
        status_dot.set_visible(false);

        let phase_hint = gtk4::Label::new(None);
        phase_hint.add_css_class("hortus-agent-phase-hint");
        phase_hint.set_single_line_mode(true);
        phase_hint.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        phase_hint.set_width_chars(0);
        phase_hint.set_xalign(0.0);
        phase_hint.set_hexpand(true);
        phase_hint.set_visible(false);

        status_box.append(&status_dot);
        status_box.append(&phase_hint);

        let topbar_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        topbar_actions.add_css_class("hortus-agent-topbar-actions");
        topbar_actions.set_valign(gtk4::Align::Center);

        let new_session_btn = gtk4::Button::builder()
            .icon_name("document-new-symbolic")
            .tooltip_text(tr(Key::AgentPanelNewSessionTooltip))
            .valign(gtk4::Align::Center)
            .build();
        new_session_btn.add_css_class("flat");
        new_session_btn.add_css_class("hortus-agent-topbar-btn");

        let history_popover = HistoryPopover::new();
        let history_btn = gtk4::MenuButton::builder()
            .icon_name("document-open-recent-symbolic")
            .tooltip_text(tr(Key::AgentPanelHistoryTooltip))
            .popover(history_popover.popover())
            .valign(gtk4::Align::Center)
            .build();
        history_btn.add_css_class("flat");
        history_btn.add_css_class("hortus-agent-topbar-btn");

        let more_popover = gtk4::Popover::new();
        more_popover.add_css_class("hortus-agent-more-popover");
        more_popover.set_autohide(true);
        more_popover.set_has_arrow(true);

        let more_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let menu_changes_btn = build_agent_more_menu_item(
            "document-edit-symbolic",
            tr(Key::AgentPanelOpenChangesTooltip),
        );
        let menu_settings_btn =
            build_agent_more_menu_item("system-run-symbolic", tr(Key::AgentPanelAgentSettingsMenu));
        more_menu_box.append(&menu_changes_btn);
        more_menu_box.append(&menu_settings_btn);
        more_popover.set_child(Some(&more_menu_box));

        let more_btn = gtk4::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(tr(Key::AgentPanelMoreActionsTooltip))
            .popover(&more_popover)
            .valign(gtk4::Align::Center)
            .build();
        more_btn.add_css_class("flat");
        more_btn.add_css_class("hortus-agent-topbar-btn");

        topbar_actions.append(&new_session_btn);
        topbar_actions.append(&history_btn);
        topbar_actions.append(&more_btn);

        topbar.append(&profile_combo);
        topbar.append(&status_box);
        topbar.append(&topbar_actions);

        root.append(&topbar);

        // 内容区 Stack：未打开文件夹 / 无结构化配置档 / 正常对话
        let stack = gtk4::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vexpand(true);
        stack.set_hexpand(true);

        let no_vault_page = build_empty_state_page(
            "folder-symbolic",
            tr(Key::AgentPanelNoFolderTitle),
            tr(Key::AgentPanelNoFolderHint),
            None,
        );

        let no_profile_actions = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        no_profile_actions.set_halign(gtk4::Align::Center);
        let open_settings_btn = gtk4::Button::with_label(tr(Key::AgentPanelOpenSettingsBtn));
        open_settings_btn.add_css_class("suggested-action");
        no_profile_actions.append(&open_settings_btn);
        let no_profile_page = build_empty_state_page(
            "system-run-symbolic",
            tr(Key::AgentPanelNoProfileTitle),
            tr(Key::AgentPanelNoProfileHint),
            Some(&no_profile_actions),
        );

        // 对话页
        let chat_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        chat_page.set_vexpand(true);
        chat_page.set_hexpand(true);

        let error_revealer = gtk4::Revealer::new();
        error_revealer.set_reveal_child(false);
        let error_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        error_box.add_css_class("hortus-agent-error-banner");
        let error_label = gtk4::Label::new(None);
        error_label.set_xalign(0.0);
        error_label.set_hexpand(true);
        error_label.set_wrap(true);
        error_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        let retry_err_btn = gtk4::Button::builder()
            .label(tr(Key::AgentRetryConnectionBtn))
            .valign(gtk4::Align::Center)
            .visible(false)
            .build();
        retry_err_btn.add_css_class("hortus-agent-retry-btn");
        let dismiss_err_btn = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(Key::AgentDismissTooltip))
            .valign(gtk4::Align::Center)
            .build();
        dismiss_err_btn.add_css_class("flat");
        error_box.append(&error_label);
        error_box.append(&retry_err_btn);
        let start_new_btn = gtk4::Button::with_label(tr(Key::AgentPanelNewSessionTooltip));
        start_new_btn.set_visible(false);
        error_box.append(&start_new_btn);
        let truncated_banner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let hint = gtk4::Label::new(Some(tr(Key::AgentTranscriptTruncated)));
        hint.set_wrap(true);
        hint.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        hint.set_hexpand(true);
        hint.add_css_class("caption");
        let dismiss = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(Key::AgentDismissTooltip))
            .build();
        dismiss.add_css_class("flat");
        truncated_banner.append(&hint);
        truncated_banner.append(&dismiss);
        truncated_banner.set_visible(false);
        let weak_banner = truncated_banner.downgrade();
        dismiss.connect_clicked(move |_| {
            if let Some(b) = weak_banner.upgrade() {
                b.set_visible(false);
            }
        });
        error_box.append(&dismiss_err_btn);
        error_revealer.set_child(Some(&error_box));

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .build();
        let messages_box = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        messages_box.set_margin_top(12);
        messages_box.set_margin_bottom(16);
        messages_box.set_margin_start(14);
        messages_box.set_margin_end(14);
        messages_box.set_vexpand(true);
        messages_box.set_valign(gtk4::Align::Fill);

        let welcome_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        welcome_box.add_css_class("hortus-agent-welcome");
        welcome_box.set_vexpand(true);
        welcome_box.set_valign(gtk4::Align::Center);
        welcome_box.set_halign(gtk4::Align::Center);

        let welcome_icon = gtk4::Image::from_icon_name("system-run-symbolic");
        welcome_icon.set_pixel_size(28);
        welcome_icon.set_opacity(0.34);

        let welcome_label = gtk4::Label::new(Some(tr(Key::AgentPanelWelcomeHint)));
        welcome_label.add_css_class("dim-label");
        welcome_label.set_wrap(true);
        welcome_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        welcome_label.set_justify(gtk4::Justification::Center);
        welcome_label.set_max_width_chars(28);
        welcome_label.set_halign(gtk4::Align::Center);

        welcome_box.append(&welcome_icon);
        welcome_box.append(&welcome_label);
        messages_box.append(&welcome_box);
        scroll.set_child(Some(&messages_box));

        // 零布局侵入宽度探测层：监听右侧栏缩放（180px–480px）并防抖触发已渲染富消息重排。
        let scroll_overlay = gtk4::Overlay::new();
        scroll_overlay.set_vexpand(true);
        scroll_overlay.set_hexpand(true);
        scroll_overlay.set_child(Some(&scroll));
        let width_probe = gtk4::DrawingArea::new();
        width_probe.set_can_target(false);
        width_probe.set_focusable(false);
        width_probe.set_hexpand(true);
        width_probe.set_vexpand(true);
        scroll_overlay.add_overlay(&width_probe);
        scroll_overlay.set_measure_overlay(&width_probe, false);

        // 底部统一圆角输入卡片：按需上下文芯片行 + 透明多行输入区（带叠加占位提示）+ 内置紧凑底行
        let composer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        composer.add_css_class("hortus-agent-composer");

        let composer_card = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        composer_card.add_css_class("hortus-agent-composer-card");
        composer_card.set_hexpand(true);

        let context_chips_flow = gtk4::FlowBox::new();
        context_chips_flow.add_css_class("hortus-agent-context-chips-flow");
        context_chips_flow.set_selection_mode(gtk4::SelectionMode::None);
        context_chips_flow.set_activate_on_single_click(false);
        context_chips_flow.set_homogeneous(false);
        context_chips_flow.set_min_children_per_line(1);
        context_chips_flow.set_max_children_per_line(6);
        context_chips_flow.set_column_spacing(4);
        context_chips_flow.set_row_spacing(4);
        context_chips_flow.set_halign(gtk4::Align::Start);
        context_chips_flow.set_hexpand(true);
        context_chips_flow.set_visible(false);

        let input_view = gtk4::TextView::new();
        input_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        input_view.set_accepts_tab(false);
        input_view.add_css_class("hortus-agent-input-view");
        // 用户级 gtk.css（优先级 800）的 `.view` 底色会压过应用 CSS；改用 libadwaita 内置的
        // `.inline` 透明文本类，避免输入区出现实心深色底框。
        input_view.remove_css_class("view");
        input_view.add_css_class("inline");
        let input_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(30)
            .max_content_height(140)
            .propagate_natural_height(true)
            .child(&input_view)
            .build();
        input_scroll.add_css_class("hortus-agent-input-scroll");

        let placeholder_label = gtk4::Label::new(Some(tr(Key::AgentPanelInputPlaceholder)));
        placeholder_label.add_css_class("hortus-agent-input-placeholder");
        placeholder_label.set_can_target(false);
        placeholder_label.set_focusable(false);
        placeholder_label.set_halign(gtk4::Align::Start);
        placeholder_label.set_valign(gtk4::Align::Start);
        placeholder_label.set_xalign(0.0);
        placeholder_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let input_overlay = gtk4::Overlay::new();
        input_overlay.set_hexpand(true);
        input_overlay.set_child(Some(&input_scroll));
        input_overlay.add_overlay(&placeholder_label);
        input_overlay.set_measure_overlay(&placeholder_label, false);

        let controls_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        controls_row.add_css_class("hortus-agent-composer-controls");
        controls_row.set_hexpand(true);

        // 左下方无框紧贴文字控件（hug-content）：模型触发器 + 引擎原名思考强度触发器 + 窄栏合并触发器（<= 250px）。
        let leading_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        leading_controls.add_css_class("hortus-agent-composer-leading");
        leading_controls.set_hexpand(true);
        leading_controls.set_halign(gtk4::Align::Fill);
        leading_controls.set_valign(gtk4::Align::Center);

        let model_trigger = build_frameless_menu_trigger(
            tr(Key::AgentControlModelLabel),
            tr(Key::AgentControlSwitchModelTooltip),
            "hortus-agent-mt-model",
            24,
            true,
        );
        let model_btn = model_trigger.button;
        let model_label = model_trigger.label;
        let model_popover = model_trigger.popover;
        let model_search_entry = model_trigger
            .search_entry
            .expect("model trigger is searchable");
        let model_scroll = model_trigger.scroll;
        let model_menu_box = model_trigger.menu_box;
        let model_refresh_sep = model_trigger
            .refresh_sep
            .expect("model trigger has refresh separator");
        let model_refresh_btn = model_trigger
            .refresh_btn
            .expect("model trigger has refresh button");

        let thought_trigger = build_frameless_menu_trigger(
            "",
            tr(Key::AgentControlSwitchThoughtTooltip),
            "hortus-agent-mt-thought",
            14,
            false,
        );
        let thought_btn = thought_trigger.button;
        let thought_label = thought_trigger.label;
        let thought_popover = thought_trigger.popover;
        let thought_scroll = thought_trigger.scroll;
        let thought_menu_box = thought_trigger.menu_box;
        thought_btn.set_visible(false);

        let combined_trigger = build_frameless_menu_trigger(
            tr(Key::AgentControlModelLabel),
            tr(Key::AgentControlCombinedTooltip),
            "hortus-agent-mt-combined",
            18,
            true,
        );
        let combined_mt_btn = combined_trigger.button;
        let combined_mt_label = combined_trigger.label;
        let combined_mt_popover = combined_trigger.popover;
        let combined_mt_search_entry = combined_trigger
            .search_entry
            .expect("combined model trigger is searchable");
        let combined_mt_scroll = combined_trigger.scroll;
        let combined_mt_menu_box = combined_trigger.menu_box;
        let combined_mt_refresh_sep = combined_trigger
            .refresh_sep
            .expect("combined trigger has refresh separator");
        let combined_mt_refresh_btn = combined_trigger
            .refresh_btn
            .expect("combined trigger has refresh button");
        combined_mt_btn.set_visible(false);

        leading_controls.append(&model_btn);
        leading_controls.append(&thought_btn);
        leading_controls.append(&combined_mt_btn);

        // 右下动作组：[+ 附加上下文][权限菜单][发送/停止]。
        let right_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        right_actions.add_css_class("hortus-agent-composer-right-actions");
        right_actions.set_halign(gtk4::Align::End);
        right_actions.set_valign(gtk4::Align::Center);
        right_actions.set_hexpand(false);

        let attach_popover = gtk4::Popover::new();
        attach_popover.add_css_class("hortus-agent-composer-popover");
        attach_popover.set_autohide(true);
        attach_popover.set_has_arrow(true);
        attach_popover.set_position(gtk4::PositionType::Top);

        let attach_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let attach_section = gtk4::Label::new(Some(tr(Key::AgentContextAttachTooltip)));
        attach_section.add_css_class("hortus-agent-popover-section");
        attach_section.set_xalign(0.0);
        attach_menu_box.append(&attach_section);

        let (add_note_btn, add_note_tag) = build_attach_menu_item(
            "text-x-generic-symbolic",
            tr(Key::AgentContextAddNoteBtn),
            tr(Key::AgentContextAddNoteTooltip),
        );
        let (add_selection_btn, _) = build_attach_menu_item(
            "edit-select-all-symbolic",
            tr(Key::AgentContextAddSelectionBtn),
            tr(Key::AgentContextAddSelectionTooltip),
        );
        attach_menu_box.append(&add_note_btn);
        attach_menu_box.append(&add_selection_btn);
        attach_popover.set_child(Some(&attach_menu_box));

        let attach_icon = gtk4::Image::from_icon_name("list-add-symbolic");
        attach_icon.set_pixel_size(12);
        attach_icon.set_halign(gtk4::Align::Center);
        attach_icon.set_valign(gtk4::Align::Center);

        let attach_btn = gtk4::MenuButton::builder()
            .child(&attach_icon)
            .tooltip_text(tr(Key::AgentContextAttachTooltip))
            .popover(&attach_popover)
            .valign(gtk4::Align::Center)
            .build();
        attach_btn.add_css_class("flat");
        attach_btn.add_css_class("hortus-agent-ctrl-flat-btn");
        attach_btn.add_css_class("hortus-agent-attach-btn");

        let perm_popover = gtk4::Popover::new();
        perm_popover.add_css_class("hortus-agent-composer-popover");
        perm_popover.set_autohide(true);
        perm_popover.set_has_arrow(true);
        perm_popover.set_position(gtk4::PositionType::Top);

        let perm_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let perm_section = gtk4::Label::new(Some(tr(Key::AgentPanelPermSection)));
        perm_section.add_css_class("hortus-agent-popover-section");
        perm_section.set_xalign(0.0);
        perm_menu_box.append(&perm_section);

        let (perm_ask_btn, perm_ask_check) =
            build_checkable_popover_item(tr(Key::AgentPanelPermMenuAsk), true);
        let (perm_auto_btn, perm_auto_check) =
            build_checkable_popover_item(tr(Key::AgentPanelPermMenuAuto), false);
        let (perm_readonly_btn, perm_readonly_check) =
            build_checkable_popover_item(tr(Key::AgentPanelPermMenuReadOnly), false);
        perm_menu_box.append(&perm_ask_btn);
        perm_menu_box.append(&perm_auto_btn);
        perm_menu_box.append(&perm_readonly_btn);
        perm_popover.set_child(Some(&perm_menu_box));

        let perm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        perm_row.set_valign(gtk4::Align::Center);
        perm_row.set_halign(gtk4::Align::Center);
        let perm_icon = crate::platform::icons::create_permission_shield_image();
        perm_icon.set_visible(false);
        let perm_label = gtk4::Label::new(Some(tr(Key::AgentPanelPermAsk)));
        perm_label.set_single_line_mode(true);
        perm_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        perm_label.set_width_chars(0);
        let perm_chevron = gtk4::Image::from_icon_name("pan-down-symbolic");
        perm_chevron.set_pixel_size(11);
        perm_chevron.add_css_class("hortus-agent-mt-chevron");
        perm_row.append(&perm_icon);
        perm_row.append(&perm_label);
        perm_row.append(&perm_chevron);

        let perm_btn = gtk4::MenuButton::builder()
            .child(&perm_row)
            .tooltip_text(tr(Key::AgentPanelPermTooltip))
            .popover(&perm_popover)
            .valign(gtk4::Align::Center)
            .build();
        perm_btn.add_css_class("flat");
        perm_btn.add_css_class("hortus-agent-ctrl-flat-btn");
        perm_btn.add_css_class("hortus-agent-perm-btn");

        let send_stop_btn = gtk4::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(tr(Key::AgentPanelSendTooltip))
            .valign(gtk4::Align::Center)
            .build();
        send_stop_btn.add_css_class("hortus-agent-send-btn");
        send_stop_btn.add_css_class("hortus-agent-send-idle");

        right_actions.append(&attach_btn);
        right_actions.append(&perm_btn);
        right_actions.append(&send_stop_btn);

        controls_row.append(&leading_controls);
        controls_row.append(&right_actions);

        composer_card.append(&context_chips_flow);
        composer_card.append(&input_overlay);
        composer_card.append(&controls_row);
        composer.append(&composer_card);

        chat_page.append(&error_revealer);
        chat_page.append(&truncated_banner);
        chat_page.append(&scroll_overlay);
        chat_page.append(&composer);

        stack.add_named(&no_vault_page, Some("no_vault"));
        stack.add_named(&no_profile_page, Some("no_profile"));
        stack.add_named(&chat_page, Some("chat"));
        stack.set_visible_child_name("no_vault");

        root.append(&stack);

        let inner = Rc::new(AgentPanelInner {
            root,
            stack,
            profile_combo,
            status_box,
            status_dot,
            phase_hint,
            topbar_actions,
            more_btn,
            more_popover: more_popover.clone(),
            menu_changes_btn: menu_changes_btn.clone(),
            menu_settings_btn: menu_settings_btn.clone(),
            error_revealer,
            error_label,
            retry_err_btn: retry_err_btn.clone(),
            start_new_btn: start_new_btn.clone(),
            truncated_banner,
            scroll,
            messages_box,
            welcome_box,
            model_btn,
            model_label,
            model_popover,
            model_search_entry,
            model_scroll,
            model_menu_box,
            model_refresh_sep: model_refresh_sep.clone(),
            model_refresh_btn: model_refresh_btn.clone(),
            thought_btn,
            thought_label,
            thought_popover,
            thought_scroll,
            thought_menu_box,
            combined_mt_btn,
            combined_mt_label,
            combined_mt_popover,
            combined_mt_search_entry,
            combined_mt_scroll,
            combined_mt_menu_box,
            combined_mt_refresh_sep: combined_mt_refresh_sep.clone(),
            combined_mt_refresh_btn: combined_mt_refresh_btn.clone(),
            attach_btn,
            attach_popover: attach_popover.clone(),
            add_note_btn,
            add_note_tag,
            add_selection_btn,
            context_chips_flow,
            input_scroll,
            input_view,
            placeholder_label,
            ime_preediting: Cell::new(false),
            perm_btn,
            perm_icon,
            perm_label,
            perm_chevron,
            perm_popover: perm_popover.clone(),
            perm_ask_btn,
            perm_ask_check,
            perm_auto_btn,
            perm_auto_check,
            perm_readonly_btn,
            perm_readonly_check,
            send_stop_btn,
            history_btn,
            history_popover,
            auto_scroll: Cell::new(true),
            suppressing_scroll: Cell::new(false),
            scroll_pending: Cell::new(false),
            pending_breakpoint_width: Cell::new(0),
            breakpoint_sync_pending: Cell::new(false),
            state: RefCell::new(AgentPanelState::default()),
        });
        let panel = Self { inner };

        // 绑定所有控件信号（仅捕获 Weak，防止任何循环引用）。
        let weak_resume = Rc::downgrade(&panel.inner);
        panel
            .inner
            .history_popover
            .set_on_resume(Rc::new(move |rec| {
                if let Some(inner) = weak_resume.upgrade() {
                    (AgentPanel { inner }).resume_session(rec);
                }
            }));

        let weak_busy = Rc::downgrade(&panel.inner);
        let weak_current = Rc::downgrade(&panel.inner);
        let weak_win = Rc::downgrade(&panel.inner);
        let weak_adapters = Rc::downgrade(&panel.inner);
        let weak_renamed = Rc::downgrade(&panel.inner);
        let weak_deleted = Rc::downgrade(&panel.inner);
        panel
            .inner
            .history_popover
            .set_callbacks(HistoryPopoverCallbacks {
                active_busy_session_id: Some(Rc::new(move || {
                    let inner = weak_busy.upgrade()?;
                    let st = inner.state.borrow();
                    if st.phase.is_busy() {
                        st.active_local_session_id.clone()
                    } else {
                        None
                    }
                })),
                current_session_id: Some(Rc::new(move || {
                    let inner = weak_current.upgrade()?;
                    inner.state.borrow().active_local_session_id.clone()
                })),
                parent_window: Some(Rc::new(move || {
                    let inner = weak_win.upgrade()?;
                    inner
                        .state
                        .borrow()
                        .parent_window
                        .as_ref()
                        .and_then(glib::WeakRef::upgrade)
                })),
                available_adapters: Some(Rc::new(move || {
                    let Some(inner) = weak_adapters.upgrade() else {
                        return Vec::new();
                    };
                    inner
                        .state
                        .borrow()
                        .profiles
                        .iter()
                        .filter_map(|p| p.adapter_str().map(str::to_string))
                        .collect()
                })),
                on_renamed: Some(Rc::new(move |id, title| {
                    if let Some(inner) = weak_renamed.upgrade() {
                        (AgentPanel { inner })
                            .apply_renamed_current_session_title_if_needed(&id, title.as_deref());
                    }
                })),
                on_deleted: Some(Rc::new(move |deleted_ids| {
                    if let Some(inner) = weak_deleted.upgrade() {
                        let panel = AgentPanel { inner };
                        panel.reset_displayed_session_after_deletion(&deleted_ids);
                        panel.emit_changes_dirty();
                    }
                })),
            });

        let weak_prof = Rc::downgrade(&panel.inner);
        panel
            .inner
            .profile_combo
            .connect_selected_notify(move |dd| {
                let Some(inner) = weak_prof.upgrade() else {
                    return;
                };
                let panel = AgentPanel { inner };
                let mut st = panel.inner.state.borrow_mut();
                if st.suppress_profile_combo {
                    return;
                }
                if st.phase.has_active_turn() {
                    let idx = st
                        .profiles
                        .iter()
                        .position(|p| Some(p.id()) == st.selected_profile_id.as_deref());
                    st.suppress_profile_combo = true;
                    drop(st);
                    if let Some(i) = idx {
                        dd.set_selected(i as u32);
                    }
                    panel.inner.state.borrow_mut().suppress_profile_combo = false;
                    return;
                }
                let Some(next) = st
                    .profiles
                    .get(dd.selected() as usize)
                    .map(|p| p.id().to_string())
                else {
                    return;
                };
                if st.selected_profile_id.as_ref() == Some(&next) {
                    return;
                }
                st.selected_profile_id = Some(next);
                drop(st);
                panel.profile_changed();
                panel.preconnect_if_needed();
            });
        let weak = Rc::downgrade(&panel.inner);
        start_new_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (AgentPanel { inner }).new_session();
            }
        });

        let weak_new = Rc::downgrade(&panel.inner);
        new_session_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_new.upgrade() {
                (AgentPanel { inner }).new_session();
            }
        });

        let weak_chg = Rc::downgrade(&panel.inner);
        let pop_chg = more_popover.downgrade();
        menu_changes_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_chg.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_chg.upgrade() {
                let cb = inner
                    .state
                    .borrow()
                    .callbacks
                    .as_ref()
                    .map(|c| Rc::clone(&c.on_open_changes));
                if let Some(cb) = cb {
                    cb();
                }
            }
        });

        let weak_menu_settings = Rc::downgrade(&panel.inner);
        let pop_settings = more_popover.downgrade();
        menu_settings_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_settings.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_menu_settings.upgrade() {
                let cb = inner
                    .state
                    .borrow()
                    .callbacks
                    .as_ref()
                    .map(|c| Rc::clone(&c.on_open_settings));
                if let Some(cb) = cb {
                    cb();
                }
            }
        });

        let weak_settings = Rc::downgrade(&panel.inner);
        open_settings_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_settings.upgrade() {
                let cb = inner
                    .state
                    .borrow()
                    .callbacks
                    .as_ref()
                    .map(|c| Rc::clone(&c.on_open_settings));
                if let Some(cb) = cb {
                    cb();
                }
            }
        });

        let weak_retry = Rc::downgrade(&panel.inner);
        retry_err_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_retry.upgrade() {
                (AgentPanel { inner }).retry_connection();
            }
        });

        let weak_dismiss = Rc::downgrade(&panel.inner);
        dismiss_err_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_dismiss.upgrade() {
                (AgentPanel { inner }).clear_error_banner();
            }
        });

        let weak_btn = Rc::downgrade(&panel.inner);
        panel.inner.send_stop_btn.connect_clicked(move |_| {
            let Some(inner) = weak_btn.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            if this.phase().is_busy() {
                this.stop_or_cancel();
            } else {
                this.submit_from_composer();
            }
        });

        let weak_attach_show = Rc::downgrade(&panel.inner);
        panel.inner.attach_popover.connect_show(move |_| {
            if let Some(inner) = weak_attach_show.upgrade() {
                (AgentPanel { inner }).refresh_attach_popover_tags();
            }
        });

        {
            let weak_filter = Rc::downgrade(&panel.inner);
            panel
                .inner
                .model_search_entry
                .connect_changed(move |entry| {
                    if let Some(inner) = weak_filter.upgrade() {
                        let query = entry.text().to_string();
                        (AgentPanel { inner }).apply_model_popover_filter(false, &query);
                    }
                });
            let pop_stop = panel.inner.model_popover.downgrade();
            panel
                .inner
                .model_search_entry
                .connect_stop_search(move |_| {
                    if let Some(pop) = pop_stop.upgrade() {
                        pop.popdown();
                    }
                });
            let weak_show = Rc::downgrade(&panel.inner);
            panel.inner.model_popover.connect_show(move |_| {
                if let Some(inner) = weak_show.upgrade() {
                    (AgentPanel { inner }).on_model_popover_show(false);
                }
            });
            let weak_refresh = Rc::downgrade(&panel.inner);
            model_refresh_btn.connect_clicked(move |_| {
                if let Some(inner) = weak_refresh.upgrade() {
                    (AgentPanel { inner }).refresh_api_models();
                }
            });
        }

        {
            let weak_filter = Rc::downgrade(&panel.inner);
            panel
                .inner
                .combined_mt_search_entry
                .connect_changed(move |entry| {
                    if let Some(inner) = weak_filter.upgrade() {
                        let query = entry.text().to_string();
                        (AgentPanel { inner }).apply_model_popover_filter(true, &query);
                    }
                });
            let pop_stop = panel.inner.combined_mt_popover.downgrade();
            panel
                .inner
                .combined_mt_search_entry
                .connect_stop_search(move |_| {
                    if let Some(pop) = pop_stop.upgrade() {
                        pop.popdown();
                    }
                });
            let weak_show = Rc::downgrade(&panel.inner);
            panel.inner.combined_mt_popover.connect_show(move |_| {
                if let Some(inner) = weak_show.upgrade() {
                    (AgentPanel { inner }).on_model_popover_show(true);
                }
            });
            let weak_refresh_c = Rc::downgrade(&panel.inner);
            combined_mt_refresh_btn.connect_clicked(move |_| {
                if let Some(inner) = weak_refresh_c.upgrade() {
                    (AgentPanel { inner }).refresh_api_models();
                }
            });
        }

        {
            let scroll_weak = panel.inner.thought_scroll.downgrade();
            panel.inner.thought_popover.connect_show(move |_| {
                if let Some(scroll) = scroll_weak.upgrade() {
                    let adj = scroll.vadjustment();
                    adj.set_value(adj.lower());
                }
            });
        }

        let weak_add_note = Rc::downgrade(&panel.inner);
        let pop_add_note = panel.inner.attach_popover.downgrade();
        panel.inner.add_note_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_add_note.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_add_note.upgrade() {
                let _ = (AgentPanel { inner }).attach_active_note_from_window();
            }
        });

        let weak_add_sel = Rc::downgrade(&panel.inner);
        let pop_add_sel = panel.inner.attach_popover.downgrade();
        panel.inner.add_selection_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_add_sel.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_add_sel.upgrade() {
                let _ = (AgentPanel { inner }).attach_active_selection_from_window();
            }
        });

        for (btn, mode) in [
            (&panel.inner.perm_ask_btn, PermissionMode::Interactive),
            (&panel.inner.perm_auto_btn, PermissionMode::AutoApprove),
            (&panel.inner.perm_readonly_btn, PermissionMode::ReadOnly),
        ] {
            let weak_perm = Rc::downgrade(&panel.inner);
            let pop_perm = panel.inner.perm_popover.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_perm.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak_perm.upgrade() {
                    (AgentPanel { inner }).set_permission_mode(mode);
                }
            });
        }

        // 智能吸底：用户向上滚动暂停自动贴底，滚回底部（24px 内）自动恢复；内容增高时保持贴底。
        let vadj = panel.inner.scroll.vadjustment();
        let weak_scroll = Rc::downgrade(&panel.inner);
        vadj.connect_value_changed(move |adj| {
            let Some(inner) = weak_scroll.upgrade() else {
                return;
            };
            if inner.suppressing_scroll.get() {
                return;
            }
            let at_bottom = adj.value() + adj.page_size() >= adj.upper() - 24.0;
            inner.auto_scroll.set(at_bottom);
        });
        let weak_upper = Rc::downgrade(&panel.inner);
        vadj.connect_upper_notify(move |_| {
            if let Some(inner) = weak_upper.upgrade() {
                (AgentPanel { inner }).scroll_to_bottom_if_sticky();
            }
        });
        let weak_page = Rc::downgrade(&panel.inner);
        vadj.connect_page_size_notify(move |_| {
            if let Some(inner) = weak_page.upgrade() {
                (AgentPanel { inner }).scroll_to_bottom_if_sticky();
            }
        });

        // IME 安全 Enter 发送 / Shift+Enter 换行（绝不拦截 Ctrl+Enter / Alt+Enter / Super+Enter），
        // 同时实时同步占位提示文案与发送按钮视觉强调态。
        {
            let weak_buf = Rc::downgrade(&panel.inner);
            panel.inner.input_view.buffer().connect_changed(move |_| {
                if let Some(inner) = weak_buf.upgrade() {
                    (AgentPanel { inner }).sync_composer_input_state();
                }
            });
        }
        {
            let weak_ime = Rc::downgrade(&panel.inner);
            panel
                .inner
                .input_view
                .connect_preedit_changed(move |_, preedit| {
                    if let Some(inner) = weak_ime.upgrade() {
                        inner.ime_preediting.set(!preedit.is_empty());
                        (AgentPanel { inner }).sync_composer_input_state();
                    }
                });
        }

        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_key = Rc::downgrade(&panel.inner);
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let Some(inner) = weak_key.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if is_unmodified_escape(key, mods) {
                return (AgentPanel { inner }).handle_input_escape_key(key, mods);
            }
            if !matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) {
                return glib::Propagation::Proceed;
            }
            if inner.ime_preediting.get() {
                return glib::Propagation::Proceed;
            }
            let block_mods = gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            if mods.intersects(block_mods) {
                return glib::Propagation::Proceed;
            }
            (AgentPanel { inner }).submit_from_composer();
            glib::Propagation::Stop
        });
        panel.inner.input_view.add_controller(key_ctrl);

        // 宽度缩放探测：在 size_allocate 之后的下一空闲帧刷新底栏窄栏断点（<= 250px / <= 300px），
        // 避免在 allocate 回调内同步改显隐触发 GTK measure 告警，同时防抖重排已渲染富消息卡片。
        {
            let weak_resize = Rc::downgrade(&panel.inner);
            width_probe.connect_resize(move |_, width, _| {
                if width <= 0 {
                    return;
                }
                let Some(inner) = weak_resize.upgrade() else {
                    return;
                };
                inner.pending_breakpoint_width.set(width);
                if !inner.breakpoint_sync_pending.replace(true) {
                    let weak_bp = Rc::downgrade(&inner);
                    glib::idle_add_local_once(move || {
                        let Some(inner) = weak_bp.upgrade() else {
                            return;
                        };
                        inner.breakpoint_sync_pending.set(false);
                        let w = inner.pending_breakpoint_width.get();
                        if w > 0 {
                            (AgentPanel { inner }).apply_composer_breakpoints(w);
                        }
                    });
                }
                {
                    let mut st = inner.state.borrow_mut();
                    if (width - st.last_panel_width).abs() < 6 {
                        return;
                    }
                    st.last_panel_width = width;
                    if let Some(old) = st.resize_relayout_source.take() {
                        old.remove();
                    }
                }
                let weak_timer = Rc::downgrade(&inner);
                let src = glib::timeout_add_local_once(Duration::from_millis(45), move || {
                    let Some(inner) = weak_timer.upgrade() else {
                        return;
                    };
                    inner.state.borrow_mut().resize_relayout_source = None;
                    let panel_w = inner.scroll.width().max(width);
                    (AgentPanel { inner }).relayout_rendered_cards(panel_w);
                });
                inner.state.borrow_mut().resize_relayout_source = Some(src);
            });
        }

        // 浅/深色、高对比度与强调色热同步（句柄在 teardown 时显式断开，避免全局对象悬垂监听）。
        {
            let style_mgr = adw::StyleManager::default();
            let weak_dark = Rc::downgrade(&panel.inner);
            let h_dark = style_mgr.connect_dark_notify(move |_| {
                if let Some(inner) = weak_dark.upgrade() {
                    (AgentPanel { inner }).apply_theme(ThemeContext::current());
                }
            });
            let weak_hc = Rc::downgrade(&panel.inner);
            let h_hc = style_mgr.connect_high_contrast_notify(move |_| {
                if let Some(inner) = weak_hc.upgrade() {
                    (AgentPanel { inner }).apply_theme(ThemeContext::current());
                }
            });
            let weak_accent = Rc::downgrade(&panel.inner);
            let h_accent = style_mgr.connect_accent_color_rgba_notify(move |_| {
                if let Some(inner) = weak_accent.upgrade() {
                    (AgentPanel { inner }).apply_theme(ThemeContext::current());
                }
            });
            panel
                .inner
                .state
                .borrow_mut()
                .style_handlers
                .extend([h_dark, h_hc, h_accent]);
        }

        panel.sync_controls_ui();
        panel.sync_permission_ui();
        panel
    }
}
