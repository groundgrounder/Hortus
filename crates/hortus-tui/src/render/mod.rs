// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Ratatui workspace renderer and protocol stream encoder.

mod agent_rail;
mod document;
mod overlays;
mod rails;
mod settings;

use crate::app::vim::VimMode;
use crate::doc::Mode;
use crate::doc::layout::VisualLayout;
use crate::graphics::{RasterImage, Rasterizer};
use crate::i18n::{Key, Lang, tr};
use crate::theme::Palette;
use crate::tty::{CellMetrics, CursorShape, FrameImageRef, ImageRegistry, PLACEHOLDER_CHAR, Proto};
use crate::ui::{
    SingleLineInputView, display_width, fill_band, fill_rect, put_str, render_single_line_input,
};
use crate::workspace::{FocusPane, Keymap, LeftTab, RightTab, SettingsTab, Workspace};
use document::render_document_stream;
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
    SetDarkLight(bool),
    OpenCustomTheme,
    SetLanguage(Lang),
    SetDefaultMode(Mode),
    SetGraphics(Proto),
    SetOsc66(bool),
    SetKeymap(Keymap),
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
    pub quick_open_trigger: Option<Rect>,
    pub quick_open_close_trigger: Option<Rect>,
    pub quick_open_rows: Vec<(Rect, usize)>,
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
    pub diagram_viewer_controls: Vec<(Rect, DiagramViewerClick)>,
    pub image_slice_rects: Vec<(Rect, usize)>,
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
        content_origin_x: geom.content_origin_x,
        content_origin_y: geom.doc_viewport_rect.y,
        content_width: geom.content_width,
        viewport_rows: geom.viewport_rows,
        ..RenderOverlay::default()
    };

    if area.width < 20 || area.height < 4 {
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

    let modal_open = ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open;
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

fn render_tabline(buf: &mut Buffer, rect: Rect, ws: &Workspace, overlay: &mut RenderOverlay) {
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

    let mut x = rect.x.saturating_add(2);
    for (idx, tab) in ws.tabs.iter().enumerate() {
        let active = idx == ws.active_tab;
        let name = if tab.display_name.is_empty() {
            tr(ws.lang, Key::TabUntitled)
        } else {
            &tab.display_name
        };
        let label = if tab.session.dirty {
            format!(" {name} {} ", tr(ws.lang, Key::StatusModified))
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

    let bar_fg = Style::default().fg(palette.ink_primary_color()).bg(bar_bg);
    let bar_muted = Style::default().fg(palette.ink_muted_color()).bg(bar_bg);

    let (line_1, col_1) = session.cursor_1based_display();
    let enc = tr(ws.lang, Key::EncodingUtf8);
    let settings_lbl = tr(ws.lang, Key::StatusSettings);
    let theme_slug = palette.slug.as_ref();
    let pending_vim = if ws.pending_ctrl_w {
        Some("^W".to_owned())
    } else {
        (ws.keymap == Keymap::Vim && ws.vim.prompt.is_none())
            .then(|| ws.vim.pending_indicator())
            .filter(|s| !s.is_empty())
    };
    let suffix = if let Some(ref pend) = pending_vim {
        format!("  {pend}  {enc}  {line_1}:{col_1}  ")
    } else {
        format!("  {enc}  {line_1}:{col_1}  ")
    };
    let right_full = format!("{theme_slug}{suffix}{settings_lbl} ");
    let right_w = display_width(&right_full) as u16;
    let left_limit = if rect.width > right_w + 4 {
        rect.right() - right_w - 2
    } else {
        rect.right()
    };

    let modal_open = ws.diagram_viewer.open || ws.settings.open || ws.quick_open.open;
    if ws.keymap == Keymap::Vim
        && ws.focus == FocusPane::Center
        && !modal_open
        && let Some(prompt) = ws.vim.prompt.as_ref()
    {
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
    } else {
        let badge_style = Style::default()
            .fg(palette.accent_on_fill_color())
            .bg(palette.accent_fill_color())
            .add_modifier(Modifier::BOLD);
        let mut left_x = if ws.keymap == Keymap::Vim {
            let vim_lbl = tr(ws.lang, ws.vim.status_badge_key());
            let badge = format!(" {vim_lbl} ");
            let mut x = put_str(buf, rect.x, y, rect.right(), &badge, badge_style);
            if session.mode == Mode::Source {
                x = put_str(
                    buf,
                    x + 1,
                    y,
                    left_limit,
                    tr(ws.lang, Key::ModeSource),
                    Style::default()
                        .fg(palette.accent_color())
                        .bg(bar_bg)
                        .add_modifier(Modifier::BOLD),
                );
            }
            x
        } else {
            let mode_label = match session.mode {
                Mode::Read => tr(ws.lang, Key::ModeRead),
                Mode::Edit => tr(ws.lang, Key::ModeEdit),
                Mode::Source => tr(ws.lang, Key::ModeSource),
            };
            let badge = format!(" {mode_label} ");
            put_str(buf, rect.x, y, rect.right(), &badge, badge_style)
        };

        let display_name = &ws.active_tab_ref().display_name;
        if !display_name.is_empty() {
            left_x = put_str(buf, left_x + 2, y, left_limit, display_name, bar_fg);
        }
        if session.dirty {
            left_x = put_str(
                buf,
                left_x + 1,
                y,
                left_limit,
                tr(ws.lang, Key::StatusModified),
                Style::default().fg(palette.accent_color()).bg(bar_bg),
            );
        }
        if let Some(msg) = ws.toast.as_deref().filter(|m| !m.is_empty()) {
            put_str(buf, left_x + 2, y, left_limit, msg, bar_muted);
        }
    }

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
