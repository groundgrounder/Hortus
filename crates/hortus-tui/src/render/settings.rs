// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Settings modal (`Ctrl+,`) using shared radio and single-line input row helpers.

use crate::doc::Mode;
use crate::i18n::{Key, Lang, tr};
use crate::render::{RenderOverlay, SettingsClick};
use crate::theme::THEME_FAMILIES;
use crate::tty::Proto;
use crate::ui::{
    SingleLineInput, SingleLineInputView, display_width, draw_hrule, fill_rect, put_str,
    render_modal_close_action, render_single_line_input,
};
use crate::workspace::{AgentField, Keymap, SettingsProfileKind, SettingsTab, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};

struct SettingsCtx {
    label_x: u16,
    ctrl_x: u16,
    right_lim: u16,
    bg: Color,
    primary: Style,
    secondary: Style,
    muted: Style,
    accent: Style,
    link: Style,
}

impl SettingsCtx {
    fn label(&self, buf: &mut Buffer, y: u16, text: &str, focused: bool) {
        let st = if focused { self.accent } else { self.muted };
        put_str(buf, self.label_x, y, self.ctrl_x - 1, text, st);
    }

    fn radio_row(
        &self,
        buf: &mut Buffer,
        overlay: &mut RenderOverlay,
        y: u16,
        items: &[(bool, &str, SettingsClick)],
    ) {
        let mut x = self.ctrl_x;
        for &(selected, text, click) in items {
            let st = if selected {
                self.primary
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                self.muted
            };
            let end_x = put_str(buf, x, y, self.right_lim, text, st);
            overlay
                .settings_controls
                .push((Rect::new(x, y, end_x.saturating_sub(x), 1), click));
            x = end_x + 3;
            if x >= self.right_lim {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn input_field(
        &self,
        buf: &mut Buffer,
        overlay: &mut RenderOverlay,
        y: u16,
        width: u16,
        input: &SingleLineInput,
        placeholder: &str,
        masked: bool,
        editing: bool,
        rule_color: Color,
        field: AgentField,
    ) {
        if let Some(cursor) = render_single_line_input(
            buf,
            SingleLineInputView {
                x: self.ctrl_x,
                y,
                width,
                input,
                placeholder,
                masked,
                show_cursor: editing,
                text_style: self.primary,
                placeholder_style: self.muted,
                rule_color: Some(rule_color),
                bg: self.bg,
            },
        ) {
            overlay.cursor_screen = Some(cursor);
        }
        overlay.settings_controls.push((
            Rect::new(self.ctrl_x, y, width, 1),
            SettingsClick::EditField(field),
        ));
    }
}

pub(super) fn render_settings_dialog(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    if area.height <= 6
        && let Some(field) = ws.settings.editing_field
    {
        super::settings_compact::render_settings_compact_edit(buf, area, ws, field, overlay);
        return;
    }
    let desired_h = match ws.settings.tab {
        SettingsTab::Appearance => 16u16,
        SettingsTab::Agent => 17u16,
        SettingsTab::Editor => 17u16,
    };
    let w = area.width.saturating_sub(6).clamp(1, 82).min(area.width);
    let h = desired_h
        .min(area.height.saturating_sub(2).max(1))
        .min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(x, y, w, h);
    overlay.modal_rect = Some(rect);
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);

    let pad_x = if rect.width >= 24 { 3 } else { 1 };
    let label_x = rect.x.saturating_add(pad_x).min(rect.right());
    let ctrl_x = (rect.x + if rect.width >= 52 { 17 } else { 12 })
        .min(rect.right().saturating_sub(8))
        .max(label_x);
    let right_lim = rect.right().saturating_sub(pad_x).max(ctrl_x);
    let ctx = SettingsCtx {
        label_x,
        ctrl_x,
        right_lim,
        bg,
        primary: Style::default().fg(palette.ink_primary_color()).bg(bg),
        secondary: Style::default().fg(palette.ink_secondary_color()).bg(bg),
        muted: Style::default().fg(palette.ink_muted_color()).bg(bg),
        accent: Style::default().fg(palette.accent_color()).bg(bg),
        link: Style::default().fg(palette.link_fg_color()).bg(bg),
    };

    // Header: Settings + tabs + Done Esc
    let head_y = if rect.height >= 3 { y + 1 } else { y };
    let close_lbl = tr(lang, Key::DoneEscAction);
    let close_w = display_width(close_lbl) as u16;
    let close_reserve = if rect.width > close_w + 10 {
        close_w + 2
    } else {
        0
    };
    let tabs_lim = right_lim.saturating_sub(close_reserve);
    if head_y < rect.bottom() {
        let mut hx = put_str(
            buf,
            ctx.label_x,
            head_y,
            tabs_lim,
            tr(lang, Key::SettingsTitle),
            ctx.primary.add_modifier(Modifier::BOLD),
        )
        .saturating_add(3);
        for (tab, label_key) in [
            (SettingsTab::Appearance, Key::SettingsTabAppearance),
            (SettingsTab::Editor, Key::SettingsTabEditor),
            (SettingsTab::Agent, Key::SettingsTabAgent),
        ] {
            if hx >= tabs_lim {
                break;
            }
            let active = ws.settings.tab == tab;
            let st = if active {
                ctx.primary.add_modifier(Modifier::BOLD)
            } else {
                ctx.muted
            };
            let end_x = put_str(buf, hx, head_y, tabs_lim, tr(lang, label_key), st);
            let tw = end_x.saturating_sub(hx);
            overlay
                .settings_tabs
                .push((Rect::new(hx, head_y, tw, 1), tab));
            if active && tw > 0 && head_y + 1 < rect.bottom() {
                draw_hrule(buf, hx, head_y + 1, tw, palette.accent_color(), bg);
            }
            hx = end_x.saturating_add(2);
        }
        overlay.settings_close_trigger =
            render_modal_close_action(buf, rect.width, right_lim, head_y, close_lbl, 10, ctx.muted);
    }

    let body_y = y + 4;
    let foot_y = rect.bottom().saturating_sub(2);
    let show_footer = rect.height >= 6 && foot_y > head_y + 1;
    let sel = ws.settings.selected_row;
    match ws.settings.tab {
        SettingsTab::Appearance => {
            if body_y < foot_y {
                ctx.label(buf, body_y, tr(lang, Key::SettingsLabelTheme), sel == 0);
                let mut cx = ctx.ctrl_x;
                for (_id, fam_label, dark_slug, light_slug) in THEME_FAMILIES {
                    if cx >= ctx.right_lim {
                        break;
                    }
                    let selected = !ws.palette.ansi
                        && !ws.palette.slug.ends_with(".toml")
                        && (ws.palette.slug == dark_slug || ws.palette.slug == light_slug);
                    let target = if ws.palette.dark {
                        dark_slug
                    } else {
                        light_slug
                    };
                    let st = if selected {
                        ctx.primary
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                    } else {
                        ctx.muted
                    };
                    let ex = put_str(buf, cx, body_y, ctx.right_lim, fam_label, st);
                    overlay.settings_controls.push((
                        Rect::new(cx, body_y, ex.saturating_sub(cx), 1),
                        SettingsClick::SelectTheme(target),
                    ));
                    cx = ex.saturating_add(2);
                }
            }
            if body_y + 1 < foot_y {
                let ansi_st = if ws.palette.ansi {
                    ctx.primary
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    ctx.muted
                };
                let aex = put_str(
                    buf,
                    ctx.ctrl_x,
                    body_y + 1,
                    ctx.right_lim,
                    tr(lang, Key::SettingsThemeAnsi),
                    ansi_st,
                );
                overlay.settings_controls.push((
                    Rect::new(ctx.ctrl_x, body_y + 1, aex.saturating_sub(ctx.ctrl_x), 1),
                    SettingsClick::SelectTheme("ansi"),
                ));
            }
            if body_y + 3 < foot_y {
                ctx.label(
                    buf,
                    body_y + 3,
                    tr(lang, Key::SettingsLabelColorMode),
                    sel == 1,
                );
                ctx.radio_row(
                    buf,
                    overlay,
                    body_y + 3,
                    &[
                        (
                            !ws.palette.ansi && ws.palette.dark,
                            tr(lang, Key::SettingsModeDark),
                            SettingsClick::SetDarkLight(true),
                        ),
                        (
                            !ws.palette.ansi && !ws.palette.dark,
                            tr(lang, Key::SettingsModeLight),
                            SettingsClick::SetDarkLight(false),
                        ),
                    ],
                );
            }
            if body_y + 5 < foot_y {
                ctx.label(
                    buf,
                    body_y + 5,
                    tr(lang, Key::SettingsLabelCustomTheme),
                    sel == 2,
                );
                let path_display = ws
                    .config_dir
                    .as_ref()
                    .map(|d| d.join("themes/custom.toml").display().to_string())
                    .unwrap_or_else(|| tr(lang, Key::SettingsCustomThemeDefaultPath).to_owned());
                let action_lbl = tr(lang, Key::SettingsCustomizeAction);
                let action_w = display_width(action_lbl) as u16;
                let path_lim = ctx.right_lim.saturating_sub(action_w + 3).max(ctx.ctrl_x);
                put_str(
                    buf,
                    ctx.ctrl_x,
                    body_y + 5,
                    path_lim,
                    &path_display,
                    ctx.secondary,
                );
                let ax = ctx.right_lim.saturating_sub(action_w).max(ctx.ctrl_x);
                let ae = put_str(buf, ax, body_y + 5, ctx.right_lim, action_lbl, ctx.link);
                overlay.settings_controls.push((
                    Rect::new(ax, body_y + 5, ae.saturating_sub(ax), 1),
                    SettingsClick::OpenCustomTheme,
                ));
            }
            if body_y + 7 < foot_y {
                ctx.label(
                    buf,
                    body_y + 7,
                    tr(lang, Key::SettingsLabelLanguage),
                    sel == 3,
                );
                ctx.radio_row(
                    buf,
                    overlay,
                    body_y + 7,
                    &[
                        (
                            ws.lang == Lang::En,
                            tr(lang, Key::SettingsLanguageEnglish),
                            SettingsClick::SetLanguage(Lang::En),
                        ),
                        (
                            ws.lang == Lang::Zh,
                            tr(lang, Key::SettingsLanguageChinese),
                            SettingsClick::SetLanguage(Lang::Zh),
                        ),
                    ],
                );
            }
        }
        SettingsTab::Editor => {
            if body_y < foot_y {
                ctx.label(
                    buf,
                    body_y,
                    tr(lang, Key::SettingsLabelDefaultView),
                    sel == 0,
                );
                let m = ws.configured_default_mode();
                let items = if ws.keymap == Keymap::Vim {
                    vec![
                        (
                            m == Mode::Edit,
                            tr(lang, Key::ModeEdit),
                            SettingsClick::SetDefaultMode(Mode::Edit),
                        ),
                        (
                            m == Mode::Source,
                            tr(lang, Key::ModeSource),
                            SettingsClick::SetDefaultMode(Mode::Source),
                        ),
                    ]
                } else {
                    vec![
                        (
                            m == Mode::Read,
                            tr(lang, Key::ModeRead),
                            SettingsClick::SetDefaultMode(Mode::Read),
                        ),
                        (
                            m == Mode::Edit,
                            tr(lang, Key::ModeEdit),
                            SettingsClick::SetDefaultMode(Mode::Edit),
                        ),
                        (
                            m == Mode::Source,
                            tr(lang, Key::ModeSource),
                            SettingsClick::SetDefaultMode(Mode::Source),
                        ),
                    ]
                };
                ctx.radio_row(buf, overlay, body_y, &items);
            }
            if body_y + 2 < foot_y {
                ctx.label(
                    buf,
                    body_y + 2,
                    tr(lang, Key::SettingsLabelGraphics),
                    sel == 1,
                );
                ctx.radio_row(
                    buf,
                    overlay,
                    body_y + 2,
                    &[
                        (
                            ws.proto == Proto::Kitty,
                            tr(lang, Key::SettingsGraphicsImage),
                            SettingsClick::SetGraphics(Proto::Kitty),
                        ),
                        (
                            ws.proto == Proto::Ascii,
                            tr(lang, Key::SettingsGraphicsAscii),
                            SettingsClick::SetGraphics(Proto::Ascii),
                        ),
                    ],
                );
            }
            if body_y + 4 < foot_y {
                ctx.label(
                    buf,
                    body_y + 4,
                    tr(lang, Key::SettingsLabelHeadingScale),
                    sel == 2,
                );
                ctx.radio_row(
                    buf,
                    overlay,
                    body_y + 4,
                    &[
                        (
                            ws.osc66_enabled,
                            tr(lang, Key::SettingsHeadingScaled),
                            SettingsClick::SetOsc66(true),
                        ),
                        (
                            !ws.osc66_enabled,
                            tr(lang, Key::SettingsHeadingUniform),
                            SettingsClick::SetOsc66(false),
                        ),
                    ],
                );
            }
            if body_y + 6 < foot_y {
                ctx.label(
                    buf,
                    body_y + 6,
                    tr(lang, Key::SettingsLabelKeymap),
                    sel == 3,
                );
                ctx.radio_row(
                    buf,
                    overlay,
                    body_y + 6,
                    &[
                        (
                            ws.keymap == Keymap::Default,
                            tr(lang, Key::SettingsKeymapDefault),
                            SettingsClick::SetKeymap(Keymap::Default),
                        ),
                        (
                            ws.keymap == Keymap::Vim,
                            tr(lang, Key::SettingsKeymapVim),
                            SettingsClick::SetKeymap(Keymap::Vim),
                        ),
                    ],
                );
            }
            if body_y + 8 < foot_y {
                ctx.label(
                    buf,
                    body_y + 8,
                    tr(lang, Key::SettingsLabelConfigDir),
                    false,
                );
                let cfg_display = ws
                    .config_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| tr(lang, Key::SettingsConfigDirDefaultPath).to_owned());
                put_str(
                    buf,
                    ctx.ctrl_x,
                    body_y + 8,
                    ctx.right_lim,
                    &cfg_display,
                    ctx.secondary,
                );
            }
        }
        SettingsTab::Agent => {
            if body_y < foot_y {
                ctx.label(buf, body_y, tr(lang, Key::SettingsLabelProfile), sel == 0);
                render_profile_window(
                    &ctx,
                    buf,
                    overlay,
                    body_y,
                    &ws.settings.profiles,
                    ws.settings.active_profile_idx,
                );
            }

            match ws
                .settings
                .profiles
                .get(ws.settings.active_profile_idx)
                .map(|p| &p.kind)
            {
                Some(SettingsProfileKind::Cli { command }) => {
                    if body_y + 2 < foot_y {
                        ctx.label(buf, body_y + 2, tr(lang, Key::SettingsLabelCommand), false);
                        let cex = put_str(
                            buf,
                            ctx.ctrl_x,
                            body_y + 2,
                            ctx.right_lim,
                            command,
                            ctx.primary,
                        );
                        if cex + 3 < ctx.right_lim {
                            put_str(
                                buf,
                                cex + 3,
                                body_y + 2,
                                ctx.right_lim,
                                tr(lang, Key::SettingsCliHint),
                                ctx.muted,
                            );
                        }
                    }
                }
                Some(SettingsProfileKind::Api { .. }) | None => {
                    let editing_url = ws.settings.editing_field == Some(AgentField::BaseUrl);
                    if body_y + 3 < foot_y {
                        ctx.label(
                            buf,
                            body_y + 2,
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
                            body_y + 2,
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
                    let key_y = body_y + 5;
                    if key_y + 1 < foot_y {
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
                            // Wide enough to place Show / Test connection beside the key input without overlap.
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
                            let vex = put_str(
                                buf,
                                vis_x,
                                key_y,
                                tx.saturating_sub(1),
                                vis_lbl,
                                ctx.muted,
                            );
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
                            // Narrow window: full-width key input with actions on row below (if room).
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
                            let actions_y = key_y + 2;
                            if actions_y < foot_y {
                                let vex = put_str(
                                    buf,
                                    ctx.ctrl_x,
                                    actions_y,
                                    ctx.right_lim,
                                    vis_lbl,
                                    ctx.muted,
                                );
                                overlay.settings_controls.push((
                                    Rect::new(
                                        ctx.ctrl_x,
                                        actions_y,
                                        vex.saturating_sub(ctx.ctrl_x),
                                        1,
                                    ),
                                    SettingsClick::ToggleShowKey,
                                ));
                                let tx = vex.saturating_add(2);
                                if tx < ctx.right_lim {
                                    let tex = put_str(
                                        buf,
                                        tx,
                                        actions_y,
                                        ctx.right_lim,
                                        test_lbl,
                                        ctx.accent,
                                    );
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

            if body_y + 8 < foot_y {
                ctx.label(buf, body_y + 8, tr(lang, Key::SettingsLabelMcp), sel == 3);
                let mex = put_str(
                    buf,
                    ctx.ctrl_x,
                    body_y + 8,
                    ctx.right_lim,
                    tr(lang, Key::SettingsMcpReadOnly),
                    ctx.secondary,
                );
                let cx = mex.saturating_add(3);
                if cx < ctx.right_lim {
                    let cex = put_str(
                        buf,
                        cx,
                        body_y + 8,
                        ctx.right_lim,
                        tr(lang, Key::SettingsCopyMcpAction),
                        ctx.accent,
                    );
                    overlay.settings_controls.push((
                        Rect::new(cx, body_y + 8, cex.saturating_sub(cx), 1),
                        SettingsClick::CopyMcp,
                    ));
                }
            }
        }
    }

    if !show_footer {
        return;
    }
    let (foot_text, foot_st) = if let Some(fb) = ws.settings.feedback.as_deref() {
        (fb, ctx.accent)
    } else {
        let k = match ws.settings.tab {
            SettingsTab::Appearance => Key::SettingsFootAppearance,
            SettingsTab::Editor => Key::SettingsFootEditor,
            SettingsTab::Agent => Key::SettingsFootAgent,
        };
        (tr(lang, k), ctx.muted)
    };
    let open_toml = tr(lang, Key::SettingsOpenConfigToml);
    let otw = display_width(open_toml) as u16;
    let ot_x = ctx.right_lim.saturating_sub(otw);
    put_str(
        buf,
        ctx.label_x,
        foot_y,
        ot_x.saturating_sub(2),
        foot_text,
        foot_st,
    );
    let ot_end = put_str(buf, ot_x, foot_y, ctx.right_lim, open_toml, ctx.link);
    overlay.settings_controls.push((
        Rect::new(ot_x, foot_y, ot_end.saturating_sub(ot_x), 1),
        SettingsClick::OpenConfigToml,
    ));
}

fn render_profile_window(
    ctx: &SettingsCtx,
    buf: &mut Buffer,
    overlay: &mut RenderOverlay,
    y: u16,
    profiles: &[crate::workspace::SettingsAgentProfile],
    active_idx: usize,
) {
    if profiles.is_empty() {
        return;
    }
    let gap = 2u16;
    let avail = ctx.right_lim.saturating_sub(ctx.ctrl_x);
    let total_w: u16 = profiles
        .iter()
        .enumerate()
        .map(|(i, p)| display_width(&p.name) as u16 + if i > 0 { gap } else { 0 })
        .sum();
    if total_w <= avail {
        let mut x = ctx.ctrl_x;
        for (i, p) in profiles.iter().enumerate() {
            let st = if i == active_idx {
                ctx.primary
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                ctx.muted
            };
            let ex = put_str(buf, x, y, ctx.right_lim, &p.name, st);
            overlay.settings_controls.push((
                Rect::new(x, y, ex.saturating_sub(x), 1),
                SettingsClick::SelectProfile(i),
            ));
            x = ex.saturating_add(gap);
        }
        return;
    }
    let inner_budget = avail.saturating_sub(4).max(4);
    let mut start = active_idx.min(profiles.len() - 1);
    let mut end = start + 1;
    let mut used = display_width(&profiles[start].name) as u16;
    while start > 0 {
        let add = display_width(&profiles[start - 1].name) as u16 + gap;
        if used + add > inner_budget {
            break;
        }
        start -= 1;
        used += add;
    }
    while end < profiles.len() {
        let add = display_width(&profiles[end].name) as u16 + gap;
        if used + add > inner_budget {
            break;
        }
        used += add;
        end += 1;
    }
    let mut x = ctx.ctrl_x;
    if start > 0 {
        x = put_str(buf, x, y, ctx.right_lim, "‹ ", ctx.muted);
    }
    let item_right = if end < profiles.len() {
        ctx.right_lim.saturating_sub(2)
    } else {
        ctx.right_lim
    };
    for (i, p) in profiles.iter().enumerate().take(end).skip(start) {
        let st = if i == active_idx {
            ctx.primary
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            ctx.muted
        };
        let ex = put_str(buf, x, y, item_right, &p.name, st);
        overlay.settings_controls.push((
            Rect::new(x, y, ex.saturating_sub(x), 1),
            SettingsClick::SelectProfile(i),
        ));
        x = ex.saturating_add(gap);
    }
    if end < profiles.len() {
        put_str(
            buf,
            ctx.right_lim.saturating_sub(1),
            y,
            ctx.right_lim,
            "›",
            ctx.muted,
        );
    }
}
