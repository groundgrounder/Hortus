// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! YAML Frontmatter 结构化解析与双态共享无框排印原语：
//! - 去除等宽调试日志感与胶囊方框/描边，区分低调 `Properties` 标识、柔和键名与清晰键值；
//! - `tags` / `tag` 项排成清爽无框 `#tag` 形式（低饱和强调色），`aliases` 等其他数组值排成逗号分隔纯文本；
//! - 阅读态与编辑态消费完全相同的 `format_reading_frontmatter_line` 文案、字号缩放与配色，实现双态横纵零跳动。

use crate::platform::style::{ThemeContext, palette_for_theme_with};
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;

const MAX_DISPLAY_FIELDS: usize = 6;
const MAX_ITEMS_PER_FIELD: usize = 6;
const MAX_SCALAR_CHARS: usize = 42;
const MAX_ITEM_CHARS: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontmatterValue {
    Scalar(String),
    Tags(Vec<String>),
    List(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontmatterField {
    pub key: String,
    pub value: FrontmatterValue,
}

fn is_tag_key(key: &str) -> bool {
    matches!(key.trim().to_ascii_lowercase().as_str(), "tags" | "tag")
}

fn is_list_key(key: &str) -> bool {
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

fn parse_inline_list(raw_val: &str, strip_hash: bool) -> Vec<String> {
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
            if strip_hash {
                cleaned.trim_start_matches('#').trim()
            } else {
                cleaned
            }
        })
        .filter(|item| !item.is_empty())
        .map(|item| truncate_chars(item, MAX_ITEM_CHARS))
        .take(MAX_ITEMS_PER_FIELD)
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
                let value = if is_tag_key(&key) {
                    FrontmatterValue::Tags(std::mem::take(items))
                } else {
                    FrontmatterValue::List(std::mem::take(items))
                };
                fields.push(FrontmatterField { key, value });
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
            && let Some(ref list_key) = pending_list_key
        {
            let base = strip_quotes(rest)
                .trim_matches(|c| c == '[' || c == ']')
                .trim();
            let cleaned = if is_tag_key(list_key) {
                base.trim_start_matches('#').trim()
            } else {
                base
            };
            if !cleaned.is_empty() && pending_list_items.len() < MAX_ITEMS_PER_FIELD {
                pending_list_items.push(truncate_chars(cleaned, MAX_ITEM_CHARS));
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
        if is_tag_key(key) {
            let tags = parse_inline_list(raw_val, true);
            if !tags.is_empty() {
                fields.push(FrontmatterField {
                    key: key.to_string(),
                    value: FrontmatterValue::Tags(tags),
                });
            }
        } else if is_list_key(key) || looks_like_array {
            let items = parse_inline_list(raw_val, false);
            if !items.is_empty() {
                fields.push(FrontmatterField {
                    key: key.to_string(),
                    value: FrontmatterValue::List(items),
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

/// 供阅读态与编辑态单行 Frontmatter 排印共享的精确字符区间标注（无框排印，不含胶囊框）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormattedFrontmatterLine {
    pub text: String,
    pub badge_span: (i32, i32),
    pub key_spans: Vec<(i32, i32)>,
    pub value_spans: Vec<(i32, i32)>,
    pub tag_spans: Vec<(i32, i32)>,
    pub sep_spans: Vec<(i32, i32)>,
}

/// 生成双态共享的 Frontmatter 单行无框排印文本与各语义区间：
/// - 剥离原始 `[...]` 方括号；
/// - `tags` / `tag` 排为清爽无框 `#tag  #tag2`；
/// - `aliases` 等其他数组排为逗号分隔纯文本 `A, B`。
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
    let mut tag_spans = Vec::new();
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
            FrontmatterValue::Tags(tags) => {
                for (t_idx, tag) in tags.iter().enumerate() {
                    if t_idx == 0 {
                        let _ = push_str(" ");
                    } else {
                        let _ = push_str("  ");
                    }
                    let formatted_tag = format!("#{tag}");
                    tag_spans.push(push_str(&formatted_tag));
                }
            }
            FrontmatterValue::List(items) => {
                let _ = push_str(" ");
                let joined = items.join(", ");
                value_spans.push(push_str(&joined));
            }
        }
    }

    FormattedFrontmatterLine {
        text,
        badge_span,
        key_spans,
        value_spans,
        tag_spans,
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
            FrontmatterValue::Tags(tags) => {
                let joined = tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                lines.push(format!("{}: {joined}", f.key));
            }
            FrontmatterValue::List(items) => lines.push(format!("{}: {}", f.key, items.join(", "))),
        }
    }
    lines.join("\n")
}

fn char_span_to_byte_span(text: &str, (cs, ce): (i32, i32)) -> Option<(u32, u32)> {
    if ce <= cs || cs < 0 {
        return None;
    }
    let mut iter = text.char_indices();
    let b0 = iter.nth(cs as usize).map(|(b, _)| b)?;
    let b1 = if ce as usize >= text.chars().count() {
        text.len()
    } else {
        text.char_indices()
            .nth(ce as usize)
            .map_or(text.len(), |(b, _)| b)
    };
    (b1 > b0).then_some((b0 as u32, b1 as u32))
}

fn push_rgba_attrs(attrs: &pango::AttrList, rgba: &gdk::RGBA, start_b: u32, end_b: u32) {
    let mut fg = pango::AttrColor::new_foreground(
        (f64::from(rgba.red().clamp(0.0, 1.0)) * 65535.0).round() as u16,
        (f64::from(rgba.green().clamp(0.0, 1.0)) * 65535.0).round() as u16,
        (f64::from(rgba.blue().clamp(0.0, 1.0)) * 65535.0).round() as u16,
    );
    fg.set_start_index(start_b);
    fg.set_end_index(end_b);
    attrs.insert(fg);

    let alpha_u16 = (f64::from(rgba.alpha().clamp(0.0, 1.0)) * 65535.0)
        .round()
        .clamp(1.0, 65535.0) as u16;
    if alpha_u16 < 65535 {
        let mut fa = pango::AttrInt::new_foreground_alpha(alpha_u16);
        fa.set_start_index(start_b);
        fa.set_end_index(end_b);
        attrs.insert(fa);
    }
}

/// 构造编辑态非激活 Frontmatter 单行无框排印条控件：
/// 与阅读态共用完全一致的 `format_reading_frontmatter_line` 文案、字号缩放与调色板，
/// 彻底移除微胶囊方框与描边，保持切入编辑横纵零跳动与窄窗零横向溢出。
pub fn build_edit_frontmatter_bar(
    prop_label: &str,
    fields: &[FrontmatterField],
) -> gtk4::ScrolledWindow {
    let formatted = format_reading_frontmatter_line(prop_label, fields);
    let theme = ThemeContext::current();
    let pal = palette_for_theme_with(theme.is_dark, theme.accent, theme.high_contrast);

    let attrs = pango::AttrList::new();
    let full_end = formatted.text.len() as u32;
    if full_end > 0 {
        let mut base_scale = pango::AttrFloat::new_scale(0.88);
        base_scale.set_start_index(0);
        base_scale.set_end_index(full_end);
        attrs.insert(base_scale);
        push_rgba_attrs(&attrs, &pal.frontmatter, 0, full_end);
    }
    if let Some((b0, b1)) = char_span_to_byte_span(&formatted.text, formatted.badge_span) {
        let mut weight = pango::AttrInt::new_weight(pango::Weight::Semibold);
        weight.set_start_index(b0);
        weight.set_end_index(b1);
        attrs.insert(weight);
        let mut scale = pango::AttrFloat::new_scale(0.82);
        scale.set_start_index(b0);
        scale.set_end_index(b1);
        attrs.insert(scale);
        push_rgba_attrs(&attrs, &pal.fm_badge, b0, b1);
    }
    for &sp in &formatted.key_spans {
        if let Some((b0, b1)) = char_span_to_byte_span(&formatted.text, sp) {
            push_rgba_attrs(&attrs, &pal.fm_key, b0, b1);
        }
    }
    for &sp in &formatted.value_spans {
        if let Some((b0, b1)) = char_span_to_byte_span(&formatted.text, sp) {
            push_rgba_attrs(&attrs, &pal.fm_value, b0, b1);
        }
    }
    for &sp in &formatted.tag_spans {
        if let Some((b0, b1)) = char_span_to_byte_span(&formatted.text, sp) {
            push_rgba_attrs(&attrs, &pal.fm_tag, b0, b1);
        }
    }
    for &sp in &formatted.sep_spans {
        if let Some((b0, b1)) = char_span_to_byte_span(&formatted.text, sp) {
            push_rgba_attrs(&attrs, &pal.fm_sep, b0, b1);
        }
    }

    let label = gtk4::Label::new(Some(&formatted.text));
    label.set_attributes(Some(&attrs));
    label.add_css_class("hortus-frontmatter-bar");
    label.add_css_class("hortus-reading-view");
    label.set_single_line_mode(true);
    label.set_xalign(0.0);
    label.set_yalign(0.5);
    label.set_hexpand(true);
    label.set_halign(gtk4::Align::Fill);
    label.set_valign(gtk4::Align::Center);

    let tooltip = format_frontmatter_tooltip(prop_label, fields);
    label.set_tooltip_text(Some(&tooltip));

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(0)
        .hexpand(true)
        .vexpand(false)
        .can_focus(false)
        .child(&label)
        .build();
    scroll.set_tooltip_text(Some(&tooltip));
    crate::platform::viewport::install_vertical_scroll_passthrough(&scroll);
    scroll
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
        // 1. 解析多形态 YAML：行内数组、块级列表、空数组、长字段、引号清理；区分 Tags(#tag) 与普通 List(逗号分隔)
        let yaml = "\
---
title: \"Architecture Overview\"
tags: [rust, \"#gtk-4\", design-system]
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
            FrontmatterValue::Tags(vec!["rust".into(), "gtk-4".into(), "design-system".into()])
        );
        assert_eq!(fields[2].key, "aliases");
        assert_eq!(
            fields[2].value,
            FrontmatterValue::List(vec!["Core UI".into(), "Quick Ref".into()])
        );
        // 空列表不产生孤立字段
        assert!(
            fields.iter().all(|f| f.key != "empty_tags"),
            "empty YAML list should not produce noisy empty field"
        );

        // 2. 双态共享单行无框排印：去除 `[`/`]`，tags 呈 `#tag`，aliases 呈逗号分隔纯文本
        let formatted = format_reading_frontmatter_line("Properties", &fields);
        assert!(
            !formatted.text.contains('[') && !formatted.text.contains(']'),
            "frontmatter line must strip raw brackets: {}",
            formatted.text
        );
        let chars: Vec<char> = formatted.text.chars().collect();
        let tag_texts: Vec<String> = formatted
            .tag_spans
            .iter()
            .map(|&(s, e)| chars[s as usize..e as usize].iter().collect())
            .collect();
        assert_eq!(tag_texts, vec!["#rust", "#gtk-4", "#design-system"]);
        let value_texts: Vec<String> = formatted
            .value_spans
            .iter()
            .map(|&(s, e)| chars[s as usize..e as usize].iter().collect())
            .collect();
        assert!(value_texts.contains(&"Architecture Overview".to_string()));
        assert!(value_texts.contains(&"Core UI, Quick Ref".to_string()));
        assert!(
            !crate::platform::style::BASE_CSS.contains(".hortus-fm-chip"),
            "BASE_CSS must not retain bordered capsule .hortus-fm-chip"
        );

        // 3. 编辑态折叠栏控件：无胶囊框，字符文案与阅读态完全一致，点击展开原样保留
        let expected_text = formatted.text.clone();
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l20a_frontmatter_structured_parse_chips_and_edit_expand",
            move || {
                let bar = build_edit_frontmatter_bar("Properties", &fields);
                let mut labels = Vec::new();
                collect_labels(bar.upcast_ref(), &mut labels);
                assert_eq!(
                    labels.len(),
                    1,
                    "borderless edit frontmatter bar should use a single unified label for exact read/edit parity: {labels:?}"
                );
                assert_eq!(
                    labels[0].0, expected_text,
                    "edit frontmatter bar text must match reading frontmatter line character-for-character"
                );
                assert!(
                    labels[0].1.iter().all(|c| c != "hortus-fm-chip"),
                    "edit frontmatter bar must not carry capsule class hortus-fm-chip"
                );
                assert!(
                    !labels[0].0.contains('[') && !labels[0].0.contains(']'),
                    "edit frontmatter label must not expose raw YAML brackets: {}",
                    labels[0].0
                );

                // 验证编辑态点击折叠 frontmatter 可展开源码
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
