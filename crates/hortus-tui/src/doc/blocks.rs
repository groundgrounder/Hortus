// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Single shared Markdown block scanner (frontmatter, Mermaid, display/inline math, fenced code).

use crate::doc::cache::{byte_to_line, compute_line_starts};
use hortus_diagram::mermaid_blocks;
use hortus_document::code_syntax::{
    blockquote_depth_and_prefix, extract_fence_language, strip_blockquote_prefix_len,
};
use hortus_document::math as doc_math;

#[cfg(test)]
thread_local! {
    static SCAN_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_scan_count() {
    SCAN_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn scan_count() -> usize {
    SCAN_COUNT.with(std::cell::Cell::get)
}

#[derive(Clone, Debug)]
pub struct DiagramBlockInfo {
    pub start_line: usize,
    pub end_line: usize,
    pub source: String,
    pub has_closing_fence: bool,
}

#[derive(Clone, Debug)]
pub struct MathBlockInfo {
    pub start_line: usize,
    pub end_line: usize,
    pub latex: String,
}

#[derive(Clone, Debug)]
pub struct InlineMathSpan {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub latex: String,
}

#[derive(Clone, Debug)]
pub struct CodeBlockInfo {
    pub start_line: usize,
    pub end_line: usize,
    pub lang: String,
    pub has_closing_fence: bool,
}

#[derive(Clone, Default)]
pub struct ScannedBlocks {
    pub frontmatter_end: Option<usize>,
    pub diagrams: Vec<DiagramBlockInfo>,
    pub display_math: Vec<MathBlockInfo>,
    pub inline_math: Vec<InlineMathSpan>,
    pub code_blocks: Vec<CodeBlockInfo>,
}

impl ScannedBlocks {
    pub fn scan(text: &str, lines: &[&str]) -> Self {
        let (line_starts, _, _) = compute_line_starts(text);
        Self::scan_with_starts(text, lines, &line_starts)
    }

    pub fn scan_with_starts(text: &str, lines: &[&str], line_starts: &[usize]) -> Self {
        #[cfg(test)]
        SCAN_COUNT.with(|c| c.set(c.get() + 1));
        let frontmatter_end = detect_frontmatter_end(lines);
        let diagrams = detect_diagrams(text, lines, line_starts);
        let (display_math, inline_math) = detect_math(text, line_starts);
        let code_blocks = detect_code_blocks(lines, frontmatter_end, &diagrams, &display_math);
        Self {
            frontmatter_end,
            diagrams,
            display_math,
            inline_math,
            code_blocks,
        }
    }

    pub fn table_excluded(&self, line_count: usize) -> Vec<bool> {
        let mut excluded = vec![false; line_count];
        let mark = |buf: &mut [bool], start: usize, end: usize| {
            if !buf.is_empty() && start < buf.len() {
                let last = end.min(buf.len() - 1);
                buf[start..=last].fill(true);
            }
        };
        if let Some(fm_end) = self.frontmatter_end {
            mark(&mut excluded, 0, fm_end);
        }
        for d in &self.diagrams {
            mark(&mut excluded, d.start_line, d.end_line);
        }
        for m in &self.display_math {
            mark(&mut excluded, m.start_line, m.end_line);
        }
        for c in &self.code_blocks {
            mark(&mut excluded, c.start_line, c.end_line);
        }
        excluded
    }
}

pub fn detect_frontmatter_end(lines: &[&str]) -> Option<usize> {
    if lines.first().map(|l| l.trim_end_matches('\r')) != Some("---") {
        return None;
    }
    lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| matches!(l.trim_end_matches('\r'), "---" | "..."))
        .map(|(idx, _)| idx)
}

fn strip_blockquote_prefix(line: &str) -> &str {
    &line[strip_blockquote_prefix_len(line)..]
}

fn parse_fence_opener_prefix(line: &str) -> Option<(usize, char, usize)> {
    let trimmed_cr = line.trim_end_matches('\r');
    let (depth, prefix) = blockquote_depth_and_prefix(trimmed_cr);
    let raw = &trimmed_cr[prefix.len()..];
    let indent = raw.bytes().take_while(|&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let trimmed = &raw[indent..];
    if let Some(rest) = trimmed.strip_prefix("```") {
        let width = 3 + rest.bytes().take_while(|&b| b == b'`').count();
        if rest[width - 3..].contains('`') {
            None
        } else {
            Some((depth, '`', width))
        }
    } else if let Some(rest) = trimmed.strip_prefix("~~~") {
        let width = 3 + rest.bytes().take_while(|&b| b == b'~').count();
        Some((depth, '~', width))
    } else {
        None
    }
}

fn is_closing_fence_line(open_depth: usize, sym: char, width: usize, candidate: &str) -> bool {
    let trimmed_cr = candidate.trim_end_matches('\r');
    let (cand_depth, prefix) = blockquote_depth_and_prefix(trimmed_cr);
    if cand_depth != open_depth {
        return false;
    }
    let c_raw = &trimmed_cr[prefix.len()..];
    let ci = c_raw.bytes().take_while(|&b| b == b' ').count();
    if ci > 3 {
        return false;
    }
    let ct = &c_raw[ci..];
    let count = ct.bytes().take_while(|&b| b == sym as u8).count();
    count >= width && ct[count..].trim().is_empty()
}

fn detect_diagrams(text: &str, lines: &[&str], line_starts: &[usize]) -> Vec<DiagramBlockInfo> {
    mermaid_blocks(text)
        .into_iter()
        .map(|block| {
            let start_line = byte_to_line(line_starts, block.fence_range.start);
            let end_line = byte_to_line(line_starts, block.fence_range.end.saturating_sub(1));
            let has_closing_fence = end_line > start_line
                && lines
                    .get(start_line)
                    .and_then(|l| parse_fence_opener_prefix(l))
                    .zip(lines.get(end_line))
                    .is_some_and(|((open_depth, sym, width), end_l)| {
                        is_closing_fence_line(open_depth, sym, width, end_l)
                    });
            DiagramBlockInfo {
                start_line,
                end_line,
                source: block.source.into_owned(),
                has_closing_fence,
            }
        })
        .collect()
}

fn detect_math(text: &str, line_starts: &[usize]) -> (Vec<MathBlockInfo>, Vec<InlineMathSpan>) {
    let mut display = Vec::new();
    let mut inline = Vec::new();
    for f in doc_math::scan(text) {
        let start_line = byte_to_line(line_starts, f.source.start);
        let end_line = byte_to_line(line_starts, f.source.end.saturating_sub(1));
        if f.block {
            let standalone = if start_line != end_line {
                true
            } else {
                let line_base = line_starts[start_line];
                let line_end = line_starts
                    .get(start_line + 1)
                    .map_or(text.len(), |n| n.saturating_sub(1));
                let line_text = text[line_base..line_end].trim_end_matches('\r');
                let local_start = f
                    .source
                    .start
                    .saturating_sub(line_base)
                    .min(line_text.len());
                let local_end = f.source.end.saturating_sub(line_base).min(line_text.len());
                let before = strip_blockquote_prefix(&line_text[..local_start]);
                let after = &line_text[local_end..];
                before.trim().is_empty() && after.trim().is_empty()
            };
            if standalone {
                display.push(MathBlockInfo {
                    start_line,
                    end_line,
                    latex: f.latex,
                });
            } else {
                let line_base = line_starts[start_line];
                let local_start = f.source.start.saturating_sub(line_base);
                let local_end = f.source.end.saturating_sub(line_base);
                if local_end > local_start {
                    inline.push(InlineMathSpan {
                        line: start_line,
                        start: local_start,
                        end: local_end,
                        latex: f.latex,
                    });
                }
            }
        } else if start_line == end_line {
            let line_base = line_starts[start_line];
            let local_start = f.source.start.saturating_sub(line_base);
            let local_end = f.source.end.saturating_sub(line_base);
            if local_end > local_start {
                inline.push(InlineMathSpan {
                    line: start_line,
                    start: local_start,
                    end: local_end,
                    latex: f.latex,
                });
            }
        }
    }
    (display, inline)
}

fn detect_code_blocks(
    lines: &[&str],
    frontmatter_end: Option<usize>,
    diagrams: &[DiagramBlockInfo],
    display_math: &[MathBlockInfo],
) -> Vec<CodeBlockInfo> {
    let mut result = Vec::new();
    let mut i = frontmatter_end.map_or(0, |e| e + 1);
    while i < lines.len() {
        if diagrams
            .iter()
            .any(|d| i >= d.start_line && i <= d.end_line)
            || display_math
                .iter()
                .any(|m| i >= m.start_line && i <= m.end_line)
        {
            i += 1;
            continue;
        }
        let line_raw = strip_blockquote_prefix(lines[i].trim_end_matches('\r'));
        let indent = line_raw.bytes().take_while(|&b| b == b' ').count();
        let fence_info = parse_fence_opener_prefix(lines[i]).map(|(open_depth, sym, width)| {
            let trimmed = &line_raw[indent..];
            (
                open_depth,
                sym,
                width,
                extract_fence_language(trimmed).unwrap_or_default(),
            )
        });
        if let Some((open_depth, sym, width, lang)) = fence_info
            && !lang.eq_ignore_ascii_case("mermaid")
        {
            let mut end = lines.len().saturating_sub(1);
            let mut has_closing_fence = false;
            for (j, cand) in lines.iter().enumerate().skip(i + 1) {
                let (cand_depth, _) = blockquote_depth_and_prefix(cand.trim_end_matches('\r'));
                if open_depth > 0 && cand_depth < open_depth {
                    end = j.saturating_sub(1);
                    break;
                }
                if is_closing_fence_line(open_depth, sym, width, cand) {
                    end = j;
                    has_closing_fence = true;
                    break;
                }
            }
            result.push(CodeBlockInfo {
                start_line: i,
                end_line: end,
                lang,
                has_closing_fence,
            });
            i = end + 1;
            continue;
        }
        i += 1;
    }
    result
}
