// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared pure layout plan for the Settings modal so rendering and keyboard routing agree on
//! visible rows across every terminal size (`144x42` through `30x12`).

use crate::i18n::{Key, tr};
use crate::ui::display_width;
use crate::workspace::{SettingsProfileKind, SettingsTab, Workspace};
use ratatui_core::layout::Rect;

pub const SETTINGS_STATIC_ROW: usize = usize::MAX;

#[derive(Clone, Debug)]
pub struct SettingsVisibleItem {
    pub row_id: usize,
    pub y: u16,
    pub height: u16,
}

#[derive(Clone, Debug)]
pub struct SettingsLayoutPlan {
    pub rect: Rect,
    pub pad_x: u16,
    pub label_x: u16,
    pub ctrl_x: u16,
    pub right_lim: u16,
    pub head_y: u16,
    pub tabs_y: u16,
    pub two_line_header: bool,
    pub body_y: u16,
    pub foot_y: u16,
    pub show_footer: bool,
    pub has_more_above: bool,
    pub has_more_below: bool,
    pub items: Vec<SettingsVisibleItem>,
    pub all_interactive_rows: Vec<usize>,
}

impl SettingsLayoutPlan {
    pub fn row_rect_y(&self, row_id: usize) -> Option<(u16, u16)> {
        self.items
            .iter()
            .find(|item| item.row_id == row_id)
            .map(|item| (item.y, item.height))
    }

    pub fn is_row_visible(&self, row_id: usize) -> bool {
        self.items.iter().any(|item| item.row_id == row_id)
    }

    pub fn visible_interactive_rows(&self) -> Vec<usize> {
        self.items
            .iter()
            .filter(|item| item.row_id != SETTINGS_STATIC_ROW)
            .map(|item| item.row_id)
            .collect()
    }
}

pub fn settings_tab_rows(ws: &Workspace, ctrl_width: u16) -> Vec<(usize, u16, u16)> {
    match ws.settings.tab {
        SettingsTab::Appearance => vec![(0, 2, 1), (1, 1, 1), (2, 1, 1), (3, 1, 0)],
        SettingsTab::Editor => vec![
            (0, 1, 1),
            (1, 1, 1),
            (2, 1, 1),
            (3, 1, 1),
            (SETTINGS_STATIC_ROW, 1, 0),
        ],
        SettingsTab::Agent => {
            let is_cli = matches!(
                ws.settings
                    .profiles
                    .get(ws.settings.active_profile_idx)
                    .map(|p| &p.kind),
                Some(SettingsProfileKind::Cli { .. })
            );
            if is_cli {
                vec![(0, 1, 1), (SETTINGS_STATIC_ROW, 1, 1), (3, 1, 0)]
            } else {
                let lang = ws.lang;
                let vis_w = display_width(tr(lang, Key::SettingsShowKeyAction))
                    .max(display_width(tr(lang, Key::SettingsHideKeyAction)))
                    as u16;
                let test_w = display_width(tr(lang, Key::SettingsTestConnectionAction)) as u16;
                let key_h = if ctrl_width >= vis_w + 2 + test_w + 14 {
                    2
                } else {
                    3
                };
                vec![(0, 1, 1), (1, 2, 1), (2, key_h, 1), (3, 1, 0)]
            }
        }
    }
}

/// Computes the exact modal geometry and visible rows for `area` and `ws.settings.scroll_offset`.
pub fn settings_layout_plan(area: Rect, ws: &Workspace) -> SettingsLayoutPlan {
    let desired_h = match ws.settings.tab {
        SettingsTab::Appearance => 16u16,
        SettingsTab::Agent | SettingsTab::Editor => 17u16,
    };
    let margin_x = if area.width < 40 { 2 } else { 6 };
    let w = area
        .width
        .saturating_sub(margin_x)
        .clamp(1, 82)
        .min(area.width);
    let h = desired_h
        .min(area.height.saturating_sub(2).max(1))
        .min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(x, y, w, h);

    let pad_x = if rect.width >= 40 {
        3
    } else if rect.width >= 20 {
        1
    } else {
        0
    };
    let label_x = rect.x.saturating_add(pad_x).min(rect.right());
    let label_col = if rect.width >= 52 {
        14
    } else if rect.width >= 36 {
        11
    } else {
        9
    };
    let ctrl_x = label_x
        .saturating_add(label_col)
        .min(rect.right().saturating_sub(8))
        .max(label_x);
    let right_lim = rect.right().saturating_sub(pad_x).max(ctrl_x);

    let head_y = if rect.height >= 3 { y + 1 } else { y };
    let lang = ws.lang;
    let close_lbl = tr(lang, Key::DoneEscAction);
    let close_w = display_width(close_lbl) as u16;
    let title_w = display_width(tr(lang, Key::SettingsTitle)) as u16;
    let tabs_min_w = display_width(tr(lang, Key::SettingsTabAppearance)) as u16
        + display_width(tr(lang, Key::SettingsTabEditor)) as u16
        + display_width(tr(lang, Key::SettingsTabAgent)) as u16
        + 4;
    let single_line_needed = title_w + 3 + tabs_min_w + 2 + close_w;
    let inner_w = right_lim.saturating_sub(label_x);
    let two_line_header = rect.height >= 6 && inner_w < single_line_needed;
    let tabs_y = if two_line_header { head_y + 1 } else { head_y };

    let foot_y = rect.bottom().saturating_sub(2);
    let show_footer = rect.height >= 6 && foot_y > tabs_y + 1;
    let body_y = if two_line_header { tabs_y + 2 } else { y + 4 }.min(if show_footer {
        foot_y
    } else {
        rect.bottom()
    });
    let body_bottom = if show_footer { foot_y } else { rect.bottom() };
    let body_h = body_bottom.saturating_sub(body_y);

    let ctrl_width = right_lim.saturating_sub(ctrl_x);
    let specs = settings_tab_rows(ws, ctrl_width);
    let all_interactive_rows: Vec<usize> = specs
        .iter()
        .filter(|(id, _, _)| *id != SETTINGS_STATIC_ROW)
        .map(|(id, _, _)| *id)
        .collect();

    let spacious_h: u16 = specs
        .iter()
        .enumerate()
        .map(|(i, (_, h, gap))| *h + if i + 1 < specs.len() { *gap } else { 0 })
        .sum();
    let use_gaps = body_h >= spacious_h;

    let start_idx = ws.settings.scroll_offset.min(specs.len().saturating_sub(1));
    let mut items = Vec::new();
    let mut cy = body_y;
    let mut last_rendered_idx = start_idx;
    for (idx, &(row_id, row_h, gap)) in specs.iter().enumerate().skip(start_idx) {
        if cy.saturating_add(row_h) > body_bottom {
            break;
        }
        items.push(SettingsVisibleItem {
            row_id,
            y: cy,
            height: row_h,
        });
        last_rendered_idx = idx;
        cy = cy.saturating_add(row_h);
        if use_gaps {
            cy = cy.saturating_add(gap);
        }
    }
    let has_more_above = start_idx > 0;
    let has_more_below = !items.is_empty() && last_rendered_idx + 1 < specs.len();

    SettingsLayoutPlan {
        rect,
        pad_x,
        label_x,
        ctrl_x,
        right_lim,
        head_y,
        tabs_y,
        two_line_header,
        body_y,
        foot_y,
        show_footer,
        has_more_above,
        has_more_below,
        items,
        all_interactive_rows,
    }
}

/// Ensures `target_row` is scrolled into view for the given viewport dimensions.
pub fn ensure_settings_row_visible(ws: &mut Workspace, target_row: usize) {
    let area = Rect::new(0, 0, ws.last_frame_width, ws.last_frame_height);
    if area.width == 0 || area.height == 0 {
        return;
    }
    let plan = settings_layout_plan(area, ws);
    if plan.is_row_visible(target_row) {
        return;
    }
    let ctrl_width = plan.right_lim.saturating_sub(plan.ctrl_x);
    let specs = settings_tab_rows(ws, ctrl_width);
    let Some(target_idx) = specs.iter().position(|(id, _, _)| *id == target_row) else {
        return;
    };
    if target_idx < ws.settings.scroll_offset {
        ws.settings.scroll_offset = target_idx;
        return;
    }
    for start in (ws.settings.scroll_offset + 1)..=target_idx {
        ws.settings.scroll_offset = start;
        if settings_layout_plan(area, ws).is_row_visible(target_row) {
            return;
        }
    }
    ws.settings.scroll_offset = target_idx;
}
