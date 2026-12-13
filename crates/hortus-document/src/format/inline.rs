use super::*;

pub(super) fn markers(action: FormatAction) -> Option<(&'static str, &'static str)> {
    let marker = match action {
        Bold => "**",
        Italic => "*",
        Strikethrough => "~~",
        Highlight => "==",
        InlineCode => "`",
        InlineMath => "$",
        Link => return Some(("[", "]()")),
        Wikilink => return Some(("[[", "]]")),
        _ => return None,
    };
    Some((marker, marker))
}

struct Span {
    action: FormatAction,
    outer: Range<usize>,
    inner: Range<usize>,
}

fn spans(line: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    for (event, outer) in Parser::new_ext(line, OPTIONS).into_offset_iter() {
        let raw = &line[outer.clone()];
        let (action, width) = match event {
            Event::Start(Tag::Strong) => (Bold, 2),
            Event::Start(Tag::Emphasis) => (Italic, 1),
            Event::Start(Tag::Strikethrough) => {
                (Strikethrough, if raw.starts_with("~~") { 2 } else { 1 })
            }
            Event::InlineMath(_) if !raw.starts_with("$$") => (InlineMath, 1),
            Event::Code(_) => {
                let mut ticks = raw.bytes().take_while(|b| *b == b'`').count();
                if let Some(body) = raw.get(ticks..raw.len().saturating_sub(ticks))
                    && body.starts_with(' ')
                    && body.ends_with(' ')
                    && !body.trim().is_empty()
                {
                    ticks += 1
                }
                (InlineCode, ticks)
            }
            Event::Start(Tag::Link {
                link_type: LinkType::Inline,
                ..
            }) => {
                if let Some(end) = raw.rfind("](") {
                    let inner = outer.start + 1..outer.start + end;
                    spans.push(Span {
                        action: Link,
                        outer,
                        inner,
                    });
                }
                continue;
            }
            _ => continue,
        };
        if raw.len() >= 2 * width {
            let inner = outer.start + width..outer.end - width;
            spans.push(Span {
                action,
                outer,
                inner,
            })
        }
    }
    if (line.contains("[[") && line.contains("]]")) || line.contains("==") {
        for (kind, inner) in markdown::analyze_bytes_with_math(line, true) {
            let action = match kind {
                markdown::Kind::WikiLink => Wikilink,
                markdown::Kind::Highlight => Highlight,
                _ => continue,
            };
            spans.push(Span {
                action,
                outer: inner.start - 2..inner.end + 2,
                inner,
            });
        }
    }
    spans
}

fn empty_pair(
    line: &str,
    pos: usize,
    action: FormatAction,
    spans: &[Span],
) -> Option<Range<usize>> {
    let (left, right) = markers(action)?;
    // 不能把粗体起止标记内的光标当成空斜体，也不能拆掉多反引号围栏。
    if spans.iter().any(|span| {
        matches!(
            (action, span.action),
            (Italic, Bold) | (InlineCode, InlineCode)
        ) && span.outer.start < pos
            && pos < span.outer.end
            && (pos < span.inner.start || pos > span.inner.end)
    }) {
        return None;
    }
    let before = line[..pos].strip_suffix(left)?;
    let after = line[pos..].strip_prefix(right)?;
    if matches!(action, Link | Wikilink) && before.ends_with('!')
        || action == Italic && before.ends_with('*') && after.starts_with('*')
        || action == InlineMath && (before.ends_with('$') || after.starts_with('$'))
    {
        return None;
    }
    Some(before.len()..line.len() - after.len())
}

impl Span {
    fn contains(&self, sel: &Range<usize>) -> bool {
        let r = if matches!(self.action, Link | Wikilink) {
            &self.outer
        } else {
            &self.inner
        };
        r.start <= sel.start && sel.end <= r.end
    }
    fn matches(&self, line: &str, sel: &Range<usize>) -> bool {
        if self.outer == *sel || self.inner == *sel {
            return true;
        }
        if sel.is_empty() || matches!(self.action, Link | Wikilink) {
            return self.contains(sel);
        }
        // 三星号嵌套时，选区也可以只覆盖最内层正文或整组标记。
        if matches!(self.action, Bold | Italic) {
            let a = self.inner.start.min(sel.start)..self.inner.start.max(sel.start);
            let b = self.inner.end.min(sel.end)..self.inner.end.max(sel.end);
            return a.len() == b.len()
                && a.len() <= 3
                && line[a].bytes().all(|c| c == b'*')
                && line[b].bytes().all(|c| c == b'*');
        }
        false
    }
}

pub(super) fn context(line: &str, sel: Range<usize>, ctx: &mut FormatContext, first: bool) {
    let spans = spans(line);
    let active = |action| {
        (sel.is_empty() && empty_pair(line, sel.start, action, &spans).is_some())
            || spans
                .iter()
                .any(|s| s.action == action && (s.contains(&sel) || s.matches(line, &sel)))
    };
    for (action, field) in [
        (Bold, &mut ctx.bold),
        (Italic, &mut ctx.italic),
        (Strikethrough, &mut ctx.strikethrough),
        (Highlight, &mut ctx.highlight),
        (InlineCode, &mut ctx.inline_code),
        (InlineMath, &mut ctx.inline_math),
        (Link, &mut ctx.link),
        (Wikilink, &mut ctx.wikilink),
    ] {
        *field = (first || *field) && active(action);
    }
}

fn replace(line: &str, r: Range<usize>, body: &str, selected: Range<usize>) -> Patch {
    let value = format!("{}{}{}", &line[..r.start], body, &line[r.end..]);
    Patch {
        range: 0..line.len(),
        value,
        selected: r.start + selected.start..r.start + selected.end,
    }
}

pub(super) fn toggle(line: &str, sel: Range<usize>, action: FormatAction) -> Patch {
    let spans = spans(line);
    if sel.is_empty()
        && let Some(r) = empty_pair(line, sel.start, action, &spans)
    {
        return replace(line, r, "", 0..0);
    }
    if let Some(span) = spans
        .into_iter()
        .filter(|s| s.action == action && s.matches(line, &sel))
        .min_by_key(|s| s.outer.len())
    {
        let body = &line[span.inner.clone()];
        let map = |p: usize| p.clamp(span.inner.start, span.inner.end) - span.inner.start;
        return replace(line, span.outer, body, map(sel.start)..map(sel.end));
    }
    let body = &line[sel.clone()];
    let (left, right) = markers(action).unwrap();
    if action == Link {
        if ["http://", "https://", "mailto:"]
            .iter()
            .any(|s| body.starts_with(s))
        {
            return replace(line, sel, &format!("[]({body})"), 1..1);
        }
        let pos = if body.is_empty() { 1 } else { body.len() + 3 };
        return replace(line, sel, &format!("[{body}]()"), pos..pos);
    }
    let (left, right) = if action == InlineCode {
        let ticks = fence(body, 1);
        let pad = if body.starts_with('`')
            || body.ends_with('`')
            || (body.starts_with(' ') && body.ends_with(' ') && !body.trim().is_empty())
        {
            " "
        } else {
            ""
        };
        (format!("{ticks}{pad}"), format!("{pad}{ticks}"))
    } else {
        (left.to_owned(), right.to_owned())
    };
    replace(
        line,
        sel,
        &format!("{left}{body}{right}"),
        left.len()..left.len() + body.len(),
    )
}
