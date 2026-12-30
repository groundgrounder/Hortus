// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared frameless UI primitives: cell drawing, grapheme wrapping, single-line input, and lists.

pub mod list;
pub mod text_input;
pub mod text_wrap;

pub use list::SelectableList;
pub use text_input::{InputAction, SingleLineInput};
pub(crate) use text_input::{SingleLineInputView, render_single_line_input};
pub use text_wrap::{
    display_width, grapheme_width, truncate_with_ellipsis, window_slice, wrap_text,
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

pub(crate) fn fill_rect(buf: &mut Buffer, rect: Rect, bg: Color) {
    let style = Style::default().bg(bg);
    for y in rect.y..rect.bottom() {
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

/// Writes `text` starting at `(start_x, y)` up to `right_limit`, marking continuation cells
/// of double-width CJK/Emoji graphemes with `Cell::set_skip(true)`.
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
            cell.set_diff_option(CellDiffOption::None);
        }
        for pad in 1..w {
            if let Some(cell) = buf.cell_mut((x + pad, y)) {
                cell.set_symbol(" ");
                cell.set_style(style);
                cell.set_diff_option(CellDiffOption::Skip);
            }
        }
        x = x.saturating_add(w);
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
        assert_eq!(c0.diff_option, CellDiffOption::None);
        assert_eq!(c1.diff_option, CellDiffOption::Skip);
        assert_eq!(c2.symbol(), "a");
        assert_eq!(c2.diff_option, CellDiffOption::None);
    }
}
