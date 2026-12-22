// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 统一真等宽字体探测、双层 Pango 实测校验与分层安全回退模块。
//!
//! 供内置终端、设置页等宽字体选择器以及笔记代码块 / 行内代码 / 伴随纯文本 / 改动对比共享，
//! 彻底规避破损 `monospace` Fontconfig 别名、比例无衬线字体与 CJK 失调主字体。

use crate::platform::pangocairo;
use gtk4::gio;
use gtk4::pango;
use gtk4::prelude::{FontExt, FontFamilyExt, FontMapExt, SettingsExt};
use std::collections::HashSet;
use std::sync::Mutex;

static ENUM_LOCK: Mutex<()> = Mutex::new(());

pub const DEFAULT_TERMINAL_SIZE_PT: f64 = 11.0;
pub const EXPLICIT_SIZE_MIN_PT: f64 = 6.0;
pub const EXPLICIT_SIZE_MAX_PT: f64 = 72.0;
pub const DESKTOP_SIZE_MIN_PT: f64 = 8.0;
pub const DESKTOP_SIZE_MAX_PT: f64 = 32.0;

const PROBE_SIZE_PT: i32 = 12;
const PROBE_CHARS: [&str; 10] = ["i", "l", "1", "I", ".", "a", "m", "M", "W", "0"];
/// Pango 实测窄/宽 ASCII 字符最大允许逻辑宽差（`<= 0.5 px`）。
pub const MAX_MONO_WIDTH_DIFF_PANGO: i32 = pango::SCALE / 2;
/// 自动默认筛选的西文等宽字体健康单元格宽高比下限（`cell_w / cell_h`）。
pub const MIN_HEALTHY_CELL_RATIO: f64 = 0.38;

/// 自动兜底的确定性清晰终端 / 编程等宽字体优选表。
pub const PREFERRED_MONOSPACE_FAMILIES: &[&str] = &[
    "JetBrains Mono",
    "JetBrainsMono Nerd Font Mono",
    "JetBrainsMono Nerd Font",
    "Adwaita Mono",
    "Maple Mono NF CN",
    "Maple Mono",
    "Cascadia Mono",
    "Cascadia Code",
    "CaskaydiaMono Nerd Font Mono",
    "Fira Code",
    "FiraCode Nerd Font Mono",
    "IBM Plex Mono",
    "Hack",
    "MesloLGS NF",
    "Source Code Pro",
    "Roboto Mono",
    "Ubuntu Sans Mono",
    "Ubuntu Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "DejaVu Sans Mono",
    "Iosevka",
    "Inconsolata",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonospaceFallbackReason {
    NotInstalled,
    NotMonospace,
}

#[derive(Clone, Debug)]
pub struct ResolvedMonospaceFont {
    pub desc: pango::FontDescription,
    pub resolved_family: String,
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub size_pt: f64,
    pub fallback_reason: Option<MonospaceFallbackReason>,
    pub code_family: String,
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    pub is_monospace: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct FamilyProbeMetrics {
    #[cfg(test)]
    pub width_diff_pango: i32,
    #[cfg(test)]
    pub cell_width_pango: i32,
    #[cfg(test)]
    pub cell_height_pango: i32,
    pub aspect_ratio: f64,
    pub is_true_monospace: bool,
    pub is_cjk_primary: bool,
}

impl FamilyProbeMetrics {
    pub fn is_healthy_auto_default(self) -> bool {
        self.is_true_monospace
            && !self.is_cjk_primary
            && self.aspect_ratio >= MIN_HEALTHY_CELL_RATIO
    }
}

#[derive(Clone, Debug)]
struct InstalledFamily {
    name: String,
    pango_is_monospace: bool,
    pango_is_variable: bool,
}

impl InstalledFamily {
    fn passes_pango_mono_precheck(&self) -> bool {
        self.pango_is_monospace
            || self.pango_is_variable
            || is_preferred_monospace_family(&self.name)
    }
}

fn is_preferred_monospace_family(family: &str) -> bool {
    PREFERRED_MONOSPACE_FAMILIES
        .iter()
        .any(|pref| pref.eq_ignore_ascii_case(family.trim()))
}

#[derive(Clone, Debug)]
struct ParsedFontSpec {
    family: Option<String>,
    matched_installed: Option<usize>,
    is_generic_mono: bool,
    is_generic_non_mono: bool,
    size_pt: Option<f64>,
    weight: pango::Weight,
    style: pango::Style,
    stretch: pango::Stretch,
}

impl Default for ParsedFontSpec {
    fn default() -> Self {
        Self {
            family: None,
            matched_installed: None,
            is_generic_mono: false,
            is_generic_non_mono: false,
            size_pt: None,
            weight: pango::Weight::Normal,
            style: pango::Style::Normal,
            stretch: pango::Stretch::Normal,
        }
    }
}

/// 严格排除内置 KaTeX 数学字体族，永不作为终端或代码字体。
pub fn is_excluded_katex_family(family: &str) -> bool {
    let lower = family.trim().to_ascii_lowercase();
    lower.starts_with("katex_") || lower.starts_with("katex ") || lower == "katex"
}

/// 识别 CJK 主字体族（仅用于自动默认选择避坑；用户显式选择的已安装真等宽字体不受限）。
pub fn is_cjk_primary_family(family: &str) -> bool {
    family.trim().to_ascii_lowercase().contains("cjk")
}

/// 识别 CSS / Fontconfig 虚拟通用家族别名，避免其混入已安装真实家族列表。
pub fn is_generic_alias_family(family: &str) -> bool {
    matches!(
        family.trim().to_ascii_lowercase().as_str(),
        "monospace"
            | "sans"
            | "sans-serif"
            | "serif"
            | "system-ui"
            | "ui-monospace"
            | "ui-sans-serif"
            | "ui-serif"
            | "cursive"
            | "fantasy"
            | "emoji"
            | "math"
            | "fangsong"
    )
}

pub fn is_generic_monospace_alias(family: &str) -> bool {
    matches!(
        family.trim().to_ascii_lowercase().as_str(),
        "monospace" | "ui-monospace"
    )
}

/// 防御性探测桌面 `org.gnome.desktop.interface` → `monospace-font-name`；
/// 在缺失 schema 或无桌面配置环境下安全返回 `None`，绝不 panic。
pub fn read_desktop_monospace_font_name() -> Option<String> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup("org.gnome.desktop.interface", true)?;
    if !schema.has_key("monospace-font-name") {
        return None;
    }
    let settings = gio::Settings::new("org.gnome.desktop.interface");
    let raw = settings.string("monospace-font-name").to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 若系统存在 `org.gnome.desktop.interface` schema 与 `monospace-font-name` 键，
/// 返回 `gio::Settings` 实例供调用方弱引用监听热变化；否则返回 `None`。
pub fn open_desktop_interface_settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup("org.gnome.desktop.interface", true)?;
    if !schema.has_key("monospace-font-name") {
        return None;
    }
    Some(gio::Settings::new("org.gnome.desktop.interface"))
}

pub(crate) fn with_font_enum_lock<R>(f: impl FnOnce() -> R) -> R {
    let _guard = ENUM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// 使用独立隔离 `PangoFT2FontMap`（不触碰 Cairo 全局字体状态）与桌面设置解析最终终端真等宽字体。
pub fn resolve_terminal_font(configured: Option<&str>) -> ResolvedMonospaceFont {
    let font_map = pangocairo::new_probe_font_map();
    let desktop = read_desktop_monospace_font_name();
    resolve_terminal_font_with(&font_map, desktop.as_deref(), configured)
}

/// 使用独立隔离 `PangoFT2FontMap` 与双层真等宽校验解析代码/纯文本/改动对比专用等宽字体（与 `terminal_font` 彻底独立）。
pub fn resolve_code_font(configured: Option<&str>) -> ResolvedMonospaceFont {
    let font_map = pangocairo::new_probe_font_map();
    let desktop = read_desktop_monospace_font_name();
    resolve_code_font_with(&font_map, desktop.as_deref(), configured)
}

/// 可注入 `FontMap` 与桌面 `monospace-font-name` 字符串的代码等宽字体解析器。
pub fn resolve_code_font_with(
    font_map: &pango::FontMap,
    desktop_font_name: Option<&str>,
    configured: Option<&str>,
) -> ResolvedMonospaceFont {
    resolve_terminal_font_with(font_map, desktop_font_name, configured)
}

/// 枚举本机已安装的全部真等宽字体家族名（去重、排除 `KaTeX_*` 与虚拟别名、
/// 经双层真等宽校验、按大小写不敏感字典序排序），供设置页后台线程安全调用。
#[cfg_attr(not(test), allow(dead_code))]
pub fn installed_monospace_families() -> Vec<String> {
    with_font_enum_lock(|| {
        let font_map = pangocairo::new_probe_font_map();
        installed_monospace_families_in(&font_map)
    })
}

/// 在指定 `FontMap` 中枚举已安装真等宽字体家族（可测试注入）。
///
/// 双层判定：先以 `PangoFontFamily::is_monospace() || PangoFontFamily::is_variable()` 过滤静态比例族
/// （兼容新式可变等宽字体如 `Noto Sans Mono` VF 在 Fontconfig 中缺失 `spacing=100` 的场景），
/// 再经 Pango `Layout` 实测 10 个窄/宽 ASCII 字符，要求零缺字、零字体替换且最大逻辑宽差 `<= 0.5 px`。
pub fn installed_monospace_families_in(font_map: &pango::FontMap) -> Vec<String> {
    let installed = collect_installed_families(font_map);
    let ctx = font_map.create_context();
    let mut out = Vec::new();
    for fam in &installed {
        if is_excluded_katex_family(&fam.name) || !fam.passes_pango_mono_precheck() {
            continue;
        }
        let metrics = probe_family_metrics(font_map, &ctx, &fam.name);
        if metrics.is_true_monospace {
            out.push(fam.name.clone());
        }
    }
    out.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    out
}

/// 在指定 `FontMap` 中对单个字体家族名执行双层真等宽校验与单元格比例实测。
#[cfg(test)]
pub fn verify_family_monospace_in(
    font_map: &pango::FontMap,
    family_name: &str,
) -> FamilyProbeMetrics {
    let trimmed = family_name.trim();
    if trimmed.is_empty() || is_excluded_katex_family(trimmed) {
        return FamilyProbeMetrics {
            #[cfg(test)]
            width_diff_pango: i32::MAX,
            #[cfg(test)]
            cell_width_pango: 0,
            #[cfg(test)]
            cell_height_pango: 0,
            aspect_ratio: 0.0,
            is_true_monospace: false,
            is_cjk_primary: is_cjk_primary_family(trimmed),
        };
    }
    let installed = collect_installed_families(font_map);
    let ctx = font_map.create_context();
    if let Some(idx) = find_installed_family(&installed, trimmed) {
        let fam = &installed[idx];
        if !fam.passes_pango_mono_precheck() {
            return FamilyProbeMetrics {
                #[cfg(test)]
                width_diff_pango: i32::MAX,
                #[cfg(test)]
                cell_width_pango: 0,
                #[cfg(test)]
                cell_height_pango: 0,
                aspect_ratio: 0.0,
                is_true_monospace: false,
                is_cjk_primary: is_cjk_primary_family(&fam.name),
            };
        }
        return probe_family_metrics(font_map, &ctx, &fam.name);
    }
    // 针对传入通用别名（如 "sans-serif"）也直接做实测并返回失败。
    probe_family_metrics(font_map, &ctx, trimmed)
}

/// 可注入 `FontMap` 与桌面 `monospace-font-name` 字符串的完整分层真等宽字体解析器。
pub fn resolve_terminal_font_with(
    font_map: &pango::FontMap,
    desktop_font_name: Option<&str>,
    configured: Option<&str>,
) -> ResolvedMonospaceFont {
    let installed = collect_installed_families(font_map);
    let ctx = font_map.create_context();

    // 先解析第 2 层桌面配置，提取默认字号与候选桌面家族。
    let desktop_parsed = desktop_font_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            parse_font_spec(
                s,
                &installed,
                (DESKTOP_SIZE_MIN_PT, DESKTOP_SIZE_MAX_PT),
                true,
            )
        });
    let default_size_pt = desktop_parsed
        .as_ref()
        .and_then(|p| p.size_pt)
        .unwrap_or(DEFAULT_TERMINAL_SIZE_PT);

    // 第 1 层：用户 `config.toml` 显式配置 `terminal_font`
    let mut fallback_reason: Option<MonospaceFallbackReason> = None;
    let mut explicit_size_pt: Option<f64> = None;
    let mut generic_style = (
        pango::Weight::Normal,
        pango::Style::Normal,
        pango::Stretch::Normal,
    );

    if let Some(raw_cfg) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = parse_font_spec(
            raw_cfg,
            &installed,
            (EXPLICIT_SIZE_MIN_PT, EXPLICIT_SIZE_MAX_PT),
            false,
        );
        explicit_size_pt = parsed.size_pt;

        if parsed.is_generic_mono {
            // 通用别名 "monospace" / "Monospace 13"：走第 2–4 层系统默认家族解析，保留显式字号与字重。
            generic_style = (parsed.weight, parsed.style, parsed.stretch);
        } else if parsed.is_generic_non_mono {
            fallback_reason = Some(MonospaceFallbackReason::NotMonospace);
        } else if let Some(idx) = parsed.matched_installed {
            let fam = &installed[idx];
            if is_excluded_katex_family(&fam.name) || !fam.passes_pango_mono_precheck() {
                fallback_reason = Some(MonospaceFallbackReason::NotMonospace);
            } else {
                let metrics = probe_family_metrics(font_map, &ctx, &fam.name);
                if metrics.is_true_monospace {
                    let size_pt = explicit_size_pt.unwrap_or(default_size_pt);
                    let desc = build_font_description(
                        &fam.name,
                        size_pt,
                        parsed.weight,
                        parsed.style,
                        parsed.stretch,
                    );
                    return ResolvedMonospaceFont {
                        desc,
                        resolved_family: fam.name.clone(),
                        size_pt,
                        fallback_reason: None,
                        code_family: fam.name.clone(),
                        is_monospace: true,
                    };
                }
                fallback_reason = Some(MonospaceFallbackReason::NotMonospace);
            }
        } else {
            // 未命中任何已安装家族：检查是否为被排除的 KaTeX 家族，否则归为 NotInstalled。
            if parsed
                .family
                .as_deref()
                .is_some_and(is_excluded_katex_family)
            {
                fallback_reason = Some(MonospaceFallbackReason::NotMonospace);
            } else {
                fallback_reason = Some(MonospaceFallbackReason::NotInstalled);
            }
        }
    }

    let final_size_pt = explicit_size_pt.unwrap_or(default_size_pt);
    let (weight, style, stretch) = if fallback_reason.is_none() {
        generic_style
    } else {
        (
            pango::Weight::Normal,
            pango::Style::Normal,
            pango::Stretch::Normal,
        )
    };

    // 第 2 层：桌面系统等宽字体设置（仅当通过真等宽 + 非 CJK 失调校验时采用）
    if let Some(ref desk) = desktop_parsed
        && !desk.is_generic_mono
        && !desk.is_generic_non_mono
        && let Some(idx) = desk.matched_installed
    {
        let fam = &installed[idx];
        if !is_excluded_katex_family(&fam.name) && fam.passes_pango_mono_precheck() {
            let metrics = probe_family_metrics(font_map, &ctx, &fam.name);
            if metrics.is_healthy_auto_default() {
                let desc = build_font_description(&fam.name, final_size_pt, weight, style, stretch);
                return ResolvedMonospaceFont {
                    desc,
                    resolved_family: fam.name.clone(),
                    size_pt: final_size_pt,
                    fallback_reason,
                    code_family: fam.name.clone(),
                    is_monospace: true,
                };
            }
        }
    }

    // 第 3 层：系统 Fontconfig `monospace` 别名（强校验且非 CJK 失调后采用真实家族名）
    if let Some(fc_family) = resolve_fontconfig_monospace_alias(font_map, &ctx, &installed) {
        let desc = build_font_description(&fc_family, final_size_pt, weight, style, stretch);
        return ResolvedMonospaceFont {
            desc,
            resolved_family: fc_family.clone(),
            size_pt: final_size_pt,
            fallback_reason,
            code_family: fc_family,
            is_monospace: true,
        };
    }

    // 第 4 层：已安装真等宽字体确定性优选兜底
    if let Some(chosen) = pick_deterministic_fallback(font_map, &ctx, &installed) {
        let desc = build_font_description(&chosen, final_size_pt, weight, style, stretch);
        return ResolvedMonospaceFont {
            desc,
            resolved_family: chosen.clone(),
            size_pt: final_size_pt,
            fallback_reason,
            code_family: chosen,
            is_monospace: true,
        };
    }

    // 极端无字体沙箱保底
    let desc = build_font_description("monospace", final_size_pt, weight, style, stretch);
    ResolvedMonospaceFont {
        desc,
        resolved_family: "monospace".to_string(),
        size_pt: final_size_pt,
        fallback_reason,
        code_family: "monospace".to_string(),
        is_monospace: false,
    }
}

fn collect_installed_families(font_map: &pango::FontMap) -> Vec<InstalledFamily> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for fam in font_map.list_families() {
        let name = fam.name().trim().to_string();
        if name.is_empty() || is_generic_alias_family(&name) {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(InstalledFamily {
                name,
                pango_is_monospace: fam.is_monospace(),
                pango_is_variable: fam.is_variable(),
            });
        }
    }
    out
}

fn find_installed_family(installed: &[InstalledFamily], query: &str) -> Option<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(idx) = installed.iter().position(|f| f.name == trimmed) {
        return Some(idx);
    }
    installed
        .iter()
        .position(|f| f.name.eq_ignore_ascii_case(trimmed))
}

fn parse_font_spec(
    raw: &str,
    installed: &[InstalledFamily],
    size_range: (f64, f64),
    clamp_size: bool,
) -> ParsedFontSpec {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParsedFontSpec::default();
    }

    // 0. 直接命中通用别名
    if is_generic_monospace_alias(trimmed) {
        return ParsedFontSpec {
            family: Some(trimmed.to_string()),
            is_generic_mono: true,
            ..ParsedFontSpec::default()
        };
    }
    if is_generic_alias_family(trimmed) {
        return ParsedFontSpec {
            family: Some(trimmed.to_string()),
            is_generic_non_mono: true,
            ..ParsedFontSpec::default()
        };
    }

    // 1. 整串精确 / 大小写不敏感匹配已安装家族（保护含 "Normal"/"Regular" 等样式词的家族名）
    if let Some(idx) = find_installed_family(installed, trimmed) {
        return ParsedFontSpec {
            family: Some(installed[idx].name.clone()),
            matched_installed: Some(idx),
            ..ParsedFontSpec::default()
        };
    }

    // 2. 尝试剥离末尾合法正数值字号后再匹配已安装家族或通用别名
    let mut stripped_size: Option<f64> = None;
    if let Some((prefix_raw, tail_raw)) = trimmed.rsplit_once(char::is_whitespace)
        && let Some(sz) = parse_trailing_size(tail_raw, size_range, clamp_size)
    {
        let prefix = prefix_raw.trim();
        stripped_size = Some(sz);
        if prefix.is_empty() {
            return ParsedFontSpec {
                is_generic_mono: true,
                size_pt: Some(sz),
                ..ParsedFontSpec::default()
            };
        }
        if is_generic_monospace_alias(prefix) {
            return ParsedFontSpec {
                family: Some(prefix.to_string()),
                is_generic_mono: true,
                size_pt: Some(sz),
                ..ParsedFontSpec::default()
            };
        }
        if is_generic_alias_family(prefix) {
            return ParsedFontSpec {
                family: Some(prefix.to_string()),
                is_generic_non_mono: true,
                size_pt: Some(sz),
                ..ParsedFontSpec::default()
            };
        }
        if let Some(idx) = find_installed_family(installed, prefix) {
            return ParsedFontSpec {
                family: Some(installed[idx].name.clone()),
                matched_installed: Some(idx),
                size_pt: Some(sz),
                ..ParsedFontSpec::default()
            };
        }
    }

    // 3. 回退到 Pango FontDescription 解析（支持带字重/样式描述的规格，如 "DejaVu Sans Mono Bold 12"）
    let desc = pango::FontDescription::from_string(trimmed);
    let pango_size = if desc.size() > 0 && !desc.is_size_absolute() {
        let raw_pt = f64::from(desc.size()) / f64::from(pango::SCALE);
        normalize_size(raw_pt, size_range, clamp_size)
    } else {
        None
    };
    let size_pt = stripped_size.or(pango_size);
    let fam_opt = desc
        .family()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut out = ParsedFontSpec {
        family: fam_opt.clone(),
        size_pt,
        weight: desc.weight(),
        style: desc.style(),
        stretch: desc.stretch(),
        ..ParsedFontSpec::default()
    };
    if let Some(ref fam) = fam_opt {
        if is_generic_monospace_alias(fam) {
            out.is_generic_mono = true;
        } else if is_generic_alias_family(fam) {
            out.is_generic_non_mono = true;
        } else if let Some(idx) = find_installed_family(installed, fam) {
            out.matched_installed = Some(idx);
            out.family = Some(installed[idx].name.clone());
        }
    }
    out
}

fn parse_trailing_size(token: &str, range: (f64, f64), clamp: bool) -> Option<f64> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    let numeric = t
        .strip_suffix("pt")
        .or_else(|| t.strip_suffix("PT"))
        .unwrap_or(t);
    let val = numeric.parse::<f64>().ok()?;
    normalize_size(val, range, clamp)
}

fn normalize_size(val: f64, range: (f64, f64), clamp: bool) -> Option<f64> {
    if !val.is_finite() || val <= 0.0 {
        return None;
    }
    if clamp {
        Some(val.clamp(range.0, range.1))
    } else if (range.0..=range.1).contains(&val) {
        Some(val)
    } else {
        None
    }
}

fn layout_uses_expected_family(layout: &pango::Layout, expected_family: &str) -> bool {
    if layout.unknown_glyphs_count() > 0 {
        return false;
    }
    let mut iter = layout.iter();
    let Some(run) = iter.run_readonly() else {
        return false;
    };
    let actual = run
        .item()
        .analysis()
        .font()
        .describe()
        .family()
        .map(|s| s.to_string())
        .unwrap_or_default();
    !actual.is_empty()
        && !is_excluded_katex_family(&actual)
        && actual.eq_ignore_ascii_case(expected_family)
}

fn probe_family_metrics(
    font_map: &pango::FontMap,
    ctx: &pango::Context,
    family_name: &str,
) -> FamilyProbeMetrics {
    let is_cjk_primary = is_cjk_primary_family(family_name);
    let rejected = || FamilyProbeMetrics {
        #[cfg(test)]
        width_diff_pango: i32::MAX,
        #[cfg(test)]
        cell_width_pango: 0,
        #[cfg(test)]
        cell_height_pango: 0,
        aspect_ratio: 0.0,
        is_true_monospace: false,
        is_cjk_primary,
    };
    if family_name.trim().is_empty() || is_excluded_katex_family(family_name) {
        return rejected();
    }

    let mut desc = pango::FontDescription::new();
    desc.set_family(family_name);
    desc.set_size(PROBE_SIZE_PT * pango::SCALE);

    let Some(font) = font_map.load_font(ctx, &desc) else {
        return rejected();
    };

    let loaded_family = font
        .describe()
        .family()
        .map(|s| s.to_string())
        .unwrap_or_default();
    if loaded_family.is_empty()
        || is_excluded_katex_family(&loaded_family)
        || (!is_generic_alias_family(family_name)
            && !loaded_family.eq_ignore_ascii_case(family_name))
    {
        return rejected();
    }

    let layout = pango::Layout::new(ctx);
    layout.set_font_description(Some(&desc));

    // 快速拒绝：先测窄字符 'i' 与宽字符 'W'，避免扫描比例/非拉丁字体时做冗余布局
    layout.set_text("i");
    if !is_generic_alias_family(family_name)
        && !layout_uses_expected_family(&layout, &loaded_family)
    {
        return rejected();
    }
    let (_, logical_i) = layout.extents();
    let wi = logical_i.width();
    layout.set_text("W");
    if !is_generic_alias_family(family_name)
        && !layout_uses_expected_family(&layout, &loaded_family)
    {
        return rejected();
    }
    let (_, logical_w) = layout.extents();
    let ww = logical_w.width();
    if wi <= 0 || ww <= 0 || (ww - wi).abs() > MAX_MONO_WIDTH_DIFF_PANGO {
        return FamilyProbeMetrics {
            #[cfg(test)]
            width_diff_pango: (ww - wi).abs(),
            #[cfg(test)]
            cell_width_pango: ww,
            #[cfg(test)]
            cell_height_pango: logical_w.height(),
            aspect_ratio: 0.0,
            is_true_monospace: false,
            is_cjk_primary,
        };
    }

    let mut min_w = i32::MAX;
    let mut max_w = 0i32;
    let mut zero_w = 0i32;
    let mut zero_h = 0i32;

    for ch in PROBE_CHARS {
        layout.set_text(ch);
        if !is_generic_alias_family(family_name)
            && !layout_uses_expected_family(&layout, &loaded_family)
        {
            return rejected();
        }
        let (_, logical) = layout.extents();
        let w = logical.width();
        min_w = min_w.min(w);
        max_w = max_w.max(w);
        if ch == "0" {
            zero_w = w;
            zero_h = logical.height();
        }
    }

    let font_metrics = font.metrics(None);
    let line_h = zero_h.max(font_metrics.ascent() + font_metrics.descent());
    let width_diff_pango = if min_w == i32::MAX {
        i32::MAX
    } else {
        max_w.saturating_sub(min_w)
    };
    let aspect_ratio = if line_h > 0 {
        f64::from(zero_w) / f64::from(line_h)
    } else {
        0.0
    };
    // 严格要求：非通用比例别名、全部 10 个 ASCII 字符均由目标家族直接成型（零替换、零缺字）
    // 且最大逻辑宽差 <= 0.5 px；同时兼容缺失 Fontconfig spacing=100 的新式可变等宽字体（如 Noto Sans Mono VF）。
    let is_true_monospace = !is_generic_alias_family(family_name)
        && min_w > 0
        && zero_w > 0
        && line_h > 0
        && width_diff_pango <= MAX_MONO_WIDTH_DIFF_PANGO;

    FamilyProbeMetrics {
        #[cfg(test)]
        width_diff_pango,
        #[cfg(test)]
        cell_width_pango: zero_w,
        #[cfg(test)]
        cell_height_pango: line_h,
        aspect_ratio,
        is_true_monospace,
        is_cjk_primary,
    }
}

fn resolve_fontconfig_monospace_alias(
    font_map: &pango::FontMap,
    ctx: &pango::Context,
    installed: &[InstalledFamily],
) -> Option<String> {
    let mut desc = pango::FontDescription::new();
    desc.set_family("monospace");
    desc.set_size(PROBE_SIZE_PT * pango::SCALE);
    let font = font_map.load_font(ctx, &desc)?;
    let actual_raw = font.describe().family()?.trim().to_string();
    if actual_raw.is_empty()
        || is_generic_alias_family(&actual_raw)
        || is_excluded_katex_family(&actual_raw)
    {
        return None;
    }
    let idx = find_installed_family(installed, &actual_raw)?;
    let fam = &installed[idx];
    if !fam.passes_pango_mono_precheck() {
        return None;
    }
    let metrics = probe_family_metrics(font_map, ctx, &fam.name);
    if metrics.is_healthy_auto_default() {
        Some(fam.name.clone())
    } else {
        None
    }
}

fn pick_deterministic_fallback(
    font_map: &pango::FontMap,
    ctx: &pango::Context,
    installed: &[InstalledFamily],
) -> Option<String> {
    // 1. 先按精选清晰终端 / 编程等宽字体表逐项快速探测（兼容可变等宽字体，如 Noto Sans Mono VF）
    for &preferred in PREFERRED_MONOSPACE_FAMILIES {
        if let Some(idx) = find_installed_family(installed, preferred) {
            let fam = &installed[idx];
            if !is_excluded_katex_family(&fam.name) && fam.passes_pango_mono_precheck() {
                let metrics = probe_family_metrics(font_map, ctx, &fam.name);
                if metrics.is_healthy_auto_default() {
                    return Some(fam.name.clone());
                }
            }
        }
    }

    // 2. 其次在所有已安装家族中优先检查 Pango 标记等宽者，再检查可变字体候选（兜底未标记 spacing 的可变等宽）
    let mut candidates: Vec<&InstalledFamily> = installed
        .iter()
        .filter(|f| !is_excluded_katex_family(&f.name) && f.passes_pango_mono_precheck())
        .collect();
    candidates.sort_by(|a, b| {
        b.pango_is_monospace
            .cmp(&a.pango_is_monospace)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut fallback_any_mono: Option<String> = None;
    for fam in candidates {
        let metrics = probe_family_metrics(font_map, ctx, &fam.name);
        if metrics.is_healthy_auto_default() {
            return Some(fam.name.clone());
        }
        if metrics.is_true_monospace && fallback_any_mono.is_none() {
            fallback_any_mono = Some(fam.name.clone());
        }
    }
    fallback_any_mono
}

fn build_font_description(
    family: &str,
    size_pt: f64,
    weight: pango::Weight,
    style: pango::Style,
    stretch: pango::Stretch,
) -> pango::FontDescription {
    let mut desc = pango::FontDescription::new();
    desc.set_family(family);
    desc.set_size((size_pt * f64::from(pango::SCALE)).round() as i32);
    if weight != pango::Weight::Normal {
        desc.set_weight(weight);
    }
    if style != pango::Style::Normal {
        desc.set_style(style);
    }
    if stretch != pango::Stretch::Normal {
        desc.set_stretch(stretch);
    }
    desc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l23_01_true_monospace_verification_rejects_proportional_and_katex() {
        let _ = crate::platform::fonts::ensure_katex_fonts_registered_sync();
        let font_map = pangocairo::new_probe_font_map();

        let mono_list = installed_monospace_families_in(&font_map);
        assert!(
            !mono_list.is_empty(),
            "test environment should have at least one true monospace family"
        );
        for fam in &mono_list {
            assert!(
                !is_excluded_katex_family(fam),
                "installed_monospace_families must exclude KaTeX family: {fam}"
            );
            assert!(
                !is_generic_alias_family(fam),
                "installed_monospace_families must exclude generic alias: {fam}"
            );
        }

        // 已安装真等宽字体（如 DejaVu Sans Mono 或列表中首个）必须通过校验且宽差 <= 0.5 px
        let target_mono = mono_list
            .iter()
            .find(|f| f.eq_ignore_ascii_case("DejaVu Sans Mono"))
            .unwrap_or(&mono_list[0]);
        let mono_metrics = verify_family_monospace_in(&font_map, target_mono);
        assert!(
            mono_metrics.is_true_monospace,
            "{target_mono} should pass true monospace verification: {mono_metrics:?}"
        );
        assert!(mono_metrics.cell_width_pango > 0 && mono_metrics.cell_height_pango > 0);
        assert!(
            mono_metrics.width_diff_pango <= MAX_MONO_WIDTH_DIFF_PANGO,
            "{target_mono} width_diff_pango={} exceeded 0.5px",
            mono_metrics.width_diff_pango
        );

        // 若存在可变等宽字体（如 Noto Sans Mono），同样必须通过双层校验且纳入枚举
        let installed_all = collect_installed_families(&font_map);
        if find_installed_family(&installed_all, "Noto Sans Mono").is_some() {
            let vf_metrics = verify_family_monospace_in(&font_map, "Noto Sans Mono");
            assert!(
                vf_metrics.is_true_monospace,
                "variable monospace Noto Sans Mono must pass verification: {vf_metrics:?}"
            );
            assert!(
                mono_list
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case("Noto Sans Mono")),
                "installed_monospace_families must include variable monospace Noto Sans Mono"
            );
        }

        // 比例字体（含可变比例字体）、Emoji 与 KaTeX_Typewriter 均必须被拒绝
        for bad in [
            "Noto Sans CJK SC",
            "Noto Sans",
            "Noto Color Emoji",
            "DejaVu Sans",
            "sans-serif",
            "KaTeX_Typewriter",
        ] {
            let m = verify_family_monospace_in(&font_map, bad);
            assert!(
                !m.is_true_monospace,
                "proportional/excluded family {bad:?} must be rejected: {m:?}"
            );
        }
    }

    #[test]
    fn l23_02_broken_monospace_alias_recovers_to_healthy_western_monospace() {
        let tmp = tempfile::tempdir().unwrap();
        let installed_default = pangocairo::new_probe_font_map();
        let all_names: Vec<String> = installed_default
            .list_families()
            .into_iter()
            .map(|f| f.name().to_string())
            .collect();

        // 构造指向比例无衬线或 CJK 失调字体的破损 Fontconfig 规则（包含当前系统真实字体路径）
        let poison_targets: Vec<&str> =
            ["Noto Sans CJK SC", "Noto Sans Mono CJK SC", "DejaVu Sans"]
                .into_iter()
                .filter(|name| all_names.iter().any(|n| n.eq_ignore_ascii_case(name)))
                .collect();
        assert!(
            !poison_targets.is_empty(),
            "expected at least one CJK or proportional sans font in system to poison monospace alias"
        );

        let base_conf = std::env::var("FONTCONFIG_FILE")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(|| "/etc/fonts/fonts.conf".to_string());
        for poison in poison_targets {
            let conf_path = tmp
                .path()
                .join(format!("poison-{}.conf", poison.replace(' ', "_")));
            let conf_xml = format!(
                r#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <include ignore_missing="yes">{base_conf}</include>
  <match target="pattern">
    <test qual="any" name="family"><string>monospace</string></test>
    <edit name="family" mode="prepend" binding="strong"><string>{poison}</string></edit>
  </match>
</fontconfig>
"#
            );
            std::fs::write(&conf_path, conf_xml).unwrap();
            let poisoned_map = pangocairo::new_font_map_with_fc_config_file(&conf_path)
                .expect("load isolated Fontconfig");

            // 确认破损 Fontconfig 确实将裸 "monospace" 指向了被投毒的字体
            let ctx = poisoned_map.create_context();
            let mut bare = pango::FontDescription::new();
            bare.set_family("monospace");
            bare.set_size(12 * pango::SCALE);
            let bare_actual = poisoned_map
                .load_font(&ctx, &bare)
                .and_then(|f| f.describe().family().map(|s| s.to_string()))
                .unwrap_or_default();
            assert!(
                bare_actual.eq_ignore_ascii_case(poison) || is_cjk_primary_family(&bare_actual),
                "isolated Fontconfig should route bare monospace to {poison:?}, got {bare_actual:?}"
            );

            // 验证 resolve_terminal_font_with 自动纠偏至健康非 CJK 真等宽西文字体
            let resolved = resolve_terminal_font_with(&poisoned_map, None, None);
            assert!(
                resolved.is_monospace,
                "resolved font must be true monospace"
            );
            assert_eq!(resolved.fallback_reason, None);
            assert!(
                !resolved.resolved_family.eq_ignore_ascii_case("monospace"),
                "resolved family must be a real family name, not bare monospace"
            );
            assert!(
                !resolved
                    .resolved_family
                    .eq_ignore_ascii_case("Noto Sans CJK SC")
                    && !resolved.resolved_family.eq_ignore_ascii_case("DejaVu Sans")
                    && !is_cjk_primary_family(&resolved.resolved_family),
                "auto-resolved default must avoid proportional/CJK-primary font, got {:?}",
                resolved.resolved_family
            );
            let m = verify_family_monospace_in(&poisoned_map, &resolved.resolved_family);
            assert!(
                m.is_healthy_auto_default(),
                "resolved default {:?} must satisfy healthy aspect ratio >= {MIN_HEALTHY_CELL_RATIO}, got {m:?}",
                resolved.resolved_family
            );
        }
    }

    #[test]
    fn l23_03_explicit_specs_desktop_inheritance_and_fallback_reasons() {
        let font_map = pangocairo::new_probe_font_map();
        let mono_list = installed_monospace_families_in(&font_map);
        let sample_mono = mono_list
            .iter()
            .find(|f| f.eq_ignore_ascii_case("DejaVu Sans Mono"))
            .unwrap_or(&mono_list[0])
            .clone();

        // 1. 显式已安装等宽家族名 + 继承桌面字号
        let r_exact =
            resolve_terminal_font_with(&font_map, Some("Monospace 12"), Some(&sample_mono));
        assert_eq!(r_exact.resolved_family, sample_mono);
        assert_eq!(r_exact.fallback_reason, None);
        assert!((r_exact.size_pt - 12.0).abs() < 0.01);
        assert_eq!(r_exact.code_family, sample_mono);

        // 2. 显式带字号规格（如 "DejaVu Sans Mono 14" 与 "Monospace 13"）
        let spec_sized = format!("{sample_mono} 14");
        let r_sized =
            resolve_terminal_font_with(&font_map, Some("Monospace 11"), Some(&spec_sized));
        assert_eq!(r_sized.resolved_family, sample_mono);
        assert_eq!(r_sized.fallback_reason, None);
        assert!((r_sized.size_pt - 14.0).abs() < 0.01);

        let r_mono_13 =
            resolve_terminal_font_with(&font_map, Some("Monospace 11"), Some("Monospace 13"));
        assert_eq!(r_mono_13.fallback_reason, None);
        assert!((r_mono_13.size_pt - 13.0).abs() < 0.01);
        assert!(r_mono_13.is_monospace);
        assert!(!r_mono_13.resolved_family.eq_ignore_ascii_case("monospace"));

        // 3. 未安装字体 -> NotInstalled，保留有效字号并安全回退真等宽字体
        for missing in ["Menlo", "__MissingMono__ 15"] {
            let r = resolve_terminal_font_with(&font_map, Some("Monospace 12"), Some(missing));
            assert_eq!(
                r.fallback_reason,
                Some(MonospaceFallbackReason::NotInstalled),
                "{missing:?} should produce NotInstalled"
            );
            assert!(r.is_monospace);
            let want_size = if missing.ends_with("15") { 15.0 } else { 12.0 };
            assert!((r.size_pt - want_size).abs() < 0.01);
        }

        // 4. 显式比例字体 -> NotMonospace，保留有效字号并安全回退真等宽字体
        let installed_all = collect_installed_families(&font_map);
        let prop_candidates: Vec<&str> = ["Noto Sans CJK SC", "DejaVu Sans", "sans-serif"]
            .into_iter()
            .filter(|name| {
                is_generic_alias_family(name)
                    || find_installed_family(&installed_all, name).is_some()
            })
            .collect();
        assert!(!prop_candidates.is_empty());
        for prop in prop_candidates {
            let r = resolve_terminal_font_with(&font_map, None, Some(prop));
            assert_eq!(
                r.fallback_reason,
                Some(MonospaceFallbackReason::NotMonospace),
                "{prop:?} should produce NotMonospace"
            );
            assert!(r.is_monospace);
            assert!((r.size_pt - DEFAULT_TERMINAL_SIZE_PT).abs() < 0.01);
        }

        // 5. 合法桌面 monospace-font-name 继承字体与字号；无桌面设置落回 11 pt
        let desktop_spec = format!("{sample_mono} 12");
        let r_desk = resolve_terminal_font_with(&font_map, Some(&desktop_spec), None);
        assert_eq!(r_desk.resolved_family, sample_mono);
        assert!((r_desk.size_pt - 12.0).abs() < 0.01);
        assert_eq!(r_desk.fallback_reason, None);

        let r_none = resolve_terminal_font_with(&font_map, None, None);
        assert!((r_none.size_pt - DEFAULT_TERMINAL_SIZE_PT).abs() < 0.01);
        assert!(r_none.is_monospace);

        // 缺失 schema 的防御性探测绝不 panic
        let _ = read_desktop_monospace_font_name();
    }

    #[test]
    fn l25_code_font_resolution_enforces_true_monospace_and_fallbacks() {
        let _ = crate::platform::fonts::ensure_katex_fonts_registered_sync();
        let font_map = pangocairo::new_probe_font_map();
        let mono_list = installed_monospace_families_in(&font_map);
        assert!(!mono_list.is_empty());
        let sample_mono = mono_list
            .iter()
            .find(|f| f.eq_ignore_ascii_case("DejaVu Sans Mono"))
            .unwrap_or(&mono_list[0])
            .clone();

        let r_default = resolve_code_font_with(&font_map, None, None);
        assert!(r_default.is_monospace);
        assert_eq!(r_default.fallback_reason, None);
        assert!(!is_excluded_katex_family(&r_default.code_family));

        let r_hit = resolve_code_font_with(&font_map, None, Some(&sample_mono));
        assert_eq!(r_hit.code_family, sample_mono);
        assert_eq!(r_hit.fallback_reason, None);
        assert!(r_hit.is_monospace);

        let r_missing = resolve_code_font_with(&font_map, None, Some("__MissingCodeFont__"));
        assert_eq!(
            r_missing.fallback_reason,
            Some(MonospaceFallbackReason::NotInstalled)
        );
        assert!(r_missing.is_monospace);

        for bad in ["sans-serif", "KaTeX_Typewriter", "KaTeX_Main"] {
            let r_bad = resolve_code_font_with(&font_map, None, Some(bad));
            assert_eq!(
                r_bad.fallback_reason,
                Some(MonospaceFallbackReason::NotMonospace),
                "{bad:?} should be rejected as non-monospace for code_font"
            );
            assert!(r_bad.is_monospace);
        }

        let installed_all = collect_installed_families(&font_map);
        for prop in ["DejaVu Sans", "Noto Sans", "Noto Sans CJK SC"] {
            if find_installed_family(&installed_all, prop).is_some() {
                let r_prop = resolve_code_font_with(&font_map, None, Some(prop));
                assert_eq!(
                    r_prop.fallback_reason,
                    Some(MonospaceFallbackReason::NotMonospace),
                    "proportional {prop:?} must be rejected for code_font"
                );
                assert!(r_prop.is_monospace);
            }
        }
    }
}
