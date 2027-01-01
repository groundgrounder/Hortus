// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Collapsible directory tree renderer for the left `Files` rail.

use crate::i18n::{Key, tr};
use crate::render::RenderOverlay;
use crate::ui::{
    SelectableList, display_width, fill_band, middle_truncate_path, put_str, truncate_with_ellipsis,
};
use crate::workspace::{FileTreeRow, TabKind, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_files_tab(
    buf: &mut Buffer,
    rect: Rect,
    body_y: u16,
    right_lim: u16,
    bg: Color,
    focused: bool,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let head_y = rect.y + 1;
    let folder = ws.folder_name();
    let mut list_y = body_y;
    if let Some(tag) = ws
        .active_tag_raw
        .as_deref()
        .or(ws.active_tag_filter.as_deref())
    {
        let clear_short = tr(ws.lang, Key::TagFilterClear);
        let clear_full = format!("{clear_short} #{tag}");
        let cw_full = display_width(&clear_full) as u16;
        let cw_short = display_width(clear_short) as u16;
        let (clear_lbl, cw) = if rect.width > cw_full + 6 {
            (clear_full, cw_full)
        } else {
            (clear_short.to_owned(), cw_short)
        };
        if rect.width > cw + 4 {
            let cx = rect.right().saturating_sub(cw + 1);
            let folder_shown =
                truncate_with_ellipsis(&folder, cx.saturating_sub(rect.x + 3) as usize);
            put_str(
                buf,
                rect.x + 2,
                head_y,
                cx.saturating_sub(1),
                &folder_shown,
                muted,
            );
            put_str(
                buf,
                cx,
                head_y,
                right_lim,
                &clear_lbl,
                Style::default().fg(palette.link_fg_color()).bg(bg),
            );
            overlay.clear_tag_rect = Some(Rect::new(cx, head_y, cw, 1));
        } else {
            let folder_shown =
                truncate_with_ellipsis(&folder, right_lim.saturating_sub(rect.x + 2) as usize);
            put_str(buf, rect.x + 2, head_y, right_lim, &folder_shown, muted);
            put_str(
                buf,
                rect.x + 2,
                body_y,
                right_lim,
                &clear_lbl,
                Style::default().fg(palette.link_fg_color()).bg(bg),
            );
            overlay.clear_tag_rect = Some(Rect::new(rect.x + 2, body_y, cw.min(rect.width), 1));
            list_y = body_y + 1;
        }
    } else {
        let folder_shown =
            truncate_with_ellipsis(&folder, right_lim.saturating_sub(rect.x + 2) as usize);
        put_str(buf, rect.x + 2, head_y, right_lim, &folder_shown, muted);
    }
    if list_y >= rect.bottom() {
        return;
    }
    let tree_rows = ws.file_tree_rows();
    if tree_rows.is_empty() {
        put_str(
            buf,
            rect.x + 2,
            list_y,
            right_lim,
            tr(ws.lang, Key::FilesEmpty),
            muted,
        );
        return;
    }
    let active_rel = match &ws.active_tab_ref().kind {
        TabKind::VaultNote { rel_path } => rel_path.as_str(),
        _ => "",
    };
    let max_rows = rect.bottom().saturating_sub(list_y) as usize;
    let sel = ws.left_selected.min(tree_rows.len().saturating_sub(1));
    let window = SelectableList::window(sel, tree_rows.len(), max_rows);
    for (dy, idx) in window.enumerate() {
        let row = &tree_rows[idx];
        let ry = list_y + dy as u16;
        let is_active = !row.is_dir() && row.rel_path() == active_rel;
        let is_cursor = focused && idx == sel;
        let row_bg = if is_active || is_cursor {
            palette.active_row_bg_color()
        } else {
            bg
        };
        if is_active || is_cursor {
            fill_band(buf, rect.x, ry, rect.width, row_bg);
        }
        let st = Style::default()
            .fg(if is_active || is_cursor || row.is_dir() {
                palette.ink_primary_color()
            } else {
                palette.ink_secondary_color()
            })
            .bg(row_bg)
            .add_modifier(if is_active {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
        let total_inner = right_lim.saturating_sub(rect.x + 2) as usize;
        let max_indent = total_inner.saturating_sub(6);
        let indent = (row.depth() * 2).min(max_indent);
        let row_x = rect.x + 2 + indent as u16;
        let avail = right_lim.saturating_sub(row_x) as usize;
        let label = match row {
            FileTreeRow::Dir {
                name, collapsed, ..
            } => {
                let glyph = if *collapsed { "▸ " } else { "▾ " };
                let name_shown = truncate_with_ellipsis(name, avail.saturating_sub(2).max(1));
                format!("{glyph}{name_shown}")
            }
            FileTreeRow::File { name, .. } => middle_truncate_path(name, avail.max(1)),
        };
        put_str(buf, row_x, ry, right_lim, &label, st);
        overlay
            .left_rows
            .push((Rect::new(rect.x, ry, rect.width, 1), idx));
    }
}
