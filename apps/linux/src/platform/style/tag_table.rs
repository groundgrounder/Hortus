// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::current_code_monospace_family;
use super::palette::{ThemeContext, palette_for_theme_with};
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
use libadwaita as adw;

/// 同步更新 `TextTagTable` 中行内代码、代码块与公式回退标签的真等宽字体家族。
pub fn apply_tag_table_monospace_family(table: &gtk4::TextTagTable, family: &str) {
    let trimmed = family.trim();
    let effective = if trimmed.is_empty() {
        "monospace"
    } else {
        trimmed
    };
    for name in ["code", "codeblock", "live_math_fallback"] {
        if let Some(tag) = table.lookup(name) {
            tag.set_family(Some(effective));
        }
    }
}

pub fn apply_tag_table_theme_with(
    table: &gtk4::TextTagTable,
    is_dark: bool,
    accent: gdk::RGBA,
    high_contrast: bool,
) {
    let p = palette_for_theme_with(is_dark, accent, high_contrast);
    let theme_ctx = ThemeContext {
        is_dark,
        high_contrast,
        accent,
    };
    let set_fg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_foreground_rgba(Some(rgba));
        }
    };
    let set_bg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_background_rgba(Some(rgba));
        }
    };
    set_fg("marker", &p.marker);
    // 行内代码不再使用铺满 1.58 行高的直角 background_rgba，改为覆盖层紧凑圆角微胶囊绘制。
    if let Some(tag) = table.lookup("code") {
        tag.set_background_rgba(None);
    }
    if let Some(tag) = table.lookup("codeblock") {
        tag.set_paragraph_background_rgba(Some(&p.codeblock_bg));
    }
    set_fg("quote", &p.quote);
    set_fg("quote_block", &p.quote);
    let link_underline = if high_contrast {
        pango::Underline::Single
    } else {
        pango::Underline::None
    };
    if let Some(tag) = table.lookup("link") {
        tag.set_foreground_rgba(Some(&p.link));
        tag.set_underline(link_underline);
    }
    if let Some(tag) = table.lookup("unresolved_link") {
        tag.set_foreground_rgba(Some(&p.unresolved_link));
        tag.set_underline(link_underline);
    }
    set_fg("tag", &p.tag);
    set_bg("highlight", &p.highlight_bg);
    set_fg("comment", &p.comment);
    set_fg("frontmatter", &p.frontmatter);
    set_fg("fm_badge", &p.fm_badge);
    set_fg("fm_key", &p.fm_key);
    set_fg("fm_value", &p.fm_value);
    set_fg("fm_tag", &p.fm_tag);
    set_fg("fm_sep", &p.fm_sep);
    // 移除直角 callout_block 矩形底色，由双态覆盖层绘制 10px 圆角语义卡片。
    if let Some(tag) = table.lookup("callout_block") {
        tag.set_paragraph_background_rgba(None);
    }
    let default_callout = crate::platform::callout::callout_palette(
        crate::platform::callout::CalloutKind::Note,
        theme_ctx,
    );
    set_fg("callout", &default_callout.title);
    for kind in crate::platform::callout::CalloutKind::ALL {
        let cp = crate::platform::callout::callout_palette(kind, theme_ctx);
        set_fg(kind.title_tag_name(), &cp.title);
    }
    set_fg("task", &p.task);
    set_fg("task_done_text", &p.task_done_text);
    // Pango 将 alpha == 0 视为未设置（回退为 100% 不透明），必须给非零极小 alpha 且对齐底色 RGB 才能真正隐形占位。
    let masked_fg = if is_dark {
        gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 0.002)
    } else {
        gdk::RGBA::new(1.0, 1.0, 1.0, 0.002)
    };
    for masked_name in [
        "live_masked",
        "reading_bullet_masked",
        "reading_task_masked",
    ] {
        if let Some(tag) = table.lookup(masked_name) {
            tag.set_foreground_rgba(Some(&masked_fg));
        }
    }
    let math_fallback_bg = if is_dark {
        gdk::RGBA::new(0.95, 0.48, 0.45, if high_contrast { 0.24 } else { 0.14 })
    } else {
        gdk::RGBA::new(0.76, 0.18, 0.18, if high_contrast { 0.18 } else { 0.10 })
    };
    let math_fallback_fg = if is_dark {
        gdk::RGBA::new(0.99, 0.72, 0.69, 1.0)
    } else {
        gdk::RGBA::new(0.62, 0.14, 0.14, 1.0)
    };
    set_bg("live_math_fallback", &math_fallback_bg);
    set_fg("live_math_fallback", &math_fallback_fg);
    crate::platform::plain_text::apply_plain_text_tag_theme(table, theme_ctx);
    set_bg("find_match", &p.find_match_bg);
    set_bg("find_current", &p.find_current_bg);
}

pub fn apply_tag_table_theme(table: &gtk4::TextTagTable, is_dark: bool) {
    let ctx = ThemeContext::current();
    apply_tag_table_theme_with(table, is_dark, ctx.accent, ctx.high_contrast);
}

pub fn create_tag_table_for_mode_with_font(
    is_dark: bool,
    is_reading: bool,
    font_size: f64,
    embedded: bool,
) -> gtk4::TextTagTable {
    use crate::platform::typography::{
        BLANK_LINE_SCALE, edit_bullet_letter_spacing_pango, edit_task_checked_letter_spacing_pango,
        edit_task_unchecked_letter_spacing_pango, frontmatter_below_px, heading_metrics,
        reading_callout_margins, reading_quote_margins,
    };

    let table = gtk4::TextTagTable::new();
    let mono_family = current_code_monospace_family();

    // 块级/引用容器标签必须先于行内高亮与链接标签加入，确保链接蓝、查找高亮等覆盖引用灰。
    table.add(
        &gtk4::TextTag::builder()
            .name("frontmatter")
            .scale(0.88)
            .pixels_above_lines(0)
            .pixels_below_lines(if is_reading {
                frontmatter_below_px(font_size, embedded)
            } else {
                0
            })
            .build(),
    );
    // `frontmatter` 已统一施加 `scale(0.88)`；子语义标签不再重复设 `scale`，
    // 避免 Pango TextTag 缩放连乘（0.88 × 0.88）导致阅读态与编辑态 Frontmatter 字号及横向宽度不一致。
    table.add(
        &gtk4::TextTag::builder()
            .name("fm_badge")
            .weight(600)
            .build(),
    );
    table.add(&gtk4::TextTag::builder().name("fm_key").build());
    table.add(&gtk4::TextTag::builder().name("fm_value").build());
    table.add(&gtk4::TextTag::builder().name("fm_tag").build());
    table.add(&gtk4::TextTag::builder().name("fm_sep").build());
    table.add(
        &gtk4::TextTag::builder()
            .name("codeblock")
            .family(&mono_family)
            .scale(0.95)
            .build(),
    );
    let (c_left, c_right, c_above, c_below) = reading_callout_margins(font_size, embedded);
    let (q_left, q_above, q_below) = reading_quote_margins(font_size, embedded);
    if is_reading {
        table.add(
            &gtk4::TextTag::builder()
                .name("callout_block")
                .left_margin(c_left)
                .right_margin(c_right)
                .pixels_above_lines(c_above)
                .pixels_below_lines(c_below)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("quote_block")
                .left_margin(q_left)
                .pixels_above_lines(q_above)
                .pixels_below_lines(q_below)
                .build(),
        );
    } else {
        // 编辑态使用 GTK4 原生 accumulative_margin(true) 在 TextView 居中 side_offset 上累加内缩，绝不覆盖居中列宽（F03）；
        // 同时保持 pixels_below_lines(0) 以规避 GTK4 4.22 GNOME/gtk#8346 在含 live_hidden 引用/Callout 行底距命中崩溃。
        table.add(
            &gtk4::TextTag::builder()
                .name("callout_block")
                .accumulative_margin(true)
                .left_margin(c_left)
                .right_margin(c_right)
                .pixels_above_lines(c_above)
                .pixels_below_lines(c_below)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("quote_block")
                .accumulative_margin(true)
                .left_margin(q_left)
                .pixels_above_lines(q_above)
                .pixels_below_lines(q_below)
                .build(),
        );
    }
    table.add(&gtk4::TextTag::builder().name("quote").build());
    table.add(&gtk4::TextTag::builder().name("callout").weight(600).build());
    for kind in crate::platform::callout::CalloutKind::ALL {
        table.add(
            &gtk4::TextTag::builder()
                .name(kind.title_tag_name())
                .weight(600)
                .build(),
        );
    }
    // Callout 标题行首行正向缩进，为 14.5px 矢量图标 + 6.5px 间距留槽，严禁设左右边距（F03）。
    table.add(
        &gtk4::TextTag::builder()
            .name("callout_icon_indent")
            .indent(crate::platform::callout::CALLOUT_TITLE_ICON_INDENT_PX)
            .build(),
    );
    // 已完成任务行正文轻度视觉退后（优先级低于链接/代码/高亮/查找，不遮盖语义强调）。
    table.add(&gtk4::TextTag::builder().name("task_done_text").build());

    for level in 1u8..=6 {
        let m = heading_metrics(level, font_size, embedded);
        let tag = gtk4::TextTag::builder()
            .name(format!("h{level}"))
            .scale(m.scale)
            .weight(m.weight)
            .line_height(m.line_height)
            .pixels_above_lines(m.above_px)
            .pixels_below_lines(m.below_px)
            .build();
        table.add(&tag);
    }

    // 高于 h1–h6 的文档首段段前距归零标签：仅设 pixels_above_lines(0)，严禁设任何左右边距（F03）。
    table.add(
        &gtk4::TextTag::builder()
            .name("first_line_no_top_pad")
            .pixels_above_lines(0)
            .build(),
    );

    table.add(&gtk4::TextTag::builder().name("marker").build());
    table.add(&gtk4::TextTag::builder().name("strong").weight(700).build());
    table.add(
        &gtk4::TextTag::builder()
            .name("emphasis")
            .style(pango::Style::Italic)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("strike")
            .strikethrough(true)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("comment")
            .style(pango::Style::Italic)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("blank_line")
            .scale(BLANK_LINE_SCALE)
            .pixels_above_lines(0)
            .pixels_below_lines(0)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("code")
            .family(&mono_family)
            .scale(0.94)
            .build(),
    );
    table.add(&gtk4::TextTag::builder().name("highlight").build());
    table.add(&gtk4::TextTag::builder().name("task").weight(600).build());
    table.add(&gtk4::TextTag::builder().name("tag").weight(500).build());
    table.add(&gtk4::TextTag::builder().name("unresolved_link").build());
    table.add(&gtk4::TextTag::builder().name("link").build());
    table.add(
        &gtk4::TextTag::builder()
            .name("link_hover")
            .underline(pango::Underline::Single)
            .build(),
    );
    if is_reading {
        table.add(
            &gtk4::TextTag::builder()
                .name("reading_bullet_masked")
                .strikethrough(false)
                .underline(pango::Underline::None)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("reading_bullet_spacing")
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("reading_task_masked")
                .strikethrough(false)
                .underline(pango::Underline::None)
                .build(),
        );
    } else {
        // 实时预览专用标签：优先级低于 find_match / find_current，严禁设置非累加 left/right_margin（F03）。
        table.add(
            &gtk4::TextTag::builder()
                .name("live_hidden")
                .invisible(true)
                .build(),
        );
        // 严禁设置 background_rgba(0,0,0,0)（Pango 会把 alpha=0 渲染为纯黑块）；foreground_rgba 由 apply_tag_table_theme_with 设为极低非零 alpha。
        table.add(
            &gtk4::TextTag::builder()
                .name("live_masked")
                .strikethrough(false)
                .underline(pango::Underline::None)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_bullet_spacing")
                .letter_spacing(edit_bullet_letter_spacing_pango(font_size))
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_task_unchecked_spacing")
                .letter_spacing(edit_task_unchecked_letter_spacing_pango(font_size))
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_task_checked_spacing")
                .letter_spacing(edit_task_checked_letter_spacing_pango(font_size))
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_math_fallback")
                .family(&mono_family)
                .scale(0.94)
                .build(),
        );
    }
    crate::platform::plain_text::register_plain_text_tags(&table);
    table.add(&gtk4::TextTag::builder().name("find_match").build());
    table.add(&gtk4::TextTag::builder().name("find_current").build());

    apply_tag_table_theme(&table, is_dark);
    table
}

#[cfg(test)]
pub fn create_tag_table_for_mode(is_dark: bool, is_reading: bool) -> gtk4::TextTagTable {
    create_tag_table_for_mode_with_font(
        is_dark,
        is_reading,
        crate::platform::typography::BASE_FONT_SIZE,
        false,
    )
}

#[cfg(test)]
pub fn create_tag_table_for_theme(is_dark: bool) -> gtk4::TextTagTable {
    create_tag_table_for_mode(is_dark, true)
}

pub fn create_reading_tag_table_for_font(font_size: f64, embedded: bool) -> gtk4::TextTagTable {
    let is_dark = adw::is_initialized() && adw::StyleManager::default().is_dark();
    create_tag_table_for_mode_with_font(is_dark, true, font_size, embedded)
}

pub fn create_reading_tag_table() -> gtk4::TextTagTable {
    create_reading_tag_table_for_font(crate::platform::typography::BASE_FONT_SIZE, false)
}

pub fn create_edit_tag_table_for_font(font_size: f64) -> gtk4::TextTagTable {
    let is_dark = adw::is_initialized() && adw::StyleManager::default().is_dark();
    create_tag_table_for_mode_with_font(is_dark, false, font_size, false)
}

#[cfg(test)]
pub fn create_edit_tag_table() -> gtk4::TextTagTable {
    create_edit_tag_table_for_font(crate::platform::typography::BASE_FONT_SIZE)
}

#[cfg(test)]
pub fn create_tag_table() -> gtk4::TextTagTable {
    create_reading_tag_table()
}
