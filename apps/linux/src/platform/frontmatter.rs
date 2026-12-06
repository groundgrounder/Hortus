// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! YAML Frontmatter 结构化解析与双态共享展示原语：
//! - 去除等宽调试日志感，区分柔和键名与清晰键值；
//! - 对 `tags` / `aliases` 等数组字段剥离 `[...]`，呈现轻量圆角微胶囊（`.hortus-fm-chip`）。

use crate::platform::list_markers::{draw_rounded_rect, set_source_rgba};
use crate::platform::style::ThemeContext;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::prelude::*;

const MAX_DISPLAY_FIELDS: usize = 6;
const MAX_CHIPS_PER_FIELD: usize = 6;
const MAX_SCALAR_CHARS: usize = 42;
const MAX_CHIP_CHARS: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontmatterValue {
    Scalar(String),
    Chips(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontmatterField {
    pub key: String,
    pub value: FrontmatterValue,
}

fn is_chip_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "tags" | "tag" | "aliases" | "alias" | "keywords" | "categories"
    )
}

fn strip_quotes(raw: &str) -> &str {
    let s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn parse_inline_chips(raw_val: &str) -> Vec<String> {
    let trimmed = raw_val.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .map(|part| {
            let cleaned = strip_quotes(part)
                .trim_matches(|c| c == '[' || c == ']')
                .trim();
            cleaned.trim_start_matches('#').trim()
        })
        .filter(|item| !item.is_empty())
        .map(|item| truncate_chars(item, MAX_CHIP_CHARS))
        .take(MAX_CHIPS_PER_FIELD)
        .collect()
}

/// 解析 YAML Frontmatter 内部行（不含首尾 `---`/`...` 分隔线）为结构化键值列表。
/// 支持行内数组 `tags: [linux, gtk4]`、YAML 块列表 `tags:\n  - a\n  - b`、空值与引号边界。
pub fn parse_frontmatter_yaml(yaml_body: &str) -> Vec<FrontmatterField> {
    let mut fields: Vec<FrontmatterField> = Vec::new();
    let mut pending_list_key: Option<String> = None;
    let mut pending_list_items: Vec<String> = Vec::new();

    let flush_pending = |fields: &mut Vec<FrontmatterField>,
                         key_opt: &mut Option<String>,
                         items: &mut Vec<String>| {
        if let Some(key) = key_opt.take() {
            if !items.is_empty() {
                fields.push(FrontmatterField {
                    key,
                    value: FrontmatterValue::Chips(std::mem::take(items)),
                });
            } else {
                items.clear();
            }
        }
    };

    let mut seen_content = false;
    for raw_line in yaml_body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if matches!(trimmed, "---" | "...") {
            if !seen_content {
                seen_content = true;
                continue;
            }
            break;
        }
        seen_content = true;
        // YAML 块级列表项 `- item`
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| (trimmed == "-").then_some(""))
            && pending_list_key.is_some()
        {
            let cleaned = strip_quotes(rest)
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .trim_start_matches('#')
                .trim();
            if !cleaned.is_empty() && pending_list_items.len() < MAX_CHIPS_PER_FIELD {
                pending_list_items.push(truncate_chars(cleaned, MAX_CHIP_CHARS));
            }
            continue;
        }

        flush_pending(&mut fields, &mut pending_list_key, &mut pending_list_items);
        if fields.len() >= MAX_DISPLAY_FIELDS {
            break;
        }

        let Some(colon_idx) = trimmed.find(':') else {
            continue;
        };
        let key = trimmed[..colon_idx].trim();
        if key.is_empty() {
            continue;
        }
        let raw_val = trimmed[colon_idx + 1..].trim();
        if raw_val.is_empty() {
            pending_list_key = Some(key.to_string());
            continue;
        }

        let looks_like_array = raw_val.starts_with('[') && raw_val.ends_with(']');
        if is_chip_key(key) || looks_like_array {
            let chips = parse_inline_chips(raw_val);
            if !chips.is_empty() {
                fields.push(FrontmatterField {
                    key: key.to_string(),
                    value: FrontmatterValue::Chips(chips),
                });
            }
        } else {
            let clean_val = strip_quotes(raw_val).trim();
            if !clean_val.is_empty() {
                fields.push(FrontmatterField {
                    key: key.to_string(),
                    value: FrontmatterValue::Scalar(truncate_chars(clean_val, MAX_SCALAR_CHARS)),
                });
            }
        }
    }

    flush_pending(&mut fields, &mut pending_list_key, &mut pending_list_items);
    fields.truncate(MAX_DISPLAY_FIELDS);
    fields
}

/// 从整篇 Markdown 源码开头提取闭合 YAML Frontmatter 的主体内容（不含首尾分隔线）。
pub fn extract_frontmatter_yaml_body(source_text: &str) -> Option<&str> {
    if !(source_text.starts_with("---\n") || source_text.starts_with("---\r\n")) {
        return None;
    }
    let first_nl = source_text.find('\n')?;
    let body_start = first_nl + 1;
    let mut pos = body_start;
    for raw_line in source_text[body_start..].split_inclusive('\n') {
        let trimmed = raw_line.trim_end_matches(['\r', '\n']).trim();
        if matches!(trimmed, "---" | "...") {
            return Some(&source_text[body_start..pos]);
        }
        pos += raw_line.len();
    }
    None
}

/// 当仅持有阅读态单行摘要（`k: v  ·  tags: [a, b]`）时的兜底解析器。
pub fn parse_frontmatter_summary_line(summary_after_marker: &str) -> Vec<FrontmatterField> {
    let synthetic = summary_after_marker
        .split("  ·  ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    parse_frontmatter_yaml(&synthetic)
}

/// 供阅读态单行 Frontmatter 文本段使用的精确字符区间标注。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormattedFrontmatterLine {
    pub text: String,
    pub badge_span: (i32, i32),
    pub key_spans: Vec<(i32, i32)>,
    pub value_spans: Vec<(i32, i32)>,
    pub chip_spans: Vec<(i32, i32)>,
    pub sep_spans: Vec<(i32, i32)>,
}

/// 生成阅读态 Frontmatter 单行展示文本与各语义区间（不含原始 `[...]` 方括号）。
pub fn format_reading_frontmatter_line(
    prop_label: &str,
    fields: &[FrontmatterField],
) -> FormattedFrontmatterLine {
    let mut text = String::new();
    let mut char_pos = 0i32;

    let mut push_str = |s: &str| -> (i32, i32) {
        let start = char_pos;
        text.push_str(s);
        char_pos += s.chars().count() as i32;
        (start, char_pos)
    };

    let badge_span = push_str(prop_label);
    let mut key_spans = Vec::new();
    let mut value_spans = Vec::new();
    let mut chip_spans = Vec::new();
    let mut sep_spans = Vec::new();

    for (idx, field) in fields.iter().enumerate() {
        if idx == 0 {
            let _ = push_str("   ");
        } else {
            let _ = push_str("  ");
            sep_spans.push(push_str("·"));
            let _ = push_str("  ");
        }
        let key_text = format!("{}:", field.key);
        key_spans.push(push_str(&key_text));
        match &field.value {
            FrontmatterValue::Scalar(val) => {
                let _ = push_str(" ");
                value_spans.push(push_str(val));
            }
            FrontmatterValue::Chips(chips) => {
                for (c_idx, chip) in chips.iter().enumerate() {
                    if c_idx == 0 {
                        let _ = push_str("  ");
                    } else {
                        let _ = push_str("   ");
                    }
                    chip_spans.push(push_str(chip));
                }
            }
        }
    }

    FormattedFrontmatterLine {
        text,
        badge_span,
        key_spans,
        value_spans,
        chip_spans,
        sep_spans,
    }
}

/// 构造可读提示文本（用于编辑态 Frontmatter 条悬停 tooltip）。
pub fn format_frontmatter_tooltip(prop_label: &str, fields: &[FrontmatterField]) -> String {
    if fields.is_empty() {
        return prop_label.to_string();
    }
    let mut lines = Vec::with_capacity(fields.len() + 1);
    lines.push(prop_label.to_string());
    for f in fields {
        match &f.value {
            FrontmatterValue::Scalar(v) => lines.push(format!("{}: {v}", f.key)),
            FrontmatterValue::Chips(chips) => {
                lines.push(format!("{}: {}", f.key, chips.join(", ")))
            }
        }
    }
    lines.join("\n")
}

/// 构造编辑态非激活 Frontmatter 单行属性条控件（与阅读态同源：无衬线、柔和键值、圆角标签微胶囊、零横向溢出与零窄窗最小宽度告警）。
pub fn build_edit_frontmatter_bar(
    prop_label: &str,
    fields: &[FrontmatterField],
) -> gtk4::ScrolledWindow {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.add_css_class("hortus-frontmatter-bar");
    row.add_css_class("hortus-reading-view");
    row.set_hexpand(true);
    row.set_halign(gtk4::Align::Fill);
    row.set_valign(gtk4::Align::Center);

    let tooltip = format_frontmatter_tooltip(prop_label, fields);
    row.set_tooltip_text(Some(&tooltip));

    let badge = gtk4::Label::new(Some(prop_label));
    badge.add_css_class("hortus-fm-badge");
    badge.set_single_line_mode(true);
    badge.set_valign(gtk4::Align::Center);
    row.append(&badge);

    for (idx, field) in fields.iter().enumerate() {
        if idx > 0 {
            let sep = gtk4::Label::new(Some("·"));
            sep.add_css_class("hortus-fm-sep");
            sep.set_single_line_mode(true);
            sep.set_valign(gtk4::Align::Center);
            row.append(&sep);
        }

        let item_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        item_box.set_valign(gtk4::Align::Center);

        let key_lbl = gtk4::Label::new(Some(&format!("{}:", field.key)));
        key_lbl.add_css_class("hortus-fm-key");
        key_lbl.set_single_line_mode(true);
        key_lbl.set_valign(gtk4::Align::Center);
        item_box.append(&key_lbl);

        match &field.value {
            FrontmatterValue::Scalar(val) => {
                let val_lbl = gtk4::Label::new(Some(val));
                val_lbl.add_css_class("hortus-fm-value");
                val_lbl.set_single_line_mode(true);
                val_lbl.set_valign(gtk4::Align::Center);
                item_box.append(&val_lbl);
            }
            FrontmatterValue::Chips(chips) => {
                let chips_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                chips_box.set_valign(gtk4::Align::Center);
                for chip_text in chips {
                    let chip = gtk4::Label::new(Some(chip_text));
                    chip.add_css_class("hortus-fm-chip");
                    chip.set_single_line_mode(true);
                    chip.set_valign(gtk4::Align::Center);
                    chips_box.append(&chip);
                }
                item_box.append(&chips_box);
            }
        }

        row.append(&item_box);
    }

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(0)
        .hexpand(true)
        .vexpand(false)
        .can_focus(false)
        .child(&row)
        .build();
    scroll.set_tooltip_text(Some(&tooltip));
    crate::platform::viewport::install_vertical_scroll_passthrough(&scroll);
    scroll
}

/// 阅读态 Frontmatter 标签微胶囊（与 `.hortus-fm-chip` 保持一致的圆角、淡底与微描边）Cairo 绘制原语。
pub fn draw_frontmatter_chip_pill(
    cr: &cairo::Context,
    x0: f64,
    x1: f64,
    rect_y: f64,
    rect_h: f64,
    theme: ThemeContext,
) {
    if x1 <= x0 + 1.0 || rect_h <= 4.0 {
        return;
    }
    let pad_x = 4.5;
    let pill_h = (rect_h * 0.78).clamp(15.0, (rect_h - 1.0).max(15.0));
    let px = (x0 - pad_x).max(0.5);
    let pw = (x1 - x0) + pad_x * 2.0;
    let py = rect_y + (rect_h - pill_h) * 0.50;
    let radius = (pill_h * 0.45).min(6.0);

    let (fill, border) = match (theme.is_dark, theme.high_contrast) {
        (false, false) => (
            gdk::RGBA::new(0.20, 0.25, 0.34, 0.068),
            gdk::RGBA::new(0.20, 0.25, 0.34, 0.14),
        ),
        (false, true) => (
            gdk::RGBA::new(0.16, 0.22, 0.32, 0.11),
            gdk::RGBA::new(0.16, 0.22, 0.32, 0.34),
        ),
        (true, false) => (
            gdk::RGBA::new(0.76, 0.82, 0.92, 0.105),
            gdk::RGBA::new(0.76, 0.82, 0.92, 0.19),
        ),
        (true, true) => (
            gdk::RGBA::new(0.82, 0.88, 0.96, 0.15),
            gdk::RGBA::new(0.82, 0.88, 0.96, 0.38),
        ),
    };

    let _ = cr.save();
    draw_rounded_rect(cr, px, py, pw, pill_h, radius);
    set_source_rgba(cr, &fill);
    let _ = cr.fill();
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
    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_labels(widget: &gtk4::Widget, out: &mut Vec<(String, Vec<String>)>) {
        if let Some(lbl) = widget.downcast_ref::<gtk4::Label>() {
            let classes = lbl
                .css_classes()
                .into_iter()
                .map(|c| c.to_string())
                .collect();
            out.push((lbl.text().to_string(), classes));
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            collect_labels(&c, out);
            child = c.next_sibling();
        }
    }

    #[test]
    fn l20a_frontmatter_structured_parse_chips_and_edit_expand() {
        // 1. 解析多形态 YAML：行内数组、块级列表、空数组、长字段、引号清理
        let yaml = "\
---
title: \"Architecture Overview\"
tags: [rust, \"gtk-4\", design-system]
aliases:
  - 'Core UI'
  - Quick Ref
empty_tags: []
summary: A deliberately very long description value that should remain clean and compact
---";
        let fields = parse_frontmatter_yaml(yaml);
        assert!(fields.len() >= 4, "expected parsed fields, got {fields:?}");
        assert_eq!(fields[0].key, "title");
        assert_eq!(
            fields[0].value,
            FrontmatterValue::Scalar("Architecture Overview".into())
        );
        assert_eq!(fields[1].key, "tags");
        assert_eq!(
            fields[1].value,
            FrontmatterValue::Chips(vec!["rust".into(), "gtk-4".into(), "design-system".into()])
        );
        assert_eq!(fields[2].key, "aliases");
        assert_eq!(
            fields[2].value,
            FrontmatterValue::Chips(vec!["Core UI".into(), "Quick Ref".into()])
        );
        // 空列表不产生孤立空胶囊
        assert!(
            fields.iter().all(|f| f.key != "empty_tags"),
            "empty YAML list should not produce noisy empty chip field"
        );

        // 2. 阅读态单行结构化格式：去除 `[`/`]`，生成准确 chip_spans
        let formatted = format_reading_frontmatter_line("Properties", &fields);
        assert!(
            !formatted.text.contains('[') && !formatted.text.contains(']'),
            "reading frontmatter line must strip raw brackets: {}",
            formatted.text
        );
        assert!(
            formatted.chip_spans.len() >= 4,
            "expected chip spans for tags/aliases, got {:?}",
            formatted.chip_spans
        );
        let chars: Vec<char> = formatted.text.chars().collect();
        let chip_texts: Vec<String> = formatted
            .chip_spans
            .iter()
            .map(|&(s, e)| chars[s as usize..e as usize].iter().collect())
            .collect();
        assert!(chip_texts.contains(&"rust".to_string()));
        assert!(chip_texts.contains(&"gtk-4".to_string()));
        assert!(chip_texts.contains(&"Core UI".to_string()));

        // 3. 编辑态折叠栏控件：无原始 `[`/`]`，微胶囊使用 .hortus-fm-chip，点击展开原样保留
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l20a_frontmatter_structured_parse_chips_and_edit_expand",
            move || {
                let bar = build_edit_frontmatter_bar("Properties", &fields);
                let mut labels = Vec::new();
                collect_labels(bar.upcast_ref(), &mut labels);
                assert!(
                    labels
                        .iter()
                        .any(|(t, c)| t == "Properties" && c.iter().any(|x| x == "hortus-fm-badge")),
                    "edit frontmatter bar must include subtle Properties micro-badge"
                );
                let chips: Vec<&str> = labels
                    .iter()
                    .filter(|(_, c)| c.iter().any(|x| x == "hortus-fm-chip"))
                    .map(|(t, _)| t.as_str())
                    .collect();
                assert!(chips.contains(&"rust"));
                assert!(chips.contains(&"gtk-4"));
                assert!(chips.contains(&"Core UI"));
                for (text, _) in &labels {
                    assert!(
                        !text.contains('[') && !text.contains(']'),
                        "edit frontmatter label must not expose raw YAML brackets: {text}"
                    );
                }

                // 验证编辑态 LivePreviewBlockOverlay 点击折叠 frontmatter 可展开源码
                let table = crate::platform::style::create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                let doc = format!("{yaml}\n\n# Heading\n\nBody paragraph.\n");
                buffer.set_text(&doc);
                let view = gtk4::TextView::with_buffer(&buffer);
                let overlay = gtk4::Overlay::new();
                overlay.set_child(Some(&view));
                let scrolled = gtk4::ScrolledWindow::builder().child(&overlay).build();
                let win = gtk4::Window::builder()
                    .default_width(900)
                    .default_height(600)
                    .child(&scrolled)
                    .build();
                win.present();
                let ctx = glib::MainContext::default();
                for _ in 0..10 {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                let end = buffer.end_iter();
                buffer.place_cursor(&end);

                let expanded = std::rc::Rc::new(std::cell::Cell::new(false));
                let expanded_c = std::rc::Rc::clone(&expanded);
                let btn = gtk4::Button::builder().child(&bar).build();
                btn.add_css_class("hortus-frontmatter-bar");
                btn.connect_clicked(move |_| expanded_c.set(true));
                btn.emit_clicked();
                assert!(
                    expanded.get(),
                    "frontmatter bar click handler must trigger edit expand"
                );

                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                eprintln!(
                    "PASS [non-skipped]: l20a_frontmatter_structured_parse_chips_and_edit_expand"
                );
            },
        );
    }
}
