// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态行内 `$...$`（含同行混排 `$$...$$`）LaTeX 公式原地矢量渲染编排：
//! - 复用 `MathRenderService` 与 `PreparedReadingNote::math`，后台准备零重复排版；
//! - 采用单个 `'$'` 透明占位 + `live_hidden` + 池化 `live_math_w_<px>`（仅设 `letter_spacing`，零 `left/right_margin`）原子占位，零 `TextChildAnchor`、零改 `edit_buffer`、零污染 Undo；
//! - 编辑插入/删除时即时平移偏移并局部失效相交条目，避免 380ms 防抖窗口内错挂；
//! - 覆盖层按真实 Pango 基线对齐并调用 `draw_prepared_math` 绘制矢量公式，超宽安全裁剪。

use crate::core::Utf16Mapper;
#[cfg(test)]
use crate::core::is_markdown_path;
use crate::platform::typography::{BASE_FONT_SIZE, heading_metrics};
use crate::reading::prepare::PreparedReadingNote;
#[cfg(test)]
use crate::render::math::MathRenderService;
use crate::render::math::{PreparedMath, PreparedMathBlock, draw_prepared_math};
use gtk4::cairo;
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
#[cfg(test)]
use hortus_ffi::DocumentSession;
use hortus_ffi::MathBlock;
use std::collections::HashMap;
use std::sync::Arc;

pub const MAX_MATH_W_TAG_POOL: usize = 96;
pub const MAX_MATH_VPAD_TAG_POOL: usize = 32;
const MATH_SLOT_H_PAD_PX: f64 = 4.0;
const MATH_SLOT_LEFT_INSET_PX: f64 = 2.0;

#[derive(Clone, Debug)]
pub struct EditInlineMathItem {
    pub char_start: usize,
    pub char_end: usize,
    pub mask: u32,
    pub latex: String,
    pub math: Option<Arc<PreparedMath>>,
    pub failure: Option<String>,
}

impl EditInlineMathItem {
    pub fn heading_level(&self) -> u8 {
        let lvl = ((self.mask >> 24) & 0xff) as u8;
        if (1..=6).contains(&lvl) { lvl } else { 0 }
    }

    pub fn same_visual_entry(&self, other: &Self) -> bool {
        if self.char_start != other.char_start
            || self.char_end != other.char_end
            || self.mask != other.mask
            || self.latex != other.latex
            || self.failure != other.failure
        {
            return false;
        }
        match (&self.math, &other.math) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                (a.width_px - b.width_px).abs() < 0.05
                    && (a.height_px - b.height_px).abs() < 0.05
                    && (a.ascent_px - b.ascent_px).abs() < 0.05
                    && (a.descent_px - b.descent_px).abs() < 0.05
                    && (a.em_px - b.em_px).abs() < 0.05
            }
            _ => false,
        }
    }
}

/// 判定字节区间 `[b0, b1)` 是否独占其所在物理行（行首尾仅含空白）。
pub fn is_standalone_line_span(source_text: &str, b0: usize, b1: usize) -> bool {
    if b1 <= b0 || b1 > source_text.len() {
        return false;
    }
    let line_start_b = source_text[..b0].rfind('\n').map_or(0, |idx| idx + 1);
    let line_end_b = source_text[b1..]
        .find('\n')
        .map_or(source_text.len(), |idx| b1 + idx);
    source_text[line_start_b..b0].trim().is_empty() && source_text[b1..line_end_b].trim().is_empty()
}

/// 判断给定 `MathBlock` 是否应由编辑态行内公式管线处理（排除空公式、独立行 `$$...$$` 块级公式及跨行公式）。
pub fn is_edit_inline_math_candidate(
    source_text: &str,
    mapper: &Utf16Mapper,
    block: &MathBlock,
) -> Option<(usize, usize)> {
    if source_text.is_empty() || block.source_length == 0 || block.latex.trim().is_empty() {
        return None;
    }
    let b0 = mapper
        .utf16_to_byte(block.source_start as usize)
        .min(source_text.len());
    let mut b1 = mapper
        .utf16_to_byte(block.source_start.saturating_add(block.source_length) as usize)
        .min(source_text.len());
    while b1 > b0 && matches!(source_text.as_bytes()[b1 - 1], b'\n' | b'\r') {
        b1 -= 1;
    }
    if b1 <= b0 {
        return None;
    }
    if block.block && is_standalone_line_span(source_text, b0, b1) {
        return None;
    }
    if source_text[b0..b1].contains('\n') {
        return None;
    }
    let char_start = mapper.byte_to_char(b0);
    let char_end = mapper.byte_to_char(b1);
    if char_end <= char_start {
        return None;
    }
    Some((char_start, char_end))
}

/// 从已准备好的 `PreparedMathBlock` 切片提取全部编辑态行内公式（含同行混排 `$$...$$`），排序且严格不重叠。
pub fn collect_edit_inline_math(
    source_text: &str,
    prepared_math: &[PreparedMathBlock],
) -> Vec<EditInlineMathItem> {
    if source_text.is_empty() || !source_text.contains('$') || prepared_math.is_empty() {
        return Vec::new();
    }
    let mapper = Utf16Mapper::new(source_text);
    let mut items = Vec::new();
    for m in prepared_math {
        let Some((char_start, char_end)) =
            is_edit_inline_math_candidate(source_text, &mapper, &m.block)
        else {
            continue;
        };
        items.push(EditInlineMathItem {
            char_start,
            char_end,
            mask: m.block.mask,
            latex: m.block.latex.clone(),
            math: m.math.clone(),
            failure: m.failure.clone(),
        });
    }
    items.sort_by_key(|item| (item.char_start, item.char_end));
    let mut disjoint: Vec<EditInlineMathItem> = Vec::with_capacity(items.len());
    for item in items {
        if disjoint
            .last()
            .is_some_and(|prev| item.char_start < prev.char_end)
        {
            continue;
        }
        disjoint.push(item);
    }
    disjoint
}

/// 直接复用阅读态后台已准备好的 `PreparedReadingNote::math`，零重复排版。
pub fn extract_edit_inline_math_from_reading(
    prepared: &PreparedReadingNote,
) -> Vec<EditInlineMathItem> {
    if prepared.is_mmd || prepared.is_plain_text {
        return Vec::new();
    }
    collect_edit_inline_math(&prepared.source_text, &prepared.math)
}

/// 后台异步入口：单独构建编辑态行内公式（不含 `$` 或为 `.mmd` 时直接返回空列表）。
#[cfg(test)]
pub fn prepare_edit_inline_math_bg(
    session: &DocumentSession,
    math_service: &MathRenderService,
    font_size: f64,
    _note_path: &str,
) -> Result<(u64, Vec<EditInlineMathItem>), String> {
    if session.file_kind() != hortus_ffi::FileKind::Markdown {
        let rev = session.snapshot().map(|s| s.revision).unwrap_or(0);
        return Ok((rev, Vec::new()));
    }
    for _ in 0..3 {
        let snap = session.snapshot().map_err(|e| e.to_string())?;
        if !snap.text.contains('$') {
            return Ok((snap.revision, Vec::new()));
        }
        let raw_blocks = session.math_blocks().unwrap_or_default();
        let after = session.snapshot().map_err(|e| e.to_string())?;
        if after.revision != snap.revision {
            continue;
        }
        let mapper = Utf16Mapper::new(&snap.text);
        let inline_raw: Vec<MathBlock> = raw_blocks
            .into_iter()
            .filter(|b| is_edit_inline_math_candidate(&snap.text, &mapper, b).is_some())
            .collect();
        if inline_raw.is_empty() {
            return Ok((snap.revision, Vec::new()));
        }
        let prepared = math_service.prepare_blocks(&inline_raw, font_size, false);
        let items = collect_edit_inline_math(&snap.text, &prepared);
        return Ok((snap.revision, items));
    }
    Err("edit_inline_math.revision_changed".to_string())
}

/// 插入文本后即时平移缓存行内公式字符范围，并移除与本次插入相交（或在边界插入 `$`）的公式条目。
pub fn shift_inline_math_for_insert(
    items: &mut Vec<EditInlineMathItem>,
    insert_pos: usize,
    inserted_chars: usize,
    inserted_text: &str,
) {
    if items.is_empty() || inserted_chars == 0 {
        return;
    }
    let touches_dollar = inserted_text.contains('$');
    let mut out = Vec::with_capacity(items.len());
    for mut item in items.drain(..) {
        if item.char_end < insert_pos || (item.char_end == insert_pos && !touches_dollar) {
            out.push(item);
        } else if item.char_start > insert_pos || (item.char_start == insert_pos && !touches_dollar)
        {
            item.char_start += inserted_chars;
            item.char_end += inserted_chars;
            out.push(item);
        }
    }
    *items = out;
}

/// 删除 `[del_start, del_end)` 后即时平移缓存行内公式字符范围，并移除任何与删除区间相交的公式条目。
pub fn shift_inline_math_for_delete(
    items: &mut Vec<EditInlineMathItem>,
    del_start: usize,
    del_end: usize,
) {
    let del_len = del_end.saturating_sub(del_start);
    if items.is_empty() || del_len == 0 {
        return;
    }
    let mut out = Vec::with_capacity(items.len());
    for mut item in items.drain(..) {
        if item.char_end <= del_start {
            out.push(item);
        } else if item.char_start >= del_end {
            item.char_start -= del_len;
            item.char_end -= del_len;
            out.push(item);
        }
    }
    *items = out;
}

/// 在已排序的 `items` 上用二分查找返回与当前物理行 `[line_start, line_end)` 相交的全部行内公式。
pub fn inline_math_for_line(
    items: &[EditInlineMathItem],
    line_start: usize,
    line_end: usize,
) -> &[EditInlineMathItem] {
    if line_end <= line_start || items.is_empty() {
        return &[];
    }
    let first = items.partition_point(|m| m.char_end <= line_start);
    let mut last = first;
    while last < items.len() && items[last].char_start < line_end {
        last += 1;
    }
    &items[first..last]
}

/// 计算新旧行内公式列表发生变化的最小字符闭区间 `(lo, hi)`，完全一致返回 `None`。
pub fn diff_inline_math_char_span(
    old_items: &[EditInlineMathItem],
    new_items: &[EditInlineMathItem],
) -> Option<(usize, usize)> {
    let mut prefix = 0usize;
    let common = old_items.len().min(new_items.len());
    while prefix < common && old_items[prefix].same_visual_entry(&new_items[prefix]) {
        prefix += 1;
    }
    if prefix == old_items.len() && prefix == new_items.len() {
        return None;
    }
    let mut old_end = old_items.len();
    let mut new_end = new_items.len();
    while old_end > prefix
        && new_end > prefix
        && old_items[old_end - 1].same_visual_entry(&new_items[new_end - 1])
    {
        old_end -= 1;
        new_end -= 1;
    }
    let mut lo = usize::MAX;
    let mut hi = 0usize;
    for item in &old_items[prefix..old_end] {
        lo = lo.min(item.char_start);
        hi = hi.max(item.char_end);
    }
    for item in &new_items[prefix..new_end] {
        lo = lo.min(item.char_start);
        hi = hi.max(item.char_end);
    }
    if lo == usize::MAX {
        None
    } else {
        Some((lo, hi))
    }
}

/// 测量当前 `TextView` 在指定标题级别（`0` 为正文，`1..=6` 为 H1–H6）下单个 `'$'` 字形宽度、未加行距的字体盒高与基线偏移。
pub fn measure_dollar_and_baseline(view: &gtk4::TextView, heading_level: u8) -> (i32, f64, f64) {
    let layout = view.create_pango_layout(Some("$"));
    if (1..=6).contains(&heading_level) {
        let m = heading_metrics(heading_level, BASE_FONT_SIZE, false);
        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrFloat::new_scale(m.scale));
        let weight = if m.weight >= 700 {
            pango::Weight::Bold
        } else {
            pango::Weight::Semibold
        };
        attrs.insert(pango::AttrInt::new_weight(weight));
        layout.set_attributes(Some(&attrs));
    }
    let (_, logical) = layout.extents();
    let scale = f64::from(pango::SCALE);
    let dollar_w = (f64::from(logical.width()) / scale).round().max(1.0) as i32;
    let unspaced_h = (f64::from(logical.height()) / scale).max(8.0);
    let baseline_0 = (f64::from(layout.baseline()) / scale).clamp(4.0, unspaced_h);
    (dollar_w, unspaced_h, baseline_0)
}

/// 计算公式在编辑列宽 `col_w` 下的目标占位槽宽（像素）。
pub fn compute_math_slot_width_px(math: &PreparedMath, col_w: i32) -> i32 {
    let max_slot = f64::from((col_w - 16).max(80));
    (math.width_px + MATH_SLOT_H_PAD_PX)
        .ceil()
        .min(max_slot)
        .max(8.0) as i32
}

/// 扣除单字符 `'$'` 字形宽后按 2px 步进量化需要施加给 `letter_spacing` 的额外像素宽度。
pub fn quantize_math_extra_px(slot_w: i32, dollar_w: i32) -> i32 {
    let extra = (slot_w - dollar_w).max(0);
    if extra == 0 { 0 } else { ((extra + 1) / 2) * 2 }
}

/// 获取或创建池化的 `live_math_w_<px>` 宽度占位标签（上限 96 条；仅设 `letter_spacing`，严格零 `left/right_margin`）。
pub fn get_or_create_math_w_tag(
    buffer: &gtk4::TextBuffer,
    pool: &mut HashMap<i32, gtk4::TextTag>,
    q_px: i32,
) -> Option<gtk4::TextTag> {
    if q_px <= 0 {
        return None;
    }
    if let Some(tag) = pool.get(&q_px) {
        return Some(tag.clone());
    }
    if pool.len() >= MAX_MATH_W_TAG_POOL {
        return pool
            .iter()
            .min_by_key(|&(&k, _)| (k - q_px).abs())
            .map(|(_, tag)| tag.clone());
    }
    let name = format!("live_math_w_{q_px}");
    let table = buffer.tag_table();
    let tag = if let Some(existing) = table.lookup(&name) {
        existing
    } else {
        // 严守 F03：绝不设置 left_margin / right_margin
        let created = gtk4::TextTag::builder()
            .name(&name)
            .letter_spacing(q_px.saturating_mul(pango::SCALE))
            .build();
        table.add(&created);
        if let Some(find_match) = table.lookup("find_match") {
            let p = find_match.priority();
            if p > 0 {
                created.set_priority(p - 1);
            }
        }
        created
    };
    pool.insert(q_px, tag.clone());
    Some(tag)
}

/// 计算超高行内公式（如分式/求和）在正文行上的轻量垂直微调参数 `(above_px, line_height_x100, inside_wrap_px)`；
/// 严禁设置 `pixels_below_lines > 0`（规避 GTK4 4.22 GNOME/gtk#8346 在含 `live_hidden` 行底距命中崩溃），
/// 改用 `line_height` 半行距对称撑开行内公式上下安全区，严格零 `left/right_margin`。
pub fn compute_math_vpad_params(
    line_math: &[EditInlineMathItem],
    unspaced_h: f64,
    baseline_0: f64,
    is_heading: bool,
    is_first_line: bool,
) -> Option<(i32, i32, i32)> {
    if is_heading || line_math.is_empty() {
        return None;
    }
    let est_line_h = unspaced_h * 1.58;
    let top_leading = ((est_line_h - unspaced_h) * 0.5).max(0.0);
    let baseline_in_line = top_leading + baseline_0;
    let below_in_line = (est_line_h - baseline_in_line).max(4.0);

    let mut max_extra_above = 0i32;
    let mut max_extra_below = 0i32;
    for item in line_math {
        let Some(ref m) = item.math else { continue };
        let ea = (m.ascent_px + 2.0 - baseline_in_line).ceil().max(0.0) as i32;
        let eb = (m.descent_px + 2.0 - below_in_line).ceil().max(0.0) as i32;
        max_extra_above = max_extra_above.max(ea);
        max_extra_below = max_extra_below.max(eb);
    }
    if max_extra_above <= 0 && max_extra_below <= 0 {
        return None;
    }
    let quant2 = |v: i32| -> i32 {
        let clamped = v.clamp(0, 20);
        if clamped == 0 {
            0
        } else {
            ((clamped + 1) / 2) * 2
        }
    };
    // 下伸部通过 `line_height`（文本行盒内半行距）对称撑开，绝不写入 `pixels_below_lines`
    let lh_x100 = if max_extra_below > 0 {
        let target_h = est_line_h + f64::from(max_extra_below.min(20)) * 2.0;
        let raw_x100 = ((target_h / unspaced_h.max(8.0)) * 100.0).ceil() as i32;
        (((raw_x100 + 4) / 5) * 5).clamp(160, 250)
    } else {
        0
    };
    let lh_top_gain = if lh_x100 > 0 {
        (((f64::from(lh_x100) / 100.0) * unspaced_h - est_line_h) * 0.5).max(0.0) as i32
    } else {
        0
    };
    let above_q = if is_first_line {
        0
    } else {
        quant2(max_extra_above.saturating_sub(lh_top_gain))
    };
    let wrap_q = quant2((2 + max_extra_above + max_extra_below).min(24));
    if above_q == 0 && lh_x100 == 0 && wrap_q <= 2 {
        return None;
    }
    Some((above_q, lh_x100, wrap_q))
}

/// 获取或创建池化的 `live_math_vpad_*` 垂直留白标签（上限 32 条；严格零 `left/right_margin` 与零 `pixels_below_lines`）。
pub fn get_or_create_math_vpad_tag(
    buffer: &gtk4::TextBuffer,
    pool: &mut HashMap<(i32, i32, i32), gtk4::TextTag>,
    params: (i32, i32, i32),
) -> Option<gtk4::TextTag> {
    let (above, lh_x100, wrap) = params;
    if above <= 0 && lh_x100 <= 0 && wrap <= 2 {
        return None;
    }
    if let Some(tag) = pool.get(&params) {
        return Some(tag.clone());
    }
    if pool.len() >= MAX_MATH_VPAD_TAG_POOL {
        return pool
            .iter()
            .min_by_key(|&(&(a, lh, w), _)| {
                (a - above).abs() + (lh - lh_x100).abs() + (w - wrap).abs()
            })
            .map(|(_, tag)| tag.clone());
    }
    let name = format!("live_math_vpad_a{above}_lh{lh_x100}_w{wrap}");
    let table = buffer.tag_table();
    let tag = if let Some(existing) = table.lookup(&name) {
        existing
    } else {
        // 严守 F03 与 GNOME/gtk#8346 防护：绝不设置 left_margin / right_margin，且显式 pixels_below_lines(0)
        let mut builder = gtk4::TextTag::builder().name(&name).pixels_below_lines(0);
        if above > 0 {
            builder = builder.pixels_above_lines(above);
        }
        if lh_x100 > 0 {
            builder = builder.line_height(f32::from(lh_x100 as i16) / 100.0);
        }
        if wrap > 2 {
            builder = builder.pixels_inside_wrap(wrap);
        }
        let created = builder.build();
        table.add(&created);
        if let Some(find_match) = table.lookup("find_match") {
            let p = find_match.priority();
            if p > 0 {
                created.set_priority(p - 1);
            }
        }
        created
    };
    pool.insert(params, tag.clone());
    Some(tag)
}

/// 清除指定文本区间上的所有 `live_math_w_*` 与 `live_math_vpad_*` 池化标签：
/// - 单行/小区间仅扫描该区间的实际标签切换（保持 1 MiB 长文档 O(1) 切行）；
/// - 大区间（如 `Ctrl+A`）直接按池批量移除。
pub fn remove_pooled_math_tags_on_range(
    buffer: &gtk4::TextBuffer,
    start: &gtk4::TextIter,
    end: &gtk4::TextIter,
    large_range: bool,
    math_w_pool: &HashMap<i32, gtk4::TextTag>,
    math_vpad_pool: &HashMap<(i32, i32, i32), gtk4::TextTag>,
) {
    if (math_w_pool.is_empty() && math_vpad_pool.is_empty()) || end.offset() <= start.offset() {
        return;
    }
    if large_range {
        for tag in math_w_pool.values() {
            buffer.remove_tag(tag, start, end);
        }
        for tag in math_vpad_pool.values() {
            buffer.remove_tag(tag, start, end);
        }
        return;
    }
    let mut to_remove: Vec<gtk4::TextTag> = Vec::new();
    let mut collect_tags = |tags: Vec<gtk4::TextTag>| {
        for tag in tags {
            if let Some(name) = tag.name() {
                let s = name.as_str();
                if (s.starts_with("live_math_w_") || s.starts_with("live_math_vpad_"))
                    && !to_remove.contains(&tag)
                {
                    to_remove.push(tag);
                }
            }
        }
    };
    collect_tags(start.tags());
    let mut it = *start;
    while it.forward_to_tag_toggle(None::<&gtk4::TextTag>) && it.offset() < end.offset() {
        collect_tags(it.toggled_tags(true));
    }
    for tag in to_remove {
        buffer.remove_tag(&tag, start, end);
    }
}

/// 基于 Pango 标准 CSS 半行距模型，计算某视觉行在覆盖层坐标系下的文本基线 Y 坐标。
pub fn compute_line_baseline_y(
    loc_top_ax: f64,
    loc_h: f64,
    unspaced_h: f64,
    baseline_0: f64,
) -> f64 {
    let top_leading = ((loc_h - unspaced_h) * 0.5).max(0.0);
    loc_top_ax + top_leading + baseline_0
}

/// 在覆盖层 Cairo 上下文中，将单条已准备好的行内公式基线对齐并安全裁剪绘制到对应透明占位槽内。
#[allow(clippy::too_many_arguments)]
pub fn draw_inline_math_in_slot(
    cr: &cairo::Context,
    math: &PreparedMath,
    slot_x_ax: f64,
    loc_top_ax: f64,
    loc_h: f64,
    unspaced_h: f64,
    baseline_0: f64,
    col_w: i32,
    col_right_ax: f64,
    fg: gdk::RGBA,
) {
    let slot_w = f64::from(compute_math_slot_width_px(math, col_w));
    let avail_w = (col_right_ax - slot_x_ax).max(0.0).min(slot_w);
    if avail_w <= 1.0 {
        return;
    }
    let baseline_y = compute_line_baseline_y(loc_top_ax, loc_h, unspaced_h, baseline_0);
    let math_top = baseline_y - math.ascent_px;
    let clip_top = (math_top - 2.0).min(loc_top_ax - 4.0);
    let clip_bottom = (math_top + math.height_px + 2.0).max(loc_top_ax + loc_h + 4.0);
    let clip_h = (clip_bottom - clip_top).max(1.0);

    let _ = cr.save();
    cr.new_path();
    cr.rectangle(slot_x_ax, clip_top, avail_w, clip_h);
    cr.clip();
    draw_prepared_math(cr, math, slot_x_ax + MATH_SLOT_LEFT_INSET_PX, math_top, fg);
    cr.new_path();
    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::findbar::FindBar;
    use crate::editor::live_preview::{LivePreviewController, tests::run_on_gtk_test_thread};
    use crate::platform::style::{apply_source_styles_diff_timed, create_edit_tag_table};
    use hortus_ffi::WorkspaceCore;
    use std::time::Instant;

    fn pump_gtk(iterations: usize) {
        let ctx = gtk4::glib::MainContext::default();
        for _ in 0..iterations {
            if !ctx.iteration(false) {
                break;
            }
        }
    }

    struct InlineMathTestHarness {
        _tmp: tempfile::TempDir,
        window: gtk4::Window,
        view: gtk4::TextView,
        buffer: gtk4::TextBuffer,
        find: FindBar,
        ctrl: LivePreviewController,
        session: Arc<DocumentSession>,
        math_service: Arc<MathRenderService>,
        note_rel: String,
    }

    impl InlineMathTestHarness {
        fn new(note_rel: &str, markdown: &str) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let vault_dir = tmp.path().join("vault");
            std::fs::create_dir_all(&vault_dir).unwrap();
            std::fs::write(vault_dir.join("TargetNote.md"), "# Target\n\nBody.\n").unwrap();
            std::fs::write(vault_dir.join(note_rel), markdown).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let vault_root = vault_dir.to_string_lossy().into_owned();
            let _handle = core.open_vault(vault_root.clone()).unwrap();
            let session = core
                .open_document(vault_root, note_rel.to_string())
                .unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_enable_undo(false);
            buffer.set_text(markdown);
            buffer.set_enable_undo(true);

            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .editable(true)
                .cursor_visible(true)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(64)
                .right_margin(64)
                .top_margin(24)
                .bottom_margin(48)
                .pixels_above_lines(3)
                .pixels_below_lines(0)
                .vexpand(true)
                .hexpand(true)
                .build();
            let scrolled = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::External)
                .vscrollbar_policy(gtk4::PolicyType::Automatic)
                .vexpand(true)
                .hexpand(true)
                .child(&view)
                .build();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&scrolled));
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            area.set_focusable(false);
            overlay.add_overlay(&area);

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);

            let find = FindBar::new();
            find.set_on_reveal_match(ctrl.reveal_match_callback());
            let page_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            page_box.append(find.root());
            page_box.append(&overlay);

            let window = gtk4::Window::builder()
                .default_width(1080)
                .default_height(840)
                .child(&page_box)
                .build();
            window.present();
            pump_gtk(50);

            let styles = session.source_styles(u64::MAX, true).unwrap();
            let mapper = Utf16Mapper::new(markdown);
            let mut applied_runs = Vec::new();
            let _ = apply_source_styles_diff_timed(
                &buffer,
                &mapper,
                &styles.packed_runs,
                &mut applied_runs,
            );
            let sess_bg = Arc::clone(&session);
            let svc_bg = Arc::clone(&math_service);
            let rel_bg = note_rel.to_string();
            let (_, items) = std::thread::spawn(move || {
                prepare_edit_inline_math_bg(&sess_bg, &svc_bg, 15.0, &rel_bg)
            })
            .join()
            .unwrap()
            .unwrap();

            // 光标默认落在最后一行，使文档主体全部处于非活动渲染态
            let last_line = (buffer.line_count() - 1).max(0);
            let cur = buffer.iter_at_line(last_line).unwrap();
            buffer.place_cursor(&cur);

            ctrl.set_inline_math(items);
            ctrl.set_runs(&applied_runs);
            ctrl.set_enabled(is_markdown_path(note_rel));
            pump_gtk(60);

            Self {
                _tmp: tmp,
                window,
                view,
                buffer,
                find,
                ctrl,
                session,
                math_service,
                note_rel: note_rel.to_string(),
            }
        }

        fn place_cursor_on_line(&self, line: i32) {
            let it = self.buffer.iter_at_line(line).unwrap();
            self.buffer.place_cursor(&it);
            pump_gtk(30);
        }

        fn line_text(&self, line: i32, include_hidden: bool) -> String {
            let s = self.buffer.iter_at_line(line).unwrap();
            let mut e = s;
            if !e.ends_line() {
                let _ = e.forward_to_line_end();
            }
            self.buffer.text(&s, &e, include_hidden).to_string()
        }

        fn has_math_w_tag_at(&self, char_offset: usize) -> bool {
            let it = self.buffer.iter_at_offset(char_offset as i32);
            it.tags().iter().any(|t| {
                t.name()
                    .is_some_and(|n| n.as_str().starts_with("live_math_w_"))
            })
        }

        fn teardown(self) {
            self.find.teardown();
            self.ctrl.teardown();
            self.window.close();
            pump_gtk(30);
        }
    }

    #[test]
    fn live_preview_math_01_multi_inline_mixed_display_syntax_protection_and_geometry() {
        run_on_gtk_test_thread(
            "live_preview_math_01_multi_inline_mixed_display_syntax_protection_and_geometry",
            || {
                let doc = concat!(
                    "# 标题含公式 $E = mc^2$\n",
                    "正文 **加粗** 与 $a_1 * b_2$ 还有 $\\frac{\\sum_{i=1}^n x_i}{n}$ 及 *斜体* [[TargetNote]] 结尾\n",
                    "同行混排前文 $$x^2 + y^2 = r^2$$ 同行混排后文\n",
                    "- 一级列表含公式 $\\alpha + \\beta = \\gamma$ 与长文本测试折行悬挂缩进\n",
                    "  - 二级列表含任务与公式 $x_i^2$\n",
                    "- [ ] 待办任务含公式 $\\sqrt{2}$\n",
                    "> 引用块含公式 $\\pi r^2$\n",
                    "语法错误 $\\unknowncmd$ 与空公式 $ $ 和 $$ 均不崩不误隐\n",
                    "末尾普通锚点行\n",
                );

                let h = InlineMathTestHarness::new("inline-math.md", doc);
                let snap = h.ctrl.inline_math_snapshot();
                assert!(
                    snap.len() >= 8,
                    "expected >= 8 inline math items (including mixed $$ and error fallback): {snap:?}"
                );

                // 验证零 edit_buffer 修改、零 U+FFFC
                let full_raw = h
                    .buffer
                    .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                    .to_string();
                assert_eq!(full_raw, doc);
                assert!(!full_raw.contains('\u{fffc}'));

                let masked_tag = h.buffer.tag_table().lookup("live_masked").unwrap();
                let hidden_tag = h.buffer.tag_table().lookup("live_hidden").unwrap();
                let fallback_tag = h.buffer.tag_table().lookup("live_math_fallback").unwrap();

                // ① 验证每条成功渲染公式均挂载了 live_masked + live_math_w_* 于首字符 '$'，其余字符为 live_hidden
                let mut rendered_count = 0usize;
                let mut fallback_count = 0usize;
                for &(cs, ce, ref latex, ok) in &snap {
                    let start_it = h.buffer.iter_at_offset(cs as i32);
                    assert_eq!(
                        start_it.char(),
                        '$',
                        "inline math [{cs}..{ce}) ({latex}) must start with '$'"
                    );
                    if ok {
                        rendered_count += 1;
                        assert!(
                            start_it.has_tag(&masked_tag),
                            "rendered math '{latex}' start '$' must have live_masked"
                        );
                        assert!(
                            h.has_math_w_tag_at(cs),
                            "rendered math '{latex}' start '$' must have live_math_w_*"
                        );
                        if ce > cs + 1 {
                            let next_it = h.buffer.iter_at_offset((cs + 1) as i32);
                            assert!(
                                next_it.has_tag(&hidden_tag),
                                "rendered math '{latex}' body must have live_hidden"
                            );
                        }
                    } else {
                        fallback_count += 1;
                        assert!(
                            start_it.has_tag(&fallback_tag),
                            "invalid math '{latex}' must have live_math_fallback"
                        );
                        assert!(
                            !start_it.has_tag(&hidden_tag) && !start_it.has_tag(&masked_tag),
                            "invalid math '{latex}' must keep raw source visible"
                        );
                    }
                }
                assert!(
                    rendered_count >= 7,
                    "expected >=7 rendered formulas, got {rendered_count}"
                );
                assert_eq!(
                    fallback_count, 1,
                    "expected exactly 1 syntax-error fallback formula"
                );

                // 验证同行混排 $$x^2 + y^2 = r^2$$ 确实在行内公式管线渲染
                assert!(
                    snap.iter()
                        .any(|(_, _, l, ok)| l.contains("x^2 + y^2") && *ok),
                    "inline-mixed $$x^2 + y^2 = r^2$$ must render via inline math pipeline"
                );

                // 验证源码保护：语法错误行包含完整 $\unknowncmd$ 与空公式 $ $ 和 $$（均未隐藏）
                let err_line_vis = h.line_text(7, false);
                assert!(
                    err_line_vis.contains("$\\unknowncmd$"),
                    "error fallback formula must stay visible: {err_line_vis:?}"
                );
                assert!(
                    err_line_vis.contains("$ $") && err_line_vis.contains("$$"),
                    "empty math must never be hidden: {err_line_vis:?}"
                );

                // 验证单行多个行内公式 + 前导隐藏 **加粗** 的真实 GTK4 cursor_locations 精确落在占位槽位且单调不重叠
                let line1_items: Vec<_> = snap
                    .iter()
                    .filter(|&&(cs, _, _, ok)| ok && h.buffer.iter_at_offset(cs as i32).line() == 1)
                    .collect();
                assert_eq!(
                    line1_items.len(),
                    2,
                    "line 1 should have 2 rendered formulas"
                );
                let (r1_start, _) = h
                    .view
                    .cursor_locations(Some(&h.buffer.iter_at_offset(line1_items[0].0 as i32)));
                let (r1_after, _) = h
                    .view
                    .cursor_locations(Some(&h.buffer.iter_at_offset(line1_items[0].1 as i32)));
                let (r2_start, _) = h
                    .view
                    .cursor_locations(Some(&h.buffer.iter_at_offset(line1_items[1].0 as i32)));
                let (r2_after, _) = h
                    .view
                    .cursor_locations(Some(&h.buffer.iter_at_offset(line1_items[1].1 as i32)));
                assert!(
                    r1_after.x() > r1_start.x() + 30 || r1_after.y() > r1_start.y(),
                    "first inline math slot should reserve real width: start={r1_start:?}, after={r1_after:?}"
                );
                assert!(
                    r2_start.x() > r1_after.x() + 15 || r2_start.y() > r1_after.y(),
                    "second inline math should appear after first slot + text: r1_after={r1_after:?}, r2_start={r2_start:?}"
                );
                assert!(
                    r2_after.x() > r2_start.x() + 20 || r2_after.y() > r2_start.y(),
                    "second inline math slot should reserve real width: start={r2_start:?}, after={r2_after:?}"
                );

                // 验证公式内 `*` / `_` 展开时原样保留，且未受 Markdown 行内规则误隐藏
                let mut a_star_b_plan_check = snap
                    .iter()
                    .find(|(_, _, l, _)| l.contains("a_1 * b_2"))
                    .cloned()
                    .expect("expected $a_1 * b_2$");
                // 验证在 `analyze_line_live_preview_with_math` 中即使强行传入公式内 MASK_MARKER 也不会误隐藏失败公式内的 `*`/`_`
                let fake_runs = vec![(a_star_b_plan_check.0 + 2, a_star_b_plan_check.0 + 7, 1 | 4)];
                a_star_b_plan_check.3 = false;
                let synthetic_item = EditInlineMathItem {
                    char_start: a_star_b_plan_check.0,
                    char_end: a_star_b_plan_check.1,
                    mask: 0,
                    latex: "a_1 * b_2".into(),
                    math: None,
                    failure: Some("err".into()),
                };
                let line1_start = h.buffer.iter_at_line(1).unwrap().offset() as usize;
                let line1_raw = h.line_text(1, true);
                let protected_plan =
                    crate::editor::live_preview::analyze_line_live_preview_with_math(
                        line1_start,
                        &line1_raw,
                        &fake_runs,
                        &[synthetic_item],
                    );
                assert!(
                    protected_plan.hidden_ranges.iter().all(|&(hs, he)| {
                        he <= a_star_b_plan_check.0 || hs >= a_star_b_plan_check.1
                    }),
                    "Markdown inline rules must never hide '*' or '_' inside math spans: {:?}",
                    protected_plan.hidden_ranges
                );

                // ⑥ F03 边距守线：全表零非累加 left/right_margin，且所有 live_math_* 标签零边距且优先级 < find_match
                let math_tags = h.ctrl.math_w_tag_names();
                assert!(!math_tags.is_empty(), "live_math_w_* tags should be pooled");
                let table = h.buffer.tag_table();
                let find_prio = table.lookup("find_match").unwrap().priority();
                table.foreach(|tag| {
                    let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                    if tag.is_left_margin_set() || tag.is_right_margin_set() {
                        assert!(
                            tag.is_accumulative_margin(),
                            "F03 violation: edit tag '{name}' set non-accumulative margin"
                        );
                    }
                    if name.starts_with("live_math_") {
                        assert!(
                            !tag.is_left_margin_set() && !tag.is_right_margin_set(),
                            "F03 violation: '{name}' must have zero left/right margins"
                        );
                        assert!(
                            tag.priority() < find_prio,
                            "'{name}' priority must stay below find_match"
                        );
                    }
                });

                h.teardown();
            },
        );
    }

    #[test]
    fn live_preview_math_02_interactive_expand_refold_findbar_ctrl_a_and_preedit() {
        run_on_gtk_test_thread(
            "live_preview_math_02_interactive_expand_refold_findbar_ctrl_a_and_preedit",
            || {
                let doc = concat!(
                    "# 交互展开验证\n",
                    "第一行公式 $\\frac{a}{b}$ 与 $x^2$ 正文\n",
                    "第二行错误公式 $\\unknowncmd$ 文本\n",
                    "末尾锚点行\n",
                );
                let h = InlineMathTestHarness::new("math-interact.md", doc);
                let snap = h.ctrl.inline_math_snapshot();
                assert_eq!(snap.len(), 3);
                let frac_start = snap[0].0;

                // 非活动态：第 1 行公式折叠且带 live_math_w_*
                assert!(h.has_math_w_tag_at(frac_start));
                assert!(!h.line_text(1, false).contains("\\frac"));

                // 1. 光标移入第 1 行：立即展开完整原始 `$...$` 源码并移除 live_math_w_*
                h.place_cursor_on_line(1);
                assert_eq!(h.line_text(1, false), h.line_text(1, true));
                assert!(!h.has_math_w_tag_at(frac_start));

                // 移走回到末行：自动复原矢量渲染
                h.place_cursor_on_line(3);
                assert!(h.has_math_w_tag_at(frac_start));
                assert!(!h.line_text(1, false).contains("\\frac"));

                // 2. FindBar 搜索命中 `\frac`：立即展开第 1 行；关闭 FindBar 后自动复原
                h.find.bind(&h.view, &h.buffer, true);
                h.find.open(false);
                h.find.set_query("\\frac");
                pump_gtk(40);
                assert_eq!(
                    h.line_text(1, false),
                    h.line_text(1, true),
                    "FindBar match inside inline math must reveal raw LaTeX source"
                );
                assert!(!h.has_math_w_tag_at(frac_start));
                h.find.close();
                pump_gtk(40);
                assert!(
                    h.has_math_w_tag_at(frac_start),
                    "closing FindBar must restore inline math rendering"
                );

                // 3. Ctrl+A 全选：全部行内公式立即展开为完整原始源码，取消选区后复原
                let s0 = h.buffer.start_iter();
                let s1 = h.buffer.end_iter();
                h.buffer.select_range(&s0, &s1);
                pump_gtk(30);
                assert_eq!(h.buffer.text(&s0, &s1, false).as_str(), doc);
                assert!(!h.has_math_w_tag_at(frac_start));
                h.place_cursor_on_line(3);
                assert!(h.has_math_w_tag_at(frac_start));

                // 4. preedit_active 期间当前行保持展开且不触发新折叠
                h.place_cursor_on_line(1);
                assert!(!h.has_math_w_tag_at(frac_start));
                h.ctrl.set_preedit_active(true);
                h.place_cursor_on_line(3);
                assert!(
                    !h.has_math_w_tag_at(frac_start),
                    "preedit_active must keep expanded line unfolded"
                );
                h.ctrl.set_preedit_active(false);
                pump_gtk(30);
                assert!(
                    h.has_math_w_tag_at(frac_start),
                    "ending preedit_active must refold inline math"
                );

                h.teardown();
            },
        );
    }

    #[test]
    fn live_preview_math_03_edit_offset_shift_invalidation_undo_and_1mib_perf() {
        run_on_gtk_test_thread(
            "live_preview_math_03_edit_offset_shift_invalidation_undo_and_1mib_perf",
            || {
                let doc = "前文 $x^2$ 中间 $y^3$ 结束\n末行\n";
                let h = InlineMathTestHarness::new("math-edit.md", doc);
                let orig = h.ctrl.inline_math_snapshot();
                assert_eq!(orig.len(), 2);
                let (s0, e0) = (orig[0].0, orig[0].1);
                let (s1, e1) = (orig[1].0, orig[1].1);

                // 1. 在公式前文插入字符：两条公式偏移即时右移，无错挂
                h.buffer.begin_user_action();
                let mut pos = h.buffer.start_iter();
                h.buffer.insert(&mut pos, "新增前缀");
                h.buffer.end_user_action();
                pump_gtk(20);
                let after_ins = h.ctrl.inline_math_snapshot();
                assert_eq!(after_ins.len(), 2);
                assert_eq!((after_ins[0].0, after_ins[0].1), (s0 + 4, e0 + 4));
                assert_eq!((after_ins[1].0, after_ins[1].1), (s1 + 4, e1 + 4));

                // 2. 删除前文字符：偏移即时左移还原
                h.buffer.begin_user_action();
                let mut ds = h.buffer.start_iter();
                let mut de = h.buffer.iter_at_offset(4);
                h.buffer.delete(&mut ds, &mut de);
                h.buffer.end_user_action();
                pump_gtk(20);
                let after_del = h.ctrl.inline_math_snapshot();
                assert_eq!(after_del.len(), 2);
                assert_eq!((after_del[0].0, after_del[0].1), (s0, e0));
                assert_eq!((after_del[1].0, after_del[1].1), (s1, e1));

                // 3. 修改与第一条公式相交的字符：第一条立即失效移除，第二条准确平移保留
                h.buffer.begin_user_action();
                let mut inside = h.buffer.iter_at_offset((s0 + 2) as i32);
                h.buffer.insert(&mut inside, "+1");
                h.buffer.end_user_action();
                pump_gtk(20);
                let after_hit = h.ctrl.inline_math_snapshot();
                assert_eq!(
                    after_hit.len(),
                    1,
                    "intersecting edit must immediately invalidate touched formula"
                );
                assert_eq!((after_hit[0].0, after_hit[0].1), (s1 + 2, e1 + 2));

                // 4. 删除第二条公式的 '$'：立即清空全部残留公式缓存
                h.buffer.begin_user_action();
                let mut d2s = h.buffer.iter_at_offset(after_hit[0].0 as i32);
                let mut d2e = h.buffer.iter_at_offset((after_hit[0].0 + 1) as i32);
                h.buffer.delete(&mut d2s, &mut d2e);
                h.buffer.end_user_action();
                pump_gtk(20);
                assert!(
                    h.ctrl.inline_math_snapshot().is_empty(),
                    "deleting last formula '$' must immediately clear cached inline math"
                );

                // 5. 原生 Undo / Redo 栈完全未被污染，连续撤回 4 步精确还原原文
                assert!(h.buffer.can_undo());
                for _ in 0..4 {
                    h.buffer.undo();
                }
                pump_gtk(20);
                let restored = h
                    .buffer
                    .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                    .to_string();
                assert_eq!(
                    restored, doc,
                    "native undo must restore exact original text"
                );
                assert!(h.buffer.can_redo());
                h.buffer.redo();
                pump_gtk(20);
                assert!(
                    h.buffer
                        .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                        .starts_with("新增前缀")
                );

                // 验证无 `$` 时 prepare_edit_inline_math_bg 快速返回空
                let _ = h.session.replace(
                    0,
                    doc.encode_utf16().count() as u64,
                    "无公式纯文本\n".into(),
                );
                let (_, empty_items) =
                    prepare_edit_inline_math_bg(&h.session, &h.math_service, 15.0, &h.note_rel)
                        .unwrap();
                assert!(empty_items.is_empty());

                h.teardown();

                // 6. 1 MiB 长文档（含大量列表与行内公式）切行 O(1) 快速响应验证
                let mut big_doc = String::with_capacity(1_080_000);
                let mut big_items = Vec::new();
                let unit_math = MathRenderService::new()
                    .prepare_formula("x^2 + y^2", hortus_ffi::MathStyle::Text, 15.0)
                    .unwrap();
                let mut char_cursor = 0usize;
                let line_template = "- 性能压测列表项内容包含行内公式 $x^2 + y^2$ 以及补充说明文字用于填充一兆文档容量。\n";
                let dollar_rel_chars = line_template[..line_template.find('$').unwrap()]
                    .chars()
                    .count();
                let formula_len_chars = "$x^2 + y^2$".chars().count();
                let line_len_chars = line_template.chars().count();
                while big_doc.len() < 1_048_576 {
                    big_doc.push_str(line_template);
                    if big_items.len() < 800 {
                        big_items.push(EditInlineMathItem {
                            char_start: char_cursor + dollar_rel_chars,
                            char_end: char_cursor + dollar_rel_chars + formula_len_chars,
                            mask: 0,
                            latex: "x^2 + y^2".into(),
                            math: Some(Arc::clone(&unit_math)),
                            failure: None,
                        });
                    }
                    char_cursor += line_len_chars;
                }
                let table = create_edit_tag_table();
                let buf = gtk4::TextBuffer::new(Some(&table));
                buf.set_text(&big_doc);
                let view = gtk4::TextView::with_buffer(&buf);
                let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
                let area = gtk4::DrawingArea::new();
                let ctrl = LivePreviewController::new();
                ctrl.bind(&view, &buf, &area, &scrolled);
                ctrl.set_inline_math(big_items);
                ctrl.set_enabled(true);

                let started = Instant::now();
                for idx in 0..20i32 {
                    let it = buf.iter_at_line(idx * 25).unwrap();
                    buf.place_cursor(&it);
                }
                let elapsed_ms = started.elapsed().as_millis();
                assert!(
                    elapsed_ms < 400,
                    "1 MiB doc with lists + inline math cursor switching took {elapsed_ms}ms (expected O(1) < 400ms)"
                );
                ctrl.teardown();
            },
        );
    }

    #[test]
    fn live_preview_math_04_inline_math_no_invisible_newline_and_click_hit_test_safety() {
        run_on_gtk_test_thread(
            "live_preview_math_04_inline_math_no_invisible_newline_and_click_hit_test_safety",
            || {
                let doc = concat!(
                    "# 标题中文多字节测试 $E = mc^2$\n\n",
                    "中文段落含 **粗体** 与 *斜体* 及 [外部链接](https://example.invalid/very-long-url-segment) 还有 $a_1 + b_2 = c_3$ 与行尾公式 $\\frac{\\alpha + \\beta}{\\gamma}$\n",
                    "短句\n",
                    "行首直接公式 $\\sum_{i=1}^n x_i^2$ 中间中文再接同行混排 $$x^2 + y^2 = r^2$$ 再接行尾 $z = 0$\n",
                    "- 一级中文列表含 **加粗** 与多处公式 $f(x) = \\sin(x)$ 及 [[TargetNote|中文别名]] 行尾 $\\pi$\n",
                    "  - 二级中文列表含 [文档链接](https://example.invalid/path) 与行尾公式 $\\sqrt{a^2 + b^2}$\n",
                    "- [x] 已完成中文任务含公式 $\\theta \\in [0, 2\\pi]$ 结束\n",
                    "> 引用中文含 *斜体* 与行尾公式 $\\nabla \\cdot E = \\frac{\\rho}{\\varepsilon_0}$\n",
                    "短锚点\n",
                );

                let h = InlineMathTestHarness::new("inline-math-hit-test.md", doc);
                let hidden_tag = h.buffer.tag_table().lookup("live_hidden").unwrap();

                // 1. 静态不变量：全 buffer 每一个 '\n' 均严禁挂载 live_hidden
                let mut nl_count = 0usize;
                let mut it = h.buffer.start_iter();
                loop {
                    if it.char() == '\n' {
                        nl_count += 1;
                        assert!(
                            !it.has_tag(&hidden_tag),
                            "newline at line {} offset {} must never have live_hidden",
                            it.line(),
                            it.offset()
                        );
                    }
                    if !it.forward_char() {
                        break;
                    }
                }
                assert!(nl_count >= 10, "expected >= 10 newlines, got {nl_count}");

                // 2. 确认所有可挂于含 live_hidden 行的编辑态标签均保持 pixels_below_lines <= 1（防 GNOME/gtk#8346）
                h.buffer.tag_table().foreach(|tag| {
                    let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                    if !name.starts_with("live_block_pad_") && tag.is_pixels_below_lines_set() {
                        assert!(
                            tag.pixels_below_lines() <= 1,
                            "edit tag '{name}' set pixels_below_lines={} > 1 (unsafe with live_hidden on GTK4 4.22)",
                            tag.pixels_below_lines()
                        );
                    }
                });

                // 3. 对所有非活动行全网格扫描 iter_at_location / iter_at_position（含左页边距、行首、公式槽内、行尾右侧空白及行底边像素）
                let vw = h.view.width().max(900);
                let line_count = h.buffer.line_count();
                let mut tested_points = 0usize;
                for line in 0..(line_count - 1) {
                    let line_it = h.buffer.iter_at_line(line).unwrap();
                    let (y_top, line_h) = h.view.line_yrange(&line_it);
                    let y_samples = [
                        y_top,
                        y_top + (line_h / 4).max(1),
                        y_top + (line_h / 2).max(1),
                        y_top + line_h.saturating_sub(1),
                    ];
                    for by in y_samples {
                        let mut bx = 0i32;
                        while bx <= vw + 40 {
                            if let Some(loc_it) = h.view.iter_at_location(bx, by) {
                                assert!(
                                    loc_it.offset() >= 0
                                        && loc_it.offset() <= h.buffer.char_count()
                                );
                            }
                            if let Some((pos_it, trailing)) = h.view.iter_at_position(bx, by) {
                                assert!(
                                    pos_it.offset() >= 0
                                        && pos_it.offset() <= h.buffer.char_count()
                                );
                                assert!(trailing >= 0);
                            }
                            tested_points += 1;
                            bx += 12;
                        }
                    }
                }
                // 额外探测文档底部空白区（超出末行 120px）点击安全
                let last_it = h.buffer.iter_at_line(line_count - 1).unwrap();
                let (last_y, last_h) = h.view.line_yrange(&last_it);
                for extra_y in [0, 20, 120] {
                    let by = last_y + last_h + extra_y;
                    let _ = h.view.iter_at_location(120, by);
                    let _ = h.view.iter_at_position(120, by);
                    tested_points += 1;
                }
                assert!(
                    tested_points > 500,
                    "grid scan must probe > 500 points, got {tested_points}"
                );
                eprintln!(
                    "live_preview_math_04: scanned {tested_points} (x,y) points across {} non-active lines (nl_count={nl_count}): 0 crash",
                    line_count - 1
                );

                h.teardown();

                // 4. 边界验证：无尾换行 EOF 末行含 live_hidden 公式，光标停在首行，点击末行下方 120px 空白区亦 0 崩溃
                let eof_doc = "首行锚点\n末行含公式与 **粗体** 还有 $x^2 + y^2 = r^2$";
                let h_eof = InlineMathTestHarness::new("inline-math-eof.md", eof_doc);
                h_eof.place_cursor_on_line(0);
                let eof_last = h_eof.buffer.iter_at_line(1).unwrap();
                let (ey, eh) = h_eof.view.line_yrange(&eof_last);
                for dy in [0, eh / 2, eh.saturating_sub(1), eh + 10, eh + 120] {
                    for bx in [0, 80, 320, 900] {
                        let _ = h_eof.view.iter_at_location(bx, ey + dy);
                        let _ = h_eof.view.iter_at_position(bx, ey + dy);
                    }
                }
                h_eof.teardown();
            },
        );
    }
}
