// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Settings modal (`Ctrl+,`) using shared layout planning, header tabs, and radio rows.

use crate::doc::Mode;
use crate::i18n::{Key, Lang, tr};
use crate::render::settings_layout::{
    SETTINGS_STATIC_ROW, SettingsLayoutPlan, settings_layout_plan,
};
use crate::render::settings_windows::{
    render_agent_body, render_theme_builtin_window, render_theme_secondary_window,
};
use crate::render::{RenderOverlay, SettingsClick};
use crate::tty::Proto;
use crate::ui::{
    SingleLineInput, SingleLineInputView, display_width, draw_hrule, fill_rect,
    middle_truncate_path, put_str, render_modal_close_action, render_single_line_input,
};
use crate::workspace::{AgentField, Keymap, SettingsTab, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};

pub(super) struct SettingsCtx {
    pub(super) label_x: u16,
    pub(super) ctrl_x: u16,
    pub(super) right_lim: u16,
    pub(super) bg: Color,
    pub(super) primary: Style,
    pub(super) secondary: Style,
    pub(super) muted: Style,
    pub(super) accent: Style,
    pub(super) link: Style,
}

impl SettingsCtx {
    pub(super) fn label(&self, buf: &mut Buffer, y: u16, text: &str, focused: bool) {
        let st = if focused { self.accent } else { self.muted };
        put_str(
            buf,
            self.label_x,
            y,
            self.ctrl_x.saturating_sub(1),
            text,
            st,
        );
    }

    fn radio_row(
        &self,
        buf: &mut Buffer,
        overlay: &mut RenderOverlay,
        y: u16,
        items: &[(bool, &str, SettingsClick)],
    ) {
        let gap = if self.right_lim.saturating_sub(self.ctrl_x) >= 20 {
            3
        } else {
            1
        };
        let mut x = self.ctrl_x;
        for &(selected, text, click) in items {
            let st = if selected {
                self.primary
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                self.muted
            };
            let end_x = put_str(buf, x, y, self.right_lim, text, st);
            if end_x > x {
                overlay
                    .settings_controls
                    .push((Rect::new(x, y, end_x.saturating_sub(x), 1), click));
            }
            x = end_x.saturating_add(gap);
            if x >= self.right_lim {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn input_field(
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

    let plan = settings_layout_plan(area, ws);
    let rect = plan.rect;
    overlay.modal_rect = Some(rect);
    overlay.settings_body_rect = Some(Rect::new(
        rect.x,
        plan.body_y,
        rect.width,
        plan.foot_y.saturating_sub(plan.body_y),
    ));
    overlay.settings_visible_rows = plan.visible_interactive_rows();

    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);
    let ctx = SettingsCtx {
        label_x: plan.label_x,
        ctrl_x: plan.ctrl_x,
        right_lim: plan.right_lim,
        bg,
        primary: Style::default().fg(palette.ink_primary_color()).bg(bg),
        secondary: Style::default().fg(palette.ink_secondary_color()).bg(bg),
        muted: Style::default().fg(palette.ink_muted_color()).bg(bg),
        accent: Style::default().fg(palette.accent_color()).bg(bg),
        link: Style::default().fg(palette.link_fg_color()).bg(bg),
    };

    render_header(buf, ws, &plan, &ctx, overlay);
    match ws.settings.tab {
        SettingsTab::Appearance => render_appearance_body(buf, ws, &plan, &ctx, overlay),
        SettingsTab::Editor => render_editor_body(buf, ws, &plan, &ctx, overlay),
        SettingsTab::Agent => render_agent_body(buf, ws, &plan, &ctx, overlay),
    }

    if !plan.show_footer {
        return;
    }
    if plan.has_more_above || plan.has_more_below {
        let ind = match (plan.has_more_above, plan.has_more_below) {
            (true, true) => "↑↓",
            (true, false) => "↑",
            (false, true) => "↓",
            (false, false) => "",
        };
        let iw = display_width(ind) as u16;
        if plan.right_lim > plan.label_x + iw {
            put_str(
                buf,
                plan.right_lim.saturating_sub(iw),
                plan.body_y.saturating_sub(1),
                plan.right_lim,
                ind,
                ctx.muted,
            );
        }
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
    let ot_x = ctx.right_lim.saturating_sub(otw).max(ctx.label_x);
    if ot_x > ctx.label_x + 2 {
        put_str(
            buf,
            ctx.label_x,
            plan.foot_y,
            ot_x.saturating_sub(2),
            foot_text,
            foot_st,
        );
    }
    let ot_end = put_str(buf, ot_x, plan.foot_y, ctx.right_lim, open_toml, ctx.link);
    if ot_end > ot_x {
        overlay.settings_controls.push((
            Rect::new(ot_x, plan.foot_y, ot_end.saturating_sub(ot_x), 1),
            SettingsClick::OpenConfigToml,
        ));
    }
}

fn render_header(
    buf: &mut Buffer,
    ws: &Workspace,
    plan: &SettingsLayoutPlan,
    ctx: &SettingsCtx,
    overlay: &mut RenderOverlay,
) {
    let lang = ws.lang;
    let rect = plan.rect;
    let close_lbl = if plan.two_line_header {
        "Esc"
    } else {
        tr(lang, Key::DoneEscAction)
    };
    let close_w = display_width(close_lbl) as u16;
    let close_reserve = if rect.width > close_w + 8 {
        close_w + 2
    } else {
        0
    };
    let title_lim = ctx.right_lim.saturating_sub(close_reserve);
    if plan.head_y < rect.bottom() {
        let title_end = put_str(
            buf,
            ctx.label_x,
            plan.head_y,
            title_lim,
            tr(lang, Key::SettingsTitle),
            ctx.primary.add_modifier(Modifier::BOLD),
        );
        overlay.settings_close_trigger = render_modal_close_action(
            buf,
            rect.width,
            ctx.right_lim,
            plan.head_y,
            close_lbl,
            8,
            ctx.muted,
        );
        let (mut hx, tabs_lim) = if plan.two_line_header {
            (ctx.label_x, ctx.right_lim)
        } else {
            (title_end.saturating_add(3), title_lim)
        };
        let gap = if plan.two_line_header { 1 } else { 2 };
        let tabs_y = plan.tabs_y;
        if tabs_y < rect.bottom() {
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
                let end_x = put_str(buf, hx, tabs_y, tabs_lim, tr(lang, label_key), st);
                let tw = end_x.saturating_sub(hx);
                if tw > 0 {
                    overlay
                        .settings_tabs
                        .push((Rect::new(hx, tabs_y, tw, 1), tab));
                    if active && tabs_y + 1 < rect.bottom() {
                        draw_hrule(buf, hx, tabs_y + 1, tw, ws.palette.accent_color(), ctx.bg);
                    }
                }
                hx = end_x.saturating_add(gap);
            }
        }
    }
}

fn render_appearance_body(
    buf: &mut Buffer,
    ws: &Workspace,
    plan: &SettingsLayoutPlan,
    ctx: &SettingsCtx,
    overlay: &mut RenderOverlay,
) {
    let lang = ws.lang;
    let sel = ws.settings.selected_row;
    if let Some((y, h)) = plan.row_rect_y(0) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelTheme), sel == 0);
        overlay.settings_theme_row_rect = Some(Rect::new(plan.rect.x, y, plan.rect.width, h));
        render_theme_builtin_window(buf, ws, ctx, overlay, y);
        if h >= 2 {
            render_theme_secondary_window(buf, ws, ctx, overlay, y + 1);
        }
    }
    if let Some((y, _)) = plan.row_rect_y(1) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelColorMode), sel == 1);
        let paired_dark = ws.find_paired_custom_theme(true).is_some();
        let paired_light = ws.find_paired_custom_theme(false).is_some();
        let is_custom = ws.active_custom_theme_stem().is_some();
        let dark_sel = if is_custom {
            ws.palette.dark && paired_light
        } else {
            !ws.palette.ansi && ws.palette.dark
        };
        let light_sel = if is_custom {
            !ws.palette.dark && paired_dark
        } else {
            !ws.palette.ansi && !ws.palette.dark
        };
        ctx.radio_row(
            buf,
            overlay,
            y,
            &[
                (
                    dark_sel,
                    tr(lang, Key::SettingsModeDark),
                    SettingsClick::SetDarkLight(true),
                ),
                (
                    light_sel,
                    tr(lang, Key::SettingsModeLight),
                    SettingsClick::SetDarkLight(false),
                ),
            ],
        );
    }
    if let Some((y, _)) = plan.row_rect_y(2) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelCustomTheme), sel == 2);
        let path_display = ws
            .active_custom_theme_path()
            .or_else(|| ws.config_dir.as_ref().map(|d| d.join("themes/custom.toml")))
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| tr(lang, Key::SettingsCustomThemeDefaultPath).to_owned());
        let action_lbl = tr(lang, Key::SettingsCustomizeAction);
        let action_w = display_width(action_lbl) as u16;
        let avail = ctx.right_lim.saturating_sub(ctx.ctrl_x);
        if avail >= action_w + 10 {
            let path_lim = ctx.right_lim.saturating_sub(action_w + 3).max(ctx.ctrl_x);
            let shown_path =
                middle_truncate_path(&path_display, path_lim.saturating_sub(ctx.ctrl_x) as usize);
            put_str(buf, ctx.ctrl_x, y, path_lim, &shown_path, ctx.secondary);
            let ax = ctx.right_lim.saturating_sub(action_w).max(ctx.ctrl_x);
            let ae = put_str(buf, ax, y, ctx.right_lim, action_lbl, ctx.link);
            if ae > ax {
                overlay.settings_controls.push((
                    Rect::new(ax, y, ae.saturating_sub(ax), 1),
                    SettingsClick::OpenCustomTheme,
                ));
            }
        } else {
            let shown_path = middle_truncate_path(&path_display, avail as usize);
            let pe = put_str(buf, ctx.ctrl_x, y, ctx.right_lim, &shown_path, ctx.link);
            if pe > ctx.ctrl_x {
                overlay.settings_controls.push((
                    Rect::new(ctx.ctrl_x, y, pe.saturating_sub(ctx.ctrl_x), 1),
                    SettingsClick::OpenCustomTheme,
                ));
            }
        }
    }
    if let Some((y, _)) = plan.row_rect_y(3) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelLanguage), sel == 3);
        ctx.radio_row(
            buf,
            overlay,
            y,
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

fn render_editor_body(
    buf: &mut Buffer,
    ws: &Workspace,
    plan: &SettingsLayoutPlan,
    ctx: &SettingsCtx,
    overlay: &mut RenderOverlay,
) {
    let lang = ws.lang;
    let sel = ws.settings.selected_row;
    if let Some((y, _)) = plan.row_rect_y(0) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelDefaultView), sel == 0);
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
        ctx.radio_row(buf, overlay, y, &items);
    }
    if let Some((y, _)) = plan.row_rect_y(1) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelGraphics), sel == 1);
        ctx.radio_row(
            buf,
            overlay,
            y,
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
    if let Some((y, _)) = plan.row_rect_y(2) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelHeadingScale), sel == 2);
        ctx.radio_row(
            buf,
            overlay,
            y,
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
    if let Some((y, _)) = plan.row_rect_y(3) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelKeymap), sel == 3);
        ctx.radio_row(
            buf,
            overlay,
            y,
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
    if let Some((y, _)) = plan.row_rect_y(SETTINGS_STATIC_ROW) {
        ctx.label(buf, y, tr(lang, Key::SettingsLabelConfigDir), false);
        let cfg_display = ws
            .config_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| tr(lang, Key::SettingsConfigDirDefaultPath).to_owned());
        let shown = middle_truncate_path(
            &cfg_display,
            ctx.right_lim.saturating_sub(ctx.ctrl_x) as usize,
        );
        put_str(buf, ctx.ctrl_x, y, ctx.right_lim, &shown, ctx.secondary);
    }
}
