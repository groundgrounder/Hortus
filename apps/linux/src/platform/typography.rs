// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 共享排版节奏、标题层级段距缩放、首段段前距归零与多级列表单调缩进栈（阅读态 + 编辑态复用）。

use crate::services::config_service::{FONT_SIZE_MAX, FONT_SIZE_MIN};
use gtk4::pango;
use gtk4::prelude::*;

pub const BASE_FONT_SIZE: f64 = 15.0;
pub const EDIT_TAB_STOP_COUNT: i32 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadingMetrics {
    pub scale: f64,
    pub weight: i32,
    pub line_height: f32,
    pub above_px: i32,
    pub below_px: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMarkerKind {
    Unordered,
    Ordered,
    Task { checked: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParsedListLine {
    pub quote_depth: usize,
    pub indent_cols: usize,
    pub indent_char_start: usize,
    pub indent_char_end: usize,
    pub marker_byte_start: usize,
    pub marker_char_start: usize,
    pub content_byte_start: usize,
    pub content_char_start: usize,
    pub kind: ListMarkerKind,
    pub is_reading_symbol: bool,
}

/// 按当前字号与是否内嵌卡片等比缩放像素段距（15.0px 为基线，内嵌卡片取 0.75×）。
pub fn scale_typography_px(base_px: i32, font_size: f64, embedded: bool) -> i32 {
    let clamped = font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let factor = (clamped / BASE_FONT_SIZE) * if embedded { 0.75 } else { 1.0 };
    (f64::from(base_px) * factor).round().max(0.0) as i32
}

/// 返回 H1–H6 在阅读态 / 编辑态下的字号缩放、字重、紧凑行高与自适应段距。
pub fn heading_metrics(
    level: u8,
    is_reading: bool,
    font_size: f64,
    embedded: bool,
) -> HeadingMetrics {
    let (scale, weight, line_height, base_above, base_below) = if is_reading {
        match level {
            1 => (1.78, 700, 1.20, 22, 16),
            2 => (1.36, 700, 1.26, 26, 9),
            3 => (1.18, 700, 1.32, 20, 7),
            4 => (1.08, 600, 1.36, 15, 5),
            5 => (1.02, 600, 1.40, 12, 4),
            _ => (0.98, 600, 1.40, 12, 4),
        }
    } else {
        match level {
            1 => (1.68, 700, 1.14, 18, 9),
            2 => (1.35, 700, 1.22, 22, 7),
            3 => (1.18, 700, 1.28, 16, 5),
            4 => (1.08, 600, 1.34, 12, 3),
            5 => (1.02, 600, 1.38, 8, 2),
            _ => (0.98, 600, 1.38, 8, 2),
        }
    };
    HeadingMetrics {
        scale,
        weight,
        line_height,
        above_px: scale_typography_px(base_above, font_size, embedded),
        below_px: scale_typography_px(base_below, font_size, embedded),
    }
}

pub fn reading_prose_below_px(font_size: f64, embedded: bool) -> i32 {
    scale_typography_px(10, font_size, embedded)
}

pub fn reading_list_below_px(font_size: f64, embedded: bool) -> i32 {
    scale_typography_px(5, font_size, embedded)
}

pub fn reading_quote_margins(font_size: f64, embedded: bool) -> (i32, i32, i32) {
    (
        18,
        scale_typography_px(4, font_size, embedded),
        scale_typography_px(6, font_size, embedded),
    )
}

pub fn reading_callout_margins(font_size: f64, embedded: bool) -> (i32, i32, i32, i32) {
    (
        16,
        12,
        scale_typography_px(4, font_size, embedded),
        scale_typography_px(5, font_size, embedded),
    )
}

/// 同步更新 `TextTagTable` 的标题与阅读态块级排版参数；编辑态严守 F03 绝不触碰任何左右边距。
pub fn apply_tag_table_typography(
    table: &gtk4::TextTagTable,
    is_reading: bool,
    font_size: f64,
    embedded: bool,
) {
    for level in 1u8..=6 {
        if let Some(tag) = table.lookup(&format!("h{level}")) {
            let m = heading_metrics(level, is_reading, font_size, embedded);
            tag.set_scale(m.scale);
            tag.set_weight(m.weight);
            tag.set_line_height(m.line_height);
            tag.set_pixels_above_lines(m.above_px);
            tag.set_pixels_below_lines(m.below_px);
        }
    }
    if is_reading {
        if let Some(tag) = table.lookup("quote_block") {
            let (left, above, below) = reading_quote_margins(font_size, embedded);
            tag.set_left_margin(left);
            tag.set_pixels_above_lines(above);
            tag.set_pixels_below_lines(below);
        }
        if let Some(tag) = table.lookup("callout_block") {
            let (left, right, above, below) = reading_callout_margins(font_size, embedded);
            tag.set_left_margin(left);
            tag.set_right_margin(right);
            tag.set_pixels_above_lines(above);
            tag.set_pixels_below_lines(below);
        }
    }
}

/// 将文档第 0 行（`offset == 0`）的段前距归零，并清理可能因首行回车而下移到第 1+ 行的残留标签。
pub fn sync_first_line_no_top_pad(buffer: &gtk4::TextBuffer) {
    let Some(tag) = buffer.tag_table().lookup("first_line_no_top_pad") else {
        return;
    };
    if buffer.char_count() <= 0 {
        return;
    }
    let start = buffer.start_iter();
    let mut line0_end = start;
    if !line0_end.ends_line() {
        let _ = line0_end.forward_to_line_end();
    }
    let mut scan = line0_end;
    if scan.has_tag(&tag) || scan.forward_to_tag_toggle(Some(&tag)) {
        let buf_end = buffer.end_iter();
        buffer.remove_tag(&tag, &line0_end, &buf_end);
    }
    if line0_end.offset() > start.offset() {
        buffer.apply_tag(&tag, &start, &line0_end);
    } else if !line0_end.is_end() {
        let mut next = start;
        let _ = next.forward_char();
        buffer.apply_tag(&tag, &start, &next);
    }
}

/// 构造随字号缩放的紧凑编辑态制表位数组（至少 16 级，每级约 `round(font_size * 1.55)` px）。
pub fn build_edit_tab_array(font_size: f64) -> pango::TabArray {
    let clamped = font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let step_px = (clamped * 1.55).round().max(12.0) as i32;
    let mut tabs = pango::TabArray::new(EDIT_TAB_STOP_COUNT, true);
    for idx in 0..EDIT_TAB_STOP_COUNT {
        tabs.set_tab(idx, pango::TabAlign::Left, (idx + 1) * step_px);
    }
    tabs
}

pub fn apply_edit_tab_stops(view: &gtk4::TextView, font_size: f64) {
    let tabs = build_edit_tab_array(font_size);
    view.set_tabs(&tabs);
}

/// 无序列表按嵌套层级循环的三个单标量/单 UTF-16/3 字节符号：`•` → `◦` → `▪`。
pub fn unordered_bullet_for_depth(depth: usize) -> char {
    match depth % 3 {
        0 => '•',
        1 => '◦',
        _ => '▪',
    }
}

/// 计算阅读态列表段落的 `(left_margin, negative_indent)`，内置 45% 窄窗保护防竖排单字。
pub fn reading_list_layout_metrics(
    font_size: f64,
    avail_w: f64,
    depth: usize,
    quote_extra: i32,
    marker_w: i32,
) -> (i32, i32) {
    let clamped_font = font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let safe_w = avail_w.max(120.0);
    let base_list_indent = (clamped_font * 1.15).round() as i32;
    let list_indent_step = (clamped_font * 1.45).round() as i32;
    let max_left = base_list_indent.max((safe_w * 0.45).round() as i32);
    let raw_left = quote_extra
        .saturating_add(base_list_indent)
        .saturating_add((depth.min(32) as i32).saturating_mul(list_indent_step));
    let left_margin = raw_left.min(max_left).max(0);
    let max_hang = (safe_w * 0.35).round() as i32;
    let hang = marker_w.max(0).min(max_hang);
    (left_margin, -hang)
}

/// 将编辑态测量得到的可见列表前缀宽度按 2px 步进量化，并施加 `<= 0.45 * col_w` 窄窗保护。
pub fn quantize_edit_hang_px(raw_px: i32, col_w: i32) -> i32 {
    let max_hang = (f64::from(col_w.max(120)) * 0.45).round() as i32;
    let clamped = raw_px.clamp(0, max_hang);
    if clamped == 0 {
        0
    } else {
        ((clamped + 1) / 2) * 2
    }
}

/// 使用 `TextView` 的真实 Pango 上下文测量前缀像素宽度（可选继承编辑态 `TabArray` 与任务字重）。
pub fn measure_prefix_width_px(
    view: &gtk4::TextView,
    prefix: &str,
    semibold_byte_span: Option<(usize, usize)>,
    use_view_tabs: bool,
) -> i32 {
    if prefix.is_empty() {
        return 0;
    }
    let layout = view.create_pango_layout(Some(prefix));
    if use_view_tabs && let Some(tabs) = view.tabs() {
        layout.set_tabs(Some(&tabs));
    }
    if let Some((start_b, end_b)) = semibold_byte_span
        && end_b > start_b
        && end_b <= prefix.len()
    {
        let attrs = pango::AttrList::new();
        let mut weight_attr = pango::AttrInt::new_weight(pango::Weight::Semibold);
        weight_attr.set_start_index(start_b as u32);
        weight_attr.set_end_index(end_b as u32);
        attrs.insert(weight_attr);
        layout.set_attributes(Some(&attrs));
    }
    let (_, logical) = layout.extents();
    (f64::from(logical.width()) / f64::from(pango::SCALE)).round() as i32
}

/// 提取行首引用前缀层数、引用后视觉缩进列数（`\t` 按 4 列展开）以及余下内容是否为空白。
pub fn inspect_line_quote_and_indent(line: &str) -> (usize, usize, bool) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut quote_depth = 0usize;
    loop {
        let mut scan = pos;
        while scan < len && bytes[scan] == b' ' {
            scan += 1;
        }
        if scan < len && bytes[scan] == b'>' {
            quote_depth += 1;
            pos = scan + 1;
            if pos < len && bytes[pos] == b' ' {
                pos += 1;
            }
            continue;
        }
        break;
    }
    let mut cols = 0usize;
    let mut indent_end = pos;
    while indent_end < len {
        match bytes[indent_end] {
            b' ' => {
                cols += 1;
                indent_end += 1;
            }
            b'\t' => {
                cols += 4 - (cols % 4);
                indent_end += 1;
            }
            _ => break,
        }
    }
    let is_blank = line[indent_end..].trim().is_empty();
    (quote_depth, cols, is_blank)
}

fn is_horizontal_rule_after_marker(marker: char, rest: &str) -> bool {
    if !matches!(marker, '-' | '*' | '_') {
        return false;
    }
    let mut count = 1usize;
    for ch in rest.chars() {
        if ch == marker {
            count += 1;
        } else if !matches!(ch, ' ' | '\t') {
            return false;
        }
    }
    count >= 3
}

/// 解析单行文本（不含末尾换行）是否为无序/有序/任务列表项，兼容引用块前缀 `> ` 与阅读态符号。
pub fn parse_list_line(line: &str) -> Option<ParsedListLine> {
    if line.is_empty() {
        return None;
    }
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let len = chars.len();
    let byte_of = |ci: usize| -> usize {
        if ci < len { chars[ci].0 } else { line.len() }
    };

    // 1. 跳过可选的引用前缀 `> `（支持多层 `> > `）
    let mut pos = 0usize;
    let mut quote_depth = 0usize;
    while pos < len {
        let mut scan = pos;
        while scan < len && chars[scan].1 == ' ' {
            scan += 1;
        }
        if scan < len && chars[scan].1 == '>' {
            quote_depth += 1;
            pos = scan + 1;
            if pos < len && chars[pos].1 == ' ' {
                pos += 1;
            }
            continue;
        }
        break;
    }

    // 2. 扫描行首缩进（空格与 Tab，Tab 按 4 列展开）
    let indent_char_start = pos;
    let mut indent_cols = 0usize;
    while pos < len {
        match chars[pos].1 {
            ' ' => {
                indent_cols += 1;
                pos += 1;
            }
            '\t' => {
                indent_cols += 4 - (indent_cols % 4);
                pos += 1;
            }
            _ => break,
        }
    }
    let indent_char_end = pos;
    if pos >= len {
        return None;
    }

    let marker_char_start = pos;
    let marker_byte_start = byte_of(marker_char_start);
    let first = chars[pos].1;

    // 3a. 阅读态任务符号 `☐ ` / `☑ `
    if matches!(first, '☐' | '☑') {
        let checked = first == '☑';
        let mut content_ci = pos + 1;
        if content_ci < len {
            if !matches!(chars[content_ci].1, ' ' | '\t') {
                return None;
            }
            while content_ci < len && matches!(chars[content_ci].1, ' ' | '\t') {
                content_ci += 1;
            }
        }
        return Some(ParsedListLine {
            quote_depth,
            indent_cols,
            indent_char_start,
            indent_char_end,
            marker_byte_start,
            marker_char_start,
            content_byte_start: byte_of(content_ci),
            content_char_start: content_ci,
            kind: ListMarkerKind::Task { checked },
            is_reading_symbol: true,
        });
    }

    // 3b. 阅读态无序符号 `• ` / `◦ ` / `▪ `
    if matches!(first, '•' | '◦' | '▪') {
        let mut content_ci = pos + 1;
        if content_ci >= len || !matches!(chars[content_ci].1, ' ' | '\t') {
            return None;
        }
        while content_ci < len && matches!(chars[content_ci].1, ' ' | '\t') {
            content_ci += 1;
        }
        return Some(ParsedListLine {
            quote_depth,
            indent_cols,
            indent_char_start,
            indent_char_end,
            marker_byte_start,
            marker_char_start,
            content_byte_start: byte_of(content_ci),
            content_char_start: content_ci,
            kind: ListMarkerKind::Unordered,
            is_reading_symbol: true,
        });
    }

    // 3c. Markdown 源码无序列表 `- ` / `* ` / `+ ` 及任务列表 `- [ ] ` / `- [x] `
    if matches!(first, '-' | '*' | '+')
        && pos + 1 < len
        && matches!(chars[pos + 1].1, ' ' | '\t')
    {
        if is_horizontal_rule_after_marker(first, &line[byte_of(pos + 1)..]) {
            return None;
        }
        let mut after_ws = pos + 1;
        while after_ws < len && matches!(chars[after_ws].1, ' ' | '\t') {
            after_ws += 1;
        }
        let is_task = after_ws + 3 <= len
            && chars[after_ws].1 == '['
            && matches!(chars[after_ws + 1].1, ' ' | 'x' | 'X')
            && chars[after_ws + 2].1 == ']'
            && (after_ws + 3 == len || matches!(chars[after_ws + 3].1, ' ' | '\t'));
        if is_task {
            let checked = chars[after_ws + 1].1 != ' ';
            let mut content_ci = after_ws + 3;
            while content_ci < len && matches!(chars[content_ci].1, ' ' | '\t') {
                content_ci += 1;
            }
            return Some(ParsedListLine {
                quote_depth,
                indent_cols,
                indent_char_start,
                indent_char_end,
                marker_byte_start,
                marker_char_start,
                content_byte_start: byte_of(content_ci),
                content_char_start: content_ci,
                kind: ListMarkerKind::Task { checked },
                is_reading_symbol: false,
            });
        }
        return Some(ParsedListLine {
            quote_depth,
            indent_cols,
            indent_char_start,
            indent_char_end,
            marker_byte_start,
            marker_char_start,
            content_byte_start: byte_of(after_ws),
            content_char_start: after_ws,
            kind: ListMarkerKind::Unordered,
            is_reading_symbol: false,
        });
    }

    // 3d. 有序列表 `1. ` / `10. ` / `2) `（1..=9 位数字）
    if first.is_ascii_digit() {
        let mut digit_end = pos;
        while digit_end < len && chars[digit_end].1.is_ascii_digit() && digit_end - pos < 9 {
            digit_end += 1;
        }
        if digit_end > pos
            && digit_end + 1 < len
            && matches!(chars[digit_end].1, '.' | ')')
            && matches!(chars[digit_end + 1].1, ' ' | '\t')
        {
            let mut content_ci = digit_end + 1;
            while content_ci < len && matches!(chars[content_ci].1, ' ' | '\t') {
                content_ci += 1;
            }
            return Some(ParsedListLine {
                quote_depth,
                indent_cols,
                indent_char_start,
                indent_char_end,
                marker_byte_start,
                marker_char_start,
                content_byte_start: byte_of(content_ci),
                content_char_start: content_ci,
                kind: ListMarkerKind::Ordered,
                is_reading_symbol: false,
            });
        }
    }

    None
}

/// 连续列表块内的单调缩进栈：对 2 空格、4 空格与 Tab 均产出稳定一致的 `depth = 0, 1, 2, ...`。
#[derive(Default, Debug)]
pub struct MonotonicListStack {
    indents: Vec<usize>,
    active_group: Option<usize>,
}

impl MonotonicListStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.indents.clear();
        self.active_group = None;
    }

    /// 喂入一行文本，返回 `Some((parsed, depth))`；若遇到代码块、非缩进正文或引用层变化则自动清栈。
    pub fn feed_line(
        &mut self,
        line: &str,
        in_protected_block: bool,
        external_group: Option<usize>,
    ) -> Option<(ParsedListLine, usize)> {
        if in_protected_block {
            self.reset();
            return None;
        }
        if let Some(parsed) = parse_list_line(line) {
            let group = external_group.unwrap_or(parsed.quote_depth);
            if self.active_group != Some(group) {
                self.indents.clear();
                self.active_group = Some(group);
            }
            while self
                .indents
                .last()
                .is_some_and(|&top| top > parsed.indent_cols)
            {
                self.indents.pop();
            }
            if self
                .indents
                .last()
                .is_none_or(|&top| top < parsed.indent_cols)
            {
                self.indents.push(parsed.indent_cols);
            }
            let depth = self.indents.len().saturating_sub(1);
            return Some((parsed, depth));
        }

        let (q_depth, indent_cols, is_blank) = inspect_line_quote_and_indent(line);
        if is_blank {
            // 宽松列表允许项间出现空行，暂不清空栈
            return None;
        }
        let group = external_group.unwrap_or(q_depth);
        if self.active_group != Some(group) || indent_cols == 0 {
            self.reset();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depths_for_lines(lines: &[&str]) -> Vec<Option<(ListMarkerKind, usize)>> {
        let mut stack = MonotonicListStack::new();
        lines
            .iter()
            .map(|l| stack.feed_line(l, false, None).map(|(p, d)| (p.kind, d)))
            .collect()
    }

    #[test]
    fn monotonic_stack_handles_two_space_four_space_and_tab_nesting() {
        // 2 空格嵌套
        let two_space = depths_for_lines(&[
            "- L0",
            "  - L1",
            "    - L2",
            "      - L3",
            "  - back to L1",
            "- back to L0",
        ]);
        assert_eq!(
            two_space,
            vec![
                Some((ListMarkerKind::Unordered, 0)),
                Some((ListMarkerKind::Unordered, 1)),
                Some((ListMarkerKind::Unordered, 2)),
                Some((ListMarkerKind::Unordered, 3)),
                Some((ListMarkerKind::Unordered, 1)),
                Some((ListMarkerKind::Unordered, 0)),
            ]
        );

        // 4 空格嵌套
        let four_space = depths_for_lines(&["- L0", "    - L1", "        - L2"]);
        assert_eq!(
            four_space,
            vec![
                Some((ListMarkerKind::Unordered, 0)),
                Some((ListMarkerKind::Unordered, 1)),
                Some((ListMarkerKind::Unordered, 2)),
            ]
        );

        // Tab 嵌套（按 4 列展开）
        let tabs = depths_for_lines(&["- L0", "\t- L1", "\t\t- L2", "\t- back L1"]);
        assert_eq!(
            tabs,
            vec![
                Some((ListMarkerKind::Unordered, 0)),
                Some((ListMarkerKind::Unordered, 1)),
                Some((ListMarkerKind::Unordered, 2)),
                Some((ListMarkerKind::Unordered, 1)),
            ]
        );

        // 循环符号 • → ◦ → ▪ → •
        assert_eq!(unordered_bullet_for_depth(0), '•');
        assert_eq!(unordered_bullet_for_depth(1), '◦');
        assert_eq!(unordered_bullet_for_depth(2), '▪');
        assert_eq!(unordered_bullet_for_depth(3), '•');
        assert_eq!('•'.len_utf8(), 3);
        assert_eq!('◦'.len_utf8(), 3);
        assert_eq!('▪'.len_utf8(), 3);
    }

    #[test]
    fn parse_list_line_covers_ordered_task_quote_reading_and_ignores_hr() {
        let q = parse_list_line(">   - [x] done").unwrap();
        assert_eq!(q.quote_depth, 1);
        assert_eq!(q.indent_cols, 2);
        assert_eq!(q.kind, ListMarkerKind::Task { checked: true });
        assert_eq!(&">   - [x] done"[q.content_byte_start..], "done");

        let ord = parse_list_line("  12. item").unwrap();
        assert_eq!(ord.kind, ListMarkerKind::Ordered);
        assert_eq!(&"  12. item"[ord.content_byte_start..], "item");

        let ord_paren = parse_list_line("2) item").unwrap();
        assert_eq!(ord_paren.kind, ListMarkerKind::Ordered);

        let reading_ul = parse_list_line("  • nested").unwrap();
        assert_eq!(reading_ul.kind, ListMarkerKind::Unordered);
        assert!(reading_ul.is_reading_symbol);
        assert_eq!(reading_ul.indent_char_start, 0);
        assert_eq!(reading_ul.indent_char_end, 2);

        let reading_task = parse_list_line("    ☐ todo").unwrap();
        assert_eq!(reading_task.kind, ListMarkerKind::Task { checked: false });
        assert!(reading_task.is_reading_symbol);

        assert!(parse_list_line("---").is_none());
        assert!(parse_list_line("- - -").is_none());
        assert!(parse_list_line("* * *").is_none());
        assert!(parse_list_line("plain text").is_none());
    }

    #[test]
    fn heading_metrics_scale_with_font_size_and_embedded_factor() {
        let r15 = heading_metrics(1, true, 15.0, false);
        assert!((r15.scale - 1.78).abs() < 1e-6);
        assert_eq!(r15.weight, 700);
        assert_eq!(r15.above_px, 22);
        assert_eq!(r15.below_px, 16);

        let r20 = heading_metrics(1, true, 20.0, false);
        assert!(r20.above_px > r15.above_px);
        assert!(r20.below_px > r15.below_px);

        let r15_emb = heading_metrics(1, true, 15.0, true);
        assert_eq!(r15_emb.above_px, 17);
        assert_eq!(r15_emb.below_px, 12);

        let e15 = heading_metrics(1, false, 15.0, false);
        assert!((e15.scale - 1.68).abs() < 1e-6);
        assert_eq!(e15.above_px, 18);
        assert_eq!(e15.below_px, 9);
    }

    #[test]
    fn reading_list_layout_metrics_respects_narrow_window_guard() {
        let (left_wide, hang_wide) = reading_list_layout_metrics(15.0, 920.0, 0, 0, 12);
        assert_eq!(left_wide, 17);
        assert_eq!(hang_wide, -12);

        let (left_d2, _) = reading_list_layout_metrics(15.0, 920.0, 2, 0, 12);
        assert_eq!(left_d2, 17 + 44);

        // 窄窗 260px 下深层嵌套受 45%（117px）上限保护，防竖排单字
        let (left_narrow, hang_narrow) = reading_list_layout_metrics(15.0, 260.0, 8, 0, 120);
        assert_eq!(left_narrow, 117);
        assert_eq!(hang_narrow, -91);
    }

    #[test]
    fn heading_spacing_scales_and_first_line_zero_top_pad_keeps_edit_h1_height_within_budget() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "heading_spacing_scales_and_first_line_zero_top_pad_keeps_edit_h1_height_within_budget",
            || {
                use crate::platform::style::{
                    create_edit_tag_table_for_font, create_reading_tag_table_for_font,
                    install_css, update_editor_font_size_css,
                };
                use gtk4::glib;

                install_css();
                let ctx = glib::MainContext::default();

                // 1. 验证阅读态与编辑态 H1–H6 字号缩放时段距单调增长
                let read_15 = create_reading_tag_table_for_font(15.0, false);
                let read_20 = create_reading_tag_table_for_font(20.0, false);
                let read_15_emb = create_reading_tag_table_for_font(15.0, true);
                for lvl in 1u8..=6 {
                    let name = format!("h{lvl}");
                    let t15 = read_15.lookup(&name).unwrap();
                    let t20 = read_20.lookup(&name).unwrap();
                    let temb = read_15_emb.lookup(&name).unwrap();
                    assert!(t20.pixels_above_lines() > t15.pixels_above_lines());
                    assert!(t20.pixels_below_lines() > t15.pixels_below_lines());
                    assert!(temb.pixels_above_lines() < t15.pixels_above_lines());
                }

                // 2. 在真实 GTK4 TextView 下校验多档字号首行 H1 高度 <= configured_px * 3.5 且首段段前距归零
                for font_size in [12.0f64, 15.0, 18.0, 22.0] {
                    update_editor_font_size_css(font_size);
                    let table = create_edit_tag_table_for_font(font_size);
                    let buffer = gtk4::TextBuffer::new(Some(&table));
                    buffer.set_text("# First Line Heading\n\n# Second Heading\n");
                    let h1 = table.lookup("h1").unwrap();
                    let l0_s = buffer.iter_at_line(0).unwrap();
                    let mut l0_e = l0_s;
                    let _ = l0_e.forward_to_line_end();
                    buffer.apply_tag(&h1, &l0_s, &l0_e);

                    let l2_s = buffer.iter_at_line(2).unwrap();
                    let mut l2_e = l2_s;
                    let _ = l2_e.forward_to_line_end();
                    buffer.apply_tag(&h1, &l2_s, &l2_e);
                    sync_first_line_no_top_pad(&buffer);

                    let first_tag = table.lookup("first_line_no_top_pad").unwrap();
                    assert!(buffer.start_iter().has_tag(&first_tag));
                    assert!(!buffer.iter_at_line(2).unwrap().has_tag(&first_tag));

                    let view = gtk4::TextView::builder()
                        .buffer(&buffer)
                        .wrap_mode(gtk4::WrapMode::WordChar)
                        .pixels_above_lines(0)
                        .pixels_below_lines(3)
                        .pixels_inside_wrap(2)
                        .build();
                    view.add_css_class("hortus-note-view");
                    let win = gtk4::Window::builder()
                        .default_width(800)
                        .default_height(400)
                        .child(&view)
                        .build();
                    win.present();
                    for _ in 0..30 {
                        while ctx.pending() {
                            ctx.iteration(false);
                        }
                        if view.is_mapped() && view.width() > 200 {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    let start = buffer.start_iter();
                    let (_, h_first) = view.line_yrange(&start);
                    let second = buffer.iter_at_line(2).unwrap();
                    let (_, h_second) = view.line_yrange(&second);
                    let max_allowed = (font_size * 3.5).round() as i32;
                    assert!(
                        h_first > 0 && h_first <= max_allowed,
                        "font={font_size}: first line H1 height {h_first}px exceeded {max_allowed}px"
                    );
                    assert!(
                        h_first < h_second,
                        "font={font_size}: expected line 0 H1 ({h_first}px) < line 2 H1 ({h_second}px)"
                    );

                    // 首行插入回车后，原首行下移至第 1 行时应自动清理残留 first_line_no_top_pad
                    let mut ins = buffer.start_iter();
                    buffer.insert(&mut ins, "\n");
                    sync_first_line_no_top_pad(&buffer);
                    assert!(buffer.start_iter().has_tag(&first_tag));
                    assert!(!buffer.iter_at_line(1).unwrap().has_tag(&first_tag));

                    win.close();
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                }
                update_editor_font_size_css(BASE_FONT_SIZE);
            },
        );
    }
}
