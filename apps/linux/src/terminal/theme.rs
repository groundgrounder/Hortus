// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! VTE4 终端实时主题解析与调色板合成：
//! 从当前生效的 GTK4/libadwaita CSS 级联动态读取真实表面背景/前景色、系统强调色与高对比度状态，
//! 基于 WCAG 相对亮度自动判别深/浅底并合成满足 AA 对比度（`>= 4.5:1`）的协调 16 色与光标/选区配色。

use crate::platform::style::{
    ThemeContext, adjust_for_contrast, blend_rgba, composite_over, contrast_ratio, is_dark_color,
};
use gtk4::gdk;
use gtk4::graphene;
use gtk4::prelude::*;
use vte4::prelude::*;

const ADWAITA_DARK_BG: gdk::RGBA = gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
const ADWAITA_DARK_FG: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
const ADWAITA_LIGHT_BG: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
const ADWAITA_LIGHT_FG: gdk::RGBA = gdk::RGBA::new(46.0 / 255.0, 46.0 / 255.0, 50.0 / 255.0, 1.0);

fn rgb(r: u8, g: u8, b: u8) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        1.0,
    )
}

#[derive(Clone, Debug)]
pub struct TerminalPalette {
    pub bg: gdk::RGBA,
    pub fg: gdk::RGBA,
    pub bold: gdk::RGBA,
    pub cursor: gdk::RGBA,
    pub cursor_fg: gdk::RGBA,
    pub highlight_bg: gdk::RGBA,
    pub highlight_fg: gdk::RGBA,
    pub ansi: [gdk::RGBA; 16],
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub is_dark: bool,
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub high_contrast: bool,
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub fg_bg_contrast: f64,
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub container_bg: gdk::RGBA,
}

impl TerminalPalette {
    /// 计算两色最大单通道绝对误差（`0.0..=1.0`），用于校验终端背景与外框背景的一致性。
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub fn max_channel_diff(a: &gdk::RGBA, b: &gdk::RGBA) -> f32 {
        (a.red() - b.red())
            .abs()
            .max((a.green() - b.green()).abs())
            .max((a.blue() - b.blue()).abs())
    }
}

/// 尝试从已映射的 `.hortus-terminal-surface` 容器内边距像素采样其真实渲染的背景色。
///
/// 通过所属 `GtkNative` 的 `GskRenderer` 仅光栅化 1×1 像素（位于容器内边距左上角，避开 VTE 画布），
/// 完整兼容 `@view_bg_color`、`--view-bg-color`、半透明叠加以及直接覆写 `.hortus-terminal-surface` 的任意自定义 GTK4 主题。
pub fn sample_mapped_surface_bg(viewport: &gtk4::Widget) -> Option<gdk::RGBA> {
    if !viewport.is_mapped() {
        return None;
    }
    let w = viewport.width();
    let h = viewport.height();
    if w < 4 || h < 4 {
        return None;
    }
    let native = viewport.native()?;
    let renderer = gtk4::prelude::NativeExt::renderer(&native)?;
    let native_widget: gtk4::Widget = native.clone().upcast();
    let nw = native_widget.width();
    let nh = native_widget.height();
    if nw <= 0 || nh <= 0 {
        return None;
    }
    let vp_bounds = viewport.compute_bounds(&native_widget)?;
    // 采样点取在 .hortus-terminal-viewport 左侧内边距竖直中线处（12px left padding 的 x+6，y 居中），
    // 既避开 VTE 画布又远离窗口圆角裁切区。
    let sample_x = (vp_bounds.x() + 6.0).clamp(0.0, (nw - 1) as f32);
    let sample_y =
        (vp_bounds.y() + (vp_bounds.height() * 0.5).max(4.0)).clamp(0.0, (nh - 1) as f32);

    let paintable = gtk4::WidgetPaintable::new(Some(&native_widget));
    let snapshot = gtk4::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(nw), f64::from(nh));
    let node = snapshot.to_node()?;
    let sample_rect = graphene::Rect::new(sample_x, sample_y, 1.0, 1.0);
    let texture = renderer.render_texture(&node, Some(&sample_rect));
    let mut pixel = [0u8; 4];
    texture.download(&mut pixel, 4);
    // `gdk::Texture::download` 输出平台原生字节序的 `CAIRO_FORMAT_ARGB32`（预乘 alpha）。
    let argb = u32::from_ne_bytes(pixel);
    let a = ((argb >> 24) & 0xff) as f32 / 255.0;
    if a < 0.5 {
        return None;
    }
    let r = (((argb >> 16) & 0xff) as f32 / 255.0 / a).clamp(0.0, 1.0);
    let g = (((argb >> 8) & 0xff) as f32 / 255.0 / a).clamp(0.0, 1.0);
    let b = ((argb & 0xff) as f32 / 255.0 / a).clamp(0.0, 1.0);
    Some(gdk::RGBA::new(r, g, b, 1.0))
}

/// 从当前 GTK4/libadwaita CSS 级联解析终端容器的真实背景色与前景色。
///
/// 解析优先级：
/// 1. 已映射容器实际绘制的背景 `ColorNode`（完整兼容直接覆写 `.hortus-terminal-surface` 的用户主题）；
/// 2. `.hortus-terminal-bg-probe` 探针控件的解析前景色（对应 `@view_bg_color`，未映射/单测时同样生效）；
/// 3. 与 Adwaita Light/Dark 一致的保底回退。
pub fn resolve_surface_colors(
    viewport: &gtk4::Widget,
    bg_probe: &gtk4::Widget,
    fallback_dark: bool,
) -> (gdk::RGBA, gdk::RGBA) {
    let fallback_bg = if fallback_dark {
        ADWAITA_DARK_BG
    } else {
        ADWAITA_LIGHT_BG
    };
    let fallback_fg = if fallback_dark {
        ADWAITA_DARK_FG
    } else {
        ADWAITA_LIGHT_FG
    };

    if !gtk4::is_initialized() || viewport.root().is_none() {
        return (fallback_bg, fallback_fg);
    }

    let raw_bg = sample_mapped_surface_bg(viewport).unwrap_or_else(|| {
        let probed = bg_probe.color();
        if probed.alpha() > 0.05 {
            probed
        } else {
            fallback_bg
        }
    });
    let bg = if raw_bg.alpha() >= 0.99 {
        gdk::RGBA::new(raw_bg.red(), raw_bg.green(), raw_bg.blue(), 1.0)
    } else {
        composite_over(&raw_bg, &fallback_bg)
    };

    let probed_fg = viewport.color();
    let raw_fg = if probed_fg.alpha() > 0.05 {
        probed_fg
    } else {
        fallback_fg
    };
    let fg = composite_over(&raw_fg, &bg);

    (bg, fg)
}

/// 根据解析到的真实表面色、系统强调色与高对比度模式合成完整 VTE 调色板。
pub fn synthesize_terminal_palette(
    raw_bg: gdk::RGBA,
    raw_fg: gdk::RGBA,
    accent: gdk::RGBA,
    high_contrast: bool,
) -> TerminalPalette {
    let bg = gdk::RGBA::new(raw_bg.red(), raw_bg.green(), raw_bg.blue(), 1.0);
    let is_dark = is_dark_color(&bg);
    let fg_base = composite_over(&raw_fg, &bg);
    let min_fg_contrast = if high_contrast { 7.0 } else { 4.5 };
    let fg = adjust_for_contrast(fg_base, &bg, min_fg_contrast);
    let fg_bg_contrast = contrast_ratio(&fg, &bg);

    let accent_opaque = gdk::RGBA::new(accent.red(), accent.green(), accent.blue(), 1.0);
    let pole_bright = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
    let pole_dark = gdk::RGBA::new(0.05, 0.06, 0.08, 1.0);

    let bold = if is_dark {
        adjust_for_contrast(
            blend_rgba(&fg, &pole_bright, if high_contrast { 0.35 } else { 0.16 }),
            &bg,
            min_fg_contrast,
        )
    } else {
        adjust_for_contrast(
            blend_rgba(&fg, &pole_dark, if high_contrast { 0.35 } else { 0.16 }),
            &bg,
            min_fg_contrast,
        )
    };

    // 光标柔和联动强调色（高对比模式直接确保强对比辨识度）
    let cursor_base = if high_contrast {
        blend_rgba(&fg, &accent_opaque, 0.25)
    } else {
        blend_rgba(&accent_opaque, &fg, 0.18)
    };
    let cursor = adjust_for_contrast(cursor_base, &bg, if high_contrast { 5.5 } else { 4.5 });

    // 光标覆盖字符前景色：在真实背景与纯黑/纯白极点间择最高对比，数学上必然满足 >= 4.5:1
    let pure_black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
    let cursor_fg_candidates = [bg, pole_bright, pure_black];
    let cursor_fg = cursor_fg_candidates
        .into_iter()
        .max_by(|a, b| {
            contrast_ratio(a, &cursor)
                .partial_cmp(&contrast_ratio(b, &cursor))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(bg);

    // 选区背景与强调色一致，选区文字保证 AA/AAA 对比度
    let hl_mix = match (is_dark, high_contrast) {
        (true, true) => 0.56,
        (true, false) => 0.36,
        (false, true) => 0.44,
        (false, false) => 0.24,
    };
    let highlight_bg = blend_rgba(&bg, &accent_opaque, hl_mix);
    let highlight_fg = adjust_for_contrast(fg, &highlight_bg, min_fg_contrast);

    let ansi = synthesize_ansi_16(&bg, &fg, is_dark, high_contrast);

    TerminalPalette {
        bg,
        fg,
        bold,
        cursor,
        cursor_fg,
        highlight_bg,
        highlight_fg,
        ansi,
        is_dark,
        high_contrast,
        fg_bg_contrast,
        container_bg: bg,
    }
}

fn synthesize_ansi_16(
    bg: &gdk::RGBA,
    fg: &gdk::RGBA,
    is_dark: bool,
    high_contrast: bool,
) -> [gdk::RGBA; 16] {
    let min_ansi = if high_contrast { 5.5 } else { 4.5 };
    let white = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
    let black = gdk::RGBA::new(0.06, 0.07, 0.09, 1.0);

    // 索引 0/8 锚定背景阶梯，7/15 锚定前景阶梯（深/浅底均保持自然可读与极性正确）
    let (c0, c8, c7, c15) = if is_dark {
        (
            blend_rgba(bg, fg, 0.14),
            blend_rgba(bg, fg, if high_contrast { 0.56 } else { 0.46 }),
            blend_rgba(bg, fg, 0.86),
            blend_rgba(fg, &white, 0.35),
        )
    } else {
        (
            blend_rgba(fg, &black, 0.18),
            blend_rgba(bg, fg, if high_contrast { 0.64 } else { 0.54 }),
            blend_rgba(bg, fg, 0.24),
            blend_rgba(bg, &white, 0.50),
        )
    };

    let (base_chroma, bright_chroma) = if is_dark {
        (
            [
                rgb(240, 102, 108), // 1 Red
                rgb(94, 211, 134),  // 2 Green
                rgb(238, 198, 92),  // 3 Yellow
                rgb(104, 168, 240), // 4 Blue
                rgb(200, 128, 224), // 5 Magenta
                rgb(92, 204, 200),  // 6 Cyan
            ],
            [
                rgb(252, 134, 138), // 9 Bright Red
                rgb(126, 232, 162), // 10 Bright Green
                rgb(250, 218, 124), // 11 Bright Yellow
                rgb(138, 192, 250), // 12 Bright Blue
                rgb(220, 158, 242), // 13 Bright Magenta
                rgb(126, 224, 222), // 14 Bright Cyan
            ],
        )
    } else {
        (
            [
                rgb(192, 28, 40),  // 1 Red
                rgb(32, 118, 62),  // 2 Green
                rgb(148, 96, 0),   // 3 Yellow
                rgb(26, 104, 206), // 4 Blue
                rgb(136, 56, 168), // 5 Magenta
                rgb(18, 118, 128), // 6 Cyan
            ],
            [
                rgb(214, 42, 54),  // 9 Bright Red
                rgb(26, 134, 68),  // 10 Bright Green
                rgb(168, 108, 0),  // 11 Bright Yellow
                rgb(38, 118, 224), // 12 Bright Blue
                rgb(156, 72, 188), // 13 Bright Magenta
                rgb(24, 134, 146), // 14 Bright Cyan
            ],
        )
    };

    let adj = |c: gdk::RGBA| adjust_for_contrast(c, bg, min_ansi);

    [
        c0,
        adj(base_chroma[0]),
        adj(base_chroma[1]),
        adj(base_chroma[2]),
        adj(base_chroma[3]),
        adj(base_chroma[4]),
        adj(base_chroma[5]),
        c7,
        c8,
        adj(bright_chroma[0]),
        adj(bright_chroma[1]),
        adj(bright_chroma[2]),
        adj(bright_chroma[3]),
        adj(bright_chroma[4]),
        adj(bright_chroma[5]),
        c15,
    ]
}

/// 将解析并合成的调色板实时应用到 `vte4::Terminal`（含粗体、光标及光标前景、选区及选区前景）。
pub fn apply_vte_theme(
    vte: &vte4::Terminal,
    viewport: &gtk4::Widget,
    bg_probe: &gtk4::Widget,
) -> TerminalPalette {
    let ctx = ThemeContext::current();
    let (bg, fg) = resolve_surface_colors(viewport, bg_probe, ctx.is_dark);
    let mut palette = synthesize_terminal_palette(bg, fg, ctx.accent, ctx.high_contrast);
    palette.container_bg = bg;
    apply_palette_to_vte(vte, &palette);
    palette
}

pub fn apply_palette_to_vte(vte: &vte4::Terminal, palette: &TerminalPalette) {
    let refs: [&gdk::RGBA; 16] = std::array::from_fn(|i| &palette.ansi[i]);
    vte.set_colors(Some(&palette.fg), Some(&palette.bg), &refs);
    vte.set_color_bold(Some(&palette.bold));
    vte.set_color_cursor(Some(&palette.cursor));
    vte.set_color_cursor_foreground(Some(&palette.cursor_fg));
    vte.set_color_highlight(Some(&palette.highlight_bg));
    vte.set_color_highlight_foreground(Some(&palette.highlight_fg));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::style::DEFAULT_ACCENT_RGBA;
    use libadwaita as adw;
    use libadwaita::prelude::*;

    #[test]
    fn synthesize_palette_auto_detects_dark_and_light_and_meets_wcag_aa() {
        let cases = [
            // Adwaita Dark
            ("adwaita-dark", rgb(30, 30, 30), rgb(255, 255, 255), true),
            // Adwaita Light
            ("adwaita-light", rgb(255, 255, 255), rgb(46, 46, 50), false),
            // Catppuccin Mocha
            (
                "catppuccin-mocha",
                rgb(30, 30, 46),
                rgb(205, 214, 244),
                true,
            ),
            // Nord Polar Night
            ("nord", rgb(46, 52, 64), rgb(236, 239, 244), true),
            // Catppuccin Latte
            (
                "catppuccin-latte",
                rgb(239, 241, 245),
                rgb(76, 79, 105),
                false,
            ),
            // 低对比度退化前景也须被自动抬升至 >= 4.5:1
            ("low-contrast-dark", rgb(32, 34, 40), rgb(90, 94, 102), true),
            (
                "low-contrast-light",
                rgb(245, 246, 248),
                rgb(175, 178, 185),
                false,
            ),
        ];

        for (name, bg, fg, expect_dark) in cases {
            let pal = synthesize_terminal_palette(bg, fg, DEFAULT_ACCENT_RGBA, false);
            assert_eq!(pal.is_dark, expect_dark, "{name}: is_dark mismatch");
            assert!(
                pal.fg_bg_contrast >= 4.5,
                "{name}: fg/bg contrast {} < 4.5",
                pal.fg_bg_contrast
            );
            assert!(
                contrast_ratio(&pal.cursor_fg, &pal.cursor) >= 4.5,
                "{name}: cursor_fg/cursor contrast < 4.5"
            );
            assert!(
                contrast_ratio(&pal.highlight_fg, &pal.highlight_bg) >= 4.5,
                "{name}: highlight_fg/highlight_bg contrast < 4.5"
            );
            for idx in [1usize, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14] {
                let c = contrast_ratio(&pal.ansi[idx], &pal.bg);
                assert!(c >= 4.45, "{name}: ansi[{idx}] contrast {c:.2} < 4.5");
            }
        }
    }

    #[test]
    fn accent_change_updates_cursor_and_highlight_and_high_contrast_raises_ratio() {
        let bg = rgb(30, 30, 30);
        let fg = rgb(225, 228, 235);
        let blue = rgb(53, 132, 228);
        let orange = rgb(230, 97, 0);

        let p_blue = synthesize_terminal_palette(bg, fg, blue, false);
        let p_orange = synthesize_terminal_palette(bg, fg, orange, false);
        assert_ne!(p_blue.cursor, p_orange.cursor);
        assert_ne!(p_blue.highlight_bg, p_orange.highlight_bg);

        let low_fg = rgb(130, 135, 145);
        let p_hc = synthesize_terminal_palette(bg, low_fg, blue, true);
        assert!(p_hc.high_contrast);
        assert!(
            p_hc.fg_bg_contrast >= 7.0,
            "high contrast fg/bg {} < 7.0",
            p_hc.fg_bg_contrast
        );
        assert!(
            contrast_ratio(&p_hc.highlight_fg, &p_hc.highlight_bg) >= 7.0,
            "high contrast highlight contrast < 7.0"
        );
        for idx in [1usize, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14] {
            let c = contrast_ratio(&p_hc.ansi[idx], &p_hc.bg);
            assert!(c >= 5.45, "high contrast ansi[{idx}] contrast {c:.2} < 5.5");
        }
    }

    #[test]
    fn gtk_surface_probe_resolves_custom_css_theme_and_adwaita_light_dark() {
        crate::platform::style::run_on_gtk_test_thread(
            "gtk_surface_probe_resolves_custom_css_theme_and_adwaita_light_dark",
            || {
                crate::platform::style::install_css();
                let display = gdk::Display::default().expect("display");
                let test_priority = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;
                let test_provider = gtk4::CssProvider::new();
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &test_provider,
                    test_priority,
                );

                let probe_with_css = |css: &str, fallback_dark: bool| -> (gdk::RGBA, gdk::RGBA) {
                    test_provider.load_from_string(css);
                    // 触发 GTK CSS 级联同步刷新（无窗口映射的单测下也立刻生效）
                    let fresh_win = gtk4::Window::new();
                    let fresh_vp = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                    fresh_vp.add_css_class("hortus-terminal-surface");
                    fresh_vp.add_css_class("hortus-terminal-viewport");
                    let fresh_probe = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                    fresh_probe.add_css_class("hortus-terminal-bg-probe");
                    fresh_vp.append(&fresh_probe);
                    fresh_win.set_child(Some(&fresh_vp));
                    gtk4::prelude::WidgetExt::realize(&fresh_win);
                    let colors = resolve_surface_colors(
                        fresh_vp.upcast_ref(),
                        fresh_probe.upcast_ref(),
                        fallback_dark,
                    );
                    fresh_win.destroy();
                    colors
                };

                // 1. 浅色主题变量覆写（等价原生 Adwaita Light / 自定义浅色主题）
                let (light_bg, light_fg) = probe_with_css(
                    "@define-color view_bg_color #ffffff;\n@define-color view_fg_color #2e2e32;\n",
                    false,
                );
                assert!(!is_dark_color(&light_bg), "light bg should be light");
                assert!(contrast_ratio(&light_fg, &light_bg) >= 4.5);

                // 2. 深色主题变量覆写（Adwaita Dark #1e1e1e）
                let (dark_bg, dark_fg) = probe_with_css(
                    "@define-color view_bg_color #1e1e1e;\n@define-color view_fg_color #ffffff;\n",
                    true,
                );
                assert!(is_dark_color(&dark_bg), "dark bg should be dark");
                assert!(contrast_ratio(&dark_fg, &dark_bg) >= 4.5);
                assert_ne!(dark_bg, light_bg);

                // 3. 自定义主题覆写 @define-color view_bg_color / view_fg_color（Nord Polar Night）
                let (nord_bg, nord_fg) = probe_with_css(
                    "@define-color view_bg_color #2e3440;\n@define-color view_fg_color #eceff4;\n",
                    false,
                );
                gtk4::style_context_remove_provider_for_display(&display, &test_provider);

                let expected_nord_bg = rgb(0x2e, 0x34, 0x40);
                assert!(
                    TerminalPalette::max_channel_diff(&nord_bg, &expected_nord_bg) <= 1.0 / 255.0,
                    "custom Nord bg mismatch: got {:?}, expected {:?}",
                    nord_bg,
                    expected_nord_bg
                );
                assert!(is_dark_color(&nord_bg));
                assert!(contrast_ratio(&nord_fg, &nord_bg) >= 4.5);
            },
        );
    }

    #[test]
    fn gtk_mapped_terminal_viewport_matches_vte_background_within_one_channel_step() {
        crate::platform::style::run_on_gtk_test_thread(
            "gtk_mapped_terminal_viewport_matches_vte_background_within_one_channel_step",
            || {
                crate::platform::style::install_css();
                let app = adw::Application::builder()
                    .application_id("org.hortus.test.TerminalViewportBgMatch")
                    .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
                    .build();
                let checked = std::rc::Rc::new(std::cell::Cell::new(false));
                let checked_act = std::rc::Rc::clone(&checked);

                app.connect_activate(move |app| {
                    let win = adw::ApplicationWindow::builder()
                        .application(app)
                        .default_width(480)
                        .default_height(240)
                        .build();
                    let viewport = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                    viewport.add_css_class("hortus-terminal-surface");
                    viewport.add_css_class("hortus-terminal-viewport");
                    let bg_probe = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                    bg_probe.add_css_class("hortus-terminal-bg-probe");
                    let vte = vte4::Terminal::new();
                    vte.set_hexpand(true);
                    vte.set_vexpand(true);
                    viewport.append(&bg_probe);
                    viewport.append(&vte);
                    win.set_content(Some(&viewport));
                    win.present();

                    let checked_done = std::rc::Rc::clone(&checked_act);
                    let app_done = app.clone();
                    let app_timeout = app.clone();
                    let win_done = win.clone();
                    gtk4::glib::timeout_add_local_once(
                        std::time::Duration::from_secs(4),
                        move || {
                            app_timeout.quit();
                        },
                    );
                    gtk4::glib::MainContext::default().spawn_local(async move {
                        let wait_painted = |vp: &gtk4::Box, w: &adw::ApplicationWindow| {
                            let vp = vp.clone();
                            let w = w.clone();
                            async move {
                                for _ in 0..30 {
                                    if let Some(c) = sample_mapped_surface_bg(vp.upcast_ref()) {
                                        return Some(c);
                                    }
                                    w.queue_draw();
                                    gtk4::glib::timeout_future(std::time::Duration::from_millis(
                                        40,
                                    ))
                                    .await;
                                }
                                None
                            }
                        };

                        let Some(painted_live) = wait_painted(&viewport, &win_done).await else {
                            win_done.close();
                            app_done.quit();
                            return;
                        };
                        let display = gdk::Display::default().expect("display");
                        let priority = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;

                        // 1. 当前实时主题（原生 Adwaita 或宿主自定义 GTK4 主题）容器背景与 VTE 零色差
                        let pal_live =
                            apply_vte_theme(&vte, viewport.upcast_ref(), bg_probe.upcast_ref());
                        let live_diff =
                            TerminalPalette::max_channel_diff(&pal_live.bg, &painted_live);
                        assert!(
                            live_diff <= 1.0 / 255.0,
                            "live terminal bg {:?} diverged from viewport bg {:?} by {live_diff}",
                            pal_live.bg,
                            painted_live
                        );
                        assert!(pal_live.fg_bg_contrast >= 4.5);

                        // 2. 自定义深色主题直接覆写 .hortus-terminal-surface（Catppuccin Mocha）
                        let custom = gtk4::CssProvider::new();
                        custom.load_from_string(
                    ".hortus-terminal-surface { background-color: #1e1e2e; color: #cdd6f4; }\n",
                );
                        gtk4::style_context_add_provider_for_display(&display, &custom, priority);
                        win_done.queue_draw();
                        gtk4::glib::timeout_future(std::time::Duration::from_millis(60)).await;
                        let painted_dark = wait_painted(&viewport, &win_done)
                            .await
                            .expect("mapped custom dark viewport should sample");
                        let pal_dark =
                            apply_vte_theme(&vte, viewport.upcast_ref(), bg_probe.upcast_ref());
                        let expected_dark = rgb(0x1e, 0x1e, 0x2e);
                        assert!(
                            TerminalPalette::max_channel_diff(&pal_dark.bg, &expected_dark)
                                <= 1.0 / 255.0,
                            "custom dark bg {:?} != {:?}",
                            pal_dark.bg,
                            expected_dark
                        );
                        assert!(
                            TerminalPalette::max_channel_diff(&pal_dark.bg, &painted_dark)
                                <= 1.0 / 255.0
                        );
                        assert!(pal_dark.is_dark);
                        assert!(pal_dark.fg_bg_contrast >= 4.5);

                        // 3. 自定义浅色主题直接覆写 .hortus-terminal-surface（Catppuccin Latte）
                        custom.load_from_string(
                    ".hortus-terminal-surface { background-color: #eff1f5; color: #4c4f69; }\n",
                );
                        win_done.queue_draw();
                        gtk4::glib::timeout_future(std::time::Duration::from_millis(60)).await;
                        let painted_light = wait_painted(&viewport, &win_done)
                            .await
                            .expect("mapped custom light viewport should sample");
                        let pal_light =
                            apply_vte_theme(&vte, viewport.upcast_ref(), bg_probe.upcast_ref());
                        gtk4::style_context_remove_provider_for_display(&display, &custom);
                        let expected_light = rgb(0xef, 0xf1, 0xf5);
                        assert!(
                            TerminalPalette::max_channel_diff(&pal_light.bg, &expected_light)
                                <= 1.0 / 255.0,
                            "custom light bg {:?} != {:?}",
                            pal_light.bg,
                            expected_light
                        );
                        assert!(
                            TerminalPalette::max_channel_diff(&pal_light.bg, &painted_light)
                                <= 1.0 / 255.0
                        );
                        assert!(!pal_light.is_dark);
                        assert!(pal_light.fg_bg_contrast >= 4.5);

                        checked_done.set(true);
                        win_done.close();
                        gtk4::glib::idle_add_local_once(move || app_done.quit());
                    });
                });

                app.run_with_args(&Vec::<String>::new());
                assert!(checked.get(), "mapped viewport test callback did not run");
            },
        );
    }
}
