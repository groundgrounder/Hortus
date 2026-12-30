// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Unified grapheme width, tab expansion, soft wrapping, ellipsis truncation, and horizontal windowing.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn tab_stop_width(col: usize) -> usize {
    4 - (col % 4)
}

pub fn expand_tabs(text: &str) -> String {
    if !text.contains('\t') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut col = 0usize;
    for g in text.graphemes(true) {
        if g == "\t" {
            let tw = tab_stop_width(col);
            for _ in 0..tw {
                out.push(' ');
            }
            col += tw;
        } else {
            let w = grapheme_width(g);
            out.push_str(g);
            col += w;
        }
    }
    out
}

pub fn grapheme_width(g: &str) -> usize {
    if g == "\t" {
        return 4;
    }
    if g.contains('\u{200d}') || g.chars().any(is_emoji_base) {
        return 2;
    }
    if g.contains('\u{fe0f}')
        && g.chars()
            .next()
            .is_some_and(|ch| !ch.is_ascii() && is_vs16_emoji_capable(ch))
    {
        return 2;
    }
    UnicodeWidthStr::width(g)
}

fn is_emoji_base(ch: char) -> bool {
    matches!(ch as u32, 0x1F300..=0x1FAFF)
}

fn is_vs16_emoji_capable(ch: char) -> bool {
    let cp = ch as u32;
    cp > 0x2000 && !matches!(cp, 0xFE00..=0xFE0F)
}

pub fn display_width(text: &str) -> usize {
    if !text.contains('\t') {
        return text.graphemes(true).map(grapheme_width).sum();
    }
    let mut col = 0usize;
    for g in text.graphemes(true) {
        let w = if g == "\t" {
            tab_stop_width(col)
        } else {
            grapheme_width(g)
        };
        col += w;
    }
    col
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
            let mut gw = if g == "\t" {
                tab_stop_width(cur_w)
            } else {
                grapheme_width(g)
            };
            if cur_w + gw > limit && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur_w = 0;
                if g == "\t" {
                    gw = tab_stop_width(0);
                }
            }
            if g == "\t" {
                for _ in 0..gw {
                    cur.push(' ');
                }
            } else {
                cur.push_str(g);
            }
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
    if max_width == 0 {
        return String::new();
    }
    let expanded = if text.contains('\t') {
        expand_tabs(text)
    } else {
        text.to_owned()
    };
    if display_width(&expanded) <= max_width {
        return expanded;
    }
    if max_width == 1 {
        return "…".into();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for g in expanded.graphemes(true) {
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

/// Returns `(visible_slice, cursor_col_within_viewport)` keeping `cursor_byte` inside `max_width`.
pub fn window_slice(text: &str, cursor_byte: usize, max_width: usize) -> (&str, usize) {
    let limit = max_width.max(1);
    let cursor = cursor_byte.min(text.len());
    let mut starts: Vec<(usize, usize)> = Vec::new(); // (byte_start, width)
    let mut cursor_idx = 0usize;
    let mut col_acc = 0usize;
    for (byte_start, g) in text.grapheme_indices(true) {
        if byte_start < cursor {
            cursor_idx += 1;
        }
        let w = if g == "\t" {
            tab_stop_width(col_acc)
        } else {
            grapheme_width(g)
        };
        col_acc += w;
        starts.push((byte_start, w));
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
