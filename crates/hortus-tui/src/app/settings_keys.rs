// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings modal keyboard routing, shortcut guards, and visible-row clamped navigation.

use crate::doc::Mode;
use crate::i18n::{Key, tr};
use crate::render::{ensure_settings_row_visible, settings_layout_plan};
use crate::tty::Proto;
use crate::ui::InputAction;
use crate::ui::text_input::has_shortcut_modifier;
use crate::workspace::{AgentField, Keymap, SettingsProfileKind, SettingsTab, Workspace};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_core::layout::Rect;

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

fn current_settings_plan(ws: &Workspace) -> crate::render::SettingsLayoutPlan {
    settings_layout_plan(
        Rect::new(0, 0, ws.last_frame_width, ws.last_frame_height),
        ws,
    )
}

pub(super) fn handle_settings_key(key: KeyEvent, ws: &mut Workspace) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let pure_ctrl = ctrl && !alt && !shift;
    let plain = !has_shortcut_modifier(key.modifiers);

    if let Some(field) = ws.settings.editing_field {
        if pure_ctrl && key.code == KeyCode::Char('s') {
            let saved = match field {
                AgentField::BaseUrl => ws.save_settings_base_url(),
                AgentField::ApiKey => ws.save_settings_api_key(),
            };
            if saved {
                ws.settings.editing_field = None;
            }
            return;
        }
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
        KeyCode::Tab if !ctrl && !alt => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Editor,
                SettingsTab::Editor => SettingsTab::Agent,
                SettingsTab::Agent => SettingsTab::Appearance,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::BackTab if !ctrl && !alt => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Agent,
                SettingsTab::Editor => SettingsTab::Appearance,
                SettingsTab::Agent => SettingsTab::Editor,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::Char('1') if plain => ws.switch_settings_tab(SettingsTab::Appearance),
        KeyCode::Char('2') if plain => ws.switch_settings_tab(SettingsTab::Editor),
        KeyCode::Char('3') if plain => ws.switch_settings_tab(SettingsTab::Agent),
        KeyCode::Char('s') if plain && ws.settings.tab == SettingsTab::Agent && !is_cli_agent => {
            ws.settings.show_api_key = !ws.settings.show_api_key;
        }
        KeyCode::Char('t') if plain && ws.settings.tab == SettingsTab::Agent && !is_cli_agent => {
            ws.test_settings_connection();
        }
        KeyCode::Char('o') if plain => {
            close_settings(ws);
            if ws.open_config_toml_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusOpenConfigFailed).to_owned());
            }
        }
        KeyCode::Up | KeyCode::Char('k') if plain => {
            let plan = current_settings_plan(ws);
            let rows = &plan.all_interactive_rows;
            if let Some(pos) = rows.iter().position(|&r| r == ws.settings.selected_row) {
                let next = rows[pos.saturating_sub(1)];
                ws.settings.selected_row = next;
                ensure_settings_row_visible(ws, next);
            } else if let Some(&first) = rows.first() {
                ws.settings.selected_row = first;
                ensure_settings_row_visible(ws, first);
            }
        }
        KeyCode::Down | KeyCode::Char('j') if plain => {
            let plan = current_settings_plan(ws);
            let rows = &plan.all_interactive_rows;
            if let Some(pos) = rows.iter().position(|&r| r == ws.settings.selected_row) {
                let next = rows[(pos + 1).min(rows.len() - 1)];
                ws.settings.selected_row = next;
                ensure_settings_row_visible(ws, next);
            } else if let Some(&first) = rows.first() {
                ws.settings.selected_row = first;
                ensure_settings_row_visible(ws, first);
            }
        }
        KeyCode::Left | KeyCode::Char('h') if plain => {
            let plan = current_settings_plan(ws);
            if plan.is_row_visible(ws.settings.selected_row) {
                cycle_settings_row(ws, -1);
            }
        }
        KeyCode::Right | KeyCode::Char('l') if plain => {
            let plan = current_settings_plan(ws);
            if plan.is_row_visible(ws.settings.selected_row) {
                cycle_settings_row(ws, 1);
            }
        }
        KeyCode::Enter if plain => {
            let plan = current_settings_plan(ws);
            if !plan.is_row_visible(ws.settings.selected_row) {
                return;
            }
            match (ws.settings.tab, ws.settings.selected_row) {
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
            }
        }
        _ => {}
    }
}

fn cycle_settings_row(ws: &mut Workspace, dir: isize) {
    match (ws.settings.tab, ws.settings.selected_row) {
        (SettingsTab::Appearance, 0) => ws.step_settings_theme(dir),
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
