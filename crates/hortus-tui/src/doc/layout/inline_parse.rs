// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! CommonMark inline concealment and style analysis via `pulldown-cmark`.

use crate::doc::blocks::InlineMathSpan;
use crate::doc::layout::SpanStyle;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

pub(super) struct InlineAnalysis {
    pub(super) concealed: Vec<bool>,
    pub(super) styles: Vec<SpanStyle>,
    /// `(byte_start, byte_end, orig_idx)` into the caller's `inline_math` slice.
    pub(super) accepted_math: Vec<(usize, usize, usize)>,
}

pub(super) fn analyze_inline(
    line_text: &str,
    inline_math: &[&InlineMathSpan],
    reveal: bool,
) -> InlineAnalysis {
    let len = line_text.len();
    let bytes = line_text.as_bytes();
    let mut concealed = vec![false; len];
    let mut styles = vec![SpanStyle::default(); len];
    let mut protected = vec![false; len];
    let mut accepted_math = Vec::new();

    let quote_len = hortus_document::code_syntax::strip_blockquote_prefix_len(line_text).min(len);
    let after_quote = &line_text[quote_len..];
    let body_start = if let Some((level, prefix_len)) = heading_prefix(after_quote) {
        let p = (quote_len + prefix_len).min(len);
        for st in &mut styles[quote_len..] {
            st.heading = level;
            st.bold = level <= 2;
        }
        for st in &mut styles[quote_len..p] {
            st.marker = true;
        }
        if !reveal {
            concealed[quote_len..p].fill(true);
        }
        p
    } else if let Some(prefix_len) = list_item_prefix_len(after_quote) {
        (quote_len + prefix_len).min(len)
    } else {
        quote_len
    };

    let body = &line_text[body_start..];
    let cm_opts = Options::ENABLE_STRIKETHROUGH;

    // Pass 1: code spans from `pulldown-cmark` (supports multi-backtick spans).
    for (ev, range) in Parser::new_ext(body, cm_opts).into_offset_iter() {
        if let Event::Code(_) = ev {
            let s = (body_start + range.start).min(len);
            let e = (body_start + range.end).min(len);
            if s >= e {
                continue;
            }
            for st in &mut styles[s..e] {
                st.inline_code = true;
            }
            let slice = &bytes[s..e];
            let open_bt = slice.iter().take_while(|&&b| b == b'`').count();
            let close_bt = slice.iter().rev().take_while(|&&b| b == b'`').count();
            if open_bt > 0 && close_bt == open_bt && open_bt + close_bt <= e - s {
                for st in &mut styles[s..s + open_bt] {
                    st.marker = true;
                }
                for st in &mut styles[e - close_bt..e] {
                    st.marker = true;
                }
                if !reveal {
                    concealed[s..s + open_bt].fill(true);
                    concealed[e - close_bt..e].fill(true);
                }
            }
            protected[s..e].fill(true);
        }
    }

    // Pass 2: accepted inline math spans (including single-line prose `$$...$$`).
    for (idx, m) in inline_math.iter().enumerate() {
        let s = m.start.min(len);
        let e = m.end.min(len);
        if s >= e || s < body_start || protected[s..e].iter().any(|&p| p) {
            continue;
        }
        protected[s..e].fill(true);
        for st in &mut styles[s..e] {
            st.inline_math = true;
        }
        if reveal {
            let open_d = bytes[s..e]
                .iter()
                .take_while(|&&b| b == b'$')
                .count()
                .min(2);
            let close_d = bytes[s..e]
                .iter()
                .rev()
                .take_while(|&&b| b == b'$')
                .count()
                .min(2);
            for st in &mut styles[s..s + open_d] {
                st.marker = true;
            }
            for st in &mut styles[e.saturating_sub(close_d)..e] {
                st.marker = true;
            }
        }
        accepted_math.push((s, e, idx));
    }

    // Pass 3: protect Obsidian `[[target|alias]]` and `![[target|size]]` so `_`/`*` inside
    // filenames never trigger CommonMark emphasis.
    let wiki_pairs = find_wikilinks(line_text, body_start, &protected);
    for (s, e, is_embed) in &wiki_pairs {
        let (s, e) = (*s, *e);
        if *is_embed && s > body_start && bytes[s - 1] == b'!' {
            styles[s - 1].marker = true;
            styles[s - 1].wiki_link = true;
            if !reveal {
                concealed[s - 1] = true;
            }
            protected[s - 1] = true;
        }
        for st in &mut styles[s..e] {
            st.wiki_link = true;
        }
        for st in &mut styles[s..s + 2] {
            st.marker = true;
        }
        for st in &mut styles[e - 2..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + 2].fill(true);
            concealed[e - 2..e].fill(true);
            if let Some(pipe_rel) = line_text[s + 2..e - 2].find('|') {
                let pipe = s + 2 + pipe_rel;
                let alias = &line_text[pipe + 1..e - 2];
                if *is_embed && is_image_size_spec(alias) {
                    // `![[Image.png|300]]` conceals `|300` and keeps `Image.png`.
                    concealed[pipe..e - 2].fill(true);
                } else if alias.trim().is_empty() {
                    // `[[Target|]]` conceals only `|` and falls back to displaying `Target`.
                    concealed[pipe] = true;
                } else {
                    concealed[s + 2..pipe + 1].fill(true);
                }
            }
        } else if let Some(pipe_rel) = line_text[s + 2..e - 2].find('|') {
            styles[s + 2 + pipe_rel].marker = true;
        }
        protected[s..e].fill(true);
    }

    // Build masked scratch copy of `body` with identical byte length for `pulldown-cmark`.
    let mut scratch = body.to_owned().into_bytes();
    for &(s, e, _) in &accepted_math {
        scratch[s - body_start..e - body_start].fill(b'x');
    }
    for &(s, e, is_embed) in &wiki_pairs {
        if is_embed && s > body_start && bytes[s - 1] == b'!' {
            scratch[s - 1 - body_start] = b'x';
        }
        scratch[s - body_start..e - body_start].fill(b'x');
    }
    let scratch_str = String::from_utf8(scratch).unwrap_or_else(|_| body.to_owned());

    // Pass 4: CommonMark links, emphasis, strong, and strikethrough via `pulldown-cmark`.
    let mut link_spans = Vec::new();
    let mut inline_events = Vec::new();
    for (ev, range) in Parser::new_ext(&scratch_str, cm_opts).into_offset_iter() {
        let s = (body_start + range.start).min(len);
        let e = (body_start + range.end).min(len);
        if s >= e {
            continue;
        }
        match ev {
            Event::Start(Tag::Link { link_type, .. }) => {
                if !matches!(link_type, LinkType::Autolink | LinkType::Email) {
                    link_spans.push((s, e));
                }
            }
            Event::Start(Tag::Emphasis) => inline_events.push((s, e, 1u8)),
            Event::Start(Tag::Strong) => inline_events.push((s, e, 2u8)),
            Event::Start(Tag::Strikethrough) => inline_events.push((s, e, 3u8)),
            _ => {}
        }
    }

    // Apply links first and protect `](url)` so underscores/stars in URLs are never styled.
    for (s, e) in link_spans {
        if bytes.get(s) != Some(&b'[') || protected[s] {
            continue;
        }
        let Some(close_bracket) = find_matching_link_bracket(line_text, s, e, &protected) else {
            continue;
        };
        if bytes.get(close_bracket + 1) != Some(&b'(')
            || bytes.get(e - 1) != Some(&b')')
            || protected[close_bracket..e].iter().any(|&p| p)
        {
            continue;
        }
        for st in &mut styles[s..close_bracket] {
            st.wiki_link = true;
        }
        styles[s].marker = true;
        for st in &mut styles[close_bracket..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s] = true;
            concealed[close_bracket..e].fill(true);
        }
        protected[s] = true;
        protected[close_bracket..e].fill(true);
    }

    // Track consumed marker bytes so nested `***bold italic***` cleanly allocates delimiters.
    let mut used_marker = vec![false; len];
    for (s, e, kind) in inline_events {
        if s >= e || protected[s] || protected[e - 1] {
            continue;
        }
        let delim_char = match kind {
            1 | 2 => {
                let first = line_text[s..e]
                    .bytes()
                    .enumerate()
                    .find(|&(off, b)| !used_marker[s + off] && matches!(b, b'*' | b'_'))
                    .map(|(_, b)| b);
                first.unwrap_or(b'*')
            }
            _ => b'~',
        };
        let need = match kind {
            1 => 1usize,
            2 => 2usize,
            _ => {
                if s + 1 < e
                    && bytes[s] == b'~'
                    && bytes[s + 1] == b'~'
                    && bytes[e - 1] == b'~'
                    && bytes[e - 2] == b'~'
                {
                    2
                } else {
                    1
                }
            }
        };
        let open_pos: Vec<usize> = (s..e)
            .filter(|&i| !used_marker[i] && !protected[i] && bytes[i] == delim_char)
            .take(need)
            .collect();
        let close_pos: Vec<usize> = (s..e)
            .rev()
            .filter(|&i| {
                !used_marker[i] && !protected[i] && bytes[i] == delim_char && !open_pos.contains(&i)
            })
            .take(need)
            .collect();
        if open_pos.len() != need || close_pos.len() != need {
            continue;
        }
        for i in s..e {
            if (protected[i] && !styles[i].inline_code && !styles[i].wiki_link) || styles[i].marker
            {
                continue;
            }
            match kind {
                1 => styles[i].italic = true,
                2 => styles[i].bold = true,
                _ => styles[i].strike = true,
            }
        }
        for i in open_pos.into_iter().chain(close_pos) {
            used_marker[i] = true;
            styles[i].marker = true;
            if !reveal {
                concealed[i] = true;
            }
        }
    }

    // Pass 5: backslash escapes of ASCII punctuation outside code, math, wikilinks, and URLs.
    let mut i = body_start;
    while i + 1 < len {
        if !protected[i]
            && !used_marker[i]
            && bytes[i] == b'\\'
            && bytes[i + 1].is_ascii_punctuation()
        {
            styles[i].marker = true;
            if !reveal {
                concealed[i] = true;
            }
            protected[i] = true;
            protected[i + 1] = true;
            i += 2;
            continue;
        }
        i += 1;
    }

    // Pass 6: Obsidian `==highlight==` outside protected spans.
    for (s, e) in find_delimited_pairs(line_text, body_start, "==", "==", &protected) {
        if used_marker[s] || used_marker[e - 1] {
            continue;
        }
        for st in &mut styles[s..e] {
            st.highlight = true;
        }
        for st in &mut styles[s..s + 2] {
            st.marker = true;
        }
        for st in &mut styles[e - 2..e] {
            st.marker = true;
        }
        if !reveal {
            concealed[s..s + 2].fill(true);
            concealed[e - 2..e].fill(true);
        }
    }

    InlineAnalysis {
        concealed,
        styles,
        accepted_math,
    }
}

/// CommonMark ATX heading prefix allowing `0..=3` leading ASCII spaces and consuming
/// all horizontal whitespace (`' '` / `'\t'`) after `#` so `pulldown-cmark` never turns
/// `#     Title` into an indented code block.
pub(super) fn heading_prefix(line: &str) -> Option<(u8, usize)> {
    let bytes = line.as_bytes();
    let indent = bytes.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let hashes = bytes[indent..].iter().take_while(|&&b| b == b'#').count();
    let after = indent + hashes;
    if !(1..=6).contains(&hashes) || !matches!(bytes.get(after), Some(b' ' | b'\t')) {
        return None;
    }
    let mut end = after + 1;
    while matches!(bytes.get(end), Some(b' ' | b'\t')) {
        end += 1;
    }
    Some((hashes as u8, end))
}

/// Returns byte length of an indented unordered/ordered/task list item prefix so nested
/// `4+`-space or `\t`-indented items are parsed as inline Markdown rather than code blocks.
fn list_item_prefix_len(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = bytes
        .iter()
        .take_while(|&&b| matches!(b, b' ' | b'\t'))
        .count();
    if i >= bytes.len() {
        return None;
    }
    let marker_end = if matches!(bytes[i], b'-' | b'+' | b'*') {
        i + 1
    } else {
        let digits_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() && i - digits_start < 9 {
            i += 1;
        }
        if i == digits_start || i >= bytes.len() || !matches!(bytes[i], b'.' | b')') {
            return None;
        }
        i + 1
    };
    if !matches!(bytes.get(marker_end), Some(b' ' | b'\t')) {
        return None;
    }
    let mut end = marker_end + 1;
    while matches!(bytes.get(end), Some(b' ' | b'\t')) {
        end += 1;
    }
    // Optional GFM task checkbox (`[ ] `, `[x] `, `[X] `).
    if end + 4 <= bytes.len()
        && bytes[end] == b'['
        && matches!(bytes[end + 1], b' ' | b'x' | b'X')
        && bytes[end + 2] == b']'
        && matches!(bytes[end + 3], b' ' | b'\t')
    {
        end += 4;
        while matches!(bytes.get(end), Some(b' ' | b'\t')) {
            end += 1;
        }
    }
    Some(end)
}

fn find_matching_link_bracket(
    line: &str,
    open: usize,
    limit: usize,
    protected: &[bool],
) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < limit.min(bytes.len()) {
        if i != open && protected[i] {
            i += 1;
            continue;
        }
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        match bytes[i] {
            b'[' => depth += 1,
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_wikilinks(
    line: &str,
    start_offset: usize,
    protected: &[bool],
) -> Vec<(usize, usize, bool)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = start_offset;
    while i + 4 <= bytes.len() {
        if !protected[i]
            && line[i..].starts_with("[[")
            && (i == 0 || bytes[i - 1] != b'\\')
            && let Some(rel) = line[i + 2..].find("]]")
        {
            let end = i + 2 + rel + 2;
            if end > i + 4 && !protected[i..end].iter().any(|&p| p) {
                let is_embed = i > start_offset && bytes[i - 1] == b'!' && !protected[i - 1];
                out.push((i, end, is_embed));
                i = end;
                continue;
            }
        }
        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

fn is_image_size_spec(spec: &str) -> bool {
    let s = spec.trim();
    if s.is_empty() {
        return false;
    }
    if let Some((w, h)) = s.split_once('x').or_else(|| s.split_once('X')) {
        !w.is_empty()
            && !h.is_empty()
            && w.bytes().all(|b| b.is_ascii_digit())
            && h.bytes().all(|b| b.is_ascii_digit())
    } else {
        s.bytes().all(|b| b.is_ascii_digit())
    }
}

fn find_delimited_pairs(
    line: &str,
    start_offset: usize,
    open: &str,
    close: &str,
    protected: &[bool],
) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut i = start_offset;
    while i + open.len() <= line.len() {
        if !protected[i]
            && line[i..].starts_with(open)
            && let Some(rel) = line[i + open.len()..].find(close)
        {
            let inner_start = i + open.len();
            let inner_end = inner_start + rel;
            let end = inner_end + close.len();
            if inner_end > inner_start && !protected[i..end].iter().any(|&p| p) {
                pairs.push((i, end));
                i = end;
                continue;
            }
        }
        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }
    pairs
}
