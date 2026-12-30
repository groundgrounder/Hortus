// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Unified grapheme width, soft wrapping, ellipsis truncation, and horizontal windowing.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn grapheme_width(g: &str) -> usize {
    if g.contains('\u{200d}') || g.chars().any(is_emoji_base) {
        return 2;
    }
    UnicodeWidthStr::width(g)
}

fn is_emoji_base(ch: char) -> bool {
    matches!(ch as u32, 0x1F300..=0x1FAFF | 0x2600..=0x27BF)
}

pub fn display_width(text: &str) -> usize {
    text.graphemes(true).map(grapheme_width).sum()
}

pub fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    let limit = max_width.max(4);
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim_end_matches('\r');
        if trimmed.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for g in trimmed.graphemes(true) {
            let gw = grapheme_width(g);
            if cur_w + gw > limit && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            cur.push_str(g);
            cur_w += gw;
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

pub fn truncate_with_ellipsis(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_owned();
    }
    if max_width <= 1 {
        return "…".into();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for g in text.graphemes(true) {
        let gw = grapheme_width(g);
        if w + gw + 1 > max_width {
            out.push('…');
            break;
        }
        out.push_str(g);
        w += gw;
    }
    out
}

pub fn tail_fit(text: &str, max_width: usize) -> &str {
    if display_width(text) <= max_width {
        return text;
    }
    let mut acc = 0usize;
    let mut byte_idx = text.len();
    for (idx, g) in text.grapheme_indices(true).rev() {
        let gw = grapheme_width(g);
        if acc + gw > max_width {
            break;
        }
        acc += gw;
        byte_idx = idx;
    }
    &text[byte_idx..]
}

/// Returns `(visible_slice, cursor_col_within_viewport)` keeping `cursor_byte` inside `max_width`.
pub fn window_slice(text: &str, cursor_byte: usize, max_width: usize) -> (&str, usize) {
    let limit = max_width.max(1);
    let cursor = cursor_byte.min(text.len());
    let mut starts: Vec<(usize, usize)> = Vec::new(); // (byte_start, width)
    let mut cursor_idx = 0usize;
    for (byte_start, g) in text.grapheme_indices(true) {
        if byte_start < cursor {
            cursor_idx += 1;
        }
        starts.push((byte_start, grapheme_width(g)));
    }
    let cursor_idx = cursor_idx.min(starts.len());

    // Expand backwards from cursor to guarantee the caret fits inside the window.
    let mut start_idx = cursor_idx;
    let mut before_w = 0usize;
    while start_idx > 0 {
        let w = starts[start_idx - 1].1;
        if before_w + w > limit.saturating_sub(1) && start_idx < cursor_idx {
            break;
        }
        if before_w + w > limit {
            break;
        }
        before_w += w;
        start_idx -= 1;
    }

    // If the text fits comfortably before the right edge, pull window left to show more tail.
    let mut end_idx = cursor_idx;
    let mut used_w = before_w;
    while end_idx < starts.len() {
        let w = starts[end_idx].1;
        if used_w + w > limit {
            break;
        }
        used_w += w;
        end_idx += 1;
    }

    let start_byte = starts.get(start_idx).map_or(text.len(), |s| s.0);
    let end_byte = starts.get(end_idx).map_or(text.len(), |s| s.0);
    (&text[start_byte..end_byte], before_w)
}
