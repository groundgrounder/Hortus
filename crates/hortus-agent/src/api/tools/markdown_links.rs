use super::Replacement;
use hortus_links::{SourceLinkKind, parse_source_link};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::{ops::Range, path::Path};

pub(super) fn plan(
    text: &str,
    source: &str,
    old: &str,
    new: &str,
    root: &Path,
) -> Vec<Replacement> {
    let parser = Parser::new_ext(text, Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    let mut edits = Vec::new();
    let mut consider = |span: Range<usize>, destination: &str, delimiter: &str| {
        let raw = &text[span.clone()];
        let Some(inner) = destination_range(raw, delimiter) else {
            return;
        };
        let before = &raw[inner.clone()];
        let Some(after) = updated_destination(destination, before, source, old, new, root) else {
            return;
        };
        edits.push(Replacement {
            range: span.start + inner.start..span.start + inner.end,
            before: before.to_owned(),
            after,
        });
    };
    for (_, definition) in parser.reference_definitions().iter() {
        consider(definition.span.clone(), &definition.dest, "]:");
    }
    for (event, span) in parser.into_offset_iter() {
        if let Event::Start(
            Tag::Link {
                link_type: LinkType::Inline,
                dest_url,
                ..
            }
            | Tag::Image {
                link_type: LinkType::Inline,
                dest_url,
                ..
            },
        ) = event
        {
            consider(span, &dest_url, "](");
        }
    }
    edits
}

fn destination_range(text: &str, delimiter: &str) -> Option<Range<usize>> {
    let mut label_depth = 0usize;
    let mut escaped = false;
    let mut start = None;
    for (index, character) in text.char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match character {
            '\\' => escaped = true,
            '[' => label_depth += 1,
            ']' => {
                label_depth = label_depth.saturating_sub(1);
                if label_depth == 0 && text[index..].starts_with(delimiter) {
                    start = Some(index + delimiter.len());
                    break;
                }
            }
            _ => {}
        }
    }
    let start = start?;
    let rest = text[start..].trim_start();
    let start = text.len() - rest.len();
    if let Some(value) = rest.strip_prefix('<') {
        return Some(start + 1..start + 1 + value.find('>')?);
    }
    let mut depth = 0usize;
    let mut escaped = false;
    let mut end = rest.len();
    for (offset, character) in rest.char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match character {
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' => {
                end = offset;
                break;
            }
            ch if ch.is_whitespace() => {
                end = offset;
                break;
            }
            _ => {}
        }
    }
    Some(start..start + end)
}

fn updated_destination(
    destination: &str,
    before: &str,
    source: &str,
    old: &str,
    new: &str,
    root: &Path,
) -> Option<String> {
    let link = parse_source_link(destination);
    if link.kind != SourceLinkKind::LocalPath
        || link.is_file_url
        || link.target.starts_with(['/', '~'])
    {
        return None;
    }
    let from = Path::new(source).parent()?;
    let target = root.join(from).join(link.target).canonicalize().ok()?;
    let target = target.strip_prefix(root).ok()?.to_str()?;
    let destination = if target == old {
        new
    } else if source == old {
        // Relative links in the moving note must continue pointing at the same note.
        target
    } else {
        return None;
    };
    let from = if source == old {
        Path::new(new).parent()?
    } else {
        from
    };
    let relative = relative_to(from, Path::new(destination))?;
    let encoded = encode_destination(&relative);
    let suffix = before.find('#').map_or("", |offset| &before[offset..]);
    let mut result = format!("{encoded}{suffix}");
    if suffix.is_empty() && link.anchor.start_line.is_some() {
        let start = link.anchor.start_line?;
        result.push_str(&format!(":{start}"));
        if let Some(column) = link.anchor.column {
            result.push_str(&format!(":{column}"));
        }
    }
    (result != before).then_some(result)
}

fn relative_to(from: &Path, target: &Path) -> Option<String> {
    let mut from = from.components().peekable();
    let mut target = target.components().peekable();
    while from.peek().is_some() && from.peek() == target.peek() {
        from.next();
        target.next();
    }
    let mut relative = "../".repeat(from.count());
    relative.push_str(
        &target
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<Vec<_>>>()?
            .join("/"),
    );
    Some(relative)
}

fn encode_destination(path: &str) -> String {
    use std::fmt::Write;
    let mut output = String::new();
    for ch in path.chars() {
        if ch.is_whitespace() || matches!(ch, '#' | '%' | '<' | '>' | '(' | ')' | '\\' | ':' | '?')
        {
            for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
                let _ = write!(output, "%{byte:02X}");
            }
        } else {
            output.push(ch);
        }
    }
    output
}
