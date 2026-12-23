// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

mod palette;
mod tag_table;

#[cfg(test)]
mod style_tests;

use crate::services::config_service::{FONT_SIZE_MAX, FONT_SIZE_MIN};
use gtk4::gdk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::sync::Once;

pub use crate::platform::source_styles::{
    MaskTagSet, apply_mask_tags_cached, apply_source_styles_diff_timed,
    shift_applied_runs_for_delete, shift_applied_runs_for_insert,
};
#[cfg(feature = "automation")]
pub use crate::platform::source_styles::{apply_source_styles_timed, apply_source_styles_with};
#[cfg(test)]
pub use crate::test_support::{ensure_virtual_screen_for_gtk_tests, run_on_gtk_test_thread};
pub use palette::*;
pub use tag_table::*;

pub(crate) const BASE_CSS: &str = concat!(
    "\n",
    include_str!("css/workspace_editor.css"),
    "\n",
    include_str!("css/settings_diff.css"),
    "\n",
    include_str!("css/agent.css"),
    "\n",
    include_str!("css/format_toolbar.css"),
);

/// 高对比度增量样式表。
///
/// 不使用 GTK 4.20 新增的 `@media (prefers-contrast: more)` 语法，以便兼容 Debian 13 等 GTK 4.18 运行时，
/// 由 `install_css()` 通过 `adw::StyleManager::is_high_contrast()` 与 `connect_high_contrast_notify` 动态加载。
pub(crate) const HIGH_CONTRAST_CSS: &str = concat!("\n", include_str!("css/high_contrast.css"));

static CSS_INSTALL_ONCE: Once = Once::new();

thread_local! {
    static HIGH_CONTRAST_PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
    static HIGH_CONTRAST_WATCH_ATTACHED: Cell<bool> = const { Cell::new(false) };
    static DYNAMIC_FONT_PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
    static CURRENT_BODY_FONT: RefCell<Option<String>> = const { RefCell::new(None) };
    static CURRENT_CODE_MONOSPACE: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn escape_css_font_family(family: &str) -> String {
    let mut out = String::with_capacity(family.len());
    for ch in family.trim().chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

fn format_body_font_stack(family: &str) -> Option<String> {
    let escaped = escape_css_font_family(family);
    if escaped.is_empty() {
        return None;
    }
    let lower = escaped.to_ascii_lowercase();
    match lower.as_str() {
        "sans" | "sans-serif" => Some("sans-serif".to_string()),
        "serif" | "monospace" | "cursive" | "fantasy" | "emoji" | "math" | "fangsong" => {
            Some(lower)
        }
        "system-ui" | "ui-sans-serif" | "ui-serif" | "ui-monospace" => {
            Some(format!("{lower}, sans-serif"))
        }
        _ => Some(format!("\"{escaped}\", sans-serif")),
    }
}

/// 返回当前生效的正文字体家族名（`None` 表示跟随系统默认）。
pub fn current_body_font_family() -> Option<String> {
    CURRENT_BODY_FONT.with(|slot| slot.borrow().clone())
}

/// 返回当前生效的已校验真等宽代码字体家族名（供代码块 / 行内代码 / 伴随纯文本 / 改动对比共享）。
pub fn current_code_monospace_family() -> String {
    CURRENT_CODE_MONOSPACE.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let resolved = crate::platform::monospace::resolve_code_font(None).code_family;
        *slot.borrow_mut() = Some(resolved.clone());
        resolved
    })
}

pub fn format_typography_css(
    font_size_px: f64,
    body_family: Option<&str>,
    code_family: &str,
) -> String {
    let px = font_size_px.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let code_px = (px * 0.94).max(11.0);
    let table_px = (px * 0.93).max(11.0);
    let escaped_code = escape_css_font_family(code_family);
    let mono_stack = if escaped_code.is_empty() || escaped_code.eq_ignore_ascii_case("monospace") {
        "monospace".to_string()
    } else {
        format!("\"{escaped_code}\", monospace")
    };
    let mut css = format!(
        ".hortus-note-view, .hortus-reading-view, .hortus-embedded-reading-view {{ font-size: {px:.1}px; }}\n\
         .hortus-plain-text-view, .hortus-code-view, .hortus-note-view .hortus-code-view {{ font-size: {code_px:.1}px; }}\n\
         .hortus-table-wrap, .hortus-note-view .hortus-table-wrap {{ font-size: {table_px:.1}px; }}\n"
    );
    // 仅在显式配置有效正文字体时输出正文 font-family；系统默认时保持零规则，视觉与 1.3.0 逐像素一致。
    if let Some(body_stack) = body_family.and_then(format_body_font_stack) {
        css.push_str(&format!(
            ".hortus-note-view, .hortus-note-view text, .hortus-reading-view, .hortus-reading-view text, .hortus-embedded-reading-view, .hortus-embedded-reading-view text, .hortus-table-wrap, .hortus-table-cell-text, .hortus-table-cell-text text, .hortus-table-cell-editor, .hortus-table-cell-editor text {{ font-family: {body_stack}; }}\n"
        ));
    }
    // 代码字体规则必须位于正文字体规则之后，且复合选择器优先压过 .hortus-note-view / .hortus-reading-view。
    css.push_str(&format!(
        ".hortus-note-view.hortus-plain-text-view, .hortus-note-view.hortus-plain-text-view text, .hortus-reading-view.hortus-plain-text-view, .hortus-reading-view.hortus-plain-text-view text, .hortus-plain-text-view, .hortus-plain-text-view text, .hortus-code-view, .hortus-code-view text, .hortus-note-view .hortus-code-view, .hortus-note-view .hortus-code-view text, .hortus-code-lang, .hortus-diff-hunk-header, .hortus-diff-add, .hortus-diff-del, .hortus-diff-ctx, .hortus-fallback-code, .hortus-fallback-code text, .hortus-math-inline-fallback, .monospace {{ font-family: {mono_stack}; }}\n"
    ));
    css
}

fn apply_high_contrast_css(high_contrast: bool) {
    HIGH_CONTRAST_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_string(if high_contrast { HIGH_CONTRAST_CSS } else { "" });
        }
    });
}

fn sync_high_contrast_css() {
    if !adw::is_initialized() {
        return;
    }
    let mgr = adw::StyleManager::default();
    apply_high_contrast_css(mgr.is_high_contrast());
    HIGH_CONTRAST_WATCH_ATTACHED.with(|attached| {
        if !attached.replace(true) {
            mgr.connect_high_contrast_notify(|mgr| {
                apply_high_contrast_css(mgr.is_high_contrast());
            });
        }
    });
}

/// 全局幂等安装基础 CSS、高对比度增量 CSS 与可动态更新字号/正文/代码字体栈的 CSS Provider（G-08 修复）。
pub fn install_css() {
    CSS_INSTALL_ONCE.call_once(|| {
        let base_provider = gtk4::CssProvider::new();
        base_provider.load_from_string(BASE_CSS);
        let high_contrast_provider = gtk4::CssProvider::new();
        let font_provider = gtk4::CssProvider::new();
        let initial_body = current_body_font_family();
        let initial_code = current_code_monospace_family();
        font_provider.load_from_string(&format_typography_css(
            15.0,
            initial_body.as_deref(),
            &initial_code,
        ));

        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &base_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk4::style_context_add_provider_for_display(
                &display,
                &high_contrast_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
            gtk4::style_context_add_provider_for_display(
                &display,
                &font_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
            );
        }
        HIGH_CONTRAST_PROVIDER.with(|slot| {
            *slot.borrow_mut() = Some(high_contrast_provider);
        });
        DYNAMIC_FONT_PROVIDER.with(|slot| {
            *slot.borrow_mut() = Some(font_provider);
        });
    });
    sync_high_contrast_css();
}

/// 实时刷新动态字号、正文字体栈与代码真等宽字体栈 `CssProvider`，不重复挂载全局样式表。
pub fn update_editor_typography_css(
    font_size_px: f64,
    body_family: Option<&str>,
    code_family: &str,
) {
    let normalized_body = body_family
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let trimmed_code = code_family.trim();
    let effective_code = if trimmed_code.is_empty() {
        crate::platform::monospace::resolve_code_font(None).code_family
    } else {
        trimmed_code.to_string()
    };
    CURRENT_BODY_FONT.with(|slot| {
        *slot.borrow_mut() = normalized_body.clone();
    });
    CURRENT_CODE_MONOSPACE.with(|slot| {
        *slot.borrow_mut() = Some(effective_code.clone());
    });
    install_css();
    DYNAMIC_FONT_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_string(&format_typography_css(
                font_size_px,
                normalized_body.as_deref(),
                &effective_code,
            ));
        }
    });
}

/// 实时刷新动态字号 `CssProvider`（保持当前正文与代码字体家族不变）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn update_editor_font_size_css(font_size_px: f64) {
    let body = current_body_font_family();
    let code = current_code_monospace_family();
    update_editor_typography_css(font_size_px, body.as_deref(), &code);
}
