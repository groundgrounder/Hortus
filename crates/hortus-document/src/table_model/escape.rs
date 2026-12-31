// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! GFM table cell escaping, bijective display-text encoding, unescaping, and byte mapping.

fn escape_cell_pipes(raw: &str, idempotent: bool, double_trailing: bool) -> String {
    let normalized = raw.replace("\r\n", "\n").replace(['\n', '\r'], "<br>");
    let trimmed = normalized.trim_matches([' ', '\t']);
    let mut out = String::with_capacity(trimmed.len() + 4);
    let mut backslashes = 0usize;
    for ch in trimmed.chars() {
        if ch == '|' {
            if idempotent {
                if backslashes.is_multiple_of(2) {
                    out.push('\\');
                }
            } else {
                // Display mode: `k` literal backslashes before `|` encode to `2*k + 1` backslashes + `|`.
                for _ in 0..(backslashes + 1) {
                    out.push('\\');
                }
            }
            out.push('|');
            backslashes = 0;
        } else if ch == '\\' {
            out.push('\\');
            backslashes += 1;
        } else {
            out.push(ch);
            backslashes = 0;
        }
    }
    if double_trailing && !backslashes.is_multiple_of(2) {
        out.push('\\');
    }
    out
}

/// Normalizes raw stored GFM cell input idempotently:
/// - converts `\r\n`, `\n`, `\r` into `<br>`;
/// - trims leading/trailing horizontal spaces and tabs;
/// - escapes unescaped `|` as `\|` without doubling already-escaped `\|` or ordinary `\`;
/// - ensures an odd trailing backslash run becomes even for unpadded GFM contexts.
pub fn escape_cell_for_gfm(raw: &str) -> String {
    escape_cell_pipes(raw, true, true)
}

/// Idempotent variant used by `TableEditorModel::set_cell` and `TableEditorModel::serialize()`,
/// which always emit `" |"` after every cell so an odd trailing backslash is never adjacent to
/// a pipe delimiter.
pub fn escape_cell_for_padded_gfm(raw: &str) -> String {
    escape_cell_pipes(raw, true, false)
}

/// Bijectively encodes unescaped display/editable cell text into GFM cell source:
/// - converts `\r\n`, `\n`, `\r` into `<br>`;
/// - trims leading/trailing horizontal spaces and tabs;
/// - encodes `k` backslashes before `|` as `2*k + 1` backslashes followed by `|` so
///   `$\|x\|$` -> `$\\\|x\\\|$`, `a | b` -> `a \| b`, and `a \| b` -> `a \\\| b`;
/// - leaves trailing backslashes (`a \\`, `path\`) untouched because `serialize()` pads `" |"`.
pub fn escape_display_cell_for_gfm(display: &str) -> String {
    escape_cell_pipes(display, false, false)
}

/// Computes byte ranges of CommonMark inline backtick code spans (skipping backslash-escaped openers).
fn inline_code_span_ranges(s: &str) -> Vec<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0usize;
    let mut backslashes = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            backslashes += 1;
            i += 1;
            continue;
        }
        if bytes[i] == b'`' && backslashes.is_multiple_of(2) {
            let open_start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let tick_len = i - open_start;
            let mut j = i;
            let mut matched_end = None;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    let close_start = j;
                    while j < bytes.len() && bytes[j] == b'`' {
                        j += 1;
                    }
                    if j - close_start == tick_len {
                        matched_end = Some(j);
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            backslashes = 0;
            if let Some(end) = matched_end {
                ranges.push((open_start, end));
                i = end;
            }
            continue;
        }
        backslashes = 0;
        i += 1;
    }
    ranges
}

/// Walks `raw` as contiguous `(raw_start, raw_end, display_replacement)` chunks shared by
/// `unescape_cell_for_display`, `display_byte_to_source_byte`, and `source_byte_to_display_byte`.
///
/// Only unescapes odd backslash runs before `|` (reducing `2*k + 1` backslashes to `k`),
/// preserves trailing backslashes verbatim (since `serialize()` always pads `" |"`),
/// and converts `<br>` / `<br/>` / `<br />` outside inline backtick code spans to `\n`.
fn walk_cell_display_chunks<'a>(raw: &'a str, mut emit: impl FnMut(usize, usize, &'a str)) {
    let bytes = raw.as_bytes();
    let code_spans = inline_code_span_ranges(raw);
    let mut span_idx = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        while span_idx < code_spans.len() && code_spans[span_idx].1 <= i {
            span_idx += 1;
        }
        let in_code_span = span_idx < code_spans.len()
            && i >= code_spans[span_idx].0
            && i < code_spans[span_idx].1;
        if bytes[i] == b'\\' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'\\').count();
            let before_pipe = i + run < bytes.len() && bytes[i + run] == b'|';
            if before_pipe && !run.is_multiple_of(2) {
                let keep = run / 2;
                if keep > 0 {
                    emit(i, i + keep, &raw[i..i + keep]);
                }
                emit(i + keep, i + run, "");
            } else {
                emit(i, i + run, &raw[i..i + run]);
            }
            i += run;
            continue;
        }
        if !in_code_span
            && bytes[i] == b'<'
            && let Some(tag_len) = br_tag_len(&raw[i..])
        {
            emit(i, i + tag_len, "\n");
            i += tag_len;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        emit(i, i + ch.len_utf8(), &raw[i..i + ch.len_utf8()]);
        i += ch.len_utf8();
    }
}

/// Converts stored GFM cell source back into readable text for display and editing:
/// - reduces odd backslash runs before `|` (`2*k + 1` -> `k`) so `\|` -> `|` and `\\\|` -> `\|`;
/// - leaves ordinary LaTeX backslashes (`\alpha`), matrix line breaks (`\\`), and trailing
///   backslashes (`a \\`, `path\`) intact;
/// - converts `<br>`, `<br/>`, `<br />` (ASCII case-insensitive) outside code spans to `\n`.
pub fn unescape_cell_for_display(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    walk_cell_display_chunks(raw, |_, _, rep| out.push_str(rep));
    out
}

/// Maps a UTF-8 byte offset within `unescape_cell_for_display(raw)` back to the
/// corresponding UTF-8 byte offset in `raw`.
pub fn display_byte_to_source_byte(raw: &str, display_byte: usize) -> usize {
    let mut disp_i = 0usize;
    let mut result = None;
    walk_cell_display_chunks(raw, |rs, re, rep| {
        if result.is_some() {
            return;
        }
        if disp_i >= display_byte {
            result = Some(rs);
            return;
        }
        if rep.is_empty() {
            return;
        }
        if disp_i + rep.len() > display_byte {
            result = Some(if re - rs == rep.len() {
                rs + (display_byte - disp_i)
            } else {
                rs
            });
            return;
        }
        disp_i += rep.len();
    });
    result.unwrap_or(raw.len())
}

/// Maps a UTF-8 byte offset within `raw` to the corresponding UTF-8 byte offset
/// in `unescape_cell_for_display(raw)`.
pub fn source_byte_to_display_byte(raw: &str, source_byte: usize) -> usize {
    let target = source_byte.min(raw.len());
    let mut disp_i = 0usize;
    let mut result = None;
    walk_cell_display_chunks(raw, |rs, re, rep| {
        if result.is_some() {
            return;
        }
        if target <= rs {
            result = Some(disp_i);
            return;
        }
        if target < re {
            result = Some(if re - rs == rep.len() {
                disp_i + (target - rs)
            } else {
                disp_i
            });
            return;
        }
        disp_i += rep.len();
    });
    result.unwrap_or(disp_i)
}

fn br_tag_len(slice: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    if bytes.len() < 4 || bytes[0] != b'<' {
        return None;
    }
    if !bytes[1].eq_ignore_ascii_case(&b'b') || !bytes[2].eq_ignore_ascii_case(&b'r') {
        return None;
    }
    let mut i = 3usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'/' {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'>' {
        Some(i + 1)
    } else {
        None
    }
}
