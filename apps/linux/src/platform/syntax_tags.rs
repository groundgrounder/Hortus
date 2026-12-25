// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 代码块卡片与伴随纯文本视图共享的 `syn_*` 语法高亮标签注册、主题同步与
//! `128 KiB` / `16 KiB` 单行词法护栏应用逻辑。

use crate::platform::style::{ThemeContext, code_syntax_palette_for};
use crate::render::code_syntax::{SyntaxKind, SyntaxSpan, highlight_code};
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;

/// 语法高亮正文总字节上限（128 KiB），超过则自动降级为纯文本着色。
pub const SYNTAX_HIGHLIGHT_MAX_BYTES: usize = 128 * 1024;
/// 语法高亮任意单行字节上限（16 KiB），防止压缩 JS/JSON/SVG 单行退化卡顿。
pub const SYNTAX_HIGHLIGHT_MAX_LINE_BYTES: usize = 16 * 1024;

pub const SYNTAX_TAG_NAMES: [&str; 8] = [
    "syn_plain",
    "syn_keyword",
    "syn_string",
    "syn_comment",
    "syn_number",
    "syn_type",
    "syn_function",
    "syn_attribute",
];

/// 当正文总字节数超过 `128 KiB` 或存在任一单行字节数超过 `16 KiB` 时返回 `true`。
pub fn exceeds_syntax_highlight_guardrail(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() > SYNTAX_HIGHLIGHT_MAX_BYTES {
        return true;
    }
    let mut line_bytes = 0usize;
    for &b in bytes {
        if b == b'\n' {
            line_bytes = 0;
        } else {
            line_bytes += 1;
            if line_bytes > SYNTAX_HIGHLIGHT_MAX_LINE_BYTES {
                return true;
            }
        }
    }
    false
}

/// 在 `GtkTextTagTable` 中幂等注册全套 `syn_*` 语法高亮标签（应在 `find_match`/`find_current` 之前调用）。
pub fn register_syntax_tags(table: &gtk4::TextTagTable) {
    let ensure_tag = |name: &str, build: &dyn Fn() -> gtk4::TextTag| {
        if table.lookup(name).is_none() {
            table.add(&build());
        }
    };
    ensure_tag("syn_plain", &|| {
        gtk4::TextTag::builder().name("syn_plain").build()
    });
    ensure_tag("syn_keyword", &|| {
        gtk4::TextTag::builder()
            .name("syn_keyword")
            .weight(600)
            .build()
    });
    ensure_tag("syn_string", &|| {
        gtk4::TextTag::builder().name("syn_string").build()
    });
    ensure_tag("syn_comment", &|| {
        gtk4::TextTag::builder()
            .name("syn_comment")
            .style(pango::Style::Italic)
            .build()
    });
    ensure_tag("syn_number", &|| {
        gtk4::TextTag::builder().name("syn_number").build()
    });
    ensure_tag("syn_type", &|| {
        gtk4::TextTag::builder().name("syn_type").build()
    });
    ensure_tag("syn_function", &|| {
        gtk4::TextTag::builder().name("syn_function").build()
    });
    ensure_tag("syn_attribute", &|| {
        gtk4::TextTag::builder().name("syn_attribute").build()
    });
}

/// 依据单一语义调色板同步 `syn_*` 标签颜色。
pub fn apply_syntax_tag_theme(table: &gtk4::TextTagTable, ctx: ThemeContext) {
    let syn = code_syntax_palette_for(ctx);
    let set_fg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_foreground_rgba(Some(rgba));
        }
    };
    set_fg("syn_plain", &syn.plain);
    set_fg("syn_keyword", &syn.keyword);
    set_fg("syn_string", &syn.string);
    set_fg("syn_comment", &syn.comment);
    set_fg("syn_number", &syn.number);
    set_fg("syn_type", &syn.type_name);
    set_fg("syn_function", &syn.function);
    set_fg("syn_attribute", &syn.attribute);
}

/// 仅清除缓冲区内 `syn_*` 标签，不触碰 `find_match`/`find_current` 与原生 Undo/Redo 栈。
pub fn clear_syntax_tags(buffer: &gtk4::TextBuffer) {
    let start = buffer.start_iter();
    let end = buffer.end_iter();
    let table = buffer.tag_table();
    for name in SYNTAX_TAG_NAMES {
        if let Some(tag) = table.lookup(name) {
            buffer.remove_tag(&tag, &start, &end);
        }
    }
}

/// 将词法高亮区间一次性应用到 `buffer`（零 Undo 污染）。
pub fn apply_syntax_spans(buffer: &gtk4::TextBuffer, spans: &[SyntaxSpan]) {
    let max_chars = buffer.char_count();
    if max_chars <= 0 || spans.is_empty() {
        return;
    }
    let table = buffer.tag_table();
    let tags = [
        table.lookup(SyntaxKind::Keyword.tag_name()),
        table.lookup(SyntaxKind::String.tag_name()),
        table.lookup(SyntaxKind::Comment.tag_name()),
        table.lookup(SyntaxKind::Number.tag_name()),
        table.lookup(SyntaxKind::Type.tag_name()),
        table.lookup(SyntaxKind::Function.tag_name()),
        table.lookup(SyntaxKind::Attribute.tag_name()),
    ];
    let mut cursor = buffer.start_iter();
    let mut cursor_off = 0i32;
    for span in spans {
        let cs = span.char_start.clamp(0, max_chars);
        let ce = span.char_end.clamp(0, max_chars);
        if cs >= ce {
            continue;
        }
        let tag_idx = match span.kind {
            SyntaxKind::Keyword => 0,
            SyntaxKind::String => 1,
            SyntaxKind::Comment => 2,
            SyntaxKind::Number => 3,
            SyntaxKind::Type => 4,
            SyntaxKind::Function => 5,
            SyntaxKind::Attribute => 6,
        };
        let Some(ref tag) = tags[tag_idx] else {
            continue;
        };
        if cs >= cursor_off {
            cursor.forward_chars(cs - cursor_off);
        } else {
            cursor.set_offset(cs);
        }
        let mut e_it = cursor;
        e_it.forward_chars(ce - cs);
        buffer.apply_tag(tag, &cursor, &e_it);
        cursor = e_it;
        cursor_off = ce;
    }
}

/// 清空并重刷语法高亮标签；返回是否触发 `128 KiB` / `16 KiB` 单行护栏降级。
pub fn apply_syntax_highlighting(
    buffer: &gtk4::TextBuffer,
    language: Option<&str>,
    fill_plain_tag: bool,
) -> bool {
    clear_syntax_tags(buffer);
    let full_start = buffer.start_iter();
    let full_end = buffer.end_iter();
    if fill_plain_tag {
        buffer.apply_tag_by_name("syn_plain", &full_start, &full_end);
    }
    let max_chars = buffer.char_count();
    if max_chars <= 0 {
        return false;
    }
    if (max_chars as usize) > SYNTAX_HIGHLIGHT_MAX_BYTES {
        return true;
    }
    if !fill_plain_tag && language.is_none() {
        return false;
    }
    let text = buffer.text(&full_start, &full_end, false);
    if exceeds_syntax_highlight_guardrail(&text) {
        return true;
    }
    let spans = highlight_code(&text, language);
    apply_syntax_spans(buffer, &spans);
    false
}
