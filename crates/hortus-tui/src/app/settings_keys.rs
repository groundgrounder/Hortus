// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings modal keyboard routing and row cycling.

use crate::doc::Mode;
use crate::i18n::{Key, tr};
use crate::theme::THEME_FAMILIES;
use crate::tty::Proto;
use crate::ui::text_input::has_shortcut_modifier;
use crate::ui::{InputAction, SelectableList};
use crate::workspace::{AgentField, Keymap, SettingsProfileKind, SettingsTab, Workspace};
use crossterm::event::{KeyCode, KeyEvent};

pub(crate) fn close_settings(ws: &mut Workspace) {
    cancel_settings_edit(ws);
    ws.settings.cancel_connection_test();
    ws.settings.open = false;
    ws.settings.feedback = None;
    ws.settings.api_key_draft.clear();
    ws.settings.show_api_key = false;
}

pub(super) fn cancel_settings_edit(ws: &mut Workspace) {
    match ws.settings.editing_field.take() {
        Some(AgentField::BaseUrl) => ws.settings.base_url_draft.rollback_edit(),
        Some(AgentField::ApiKey) => ws.settings.api_key_draft.rollback_edit(),
        None => {}
    }
}

pub(super) fn handle_settings_key(key: KeyEvent, ws: &mut Workspace) {
    if let Some(field) = ws.settings.editing_field {
        let action = match field {
            AgentField::BaseUrl => ws.settings.base_url_draft.handle_key(key),
            AgentField::ApiKey => ws.settings.api_key_draft.handle_key(key),
        };
        match action {
            InputAction::Cancel => {
                cancel_settings_edit(ws);
            }
            InputAction::Submit => {
                let saved = match field {
                    AgentField::BaseUrl => ws.save_settings_base_url(),
                    AgentField::ApiKey => ws.save_settings_api_key(),
                };
                if saved {
                    ws.settings.editing_field = None;
                }
            }
            InputAction::Changed | InputAction::Ignored => {}
        }
        return;
    }

    let is_cli_agent = ws.settings.tab == SettingsTab::Agent
        && matches!(
            ws.settings
                .profiles
                .get(ws.settings.active_profile_idx)
                .map(|p| &p.kind),
            Some(SettingsProfileKind::Cli { .. })
        );
    match key.code {
        KeyCode::Esc => {
            close_settings(ws);
        }
        KeyCode::Tab => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Editor,
                SettingsTab::Editor => SettingsTab::Agent,
                SettingsTab::Agent => SettingsTab::Appearance,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::BackTab => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Agent,
                SettingsTab::Editor => SettingsTab::Appearance,
                SettingsTab::Agent => SettingsTab::Editor,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::Char('1') => ws.switch_settings_tab(SettingsTab::Appearance),
        KeyCode::Char('2') => ws.switch_settings_tab(SettingsTab::Editor),
        KeyCode::Char('3') => ws.switch_settings_tab(SettingsTab::Agent),
        KeyCode::Char('s') if ws.settings.tab == SettingsTab::Agent && !is_cli_agent => {
            ws.settings.show_api_key = !ws.settings.show_api_key;
        }
        KeyCode::Char('t') if ws.settings.tab == SettingsTab::Agent && !is_cli_agent => {
            ws.test_settings_connection();
        }
        KeyCode::Char('o') if !has_shortcut_modifier(key.modifiers) => {
            close_settings(ws);
            if ws.open_config_toml_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusOpenConfigFailed).to_owned());
            }
        }
        KeyCode::Up => {
            if is_cli_agent && ws.settings.selected_row == 3 {
                ws.settings.selected_row = 0;
            } else {
                SelectableList::move_up(&mut ws.settings.selected_row);
            }
        }
        KeyCode::Down => {
            if is_cli_agent && ws.settings.selected_row == 0 {
                ws.settings.selected_row = 3;
            } else {
                SelectableList::move_down(&mut ws.settings.selected_row, 4);
            }
        }
        KeyCode::Left => cycle_settings_row(ws, -1),
        KeyCode::Right => cycle_settings_row(ws, 1),
        KeyCode::Enter => match (ws.settings.tab, ws.settings.selected_row) {
            (SettingsTab::Appearance, 2) => {
                close_settings(ws);
                if ws.open_custom_theme_tab().is_err() {
                    ws.toast = Some(tr(ws.lang, Key::SettingsOpenCustomFailed).to_owned());
                }
            }
            (SettingsTab::Agent, 1) => {
                if matches!(
                    ws.settings
                        .profiles
                        .get(ws.settings.active_profile_idx)
                        .map(|p| &p.kind),
                    Some(SettingsProfileKind::Api { .. })
                ) {
                    ws.settings.base_url_draft.begin_edit();
                    ws.settings.editing_field = Some(AgentField::BaseUrl);
                }
            }
            (SettingsTab::Agent, 2) => {
                if matches!(
                    ws.settings
                        .profiles
                        .get(ws.settings.active_profile_idx)
                        .map(|p| &p.kind),
                    Some(SettingsProfileKind::Api { .. })
                ) {
                    ws.settings.api_key_draft.begin_edit();
                    ws.settings.editing_field = Some(AgentField::ApiKey);
                }
            }
            (SettingsTab::Agent, 3) => ws.copy_mcp_config(),
            (SettingsTab::Appearance, 3) => ws.toggle_language(),
            _ => cycle_settings_row(ws, 1),
        },
        _ => {}
    }
}

fn cycle_settings_row(ws: &mut Workspace, dir: isize) {
    match (ws.settings.tab, ws.settings.selected_row) {
        (SettingsTab::Appearance, 0) => {
            let total = THEME_FAMILIES.len() + 1;
            let cur = if ws.palette.ansi {
                THEME_FAMILIES.len()
            } else {
                THEME_FAMILIES
                    .iter()
                    .position(|(_, _, d, l)| ws.palette.slug == *d || ws.palette.slug == *l)
                    .unwrap_or(0)
            };
            let next = ((cur as isize + dir).rem_euclid(total as isize)) as usize;
            if next == THEME_FAMILIES.len() {
                ws.apply_theme_slug("ansi");
            } else {
                let (_, _, d, l) = THEME_FAMILIES[next];
                ws.apply_theme_slug(if ws.palette.dark { d } else { l });
            }
        }
        (SettingsTab::Appearance, 1) => ws.toggle_theme_dark_light(!ws.palette.dark),
        (SettingsTab::Appearance, 3) => ws.toggle_language(),
        (SettingsTab::Editor, 0) => {
            let modes: &[Mode] = if ws.keymap == Keymap::Vim {
                &[Mode::Edit, Mode::Source]
            } else {
                &[Mode::Read, Mode::Edit, Mode::Source]
            };
            let cur = modes
                .iter()
                .position(|&m| m == ws.configured_default_mode())
                .unwrap_or(0);
            let next = ((cur as isize + dir).rem_euclid(modes.len() as isize)) as usize;
            ws.apply_default_mode(modes[next]);
        }
        (SettingsTab::Editor, 1) => {
            let next = match ws.proto {
                Proto::Kitty => Proto::Ascii,
                Proto::Ascii => Proto::Kitty,
            };
            ws.apply_graphics_protocol(next);
        }
        (SettingsTab::Editor, 2) => ws.apply_osc66_scale(!ws.osc66_enabled),
        (SettingsTab::Editor, 3) => {
            let next = match ws.keymap {
                Keymap::Default => Keymap::Vim,
                Keymap::Vim => Keymap::Default,
            };
            ws.apply_keymap(next);
        }
        (SettingsTab::Agent, 0) if !ws.settings.profiles.is_empty() => {
            let len = ws.settings.profiles.len() as isize;
            let next = ((ws.settings.active_profile_idx as isize + dir).rem_euclid(len)) as usize;
            ws.select_settings_profile(next);
        }
        _ => {}
    }
}
