// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use gtk4::gdk;
use libadwaita as adw;

/// Adwaita 默认蓝色强调色回退（`#3584E4`），用于无显示上下文或未初始化状态。
pub const DEFAULT_ACCENT_RGBA: gdk::RGBA = gdk::RGBA::new(0.208, 0.518, 0.894, 1.0);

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

pub fn current_accent_rgba() -> gdk::RGBA {
    ThemeContext::current().accent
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
            find_match_bg: gdk::RGBA::new(0.82, 0.64, 0.10, 0.44),
            find_current_bg: gdk::RGBA::new(0.92, 0.50, 0.12, 0.66),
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
            find_match_bg: gdk::RGBA::new(0.98, 0.86, 0.30, 0.44),
            find_current_bg: gdk::RGBA::new(0.98, 0.60, 0.14, 0.66),
        }
    }
}

#[cfg(test)]
pub fn palette_for_theme(is_dark: bool) -> TagThemePalette {
    let ctx = ThemeContext::current();
    palette_for_theme_with(is_dark, ctx.accent, ctx.high_contrast)
}
