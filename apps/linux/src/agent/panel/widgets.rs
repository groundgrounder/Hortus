// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    POPOVER_ITEM_MAX_WIDTH_CHARS, POPOVER_MAX_CONTENT_HEIGHT, POPOVER_MAX_CONTENT_WIDTH,
    POPOVER_PROVIDER_TAG_MAX_WIDTH_CHARS,
};
use crate::i18n::{Key, tr};
use gtk4::prelude::*;

pub(super) struct FramelessMenuTrigger {
    pub(super) button: gtk4::MenuButton,
    pub(super) label: gtk4::Label,
    pub(super) popover: gtk4::Popover,
    pub(super) search_entry: Option<gtk4::SearchEntry>,
    pub(super) scroll: gtk4::ScrolledWindow,
    pub(super) menu_box: gtk4::Box,
    pub(super) refresh_sep: Option<gtk4::Separator>,
    pub(super) refresh_btn: Option<gtk4::Button>,
}

pub(super) fn build_frameless_menu_trigger(
    initial_text: &str,
    tooltip: &str,
    extra_css: &str,
    max_chars: i32,
    searchable: bool,
) -> FramelessMenuTrigger {
    let popover = gtk4::Popover::new();
    popover.add_css_class("hortus-agent-composer-popover");
    popover.set_autohide(true);
    popover.set_has_arrow(true);
    popover.set_position(gtk4::PositionType::Top);

    let menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(POPOVER_MAX_CONTENT_HEIGHT)
        .max_content_width(POPOVER_MAX_CONTENT_WIDTH)
        .child(&menu_box)
        .build();
    scroll.add_css_class("hortus-agent-popover-scroll");

    let (search_entry, refresh_sep, refresh_btn) = if searchable {
        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let entry = gtk4::SearchEntry::builder()
            .placeholder_text(tr(Key::AgentControlModelSearchPlaceholder))
            .hexpand(true)
            .visible(false)
            .build();
        entry.add_css_class("hortus-agent-popover-search");
        entry.set_search_delay(0);
        let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
        sep.add_css_class("hortus-agent-popover-sep");
        sep.set_visible(false);
        let btn = gtk4::Button::builder()
            .label(tr(Key::AgentControlRefreshModels))
            .visible(false)
            .build();
        btn.add_css_class("flat");
        btn.add_css_class("hortus-agent-popover-refresh-btn");
        if let Some(child) = btn.child().and_then(|w| w.downcast::<gtk4::Label>().ok()) {
            child.set_xalign(0.0);
        }
        container.append(&entry);
        container.append(&scroll);
        container.append(&sep);
        container.append(&btn);
        popover.set_child(Some(&container));
        (Some(entry), Some(sep), Some(btn))
    } else {
        popover.set_child(Some(&scroll));
        (None, None, None)
    };

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    row.set_valign(gtk4::Align::Center);
    let label = gtk4::Label::new(Some(initial_text));
    label.set_single_line_mode(true);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_width_chars(0);
    label.set_max_width_chars(max_chars);
    let chevron = gtk4::Image::from_icon_name("pan-down-symbolic");
    chevron.set_pixel_size(11);
    chevron.add_css_class("hortus-agent-mt-chevron");
    row.append(&label);
    row.append(&chevron);

    let button = gtk4::MenuButton::builder()
        .child(&row)
        .tooltip_text(tooltip)
        .popover(&popover)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .hexpand(false)
        .build();
    button.add_css_class("flat");
    button.add_css_class("hortus-agent-mt-btn");
    button.add_css_class(extra_css);
    FramelessMenuTrigger {
        button,
        label,
        popover,
        search_entry,
        scroll,
        menu_box,
        refresh_sep,
        refresh_btn,
    }
}

pub(super) fn build_popover_empty_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.add_css_class("hortus-agent-popover-empty");
    label.add_css_class("dim-label");
    label.set_xalign(0.0);
    label.set_single_line_mode(true);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_visible(false);
    label
}

pub(super) fn build_attach_menu_item(
    icon_name: &str,
    label_text: &str,
    tooltip: &str,
) -> (gtk4::Button, gtk4::Label) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.set_pixel_size(14);
    let label = gtk4::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let tag = gtk4::Label::new(None);
    tag.add_css_class("hortus-agent-popover-tag");
    tag.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    tag.set_max_width_chars(18);
    tag.set_visible(false);
    row.append(&icon);
    row.append(&label);
    row.append(&tag);
    let btn = gtk4::Button::builder()
        .child(&row)
        .tooltip_text(tooltip)
        .build();
    btn.add_css_class("flat");
    btn.add_css_class("hortus-agent-popover-item");
    btn.set_hexpand(true);
    (btn, tag)
}

pub(super) fn build_checkable_popover_item(
    label_text: &str,
    checked: bool,
) -> (gtk4::Button, gtk4::Image) {
    build_checkable_popover_item_with_meta(label_text, None, None, checked)
}

pub(super) fn build_checkable_popover_item_with_meta(
    label_text: &str,
    badge_text: Option<&str>,
    tooltip: Option<&str>,
    checked: bool,
) -> (gtk4::Button, gtk4::Image) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let label = gtk4::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_single_line_mode(true);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_max_width_chars(POPOVER_ITEM_MAX_WIDTH_CHARS);
    row.append(&label);
    if let Some(badge) = badge_text.map(str::trim).filter(|s| !s.is_empty()) {
        let tag = gtk4::Label::new(Some(badge));
        tag.add_css_class("hortus-agent-popover-tag");
        tag.set_valign(gtk4::Align::Center);
        tag.set_single_line_mode(true);
        tag.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        tag.set_max_width_chars(POPOVER_PROVIDER_TAG_MAX_WIDTH_CHARS);
        row.append(&tag);
    }
    let check = gtk4::Image::from_icon_name("object-select-symbolic");
    check.set_pixel_size(12);
    check.set_opacity(if checked { 1.0 } else { 0.0 });
    row.append(&check);
    let btn = gtk4::Button::builder().child(&row).build();
    if let Some(tip) = tooltip.map(str::trim).filter(|s| !s.is_empty()) {
        btn.set_tooltip_text(Some(tip));
    }
    btn.add_css_class("flat");
    btn.add_css_class("hortus-agent-popover-item");
    btn.set_hexpand(true);
    (btn, check)
}

pub(super) fn build_agent_more_menu_item(icon_name: &str, label_text: &str) -> gtk4::Button {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.set_pixel_size(14);
    let label = gtk4::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&icon);
    row.append(&label);
    let btn = gtk4::Button::builder().child(&row).build();
    btn.add_css_class("flat");
    btn.add_css_class("hortus-agent-more-menu-item");
    btn.set_hexpand(true);
    btn
}

pub(super) fn install_ellipsized_dropdown_factory(
    dropdown: &gtk4::DropDown,
    min_chars: i32,
    max_chars: i32,
) {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(move |_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_single_line_mode(true);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_width_chars(min_chars);
        label.set_max_width_chars(max_chars);
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let text = item
            .item()
            .and_downcast::<gtk4::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_text(&text);
        }
    });
    dropdown.set_factory(Some(&factory));

    // 弹出列表项使用完整文字，避免被按钮侧的紧凑省略宽度截断。
    let list_factory = gtk4::SignalListItemFactory::new();
    list_factory.connect_setup(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_single_line_mode(true);
        item.set_child(Some(&label));
    });
    list_factory.connect_bind(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let text = item
            .item()
            .and_downcast::<gtk4::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_text(&text);
        }
    });
    dropdown.set_list_factory(Some(&list_factory));
}

pub(super) fn build_empty_state_page(
    icon_name: &str,
    title: &str,
    hint: &str,
    actions: Option<&gtk4::Box>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.set_valign(gtk4::Align::Center);
    page.set_halign(gtk4::Align::Center);
    page.set_margin_start(12);
    page.set_margin_end(12);
    page.set_vexpand(true);

    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.set_pixel_size(36);
    icon.add_css_class("dim-label");

    let title_lbl = gtk4::Label::new(Some(title));
    title_lbl.add_css_class("heading");
    title_lbl.set_wrap(true);
    title_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    title_lbl.set_justify(gtk4::Justification::Center);

    let hint_lbl = gtk4::Label::new(Some(hint));
    hint_lbl.add_css_class("dim-label");
    hint_lbl.set_wrap(true);
    hint_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    hint_lbl.set_justify(gtk4::Justification::Center);

    page.append(&icon);
    page.append(&title_lbl);
    page.append(&hint_lbl);
    if let Some(actions) = actions {
        actions.set_margin_top(4);
        page.append(actions);
    }
    page
}
