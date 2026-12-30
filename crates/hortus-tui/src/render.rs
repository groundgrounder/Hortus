// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Ratatui renderer, Kitty virtual-cell projection, and single-row statusline.

use crate::i18n::{Key, Lang, tr};
use crate::layout::{
    ImagePlacement, RowKind, SpanStyle, VisualLayout, VisualRow, display_width, grapheme_width,
};
use crate::overlays::{render_diagram_viewer, render_quick_open, render_settings_dialog};
use crate::protocol::{
    Proto, encode_image_upload, encode_osc66_heading, encode_placeholder_slice,
    encode_virtual_placement, image_id_fg, placeholder_symbol, placement_id_underline,
};
use crate::raster::{RasterImage, Rasterizer};
use crate::session::{DocSession, Mode};
use crate::theme::Palette;
use crate::workspace::{
    AgentField, DiffPreviewKind, FocusPane, LeftTab, RightTab, SettingsTab, TabKind, Workspace,
};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use ratatui_core::terminal::Frame;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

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
    EditField(AgentField),
    ToggleShowKey,
    TestConnection,
    CopyMcp,
    OpenConfigToml,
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

#[derive(Clone, Debug, Default)]
pub struct UploadedImages {
    data: std::collections::HashSet<u32>,
    placements: std::collections::HashSet<(u32, u32, u16, u16)>,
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
    /// Extra images produced by modal overlays (e.g. zoomed diagram viewer).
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
    pub upgrade_folder_trigger: Option<Rect>,
    pub right_tabs: Vec<(Rect, RightTab)>,
    pub right_rows: Vec<(Rect, usize)>,
    pub restore_buttons: Vec<(Rect, usize)>,
    pub agent_open_settings_trigger: Option<Rect>,
    pub status_theme_trigger: Option<Rect>,
    pub status_settings_trigger: Option<Rect>,
    pub settings_tabs: Vec<(Rect, SettingsTab)>,
    pub settings_close_trigger: Option<Rect>,
    pub settings_open_toml_trigger: Option<Rect>,
    pub settings_custom_theme_trigger: Option<Rect>,
    pub settings_controls: Vec<(Rect, SettingsClick)>,
    pub image_slice_rects: Vec<(Rect, usize)>,
}

impl RenderOverlay {
    /// Produces the protocol byte stream for visible images and `OSC 66` headings.
    ///
    /// Returns an empty string in `Proto::Ascii` mode (`0` bytes of graphics escapes).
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
            let placement_key = (image_id, placement_id, cols, rows);
            if uploaded.placements.insert(placement_key) {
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

#[derive(Default)]
pub struct FileSwitcherState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
}

impl FileSwitcherState {
    pub fn filtered_indices(&self, files: &[String]) -> Vec<usize> {
        let q = self.query.trim().to_ascii_lowercase();
        files
            .iter()
            .enumerate()
            .filter(|(_, name)| q.is_empty() || name.to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }
}

pub fn content_geometry(area: Rect) -> (u16, u16, u16) {
    let viewport_rows = area.height.saturating_sub(1);
    let max_content = area.width.saturating_sub(4).max(20);
    let content_w = max_content.min(84);
    let origin_x = area.x + area.width.saturating_sub(content_w) / 2;
    (origin_x, content_w, viewport_rows)
}

#[allow(clippy::too_many_arguments)]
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

    // Pure surface contrast with zero box-drawing pane dividers.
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

    // Overlays scrub background placeholders and softly dim background panes so no
    // orphaned image glyph cells or bright foreground tokens peek around modal edges.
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

#[allow(clippy::too_many_arguments)]
fn render_document_stream(
    buf: &mut Buffer,
    viewport_rect: Rect,
    origin_x: u16,
    content_w: u16,
    session: &DocSession,
    layout: &VisualLayout,
    palette: &Palette,
    lang: Lang,
    proto: Proto,
    osc66_enabled: bool,
    overlay: &mut RenderOverlay,
) {
    if session.open_path.is_none() {
        let msg = tr(lang, Key::EmptyFolder);
        let msg_w = display_width(msg) as u16;
        let x = viewport_rect.x + viewport_rect.width.saturating_sub(msg_w) / 2;
        let y = viewport_rect.y + viewport_rect.height / 2;
        put_str(
            buf,
            x,
            y,
            viewport_rect.right(),
            msg,
            Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.doc_bg_color()),
        );
        return;
    }

    let top = session.scroll_row;
    let end = (top + viewport_rect.height as usize).min(layout.total_rows());
    let mut block_slice_ranges: std::collections::BTreeMap<usize, (u16, usize, usize)> =
        std::collections::BTreeMap::new();

    for (screen_dy, vrow_idx) in (top..end).enumerate() {
        let screen_y = viewport_rect.y + screen_dy as u16;
        let row = &layout.rows[vrow_idx];
        render_row(
            buf,
            row,
            screen_y,
            origin_x,
            content_w,
            viewport_rect.right(),
            layout,
            palette,
            proto,
            osc66_enabled,
            overlay,
            &mut block_slice_ranges,
        );
    }

    for (placement_idx, (screen_y, img_row_start, img_row_end)) in block_slice_ranges {
        let placement = &layout.placements[placement_idx];
        let screen_x = origin_x + placement.col_start as u16;
        let h = (img_row_end - img_row_start) as u16;
        overlay.image_slice_rects.push((
            Rect::new(screen_x, screen_y, placement.cols, h),
            placement_idx,
        ));
        overlay.visible_slices.push(VisibleSlice {
            placement_idx,
            extra_image_idx: None,
            image_id: placement.image_id,
            placement_id: placement.placement_id,
            screen_x,
            screen_y,
            img_row_start,
            img_row_end,
            img_col_start: 0,
            img_col_end: placement.cols as usize,
            cols: placement.cols,
        });
    }

    if session.mode != Mode::Read {
        let cv = layout.source_to_visual(session.cursor);
        if cv.vrow >= top && cv.vrow < end {
            let cx = (origin_x + cv.col as u16).min(viewport_rect.right().saturating_sub(1));
            let cy = viewport_rect.y + (cv.vrow - top) as u16;
            overlay.cursor_screen = Some((cx, cy));
        }
    }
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
            "untitled"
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

fn render_left_rail(buf: &mut Buffer, rect: Rect, ws: &Workspace, overlay: &mut RenderOverlay) {
    let palette = &ws.palette;
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);
    if rect.height == 0 {
        return;
    }

    let focused = ws.focus == FocusPane::Left;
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
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let right_lim = rect.right() - 1;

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
            let start = ws.left_selected.saturating_sub(max_rows.saturating_sub(1));
            for (dy, rel) in files.iter().skip(start).take(max_rows).enumerate() {
                let idx = start + dy;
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
            let glyph_st = if focused {
                accent.add_modifier(Modifier::BOLD)
            } else {
                muted
            };
            let gx = put_str(buf, rect.x + 2, prompt_y, right_lim, "/ ", glyph_st);
            if ws.search_query.is_empty() {
                put_str(
                    buf,
                    gx,
                    prompt_y,
                    right_lim,
                    tr(ws.lang, Key::SearchPlaceholder),
                    muted,
                );
                if focused && !ws.settings.open && !ws.quick_open.open && !ws.diagram_viewer.open {
                    overlay.cursor_screen = Some((gx.min(right_lim), prompt_y));
                }
            } else {
                let ex = put_str(buf, gx, prompt_y, right_lim, &ws.search_query, primary);
                if focused && !ws.settings.open && !ws.quick_open.open && !ws.diagram_viewer.open {
                    overlay.cursor_screen = Some((ex.min(right_lim), prompt_y));
                }
            }
            if ws.search_hits.is_empty() {
                if !ws.search_query.trim().is_empty() {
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
            let mut ry = body_y + 1;
            for (idx, hit) in ws.search_hits.iter().enumerate() {
                if ry >= rect.bottom() {
                    break;
                }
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
                    Style::default().fg(palette.ink_muted_color()).bg(row_bg),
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
            let start = ws.left_selected.saturating_sub(max_rows.saturating_sub(1));
            for (dy, item) in tags.iter().skip(start).take(max_rows).enumerate() {
                let idx = start + dy;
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
                    Style::default().fg(palette.ink_muted_color()).bg(row_bg),
                );
                overlay
                    .left_rows
                    .push((Rect::new(rect.x, ry, rect.width, 1), idx));
            }
            let _ = secondary;
        }
    }
}

fn render_right_rail(buf: &mut Buffer, rect: Rect, ws: &Workspace, overlay: &mut RenderOverlay) {
    let palette = &ws.palette;
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);
    if rect.height == 0 {
        return;
    }

    let focused = ws.focus == FocusPane::Right;
    let mut tx = rect.x + 2;
    for (tab, key) in [
        (RightTab::Outline, Key::RightTabOutline),
        (RightTab::Backlinks, Key::RightTabBacklinks),
        (RightTab::Changes, Key::RightTabChanges),
        (RightTab::Agent, Key::RightTabAgent),
    ] {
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
        let end_x = put_str(buf, tx, rect.y, rect.right() - 1, label, st);
        overlay
            .right_tabs
            .push((Rect::new(tx, rect.y, end_x.saturating_sub(tx), 1), tab));
        tx = end_x + 2;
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
            let max_rows = rect.bottom().saturating_sub(body_y) as usize;
            let start = ws.right_selected.saturating_sub(max_rows.saturating_sub(1));
            for (dy, item) in items.iter().skip(start).take(max_rows).enumerate() {
                let idx = start + dy;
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
            let mut ry = body_y;
            for (idx, item) in items.iter().enumerate() {
                if ry >= rect.bottom() {
                    break;
                }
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
                    Style::default().fg(palette.ink_muted_color()).bg(row_bg),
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
            if ws.history_session_id.is_none() {
                let msg = ws.history_note.unwrap_or(Key::ChangesUnavailable);
                put_str(buf, rect.x + 2, body_y, right_lim, tr(ws.lang, msg), muted);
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
            let restore_lbl = tr(ws.lang, Key::ChangesRestoreAction);
            let rw = display_width(restore_lbl) as u16;
            let mut ry = body_y;
            for (idx, item) in ws.changes.iter().enumerate() {
                if ry >= rect.bottom() {
                    break;
                }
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
                        Style::default().fg(palette.ink_muted_color()).bg(row_bg),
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

                // Flat diff preview bands with zero card border.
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
            put_str(
                buf,
                rect.x + 2,
                body_y,
                right_lim,
                tr(ws.lang, Key::AgentReadyTitle),
                accent.add_modifier(Modifier::BOLD),
            );
            let profile_summary = ws
                .active_profile_summary()
                .unwrap_or_else(|| tr(ws.lang, Key::AgentNoProfile).to_owned());
            put_str(
                buf,
                rect.x + 2,
                body_y + 2,
                right_lim,
                &profile_summary,
                primary,
            );
            put_str(
                buf,
                rect.x + 2,
                body_y + 4,
                right_lim,
                tr(ws.lang, Key::AgentReadyNote),
                muted,
            );
            let action = tr(ws.lang, Key::AgentOpenSettingsAction);
            let a_end = put_str(buf, rect.x + 2, body_y + 6, right_lim, action, link);
            overlay.agent_open_settings_trigger = Some(Rect::new(
                rect.x + 2,
                body_y + 6,
                a_end.saturating_sub(rect.x + 2),
                1,
            ));
        }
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
    fill_rect(buf, rect, palette.bar_bg_color());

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

    let bar_fg = Style::default()
        .fg(palette.ink_primary_color())
        .bg(palette.bar_bg_color());
    let bar_muted = Style::default()
        .fg(palette.ink_muted_color())
        .bg(palette.bar_bg_color());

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
            Style::default()
                .fg(palette.accent_color())
                .bg(palette.bar_bg_color()),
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

#[allow(clippy::too_many_arguments)]
pub fn render_frame(
    frame: &mut Frame<'_>,
    session: &DocSession,
    layout: &VisualLayout,
    palette: &Palette,
    lang: Lang,
    proto: Proto,
    toast: Option<&str>,
    switcher: &FileSwitcherState,
) -> RenderOverlay {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let (origin_x, content_w, viewport_rows) = content_geometry(area);

    // Fill entire canvas uniformly with doc_bg (zero borders).
    fill_rect(buf, area, palette.doc_bg_color());

    let mut overlay = RenderOverlay {
        content_origin_x: origin_x,
        content_origin_y: area.y,
        content_width: content_w,
        viewport_rows,
        ..RenderOverlay::default()
    };

    render_document_stream(
        buf,
        Rect::new(area.x, area.y, area.width, viewport_rows),
        origin_x,
        content_w,
        session,
        layout,
        palette,
        lang,
        proto,
        true,
        &mut overlay,
    );

    if switcher.open && session.is_folder() {
        render_file_switcher(buf, area, session, switcher, palette, lang);
    }

    render_statusline(buf, area, session, palette, lang, toast);
    overlay
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    buf: &mut Buffer,
    row: &VisualRow,
    screen_y: u16,
    origin_x: u16,
    content_w: u16,
    area_right: u16,
    layout: &VisualLayout,
    palette: &Palette,
    proto: Proto,
    osc66_enabled: bool,
    overlay: &mut RenderOverlay,
    block_slice_ranges: &mut std::collections::BTreeMap<usize, (u16, usize, usize)>,
) {
    let right_limit = (origin_x + content_w).min(area_right);
    match &row.kind {
        RowKind::Spacer | RowKind::ScaledHeadingContinuation => {}
        RowKind::ScaledHeading { text, level } => {
            let style = Style::default()
                .fg(palette.heading_fg_color())
                .bg(palette.doc_bg_color())
                .add_modifier(Modifier::BOLD);
            put_str(buf, origin_x, screen_y, right_limit, text, style);
            if osc66_enabled && proto.supports_osc66() && *level == 1 {
                overlay.osc66_runs.push(Osc66Run {
                    screen_row: screen_y,
                    screen_col: origin_x,
                    scale: 2,
                    text: text.clone(),
                });
            }
        }
        RowKind::DrawerCaption { left, right } => {
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let muted = Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.mantle_bg_color());
            put_str(buf, origin_x + 1, screen_y, right_limit, left, muted);
            let rw = display_width(right) as u16;
            if right_limit > origin_x + rw + 2 {
                put_str(
                    buf,
                    right_limit - rw - 1,
                    screen_y,
                    right_limit,
                    right,
                    muted,
                );
            }
        }
        RowKind::FrontmatterSummary { summary } => {
            let style = Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.doc_bg_color());
            put_str(buf, origin_x, screen_y, right_limit, summary, style);
        }
        RowKind::ImageSlice {
            placement_idx,
            img_row,
        } => {
            if proto.supports_images()
                && let Some(placement) = layout.placements.get(*placement_idx)
            {
                let start_x = origin_x + placement.col_start as u16;
                write_placeholder_row(
                    buf,
                    start_x,
                    screen_y,
                    right_limit,
                    placement,
                    *img_row,
                    palette,
                );
                block_slice_ranges
                    .entry(*placement_idx)
                    .and_modify(|entry| {
                        entry.2 = entry.2.max(*img_row + 1);
                    })
                    .or_insert((screen_y, *img_row, *img_row + 1));
            }
        }
        RowKind::CodeSurface { lang } => {
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let mut x = origin_x + 1;
            let code_right = if let Some(tag) = lang {
                let tw = display_width(tag) as u16;
                if right_limit > origin_x + tw + 8 {
                    right_limit.saturating_sub(tw + 2)
                } else {
                    right_limit.saturating_sub(1)
                }
            } else {
                right_limit.saturating_sub(1)
            };
            for span in &row.spans {
                let st = style_for(span.style, palette.mantle_bg_color(), palette);
                x = put_str(buf, x, screen_y, code_right, &span.text, st);
            }
            if let Some(tag) = lang {
                let tw = display_width(tag) as u16;
                if right_limit > origin_x + tw + 2 && x + 1 < right_limit - tw {
                    put_str(
                        buf,
                        right_limit - tw - 1,
                        screen_y,
                        right_limit,
                        tag,
                        Style::default()
                            .fg(palette.ink_muted_color())
                            .bg(palette.mantle_bg_color()),
                    );
                }
            }
        }
        RowKind::TableRow { is_header } => {
            let mut x = origin_x + row.indent_cols as u16;
            for span in &row.spans {
                let bg = if span.style.focused_cell {
                    palette.focus_bg_color()
                } else {
                    palette.doc_bg_color()
                };
                let mut st = Style::default().fg(palette.ink_primary_color()).bg(bg);
                if *is_header || span.style.bold {
                    st = st.add_modifier(Modifier::BOLD);
                }
                x = put_str(buf, x, screen_y, right_limit, &span.text, st);
            }
        }
        RowKind::TableRule => {
            let mut x = origin_x + row.indent_cols as u16;
            let st = Style::default()
                .fg(palette.rule_strong_color())
                .bg(palette.doc_bg_color());
            for span in &row.spans {
                x = put_str(buf, x, screen_y, right_limit, &span.text, st);
            }
        }
        RowKind::AsciiDiagram => {
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let mut x = origin_x + 1;
            for span in &row.spans {
                let st = Style::default()
                    .fg(palette.ink_secondary_color())
                    .bg(palette.mantle_bg_color());
                x = put_str(
                    buf,
                    x,
                    screen_y,
                    right_limit.saturating_sub(1),
                    &span.text,
                    st,
                );
            }
        }
        RowKind::AsciiMath => {
            let mut x = origin_x + row.indent_cols as u16;
            for span in &row.spans {
                let st = Style::default()
                    .fg(palette.math_fg_color())
                    .bg(palette.doc_bg_color());
                x = put_str(buf, x, screen_y, right_limit, &span.text, st);
            }
        }
        RowKind::Text => {
            let row_bg = if row.in_drawer {
                palette.mantle_bg_color()
            } else if row.in_active_line {
                palette.focus_bg_color()
            } else {
                palette.doc_bg_color()
            };
            if row.in_drawer || row.in_active_line {
                fill_band(buf, origin_x, screen_y, content_w, row_bg);
            }
            let mut x = origin_x + row.indent_cols as u16;
            if row.in_drawer {
                x = x.saturating_add(1);
            }
            for span in &row.spans {
                if let Some(placement_idx) = span.inline_image_idx
                    && proto.supports_images()
                    && let Some(placement) = layout.placements.get(placement_idx)
                {
                    write_placeholder_row(buf, x, screen_y, right_limit, placement, 0, palette);
                    overlay.visible_slices.push(VisibleSlice {
                        placement_idx,
                        extra_image_idx: None,
                        image_id: placement.image_id,
                        placement_id: placement.placement_id,
                        screen_x: x,
                        screen_y,
                        img_row_start: 0,
                        img_row_end: 1,
                        img_col_start: 0,
                        img_col_end: placement.cols as usize,
                        cols: placement.cols,
                    });
                    x = x.saturating_add(placement.cols);
                } else {
                    let st = style_for(span.style, row_bg, palette);
                    x = put_str(buf, x, screen_y, right_limit, &span.text, st);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_placeholder_row_clipped(
    buf: &mut Buffer,
    start_x: u16,
    screen_y: u16,
    right_limit: u16,
    image_id: u32,
    placement_id: u32,
    img_row: usize,
    img_col_start: usize,
    img_col_end: usize,
    palette: &Palette,
) {
    let fg = image_id_fg(image_id);
    let ul = placement_id_underline(placement_id);
    let bg = palette.doc_bg_color();
    for (dx, c) in (img_col_start..img_col_end).enumerate() {
        let x = start_x.saturating_add(dx as u16);
        if x >= right_limit {
            break;
        }
        let symbol = placeholder_symbol(image_id, img_row, c);
        if let Some(cell) = buf.cell_mut((x, screen_y)) {
            cell.set_symbol(&symbol);
            cell.set_style(Style::default().fg(fg).bg(bg).underline_color(ul));
        }
    }
}

fn write_placeholder_row(
    buf: &mut Buffer,
    start_x: u16,
    screen_y: u16,
    right_limit: u16,
    placement: &ImagePlacement,
    img_row: usize,
    palette: &Palette,
) {
    write_placeholder_row_clipped(
        buf,
        start_x,
        screen_y,
        right_limit,
        placement.image_id,
        placement.placement_id,
        img_row,
        0,
        placement.cols as usize,
        palette,
    );
}

fn render_statusline(
    buf: &mut Buffer,
    area: Rect,
    session: &DocSession,
    palette: &Palette,
    lang: Lang,
    toast: Option<&str>,
) {
    if area.height == 0 {
        return;
    }
    let y = area.bottom() - 1;
    let bar_rect = Rect::new(area.x, y, area.width, 1);
    fill_rect(buf, bar_rect, palette.bar_bg_color());

    let mode_label = match session.mode {
        Mode::Read => tr(lang, Key::ModeRead),
        Mode::Edit => tr(lang, Key::ModeEdit),
        Mode::Source => tr(lang, Key::ModeSource),
    };
    let badge = format!(" {mode_label} ");
    let badge_style = Style::default()
        .fg(palette.accent_on_fill_color())
        .bg(palette.accent_fill_color())
        .add_modifier(Modifier::BOLD);
    let mut left_x = put_str(buf, area.x, y, area.right(), &badge, badge_style);

    let bar_fg = Style::default()
        .fg(palette.ink_primary_color())
        .bg(palette.bar_bg_color());
    let bar_muted = Style::default()
        .fg(palette.ink_muted_color())
        .bg(palette.bar_bg_color());

    if !session.display_name.is_empty() {
        left_x = put_str(
            buf,
            left_x + 2,
            y,
            area.right(),
            &session.display_name,
            bar_fg,
        );
    }
    if session.dirty {
        left_x = put_str(
            buf,
            left_x + 1,
            y,
            area.right(),
            tr(lang, Key::StatusModified),
            Style::default()
                .fg(palette.accent_color())
                .bg(palette.bar_bg_color()),
        );
    }
    if let Some(msg) = toast.filter(|m| !m.is_empty()) {
        put_str(buf, left_x + 2, y, area.right(), msg, bar_muted);
    }

    let (line_1, col_1) = session.cursor_1based_display();
    let enc = tr(lang, Key::EncodingUtf8);
    let right_text = format!("{}  {}  {line_1}:{col_1} ", palette.slug, enc);
    let right_w = display_width(&right_text) as u16;
    if area.width > right_w + 4 {
        put_str(
            buf,
            area.right() - right_w,
            y,
            area.right(),
            &right_text,
            bar_muted,
        );
    }
}

fn render_file_switcher(
    buf: &mut Buffer,
    area: Rect,
    session: &DocSession,
    switcher: &FileSwitcherState,
    palette: &Palette,
    lang: Lang,
) {
    let w = area.width.saturating_sub(8).clamp(24, 60);
    let h = area.height.saturating_sub(6).clamp(6, 14);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 4;
    let rect = Rect::new(x, y, w, h);
    fill_rect(buf, rect, palette.mantle_bg_color());

    let head = tr(lang, Key::FileSwitcherTitle);
    let hint = tr(lang, Key::FileSwitcherHint);
    let muted = Style::default()
        .fg(palette.ink_muted_color())
        .bg(palette.mantle_bg_color());
    let primary = Style::default()
        .fg(palette.ink_primary_color())
        .bg(palette.mantle_bg_color());
    put_str(
        buf,
        x + 2,
        y + 1,
        rect.right() - 2,
        head,
        primary.add_modifier(Modifier::BOLD),
    );
    let hw = display_width(hint) as u16;
    if rect.width > hw + 6 {
        put_str(
            buf,
            rect.right() - hw - 2,
            y + 1,
            rect.right() - 2,
            hint,
            muted,
        );
    }
    let prompt = format!("> {}", switcher.query);
    put_str(
        buf,
        x + 2,
        y + 2,
        rect.right() - 2,
        &prompt,
        Style::default()
            .fg(palette.accent_color())
            .bg(palette.mantle_bg_color()),
    );

    let files = session.folder_files();
    let hits = switcher.filtered_indices(files);
    if hits.is_empty() {
        put_str(
            buf,
            x + 2,
            y + 4,
            rect.right() - 2,
            tr(lang, Key::FileSwitcherEmpty),
            muted,
        );
        return;
    }
    let list_rows = h.saturating_sub(5) as usize;
    let start = switcher
        .selected
        .saturating_sub(list_rows.saturating_sub(1));
    for (dy, idx) in hits.iter().skip(start).take(list_rows).enumerate() {
        let ry = y + 4 + dy as u16;
        let selected = start + dy == switcher.selected;
        let bg = if selected {
            palette.active_row_bg_color()
        } else {
            palette.mantle_bg_color()
        };
        if selected {
            fill_band(buf, x, ry, w, bg);
        }
        let fg = if selected {
            palette.ink_primary_color()
        } else {
            palette.ink_secondary_color()
        };
        put_str(
            buf,
            x + 2,
            ry,
            rect.right() - 2,
            &files[*idx],
            Style::default().fg(fg).bg(bg),
        );
    }
}

fn style_for(span: SpanStyle, bg: ratatui_core::style::Color, palette: &Palette) -> Style {
    let mut style = Style::default().bg(bg);
    let mut fg = palette.ink_primary_color();
    let mut mods = Modifier::empty();

    if span.frontmatter || span.marker {
        fg = palette.ink_muted_color();
    }
    if span.code_block {
        fg = palette.ink_primary_color();
    }
    if let Some(syn) = span.syntax {
        fg = palette.syntax_color(syn);
    }
    if span.focused_cell {
        style = style.bg(palette.focus_bg_color());
    }
    if span.inline_code {
        fg = palette.inline_code_fg_color();
        style = style.bg(palette.code_chip_bg_color());
    }
    if span.wiki_link {
        fg = palette.link_fg_color();
        mods |= Modifier::UNDERLINED;
    }
    if span.inline_math {
        fg = palette.math_fg_color();
    }
    if span.highlight {
        style = style.bg(palette.active_row_bg_color());
    }
    if span.heading > 0 {
        fg = if span.marker {
            palette.ink_muted_color()
        } else {
            palette.heading_fg_color()
        };
        mods |= Modifier::BOLD;
    }
    if span.bold {
        mods |= Modifier::BOLD;
    }
    if span.italic {
        mods |= Modifier::ITALIC;
    }
    if span.strike {
        mods |= Modifier::CROSSED_OUT;
    }
    if span.error {
        fg = palette.err_fg_color();
    }
    style.fg(fg).add_modifier(mods)
}

fn dim_backdrop_for_modal(buf: &mut Buffer, area: Rect, palette: &Palette) {
    let dim_bg = palette.bar_bg_color();
    let dim_fg = palette.ink_muted_color();
    for y in area.y..area.bottom().saturating_sub(1) {
        for x in area.x..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                if cell.symbol().starts_with(crate::protocol::PLACEHOLDER_CHAR) {
                    cell.set_symbol(" ");
                }
                cell.set_bg(dim_bg);
                cell.set_fg(dim_fg);
                cell.modifier.remove(Modifier::BOLD | Modifier::UNDERLINED);
            }
        }
    }
}

pub(crate) fn fill_rect(buf: &mut Buffer, rect: Rect, bg: ratatui_core::style::Color) {
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ");
                cell.set_bg(bg);
            }
        }
    }
}

pub(crate) fn fill_band(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    width: u16,
    bg: ratatui_core::style::Color,
) {
    let right = x.saturating_add(width);
    for col in x..right {
        if let Some(cell) = buf.cell_mut((col, y)) {
            cell.set_bg(bg);
        }
    }
}

pub(crate) fn put_str(
    buf: &mut Buffer,
    start_x: u16,
    y: u16,
    right_limit: u16,
    text: &str,
    style: Style,
) -> u16 {
    let mut x = start_x;
    for g in text.graphemes(true) {
        let w = grapheme_width(g) as u16;
        if w == 0 {
            continue;
        }
        if x.saturating_add(w) > right_limit {
            break;
        }
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(g);
            cell.set_style(style);
        }
        for pad in 1..w {
            if let Some(cell) = buf.cell_mut((x + pad, y)) {
                cell.set_symbol(" ");
                cell.set_style(style);
            }
        }
        x = x.saturating_add(w);
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutParams, build_visual_layout};
    use crate::protocol::PLACEHOLDER_CHAR;
    use crate::raster::Rasterizer;
    use crate::session::{DocSession, SourcePos};
    use crate::theme::CATPPUCCIN_MOCHA;
    use ratatui_core::backend::TestBackend;
    use ratatui_core::terminal::Terminal;

    #[test]
    fn ascii_mode_emits_zero_graphics_escapes_and_kitty_clips_on_scroll() {
        let md = "# Title\n\n```mermaid\nflowchart LR\n  A[Start] --> B[Mid]\n  B --> C[End]\n```\n\n$$L(\\theta) = \\sum_{i=1}^n w_i$$\n";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        std::fs::write(&file, md).unwrap();

        // 1. ASCII mode
        let session = DocSession::open(&file, Some(Mode::Read)).unwrap();
        let mut raster = Rasterizer::new();
        let lyt_ascii = build_visual_layout(LayoutParams {
            text: &session.text(),
            mode: session.mode,
            proto: Proto::Ascii,
            lang: Lang::Zh,
            cursor: SourcePos::default(),
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut overlay_ascii = RenderOverlay::default();
        term.draw(|f| {
            overlay_ascii = render_frame(
                f,
                &session,
                &lyt_ascii,
                &CATPPUCCIN_MOCHA,
                Lang::Zh,
                Proto::Ascii,
                None,
                &FileSwitcherState::default(),
            );
        })
        .unwrap();
        let mut uploaded = UploadedImages::default();
        let stream_ascii = overlay_ascii.encode_protocol_stream(
            &lyt_ascii,
            Proto::Ascii,
            &CATPPUCCIN_MOCHA,
            &mut uploaded,
        );
        assert!(
            stream_ascii.is_empty(),
            "ASCII mode must emit 0 graphics bytes"
        );
        let buf = term.backend().buffer();
        let mut buf_text = String::new();
        for y in buf.area().y..buf.area().bottom() {
            let mut x = buf.area().x;
            while x < buf.area().right() {
                let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
                if sym.starts_with(PLACEHOLDER_CHAR) {
                    buf_text.push(PLACEHOLDER_CHAR);
                    x += 1;
                } else {
                    buf_text.push_str(sym);
                    x += grapheme_width(sym).max(1) as u16;
                }
            }
        }
        assert!(!buf_text.contains(PLACEHOLDER_CHAR));
        assert!(!buf_text.contains("\x1b_G"));
        assert!(!buf_text.contains("\x1b]66;"));
        assert!(buf_text.contains("阅读"));
        assert!(buf_text.contains("catppuccin_mocha  UTF-8  "));
        assert!(!buf_text.contains("纯字符"));

        // 2. Kitty mode with partial scroll clipping
        let mut session_kitty = DocSession::open(&file, Some(Mode::Read)).unwrap();
        let lyt_kitty = build_visual_layout(LayoutParams {
            text: &session_kitty.text(),
            mode: session_kitty.mode,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos::default(),
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let mermaid_p = lyt_kitty
            .placements
            .iter()
            .find(|p| p.kind == crate::layout::PlacementKind::Mermaid)
            .expect("mermaid placement");
        let crop_rows = (mermaid_p.rows as usize / 2).max(1);
        session_kitty.scroll_row = mermaid_p.vrow_start + crop_rows;
        let mut term_k = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut overlay_k = RenderOverlay::default();
        term_k
            .draw(|f| {
                overlay_k = render_frame(
                    f,
                    &session_kitty,
                    &lyt_kitty,
                    &CATPPUCCIN_MOCHA,
                    Lang::Zh,
                    Proto::Kitty,
                    None,
                    &FileSwitcherState::default(),
                );
            })
            .unwrap();
        let sliced = overlay_k
            .visible_slices
            .iter()
            .find(|s| s.image_id == mermaid_p.image_id)
            .expect("clipped mermaid slice visible");
        assert_eq!(sliced.img_row_start, crop_rows);
        assert!(sliced.img_row_end <= mermaid_p.rows as usize);
        let stream_k = overlay_k.encode_protocol_stream(
            &lyt_kitty,
            Proto::Kitty,
            &CATPPUCCIN_MOCHA,
            &mut uploaded,
        );
        assert!(stream_k.contains("U=1"));
        assert!(stream_k.contains(PLACEHOLDER_CHAR));
    }

    #[test]
    fn repeated_images_upload_once_and_emit_each_placement() {
        let md = "\
$x^2+1$

$y$

$x^2+1$

```mermaid
flowchart LR
  A[Shared] --> B[Formula]
```

```mermaid
flowchart LR
  A[Shared] --> B[Formula]
```
";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("repeat.md");
        std::fs::write(&file, md).unwrap();
        let session = DocSession::open(&file, Some(Mode::Read)).unwrap();
        let mut raster = Rasterizer::new();
        let layout = build_visual_layout(LayoutParams {
            text: &session.text(),
            mode: session.mode,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos::default(),
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            osc66_heading_scale: true,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });

        let inline_count = layout
            .placements
            .iter()
            .filter(|p| p.kind == crate::layout::PlacementKind::InlineMath)
            .count();
        assert_eq!(inline_count, 3, "expected three inline placements");
        let repeated_inline: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == crate::layout::PlacementKind::InlineMath && p.label == "x^2+1")
            .collect();
        assert_eq!(repeated_inline.len(), 2);
        assert_eq!(repeated_inline[0].image_id, repeated_inline[1].image_id);
        assert_ne!(
            repeated_inline[0].placement_id,
            repeated_inline[1].placement_id
        );

        let diagrams: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == crate::layout::PlacementKind::Mermaid)
            .collect();
        assert_eq!(diagrams.len(), 2);
        assert_eq!(diagrams[0].image_id, diagrams[1].image_id);
        assert_ne!(diagrams[0].placement_id, diagrams[1].placement_id);

        let mut terminal = Terminal::new(TestBackend::new(120, 60)).unwrap();
        let mut overlay = RenderOverlay::default();
        terminal
            .draw(|f| {
                overlay = render_frame(
                    f,
                    &session,
                    &layout,
                    &CATPPUCCIN_MOCHA,
                    Lang::Zh,
                    Proto::Kitty,
                    None,
                    &FileSwitcherState::default(),
                );
            })
            .unwrap();

        let mut uploaded = UploadedImages::default();
        let stream =
            overlay.encode_protocol_stream(&layout, Proto::Kitty, &CATPPUCCIN_MOCHA, &mut uploaded);
        for (image_id, placements) in [
            (repeated_inline[0].image_id, &repeated_inline),
            (diagrams[0].image_id, &diagrams),
        ] {
            let uploads = stream.matches(&format!("a=t,f=100,i={image_id},")).count();
            assert_eq!(uploads, 1, "image {image_id} must upload exactly once");
            for placement in placements {
                let virtual_seq = format!(
                    "\x1b_Ga=p,U=1,i={},p={},c={},r={},q=2\x1b\\",
                    placement.image_id, placement.placement_id, placement.cols, placement.rows
                );
                assert!(
                    stream.contains(&virtual_seq),
                    "missing virtual placement for p={}: {virtual_seq:?}",
                    placement.placement_id
                );
                let underline = placement_id_underline(placement.placement_id);
                let ratatui_core::style::Color::Rgb(r, g, b) = underline else {
                    panic!("placement underline must be RGB");
                };
                assert!(
                    stream.contains(&format!("\x1b[58;2;{r};{g};{b}m")),
                    "missing placeholder slice underline color for p={}",
                    placement.placement_id
                );
            }
        }

        let second =
            overlay.encode_protocol_stream(&layout, Proto::Kitty, &CATPPUCCIN_MOCHA, &mut uploaded);
        assert!(!second.contains("a=t,f=100"));
        assert!(!second.contains("a=p,U=1"));
        assert!(second.contains(PLACEHOLDER_CHAR));
    }
}
