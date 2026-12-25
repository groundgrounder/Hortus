// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use gtk4::gdk;
use libadwaita as adw;

/// Adwaita 默认蓝色强调色回退（`#3584E4`），用于无显示上下文或未初始化状态。
pub const DEFAULT_ACCENT_RGBA: gdk::RGBA = gdk::RGBA::new(0.208, 0.518, 0.894, 1.0);
/// Adwaita 深色/浅色基准表面与前景色（供正文、代码卡、终端与符号图标单一真相源共享）。
pub const ADWAITA_DARK_BG: gdk::RGBA =
    gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
pub const ADWAITA_DARK_FG: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
pub const ADWAITA_LIGHT_BG: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
pub const ADWAITA_LIGHT_FG: gdk::RGBA =
    gdk::RGBA::new(46.0 / 255.0, 46.0 / 255.0, 50.0 / 255.0, 1.0);
pub const TRANSPARENT_RGBA: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);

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

pub fn with_alpha(c: &gdk::RGBA, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(c.red(), c.green(), c.blue(), alpha.clamp(0.0, 1.0))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeContext {
    pub is_dark: bool,
    pub high_contrast: bool,
    pub accent: gdk::RGBA,
}

impl ThemeContext {
    pub fn current() -> Self {
        if adw::is_initialized() {
            let mgr = adw::StyleManager::default();
            let raw_accent = mgr.accent_color_rgba();
            let accent = if raw_accent.alpha() > 0.05 {
                gdk::RGBA::new(raw_accent.red(), raw_accent.green(), raw_accent.blue(), 1.0)
            } else {
                DEFAULT_ACCENT_RGBA
            };
            Self {
                is_dark: mgr.is_dark(),
                high_contrast: mgr.is_high_contrast(),
                accent,
            }
        } else {
            Self {
                is_dark: false,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            }
        }
    }
}

fn srgb_to_linear(channel: f32) -> f64 {
    let c = f64::from(channel.clamp(0.0, 1.0));
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// 按 WCAG 2.1 标准计算 sRGB 颜色的相对亮度（`0.0..=1.0`）。
pub fn relative_luminance(c: &gdk::RGBA) -> f64 {
    0.2126 * srgb_to_linear(c.red())
        + 0.7152 * srgb_to_linear(c.green())
        + 0.0722 * srgb_to_linear(c.blue())
}

/// 按 WCAG 2.1 标准计算两色对比度（`1.0..=21.0`）。
pub fn contrast_ratio(a: &gdk::RGBA, b: &gdk::RGBA) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// 基于真实表面背景亮度自动判别深底/浅底，不盲信单一布尔标志。
pub fn is_dark_color(bg: &gdk::RGBA) -> bool {
    relative_luminance(bg) < 0.179
}

/// 将前景色按 Porter-Duff `source-over` 合成到不透明底色上。
pub fn composite_over(fg: &gdk::RGBA, bg: &gdk::RGBA) -> gdk::RGBA {
    let a = fg.alpha().clamp(0.0, 1.0);
    let inv = 1.0 - a;
    gdk::RGBA::new(
        (fg.red() * a + bg.red() * inv).clamp(0.0, 1.0),
        (fg.green() * a + bg.green() * inv).clamp(0.0, 1.0),
        (fg.blue() * a + bg.blue() * inv).clamp(0.0, 1.0),
        1.0,
    )
}

/// 在不透明 RGB 空间对两色做线性混合（`t = 0.0` 返回 `base`，`t = 1.0` 返回 `target`）。
pub fn blend_rgba(base: &gdk::RGBA, target: &gdk::RGBA, t: f32) -> gdk::RGBA {
    let k = t.clamp(0.0, 1.0);
    let inv = 1.0 - k;
    gdk::RGBA::new(
        (base.red() * inv + target.red() * k).clamp(0.0, 1.0),
        (base.green() * inv + target.green() * k).clamp(0.0, 1.0),
        (base.blue() * inv + target.blue() * k).clamp(0.0, 1.0),
        1.0,
    )
}

/// 在保持色相的前提下，将 `color` 朝高对比极点微调直至满足 `min_contrast`。
pub fn adjust_for_contrast(color: gdk::RGBA, bg: &gdk::RGBA, min_contrast: f64) -> gdk::RGBA {
    let opaque = composite_over(&color, bg);
    if contrast_ratio(&opaque, bg) >= min_contrast {
        return opaque;
    }
    let pole = if is_dark_color(bg) {
        gdk::RGBA::new(0.98, 0.99, 1.0, 1.0)
    } else {
        gdk::RGBA::new(0.05, 0.06, 0.08, 1.0)
    };
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        let candidate = blend_rgba(&opaque, &pole, mid);
        if contrast_ratio(&candidate, bg) >= min_contrast {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend_rgba(&opaque, &pole, hi)
}

/// 基于强调色生成同色系微偏移邻色（用于区分 `#标签` 与 `[[双链]]`）。
fn accent_tag_neighbor(accent: &gdk::RGBA, is_dark: bool) -> gdk::RGBA {
    let tint = if is_dark {
        gdk::RGBA::new(0.24, 0.78, 0.82, 1.0)
    } else {
        gdk::RGBA::new(0.06, 0.48, 0.56, 1.0)
    };
    blend_rgba(accent, &tint, 0.28)
}

pub struct TagThemePalette {
    pub marker: gdk::RGBA,
    pub codeblock_bg: gdk::RGBA,
    pub quote: gdk::RGBA,
    pub link: gdk::RGBA,
    pub tag: gdk::RGBA,
    pub highlight_bg: gdk::RGBA,
    pub comment: gdk::RGBA,
    pub frontmatter: gdk::RGBA,
    pub fm_badge: gdk::RGBA,
    pub fm_key: gdk::RGBA,
    pub fm_value: gdk::RGBA,
    pub fm_tag: gdk::RGBA,
    pub fm_sep: gdk::RGBA,
    pub unresolved_link: gdk::RGBA,
    pub task: gdk::RGBA,
    pub task_done_text: gdk::RGBA,
    pub find_match_bg: gdk::RGBA,
    pub find_current_bg: gdk::RGBA,
}

pub fn palette_for_theme_with(
    is_dark: bool,
    accent: gdk::RGBA,
    high_contrast: bool,
) -> TagThemePalette {
    let surface_bg = if is_dark {
        gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0)
    } else {
        gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
    };
    let min_accent_contrast = if high_contrast { 6.5 } else { 4.5 };
    let accent_opaque = gdk::RGBA::new(accent.red(), accent.green(), accent.blue(), 1.0);
    // 标准模式轻微柔化高饱和强调色（高对比保持纯强调色），同时严格通过 WCAG 对比度校验。
    let link_seed = if high_contrast {
        accent_opaque
    } else {
        let soften_target = if is_dark {
            gdk::RGBA::new(0.76, 0.80, 0.86, 1.0)
        } else {
            gdk::RGBA::new(0.24, 0.28, 0.36, 1.0)
        };
        blend_rgba(&accent_opaque, &soften_target, 0.14)
    };
    let link = adjust_for_contrast(link_seed, &surface_bg, min_accent_contrast);
    let tag = adjust_for_contrast(
        accent_tag_neighbor(&accent_opaque, is_dark),
        &surface_bg,
        min_accent_contrast,
    );
    let fm_tag_seed = if high_contrast {
        tag
    } else {
        let mute_target = if is_dark {
            gdk::RGBA::new(0.68, 0.72, 0.78, 1.0)
        } else {
            gdk::RGBA::new(0.34, 0.38, 0.45, 1.0)
        };
        blend_rgba(&tag, &mute_target, 0.24)
    };
    let fm_tag = adjust_for_contrast(fm_tag_seed, &surface_bg, min_accent_contrast);
    let min_done_contrast = if high_contrast { 7.0 } else { 4.8 };
    let task_done_seed = if is_dark {
        gdk::RGBA::new(0.58, 0.61, 0.66, 1.0)
    } else {
        gdk::RGBA::new(0.41, 0.44, 0.49, 1.0)
    };
    let task_done_text = adjust_for_contrast(task_done_seed, &surface_bg, min_done_contrast);

    if is_dark {
        TagThemePalette {
            marker: gdk::RGBA::new(0.64, 0.68, 0.74, if high_contrast { 0.88 } else { 0.66 }),
            codeblock_bg: gdk::RGBA::new(1.0, 1.0, 1.0, if high_contrast { 0.135 } else { 0.092 }),
            quote: gdk::RGBA::new(0.73, 0.77, 0.83, if high_contrast { 0.98 } else { 0.90 }),
            link,
            tag,
            highlight_bg: gdk::RGBA::new(0.92, 0.72, 0.16, if high_contrast { 0.42 } else { 0.30 }),
            comment: gdk::RGBA::new(0.62, 0.66, 0.73, if high_contrast { 0.86 } else { 0.72 }),
            frontmatter: gdk::RGBA::new(0.66, 0.70, 0.77, if high_contrast { 0.92 } else { 0.82 }),
            fm_badge: gdk::RGBA::new(0.64, 0.68, 0.75, if high_contrast { 0.92 } else { 0.64 }),
            fm_key: gdk::RGBA::new(0.62, 0.66, 0.73, if high_contrast { 0.88 } else { 0.62 }),
            fm_value: gdk::RGBA::new(0.86, 0.89, 0.94, if high_contrast { 0.98 } else { 0.90 }),
            fm_tag,
            fm_sep: gdk::RGBA::new(0.62, 0.66, 0.73, if high_contrast { 0.65 } else { 0.38 }),
            unresolved_link: gdk::RGBA::new(
                0.66,
                0.70,
                0.76,
                if high_contrast { 0.96 } else { 0.88 },
            ),
            task: link,
            task_done_text,
            find_match_bg: if high_contrast {
                gdk::RGBA::new(0.88, 0.70, 0.08, 0.58)
            } else {
                gdk::RGBA::new(0.82, 0.64, 0.10, 0.44)
            },
            find_current_bg: if high_contrast {
                gdk::RGBA::new(0.98, 0.46, 0.08, 0.84)
            } else {
                gdk::RGBA::new(0.92, 0.50, 0.12, 0.66)
            },
        }
    } else {
        TagThemePalette {
            marker: gdk::RGBA::new(0.42, 0.45, 0.50, if high_contrast { 0.85 } else { 0.62 }),
            codeblock_bg: gdk::RGBA::new(0.0, 0.0, 0.0, if high_contrast { 0.095 } else { 0.060 }),
            quote: gdk::RGBA::new(0.35, 0.39, 0.44, if high_contrast { 0.98 } else { 0.92 }),
            link,
            tag,
            highlight_bg: gdk::RGBA::new(0.97, 0.84, 0.20, if high_contrast { 0.45 } else { 0.34 }),
            comment: gdk::RGBA::new(0.42, 0.46, 0.51, if high_contrast { 0.86 } else { 0.72 }),
            frontmatter: gdk::RGBA::new(0.40, 0.44, 0.50, if high_contrast { 0.90 } else { 0.80 }),
            fm_badge: gdk::RGBA::new(0.38, 0.42, 0.48, if high_contrast { 0.90 } else { 0.62 }),
            fm_key: gdk::RGBA::new(0.40, 0.44, 0.50, if high_contrast { 0.86 } else { 0.60 }),
            fm_value: gdk::RGBA::new(0.18, 0.21, 0.26, if high_contrast { 0.98 } else { 0.90 }),
            fm_tag,
            fm_sep: gdk::RGBA::new(0.40, 0.44, 0.50, if high_contrast { 0.65 } else { 0.36 }),
            unresolved_link: gdk::RGBA::new(
                0.46,
                0.50,
                0.56,
                if high_contrast { 0.96 } else { 0.88 },
            ),
            task: link,
            task_done_text,
            find_match_bg: if high_contrast {
                gdk::RGBA::new(0.96, 0.82, 0.14, 0.62)
            } else {
                gdk::RGBA::new(0.98, 0.86, 0.30, 0.44)
            },
            find_current_bg: if high_contrast {
                gdk::RGBA::new(0.95, 0.44, 0.04, 0.86)
            } else {
                gdk::RGBA::new(0.98, 0.60, 0.14, 0.66)
            },
        }
    }
}

/// 当符号图标未收到主题色或深色模式下被外部 CSS 压暗时使用的主题清晰前景色。
pub fn symbolic_fallback_fg(ctx: ThemeContext) -> gdk::RGBA {
    if ctx.is_dark {
        if ctx.high_contrast {
            ADWAITA_DARK_FG
        } else {
            gdk::RGBA::new(0.95, 0.96, 0.98, 1.0)
        }
    } else if ctx.high_contrast {
        gdk::RGBA::new(0.0, 0.0, 0.0, 1.0)
    } else {
        gdk::RGBA::new(0.12, 0.13, 0.16, 0.92)
    }
}

/// 知识面板搜索命中词 Pango 标记的 `(背景色, 前景色)` 十六进制配对（浅/深/高对比均满足清晰可读）。
pub fn search_hit_markup_hex(theme: ThemeContext) -> (&'static str, &'static str) {
    match (theme.is_dark, theme.high_contrast) {
        (false, false) => ("#FCE8A6", "#231B04"),
        (false, true) => ("#F7D354", "#0C0900"),
        (true, false) => ("#5E4A16", "#FFF2C2"),
        (true, true) => ("#7D6112", "#FFFFFF"),
    }
}

/// 图表专注视图画布底色（响应浅/深/高对比度）。
pub fn focus_canvas_bg(ctx: ThemeContext) -> gdk::RGBA {
    match (ctx.is_dark, ctx.high_contrast) {
        (true, true) => gdk::RGBA::new(0.07, 0.08, 0.10, 1.0),
        (true, false) => gdk::RGBA::new(0.11, 0.12, 0.14, 1.0),
        (false, true) => ADWAITA_LIGHT_BG,
        (false, false) => gdk::RGBA::new(0.98, 0.98, 0.99, 1.0),
    }
}

/// 自动化圆角截图外缘 1px 闭合边框颜色（与 `.solid-csd` 深浅色边线一致）。
#[cfg(feature = "automation")]
pub fn screenshot_csd_border_color(is_dark: bool) -> gdk::RGBA {
    if is_dark {
        gdk::RGBA::new(77.0 / 255.0, 77.0 / 255.0, 81.0 / 255.0, 1.0)
    } else {
        gdk::RGBA::new(225.0 / 255.0, 225.0 / 255.0, 225.0 / 255.0, 1.0)
    }
}

/// 图表悬停高亮叠层 `(fill, border)` 配色（同时响应强调色与高对比度）。
pub fn diagram_hover_colors(ctx: ThemeContext) -> (gdk::RGBA, gdk::RGBA) {
    let accent_opaque = with_alpha(&ctx.accent, 1.0);
    let fill_a = if ctx.high_contrast { 0.22 } else { 0.11 };
    let border_a = if ctx.high_contrast { 0.90 } else { 0.50 };
    (
        with_alpha(&accent_opaque, fill_a),
        with_alpha(&accent_opaque, border_a),
    )
}

/// 源码跳转目标行瞬时高亮底色（响应强调色与透明度衰减）。
pub fn source_line_highlight_color(ctx: ThemeContext, opacity: f32) -> gdk::RGBA {
    with_alpha(&ctx.accent, opacity)
}

/// Pango 隐形占位前景色（非零极小 alpha + 对齐底色 RGB，规避 Pango 将 alpha=0 视为未设置）。
pub fn masked_placeholder_fg(is_dark: bool) -> gdk::RGBA {
    let base = if is_dark {
        ADWAITA_DARK_BG
    } else {
        ADWAITA_LIGHT_BG
    };
    with_alpha(&base, 0.002)
}

/// 行内公式回退错误标签 `(bg, fg)` 配色（均响应深浅色与高对比度）。
pub fn math_fallback_colors(ctx: ThemeContext) -> (gdk::RGBA, gdk::RGBA) {
    let bg = if ctx.is_dark {
        gdk::RGBA::new(
            0.95,
            0.48,
            0.45,
            if ctx.high_contrast { 0.26 } else { 0.14 },
        )
    } else {
        gdk::RGBA::new(
            0.76,
            0.18,
            0.18,
            if ctx.high_contrast { 0.20 } else { 0.10 },
        )
    };
    let fg = match (ctx.is_dark, ctx.high_contrast) {
        (true, true) => gdk::RGBA::new(1.0, 0.86, 0.84, 1.0),
        (true, false) => gdk::RGBA::new(0.99, 0.72, 0.69, 1.0),
        (false, true) => gdk::RGBA::new(0.46, 0.06, 0.06, 1.0),
        (false, false) => gdk::RGBA::new(0.62, 0.14, 0.14, 1.0),
    };
    (bg, fg)
}

/// 行内代码圆角淡底 `(fill, border)` 配色（标准模式无框淡底，高对比保留清晰描边）。
pub fn inline_code_pill_colors_for_theme(theme: ThemeContext) -> (gdk::RGBA, gdk::RGBA) {
    match (theme.is_dark, theme.high_contrast) {
        (false, false) => (gdk::RGBA::new(0.22, 0.27, 0.36, 0.075), TRANSPARENT_RGBA),
        (false, true) => (
            gdk::RGBA::new(0.16, 0.22, 0.32, 0.115),
            gdk::RGBA::new(0.16, 0.22, 0.32, 0.34),
        ),
        (true, false) => (gdk::RGBA::new(0.76, 0.82, 0.90, 0.115), TRANSPARENT_RGBA),
        (true, true) => (
            gdk::RGBA::new(0.82, 0.88, 0.96, 0.16),
            gdk::RGBA::new(0.82, 0.88, 0.96, 0.38),
        ),
    }
}

/// 列表项目符号与任务复选框语义配色 `(bullet, checkbox_border, checkbox_fill, checkmark)`。
pub fn list_marker_colors_for_theme(
    theme: ThemeContext,
    fg: &gdk::RGBA,
) -> (gdk::RGBA, gdk::RGBA, gdk::RGBA, gdk::RGBA) {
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
    (bullet, checkbox_border, checkbox_fill, checkmark)
}

/// Callout 语义卡片调色令牌 `(fill, border, bar, title, icon, effective_surface)`。
pub fn callout_palette_tokens(
    oklch_hue: Option<f64>,
    theme: ThemeContext,
) -> (
    gdk::RGBA,
    gdk::RGBA,
    gdk::RGBA,
    gdk::RGBA,
    gdk::RGBA,
    gdk::RGBA,
) {
    let page_bg = if theme.is_dark {
        ADWAITA_DARK_BG
    } else {
        ADWAITA_LIGHT_BG
    };
    let min_title_contrast = if theme.high_contrast { 6.5 } else { 4.8 };
    let (fill_alpha, border_alpha, bar_alpha) = match (theme.is_dark, theme.high_contrast) {
        (false, false) => (0.062f32, 0.17f32, 0.78f32),
        (false, true) => (0.095f32, 0.44f32, 0.96f32),
        (true, false) => (0.105f32, 0.24f32, 0.82f32),
        (true, true) => (0.145f32, 0.50f32, 0.96f32),
    };
    let (fill_base, border_base, bar_base, title_raw) = match oklch_hue {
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
    (
        fill_base,
        border_base,
        bar_base,
        title,
        icon,
        effective_surface,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeSyntaxPalette {
    pub card_bg: gdk::RGBA,
    pub plain: gdk::RGBA,
    pub keyword: gdk::RGBA,
    pub string: gdk::RGBA,
    pub comment: gdk::RGBA,
    pub number: gdk::RGBA,
    pub type_name: gdk::RGBA,
    pub function: gdk::RGBA,
    pub attribute: gdk::RGBA,
}

const CODE_CARD_DARK_TINT_ALPHA: f32 = 0.052;
const CODE_CARD_LIGHT_TINT_ALPHA: f32 = 0.052;

/// 按当前暗色/亮色/高对比度与强调色上下文合成代码卡片语法高亮调色板。
pub fn code_syntax_palette_for(ctx: ThemeContext) -> CodeSyntaxPalette {
    let card_bg = if ctx.is_dark {
        composite_over(
            &gdk::RGBA::new(1.0, 1.0, 1.0, CODE_CARD_DARK_TINT_ALPHA),
            &ADWAITA_DARK_BG,
        )
    } else {
        composite_over(
            &gdk::RGBA::new(
                51.0 / 255.0,
                51.0 / 255.0,
                56.0 / 255.0,
                CODE_CARD_LIGHT_TINT_ALPHA,
            ),
            &ADWAITA_LIGHT_BG,
        )
    };
    let min_main = if ctx.high_contrast { 7.0 } else { 4.8 };
    let min_plain = if ctx.high_contrast { 9.0 } else { 7.0 };
    let min_comment = if ctx.high_contrast { 4.6 } else { 3.6 };
    let accent_opaque = with_alpha(&ctx.accent, 1.0);

    if ctx.is_dark {
        let fn_seed = oklch_rgba(0.76, 0.088, 252.0, 1.0);
        let fn_base = blend_rgba(&fn_seed, &accent_opaque, 0.16);
        CodeSyntaxPalette {
            card_bg,
            plain: adjust_for_contrast(oklch_rgba(0.925, 0.010, 260.0, 1.0), &card_bg, min_plain),
            keyword: adjust_for_contrast(oklch_rgba(0.77, 0.092, 286.0, 1.0), &card_bg, min_main),
            string: adjust_for_contrast(oklch_rgba(0.78, 0.082, 154.0, 1.0), &card_bg, min_main),
            comment: adjust_for_contrast(
                oklch_rgba(0.65, 0.016, 258.0, 1.0),
                &card_bg,
                min_comment,
            ),
            number: adjust_for_contrast(oklch_rgba(0.79, 0.088, 66.0, 1.0), &card_bg, min_main),
            type_name: adjust_for_contrast(oklch_rgba(0.78, 0.078, 192.0, 1.0), &card_bg, min_main),
            function: adjust_for_contrast(fn_base, &card_bg, min_main),
            attribute: adjust_for_contrast(oklch_rgba(0.76, 0.092, 12.0, 1.0), &card_bg, min_main),
        }
    } else {
        let fn_seed = oklch_rgba(0.45, 0.098, 252.0, 1.0);
        let fn_base = blend_rgba(&fn_seed, &accent_opaque, 0.16);
        CodeSyntaxPalette {
            card_bg,
            plain: adjust_for_contrast(oklch_rgba(0.24, 0.014, 255.0, 1.0), &card_bg, min_plain),
            keyword: adjust_for_contrast(oklch_rgba(0.45, 0.102, 286.0, 1.0), &card_bg, min_main),
            string: adjust_for_contrast(oklch_rgba(0.45, 0.088, 154.0, 1.0), &card_bg, min_main),
            comment: adjust_for_contrast(
                oklch_rgba(0.51, 0.016, 255.0, 1.0),
                &card_bg,
                min_comment,
            ),
            number: adjust_for_contrast(oklch_rgba(0.46, 0.096, 66.0, 1.0), &card_bg, min_main),
            type_name: adjust_for_contrast(oklch_rgba(0.45, 0.082, 192.0, 1.0), &card_bg, min_main),
            function: adjust_for_contrast(fn_base, &card_bg, min_main),
            attribute: adjust_for_contrast(oklch_rgba(0.46, 0.102, 12.0, 1.0), &card_bg, min_main),
        }
    }
}

#[cfg(test)]
pub fn palette_for_theme(is_dark: bool) -> TagThemePalette {
    let ctx = ThemeContext::current();
    palette_for_theme_with(is_dark, ctx.accent, ctx.high_contrast)
}
