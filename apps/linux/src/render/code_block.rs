// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读态独立原生代码块卡片与零外部依赖轻量词法高亮器。
//!
//! 内部采用只读原生 `gtk4::TextView` + `gtk4::TextBuffer`（零 WebView），
//! 保留自由框选、复制、`FindBar` 跨段全文查找与横向滚动（挂载纵滚透传）。

use crate::platform::style::{ThemeContext, palette_for_theme_with};
#[cfg(any(test, feature = "automation"))]
use crate::platform::style::{code_syntax_palette_for, contrast_ratio};
use crate::platform::syntax_tags;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const COPY_FEEDBACK_MS: u64 = 1600;

#[cfg(test)]
pub use crate::render::code_syntax::extract_fence_language;

/// 格式化代码卡片底色与各语法类别的 WCAG 2.1 对比度摘要（用于遥测与验收日志）。
#[cfg(any(test, feature = "automation"))]
pub fn format_contrast_report(ctx: ThemeContext) -> String {
    let p = code_syntax_palette_for(ctx);
    let fmt_rgb = |c: &gdk::RGBA| {
        format!(
            "rgb({},{},{})",
            (c.red() * 255.0).round() as u8,
            (c.green() * 255.0).round() as u8,
            (c.blue() * 255.0).round() as u8
        )
    };
    format!(
        "dark={} high_contrast={} card_bg={} plain={:.2}:1 keyword={:.2}:1 string={:.2}:1 number={:.2}:1 type={:.2}:1 function={:.2}:1 attribute={:.2}:1 comment={:.2}:1",
        ctx.is_dark,
        ctx.high_contrast,
        fmt_rgb(&p.card_bg),
        contrast_ratio(&p.plain, &p.card_bg),
        contrast_ratio(&p.keyword, &p.card_bg),
        contrast_ratio(&p.string, &p.card_bg),
        contrast_ratio(&p.number, &p.card_bg),
        contrast_ratio(&p.type_name, &p.card_bg),
        contrast_ratio(&p.function, &p.card_bg),
        contrast_ratio(&p.attribute, &p.card_bg),
        contrast_ratio(&p.comment, &p.card_bg),
    )
}

pub(crate) fn create_code_tag_table(ctx: ThemeContext) -> gtk4::TextTagTable {
    let table = gtk4::TextTagTable::new();
    syntax_tags::register_syntax_tags(&table);
    // 查找高亮标签置于最高优先级，确保 Ctrl+F 命中覆盖语法着色。
    table.add(&gtk4::TextTag::builder().name("find_match").build());
    table.add(&gtk4::TextTag::builder().name("find_current").build());
    apply_code_tag_table_theme(&table, ctx);
    table
}

pub fn apply_code_tag_table_theme(table: &gtk4::TextTagTable, ctx: ThemeContext) {
    syntax_tags::apply_syntax_tag_theme(table, ctx);
    let base = palette_for_theme_with(ctx.is_dark, ctx.accent, ctx.high_contrast);
    let set_bg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_background_rgba(Some(rgba));
        }
    };
    set_bg("find_match", &base.find_match_bg);
    set_bg("find_current", &base.find_current_bg);
}

/// 超过 128 KiB 的超大代码块自动降级为纯文本着色，防止主线程词法扫描卡顿。
#[cfg(test)]
pub const MAX_CODE_HIGHLIGHT_BYTES: usize = syntax_tags::SYNTAX_HIGHLIGHT_MAX_BYTES;

pub fn exceeds_code_highlight_guardrail(code: &str) -> bool {
    syntax_tags::exceeds_syntax_highlight_guardrail(code)
}

/// 供代码卡片（初始化与编辑态实时词法刷新）共享的零副作用语法着色函数：
/// 仅增删 `syn_*` 标签，绝不触碰 `find_match`/`find_current` 与缓冲区原生撤销栈。
pub fn apply_code_syntax_highlighting(buffer: &gtk4::TextBuffer, language: Option<&str>) {
    let _ = syntax_tags::apply_syntax_highlighting(buffer, language, true);
}

/// 仅清空语法高亮标签并应用基础正文色（用于超大代码块防卡顿降级路径）。
pub fn apply_code_plain_only(buffer: &gtk4::TextBuffer) {
    syntax_tags::clear_syntax_tags(buffer);
    buffer.apply_tag_by_name("syn_plain", &buffer.start_iter(), &buffer.end_iter());
}

/// 阅读态与编辑态共享原生代码块卡片句柄：保留 `GtkTextView` 交互、`FindBar` 查找与主题实时刷新。
#[derive(Clone)]
pub struct CodeBlockCard {
    root: gtk4::Widget,
    text_view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    tools_box: gtk4::Box,
    #[cfg_attr(not(test), allow(dead_code))]
    hscroll: gtk4::ScrolledWindow,
    language: Option<String>,
}

impl CodeBlockCard {
    pub fn widget(&self) -> &gtk4::Widget {
        &self.root
    }

    pub fn text_view(&self) -> &gtk4::TextView {
        &self.text_view
    }

    pub fn buffer(&self) -> &gtk4::TextBuffer {
        &self.buffer
    }

    pub fn tools_box(&self) -> &gtk4::Box {
        &self.tools_box
    }

    #[cfg(test)]
    pub fn hscroll(&self) -> &gtk4::ScrolledWindow {
        &self.hscroll
    }

    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    pub fn contains_widget(&self, widget: &gtk4::Widget) -> bool {
        widget == &self.root || widget.is_ancestor(&self.root)
    }

    pub fn code_text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false)
            .to_string()
    }

    /// 原地重刷全部词法高亮标签（不干扰缓冲区原生撤销栈）。
    pub fn rehighlight(&self) {
        apply_code_syntax_highlighting(&self.buffer, self.language.as_deref());
    }

    /// 原地同步代码卡片语法高亮与查找高亮配色（无控件重建、无引用循环）。
    pub fn apply_theme(&self, ctx: ThemeContext) {
        apply_code_tag_table_theme(&self.buffer.tag_table(), ctx);
    }
}

fn build_copy_button(buffer: &gtk4::TextBuffer, floating: bool) -> gtk4::Button {
    let btn = gtk4::Button::from_icon_name("edit-copy-symbolic");
    btn.add_css_class("flat");
    btn.add_css_class("hortus-code-copy-btn");
    if floating {
        btn.add_css_class("hortus-code-copy-floating");
        btn.set_halign(gtk4::Align::End);
        btn.set_valign(gtk4::Align::Start);
    } else {
        btn.set_halign(gtk4::Align::End);
        btn.set_valign(gtk4::Align::Center);
    }
    btn.set_focus_on_click(false);
    btn.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::CodeCopyTooltip)));

    let buf_weak = buffer.downgrade();
    let feedback_gen = Rc::new(Cell::new(0u64));
    btn.connect_clicked(move |button| {
        let Some(buf) = buf_weak.upgrade() else {
            return;
        };
        let code = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&code);
        }
        let next_gen = feedback_gen.get().wrapping_add(1);
        feedback_gen.set(next_gen);
        button.set_icon_name("emblem-ok-symbolic");
        button.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::CodeCopiedTooltip)));

        let btn_weak = button.downgrade();
        let gen_cb = Rc::clone(&feedback_gen);
        glib::timeout_add_local_once(Duration::from_millis(COPY_FEEDBACK_MS), move || {
            if gen_cb.get() != next_gen {
                return;
            }
            if let Some(b) = btn_weak.upgrade() {
                b.set_icon_name("edit-copy-symbolic");
                b.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::CodeCopyTooltip)));
            }
        });
    });
    btn
}

fn attach_double_click_open_source(
    target: &impl IsA<gtk4::Widget>,
    source_byte_start: u64,
    source_byte_end: u64,
    on_open_source: Rc<dyn Fn(u64, u64)>,
) {
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_pressed(move |gesture, n_press, _, _| {
        if n_press == 2 {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            (on_open_source)(source_byte_start, source_byte_end);
        }
    });
    target.add_controller(click);
}

/// 构造阅读态独立原生代码块卡片（只读，双击手势由 `reading/surface.rs` 按非嵌入表面统一托管）。
pub fn build_reading_code_block_card(code: &str, language: Option<String>) -> CodeBlockCard {
    build_code_block_card_inner(code, language, 0, 0, None, false)
}

/// 构造阅读态独立原生代码块卡片（旧回调接口，供既有组件单测兼容）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn build_code_block_card(
    code: &str,
    language: Option<String>,
    source_byte_start: u64,
    source_byte_end: u64,
    on_open_source: Rc<dyn Fn(u64, u64)>,
) -> CodeBlockCard {
    build_code_block_card_inner(
        code,
        language,
        source_byte_start,
        source_byte_end,
        Some(on_open_source),
        true,
    )
}

/// 构造编辑态原位可编辑代码块卡片：保留完全一致的视觉外壳、顶栏复制按钮与语法高亮，
/// 不再挂顶栏语言双击退源码（需要编辑原始围栏语法时统一用源码模式 `Ctrl+/`）。
pub fn build_editable_code_block_card(code: &str, language: Option<String>) -> CodeBlockCard {
    build_code_block_card_inner(code, language, 0, 0, None, false)
}

fn build_code_block_card_inner(
    code: &str,
    language: Option<String>,
    source_byte_start: u64,
    source_byte_end: u64,
    on_open_source: Option<Rc<dyn Fn(u64, u64)>>,
    double_click_body_opens_source: bool,
) -> CodeBlockCard {
    let ctx = ThemeContext::current();
    let table = create_code_tag_table(ctx);
    let buffer = gtk4::TextBuffer::new(Some(&table));
    buffer.set_enable_undo(false);
    buffer.set_text(code);
    apply_code_syntax_highlighting(&buffer, language.as_deref());
    buffer.set_enable_undo(true);

    let has_header = language.as_deref().is_some_and(|l| !l.trim().is_empty());
    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::None)
        .left_margin(14)
        .right_margin(if has_header { 14 } else { 42 })
        .top_margin(10)
        .bottom_margin(10)
        .pixels_above_lines(0)
        .pixels_below_lines(0)
        .hexpand(true)
        .vexpand(false)
        .build();
    text_view.add_css_class("hortus-code-view");

    let hscroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(120)
        .hexpand(true)
        .halign(gtk4::Align::Fill)
        .child(&text_view)
        .build();
    hscroll.add_css_class("hortus-code-scroll");
    crate::platform::viewport::install_vertical_scroll_passthrough(&hscroll);

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    card.add_css_class("hortus-code-card");
    card.set_overflow(gtk4::Overflow::Hidden);
    card.set_hexpand(true);
    card.set_halign(gtk4::Align::Fill);

    let tools_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    let copy_btn;

    if let Some(ref lang_text) = language
        && !lang_text.trim().is_empty()
    {
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("hortus-code-header");
        header.set_hexpand(true);

        let lang_lbl = gtk4::Label::new(Some(lang_text.trim()));
        lang_lbl.add_css_class("hortus-code-lang");
        lang_lbl.set_halign(gtk4::Align::Start);
        lang_lbl.set_hexpand(true);
        lang_lbl.set_ellipsize(pango::EllipsizeMode::End);

        copy_btn = build_copy_button(&buffer, false);
        tools_box.set_halign(gtk4::Align::End);
        tools_box.set_valign(gtk4::Align::Center);
        tools_box.append(&copy_btn);
        header.append(&lang_lbl);
        header.append(&tools_box);
        if let Some(ref cb) = on_open_source {
            attach_double_click_open_source(
                &lang_lbl,
                source_byte_start,
                source_byte_end,
                Rc::clone(cb),
            );
        }
        card.append(&header);
        card.append(&hscroll);
    } else {
        let overlay = gtk4::Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_halign(gtk4::Align::Fill);
        overlay.set_child(Some(&hscroll));

        copy_btn = build_copy_button(&buffer, true);
        tools_box.set_halign(gtk4::Align::End);
        tools_box.set_valign(gtk4::Align::Start);
        tools_box.append(&copy_btn);
        overlay.add_overlay(&tools_box);
        overlay.set_measure_overlay(&tools_box, false);
        card.append(&overlay);
    }

    if double_click_body_opens_source && let Some(cb) = on_open_source {
        attach_double_click_open_source(&card, source_byte_start, source_byte_end, cb);
    }

    CodeBlockCard {
        root: card.upcast(),
        text_view,
        buffer,
        tools_box,
        hscroll,
        language: language.filter(|l| !l.trim().is_empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::style::DEFAULT_ACCENT_RGBA;
    use crate::render::code_syntax::{SyntaxKind, highlight_code};

    #[test]
    fn extract_fence_language_handles_variants_and_indented_blocks() {
        assert_eq!(extract_fence_language("```python\n"), Some("python".into()));
        assert_eq!(
            extract_fence_language("  ```rust,no_run\n"),
            Some("rust".into())
        );
        assert_eq!(
            extract_fence_language("~~~ts title=\"demo.ts\"\r\n"),
            Some("ts".into())
        );
        assert_eq!(extract_fence_language("```c++\n"), Some("c++".into()));
        assert_eq!(
            extract_fence_language("> ```bash {.line-numbers}\n"),
            Some("bash".into())
        );
        assert_eq!(extract_fence_language("- ```json\n"), Some("json".into()));
        assert_eq!(extract_fence_language("```\n"), None);
        assert_eq!(extract_fence_language("~~~   \n"), None);
        assert_eq!(extract_fence_language("    let x = 1;\n"), None);
    }

    #[test]
    fn syntax_highlighter_covers_multiple_languages_with_unicode_safety() {
        let py = "# 注释：示例\n@dataclass\ndef next_step(question: str) -> str:\n    count = 42\n    return f\"Try {question} 🎉\"\n";
        let py_spans = highlight_code(py, Some("python"));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Function));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::String));
        let py_chars = py.chars().count() as i32;
        assert!(
            py_spans
                .iter()
                .all(|s| s.char_start >= 0 && s.char_end <= py_chars && s.char_start < s.char_end)
        );

        let rs = "#[derive(Debug)]\npub fn run<'a>(items: Vec<usize>) -> bool {\n    println!(\"ok {}\", 0x2A);\n    true // done\n}\n";
        let rs_spans = highlight_code(rs, Some("rust"));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Function));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Comment));

        let json = "{\n  \"name\": \"hortus\",\n  \"port\": 8080,\n  \"enabled\": true\n}\n";
        let json_spans = highlight_code(json, Some("json"));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));

        let sh =
            "# deploy\nexport MODE=\"fast\"\nif true; then\n  cargo test --offline $MODE\nfi\n";
        let sh_spans = highlight_code(sh, Some("bash"));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Function));

        let sql = "-- query\nSELECT id, title FROM notes WHERE count >= 3;\n";
        let sql_spans = highlight_code(sql, Some("sql"));
        assert!(sql_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(sql_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(sql_spans.iter().any(|s| s.kind == SyntaxKind::Number));

        let toml = "[package]\nname = \"hortus\"\nversion = 2\nedition = true\n";
        let toml_spans = highlight_code(toml, Some("toml"));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));

        let yaml = "title: \"demo\"\ncount: 12\nactive: true # flag\n";
        let yaml_spans = highlight_code(yaml, Some("yaml"));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Comment));

        let html = "<!-- note --><div class=\"card\">hi</div>";
        let html_spans = highlight_code(html, Some("html"));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::String));

        let css = ".card { border-radius: 10px; color: #3584e4; }";
        let css_spans = highlight_code(css, Some("css"));
        assert!(css_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(css_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(css_spans.iter().any(|s| s.kind == SyntaxKind::Number));
    }

    #[test]
    fn code_syntax_palette_meets_wcag_in_dark_light_and_high_contrast() {
        let accents = [
            DEFAULT_ACCENT_RGBA,
            gdk::RGBA::new(0.90, 0.38, 0.0, 1.0),
            gdk::RGBA::new(0.18, 0.72, 0.44, 1.0),
        ];
        for is_dark in [false, true] {
            for high_contrast in [false, true] {
                let min_main = if high_contrast { 7.0 } else { 4.5 };
                let min_comment = if high_contrast { 4.5 } else { 3.5 };
                for accent in accents {
                    let ctx = ThemeContext {
                        is_dark,
                        high_contrast,
                        accent,
                    };
                    let p = code_syntax_palette_for(ctx);
                    for (name, color) in [
                        ("plain", &p.plain),
                        ("keyword", &p.keyword),
                        ("string", &p.string),
                        ("number", &p.number),
                        ("type_name", &p.type_name),
                        ("function", &p.function),
                        ("attribute", &p.attribute),
                    ] {
                        let ratio = contrast_ratio(color, &p.card_bg);
                        assert!(
                            ratio >= min_main,
                            "{name} contrast {ratio:.2} < {min_main} (dark={is_dark}, hc={high_contrast})"
                        );
                    }
                    let comment_ratio = contrast_ratio(&p.comment, &p.card_bg);
                    assert!(
                        comment_ratio >= min_comment,
                        "comment contrast {comment_ratio:.2} < {min_comment} (dark={is_dark}, hc={high_contrast})"
                    );
                }
                let report = format_contrast_report(ThemeContext {
                    is_dark,
                    high_contrast,
                    accent: DEFAULT_ACCENT_RGBA,
                });
                assert!(report.contains("card_bg=rgb("));
                assert!(report.contains("keyword="));
            }
        }
    }

    #[test]
    fn code_block_card_supports_theme_refresh_scroll_passthrough_and_zero_cycles() {
        crate::platform::style::run_on_gtk_test_thread(
            "code_block_card_supports_theme_refresh_scroll_passthrough_and_zero_cycles",
            || {
                let code = "def next_step(question: str) -> str:\n    return f\"Try {question}\"  # comment with very long tail to verify WrapMode::None horizontal scrolling behavior\n";
                let card =
                    build_code_block_card(code, Some("python".into()), 10, 120, Rc::new(|_, _| {}));
                assert_eq!(card.language(), Some("python"));
                assert_eq!(card.code_text(), code);
                assert_eq!(card.text_view().wrap_mode(), gtk4::WrapMode::None);
                assert!(!card.text_view().is_editable());
                assert_eq!(
                    card.hscroll().hscrollbar_policy(),
                    gtk4::PolicyType::Automatic
                );
                assert_eq!(card.hscroll().vscrollbar_policy(), gtk4::PolicyType::Never);

                let table = card.buffer().tag_table();
                let kw_tag = table.lookup("syn_keyword").expect("syn_keyword missing");
                assert!(card.buffer().start_iter().has_tag(&kw_tag));
                assert!(table.lookup("find_match").is_some());
                assert!(table.lookup("find_current").is_some());

                // 切换暗色/亮色主题同步刷新语法色
                card.apply_theme(ThemeContext {
                    is_dark: false,
                    high_contrast: false,
                    accent: DEFAULT_ACCENT_RGBA,
                });
                let light_kw = kw_tag.foreground_rgba().unwrap();
                card.apply_theme(ThemeContext {
                    is_dark: true,
                    high_contrast: false,
                    accent: DEFAULT_ACCENT_RGBA,
                });
                let dark_kw = kw_tag.foreground_rgba().unwrap();
                assert_ne!(light_kw, dark_kw);

                // 无语言标注的代码块卡片也能干净销毁、零循环引用
                let plain_card = build_code_block_card("echo hi", None, 0, 7, Rc::new(|_, _| {}));
                assert_eq!(plain_card.language(), None);

                let root_weak = card.widget().downgrade();
                let plain_weak = plain_card.widget().downgrade();
                drop(card);
                drop(plain_card);
                let ctx = glib::MainContext::default();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(
                    root_weak.upgrade().is_none(),
                    "CodeBlockCard leaked reference cycle"
                );
                assert!(
                    plain_weak.upgrade().is_none(),
                    "Unlabeled CodeBlockCard leaked reference cycle"
                );
            },
        );
    }

    #[test]
    fn l17b_f28_double_click_no_duplicate_header_controller_and_oversized_plain_degrade() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17b_f28_double_click_no_duplicate_header_controller_and_oversized_plain_degrade",
            || {
                let card = build_code_block_card(
                    "fn demo() -> i32 { 42 }",
                    Some("rust".into()),
                    0,
                    23,
                    Rc::new(|_, _| {}),
                );
                // 阅读态带语言顶栏时 header 不得再重复挂载双击 GestureClick（由 lang_lbl Claimed + card 兜底）
                let header = card
                    .widget()
                    .first_child()
                    .expect("card with language must have header");
                let controllers = header.observe_controllers();
                let mut click_gestures = 0usize;
                for i in 0..controllers.n_items() {
                    if controllers
                        .item(i)
                        .and_then(|o| o.downcast::<gtk4::GestureClick>().ok())
                        .is_some()
                    {
                        click_gestures += 1;
                    }
                }
                assert_eq!(
                    click_gestures, 0,
                    "double_click_body_opens_source=true 时 header 不得重复挂载双击手势"
                );

                // 超过 128 KiB 的大代码块自动降级为 syn_plain（零 syn_keyword 标签）
                let big_code = "fn large() -> i32 { 1 }\n".repeat(6000);
                assert!(big_code.len() > MAX_CODE_HIGHLIGHT_BYTES);
                let big_card = build_code_block_card(
                    &big_code,
                    Some("rust".into()),
                    0,
                    big_code.len() as u64,
                    Rc::new(|_, _| {}),
                );
                let tbl = big_card.buffer().tag_table();
                let kw = tbl.lookup("syn_keyword").expect("syn_keyword");
                let plain = tbl.lookup("syn_plain").expect("syn_plain");
                let start = big_card.buffer().start_iter();
                assert!(start.has_tag(&plain), "超大代码块应保留 syn_plain");
                assert!(!start.has_tag(&kw), "超大代码块应跳过全量词法高亮避免卡顿");
            },
        );
    }
}
