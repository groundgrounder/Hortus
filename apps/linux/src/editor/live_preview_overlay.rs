// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态实时预览覆盖层绘制：仅遍历 `TextView::visible_rect()` 可视物理行（O(可视行数)），
//! 绘制引用/Callout 左侧竖条、H1 底部细线、水平分隔线、无序列表圆点与任务复选框。

use crate::editor::live_preview::{
    PROTECTED_BLOCK_MASK, analyze_line_live_preview, is_line_expanded, is_line_in_ranges,
    line_has_callout_header, line_is_quote_like, line_text_without_newline, runs_for_line,
};
use crate::platform::style::{ThemeContext, is_dark_color, palette_for_theme_with};
use crate::platform::typography::{MonotonicListStack, inspect_line_quote_and_indent, parse_list_line};
use gtk4::cairo;
use gtk4::gdk;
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
    let hr_color = with_alpha(
        &fg,
        if theme.high_contrast {
            0.46
        } else if theme.is_dark {
            0.26
        } else {
            0.22
        },
    );
    let bullet_color = with_alpha(
        &fg,
        if theme.high_contrast {
            0.92
        } else if theme.is_dark {
            0.72
        } else {
            0.66
        },
    );
    let checkbox_border = with_alpha(
        &fg,
        if theme.high_contrast {
            0.84
        } else if theme.is_dark {
            0.54
        } else {
            0.46
        },
    );
    let checkbox_fill = palette.link;
    let checkmark_color = if is_dark_color(&checkbox_fill) {
        gdk::RGBA::new(0.98, 0.99, 1.0, 1.0)
    } else {
        gdk::RGBA::new(0.08, 0.10, 0.14, 1.0)
    };

    let mut in_callout_block = detect_preceding_callout_block(buffer, runs, first_line);
    let visible_list_depths =
        compute_visible_list_depths(buffer, runs, owned_block_ranges, first_line, last_line);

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
        let plan = analyze_line_live_preview(line_start, &line_text, line_runs);
        let dec = &plan.decoration;
        let expanded = is_line_expanded(line_idx, active_lines, find_exposed);

        if dec.is_callout_header {
            in_callout_block = true;
        } else if !dec.is_quote {
            in_callout_block = false;
        }

        let (y_top_buf, line_h_buf) = view.line_yrange(&line_start_iter);
        let Some((_, y_top_ax)) = buf_to_area(view, area, 0, y_top_buf) else {
            continue;
        };
        let line_h = f64::from(line_h_buf.max(1));

        // 1. 引用块 / Callout 左侧 3px 竖条（位于正文列左外缘留白处，不遮文字且不动 TextTag::left_margin）
        if dec.is_quote || dec.is_callout_header {
            let is_callout = in_callout_block || dec.is_callout_header;
            let bar_w = 3.0;
            let bar_x = (col_left_ax - 12.0).max(clip_x + 4.0);
            let prev_is_same = line_idx > 0
                && line_is_quote_like(buffer, runs, line_idx - 1)
                && (!is_callout || !dec.is_callout_header);
            let next_is_same =
                line_idx + 1 < total_lines && line_is_quote_like(buffer, runs, line_idx + 1);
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
            rounded_rect(cr, bar_x, bar_y, bar_w, bar_h, 1.5);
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

        // 4. 多级无序列表矢量符号：depth % 3 对应 0 实心圆点 • / 1 空心圆环 ◦ / 2 实心小方点 ▪
        if let Some(bullet_char) = dec.bullet_char {
            let hidden_before: usize = plan
                .hidden_ranges
                .iter()
                .map(|&(hs, he)| he.min(bullet_char).saturating_sub(hs.min(bullet_char)))
                .sum();
            let vis_bullet = bullet_char.saturating_sub(hidden_before);
            let b_iter = buffer.iter_at_offset(vis_bullet as i32);
            let next_iter = buffer.iter_at_offset((vis_bullet + 1) as i32);
            let r_start = view.iter_location(&b_iter);
            let r_next = view.iter_location(&next_iter);
            if let Some((bx_ax, by_ax)) = buf_to_area(view, area, r_start.x(), r_start.y()) {
                let glyph_h = f64::from(r_start.height().max(12));
                let cell_w = if r_next.y() == r_start.y() && r_next.x() > r_start.x() {
                    f64::from(r_next.x() - r_start.x())
                } else {
                    f64::from(r_start.width().max(8))
                };
                let cx = bx_ax + cell_w * 0.5;
                let cy = by_ax + glyph_h * 0.52;
                let depth = visible_list_depths
                    .get(line_idx.saturating_sub(first_line))
                    .copied()
                    .unwrap_or(0);
                set_source_rgba(cr, &bullet_color);
                match depth % 3 {
                    0 => {
                        let radius = (glyph_h * 0.145).clamp(2.4, 3.4);
                        cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
                        let _ = cr.fill();
                    }
                    1 => {
                        let radius = (glyph_h * 0.15).clamp(2.5, 3.5);
                        cr.set_line_width((glyph_h * 0.075).clamp(1.25, 1.65));
                        cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
                        let _ = cr.stroke();
                    }
                    _ => {
                        let side = (glyph_h * 0.25).clamp(4.4, 6.0);
                        rounded_rect(
                            cr,
                            (cx - side * 0.5).round(),
                            (cy - side * 0.5).round(),
                            side,
                            side,
                            0.9,
                        );
                        let _ = cr.fill();
                    }
                }
            }
        }

        // 5. 任务列表圆角复选框（☐ / ☑）
        if let Some((box_char, checked)) = dec.task_box {
            // GTK4 TextLayout 在行首存在 invisible(true) 字符（如 `- ` / `> `）时，iter_location 按可见字符位置映射。
            let hidden_before: usize = plan
                .hidden_ranges
                .iter()
                .map(|&(hs, he)| he.min(box_char).saturating_sub(hs.min(box_char)))
                .sum();
            let vis_box_char = box_char.saturating_sub(hidden_before);
            let s_iter = buffer.iter_at_offset(vis_box_char as i32);
            let r_start = view.iter_location(&s_iter);
            if let Some((bx_ax, by_ax)) = buf_to_area(view, area, r_start.x(), r_start.y()) {
                let glyph_h = f64::from(r_start.height().max(14));
                let size = (glyph_h * 0.58).clamp(12.0, 14.5);
                let x = bx_ax.round();
                let y = (by_ax + (glyph_h - size) * 0.50).round();
                let radius = (size * 0.24).clamp(2.6, 4.0);
                if checked {
                    set_source_rgba(cr, &checkbox_fill);
                    rounded_rect(cr, x, y, size, size, radius);
                    let _ = cr.fill();

                    set_source_rgba(cr, &checkmark_color);
                    cr.set_line_width((size * 0.135).clamp(1.6, 2.2));
                    cr.set_line_cap(cairo::LineCap::Round);
                    cr.set_line_join(cairo::LineJoin::Round);
                    cr.move_to(x + size * 0.24, y + size * 0.52);
                    cr.line_to(x + size * 0.44, y + size * 0.72);
                    cr.line_to(x + size * 0.77, y + size * 0.30);
                    let _ = cr.stroke();
                } else {
                    set_source_rgba(cr, &checkbox_border);
                    cr.set_line_width(1.5);
                    rounded_rect(cr, x + 0.75, y + 0.75, size - 1.5, size - 1.5, radius);
                    let _ = cr.stroke();
                }
            }
        }
    }

    let _ = cr.restore();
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

fn with_alpha(c: &gdk::RGBA, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(c.red(), c.green(), c.blue(), alpha.clamp(0.0, 1.0))
}

fn set_source_rgba(cr: &cairo::Context, c: &gdk::RGBA) {
    cr.set_source_rgba(
        f64::from(c.red()),
        f64::from(c.green()),
        f64::from(c.blue()),
        f64::from(c.alpha()),
    );
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi * 0.5);
    cr.arc(x + r, y + h - r, r, pi * 0.5, pi);
    cr.arc(x + r, y + r, r, pi, pi * 1.5);
    cr.close_path();
}
