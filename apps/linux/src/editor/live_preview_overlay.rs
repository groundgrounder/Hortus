// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态实时预览覆盖层两阶段绘制（消除 GTK4 Paint/Snapshot 期同步布局校验 `F-IME3`）：
//! - **采样阶段（`sample_live_preview_overlay_cache`）**：仅在布局有效后的空闲/滚动/样式更新时机运行，
//!   以 `visible_rect` ± 半屏过扫描窗口 O(可视行数) 预采样引用/Callout 竖条、H1 底线、水平分隔线、
//!   多级列表矢量符号、任务复选框与行内公式槽位，全部以缓冲坐标缓存至 `CachedOverlayGeometry`；
//! - **绘制阶段（`draw_live_preview_overlay_cached`）**：在 GTK4 `DrawingArea::draw_func`（Paint/Snapshot 期）
//!   仅读取缓存几何，经纯算术 `buffer_to_window_coords` + `compute_point` 偏移裁剪后绘制，
//!   **严格零调用** `line_at_y()` / `line_yrange()` / `iter_location()` / `cursor_locations()`。

use crate::editor::live_preview::{
    ListBoundaries, MASK_CALLOUT, MASK_INLINE_CODE, PROTECTED_BLOCK_MASK,
    analyze_line_live_preview_with_math, is_line_expanded, is_line_in_ranges,
    line_has_callout_header, line_is_quote_like, line_text_without_newline, runs_for_line,
    seed_list_stack_before_line,
};
use crate::editor::live_preview_math::{
    EditInlineMathItem, draw_inline_math_in_slot, inline_math_for_line, measure_dollar_and_baseline,
};
use crate::platform::callout::{self, CalloutKind};
use crate::platform::list_markers::{
    BLOCK_LEFT_BAR_RADIUS_PX, BLOCK_LEFT_BAR_VERTICAL_PAD_PX, BLOCK_LEFT_BAR_WIDTH_PX,
    InlineCodePillBounds, ListMarkerColors, QUOTE_LEFT_BAR_OFFSET_X, draw_inline_code_pill,
    draw_rounded_rect, draw_task_checkbox, draw_unordered_bullet, quote_bar_color, set_source_rgba,
    with_alpha,
};
use crate::platform::source_styles::MASK_CALLOUT_BLOCK;
use crate::platform::style::ThemeContext;
use crate::platform::typography::{h1_rule_alpha, h1_rule_y, hr_rule_alpha};
use crate::render::math::PreparedMath;
use gtk4::cairo;
use gtk4::graphene;
use gtk4::prelude::*;
use std::sync::Arc;

#[cfg(test)]
std::thread_local! {
    static IN_OVERLAY_DRAW_FUNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PAINT_LAYOUT_QUERY_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OVERLAY_DRAW_CALL_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OVERLAY_SKIPPED_STALE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_overlay_paint_probes() {
    PAINT_LAYOUT_QUERY_COUNT.with(|c| c.set(0));
    OVERLAY_DRAW_CALL_COUNT.with(|c| c.set(0));
    OVERLAY_SKIPPED_STALE_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn overlay_paint_layout_query_count() -> usize {
    PAINT_LAYOUT_QUERY_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn overlay_draw_call_count() -> usize {
    OVERLAY_DRAW_CALL_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn overlay_skipped_stale_count() -> usize {
    OVERLAY_SKIPPED_STALE_COUNT.with(std::cell::Cell::get)
}

#[derive(Clone, Debug)]
struct CachedQuoteBar {
    y_top_buf: i32,
    line_h: f64,
    prev_is_same: bool,
    next_is_same: bool,
}

#[derive(Clone, Debug)]
struct CachedCalloutCard {
    y_top_buf: i32,
    y_bot_buf: i32,
    kind: CalloutKind,
    header_icon: Option<(i32, f64)>,
}

#[derive(Clone, Debug)]
struct CachedInlineCodePill {
    x0_buf: i32,
    x1_buf: i32,
    y_buf: i32,
    rect_h: f64,
}

#[derive(Clone, Debug)]
struct CachedH1Rule {
    y_top_buf: i32,
    line_h: f64,
}

#[derive(Clone, Debug)]
struct CachedHrRule {
    y_buf: i32,
    glyph_h: i32,
}

#[derive(Clone, Debug)]
struct CachedBullet {
    x_buf: i32,
    y_buf: i32,
    glyph_h: f64,
    depth: usize,
}

#[derive(Clone, Debug)]
struct CachedTaskBox {
    x_buf: i32,
    y_buf: i32,
    glyph_h: f64,
    checked: bool,
}

#[derive(Clone)]
struct CachedInlineMath {
    x_buf: i32,
    y_buf: i32,
    loc_h: f64,
    unspaced_h: f64,
    baseline_0: f64,
    math: Arc<PreparedMath>,
}

/// 采样期记录的视图布局指纹：Paint 期仅做 O(1) 属性比对（零布局查询），
/// 一旦检测到 `view_w` 或左右/顶边距与缓存采样时不一致，跳过绘制陈旧坐标并等待重采样。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OverlayLayoutKey {
    pub(crate) view_w: i32,
    pub(crate) left_margin: i32,
    pub(crate) right_margin: i32,
    pub(crate) top_margin: i32,
    pub(crate) vadj_upper_px: i32,
    pub(crate) layout_gen: u64,
}

/// 预采样缓存的可视区（含上下半屏过扫描）装饰几何，全部采用缓冲坐标以便滚动帧零开销平移绘制。
#[derive(Default)]
pub(crate) struct CachedOverlayGeometry {
    pub(crate) valid: bool,
    pub(crate) layout_key: OverlayLayoutKey,
    col_w: i32,
    quotes: Vec<CachedQuoteBar>,
    callout_cards: Vec<CachedCalloutCard>,
    inline_code_pills: Vec<CachedInlineCodePill>,
    h1_rules: Vec<CachedH1Rule>,
    hr_rules: Vec<CachedHrRule>,
    bullets: Vec<CachedBullet>,
    task_boxes: Vec<CachedTaskBox>,
    inline_maths: Vec<CachedInlineMath>,
}

impl CachedOverlayGeometry {
    pub(crate) fn invalidate(&mut self) {
        self.valid = false;
    }

    pub(crate) fn clear(&mut self) {
        self.valid = false;
        self.layout_key = OverlayLayoutKey::default();
        self.col_w = 0;
        self.quotes.clear();
        self.callout_cards.clear();
        self.inline_code_pills.clear();
        self.h1_rules.clear();
        self.hr_rules.clear();
        self.bullets.clear();
        self.task_boxes.clear();
        self.inline_maths.clear();
    }
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct CachedDecorationYs {
    pub(crate) bullets: Vec<i32>,
    pub(crate) task_boxes: Vec<i32>,
    pub(crate) quotes: Vec<i32>,
    pub(crate) h1_rules: Vec<i32>,
    pub(crate) inline_code_pills: Vec<i32>,
}

#[cfg(test)]
pub(crate) fn cached_decoration_ys_for_test(cache: &CachedOverlayGeometry) -> CachedDecorationYs {
    CachedDecorationYs {
        bullets: cache.bullets.iter().map(|b| b.y_buf).collect(),
        task_boxes: cache.task_boxes.iter().map(|t| t.y_buf).collect(),
        quotes: cache.quotes.iter().map(|q| q.y_top_buf).collect(),
        h1_rules: cache.h1_rules.iter().map(|h| h.y_top_buf).collect(),
        inline_code_pills: cache.inline_code_pills.iter().map(|p| p.y_buf).collect(),
    }
}

#[cfg(test)]
pub(crate) fn cached_inline_code_pills_for_test(
    cache: &CachedOverlayGeometry,
) -> Vec<(i32, i32, i32, f64)> {
    cache
        .inline_code_pills
        .iter()
        .map(|p| (p.x0_buf, p.x1_buf, p.y_buf, p.rect_h))
        .collect()
}

#[cfg(test)]
pub(crate) fn cached_callout_cards_for_test(
    cache: &CachedOverlayGeometry,
) -> Vec<(i32, i32, CalloutKind)> {
    cache
        .callout_cards
        .iter()
        .map(|c| (c.y_top_buf, c.y_bot_buf, c.kind))
        .collect()
}

#[cfg(test)]
pub(crate) fn cached_overlay_counts_for_test(
    cache: &CachedOverlayGeometry,
) -> (usize, usize, usize) {
    let icon_count = cache
        .callout_cards
        .iter()
        .filter(|c| c.header_icon.is_some())
        .count();
    (
        cache.callout_cards.len(),
        icon_count,
        cache.inline_code_pills.len(),
    )
}

/// 布局有效后的空闲/滚动/样式更新时机调用：预采样当前可视区 ± 半屏过扫描内的装饰几何。
/// 严禁在 GTK4 Paint/Snapshot `draw_func` 或 `preedit-changed` 回调内调用本函数。
#[allow(clippy::too_many_arguments)]
pub(crate) fn sample_live_preview_overlay_cache(
    cache: &mut CachedOverlayGeometry,
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    inline_math: &[EditInlineMathItem],
    active_lines: Option<(usize, usize)>,
    find_exposed: Option<(usize, usize)>,
    owned_block_ranges: &[(usize, usize)],
    list_boundaries: Option<&ListBoundaries>,
) {
    #[cfg(test)]
    IN_OVERLAY_DRAW_FUNC.with(|in_draw| {
        if in_draw.get() {
            PAINT_LAYOUT_QUERY_COUNT.with(|c| c.set(c.get().saturating_add(1)));
        }
    });

    cache.clear();
    if !view.is_mapped() {
        return;
    }
    let view_w = view.width();
    let view_h = view.height();
    if view_w <= 0 || view_h <= 0 {
        return;
    }

    let vis = view.visible_rect();
    let overscan = (vis.height().max(view_h) / 2).clamp(120, 600);
    let y_start = (vis.y() - overscan).max(0);
    let y_end = (vis.y() + vis.height().max(view_h) + overscan).max(0);
    let (first_iter, _) = view.line_at_y(y_start);
    let (last_iter, _) = view.line_at_y(y_end);
    let total_lines = buffer.line_count().max(1) as usize;
    let first_line = (first_iter.line().max(0) as usize).min(total_lines - 1);
    let last_line = (last_iter.line().max(0) as usize).min(total_lines - 1);

    let left_margin = view.left_margin().max(0);
    let right_margin = view.right_margin().max(0);
    let top_margin = view.top_margin().max(0);
    let vadj_upper_px = view
        .vadjustment()
        .map(|a| a.upper().round() as i32)
        .unwrap_or(0);
    cache.col_w = (view_w - left_margin - right_margin).max(120);
    cache.layout_key = OverlayLayoutKey {
        view_w,
        left_margin,
        right_margin,
        top_margin,
        vadj_upper_px,
        layout_gen: 0,
    };

    let mut active_callout_kind = detect_preceding_callout_kind(buffer, runs, first_line);
    let mut current_callout: Option<CachedCalloutCard> = None;
    let visible_list_depths = compute_visible_list_depths(
        buffer,
        runs,
        owned_block_ranges,
        first_line,
        last_line,
        list_boundaries,
    );
    let mut dollar_metrics: [Option<(i32, f64, f64)>; 7] = [None; 7];

    for line_idx in first_line..=last_line {
        if is_line_in_ranges(line_idx, owned_block_ranges) {
            active_callout_kind = None;
            if let Some(card) = current_callout.take() {
                cache.callout_cards.push(card);
            }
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
        let plan =
            analyze_line_live_preview_with_math(line_start, &line_text, line_runs, line_math);
        let dec = &plan.decoration;
        let expanded = is_line_expanded(line_idx, active_lines, find_exposed);

        let has_callout_header_mask = line_runs.iter().any(|&(_, _, m)| (m & MASK_CALLOUT) != 0);
        let has_callout_block_mask = line_runs
            .iter()
            .any(|&(_, _, m)| (m & MASK_CALLOUT_BLOCK) != 0);
        let is_callout_header = dec.is_callout_header || has_callout_header_mask;

        if is_callout_header {
            let kind = line_runs
                .iter()
                .find_map(|&(_, _, m)| CalloutKind::from_mask(m))
                .or_else(|| CalloutKind::from_source_line(&line_text))
                .unwrap_or(CalloutKind::Note);
            active_callout_kind = Some(kind);
        } else if !dec.is_quote && !has_callout_block_mask {
            active_callout_kind = None;
            if let Some(card) = current_callout.take() {
                cache.callout_cards.push(card);
            }
        }

        let need_line_yrange =
            dec.is_quote || is_callout_header || has_callout_block_mask || dec.is_h1;
        if need_line_yrange {
            let (y_top_buf, line_h_buf) = view.line_yrange(&line_start_iter);
            let line_h = f64::from(line_h_buf.max(1));

            if dec.is_quote || is_callout_header || has_callout_block_mask {
                let callout_kind = active_callout_kind.or_else(|| {
                    has_callout_block_mask.then(|| {
                        line_runs
                            .iter()
                            .find_map(|&(_, _, m)| CalloutKind::from_mask(m))
                            .unwrap_or(CalloutKind::Note)
                    })
                });
                if let Some(kind) = callout_kind {
                    let y_bot_buf = y_top_buf + line_h_buf.max(1);
                    if is_callout_header {
                        if let Some(prev) = current_callout.take() {
                            cache.callout_cards.push(prev);
                        }
                        let header_icon = if !expanded {
                            let r = view.iter_location(&line_start_iter);
                            Some((r.y(), f64::from(r.height())))
                        } else {
                            None
                        };
                        current_callout = Some(CachedCalloutCard {
                            y_top_buf,
                            y_bot_buf,
                            kind,
                            header_icon,
                        });
                    } else if let Some(card) = current_callout.as_mut() {
                        card.y_bot_buf = card.y_bot_buf.max(y_bot_buf);
                    } else {
                        current_callout = Some(CachedCalloutCard {
                            y_top_buf,
                            y_bot_buf,
                            kind,
                            header_icon: None,
                        });
                    }
                } else {
                    if let Some(prev) = current_callout.take() {
                        cache.callout_cards.push(prev);
                    }
                    let prev_is_same =
                        line_idx > 0 && line_matches_quote_kind(buffer, runs, line_idx - 1, false);
                    let next_is_same = line_idx + 1 < total_lines
                        && !line_has_callout_header(buffer, runs, line_idx + 1)
                        && line_matches_quote_kind(buffer, runs, line_idx + 1, false);
                    cache.quotes.push(CachedQuoteBar {
                        y_top_buf,
                        line_h,
                        prev_is_same,
                        next_is_same,
                    });
                }
            }

            if dec.is_h1 {
                cache.h1_rules.push(CachedH1Rule { y_top_buf, line_h });
            }
        }

        // 行内代码紧凑圆角微胶囊预采样（折叠态剔除隐藏反引号，活动行保留反引号全跨度，均零 Paint 期布局查询）
        if !line_runs
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0)
            && line_runs
                .iter()
                .any(|&(_, _, m)| (m & MASK_INLINE_CODE) != 0)
        {
            sample_inline_code_pills_on_line(
                &mut cache.inline_code_pills,
                view,
                buffer,
                line_start,
                line_end,
                line_runs,
                if expanded { &[] } else { &plan.hidden_ranges },
            );
        }

        if expanded {
            continue;
        }

        if dec.is_rule {
            let rect = view.iter_location(&line_start_iter);
            cache.hr_rules.push(CachedHrRule {
                y_buf: rect.y(),
                glyph_h: rect.height().max(12),
            });
        }

        if let Some(bullet_char) = dec.bullet_char {
            let hidden_before: usize = plan
                .hidden_ranges
                .iter()
                .map(|&(hs, he)| he.min(bullet_char).saturating_sub(hs.min(bullet_char)))
                .sum();
            let vis_bullet = bullet_char.saturating_sub(hidden_before);
            let b_iter = buffer.iter_at_offset(vis_bullet as i32);
            let r_start = view.iter_location(&b_iter);
            let depth = visible_list_depths
                .get(line_idx.saturating_sub(first_line))
                .copied()
                .unwrap_or(0);
            cache.bullets.push(CachedBullet {
                x_buf: r_start.x(),
                y_buf: r_start.y(),
                glyph_h: f64::from(r_start.height()),
                depth,
            });
        }

        if let Some((box_char, checked)) = dec.task_box {
            let hidden_before: usize = plan
                .hidden_ranges
                .iter()
                .map(|&(hs, he)| he.min(box_char).saturating_sub(hs.min(box_char)))
                .sum();
            let vis_box_char = box_char.saturating_sub(hidden_before);
            let s_iter = buffer.iter_at_offset(vis_box_char as i32);
            let r_start = view.iter_location(&s_iter);
            cache.task_boxes.push(CachedTaskBox {
                x_buf: r_start.x(),
                y_buf: r_start.y(),
                glyph_h: f64::from(r_start.height()),
                checked,
            });
        }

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
                let m_iter = buffer.iter_at_offset(item.char_start as i32);
                let (loc, _) = view.cursor_locations(Some(&m_iter));
                let lvl = if item.heading_level() > 0 {
                    item.heading_level()
                } else {
                    line_heading_level
                };
                let idx = (lvl as usize).min(6);
                let (_, unspaced_h, baseline_0) = *dollar_metrics[idx]
                    .get_or_insert_with(|| measure_dollar_and_baseline(view, idx as u8));
                cache.inline_maths.push(CachedInlineMath {
                    x_buf: loc.x(),
                    y_buf: loc.y(),
                    loc_h: f64::from(loc.height().max(12)),
                    unspaced_h,
                    baseline_0,
                    math: Arc::clone(math),
                });
            }
        }
    }

    if let Some(card) = current_callout.take() {
        cache.callout_cards.push(card);
    }
    cache.valid = true;
}

/// GTK4 Paint/Snapshot `draw_func` 专用纯缓存绘制入口：
/// 严禁触发同步 `line_at_y` / `line_yrange` / `iter_location` / `cursor_locations` 布局校验，
/// 仅读取预采样缓存并做便宜裁剪/坐标平移绘制。
/// 若缓存已失效或视图宽度/边距与采样指纹不一致，则跳过陈旧几何绘制并返回 `false` 提示调度重采样。
pub(crate) fn draw_live_preview_overlay_cached(
    area: &gtk4::DrawingArea,
    cr: &cairo::Context,
    width: i32,
    height: i32,
    view: &gtk4::TextView,
    cache: &CachedOverlayGeometry,
    layout_gen: u64,
) -> bool {
    #[cfg(test)]
    {
        IN_OVERLAY_DRAW_FUNC.with(|f| f.set(true));
        OVERLAY_DRAW_CALL_COUNT.with(|c| c.set(c.get().saturating_add(1)));
    }
    struct DrawGuard;
    impl Drop for DrawGuard {
        fn drop(&mut self) {
            #[cfg(test)]
            IN_OVERLAY_DRAW_FUNC.with(|f| f.set(false));
        }
    }
    let _guard = DrawGuard;

    if width <= 0 || height <= 0 || !view.is_mapped() {
        return false;
    }
    if !cache.valid {
        #[cfg(test)]
        OVERLAY_SKIPPED_STALE_COUNT.with(|c| c.set(c.get().saturating_add(1)));
        return false;
    }
    let view_w = view.width();
    let view_h = view.height();
    if view_w <= 0 || view_h <= 0 {
        return false;
    }
    let left_margin = view.left_margin().max(0);
    let right_margin = view.right_margin().max(0);
    let top_margin = view.top_margin().max(0);
    if cache.layout_key.view_w != view_w
        || cache.layout_key.left_margin != left_margin
        || cache.layout_key.right_margin != right_margin
        || cache.layout_key.top_margin != top_margin
        || cache.layout_key.layout_gen != layout_gen
        || view.vadjustment().is_some_and(|adj| {
            (adj.upper() - f64::from(cache.layout_key.vadj_upper_px)).abs() > 1.0
        })
    {
        #[cfg(test)]
        OVERLAY_SKIPPED_STALE_COUNT.with(|c| c.set(c.get().saturating_add(1)));
        return false;
    }

    let Some(view_origin) = view.compute_point(area, &graphene::Point::new(0.0, 0.0)) else {
        return false;
    };
    let clip_x = f64::from(view_origin.x());
    let clip_y = f64::from(view_origin.y());
    let clip_w = f64::from(view_w);
    let clip_h = f64::from(view_h);
    let clip_bottom = clip_y + clip_h;

    let (origin_wx, origin_wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, 0);
    let buf_to_ax = |bx: i32| clip_x + f64::from(origin_wx + bx);
    let buf_to_ay = |by: i32| clip_y + f64::from(origin_wy + by);

    let col_left_ax = clip_x + f64::from(left_margin);
    let col_right_ax = (clip_x + f64::from((view_w - right_margin).max(left_margin + 40)))
        .min(clip_x + clip_w - 4.0);
    let col_w = cache
        .col_w
        .max((view_w - left_margin - right_margin).max(120));

    let theme = ThemeContext::current();
    let fg = view.color();
    let marker_colors = ListMarkerColors::from_theme(theme, &fg);
    let quote_color = quote_bar_color(theme, &fg);
    let h1_rule_color = with_alpha(&fg, h1_rule_alpha(theme));
    let hr_color = with_alpha(&fg, hr_rule_alpha(theme));

    let _ = cr.save();
    cr.rectangle(clip_x, clip_y, clip_w, clip_h);
    cr.clip();

    // 1a. Callout 10px 圆角语义卡片 + 14.5px 细线矢量小图标
    if col_right_ax > col_left_ax + 16.0 {
        let card_w = col_right_ax - col_left_ax;
        for card in &cache.callout_cards {
            let y_top_ax = buf_to_ay(card.y_top_buf) + 2.0;
            let y_bot_ax = buf_to_ay(card.y_bot_buf) + 4.0;
            if y_bot_ax < clip_y - 4.0 || y_top_ax > clip_bottom + 4.0 {
                continue;
            }
            callout::draw_callout_card(
                cr,
                col_left_ax,
                y_top_ax,
                card_w,
                (y_bot_ax - y_top_ax).max(12.0),
                card.kind,
                theme,
            );
            if let Some((glyph_y_buf, glyph_h)) = card.header_icon {
                let icon_y_ax = buf_to_ay(glyph_y_buf);
                callout::draw_callout_icon(
                    cr,
                    col_left_ax + 16.0,
                    icon_y_ax,
                    glyph_h,
                    card.kind,
                    theme,
                );
            }
        }
    }

    // 1b. 普通引用块左侧 3.0px 竖条
    for q in &cache.quotes {
        let y_top_ax = buf_to_ay(q.y_top_buf);
        if y_top_ax + q.line_h < clip_y - 4.0 || y_top_ax > clip_bottom + 4.0 {
            continue;
        }
        let bar_w = BLOCK_LEFT_BAR_WIDTH_PX;
        let bar_x = col_left_ax + QUOTE_LEFT_BAR_OFFSET_X;
        let top_pad = if q.prev_is_same {
            0.0
        } else {
            BLOCK_LEFT_BAR_VERTICAL_PAD_PX
        };
        let bot_pad = if q.next_is_same {
            0.0
        } else {
            BLOCK_LEFT_BAR_VERTICAL_PAD_PX
        };
        let bar_y = y_top_ax + top_pad;
        let bar_h = (q.line_h - top_pad - bot_pad).max(4.0);
        set_source_rgba(cr, &quote_color);
        if q.prev_is_same && q.next_is_same {
            cr.rectangle(bar_x, bar_y, bar_w, bar_h);
        } else {
            draw_rounded_rect(cr, bar_x, bar_y, bar_w, bar_h, BLOCK_LEFT_BAR_RADIUS_PX);
        }
        let _ = cr.fill();
    }

    // 2. H1 底部 1px 柔和细分割线
    if col_right_ax > col_left_ax + 8.0 {
        for h1 in &cache.h1_rules {
            let y_top_ax = buf_to_ay(h1.y_top_buf);
            let rule_y = h1_rule_y(y_top_ax + h1.line_h);
            if rule_y < clip_y - 4.0 || rule_y > clip_bottom + 4.0 {
                continue;
            }
            set_source_rgba(cr, &h1_rule_color);
            cr.set_line_width(1.0);
            cr.move_to(col_left_ax, rule_y);
            cr.line_to(col_right_ax, rule_y);
            let _ = cr.stroke();
        }
    }

    // 3. 水平分隔线（--- / *** / ___）
    if col_right_ax > col_left_ax + 8.0 {
        for hr in &cache.hr_rules {
            let glyph_top_ax = buf_to_ay(hr.y_buf);
            let mid_y = (glyph_top_ax + f64::from(hr.glyph_h) * 0.5).floor() + 0.5;
            if mid_y < clip_y - 4.0 || mid_y > clip_bottom + 4.0 {
                continue;
            }
            set_source_rgba(cr, &hr_color);
            cr.set_line_width(1.0);
            cr.move_to(col_left_ax, mid_y);
            cr.line_to(col_right_ax, mid_y);
            let _ = cr.stroke();
        }
    }

    // 3b. 行内代码紧凑圆角微胶囊（纯缓存平移绘制，Paint 期零布局查询）
    for pill in &cache.inline_code_pills {
        let y_ax = buf_to_ay(pill.y_buf);
        if y_ax + pill.rect_h < clip_y - 4.0 || y_ax > clip_bottom + 4.0 {
            continue;
        }
        draw_inline_code_pill(
            cr,
            InlineCodePillBounds {
                x0: buf_to_ax(pill.x0_buf),
                x1: buf_to_ax(pill.x1_buf),
                rect_y: y_ax,
                rect_h: pill.rect_h,
                min_x: col_left_ax,
                max_x: col_right_ax,
            },
            theme,
        );
    }

    // 4. 多级无序列表矢量符号
    for b in &cache.bullets {
        let bx_ax = buf_to_ax(b.x_buf);
        let by_ax = buf_to_ay(b.y_buf);
        if by_ax + b.glyph_h < clip_y - 4.0 || by_ax > clip_bottom + 4.0 {
            continue;
        }
        draw_unordered_bullet(cr, bx_ax, by_ax, b.glyph_h, b.depth, &marker_colors);
    }

    // 5. 任务列表圆角复选框
    for t in &cache.task_boxes {
        let bx_ax = buf_to_ax(t.x_buf);
        let by_ax = buf_to_ay(t.y_buf);
        if by_ax + t.glyph_h < clip_y - 4.0 || by_ax > clip_bottom + 4.0 {
            continue;
        }
        draw_task_checkbox(cr, bx_ax, by_ax, t.glyph_h, t.checked, &marker_colors);
    }

    // 6. 行内 `$...$` 公式矢量绘制
    for m in &cache.inline_maths {
        let slot_x_ax = buf_to_ax(m.x_buf);
        let loc_top_ax = buf_to_ay(m.y_buf);
        if loc_top_ax + m.loc_h < clip_y - 24.0 || loc_top_ax > clip_bottom + 24.0 {
            continue;
        }
        draw_inline_math_in_slot(
            cr,
            &m.math,
            slot_x_ax,
            loc_top_ax,
            m.loc_h,
            m.unspaced_h,
            m.baseline_0,
            col_w,
            col_right_ax,
            fg,
        );
    }

    let _ = cr.restore();
    true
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

/// 判断两个 `cursor_locations` 矩形是否位于同一视觉行（容忍行内代码 `scale=0.94` 与自定义正文字体之间 1-4px 的基线/顶边高度差）。
fn cursors_on_same_visual_line(a: &gtk4::gdk::Rectangle, b: &gtk4::gdk::Rectangle) -> bool {
    let a_bot = a.y() + a.height().max(1);
    let b_bot = b.y() + b.height().max(1);
    a.y() < b_bot && b.y() < a_bot
}

fn sample_inline_code_pills_on_line(
    out: &mut Vec<CachedInlineCodePill>,
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    line_start: usize,
    line_end: usize,
    line_runs: &[(usize, usize, u32)],
    hidden_ranges: &[(usize, usize)],
) {
    // 合并同行连续的 MASK_INLINE_CODE 字符区间
    let mut code_spans: Vec<(usize, usize)> = Vec::new();
    for &(rs, re, m) in line_runs {
        if (m & MASK_INLINE_CODE) == 0 {
            continue;
        }
        let s = rs.max(line_start);
        let e = re.min(line_end);
        if e <= s {
            continue;
        }
        match code_spans.last_mut() {
            Some((_, last_e)) if *last_e == s => *last_e = e,
            _ => code_spans.push((s, e)),
        }
    }
    if code_spans.is_empty() {
        return;
    }

    let total = buffer.char_count().max(0) as usize;
    for (raw_s, raw_e) in code_spans {
        // 剔除已被 live_hidden 隐藏的起止反引号，得到实际可见行内代码片段
        let mut vis_spans: Vec<(usize, usize)> = Vec::new();
        let mut cur = raw_s;
        for &(hs, he) in hidden_ranges {
            if he <= cur {
                continue;
            }
            if hs >= raw_e {
                break;
            }
            if hs > cur {
                vis_spans.push((cur, hs.min(raw_e)));
            }
            cur = cur.max(he);
        }
        if cur < raw_e {
            vis_spans.push((cur, raw_e));
        }

        for (vs, ve) in vis_spans {
            let s = vs.min(total);
            let e = ve.min(total);
            if e <= s {
                continue;
            }
            let s_it = buffer.iter_at_offset(s as i32);
            let e_it = buffer.iter_at_offset(e as i32);
            let (c_start, _) = view.cursor_locations(Some(&s_it));
            let (c_end, _) = view.cursor_locations(Some(&e_it));
            // 快速路径：整段行内代码未折行（99% 场景），仅两次 cursor_locations 即得 Pango 精确可见像素边界
            // （原生免疫同行 live_hidden/invisible(true) 导致的 iter_location 偏移漂移，
            //   并用垂直重叠判断同一视觉行，兼容自定义正文字体与缩放代码字体不同的顶边偏移）。
            if cursors_on_same_visual_line(&c_start, &c_end) && c_end.x() > c_start.x() {
                out.push(CachedInlineCodePill {
                    x0_buf: c_start.x(),
                    x1_buf: c_end.x(),
                    y_buf: c_start.y(),
                    rect_h: f64::from(c_start.height().max(1)),
                });
                continue;
            }
            // 折行路径：按视觉行拆分为多段独立圆角微胶囊
            let mut seg_s = s_it;
            let end_off = e as i32;
            while seg_s.offset() < end_off {
                let (cs, _) = view.cursor_locations(Some(&seg_s));
                let line_y = cs.y();
                let mut seg_h = cs.height().max(1);
                let mut last_same_x = cs.x();
                let mut last_same_off = seg_s.offset();
                let mut probe = seg_s;
                let mut hit_same_line_end = false;
                while probe.forward_char() {
                    let (cp, _) = view.cursor_locations(Some(&probe));
                    if !cursors_on_same_visual_line(&cs, &cp) {
                        break;
                    }
                    if probe.offset() < end_off {
                        seg_h = seg_h.max(cp.height());
                    }
                    last_same_x = cp.x();
                    last_same_off = probe.offset();
                    if probe.offset() >= end_off {
                        hit_same_line_end = true;
                        break;
                    }
                }
                let x1 = if hit_same_line_end {
                    last_same_x
                } else {
                    let chars_in_seg = (last_same_off - seg_s.offset()).max(0);
                    let approx_char_w = if chars_in_seg > 0 && last_same_x > cs.x() {
                        ((last_same_x - cs.x()) / chars_in_seg).clamp(6, 16)
                    } else {
                        8
                    };
                    last_same_x + approx_char_w
                };
                if x1 > cs.x() {
                    out.push(CachedInlineCodePill {
                        x0_buf: cs.x(),
                        x1_buf: x1,
                        y_buf: line_y,
                        rect_h: f64::from(seg_h),
                    });
                }
                if probe.offset() <= seg_s.offset() || probe.offset() >= end_off {
                    break;
                }
                seg_s = probe;
            }
        }
    }
}

fn detect_preceding_callout_kind(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    first_line: usize,
) -> Option<CalloutKind> {
    if first_line == 0 || !line_is_quote_like(buffer, runs, first_line) {
        return None;
    }
    let mut line = first_line;
    while line > 0 {
        line -= 1;
        if line_has_callout_header(buffer, runs, line) {
            if let Some(it) = buffer.iter_at_line(line as i32) {
                let (ls, _, txt) = line_text_without_newline(buffer, &it);
                let le = ls + txt.chars().count();
                let line_runs = runs_for_line(runs, ls, le);
                let kind = line_runs
                    .iter()
                    .find_map(|&(_, _, m)| CalloutKind::from_mask(m))
                    .or_else(|| CalloutKind::from_source_line(&txt))
                    .unwrap_or(CalloutKind::Note);
                return Some(kind);
            }
            return Some(CalloutKind::Note);
        }
        if !line_is_quote_like(buffer, runs, line) {
            return None;
        }
    }
    None
}

/// 复用 `live_preview::seed_list_stack_before_line`（含 `indent_cols == 0` 早停优化）回溯连续列表块，
/// 计算可视区间 `[first_line..=last_line]` 每行列表嵌套层级。
fn compute_visible_list_depths(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    owned_block_ranges: &[(usize, usize)],
    first_line: usize,
    last_line: usize,
    boundaries: Option<&ListBoundaries>,
) -> Vec<usize> {
    let visible_len = last_line.saturating_sub(first_line) + 1;
    let mut depths = vec![0usize; visible_len];
    let mut stack =
        seed_list_stack_before_line(buffer, runs, owned_block_ranges, first_line, boundaries);
    for line_idx in first_line..=last_line {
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
        if let Some((_, depth)) = stack.feed_line(&txt, in_protected, None) {
            depths[line_idx - first_line] = depth;
        }
    }
    depths
}
