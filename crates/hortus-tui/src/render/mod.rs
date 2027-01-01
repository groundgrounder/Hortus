// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Ratatui workspace renderer and protocol stream encoder.

mod agent_rail;
mod bars;
mod document;
mod files_rail;
mod folder_modal;
mod overlays;
mod rails;
mod settings;
mod settings_compact;
mod settings_layout;
mod settings_windows;

pub use settings_layout::{
    SETTINGS_STATIC_ROW, SettingsLayoutPlan, SettingsVisibleItem, ensure_settings_row_visible,
    settings_layout_plan,
};

use crate::app::vim::VimMode;
use crate::doc::Mode;
use crate::doc::layout::VisualLayout;
use crate::graphics::{RasterImage, Rasterizer};
use crate::i18n::{Key, Lang, tr};
use crate::theme::Palette;
use crate::tty::{CellMetrics, CursorShape, FrameImageRef, ImageRegistry, PLACEHOLDER_CHAR, Proto};
use crate::ui::{fill_rect, put_str};
use crate::workspace::{FocusPane, Keymap, LeftTab, RightTab, SettingsTab, Workspace};
use bars::{render_standalone_banner, render_statusline_workspace, render_tabline};
use document::render_document_stream;
use folder_modal::render_folder_dialog;
use overlays::{render_diagram_viewer, render_quick_open};
use rails::{render_left_rail, render_right_rail};
use ratatui_core::buffer::{Buffer, CellDiffOption};
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};
use ratatui_core::terminal::Frame;
use settings::render_settings_dialog;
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
    SelectCustomTheme(usize),
    PrevTheme,
    NextTheme,
    SetDarkLight(bool),
    OpenCustomTheme,
    SetLanguage(Lang),
    SetDefaultMode(Mode),
    SetGraphics(Proto),
    SetOsc66(bool),
    SetKeymap(Keymap),
    SelectProfile(usize),
    PrevProfile,
    NextProfile,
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
    } else if area.width >= 124 {
        (
            if show_left { 24u16 } else { 0 },
            if show_right { 37u16 } else { 0 },
        )
    } else {
        (
            if show_left { 22u16.min(area.width) } else { 0 },
            if show_right { 34u16.min(area.width) } else { 0 },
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
    let center_w = area.width.saturating_sub(left_w + right_w);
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
    let max_content = if center_w >= 24 {
        center_w.saturating_sub(4)
    } else {
        center_w
    };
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

pub const MIN_INTERACTIVE_WIDTH: u16 = 20;
pub const MIN_INTERACTIVE_HEIGHT: u16 = 4;

/// Returns `true` when the terminal viewport is too small for interactive workspace input.
pub const fn is_viewport_too_small(area: Rect) -> bool {
    area.width < MIN_INTERACTIVE_WIDTH || area.height < MIN_INTERACTIVE_HEIGHT
}

/// Canonical cursor visibility predicate shared by interactive loop and headless frame dumper.
pub fn should_show_cursor(ws: &Workspace) -> bool {
    ws.quick_open.open
        || ws.settings.editing_field.is_some()
        || (ws.keymap == Keymap::Vim
            && ws.focus == FocusPane::Center
            && ws.vim.prompt.is_some()
            && !ws.settings.open
            && !ws.diagram_viewer.open)
        || (ws.focus == FocusPane::Left
            && ws.left_tab == LeftTab::Search
            && !ws.settings.open
            && !ws.diagram_viewer.open)
        || (ws.focus == FocusPane::Right
            && ws.right_tab == RightTab::Agent
            && !ws.settings.open
            && !ws.diagram_viewer.open)
        || (ws.focus == FocusPane::Center
            && ws.active_session().mode != Mode::Read
            && !ws.settings.open
            && !ws.diagram_viewer.open)
}

/// Canonical `DECSCUSR` cursor shape shared by `FrameWriter` and SVG frame dumps.
pub fn desired_cursor_shape(ws: &Workspace) -> CursorShape {
    if ws.keymap == Keymap::Vim
        && ws.focus == FocusPane::Center
        && !ws.settings.open
        && !ws.quick_open.open
        && !ws.diagram_viewer.open
        && ws.vim.prompt.is_none()
        && ws.active_session().mode != Mode::Read
        && matches!(
            ws.vim.mode,
            VimMode::Normal | VimMode::VisualChar | VimMode::VisualLine
        )
    {
        CursorShape::Block
    } else {
        CursorShape::Bar
    }
}

#[derive(Clone, Debug, Default)]
pub struct RenderOverlay {
    pub visible_slices: Vec<VisibleSlice>,
    pub extra_images: Vec<(u32, u32, u16, u16, Arc<RasterImage>)>,
    pub osc66_runs: Vec<Osc66Run>,
    pub left_rail_rect: Option<Rect>,
    pub right_rail_rect: Option<Rect>,
    pub center_rect: Rect,
    pub frame_area: Rect,
    pub content_origin_x: u16,
    pub content_origin_y: u16,
    pub content_width: u16,
    pub viewport_rows: u16,
    pub cursor_screen: Option<(u16, u16)>,
    pub diagram_viewer_max_pan: (isize, isize),
    pub left_tabs: Vec<(Rect, LeftTab)>,
    pub left_rows: Vec<(Rect, usize)>,
    pub clear_tag_rect: Option<Rect>,
    pub doc_tabs: Vec<(Rect, usize)>,
    pub tab_prev_trigger: Option<Rect>,
    pub tab_next_trigger: Option<Rect>,
    pub quick_open_trigger: Option<Rect>,
    pub quick_open_close_trigger: Option<Rect>,
    pub quick_open_rows: Vec<(Rect, usize)>,
    pub folder_dialog_close_trigger: Option<Rect>,
    pub folder_dialog_rows: Vec<(Rect, usize)>,
    pub upgrade_folder_trigger: Option<Rect>,
    pub right_tabs: Vec<(Rect, RightTab)>,
    pub right_tab_prev_trigger: Option<Rect>,
    pub right_tab_next_trigger: Option<Rect>,
    pub right_rows: Vec<(Rect, usize)>,
    pub restore_buttons: Vec<(Rect, usize)>,
    pub agent_open_settings_trigger: Vec<Rect>,
    pub agent_thought_toggles: Vec<(Rect, usize)>,
    pub agent_approval_buttons: Vec<(Rect, hortus_agent::ApprovalDecision)>,
    pub agent_picker_rows: Vec<(Rect, usize)>,
    pub agent_effort_collapse_trigger: Option<Rect>,
    pub agent_refresh_models_trigger: Option<Rect>,
    pub agent_model_trigger: Option<Rect>,
    pub agent_effort_trigger: Option<Rect>,
    pub agent_perm_trigger: Option<Rect>,
    pub agent_input_rect: Option<Rect>,
    pub search_input_rect: Option<Rect>,
    pub status_theme_trigger: Option<Rect>,
    pub status_settings_trigger: Option<Rect>,
    pub settings_tabs: Vec<(Rect, SettingsTab)>,
    pub settings_close_trigger: Option<Rect>,
    pub settings_controls: Vec<(Rect, SettingsClick)>,
    pub settings_visible_rows: Vec<usize>,
    pub settings_theme_row_rect: Option<Rect>,
    pub settings_profile_row_rect: Option<Rect>,
    pub settings_body_rect: Option<Rect>,
    pub diagram_viewer_controls: Vec<(Rect, DiagramViewerClick)>,
    pub modal_rect: Option<Rect>,
    pub image_slice_rects: Vec<(Rect, usize)>,
    pub ascii_diagram_rects: Vec<(Rect, usize)>,
    pub drawer_caption_rects: Vec<(Rect, crate::doc::DrawerId)>,
    pub cursor_in_collapsed_drawer: bool,
}

impl RenderOverlay {
    /// Collects image upload/placement descriptors referenced by the current frame.
    ///
    /// Placeholders themselves are written exclusively via the Ratatui `Buffer` diff so every
    /// `U+10EEEE` cell carries the theme `doc_bg` background and zero underline attribute.
    pub fn collect_frame_images<'a>(&'a self, layout: &'a VisualLayout) -> Vec<FrameImageRef<'a>> {
        let mut refs = Vec::with_capacity(self.visible_slices.len());
        for slice in &self.visible_slices {
            if let Some(extra_idx) = slice.extra_image_idx {
                if let Some((id, pid, cols, rows, img)) = self.extra_images.get(extra_idx) {
                    refs.push(FrameImageRef {
                        image_id: *id,
                        placement_id: *pid,
                        cols: *cols,
                        rows: *rows,
                        png: img.png.as_slice(),
                    });
                }
            } else if let Some(placement) = layout.placements.get(slice.placement_idx) {
                refs.push(FrameImageRef {
                    image_id: placement.image_id,
                    placement_id: placement.placement_id,
                    cols: placement.cols,
                    rows: placement.rows,
                    png: placement.image.png.as_slice(),
                });
            }
        }
        refs
    }

    fn clear_underlying_hits(&mut self) {
        self.left_tabs.clear();
        self.left_rows.clear();
        self.clear_tag_rect = None;
        self.doc_tabs.clear();
        self.tab_prev_trigger = None;
        self.tab_next_trigger = None;
        self.quick_open_trigger = None;
        self.upgrade_folder_trigger = None;
        self.right_tabs.clear();
        self.right_rows.clear();
        self.restore_buttons.clear();
        self.agent_open_settings_trigger.clear();
        self.agent_thought_toggles.clear();
        self.agent_approval_buttons.clear();
        self.agent_picker_rows.clear();
        self.agent_effort_collapse_trigger = None;
        self.agent_refresh_models_trigger = None;
        self.agent_model_trigger = None;
        self.agent_effort_trigger = None;
        self.agent_perm_trigger = None;
        self.agent_input_rect = None;
        self.search_input_rect = None;
        self.status_theme_trigger = None;
        self.status_settings_trigger = None;
        self.image_slice_rects.clear();
        self.ascii_diagram_rects.clear();
        self.drawer_caption_rects.clear();
        self.cursor_in_collapsed_drawer = false;
    }
}

pub fn render_workspace_frame(
    frame: &mut Frame<'_>,
    ws: &Workspace,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
) -> RenderOverlay {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let geom = workspace_geometry(area, ws);
    let palette = &ws.palette;

    fill_rect(buf, area, palette.doc_bg_color());

    let mut overlay = RenderOverlay {
        left_rail_rect: geom.left_rect,
        right_rail_rect: geom.right_rect,
        center_rect: geom.center_rect,
        frame_area: area,
        content_origin_x: geom.content_origin_x,
        content_origin_y: geom.doc_viewport_rect.y,
        content_width: geom.content_width,
        viewport_rows: geom.viewport_rows,
        ..RenderOverlay::default()
    };

    if is_viewport_too_small(area) {
        let msg = tr(ws.lang, Key::ViewportTooSmall);
        let hint = if area.width >= 4 { msg } else { "…" };
        put_str(
            buf,
            area.x,
            area.y,
            area.right(),
            hint,
            Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.doc_bg_color()),
        );
        return overlay;
    }

    if let Some(tab_rect) = geom.tabline_rect {
        render_tabline(buf, tab_rect, ws, &mut overlay);
    } else if let Some(banner_rect) = geom.standalone_banner_rect {
        render_standalone_banner(buf, banner_rect, ws, &mut overlay);
    }

    let session = ws.active_session();
    let selection =
        (ws.keymap == Keymap::Vim && ws.focus == FocusPane::Center && session.mode != Mode::Read)
            .then(|| ws.vim.visual_selection(session.cursor))
            .flatten();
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
        selection,
        &mut overlay,
    );

    if let Some(left_rect) = geom.left_rect {
        render_left_rail(buf, left_rect, ws, &mut overlay);
    }
    if let Some(right_rect) = geom.right_rect {
        render_right_rail(buf, right_rect, ws, &mut overlay);
    }

    let modal_open =
        ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open || ws.folder_dialog.open;
    if modal_open {
        overlay.visible_slices.clear();
        overlay.osc66_runs.clear();
        overlay.cursor_screen = None;
        overlay.clear_underlying_hits();
        dim_backdrop_for_modal(buf, area, palette);
        if ws.diagram_viewer.open {
            render_diagram_viewer(
                buf,
                area,
                ws,
                rasterizer,
                image_registry,
                cell_metrics,
                &mut overlay,
            );
        } else if ws.settings.open {
            render_settings_dialog(buf, area, ws, &mut overlay);
        } else if ws.folder_dialog.open {
            render_folder_dialog(buf, area, ws, &mut overlay);
        } else if ws.quick_open.open {
            render_quick_open(buf, area, ws, &mut overlay);
        }
    }

    render_statusline_workspace(buf, geom.statusline_rect, ws, &mut overlay);
    if modal_open {
        overlay.status_theme_trigger = None;
        overlay.status_settings_trigger = None;
    }
    overlay
}

fn dim_backdrop_for_modal(buf: &mut Buffer, area: Rect, palette: &Palette) {
    let dim_bg = palette.bar_bg_color();
    let dim_fg = palette.ink_muted_color();
    for y in area.y..area.bottom().saturating_sub(1) {
        crate::ui::sanitize_span_edges(buf, area.x, area.right(), y);
        for x in area.x..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                if cell.symbol().starts_with(PLACEHOLDER_CHAR) {
                    cell.set_symbol(" ");
                    cell.set_diff_option(CellDiffOption::None);
                }
                cell.set_bg(dim_bg);
                cell.set_fg(dim_fg);
                cell.underline_color = Color::Reset;
                cell.modifier = Modifier::empty();
            }
        }
    }
}
