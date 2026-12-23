// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置对话框外部编辑器分组与异步探测逻辑。

use super::SettingsInner;
use crate::i18n::{Key, fmt1, tr};
use crate::services::config_service::editor_config_info;
use crate::settings::agent_profile_form::{format_arguments, parse_arguments};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::ExternalEditorConfig;
use hortus_ffi::ExternalEditorPresetInfo;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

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

pub(super) struct ExternalEditorRows {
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
    pub(super) fn new(page: &adw::PreferencesPage) -> Self {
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

    pub(super) fn config(&self) -> ExternalEditorConfig {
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

    pub(super) fn load(&self, config: &ExternalEditorConfig) {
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

    pub(super) fn bind(inner: &Rc<SettingsInner>) {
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

    pub(super) fn probe(inner: &Rc<SettingsInner>) {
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

    #[cfg(test)]
    pub(super) fn test_rows(
        &self,
    ) -> (adw::ComboRow, adw::EntryRow, adw::EntryRow, adw::ActionRow) {
        (
            self.choice.clone(),
            self.command.clone(),
            self.arguments.clone(),
            self.status.clone(),
        )
    }
}
