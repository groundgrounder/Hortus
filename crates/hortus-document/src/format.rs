//! 原生编辑器共用的格式变换。内部用 UTF-8 字节范围，边界统一转为 UTF-16。
use crate::markdown;
use FormatAction::*;
use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatAction {
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    Heading5,
    Heading6,
    Bold,
    Italic,
    Strikethrough,
    Highlight,
    InlineCode,
    InlineMath,
    Link,
    Wikilink,
    UnorderedList,
    OrderedList,
    TaskList,
    Blockquote,
    Callout,
    CodeBlock,
    BlockMath,
    Table,
    Diagram,
    HorizontalRule,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct FormatContext {
    pub heading_level: u8,
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub highlight: bool,
    pub inline_code: bool,
    pub inline_math: bool,
    pub link: bool,
    pub wikilink: bool,
    pub unordered_list: bool,
    pub ordered_list: bool,
    pub task_list: bool,
    pub blockquote: bool,
    pub callout: bool,
    pub code_block: bool,
    pub math_block: bool,
    pub table: bool,
    pub diagram: bool,
    pub frontmatter: bool,
    pub formatting_disabled: bool,
    pub block_formatting_disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatEdit {
    pub replace_start: u64,
    pub replace_length: u64,
    pub replacement: String,
    pub selection_start: u64,
    pub selection_end: u64,
    pub changed: bool,
}

mod inline;
mod lines;
use lines::Lines;

fn units(s: &str) -> u64 {
    s.encode_utf16().count() as u64
}

fn byte(text: &str, offset: u64, ceil: bool) -> usize {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n == offset {
            return i;
        }
        n += c.len_utf16() as u64;
        if n > offset {
            return if ceil { i + c.len_utf8() } else { i };
        }
    }
    text.len()
}

fn starts_opening_fence(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut index = 0;
    loop {
        let mut spaces = 0;
        while index < bytes.len() && bytes[index] == b' ' && spaces < 4 {
            index += 1;
            spaces += 1;
        }
        if bytes.get(index) == Some(&b'\t') || spaces >= 4 {
            return false;
        }
        if bytes.get(index) == Some(&b'>') {
            index += 1;
            if bytes.get(index) == Some(&b' ') {
                index += 1;
            }
            continue;
        }
        break;
    }
    let content = &bytes[index..];
    let symbol = match content.first() {
        Some(&symbol) if symbol == b'`' || symbol == b'~' => symbol,
        _ => return false,
    };
    let width = content.iter().take_while(|&&unit| unit == symbol).count();
    width >= 3 && (symbol != b'`' || !content[width..].contains(&b'`'))
}

fn selection(text: &str, a: u64, b: u64) -> Range<usize> {
    let mut start = byte(text, a.min(b), false);
    let mut end = byte(text, a.max(b), a != b);
    // CRLF 是不可分割的换行。
    let between = |i| text[..i].ends_with('\r') && text[i..].starts_with('\n');
    if between(start) {
        start -= 1;
    }
    if between(end) {
        end = if a == b { start } else { end + 1 };
    }
    start..end
}

// 选区相对于替换字符串。直到最后一步才裁掉公共首尾。
struct Patch {
    range: Range<usize>,
    value: String,
    selected: Range<usize>,
}
impl Patch {
    fn edit(self, text: &str) -> FormatEdit {
        let old = &text[self.range.clone()];
        let base = units(&text[..self.range.start]);
        let pos = |p| base + units(&self.value[..p]);
        let common = old
            .chars()
            .zip(self.value.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let tail = old[common..]
            .chars()
            .rev()
            .zip(self.value[common..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        FormatEdit {
            replace_start: base + units(&old[..common]),
            replace_length: units(&old[common..old.len() - tail]),
            replacement: self.value[common..self.value.len() - tail].to_owned(),
            selection_start: pos(self.selected.start),
            selection_end: pos(self.selected.end),
            changed: old != self.value,
        }
    }
}

const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_MATH)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

fn inspect(text: &str, sel: &Range<usize>, lines: &Lines) -> FormatContext {
    let body = markdown::body_start(text);
    let mut ctx = FormatContext {
        frontmatter: sel.start < body,
        ..Default::default()
    };
    let touched = lines.range();
    let mut fences = Vec::new();
    for (ev, r) in Parser::new_ext(&text[body..], OPTIONS).into_offset_iter() {
        let range = r.start + body..r.end + body;
        if range.start > touched.end {
            break;
        }
        if let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) = &ev {
            fences.push(range.clone());
        }
        if range.end <= touched.start {
            // 未闭合围栏也覆盖文末空行。
            if range.end != text.len() || !text.ends_with('\n') {
                continue;
            }
            let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) = &ev else {
                continue;
            };
            let source = &text[range.clone()];
            let ticks = source.trim_start().chars().next().unwrap_or('`');
            let width = source
                .trim_start()
                .chars()
                .take_while(|&c| c == ticks)
                .count();
            if source
                .lines()
                .skip(1)
                .last()
                .is_some_and(|l| l.trim().len() >= width && l.trim().trim_matches(ticks).is_empty())
            {
                continue;
            }
        }
        match ev {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                // 孤立的四个波浪号同时是空删除线，仅在正中光标处允许二次点击。
                if sel.is_empty()
                    && sel.start == range.start + 2
                    && text[range.clone()].trim_end() == "~~~~"
                {
                    continue;
                }
                ctx.code_block = true;
                ctx.diagram |= info
                    .split_whitespace()
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("mermaid"));
            }
            Event::Start(Tag::Table(_)) => ctx.table = true,
            _ => {}
        }
    }
    // pulldown 不发出跨空段的 DisplayMath 事件（包括刚插入的空模板）。
    let mut fences = fences.into_iter().peekable();
    let mut opening = None;
    let mut start = body;
    for row in markdown::split_lines_inclusive(&text[body..]) {
        if start > touched.end && opening.is_none() {
            break;
        }
        let end = start + row.len();
        if start > touched.end && opening.is_some() && starts_opening_fence(row) {
            break;
        }
        while fences.peek().is_some_and(|f| f.end <= start) {
            fences.next();
        }
        if fences.peek().is_some_and(|f| f.start < end) {
            opening = None;
        } else {
            let line = row.trim();
            if line == "$$" {
                if let Some(first) = opening.take() {
                    ctx.math_block |= first <= touched.end && end > touched.start;
                } else {
                    opening = Some(start)
                }
            } else if line.starts_with("$$") && line.ends_with("$$") && line.len() >= 4 {
                ctx.math_block |= start <= touched.end && end > touched.start;
            }
        }
        start = end;
    }
    ctx.formatting_disabled = ctx.frontmatter || ctx.code_block || ctx.math_block;
    ctx.block_formatting_disabled = ctx.formatting_disabled || ctx.table;
    ctx
}

pub fn context(text: &str, start: u64, end: u64) -> FormatContext {
    let sel = selection(text, start, end);
    let lines = Lines::new(text, &sel);
    let mut ctx = inspect(text, &sel, &lines);
    if !ctx.formatting_disabled {
        lines.context(&mut ctx);
        lines.inline_context(&sel, &mut ctx);
    }
    ctx
}

pub fn apply(text: &str, start: u64, end: u64, action: FormatAction) -> FormatEdit {
    apply_with_newline(text, start, end, action, None)
}

pub(crate) fn apply_with_newline(
    text: &str,
    start: u64,
    end: u64,
    action: FormatAction,
    newline: Option<&'static str>,
) -> FormatEdit {
    let sel = selection(text, start, end);
    let lines = Lines::new(text, &sel);
    let ctx = inspect(text, &sel, &lines);
    let newline = newline.unwrap_or(if text.contains("\r\n") { "\r\n" } else { "\n" });
    let patch = if ctx.formatting_disabled {
        None
    } else if inline::markers(action).is_some() {
        lines.transform(&sel, action, true)
    } else if ctx.block_formatting_disabled {
        None
    } else {
        match action {
            Callout => Some(lines.callout(newline, &sel)),
            CodeBlock | BlockMath | Diagram | Table | HorizontalRule => {
                Some(block(text, sel.clone(), action, newline))
            }
            _ => lines.transform(&sel, action, false),
        }
    };
    if let Some(p) = patch
        && text[p.range.clone()] != p.value
    {
        return p.edit(text);
    }
    let start = units(&text[..sel.start]);
    FormatEdit {
        replace_start: start,
        replace_length: 0,
        replacement: String::new(),
        selection_start: start,
        selection_end: units(&text[..sel.end]),
        changed: false,
    }
}

fn fence(body: &str, min: usize) -> String {
    let longest = body
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    "`".repeat(min.max(longest + 1))
}

fn block(text: &str, range: Range<usize>, action: FormatAction, nl: &str) -> Patch {
    let before = &text[..range.start];
    let after = &text[range.end..];
    let body = &text[range.clone()];
    let blank = matches!(action, Table | Diagram | HorizontalRule);
    let mut value = String::new();
    if !before.is_empty() {
        if !before.ends_with('\n') {
            value.push_str(nl)
        }
        if blank
            && !before
                .strip_suffix('\n')
                .unwrap_or(before)
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .trim()
                .is_empty()
        {
            value.push_str(nl)
        }
    }
    let base = value.len();
    let selected = match action {
        Table => {
            value.push_str(&format!("|  |  |{nl}| --- | --- |{nl}|  |  |"));
            base + 2..base + 2
        }
        Diagram => {
            value.push_str(&format!("```mermaid{nl}flowchart TD{nl}    "));
            let start = value.len();
            value.push_str("A --> B");
            let end = value.len();
            value.push_str(nl);
            value.push_str("```");
            start..end
        }
        HorizontalRule => {
            value.push_str("---");
            value.push_str(nl);
            value.len()..value.len()
        }
        _ => {
            let delimiter = if action == CodeBlock {
                fence(body, 3)
            } else {
                "$$".to_owned()
            };
            value.push_str(&delimiter);
            let lang = value.len();
            value.push_str(nl);
            let start = value.len();
            value.push_str(body);
            let end = value.len();
            if !body.ends_with('\n') {
                value.push_str(nl)
            }
            value.push_str(&delimiter);
            if action == CodeBlock && !body.is_empty() {
                lang..lang
            } else {
                start..end
            }
        }
    };
    if !after.is_empty() {
        let next = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'));
        if next.is_none() && action != HorizontalRule {
            value.push_str(nl)
        }
        if blank
            && !next
                .unwrap_or(after)
                .split('\n')
                .next()
                .unwrap_or_default()
                .trim()
                .is_empty()
            && !(action == HorizontalRule && next.is_some())
        {
            value.push_str(nl)
        }
    }
    Patch {
        range,
        value,
        selected,
    }
}
