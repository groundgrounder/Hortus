//! Pure-text Markdown link extraction and source-line anchor parsing.
//!
//! Keeps `hortus-links` strictly free of filesystem I/O: this module extracts
//! link targets from Markdown source using `pulldown-cmark` and parses URI
//! schemes, `file://` URLs, percent-encoding, heading fragments, and line/col
//! anchors (`#L42`, `#L42-L60`, `#L42-60`, `:42`, `:42:10`, `:42-60`).

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag as MarkdownTag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownLinkKind {
    Inline,
    Reference,
    Autolink,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownLinkHit {
    pub destination: String,
    pub title: Option<String>,
    pub kind: MarkdownLinkKind,
    /// UTF-8 byte range of the link syntax in `text`.
    pub start: usize,
    pub end: usize,
    /// UTF-16 code unit range of the link syntax in `text`.
    pub start_utf16: usize,
    pub end_utf16: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceLinkKind {
    /// Allowed external URI (`http://`, `https://`, `mailto:`).
    ExternalUrl,
    /// Blocked dangerous or unsupported URI scheme (`javascript:`, `data:`, etc.).
    UnsafeScheme,
    /// Same-document anchor (`#L42`, `#L42-L60`, `#Heading`).
    SameDocument,
    /// Local path (relative, `../`, `~/...`, absolute, or decoded `file://` path).
    LocalPath,
    /// Empty or malformed target.
    Invalid,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceAnchor {
    pub heading: Option<String>,
    /// 1-based inclusive start line.
    pub start_line: Option<u32>,
    /// 1-based inclusive end line (`>= start_line` when both present).
    pub end_line: Option<u32>,
    /// 1-based optional column.
    pub column: Option<u32>,
}

impl SourceAnchor {
    pub fn is_empty(&self) -> bool {
        self.heading.is_none()
            && self.start_line.is_none()
            && self.end_line.is_none()
            && self.column.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSourceLink {
    pub kind: SourceLinkKind,
    /// Normalized destination:
    /// - `ExternalUrl`: trimmed URL string
    /// - `UnsafeScheme`: lowercased scheme name
    /// - `SameDocument`: empty string
    /// - `LocalPath`: decoded path without `#...` or `:line` suffix
    /// - `Invalid`: empty string
    pub target: String,
    pub anchor: SourceAnchor,
    pub is_file_url: bool,
}

/// Extracts the standard Markdown link containing `utf16_offset` in `text`.
///
/// Supports inline links `[label](dest "title")`, angle-bracket destinations
/// with spaces `[label](<path with spaces.rs#L42>)`, reference links
/// `[label][ref]`, and autolinks `<https://...>` / `<file:///...>`.
/// Code blocks, inline code, and YAML frontmatter are automatically ignored.
pub fn extract_markdown_link_at_utf16(text: &str, utf16_offset: usize) -> Option<MarkdownLinkHit> {
    let target_byte = utf16_to_byte_offset(text, utf16_offset)?;
    let frontmatter = crate::frontmatter::parse(text);
    let body_start = frontmatter
        .as_ref()
        .map_or(0, |front| front.end)
        .min(text.len());
    if target_byte < body_start {
        return None;
    }

    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_FOOTNOTES;

    let body = &text[body_start..];
    let mut best: Option<(usize, usize, String, Option<String>, MarkdownLinkKind)> = None;

    for (event, rel_range) in Parser::new_ext(body, options).into_offset_iter() {
        let Event::Start(MarkdownTag::Link {
            link_type,
            dest_url,
            title,
            ..
        }) = event
        else {
            continue;
        };
        let start = body_start + rel_range.start;
        let end = body_start + rel_range.end;
        if target_byte < start || target_byte >= end {
            continue;
        }
        let kind = match link_type {
            LinkType::Inline => MarkdownLinkKind::Inline,
            LinkType::Reference
            | LinkType::ReferenceUnknown
            | LinkType::Collapsed
            | LinkType::CollapsedUnknown
            | LinkType::Shortcut
            | LinkType::ShortcutUnknown => MarkdownLinkKind::Reference,
            LinkType::Autolink | LinkType::Email => MarkdownLinkKind::Autolink,
            LinkType::WikiLink { .. } => continue,
        };
        let mut destination = dest_url.into_string();
        if matches!(link_type, LinkType::Email)
            && !destination
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mailto:"))
        {
            destination = format!("mailto:{destination}");
        }
        let title = {
            let value = title.into_string();
            (!value.is_empty()).then_some(value)
        };
        // Prefer the tightest span if links were ever nested.
        if best
            .as_ref()
            .is_none_or(|(prev_start, prev_end, ..)| end - start <= prev_end - prev_start)
        {
            best = Some((start, end, destination, title, kind));
        }
    }

    let (start, end, destination, title, kind) = best?;
    let start_utf16 = text[..start].encode_utf16().count();
    let end_utf16 = start_utf16 + text[start..end].encode_utf16().count();
    Some(MarkdownLinkHit {
        destination,
        title,
        kind,
        start,
        end,
        start_utf16,
        end_utf16,
    })
}

/// Finds an inline wiki link at a UTF-16 offset without consulting a vault index.
pub fn extract_wiki_link_at_utf16(text: &str, utf16_offset: usize) -> Option<crate::Link> {
    let byte = utf16_to_byte_offset(text, utf16_offset)?;
    crate::parse_note(text)
        .links
        .into_iter()
        .find(|link| !link.in_diagram && (link.start..link.end).contains(&byte))
}

/// Parses a raw link destination into scheme/path/anchor components.
pub fn parse_source_link(raw: &str) -> ParsedSourceLink {
    let mut trimmed = raw.trim();
    if trimmed.starts_with('<') && trimmed.ends_with('>') && trimmed.len() >= 2 {
        trimmed = trimmed[1..trimmed.len() - 1].trim();
    }
    if trimmed.is_empty() || trimmed.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return invalid_link();
    }

    // Same-document anchor: `#L42`, `#L42-L60`, `#Heading`.
    if let Some(fragment) = trimmed.strip_prefix('#') {
        if fragment.trim().is_empty() {
            return invalid_link();
        }
        let anchor = parse_hash_anchor(fragment);
        return ParsedSourceLink {
            kind: SourceLinkKind::SameDocument,
            target: String::new(),
            anchor,
            is_file_url: false,
        };
    }

    // Check URI schemes before local colon line numbers.
    if let Some((scheme, after_colon)) = split_uri_scheme(trimmed) {
        let lower_scheme = scheme.to_ascii_lowercase();
        if lower_scheme == "http" || lower_scheme == "https" {
            if let Some(rest) = after_colon.strip_prefix("//") {
                let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
                let host = &rest[..host_end];
                if !host.is_empty() && !host.chars().any(char::is_whitespace) {
                    return ParsedSourceLink {
                        kind: SourceLinkKind::ExternalUrl,
                        target: trimmed.to_owned(),
                        anchor: SourceAnchor::default(),
                        is_file_url: false,
                    };
                }
            }
            return invalid_link();
        }
        if lower_scheme == "mailto" {
            if !after_colon.trim().is_empty() && !after_colon.chars().any(char::is_whitespace) {
                return ParsedSourceLink {
                    kind: SourceLinkKind::ExternalUrl,
                    target: trimmed.to_owned(),
                    anchor: SourceAnchor::default(),
                    is_file_url: false,
                };
            }
            return invalid_link();
        }
        if lower_scheme == "file" {
            return parse_file_url(after_colon);
        }
        if after_colon.starts_with("//") || is_blocked_uri_scheme(&lower_scheme) {
            return ParsedSourceLink {
                kind: SourceLinkKind::UnsafeScheme,
                target: lower_scheme,
                anchor: SourceAnchor::default(),
                is_file_url: false,
            };
        }
    }

    // Local path: split `#fragment` BEFORE percent-decoding so `%23` stays literal `#`.
    let (raw_path_part, fragment_part) = match trimmed.find('#') {
        Some(idx) => (&trimmed[..idx], Some(&trimmed[idx + 1..])),
        None => (trimmed, None),
    };

    let mut anchor = fragment_part
        .filter(|frag| !frag.trim().is_empty())
        .map(parse_hash_anchor)
        .unwrap_or_default();

    let (path_without_line, colon_anchor) =
        if anchor.start_line.is_none() && fragment_part.is_none() {
            strip_colon_line_suffix(raw_path_part)
        } else {
            (raw_path_part, None)
        };
    if let Some(colon) = colon_anchor {
        anchor.start_line = colon.start_line;
        anchor.end_line = colon.end_line;
        anchor.column = colon.column;
    }

    let decoded_path = percent_decode_lossy(path_without_line);
    if decoded_path.is_empty()
        || decoded_path
            .bytes()
            .any(|b| b == 0 || b == b'\r' || b == b'\n')
    {
        return invalid_link();
    }

    ParsedSourceLink {
        kind: SourceLinkKind::LocalPath,
        target: decoded_path,
        anchor,
        is_file_url: false,
    }
}

/// Parses a `#...` fragment (without the leading `#`) into line range or heading anchor.
///
/// Recognizes `#L42`, `#l42`, `#L42-L60`, `#L42-60` (reversing inverted ranges to
/// `min..=max`). Invalid line numbers (`0` or `u32` overflow) in a line-anchor
/// shape are safely ignored (empty anchor). Any other fragment is preserved as a
/// percent-decoded heading anchor.
pub fn parse_hash_anchor(fragment: &str) -> SourceAnchor {
    let trimmed = fragment.trim();
    if trimmed.is_empty() {
        return SourceAnchor::default();
    }
    if let Some(parsed) = try_parse_line_fragment(trimmed) {
        return parsed;
    }
    let decoded = percent_decode_lossy(trimmed);
    let heading = decoded.trim();
    if heading.is_empty() {
        SourceAnchor::default()
    } else {
        SourceAnchor {
            heading: Some(heading.to_owned()),
            ..SourceAnchor::default()
        }
    }
}

/// Parses wiki link target and optional `#heading` into a clean target plus
/// structured `SourceAnchor`.
///
/// Supports `[[note#L42]]`, `[[note#L42-L60]]`, `[[note:42]]`, `[[note:42:10]]`,
/// `[[note:42-60]]`, `[[config.toml#L12]]`, `[[#L42]]`, and `[[#Heading]]`.
pub fn parse_wiki_target_and_anchor(
    raw_target: &str,
    raw_heading: Option<&str>,
) -> (String, SourceAnchor) {
    let mut target = raw_target.trim();
    let mut anchor = raw_heading
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(parse_hash_anchor)
        .unwrap_or_default();

    if anchor.start_line.is_none() && raw_heading.is_none() {
        let (stripped, colon_anchor) = strip_colon_line_suffix(target);
        target = stripped;
        if let Some(colon) = colon_anchor {
            anchor.start_line = colon.start_line;
            anchor.end_line = colon.end_line;
            anchor.column = colon.column;
        }
    }

    (target.to_owned(), anchor)
}

fn invalid_link() -> ParsedSourceLink {
    ParsedSourceLink {
        kind: SourceLinkKind::Invalid,
        target: String::new(),
        anchor: SourceAnchor::default(),
        is_file_url: false,
    }
}

fn parse_file_url(after_colon: &str) -> ParsedSourceLink {
    let Some(rest) = after_colon.strip_prefix("//") else {
        return invalid_link();
    };
    // Split fragment BEFORE percent-decoding so `%23` remains `#` in file names.
    let (before_hash, fragment) = match rest.find('#') {
        Some(idx) => (&rest[..idx], Some(&rest[idx + 1..])),
        None => (rest, None),
    };
    let mut anchor = fragment
        .filter(|f| !f.trim().is_empty())
        .map(parse_hash_anchor)
        .unwrap_or_default();

    // Authority must be empty (`file:///path`) or `localhost` (`file://localhost/path`).
    let path_encoded = if before_hash.starts_with('/') {
        before_hash
    } else if let Some(slash) = before_hash.find('/') {
        let authority = &before_hash[..slash];
        if authority.eq_ignore_ascii_case("localhost") {
            &before_hash[slash..]
        } else {
            return invalid_link();
        }
    } else {
        return invalid_link();
    };

    let (path_without_colon, colon_anchor) = if anchor.start_line.is_none() && fragment.is_none() {
        strip_colon_line_suffix(path_encoded)
    } else {
        (path_encoded, None)
    };
    if let Some(colon) = colon_anchor {
        anchor.start_line = colon.start_line;
        anchor.end_line = colon.end_line;
        anchor.column = colon.column;
    }

    let decoded = percent_decode_lossy(path_without_colon);
    if decoded.is_empty()
        || !decoded.starts_with('/')
        || decoded.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
    {
        return invalid_link();
    }

    ParsedSourceLink {
        kind: SourceLinkKind::LocalPath,
        target: decoded,
        anchor,
        is_file_url: true,
    }
}

fn split_uri_scheme(input: &str) -> Option<(&str, &str)> {
    let colon = input.find(':')?;
    // Require at least 2 characters so single-letter Windows drive paths aren't misread.
    if colon < 2 {
        return None;
    }
    let scheme = &input[..colon];
    let bytes = scheme.as_bytes();
    if !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    Some((scheme, &input[colon + 1..]))
}

fn is_blocked_uri_scheme(lower_scheme: &str) -> bool {
    matches!(
        lower_scheme,
        "javascript"
            | "data"
            | "vbscript"
            | "blob"
            | "about"
            | "chrome"
            | "view-source"
            | "jscript"
            | "livescript"
            | "mocha"
            | "jar"
    )
}

/// Checks whether `fragment` has the line-anchor shape `L<digits>(-L?<digits>)?` (case-insensitive).
/// Returns `Some(SourceAnchor)` if it matches that shape (with empty anchor when `0` or overflow).
/// Returns `None` if it is an ordinary heading anchor.
fn try_parse_line_fragment(fragment: &str) -> Option<SourceAnchor> {
    let bytes = fragment.as_bytes();
    if bytes.len() < 2 || !matches!(bytes[0], b'L' | b'l') {
        return None;
    }
    let rest = &fragment[1..];
    if let Some((first_raw, second_part)) = rest.split_once('-') {
        if first_raw.is_empty() || !first_raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let second_raw = second_part
            .strip_prefix('L')
            .or_else(|| second_part.strip_prefix('l'))
            .unwrap_or(second_part);
        if second_raw.is_empty() || !second_raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let Ok(first) = first_raw.parse::<u32>() else {
            return Some(SourceAnchor::default());
        };
        let Ok(second) = second_raw.parse::<u32>() else {
            return Some(SourceAnchor::default());
        };
        if first == 0 || second == 0 {
            return Some(SourceAnchor::default());
        }
        let (start, end) = if first <= second {
            (first, second)
        } else {
            (second, first)
        };
        return Some(SourceAnchor {
            heading: None,
            start_line: Some(start),
            end_line: Some(end),
            column: None,
        });
    }

    if !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let Ok(line) = rest.parse::<u32>() else {
        return Some(SourceAnchor::default());
    };
    if line == 0 {
        return Some(SourceAnchor::default());
    }
    Some(SourceAnchor {
        heading: None,
        start_line: Some(line),
        end_line: None,
        column: None,
    })
}

/// Strips trailing `:line`, `:line:col`, or `:line-end` from a local path.
/// Returns `(stripped_path, Some(anchor))` when a colon line suffix syntax is present
/// (with empty anchor if line is `0` or overflows `u32`), or `(input, None)` otherwise.
fn strip_colon_line_suffix(input: &str) -> (&str, Option<SourceAnchor>) {
    let Some(last_colon) = input.rfind(':') else {
        return (input, None);
    };
    if last_colon == 0 {
        return (input, None);
    }
    let tail = &input[last_colon + 1..];
    if tail.is_empty() {
        return (input, None);
    }

    // Pattern 1: `<base>:<line>-<end>`
    if let Some((start_raw, end_raw)) = tail.split_once('-') {
        if !start_raw.is_empty()
            && !end_raw.is_empty()
            && start_raw.bytes().all(|b| b.is_ascii_digit())
            && end_raw.bytes().all(|b| b.is_ascii_digit())
        {
            let base = &input[..last_colon];
            if base.is_empty() {
                return (input, None);
            }
            let anchor = match (start_raw.parse::<u32>(), end_raw.parse::<u32>()) {
                (Ok(a), Ok(b)) if a >= 1 && b >= 1 => {
                    let (start, end) = if a <= b { (a, b) } else { (b, a) };
                    SourceAnchor {
                        heading: None,
                        start_line: Some(start),
                        end_line: Some(end),
                        column: None,
                    }
                }
                _ => SourceAnchor::default(),
            };
            return (base, Some(anchor));
        }
        return (input, None);
    }

    if !tail.bytes().all(|b| b.is_ascii_digit()) {
        return (input, None);
    }

    // Pattern 2: `<base>:<line>:<col>`
    let before_last = &input[..last_colon];
    if let Some(prev_colon) = before_last.rfind(':') {
        let mid = &before_last[prev_colon + 1..];
        let base = &before_last[..prev_colon];
        if !base.is_empty() && !mid.is_empty() && mid.bytes().all(|b| b.is_ascii_digit()) {
            let anchor = match (mid.parse::<u32>(), tail.parse::<u32>()) {
                (Ok(line), Ok(col)) if line >= 1 && col >= 1 => SourceAnchor {
                    heading: None,
                    start_line: Some(line),
                    end_line: None,
                    column: Some(col),
                },
                (Ok(line), _) if line >= 1 => SourceAnchor {
                    heading: None,
                    start_line: Some(line),
                    end_line: None,
                    column: None,
                },
                _ => SourceAnchor::default(),
            };
            return (base, Some(anchor));
        }
    }

    // Pattern 3: `<base>:<line>`
    let anchor = match tail.parse::<u32>() {
        Ok(line) if line >= 1 => SourceAnchor {
            heading: None,
            start_line: Some(line),
            end_line: None,
            column: None,
        },
        _ => SourceAnchor::default(),
    };
    (before_last, Some(anchor))
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn utf16_to_byte_offset(text: &str, utf16_offset: usize) -> Option<usize> {
    let mut units = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        let len16 = ch.len_utf16();
        if utf16_offset >= units && utf16_offset < units + len16 {
            return Some(byte_idx);
        }
        units += len16;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_wiki_link_at_utf16_without_an_index() {
        let text = "😀 [[Other.md#L2]] [[config.toml#L3|settings]] `[[code]]` \\[[escaped]]";
        let offset = |needle| text[..text.find(needle).unwrap()].encode_utf16().count();
        let hit = extract_wiki_link_at_utf16(text, offset("settings")).unwrap();
        assert_eq!(hit.raw_target, "config.toml");
        assert_eq!(hit.heading.as_deref(), Some("L3"));
        for outside in ["😀", "code", "escaped"] {
            assert!(extract_wiki_link_at_utf16(text, offset(outside)).is_none());
        }
    }

    #[test]
    fn extracts_inline_angle_reference_and_autolinks_ignoring_code() {
        let text = "\
---
title: \"[front](ignored.md#L1)\"
---

See [note](docs/guide.md#L42 \"Guide\") and [spaced](<dir/my file.rs#L10-L20>) and [ref link][r1].
Also <https://example.com/a> and <file:///tmp/demo.rs#L7> and <dev@example.com>.
Inline code `[code](ignored.rs#L1)` is ignored.

```rust
// [fenced](ignored.rs#L99)
```

[r1]: ../src/lib.rs:15:4
";
        let find_utf16 = |needle: &str| -> usize {
            let idx = text.find(needle).expect("needle present");
            text[..idx].encode_utf16().count()
        };

        let inline = extract_markdown_link_at_utf16(text, find_utf16("note")).unwrap();
        assert_eq!(inline.destination, "docs/guide.md#L42");
        assert_eq!(inline.title.as_deref(), Some("Guide"));
        assert_eq!(inline.kind, MarkdownLinkKind::Inline);

        let spaced = extract_markdown_link_at_utf16(text, find_utf16("spaced")).unwrap();
        assert_eq!(spaced.destination, "dir/my file.rs#L10-L20");
        assert_eq!(spaced.kind, MarkdownLinkKind::Inline);

        let reference = extract_markdown_link_at_utf16(text, find_utf16("ref link")).unwrap();
        assert_eq!(reference.destination, "../src/lib.rs:15:4");
        assert_eq!(reference.kind, MarkdownLinkKind::Reference);

        let autolink = extract_markdown_link_at_utf16(text, find_utf16("example.com/a")).unwrap();
        assert_eq!(autolink.destination, "https://example.com/a");
        assert_eq!(autolink.kind, MarkdownLinkKind::Autolink);

        let file_auto = extract_markdown_link_at_utf16(text, find_utf16("demo.rs")).unwrap();
        assert_eq!(file_auto.destination, "file:///tmp/demo.rs#L7");
        assert_eq!(file_auto.kind, MarkdownLinkKind::Autolink);

        let email = extract_markdown_link_at_utf16(text, find_utf16("dev@example.com")).unwrap();
        assert_eq!(email.destination, "mailto:dev@example.com");
        assert_eq!(email.kind, MarkdownLinkKind::Autolink);

        // Frontmatter, inline code, and fenced code blocks must not trigger.
        assert!(extract_markdown_link_at_utf16(text, find_utf16("front")).is_none());
        assert!(extract_markdown_link_at_utf16(text, find_utf16("code]")).is_none());
        assert!(extract_markdown_link_at_utf16(text, find_utf16("fenced")).is_none());
    }

    #[test]
    fn handles_utf16_surrogate_pairs_and_cjk_offsets() {
        let text = "中文😀前 [源码链接](src/app.swift#L12) 后";
        let start_byte = text.find("源码").unwrap();
        let offset_utf16 = text[..start_byte].encode_utf16().count();
        let hit = extract_markdown_link_at_utf16(text, offset_utf16).unwrap();
        assert_eq!(hit.destination, "src/app.swift#L12");
        assert!(offset_utf16 >= hit.start_utf16 && offset_utf16 < hit.end_utf16);
    }

    #[test]
    fn parses_line_anchors_ranges_colons_and_edge_cases() {
        let l1 = parse_source_link("src/main.rs#L42");
        assert_eq!(l1.kind, SourceLinkKind::LocalPath);
        assert_eq!(l1.target, "src/main.rs");
        assert_eq!(l1.anchor.start_line, Some(42));
        assert_eq!(l1.anchor.end_line, None);

        let l2 = parse_source_link("src/main.rs#l42-L60");
        assert_eq!(l2.anchor.start_line, Some(42));
        assert_eq!(l2.anchor.end_line, Some(60));

        let l3 = parse_source_link("src/main.rs#L42-60");
        assert_eq!(l3.anchor.start_line, Some(42));
        assert_eq!(l3.anchor.end_line, Some(60));

        // Reversed range normalizes to min..=max.
        let rev = parse_source_link("src/main.rs#L60-L42");
        assert_eq!(rev.anchor.start_line, Some(42));
        assert_eq!(rev.anchor.end_line, Some(60));

        // Invalid 0 or overflow is safely ignored without failing the path.
        let zero = parse_source_link("src/main.rs#L0");
        assert_eq!(zero.kind, SourceLinkKind::LocalPath);
        assert_eq!(zero.target, "src/main.rs");
        assert!(zero.anchor.is_empty());

        let zero_range = parse_source_link("src/main.rs#L0-L10");
        assert!(zero_range.anchor.is_empty());

        let overflow = parse_source_link("src/main.rs#L999999999999999999999");
        assert_eq!(overflow.target, "src/main.rs");
        assert!(overflow.anchor.is_empty());

        // Colon line, line:col, line-end, and extensionless Makefile:42.
        let c1 = parse_source_link("src/main.rs:42");
        assert_eq!(c1.target, "src/main.rs");
        assert_eq!(c1.anchor.start_line, Some(42));
        assert_eq!(c1.anchor.column, None);

        let c2 = parse_source_link("src/main.rs:42:10");
        assert_eq!(c2.target, "src/main.rs");
        assert_eq!(c2.anchor.start_line, Some(42));
        assert_eq!(c2.anchor.column, Some(10));

        let c3 = parse_source_link("src/main.rs:60-42");
        assert_eq!(c3.target, "src/main.rs");
        assert_eq!(c3.anchor.start_line, Some(42));
        assert_eq!(c3.anchor.end_line, Some(60));

        let mk = parse_source_link("Makefile:42");
        assert_eq!(mk.kind, SourceLinkKind::LocalPath);
        assert_eq!(mk.target, "Makefile");
        assert_eq!(mk.anchor.start_line, Some(42));

        let zero_colon = parse_source_link("src/main.rs:0");
        assert_eq!(zero_colon.target, "src/main.rs");
        assert!(zero_colon.anchor.is_empty());

        // Ordinary heading preserved.
        let heading = parse_source_link("docs/readme.md#Getting%20Started");
        assert_eq!(heading.target, "docs/readme.md");
        assert_eq!(heading.anchor.heading.as_deref(), Some("Getting Started"));
        assert_eq!(heading.anchor.start_line, None);
    }

    #[test]
    fn parses_same_document_file_urls_schemes_and_percent_encoding() {
        let same_line = parse_source_link("#L42-L50");
        assert_eq!(same_line.kind, SourceLinkKind::SameDocument);
        assert_eq!(same_line.anchor.start_line, Some(42));
        assert_eq!(same_line.anchor.end_line, Some(50));

        let same_heading = parse_source_link("#Overview");
        assert_eq!(same_heading.kind, SourceLinkKind::SameDocument);
        assert_eq!(same_heading.anchor.heading.as_deref(), Some("Overview"));

        // Fragment split BEFORE percent-decoding keeps `%23` literal `#` in filename.
        let file_url = parse_source_link("file:///workspace/c%23%20notes/a%20b.rs#L12-L24");
        assert_eq!(file_url.kind, SourceLinkKind::LocalPath);
        assert!(file_url.is_file_url);
        assert_eq!(file_url.target, "/workspace/c# notes/a b.rs");
        assert_eq!(file_url.anchor.start_line, Some(12));
        assert_eq!(file_url.anchor.end_line, Some(24));

        let localhost_file = parse_source_link("file://localhost/tmp/test.md#L5");
        assert_eq!(localhost_file.kind, SourceLinkKind::LocalPath);
        assert_eq!(localhost_file.target, "/tmp/test.md");
        assert_eq!(localhost_file.anchor.start_line, Some(5));

        let remote_file = parse_source_link("file://evil.example/share/a.rs");
        assert_eq!(remote_file.kind, SourceLinkKind::Invalid);

        // External allowed schemes.
        assert_eq!(
            parse_source_link("https://hortus.example/docs#L1").kind,
            SourceLinkKind::ExternalUrl
        );
        assert_eq!(
            parse_source_link("http://localhost:8080/test").kind,
            SourceLinkKind::ExternalUrl
        );
        assert_eq!(
            parse_source_link("mailto:hello@example.com").kind,
            SourceLinkKind::ExternalUrl
        );

        // Dangerous schemes rejected.
        for dangerous in [
            "javascript:alert(1)",
            "JAVASCRIPT:void(0)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "ftp://example.com/a.txt",
            "custom://open?x=1",
        ] {
            let parsed = parse_source_link(dangerous);
            assert_eq!(
                parsed.kind,
                SourceLinkKind::UnsafeScheme,
                "failed on {dangerous}"
            );
        }

        // Relative and tilde paths with percent encoding.
        let rel = parse_source_link("../other%20dir/my%20file.rs#L8");
        assert_eq!(rel.kind, SourceLinkKind::LocalPath);
        assert_eq!(rel.target, "../other dir/my file.rs");
        assert_eq!(rel.anchor.start_line, Some(8));

        let tilde = parse_source_link("~/src/tool.py:9");
        assert_eq!(tilde.kind, SourceLinkKind::LocalPath);
        assert_eq!(tilde.target, "~/src/tool.py");
        assert_eq!(tilde.anchor.start_line, Some(9));
    }

    #[test]
    fn parses_wiki_targets_with_line_and_heading_anchors() {
        let (target, anchor) = parse_wiki_target_and_anchor("note", Some("L42-L60"));
        assert_eq!(target, "note");
        assert_eq!(anchor.start_line, Some(42));
        assert_eq!(anchor.end_line, Some(60));

        let (target, anchor) = parse_wiki_target_and_anchor("note:42:5", None);
        assert_eq!(target, "note");
        assert_eq!(anchor.start_line, Some(42));
        assert_eq!(anchor.column, Some(5));

        let (target, anchor) = parse_wiki_target_and_anchor("config.toml", Some("L12"));
        assert_eq!(target, "config.toml");
        assert_eq!(anchor.start_line, Some(12));

        let (target, anchor) = parse_wiki_target_and_anchor("", Some("L7"));
        assert_eq!(target, "");
        assert_eq!(anchor.start_line, Some(7));

        let (target, anchor) = parse_wiki_target_and_anchor("guide", Some("Setup"));
        assert_eq!(target, "guide");
        assert_eq!(anchor.heading.as_deref(), Some("Setup"));
    }
}
