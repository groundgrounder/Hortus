// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Vim fence classification, word motions (ASCII/CJK/punct), and smartcase search.

use crate::doc::blocks::ScannedBlocks;
use crate::doc::session::DocSession;
use crate::doc::{Mode, SourcePos, snap_to_grapheme_boundary};
use hortus_document::DocumentKind;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineFenceRole {
    Editable,
    HiddenCodeFence {
        block_start: usize,
        block_end: usize,
    },
    DrawerFence {
        block_start: usize,
        block_end: usize,
    },
    CodeBody {
        block_start: usize,
        block_end: usize,
        is_empty: bool,
    },
    DrawerBody {
        block_start: usize,
        block_end: usize,
    },
}

impl LineFenceRole {
    pub(super) fn is_fence(self) -> bool {
        matches!(
            self,
            Self::HiddenCodeFence { .. } | Self::DrawerFence { .. }
        )
    }

    pub(super) fn is_protected(self) -> bool {
        self.is_fence() || matches!(self, Self::CodeBody { is_empty: true, .. })
    }
}

pub(super) fn line_byte_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

pub(super) fn pos_to_byte(text: &str, starts: &[usize], pos: SourcePos) -> usize {
    let line = pos.line.min(starts.len().saturating_sub(1));
    let line_start = starts[line];
    let line_end = starts
        .get(line + 1)
        .map_or(text.len(), |n| n.saturating_sub(1));
    let line_text = &text[line_start..line_end];
    line_start + snap_to_grapheme_boundary(line_text, pos.byte_col)
}

pub(super) fn byte_to_pos(text: &str, starts: &[usize], byte_off: usize) -> SourcePos {
    let target = byte_off.min(text.len());
    let line = match starts.binary_search(&target) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let line_start = starts[line];
    let line_end = starts
        .get(line + 1)
        .map_or(text.len(), |n| n.saturating_sub(1));
    let line_text = &text[line_start..line_end];
    SourcePos {
        line,
        byte_col: snap_to_grapheme_boundary(line_text, target.saturating_sub(line_start)),
    }
}

pub(super) fn classify_line(
    session: &DocSession,
    text: &str,
    lines: &[&str],
    line: usize,
) -> LineFenceRole {
    if session.mode != Mode::Edit || session.kind != DocumentKind::Markdown {
        return LineFenceRole::Editable;
    }
    let scanned = ScannedBlocks::scan(text, lines);
    for c in &scanned.code_blocks {
        if line < c.start_line || line > c.end_line {
            continue;
        }
        let is_empty = c.has_closing_fence && c.start_line + 1 == c.end_line;
        if is_empty {
            return if line == c.start_line {
                LineFenceRole::HiddenCodeFence {
                    block_start: c.start_line,
                    block_end: c.end_line,
                }
            } else {
                LineFenceRole::CodeBody {
                    block_start: c.start_line,
                    block_end: c.end_line,
                    is_empty: true,
                }
            };
        }
        if line == c.start_line || (c.has_closing_fence && line == c.end_line) {
            return LineFenceRole::HiddenCodeFence {
                block_start: c.start_line,
                block_end: c.end_line,
            };
        }
        return LineFenceRole::CodeBody {
            block_start: c.start_line,
            block_end: c.end_line,
            is_empty: false,
        };
    }
    for d in &scanned.diagrams {
        if line >= d.start_line && line <= d.end_line {
            return if line == d.start_line || line == d.end_line {
                LineFenceRole::DrawerFence {
                    block_start: d.start_line,
                    block_end: d.end_line,
                }
            } else {
                LineFenceRole::DrawerBody {
                    block_start: d.start_line,
                    block_end: d.end_line,
                }
            };
        }
    }
    for m in &scanned.display_math {
        if line >= m.start_line && line <= m.end_line {
            return if line == m.start_line || line == m.end_line {
                LineFenceRole::DrawerFence {
                    block_start: m.start_line,
                    block_end: m.end_line,
                }
            } else {
                LineFenceRole::DrawerBody {
                    block_start: m.start_line,
                    block_end: m.end_line,
                }
            };
        }
    }
    LineFenceRole::Editable
}

pub(super) fn first_non_blank_col(line: &str) -> usize {
    line.char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map_or(0, |(b, _)| b)
}

pub(super) fn snap_to_editable_line(
    session: &DocSession,
    text: &str,
    lines: &[&str],
    target_line: usize,
    dir: isize,
) -> usize {
    if lines.is_empty() {
        return 0;
    }
    let clamped = target_line.min(lines.len() - 1);
    if !classify_line(session, text, lines, clamped).is_protected() {
        return clamped;
    }
    if dir >= 0 {
        for l in clamped..lines.len() {
            if !classify_line(session, text, lines, l).is_protected() {
                return l;
            }
        }
        for l in (0..clamped).rev() {
            if !classify_line(session, text, lines, l).is_protected() {
                return l;
            }
        }
    } else {
        for l in (0..=clamped).rev() {
            if !classify_line(session, text, lines, l).is_protected() {
                return l;
            }
        }
        for l in (clamped + 1)..lines.len() {
            if !classify_line(session, text, lines, l).is_protected() {
                return l;
            }
        }
    }
    for l in 0..lines.len() {
        if let LineFenceRole::CodeBody {
            is_empty: true,
            block_end,
            ..
        } = classify_line(session, text, lines, l)
        {
            return block_end.min(lines.len() - 1);
        }
    }
    clamped
}

/// Effective text for Vim motions/normal edits: protected fence lines read as empty.
pub(super) fn editable_line_text<'a>(
    session: &DocSession,
    text: &str,
    lines: &[&'a str],
    line: usize,
) -> &'a str {
    if classify_line(session, text, lines, line).is_protected() {
        ""
    } else {
        lines.get(line).copied().unwrap_or("")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordClass {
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

fn line_graphemes(line: &str) -> Vec<(usize, usize, WordClass)> {
    line.grapheme_indices(true)
        .map(|(b, g)| (b, b + g.len(), first_char_class(g)))
        .collect()
}

fn next_editable_line(
    session: &DocSession,
    text: &str,
    lines: &[&str],
    from_line: usize,
) -> Option<usize> {
    ((from_line + 1)..lines.len()).find(|&l| !classify_line(session, text, lines, l).is_protected())
}

fn prev_editable_line(
    session: &DocSession,
    text: &str,
    lines: &[&str],
    from_line: usize,
) -> Option<usize> {
    (0..from_line)
        .rev()
        .find(|&l| !classify_line(session, text, lines, l).is_protected())
}

/// Computes `w` (or operator `w` end offset when `for_operator` is true).
pub(super) fn motion_word_forward(
    session: &DocSession,
    text: &str,
    lines: &[&str],
    mut pos: SourcePos,
    count: usize,
    for_operator: bool,
) -> SourcePos {
    for step in 0..count.max(1) {
        let is_last_op = for_operator && step + 1 == count.max(1);
        if classify_line(session, text, lines, pos.line).is_protected() {
            pos.byte_col = 0;
        }
        let line_text = editable_line_text(session, text, lines, pos.line);
        let gs = line_graphemes(line_text);
        if gs.is_empty() {
            if let Some(next_l) = next_editable_line(session, text, lines, pos.line) {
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
            if let Some(next_l) = next_editable_line(session, text, lines, pos.line) {
                let next_text = editable_line_text(session, text, lines, next_l);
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
        } else if let Some(next_l) = next_editable_line(session, text, lines, pos.line) {
            let next_text = editable_line_text(session, text, lines, next_l);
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
    session: &DocSession,
    text: &str,
    lines: &[&str],
    mut pos: SourcePos,
    count: usize,
) -> SourcePos {
    for _ in 0..count.max(1) {
        if classify_line(session, text, lines, pos.line).is_protected() {
            pos.byte_col = 0;
        }
        let line_text = editable_line_text(session, text, lines, pos.line);
        let gs = line_graphemes(line_text);
        let before = gs.iter().take_while(|(b, _, _)| *b < pos.byte_col).count();
        if before == 0 {
            if let Some(prev_l) = prev_editable_line(session, text, lines, pos.line) {
                let prev_text = editable_line_text(session, text, lines, prev_l);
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
pub(super) fn motion_word_end(
    session: &DocSession,
    text: &str,
    lines: &[&str],
    mut pos: SourcePos,
    count: usize,
) -> SourcePos {
    for _ in 0..count.max(1) {
        if classify_line(session, text, lines, pos.line).is_protected() {
            pos.byte_col = 0;
        }
        let line_text = editable_line_text(session, text, lines, pos.line);
        let gs = line_graphemes(line_text);
        let cur_idx = gs
            .iter()
            .position(|(b, e, _)| pos.byte_col >= *b && pos.byte_col < *e);
        let mut idx = cur_idx.map_or(gs.len(), |i| i + 1);
        while idx < gs.len() && gs[idx].2 == WordClass::Space {
            idx += 1;
        }
        if idx >= gs.len() {
            if let Some(next_l) = next_editable_line(session, text, lines, pos.line) {
                let ngs = line_graphemes(editable_line_text(session, text, lines, next_l));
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
    text: &str,
    pattern: &str,
    from_pos: SourcePos,
    forward: bool,
) -> Option<SourcePos> {
    if pattern.is_empty() {
        return None;
    }
    let starts = line_byte_starts(text);
    let from_byte = pos_to_byte(text, &starts, from_pos);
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
            .find(|&b| b > from_byte)
            .unwrap_or(matches[0])
    } else {
        matches
            .iter()
            .rev()
            .copied()
            .find(|&b| b < from_byte)
            .unwrap_or(*matches.last().unwrap())
    };
    Some(byte_to_pos(text, &starts, target_byte))
}
