// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置页通用字体选择器组件：可搜索 `adw::ComboRow` + 按需回退警告行 + 实时字体预览行。

use crate::i18n::{Key, fmt1, tr};
use crate::platform::body_font::{BodyFontFallbackReason, ResolvedBodyFont, resolve_body_font};
use crate::platform::monospace::{MonospaceFallbackReason, ResolvedMonospaceFont};
use gtk4::pango;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FontOption {
    SystemDefault,
    Installed(String),
    CustomRetained(String),
}

pub(crate) struct FontPickerRows {
    pub combo: adw::ComboRow,
    pub fallback_row: adw::PreferencesRow,
    pub fallback_label: gtk4::Label,
    pub preview_row: adw::PreferencesRow,
    pub preview_label: gtk4::Label,
}

impl FontPickerRows {
    pub(crate) fn new(title: &str, preview_sample: &str) -> Self {
        let initial_items = gtk4::StringList::new(&[tr(Key::SettingsTerminalFontDefault)]);
        let search_expr = gtk4::PropertyExpression::new(
            gtk4::StringObject::static_type(),
            gtk4::Expression::NONE,
            "string",
        );
        let combo = adw::ComboRow::builder()
            .title(title)
            .model(&initial_items)
            .enable_search(true)
            .use_subtitle(true)
            .expression(&search_expr)
            .build();

        let fallback_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        fallback_box.set_margin_top(8);
        fallback_box.set_margin_bottom(8);
        fallback_box.set_margin_start(12);
        fallback_box.set_margin_end(12);
        let fallback_icon = gtk4::Image::from_icon_name("dialog-warning-symbolic");
        fallback_icon.add_css_class("warning");
        fallback_icon.set_valign(gtk4::Align::Center);
        let fallback_label = gtk4::Label::new(Some(""));
        fallback_label.add_css_class("caption");
        fallback_label.add_css_class("warning");
        fallback_label.set_xalign(0.0);
        fallback_label.set_wrap(true);
        fallback_label.set_hexpand(true);
        fallback_box.append(&fallback_icon);
        fallback_box.append(&fallback_label);
        let fallback_row = adw::PreferencesRow::new();
        fallback_row.set_child(Some(&fallback_box));
        fallback_row.set_activatable(false);
        fallback_row.set_visible(false);

        let preview_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        preview_box.set_margin_top(10);
        preview_box.set_margin_bottom(10);
        preview_box.set_margin_start(14);
        preview_box.set_margin_end(14);
        let preview_label = gtk4::Label::new(Some(preview_sample));
        preview_label.set_xalign(0.0);
        preview_label.set_hexpand(true);
        preview_label.set_ellipsize(pango::EllipsizeMode::End);
        preview_box.append(&preview_label);
        let preview_row = adw::PreferencesRow::new();
        preview_row.set_child(Some(&preview_box));
        preview_row.set_activatable(false);

        Self {
            combo,
            fallback_row,
            fallback_label,
            preview_row,
            preview_label,
        }
    }

    pub(crate) fn add_to_group(&self, group: &adw::PreferencesGroup) {
        group.add(&self.combo);
        group.add(&self.fallback_row);
        group.add(&self.preview_row);
    }

    pub(crate) fn apply_model(&self, labels: &[String], selected_idx: u32) {
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let model = gtk4::StringList::new(&refs);
        self.combo.set_model(Some(&model));
        self.combo.set_selected(selected_idx);
    }

    pub(crate) fn apply_body_feedback(&self, resolved: &ResolvedBodyFont) {
        match resolved.fallback_reason {
            Some(BodyFontFallbackReason::NotInstalled) => {
                let target = resolved
                    .display_default_family
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| tr(Key::SettingsTerminalFontDefault));
                self.fallback_label
                    .set_label(&fmt1(Key::SettingsTerminalFontMissingFallback, target));
                self.fallback_row.set_visible(true);
            }
            None => {
                self.fallback_row.set_visible(false);
            }
        }
        if let Some(ref fam) = resolved.resolved_family {
            let mut desc = pango::FontDescription::new();
            desc.set_family(fam);
            let attrs = pango::AttrList::new();
            attrs.insert(pango::AttrFontDesc::new(&desc));
            self.preview_label.set_attributes(Some(&attrs));
        } else {
            // 系统默认或缺失回退时清除显式字体属性，自然继承系统默认正文字体。
            self.preview_label.set_attributes(None);
        }
    }

    pub(crate) fn apply_monospace_feedback(&self, resolved: &ResolvedMonospaceFont) {
        match resolved.fallback_reason {
            Some(MonospaceFallbackReason::NotInstalled) => {
                self.fallback_label.set_label(&fmt1(
                    Key::SettingsTerminalFontMissingFallback,
                    &resolved.resolved_family,
                ));
                self.fallback_row.set_visible(true);
            }
            Some(MonospaceFallbackReason::NotMonospace) => {
                self.fallback_label.set_label(&fmt1(
                    Key::SettingsTerminalFontNotMonoFallback,
                    &resolved.resolved_family,
                ));
                self.fallback_row.set_visible(true);
            }
            None => {
                self.fallback_row.set_visible(false);
            }
        }
        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrFontDesc::new(&resolved.desc));
        self.preview_label.set_attributes(Some(&attrs));
    }

    #[cfg(test)]
    pub(crate) fn items(&self) -> Vec<String> {
        let Some(model) = self.combo.model().and_downcast::<gtk4::StringList>() else {
            return Vec::new();
        };
        (0..model.n_items())
            .filter_map(|i| model.string(i).map(|s| s.to_string()))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn selected_index(&self) -> u32 {
        self.combo.selected()
    }

    #[cfg(test)]
    pub(crate) fn selected_label(&self) -> Option<String> {
        self.combo
            .selected_item()
            .and_downcast::<gtk4::StringObject>()
            .map(|o| o.string().to_string())
    }

    #[cfg(test)]
    pub(crate) fn select_index(&self, idx: u32) {
        self.combo.set_selected(idx);
    }

    #[cfg(test)]
    pub(crate) fn is_search_enabled(&self) -> bool {
        self.combo.enables_search()
    }

    #[cfg(test)]
    pub(crate) fn fallback_visible(&self) -> bool {
        self.fallback_row.is_visible()
    }

    #[cfg(test)]
    pub(crate) fn fallback_text(&self) -> String {
        self.fallback_label.label().to_string()
    }

    #[cfg(test)]
    pub(crate) fn preview_family(&self) -> Option<String> {
        let attrs = self.preview_label.attributes()?;
        let iter = attrs.iterator();
        for attr in iter.attrs() {
            if let Some(fd) = attr.downcast_ref::<pango::AttrFontDesc>() {
                return fd.desc().family().map(|s| s.to_string());
            }
        }
        None
    }
}

pub(crate) fn build_body_font_options(
    installed: &[String],
    sys_default: Option<&str>,
    current_val: Option<&str>,
) -> (Vec<String>, Vec<FontOption>, u32) {
    let mut labels = Vec::with_capacity(installed.len() + 2);
    let mut options = Vec::with_capacity(installed.len() + 2);

    let default_label = match sys_default {
        Some(fam) if !fam.is_empty() => fmt1(Key::SettingsTerminalFontDefaultNamed, fam),
        _ => tr(Key::SettingsTerminalFontDefault).to_string(),
    };
    labels.push(default_label);
    options.push(FontOption::SystemDefault);

    for fam in installed {
        labels.push(fam.clone());
        options.push(FontOption::Installed(fam.clone()));
    }

    let selected_idx: u32 = match current_val.map(str::trim).filter(|s| !s.is_empty()) {
        None => 0,
        Some(raw) => {
            if let Some(pos) = installed
                .iter()
                .position(|f| f == raw)
                .or_else(|| installed.iter().position(|f| f.eq_ignore_ascii_case(raw)))
            {
                (pos + 1) as u32
            } else {
                let probe = resolve_body_font(Some(raw));
                let label = match probe.fallback_reason {
                    Some(BodyFontFallbackReason::NotInstalled) => {
                        fmt1(Key::SettingsTerminalFontNotInstalled, raw)
                    }
                    None => raw.to_string(),
                };
                labels.push(label);
                options.push(FontOption::CustomRetained(raw.to_string()));
                (options.len() - 1) as u32
            }
        }
    };

    (labels, options, selected_idx)
}

pub(crate) fn build_monospace_font_options(
    installed: &[String],
    sys_default: Option<&str>,
    current_val: Option<&str>,
    resolver: fn(Option<&str>) -> ResolvedMonospaceFont,
) -> (Vec<String>, Vec<FontOption>, u32) {
    let mut labels = Vec::with_capacity(installed.len() + 2);
    let mut options = Vec::with_capacity(installed.len() + 2);

    let default_label = match sys_default {
        Some(fam) if !fam.is_empty() => fmt1(Key::SettingsTerminalFontDefaultNamed, fam),
        _ => tr(Key::SettingsTerminalFontDefault).to_string(),
    };
    labels.push(default_label);
    options.push(FontOption::SystemDefault);

    for fam in installed {
        labels.push(fam.clone());
        options.push(FontOption::Installed(fam.clone()));
    }

    let selected_idx: u32 = match current_val.map(str::trim).filter(|s| !s.is_empty()) {
        None => 0,
        Some(raw) => {
            if let Some(pos) = installed
                .iter()
                .position(|f| f == raw)
                .or_else(|| installed.iter().position(|f| f.eq_ignore_ascii_case(raw)))
            {
                (pos + 1) as u32
            } else {
                let probe = resolver(Some(raw));
                let label = match probe.fallback_reason {
                    Some(MonospaceFallbackReason::NotInstalled) => {
                        fmt1(Key::SettingsTerminalFontNotInstalled, raw)
                    }
                    Some(MonospaceFallbackReason::NotMonospace) => {
                        fmt1(Key::SettingsTerminalFontNotMonospace, raw)
                    }
                    None => raw.to_string(),
                };
                labels.push(label);
                options.push(FontOption::CustomRetained(raw.to_string()));
                (options.len() - 1) as u32
            }
        }
    };

    (labels, options, selected_idx)
}
