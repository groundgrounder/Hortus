use super::*;

const HEADINGS: [FormatAction; 6] = [Heading1, Heading2, Heading3, Heading4, Heading5, Heading6];
fn level(action: FormatAction) -> u8 {
    HEADINGS
        .iter()
        .position(|a| *a == action)
        .map_or(0, |n| n as u8 + 1)
}
fn trim(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}
fn prefix(s: &str) -> (FormatAction, &str) {
    if let Some(body) = s.strip_prefix('>') {
        return (Blockquote, body.strip_prefix([' ', '\t']).unwrap_or(body));
    }
    let rest = s.trim_start_matches('#');
    let n = s.len() - rest.len();
    if (1..=6).contains(&n) && (rest.is_empty() || trim(rest) != rest) {
        return (HEADINGS[n - 1], trim(rest));
    }
    if let Some(rest) = s.strip_prefix(['-', '+', '*'])
        && trim(rest) != rest
    {
        let body = trim(rest);
        if matches!(body.get(..3), Some("[ ]" | "[x]" | "[X]"))
            && (body.len() == 3 || trim(&body[3..]) != &body[3..])
        {
            return (TaskList, trim(&body[3..]));
        }
        return (UnorderedList, body);
    }
    let rest = s.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest != s
        && let Some(body) = rest.strip_prefix(['.', ')'])
        && trim(body) != body
    {
        return (OrderedList, trim(body));
    }
    (Paragraph, s)
}
fn title(line: &str) -> Option<&str> {
    let (kind, body) = prefix(trim(line));
    if kind != Blockquote {
        return None;
    }
    let (name, rest) = body.strip_prefix("[!")?.split_once(']')?;
    (!name.is_empty()).then(|| trim(rest))
}
pub(super) struct Lines<'a> {
    text: &'a str,
    rows: Vec<Range<usize>>,
    active: Range<usize>,
    callout: Option<Range<usize>>,
}

impl<'a> Lines<'a> {
    pub(super) fn new(text: &'a str, sel: &Range<usize>) -> Self {
        let mut rows = Vec::new();
        let mut offset = 0;
        for line in text.split('\n') {
            rows.push(offset..offset + line.trim_end_matches('\r').len());
            offset += line.len() + 1;
        }
        let first = rows.partition_point(|r| r.start <= sel.start) - 1;
        let end = rows.partition_point(|r| r.start < sel.end).max(first + 1);
        let quoted = |i: usize| trim(&text[rows[i].clone()]).starts_with('>');
        let mut a = first;
        let mut b = first;
        while a > 0 && quoted(a - 1) {
            a -= 1
        }
        while b < rows.len() && quoted(b) {
            b += 1
        }
        let callout = (end <= b && title(&text[rows[a].clone()]).is_some()).then_some(a..b);
        Self {
            text,
            rows,
            active: first..end,
            callout,
        }
    }
    pub(super) fn range(&self) -> Range<usize> {
        self.rows[self.active.start].start..self.rows[self.active.end - 1].end
    }
    fn nonempty(&self) -> impl Iterator<Item = &str> {
        self.rows[self.active.clone()]
            .iter()
            .map(|r| &self.text[r.clone()])
            .filter(|line| self.active.len() == 1 || !line.trim().is_empty())
    }
    pub(super) fn context(&self, ctx: &mut FormatContext) {
        let mut kinds = self.nonempty().map(|s| prefix(trim(s)).0);
        let Some(kind) = kinds.next() else { return };
        if !kinds.all(|k| k == kind) {
            return;
        }
        ctx.heading_level = level(kind);
        ctx.task_list = kind == TaskList;
        ctx.unordered_list = kind == UnorderedList;
        ctx.ordered_list = kind == OrderedList;
        ctx.callout = self.callout.is_some();
        ctx.blockquote = kind == Blockquote && !ctx.callout;
    }
    pub(super) fn inline_context(&self, sel: &Range<usize>, ctx: &mut FormatContext) {
        let mut first = true;
        for r in &self.rows[self.active.clone()] {
            let line = &self.text[r.clone()];
            let local = local_range(sel, r);
            if !sel.is_empty() && local.is_empty() {
                continue;
            }
            inline::context(line, local, ctx, first);
            first = false;
        }
    }
    pub(super) fn transform(
        &self,
        sel: &Range<usize>,
        action: FormatAction,
        is_inline: bool,
    ) -> Option<Patch> {
        let remove = !is_inline
            && self.nonempty().all(|s| {
                prefix(trim(s)).0 == action && (action != Blockquote || title(s).is_none())
            });
        let range = self.range();
        let mut value = String::new();
        let mut last = range.start;
        let mut selected = None::<Range<usize>>;
        let mut count = 0;
        for r in &self.rows[self.active.clone()] {
            let line = &self.text[r.clone()];
            let local = local_range(sel, r);
            let patch = if is_inline {
                if !sel.is_empty() && line[local.clone()].trim().is_empty() {
                    continue;
                }
                inline::toggle(line, local, action)
            } else {
                if self.active.len() > 1 && line.trim().is_empty() {
                    continue;
                }
                count += 1;
                change_prefix(line, local, action, remove, count)
            };
            value.push_str(&self.text[last..r.start]);
            let base = value.len();
            value.push_str(&patch.value);
            last = r.end;
            let mapped = base + patch.selected.start..base + patch.selected.end;
            selected.get_or_insert(mapped.clone()).end = mapped.end;
        }
        value.push_str(&self.text[last..range.end]);
        Some(Patch {
            range,
            value,
            selected: selected?,
        })
    }
    pub(super) fn callout(&self, nl: &str, sel: &Range<usize>) -> Patch {
        let rows = self.callout.clone().unwrap_or(self.active.clone());
        let range = self.rows[rows.start].start..self.rows[rows.end - 1].end;
        let mut value = String::new();
        let mut selected = 0..0;
        let mut body = false;
        if self.callout.is_none() {
            value.push_str("> [!note]");
            value.push_str(nl)
        }
        for i in rows.clone() {
            let r = &self.rows[i];
            let line = &self.text[r.clone()];
            let content = if self.callout.is_none() {
                line
            } else if i == rows.start {
                let heading = title(line).unwrap_or_default();
                if heading.is_empty() {
                    continue;
                }
                heading
            } else {
                prefix(trim(line)).1
            };
            if body {
                value.push_str(&self.text[self.rows[i - 1].end..r.start])
            }
            body = true;
            if self.callout.is_none() {
                value.push_str("> ")
            }
            let map = |pos: usize| {
                value.len() + pos.saturating_sub(r.end - content.len()).min(content.len())
            };
            if i == self.active.start {
                selected.start = map(sel.start)
            }
            if i + 1 == self.active.end {
                selected.end = map(sel.end)
            }
            value.push_str(content);
        }
        Patch {
            range,
            value,
            selected,
        }
    }
}

fn local_range(sel: &Range<usize>, row: &Range<usize>) -> Range<usize> {
    let local = |p: usize| p.clamp(row.start, row.end) - row.start;
    local(sel.start)..local(sel.end)
}

fn change_prefix(
    line: &str,
    sel: Range<usize>,
    action: FormatAction,
    remove: bool,
    count: usize,
) -> Patch {
    let raw = trim(line);
    let indent = &line[..line.len() - raw.len()];
    let (old, mut body) = prefix(raw);
    if action == Paragraph {
        while let (kind, rest) = prefix(trim(body))
            && kind != Paragraph
        {
            body = rest
        }
    } else if (action == Blockquote && !remove) || (action != Blockquote && old == Blockquote) {
        body = raw
    }
    let marker = if remove || action == Paragraph {
        String::new()
    } else {
        match action {
            Blockquote => "> ".into(),
            OrderedList => format!("{count}. "),
            TaskList => "- [ ] ".into(),
            UnorderedList => "- ".into(),
            _ => format!("{} ", "#".repeat(level(action) as usize)),
        }
    };
    let value = format!("{indent}{marker}{body}");
    let map = |p: usize| indent.len() + marker.len() + p.saturating_sub(line.len() - body.len());
    Patch {
        range: 0..line.len(),
        selected: map(sel.start)..map(sel.end),
        value,
    }
}
