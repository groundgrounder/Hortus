// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless modal overlay for opening/switching folders and creating or renaming notes/folders.

use crate::i18n::{Key, tr};
use crate::render::RenderOverlay;
use crate::ui::{
    SelectableList, SingleLineInputView, fill_band, fill_rect, middle_truncate_path, put_str,
    render_modal_header, render_single_line_input,
};
use crate::workspace::{FolderDialogKind, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};

pub(super) fn render_folder_dialog(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let is_open_folder = ws.folder_dialog.kind == FolderDialogKind::OpenFolder;
    let desired_h = if is_open_folder { 14u16 } else { 8u16 };
    let w = area.width.saturating_sub(6).clamp(16, 68).min(area.width);
    let h = desired_h
        .min(area.height.saturating_sub(2).max(1))
        .min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 4;
    let rect = Rect::new(x, y, w, h);
    overlay.modal_rect = Some(rect);
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);

    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let pad_x = if rect.width < 24 { 1 } else { 2 };
    let right_lim = rect.right().saturating_sub(pad_x).max(x.saturating_add(1));

    let (title_key, placeholder_key) = match ws.folder_dialog.kind {
        FolderDialogKind::OpenFolder => {
            (Key::FolderDialogOpenTitle, Key::FolderDialogOpenPlaceholder)
        }
        FolderDialogKind::NewNote { .. } => (
            Key::FolderDialogNewNoteTitle,
            Key::FolderDialogNewNotePlaceholder,
        ),
        FolderDialogKind::NewFolder { .. } => (
            Key::FolderDialogNewFolderTitle,
            Key::FolderDialogNewFolderPlaceholder,
        ),
        FolderDialogKind::Rename { .. } => (
            Key::FolderDialogRenameTitle,
            Key::FolderDialogRenamePlaceholder,
        ),
    };

    let head_y = if rect.height >= 5 { y + 1 } else { y };
    overlay.folder_dialog_close_trigger = render_modal_header(
        buf,
        x + pad_x,
        head_y,
        rect.width,
        right_lim,
        tr(lang, title_key),
        tr(lang, Key::CloseEscAction),
        primary,
        muted,
    );

    let prompt_y = if rect.height >= 5 {
        head_y + 2
    } else {
        head_y + 1
    };
    if prompt_y >= rect.bottom() {
        return;
    }
    let input_x = put_str(
        buf,
        x + pad_x,
        prompt_y,
        right_lim,
        "❯ ",
        accent.add_modifier(Modifier::BOLD),
    )
    .min(right_lim.saturating_sub(1));
    let input_w = right_lim.saturating_sub(input_x).max(1);
    overlay.cursor_screen = render_single_line_input(
        buf,
        SingleLineInputView {
            x: input_x,
            y: prompt_y,
            width: input_w,
            input: &ws.folder_dialog.input,
            placeholder: tr(lang, placeholder_key),
            masked: false,
            show_cursor: true,
            text_style: primary,
            placeholder_style: muted,
            rule_color: None,
            bg,
        },
    );

    let mut cur_y = prompt_y + 2;
    if let Some(ref fb) = ws.folder_dialog.feedback
        && cur_y < rect.bottom()
    {
        put_str(
            buf,
            x + pad_x,
            cur_y,
            right_lim,
            fb,
            Style::default().fg(palette.accent_color()).bg(bg),
        );
        cur_y += 1;
    }

    if is_open_folder && !ws.folder_dialog.recent.is_empty() && cur_y < rect.bottom() {
        put_str(
            buf,
            x + pad_x,
            cur_y,
            right_lim,
            tr(lang, Key::FolderDialogRecentLabel),
            muted,
        );
        cur_y += 1;
        let max_rows = rect.bottom().saturating_sub(cur_y) as usize;
        let window = SelectableList::window(
            ws.folder_dialog.selected,
            ws.folder_dialog.recent.len(),
            max_rows,
        );
        let avail_w = right_lim.saturating_sub(x + pad_x) as usize;
        for (dy, idx) in window.enumerate() {
            let ry = cur_y + dy as u16;
            let selected = idx == ws.folder_dialog.selected && ws.folder_dialog.input.is_empty();
            let row_bg = if selected {
                palette.active_row_bg_color()
            } else {
                bg
            };
            if selected {
                fill_band(buf, x, ry, w, row_bg);
            }
            let path_str = ws.folder_dialog.recent[idx].display().to_string();
            let shown = middle_truncate_path(&path_str, avail_w);
            put_str(
                buf,
                x + pad_x,
                ry,
                right_lim,
                &shown,
                Style::default()
                    .fg(if selected {
                        palette.ink_primary_color()
                    } else {
                        palette.ink_secondary_color()
                    })
                    .bg(row_bg)
                    .add_modifier(if selected {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            );
            overlay
                .folder_dialog_rows
                .push((Rect::new(x, ry, w, 1), idx));
        }
    }
}
