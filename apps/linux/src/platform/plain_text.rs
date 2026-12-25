// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 知识库伴随纯文本文件（`.txt`/`.yaml`/`.yml`/`.toml`/`.json`/`.csv`/`.tsv`）的统一等宽排版、
//! 轻量 OKLCH 词法高亮与 128 KiB / 16 KiB 单行性能降级护栏。

#[cfg(test)]
use crate::core::syntax_language_for_path;
use crate::core::{FileKind, Utf16Mapper};
use crate::platform::style::{
    ThemeContext, apply_source_styles_diff_timed, palette_for_theme_with,
};
use crate::platform::syntax_tags;
use crate::platform::typography::unified_prose_above_px;
#[cfg(test)]
use crate::render::code_syntax::{SyntaxSpan, highlight_code};
use gtk4::prelude::*;
use std::time::Instant;

/// 伴随纯文本词法高亮正文上限（128 KiB），超过则自动降级纯净等宽正文色。
#[cfg(test)]
pub const PLAIN_TEXT_HIGHLIGHT_MAX_BYTES: usize = syntax_tags::SYNTAX_HIGHLIGHT_MAX_BYTES;
/// 伴随纯文本词法高亮单行上限（16 KiB），防止压缩单行 JSON 等场景卡顿。
#[cfg(test)]
pub const PLAIN_TEXT_HIGHLIGHT_MAX_LINE_BYTES: usize = syntax_tags::SYNTAX_HIGHLIGHT_MAX_LINE_BYTES;

#[cfg(test)]
pub const PLAIN_TEXT_SYNTAX_TAG_NAMES: [&str; 8] = syntax_tags::SYNTAX_TAG_NAMES;

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlainTextHighlightResult {
    pub spans: Vec<SyntaxSpan>,
    pub degraded: bool,
}

/// 当正文总字节数超过 `128 KiB` 或存在任一单行字节数超过 `16 KiB` 时返回 `true`，
/// 提示调用方跳过逐 token 扫描并降级为纯净等宽正文色。
#[cfg(test)]
pub fn exceeds_highlight_guardrail(text: &str) -> bool {
    syntax_tags::exceeds_syntax_highlight_guardrail(text)
}

/// 按显式语法语言标签与护栏规则计算纯文本轻量词法高亮区间。
#[cfg(test)]
pub fn compute_plain_text_highlights_for_lang(
    text: &str,
    lang: Option<&str>,
) -> PlainTextHighlightResult {
    let Some(lang) = lang else {
        return PlainTextHighlightResult {
            spans: Vec::new(),
            degraded: false,
        };
    };
    if text.is_empty() {
        return PlainTextHighlightResult {
            spans: Vec::new(),
            degraded: false,
        };
    }
    if exceeds_highlight_guardrail(text) {
        return PlainTextHighlightResult {
            spans: Vec::new(),
            degraded: true,
        };
    }
    PlainTextHighlightResult {
        spans: highlight_code(text, Some(lang)),
        degraded: false,
    }
}

/// 按文件路径与护栏规则计算伴随纯文本的轻量词法高亮区间：
/// - `.yaml`/`.yml`/`.toml`/`.json` 在护栏内返回词法区间；
/// - `.txt`/`.csv`/`.tsv` 保持纯净等宽正文色（返回空区间且 `degraded = false`）；
/// - 超过 128 KiB 或单行超过 16 KiB 返回空区间且 `degraded = true`。
#[cfg(test)]
pub fn compute_plain_text_highlights(text: &str, path: &str) -> PlainTextHighlightResult {
    compute_plain_text_highlights_for_lang(text, syntax_language_for_path(path))
}

/// 在共享 `GtkTextTagTable` 中幂等注册词法高亮标签（应在 `find_match`/`find_current` 之前调用）。
pub fn register_plain_text_tags(table: &gtk4::TextTagTable) {
    syntax_tags::register_syntax_tags(table);
}

/// 使用 `L20a` 低饱和 OKLCH 三态 WCAG 调色板同步 `syn_*` 标签颜色。
pub fn apply_plain_text_tag_theme(table: &gtk4::TextTagTable, ctx: ThemeContext) {
    syntax_tags::apply_syntax_tag_theme(table, ctx);
}

/// 为伴随纯文本阅读视图创建精简同源 `GtkTextTagTable`（仅含 `syn_*` 与最高优先级查找高亮标签）。
pub fn create_plain_text_reading_tag_table(ctx: ThemeContext) -> gtk4::TextTagTable {
    let table = gtk4::TextTagTable::new();
    syntax_tags::register_syntax_tags(&table);
    table.add(&gtk4::TextTag::builder().name("find_match").build());
    table.add(&gtk4::TextTag::builder().name("find_current").build());
    syntax_tags::apply_syntax_tag_theme(&table, ctx);
    let base = palette_for_theme_with(ctx.is_dark, ctx.accent, ctx.high_contrast);
    if let Some(tag) = table.lookup("find_match") {
        tag.set_background_rgba(Some(&base.find_match_bg));
    }
    if let Some(tag) = table.lookup("find_current") {
        tag.set_background_rgba(Some(&base.find_current_bg));
    }
    table
}

/// 仅清除缓冲区内 `syn_*` 语法标签，绝不触碰 `find_match`/`find_current` 与原生 Undo/Redo 栈。
pub fn clear_plain_text_syntax_tags(buffer: &gtk4::TextBuffer) {
    syntax_tags::clear_syntax_tags(buffer);
}

/// 为阅读态或编辑态 `GtkTextBuffer` 按显式语法语言标签应用纯文本轻量词法高亮（零 Undo 污染）。
/// 返回是否触发了 128 KiB / 16 KiB 性能降级护栏。
pub fn apply_plain_text_highlighting_for_lang(
    buffer: &gtk4::TextBuffer,
    lang: Option<&str>,
) -> bool {
    syntax_tags::apply_syntax_highlighting(buffer, lang, false)
}

/// 为阅读态或编辑态 `GtkTextBuffer` 应用伴随纯文本轻量词法高亮（零 Undo 污染）。
/// 返回是否触发了 128 KiB / 16 KiB 性能降级护栏。
#[cfg(test)]
pub fn apply_plain_text_highlighting(buffer: &gtk4::TextBuffer, path: &str) -> bool {
    apply_plain_text_highlighting_for_lang(buffer, syntax_language_for_path(path))
}

/// 按显式文件类别与语法语言应用编辑缓冲区样式（兼容单文件隐藏配置与符号链接目标）。
pub fn apply_edit_buffer_styles_for_kind(
    file_kind: FileKind,
    syntax_language: Option<&str>,
    buffer: &gtk4::TextBuffer,
    text: &str,
    packed_runs: &[u8],
    prev_runs: &mut Vec<(usize, usize, u32)>,
) -> u64 {
    let started = Instant::now();
    if file_kind == FileKind::PlainText {
        if !prev_runs.is_empty() {
            let mapper = Utf16Mapper::new(text);
            let _ = apply_source_styles_diff_timed(buffer, &mapper, &[], prev_runs);
        }
        let _ = apply_plain_text_highlighting_for_lang(buffer, syntax_language);
        started.elapsed().as_micros() as u64
    } else {
        clear_plain_text_syntax_tags(buffer);
        let mapper = Utf16Mapper::new(text);
        let _ = apply_source_styles_diff_timed(buffer, &mapper, packed_runs, prev_runs);
        started.elapsed().as_micros() as u64
    }
}

/// 校验当前文档版本与输入法组合态后应用编辑区样式，供节流重放与组合态结束后重放共享。
pub fn apply_restyle_if_current(
    _path: &str,
    buffer: &gtk4::TextBuffer,
    live_preview: &crate::editor::LivePreviewController,
    edit_state: &std::rc::Rc<std::cell::RefCell<crate::editor::EditState>>,
    expected_rev: u64,
    packed_runs: &[u8],
) -> Option<u64> {
    let (text, revision, file_kind, syntax_language) = {
        let edit = edit_state.borrow();
        (
            edit.text.clone(),
            edit.revision,
            edit.file_kind,
            edit.syntax_language,
        )
    };
    if expected_rev != revision {
        return None;
    }
    if live_preview.is_preedit_active() {
        edit_state.borrow_mut().pending_restyle_after_preedit = true;
        return None;
    }
    live_preview.preserve_viewport();
    let mut prev_runs = std::mem::take(&mut edit_state.borrow_mut().last_applied_runs);
    let micros = apply_edit_buffer_styles_for_kind(
        file_kind,
        syntax_language,
        buffer,
        &text,
        packed_runs,
        &mut prev_runs,
    );
    live_preview.set_runs(&prev_runs);
    edit_state.borrow_mut().last_applied_runs = prev_runs;
    Some(micros)
}

/// 按显式文件类别同步编辑态 `TextView` 的排版类与行距。
pub fn sync_edit_view_for_kind(file_kind: FileKind, view: &gtk4::TextView, font_size: f64) {
    if file_kind == FileKind::PlainText {
        view.add_css_class("hortus-plain-text-view");
        view.set_pixels_above_lines(0);
    } else {
        view.remove_css_class("hortus-plain-text-view");
        view.set_pixels_above_lines(unified_prose_above_px(font_size, false));
    }
    view.set_pixels_below_lines(0);
}

/// 为伴随纯文本阅读视图构造逐行 1:1 `(utf16_offset, char_offset)` 锚点表，保障 `Ctrl+E` 双向零跳动保锚。
pub fn build_plain_text_line_anchors(text: &str) -> Vec<(u64, i32)> {
    let mut anchors = Vec::new();
    let mut u16_off = 0u64;
    let mut char_off = 0i32;
    anchors.push((0, 0));
    for line in text.split_inclusive('\n') {
        u16_off += line.encode_utf16().count() as u64;
        char_off += line.chars().count() as i32;
        if line.ends_with('\n') {
            anchors.push((u16_off, char_off));
        }
    }
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{
        FileKind, file_kind_for_path, is_markdown_path, is_mmd_path, is_plain_text_path,
        is_supported_file_name,
    };
    use crate::platform::style::{DEFAULT_ACCENT_RGBA, contrast_ratio, create_edit_tag_table};

    #[test]
    fn l21_file_classification_delegates_strictly_to_kernel() {
        for name in [
            "notes.txt",
            "NOTES.TXT",
            "roadmap.yaml",
            "config.yml",
            "settings.toml",
            "data.json",
            "table.csv",
            "grid.tsv",
        ] {
            assert_eq!(file_kind_for_path(name), Some(FileKind::PlainText));
            assert!(is_supported_file_name(name));
            assert!(is_plain_text_path(name));
            assert!(!is_markdown_path(name));
            assert!(!is_mmd_path(name));
        }

        assert_eq!(syntax_language_for_path("roadmap.yaml"), Some("yaml"));
        assert_eq!(syntax_language_for_path("config.YML"), Some("yaml"));
        assert_eq!(syntax_language_for_path("Cargo.toml"), Some("toml"));
        assert_eq!(syntax_language_for_path("data.JSON"), Some("json"));
        for plain in ["notes.txt", "table.csv", "grid.tsv", "doc.md", "diag.mmd"] {
            assert_eq!(syntax_language_for_path(plain), None);
        }

        for rejected in ["main.rs", "script.py", "app.log", ".env", ".hidden.yaml"] {
            assert_eq!(file_kind_for_path(rejected), None);
            assert!(!is_supported_file_name(rejected));
            assert!(!is_plain_text_path(rejected));
        }
    }

    #[test]
    fn l21_highlight_guardrail_and_language_rules() {
        let exact_max = "a\n".repeat(PLAIN_TEXT_HIGHLIGHT_MAX_BYTES / 2);
        assert_eq!(exact_max.len(), PLAIN_TEXT_HIGHLIGHT_MAX_BYTES);
        assert!(!exceeds_highlight_guardrail(&exact_max));

        let over_max = format!("{exact_max}x");
        assert!(exceeds_highlight_guardrail(&over_max));

        let exact_line = "k".repeat(PLAIN_TEXT_HIGHLIGHT_MAX_LINE_BYTES);
        assert!(!exceeds_highlight_guardrail(&exact_line));
        let over_line = format!("{exact_line}x");
        assert!(exceeds_highlight_guardrail(&over_line));

        // 超过 128 KiB 的 YAML 与超过 16 KiB 的压缩单行 JSON 均应快速降级。
        let big_yaml = "key: \"value\"\n".repeat(11_000);
        assert!(big_yaml.len() > PLAIN_TEXT_HIGHLIGHT_MAX_BYTES);
        let started = Instant::now();
        let big_res = compute_plain_text_highlights(&big_yaml, "big.yaml");
        assert!(big_res.degraded);
        assert!(big_res.spans.is_empty());
        assert!(started.elapsed().as_millis() < 50);

        let minified_json = format!("{{\"items\":[{}]}}", vec!["{\"k\":1}"; 2500].join(","));
        assert!(minified_json.len() > PLAIN_TEXT_HIGHLIGHT_MAX_LINE_BYTES);
        assert!(minified_json.len() < PLAIN_TEXT_HIGHLIGHT_MAX_BYTES);
        let line_res = compute_plain_text_highlights(&minified_json, "minified.json");
        assert!(line_res.degraded);
        assert!(line_res.spans.is_empty());

        // YAML / TOML / JSON 产出有效词法高亮，TXT / CSV / TSV 保持纯净纯色。
        let yaml_res = compute_plain_text_highlights(
            "# comment\ntitle: \"hello\"\nenabled: true\ncount: 42\n",
            "roadmap.yaml",
        );
        assert!(!yaml_res.degraded && !yaml_res.spans.is_empty());
        let toml_res = compute_plain_text_highlights(
            "[agent]\nname = \"hortus\"\nport = 8080\n",
            "config.toml",
        );
        assert!(!toml_res.degraded && !toml_res.spans.is_empty());
        let json_res = compute_plain_text_highlights(
            "{\"name\": \"hortus\", \"ok\": true, \"n\": 7}\n",
            "data.json",
        );
        assert!(!json_res.degraded && !json_res.spans.is_empty());

        for plain in ["notes.txt", "table.csv", "grid.tsv"] {
            let res =
                compute_plain_text_highlights("# Heading\n**bold** [[link]]\nname,value\n", plain);
            assert!(!res.degraded);
            assert!(res.spans.is_empty(), "{plain} must not apply syntax spans");
        }
    }

    #[test]
    fn l21_plain_text_oklch_palette_wcag_on_view_backgrounds() {
        use crate::platform::style::code_syntax_palette_for;
        use gtk4::gdk;
        let light_bg = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
        let dark_bg = gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
        for (is_dark, high_contrast, bg, min_main, min_comment) in [
            (false, false, light_bg, 4.5, 3.5),
            (true, false, dark_bg, 4.5, 3.5),
            (false, true, light_bg, 7.0, 4.5),
            (true, true, dark_bg, 7.0, 4.5),
        ] {
            let p = code_syntax_palette_for(ThemeContext {
                is_dark,
                high_contrast,
                accent: DEFAULT_ACCENT_RGBA,
            });
            for c in [
                p.plain,
                p.keyword,
                p.string,
                p.number,
                p.type_name,
                p.function,
                p.attribute,
            ] {
                assert!(
                    contrast_ratio(&c, &bg) >= min_main,
                    "contrast failed for dark={is_dark} hc={high_contrast}"
                );
            }
            assert!(contrast_ratio(&p.comment, &bg) >= min_comment);
        }
    }

    #[test]
    fn l21_plain_text_buffer_highlighting_theme_refresh_and_undo_purity() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l21_plain_text_buffer_highlighting_theme_refresh_and_undo_purity",
            || {
                let table = create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_enable_undo(true);

                // 1. YAML 应用词法高亮且不污染原生 Undo/Redo 栈
                let initial = "# Header comment\nname: \"hortus\"\n";
                buffer.set_text(initial);
                assert!(!apply_plain_text_highlighting(&buffer, "roadmap.yaml"));

                let syn_comment = table.lookup("syn_comment").expect("syn_comment tag");
                let syn_string = table.lookup("syn_string").expect("syn_string tag");
                assert!(buffer.start_iter().has_tag(&syn_comment));

                let mut end = buffer.end_iter();
                buffer.begin_user_action();
                buffer.insert(&mut end, "retries: 3\n");
                buffer.end_user_action();
                assert!(buffer.can_undo());
                assert!(!apply_plain_text_highlighting(&buffer, "roadmap.yaml"));
                assert!(buffer.can_undo(), "highlighting must not clear undo stack");

                let quote_off = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), false)
                    .find("\"hortus\"")
                    .unwrap() as i32;
                assert!(buffer.iter_at_offset(quote_off + 1).has_tag(&syn_string));

                buffer.undo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                    initial
                );
                buffer.redo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                    format!("{initial}retries: 3\n")
                );

                // 2. 切换浅/深/高对比主题实时刷新 syn_* 标签颜色
                let light_ctx = ThemeContext {
                    is_dark: false,
                    high_contrast: false,
                    accent: DEFAULT_ACCENT_RGBA,
                };
                let dark_ctx = ThemeContext {
                    is_dark: true,
                    high_contrast: false,
                    accent: DEFAULT_ACCENT_RGBA,
                };
                let hc_ctx = ThemeContext {
                    is_dark: true,
                    high_contrast: true,
                    accent: DEFAULT_ACCENT_RGBA,
                };
                apply_plain_text_tag_theme(&table, light_ctx);
                let light_kw = table.lookup("syn_keyword").unwrap().foreground_rgba();
                apply_plain_text_tag_theme(&table, dark_ctx);
                let dark_kw = table.lookup("syn_keyword").unwrap().foreground_rgba();
                apply_plain_text_tag_theme(&table, hc_ctx);
                let hc_kw = table.lookup("syn_keyword").unwrap().foreground_rgba();
                assert_ne!(light_kw, dark_kw);
                assert_ne!(dark_kw, hc_kw);

                // 3. TXT / CSV / TSV 清零全部 syn_* 标签
                assert!(!apply_plain_text_highlighting(&buffer, "notes.txt"));
                let full_text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
                for ch in 0..full_text.chars().count() as i32 {
                    let it = buffer.iter_at_offset(ch);
                    for tag_name in PLAIN_TEXT_SYNTAX_TAG_NAMES {
                        let tag = table.lookup(tag_name).unwrap();
                        assert!(!it.has_tag(&tag), "plain .txt must not carry {tag_name}");
                    }
                }

                // 4. 压缩单行 JSON > 16 KiB 触发降级，清零全部 syn_* 标签
                let minified = format!("{{\"items\":[{}]}}", vec!["{\"k\":1}"; 2500].join(","));
                buffer.set_text(&minified);
                assert!(apply_plain_text_highlighting(&buffer, "minified.json"));
                let sample_it = buffer.iter_at_offset(2);
                for tag_name in PLAIN_TEXT_SYNTAX_TAG_NAMES {
                    let tag = table.lookup(tag_name).unwrap();
                    assert!(!sample_it.has_tag(&tag));
                }
            },
        );
    }
}
