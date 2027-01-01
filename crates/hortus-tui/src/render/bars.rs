// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Tabline (sliding window anchored on `active_tab`), standalone banner, and statusline.

use crate::doc::Mode;
use crate::i18n::{Key, tr};
use crate::render::RenderOverlay;
use crate::ui::{
    SingleLineInputView, display_width, fill_band, fill_rect, put_str, render_single_line_input,
};
use crate::workspace::{FocusPane, Keymap, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};

pub(super) fn render_tabline(
    buf: &mut Buffer,
    rect: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let mantle = palette.mantle_bg_color();
    let doc_bg = palette.doc_bg_color();
    fill_rect(buf, rect, mantle);

    let quick_lbl = tr(ws.lang, Key::TabQuickOpenAction);
    let qw = display_width(quick_lbl) as u16;
    let right_reserved = if rect.width > qw + 12 { qw + 3 } else { 0 };
    let tabs_right = rect.right().saturating_sub(right_reserved);

    if ws.focus == FocusPane::Center && rect.width > 0 {
        put_str(
            buf,
            rect.x,
            rect.y,
            rect.right(),
            "▍",
            Style::default()
                .fg(palette.accent_color())
                .bg(mantle)
                .add_modifier(Modifier::BOLD),
        );
    }

    let base_x = rect.x.saturating_add(2);
    let avail = tabs_right.saturating_sub(base_x);
    if !ws.tabs.is_empty() && avail > 0 {
        let labels: Vec<String> = ws
            .tabs
            .iter()
            .map(|tab| {
                let name = if tab.display_name.is_empty() {
                    tr(ws.lang, Key::TabUntitled)
                } else {
                    &tab.display_name
                };
                if tab.session.dirty {
                    format!(" {name} {} ", tr(ws.lang, Key::StatusModified))
                } else {
                    format!(" {name} ")
                }
            })
            .collect();
        let widths: Vec<u16> = labels.iter().map(|l| display_width(l) as u16).collect();
        let total_w: u16 = widths.iter().copied().sum();
        let (start, end) = if total_w <= avail {
            (0, ws.tabs.len())
        } else {
            let active = ws.active_tab.min(ws.tabs.len() - 1);
            let avail_with = |s: usize, e: usize| -> u16 {
                let left_m = if s > 0 { 2 } else { 0 };
                let right_m = if e < ws.tabs.len() { 2 } else { 0 };
                avail.saturating_sub(left_m + right_m)
            };
            let mut s = active;
            let mut e = active + 1;
            let mut used = widths[active];
            loop {
                let mut grew = false;
                if e < ws.tabs.len() && used + widths[e] <= avail_with(s, e + 1) {
                    used += widths[e];
                    e += 1;
                    grew = true;
                }
                if s > 0 && used + widths[s - 1] <= avail_with(s - 1, e) {
                    s -= 1;
                    used += widths[s];
                    grew = true;
                }
                if !grew {
                    break;
                }
            }
            (s, e)
        };
        let muted_st = Style::default().fg(palette.ink_muted_color()).bg(mantle);
        let mut x = base_x;
        if start > 0 {
            overlay.tab_prev_trigger = Some(Rect::new(x, rect.y, 1, 1));
            x = put_str(buf, x, rect.y, tabs_right, "‹ ", muted_st);
        }
        let item_right = if end < ws.tabs.len() {
            tabs_right.saturating_sub(2)
        } else {
            tabs_right
        };
        for idx in start..end {
            if x >= item_right {
                break;
            }
            let active = idx == ws.active_tab;
            let end_x = x.saturating_add(widths[idx]).min(item_right);
            let bg = if active { doc_bg } else { mantle };
            let fg = if active {
                palette.ink_primary_color()
            } else {
                palette.ink_muted_color()
            };
            fill_band(buf, x, rect.y, end_x.saturating_sub(x), bg);
            let mut st = Style::default().fg(fg).bg(bg);
            if active {
                st = st.add_modifier(Modifier::BOLD);
            }
            put_str(buf, x, rect.y, end_x, &labels[idx], st);
            overlay
                .doc_tabs
                .push((Rect::new(x, rect.y, end_x.saturating_sub(x), 1), idx));
            x = end_x;
        }
        if end < ws.tabs.len() && tabs_right > base_x {
            let arrow_x = tabs_right.saturating_sub(1);
            put_str(buf, arrow_x, rect.y, tabs_right, "›", muted_st);
            overlay.tab_next_trigger = Some(Rect::new(arrow_x, rect.y, 1, 1));
        }
    }

    if right_reserved > 0 {
        let qx = rect.right() - qw - 2;
        put_str(
            buf,
            qx,
            rect.y,
            rect.right() - 1,
            quick_lbl,
            Style::default().fg(palette.ink_muted_color()).bg(mantle),
        );
        overlay.quick_open_trigger = Some(Rect::new(qx, rect.y, qw, 1));
    }
}

pub(super) fn render_standalone_banner(
    buf: &mut Buffer,
    rect: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let mantle = palette.mantle_bg_color();
    fill_rect(buf, rect, mantle);

    let msg = tr(ws.lang, Key::StandaloneBannerLabel);
    let action = tr(ws.lang, Key::StandaloneOpenFolderAction);
    let aw = display_width(action) as u16;
    let left_limit = rect.right().saturating_sub(aw + 4);
    put_str(
        buf,
        rect.x + 2,
        rect.y,
        left_limit,
        msg,
        Style::default().fg(palette.ink_muted_color()).bg(mantle),
    );
    if rect.width > aw + 6 {
        let ax = rect.right() - aw - 2;
        put_str(
            buf,
            ax,
            rect.y,
            rect.right() - 1,
            action,
            Style::default().fg(palette.link_fg_color()).bg(mantle),
        );
        overlay.upgrade_folder_trigger = Some(Rect::new(ax, rect.y, aw, 1));
    }
}

pub(super) fn render_statusline_workspace(
    buf: &mut Buffer,
    rect: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    if rect.height == 0 {
        return;
    }
    let y = rect.y;
    let palette = &ws.palette;
    let session = ws.active_session();
    let bar_bg = palette.bar_bg_color();
    fill_rect(buf, rect, bar_bg);

    let bar_fg = Style::default().fg(palette.ink_primary_color()).bg(bar_bg);
    let bar_muted = Style::default().fg(palette.ink_muted_color()).bg(bar_bg);

    let (line_1, col_1) = session.cursor_1based_display();
    let enc = tr(ws.lang, Key::EncodingUtf8);
    let settings_lbl = tr(ws.lang, Key::StatusSettings);
    let theme_slug = palette.slug.as_ref();
    let pending_cmd = if ws.pending_ctrl_w {
        Some("^W".to_owned())
    } else if ws.pending_rail_g && matches!(ws.focus, FocusPane::Left | FocusPane::Right) {
        Some("g".to_owned())
    } else {
        (ws.keymap == Keymap::Vim && ws.vim.prompt.is_none())
            .then(|| ws.vim.pending_indicator())
            .filter(|s| !s.is_empty())
    };
    let pos_str = format!("{line_1}:{col_1}");
    let tier0 = format!("{theme_slug}  {enc}  {pos_str}  {settings_lbl} ");
    let tier1 = format!("{enc}  {pos_str}  {settings_lbl} ");
    let tier2 = format!("{pos_str}  {settings_lbl} ");
    let tier3 = format!("{pos_str} ");

    let choose_right_tier = |budget: u16| -> u8 {
        if display_width(&tier0) as u16 <= budget {
            0
        } else if display_width(&tier1) as u16 <= budget {
            1
        } else if display_width(&tier2) as u16 <= budget {
            2
        } else if display_width(&tier3) as u16 <= budget {
            3
        } else {
            4
        }
    };
    let tier_width = |t: u8| -> u16 {
        match t {
            0 => display_width(&tier0) as u16,
            1 => display_width(&tier1) as u16,
            2 => display_width(&tier2) as u16,
            3 => display_width(&tier3) as u16,
            _ => 0,
        }
    };

    let modal_open =
        ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open || ws.folder_dialog.open;
    let prompt_active = ws.keymap == Keymap::Vim
        && ws.focus == FocusPane::Center
        && !modal_open
        && ws.vim.prompt.is_some();

    let (tier, left_limit) = if prompt_active {
        let min_left = rect.width.min(16);
        let t = choose_right_tier(rect.width.saturating_sub(min_left.saturating_add(2)));
        let rw = tier_width(t);
        let lim = if rw > 0 {
            rect.right().saturating_sub(rw + 2)
        } else {
            rect.right()
        };
        (t, lim)
    } else {
        let badge_style = Style::default()
            .fg(palette.accent_on_fill_color())
            .bg(palette.accent_fill_color())
            .add_modifier(Modifier::BOLD);
        let badge = if ws.keymap == Keymap::Vim {
            format!(" {} ", tr(ws.lang, ws.vim.status_badge_key()))
        } else {
            let mode_label = match session.mode {
                Mode::Read => tr(ws.lang, Key::ModeRead),
                Mode::Edit => tr(ws.lang, Key::ModeEdit),
                Mode::Source => tr(ws.lang, Key::ModeSource),
            };
            format!(" {mode_label} ")
        };
        let mut left_x = put_str(buf, rect.x, y, rect.right(), &badge, badge_style);
        if let Some(ref pend) = pending_cmd
            && left_x + 1 < rect.right()
        {
            left_x = put_str(
                buf,
                left_x + 1,
                y,
                rect.right(),
                pend,
                Style::default()
                    .fg(palette.accent_color())
                    .bg(bar_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        let min_gap = if left_x < rect.right() { 2u16 } else { 0 };
        let budget = rect.right().saturating_sub(left_x.saturating_add(min_gap));
        let t = choose_right_tier(budget);
        let rw = tier_width(t);
        let lim = if rw > 0 {
            rect.right().saturating_sub(rw + 2)
        } else {
            rect.right()
        };
        if ws.keymap == Keymap::Vim && session.mode == Mode::Source && left_x + 1 < lim {
            left_x = put_str(
                buf,
                left_x + 1,
                y,
                lim,
                tr(ws.lang, Key::ModeSource),
                Style::default()
                    .fg(palette.accent_color())
                    .bg(bar_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        let display_name = &ws.active_tab_ref().display_name;
        if !display_name.is_empty() && left_x + 2 < lim {
            left_x = put_str(buf, left_x + 2, y, lim, display_name, bar_fg);
        }
        if session.dirty && left_x + 1 < lim {
            left_x = put_str(
                buf,
                left_x + 1,
                y,
                lim,
                tr(ws.lang, Key::StatusModified),
                Style::default().fg(palette.accent_color()).bg(bar_bg),
            );
        }
        if session.read_only && left_x + 1 < lim {
            left_x = put_str(
                buf,
                left_x + 1,
                y,
                lim,
                tr(ws.lang, Key::StatusReadOnly),
                Style::default().fg(palette.accent_color()).bg(bar_bg),
            );
        }
        if let Some(msg) = ws.toast.as_deref().filter(|m| !m.is_empty())
            && left_x + 2 < lim
        {
            put_str(buf, left_x + 2, y, lim, msg, bar_muted);
        } else if ws.toast.is_none()
            && !modal_open
            && ws.focus == FocusPane::Center
            && session.mode == Mode::Edit
            && overlay.cursor_in_collapsed_drawer
            && left_x + 2 < lim
        {
            put_str(
                buf,
                left_x + 2,
                y,
                lim,
                tr(ws.lang, Key::StatusCollapsedBlockHint),
                bar_muted,
            );
        }
        (t, lim)
    };

    if prompt_active && let Some(prompt) = ws.vim.prompt.as_ref() {
        let mut prefix_buf = [0u8; 4];
        let prefix = prompt.prefix().encode_utf8(&mut prefix_buf);
        let px = put_str(
            buf,
            rect.x + 1,
            y,
            left_limit,
            prefix,
            Style::default()
                .fg(palette.accent_color())
                .bg(bar_bg)
                .add_modifier(Modifier::BOLD),
        );
        let input_max = left_limit.saturating_sub(px);
        overlay.cursor_screen = render_single_line_input(
            buf,
            SingleLineInputView {
                x: px,
                y,
                width: input_max,
                input: &prompt.input,
                placeholder: "",
                masked: false,
                show_cursor: true,
                text_style: bar_fg,
                placeholder_style: bar_muted,
                rule_color: None,
                bg: bar_bg,
            },
        );
    }

    match tier {
        0 => {
            let rw = tier_width(0);
            let start_x = rect.right().saturating_sub(rw);
            let t_end = put_str(buf, start_x, y, rect.right(), theme_slug, bar_muted);
            overlay.status_theme_trigger =
                Some(Rect::new(start_x, y, t_end.saturating_sub(start_x), 1));
            let mid = format!("  {enc}  {pos_str}  ");
            let s_end = put_str(buf, t_end, y, rect.right(), &mid, bar_muted);
            let st_end = put_str(buf, s_end, y, rect.right(), settings_lbl, bar_muted);
            overlay.status_settings_trigger =
                Some(Rect::new(s_end, y, st_end.saturating_sub(s_end), 1));
        }
        1 => {
            let rw = tier_width(1);
            let start_x = rect.right().saturating_sub(rw);
            let mid = format!("{enc}  {pos_str}  ");
            let s_end = put_str(buf, start_x, y, rect.right(), &mid, bar_muted);
            let st_end = put_str(buf, s_end, y, rect.right(), settings_lbl, bar_muted);
            overlay.status_settings_trigger =
                Some(Rect::new(s_end, y, st_end.saturating_sub(s_end), 1));
        }
        2 => {
            let rw = tier_width(2);
            let start_x = rect.right().saturating_sub(rw);
            let mid = format!("{pos_str}  ");
            let s_end = put_str(buf, start_x, y, rect.right(), &mid, bar_muted);
            let st_end = put_str(buf, s_end, y, rect.right(), settings_lbl, bar_muted);
            overlay.status_settings_trigger =
                Some(Rect::new(s_end, y, st_end.saturating_sub(s_end), 1));
        }
        3 => {
            let rw = tier_width(3);
            let start_x = rect.right().saturating_sub(rw);
            put_str(buf, start_x, y, rect.right(), &pos_str, bar_muted);
        }
        _ => {}
    }
}
