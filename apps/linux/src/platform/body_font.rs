// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 系统正文字体家族枚举、桌面默认正文字体探测与安全回退解析模块。
//!
//! 仅作用于笔记正文阅读态与编辑态（含单文件轻量窗、嵌入卡片与表格单元格），
//! 与 `code_font`（代码/纯文本/改动对比）及 `terminal_font`（VTE4 终端）彻底解耦。

use crate::platform::monospace::{
    installed_monospace_families_in, is_excluded_katex_family, is_generic_alias_family,
    read_desktop_monospace_font_name, resolve_code_font_with, with_font_enum_lock,
};
use crate::platform::pangocairo;
use gtk4::gio;
use gtk4::pango;
use gtk4::prelude::{FontExt, FontFamilyExt, FontMapExt, SettingsExt};
use std::collections::HashSet;

const BODY_PROBE_SIZE_PT: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyFontFallbackReason {
    NotInstalled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBodyFont {
    /// 实际应写入 CSS 的正文字体族；`None` 表示跟随系统默认（不向正文写死 `font-family`）。
    pub resolved_family: Option<String>,
    /// 探测到的系统默认正文字体家族名，供设置页「系统默认（<实际家族>）」展示。
    pub display_default_family: Option<String>,
    /// 仅在显式配置了未安装或被排除（如 `KaTeX_*`）字体时返回 `Some(NotInstalled)`。
    pub fallback_reason: Option<BodyFontFallbackReason>,
}

/// 供设置对话框单次后台异步扫描共享的系统字体目录快照（复用同一 `PangoFT2FontMap`）。
#[derive(Clone, Debug)]
pub struct FontCatalogSnapshot {
    pub body_families: Vec<String>,
    pub mono_families: Vec<String>,
    pub default_body_family: Option<String>,
    pub default_mono_family: String,
}

/// 防御性只读探测桌面 `org.gnome.desktop.interface` → `document-font-name`（缺省或为空再回退 `font-name`）；
/// 在缺失 schema 或无桌面环境下安全返回 `None`，绝不 panic。
pub fn read_desktop_body_font_name() -> Option<String> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup("org.gnome.desktop.interface", true)?;
    let has_doc = schema.has_key("document-font-name");
    let has_font = schema.has_key("font-name");
    if !has_doc && !has_font {
        return None;
    }
    let settings = gio::Settings::new("org.gnome.desktop.interface");
    if has_doc {
        let raw = settings.string("document-font-name").to_string();
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if has_font {
        let raw = settings.string("font-name").to_string();
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// 在单次隔离 `PangoFT2FontMap` 上一次性完成正文字体枚举、真等宽字体枚举及系统默认正文/等宽解析。
pub fn probe_font_catalog() -> FontCatalogSnapshot {
    with_font_enum_lock(|| {
        let font_map = pangocairo::new_probe_font_map();
        let body_families = installed_body_families_in(&font_map);
        let mono_families = installed_monospace_families_in(&font_map);
        let desktop_body = read_desktop_body_font_name();
        let default_body_family = resolve_body_font_with_installed(
            &font_map,
            &body_families,
            desktop_body.as_deref(),
            None,
        )
        .display_default_family;
        let desktop_mono = read_desktop_monospace_font_name();
        let default_mono_family =
            resolve_code_font_with(&font_map, desktop_mono.as_deref(), None).resolved_family;
        FontCatalogSnapshot {
            body_families,
            mono_families,
            default_body_family,
            default_mono_family,
        }
    })
}

/// 枚举本机已安装的全部可选正文字体家族名（含比例无衬线、衬线、等宽与 CJK，
/// 严格排除 `KaTeX_*` 与 CSS/Fontconfig 虚拟通用别名，大小写不敏感去重并字典序排序）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn installed_body_families() -> Vec<String> {
    with_font_enum_lock(|| {
        let font_map = pangocairo::new_probe_font_map();
        installed_body_families_in(&font_map)
    })
}

/// 在指定 `FontMap` 中枚举已安装可选正文字体家族（可测试注入）。
pub fn installed_body_families_in(font_map: &pango::FontMap) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for fam in font_map.list_families() {
        let name = fam.name().trim().to_string();
        if name.is_empty() || is_excluded_katex_family(&name) || is_generic_alias_family(&name) {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(name);
        }
    }
    out.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    out
}

/// 使用独立隔离 `PangoFT2FontMap` 与桌面默认字体设置解析正文字体。
pub fn resolve_body_font(configured: Option<&str>) -> ResolvedBodyFont {
    let font_map = pangocairo::new_probe_font_map();
    let desktop = read_desktop_body_font_name();
    resolve_body_font_with(&font_map, desktop.as_deref(), configured)
}

/// 可注入 `FontMap` 与桌面默认字体字符串的正文字体解析器。
pub fn resolve_body_font_with(
    font_map: &pango::FontMap,
    desktop_font_name: Option<&str>,
    configured: Option<&str>,
) -> ResolvedBodyFont {
    let installed = installed_body_families_in(font_map);
    resolve_body_font_with_installed(font_map, &installed, desktop_font_name, configured)
}

fn resolve_body_font_with_installed(
    font_map: &pango::FontMap,
    installed: &[String],
    desktop_font_name: Option<&str>,
    configured: Option<&str>,
) -> ResolvedBodyFont {
    let ctx = font_map.create_context();
    let display_default_family =
        resolve_display_default_body_family(font_map, &ctx, installed, desktop_font_name);

    let Some(raw) = configured.map(str::trim).filter(|s| !s.is_empty()) else {
        return ResolvedBodyFont {
            resolved_family: None,
            display_default_family,
            fallback_reason: None,
        };
    };

    if is_excluded_katex_family(raw) {
        return ResolvedBodyFont {
            resolved_family: None,
            display_default_family,
            fallback_reason: Some(BodyFontFallbackReason::NotInstalled),
        };
    }

    if let Some(generic) = normalize_generic_body_alias(raw) {
        return ResolvedBodyFont {
            resolved_family: Some(generic.to_string()),
            display_default_family,
            fallback_reason: None,
        };
    }

    if let Some(matched) = find_installed_name(installed, raw) {
        return ResolvedBodyFont {
            resolved_family: Some(matched.to_string()),
            display_default_family,
            fallback_reason: None,
        };
    }

    // 兼容末尾附带可选字号的旧式 Pango 字体规格（如 "Noto Serif 12" 或 "serif 11pt"）。
    if let Some(prefix) = strip_trailing_size(raw) {
        if is_excluded_katex_family(prefix) {
            return ResolvedBodyFont {
                resolved_family: None,
                display_default_family,
                fallback_reason: Some(BodyFontFallbackReason::NotInstalled),
            };
        }
        if let Some(generic) = normalize_generic_body_alias(prefix) {
            return ResolvedBodyFont {
                resolved_family: Some(generic.to_string()),
                display_default_family,
                fallback_reason: None,
            };
        }
        if let Some(matched) = find_installed_name(installed, prefix) {
            return ResolvedBodyFont {
                resolved_family: Some(matched.to_string()),
                display_default_family,
                fallback_reason: None,
            };
        }
    }

    // 回退到 Pango FontDescription 剥离样式词与字号（如 "DejaVu Serif Regular 12"）。
    let desc = pango::FontDescription::from_string(raw);
    if let Some(fam) = desc
        .family()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        if is_excluded_katex_family(&fam) {
            return ResolvedBodyFont {
                resolved_family: None,
                display_default_family,
                fallback_reason: Some(BodyFontFallbackReason::NotInstalled),
            };
        }
        if let Some(generic) = normalize_generic_body_alias(&fam) {
            return ResolvedBodyFont {
                resolved_family: Some(generic.to_string()),
                display_default_family,
                fallback_reason: None,
            };
        }
        if let Some(matched) = find_installed_name(installed, &fam) {
            return ResolvedBodyFont {
                resolved_family: Some(matched.to_string()),
                display_default_family,
                fallback_reason: None,
            };
        }
    }

    ResolvedBodyFont {
        resolved_family: None,
        display_default_family,
        fallback_reason: Some(BodyFontFallbackReason::NotInstalled),
    }
}

fn resolve_display_default_body_family(
    font_map: &pango::FontMap,
    ctx: &pango::Context,
    installed: &[String],
    desktop_font_name: Option<&str>,
) -> Option<String> {
    if let Some(raw) = desktop_font_name.map(str::trim).filter(|s| !s.is_empty())
        && let Some(candidate) = extract_desktop_body_family(raw, installed)
    {
        if let Some(matched) = find_installed_name(installed, &candidate) {
            return Some(matched.to_string());
        }
        if !is_excluded_katex_family(&candidate)
            && let Some(actual) = resolve_fontconfig_family(font_map, ctx, &candidate)
        {
            return Some(actual);
        }
    }
    resolve_fontconfig_family(font_map, ctx, "sans-serif")
}

/// 从桌面字体规格串剥离末尾字号与样式词，得到规范家族名。
pub(crate) fn extract_desktop_body_family(raw: &str, installed: &[String]) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(matched) = find_installed_name(installed, trimmed) {
        return Some(matched.to_string());
    }
    if let Some(prefix) = strip_trailing_size(trimmed) {
        if let Some(matched) = find_installed_name(installed, prefix) {
            return Some(matched.to_string());
        }
        if is_generic_alias_family(prefix) {
            return Some(prefix.to_string());
        }
    }
    let desc = pango::FontDescription::from_string(trimmed);
    let fam = desc.family()?.trim().to_string();
    if fam.is_empty() {
        None
    } else if let Some(matched) = find_installed_name(installed, &fam) {
        Some(matched.to_string())
    } else {
        Some(fam)
    }
}

fn resolve_fontconfig_family(
    font_map: &pango::FontMap,
    ctx: &pango::Context,
    query: &str,
) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut desc = pango::FontDescription::new();
    desc.set_family(trimmed);
    desc.set_size(BODY_PROBE_SIZE_PT * pango::SCALE);
    let font = font_map.load_font(ctx, &desc)?;
    let actual = font.describe().family()?.trim().to_string();
    if actual.is_empty() || is_generic_alias_family(&actual) || is_excluded_katex_family(&actual) {
        None
    } else {
        Some(actual)
    }
}

fn find_installed_name<'a>(installed: &'a [String], query: &str) -> Option<&'a str> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(exact) = installed.iter().find(|f| f.as_str() == trimmed) {
        return Some(exact.as_str());
    }
    installed
        .iter()
        .find(|f| f.eq_ignore_ascii_case(trimmed))
        .map(String::as_str)
}

fn strip_trailing_size(raw: &str) -> Option<&str> {
    let (prefix_raw, tail_raw) = raw.rsplit_once(char::is_whitespace)?;
    let t = tail_raw.trim();
    if t.is_empty() {
        return None;
    }
    let numeric = t
        .strip_suffix("pt")
        .or_else(|| t.strip_suffix("PT"))
        .unwrap_or(t);
    let val = numeric.parse::<f64>().ok()?;
    if !val.is_finite() || val <= 0.0 || val > 256.0 {
        return None;
    }
    let prefix = prefix_raw.trim();
    if prefix.is_empty() {
        None
    } else {
        Some(prefix)
    }
}

fn normalize_generic_body_alias(family: &str) -> Option<&'static str> {
    match family.trim().to_ascii_lowercase().as_str() {
        "sans" | "sans-serif" => Some("sans-serif"),
        "serif" => Some("serif"),
        "system-ui" => Some("system-ui"),
        "ui-sans-serif" => Some("ui-sans-serif"),
        "ui-serif" => Some("ui-serif"),
        "monospace" => Some("monospace"),
        "ui-monospace" => Some("ui-monospace"),
        "cursive" => Some("cursive"),
        "fantasy" => Some("fantasy"),
        "emoji" => Some("emoji"),
        "math" => Some("math"),
        "fangsong" => Some("fangsong"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l25_installed_body_families_includes_proportional_and_excludes_katex_and_aliases() {
        let _ = crate::platform::fonts::ensure_katex_fonts_registered_sync();
        let font_map = pangocairo::new_probe_font_map();
        let list = installed_body_families_in(&font_map);
        assert!(
            !list.is_empty(),
            "test environment should expose installed body font families"
        );

        let mut seen_lower = HashSet::new();
        for fam in &list {
            assert!(
                !is_excluded_katex_family(fam),
                "installed_body_families must exclude KaTeX family: {fam}"
            );
            assert!(
                !is_generic_alias_family(fam),
                "installed_body_families must exclude generic alias: {fam}"
            );
            assert!(
                seen_lower.insert(fam.to_ascii_lowercase()),
                "installed_body_families must deduplicate case-insensitively: {fam}"
            );
        }

        // 校验大小写不敏感字典序排序
        for pair in list.windows(2) {
            let ord = pair[0]
                .to_ascii_lowercase()
                .cmp(&pair[1].to_ascii_lowercase())
                .then_with(|| pair[0].cmp(&pair[1]));
            assert!(
                ord.is_le(),
                "installed_body_families must be lexicographically sorted: {:?} > {:?}",
                pair[0],
                pair[1]
            );
        }

        // 正文字体列表应包含比例字体（至少高于纯等宽子集）
        let mono = installed_monospace_families_in(&font_map);
        assert!(
            list.len() > mono.len(),
            "body font families ({}) should include proportional fonts beyond monospace ({})",
            list.len(),
            mono.len()
        );
    }

    #[test]
    fn l25_resolve_body_font_handles_default_installed_generic_katex_and_missing() {
        let _ = crate::platform::fonts::ensure_katex_fonts_registered_sync();
        let font_map = pangocairo::new_probe_font_map();
        let list = installed_body_families_in(&font_map);
        let sample_body = list
            .iter()
            .find(|f| {
                f.eq_ignore_ascii_case("DejaVu Serif")
                    || f.eq_ignore_ascii_case("Noto Serif")
                    || f.eq_ignore_ascii_case("DejaVu Sans")
            })
            .unwrap_or(&list[0])
            .clone();

        // 1. None / 空串 -> 跟随系统默认（resolved_family = None），同时探测到实际默认家族名
        let r_none = resolve_body_font_with(&font_map, Some(&format!("{sample_body} 11")), None);
        assert_eq!(r_none.resolved_family, None);
        assert_eq!(
            r_none.display_default_family.as_deref(),
            Some(sample_body.as_str())
        );
        assert_eq!(r_none.fallback_reason, None);

        let r_blank = resolve_body_font_with(&font_map, None, Some("   "));
        assert_eq!(r_blank.resolved_family, None);
        assert_eq!(r_blank.fallback_reason, None);
        assert!(r_blank.display_default_family.is_some());

        // 2. 精确 / 大小写不敏感 / 附带字号与样式词的已安装字体命中
        let r_exact = resolve_body_font_with(&font_map, None, Some(&sample_body));
        assert_eq!(
            r_exact.resolved_family.as_deref(),
            Some(sample_body.as_str())
        );
        assert_eq!(r_exact.fallback_reason, None);

        let lower = sample_body.to_ascii_lowercase();
        let r_ci = resolve_body_font_with(&font_map, None, Some(&lower));
        assert_eq!(r_ci.resolved_family.as_deref(), Some(sample_body.as_str()));
        assert_eq!(r_ci.fallback_reason, None);

        let sized = format!("{sample_body} 13");
        let r_sized = resolve_body_font_with(&font_map, None, Some(&sized));
        assert_eq!(
            r_sized.resolved_family.as_deref(),
            Some(sample_body.as_str())
        );
        assert_eq!(r_sized.fallback_reason, None);

        let styled = format!("{sample_body} Bold 12");
        let r_styled = resolve_body_font_with(&font_map, None, Some(&styled));
        assert_eq!(
            r_styled.resolved_family.as_deref(),
            Some(sample_body.as_str())
        );
        assert_eq!(r_styled.fallback_reason, None);

        // 3. CSS 通用别名安全接受且无回退告警
        for (input, expected) in [
            ("sans-serif", "sans-serif"),
            ("Sans", "sans-serif"),
            ("serif", "serif"),
            ("system-ui", "system-ui"),
        ] {
            let r_gen = resolve_body_font_with(&font_map, None, Some(input));
            assert_eq!(r_gen.resolved_family.as_deref(), Some(expected));
            assert_eq!(r_gen.fallback_reason, None);
        }

        // 4. KaTeX 内置公式字体与未安装字体均回退系统默认并标记 NotInstalled
        for missing in [
            "KaTeX_Main",
            "KaTeX_Math",
            "__MissingBodyFont__",
            "PingFang SC",
        ] {
            if list.iter().any(|f| f.eq_ignore_ascii_case(missing)) {
                continue;
            }
            let r_miss = resolve_body_font_with(&font_map, None, Some(missing));
            assert_eq!(
                r_miss.resolved_family, None,
                "{missing:?} must fall back to system default"
            );
            assert_eq!(
                r_miss.fallback_reason,
                Some(BodyFontFallbackReason::NotInstalled),
                "{missing:?} must report NotInstalled"
            );
        }

        // 5. 桌面字体探测防御性安全（绝不 panic）与目录一次性快照
        let _ = read_desktop_body_font_name();
        let catalog = probe_font_catalog();
        assert!(!catalog.body_families.is_empty());
        assert!(!catalog.mono_families.is_empty());
        assert!(!catalog.default_mono_family.is_empty());
    }
}
