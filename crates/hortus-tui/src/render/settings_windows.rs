// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings Agent tab body and clickable sliding windows for themes and Agent profiles.

use crate::i18n::{Key, tr};
use crate::render::settings::SettingsCtx;
use crate::render::settings_layout::{SETTINGS_STATIC_ROW, SettingsLayoutPlan};
use crate::render::{RenderOverlay, SettingsClick};
use crate::theme::THEME_FAMILIES;
use crate::ui::{display_width, put_str};
use crate::workspace::{AgentField, SettingsProfileKind, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Modifier;

pub(super) fn render_agent_body(
    buf: &mut Buffer,
    ws: &Workspace,
    plan: &SettingsLayoutPlan,
    ctx: &SettingsCtx,
    overlay: &mut RenderOverlay,
) {
    let lang = ws.lang;
    let sel = ws.settings.selected_row;
    let palette = &ws.palette;
    if let Some((y, h)) = plan.row_rect_y(0) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelProfile), sel == 0);
        overlay.settings_profile_row_rect = Some(Rect::new(plan.rect.x, y, plan.rect.width, h));
        render_profile_window(
            ctx,
            buf,
            overlay,
            y,
            &ws.settings.profiles,
            ws.settings.active_profile_idx,
        );
    }

    let active_profile = ws.settings.profiles.get(ws.settings.active_profile_idx);
    match active_profile.map(|p| &p.kind) {
        Some(SettingsProfileKind::Cli { command }) => {
            if let Some((y, _)) = plan.row_rect_y(SETTINGS_STATIC_ROW) {
                ctx.label(buf, y, tr(lang, Key::SettingsLabelCommand), false);
                let cex = put_str(buf, ctx.ctrl_x, y, ctx.right_lim, command, ctx.primary);
                if cex + 2 < ctx.right_lim {
                    let is_active =
                        active_profile.is_some_and(|p| p.id == ws.agent.selected_profile_id);
                    let suffix = if is_active {
                        format!(
                            "{} · {}",
                            tr(lang, Key::SettingsProfileActive),
                            tr(lang, Key::SettingsCliHint)
                        )
                    } else {
                        tr(lang, Key::SettingsCliHint).to_owned()
                    };
                    put_str(buf, cex + 2, y, ctx.right_lim, &suffix, ctx.muted);
                }
            }
        }
        Some(SettingsProfileKind::Api { .. }) | None => {
            let editing_url = ws.settings.editing_field == Some(AgentField::BaseUrl);
            if let Some((y, _)) = plan.row_rect_y(1) {
                ctx.label(
                    buf,
                    y,
                    tr(lang, Key::SettingsLabelBaseUrl),
                    sel == 1 || editing_url,
                );
                let field_w = ctx.right_lim.saturating_sub(ctx.ctrl_x).min(46);
                let url_rule = if editing_url {
                    palette.accent_color()
                } else {
                    palette.rule_strong_color()
                };
                ctx.input_field(
                    buf,
                    overlay,
                    y,
                    field_w,
                    &ws.settings.base_url_draft,
                    tr(lang, Key::SettingsUrlPlaceholder),
                    false,
                    editing_url,
                    url_rule,
                    AgentField::BaseUrl,
                );
            }

            let editing_key = ws.settings.editing_field == Some(AgentField::ApiKey);
            if let Some((key_y, key_h)) = plan.row_rect_y(2) {
                ctx.label(
                    buf,
                    key_y,
                    tr(lang, Key::SettingsLabelApiKey),
                    sel == 2 || editing_key,
                );
                let vis_lbl = tr(
                    lang,
                    if ws.settings.show_api_key {
                        Key::SettingsHideKeyAction
                    } else {
                        Key::SettingsShowKeyAction
                    },
                );
                let test_lbl = tr(lang, Key::SettingsTestConnectionAction);
                let vis_w = display_width(vis_lbl) as u16;
                let test_w = display_width(test_lbl) as u16;
                let actions_w = vis_w + 2 + test_w;
                let avail = ctx.right_lim.saturating_sub(ctx.ctrl_x);
                let key_rule = if editing_key {
                    palette.accent_color()
                } else {
                    palette.rule_strong_color()
                };
                if avail >= actions_w + 14 {
                    let key_w = avail.saturating_sub(actions_w + 2).clamp(12, 32);
                    ctx.input_field(
                        buf,
                        overlay,
                        key_y,
                        key_w,
                        &ws.settings.api_key_draft,
                        tr(lang, Key::SettingsKeyPlaceholder),
                        !ws.settings.show_api_key,
                        editing_key,
                        key_rule,
                        AgentField::ApiKey,
                    );
                    let tx = ctx.right_lim.saturating_sub(test_w);
                    let vis_x = tx.saturating_sub(vis_w + 2);
                    let vex = put_str(buf, vis_x, key_y, tx.saturating_sub(1), vis_lbl, ctx.muted);
                    overlay.settings_controls.push((
                        Rect::new(vis_x, key_y, vex.saturating_sub(vis_x), 1),
                        SettingsClick::ToggleShowKey,
                    ));
                    let tex = put_str(buf, tx, key_y, ctx.right_lim, test_lbl, ctx.accent);
                    overlay.settings_controls.push((
                        Rect::new(tx, key_y, tex.saturating_sub(tx), 1),
                        SettingsClick::TestConnection,
                    ));
                } else {
                    ctx.input_field(
                        buf,
                        overlay,
                        key_y,
                        avail,
                        &ws.settings.api_key_draft,
                        tr(lang, Key::SettingsKeyPlaceholder),
                        !ws.settings.show_api_key,
                        editing_key,
                        key_rule,
                        AgentField::ApiKey,
                    );
                    if key_h >= 3 {
                        let actions_y = key_y + 2;
                        let vex = put_str(
                            buf,
                            ctx.ctrl_x,
                            actions_y,
                            ctx.right_lim,
                            vis_lbl,
                            ctx.muted,
                        );
                        overlay.settings_controls.push((
                            Rect::new(ctx.ctrl_x, actions_y, vex.saturating_sub(ctx.ctrl_x), 1),
                            SettingsClick::ToggleShowKey,
                        ));
                        let tx = vex.saturating_add(2);
                        if tx < ctx.right_lim {
                            let tex =
                                put_str(buf, tx, actions_y, ctx.right_lim, test_lbl, ctx.accent);
                            overlay.settings_controls.push((
                                Rect::new(tx, actions_y, tex.saturating_sub(tx), 1),
                                SettingsClick::TestConnection,
                            ));
                        }
                    }
                }
            }
        }
    }

    if let Some((y, _)) = plan.row_rect_y(3) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelMcp), sel == 3);
        let mex = put_str(
            buf,
            ctx.ctrl_x,
            y,
            ctx.right_lim,
            tr(lang, Key::SettingsMcpReadOnly),
            ctx.secondary,
        );
        let cx = mex.saturating_add(3);
        if cx < ctx.right_lim {
            let cex = put_str(
                buf,
                cx,
                y,
                ctx.right_lim,
                tr(lang, Key::SettingsCopyMcpAction),
                ctx.accent,
            );
            overlay.settings_controls.push((
                Rect::new(cx, y, cex.saturating_sub(cx), 1),
                SettingsClick::CopyMcp,
            ));
        }
    }
}

struct WindowItem {
    label: String,
    selected: bool,
    dimmed: bool,
    click: SettingsClick,
}

fn render_window_items(
    ctx: &SettingsCtx,
    buf: &mut Buffer,
    overlay: &mut RenderOverlay,
    y: u16,
    items: &[WindowItem],
    anchor_idx: usize,
    (prev_click, next_click): (SettingsClick, SettingsClick),
) {
    if items.is_empty() {
        return;
    }
    let gap = 2u16;
    let avail = ctx.right_lim.saturating_sub(ctx.ctrl_x);
    let total_w: u16 = items
        .iter()
        .enumerate()
        .map(|(i, item)| display_width(&item.label) as u16 + if i > 0 { gap } else { 0 })
        .sum();
    if total_w <= avail {
        let mut x = ctx.ctrl_x;
        for item in items {
            let st = if item.selected {
                ctx.primary
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else if item.dimmed {
                ctx.muted
            } else {
                ctx.secondary
            };
            let ex = put_str(buf, x, y, ctx.right_lim, &item.label, st);
            if ex > x {
                overlay
                    .settings_controls
                    .push((Rect::new(x, y, ex.saturating_sub(x), 1), item.click));
            }
            x = ex.saturating_add(gap);
        }
        return;
    }

    let inner_budget = avail.saturating_sub(4).max(4);
    let mut start = anchor_idx.min(items.len() - 1);
    let mut end = start + 1;
    let mut used = display_width(&items[start].label) as u16;
    while start > 0 {
        let add = display_width(&items[start - 1].label) as u16 + gap;
        if used + add > inner_budget {
            break;
        }
        start -= 1;
        used += add;
    }
    while end < items.len() {
        let add = display_width(&items[end].label) as u16 + gap;
        if used + add > inner_budget {
            break;
        }
        used += add;
        end += 1;
    }

    let mut x = ctx.ctrl_x;
    if start > 0 {
        let ex = put_str(buf, x, y, ctx.right_lim, "‹ ", ctx.secondary);
        if ex > x {
            overlay
                .settings_controls
                .push((Rect::new(x, y, ex.saturating_sub(x), 1), prev_click));
        }
        x = ex;
    }
    let item_right = if end < items.len() {
        ctx.right_lim.saturating_sub(2)
    } else {
        ctx.right_lim
    };
    for item in items.iter().take(end).skip(start) {
        let st = if item.selected {
            ctx.primary
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else if item.dimmed {
            ctx.muted
        } else {
            ctx.secondary
        };
        let ex = put_str(buf, x, y, item_right, &item.label, st);
        if ex > x {
            overlay
                .settings_controls
                .push((Rect::new(x, y, ex.saturating_sub(x), 1), item.click));
        }
        x = ex.saturating_add(gap);
    }
    if end < items.len() {
        let ax = ctx.right_lim.saturating_sub(1);
        let ex = put_str(buf, ax, y, ctx.right_lim, "›", ctx.secondary);
        if ex > ax {
            overlay
                .settings_controls
                .push((Rect::new(ax, y, ex.saturating_sub(ax), 1), next_click));
        }
    }
}

pub(super) fn render_theme_builtin_window(
    buf: &mut Buffer,
    ws: &Workspace,
    ctx: &SettingsCtx,
    overlay: &mut RenderOverlay,
    y: u16,
) {
    let active_custom = ws.active_custom_theme_stem().is_some();
    let mut items = Vec::with_capacity(THEME_FAMILIES.len());
    let mut anchor = 0usize;
    for (idx, (_id, fam_label, dark_slug, light_slug)) in THEME_FAMILIES.iter().enumerate() {
        let selected = !ws.palette.ansi
            && !active_custom
            && (ws.palette.slug == *dark_slug || ws.palette.slug == *light_slug);
        if selected {
            anchor = idx;
        }
        let target = if ws.palette.dark {
            *dark_slug
        } else {
            *light_slug
        };
        items.push(WindowItem {
            label: (*fam_label).to_owned(),
            selected,
            dimmed: true,
            click: SettingsClick::SelectTheme(target),
        });
    }
    render_window_items(
        ctx,
        buf,
        overlay,
        y,
        &items,
        anchor,
        (SettingsClick::PrevTheme, SettingsClick::NextTheme),
    );
}

pub(super) fn render_theme_secondary_window(
    buf: &mut Buffer,
    ws: &Workspace,
    ctx: &SettingsCtx,
    overlay: &mut RenderOverlay,
    y: u16,
) {
    let active_custom = ws.active_custom_theme_stem();
    let mut items = Vec::with_capacity(1 + ws.custom_theme_stems.len());
    let mut anchor = 0usize;
    items.push(WindowItem {
        label: tr(ws.lang, Key::SettingsThemeAnsi).to_owned(),
        selected: ws.palette.ansi,
        dimmed: true,
        click: SettingsClick::SelectTheme("ansi"),
    });
    for (idx, stem) in ws.custom_theme_stems.iter().enumerate() {
        let selected = active_custom
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(stem));
        if selected {
            anchor = idx + 1;
        }
        items.push(WindowItem {
            label: stem.clone(),
            selected,
            dimmed: false,
            click: SettingsClick::SelectCustomTheme(idx),
        });
    }
    render_window_items(
        ctx,
        buf,
        overlay,
        y,
        &items,
        anchor,
        (SettingsClick::PrevTheme, SettingsClick::NextTheme),
    );
}

fn render_profile_window(
    ctx: &SettingsCtx,
    buf: &mut Buffer,
    overlay: &mut RenderOverlay,
    y: u16,
    profiles: &[crate::workspace::SettingsAgentProfile],
    active_idx: usize,
) {
    let items: Vec<WindowItem> = profiles
        .iter()
        .enumerate()
        .map(|(i, p)| WindowItem {
            label: p.name.clone(),
            selected: i == active_idx,
            dimmed: !p.configured,
            click: SettingsClick::SelectProfile(i),
        })
        .collect();
    render_window_items(
        ctx,
        buf,
        overlay,
        y,
        &items,
        active_idx,
        (SettingsClick::PrevProfile, SettingsClick::NextProfile),
    );
}
