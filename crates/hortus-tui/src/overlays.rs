// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless modal overlays: Quick Open (`Ctrl+P`), Diagram Viewer, and Settings (`Ctrl+,`).
//!
//! Uses pure surface contrast (`mantle_bg` floating over `doc_bg`), typography weight,
//! and optional single-row horizontal bottom rules (`─`) with zero outer frame boxes.

use crate::diagram_ascii::render_mermaid_ascii;
use crate::i18n::{Key, tr};
use crate::layout::{CELL_PX_H, CELL_PX_W, display_width};
use crate::protocol::Proto;
use crate::raster::Rasterizer;
use crate::render::{
    RenderOverlay, SettingsClick, VisibleSlice, fill_band, fill_rect, put_str,
    write_placeholder_row_clipped,
};
use crate::session::Mode;
use crate::theme::{Palette, THEME_FAMILIES};
use crate::workspace::{AgentField, QuickOpenEntry, SettingsProfileKind, SettingsTab, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use std::sync::Arc;

pub fn render_quick_open(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let w = area.width.saturating_sub(6).clamp(32, 64);
    let h = area.height.saturating_sub(6).clamp(8, 16);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 4;
    let rect = Rect::new(x, y, w, h);
    fill_rect(buf, rect, palette.mantle_bg_color());

    let bg = palette.mantle_bg_color();
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);

    put_str(
        buf,
        x + 2,
        y + 1,
        rect.right() - 2,
        tr(lang, Key::QuickOpenTitle),
        primary.add_modifier(Modifier::BOLD),
    );
    let close_lbl = tr(lang, Key::CloseEscAction);
    let cw = display_width(close_lbl) as u16;
    if rect.width > cw + 6 {
        let cx = rect.right() - cw - 2;
        put_str(buf, cx, y + 1, rect.right() - 2, close_lbl, muted);
    }

    // Frameless `❯` prompt row with subtle horizontal bottom rule.
    let prompt_y = y + 3;
    put_str(
        buf,
        x + 2,
        prompt_y,
        rect.right() - 2,
        "❯ ",
        accent.add_modifier(Modifier::BOLD),
    );
    let input_x = x + 4;
    if ws.quick_open.query.is_empty() {
        put_str(
            buf,
            input_x,
            prompt_y,
            rect.right() - 2,
            tr(lang, Key::QuickOpenPlaceholder),
            muted,
        );
        overlay.cursor_screen = Some((input_x.min(rect.right() - 2), prompt_y));
    } else {
        let end_x = put_str(
            buf,
            input_x,
            prompt_y,
            rect.right() - 2,
            &ws.quick_open.query,
            primary,
        );
        overlay.cursor_screen = Some((end_x.min(rect.right() - 2), prompt_y));
    }
    draw_hrule(buf, x + 2, prompt_y + 1, w.saturating_sub(4), palette);

    let list_y = prompt_y + 2;
    let max_rows = rect.bottom().saturating_sub(list_y + 1) as usize;
    if ws.quick_open.entries.is_empty() {
        put_str(
            buf,
            x + 2,
            list_y,
            rect.right() - 2,
            tr(lang, Key::QuickOpenEmpty),
            muted,
        );
        return;
    }
    let start = ws
        .quick_open
        .selected
        .saturating_sub(max_rows.saturating_sub(1));
    for (dy, entry) in ws
        .quick_open
        .entries
        .iter()
        .skip(start)
        .take(max_rows)
        .enumerate()
    {
        let idx = start + dy;
        let ry = list_y + dy as u16;
        let selected = idx == ws.quick_open.selected;
        let row_bg = if selected {
            palette.active_row_bg_color()
        } else {
            bg
        };
        if selected {
            fill_band(buf, x, ry, w, row_bg);
        }
        match entry {
            QuickOpenEntry::Command { label, hint, .. } => {
                let lbl = tr(lang, *label);
                let htxt = tr(lang, *hint);
                let st = Style::default()
                    .fg(palette.accent_color())
                    .bg(row_bg)
                    .add_modifier(if selected {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    });
                put_str(buf, x + 2, ry, rect.right() - 2, lbl, st);
                let hw = display_width(htxt) as u16;
                if rect.width > hw + 10 {
                    put_str(
                        buf,
                        rect.right() - hw - 2,
                        ry,
                        rect.right() - 2,
                        htxt,
                        Style::default().fg(palette.ink_muted_color()).bg(row_bg),
                    );
                }
            }
            QuickOpenEntry::Note { path, title } => {
                let fg = if selected {
                    palette.ink_primary_color()
                } else {
                    palette.ink_secondary_color()
                };
                let mut nx = put_str(
                    buf,
                    x + 2,
                    ry,
                    rect.right() - 2,
                    path,
                    Style::default()
                        .fg(fg)
                        .bg(row_bg)
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                );
                if title != path && nx + 4 < rect.right() - 2 {
                    nx = put_str(
                        buf,
                        nx + 1,
                        ry,
                        rect.right() - 2,
                        "· ",
                        Style::default().fg(palette.ink_muted_color()).bg(row_bg),
                    );
                    put_str(
                        buf,
                        nx,
                        ry,
                        rect.right() - 2,
                        title,
                        Style::default().fg(palette.ink_muted_color()).bg(row_bg),
                    );
                }
            }
        }
    }
}

pub fn render_diagram_viewer(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    rasterizer: &mut Rasterizer,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let margin_x = if area.width > 40 { 3 } else { 1 };
    let margin_y = if area.height > 14 { 2 } else { 1 };
    let rect = Rect::new(
        area.x + margin_x,
        area.y + margin_y,
        area.width.saturating_sub(margin_x * 2).max(20),
        area.height.saturating_sub(margin_y * 2).max(8),
    );
    fill_rect(buf, rect, palette.mantle_bg_color());
    let bg = palette.mantle_bg_color();
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);

    put_str(
        buf,
        rect.x + 2,
        rect.y + 1,
        rect.right() - 2,
        tr(lang, Key::DiagramViewerTitle),
        primary.add_modifier(Modifier::BOLD),
    );

    let pct = format!("{}%", (ws.diagram_viewer.zoom * 100.0).round() as i32);
    let zoom_out = tr(lang, Key::DiagramViewerZoomOut);
    let zoom_in = tr(lang, Key::DiagramViewerZoomIn);
    let close_lbl = tr(lang, Key::CloseEscAction);
    let right_group = format!("{zoom_out}  {pct}  {zoom_in}   {close_lbl}");
    let rw = display_width(&right_group) as u16;
    if rect.width > rw + 8 {
        put_str(
            buf,
            rect.right() - rw - 2,
            rect.y + 1,
            rect.right() - 2,
            &right_group,
            muted,
        );
    }

    let stage = Rect::new(
        rect.x + 2,
        rect.y + 3,
        rect.width.saturating_sub(4).max(1),
        rect.height.saturating_sub(5).max(1),
    );
    fill_rect(buf, stage, palette.doc_bg_color());

    if ws.proto == Proto::Kitty {
        let base_w = (f64::from(stage.width) * f64::from(CELL_PX_W) * 0.45).clamp(220.0, 900.0);
        let target_w = (base_w * ws.diagram_viewer.zoom).clamp(220.0, 1200.0);
        match rasterizer.rasterize_mermaid(&ws.diagram_viewer.source, target_w, palette) {
            Ok(image) => {
                let img_cols = ((image.width_px as f32 / CELL_PX_W).ceil() as usize).max(1);
                let img_rows = ((image.height_px as f32 / CELL_PX_H).ceil() as usize).max(1);
                let max_pan_x = img_cols.saturating_sub(stage.width as usize) as isize;
                let max_pan_y = img_rows.saturating_sub(stage.height as usize) as isize;
                let col_start = ws.diagram_viewer.pan_x.clamp(0, max_pan_x) as usize;
                let row_start = ws.diagram_viewer.pan_y.clamp(0, max_pan_y) as usize;
                let vis_cols = (img_cols - col_start).min(stage.width as usize);
                let vis_rows = (img_rows - row_start).min(stage.height as usize);
                let draw_x = stage.x + stage.width.saturating_sub(vis_cols as u16) / 2;
                let draw_y = stage.y + stage.height.saturating_sub(vis_rows as u16) / 2;
                let image_id = 900_000 + ws.diagram_viewer.diagram_idx as u32;
                let placement_id = 1u32;
                for dy in 0..vis_rows {
                    write_placeholder_row_clipped(
                        buf,
                        draw_x,
                        draw_y + dy as u16,
                        stage.right(),
                        image_id,
                        placement_id,
                        row_start + dy,
                        col_start,
                        col_start + vis_cols,
                        palette,
                    );
                }
                let extra_idx = overlay.extra_images.len();
                overlay.extra_images.push((
                    image_id,
                    placement_id,
                    img_cols as u16,
                    img_rows as u16,
                    Arc::clone(&image),
                ));
                overlay.visible_slices.push(VisibleSlice {
                    placement_idx: usize::MAX,
                    extra_image_idx: Some(extra_idx),
                    image_id,
                    placement_id,
                    screen_x: draw_x,
                    screen_y: draw_y,
                    img_row_start: row_start,
                    img_row_end: row_start + vis_rows,
                    img_col_start: col_start,
                    img_col_end: col_start + vis_cols,
                    cols: vis_cols as u16,
                });
            }
            Err(_) => {
                put_str(
                    buf,
                    stage.x + 2,
                    stage.y + 1,
                    stage.right() - 2,
                    tr(lang, Key::UnsupportedDiagram),
                    muted,
                );
            }
        }
    } else {
        let lines = render_mermaid_ascii(&ws.diagram_viewer.source)
            .unwrap_or_else(|_| vec![tr(lang, Key::UnsupportedDiagram).to_owned()]);
        let max_pan_y = lines.len().saturating_sub(stage.height as usize) as isize;
        let row_start = ws.diagram_viewer.pan_y.clamp(0, max_pan_y) as usize;
        let col_start = ws.diagram_viewer.pan_x.max(0) as usize;
        let stage_bg = palette.doc_bg_color();
        let st = Style::default()
            .fg(palette.ink_secondary_color())
            .bg(stage_bg);
        for (dy, line) in lines
            .iter()
            .skip(row_start)
            .take(stage.height as usize)
            .enumerate()
        {
            let sliced: String = line.chars().skip(col_start).collect();
            put_str(
                buf,
                stage.x + 2,
                stage.y + dy as u16,
                stage.right() - 1,
                &sliced,
                st,
            );
        }
    }

    let hint = tr(lang, Key::DiagramViewerHint);
    put_str(
        buf,
        rect.x + 2,
        rect.bottom() - 2,
        rect.right() - 2,
        hint,
        muted,
    );
}

pub fn render_settings_dialog(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let desired_h = match ws.settings.tab {
        SettingsTab::Agent => 17u16,
        SettingsTab::Appearance | SettingsTab::Editor => 15u16,
    };
    let w = area.width.saturating_sub(6).clamp(52, 82);
    let h = desired_h.min(area.height.saturating_sub(4).max(14));
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(x, y, w, h);
    fill_rect(buf, rect, palette.mantle_bg_color());

    let bg = palette.mantle_bg_color();
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let link = Style::default().fg(palette.link_fg_color()).bg(bg);

    // Header: Settings + Appearance / Editor / Agent tabs + Done Esc
    let head_y = y + 1;
    let mut hx = put_str(
        buf,
        x + 3,
        head_y,
        rect.right() - 3,
        tr(lang, Key::SettingsTitle),
        primary.add_modifier(Modifier::BOLD),
    );
    hx += 4;
    for (tab, label_key) in [
        (SettingsTab::Appearance, Key::SettingsTabAppearance),
        (SettingsTab::Editor, Key::SettingsTabEditor),
        (SettingsTab::Agent, Key::SettingsTabAgent),
    ] {
        let label = tr(lang, label_key);
        let active = ws.settings.tab == tab;
        let st = if active {
            primary.add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        let end_x = put_str(buf, hx, head_y, rect.right() - 12, label, st);
        let tw = end_x.saturating_sub(hx);
        overlay
            .settings_tabs
            .push((Rect::new(hx, head_y, tw, 1), tab));
        if active {
            let rule = "─".repeat(tw as usize);
            put_str(buf, hx, head_y + 1, rect.right() - 3, &rule, accent);
        }
        hx = end_x + 3;
    }

    let done_lbl = tr(lang, Key::DoneEscAction);
    let dw = display_width(done_lbl) as u16;
    if rect.width > dw + 8 {
        let dx = rect.right() - dw - 3;
        put_str(buf, dx, head_y, rect.right() - 2, done_lbl, muted);
        overlay.settings_close_trigger = Some(Rect::new(dx, head_y, dw, 1));
    }

    let label_x = x + 3;
    let ctrl_x = x + 17;
    let right_lim = rect.right() - 3;
    let body_y = y + 4;

    match ws.settings.tab {
        SettingsTab::Appearance => {
            // Row 0: Theme families + ANSI option
            let focused0 = ws.settings.selected_row == 0;
            let lbl_style0 = if focused0 { accent } else { muted };
            put_str(
                buf,
                label_x,
                body_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelTheme),
                lbl_style0,
            );
            let mut cx = ctrl_x;
            for (fam_id, fam_label, dark_slug, light_slug) in THEME_FAMILIES {
                let selected = !ws.palette.ansi
                    && !ws.palette.slug.ends_with(".toml")
                    && (ws.palette.slug == dark_slug || ws.palette.slug == light_slug);
                let target_slug = if ws.palette.dark {
                    dark_slug
                } else {
                    light_slug
                };
                let st = if selected {
                    primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    muted
                };
                let ex = put_str(buf, cx, body_y, right_lim, fam_label, st);
                overlay.settings_controls.push((
                    Rect::new(cx, body_y, ex.saturating_sub(cx), 1),
                    SettingsClick::SelectTheme(target_slug),
                ));
                let _ = fam_id;
                cx = ex + 2;
            }
            let ansi_sel = ws.palette.ansi;
            let ansi_st = if ansi_sel {
                primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                muted
            };
            let ansi_lbl = tr(lang, Key::SettingsThemeAnsi);
            let aex = put_str(buf, ctrl_x, body_y + 1, right_lim, ansi_lbl, ansi_st);
            overlay.settings_controls.push((
                Rect::new(ctrl_x, body_y + 1, aex.saturating_sub(ctrl_x), 1),
                SettingsClick::SelectTheme("ansi"),
            ));

            // Row 1: Color mode (Dark / Light)
            let row1_y = body_y + 3;
            let lbl_style1 = if ws.settings.selected_row == 1 {
                accent
            } else {
                muted
            };
            put_str(
                buf,
                label_x,
                row1_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelColorMode),
                lbl_style1,
            );
            let mut mx = ctrl_x;
            for (dark, key) in [
                (true, Key::SettingsModeDark),
                (false, Key::SettingsModeLight),
            ] {
                let selected = !ws.palette.ansi && ws.palette.dark == dark;
                let st = if selected {
                    primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    muted
                };
                let ex = put_str(buf, mx, row1_y, right_lim, tr(lang, key), st);
                overlay.settings_controls.push((
                    Rect::new(mx, row1_y, ex.saturating_sub(mx), 1),
                    SettingsClick::SetDarkLight(dark),
                ));
                mx = ex + 3;
            }

            // Row 2: Custom theme file
            let row2_y = body_y + 6;
            let lbl_style2 = if ws.settings.selected_row == 2 {
                accent
            } else {
                muted
            };
            put_str(
                buf,
                label_x,
                row2_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelCustomTheme),
                lbl_style2,
            );
            let path_display = custom_theme_display(ws);
            let pex = put_str(
                buf,
                ctrl_x,
                row2_y,
                right_lim.saturating_sub(14),
                &path_display,
                secondary,
            );
            let action_x = (pex + 3).min(right_lim.saturating_sub(10));
            let act_lbl = tr(lang, Key::SettingsCustomizeAction);
            let a_end = put_str(buf, action_x, row2_y, right_lim, act_lbl, link);
            let act_rect = Rect::new(action_x, row2_y, a_end.saturating_sub(action_x), 1);
            overlay.settings_custom_theme_trigger = Some(act_rect);
            overlay
                .settings_controls
                .push((act_rect, SettingsClick::OpenCustomTheme));
        }
        SettingsTab::Editor => {
            // Row 0: Default view
            let lbl_st0 = if ws.settings.selected_row == 0 {
                accent
            } else {
                muted
            };
            put_str(
                buf,
                label_x,
                body_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelDefaultView),
                lbl_st0,
            );
            let active_mode = ws.active_session().mode;
            let mut mx = ctrl_x;
            for (mode, key) in [
                (Mode::Read, Key::ModeRead),
                (Mode::Edit, Key::ModeEdit),
                (Mode::Source, Key::ModeSource),
            ] {
                let st = if active_mode == mode {
                    primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    muted
                };
                let ex = put_str(buf, mx, body_y, right_lim, tr(lang, key), st);
                overlay.settings_controls.push((
                    Rect::new(mx, body_y, ex.saturating_sub(mx), 1),
                    SettingsClick::SetDefaultMode(mode),
                ));
                mx = ex + 3;
            }

            // Row 1: Graphics protocol
            let row1_y = body_y + 2;
            let lbl_st1 = if ws.settings.selected_row == 1 {
                accent
            } else {
                muted
            };
            put_str(
                buf,
                label_x,
                row1_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelGraphics),
                lbl_st1,
            );
            let mut px = ctrl_x;
            for (proto, key) in [
                (Proto::Kitty, Key::SettingsGraphicsImage),
                (Proto::Ascii, Key::SettingsGraphicsAscii),
            ] {
                let st = if ws.proto == proto {
                    primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    muted
                };
                let ex = put_str(buf, px, row1_y, right_lim, tr(lang, key), st);
                overlay.settings_controls.push((
                    Rect::new(px, row1_y, ex.saturating_sub(px), 1),
                    SettingsClick::SetGraphics(proto),
                ));
                px = ex + 3;
            }

            // Row 2: Heading scale
            let row2_y = body_y + 4;
            let lbl_st2 = if ws.settings.selected_row == 2 {
                accent
            } else {
                muted
            };
            put_str(
                buf,
                label_x,
                row2_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelHeadingScale),
                lbl_st2,
            );
            let mut sx = ctrl_x;
            for (scaled, key) in [
                (true, Key::SettingsHeadingScaled),
                (false, Key::SettingsHeadingUniform),
            ] {
                let st = if ws.osc66_enabled == scaled {
                    primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    muted
                };
                let ex = put_str(buf, sx, row2_y, right_lim, tr(lang, key), st);
                overlay.settings_controls.push((
                    Rect::new(sx, row2_y, ex.saturating_sub(sx), 1),
                    SettingsClick::SetOsc66(scaled),
                ));
                sx = ex + 3;
            }

            // Row 3: Config directory (read-only)
            let row3_y = body_y + 6;
            put_str(
                buf,
                label_x,
                row3_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelConfigDir),
                muted,
            );
            let cfg_display = ws
                .config_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "~/.config/hortus/".into());
            put_str(buf, ctrl_x, row3_y, right_lim, &cfg_display, secondary);
        }
        SettingsTab::Agent => {
            // Row 0: Profile strip
            let lbl_st0 = if ws.settings.selected_row == 0 {
                accent
            } else {
                muted
            };
            put_str(
                buf,
                label_x,
                body_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelProfile),
                lbl_st0,
            );
            let mut px = ctrl_x;
            for (idx, prof) in ws.settings.profiles.iter().enumerate() {
                let selected = idx == ws.settings.active_profile_idx;
                let st = if selected {
                    primary.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    muted
                };
                let ex = put_str(buf, px, body_y, right_lim, &prof.name, st);
                overlay.settings_controls.push((
                    Rect::new(px, body_y, ex.saturating_sub(px), 1),
                    SettingsClick::SelectProfile(idx),
                ));
                px = ex + 3;
                if px >= right_lim {
                    break;
                }
            }

            let active_profile = ws.settings.profiles.get(ws.settings.active_profile_idx);
            match active_profile.map(|p| &p.kind) {
                Some(SettingsProfileKind::Cli { command }) => {
                    let row1_y = body_y + 2;
                    put_str(
                        buf,
                        label_x,
                        row1_y,
                        ctrl_x - 1,
                        tr(lang, Key::SettingsLabelCommand),
                        muted,
                    );
                    let cex = put_str(buf, ctrl_x, row1_y, right_lim, command, primary);
                    put_str(
                        buf,
                        cex + 3,
                        row1_y,
                        right_lim,
                        tr(lang, Key::SettingsCliHint),
                        muted,
                    );
                }
                Some(SettingsProfileKind::Api { .. }) | None => {
                    // Row 1: Endpoint URL (frameless underline input)
                    let row1_y = body_y + 2;
                    let editing_url = ws.settings.editing_field == Some(AgentField::BaseUrl);
                    let focused1 = ws.settings.selected_row == 1 || editing_url;
                    put_str(
                        buf,
                        label_x,
                        row1_y,
                        ctrl_x - 1,
                        tr(lang, Key::SettingsLabelBaseUrl),
                        if focused1 { accent } else { muted },
                    );
                    let field_w = right_lim.saturating_sub(ctrl_x).min(46);
                    if ws.settings.base_url_draft.is_empty() {
                        put_str(
                            buf,
                            ctrl_x,
                            row1_y,
                            ctrl_x + field_w,
                            tr(lang, Key::SettingsUrlPlaceholder),
                            muted,
                        );
                        if editing_url {
                            overlay.cursor_screen = Some((ctrl_x, row1_y));
                        }
                    } else {
                        let ex = put_str(
                            buf,
                            ctrl_x,
                            row1_y,
                            ctrl_x + field_w,
                            &ws.settings.base_url_draft,
                            primary,
                        );
                        if editing_url {
                            overlay.cursor_screen =
                                Some((ex.min(ctrl_x + field_w.saturating_sub(1)), row1_y));
                        }
                    }
                    let rule_color = if editing_url {
                        palette.accent_color()
                    } else {
                        palette.rule_strong_color()
                    };
                    put_str(
                        buf,
                        ctrl_x,
                        row1_y + 1,
                        ctrl_x + field_w,
                        &"─".repeat(field_w as usize),
                        Style::default().fg(rule_color).bg(bg),
                    );
                    overlay.settings_controls.push((
                        Rect::new(ctrl_x, row1_y, field_w, 1),
                        SettingsClick::EditField(AgentField::BaseUrl),
                    ));

                    // Row 2: API key (masked by default, frameless underline input)
                    let row2_y = body_y + 5;
                    let editing_key = ws.settings.editing_field == Some(AgentField::ApiKey);
                    let focused2 = ws.settings.selected_row == 2 || editing_key;
                    put_str(
                        buf,
                        label_x,
                        row2_y,
                        ctrl_x - 1,
                        tr(lang, Key::SettingsLabelApiKey),
                        if focused2 { accent } else { muted },
                    );
                    let key_w = right_lim.saturating_sub(ctrl_x + 22).clamp(16, 32);
                    let masked_display = if ws.settings.api_key_draft.is_empty() {
                        String::new()
                    } else if ws.settings.show_api_key {
                        ws.settings.api_key_draft.clone()
                    } else {
                        "•".repeat(
                            ws.settings
                                .api_key_draft
                                .chars()
                                .count()
                                .min(key_w as usize),
                        )
                    };
                    if masked_display.is_empty() {
                        put_str(
                            buf,
                            ctrl_x,
                            row2_y,
                            ctrl_x + key_w,
                            tr(lang, Key::SettingsKeyPlaceholder),
                            muted,
                        );
                        if editing_key {
                            overlay.cursor_screen = Some((ctrl_x, row2_y));
                        }
                    } else {
                        let ex = put_str(
                            buf,
                            ctrl_x,
                            row2_y,
                            ctrl_x + key_w,
                            &masked_display,
                            primary,
                        );
                        if editing_key {
                            overlay.cursor_screen =
                                Some((ex.min(ctrl_x + key_w.saturating_sub(1)), row2_y));
                        }
                    }
                    let key_rule_color = if editing_key {
                        palette.accent_color()
                    } else {
                        palette.rule_strong_color()
                    };
                    put_str(
                        buf,
                        ctrl_x,
                        row2_y + 1,
                        ctrl_x + key_w,
                        &"─".repeat(key_w as usize),
                        Style::default().fg(key_rule_color).bg(bg),
                    );
                    overlay.settings_controls.push((
                        Rect::new(ctrl_x, row2_y, key_w, 1),
                        SettingsClick::EditField(AgentField::ApiKey),
                    ));

                    let vis_x = ctrl_x + key_w + 2;
                    let vis_lbl = if ws.settings.show_api_key {
                        tr(lang, Key::SettingsHideKeyAction)
                    } else {
                        tr(lang, Key::SettingsShowKeyAction)
                    };
                    let vex = put_str(buf, vis_x, row2_y, right_lim, vis_lbl, muted);
                    overlay.settings_controls.push((
                        Rect::new(vis_x, row2_y, vex.saturating_sub(vis_x), 1),
                        SettingsClick::ToggleShowKey,
                    ));

                    let test_x = vex + 3;
                    let test_lbl = tr(lang, Key::SettingsTestConnectionAction);
                    let tex = put_str(buf, test_x, row2_y, right_lim, test_lbl, accent);
                    overlay.settings_controls.push((
                        Rect::new(test_x, row2_y, tex.saturating_sub(test_x), 1),
                        SettingsClick::TestConnection,
                    ));
                }
            }

            // Row 3: Read-only MCP service
            let mcp_y = body_y + 8;
            let focused_mcp = ws.settings.selected_row == 3;
            put_str(
                buf,
                label_x,
                mcp_y,
                ctrl_x - 1,
                tr(lang, Key::SettingsLabelMcp),
                if focused_mcp { accent } else { muted },
            );
            let mex = put_str(
                buf,
                ctrl_x,
                mcp_y,
                right_lim,
                tr(lang, Key::SettingsMcpReadOnly),
                secondary,
            );
            let copy_x = mex + 3;
            let copy_lbl = tr(lang, Key::SettingsCopyMcpAction);
            let cex = put_str(buf, copy_x, mcp_y, right_lim, copy_lbl, accent);
            overlay.settings_controls.push((
                Rect::new(copy_x, mcp_y, cex.saturating_sub(copy_x), 1),
                SettingsClick::CopyMcp,
            ));
        }
    }

    // Footer bar: feedback or concise page footnote + Edit config.toml
    let foot_y = rect.bottom() - 2;
    let foot_left = if let Some(fb) = ws.settings.feedback.as_deref() {
        (fb, accent)
    } else {
        let note_key = match ws.settings.tab {
            SettingsTab::Appearance => Key::SettingsFootAppearance,
            SettingsTab::Editor => Key::SettingsFootEditor,
            SettingsTab::Agent => Key::SettingsFootAgent,
        };
        (tr(lang, note_key), muted)
    };
    let open_toml = tr(lang, Key::SettingsOpenConfigToml);
    let otw = display_width(open_toml) as u16;
    let ot_x = right_lim.saturating_sub(otw);
    put_str(
        buf,
        label_x,
        foot_y,
        ot_x.saturating_sub(2),
        foot_left.0,
        foot_left.1,
    );
    let ot_end = put_str(buf, ot_x, foot_y, right_lim, open_toml, link);
    let ot_rect = Rect::new(ot_x, foot_y, ot_end.saturating_sub(ot_x), 1);
    overlay.settings_open_toml_trigger = Some(ot_rect);
    overlay
        .settings_controls
        .push((ot_rect, SettingsClick::OpenConfigToml));
}

fn custom_theme_display(ws: &Workspace) -> String {
    if let Some(dir) = ws.config_dir.as_ref() {
        let path = dir.join("themes/custom.toml");
        if path.exists() {
            return path.display().to_string();
        }
    }
    "~/.config/hortus/themes/custom.toml".into()
}

fn draw_hrule(buf: &mut Buffer, x: u16, y: u16, width: u16, palette: &Palette) {
    let line = "─".repeat(width as usize);
    put_str(
        buf,
        x,
        y,
        x.saturating_add(width),
        &line,
        Style::default()
            .fg(palette.rule_strong_color())
            .bg(palette.mantle_bg_color()),
    );
}
