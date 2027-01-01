// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Center document stream rendering, placeholder projection, and syntax styling.

use crate::app::vim::VisualSelection;
use crate::doc::Mode;
use crate::doc::layout::{
    ImagePlacement, RowKind, SpanStyle, VisualLayout, VisualRow, code_surface_tag_reserve,
};
use crate::doc::session::DocSession;
use crate::i18n::{Key, Lang, tr};
use crate::render::{Osc66Run, RenderOverlay, VisibleSlice};
use crate::theme::Palette;
use crate::tty::{Proto, image_id_fg, placeholder_symbol, placement_id_underline};
use crate::ui::{display_width, fill_band, put_str};
use ratatui_core::buffer::{Buffer, CellDiffOption};
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};
use std::collections::BTreeMap;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_document_stream(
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
    selection: Option<VisualSelection>,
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
    let mut block_slice_ranges: BTreeMap<usize, (u16, usize, usize)> = BTreeMap::new();
    let mut ascii_diag_ranges: BTreeMap<usize, (u16, u16)> = BTreeMap::new();

    for (screen_dy, vrow_idx) in (top..end).enumerate() {
        let screen_y = viewport_rect.y + screen_dy as u16;
        let row = &layout.rows[vrow_idx];
        render_row(
            buf,
            row,
            vrow_idx,
            screen_y,
            origin_x,
            content_w,
            viewport_rect,
            layout,
            palette,
            proto,
            osc66_enabled,
            selection,
            overlay,
            &mut block_slice_ranges,
            &mut ascii_diag_ranges,
        );
        if let Some(sel) = selection {
            apply_selection_highlight(
                buf,
                row,
                screen_y,
                origin_x,
                content_w,
                viewport_rect.right(),
                sel,
                palette,
            );
        }
    }

    for (source_line, (first_y, last_y)) in ascii_diag_ranges {
        overlay.ascii_diagram_rects.push((
            Rect::new(
                origin_x,
                first_y,
                content_w,
                last_y.saturating_sub(first_y).saturating_add(1),
            ),
            source_line,
        ));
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

    let focused_foldable = layout.foldables.iter().find(|f| {
        f.collapsed && session.cursor.line >= f.start_line && session.cursor.line <= f.end_line
    });
    let in_collapsed_drawer = focused_foldable.is_some();
    overlay.cursor_in_collapsed_drawer = session.mode == Mode::Edit && in_collapsed_drawer;
    if session.mode == Mode::Edit
        && let Some(fb) = focused_foldable
    {
        let bar_style = Style::default()
            .fg(palette.accent_color())
            .bg(palette.doc_bg_color());
        if origin_x > viewport_rect.x {
            let bar_x = if origin_x >= viewport_rect.x + 2 {
                origin_x - 2
            } else {
                origin_x - 1
            };
            let vis_start = fb.vrow_start.max(top);
            let vis_end = fb.vrow_end.saturating_add(1).min(end);
            if vis_start < vis_end {
                for vrow_idx in vis_start..vis_end {
                    let screen_y = viewport_rect.y + (vrow_idx - top) as u16;
                    if let Some(cell) = buf.cell_mut((bar_x, screen_y)) {
                        cell.set_symbol("▍");
                        cell.set_style(bar_style);
                        cell.set_diff_option(CellDiffOption::None);
                    }
                }
            } else if fb.vrow_start >= top && fb.vrow_start < end {
                let screen_y = viewport_rect.y + (fb.vrow_start - top) as u16;
                if let Some(cell) = buf.cell_mut((bar_x, screen_y)) {
                    cell.set_symbol("▍");
                    cell.set_style(bar_style);
                    cell.set_diff_option(CellDiffOption::None);
                }
            }
        } else if viewport_rect.width > 0
            && viewport_rect.height > 0
            && fb.vrow_start < end
            && fb.vrow_end >= top
        {
            let vis_start = fb.vrow_start.max(top);
            let screen_y = viewport_rect.y + (vis_start - top) as u16;
            crate::ui::sanitize_span_edges(buf, viewport_rect.x, viewport_rect.x + 1, screen_y);
            if let Some(cell) = buf.cell_mut((viewport_rect.x, screen_y)) {
                cell.set_symbol("▍");
                cell.set_style(bar_style);
                cell.set_diff_option(CellDiffOption::None);
            }
        }
    }
    if session.mode != Mode::Read
        && !in_collapsed_drawer
        && viewport_rect.width > 0
        && viewport_rect.height > 0
    {
        let cv = layout.cursor_visual_pos(
            session.cursor,
            session.cursor_affinity,
            session.active_table_cell,
            session.pending_table_space,
        );
        if cv.vrow >= top && cv.vrow < end {
            let mut cx = (origin_x + cv.col as u16).min(viewport_rect.right().saturating_sub(1));
            let cy = viewport_rect.y + (cv.vrow - top) as u16;
            if cx > viewport_rect.x
                && buf
                    .cell((cx, cy))
                    .is_some_and(|c| c.diff_option == CellDiffOption::Skip || c.symbol().is_empty())
            {
                cx -= 1;
            }
            overlay.cursor_screen = Some((cx, cy));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    buf: &mut Buffer,
    row: &VisualRow,
    vrow_idx: usize,
    screen_y: u16,
    origin_x: u16,
    content_w: u16,
    viewport_rect: Rect,
    layout: &VisualLayout,
    palette: &Palette,
    proto: Proto,
    osc66_enabled: bool,
    selection: Option<VisualSelection>,
    overlay: &mut RenderOverlay,
    block_slice_ranges: &mut BTreeMap<usize, (u16, usize, usize)>,
    ascii_diag_ranges: &mut BTreeMap<usize, (u16, u16)>,
) {
    let area_right = viewport_rect.right();
    let right_limit = (origin_x + content_w).min(area_right);
    match &row.kind {
        RowKind::ScaledHeadingContinuation => {}
        RowKind::ScaledHeading { text, level } => {
            let style = Style::default()
                .fg(palette.heading_fg_color())
                .bg(palette.doc_bg_color())
                .add_modifier(Modifier::BOLD);
            put_str(buf, origin_x, screen_y, right_limit, text, style);
            let row_selected = selection.is_some_and(|sel| {
                let Some(line) = row.source_line else {
                    return false;
                };
                match sel {
                    VisualSelection::Line {
                        start_line,
                        end_line,
                    } => line >= start_line && line <= end_line,
                    VisualSelection::Char { start, end } => line >= start.line && line <= end.line,
                }
            });
            let fits_width = display_width(text).saturating_mul(2) <= content_w as usize;
            let has_full_continuation = screen_y.saturating_add(1) < viewport_rect.bottom()
                && layout
                    .rows
                    .get(vrow_idx + 1)
                    .is_some_and(|next| matches!(next.kind, RowKind::ScaledHeadingContinuation));
            if osc66_enabled
                && proto.supports_osc66()
                && !row_selected
                && *level == 1
                && fits_width
                && has_full_continuation
            {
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
            if let Some(drawer_id) = layout.active_drawer {
                overlay
                    .drawer_caption_rects
                    .push((Rect::new(origin_x, screen_y, content_w, 1), drawer_id));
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
                && !palette.ansi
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
            let mut x = origin_x + row.indent_cols as u16;
            let right_pad = code_surface_tag_reserve(content_w as usize, lang.as_deref()) as u16;
            let code_right = right_limit.saturating_sub(right_pad);
            for span in &row.spans {
                let st = style_for(span.style, palette.mantle_bg_color(), palette);
                x = put_str(buf, x, screen_y, code_right, &span.text, st);
            }
            if let Some(tag) = lang {
                let tw = display_width(tag) as u16;
                if content_w as usize > tw as usize + 8 && x + 1 < right_limit - tw {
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
                let mut st = style_for(span.style, bg, palette);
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
            if let Some(src_line) = row.source_line {
                ascii_diag_ranges
                    .entry(src_line)
                    .and_modify(|entry| {
                        entry.1 = entry.1.max(screen_y);
                    })
                    .or_insert((screen_y, screen_y));
            }
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let mut x = origin_x + row.indent_cols as u16;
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
            for span in &row.spans {
                if let Some(placement_idx) = span.inline_image_idx
                    && proto.supports_images()
                    && !palette.ansi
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
pub(super) fn write_placeholder_row_clipped(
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
            cell.set_diff_option(CellDiffOption::None);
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

#[allow(clippy::too_many_arguments)]
fn apply_selection_highlight(
    buf: &mut Buffer,
    row: &VisualRow,
    screen_y: u16,
    origin_x: u16,
    content_w: u16,
    viewport_right: u16,
    selection: VisualSelection,
    palette: &Palette,
) {
    let sel_bg = palette.active_row_bg_color();
    let right_limit = (origin_x + content_w).min(viewport_right);
    let paint_cell = |buf: &mut Buffer, x: u16| {
        if let Some(cell) = buf.cell_mut((x, screen_y)) {
            cell.set_bg(sel_bg);
            if palette.ansi && cell.fg == sel_bg {
                cell.set_fg(palette.muted_on_active_bg_color());
            }
        }
    };
    let is_block_surface = matches!(
        row.kind,
        RowKind::DrawerCaption { .. }
            | RowKind::TableRule
            | RowKind::ImageSlice { .. }
            | RowKind::ScaledHeadingContinuation
            | RowKind::AsciiDiagram
            | RowKind::AsciiMath
    );
    match selection {
        VisualSelection::Line {
            start_line,
            end_line,
        } => {
            if row
                .source_line
                .is_some_and(|l| l >= start_line && l <= end_line)
            {
                for x in origin_x..right_limit {
                    paint_cell(buf, x);
                }
            }
        }
        VisualSelection::Char { start, end } => {
            if is_block_surface {
                if row
                    .source_line
                    .is_some_and(|l| l >= start.line && l <= end.line)
                {
                    for x in origin_x..right_limit {
                        paint_cell(buf, x);
                    }
                }
                return;
            }
            let start_key = (start.line, start.byte_col);
            let end_key = (end.line, end.byte_col);
            for slot in &row.slots {
                if !slot.visible || slot.is_cell_pad || slot.width == 0 {
                    continue;
                }
                let key = (slot.source_line, slot.byte_start);
                if key >= start_key && key <= end_key {
                    let sx = origin_x.saturating_add(slot.col as u16);
                    let ex = sx.saturating_add(slot.width as u16).min(right_limit);
                    for x in sx..ex {
                        paint_cell(buf, x);
                    }
                }
            }
        }
    }
}

fn style_for(span: SpanStyle, bg: Color, palette: &Palette) -> Style {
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
    if palette.ansi
        && let Some(eff_bg) = style.bg
        && eff_bg == Color::DarkGray
        && fg == Color::DarkGray
    {
        fg = palette.muted_on_active_bg_color();
    }
    style.fg(fg).add_modifier(mods)
}
