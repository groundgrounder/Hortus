// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Unified list selection clamping and sliding viewport helpers.

use std::ops::Range;

/// Stateless helpers operating on a `selected` index shared across rails and pickers.
pub struct SelectableList;

impl SelectableList {
    pub fn clamp(selected: &mut usize, len: usize) {
        if len == 0 {
            *selected = 0;
        } else if *selected >= len {
            *selected = len - 1;
        }
    }

    pub fn move_up(selected: &mut usize) {
        *selected = selected.saturating_sub(1);
    }

    pub fn move_down(selected: &mut usize, len: usize) {
        if *selected + 1 < len {
            *selected += 1;
        }
    }

    pub fn move_page_up(selected: &mut usize, page: usize) {
        *selected = selected.saturating_sub(page.max(1));
    }

    pub fn move_page_down(selected: &mut usize, len: usize, page: usize) {
        if len == 0 {
            *selected = 0;
        } else {
            *selected = selected.saturating_add(page.max(1)).min(len - 1);
        }
    }

    /// Computes a fixed-row sliding window `start..end` keeping `selected` visible.
    pub fn window(selected: usize, len: usize, max_rows: usize) -> Range<usize> {
        if len == 0 || max_rows == 0 {
            return 0..0;
        }
        let sel = selected.min(len - 1);
        let start = sel.saturating_sub(max_rows.saturating_sub(1));
        let end = (start + max_rows).min(len);
        start..end
    }

    /// Computes a variable-height sliding window `start..end` keeping `selected` visible
    /// inside `max_rows` terminal rows.
    pub fn window_from_heights(
        selected: usize,
        heights: &[usize],
        max_rows: usize,
    ) -> Range<usize> {
        let len = heights.len();
        if len == 0 || max_rows == 0 {
            return 0..0;
        }
        let sel = selected.min(len - 1);
        // Always include `sel`, expanding upward while it fits.
        let mut used = heights[sel].max(1);
        let mut start = sel;
        while start > 0 {
            let h = heights[start - 1].max(1);
            if used + h > max_rows {
                break;
            }
            used += h;
            start -= 1;
        }
        // Then expand downward if space remains.
        let mut end = sel + 1;
        while end < len {
            let h = heights[end].max(1);
            if used + h > max_rows {
                break;
            }
            used += h;
            end += 1;
        }
        start..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_and_variable_height_windows_always_include_selected_item() {
        let w = SelectableList::window(8, 12, 4);
        assert_eq!(w, 5..9);
        assert!(w.contains(&8));

        let heights = [2, 2, 2, 2, 2, 2];
        let vw = SelectableList::window_from_heights(4, &heights, 5);
        assert!(vw.contains(&4));
        assert!(vw.start >= 2);
        let vw_top = SelectableList::window_from_heights(0, &heights, 5);
        assert_eq!(vw_top, 0..2);
    }
}
