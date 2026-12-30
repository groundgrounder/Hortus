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
    let trimmed = name.trim();
    let stripped = trimmed
        .strip_prefix("themes/")
        .or_else(|| trimmed.strip_prefix("themes\\"))
        .unwrap_or(trimmed);
    let stem = stripped.strip_suffix(".toml").unwrap_or(stripped);
    if stem.is_empty()
        || stem.contains('/')
        || stem.contains('\\')
        || stem.contains("..")
        || stem.contains('\0')
    {
        return Err(format!("invalid custom theme name {name}"));
    }

    let file = read_tui_theme_file(&config_dir.join("themes").join(format!("{stem}.toml")))?;
    let mut warnings = file.warnings;
    let mut palette = match file.inherits.as_deref() {
        Some(inherits) => preset_by_slug(inherits).unwrap_or_else(|| {
            warnings.push(format!(
                "unknown inherits preset {inherits}; using catppuccin_mocha"
            ));
            CATPPUCCIN_MOCHA.clone()
        }),
        None => CATPPUCCIN_MOCHA.clone(),
    };
    palette.ansi = false;
    palette.slug = Cow::Owned(format!("{stem}.toml"));

    let mut named = HashMap::new();
    for (k, raw) in &file.palette {
        match parse_css_rgb(raw) {
            Some(rgb) => {
                named.insert(k.as_str(), rgb);
            }
            None => warnings.push(format!("invalid color {raw:?} for palette.{k}")),
        }
    }
    let resolve = |raw: &str, warnings: &mut Vec<String>, label: &str| -> Option<Rgb> {
        named
            .get(raw)
            .copied()
            .or_else(|| parse_css_rgb(raw))
            .or_else(|| {
                warnings.push(format!("invalid color reference {raw:?} for {label}"));
                None
            })
    };

    let (mut doc_bg_changed, mut mantle_changed, mut bar_set, mut ink_changed, mut sel_bg_set) =
        (false, false, false, false, false);
    for (key, val) in &file.styles {
        let (fg_ref, bg_ref) = match val {
            TuiThemeValue::Color(c) => (Some(c.as_str()), None),
            TuiThemeValue::Style { fg, bg, .. } => (fg.as_deref(), bg.as_deref()),
        };
        let fg_val = fg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str()));
        let bg_val = bg_ref.and_then(|c| resolve(c, &mut warnings, key.as_str()));
        match key.as_str() {
            "ui.background" => {
                if let Some(r) = bg_val {
                    palette.doc_bg = r;
                    doc_bg_changed = true;
                }
                if let Some(r) = fg_val {
                    palette.ink_primary = r;
                    ink_changed = true;
                }
            }
            "ui.panel" => {
                if let Some(r) = bg_val {
                    palette.mantle_bg = r;
                    mantle_changed = true;
                }
            }
            "ui.statusline" => {
                if let Some(r) = bg_val {
                    palette.bar_bg = r;
                    bar_set = true;
                }
            }
            "ui.text" => {
                if let Some(r) = fg_val {
                    palette.ink_primary = r;
                    ink_changed = true;
                }
            }
            "ui.text.focus" => {
                if let Some(r) = fg_val {
                    palette.ink_secondary = r;
                }
            }
            "ui.text.inactive" => {
                if let Some(r) = fg_val {
                    palette.ink_muted = r;
                    palette.syn_comment = r;
                }
            }
            "ui.selection" => {
                if let Some(r) = fg_val {
                    palette.accent = r;
                }
                if let Some(r) = bg_val {
                    palette.active_row_bg = r;
                    palette.focus_bg = palette.doc_bg.mix(r, 0.72);
                    sel_bg_set = true;
                }
            }
            "markup.heading" => {
                if let Some(r) = fg_val {
                    palette.heading_fg = r;
                }
            }
            "markup.link.url" | "markup.link.text" => {
                if let Some(r) = fg_val {
                    palette.link_fg = r;
                }
            }
            "markup.raw" | "markup.raw.inline" => {
                if let Some(r) = fg_val {
                    palette.inline_code_fg = r;
                }
            }
            "keyword" => {
                if let Some(r) = fg_val {
                    palette.syn_kw = r;
                }
            }
            "function" => {
                if let Some(r) = fg_val {
                    palette.syn_fn = r;
                }
            }
            "string" => {
                if let Some(r) = fg_val {
                    palette.syn_str = r;
                }
            }
            "constant.numeric" | "constant" => {
                if let Some(r) = fg_val {
                    palette.math_fg = r;
                    palette.syn_num = r;
                }
            }
            "type" => {
                if let Some(r) = fg_val {
                    palette.syn_type = r;
                }
            }
            "attribute" => {
                if let Some(r) = fg_val {
                    palette.syn_attr = r;
                }
            }
            "comment" => {
                if let Some(r) = fg_val {
                    palette.syn_comment = r;
                }
            }
            "error" | "diagnostic.error" => {
                if let Some(r) = fg_val {
                    palette.err_fg = r;
                }
            }
            _ => {}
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
    if doc_bg_changed || ink_changed {
        let doc = palette.doc_bg;
        let ink = palette.ink_primary;
        palette.node_bg = doc.mix(ink, if palette.dark { 0.08 } else { 0.05 });
        palette.node_header_bg = doc.mix(ink, if palette.dark { 0.13 } else { 0.09 });
        palette.container_bg = doc.mix(palette.mantle_bg, 0.5);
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
    let warn = (!warnings.is_empty()).then(|| warnings.join("; "));
    Ok((palette, warn))
}

fn parse_css_rgb(raw: &str) -> Option<Rgb> {
    let [r, g, b, _] = csscolorparser::parse(raw.trim()).ok()?.to_rgba8();
    Some(Rgb::new(r, g, b))
}
