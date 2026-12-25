//! 原生文本的 UTF-16 增量镜像；全文转换、围栏扫描只由后台调用。
use std::io;
use std::sync::Arc;
mod attachments;
pub mod embeds;
pub mod format;
pub mod markdown;
pub mod math;
pub mod media;
pub mod outline;
pub mod reading;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentKind {
    Markdown,
    Mermaid,
    PlainText,
}

pub struct Document {
    units: Vec<u16>,
    revision: u64,
    cached_text: Option<(u64, Arc<str>)>,
    styles: Vec<markdown::Run>,
    analyzer: markdown::Analyzer,
    styled: bool,
    style_kind: DocumentKind,
    style_revision: u64,
    dirty_style: Option<std::ops::Range<usize>>,
    reading: reading::Cache,
    outline: Option<(u64, DocumentKind, Vec<outline::Heading>)>,
    #[cfg(feature = "test-hooks")]
    panic_reading: bool,
    #[cfg(any(test, feature = "test-hooks"))]
    last_format_window_units: usize,
}

impl Document {
    pub fn mermaid_ranges(text: &str) -> Vec<(u32, u64, u64)> {
        hortus_diagram::mermaid_blocks(text)
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let start = text[..block.fence_range.start].encode_utf16().count() as u64;
                let length = text[block.fence_range.clone()].encode_utf16().count() as u64;
                (index as u32 + 1, start, length)
            })
            .collect()
    }
    pub fn new(text: &str) -> Self {
        Self {
            units: text.encode_utf16().collect(),
            revision: 0,
            cached_text: Some((0, Arc::from(text))),
            styles: Vec::new(),
            analyzer: markdown::Analyzer::default(),
            styled: false,
            style_kind: DocumentKind::Markdown,
            style_revision: u64::MAX,
            dirty_style: None,
            reading: reading::Cache::default(),
            outline: None,
            #[cfg(feature = "test-hooks")]
            panic_reading: false,
            #[cfg(any(test, feature = "test-hooks"))]
            last_format_window_units: 0,
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// 内核异常后仅丢弃派生缓存，正文与修订号保持不变。
    pub fn invalidate_derived(&mut self) {
        self.cached_text = None;
        self.styles.clear();
        self.analyzer = markdown::Analyzer::default();
        self.styled = false;
        self.style_kind = DocumentKind::Markdown;
        self.style_revision = u64::MAX;
        self.dirty_style = None;
        self.reading = reading::Cache::default();
        self.outline = None;
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.last_format_window_units = 0;
        }
    }
    pub fn cached_text(&mut self) -> io::Result<Arc<str>> {
        if let Some((revision, text)) = &self.cached_text
            && *revision == self.revision
        {
            return Ok(text.clone());
        }
        let text: Arc<str> = Arc::from(String::from_utf16(&self.units).map_err(io::Error::other)?);
        self.cached_text = Some((self.revision, text.clone()));
        Ok(text)
    }
    pub fn format_context(
        &mut self,
        start_utf16: u64,
        end_utf16: u64,
    ) -> io::Result<format::FormatContext> {
        let (start, end) = selection_units(&self.units, start_utf16, end_utf16);
        let body_end = self.format_body_end();
        if start < body_end {
            self.record_format_window(0);
            return Ok(format::FormatContext {
                frontmatter: true,
                formatting_disabled: true,
                block_formatting_disabled: true,
                ..Default::default()
            });
        }
        let window = self.format_window(start, end)?;
        self.record_format_window(window.units);
        Ok(format::context(&window.text, window.start, window.end))
    }
    pub fn apply_format(
        &mut self,
        start_utf16: u64,
        end_utf16: u64,
        action: format::FormatAction,
    ) -> io::Result<format::FormatEdit> {
        let (start, end) = selection_units(&self.units, start_utf16, end_utf16);
        let body_end = self.format_body_end();
        if start < body_end {
            self.record_format_window(0);
            let start = start as u64;
            return Ok(format::FormatEdit {
                replace_start: start,
                replace_length: 0,
                replacement: String::new(),
                selection_start: start,
                selection_end: end as u64,
                changed: false,
            });
        }
        let window = self.format_window(start, end)?;
        self.record_format_window(window.units);
        let mut edit = format::apply_with_newline(
            &window.text,
            window.start,
            window.end,
            action,
            Some(window.newline),
        );
        let shift = |local: u64| window.origin_u16 + local.saturating_sub(window.prefix_u16);
        edit.replace_start = shift(edit.replace_start);
        edit.selection_start = shift(edit.selection_start);
        edit.selection_end = shift(edit.selection_end);
        Ok(edit)
    }
    #[cfg(any(test, feature = "test-hooks"))]
    fn record_format_window(&mut self, units: usize) {
        self.last_format_window_units = units;
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    fn record_format_window(&mut self, _units: usize) {}
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn last_format_window_units(&self) -> usize {
        self.last_format_window_units
    }
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn has_cached_text(&self) -> bool {
        self.cached_text.is_some()
    }
    fn format_body_end(&self) -> usize {
        frontmatter_end(&self.units)
    }
    fn format_window(&self, start: usize, end: usize) -> io::Result<FormatWindow> {
        let units = &self.units;
        let len = units.len();
        let first_start = line_start_units(units, start);
        let last_start = last_active_line_start(units, first_start, end);
        let active_end = line_end_units(units, last_start);
        let body_end = self.format_body_end();
        let lower = body_end.min(first_start);
        let mut win_start = first_start;
        let mut budget = FORMAT_WINDOW_LIMIT;
        while win_start > lower && budget > 0 {
            let previous = line_start_units(units, win_start - 1);
            let line = &units[previous..win_start];
            if is_blank_line(line) {
                break;
            }
            let width = win_start - previous;
            if width > budget {
                break;
            }
            win_start = previous;
            budget -= width;
        }
        let mut win_end = active_end;
        let mut budget = FORMAT_WINDOW_LIMIT;
        while win_end < len && budget > 0 {
            let next = line_end_units(units, win_end);
            let line = &units[win_end..next];
            if is_blank_line(line) {
                break;
            }
            let width = next - win_end;
            if width > budget {
                break;
            }
            win_end = next;
            budget -= width;
        }
        let context = scan_pre_context(units, body_end, win_start);
        let newline = if units
            .windows(2)
            .any(|pair| pair == [b'\r' as u16, b'\n' as u16])
        {
            "\r\n"
        } else {
            "\n"
        };
        let mut prefix = String::new();
        let mut suffix = String::new();
        if let Some(fence) = context.fence {
            let symbol = char::from(fence.symbol as u8);
            for _ in 0..fence.width {
                prefix.push(symbol);
            }
            let info = String::from_utf16(&units[fence.info_start..fence.info_end])
                .map_err(io::Error::other)?;
            if !info.is_empty() {
                prefix.push(' ');
                prefix.push_str(&info);
            }
            prefix.push_str(newline);
        } else {
            let closed_math = if context.math {
                match window_math(units, win_start, win_end) {
                    WindowMath::Closed => Some(true),
                    WindowMath::Interrupted => None,
                    WindowMath::Open => {
                        find_math_close_before_fence(units, win_end).then_some(false)
                    }
                }
            } else {
                None
            };
            if let Some(closes_inside) = closed_math {
                prefix.push_str("$$");
                prefix.push_str(newline);
                if !closes_inside {
                    suffix.push_str("$$");
                    suffix.push_str(newline);
                }
            } else {
                if win_start > 0 {
                    let previous = line_start_units(units, win_start - 1);
                    if is_blank_line(&units[previous..win_start]) {
                        prefix.push('x');
                        prefix.push_str(newline);
                        prefix.push_str(newline);
                    } else {
                        prefix.push('x');
                        prefix.push_str(newline);
                    }
                }
                if win_end < len {
                    push_boundary_suffix(units, win_end, newline, &mut suffix);
                }
            }
        }
        let slice = String::from_utf16(&units[win_start..win_end]).map_err(io::Error::other)?;
        let prefix_u16 = prefix.encode_utf16().count();
        let slice_u16 = win_end - win_start;
        let suffix_u16 = suffix.encode_utf16().count();
        let mut text = String::with_capacity(prefix.len() + slice.len() + suffix.len());
        text.push_str(&prefix);
        text.push_str(&slice);
        text.push_str(&suffix);
        Ok(FormatWindow {
            text,
            start: prefix_u16 as u64 + (start - win_start) as u64,
            end: prefix_u16 as u64 + (end - win_start) as u64,
            origin_u16: win_start as u64,
            prefix_u16: prefix_u16 as u64,
            units: prefix_u16 + slice_u16 + suffix_u16,
            newline,
        })
    }
    pub fn outline(&mut self, mmd: bool) -> io::Result<&[outline::Heading]> {
        self.outline_kind(if mmd {
            DocumentKind::Mermaid
        } else {
            DocumentKind::Markdown
        })
    }
    pub fn outline_kind(&mut self, kind: DocumentKind) -> io::Result<&[outline::Heading]> {
        if !self
            .outline
            .as_ref()
            .is_some_and(|(revision, mode, _)| *revision == self.revision && *mode == kind)
        {
            let headings = match kind {
                DocumentKind::Markdown => {
                    let text = self.cached_text()?;
                    outline::parse(&text)
                }
                DocumentKind::Mermaid | DocumentKind::PlainText => Vec::new(),
            };
            self.outline = Some((self.revision, kind, headings));
        }
        Ok(&self.outline.as_ref().unwrap().2)
    }
    pub fn reading(&mut self, mmd: bool) -> io::Result<reading::Model> {
        self.reading_kind(if mmd {
            DocumentKind::Mermaid
        } else {
            DocumentKind::Markdown
        })
    }
    pub fn reading_kind(&mut self, kind: DocumentKind) -> io::Result<reading::Model> {
        let text = self.cached_text()?;
        let model = self.reading.model_kind(&text, kind);
        #[cfg(feature = "test-hooks")]
        if std::mem::take(&mut self.panic_reading) {
            panic!("inject reading kernel panic after cache update");
        }
        Ok(model)
    }
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn inject_reading_panic(&mut self) {
        self.panic_reading = true;
    }
    pub fn replace(&mut self, start: usize, length: usize, replacement: &str) -> io::Result<u64> {
        let end = start
            .checked_add(length)
            .filter(|&end| end <= self.units.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "document.range_invalid"))?;
        if !is_utf16_boundary(&self.units, start) || !is_utf16_boundary(&self.units, end) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "document.range_invalid",
            ));
        }
        let inserted = replacement.encode_utf16().count();
        let delta = inserted as isize - length as isize;
        for run in &mut self.styles {
            if run.range.start >= end {
                run.range.start = run.range.start.saturating_add_signed(delta);
            } else if run.range.start > start {
                run.range.start = start;
            }
            if run.range.end >= end {
                run.range.end = run.range.end.saturating_add_signed(delta);
            } else if run.range.end > start {
                run.range.end = start;
            }
        }
        let dirty = start..start + inserted;
        self.dirty_style = Some(match self.dirty_style.take() {
            Some(old) => old.start.min(start)..old.end.saturating_add_signed(delta).max(dirty.end),
            None => dirty,
        });
        self.units.splice(start..end, replacement.encode_utf16());
        self.revision += 1;
        self.cached_text = None;
        Ok(self.revision)
    }
    pub fn text(&self) -> io::Result<String> {
        if let Some((revision, text)) = &self.cached_text
            && *revision == self.revision
        {
            return Ok(text.as_ref().to_owned());
        }
        String::from_utf16(&self.units).map_err(io::Error::other)
    }
    pub fn reset(&mut self, text: &str) {
        self.units = text.encode_utf16().collect();
        self.revision += 1;
        self.cached_text = Some((self.revision, Arc::from(text)));
        self.styles.clear();
        self.styled = false;
        self.style_revision = u64::MAX;
        self.dirty_style = None;
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.last_format_window_units = 0;
        }
    }
    pub fn is_style_current(&self, kind: DocumentKind, since: u64) -> bool {
        self.styled
            && self.style_kind == kind
            && self.style_revision == self.revision
            && since == self.style_revision
            && self.dirty_style.is_none()
    }
    /// 已有样式随文本变更平移；公共前后缀保持不动，仅返回需要覆盖的连续片段。
    pub fn style_changes(&mut self, since: u64, force: bool) -> io::Result<Vec<markdown::Run>> {
        self.style_changes_for_kind(DocumentKind::Markdown, since, force)
    }

    pub fn style_changes_for_kind(
        &mut self,
        kind: DocumentKind,
        since: u64,
        force: bool,
    ) -> io::Result<Vec<markdown::Run>> {
        if kind == DocumentKind::PlainText {
            self.styles.clear();
            self.styled = false;
            self.style_kind = kind;
            self.style_revision = self.revision;
            self.dirty_style = None;
            return Ok(Vec::new());
        }
        if !force && self.is_style_current(kind, since) {
            return Ok(Vec::new());
        }
        let force = force || since != self.style_revision || self.style_kind != kind;
        let text = self.cached_text()?;
        let next = self.analyzer.runs(&text);
        let mut changed_range = if force || !self.styled {
            0..self.units.len()
        } else {
            self.units.len()..0
        };
        if let Some(dirty) = &self.dirty_style {
            changed_range.start = changed_range.start.min(dirty.start);
            changed_range.end = changed_range.end.max(dirty.end.min(self.units.len()));
        }
        if self.styled && !force {
            // 先跳过完全相同的前后段，通常只有编辑段落需要逐边界比较。
            let prefix = self
                .styles
                .iter()
                .zip(&next)
                .take_while(|(old, new)| old == new)
                .count();
            let suffix = self.styles[prefix..]
                .iter()
                .rev()
                .zip(next[prefix..].iter().rev())
                .take_while(|(old, new)| old == new)
                .count();
            let limit = next
                .get(next.len() - suffix)
                .map_or(self.units.len(), |run| run.range.start);
            let mut position = prefix.checked_sub(1).map_or(0, |i| next[i].range.end);
            let (mut a, mut b) = (prefix, prefix);
            while position < limit {
                while a < self.styles.len() && self.styles[a].range.end <= position {
                    a += 1;
                }
                while b < next.len() && next[b].range.end <= position {
                    b += 1;
                }
                let old = self.styles.get(a);
                let new = next.get(b);
                let old_mask = old
                    .filter(|r| r.range.contains(&position))
                    .map_or(0, |r| r.mask);
                let new_mask = new
                    .filter(|r| r.range.contains(&position))
                    .map_or(0, |r| r.mask);
                let edge = |run: Option<&markdown::Run>| {
                    run.map_or(self.units.len(), |r| {
                        if r.range.start > position {
                            r.range.start
                        } else {
                            r.range.end
                        }
                    })
                };
                let end = edge(old).min(edge(new)).min(limit);
                if old_mask != new_mask {
                    changed_range.start = changed_range.start.min(position);
                    changed_range.end = changed_range.end.max(end);
                }
                position = end;
            }
        }
        let changed = if changed_range.start <= changed_range.end {
            // 段落属性需要覆盖完整段落，普通输入仍只触及当前行。
            while changed_range.start > 0 && self.units[changed_range.start - 1] != 10 {
                changed_range.start -= 1;
            }
            while changed_range.end < self.units.len() && self.units[changed_range.end] != 10 {
                changed_range.end += 1;
            }
            if changed_range.end < self.units.len() {
                changed_range.end += 1;
            }
            let first = next.partition_point(|run| run.range.end <= changed_range.start);
            let last = next.partition_point(|run| run.range.start < changed_range.end);
            next[first..last]
                .iter()
                .filter_map(|run| {
                    let range = run.range.start.max(changed_range.start)
                        ..run.range.end.min(changed_range.end);
                    (!range.is_empty()).then_some(markdown::Run {
                        range,
                        mask: run.mask,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        self.style_revision = self.revision;
        self.style_kind = kind;
        let previous = std::mem::replace(&mut self.styles, next);
        self.analyzer.recycle(previous, &self.styles);
        self.styled = true;
        self.dirty_style = None;
        Ok(changed)
    }
}

const FORMAT_WINDOW_LIMIT: usize = 65_536;

struct FormatWindow {
    text: String,
    start: u64,
    end: u64,
    origin_u16: u64,
    prefix_u16: u64,
    units: usize,
    newline: &'static str,
}

struct WindowFence {
    symbol: u16,
    width: usize,
    info_start: usize,
    info_end: usize,
}

struct PreContext {
    fence: Option<WindowFence>,
    math: bool,
}

fn selection_units(units: &[u16], start: u64, end: u64) -> (usize, usize) {
    let len = units.len();
    let clamp = |offset: u64| offset.min(len as u64) as usize;
    let low = clamp(start.min(end));
    let high = clamp(start.max(end));
    let floor = |mut index: usize| {
        if index > 0
            && index < len
            && (0xDC00..=0xDFFF).contains(&units[index])
            && (0xD800..=0xDBFF).contains(&units[index - 1])
        {
            index -= 1;
        }
        index
    };
    let ceil = |mut index: usize| {
        if index > 0
            && index < len
            && (0xDC00..=0xDFFF).contains(&units[index])
            && (0xD800..=0xDBFF).contains(&units[index - 1])
        {
            index += 1;
        }
        index
    };
    let mut begin = floor(low);
    let mut finish = if start == end {
        floor(high)
    } else {
        ceil(high)
    };
    let between = |index: usize| {
        index > 0 && index < len && units[index - 1] == b'\r' as u16 && units[index] == b'\n' as u16
    };
    if between(begin) {
        begin -= 1;
    }
    if between(finish) {
        finish = if start == end { begin } else { finish + 1 };
    }
    (begin, finish)
}

fn line_start_units(units: &[u16], position: usize) -> usize {
    let mut index = position.min(units.len());
    while index > 0 && units[index - 1] != b'\n' as u16 {
        index -= 1;
    }
    index
}

fn line_end_units(units: &[u16], start: usize) -> usize {
    let mut index = start.min(units.len());
    while index < units.len() && units[index] != b'\n' as u16 {
        index += 1;
    }
    if index < units.len() {
        index + 1
    } else {
        index
    }
}

fn last_active_line_start(units: &[u16], first_start: usize, end: usize) -> usize {
    if end == 0 {
        return first_start;
    }
    let start = if units.get(end - 1) == Some(&(b'\n' as u16)) {
        line_start_units(units, end - 1)
    } else {
        line_start_units(units, end)
    };
    start.max(first_start)
}

fn trim_ascii_units(mut line: &[u16]) -> &[u16] {
    let whitespace = |unit: u16| matches!(unit, 0x09 | 0x0A | 0x0D | 0x20);
    while line.first().is_some_and(|&unit| whitespace(unit)) {
        line = &line[1..];
    }
    while line.last().is_some_and(|&unit| whitespace(unit)) {
        line = &line[..line.len() - 1];
    }
    line
}

fn trim_end_ascii_units(mut line: &[u16]) -> &[u16] {
    let whitespace = |unit: u16| matches!(unit, 0x09 | 0x0A | 0x0D | 0x20);
    while line.last().is_some_and(|&unit| whitespace(unit)) {
        line = &line[..line.len() - 1];
    }
    line
}

fn is_blank_line(line: &[u16]) -> bool {
    trim_ascii_units(line).is_empty()
}

fn frontmatter_end(units: &[u16]) -> usize {
    let lf = b'\n' as u16;
    let has = |prefix: &[u16]| units.len() >= prefix.len() && units[..prefix.len()] == *prefix;
    if !has(&[b'-' as u16, b'-' as u16, b'-' as u16, lf])
        && !has(&[b'-' as u16, b'-' as u16, b'-' as u16, b'\r' as u16, lf])
    {
        return 0;
    }
    let mut position = 0;
    while position < units.len() && units[position] != lf {
        position += 1;
    }
    position = (position + 1).min(units.len());
    while position < units.len() {
        let end = line_end_units(units, position);
        let content = trim_end_ascii_units(&units[position..end]);
        if content == [b'-' as u16, b'-' as u16, b'-' as u16]
            || content == [b'.' as u16, b'.' as u16, b'.' as u16]
        {
            return end;
        }
        position = end;
    }
    0
}

fn container_start(line: &[u16]) -> Option<usize> {
    let mut index = 0;
    loop {
        let mut spaces = 0;
        while index < line.len() && line[index] == 0x20 && spaces < 4 {
            index += 1;
            spaces += 1;
        }
        if line.get(index) == Some(&0x09) || spaces >= 4 {
            return None;
        }
        if line.get(index) == Some(&(b'>' as u16)) {
            index += 1;
            if line.get(index) == Some(&0x20) {
                index += 1;
            }
            continue;
        }
        return Some(index);
    }
}

fn opening_fence(line: &[u16], line_start: usize) -> Option<WindowFence> {
    let base = container_start(line)?;
    let content = &line[base..];
    let symbol = *content.first()?;
    if symbol != b'`' as u16 && symbol != b'~' as u16 {
        return None;
    }
    let width = content.iter().take_while(|&&unit| unit == symbol).count();
    if width < 3 || (symbol == b'`' as u16 && content[width..].contains(&(b'`' as u16))) {
        return None;
    }
    let mut start = width;
    while start < content.len() && matches!(content[start], 0x09 | 0x20) {
        start += 1;
    }
    let mut end = content.len();
    while end > start && matches!(content[end - 1], 0x09 | 0x0A | 0x0D | 0x20) {
        end -= 1;
    }
    Some(WindowFence {
        symbol,
        width,
        info_start: line_start + base + start,
        info_end: line_start + base + end,
    })
}

fn closing_fence(line: &[u16], symbol: u16, width: usize) -> bool {
    let Some(base) = container_start(line) else {
        return false;
    };
    let content = &line[base..];
    let count = content.iter().take_while(|&&unit| unit == symbol).count();
    count >= width && trim_ascii_units(&content[count..]).is_empty()
}

fn is_math_delimiter(line: &[u16]) -> bool {
    trim_ascii_units(line) == [b'$' as u16, b'$' as u16]
}

fn scan_pre_context(units: &[u16], body_end: usize, limit: usize) -> PreContext {
    let mut fence: Option<WindowFence> = None;
    let mut math = false;
    let mut position = body_end;
    while position < limit {
        let end = line_end_units(units, position);
        let line = &units[position..end];
        if let Some(open) = fence.as_ref() {
            if closing_fence(line, open.symbol, open.width) {
                fence = None;
            }
        } else if let Some(open) = opening_fence(line, position) {
            math = false;
            fence = Some(open);
        } else if is_math_delimiter(line) {
            math = !math;
        }
        position = end;
    }
    PreContext { fence, math }
}

enum WindowMath {
    Closed,
    Interrupted,
    Open,
}

fn window_math(units: &[u16], start: usize, end: usize) -> WindowMath {
    let mut position = start;
    while position < end {
        let next = line_end_units(units, position);
        if next <= position {
            break;
        }
        let line = &units[position..next.min(end)];
        if opening_fence(line, position).is_some() {
            return WindowMath::Interrupted;
        }
        if is_math_delimiter(line) {
            return WindowMath::Closed;
        }
        position = next;
    }
    WindowMath::Open
}

fn find_math_close_before_fence(units: &[u16], from: usize) -> bool {
    let mut position = from;
    while position < units.len() {
        let end = line_end_units(units, position);
        if end <= position {
            break;
        }
        let line = &units[position..end];
        if opening_fence(line, position).is_some() {
            return false;
        }
        if is_math_delimiter(line) {
            return true;
        }
        position = end;
    }
    false
}

fn push_boundary_suffix(units: &[u16], win_end: usize, newline: &str, suffix: &mut String) {
    let next_end = line_end_units(units, win_end);
    let next_line = &units[win_end..next_end];
    if !is_blank_line(next_line) {
        suffix.push('x');
        suffix.push_str(newline);
        return;
    }
    let rest = if units.get(win_end) == Some(&(b'\n' as u16)) {
        Some(win_end + 1)
    } else if units.get(win_end) == Some(&(b'\r' as u16))
        && units.get(win_end + 1) == Some(&(b'\n' as u16))
    {
        Some(win_end + 2)
    } else {
        None
    };
    match rest {
        Some(rest) => {
            suffix.push_str(newline);
            let second_end = line_end_units(units, rest);
            if !is_blank_line(&units[rest..second_end]) {
                suffix.push('x');
            }
        }
        None => suffix.push(' '),
    }
}

fn is_utf16_boundary(units: &[u16], index: usize) -> bool {
    if index > units.len() {
        return false;
    }
    if index == 0 || index == units.len() {
        return true;
    }
    !((0xD800..=0xDBFF).contains(&units[index - 1]) && (0xDC00..=0xDFFF).contains(&units[index]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_ranges_include_surrogates_and_reject_out_of_bounds() {
        let mut document = Document::new("中😀文\n");
        document.replace(1, 2, "组合").unwrap();
        assert_eq!(document.text().unwrap(), "中组合文\n");
        assert!(document.replace(99, 0, "").is_err());
        assert_eq!(document.revision(), 1);
    }

    #[test]
    fn replace_rejects_splitting_utf16_surrogate_pair_without_corrupting_buffer() {
        let mut document = Document::new("a😀b\n");
        assert!(document.replace(2, 0, "x").is_err());
        assert!(document.replace(1, 1, "x").is_err());
        assert!(document.replace(2, 1, "x").is_err());
        assert_eq!(document.revision(), 0);
        assert_eq!(document.text().unwrap(), "a😀b\n");
        assert!(document.style_changes(u64::MAX, true).is_ok());
    }

    #[test]
    fn localized_format_window_matches_full_format_inside_fences_and_math() {
        use crate::format::FormatAction;
        let mut text = String::from("intro\n\n```mermaid\n\n");
        text.push_str(&"x".repeat(FORMAT_WINDOW_LIMIT * 2));
        text.push_str("\n\nflowchart TD\n    A --> B\n```\n\ntail paragraph\n\n$$\n\n");
        text.push_str(&"y".repeat(FORMAT_WINDOW_LIMIT * 2));
        text.push_str("\n\n$x$\n$$\n\nend paragraph\n");
        let mut document = Document::new(&text);
        let utf16 = |needle: &str| {
            let byte = text.find(needle).unwrap();
            (byte, byte + needle.len())
        };
        for needle in ["flowchart TD", "$x$", "tail paragraph", "end paragraph"] {
            let (start, end) = utf16(needle);
            let start = start as u64;
            let end = end as u64;
            assert_eq!(
                document.format_context(start, end).unwrap(),
                format::context(&text, start, end),
                "{needle}"
            );
            for action in [
                FormatAction::Bold,
                FormatAction::Paragraph,
                FormatAction::BlockMath,
                FormatAction::CodeBlock,
                FormatAction::Callout,
                FormatAction::Table,
            ] {
                assert_eq!(
                    document.apply_format(start, end, action).unwrap(),
                    format::apply(&text, start, end, action),
                    "{needle} {action:?}"
                );
            }
            assert!(document.last_format_window_units() < 80_000);
        }
        let frontmatter = "---\nx: y\n---\n\nbody **bold**\n";
        let mut document = Document::new(frontmatter);
        let context = document.format_context(0, 0).unwrap();
        assert!(context.frontmatter && context.formatting_disabled);
        assert_eq!(
            document.apply_format(0, 0, FormatAction::Bold).unwrap(),
            format::apply(frontmatter, 0, 0, FormatAction::Bold)
        );
        assert_eq!(document.last_format_window_units(), 0);
    }
}
