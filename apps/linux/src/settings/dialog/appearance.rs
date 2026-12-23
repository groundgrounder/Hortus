// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置对话框外观/阅读页与终端页：控件装配、信号绑定、配色同步与异步字体目录回填。

use super::external_editor::ExternalEditorRows;
use super::{SettingsDialog, SettingsInner, SettingsPage};
use crate::core::ColorSchemeChoice;
use crate::i18n::{Key, tr};
use crate::platform::body_font::{probe_font_catalog, resolve_body_font};
use crate::platform::monospace::{resolve_code_font, resolve_terminal_font};
use crate::services::config_service::{FONT_SIZE_MAX, FONT_SIZE_MIN};
use crate::settings::font_picker::{
    FontOption, FontPickerRows, build_body_font_options, build_monospace_font_options,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;

pub(super) struct AppearancePageWidgets {
    pub(super) page: adw::PreferencesPage,
    pub(super) font_spin: adw::SpinRow,
    pub(super) default_view_combo: adw::ComboRow,
    pub(super) scheme_combo: adw::ComboRow,
    pub(super) editor: ExternalEditorRows,
    pub(super) body_font_picker: FontPickerRows,
    pub(super) code_font_picker: FontPickerRows,
    pub(super) config_path_row: adw::ActionRow,
    pub(super) save_btn: gtk4::Button,
    pub(super) save_status: gtk4::Label,
}

pub(super) struct TerminalPageWidgets {
    pub(super) page: adw::PreferencesPage,
    pub(super) terminal_font_picker: FontPickerRows,
    pub(super) save_btn: gtk4::Button,
}

pub(super) fn build_appearance_page(initial_scheme: ColorSchemeChoice) -> AppearancePageWidgets {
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
    let save_row_app = SettingsDialog::build_save_row();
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

    AppearancePageWidgets {
        page: appearance_page,
        font_spin,
        default_view_combo,
        scheme_combo,
        editor,
        body_font_picker,
        code_font_picker,
        config_path_row,
        save_btn: save_row_app.1,
        save_status,
    }
}

pub(super) fn build_terminal_page() -> TerminalPageWidgets {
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

    let save_row_term = SettingsDialog::build_save_row();
    term_group.add(&save_row_term.0);
    terminal_page.add(&term_group);

    TerminalPageWidgets {
        page: terminal_page,
        terminal_font_picker,
        save_btn: save_row_term.1,
    }
}

impl SettingsDialog {
    pub(super) fn bind_appearance_signals(inner: &Rc<SettingsInner>) {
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

    /// 后台单次异步扫描：复用同一 `PangoFT2FontMap` 一次完成正文字体、真等宽字体与系统默认家族解析。
    pub(super) fn load_fonts_async(inner: &Rc<SettingsInner>) {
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

    pub(super) fn rebuild_body_font_combo(inner: &Rc<SettingsInner>) {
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

    pub(super) fn rebuild_code_font_combo(inner: &Rc<SettingsInner>) {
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

    pub(super) fn rebuild_terminal_font_combo(inner: &Rc<SettingsInner>) {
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
}
