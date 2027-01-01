// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Keyboard routing for the in-app folder switcher and file-management dialog.

use crate::ui::{InputAction, SelectableList};
use crate::workspace::{FolderDialogKind, Workspace};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub(super) fn handle_folder_dialog_key(key: KeyEvent, ws: &mut Workspace) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let pure_ctrl = ctrl && !alt && !shift;
    let ctrl_code = match key.code {
        KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
        other => other,
    };

    if ws.folder_dialog.kind == FolderDialogKind::OpenFolder {
        if key.code == KeyCode::Up || (pure_ctrl && matches!(ctrl_code, KeyCode::Char('p' | 'k'))) {
            SelectableList::move_up(&mut ws.folder_dialog.selected);
            return;
        }
        if key.code == KeyCode::Down || (pure_ctrl && matches!(ctrl_code, KeyCode::Char('n' | 'j')))
        {
            SelectableList::move_down(
                &mut ws.folder_dialog.selected,
                ws.folder_dialog.recent.len(),
            );
            return;
        }
    }

    match ws.folder_dialog.input.handle_key(key) {
        InputAction::Cancel => ws.close_folder_dialog(),
        InputAction::Submit => {
            ws.submit_folder_dialog();
        }
        InputAction::Changed => {
            ws.folder_dialog.feedback = None;
            ws.pending_switch_folder_confirm = None;
        }
        InputAction::Ignored => {}
    }
}
