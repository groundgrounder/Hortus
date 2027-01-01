// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Helix-compatible `<config_dir>/themes/*.toml` custom palette loading and template generation.

use crate::theme::{CATPPUCCIN_MOCHA, Palette, Rgb, preset_by_slug};
use hortus_config::{TuiThemeValue, read_tui_theme_file};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

pub fn custom_theme_toml_for_palette(base: &Palette) -> String {
    let inherits = if base.ansi || base.slug.ends_with(".toml") {
        "catppuccin_mocha"
    } else {
        base.slug.as_ref()
    };
    let pairs = [
        ("bg", base.doc_bg.to_hex()),
        ("mantle", base.mantle_bg.to_hex()),
        ("fg", base.ink_primary.to_hex()),
        ("accent", base.accent.to_hex()),
        ("heading", base.heading_fg.to_hex()),
        ("link", base.link_fg.to_hex()),
        ("keyword", base.syn_kw.to_hex()),
        ("constant", base.math_fg.to_hex()),
    ];
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    hortus_config::custom_theme_template(inherits, &refs)
}

pub fn load_custom_theme(
    config_dir: &Path,
    name: &str,
) -> Result<(Palette, Option<String>), String> {
    let stem = hortus_config::normalize_tui_theme_stem(name)
        .ok_or_else(|| format!("invalid custom theme name {name}"))?;
    let file_label = format!("{stem}.toml");

    let file = read_tui_theme_file(&config_dir.join("themes").join(&file_label))
        .map_err(|err| format!("{file_label}: {err}"))?;
    let mut warnings = file.warnings;
    let mut palette = match file.inherits.as_deref() {
        Some(inherits) if inherits.trim().eq_ignore_ascii_case("ansi") => {
            warnings.push("custom theme cannot inherit ansi; using catppuccin_mocha".to_owned());
            CATPPUCCIN_MOCHA.clone()
        }
        Some(inherits) => preset_by_slug(inherits).unwrap_or_else(|| {
            warnings.push(format!(
                "unknown inherits preset {inherits}; using catppuccin_mocha"
            ));
            CATPPUCCIN_MOCHA.clone()
        }),
        None => CATPPUCCIN_MOCHA.clone(),
    };
    palette.ansi = false;
    palette.slug = Cow::Owned(file_label.clone());

    let mut named = HashMap::new();
    for (k, raw) in &file.palette {
        match parse_css_rgb(raw) {
            Ok(rgb) => {
                named.insert(k.as_str(), rgb);
            }
            Err(reason) => warnings.push(format!("{reason} {raw:?} for palette.{k}")),
        }
    }
    let resolve = |raw: &str, warnings: &mut Vec<String>, label: &str| -> Option<Rgb> {
        if let Some(rgb) = named.get(raw).copied() {
            return Some(rgb);
        }
        match parse_css_rgb(raw) {
            Ok(rgb) => Some(rgb),
            Err(reason) => {
                warnings.push(format!("{reason} {raw:?} for {label}"));
                None
            }
        }
    };

    let (
        mut doc_bg_changed,
        mut mantle_changed,
        mut bar_set,
        mut ink_changed,
        mut sel_bg_set,
        mut sel_fg_set,
    ) = (false, false, false, false, false, false);
    for (key, val) in &file.styles {
        let (fg_ref, bg_ref) = match val {
            TuiThemeValue::Color(c) => (Some(c.as_str()), None),
            TuiThemeValue::Style { fg, bg, .. } => (fg.as_deref(), bg.as_deref()),
        };
        match key.as_str() {
            "ui.background" => {
                if let Some(r) = bg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.doc_bg = r;
                    doc_bg_changed = true;
                }
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.ink_primary = r;
                    ink_changed = true;
                }
            }
            "ui.panel" => {
                if let Some(r) = bg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.mantle_bg = r;
                    mantle_changed = true;
                }
            }
            "ui.statusline" => {
                if let Some(r) = bg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.bar_bg = r;
                    bar_set = true;
                }
            }
            "ui.text" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.ink_primary = r;
                    ink_changed = true;
                }
            }
            "ui.text.focus" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.ink_secondary = r;
                }
            }
            "ui.text.inactive" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.ink_muted = r;
                    palette.syn_comment = r;
                }
            }
            "ui.selection" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.accent = r;
                    sel_fg_set = true;
                }
                if let Some(r) = bg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.active_row_bg = r;
                    palette.focus_bg = palette.doc_bg.mix(r, 0.72);
                    sel_bg_set = true;
                }
            }
            "markup.heading" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.heading_fg = r;
                }
            }
            "markup.link.url" | "markup.link.text" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.link_fg = r;
                }
            }
            "markup.raw" | "markup.raw.inline" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.inline_code_fg = r;
                }
            }
            "keyword" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.syn_kw = r;
                }
            }
            "function" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.syn_fn = r;
                }
            }
            "string" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.syn_str = r;
                }
            }
            "constant.numeric" | "constant" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.math_fg = r;
                    palette.syn_num = r;
                }
            }
            "type" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.syn_type = r;
                }
            }
            "attribute" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.syn_attr = r;
                }
            }
            "comment" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.syn_comment = r;
                }
            }
            "error" | "diagnostic.error" => {
                if let Some(r) = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str())) {
                    palette.err_fg = r;
                }
            }
            _ => warnings.push(format!("unsupported theme key {key}")),
        }
    }

    if doc_bg_changed {
        palette.dark = palette.doc_bg.relative_luminance() < 0.45;
    }
    if mantle_changed && !bar_set {
        let anchor = if palette.dark {
            Rgb::hex(0x000000)
        } else {
            Rgb::hex(0x404040)
        };
        palette.bar_bg = palette
            .mantle_bg
            .mix(anchor, if palette.dark { 0.16 } else { 0.06 });
    }
    if doc_bg_changed || ink_changed || mantle_changed {
        palette.container_bg = palette.doc_bg.mix(palette.mantle_bg, 0.5);
    }
    if doc_bg_changed || ink_changed {
        let doc = palette.doc_bg;
        let ink = palette.ink_primary;
        palette.node_bg = doc.mix(ink, if palette.dark { 0.08 } else { 0.05 });
        palette.node_header_bg = doc.mix(ink, if palette.dark { 0.13 } else { 0.09 });
        palette.code_chip_bg = doc.mix(ink, 0.08);
        palette.node_stroke = doc.mix(ink, 0.24);
        palette.container_stroke = doc.mix(ink, 0.16);
        palette.rule_strong = doc.mix(ink, 0.22);
        palette.edge_fg = doc.mix(ink, 0.52);
        if !sel_bg_set {
            palette.focus_bg = doc.mix(ink, 0.05);
            palette.active_row_bg = doc.mix(ink, 0.10);
        }
    }
    if sel_fg_set {
        let (fill, on_fill) = derive_accent_fill_pair(palette.accent);
        palette.accent_fill = fill;
        palette.accent_on_fill = on_fill;
    }

    for (label, fg, bg) in [
        ("ui.text/ui.background", palette.ink_primary, palette.doc_bg),
        ("ui.text/ui.panel", palette.ink_primary, palette.mantle_bg),
        (
            "ui.text.focus/ui.background",
            palette.ink_secondary,
            palette.doc_bg,
        ),
        (
            "ui.text.inactive/ui.background",
            palette.ink_muted,
            palette.doc_bg,
        ),
    ] {
        let ratio = fg.contrast_ratio(bg);
        if ratio < 4.5 {
            warnings.push(format!("low contrast for {label} ({ratio:.1}:1)"));
        }
    }

    let warn = (!warnings.is_empty()).then(|| format!("{file_label}: {}", warnings.join("; ")));
    Ok((palette, warn))
}

fn derive_accent_fill_pair(accent: Rgb) -> (Rgb, Rgb) {
    let white = Rgb::hex(0xFFFFFF);
    let dark = Rgb::hex(0x11111B);
    let cw = accent.contrast_ratio(white);
    let cd = accent.contrast_ratio(dark);
    if cw >= 4.5 && cw >= cd {
        return (accent, white);
    }
    if cd >= 4.5 {
        return (accent, dark);
    }
    let anchor = if cw >= cd { white } else { dark };
    let target = if anchor == white {
        Rgb::hex(0x000000)
    } else {
        white
    };
    for step in 1..=10 {
        let cand = accent.mix(target, f64::from(step) * 0.08);
        if cand.contrast_ratio(anchor) >= 4.5 {
            return (cand, anchor);
        }
    }
    (accent.mix(target, 0.8), anchor)
}

fn parse_css_rgb(raw: &str) -> Result<Rgb, &'static str> {
    let [r, g, b, a] = csscolorparser::parse(raw.trim())
        .map_err(|_| "invalid color")?
        .to_rgba8();
    if a == 0 {
        return Err("transparent color not supported");
    }
    Ok(Rgb::new(r, g, b))
}
