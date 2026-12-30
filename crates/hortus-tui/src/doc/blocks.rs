// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Single shared Markdown block scanner (frontmatter, Mermaid, display/inline math, fenced code).

use hortus_diagram::mermaid_blocks;
use hortus_document::code_syntax::extract_fence_language;
use hortus_document::math as doc_math;

#[derive(Clone, Debug)]
pub struct DiagramBlockInfo {
    pub block_index: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub source: String,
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

pub struct ScannedBlocks {
    pub frontmatter_end: Option<usize>,
    pub diagrams: Vec<DiagramBlockInfo>,
    pub display_math: Vec<MathBlockInfo>,
    pub inline_math: Vec<InlineMathSpan>,
    pub code_blocks: Vec<CodeBlockInfo>,
}

impl ScannedBlocks {
    pub fn scan(text: &str, lines: &[&str]) -> Self {
        let line_starts = compute_line_byte_starts(text);
        let frontmatter_end = detect_frontmatter_end(lines);
        let diagrams = detect_diagrams(text, &line_starts);
        let (display_math, inline_math) = detect_math(text, &line_starts);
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

pub fn find_fenced_code_block_at_line(
    text: &str,
    lines: &[&str],
    target_line: usize,
) -> Option<(usize, usize)> {
    let blocks = ScannedBlocks::scan(text, lines);
    blocks
        .code_blocks
        .into_iter()
        .find(|c| target_line >= c.start_line && target_line <= c.end_line)
        .map(|c| (c.start_line, c.end_line))
}

fn compute_line_byte_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn byte_to_line(line_starts: &[usize], byte: usize) -> usize {
    match line_starts.binary_search(&byte) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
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

fn detect_diagrams(text: &str, line_starts: &[usize]) -> Vec<DiagramBlockInfo> {
    mermaid_blocks(text)
        .into_iter()
        .enumerate()
        .map(|(idx, block)| DiagramBlockInfo {
            block_index: idx,
            start_line: byte_to_line(line_starts, block.fence_range.start),
            end_line: byte_to_line(line_starts, block.fence_range.end.saturating_sub(1)),
            source: block.source.into_owned(),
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
            display.push(MathBlockInfo {
                start_line,
                end_line,
                latex: f.latex,
            });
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
        let line_raw = lines[i].trim_end_matches('\r');
        let indent = line_raw.bytes().take_while(|&b| b == b' ').count();
        let fence_info = if indent <= 3 {
            let trimmed = &line_raw[indent..];
            if let Some(rest) = trimmed.strip_prefix("```") {
                let backticks = 3 + rest.bytes().take_while(|&b| b == b'`').count();
                if rest[backticks - 3..].contains('`') {
                    None
                } else {
                    Some((
                        '`',
                        backticks,
                        extract_fence_language(trimmed).unwrap_or_default(),
                    ))
                }
            } else if let Some(rest) = trimmed.strip_prefix("~~~") {
                let tildes = 3 + rest.bytes().take_while(|&b| b == b'~').count();
                Some((
                    '~',
                    tildes,
                    extract_fence_language(trimmed).unwrap_or_default(),
                ))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((sym, width, lang)) = fence_info
            && !lang.eq_ignore_ascii_case("mermaid")
        {
            let mut end = lines.len().saturating_sub(1);
            let mut has_closing_fence = false;
            for (j, cand) in lines.iter().enumerate().skip(i + 1) {
                let c_raw = cand.trim_end_matches('\r');
                let ci = c_raw.bytes().take_while(|&b| b == b' ').count();
                if ci <= 3 {
                    let ct = &c_raw[ci..];
                    let count = ct.bytes().take_while(|&b| b == sym as u8).count();
                    if count >= width && ct[count..].trim().is_empty() {
                        end = j;
                        has_closing_fence = true;
                        break;
                    }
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
