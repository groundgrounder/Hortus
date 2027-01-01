// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Left and right workspace rails with unified sliding viewport selection.

use crate::i18n::{Key, tr};
use crate::render::RenderOverlay;
use crate::render::agent_rail::render_agent_rail;
use crate::ui::{
    SelectableList, SingleLineInputView, display_width, fill_band, fill_rect, put_str,
    render_single_line_input,
};
use crate::workspace::{DiffPreviewKind, FocusPane, LeftTab, RightTab, TabKind, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};

pub(super) fn render_left_rail(
    buf: &mut Buffer,
    rect: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);
    if rect.height == 0 {
        return;
    }

    let focused = ws.focus == FocusPane::Left;
    if focused {
        put_str(
            buf,
            rect.x,
            rect.y,
            rect.right(),
            "▍",
            Style::default()
                .fg(palette.accent_color())
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        );
    }
    let mut tx = rect.x + 2;
    for (tab, key) in [
        (LeftTab::Files, Key::LeftTabFiles),
        (LeftTab::Search, Key::LeftTabSearch),
        (LeftTab::Tags, Key::LeftTabTags),
    ] {
        let label = tr(ws.lang, key);
        let active = ws.left_tab == tab;
        let st = Style::default()
            .fg(if active {
                palette.accent_color()
            } else {
                palette.ink_muted_color()
            })
            .bg(bg)
            .add_modifier(if active {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
        let end_x = put_str(buf, tx, rect.y, rect.right() - 1, label, st);
        overlay
            .left_tabs
            .push((Rect::new(tx, rect.y, end_x.saturating_sub(tx), 1), tab));
        tx = end_x + 2;
    }

    let body_y = rect.y + 2;
    if body_y >= rect.bottom() {
        return;
    }
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let right_lim = rect.right() - 1;
    let modal_open = ws.settings.open || ws.quick_open.open || ws.diagram_viewer.open;

    match ws.left_tab {
        LeftTab::Files => {
            let head_y = rect.y + 1;
            let folder = ws.folder_name();
            put_str(buf, rect.x + 2, head_y, right_lim, &folder, muted);
            if let Some(tag) = ws.active_tag_filter.as_deref() {
                let clear = format!("{} #{tag}", tr(ws.lang, Key::TagFilterClear));
                let cw = display_width(&clear) as u16;
                if rect.width > cw + 6 {
                    let cx = rect.right() - cw - 1;
                    put_str(
                        buf,
                        cx,
                        head_y,
                        right_lim,
                        &clear,
                        Style::default().fg(palette.link_fg_color()).bg(bg),
                    );
                    overlay.clear_tag_rect = Some(Rect::new(cx, head_y, cw, 1));
                }
            }
            let files = ws.filtered_files();
            if files.is_empty() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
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
            let max_rows = rect.bottom().saturating_sub(body_y) as usize;
            let window = SelectableList::window(ws.left_selected, files.len(), max_rows);
            for (dy, idx) in window.enumerate() {
                let rel = &files[idx];
                let ry = body_y + dy as u16;
                let is_active = rel == active_rel;
                let is_cursor = focused && idx == ws.left_selected;
                let row_bg = if is_active || is_cursor {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if is_active || is_cursor {
                    fill_band(buf, rect.x, ry, rect.width, row_bg);
                }
                let st = Style::default()
                    .fg(if is_active || is_cursor {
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
                put_str(buf, rect.x + 2, ry, right_lim, rel, st);
                overlay
                    .left_rows
                    .push((Rect::new(rect.x, ry, rect.width, 1), idx));
            }
        }
        LeftTab::Search => {
            let prompt_y = rect.y + 1;
            let glyph_st = if focused && !modal_open {
                accent.add_modifier(Modifier::BOLD)
            } else {
                muted
            };
            let gx = put_str(buf, rect.x + 2, prompt_y, right_lim, "/ ", glyph_st);
            let avail_w = right_lim.saturating_sub(gx);
            overlay.search_input_rect = Some(Rect::new(
                rect.x + 2,
                prompt_y,
                right_lim.saturating_sub(rect.x + 2),
                1,
            ));
            if let Some(cursor) = render_single_line_input(
                buf,
                SingleLineInputView {
                    x: gx,
                    y: prompt_y,
                    width: avail_w,
                    input: &ws.search_query,
                    placeholder: tr(ws.lang, Key::SearchPlaceholder),
                    masked: false,
                    show_cursor: focused && !modal_open,
                    text_style: primary,
                    placeholder_style: muted,
                    rule_color: None,
                    bg,
                },
            ) {
                overlay.cursor_screen = Some(cursor);
            }
            if ws.search_hits.is_empty() {
                if !ws.search_query.as_str().trim().is_empty() {
                    put_str(
                        buf,
                        rect.x + 2,
                        body_y + 1,
                        right_lim,
                        tr(ws.lang, Key::SearchEmpty),
                        muted,
                    );
                }
                return;
            }
            let list_y = body_y + 1;
            let max_rows = rect.bottom().saturating_sub(list_y) as usize;
            let item_h = if max_rows >= 2 { 2 } else { 1 };
            let heights = vec![item_h; ws.search_hits.len()];
            let window = SelectableList::window_from_heights(ws.left_selected, &heights, max_rows);
            let mut ry = list_y;
            for idx in window {
                if ry >= rect.bottom() {
                    break;
                }
                let hit = &ws.search_hits[idx];
                let selected = focused && idx == ws.left_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, rect.x, ry, rect.width, row_bg);
                }
                let cnt = format!("{}", hit.count);
                let cw = display_width(&cnt) as u16;
                put_str(
                    buf,
                    rect.x + 2,
                    ry,
                    right_lim.saturating_sub(cw + 1),
                    &hit.path,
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
                put_str(
                    buf,
                    right_lim.saturating_sub(cw),
                    ry,
                    right_lim,
                    &cnt,
                    Style::default()
                        .fg(if selected {
                            palette.muted_on_active_bg_color()
                        } else {
                            palette.ink_muted_color()
                        })
                        .bg(row_bg),
                );
                let hit_h = if ry + 1 < rect.bottom() {
                    put_str(
                        buf,
                        rect.x + 2,
                        ry + 1,
                        right_lim,
                        hit.snippet.trim(),
                        Style::default().fg(palette.ink_muted_color()).bg(bg),
                    );
                    2
                } else {
                    1
                };
                overlay
                    .left_rows
                    .push((Rect::new(rect.x, ry, rect.width, hit_h), idx));
                ry += hit_h;
            }
        }
        LeftTab::Tags => {
            let tags = ws.tags();
            if tags.is_empty() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
                    right_lim,
                    tr(ws.lang, Key::TagsEmpty),
                    muted,
                );
                return;
            }
            let max_rows = rect.bottom().saturating_sub(body_y) as usize;
            let window = SelectableList::window(ws.left_selected, tags.len(), max_rows);
            for (dy, idx) in window.enumerate() {
                let item = &tags[idx];
                let ry = body_y + dy as u16;
                let active = ws.active_tag_filter.as_deref() == Some(item.tag.as_str());
                let selected = focused && idx == ws.left_selected;
                let row_bg = if active || selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if active || selected {
                    fill_band(buf, rect.x, ry, rect.width, row_bg);
                }
                let label = format!("#{}", item.raw);
                let cnt = format!("{}", item.count);
                let cw = display_width(&cnt) as u16;
                put_str(
                    buf,
                    rect.x + 2,
                    ry,
                    right_lim.saturating_sub(cw + 1),
                    &label,
                    Style::default()
                        .fg(if active || selected {
                            palette.ink_primary_color()
                        } else {
                            palette.ink_secondary_color()
                        })
                        .bg(row_bg)
                        .add_modifier(if active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                );
                put_str(
                    buf,
                    right_lim.saturating_sub(cw),
                    ry,
                    right_lim,
                    &cnt,
                    Style::default()
                        .fg(if active || selected {
                            palette.muted_on_active_bg_color()
                        } else {
                            palette.ink_muted_color()
                        })
                        .bg(row_bg),
                );
                overlay
                    .left_rows
                    .push((Rect::new(rect.x, ry, rect.width, 1), idx));
            }
        }
    }
}

pub(super) fn render_right_rail(
    buf: &mut Buffer,
    rect: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);
    if rect.height == 0 {
        return;
    }

    let focused = ws.focus == FocusPane::Right;
    if focused {
        put_str(
            buf,
            rect.x,
            rect.y,
            rect.right(),
            "▍",
            Style::default()
                .fg(palette.accent_color())
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        );
    }
    let tabs = [
        (RightTab::Outline, Key::RightTabOutline),
        (RightTab::Backlinks, Key::RightTabBacklinks),
        (RightTab::Changes, Key::RightTabChanges),
        (RightTab::Agent, Key::RightTabAgent),
    ];
    let gap = if rect.width >= 37 { 2u16 } else { 1u16 };
    let right_lim = rect.right().saturating_sub(1);
    let tx_start = rect.x.saturating_add(2);
    let avail = right_lim.saturating_sub(tx_start);
    let total_w: u16 = tabs
        .iter()
        .enumerate()
        .map(|(i, &(_, key))| display_width(tr(ws.lang, key)) as u16 + if i > 0 { gap } else { 0 })
        .sum();
    let (win_start, win_end) = if total_w <= avail || rect.width >= 34 {
        (0usize, tabs.len())
    } else {
        let active_idx = tabs
            .iter()
            .position(|&(t, _)| t == ws.right_tab)
            .unwrap_or(0);
        let mut s = active_idx;
        let mut e = active_idx + 1;
        let mut used = display_width(tr(ws.lang, tabs[active_idx].1)) as u16;
        let reserve = |start: usize, end: usize| {
            let left = if start > 0 { 1u16 } else { 0 };
            let right = if end < tabs.len() { 1u16 } else { 0 };
            left + right
        };
        loop {
            let mut grew = false;
            if e < tabs.len() {
                let add = display_width(tr(ws.lang, tabs[e].1)) as u16 + gap;
                let r = reserve(s, e + 1);
                if used + add + r <= avail {
                    used += add;
                    e += 1;
                    grew = true;
                }
            }
            if s > 0 {
                let add = display_width(tr(ws.lang, tabs[s - 1].1)) as u16 + gap;
                let r = reserve(s - 1, e);
                if used + add + r <= avail {
                    used += add;
                    s -= 1;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        (s, e)
    };
    let mut tx = tx_start;
    if win_start > 0 && tx < right_lim {
        let arrow_x = rect.x.saturating_add(1);
        tx = put_str(
            buf,
            arrow_x,
            rect.y,
            right_lim,
            "‹",
            Style::default().fg(palette.ink_muted_color()).bg(bg),
        );
        overlay.right_tab_prev_trigger = Some(Rect::new(arrow_x, rect.y, 1, 1));
    }
    let tab_lim = if win_end < tabs.len() {
        right_lim.saturating_sub(1)
    } else {
        right_lim
    };
    for &(tab, key) in &tabs[win_start..win_end] {
        let label = tr(ws.lang, key);
        let active = ws.right_tab == tab;
        let st = Style::default()
            .fg(if active {
                palette.accent_color()
            } else {
                palette.ink_muted_color()
            })
            .bg(bg)
            .add_modifier(if active {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
        let end_x = put_str(buf, tx, rect.y, tab_lim, label, st);
        overlay
            .right_tabs
            .push((Rect::new(tx, rect.y, end_x.saturating_sub(tx), 1), tab));
        tx = end_x.saturating_add(gap);
    }
    if win_end < tabs.len() && right_lim < rect.right() {
        let arrow_x = right_lim.saturating_sub(1);
        put_str(
            buf,
            arrow_x,
            rect.y,
            right_lim,
            "›",
            Style::default().fg(palette.ink_muted_color()).bg(bg),
        );
        overlay.right_tab_next_trigger = Some(Rect::new(arrow_x, rect.y, 1, 1));
    }

    let body_y = rect.y + 2;
    if body_y >= rect.bottom() {
        return;
    }
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let link = Style::default().fg(palette.link_fg_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let right_lim = rect.right() - 1;
    let max_rows = rect.bottom().saturating_sub(body_y) as usize;

    match ws.right_tab {
        RightTab::Outline => {
            let items = ws.outline_items();
            if items.is_empty() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
                    right_lim,
                    tr(ws.lang, Key::OutlineEmpty),
                    muted,
                );
                return;
            }
            let window = SelectableList::window(ws.right_selected, items.len(), max_rows);
            for (dy, idx) in window.enumerate() {
                let item = &items[idx];
                let ry = body_y + dy as u16;
                let selected = focused && idx == ws.right_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, rect.x, ry, rect.width, row_bg);
                }
                let indent = (item.level.saturating_sub(1) as u16).min(4) * 2;
                let st = Style::default()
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
                    });
                put_str(buf, rect.x + 2 + indent, ry, right_lim, &item.title, st);
                overlay
                    .right_rows
                    .push((Rect::new(rect.x, ry, rect.width, 1), idx));
            }
        }
        RightTab::Backlinks => {
            let items = ws.backlinks();
            if items.is_empty() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
                    right_lim,
                    tr(ws.lang, Key::BacklinksEmpty),
                    muted,
                );
                return;
            }
            let last = items.len().saturating_sub(1);
            let heights: Vec<usize> = (0..items.len())
                .map(|i| {
                    let row_h = if max_rows >= 2 { 2 } else { 1 };
                    if i < last { row_h + 1 } else { row_h }
                })
                .collect();
            let window = SelectableList::window_from_heights(ws.right_selected, &heights, max_rows);
            let mut ry = body_y;
            for idx in window {
                if ry >= rect.bottom() {
                    break;
                }
                let item = &items[idx];
                let selected = focused && idx == ws.right_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, rect.x, ry, rect.width, row_bg);
                }
                let line_tag = format!(" :{}", item.line + 1);
                let lw = display_width(&line_tag) as u16;
                let sx = put_str(
                    buf,
                    rect.x + 2,
                    ry,
                    right_lim.saturating_sub(lw),
                    &item.source,
                    link.bg(row_bg),
                );
                put_str(
                    buf,
                    sx,
                    ry,
                    right_lim,
                    &line_tag,
                    Style::default()
                        .fg(if selected {
                            palette.muted_on_active_bg_color()
                        } else {
                            palette.ink_muted_color()
                        })
                        .bg(row_bg),
                );
                let row_h = if ry + 1 < rect.bottom() {
                    put_str(
                        buf,
                        rect.x + 2,
                        ry + 1,
                        right_lim,
                        item.snippet.trim(),
                        secondary,
                    );
                    2
                } else {
                    1
                };
                overlay
                    .right_rows
                    .push((Rect::new(rect.x, ry, rect.width, row_h), idx));
                ry += row_h + 1;
            }
        }
        RightTab::Changes => {
            if ws.history_snapshot_pending() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
                    right_lim,
                    tr(ws.lang, Key::ChangesPreparing),
                    muted,
                );
                return;
            }
            if ws.history_session_id.is_none() {
                let msg = ws.history_note.unwrap_or(if ws.history_store.is_some() {
                    Key::ChangesIdleHint
                } else {
                    Key::ChangesUnavailable
                });
                put_str(buf, rect.x + 2, body_y, right_lim, tr(ws.lang, msg), muted);
                return;
            }
            if ws.changes_refresh_pending() && ws.changes.is_empty() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
                    right_lim,
                    tr(ws.lang, Key::ChangesRefreshing),
                    muted,
                );
                return;
            }
            if ws.changes.is_empty() {
                put_str(
                    buf,
                    rect.x + 2,
                    body_y,
                    right_lim,
                    tr(ws.lang, Key::ChangesEmpty),
                    muted,
                );
                return;
            }
            let last = ws.changes.len().saturating_sub(1);
            let heights: Vec<usize> = ws
                .changes
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let h = 1 + item.preview_lines.len();
                    if i < last { h + 1 } else { h }
                })
                .collect();
            let window = SelectableList::window_from_heights(ws.right_selected, &heights, max_rows);
            let restore_lbl = tr(ws.lang, Key::ChangesRestoreAction);
            let rw = display_width(restore_lbl) as u16;
            let mut ry = body_y;
            for idx in window {
                if ry >= rect.bottom() {
                    break;
                }
                let item = &ws.changes[idx];
                let selected = focused && idx == ws.right_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, rect.x, ry, rect.width, row_bg);
                }
                let stat = match (item.add_count, item.del_count) {
                    (0, 0) => String::new(),
                    (a, 0) => format!(" +{a}"),
                    (0, d) => format!(" -{d}"),
                    (a, d) => format!(" +{a} -{d}"),
                };
                let restore_x = right_lim.saturating_sub(rw);
                let px = put_str(
                    buf,
                    rect.x + 2,
                    ry,
                    restore_x.saturating_sub(2),
                    item.entry.display_path(),
                    primary.bg(row_bg).add_modifier(Modifier::BOLD),
                );
                if !stat.is_empty() && px + 1 < restore_x {
                    put_str(
                        buf,
                        px,
                        ry,
                        restore_x.saturating_sub(1),
                        &stat,
                        Style::default()
                            .fg(if selected {
                                palette.muted_on_active_bg_color()
                            } else {
                                palette.ink_muted_color()
                            })
                            .bg(row_bg),
                    );
                }
                put_str(
                    buf,
                    restore_x,
                    ry,
                    right_lim,
                    restore_lbl,
                    if selected {
                        accent.bg(row_bg)
                    } else {
                        muted.bg(row_bg)
                    },
                );
                overlay
                    .restore_buttons
                    .push((Rect::new(restore_x, ry, rw, 1), idx));
                overlay.right_rows.push((
                    Rect::new(rect.x, ry, restore_x.saturating_sub(rect.x), 1),
                    idx,
                ));
                ry += 1;

                for line in &item.preview_lines {
                    if ry >= rect.bottom() {
                        break;
                    }
                    let (fg, lbg) = match line.kind {
                        DiffPreviewKind::Added => (palette.add_fg_color(), palette.add_bg_color()),
                        DiffPreviewKind::Removed => {
                            (palette.del_fg_color(), palette.del_bg_color())
                        }
                    };
                    let band_x = rect.x + 2;
                    let band_w = right_lim.saturating_sub(band_x);
                    fill_band(buf, band_x, ry, band_w, lbg);
                    put_str(
                        buf,
                        band_x + 1,
                        ry,
                        right_lim,
                        &line.text,
                        Style::default().fg(fg).bg(lbg),
                    );
                    ry += 1;
                }
                ry += 1;
            }
        }
        RightTab::Agent => {
            render_agent_rail(
                buf,
                rect,
                body_y,
                &ws.agent,
                focused,
                ws.settings.open || ws.quick_open.open || ws.diagram_viewer.open,
                ws.lang,
                palette,
                overlay,
            );
        }
    }
}
