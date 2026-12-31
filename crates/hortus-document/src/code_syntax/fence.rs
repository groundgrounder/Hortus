// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::extract_fence_language;

/// line ending style, and expanding both fences automatically when body lines collide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencedCodeModel {
    fence_char: char,
    opening_fence_len: usize,
    closing_fence_len: usize,
    has_closing_fence: bool,
    quote_prefix: String,
    opening_indent: String,
    body_indent: String,
    info_string: String,
    closing_indent: String,
    closing_trailing: String,
    line_ending: &'static str,
    trailing_newline: bool,
    had_zero_body_lines: bool,
    body: String,
}

/// Returns the byte length of all leading blockquote markers (`0..=3` spaces + `>` + optional space).
pub fn strip_blockquote_prefix_len(line: &str) -> usize {
    let mut off = 0usize;
    loop {
        let rest = &line[off..];
        let indent = rest.bytes().take_while(|&b| b == b' ').count();
        if indent > 3 {
            return off;
        }
        let after_indent = &rest[indent..];
        let Some(after_gt) = after_indent.strip_prefix('>') else {
            return off;
        };
        off += indent + 1 + usize::from(after_gt.starts_with(' '));
    }
}

/// Counts leading blockquote levels and returns `(depth, prefix_slice)`.
pub fn blockquote_depth_and_prefix(line: &str) -> (usize, &str) {
    let mut depth = 0usize;
    let mut off = 0usize;
    loop {
        let rest = &line[off..];
        let indent = rest.bytes().take_while(|&b| b == b' ').count();
        if indent > 3 {
            break;
        }
        let after_indent = &rest[indent..];
        let Some(after_gt) = after_indent.strip_prefix('>') else {
            break;
        };
        off += indent + 1 + usize::from(after_gt.starts_with(' '));
        depth += 1;
    }
    (depth, &line[..off])
}

/// Strips up to `max_depth` leading blockquote marker levels, returning `Some(stripped_byte_len)`
/// only when all `max_depth` levels were present.
pub fn strip_n_quote_levels(line: &str, max_depth: usize) -> Option<usize> {
    let mut off = 0usize;
    for _ in 0..max_depth {
        let rest = &line[off..];
        let indent = rest.bytes().take_while(|&b| b == b' ').count();
        if indent > 3 {
            return None;
        }
        let after_indent = &rest[indent..];
        let after_gt = after_indent.strip_prefix('>')?;
        off += indent + 1 + usize::from(after_gt.starts_with(' '));
    }
    Some(off)
}

impl FencedCodeModel {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_newline = raw.ends_with("\r\n") || raw.ends_with('\n');
        let trimmed_eof = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        let lines: Vec<&str> = trimmed_eof
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        if lines.is_empty() {
            return None;
        }

        let (quote_depth, quote_prefix_str) = blockquote_depth_and_prefix(lines[0]);
        let quote_prefix = quote_prefix_str.to_string();
        let open_line = &lines[0][quote_prefix.len()..];
        let indent_len = open_line.bytes().take_while(|&b| b == b' ').count();
        if indent_len > 3 {
            return None;
        }
        let rest = &open_line[indent_len..];
        let first_char = rest.chars().next()?;
        if first_char != '`' && first_char != '~' {
            return None;
        }
        let opening_fence_len = rest.chars().take_while(|&c| c == first_char).count();
        if opening_fence_len < 3 {
            return None;
        }
        let info_string = &rest[opening_fence_len..];
        if first_char == '`' && info_string.contains('`') {
            return None;
        }

        let last_unquoted = if quote_depth > 0 {
            strip_n_quote_levels(lines[lines.len() - 1], quote_depth)
                .map(|off| &lines[lines.len() - 1][off..])
        } else {
            Some(lines[lines.len() - 1])
        };

        let (has_closing_fence, closing_indent, closing_fence_len, closing_trailing, body_lines) =
            if lines.len() >= 2
                && let Some(cand) = last_unquoted
                && let Some((c_indent, c_len, c_trail)) =
                    parse_closing_fence_line(cand, first_char, opening_fence_len)
            {
                (true, c_indent, c_len, c_trail, &lines[1..lines.len() - 1])
            } else {
                (
                    false,
                    String::new(),
                    opening_fence_len,
                    String::new(),
                    &lines[1..],
                )
            };

        let unquoted_body: Vec<&str> = body_lines
            .iter()
            .map(|l| {
                if quote_depth == 0 {
                    *l
                } else if let Some(off) = strip_n_quote_levels(l, quote_depth) {
                    &l[off..]
                } else {
                    let off = strip_blockquote_prefix_len(l);
                    &l[off..]
                }
            })
            .collect();

        let opening_indent = open_line[..indent_len].to_string();
        let body_indent = if !opening_indent.is_empty()
            && unquoted_body
                .iter()
                .all(|l| l.is_empty() || l.starts_with(opening_indent.as_str()))
        {
            opening_indent.clone()
        } else {
            String::new()
        };

        let body = if body_indent.is_empty() {
            unquoted_body.join("\n")
        } else {
            unquoted_body
                .iter()
                .map(|l| l.strip_prefix(body_indent.as_str()).unwrap_or(l))
                .collect::<Vec<_>>()
                .join("\n")
        };

        Some(Self {
            fence_char: first_char,
            opening_fence_len,
            closing_fence_len,
            has_closing_fence,
            quote_prefix,
            opening_indent,
            body_indent,
            info_string: info_string.to_string(),
            closing_indent,
            closing_trailing,
            line_ending,
            trailing_newline,
            had_zero_body_lines: unquoted_body.is_empty(),
            body,
        })
    }

    pub fn fence_char(&self) -> char {
        self.fence_char
    }

    pub fn opening_fence_len(&self) -> usize {
        self.opening_fence_len
    }

    pub fn closing_fence_len(&self) -> usize {
        self.closing_fence_len
    }

    pub fn has_closing_fence(&self) -> bool {
        self.has_closing_fence
    }

    pub fn info_string(&self) -> &str {
        &self.info_string
    }

    pub fn body_indent(&self) -> &str {
        &self.body_indent
    }

    pub fn quote_prefix(&self) -> &str {
        &self.quote_prefix
    }

    pub fn had_zero_body_lines(&self) -> bool {
        self.had_zero_body_lines
    }

    pub fn language(&self) -> Option<String> {
        let fence: String = std::iter::repeat_n(self.fence_char, self.opening_fence_len).collect();
        let open_line = format!("{}{}{}", self.opening_indent, fence, self.info_string);
        extract_fence_language(&open_line)
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn set_body(&mut self, new_body: &str) -> bool {
        let normalized = normalize_body_line_endings(new_body);
        if normalized == self.body {
            return false;
        }
        self.had_zero_body_lines = normalized.is_empty();
        self.body = normalized;
        true
    }

    /// Returns the effective fence run length, expanding to `max_body_run + 1` on collision.
    pub fn effective_fence_len(&self) -> usize {
        let max_run = max_fence_run_in_body(&self.body, self.fence_char);
        if max_run >= self.opening_fence_len {
            max_run + 1
        } else {
            self.opening_fence_len
        }
    }

    pub fn serialize(&self) -> String {
        let eff_open = self.effective_fence_len();
        let eff_close = self.closing_fence_len.max(eff_open);
        let open_fence: String = std::iter::repeat_n(self.fence_char, eff_open).collect();
        let close_fence: String = std::iter::repeat_n(self.fence_char, eff_close).collect();

        let mut out = String::with_capacity(self.body.len() + 32);
        out.push_str(&self.quote_prefix);
        out.push_str(&self.opening_indent);
        out.push_str(&open_fence);
        out.push_str(&self.info_string);

        if !(self.body.is_empty() && self.had_zero_body_lines) {
            for line in self.body.split('\n') {
                out.push_str(self.line_ending);
                out.push_str(&self.quote_prefix);
                if !line.is_empty() && !self.body_indent.is_empty() {
                    out.push_str(&self.body_indent);
                }
                out.push_str(line);
            }
        }

        if self.has_closing_fence {
            out.push_str(self.line_ending);
            out.push_str(&self.quote_prefix);
            out.push_str(&self.closing_indent);
            out.push_str(&close_fence);
            out.push_str(&self.closing_trailing);
        }

        if self.trailing_newline {
            out.push_str(self.line_ending);
        }
        out
    }

    /// Maps a Unicode scalar offset in `body` to the corresponding offset in `serialize()`.
    pub fn body_char_offset_to_source_offset(&self, body_char_off: usize) -> usize {
        let eff_open = self.effective_fence_len();
        let line_ending_chars = self.line_ending.chars().count();
        let quote_chars = self.quote_prefix.chars().count();
        let mut src_off = quote_chars
            + self.opening_indent.chars().count()
            + eff_open
            + self.info_string.chars().count();
        if self.body.is_empty() && self.had_zero_body_lines {
            return src_off;
        }
        let body_indent_chars = self.body_indent.chars().count();
        let mut rem = body_char_off.min(self.body.chars().count());
        for line in self.body.split('\n') {
            src_off += line_ending_chars + quote_chars;
            let line_chars = line.chars().count();
            if !line.is_empty() {
                src_off += body_indent_chars;
            }
            if rem <= line_chars {
                return src_off + rem;
            }
            src_off += line_chars;
            rem = rem.saturating_sub(line_chars + 1);
        }
        src_off
    }
}

fn parse_closing_fence_line(
    line: &str,
    fence_char: char,
    min_len: usize,
) -> Option<(String, usize, String)> {
    let indent_len = line.bytes().take_while(|&b| b == b' ').count();
    if indent_len > 3 {
        return None;
    }
    let rest = &line[indent_len..];
    let run = rest.chars().take_while(|&c| c == fence_char).count();
    if run < min_len {
        return None;
    }
    let trailing = &rest[run..];
    if !trailing.bytes().all(|b| b == b' ' || b == b'\t') {
        return None;
    }
    Some((line[..indent_len].to_string(), run, trailing.to_string()))
}

fn normalize_body_line_endings(input: &str) -> String {
    if !input.contains('\r') {
        return input.to_string();
    }
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn max_fence_run_in_body(body: &str, fence_char: char) -> usize {
    let mut max_run = 0usize;
    for line in body.split('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let run = trimmed.chars().take_while(|&c| c == fence_char).count();
        if run > max_run {
            max_run = run;
        }
    }
    max_run
}
