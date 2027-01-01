// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared frameless UI primitives: cell drawing, grapheme wrapping, single-line input, and lists.

pub mod list;
pub mod text_input;
pub mod text_wrap;

pub use list::SelectableList;
pub use text_input::{
    InputAction, SingleLineInput, is_c0_or_c1_control, is_private_use, sanitize_doc_text,
    sanitize_single_line,
};
pub(crate) use text_input::{SingleLineInputView, render_single_line_input};
pub use text_wrap::{
    display_width, expand_tabs, grapheme_width, middle_truncate_path, tab_stop_width,
    truncate_with_ellipsis, window_slice, wrap_text,
};

use ratatui_core::buffer::{Buffer, CellDiffOption};
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn render_modal_close_action(
    buf: &mut Buffer,
    rect_width: u16,
    right_lim: u16,
    y: u16,
    close_label: &str,
    min_spare_cols: u16,
    style: Style,
) -> Option<Rect> {
    let cw = display_width(close_label) as u16;
    if rect_width <= cw + min_spare_cols {
        return None;
    }
    let cx = right_lim.saturating_sub(cw);
    put_str(buf, cx, y, right_lim, close_label, style);
    Some(Rect::new(cx, y, cw, 1))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_modal_header(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    rect_width: u16,
    right_lim: u16,
    title: &str,
    close_label: &str,
    title_style: Style,
    close_style: Style,
) -> Option<Rect> {
    put_str(
        buf,
        x,
        y,
        right_lim,
        title,
        title_style.add_modifier(Modifier::BOLD),
    );
    render_modal_close_action(buf, rect_width, right_lim, y, close_label, 6, close_style)
}

/// Clears any double-width grapheme split across the left (`x0 - 1`) or right (`x1`) edge
/// of `[x0, x1)` so overlays, bands, and overwritten text never leave half-glyph or stray `Skip` cells.
pub(crate) fn sanitize_span_edges(buf: &mut Buffer, x0: u16, x1: u16, y: u16) {
    if x1 <= x0 || y < buf.area.y || y >= buf.area.bottom() {
        return;
    }
    if x0 > buf.area.x
        && let Some(left) = buf.cell_mut((x0 - 1, y))
    {
        let left_w = match left.diff_option {
            CellDiffOption::ForcedWidth(w) => usize::from(w.get()),
            _ => grapheme_width(left.symbol()),
        };
        if left_w > 1 {
            let bg = left.bg;
            let fg = left.fg;
            left.set_symbol(" ");
            left.set_style(Style::default().fg(fg).bg(bg));
            left.set_diff_option(CellDiffOption::None);
        }
    }
    let mut rx = x1;
    while rx < buf.area.right() {
        let is_skip = buf
            .cell((rx, y))
            .is_some_and(|c| c.diff_option == CellDiffOption::Skip);
        if !is_skip {
            break;
        }
        if let Some(cell) = buf.cell_mut((rx, y)) {
            let bg = cell.bg;
            let fg = cell.fg;
            cell.set_symbol(" ");
            cell.set_style(Style::default().fg(fg).bg(bg));
            cell.set_diff_option(CellDiffOption::None);
        }
        rx = rx.saturating_add(1);
    }
}

pub(crate) fn fill_rect(buf: &mut Buffer, rect: Rect, bg: Color) {
    let style = Style::default().bg(bg);
    for y in rect.y..rect.bottom() {
        sanitize_span_edges(buf, rect.x, rect.right(), y);
        for x in rect.x..rect.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.reset();
                cell.set_style(style);
            }
        }
    }
}

pub(crate) fn fill_band(buf: &mut Buffer, x: u16, y: u16, width: u16, bg: Color) {
    let right = x.saturating_add(width);
    sanitize_span_edges(buf, x, right, y);
    for col in x..right {
        if let Some(cell) = buf.cell_mut((col, y)) {
            cell.set_bg(bg);
        }
    }
}

pub(crate) fn draw_hrule(buf: &mut Buffer, x: u16, y: u16, width: u16, fg: Color, bg: Color) {
    let line = "─".repeat(width as usize);
    put_str(
        buf,
        x,
        y,
        x.saturating_add(width),
        &line,
        Style::default().fg(fg).bg(bg),
    );
}

/// Writes `text` starting at `(start_x, y)` up to `right_limit`, expanding `\t` to 4-column
/// tab stops, setting `ForcedWidth(w)` on wide graphemes, and sanitizing split boundary cells.
pub(crate) fn put_str(
    buf: &mut Buffer,
    start_x: u16,
    y: u16,
    right_limit: u16,
    text: &str,
    style: Style,
) -> u16 {
    let expanded = if text.contains('\t') {
        std::borrow::Cow::Owned(expand_tabs(text))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let clean = if expanded.chars().any(is_c0_or_c1_control) {
        std::borrow::Cow::Owned(
            expanded
                .chars()
                .filter(|&ch| !is_c0_or_c1_control(ch))
                .collect::<String>(),
        )
    } else {
        expanded
    };
    let mut x = start_x;
    let mut total_end = start_x;
    let mut wrote_any = false;
    for g in clean.graphemes(true) {
        let w = grapheme_width(g) as u16;
        if w == 0 {
            continue;
        }
        if x.saturating_add(w) > right_limit {
            break;
        }
        if !wrote_any {
            sanitize_span_edges(buf, start_x, start_x.saturating_add(w), y);
            wrote_any = true;
        }
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(g);
            cell.set_style(style);
            let opt = if w > 1
                && let Some(nz) = std::num::NonZeroU16::new(w)
            {
                CellDiffOption::ForcedWidth(nz)
            } else {
                CellDiffOption::None
            };
            cell.set_diff_option(opt);
        }
        for pad in 1..w {
            if let Some(cell) = buf.cell_mut((x + pad, y)) {
                cell.set_symbol(" ");
                cell.set_style(style);
                cell.set_diff_option(CellDiffOption::Skip);
            }
        }
        x = x.saturating_add(w);
        total_end = x;
    }
    if wrote_any {
        sanitize_span_edges(buf, start_x, total_end, y);
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_str_marks_wide_continuation_cells_as_skipped() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 1));
        let end = put_str(&mut buf, 0, 0, 10, "界a", Style::default());
        assert_eq!(end, 3);
        let c0 = buf.cell((0, 0)).unwrap();
        let c1 = buf.cell((1, 0)).unwrap();
        let c2 = buf.cell((2, 0)).unwrap();
        assert_eq!(c0.symbol(), "界");
        assert_eq!(
            c0.diff_option,
            CellDiffOption::ForcedWidth(std::num::NonZeroU16::new(2).unwrap())
        );
        assert_eq!(c1.diff_option, CellDiffOption::Skip);
        assert_eq!(c2.symbol(), "a");
        assert_eq!(c2.diff_option, CellDiffOption::None);
    }
}
