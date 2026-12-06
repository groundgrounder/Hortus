// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Callout 语义卡片与 OKLCH 低饱和调色原语（复刻 `hortus-diagram/src/theme.rs` 现代技术文档风），
//! 供阅读态 `reading/surface.rs` 与编辑态 `editor/live_preview_overlay.rs` 双态同源复用。

use crate::platform::list_markers::{draw_rounded_rect, set_source_rgba, with_alpha};
use crate::platform::style::{ThemeContext, adjust_for_contrast, composite_over};
use gtk4::cairo;
use gtk4::gdk;

/// Callout 语义类型在 `u32` 样式掩码中的位偏移（占用空闲的 bits 21..=23）。
pub const CALLOUT_KIND_SHIFT: u32 = 21;
pub const CALLOUT_KIND_MASK: u32 = 0b111 << CALLOUT_KIND_SHIFT;

/// 10px 圆角卡片半径与标题图标布局度量（与 `reading_callout_margins` 左边距 16px 协调对齐）。
pub const CALLOUT_CARD_RADIUS_PX: f64 = 10.0;
pub const CALLOUT_BAR_WIDTH_PX: f64 = 3.0;
pub const CALLOUT_ICON_SIZE_PX: f64 = 14.5;
pub const CALLOUT_ICON_GAP_PX: f64 = 6.5;
/// 标题首行正向缩进，预留 14.5px 矢量图标 + 6.5px 呼吸间距（对齐正文左缘 `lm + 16`）。
pub const CALLOUT_TITLE_ICON_INDENT_PX: i32 = (CALLOUT_ICON_SIZE_PX + CALLOUT_ICON_GAP_PX) as i32;

/// 将 OKLCH 色彩空间转换为 sRGB `gdk::RGBA`（算法与 `hortus-diagram/src/color.rs` 一致）。
pub fn oklch_rgba(l: f64, c: f64, hue_deg: f64, alpha: f32) -> gdk::RGBA {
    let rad = hue_deg.to_radians();
    let a = c * rad.cos();
    let b = c * rad.sin();
    let ll = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let mm = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let ss = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    fn gamma(v: f64) -> f32 {
        (if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        })
        .clamp(0.0, 1.0) as f32
    }
    gdk::RGBA::new(
        gamma(4.076_741_662_1 * ll - 3.307_711_591_3 * mm + 0.230_969_929_2 * ss),
        gamma(-1.268_438_004_6 * ll + 2.609_757_401_1 * mm - 0.341_319_396_5 * ss),
        gamma(-0.004_196_086_3 * ll - 0.703_418_614_7 * mm + 1.707_614_701_0 * ss),
        alpha.clamp(0.0, 1.0),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CalloutKind {
    Note,
    Tip,
    Warning,
    Danger,
    Example,
    Quote,
}

impl CalloutKind {
    pub const ALL: [Self; 6] = [
        Self::Note,
        Self::Tip,
        Self::Warning,
        Self::Danger,
        Self::Example,
        Self::Quote,
    ];

    /// 按语义别名归组（兼容折叠标记 `+`/`-` 与大小写；未知类型默认回退至 `Note`）。
    pub fn from_raw(raw: &str) -> Self {
        let norm = raw
            .trim()
            .trim_end_matches(['+', '-'])
            .trim()
            .to_ascii_lowercase();
        match norm.as_str() {
            "note" | "info" | "abstract" | "summary" | "tldr" | "todo" => Self::Note,
            "tip" | "hint" | "important" | "success" | "check" | "done" => Self::Tip,
            "warning" | "caution" | "attention" | "question" | "help" | "faq" => Self::Warning,
            "danger" | "failure" | "fail" | "missing" | "bug" | "error" => Self::Danger,
            "example" => Self::Example,
            "quote" | "cite" => Self::Quote,
            _ => Self::Note,
        }
    }

    /// 从 Markdown 源码 Callout 标题行（如 `> [!tip] 提示` 或 `> [!warning]- 注意`）解析语义类型。
    pub fn from_source_line(line: &str) -> Option<Self> {
        let mut s = line.trim_start();
        while let Some(rest) = s.strip_prefix('>') {
            s = rest.trim_start();
        }
        let rest = s.strip_prefix("[!")?;
        let close = rest.find(']')?;
        let raw_type = &rest[..close];
        if raw_type.trim().is_empty() {
            return None;
        }
        Some(Self::from_raw(raw_type))
    }

    /// 从阅读态投影后的标题行（`{kind} · Title`）回退解析语义类型。
    pub fn from_reading_display_line(line: &str) -> Option<Self> {
        let trimmed = line.trim_start();
        let dot = trimmed.find('·')?;
        let raw_type = trimmed[..dot].trim();
        if raw_type.is_empty() {
            return None;
        }
        Some(Self::from_raw(raw_type))
    }

    pub const fn to_mask_bits(self) -> u32 {
        let code: u32 = match self {
            Self::Note => 1,
            Self::Tip => 2,
            Self::Warning => 3,
            Self::Danger => 4,
            Self::Example => 5,
            Self::Quote => 6,
        };
        code << CALLOUT_KIND_SHIFT
    }

    pub const fn from_mask(mask: u32) -> Option<Self> {
        match (mask & CALLOUT_KIND_MASK) >> CALLOUT_KIND_SHIFT {
            1 => Some(Self::Note),
            2 => Some(Self::Tip),
            3 => Some(Self::Warning),
            4 => Some(Self::Danger),
            5 => Some(Self::Example),
            6 => Some(Self::Quote),
            _ => None,
        }
    }

    pub const fn title_tag_name(self) -> &'static str {
        match self {
            Self::Note => "callout_title_note",
            Self::Tip => "callout_title_tip",
            Self::Warning => "callout_title_warning",
            Self::Danger => "callout_title_danger",
            Self::Example => "callout_title_example",
            Self::Quote => "callout_title_quote",
        }
    }

    /// 对应 Mermaid `theme.rs` 的低饱和 OKLCH 色相（`None` 表示中性灰）。
    pub const fn oklch_hue(self) -> Option<f64> {
        match self {
            Self::Note => Some(252.0),
            Self::Tip => Some(182.0),
            Self::Warning => Some(66.0),
            Self::Danger => Some(12.0),
            Self::Example => Some(286.0),
            Self::Quote => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalloutPalette {
    /// 卡片叠加半透明底色（叠加在文本表面时不发灰，合成后正文对比度仍 >= 11:1）。
    pub fill: gdk::RGBA,
    /// 1px 细腻语义外描边。
    pub border: gdk::RGBA,
    /// 左侧 3px 圆角语义竖条。
    pub bar: gdk::RGBA,
    /// 标题主色（已按合成后卡片底色通过 WCAG 2.1 对比度校验）。
    pub title: gdk::RGBA,
    /// 矢量小图标描边/点缀色。
    pub icon: gdk::RGBA,
    /// 合成到页面表面后的实际不透明卡片背景色（供单测与对比度校验使用）。
    pub effective_surface: gdk::RGBA,
}

/// 生成浅色 / 深色 / 高对比度三态独立校准的 Callout 语义色板。
pub fn callout_palette(kind: CalloutKind, theme: ThemeContext) -> CalloutPalette {
    let page_bg = if theme.is_dark {
        gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0)
    } else {
        gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
    };
    let min_title_contrast = if theme.high_contrast { 6.5 } else { 4.8 };

    let (fill_alpha, border_alpha, bar_alpha) = match (theme.is_dark, theme.high_contrast) {
        (false, false) => (0.062f32, 0.17f32, 0.78f32),
        (false, true) => (0.095f32, 0.44f32, 0.96f32),
        (true, false) => (0.105f32, 0.24f32, 0.82f32),
        (true, true) => (0.145f32, 0.50f32, 0.96f32),
    };

    let (fill_base, border_base, bar_base, title_raw) = match kind.oklch_hue() {
        Some(hue) => {
            let warm = (hue - 66.0).abs() < 26.0;
            let fill_c = if theme.is_dark { 0.095 } else { 0.11 };
            let fill_l = if theme.is_dark { 0.62 } else { 0.56 };
            let border_l = if theme.is_dark { 0.66 } else { 0.50 };
            let border_c = if theme.is_dark { 0.088 } else { 0.095 };
            let bar_l = if theme.is_dark {
                if warm { 0.73 } else { 0.68 }
            } else if warm {
                0.56
            } else {
                0.54
            };
            let bar_c = if theme.is_dark { 0.105 } else { 0.118 };
            let title_l = if theme.is_dark {
                if warm { 0.80 } else { 0.77 }
            } else if warm {
                0.43
            } else {
                0.45
            };
            let title_c = if theme.is_dark { 0.098 } else { 0.115 };
            (
                oklch_rgba(fill_l, fill_c, hue, fill_alpha),
                oklch_rgba(border_l, border_c, hue, border_alpha),
                oklch_rgba(bar_l, bar_c, hue, bar_alpha),
                oklch_rgba(title_l, title_c, hue, 1.0),
            )
        }
        None => {
            // Quote / Cite：沉静中性灰（色相 258°，极低彩度）
            let hue = if theme.is_dark { 260.0 } else { 255.0 };
            (
                oklch_rgba(
                    if theme.is_dark { 0.68 } else { 0.45 },
                    0.012,
                    hue,
                    fill_alpha * 0.9,
                ),
                oklch_rgba(
                    if theme.is_dark { 0.68 } else { 0.48 },
                    0.016,
                    hue,
                    border_alpha,
                ),
                oklch_rgba(
                    if theme.is_dark { 0.66 } else { 0.48 },
                    0.020,
                    hue,
                    bar_alpha * 0.88,
                ),
                oklch_rgba(if theme.is_dark { 0.80 } else { 0.36 }, 0.018, hue, 1.0),
            )
        }
    };

    let effective_surface = composite_over(&fill_base, &page_bg);
    let title = adjust_for_contrast(title_raw, &effective_surface, min_title_contrast);
    let icon = with_alpha(&title, if theme.high_contrast { 1.0 } else { 0.92 });

    CalloutPalette {
        fill: fill_base,
        border: border_base,
        bar: bar_base,
        title,
        icon,
        effective_surface,
    }
}

/// 绘制统一 10px 圆角 Callout 语义卡片：柔和语义底色 + 左侧 3px 圆角竖条 + 1px 细腻外描边。
pub fn draw_callout_card(
    cr: &cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    kind: CalloutKind,
    theme: ThemeContext,
) {
    if w < 12.0 || h < 8.0 {
        return;
    }
    let palette = callout_palette(kind, theme);
    let radius = CALLOUT_CARD_RADIUS_PX.min(w * 0.5).min(h * 0.5);

    let _ = cr.save();
    // 1. 卡片圆角底色 + 裁切区内的左侧 3px 语义竖条（确保左缘圆角严丝合缝无突角）
    draw_rounded_rect(cr, x, y, w, h, radius);
    set_source_rgba(cr, &palette.fill);
    let _ = cr.fill_preserve();
    cr.clip();

    let bar_inset_y = 0.0;
    set_source_rgba(cr, &palette.bar);
    cr.rectangle(x, y + bar_inset_y, CALLOUT_BAR_WIDTH_PX, h);
    let _ = cr.fill();
    let _ = cr.restore();

    // 2. 1px 细腻语义外描边（0.5px 像素对齐，防发虚）
    let _ = cr.save();
    let stroke_r = (radius - 0.5).max(0.0);
    draw_rounded_rect(cr, x + 0.5, y + 0.5, w - 1.0, h - 1.0, stroke_r);
    set_source_rgba(cr, &palette.border);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// 在 Callout 标题行左缘原位绘制 14.5px 克制细线 Cairo 矢量小图标（垂直居中对齐）。
pub fn draw_callout_icon(
    cr: &cairo::Context,
    icon_x: f64,
    glyph_top: f64,
    glyph_h: f64,
    kind: CalloutKind,
    theme: ThemeContext,
) {
    let palette = callout_palette(kind, theme);
    let size = CALLOUT_ICON_SIZE_PX;
    let x = icon_x.round();
    let y = (glyph_top + (glyph_h.max(14.0) - size) * 0.50).round();
    let cx = x + size * 0.5;
    let cy = y + size * 0.5;
    let lw = if theme.high_contrast { 1.65 } else { 1.45 };

    let _ = cr.save();
    set_source_rgba(cr, &palette.icon);
    cr.set_line_width(lw);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);

    match kind {
        CalloutKind::Note => {
            // 信息圆圈 (i)
            let r = size * 0.43;
            cr.new_path();
            cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            // 竖笔
            cr.move_to(cx, cy - size * 0.04);
            cr.line_to(cx, cy + size * 0.22);
            let _ = cr.stroke();
            // 顶部圆点
            cr.new_path();
            cr.arc(cx, cy - size * 0.21, 0.95, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
        CalloutKind::Tip => {
            // 轻盈四角星芒 / 灵感微光
            let outer = size * 0.46;
            let inner = size * 0.15;
            cr.new_path();
            cr.move_to(cx, cy - outer);
            cr.curve_to(cx, cy - inner, cx + inner, cy, cx + outer, cy);
            cr.curve_to(cx + inner, cy, cx, cy + inner, cx, cy + outer);
            cr.curve_to(cx, cy + inner, cx - inner, cy, cx - outer, cy);
            cr.curve_to(cx - inner, cy, cx, cy - inner, cx, cy - outer);
            cr.close_path();
            let _ = cr.stroke();
        }
        CalloutKind::Warning => {
            // 柔和圆角警示三角 (!)
            let top_y = y + size * 0.10;
            let bot_y = y + size * 0.88;
            let left_x = x + size * 0.08;
            let right_x = x + size * 0.92;
            cr.new_path();
            cr.move_to(cx, top_y);
            cr.line_to(right_x, bot_y);
            cr.line_to(left_x, bot_y);
            cr.close_path();
            let _ = cr.stroke();
            // 感叹号竖笔
            cr.move_to(cx, y + size * 0.36);
            cr.line_to(cx, y + size * 0.60);
            let _ = cr.stroke();
            // 底部圆点
            cr.new_path();
            cr.arc(cx, y + size * 0.74, 0.90, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
        CalloutKind::Danger => {
            // 警示圆叉 (×)
            let r = size * 0.43;
            cr.new_path();
            cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            let d = size * 0.17;
            cr.move_to(cx - d, cy - d);
            cr.line_to(cx + d, cy + d);
            cr.move_to(cx + d, cy - d);
            cr.line_to(cx - d, cy + d);
            let _ = cr.stroke();
        }
        CalloutKind::Example => {
            // 精致清单三条线
            let lx = x + size * 0.16;
            let rx = x + size * 0.86;
            for frac in [0.26, 0.50, 0.74] {
                let ly = y + size * frac;
                cr.new_path();
                cr.arc(lx, ly, 0.95, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                cr.move_to(x + size * 0.34, ly);
                cr.line_to(rx, ly);
                let _ = cr.stroke();
            }
        }
        CalloutKind::Quote => {
            // 克制双引号
            for offset in [0.22, 0.56] {
                let qx = x + size * offset;
                let qy = y + size * 0.46;
                let rw = size * 0.22;
                let rh = size * 0.24;
                draw_rounded_rect(cr, qx, qy, rw, rh, 1.4);
                let _ = cr.stroke();
                cr.move_to(qx + rw * 0.55, qy);
                cr.curve_to(
                    qx + rw * 0.55,
                    qy - size * 0.16,
                    qx + rw * 0.95,
                    qy - size * 0.22,
                    qx + rw * 1.05,
                    qy - size * 0.22,
                );
                let _ = cr.stroke();
            }
        }
    }

    let _ = cr.restore();
}
