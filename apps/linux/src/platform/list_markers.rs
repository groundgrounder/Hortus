// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 共享 Cairo 矢量列表符号（三级循环 `•`/`◦`/`▪`）与圆角任务复选框（`☐`/`☑`）绘制原语，
//! 供阅读态 `reading/surface.rs` 与编辑态 `editor/live_preview_overlay.rs` 同源调用。

use crate::platform::callout::oklch_rgba;
use crate::platform::style::{ThemeContext, is_dark_color};
use gtk4::cairo;
use gtk4::gdk;

#[derive(Clone, Copy, Debug)]
pub struct ListMarkerColors {
    pub bullet: gdk::RGBA,
    pub checkbox_border: gdk::RGBA,
    pub checkbox_fill: gdk::RGBA,
    pub checkmark: gdk::RGBA,
}

impl ListMarkerColors {
    pub fn from_theme(theme: ThemeContext, fg: &gdk::RGBA) -> Self {
        let bullet = with_alpha(
            fg,
            if theme.high_contrast {
                0.92
            } else if theme.is_dark {
                0.72
            } else {
                0.66
            },
        );
        let checkbox_border = with_alpha(
            fg,
            if theme.high_contrast {
                0.84
            } else if theme.is_dark {
                0.54
            } else {
                0.46
            },
        );
        // 低饱和协调青绿语义色（呼应 Mermaid OKLCH 色板），保持清晰白/深勾与足额对比度。
        let checkbox_fill = match (theme.is_dark, theme.high_contrast) {
            (false, false) => oklch_rgba(0.47, 0.085, 176.0, 1.0),
            (false, true) => oklch_rgba(0.38, 0.095, 176.0, 1.0),
            (true, false) => oklch_rgba(0.52, 0.085, 176.0, 1.0),
            (true, true) => oklch_rgba(0.68, 0.095, 176.0, 1.0),
        };
        let checkmark = if is_dark_color(&checkbox_fill) {
            gdk::RGBA::new(0.98, 0.99, 1.0, 1.0)
        } else {
            gdk::RGBA::new(0.06, 0.09, 0.12, 1.0)
        };
        Self {
            bullet,
            checkbox_border,
            checkbox_fill,
            checkmark,
        }
    }
}

pub fn with_alpha(c: &gdk::RGBA, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(c.red(), c.green(), c.blue(), alpha.clamp(0.0, 1.0))
}

pub fn set_source_rgba(cr: &cairo::Context, c: &gdk::RGBA) {
    cr.set_source_rgba(
        f64::from(c.red()),
        f64::from(c.green()),
        f64::from(c.blue()),
        f64::from(c.alpha()),
    );
}

pub const BLOCK_LEFT_BAR_WIDTH_PX: f64 = 3.0;
pub const QUOTE_LEFT_BAR_OFFSET_X: f64 = 2.0;
pub const BLOCK_LEFT_BAR_VERTICAL_PAD_PX: f64 = 2.0;
pub const BLOCK_LEFT_BAR_RADIUS_PX: f64 = 1.5;

/// 引用块左侧 3px 竖条共享配色（阅读态与编辑态统一口径）。
pub fn quote_bar_color(theme: ThemeContext, fg: &gdk::RGBA) -> gdk::RGBA {
    with_alpha(
        fg,
        if theme.high_contrast {
            0.52
        } else if theme.is_dark {
            0.30
        } else {
            0.24
        },
    )
}

pub fn draw_rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.01 {
        cr.rectangle(x, y, w, h);
        return;
    }
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi * 0.5);
    cr.arc(x + r, y + h - r, r, pi * 0.5, pi);
    cr.arc(x + r, y + r, r, pi, pi * 1.5);
    cr.close_path();
}

/// 在标记槽左缘 `slot_x` 内偏左绘制三级无序矢量符号（`0`: 实心圆、`1`: 空心圆环、`2`: 圆角小方块），
/// 确保符号右侧与正文首字稳定保留约 `6–7px` 呼吸留白。
pub fn draw_unordered_bullet(
    cr: &cairo::Context,
    slot_x: f64,
    glyph_top: f64,
    glyph_h: f64,
    depth: usize,
    colors: &ListMarkerColors,
) {
    let h = glyph_h.max(12.0);
    let cx = slot_x + (h * 0.22).clamp(3.6, 5.2);
    let cy = glyph_top + h * 0.52;
    set_source_rgba(cr, &colors.bullet);
    cr.new_path();
    match depth % 3 {
        0 => {
            let radius = (h * 0.145).clamp(2.4, 3.4);
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
        1 => {
            let radius = (h * 0.15).clamp(2.5, 3.5);
            cr.set_line_width((h * 0.075).clamp(1.25, 1.65));
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
        }
        _ => {
            let side = (h * 0.25).clamp(4.4, 6.0);
            draw_rounded_rect(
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

/// 行内代码圆角微胶囊绘制几何参数（统一供阅读态与编辑态叠加层传入）。
#[derive(Clone, Copy, Debug)]
pub struct InlineCodePillBounds {
    pub x0: f64,
    pub x1: f64,
    pub rect_y: f64,
    pub rect_h: f64,
    pub min_x: f64,
    pub max_x: f64,
}

/// 返回主题对应的行内代码圆角淡底 `(fill, border)` 配色：
/// 标准浅/深色彻底去除 1px 描边框（`border.alpha() == 0.0`），呈 GitHub/Notion 质感无框柔和底色；
/// 高对比度模式保留清晰边界以保无障碍辨识。
pub fn inline_code_pill_colors(theme: ThemeContext) -> (gdk::RGBA, gdk::RGBA) {
    match (theme.is_dark, theme.high_contrast) {
        (false, false) => (
            gdk::RGBA::new(0.22, 0.27, 0.36, 0.075),
            gdk::RGBA::new(0.0, 0.0, 0.0, 0.0),
        ),
        (false, true) => (
            gdk::RGBA::new(0.16, 0.22, 0.32, 0.115),
            gdk::RGBA::new(0.16, 0.22, 0.32, 0.34),
        ),
        (true, false) => (
            gdk::RGBA::new(0.76, 0.82, 0.90, 0.115),
            gdk::RGBA::new(0.0, 0.0, 0.0, 0.0),
        ),
        (true, true) => (
            gdk::RGBA::new(0.82, 0.88, 0.96, 0.16),
            gdk::RGBA::new(0.82, 0.88, 0.96, 0.38),
        ),
    }
}

/// 共享紧凑圆角行内代码淡底绘制原语（阅读态与编辑态统一）：
/// 紧贴字形高度而非涂满整段 `line-height: 1.58`，`radius = 3.8px`，
/// 标准浅/深色仅绘无框柔和淡底，高对比度模式补绘清晰边界。
pub fn draw_inline_code_pill(
    cr: &cairo::Context,
    bounds: InlineCodePillBounds,
    theme: ThemeContext,
) {
    if bounds.x1 <= bounds.x0 + 0.5 || bounds.rect_h <= 4.0 {
        return;
    }
    let pad_x = 3.0;
    let px = (bounds.x0 - pad_x).max(bounds.min_x);
    let px_end = (bounds.x1 + pad_x).min(bounds.max_x.max(px + 2.0));
    let pw = (px_end - px).max(2.0);
    let pill_h = (bounds.rect_h * 0.78).clamp(15.5, (bounds.rect_h - 3.0).max(15.5));
    let py = bounds.rect_y + (bounds.rect_h - pill_h) * 0.50;
    let radius = 3.8_f64.min(pill_h * 0.36).min(pw * 0.40);
    let (fill, border) = inline_code_pill_colors(theme);

    let _ = cr.save();
    draw_rounded_rect(cr, px, py, pw, pill_h, radius);
    set_source_rgba(cr, &fill);
    let _ = cr.fill();
    if border.alpha() > 0.001 {
        draw_rounded_rect(
            cr,
            px + 0.5,
            py + 0.5,
            (pw - 1.0).max(1.0),
            (pill_h - 1.0).max(1.0),
            (radius - 0.5).max(0.0),
        );
        set_source_rgba(cr, &border);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

/// 在标记槽左缘 `slot_x` 原位绘制圆角任务复选框（未勾选描边空框 / 已勾选协调青绿填充白勾）。
pub fn draw_task_checkbox(
    cr: &cairo::Context,
    slot_x: f64,
    glyph_top: f64,
    glyph_h: f64,
    checked: bool,
    colors: &ListMarkerColors,
) {
    let h = glyph_h.max(14.0);
    let size = (h * 0.58).clamp(12.0, 14.5);
    let x = slot_x.round();
    let y = (glyph_top + (h - size) * 0.50).round();
    let radius = (size * 0.24).clamp(2.6, 4.0);
    if checked {
        set_source_rgba(cr, &colors.checkbox_fill);
        draw_rounded_rect(cr, x, y, size, size, radius);
        let _ = cr.fill();

        set_source_rgba(cr, &colors.checkmark);
        cr.set_line_width((size * 0.135).clamp(1.6, 2.2));
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.move_to(x + size * 0.24, y + size * 0.52);
        cr.line_to(x + size * 0.44, y + size * 0.72);
        cr.line_to(x + size * 0.77, y + size * 0.30);
        let _ = cr.stroke();
    } else {
        set_source_rgba(cr, &colors.checkbox_border);
        cr.set_line_width(1.5);
        draw_rounded_rect(cr, x + 0.75, y + 0.75, size - 1.5, size - 1.5, radius);
        let _ = cr.stroke();
    }
}
