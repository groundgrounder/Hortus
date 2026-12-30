// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim word motions (ASCII/CJK/punct) and smartcase search backed by cached `ParsedDoc`.

use crate::doc::SourcePos;
use crate::doc::cache::{LineRole, ParsedDoc, byte_to_pos, pos_to_byte};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn first_non_blank_col(line: &str) -> usize {
    line.char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map_or(0, |(b, _)| b)
}

pub(super) fn snap_to_editable_line(parsed: &ParsedDoc, target_line: usize, dir: isize) -> usize {
    let line_count = parsed.line_starts.len();
    if line_count == 0 {
        return 0;
    }
    let clamped = target_line.min(line_count - 1);
    if !parsed.line_role(clamped).is_protected() {
        return clamped;
    }
    if dir >= 0 {
        for l in clamped..line_count {
            if !parsed.line_role(l).is_protected() {
                return l;
            }
        }
        for l in (0..clamped).rev() {
            if !parsed.line_role(l).is_protected() {
                return l;
            }
        }
    } else {
        for l in (0..=clamped).rev() {
            if !parsed.line_role(l).is_protected() {
                return l;
            }
        }
        for l in (clamped + 1)..line_count {
            if !parsed.line_role(l).is_protected() {
                return l;
            }
        }
    }
    for l in 0..line_count {
        if let LineRole::CodeBody {
            is_empty: true,
            block_end,
            ..
        } = parsed.line_role(l)
        {
            return block_end.min(line_count - 1);
        }
    }
    clamped
}

/// Effective text for Vim motions/normal edits: protected fence lines read as empty.
pub(super) fn editable_line_text(parsed: &ParsedDoc, line: usize) -> &str {
    if parsed.line_role(line).is_protected() {
        ""
    } else {
        parsed.line_str(line)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WordClass {
    Space,
    AsciiWord,
    Cjk,
    Punct,
}

fn char_class(ch: char) -> WordClass {
    if ch.is_whitespace() {
        WordClass::Space
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        WordClass::AsciiWord
    } else if is_cjk(ch) {
        WordClass::Cjk
    } else {
        WordClass::Punct
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
    )
}

fn first_char_class(g: &str) -> WordClass {
    g.chars().next().map_or(WordClass::Space, char_class)
}

pub(super) fn line_graphemes(line: &str) -> Vec<(usize, usize, WordClass)> {
    line.grapheme_indices(true)
        .map(|(b, g)| (b, b + g.len(), first_char_class(g)))
        .collect()
}

pub(super) fn word_forward_in_line(
    line: &str,
    byte_col: usize,
    count: usize,
    for_op: bool,
) -> usize {
    let gs = line_graphemes(line);
    if gs.is_empty() {
        return 0;
    }
    let mut cur = byte_col;
    for _ in 0..count.max(1) {
        let mut idx = gs
            .iter()
            .position(|(b, e, _)| cur >= *b && cur < *e)
            .unwrap_or(gs.len());
        if idx >= gs.len() {
            return line.len();
        }
        let cls = gs[idx].2;
        if cls != WordClass::Space {
            while idx < gs.len() && gs[idx].2 == cls {
                idx += 1;
            }
        }
        while idx < gs.len() && gs[idx].2 == WordClass::Space {
            idx += 1;
        }
        cur = if idx < gs.len() {
            gs[idx].0
        } else if for_op {
            line.len()
        } else {
            gs.last().map_or(0, |(b, _, _)| *b)
        };
    }
    cur
}

pub(super) fn word_backward_in_line(line: &str, byte_col: usize, count: usize) -> usize {
    let gs = line_graphemes(line);
    let mut cur = byte_col;
    for _ in 0..count.max(1) {
        let before = gs.iter().take_while(|(b, _, _)| *b < cur).count();
        if before == 0 {
            return 0;
        }
        let mut i = before - 1;
        while i > 0 && gs[i].2 == WordClass::Space {
            i -= 1;
        }
        let cls = gs[i].2;
        if cls != WordClass::Space {
            while i > 0 && gs[i - 1].2 == cls {
                i -= 1;
            }
        }
        cur = gs[i].0;
    }
    cur
}

pub(super) fn word_end_in_line(line: &str, byte_col: usize, count: usize) -> usize {
    let gs = line_graphemes(line);
    if gs.is_empty() {
        return 0;
    }
    let mut cur = byte_col;
    for _ in 0..count.max(1) {
        let cur_idx = gs.iter().position(|(b, e, _)| cur >= *b && cur < *e);
        let mut idx = cur_idx.map_or(gs.len(), |i| i + 1);
        while idx < gs.len() && gs[idx].2 == WordClass::Space {
            idx += 1;
        }
        if idx >= gs.len() {
            return gs.last().map_or(0, |(b, _, _)| *b);
        }
        let cls = gs[idx].2;
        while idx + 1 < gs.len() && gs[idx + 1].2 == cls {
            idx += 1;
        }
        cur = gs[idx].0;
    }
    cur
}

fn next_editable_line(parsed: &ParsedDoc, from_line: usize) -> Option<usize> {
    let line_count = parsed.line_starts.len();
    ((from_line + 1)..line_count).find(|&l| !parsed.line_role(l).is_protected())
}

fn prev_editable_line(parsed: &ParsedDoc, from_line: usize) -> Option<usize> {
    (0..from_line)
        .rev()
        .find(|&l| !parsed.line_role(l).is_protected())
}

/// Computes `w` (or operator `w` end offset when `for_operator` is true).
pub(super) fn motion_word_forward(
    parsed: &ParsedDoc,
    mut pos: SourcePos,
    count: usize,
    for_operator: bool,
) -> SourcePos {
    let steps = count.max(1);
    for step in 0..steps {
        let is_last_op = for_operator && step + 1 == steps;
        if parsed.line_role(pos.line).is_protected() {
            pos.byte_col = 0;
        }
        let line_text = editable_line_text(parsed, pos.line);
        let gs = line_graphemes(line_text);
        if gs.is_empty() {
            if let Some(next_l) = next_editable_line(parsed, pos.line) {
                pos = SourcePos {
                    line: next_l,
                    byte_col: 0,
                };
            }
            continue;
        }
        let mut idx = gs
            .iter()
            .position(|(b, e, _)| pos.byte_col >= *b && pos.byte_col < *e)
            .unwrap_or(gs.len());
        if idx >= gs.len() {
            if is_last_op {
                pos.byte_col = line_text.len();
                break;
            }
            if let Some(next_l) = next_editable_line(parsed, pos.line) {
                let next_text = editable_line_text(parsed, next_l);
                let ngs = line_graphemes(next_text);
                let col = ngs
                    .iter()
                    .find(|(_, _, c)| *c != WordClass::Space)
                    .map_or(0, |(b, _, _)| *b);
                pos = SourcePos {
                    line: next_l,
                    byte_col: col,
                };
            } else {
                pos.byte_col = line_text.len();
            }
            continue;
        }
        let start_cls = gs[idx].2;
        if start_cls != WordClass::Space {
            while idx < gs.len() && gs[idx].2 == start_cls {
                idx += 1;
            }
        }
        while idx < gs.len() && gs[idx].2 == WordClass::Space {
            idx += 1;
        }
        if idx < gs.len() {
            pos.byte_col = gs[idx].0;
        } else if is_last_op {
            pos.byte_col = line_text.len();
        } else if let Some(next_l) = next_editable_line(parsed, pos.line) {
            let next_text = editable_line_text(parsed, next_l);
            let ngs = line_graphemes(next_text);
            let col = ngs
                .iter()
                .find(|(_, _, c)| *c != WordClass::Space)
                .map_or(0, |(b, _, _)| *b);
            pos = SourcePos {
                line: next_l,
                byte_col: col,
            };
        } else {
            pos.byte_col = gs.last().map_or(0, |(b, _, _)| *b);
        }
    }
    pos
}

pub(super) fn motion_word_backward(
    parsed: &ParsedDoc,
    mut pos: SourcePos,
    count: usize,
) -> SourcePos {
    for _ in 0..count.max(1) {
        if parsed.line_role(pos.line).is_protected() {
            pos.byte_col = 0;
        }
        let line_text = editable_line_text(parsed, pos.line);
        let gs = line_graphemes(line_text);
        let before = gs.iter().take_while(|(b, _, _)| *b < pos.byte_col).count();
        if before == 0 {
            if let Some(prev_l) = prev_editable_line(parsed, pos.line) {
                let prev_text = editable_line_text(parsed, prev_l);
                let pgs = line_graphemes(prev_text);
                if pgs.is_empty() {
                    pos = SourcePos {
                        line: prev_l,
                        byte_col: 0,
                    };
                } else {
                    let mut i = pgs.len() - 1;
                    while i > 0 && pgs[i].2 == WordClass::Space {
                        i -= 1;
                    }
                    let cls = pgs[i].2;
                    while i > 0 && pgs[i - 1].2 == cls {
                        i -= 1;
                    }
                    pos = SourcePos {
                        line: prev_l,
                        byte_col: pgs[i].0,
                    };
                }
            }
            continue;
        }
        let mut i = before - 1;
        while i > 0 && gs[i].2 == WordClass::Space {
            i -= 1;
        }
        let cls = gs[i].2;
        if cls != WordClass::Space {
            while i > 0 && gs[i - 1].2 == cls {
                i -= 1;
            }
        }
        pos.byte_col = gs[i].0;
    }
    pos
}

/// Computes `e` (start byte of the word-end grapheme; operator `e`/`cw` uses `next_grapheme_boundary`).
pub(super) fn motion_word_end(parsed: &ParsedDoc, mut pos: SourcePos, count: usize) -> SourcePos {
    for _ in 0..count.max(1) {
        if parsed.line_role(pos.line).is_protected() {
            pos.byte_col = 0;
        }
        let line_text = editable_line_text(parsed, pos.line);
        let gs = line_graphemes(line_text);
        let cur_idx = gs
            .iter()
            .position(|(b, e, _)| pos.byte_col >= *b && pos.byte_col < *e);
        let mut idx = cur_idx.map_or(gs.len(), |i| i + 1);
        while idx < gs.len() && gs[idx].2 == WordClass::Space {
            idx += 1;
        }
        if idx >= gs.len() {
            if let Some(next_l) = next_editable_line(parsed, pos.line) {
                let ngs = line_graphemes(editable_line_text(parsed, next_l));
                if let Some(mut ni) = ngs.iter().position(|(_, _, c)| *c != WordClass::Space) {
                    let cls = ngs[ni].2;
                    while ni + 1 < ngs.len() && ngs[ni + 1].2 == cls {
                        ni += 1;
                    }
                    pos = SourcePos {
                        line: next_l,
                        byte_col: ngs[ni].0,
                    };
                } else {
                    pos = SourcePos {
                        line: next_l,
                        byte_col: 0,
                    };
                }
            } else if let Some((b, _, _)) = gs.last() {
                pos.byte_col = *b;
            }
            continue;
        }
        let cls = gs[idx].2;
        while idx + 1 < gs.len() && gs[idx + 1].2 == cls {
            idx += 1;
        }
        pos.byte_col = gs[idx].0;
    }
    pos
}

/// Smartcase search wrapping around the buffer (case-sensitive iff `pattern` has uppercase).
pub(super) fn find_search_match(
    parsed: &ParsedDoc,
    pattern: &str,
    from_pos: SourcePos,
    forward: bool,
) -> Option<SourcePos> {
    if pattern.is_empty() {
        return None;
    }
    let text = parsed.text.as_ref();
    let starts = &parsed.line_starts;
    let from_byte = pos_to_byte(text, starts, from_pos);
    let sensitive = pattern.chars().any(char::is_uppercase);
    let needle: Vec<char> = if sensitive {
        pattern.chars().collect()
    } else {
        pattern.chars().flat_map(char::to_lowercase).collect()
    };
    if needle.is_empty() {
        return None;
    }

    let mut matches = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for i in 0..chars.len() {
        let mut matched = true;
        let mut ci = i;
        let mut ni = 0;
        while ni < needle.len() {
            let Some(&(_, ch)) = chars.get(ci) else {
                matched = false;
                break;
            };
            if sensitive {
                if ch != needle[ni] {
                    matched = false;
                    break;
                }
                ni += 1;
            } else {
                for lc in ch.to_lowercase() {
                    if needle.get(ni) != Some(&lc) {
                        matched = false;
                        break;
                    }
                    ni += 1;
                }
                if !matched {
                    break;
                }
            }
            ci += 1;
        }
        if matched {
            matches.push(chars[i].0);
        }
    }
    if matches.is_empty() {
        return None;
    }
    let target_byte = if forward {
        matches
            .iter()
            .copied()
            .find(|&b| {
                if b <= from_byte {
                    return false;
                }
                let pos = byte_to_pos(text, starts, b);
                !parsed.line_role(pos.line).is_hidden_code_fence()
            })
            .or_else(|| {
                matches.iter().copied().find(|&b| {
                    let pos = byte_to_pos(text, starts, b);
                    !parsed.line_role(pos.line).is_hidden_code_fence()
                })
            })?
    } else {
        matches
            .iter()
            .rev()
            .copied()
            .find(|&b| {
                if b >= from_byte {
                    return false;
                }
                let pos = byte_to_pos(text, starts, b);
                !parsed.line_role(pos.line).is_hidden_code_fence()
            })
            .or_else(|| {
                matches.iter().rev().copied().find(|&b| {
                    let pos = byte_to_pos(text, starts, b);
                    !parsed.line_role(pos.line).is_hidden_code_fence()
                })
            })?
    };
    Some(byte_to_pos(text, starts, target_byte))
}
