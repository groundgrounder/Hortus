// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless modal overlays: Quick Open (`Ctrl+P`) and Diagram Viewer.

use crate::graphics::{AssetKind, Rasterizer, render_mermaid_ascii_localized};
use crate::i18n::{Key, tr};
use crate::render::document::write_placeholder_row_clipped;
use crate::render::{DiagramViewerClick, RenderOverlay, VisibleSlice};
use crate::tty::{CellMetrics, ImageAssetKey, ImageRegistry, Proto};
use crate::ui::{
    SelectableList, SingleLineInputView, display_width, fill_band, fill_rect, grapheme_width,
    put_str, render_modal_header, render_single_line_input,
};
use crate::workspace::{QuickOpenEntry, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn render_quick_open(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let compact = area.height <= 6;
    let w = if compact {
        area.width.saturating_sub(2).clamp(16, 64).min(area.width)
    } else {
        area.width.saturating_sub(6).clamp(1, 64).min(area.width)
    };
    let h = if compact {
        area.height.saturating_sub(1).clamp(1, 16)
    } else {
        area.height.saturating_sub(6).clamp(1, 16).min(area.height)
    };
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = if compact {
        area.y
    } else {
        area.y + area.height.saturating_sub(h) / 4
    };
    let rect = Rect::new(x, y, w, h);
    overlay.modal_rect = Some(rect);
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);

    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let pad_x = if compact && rect.width < 24 { 1 } else { 2 };
    let right_lim = rect.right().saturating_sub(pad_x).max(x.saturating_add(1));

    let prompt_y = if compact {
        if rect.height >= 3 {
            overlay.quick_open_close_trigger = render_modal_header(
                buf,
                x + pad_x,
                y,
                rect.width,
                right_lim,
                tr(lang, Key::QuickOpenTitle),
                tr(lang, Key::CloseEscAction),
                primary,
                muted,
            );
            y + 1
        } else {
            y
        }
    } else {
        overlay.quick_open_close_trigger = render_modal_header(
            buf,
            x + pad_x,
            y + 1,
            rect.width,
            right_lim,
            tr(lang, Key::QuickOpenTitle),
            tr(lang, Key::CloseEscAction),
            primary,
            muted,
        );
        y + 3
    };
    if prompt_y >= rect.bottom() {
        return;
    }
    let input_x = put_str(
        buf,
        x + pad_x,
        prompt_y,
        right_lim,
        "❯ ",
        accent.add_modifier(Modifier::BOLD),
    )
    .min(right_lim.saturating_sub(1));
    let input_w = right_lim.saturating_sub(input_x).max(1);
    overlay.cursor_screen = render_single_line_input(
        buf,
        SingleLineInputView {
            x: input_x,
            y: prompt_y,
            width: input_w,
            input: &ws.quick_open.query,
            placeholder: tr(lang, Key::QuickOpenPlaceholder),
            masked: false,
            show_cursor: true,
            text_style: primary,
            placeholder_style: muted,
            rule_color: None,
            bg,
        },
    );

    let list_y = if compact { prompt_y + 1 } else { prompt_y + 2 };
    if list_y >= rect.bottom() {
        return;
    }
    let max_rows = if compact {
        rect.bottom().saturating_sub(list_y) as usize
    } else {
        rect.bottom().saturating_sub(list_y + 1) as usize
    };
    if max_rows == 0 {
        return;
    }
    if ws.quick_open.entries.is_empty() {
        put_str(
            buf,
            x + 2,
            list_y,
            right_lim,
            tr(lang, Key::QuickOpenEmpty),
            muted,
        );
        return;
    }
    let window = SelectableList::window(
        ws.quick_open.selected,
        ws.quick_open.entries.len(),
        max_rows,
    );
    for (dy, idx) in window.enumerate() {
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
        let bold_if = if selected {
            Modifier::BOLD
        } else {
            Modifier::empty()
        };
        overlay.quick_open_rows.push((Rect::new(x, ry, w, 1), idx));
        match &ws.quick_open.entries[idx] {
            QuickOpenEntry::Command { label, hint, .. } => {
                put_str(
                    buf,
                    x + 2,
                    ry,
                    right_lim,
                    tr(lang, *label),
                    Style::default()
                        .fg(palette.accent_color())
                        .bg(row_bg)
                        .add_modifier(bold_if),
                );
                let htxt = tr(lang, *hint);
                let hw = display_width(htxt) as u16;
                if rect.width > hw + 10 {
                    put_str(
                        buf,
                        rect.right() - hw - 2,
                        ry,
                        right_lim,
                        htxt,
                        Style::default()
                            .fg(if selected {
                                palette.muted_on_active_bg_color()
                            } else {
                                palette.ink_muted_color()
                            })
                            .bg(row_bg),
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
                    right_lim,
                    path,
                    Style::default().fg(fg).bg(row_bg).add_modifier(bold_if),
                );
                if title != path && nx + 4 < right_lim {
                    nx = put_str(
                        buf,
                        nx + 1,
                        ry,
                        right_lim,
                        "· ",
                        Style::default()
                            .fg(if selected {
                                palette.muted_on_active_bg_color()
                            } else {
                                palette.ink_muted_color()
                            })
                            .bg(row_bg),
                    );
                    put_str(
                        buf,
                        nx,
                        ry,
                        right_lim,
                        title,
                        Style::default()
                            .fg(if selected {
                                palette.muted_on_active_bg_color()
                            } else {
                                palette.ink_muted_color()
                            })
                            .bg(row_bg),
                    );
                }
            }
        }
    }
}

pub(super) fn render_diagram_viewer(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let margin_x = if area.width > 40 { 3 } else { 1 };
    let margin_y = if area.height > 14 { 2 } else { 1 };
    let vw = area
        .width
        .saturating_sub(margin_x * 2)
        .min(area.width)
        .max(1);
    let vh = area
        .height
        .saturating_sub(margin_y * 2)
        .min(area.height)
        .max(1);
    let rect = Rect::new(
        area.x + area.width.saturating_sub(vw) / 2,
        area.y + area.height.saturating_sub(vh) / 2,
        vw,
        vh,
    );
    overlay.modal_rect = Some(rect);
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let right_lim = rect.right().saturating_sub(2).max(rect.x);
    if rect.height < 4 {
        put_str(
            buf,
            rect.x,
            rect.y,
            rect.right(),
            tr(lang, Key::DiagramViewerTitle),
            primary.add_modifier(Modifier::BOLD),
        );
        return;
    }

    put_str(
        buf,
        rect.x + 2,
        rect.y + 1,
        right_lim,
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
        let top_y = rect.y + 1;
        let mut bx = right_lim - rw;
        let zo_end = put_str(buf, bx, top_y, right_lim, zoom_out, muted);
        overlay.diagram_viewer_controls.push((
            Rect::new(bx, top_y, zo_end.saturating_sub(bx), 1),
            DiagramViewerClick::ZoomOut,
        ));
        bx = put_str(buf, zo_end, top_y, right_lim, &format!("  {pct}  "), muted);
        let zi_end = put_str(buf, bx, top_y, right_lim, zoom_in, muted);
        overlay.diagram_viewer_controls.push((
            Rect::new(bx, top_y, zi_end.saturating_sub(bx), 1),
            DiagramViewerClick::ZoomIn,
        ));
        bx = put_str(buf, zi_end, top_y, right_lim, "   ", muted);
        let cl_end = put_str(buf, bx, top_y, right_lim, close_lbl, muted);
        overlay.diagram_viewer_controls.push((
            Rect::new(bx, top_y, cl_end.saturating_sub(bx), 1),
            DiagramViewerClick::Close,
        ));
    }

    let stage = Rect::new(
        rect.x + 2,
        rect.y + 3,
        rect.width.saturating_sub(4).max(1),
        rect.height.saturating_sub(5).max(1),
    );
    fill_rect(buf, stage, palette.doc_bg_color());

    if ws.proto == Proto::Kitty && !palette.ansi {
        let base_w =
            (f64::from(stage.width) * f64::from(cell_metrics.width_px) * 0.45).clamp(220.0, 900.0);
        let target_w = (base_w * ws.diagram_viewer.zoom).clamp(220.0, 1200.0);
        match rasterizer.rasterize_mermaid_scaled(
            &ws.diagram_viewer.source,
            target_w,
            cell_metrics,
            palette,
        ) {
            Ok((image, cols_u16, rows_u16)) => {
                let img_cols = cols_u16 as usize;
                let img_rows = rows_u16 as usize;
                let max_pan_x = img_cols.saturating_sub(stage.width as usize) as isize;
                let max_pan_y = img_rows.saturating_sub(stage.height as usize) as isize;
                overlay.diagram_viewer_max_pan = (max_pan_x, max_pan_y);
                let col_start = ws.diagram_viewer.pan_x.clamp(0, max_pan_x) as usize;
                let row_start = ws.diagram_viewer.pan_y.clamp(0, max_pan_y) as usize;
                let vis_cols = (img_cols - col_start).min(stage.width as usize);
                let vis_rows = (img_rows - row_start).min(stage.height as usize);
                let draw_x = stage.x + stage.width.saturating_sub(vis_cols as u16) / 2;
                let draw_y = stage.y + stage.height.saturating_sub(vis_rows as u16) / 2;
                let image_id = image_registry.id_for(ImageAssetKey::new(
                    AssetKind::Diagram,
                    &ws.diagram_viewer.source,
                    image.width_px,
                    image.height_px,
                    target_w.round() as u32,
                    palette.cache_fingerprint(),
                ));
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
                    cols_u16,
                    rows_u16,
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
                overlay.diagram_viewer_max_pan = (0, 0);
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
        let lines = render_mermaid_ascii_localized(&ws.diagram_viewer.source, lang)
            .unwrap_or_else(|_| vec![tr(lang, Key::UnsupportedDiagram).to_owned()]);
        let max_line_w = lines.iter().map(|l| display_width(l)).max().unwrap_or(0);
        let stage_inner_w = stage.width.saturating_sub(3) as usize;
        let max_pan_x = max_line_w.saturating_sub(stage_inner_w) as isize;
        let max_pan_y = lines.len().saturating_sub(stage.height as usize) as isize;
        overlay.diagram_viewer_max_pan = (max_pan_x, max_pan_y);
        let row_start = ws.diagram_viewer.pan_y.clamp(0, max_pan_y) as usize;
        let col_start = ws.diagram_viewer.pan_x.clamp(0, max_pan_x) as usize;
        let st = Style::default()
            .fg(palette.ink_secondary_color())
            .bg(palette.doc_bg_color());
        for (dy, line) in lines
            .iter()
            .skip(row_start)
            .take(stage.height as usize)
            .enumerate()
        {
            let sliced = slice_from_display_col(line, col_start);
            put_str(
                buf,
                stage.x + 2,
                stage.y + dy as u16,
                stage.right() - 1,
                sliced,
                st,
            );
        }
    }

    put_str(
        buf,
        rect.x + 2,
        rect.bottom() - 2,
        right_lim,
        tr(lang, Key::DiagramViewerHint),
        muted,
    );
}

fn slice_from_display_col(line: &str, start_col: usize) -> &str {
    let mut col = 0usize;
    for (idx, g) in line.grapheme_indices(true) {
        if col >= start_col {
            return &line[idx..];
        }
        col += grapheme_width(g);
    }
    ""
}
