// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 跨面板共享 UI 原语（通知横幅、紧凑空状态与筛选输入框）。
//! 全部可见文案均由调用方从 `crate::i18n` 传入，此模块不持有任何裸 UI 字符串。

use gtk4::pango;
use gtk4::prelude::*;
use libadwaita as adw;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Neutral,
    Warning,
    Error,
}

impl BannerTone {
    pub fn css_class(self) -> Option<&'static str> {
        match self {
            Self::Neutral => None,
            Self::Warning => Some("hortus-notice-warning"),
            Self::Error => Some("hortus-notice-error"),
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Neutral => "dialog-information-symbolic",
            Self::Warning => "dialog-warning-symbolic",
            Self::Error => "dialog-error-symbolic",
        }
    }
}

/// 跨面板共享内联通知横幅原语（支持可选图标、多动作按钮槽与关闭按钮）。
#[derive(Clone)]
pub struct InlineBanner {
    pub root: gtk4::Box,
    pub icon: Option<gtk4::Image>,
    pub label: gtk4::Label,
    pub actions: gtk4::Box,
    pub dismiss_button: Option<gtk4::Button>,
}

impl InlineBanner {
    pub fn new(
        css_class: &str,
        message: Option<&str>,
        tone: BannerTone,
        show_icon: bool,
        dismiss_tooltip: Option<&str>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        root.add_css_class("hortus-inline-banner");
        if !css_class.is_empty() {
            root.add_css_class(css_class);
        }
        if let Some(tone_cls) = tone.css_class() {
            root.add_css_class(tone_cls);
        }

        let icon = show_icon.then(|| {
            let img = gtk4::Image::from_icon_name(tone.icon_name());
            img.set_pixel_size(14);
            img.set_valign(gtk4::Align::Center);
            if tone == BannerTone::Warning {
                img.add_css_class("warning");
            } else if tone == BannerTone::Error {
                img.add_css_class("error");
            }
            root.append(&img);
            img
        });

        let label = gtk4::Label::new(message);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_wrap(true);
        label.set_wrap_mode(pango::WrapMode::WordChar);
        root.append(&label);

        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        actions.set_halign(gtk4::Align::Start);
        actions.set_valign(gtk4::Align::Center);
        root.append(&actions);

        let dismiss_button = dismiss_tooltip.map(|tip| {
            let btn = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(tip)
                .valign(gtk4::Align::Center)
                .build();
            btn.add_css_class("flat");
            btn.update_property(&[gtk4::accessible::Property::Label(tip)]);
            root.append(&btn);
            btn
        });

        Self {
            root,
            icon,
            label,
            actions,
            dismiss_button,
        }
    }

    #[cfg(test)]
    pub fn set_tone(&self, tone: BannerTone) {
        for cls in ["hortus-notice-warning", "hortus-notice-error"] {
            self.root.remove_css_class(cls);
        }
        if let Some(tone_cls) = tone.css_class() {
            self.root.add_css_class(tone_cls);
        }
        if let Some(ref icon) = self.icon {
            icon.set_icon_name(Some(tone.icon_name()));
            icon.remove_css_class("warning");
            icon.remove_css_class("error");
            if tone == BannerTone::Warning {
                icon.add_css_class("warning");
            } else if tone == BannerTone::Error {
                icon.add_css_class("error");
            }
        }
    }
}

/// 构造单动作原生 `adw::Banner`（适用于可直接在横幅右侧提供主操作的场景）。
#[allow(dead_code)]
pub fn build_adw_banner(title: &str, button_label: Option<&str>) -> adw::Banner {
    let banner = adw::Banner::new(title);
    if let Some(label) = button_label {
        banner.set_button_label(Some(label));
    }
    banner.set_revealed(false);
    banner
}

/// 构造紧凑型原生 `adw::StatusPage` 空状态（复用至 Agent、历史弹层、工具坞与侧栏）。
pub fn build_empty_status_page(
    icon_name: Option<&str>,
    title: &str,
    description: Option<&str>,
    child: Option<&impl IsA<gtk4::Widget>>,
    css_class: Option<&str>,
) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.add_css_class("compact");
    page.add_css_class("hortus-empty-state");
    if let Some(cls) = css_class
        && !cls.is_empty()
    {
        page.add_css_class(cls);
    }
    if let Some(icon) = icon_name {
        page.set_icon_name(Some(icon));
    }
    page.set_title(title);
    if let Some(desc) = description {
        page.set_description(Some(desc));
    }
    if let Some(child) = child {
        page.set_child(Some(child));
    }
    page.set_vexpand(true);
    page.set_hexpand(true);
    page
}

/// 构造轻量单行空状态提示标签（用于大纲、反链、标签列表等紧凑侧栏列表）。
pub fn build_compact_empty_hint(message: &str) -> gtk4::Label {
    let lbl = gtk4::Label::new(Some(message));
    lbl.add_css_class("dim-label");
    lbl.add_css_class("caption");
    lbl.add_css_class("hortus-empty-state-hint");
    lbl.set_wrap(true);
    lbl.set_wrap_mode(pango::WrapMode::WordChar);
    lbl.set_justify(gtk4::Justification::Center);
    lbl.set_halign(gtk4::Align::Center);
    lbl.set_margin_top(12);
    lbl.set_margin_bottom(12);
    lbl.set_margin_start(8);
    lbl.set_margin_end(8);
    lbl
}

/// 构造共享紧凑筛选搜索框（统一占位文案、无障碍标签与样式类）。
pub fn build_filter_entry(
    placeholder: &str,
    accessible_label: &str,
    css_class: Option<&str>,
) -> gtk4::SearchEntry {
    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.add_css_class("hortus-filter-entry");
    if let Some(cls) = css_class
        && !cls.is_empty()
    {
        entry.add_css_class(cls);
    }
    entry.update_property(&[gtk4::accessible::Property::Label(accessible_label)]);
    entry
}
