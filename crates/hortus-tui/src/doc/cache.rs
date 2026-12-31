// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Revision-keyed parsed document cache, authoritative `LineRole` classification,
//! and binary-search byte/UTF-16 coordinate conversions.

use crate::doc::blocks::ScannedBlocks;
use crate::doc::{Mode, SourcePos, snap_to_grapheme_boundary};
use crate::workspace::OutlineItem;
use hortus_document::DocumentKind;
use hortus_document::outline::Heading as DocHeading;
use hortus_document::table_model::{TableBlock, detect_tables_in_lines};
use std::sync::Arc;

/// Authoritative per-line fence and drawer classification shared by navigation and Vim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineRole {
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
    SingleLineMath {
        math_idx: usize,
    },
}

impl LineRole {
    pub fn is_hidden_code_fence(self) -> bool {
        matches!(self, Self::HiddenCodeFence { .. })
    }

    pub fn is_fence(self) -> bool {
        matches!(
            self,
            Self::HiddenCodeFence { .. } | Self::DrawerFence { .. }
        )
    }

    pub fn is_protected(self) -> bool {
        self.is_fence()
            || matches!(
                self,
                Self::CodeBody { is_empty: true, .. } | Self::SingleLineMath { .. }
            )
    }
}

/// Immutable parsed snapshot cached per `(revision, mode, kind)`.
pub struct ParsedDoc {
    pub revision: u64,
    pub mode: Mode,
    pub kind: DocumentKind,
    pub text: Arc<str>,
    pub line_starts: Vec<usize>,
    pub line_u16_starts: Vec<usize>,
    pub total_u16_len: usize,
    pub scanned: ScannedBlocks,
    pub tables: Vec<TableBlock>,
    pub line_roles: Vec<LineRole>,
    pub outline: Option<Vec<OutlineItem>>,
}

impl ParsedDoc {
    pub fn build(
        revision: u64,
        mode: Mode,
        kind: DocumentKind,
        text: Arc<str>,
        outline: Option<Vec<OutlineItem>>,
    ) -> Self {
        let (line_starts, line_u16_starts, total_u16_len) = compute_line_starts(&text);
        let lines = slice_lines(&text, &line_starts);
        let scanned = if mode != Mode::Source && kind == DocumentKind::Markdown {
            ScannedBlocks::scan_with_starts(&text, &lines, &line_starts)
        } else {
            ScannedBlocks::default()
        };
        let tables = if mode != Mode::Source && kind == DocumentKind::Markdown {
            let excluded = scanned.table_excluded(lines.len());
            detect_tables_in_lines(&lines, &excluded)
        } else {
            Vec::new()
        };
        let line_roles = build_line_roles(lines.len(), mode, kind, &scanned);
        let outline = outline.or_else(|| {
            (kind == DocumentKind::Markdown).then(|| {
                let headings = hortus_document::outline::parse(&text);
                outline_items_from_headings(&text, &line_starts, &line_u16_starts, &headings)
            })
        });
        Self {
            revision,
            mode,
            kind,
            text,
            line_starts,
            line_u16_starts,
            total_u16_len,
            scanned,
            tables,
            line_roles,
            outline,
        }
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len().max(1)
    }

    pub fn line_str(&self, line: usize) -> &str {
        line_slice(&self.text, &self.line_starts, line)
    }

    pub fn lines(&self) -> Vec<&str> {
        slice_lines(&self.text, &self.line_starts)
    }

    pub fn line_role(&self, line: usize) -> LineRole {
        self.line_roles
            .get(line)
            .copied()
            .unwrap_or(LineRole::Editable)
    }

    pub fn table_at_line(&self, line: usize) -> Option<&TableBlock> {
        self.tables
            .iter()
            .find(|t| line >= t.start_line && line <= t.end_line)
    }

    pub fn is_editable_unclosed_opener(&self, line: usize) -> bool {
        self.scanned
            .code_blocks
            .iter()
            .any(|c| c.start_line == line && !c.has_closing_fence)
            || self
                .scanned
                .diagrams
                .iter()
                .any(|d| d.start_line == line && !d.has_closing_fence)
    }

    pub fn code_body_indent_len(&self, line: usize) -> usize {
        let Some(c) = self
            .scanned
            .code_blocks
            .iter()
            .find(|c| line > c.start_line && line <= c.end_line)
        else {
            return 0;
        };
        if c.has_closing_fence && line >= c.end_line {
            return 0;
        }
        let open_line = self.line_str(c.start_line);
        let q_len = hortus_document::code_syntax::strip_blockquote_prefix_len(open_line);
        let after_q = &open_line[q_len..];
        let indent_len = after_q.bytes().take_while(|&b| b == b' ').count();
        let body_start = c.start_line + 1;
        let body_end_excl = if c.has_closing_fence {
            c.end_line
        } else {
            (c.end_line + 1).min(self.line_starts.len())
        };
        if q_len > 0 {
            let line_str = self.line_str(line);
            let lq = hortus_document::code_syntax::strip_blockquote_prefix_len(line_str);
            if lq == 0 {
                return 0;
            }
            if indent_len == 0 || indent_len > 3 || body_start >= body_end_excl {
                return lq;
            }
            let open_indent = &after_q[..indent_len];
            let all_indented = (body_start..body_end_excl).all(|l| {
                let s = self.line_str(l);
                let sq = hortus_document::code_syntax::strip_blockquote_prefix_len(s);
                let rest = &s[sq..];
                rest.is_empty() || rest.starts_with(open_indent)
            });
            return if all_indented && !line_str[lq..].is_empty() {
                lq + indent_len
            } else {
                lq
            };
        }
        if indent_len == 0 || indent_len > 3 {
            return 0;
        }
        let open_indent = &open_line[..indent_len];
        if body_start >= body_end_excl {
            return 0;
        }
        let all_indented = (body_start..body_end_excl).all(|l| {
            let s = self.line_str(l);
            s.is_empty() || s.starts_with(open_indent)
        });
        if all_indented && !self.line_str(line).is_empty() {
            indent_len
        } else {
            0
        }
    }

    /// Computes the cursor jump target when stepping onto a hidden code fence in `Edit` mode.
    pub fn hidden_fence_skip_target(&self, line: usize, dir: isize) -> Option<SourcePos> {
        let LineRole::HiddenCodeFence {
            block_start,
            block_end,
        } = self.line_role(line)
        else {
            return None;
        };
        if line == block_start && self.is_editable_unclosed_opener(line) {
            return None;
        }
        let is_empty = self.line_role(block_end)
            == LineRole::CodeBody {
                block_start,
                block_end,
                is_empty: true,
            };
        let line_count = self.line_starts.len();
        let last_line = line_count.saturating_sub(1);
        if is_empty {
            if dir >= 0 {
                return Some(SourcePos {
                    line: block_end.min(last_line),
                    byte_col: 0,
                });
            }
            return (block_start > 0).then(|| SourcePos {
                line: block_start - 1,
                byte_col: self.line_str(block_start - 1).len(),
            });
        }
        if line == block_start {
            if dir >= 0 {
                let target_line = (block_start + 1).min(last_line);
                return Some(SourcePos {
                    line: target_line,
                    byte_col: self.code_body_indent_len(target_line),
                });
            }
            return (block_start > 0).then(|| SourcePos {
                line: block_start - 1,
                byte_col: self.line_str(block_start - 1).len(),
            });
        }
        if dir >= 0 {
            return (block_end + 1 < line_count).then_some(SourcePos {
                line: block_end + 1,
                byte_col: 0,
            });
        }
        let prev_body = block_end.saturating_sub(1);
        Some(SourcePos {
            line: prev_body,
            byte_col: self.line_str(prev_body).len(),
        })
    }

    pub fn pos_to_byte(&self, pos: SourcePos) -> usize {
        pos_to_byte(&self.text, &self.line_starts, pos)
    }

    pub fn byte_to_pos(&self, byte_off: usize) -> SourcePos {
        byte_to_pos(&self.text, &self.line_starts, byte_off)
    }

    pub fn pos_to_utf16(&self, pos: SourcePos) -> usize {
        source_pos_to_utf16_with_starts(
            &self.text,
            &self.line_starts,
            &self.line_u16_starts,
            self.total_u16_len,
            pos,
        )
    }

    pub fn utf16_to_pos(&self, target_u16: usize) -> SourcePos {
        utf16_to_source_pos_with_starts(
            &self.text,
            &self.line_starts,
            &self.line_u16_starts,
            target_u16,
        )
    }
}

fn build_line_roles(
    line_count: usize,
    mode: Mode,
    kind: DocumentKind,
    scanned: &ScannedBlocks,
) -> Vec<LineRole> {
    let mut roles = vec![LineRole::Editable; line_count];
    if mode != Mode::Edit || kind != DocumentKind::Markdown {
        return roles;
    }
    for c in &scanned.code_blocks {
        if c.start_line >= line_count {
            continue;
        }
        let end = c.end_line.min(line_count - 1);
        let is_empty = c.has_closing_fence && c.start_line + 1 == c.end_line;
        if is_empty {
            roles[c.start_line] = LineRole::HiddenCodeFence {
                block_start: c.start_line,
                block_end: c.end_line,
            };
            if c.end_line < line_count {
                roles[c.end_line] = LineRole::CodeBody {
                    block_start: c.start_line,
                    block_end: c.end_line,
                    is_empty: true,
                };
            }
            continue;
        }
        roles[c.start_line] = LineRole::HiddenCodeFence {
            block_start: c.start_line,
            block_end: c.end_line,
        };
        if c.has_closing_fence && c.end_line < line_count {
            roles[c.end_line] = LineRole::HiddenCodeFence {
                block_start: c.start_line,
                block_end: c.end_line,
            };
        }
        let body_end_excl = if c.has_closing_fence {
            end
        } else {
            end.saturating_add(1).min(line_count)
        };
        for role in roles.iter_mut().take(body_end_excl).skip(c.start_line + 1) {
            *role = LineRole::CodeBody {
                block_start: c.start_line,
                block_end: c.end_line,
                is_empty: false,
            };
        }
    }
    if let Some(fm_end) = scanned.frontmatter_end {
        mark_drawer_roles(&mut roles, 0, fm_end, true);
    }
    for d in &scanned.diagrams {
        mark_drawer_roles(&mut roles, d.start_line, d.end_line, d.has_closing_fence);
    }
    for (math_idx, m) in scanned.display_math.iter().enumerate() {
        if m.start_line == m.end_line {
            if let Some(slot) = roles.get_mut(m.start_line)
                && *slot == LineRole::Editable
            {
                *slot = LineRole::SingleLineMath { math_idx };
            }
        } else {
            mark_drawer_roles(&mut roles, m.start_line, m.end_line, true);
        }
    }
    roles
}

fn mark_drawer_roles(
    roles: &mut [LineRole],
    start_line: usize,
    end_line: usize,
    has_closing_fence: bool,
) {
    let line_count = roles.len();
    if start_line >= line_count {
        return;
    }
    if start_line == end_line {
        return;
    }
    let last = end_line.min(line_count - 1);
    for (line, slot) in roles.iter_mut().enumerate().take(last + 1).skip(start_line) {
        if *slot != LineRole::Editable {
            continue;
        }
        *slot = if line == start_line || (has_closing_fence && line == end_line) {
            LineRole::DrawerFence {
                block_start: start_line,
                block_end: end_line,
            }
        } else {
            LineRole::DrawerBody {
                block_start: start_line,
                block_end: end_line,
            }
        };
    }
}

pub(crate) fn outline_items_from_headings(
    text: &str,
    byte_starts: &[usize],
    u16_starts: &[usize],
    headings: &[DocHeading],
) -> Vec<OutlineItem> {
    headings
        .iter()
        .map(|h| OutlineItem {
            level: h.level,
            title: h.title.clone(),
            line: utf16_to_source_pos_with_starts(text, byte_starts, u16_starts, h.start).line,
        })
        .collect()
}

pub(crate) fn compute_line_starts(text: &str) -> (Vec<usize>, Vec<usize>, usize) {
    let mut byte_starts = vec![0];
    let mut u16_starts = vec![0];
    let mut u16_acc = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch == '\n' {
            u16_acc += 1;
            byte_starts.push(idx + 1);
            u16_starts.push(u16_acc);
        } else {
            u16_acc += ch.len_utf16();
        }
    }
    (byte_starts, u16_starts, u16_acc)
}

pub(crate) fn byte_to_line(line_starts: &[usize], byte: usize) -> usize {
    match line_starts.binary_search(&byte) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

pub(crate) fn line_slice<'a>(text: &'a str, line_starts: &[usize], line: usize) -> &'a str {
    let Some(&start) = line_starts.get(line) else {
        return "";
    };
    let end = line_starts
        .get(line + 1)
        .map_or(text.len(), |n| n.saturating_sub(1));
    text[start..end].trim_end_matches('\r')
}

fn slice_lines<'a>(text: &'a str, line_starts: &[usize]) -> Vec<&'a str> {
    (0..line_starts.len())
        .map(|idx| line_slice(text, line_starts, idx))
        .collect()
}

pub(crate) fn pos_to_byte(text: &str, starts: &[usize], pos: SourcePos) -> usize {
    let line = pos.line.min(starts.len().saturating_sub(1));
    let line_text = line_slice(text, starts, line);
    starts[line] + snap_to_grapheme_boundary(line_text, pos.byte_col)
}

pub(crate) fn byte_to_pos(text: &str, starts: &[usize], byte_off: usize) -> SourcePos {
    let target = byte_off.min(text.len());
    let line = byte_to_line(starts, target);
    let line_start = starts[line];
    let line_text = line_slice(text, starts, line);
    SourcePos {
        line,
        byte_col: snap_to_grapheme_boundary(line_text, target.saturating_sub(line_start)),
    }
}

pub(crate) fn source_pos_to_utf16_with_starts(
    text: &str,
    byte_starts: &[usize],
    u16_starts: &[usize],
    total_u16_len: usize,
    pos: SourcePos,
) -> usize {
    if pos.line >= byte_starts.len() {
        return total_u16_len;
    }
    let line = line_slice(text, byte_starts, pos.line);
    let b = snap_to_grapheme_boundary(line, pos.byte_col);
    u16_starts[pos.line] + line[..b].encode_utf16().count()
}

pub(crate) fn utf16_to_source_pos_with_starts(
    text: &str,
    byte_starts: &[usize],
    u16_starts: &[usize],
    target_u16: usize,
) -> SourcePos {
    use unicode_segmentation::UnicodeSegmentation;
    let line_idx = match u16_starts.binary_search(&target_u16) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let line = line_slice(text, byte_starts, line_idx);
    let local_u16 = target_u16.saturating_sub(u16_starts[line_idx]);
    let line_u16 = line.encode_utf16().count();
    if local_u16 >= line_u16 {
        return SourcePos {
            line: line_idx,
            byte_col: line.len(),
        };
    }
    let mut cur_u16 = 0;
    let mut byte_col = 0;
    for (idx, g) in line.grapheme_indices(true) {
        if cur_u16 >= local_u16 {
            byte_col = idx;
            break;
        }
        cur_u16 += g.encode_utf16().count();
        byte_col = idx + g.len();
    }
    SourcePos {
        line: line_idx,
        byte_col,
    }
}
