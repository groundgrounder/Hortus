// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态实时预览覆盖层绘制：仅遍历 `TextView::visible_rect()` 可视物理行（O(可视行数)），
//! 绘制列内引用/Callout 左侧 3px 竖条、H1 底部细线、水平分隔线，并调用共享原语绘制三级无序矢量符号与圆角任务复选框。

use crate::editor::live_preview::{
    MASK_CALLOUT, PROTECTED_BLOCK_MASK, analyze_line_live_preview_with_math, is_line_expanded,
    is_line_in_ranges, line_has_callout_header, line_is_quote_like, line_text_without_newline,
    runs_for_line,
};
use crate::editor::live_preview_math::{
    EditInlineMathItem, draw_inline_math_in_slot, inline_math_for_line, measure_dollar_and_baseline,
};
use crate::platform::list_markers::{
    ListMarkerColors, draw_rounded_rect, draw_task_checkbox, draw_unordered_bullet,
    set_source_rgba, with_alpha,
};
use crate::platform::source_styles::MASK_CALLOUT_BLOCK;
use crate::platform::style::{ThemeContext, palette_for_theme_with};
use crate::platform::typography::{
    MonotonicListStack, hr_rule_alpha, inspect_line_quote_and_indent, parse_list_line,
};
use gtk4::cairo;
use gtk4::graphene;
use gtk4::prelude::*;

const MAX_CALLOUT_LOOKBACK_LINES: usize = 64;
const MAX_LIST_LOOKBACK_LINES: usize = 192;

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_live_preview_overlay(
    area: &gtk4::DrawingArea,
    cr: &cairo::Context,
    width: i32,
    height: i32,
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    inline_math: &[EditInlineMathItem],
    active_lines: Option<(usize, usize)>,
    find_exposed: Option<(usize, usize)>,
    owned_block_ranges: &[(usize, usize)],
) {
    if width <= 0 || height <= 0 || !view.is_mapped() {
        return;
    }
    let view_w = view.width();
    let view_h = view.height();
    if view_w <= 0 || view_h <= 0 {
        return;
    }

    let Some(view_origin) = view.compute_point(area, &graphene::Point::new(0.0, 0.0)) else {
        return;
    };
    let clip_x = f64::from(view_origin.x());
    let clip_y = f64::from(view_origin.y());
    let clip_w = f64::from(view_w);
    let clip_h = f64::from(view_h);

    let _ = cr.save();
    cr.rectangle(clip_x, clip_y, clip_w, clip_h);
    cr.clip();

    let vis = view.visible_rect();
    let (first_iter, _) = view.line_at_y(vis.y().max(0));
    let (last_iter, _) = view.line_at_y((vis.y() + vis.height()).max(0));
    let total_lines = buffer.line_count().max(1) as usize;
    let first_line = (first_iter.line().max(0) as usize).min(total_lines - 1);
    let last_line = (last_iter.line().max(0) as usize).min(total_lines - 1);

    let left_margin = view.left_margin().max(0);
    let right_margin = view.right_margin().max(0);
    let col_left_ax = clip_x + f64::from(left_margin);
    let col_right_ax = (clip_x + f64::from((view_w - right_margin).max(left_margin + 40)))
        .min(clip_x + clip_w - 4.0);

    let theme = ThemeContext::current();
    let palette = palette_for_theme_with(theme.is_dark, theme.accent, theme.high_contrast);
    let fg = view.color();
    let marker_colors = ListMarkerColors::from_theme(theme, &fg);

    let quote_bar_color = with_alpha(
        &fg,
        if theme.high_contrast {
            0.52
        } else if theme.is_dark {
            0.30
        } else {
            0.24
        },
    );
    let callout_bar_color =
        with_alpha(&palette.link, if theme.high_contrast { 0.96 } else { 0.84 });
    let h1_rule_color = with_alpha(
        &fg,
        if theme.high_contrast {
            0.34
        } else if theme.is_dark {
            0.16
        } else {
            0.14
        },
    );
    let hr_color = with_alpha(&fg, hr_rule_alpha(theme));

    let mut in_callout_block = detect_preceding_callout_block(buffer, runs, first_line);
    let visible_list_depths =
        compute_visible_list_depths(buffer, runs, owned_block_ranges, first_line, last_line);
    let col_w = (view_w - left_margin - right_margin).max(120);
    let mut dollar_metrics: [Option<(i32, f64, f64)>; 7] = [None; 7];

    for line_idx in first_line..=last_line {
        if is_line_in_ranges(line_idx, owned_block_ranges) {
            in_callout_block = false;
            continue;
        }
        let Some(line_start_iter) = buffer.iter_at_line(line_idx as i32) else {
            continue;
        };
        let (line_start, _line_end_iter, line_text) =
            line_text_without_newline(buffer, &line_start_iter);
        let line_end = line_start + line_text.chars().count();
        let line_runs = runs_for_line(runs, line_start, line_end);
        let line_math = inline_math_for_line(inline_math, line_start, line_end);
        let plan = analyze_line_live_preview_with_math(line_start, &line_text, line_runs, line_math);
        let dec = &plan.decoration;
        let expanded = is_line_expanded(line_idx, active_lines, find_exposed);

        let has_callout_mask = line_runs
            .iter()
            .any(|&(_, _, m)| (m & (MASK_CALLOUT | MASK_CALLOUT_BLOCK)) != 0);
        if dec.is_callout_header || has_callout_mask {
            in_callout_block = true;
        } else if !dec.is_quote {
            in_callout_block = false;
        }

        let (y_top_buf, line_h_buf) = view.line_yrange(&line_start_iter);
        let Some((_, y_top_ax)) = buf_to_area(view, area, 0, y_top_buf) else {
            continue;
        };
        let line_h = f64::from(line_h_buf.max(1));

        // 1. 引用块 / Callout 左侧 3.0px 竖条（统一绘制于正文列内左缘，与阅读态 1:1 对齐）
        if dec.is_quote || dec.is_callout_header || has_callout_mask {
            let is_callout = in_callout_block || dec.is_callout_header || has_callout_mask;
            let bar_w = 3.0;
            let bar_x = if is_callout {
                col_left_ax
            } else {
                col_left_ax + 2.0
            };
            let prev_is_same = line_idx > 0
                && !dec.is_callout_header
                && line_matches_quote_kind(buffer, runs, line_idx - 1, is_callout);
            let next_is_same = line_idx + 1 < total_lines
                && !line_has_callout_header(buffer, runs, line_idx + 1)
                && line_matches_quote_kind(buffer, runs, line_idx + 1, is_callout);
            let top_pad = if prev_is_same { 0.0 } else { 2.0 };
            let bot_pad = if next_is_same { 0.0 } else { 2.0 };
            let bar_y = y_top_ax + top_pad;
            let bar_h = (line_h - top_pad - bot_pad).max(4.0);
            set_source_rgba(
                cr,
                if is_callout {
                    &callout_bar_color
                } else {
                    &quote_bar_color
                },
            );
            if prev_is_same && next_is_same {
                cr.rectangle(bar_x, bar_y, bar_w, bar_h);
            } else {
                draw_rounded_rect(cr, bar_x, bar_y, bar_w, bar_h, 1.5);
            }
            let _ = cr.fill();
        }

        // 2. H1 底部 1px 细分割线（基于整段 line_yrange 底部定位，绝不被行尾 `\n` 误导或压过字形下伸部）
        if dec.is_h1 && col_right_ax > col_left_ax + 8.0 {
            let rule_y = (y_top_ax + line_h - 1.5).floor() + 0.5;
            set_source_rgba(cr, &h1_rule_color);
            cr.set_line_width(1.0);
            cr.move_to(col_left_ax, rule_y);
            cr.line_to(col_right_ax, rule_y);
            let _ = cr.stroke();
        }

        // 以下元素仅在非活动行绘制替代矢量图形（活动行完整露出源码）
        if expanded {
            continue;
        }

        // 3. 水平分隔线（--- / *** / ___）：原字符已由 live_masked 透明占位保持行高
        if dec.is_rule && col_right_ax > col_left_ax + 8.0 {
            let rect = view.iter_location(&line_start_iter);
            if let Some((_, glyph_top_ax)) = buf_to_area(view, area, 0, rect.y()) {
                let mid_y = (glyph_top_ax + f64::from(rect.height().max(12)) * 0.5).floor() + 0.5;
                set_source_rgba(cr, &hr_color);
                cr.set_line_width(1.0);
                cr.move_to(col_left_ax, mid_y);
                cr.line_to(col_right_ax, mid_y);
                let _ = cr.stroke();
            }
        }

        // 4. 多级无序列表矢量符号：调用共享原语绘制（0 实心圆 / 1 空心圆环 / 2 圆角小方块）
        if let Some(bullet_char) = dec.bullet_char {
            let hidden_before: usize = plan
                .hidden_ranges
                .iter()
                .map(|&(hs, he)| he.min(bullet_char).saturating_sub(hs.min(bullet_char)))
                .sum();
            let vis_bullet = bullet_char.saturating_sub(hidden_before);
            let b_iter = buffer.iter_at_offset(vis_bullet as i32);
            let r_start = view.iter_location(&b_iter);
            if let Some((bx_ax, by_ax)) = buf_to_area(view, area, r_start.x(), r_start.y()) {
                let depth = visible_list_depths
                    .get(line_idx.saturating_sub(first_line))
                    .copied()
                    .unwrap_or(0);
                draw_unordered_bullet(
                    cr,
                    bx_ax,
                    by_ax,
                    f64::from(r_start.height()),
                    depth,
                    &marker_colors,
                );
            }
        }

        // 5. 任务列表圆角复选框（☐ / ☑）：调用共享原语绘制
        if let Some((box_char, checked)) = dec.task_box {
            // GTK4 TextLayout 在行首存在 invisible(true) 字符（前导空白 + `- ` / `> `）时，iter_location 按可见字符位置映射。
            let hidden_before: usize = plan
                .hidden_ranges
                .iter()
                .map(|&(hs, he)| he.min(box_char).saturating_sub(hs.min(box_char)))
                .sum();
            let vis_box_char = box_char.saturating_sub(hidden_before);
            let s_iter = buffer.iter_at_offset(vis_box_char as i32);
            let r_start = view.iter_location(&s_iter);
            if let Some((bx_ax, by_ax)) = buf_to_area(view, area, r_start.x(), r_start.y()) {
                draw_task_checkbox(
                    cr,
                    bx_ax,
                    by_ax,
                    f64::from(r_start.height()),
                    checked,
                    &marker_colors,
                );
            }
        }

        // 6. 行内 `$...$`（含同行混排 `$$...$$`）公式矢量绘制：基线对齐正文并按槽宽安全裁剪
        if !line_math.is_empty()
            && !line_runs
                .iter()
                .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0)
        {
            let line_heading_level = line_runs
                .iter()
                .map(|&(_, _, m)| ((m >> 24) & 0xff) as u8)
                .find(|&h| (1..=6).contains(&h))
                .unwrap_or(0);
            for item in line_math {
                let Some(ref math) = item.math else {
                    continue;
                };
                if item.char_start < line_start
                    || item.char_end > line_end
                    || item.char_end <= item.char_start
                {
                    continue;
                }
                // GTK4 中 `cursor_locations` 会正确折算同行前置 `invisible(true)` 标签与多字节 UTF-8 偏移，
                // 避免 `iter_location` 在同行含隐藏标记或多项行内公式时产生字节偏移错位。
                let m_iter = buffer.iter_at_offset(item.char_start as i32);
                let (loc, _) = view.cursor_locations(Some(&m_iter));
                let Some((slot_x_ax, loc_top_ax)) = buf_to_area(view, area, loc.x(), loc.y())
                else {
                    continue;
                };
                let lvl = if item.heading_level() > 0 {
                    item.heading_level()
                } else {
                    line_heading_level
                };
                let idx = (lvl as usize).min(6);
                let (_, unspaced_h, baseline_0) = *dollar_metrics[idx]
                    .get_or_insert_with(|| measure_dollar_and_baseline(view, idx as u8));
                draw_inline_math_in_slot(
                    cr,
                    math,
                    slot_x_ax,
                    loc_top_ax,
                    f64::from(loc.height().max(12)),
                    unspaced_h,
                    baseline_0,
                    col_w,
                    col_right_ax,
                    fg,
                );
            }
        }
    }

    let _ = cr.restore();
}

fn line_matches_quote_kind(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    line_idx: usize,
    want_callout: bool,
) -> bool {
    let Some(start_iter) = buffer.iter_at_line(line_idx as i32) else {
        return false;
    };
    let (line_start, _, line_text) = line_text_without_newline(buffer, &start_iter);
    if line_text.is_empty() {
        return false;
    }
    let line_end = line_start + line_text.chars().count();
    let line_runs = runs_for_line(runs, line_start, line_end);
    let is_callout = line_runs
        .iter()
        .any(|&(_, _, m)| (m & (MASK_CALLOUT | MASK_CALLOUT_BLOCK)) != 0);
    if want_callout {
        is_callout
    } else {
        !is_callout && line_is_quote_like(buffer, runs, line_idx)
    }
}

fn detect_preceding_callout_block(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    first_line: usize,
) -> bool {
    if first_line == 0 || !line_is_quote_like(buffer, runs, first_line) {
        return false;
    }
    let min_line = first_line.saturating_sub(MAX_CALLOUT_LOOKBACK_LINES);
    let mut line = first_line;
    while line > min_line {
        line -= 1;
        if line_has_callout_header(buffer, runs, line) {
            return true;
        }
        if !line_is_quote_like(buffer, runs, line) {
            return false;
        }
    }
    false
}

/// 有界向上回溯连续列表块并运行共享单调缩进栈，计算可视区间 `[first_line..=last_line]` 每行列表嵌套层级。
fn compute_visible_list_depths(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    owned_block_ranges: &[(usize, usize)],
    first_line: usize,
    last_line: usize,
) -> Vec<usize> {
    let visible_len = last_line.saturating_sub(first_line) + 1;
    let mut depths = vec![0usize; visible_len];
    let min_lookback = first_line.saturating_sub(MAX_LIST_LOOKBACK_LINES);
    let mut start_line = first_line;
    while start_line > min_lookback {
        let prev = start_line - 1;
        if is_line_in_ranges(prev, owned_block_ranges) {
            break;
        }
        let Some(it) = buffer.iter_at_line(prev as i32) else {
            break;
        };
        let (ls, _, txt) = line_text_without_newline(buffer, &it);
        let le = ls + txt.chars().count();
        let line_runs = runs_for_line(runs, ls, le);
        if line_runs
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0)
        {
            break;
        }
        if parse_list_line(&txt).is_some() {
            start_line = prev;
            continue;
        }
        let (_, indent_cols, is_blank) = inspect_line_quote_and_indent(&txt);
        if is_blank || indent_cols > 0 {
            start_line = prev;
            continue;
        }
        break;
    }

    let mut stack = MonotonicListStack::new();
    for line_idx in start_line..=last_line {
        let owned = is_line_in_ranges(line_idx, owned_block_ranges);
        if owned {
            stack.reset();
            continue;
        }
        let Some(it) = buffer.iter_at_line(line_idx as i32) else {
            continue;
        };
        let (ls, _, txt) = line_text_without_newline(buffer, &it);
        let le = ls + txt.chars().count();
        let in_protected = runs_for_line(runs, ls, le)
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0);
        if let Some((_, depth)) = stack.feed_line(&txt, in_protected, None)
            && line_idx >= first_line
        {
            depths[line_idx - first_line] = depth;
        }
    }
    depths
}

fn buf_to_area(
    view: &gtk4::TextView,
    area: &gtk4::DrawingArea,
    bx: i32,
    by: i32,
) -> Option<(f64, f64)> {
    let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, bx, by);
    let pt = view.compute_point(area, &graphene::Point::new(wx as f32, wy as f32))?;
    Some((f64::from(pt.x()), f64::from(pt.y())))
}
