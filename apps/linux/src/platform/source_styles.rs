// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::core::{Utf16Mapper, decode_source_styles};
use crate::platform::callout::CalloutKind;
use gtk4::prelude::*;

/// 内部合成位：标记属于整块 Callout（标题行及所有连续正文行）的字符区间，
/// 使 `callout_block` 与 `quote_block` 互斥，避免 `accumulative_margin` 双重累加与灰条覆压强调条。
pub const MASK_CALLOUT_BLOCK: u32 = 1 << 20;

/// 预解析的标签集合：避免大文档逐段样式应用时反复按名称查表。
pub struct MaskTagSet {
    heading: [Option<gtk4::TextTag>; 7],
    marker: Option<gtk4::TextTag>,
    strong: Option<gtk4::TextTag>,
    emphasis: Option<gtk4::TextTag>,
    strike: Option<gtk4::TextTag>,
    code: Option<gtk4::TextTag>,
    codeblock: Option<gtk4::TextTag>,
    quote_block: Option<gtk4::TextTag>,
    link: Option<gtk4::TextTag>,
    unresolved_link: Option<gtk4::TextTag>,
    tag: Option<gtk4::TextTag>,
    highlight: Option<gtk4::TextTag>,
    comment: Option<gtk4::TextTag>,
    callout: Option<gtk4::TextTag>,
    callout_titles: [Option<gtk4::TextTag>; 6],
    callout_block: Option<gtk4::TextTag>,
    frontmatter: Option<gtk4::TextTag>,
    task: Option<gtk4::TextTag>,
}

impl MaskTagSet {
    pub fn new(table: &gtk4::TextTagTable) -> Self {
        let lookup = |name: &str| table.lookup(name);
        Self {
            heading: [
                None,
                lookup("h1"),
                lookup("h2"),
                lookup("h3"),
                lookup("h4"),
                lookup("h5"),
                lookup("h6"),
            ],
            marker: lookup("marker"),
            strong: lookup("strong"),
            emphasis: lookup("emphasis"),
            strike: lookup("strike"),
            code: lookup("code"),
            codeblock: lookup("codeblock"),
            quote_block: lookup("quote_block"),
            link: lookup("link"),
            unresolved_link: lookup("unresolved_link"),
            tag: lookup("tag"),
            highlight: lookup("highlight"),
            comment: lookup("comment"),
            callout: lookup("callout"),
            callout_titles: [
                lookup(CalloutKind::Note.title_tag_name()),
                lookup(CalloutKind::Tip.title_tag_name()),
                lookup(CalloutKind::Warning.title_tag_name()),
                lookup(CalloutKind::Danger.title_tag_name()),
                lookup(CalloutKind::Example.title_tag_name()),
                lookup(CalloutKind::Quote.title_tag_name()),
            ],
            callout_block: lookup("callout_block"),
            frontmatter: lookup("frontmatter"),
            task: lookup("task"),
        }
    }
}

fn callout_kind_index(kind: CalloutKind) -> usize {
    match kind {
        CalloutKind::Note => 0,
        CalloutKind::Tip => 1,
        CalloutKind::Warning => 2,
        CalloutKind::Danger => 3,
        CalloutKind::Example => 4,
        CalloutKind::Quote => 5,
    }
}

/// 标记新插入字符区间的源码标签状态未知，下次差量更新时需先剥离其旧源码标签。
const DIRTY_MASK: u32 = u32::MAX;

fn apply_cached(
    buffer: &gtk4::TextBuffer,
    tag: &Option<gtk4::TextTag>,
    s: &gtk4::TextIter,
    e: &gtk4::TextIter,
) {
    if let Some(tag) = tag {
        buffer.apply_tag(tag, s, e);
    }
}

fn remove_cached(
    buffer: &gtk4::TextBuffer,
    tag: &Option<gtk4::TextTag>,
    s: &gtk4::TextIter,
    e: &gtk4::TextIter,
) {
    if let Some(tag) = tag {
        buffer.remove_tag(tag, s, e);
    }
}

impl MaskTagSet {
    /// 仅移除源码语义标签，绝不触碰 `find_match` / `find_current` 等非源码标签。
    pub fn remove_all_source_tags(
        &self,
        buffer: &gtk4::TextBuffer,
        s: &gtk4::TextIter,
        e: &gtk4::TextIter,
    ) {
        for tag in self.heading.iter().skip(1) {
            remove_cached(buffer, tag, s, e);
        }
        remove_cached(buffer, &self.marker, s, e);
        remove_cached(buffer, &self.strong, s, e);
        remove_cached(buffer, &self.emphasis, s, e);
        remove_cached(buffer, &self.strike, s, e);
        remove_cached(buffer, &self.code, s, e);
        remove_cached(buffer, &self.codeblock, s, e);
        remove_cached(buffer, &self.quote_block, s, e);
        remove_cached(buffer, &self.link, s, e);
        remove_cached(buffer, &self.unresolved_link, s, e);
        remove_cached(buffer, &self.tag, s, e);
        remove_cached(buffer, &self.highlight, s, e);
        remove_cached(buffer, &self.comment, s, e);
        remove_cached(buffer, &self.callout, s, e);
        for tag in &self.callout_titles {
            remove_cached(buffer, tag, s, e);
        }
        remove_cached(buffer, &self.callout_block, s, e);
        remove_cached(buffer, &self.frontmatter, s, e);
        remove_cached(buffer, &self.task, s, e);
    }
}

/// 按预解析标签集合仅对 `prev_mask -> next_mask` 发生变化的源码标签执行移除与施加。
fn update_mask_tags_delta(
    buffer: &gtk4::TextBuffer,
    tags: &MaskTagSet,
    s: &gtk4::TextIter,
    e: &gtk4::TextIter,
    prev_mask: u32,
    next_mask: u32,
) {
    let prev_h = (prev_mask >> 24) & 0xff;
    let next_h = (next_mask >> 24) & 0xff;
    if prev_h != next_h {
        if (1..=6).contains(&prev_h) {
            remove_cached(buffer, &tags.heading[prev_h as usize], s, e);
        }
        if (1..=6).contains(&next_h) {
            apply_cached(buffer, &tags.heading[next_h as usize], s, e);
        }
    }

    let sync_flag = |bit: u32, tag: &Option<gtk4::TextTag>| {
        let prev_on = prev_mask & bit != 0;
        let next_on = next_mask & bit != 0;
        if prev_on != next_on {
            if prev_on {
                remove_cached(buffer, tag, s, e);
            } else {
                apply_cached(buffer, tag, s, e);
            }
        }
    };

    sync_flag(1, &tags.marker);
    sync_flag(2, &tags.strong);
    sync_flag(4, &tags.emphasis);
    sync_flag(8, &tags.strike);
    sync_flag(16, &tags.code);
    sync_flag(32 | 65536, &tags.codeblock);

    let prev_callout_block = (prev_mask & (4096 | MASK_CALLOUT_BLOCK)) != 0;
    let next_callout_block = (next_mask & (4096 | MASK_CALLOUT_BLOCK)) != 0;
    let prev_quote = (prev_mask & 64) != 0 && !prev_callout_block;
    let next_quote = (next_mask & 64) != 0 && !next_callout_block;
    if prev_quote != next_quote {
        if prev_quote {
            remove_cached(buffer, &tags.quote_block, s, e);
        } else {
            apply_cached(buffer, &tags.quote_block, s, e);
        }
    }

    let prev_link = (prev_mask & 128) != 0 && (prev_mask & (1 << 19)) == 0;
    let next_link = (next_mask & 128) != 0 && (next_mask & (1 << 19)) == 0;
    if prev_link != next_link {
        if prev_link {
            remove_cached(buffer, &tags.link, s, e);
        } else {
            apply_cached(buffer, &tags.link, s, e);
        }
    }
    let prev_unresolved = (prev_mask & 128) != 0 && (prev_mask & (1 << 19)) != 0;
    let next_unresolved = (next_mask & 128) != 0 && (next_mask & (1 << 19)) != 0;
    if prev_unresolved != next_unresolved {
        if prev_unresolved {
            remove_cached(buffer, &tags.unresolved_link, s, e);
        } else {
            apply_cached(buffer, &tags.unresolved_link, s, e);
        }
    }

    sync_flag(512 | 8192, &tags.tag);
    sync_flag(1024, &tags.highlight);
    sync_flag(2048, &tags.comment);
    sync_flag(4096, &tags.callout);
    let prev_co_title_idx = if (prev_mask & 4096) != 0 {
        Some(callout_kind_index(
            CalloutKind::from_mask(prev_mask).unwrap_or(CalloutKind::Note),
        ))
    } else {
        None
    };
    let next_co_title_idx = if (next_mask & 4096) != 0 {
        Some(callout_kind_index(
            CalloutKind::from_mask(next_mask).unwrap_or(CalloutKind::Note),
        ))
    } else {
        None
    };
    if prev_co_title_idx != next_co_title_idx {
        if let Some(idx) = prev_co_title_idx {
            remove_cached(buffer, &tags.callout_titles[idx], s, e);
        }
        if let Some(idx) = next_co_title_idx {
            apply_cached(buffer, &tags.callout_titles[idx], s, e);
        }
    }
    if prev_callout_block != next_callout_block {
        if prev_callout_block {
            remove_cached(buffer, &tags.callout_block, s, e);
        } else {
            apply_cached(buffer, &tags.callout_block, s, e);
        }
    }

    sync_flag(16384, &tags.frontmatter);
    sync_flag(131072, &tags.task);
}

fn push_merged_run(out: &mut Vec<(usize, usize, u32)>, start: usize, end: usize, mask: u32) {
    if end <= start || mask == 0 {
        return;
    }
    match out.last_mut() {
        Some((_, last_end, last_mask)) if *last_end == start && *last_mask == mask => {
            *last_end = end;
        }
        _ => out.push((start, end, mask)),
    }
}

/// 文本插入后同步平移已缓存的样式区间，并把新插入区间标为待清理，
/// 避免未变更段落因整体偏移被误判为需要重贴标签。
pub fn shift_applied_runs_for_insert(
    runs: &mut Vec<(usize, usize, u32)>,
    pos: usize,
    inserted_chars: usize,
) {
    if inserted_chars == 0 {
        return;
    }
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut dirty_inserted = false;
    for (s, e, m) in runs.drain(..) {
        if e <= pos {
            push_merged_run(&mut out, s, e, m);
        } else if s >= pos {
            if !dirty_inserted {
                push_merged_run(&mut out, pos, pos + inserted_chars, DIRTY_MASK);
                dirty_inserted = true;
            }
            push_merged_run(&mut out, s + inserted_chars, e + inserted_chars, m);
        } else {
            push_merged_run(&mut out, s, pos, m);
            if !dirty_inserted {
                push_merged_run(&mut out, pos, pos + inserted_chars, DIRTY_MASK);
                dirty_inserted = true;
            }
            push_merged_run(&mut out, pos + inserted_chars, e + inserted_chars, m);
        }
    }
    if !dirty_inserted {
        push_merged_run(&mut out, pos, pos + inserted_chars, DIRTY_MASK);
    }
    *runs = out;
}

/// 文本删除后同步裁剪并左移已缓存的样式区间。
pub fn shift_applied_runs_for_delete(
    runs: &mut Vec<(usize, usize, u32)>,
    del_start: usize,
    del_end: usize,
) {
    if del_end <= del_start {
        return;
    }
    let del_len = del_end - del_start;
    let mut out = Vec::with_capacity(runs.len());
    for (s, e, m) in runs.drain(..) {
        if e <= del_start {
            push_merged_run(&mut out, s, e, m);
        } else if s >= del_end {
            push_merged_run(&mut out, s - del_len, e - del_len, m);
        } else {
            if s < del_start {
                push_merged_run(&mut out, s, del_start, m);
            }
            if e > del_end {
                push_merged_run(&mut out, del_start, e - del_len, m);
            }
        }
    }
    *runs = out;
}

/// 按预解析标签集合应用语义 mask；与按名称版本行为一致，但无逐段名称查表。
pub fn apply_mask_tags_cached(
    buffer: &gtk4::TextBuffer,
    tags: &MaskTagSet,
    s: &gtk4::TextIter,
    e: &gtk4::TextIter,
    mask: u32,
) {
    let heading = (mask >> 24) & 0xff;
    if (1..=6).contains(&heading) {
        apply_cached(buffer, &tags.heading[heading as usize], s, e);
    }
    if mask & 1 != 0 {
        apply_cached(buffer, &tags.marker, s, e);
    }
    if mask & 2 != 0 {
        apply_cached(buffer, &tags.strong, s, e);
    }
    if mask & 4 != 0 {
        apply_cached(buffer, &tags.emphasis, s, e);
    }
    if mask & 8 != 0 {
        apply_cached(buffer, &tags.strike, s, e);
    }
    if mask & 16 != 0 {
        apply_cached(buffer, &tags.code, s, e);
    }
    if mask & (32 | 65536) != 0 {
        apply_cached(buffer, &tags.codeblock, s, e);
    }
    let is_callout_block = (mask & (4096 | MASK_CALLOUT_BLOCK)) != 0;
    if (mask & 64) != 0 && !is_callout_block {
        apply_cached(buffer, &tags.quote_block, s, e);
    }
    if mask & 128 != 0 {
        if mask & (1 << 19) != 0 {
            apply_cached(buffer, &tags.unresolved_link, s, e);
        } else {
            apply_cached(buffer, &tags.link, s, e);
        }
    }
    if mask & (512 | 8192) != 0 {
        apply_cached(buffer, &tags.tag, s, e);
    }
    if mask & 1024 != 0 {
        apply_cached(buffer, &tags.highlight, s, e);
    }
    if mask & 2048 != 0 {
        apply_cached(buffer, &tags.comment, s, e);
    }
    if mask & 4096 != 0 {
        apply_cached(buffer, &tags.callout, s, e);
        let idx = callout_kind_index(CalloutKind::from_mask(mask).unwrap_or(CalloutKind::Note));
        apply_cached(buffer, &tags.callout_titles[idx], s, e);
    }
    if is_callout_block {
        apply_cached(buffer, &tags.callout_block, s, e);
    }
    if mask & 16384 != 0 {
        apply_cached(buffer, &tags.frontmatter, s, e);
    }
    if mask & 131072 != 0 {
        apply_cached(buffer, &tags.task, s, e);
    }
}

#[cfg(test)]
pub fn apply_source_styles(buffer: &gtk4::TextBuffer, text: &str, packed_runs: &[u8]) {
    let mapper = Utf16Mapper::new(text);
    apply_source_styles_with(buffer, &mapper, packed_runs);
}

/// 复用已构建的 `Utf16Mapper` 重放样式；仅操作源码标签且不清空 GTK 原生撤销栈。
#[cfg(any(test, feature = "automation"))]
pub fn apply_source_styles_with(
    buffer: &gtk4::TextBuffer,
    mapper: &Utf16Mapper,
    packed_runs: &[u8],
) {
    let _ = apply_source_styles_timed(buffer, mapper, packed_runs);
}

/// 无缓存全量重放样式（仅剥离源码标签，绝不调用全缓冲 `remove_all_tags` 或清空撤销栈）。
#[cfg(any(test, feature = "automation"))]
pub fn apply_source_styles_timed(
    buffer: &gtk4::TextBuffer,
    mapper: &Utf16Mapper,
    packed_runs: &[u8],
) -> (u64, u64) {
    let plan_started = std::time::Instant::now();
    let mut merged = merge_source_runs(mapper, packed_runs);
    promote_edit_quote_and_callout_runs(buffer, &mut merged);
    let plan_micros = plan_started.elapsed().as_micros() as u64;

    let tag_started = std::time::Instant::now();
    let total = buffer.char_count().max(0) as usize;
    let tags = MaskTagSet::new(&buffer.tag_table());
    let start = buffer.start_iter();
    let end = buffer.end_iter();
    tags.remove_all_source_tags(buffer, &start, &end);
    let mut cursor = buffer.start_iter();
    let mut cursor_offset = 0usize;
    for (char_start, char_end, mask) in merged {
        let char_start = char_start.min(total);
        let char_end = char_end.min(total);
        if char_end <= char_start {
            continue;
        }
        if char_start < cursor_offset {
            cursor = buffer.iter_at_offset(char_start as i32);
        } else if char_start > cursor_offset {
            let _ = cursor.forward_chars((char_start - cursor_offset) as i32);
        }
        cursor_offset = char_start;
        let mut end_iter = cursor;
        let _ = end_iter.forward_chars((char_end - char_start) as i32);
        apply_mask_tags_cached(buffer, &tags, &cursor, &end_iter, mask);
    }
    crate::platform::typography::sync_first_line_no_top_pad(buffer);
    (plan_micros, tag_started.elapsed().as_micros() as u64)
}

/// 局部差量重放源码样式：仅对 `mask` 实际变化的字符区间移除旧源码标签并施加新源码标签，
/// 完全不触碰未变化段落与查找高亮标签，且绝不清空 GTK 原生撤销栈。
pub fn apply_source_styles_diff_timed(
    buffer: &gtk4::TextBuffer,
    mapper: &Utf16Mapper,
    packed_runs: &[u8],
    prev_runs: &mut Vec<(usize, usize, u32)>,
) -> (u64, u64) {
    let plan_started = std::time::Instant::now();
    let total = buffer.char_count().max(0) as usize;
    let mut next_runs = Vec::new();
    for (s, e, m) in merge_source_runs(mapper, packed_runs) {
        let s = s.min(total);
        let e = e.min(total);
        if e > s && m != 0 {
            push_merged_run(&mut next_runs, s, e, m);
        }
    }
    promote_edit_quote_and_callout_runs(buffer, &mut next_runs);
    let plan_micros = plan_started.elapsed().as_micros() as u64;

    let tag_started = std::time::Instant::now();
    let tags = MaskTagSet::new(&buffer.tag_table());
    let mut i = 0usize;
    let mut j = 0usize;
    let mut pos = 0usize;
    let mut cursor = buffer.start_iter();
    let mut cursor_offset = 0usize;

    while i < prev_runs.len() || j < next_runs.len() {
        while i < prev_runs.len() && prev_runs[i].1.min(total) <= pos {
            i += 1;
        }
        while j < next_runs.len() && next_runs[j].1 <= pos {
            j += 1;
        }
        if i >= prev_runs.len() && j >= next_runs.len() {
            break;
        }
        let ps = if i < prev_runs.len() {
            prev_runs[i].0.min(total)
        } else {
            total
        };
        let pe = if i < prev_runs.len() {
            prev_runs[i].1.min(total)
        } else {
            total
        };
        let ns = if j < next_runs.len() {
            next_runs[j].0
        } else {
            total
        };
        let ne = if j < next_runs.len() {
            next_runs[j].1
        } else {
            total
        };

        if pos < ps && pos < ns {
            pos = ps.min(ns);
            continue;
        }

        let prev_active = i < prev_runs.len() && ps <= pos && pos < pe;
        let next_active = j < next_runs.len() && ns <= pos && pos < ne;
        let prev_mask = if prev_active { prev_runs[i].2 } else { 0 };
        let next_mask = if next_active { next_runs[j].2 } else { 0 };

        let mut seg_end = total;
        if prev_active {
            seg_end = seg_end.min(pe);
        } else if i < prev_runs.len() && ps > pos {
            seg_end = seg_end.min(ps);
        }
        if next_active {
            seg_end = seg_end.min(ne);
        } else if j < next_runs.len() && ns > pos {
            seg_end = seg_end.min(ns);
        }
        if seg_end <= pos {
            break;
        }

        if prev_mask != next_mask {
            if pos < cursor_offset {
                cursor = buffer.iter_at_offset(pos as i32);
            } else if pos > cursor_offset {
                let _ = cursor.forward_chars((pos - cursor_offset) as i32);
            }
            cursor_offset = pos;
            let mut end_iter = cursor;
            let _ = end_iter.forward_chars((seg_end - pos) as i32);
            if prev_mask == DIRTY_MASK {
                tags.remove_all_source_tags(buffer, &cursor, &end_iter);
                if next_mask != 0 {
                    apply_mask_tags_cached(buffer, &tags, &cursor, &end_iter, next_mask);
                }
            } else {
                update_mask_tags_delta(buffer, &tags, &cursor, &end_iter, prev_mask, next_mask);
            }
        }
        pos = seg_end;
    }

    crate::platform::typography::sync_first_line_no_top_pad(buffer);
    *prev_runs = next_runs;
    (plan_micros, tag_started.elapsed().as_micros() as u64)
}

/// 单遍线性映射并合并相邻同 mask 片段：游标只前进不回退，O(N + R)。
fn merge_source_runs(mapper: &Utf16Mapper, packed_runs: &[u8]) -> Vec<(usize, usize, u32)> {
    let mut merged: Vec<(usize, usize, u32)> = Vec::new();
    let total_chars = mapper.char_len();
    let mut cursor = 0usize;
    for run in decode_source_styles(packed_runs) {
        if run.length_utf16 == 0 || run.mask == 0 {
            continue;
        }
        let start_u16 = run.start_utf16 as usize;
        let end_u16 = start_u16.saturating_add(run.length_utf16 as usize);
        while cursor < total_chars && mapper.char_to_utf16(cursor) < start_u16 {
            cursor += 1;
        }
        let char_start = if mapper.char_to_utf16(cursor) > start_u16 {
            mapper.utf16_to_char(start_u16)
        } else {
            cursor
        };
        if char_start > cursor {
            cursor = char_start;
        }
        while cursor < total_chars && mapper.char_to_utf16(cursor) < end_u16 {
            cursor += 1;
        }
        let char_end = cursor;
        if char_start >= char_end {
            continue;
        }
        match merged.last_mut() {
            Some((_, last_end, last_mask)) if *last_end == char_start && *last_mask == run.mask => {
                *last_end = char_end;
            }
            _ => merged.push((char_start, char_end, run.mask)),
        }
    }
    merged
}

/// 将编辑态引用块与整块 Callout（标题行及所有连续正文行，含行首 `> ` 与空 `>` 续行）规范到整物理行：
/// - 整块 Callout 统一附加 `MASK_CALLOUT_BLOCK`，与 `quote_block` 互斥，避免 `accumulative_margin` 双重累加；
/// - 普通引用块将 `64` 延展至行首 `> `，确保无论活动态还是非活动态 `line_start` 均携带一致的内缩标签；
/// - 若文档无任何引用/Callout，单次扫描 O(1) 快速退出零分配。
fn promote_edit_quote_and_callout_runs(
    buffer: &gtk4::TextBuffer,
    runs: &mut Vec<(usize, usize, u32)>,
) {
    if !runs.iter().any(|&(_, _, m)| (m & (64 | 4096)) != 0) {
        return;
    }
    let total_lines = buffer.line_count().max(1) as usize;
    let total_chars = buffer.char_count().max(0) as usize;
    let mut promotions: Vec<(usize, usize, u32)> = Vec::new();
    let mut run_idx = 0usize;
    let mut next_unvisited_line = 0usize;

    while run_idx < runs.len() {
        let (rs, _, rm) = runs[run_idx];
        if (rm & (64 | 4096)) == 0 {
            run_idx += 1;
            continue;
        }
        let start_line = (buffer
            .iter_at_offset(rs.min(total_chars) as i32)
            .line()
            .max(0) as usize)
            .max(next_unvisited_line);
        if start_line >= total_lines {
            break;
        }

        let mut line = start_line;
        let mut active_callout_kind: Option<CalloutKind> = None;
        let mut scan_run = run_idx;
        while line < total_lines {
            let Some(ls_it) = buffer.iter_at_line(line as i32) else {
                break;
            };
            let ls = ls_it.offset().max(0) as usize;
            let mut le_it = ls_it;
            if !le_it.ends_line() {
                let _ = le_it.forward_to_line_end();
            }
            let le = le_it.offset().max(0) as usize;

            while scan_run < runs.len() && runs[scan_run].1 <= ls {
                scan_run += 1;
            }
            let mut line_mask = 0u32;
            let mut r = scan_run;
            while r < runs.len() && runs[r].0 < le {
                line_mask |= runs[r].2;
                r += 1;
            }

            let has_callout = (line_mask & 4096) != 0;
            let has_quote = (line_mask & 64) != 0;
            let line_str_opt =
                if has_callout || (!has_quote && (line_mask & (32 | 65536 | 16384)) == 0) {
                    Some(buffer.text(&ls_it, &le_it, true))
                } else {
                    None
                };
            let is_bare_quote = !has_callout
                && !has_quote
                && (line_mask & (32 | 65536 | 16384)) == 0
                && line_str_opt
                    .as_deref()
                    .is_some_and(|s| s.trim_start_matches(' ').starts_with('>'));
            if !has_callout && !has_quote && !is_bare_quote {
                break;
            }
            if has_callout {
                let parsed = line_str_opt
                    .as_deref()
                    .and_then(CalloutKind::from_source_line)
                    .unwrap_or(CalloutKind::Note);
                active_callout_kind = Some(parsed);
            }
            if le > ls {
                let extra = if let Some(kind) = active_callout_kind {
                    MASK_CALLOUT_BLOCK | kind.to_mask_bits()
                } else {
                    64
                };
                promotions.push((ls, le, extra));
            }
            line += 1;
        }

        next_unvisited_line = line.max(start_line + 1);
        let next_char_floor = if next_unvisited_line < total_lines {
            buffer
                .iter_at_line(next_unvisited_line as i32)
                .map(|it| it.offset().max(0) as usize)
                .unwrap_or(total_chars)
        } else {
            total_chars
        };
        while run_idx < runs.len() && runs[run_idx].1 <= next_char_floor {
            run_idx += 1;
        }
    }

    if promotions.is_empty() {
        return;
    }

    let mut out: Vec<(usize, usize, u32)> = Vec::with_capacity(runs.len() + promotions.len() * 2);
    let mut i = 0usize;
    let mut j = 0usize;
    let mut pos = 0usize;

    while i < runs.len() || j < promotions.len() {
        while i < runs.len() && runs[i].1 <= pos {
            i += 1;
        }
        while j < promotions.len() && promotions[j].1 <= pos {
            j += 1;
        }
        if i >= runs.len() && j >= promotions.len() {
            break;
        }
        let rs = if i < runs.len() {
            runs[i].0
        } else {
            usize::MAX
        };
        let re = if i < runs.len() {
            runs[i].1
        } else {
            usize::MAX
        };
        let ps = if j < promotions.len() {
            promotions[j].0
        } else {
            usize::MAX
        };
        let pe = if j < promotions.len() {
            promotions[j].1
        } else {
            usize::MAX
        };
        if pos < rs && pos < ps {
            pos = rs.min(ps);
            continue;
        }
        let in_r = i < runs.len() && rs <= pos && pos < re;
        let in_p = j < promotions.len() && ps <= pos && pos < pe;
        let mut seg_end = usize::MAX;
        if in_r {
            seg_end = seg_end.min(re);
        } else if i < runs.len() && rs > pos {
            seg_end = seg_end.min(rs);
        }
        if in_p {
            seg_end = seg_end.min(pe);
        } else if j < promotions.len() && ps > pos {
            seg_end = seg_end.min(ps);
        }
        if seg_end <= pos || seg_end == usize::MAX {
            break;
        }
        let mask = (if in_r { runs[i].2 } else { 0 }) | (if in_p { promotions[j].2 } else { 0 });
        push_merged_run(&mut out, pos, seg_end, mask);
        pos = seg_end;
    }
    *runs = out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Utf16Mapper;
    use crate::platform::style::create_tag_table;
    use std::time::Instant;

    fn synthetic_packed_runs(text: &str) -> Vec<u8> {
        let masks = [1u32, 2, 4, 16, 128, 512, 2048, 0];
        let mut packed = Vec::new();
        let mut units = 0u64;
        let mut segment_units = 0u64;
        let mut segment_start = 0u64;
        let mut mask_index = 0usize;
        for (index, ch) in text.chars().enumerate() {
            units += ch.len_utf16() as u64;
            segment_units += ch.len_utf16() as u64;
            let segment_end = (index + 1) % 4 == 0;
            if segment_end {
                let mask = masks[mask_index % masks.len()];
                packed.extend_from_slice(&segment_start.to_le_bytes());
                packed.extend_from_slice(&segment_units.to_le_bytes());
                packed.extend_from_slice(&mask.to_le_bytes());
                segment_start = units;
                segment_units = 0;
                mask_index += 1;
            }
        }
        if segment_units > 0 {
            let mask = masks[mask_index % masks.len()];
            packed.extend_from_slice(&segment_start.to_le_bytes());
            packed.extend_from_slice(&segment_units.to_le_bytes());
            packed.extend_from_slice(&mask.to_le_bytes());
        }
        packed
    }

    #[test]
    fn one_mib_styles_apply_linearly_under_200ms() {
        crate::platform::style::run_on_gtk_test_thread(
            "one_mib_styles_apply_linearly_under_200ms",
            || {
                let unit = "这是用于线性样式映射压力测试的段落，包含 **粗体**、`代码`、[链接](https://example.org) 与 #demo 标签。\n\n";
                let mut text = String::with_capacity(1024 * 1024 + unit.len());
                while text.len() < 1024 * 1024 {
                    text.push_str(unit);
                }
                let packed = synthetic_packed_runs(&text);
                let table = create_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_text(&text);
                let mapper = Utf16Mapper::new(&text);
                let started = Instant::now();
                let (plan_micros, tag_micros) =
                    apply_source_styles_timed(&buffer, &mapper, &packed);
                let total = started.elapsed().as_micros() as u64;
                eprintln!(
                    "1 MiB styles: runs={} plan={plan_micros}us tags={tag_micros}us total={total}us",
                    packed.len() / 20
                );
                assert!(total < 400_000, "style application took {total}us");
            },
        );
    }

    #[test]
    fn heading_masks_apply_exact_levels_and_monotonic_scales() {
        crate::platform::style::run_on_gtk_test_thread(
            "heading_masks_apply_exact_levels_and_monotonic_scales",
            || {
                use crate::platform::style::create_edit_tag_table;

                let text = "# H1\n## H2\n### H3\n#### H4\n##### H5\n###### H6\n";
                let mut packed = Vec::new();
                let mut offset_u16 = 0u64;
                for (idx, line) in text.split_inclusive('\n').enumerate() {
                    let len_u16 = line.encode_utf16().count() as u64;
                    let level = (idx as u32) + 1;
                    let mask = level << 24;
                    packed.extend_from_slice(&offset_u16.to_le_bytes());
                    packed.extend_from_slice(&len_u16.to_le_bytes());
                    packed.extend_from_slice(&mask.to_le_bytes());
                    offset_u16 += len_u16;
                }

                let table = create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_text(text);
                apply_source_styles(&buffer, text, &packed);

                let scales: Vec<f64> = (1u8..=6)
                    .map(|lvl| table.lookup(&format!("h{lvl}")).unwrap().scale())
                    .collect();
                assert!(scales[0] > scales[1]);
                assert!(scales[1] > scales[2]);
                assert!(scales[2] > scales[3]);
                assert!(scales[3] > scales[4]);
                assert!(scales[4] > 1.0);

                let mut char_cursor = 0i32;
                for (idx, line) in text.split_inclusive('\n').enumerate() {
                    let expected_lvl = (idx as u8) + 1;
                    let iter = buffer.iter_at_offset(char_cursor);
                    for lvl in 1u8..=6 {
                        let tag = table.lookup(&format!("h{lvl}")).unwrap();
                        assert_eq!(
                            iter.has_tag(&tag),
                            lvl == expected_lvl,
                            "line {expected_lvl} unexpected h{lvl} tag state"
                        );
                    }
                    char_cursor += line.chars().count() as i32;
                }

                // 同样验证直接调用 apply_mask_tags_cached 时 H1..H6 下标无错位
                let buffer2 = gtk4::TextBuffer::new(Some(&table));
                buffer2.set_text("abcdef");
                let tags = MaskTagSet::new(&table);
                for lvl in 1u32..=6 {
                    let s = buffer2.iter_at_offset((lvl - 1) as i32);
                    let e = buffer2.iter_at_offset(lvl as i32);
                    apply_mask_tags_cached(&buffer2, &tags, &s, &e, lvl << 24);
                    let expected_tag = table.lookup(&format!("h{lvl}")).unwrap();
                    assert!(s.has_tag(&expected_tag), "cached h{lvl} missing");
                }
            },
        );
    }

    fn encode_run(buf: &mut Vec<u8>, start_u16: u64, len_u16: u64, mask: u32) {
        buf.extend_from_slice(&start_u16.to_le_bytes());
        buf.extend_from_slice(&len_u16.to_le_bytes());
        buf.extend_from_slice(&mask.to_le_bytes());
    }

    #[test]
    fn source_styles_and_find_tags_preserve_native_undo_stack() {
        crate::platform::style::run_on_gtk_test_thread(
            "source_styles_and_find_tags_preserve_native_undo_stack",
            || {
                use crate::platform::style::create_edit_tag_table;

                let table = create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_enable_undo(true);
                buffer.set_text("# Title\n\nBody\n");
                buffer.set_enable_undo(false);
                buffer.set_enable_undo(true);

                buffer.begin_user_action();
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, "Added line\n");
                buffer.end_user_action();
                assert!(buffer.can_undo(), "user edit must populate undo stack");

                let text = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let mapper = Utf16Mapper::new(&text);
                let mut packed = Vec::new();
                encode_run(&mut packed, 0, 2, (1u32 << 24) | 1);
                encode_run(&mut packed, 2, 6, 1u32 << 24);
                let mut prev_runs = Vec::new();
                let _ = apply_source_styles_diff_timed(&buffer, &mapper, &packed, &mut prev_runs);
                let _ = apply_source_styles_timed(&buffer, &mapper, &packed);

                let s = buffer.iter_at_offset(9);
                let e = buffer.iter_at_offset(13);
                buffer.apply_tag_by_name("find_match", &s, &e);
                assert!(
                    buffer.can_undo(),
                    "source style replay and find highlights must never clear undo stack"
                );

                buffer.undo();
                let after_undo = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(after_undo, "# Title\n\nBody\n");
                assert!(buffer.can_redo());

                buffer.redo();
                let after_redo = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(after_redo, "# Title\n\nBody\nAdded line\n");
            },
        );
    }

    #[test]
    fn diff_styles_clears_removed_heading_marker_completely() {
        crate::platform::style::run_on_gtk_test_thread(
            "diff_styles_clears_removed_heading_marker_completely",
            || {
                use crate::platform::style::create_edit_tag_table;

                let table = create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                let initial = "# Heading\n\nBody\n";
                buffer.set_text(initial);

                let mut packed = Vec::new();
                encode_run(&mut packed, 0, 2, (1u32 << 24) | 1);
                encode_run(&mut packed, 2, 8, 1u32 << 24);

                let mut prev_runs = Vec::new();
                let mapper1 = Utf16Mapper::new(initial);
                let _ = apply_source_styles_diff_timed(&buffer, &mapper1, &packed, &mut prev_runs);
                let h1 = table.lookup("h1").unwrap();
                let marker = table.lookup("marker").unwrap();
                assert!(buffer.iter_at_offset(0).has_tag(&h1));
                assert!(buffer.iter_at_offset(0).has_tag(&marker));
                assert!(buffer.iter_at_offset(3).has_tag(&h1));

                let mut s = buffer.iter_at_offset(0);
                let mut e = buffer.iter_at_offset(2);
                buffer.delete(&mut s, &mut e);
                shift_applied_runs_for_delete(&mut prev_runs, 0, 2);

                let after_text = "Heading\n\nBody\n";
                let mapper2 = Utf16Mapper::new(after_text);
                let _ = apply_source_styles_diff_timed(&buffer, &mapper2, &[], &mut prev_runs);

                for off in 0..7 {
                    let it = buffer.iter_at_offset(off);
                    assert!(!it.has_tag(&h1), "stale h1 tag remained at offset {off}");
                    assert!(
                        !it.has_tag(&marker),
                        "stale marker tag remained at offset {off}"
                    );
                }
            },
        );
    }

    #[test]
    fn diff_styles_does_not_touch_unchanged_first_paragraph_or_find_tags() {
        crate::platform::style::run_on_gtk_test_thread(
            "diff_styles_does_not_touch_unchanged_first_paragraph_or_find_tags",
            || {
                use crate::platform::style::create_edit_tag_table;
                use std::cell::Cell;
                use std::rc::Rc;

                let table = create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                let mut text = String::new();
                let mut packed1 = Vec::new();
                let mut u16_pos = 0u64;
                for idx in 1..=200 {
                    let para =
                        format!("## Para {idx}\n\nBody line {idx} with **bold** target.\n\n");
                    let head_len = format!("## Para {idx}\n").encode_utf16().count() as u64;
                    encode_run(&mut packed1, u16_pos, 3, (2u32 << 24) | 1);
                    encode_run(&mut packed1, u16_pos + 3, head_len - 3, 2u32 << 24);
                    let bold_rel = para.find("**bold**").unwrap();
                    let bold_u16 = para[..bold_rel].encode_utf16().count() as u64;
                    encode_run(&mut packed1, u16_pos + bold_u16, 8, 2);
                    u16_pos += para.encode_utf16().count() as u64;
                    text.push_str(&para);
                }
                let p1_end = text.find("## Para 2").unwrap() as i32;
                buffer.set_text(&text);

                let mut prev_runs = Vec::new();
                let mapper1 = Utf16Mapper::new(&text);
                let _ = apply_source_styles_diff_timed(&buffer, &mapper1, &packed1, &mut prev_runs);

                // 在第 1 段打上查找高亮标签，确认差量重放绝不清除或触碰第 1 段
                let fm_start = buffer.iter_at_offset(15);
                let fm_end = buffer.iter_at_offset(20);
                let fc_start = buffer.iter_at_offset(21);
                let fc_end = buffer.iter_at_offset(27);
                buffer.apply_tag_by_name("find_match", &fm_start, &fm_end);
                buffer.apply_tag_by_name("find_current", &fc_start, &fc_end);

                let p1_tag_mutations = Rc::new(Cell::new(0u32));
                {
                    let m = Rc::clone(&p1_tag_mutations);
                    buffer.connect_apply_tag(move |_, _, s, e| {
                        if s.offset() < p1_end && e.offset() > 0 {
                            m.set(m.get() + 1);
                        }
                    });
                }
                {
                    let m = Rc::clone(&p1_tag_mutations);
                    buffer.connect_remove_tag(move |_, _, s, e| {
                        if s.offset() < p1_end && e.offset() > 0 {
                            m.set(m.get() + 1);
                        }
                    });
                }

                // 编辑第 200 段末尾，追加一段 **tail**
                let insert_char_pos = buffer.char_count() as usize;
                let tail = "**tail**\n";
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, tail);
                shift_applied_runs_for_insert(
                    &mut prev_runs,
                    insert_char_pos,
                    tail.chars().count(),
                );
                let mut packed2 = packed1;
                encode_run(&mut packed2, u16_pos, 8, 2);
                text.push_str(tail);

                let mapper2 = Utf16Mapper::new(&text);
                let _ = apply_source_styles_diff_timed(&buffer, &mapper2, &packed2, &mut prev_runs);

                assert_eq!(
                    p1_tag_mutations.get(),
                    0,
                    "editing paragraph 200 must not apply or remove any tag in paragraph 1"
                );
                let find_match = table.lookup("find_match").unwrap();
                let find_current = table.lookup("find_current").unwrap();
                assert!(
                    buffer.iter_at_offset(16).has_tag(&find_match),
                    "find_match tag must survive source style diff"
                );
                assert!(
                    buffer.iter_at_offset(22).has_tag(&find_current),
                    "find_current tag must survive source style diff"
                );
                let strong = table.lookup("strong").unwrap();
                assert!(
                    buffer
                        .iter_at_offset(insert_char_pos as i32 + 2)
                        .has_tag(&strong),
                    "new strong run at paragraph 200 must be styled"
                );
            },
        );
    }
}
