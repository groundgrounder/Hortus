// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Ratatui workspace renderer and protocol stream encoder.

mod agent_rail;
mod document;
mod overlays;
mod rails;
mod settings;

use crate::doc::Mode;
use crate::doc::layout::VisualLayout;
use crate::graphics::{RasterImage, Rasterizer};
use crate::i18n::{Key, tr};
use crate::theme::Palette;
use crate::tty::{
    PLACEHOLDER_CHAR, Proto, encode_image_upload, encode_osc66_heading, encode_placeholder_slice,
    encode_virtual_placement,
};
use crate::ui::{display_width, fill_band, fill_rect, put_str};
use crate::workspace::{FocusPane, LeftTab, RightTab, SettingsTab, Workspace};
use document::render_document_stream;
use overlays::{render_diagram_viewer, render_quick_open};
use rails::{render_left_rail, render_right_rail};
use ratatui_core::buffer::{Buffer, CellDiffOption};
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use ratatui_core::terminal::Frame;
use settings::render_settings_dialog;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Osc66Run {
    pub screen_row: u16,
    pub screen_col: u16,
    pub scale: u8,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct VisibleSlice {
    pub placement_idx: usize,
    pub extra_image_idx: Option<usize>,
    pub image_id: u32,
    pub placement_id: u32,
    pub screen_x: u16,
    pub screen_y: u16,
    pub img_row_start: usize,
    pub img_row_end: usize,
    pub img_col_start: usize,
    pub img_col_end: usize,
    pub cols: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsClick {
    SelectTheme(&'static str),
    SetDarkLight(bool),
    OpenCustomTheme,
    SetDefaultMode(Mode),
    SetGraphics(Proto),
    SetOsc66(bool),
    SelectProfile(usize),
    EditField(crate::workspace::AgentField),
    ToggleShowKey,
    TestConnection,
    CopyMcp,
    OpenConfigToml,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagramViewerClick {
    ZoomOut,
    ZoomIn,
    Close,
}

#[derive(Clone, Copy, Debug)]
pub struct WorkspaceGeometry {
    pub left_rect: Option<Rect>,
    pub right_rect: Option<Rect>,
    pub center_rect: Rect,
    pub tabline_rect: Option<Rect>,
    pub standalone_banner_rect: Option<Rect>,
    pub doc_viewport_rect: Rect,
    pub content_origin_x: u16,
    pub content_width: u16,
    pub viewport_rows: u16,
    pub statusline_rect: Rect,
}

pub fn workspace_geometry(area: Rect, ws: &Workspace) -> WorkspaceGeometry {
    let body_h = area.height.saturating_sub(1);
    let statusline_rect = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);

    let show_left = ws.left_rail_visible(area.width);
    let show_right = ws.right_rail_visible(area.width);

    let (left_w, right_w) = if !ws.is_folder() {
        (0, 0)
    } else if area.width >= 120 {
        (
            if show_left { 24u16 } else { 0 },
            if show_right { 30u16 } else { 0 },
        )
    } else {
        (
            if show_left { 22u16 } else { 0 },
            if show_right { 26u16 } else { 0 },
        )
    };

    let left_rect = (left_w > 0).then(|| Rect::new(area.x, area.y, left_w, body_h));
    let right_rect = (right_w > 0).then(|| {
        Rect::new(
            area.right().saturating_sub(right_w),
            area.y,
            right_w,
            body_h,
        )
    });
    let center_x = area.x + left_w;
    let center_w = area.width.saturating_sub(left_w + right_w).max(20);
    let center_rect = Rect::new(center_x, area.y, center_w, body_h);

    let (tabline_rect, standalone_banner_rect, doc_y, doc_h) = if body_h > 1 {
        if ws.is_folder() {
            (
                Some(Rect::new(center_x, area.y, center_w, 1)),
                None,
                area.y + 1,
                body_h - 1,
            )
        } else {
            (
                None,
                Some(Rect::new(center_x, area.y, center_w, 1)),
                area.y + 1,
                body_h - 1,
            )
        }
    } else {
        (None, None, area.y, body_h)
    };

    let doc_viewport_rect = Rect::new(center_x, doc_y, center_w, doc_h);
    let max_content = center_w.saturating_sub(4).max(20);
    let content_w = max_content.min(84);
    let content_origin_x = center_x + center_w.saturating_sub(content_w) / 2;

    WorkspaceGeometry {
        left_rect,
        right_rect,
        center_rect,
        tabline_rect,
        standalone_banner_rect,
        doc_viewport_rect,
        content_origin_x,
        content_width: content_w,
        viewport_rows: doc_h,
        statusline_rect,
    }
}

/// Canonical cursor visibility predicate shared by interactive loop and headless frame dumper.
pub fn should_show_cursor(ws: &Workspace) -> bool {
    ws.quick_open.open
        || ws.settings.editing_field.is_some()
        || (ws.focus == FocusPane::Left
            && ws.left_tab == LeftTab::Search
            && !ws.settings.open
            && !ws.diagram_viewer.open)
        || (ws.focus == FocusPane::Right
            && ws.right_tab == RightTab::Agent
            && !ws.settings.open
            && !ws.quick_open.open
            && !ws.diagram_viewer.open)
        || (ws.focus == FocusPane::Center
            && ws.active_session().mode != Mode::Read
            && !ws.settings.open
            && !ws.diagram_viewer.open)
}

#[derive(Clone, Debug, Default)]
pub struct UploadedImages {
    data: HashSet<u32>,
    placements: HashSet<(u32, u32, u16, u16)>,
}

impl UploadedImages {
    pub fn image_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.data.iter().copied()
    }

    pub fn clear(&mut self) {
        self.data.clear();
        self.placements.clear();
    }
}

#[derive(Clone, Debug, Default)]
pub struct RenderOverlay {
    pub visible_slices: Vec<VisibleSlice>,
    pub extra_images: Vec<(u32, u32, u16, u16, Arc<RasterImage>)>,
    pub osc66_runs: Vec<Osc66Run>,
    pub content_origin_x: u16,
    pub content_origin_y: u16,
    pub content_width: u16,
    pub viewport_rows: u16,
    pub cursor_screen: Option<(u16, u16)>,
    pub left_tabs: Vec<(Rect, LeftTab)>,
    pub left_rows: Vec<(Rect, usize)>,
    pub clear_tag_rect: Option<Rect>,
    pub doc_tabs: Vec<(Rect, usize)>,
    pub quick_open_trigger: Option<Rect>,
    pub quick_open_close_trigger: Option<Rect>,
    pub upgrade_folder_trigger: Option<Rect>,
    pub right_tabs: Vec<(Rect, RightTab)>,
    pub right_rows: Vec<(Rect, usize)>,
    pub restore_buttons: Vec<(Rect, usize)>,
    pub agent_open_settings_trigger: Option<Rect>,
    pub agent_thought_toggles: Vec<(Rect, usize)>,
    pub agent_approval_buttons: Vec<(Rect, hortus_agent::ApprovalDecision)>,
    pub agent_picker_rows: Vec<(Rect, usize)>,
    pub agent_effort_collapse_trigger: Option<Rect>,
    pub agent_refresh_models_trigger: Option<Rect>,
    pub agent_model_trigger: Option<Rect>,
    pub agent_effort_trigger: Option<Rect>,
    pub agent_perm_trigger: Option<Rect>,
    pub agent_input_rect: Option<Rect>,
    pub status_theme_trigger: Option<Rect>,
    pub status_settings_trigger: Option<Rect>,
    pub settings_tabs: Vec<(Rect, SettingsTab)>,
    pub settings_close_trigger: Option<Rect>,
    pub settings_controls: Vec<(Rect, SettingsClick)>,
    pub diagram_viewer_controls: Vec<(Rect, DiagramViewerClick)>,
    pub image_slice_rects: Vec<(Rect, usize)>,
}

impl RenderOverlay {
    pub fn encode_protocol_stream(
        &self,
        layout: &VisualLayout,
        proto: Proto,
        palette: &Palette,
        uploaded: &mut UploadedImages,
    ) -> String {
        if proto != Proto::Kitty {
            return String::new();
        }
        let mut out = String::new();
        for slice in &self.visible_slices {
            let (image_id, placement_id, cols, rows, png) =
                if let Some(extra_idx) = slice.extra_image_idx {
                    let Some((id, pid, c, r, img)) = self.extra_images.get(extra_idx) else {
                        continue;
                    };
                    (*id, *pid, *c, *r, img.png.as_slice())
                } else {
                    let Some(placement) = layout.placements.get(slice.placement_idx) else {
                        continue;
                    };
                    (
                        placement.image_id,
                        placement.placement_id,
                        placement.cols,
                        placement.rows,
                        placement.image.png.as_slice(),
                    )
                };
            if uploaded.data.insert(image_id) {
                out.push_str(&encode_image_upload(image_id, png));
            }
            let key = (image_id, placement_id, cols, rows);
            if uploaded.placements.insert(key) {
                out.push_str(&encode_virtual_placement(
                    image_id,
                    placement_id,
                    cols,
                    rows,
                ));
            }
            out.push_str(&encode_placeholder_slice(
                image_id,
                placement_id,
                slice.screen_x,
                slice.screen_y,
                slice.img_row_start,
                slice.img_row_end,
                slice.img_col_start,
                slice.img_col_end,
            ));
        }
        for run in &self.osc66_runs {
            out.push_str(&encode_osc66_heading(
                run.scale,
                &run.text,
                run.screen_row,
                run.screen_col,
                palette.heading_fg,
                palette.doc_bg,
                palette.ansi,
            ));
        }
        out
    }
}

pub fn render_workspace_frame(
    frame: &mut Frame<'_>,
    ws: &Workspace,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
) -> RenderOverlay {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let geom = workspace_geometry(area, ws);
    let palette = &ws.palette;

    fill_rect(buf, area, palette.doc_bg_color());

    let mut overlay = RenderOverlay {
        content_origin_x: geom.content_origin_x,
        content_origin_y: geom.doc_viewport_rect.y,
        content_width: geom.content_width,
        viewport_rows: geom.viewport_rows,
        ..RenderOverlay::default()
    };

    if let Some(tab_rect) = geom.tabline_rect {
        render_tabline(buf, tab_rect, ws, &mut overlay);
    } else if let Some(banner_rect) = geom.standalone_banner_rect {
        render_standalone_banner(buf, banner_rect, ws, &mut overlay);
    }

    let session = ws.active_session();
    render_document_stream(
        buf,
        geom.doc_viewport_rect,
        geom.content_origin_x,
        geom.content_width,
        session,
        layout,
        palette,
        ws.lang,
        ws.proto,
        ws.osc66_enabled,
        &mut overlay,
    );

    if let Some(left_rect) = geom.left_rect {
        render_left_rail(buf, left_rect, ws, &mut overlay);
    }
    if let Some(right_rect) = geom.right_rect {
        render_right_rail(buf, right_rect, ws, &mut overlay);
    }

    if ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open {
        overlay.visible_slices.clear();
        overlay.osc66_runs.clear();
        overlay.cursor_screen = None;
        dim_backdrop_for_modal(buf, area, palette);
        if ws.diagram_viewer.open {
            render_diagram_viewer(buf, area, ws, rasterizer, &mut overlay);
        } else if ws.settings.open {
            render_settings_dialog(buf, area, ws, &mut overlay);
        } else if ws.quick_open.open {
            render_quick_open(buf, area, ws, &mut overlay);
        }
    }

    render_statusline_workspace(buf, geom.statusline_rect, ws, &mut overlay);
    overlay
}

fn render_tabline(buf: &mut Buffer, rect: Rect, ws: &Workspace, overlay: &mut RenderOverlay) {
    let palette = &ws.palette;
    let mantle = palette.mantle_bg_color();
    let doc_bg = palette.doc_bg_color();
    fill_rect(buf, rect, mantle);

    let quick_lbl = tr(ws.lang, Key::TabQuickOpenAction);
    let qw = display_width(quick_lbl) as u16;
    let right_reserved = if rect.width > qw + 12 { qw + 3 } else { 0 };
    let tabs_right = rect.right().saturating_sub(right_reserved);

    let mut x = rect.x;
    for (idx, tab) in ws.tabs.iter().enumerate() {
        let active = idx == ws.active_tab;
        let name = if tab.display_name.is_empty() {
            tr(ws.lang, Key::TabUntitled)
        } else {
            &tab.display_name
        };
        let label = if tab.session.dirty {
            format!(" {name} [+] ")
        } else {
            format!(" {name} ")
        };
        let lw = display_width(&label) as u16;
        if x >= tabs_right {
            break;
        }
        let end_x = x.saturating_add(lw).min(tabs_right);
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
        put_str(buf, x, rect.y, end_x, &label, st);
        overlay
            .doc_tabs
            .push((Rect::new(x, rect.y, end_x.saturating_sub(x), 1), idx));
        x = end_x;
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

fn render_standalone_banner(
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

fn render_statusline_workspace(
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
    let bar_bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bar_bg);

    let mode_label = match session.mode {
        Mode::Read => tr(ws.lang, Key::ModeRead),
        Mode::Edit => tr(ws.lang, Key::ModeEdit),
        Mode::Source => tr(ws.lang, Key::ModeSource),
    };
    let badge = format!(" {mode_label} ");
    let badge_style = Style::default()
        .fg(palette.accent_on_fill_color())
        .bg(palette.accent_fill_color())
        .add_modifier(Modifier::BOLD);
    let mut left_x = put_str(buf, rect.x, y, rect.right(), &badge, badge_style);

    let bar_fg = Style::default().fg(palette.ink_primary_color()).bg(bar_bg);
    let bar_muted = Style::default().fg(palette.ink_muted_color()).bg(bar_bg);

    let display_name = &ws.active_tab_ref().display_name;
    if !display_name.is_empty() {
        left_x = put_str(buf, left_x + 2, y, rect.right(), display_name, bar_fg);
    }
    if session.dirty {
        left_x = put_str(
            buf,
            left_x + 1,
            y,
            rect.right(),
            tr(ws.lang, Key::StatusModified),
            Style::default().fg(palette.accent_color()).bg(bar_bg),
        );
    }
    if let Some(msg) = ws.toast.as_deref().filter(|m| !m.is_empty()) {
        put_str(buf, left_x + 2, y, rect.right(), msg, bar_muted);
    }

    let (line_1, col_1) = session.cursor_1based_display();
    let enc = tr(ws.lang, Key::EncodingUtf8);
    let settings_lbl = tr(ws.lang, Key::StatusSettings);
    let theme_slug = palette.slug.as_ref();
    let suffix = format!("  {enc}  {line_1}:{col_1}  ");
    let right_full = format!("{theme_slug}{suffix}{settings_lbl} ");
    let right_w = display_width(&right_full) as u16;
    if rect.width > right_w + 4 {
        let start_x = rect.right() - right_w;
        let t_end = put_str(buf, start_x, y, rect.right(), theme_slug, bar_muted);
        overlay.status_theme_trigger =
            Some(Rect::new(start_x, y, t_end.saturating_sub(start_x), 1));
        let s_end = put_str(buf, t_end, y, rect.right(), &suffix, bar_muted);
        let st_end = put_str(buf, s_end, y, rect.right(), settings_lbl, bar_muted);
        overlay.status_settings_trigger =
            Some(Rect::new(s_end, y, st_end.saturating_sub(s_end), 1));
    }
}

fn dim_backdrop_for_modal(buf: &mut Buffer, area: Rect, palette: &Palette) {
    let dim_bg = palette.bar_bg_color();
    let dim_fg = palette.ink_muted_color();
    for y in area.y..area.bottom().saturating_sub(1) {
        for x in area.x..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                if cell.symbol().starts_with(PLACEHOLDER_CHAR) {
                    cell.set_symbol(" ");
                    cell.set_diff_option(CellDiffOption::None);
                }
                cell.set_bg(dim_bg);
                cell.set_fg(dim_fg);
                cell.modifier.remove(Modifier::BOLD | Modifier::UNDERLINED);
            }
        }
    }
}
