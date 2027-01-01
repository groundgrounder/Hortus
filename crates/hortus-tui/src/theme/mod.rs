// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Theme tokens, ANSI 16-color mapping, and resolution against config/custom TOML files.

pub mod custom;
pub mod presets;

pub use custom::{custom_theme_toml_for_palette, load_custom_theme};
pub use presets::{
    ANSI_THEME, BUILTIN_PRESETS, CATPPUCCIN_LATTE, CATPPUCCIN_MOCHA, GRUVBOX_DARK_MEDIUM,
    GRUVBOX_LIGHT_MEDIUM, KANAGAWA_LOTUS, KANAGAWA_WAVE, ROSE_PINE, ROSE_PINE_DAWN, THEME_FAMILIES,
    TOKYONIGHT_DAY, TOKYONIGHT_NIGHT, preset_by_slug,
};

use hortus_config::read_tui_config_from_config;
use hortus_document::code_syntax::SyntaxTokenKind;
use ratatui_core::style::Color as RgbColor;
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn hex(v: u32) -> Self {
        Self {
            r: ((v >> 16) & 0xFF) as u8,
            g: ((v >> 8) & 0xFF) as u8,
            b: (v & 0xFF) as u8,
        }
    }

    pub const fn to_ratatui(self) -> RgbColor {
        RgbColor::Rgb(self.r, self.g, self.b)
    }

    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.r, self.g, self.b, 255)
    }

    pub fn to_skia_alpha(self, alpha: f32) -> tiny_skia::Color {
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        tiny_skia::Color::from_rgba8(self.r, self.g, self.b, a)
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn relative_luminance(self) -> f64 {
        fn linear(c: u8) -> f64 {
            let v = f64::from(c) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    pub fn contrast_ratio(self, other: Self) -> f64 {
        let (l1, l2) = (self.relative_luminance(), other.relative_luminance());
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    pub fn mix(self, other: Self, weight_other: f64) -> Self {
        let t = weight_other.clamp(0.0, 1.0);
        let ch = |a: u8, b: u8| -> u8 {
            (f64::from(a) * (1.0 - t) + f64::from(b) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self::new(
            ch(self.r, other.r),
            ch(self.g, other.g),
            ch(self.b, other.b),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub slug: Cow<'static, str>,
    pub dark: bool,
    pub ansi: bool,
    pub doc_bg: Rgb,
    pub mantle_bg: Rgb,
    pub bar_bg: Rgb,
    pub node_bg: Rgb,
    pub node_header_bg: Rgb,
    pub node_stroke: Rgb,
    pub container_bg: Rgb,
    pub container_stroke: Rgb,
    pub active_row_bg: Rgb,
    pub focus_bg: Rgb,
    pub code_chip_bg: Rgb,
    pub ink_primary: Rgb,
    pub ink_secondary: Rgb,
    pub ink_muted: Rgb,
    pub accent: Rgb,
    pub accent_fill: Rgb,
    pub accent_on_fill: Rgb,
    pub heading_fg: Rgb,
    pub link_fg: Rgb,
    pub math_fg: Rgb,
    pub inline_code_fg: Rgb,
    pub syn_kw: Rgb,
    pub syn_fn: Rgb,
    pub syn_str: Rgb,
    pub syn_num: Rgb,
    pub syn_type: Rgb,
    pub syn_attr: Rgb,
    pub syn_comment: Rgb,
    pub err_fg: Rgb,
    pub edge_fg: Rgb,
    pub rule_strong: Rgb,
    pub add_fg: Rgb,
    pub add_bg: Rgb,
    pub del_fg: Rgb,
    pub del_bg: Rgb,
}

macro_rules! color_accessors {
    ($($method:ident => $field:ident, $ansi:expr);* $(;)?) => {
        $(
            pub fn $method(&self) -> RgbColor {
                if self.ansi { $ansi } else { self.$field.to_ratatui() }
            }
        )*
    };
}

impl Palette {
    color_accessors! {
        doc_bg_color => doc_bg, RgbColor::Reset;
        mantle_bg_color => mantle_bg, RgbColor::Reset;
        bar_bg_color => bar_bg, RgbColor::Reset;
        active_row_bg_color => active_row_bg, RgbColor::DarkGray;
        focus_bg_color => focus_bg, RgbColor::DarkGray;
        code_chip_bg_color => code_chip_bg, RgbColor::DarkGray;
        ink_primary_color => ink_primary, RgbColor::Reset;
        ink_secondary_color => ink_secondary, RgbColor::Gray;
        ink_muted_color => ink_muted, RgbColor::DarkGray;
        muted_on_active_bg_color => ink_muted, RgbColor::Gray;
        accent_color => accent, RgbColor::Blue;
        accent_fill_color => accent_fill, RgbColor::Blue;
        accent_on_fill_color => accent_on_fill, RgbColor::White;
        heading_fg_color => heading_fg, RgbColor::Magenta;
        link_fg_color => link_fg, RgbColor::Cyan;
        math_fg_color => math_fg, RgbColor::Yellow;
        inline_code_fg_color => inline_code_fg, RgbColor::Magenta;
        err_fg_color => err_fg, RgbColor::Red;
        rule_strong_color => rule_strong, RgbColor::DarkGray;
        add_fg_color => add_fg, RgbColor::Green;
        add_bg_color => add_bg, RgbColor::Reset;
        del_fg_color => del_fg, RgbColor::Red;
        del_bg_color => del_bg, RgbColor::Reset;
    }

    pub fn syntax_color(&self, kind: SyntaxTokenKind) -> RgbColor {
        if self.ansi {
            return match kind {
                SyntaxTokenKind::Keyword => RgbColor::Magenta,
                SyntaxTokenKind::Function => RgbColor::Blue,
                SyntaxTokenKind::String => RgbColor::Green,
                SyntaxTokenKind::Number => RgbColor::Yellow,
                SyntaxTokenKind::Type => RgbColor::Cyan,
                SyntaxTokenKind::Attribute => RgbColor::LightCyan,
                SyntaxTokenKind::Comment => RgbColor::DarkGray,
            };
        }
        match kind {
            SyntaxTokenKind::Keyword => self.syn_kw,
            SyntaxTokenKind::Function => self.syn_fn,
            SyntaxTokenKind::String => self.syn_str,
            SyntaxTokenKind::Number => self.syn_num,
            SyntaxTokenKind::Type => self.syn_type,
            SyntaxTokenKind::Attribute => self.syn_attr,
            SyntaxTokenKind::Comment => self.syn_comment,
        }
        .to_ratatui()
    }

    /// Computes a color-complete cache fingerprint covering every rendered palette field.
    pub fn cache_fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.dark.hash(&mut h);
        self.ansi.hash(&mut h);
        for rgb in [
            self.doc_bg,
            self.mantle_bg,
            self.bar_bg,
            self.node_bg,
            self.node_header_bg,
            self.node_stroke,
            self.container_bg,
            self.container_stroke,
            self.active_row_bg,
            self.focus_bg,
            self.code_chip_bg,
            self.ink_primary,
            self.ink_secondary,
            self.ink_muted,
            self.accent,
            self.accent_fill,
            self.accent_on_fill,
            self.heading_fg,
            self.link_fg,
            self.math_fg,
            self.inline_code_fg,
            self.syn_kw,
            self.syn_fn,
            self.syn_str,
            self.syn_num,
            self.syn_type,
            self.syn_attr,
            self.syn_comment,
            self.err_fg,
            self.edge_fg,
            self.rule_strong,
            self.add_fg,
            self.add_bg,
            self.del_fg,
            self.del_bg,
        ] {
            rgb.hash(&mut h);
        }
        h.finish()
    }
}

impl Default for Palette {
    fn default() -> Self {
        CATPPUCCIN_MOCHA.clone()
    }
}

#[derive(Clone, Debug)]
pub struct ThemeResolution {
    pub palette: Palette,
    pub warning: Option<String>,
}

/// Resolves the active theme from an already-read `[tui].theme` value (single config read).
pub fn resolve_theme_from_config(
    explicit: Option<&str>,
    config_theme: Option<&str>,
    config_dir: Option<&Path>,
) -> ThemeResolution {
    let requested = explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| config_theme.map(str::trim).filter(|s| !s.is_empty()));
    let Some(name) = requested else {
        return ThemeResolution {
            palette: CATPPUCCIN_MOCHA.clone(),
            warning: None,
        };
    };
    let explicit_custom_path = name.len() >= 7
        && (name[..7].eq_ignore_ascii_case("themes/")
            || name[..7].eq_ignore_ascii_case("themes\\"))
        || (name.len() > 5 && name[name.len() - 5..].eq_ignore_ascii_case(".toml"));
    let matching_custom_exists = config_dir.is_some_and(|dir| {
        hortus_config::normalize_tui_theme_stem(name).is_some_and(|stem| {
            std::fs::symlink_metadata(dir.join("themes").join(format!("{stem}.toml"))).is_ok()
        })
    });
    if let Some(dir) = config_dir
        && (explicit_custom_path || matching_custom_exists)
    {
        return match load_custom_theme(dir, name) {
            Ok((palette, warning)) => ThemeResolution { palette, warning },
            Err(err) => ThemeResolution {
                palette: CATPPUCCIN_MOCHA.clone(),
                warning: Some(format!("{err}; falling back to catppuccin_mocha")),
            },
        };
    }
    if let Some(preset) = preset_by_slug(name) {
        return ThemeResolution {
            palette: preset,
            warning: None,
        };
    }
    let Some(dir) = config_dir else {
        return ThemeResolution {
            palette: CATPPUCCIN_MOCHA.clone(),
            warning: Some(format!(
                "unknown theme {name}; falling back to catppuccin_mocha"
            )),
        };
    };
    match load_custom_theme(dir, name) {
        Ok((palette, warning)) => ThemeResolution { palette, warning },
        Err(err) => ThemeResolution {
            palette: CATPPUCCIN_MOCHA.clone(),
            warning: Some(format!("{err}; falling back to catppuccin_mocha")),
        },
    }
}

/// Resolves the active theme against an explicit config directory (reads `config.toml` once).
pub fn resolve_theme(explicit: Option<&str>, config_dir: Option<&Path>) -> ThemeResolution {
    if explicit.map(str::trim).is_some_and(|s| !s.is_empty()) {
        return resolve_theme_from_config(explicit, None, config_dir);
    }
    let mut warning = None;
    let cfg_theme = match config_dir {
        Some(dir) => match read_tui_config_from_config(dir) {
            Ok(cfg) => cfg.theme,
            Err(err) => {
                warning = Some(format!("config theme ignored: {err}"));
                None
            }
        },
        None => None,
    };
    let mut res = resolve_theme_from_config(None, cfg_theme.as_deref(), config_dir);
    if let Some(w) = warning {
        res.warning = Some(match res.warning {
            Some(prev) => format!("{w}; {prev}"),
            None => w,
        });
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use hortus_config::Directories;
    use std::fs;

    #[test]
    fn all_ten_presets_parse_and_meet_wcag_aa_contrast() {
        assert_eq!(BUILTIN_PRESETS.len(), 10);
        for preset in BUILTIN_PRESETS {
            let parsed = preset_by_slug(&preset.slug).expect("preset slug must resolve");
            assert_eq!(parsed.slug, preset.slug);
            assert!(!parsed.ansi);
            for (label, fg) in [
                ("ink_primary", preset.ink_primary),
                ("ink_secondary", preset.ink_secondary),
                ("ink_muted", preset.ink_muted),
                ("syn_comment", preset.syn_comment),
            ] {
                let on_doc = fg.contrast_ratio(preset.doc_bg);
                let on_mantle = fg.contrast_ratio(preset.mantle_bg);
                assert!(
                    on_doc >= 4.5,
                    "{} {label} doc contrast: {on_doc:.2}",
                    preset.slug
                );
                assert!(
                    on_mantle >= 4.5,
                    "{} {label} mantle contrast: {on_mantle:.2}",
                    preset.slug
                );
            }
        }
    }

    #[test]
    fn ansi_theme_uses_native_ansi_colors_without_rgb_overrides() {
        let p = &resolve_theme(Some("ansi"), None).palette;
        assert!(p.ansi);
        let colors = [
            p.doc_bg_color(),
            p.mantle_bg_color(),
            p.bar_bg_color(),
            p.active_row_bg_color(),
            p.focus_bg_color(),
            p.code_chip_bg_color(),
            p.ink_primary_color(),
            p.ink_secondary_color(),
            p.ink_muted_color(),
            p.accent_color(),
            p.accent_fill_color(),
            p.accent_on_fill_color(),
            p.heading_fg_color(),
            p.link_fg_color(),
            p.math_fg_color(),
            p.inline_code_fg_color(),
            p.err_fg_color(),
            p.rule_strong_color(),
            p.syntax_color(SyntaxTokenKind::Keyword),
            p.syntax_color(SyntaxTokenKind::Function),
            p.syntax_color(SyntaxTokenKind::String),
            p.syntax_color(SyntaxTokenKind::Number),
            p.syntax_color(SyntaxTokenKind::Type),
            p.syntax_color(SyntaxTokenKind::Attribute),
            p.syntax_color(SyntaxTokenKind::Comment),
        ];
        for c in colors {
            assert!(
                !matches!(c, RgbColor::Rgb(_, _, _)),
                "ansi leaked RGB: {c:?}"
            );
        }
    }

    #[test]
    fn custom_theme_loads_from_isolated_config_dir_and_handles_errors() {
        let dir = tempfile::tempdir().unwrap();
        let themes_dir = dir.path().join("themes");
        fs::create_dir_all(&themes_dir).unwrap();
        fs::write(
            dir.path().join("config.toml"),
            "font_size = 15.0\n[tui]\ntheme = \"custom\"\n",
        )
        .unwrap();
        fs::write(
            themes_dir.join("custom.toml"),
            r##"
inherits = "kanagawa_wave"
"ui.background" = { bg = "bg" }
"ui.panel" = { bg = "mantle" }
"ui.text" = "fg"
"ui.selection" = { fg = "accent" }
"markup.heading" = { fg = "heading", modifiers = ["bold"] }
"markup.link.url" = { fg = "link" }
"keyword" = "keyword"
"function" = "func"
"string" = "str_col"
"constant.numeric" = "num"

[palette]
bg = "#142028"
mantle = "#101820"
fg = "#E6EDF3"
accent = "#58A6FF"
heading = "#D2A8FF"
link = "#79C0FF"
keyword = "#FF7B72"
func = "#79C0FF"
str_col = "#A5D6FF"
num = "#FFA657"
"##,
        )
        .unwrap();

        let from_cfg = resolve_theme(None, Some(dir.path()));
        assert!(from_cfg.warning.is_none());
        assert_eq!(from_cfg.palette.slug, "custom.toml");
        assert_eq!(from_cfg.palette.doc_bg, Rgb::hex(0x142028));
        assert_ne!(
            from_cfg.palette.cache_fingerprint(),
            KANAGAWA_WAVE.cache_fingerprint()
        );
        assert_eq!(
            resolve_theme(Some("themes/custom.toml"), Some(dir.path()))
                .palette
                .slug,
            "custom.toml"
        );
        assert_eq!(
            resolve_theme(Some("gruvbox_light_medium"), Some(dir.path()))
                .palette
                .slug,
            "gruvbox_light_medium"
        );
        fs::write(themes_dir.join("broken.toml"), "inherits = [invalid").unwrap();
        assert!(
            resolve_theme(Some("broken"), Some(dir.path()))
                .warning
                .is_some()
        );
        assert!(
            resolve_theme(Some("../secret"), Some(dir.path()))
                .warning
                .is_some()
        );
        let dirs = Directories::resolve_from_lookup(|k| match k {
            "HOME" => Some("/nonexistent-home".into()),
            "HORTUS_CONFIG_DIR" => Some(dir.path().to_path_buf()),
            _ => None,
        })
        .unwrap();
        assert_eq!(dirs.config, dir.path());
    }
}
