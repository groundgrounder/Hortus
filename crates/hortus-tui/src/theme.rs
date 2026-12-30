// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Theme tokens, 10 built-in dark/light presets, ANSI 16-color inheritance,
//! and Helix-compatible `<config_dir>/themes/*.toml` custom palettes.

use hortus_config::{Directories, TuiThemeValue, read_tui_theme_file, read_tui_theme_from_config};
use hortus_document::code_syntax::SyntaxTokenKind;
use ratatui_core::style::Color as RgbColor;
use std::borrow::Cow;
use std::collections::HashMap;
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
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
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

impl Palette {
    pub fn doc_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Reset
        } else {
            self.doc_bg.to_ratatui()
        }
    }

    pub fn mantle_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Reset
        } else {
            self.mantle_bg.to_ratatui()
        }
    }

    pub fn bar_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Reset
        } else {
            self.bar_bg.to_ratatui()
        }
    }

    pub fn active_row_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::DarkGray
        } else {
            self.active_row_bg.to_ratatui()
        }
    }

    pub fn focus_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::DarkGray
        } else {
            self.focus_bg.to_ratatui()
        }
    }

    pub fn code_chip_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::DarkGray
        } else {
            self.code_chip_bg.to_ratatui()
        }
    }

    pub fn ink_primary_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Reset
        } else {
            self.ink_primary.to_ratatui()
        }
    }

    pub fn ink_secondary_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Gray
        } else {
            self.ink_secondary.to_ratatui()
        }
    }

    pub fn ink_muted_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::DarkGray
        } else {
            self.ink_muted.to_ratatui()
        }
    }

    pub fn accent_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Blue
        } else {
            self.accent.to_ratatui()
        }
    }

    pub fn accent_fill_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Blue
        } else {
            self.accent_fill.to_ratatui()
        }
    }

    pub fn accent_on_fill_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::White
        } else {
            self.accent_on_fill.to_ratatui()
        }
    }

    pub fn heading_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Magenta
        } else {
            self.heading_fg.to_ratatui()
        }
    }

    pub fn link_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Cyan
        } else {
            self.link_fg.to_ratatui()
        }
    }

    pub fn math_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Yellow
        } else {
            self.math_fg.to_ratatui()
        }
    }

    pub fn inline_code_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Magenta
        } else {
            self.inline_code_fg.to_ratatui()
        }
    }

    pub fn err_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Red
        } else {
            self.err_fg.to_ratatui()
        }
    }

    pub fn rule_strong_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::DarkGray
        } else {
            self.rule_strong.to_ratatui()
        }
    }

    pub fn add_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Green
        } else {
            self.add_fg.to_ratatui()
        }
    }

    pub fn add_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Reset
        } else {
            self.add_bg.to_ratatui()
        }
    }

    pub fn del_fg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Red
        } else {
            self.del_fg.to_ratatui()
        }
    }

    pub fn del_bg_color(&self) -> RgbColor {
        if self.ansi {
            RgbColor::Reset
        } else {
            self.del_bg.to_ratatui()
        }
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

    /// Computes a color-complete cache fingerprint so custom palettes sharing a filename
    /// never collide in the Mermaid/math rasterizer cache.
    pub fn cache_fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.dark.hash(&mut h);
        self.ansi.hash(&mut h);
        for rgb in [
            self.doc_bg,
            self.mantle_bg,
            self.node_bg,
            self.node_header_bg,
            self.node_stroke,
            self.container_bg,
            self.container_stroke,
            self.ink_primary,
            self.ink_secondary,
            self.ink_muted,
            self.accent,
            self.accent_fill,
            self.heading_fg,
            self.link_fg,
            self.math_fg,
            self.edge_fg,
        ] {
            rgb.hash(&mut h);
        }
        h.finish()
    }
}

pub const CATPPUCCIN_MOCHA: Palette = Palette {
    slug: Cow::Borrowed("catppuccin_mocha"),
    dark: true,
    ansi: false,
    doc_bg: Rgb::new(0x1E, 0x1E, 0x2E),
    mantle_bg: Rgb::new(0x18, 0x18, 0x25),
    bar_bg: Rgb::new(0x14, 0x14, 0x20),
    node_bg: Rgb::new(0x25, 0x26, 0x38),
    node_header_bg: Rgb::new(0x2A, 0x2B, 0x3F),
    node_stroke: Rgb::new(0x45, 0x47, 0x5A),
    container_bg: Rgb::new(0x1B, 0x1C, 0x2B),
    container_stroke: Rgb::new(0x36, 0x38, 0x4C),
    active_row_bg: Rgb::new(0x2A, 0x2B, 0x3D),
    focus_bg: Rgb::new(0x27, 0x28, 0x38),
    code_chip_bg: Rgb::new(0x2C, 0x2D, 0x3D),
    ink_primary: Rgb::new(0xCD, 0xD6, 0xF4),
    ink_secondary: Rgb::new(0xBA, 0xC2, 0xDE),
    ink_muted: Rgb::new(0x93, 0x99, 0xB2),
    accent: Rgb::new(0x89, 0xB4, 0xFA),
    accent_fill: Rgb::new(0x27, 0x56, 0xB3),
    accent_on_fill: Rgb::new(0xFF, 0xFF, 0xFF),
    heading_fg: Rgb::new(0xCB, 0xA6, 0xF7),
    link_fg: Rgb::new(0x89, 0xDC, 0xEB),
    math_fg: Rgb::new(0xFA, 0xB3, 0x87),
    inline_code_fg: Rgb::new(0xF5, 0xC2, 0xE7),
    syn_kw: Rgb::new(0xCB, 0xA6, 0xF7),
    syn_fn: Rgb::new(0x89, 0xB4, 0xFA),
    syn_str: Rgb::new(0xA6, 0xE3, 0xA1),
    syn_num: Rgb::new(0xFA, 0xB3, 0x87),
    syn_type: Rgb::new(0xF9, 0xE2, 0xAF),
    syn_attr: Rgb::new(0x89, 0xDC, 0xEB),
    syn_comment: Rgb::new(0x93, 0x99, 0xB2),
    err_fg: Rgb::new(0xF3, 0x8B, 0xA8),
    edge_fg: Rgb::new(0x7F, 0x84, 0x9C),
    rule_strong: Rgb::new(0x45, 0x47, 0x5A),
    add_fg: Rgb::new(0xA6, 0xE3, 0xA1),
    add_bg: Rgb::new(0x26, 0x2C, 0x31),
    del_fg: Rgb::new(0xF3, 0x8B, 0xA8),
    del_bg: Rgb::new(0x2E, 0x23, 0x32),
};

pub const CATPPUCCIN_LATTE: Palette = Palette {
    slug: Cow::Borrowed("catppuccin_latte"),
    dark: false,
    ansi: false,
    doc_bg: Rgb::new(0xEF, 0xF1, 0xF5),
    mantle_bg: Rgb::new(0xE6, 0xE9, 0xEF),
    bar_bg: Rgb::new(0xDC, 0xE0, 0xE8),
    node_bg: Rgb::new(0xE4, 0xE7, 0xEE),
    node_header_bg: Rgb::new(0xDA, 0xDE, 0xE8),
    node_stroke: Rgb::new(0xAC, 0xB0, 0xBE),
    container_bg: Rgb::new(0xE8, 0xEB, 0xF1),
    container_stroke: Rgb::new(0xC5, 0xC9, 0xD4),
    active_row_bg: Rgb::new(0xD5, 0xD9, 0xE2),
    focus_bg: Rgb::new(0xE6, 0xE8, 0xEE),
    code_chip_bg: Rgb::new(0xE2, 0xE4, 0xEA),
    ink_primary: Rgb::new(0x4C, 0x4F, 0x69),
    ink_secondary: Rgb::new(0x52, 0x55, 0x6E),
    ink_muted: Rgb::new(0x55, 0x58, 0x70),
    accent: Rgb::new(0x1E, 0x66, 0xF5),
    accent_fill: Rgb::new(0x1E, 0x66, 0xF5),
    accent_on_fill: Rgb::new(0xFF, 0xFF, 0xFF),
    heading_fg: Rgb::new(0x88, 0x39, 0xEF),
    link_fg: Rgb::new(0x04, 0x69, 0x99),
    math_fg: Rgb::new(0xB8, 0x47, 0x00),
    inline_code_fg: Rgb::new(0x88, 0x39, 0xEF),
    syn_kw: Rgb::new(0x88, 0x39, 0xEF),
    syn_fn: Rgb::new(0x1E, 0x66, 0xF5),
    syn_str: Rgb::new(0x2D, 0x7A, 0x1E),
    syn_num: Rgb::new(0xB8, 0x47, 0x00),
    syn_type: Rgb::new(0x8F, 0x62, 0x00),
    syn_attr: Rgb::new(0x04, 0x69, 0x99),
    syn_comment: Rgb::new(0x55, 0x58, 0x70),
    err_fg: Rgb::new(0xB5, 0x0D, 0x31),
    edge_fg: Rgb::new(0x7C, 0x7F, 0x93),
    rule_strong: Rgb::new(0xAC, 0xB0, 0xBE),
    add_fg: Rgb::new(0x2B, 0x72, 0x1D),
    add_bg: Rgb::new(0xD7, 0xE2, 0xDD),
    del_fg: Rgb::new(0xB5, 0x0D, 0x31),
    del_bg: Rgb::new(0xE4, 0xD7, 0xE0),
};

pub const TOKYONIGHT_NIGHT: Palette = Palette {
    slug: Cow::Borrowed("tokyonight_night"),
    dark: true,
    ansi: false,
    doc_bg: Rgb::new(0x1A, 0x1B, 0x26),
    mantle_bg: Rgb::new(0x16, 0x16, 0x1E),
    bar_bg: Rgb::new(0x13, 0x13, 0x1A),
    node_bg: Rgb::new(0x22, 0x25, 0x36),
    node_header_bg: Rgb::new(0x28, 0x2C, 0x40),
    node_stroke: Rgb::new(0x41, 0x48, 0x68),
    container_bg: Rgb::new(0x18, 0x19, 0x23),
    container_stroke: Rgb::new(0x31, 0x37, 0x50),
    active_row_bg: Rgb::new(0x24, 0x28, 0x3B),
    focus_bg: Rgb::new(0x22, 0x24, 0x30),
    code_chip_bg: Rgb::new(0x27, 0x29, 0x37),
    ink_primary: Rgb::new(0xC0, 0xCA, 0xF5),
    ink_secondary: Rgb::new(0xA9, 0xB1, 0xD6),
    ink_muted: Rgb::new(0x8B, 0x93, 0xBA),
    accent: Rgb::new(0x7A, 0xA2, 0xF7),
    accent_fill: Rgb::new(0x2E, 0x58, 0xB8),
    accent_on_fill: Rgb::new(0xFF, 0xFF, 0xFF),
    heading_fg: Rgb::new(0xBB, 0x9A, 0xF7),
    link_fg: Rgb::new(0x7D, 0xCF, 0xFF),
    math_fg: Rgb::new(0xE0, 0xAF, 0x68),
    inline_code_fg: Rgb::new(0x7D, 0xCF, 0xFF),
    syn_kw: Rgb::new(0xBB, 0x9A, 0xF7),
    syn_fn: Rgb::new(0x7A, 0xA2, 0xF7),
    syn_str: Rgb::new(0x9E, 0xCE, 0x6A),
    syn_num: Rgb::new(0xE0, 0xAF, 0x68),
    syn_type: Rgb::new(0x2A, 0xC3, 0xDE),
    syn_attr: Rgb::new(0x7D, 0xCF, 0xFF),
    syn_comment: Rgb::new(0x8B, 0x93, 0xBA),
    err_fg: Rgb::new(0xF7, 0x76, 0x8E),
    edge_fg: Rgb::new(0x73, 0x7A, 0xA2),
    rule_strong: Rgb::new(0x41, 0x48, 0x68),
    add_fg: Rgb::new(0x9E, 0xCE, 0x6A),
    add_bg: Rgb::new(0x24, 0x28, 0x26),
    del_fg: Rgb::new(0xF7, 0x76, 0x8E),
    del_bg: Rgb::new(0x2D, 0x20, 0x29),
};

pub const TOKYONIGHT_DAY: Palette = Palette {
    slug: Cow::Borrowed("tokyonight_day"),
    dark: false,
    ansi: false,
    doc_bg: Rgb::new(0xE1, 0xE2, 0xE7),
    mantle_bg: Rgb::new(0xD8, 0xDA, 0xE3),
    bar_bg: Rgb::new(0xCF, 0xD1, 0xDB),
    node_bg: Rgb::new(0xD4, 0xD7, 0xE2),
    node_header_bg: Rgb::new(0xC9, 0xCD, 0xDC),
    node_stroke: Rgb::new(0x96, 0x9E, 0xC2),
    container_bg: Rgb::new(0xDA, 0xDC, 0xE5),
    container_stroke: Rgb::new(0xB3, 0xB9, 0xD2),
    active_row_bg: Rgb::new(0xC8, 0xCC, 0xDC),
    focus_bg: Rgb::new(0xD7, 0xD9, 0xDF),
    code_chip_bg: Rgb::new(0xD1, 0xD3, 0xDA),
    ink_primary: Rgb::new(0x1F, 0x2A, 0x48),
    ink_secondary: Rgb::new(0x34, 0x41, 0x66),
    ink_muted: Rgb::new(0x42, 0x4E, 0x72),
    accent: Rgb::new(0x1B, 0x5E, 0xC9),
    accent_fill: Rgb::new(0x1B, 0x5E, 0xC9),
    accent_on_fill: Rgb::new(0xFF, 0xFF, 0xFF),
    heading_fg: Rgb::new(0x6E, 0x33, 0xC4),
    link_fg: Rgb::new(0x00, 0x5C, 0x7D),
    math_fg: Rgb::new(0x7A, 0x52, 0x13),
    inline_code_fg: Rgb::new(0x6E, 0x33, 0xC4),
    syn_kw: Rgb::new(0x6E, 0x33, 0xC4),
    syn_fn: Rgb::new(0x1B, 0x5E, 0xC9),
    syn_str: Rgb::new(0x3A, 0x5E, 0x1B),
    syn_num: Rgb::new(0x7A, 0x52, 0x13),
    syn_type: Rgb::new(0x00, 0x63, 0x7A),
    syn_attr: Rgb::new(0x00, 0x5C, 0x7D),
    syn_comment: Rgb::new(0x42, 0x4E, 0x72),
    err_fg: Rgb::new(0xAD, 0x18, 0x43),
    edge_fg: Rgb::new(0x5E, 0x67, 0x89),
    rule_strong: Rgb::new(0x96, 0x9E, 0xC2),
    add_fg: Rgb::new(0x34, 0x58, 0x17),
    add_bg: Rgb::new(0xCB, 0xD0, 0xD2),
    del_fg: Rgb::new(0xAD, 0x18, 0x43),
    del_bg: Rgb::new(0xDB, 0xCA, 0xD7),
};

pub const GRUVBOX_DARK_MEDIUM: Palette = Palette {
    slug: Cow::Borrowed("gruvbox_dark_medium"),
    dark: true,
    ansi: false,
    doc_bg: Rgb::new(0x28, 0x28, 0x28),
    mantle_bg: Rgb::new(0x1D, 0x20, 0x21),
    bar_bg: Rgb::new(0x19, 0x1B, 0x1C),
    node_bg: Rgb::new(0x32, 0x30, 0x2F),
    node_header_bg: Rgb::new(0x3C, 0x38, 0x36),
    node_stroke: Rgb::new(0x66, 0x5C, 0x54),
    container_bg: Rgb::new(0x23, 0x24, 0x24),
    container_stroke: Rgb::new(0x50, 0x49, 0x45),
    active_row_bg: Rgb::new(0x32, 0x30, 0x2F),
    focus_bg: Rgb::new(0x32, 0x31, 0x2F),
    code_chip_bg: Rgb::new(0x38, 0x36, 0x33),
    ink_primary: Rgb::new(0xEB, 0xDB, 0xB2),
    ink_secondary: Rgb::new(0xD5, 0xC4, 0xA1),
    ink_muted: Rgb::new(0xBD, 0xAE, 0x93),
    accent: Rgb::new(0x83, 0xA5, 0x98),
    accent_fill: Rgb::new(0x3B, 0x6E, 0x71),
    accent_on_fill: Rgb::new(0xFB, 0xF1, 0xC7),
    heading_fg: Rgb::new(0xFA, 0xBD, 0x2F),
    link_fg: Rgb::new(0x83, 0xA5, 0x98),
    math_fg: Rgb::new(0xFE, 0x80, 0x19),
    inline_code_fg: Rgb::new(0xD3, 0x86, 0x9B),
    syn_kw: Rgb::new(0xFB, 0x49, 0x34),
    syn_fn: Rgb::new(0xB8, 0xBB, 0x26),
    syn_str: Rgb::new(0x8E, 0xC0, 0x7C),
    syn_num: Rgb::new(0xFE, 0x80, 0x19),
    syn_type: Rgb::new(0xFA, 0xBD, 0x2F),
    syn_attr: Rgb::new(0x83, 0xA5, 0x98),
    syn_comment: Rgb::new(0xBD, 0xAE, 0x93),
    err_fg: Rgb::new(0xFB, 0x49, 0x34),
    edge_fg: Rgb::new(0x92, 0x83, 0x74),
    rule_strong: Rgb::new(0x66, 0x5C, 0x54),
    add_fg: Rgb::new(0xB8, 0xBB, 0x26),
    add_bg: Rgb::new(0x2E, 0x31, 0x22),
    del_fg: Rgb::new(0xFB, 0x49, 0x34),
    del_bg: Rgb::new(0x35, 0x24, 0x23),
};

pub const GRUVBOX_LIGHT_MEDIUM: Palette = Palette {
    slug: Cow::Borrowed("gruvbox_light_medium"),
    dark: false,
    ansi: false,
    doc_bg: Rgb::new(0xFB, 0xF1, 0xC7),
    mantle_bg: Rgb::new(0xEF, 0xE4, 0xBE),
    bar_bg: Rgb::new(0xE8, 0xDA, 0xB2),
    node_bg: Rgb::new(0xEF, 0xE2, 0xB7),
    node_header_bg: Rgb::new(0xE5, 0xD6, 0xA7),
    node_stroke: Rgb::new(0xA8, 0x99, 0x84),
    container_bg: Rgb::new(0xF5, 0xEB, 0xC2),
    container_stroke: Rgb::new(0xC9, 0xBA, 0x98),
    active_row_bg: Rgb::new(0xE2, 0xD3, 0xA8),
    focus_bg: Rgb::new(0xF1, 0xE7, 0xBF),
    code_chip_bg: Rgb::new(0xEC, 0xE2, 0xBA),
    ink_primary: Rgb::new(0x3C, 0x38, 0x36),
    ink_secondary: Rgb::new(0x50, 0x49, 0x45),
    ink_muted: Rgb::new(0x52, 0x4A, 0x45),
    accent: Rgb::new(0x07, 0x66, 0x78),
    accent_fill: Rgb::new(0x07, 0x66, 0x78),
    accent_on_fill: Rgb::new(0xFB, 0xF1, 0xC7),
    heading_fg: Rgb::new(0x9A, 0x34, 0x04),
    link_fg: Rgb::new(0x07, 0x66, 0x78),
    math_fg: Rgb::new(0x7D, 0x51, 0x08),
    inline_code_fg: Rgb::new(0x8F, 0x3F, 0x71),
    syn_kw: Rgb::new(0x9D, 0x00, 0x06),
    syn_fn: Rgb::new(0x63, 0x5F, 0x0B),
    syn_str: Rgb::new(0x38, 0x69, 0x4B),
    syn_num: Rgb::new(0x7D, 0x51, 0x08),
    syn_type: Rgb::new(0x8E, 0x58, 0x05),
    syn_attr: Rgb::new(0x07, 0x66, 0x78),
    syn_comment: Rgb::new(0x52, 0x4A, 0x45),
    err_fg: Rgb::new(0x9D, 0x00, 0x06),
    edge_fg: Rgb::new(0x7C, 0x6F, 0x64),
    rule_strong: Rgb::new(0xA8, 0x99, 0x84),
    add_fg: Rgb::new(0x58, 0x55, 0x09),
    add_bg: Rgb::new(0xE3, 0xD9, 0xAC),
    del_fg: Rgb::new(0x9D, 0x00, 0x06),
    del_bg: Rgb::new(0xE9, 0xD2, 0xAF),
};

pub const KANAGAWA_WAVE: Palette = Palette {
    slug: Cow::Borrowed("kanagawa_wave"),
    dark: true,
    ansi: false,
    doc_bg: Rgb::new(0x1F, 0x1F, 0x28),
    mantle_bg: Rgb::new(0x16, 0x16, 0x1D),
    bar_bg: Rgb::new(0x13, 0x13, 0x1A),
    node_bg: Rgb::new(0x2A, 0x2A, 0x37),
    node_header_bg: Rgb::new(0x34, 0x34, 0x45),
    node_stroke: Rgb::new(0x54, 0x54, 0x6D),
    container_bg: Rgb::new(0x1B, 0x1B, 0x23),
    container_stroke: Rgb::new(0x3D, 0x3D, 0x50),
    active_row_bg: Rgb::new(0x28, 0x2B, 0x3C),
    focus_bg: Rgb::new(0x28, 0x28, 0x2F),
    code_chip_bg: Rgb::new(0x2E, 0x2E, 0x34),
    ink_primary: Rgb::new(0xDC, 0xD7, 0xBA),
    ink_secondary: Rgb::new(0xC8, 0xC0, 0x93),
    ink_muted: Rgb::new(0x9E, 0x9B, 0x93),
    accent: Rgb::new(0x7E, 0x9C, 0xD8),
    accent_fill: Rgb::new(0x2D, 0x4F, 0x67),
    accent_on_fill: Rgb::new(0xDC, 0xD7, 0xBA),
    heading_fg: Rgb::new(0x7F, 0xB4, 0xCA),
    link_fg: Rgb::new(0x7E, 0x9C, 0xD8),
    math_fg: Rgb::new(0xE6, 0xC3, 0x84),
    inline_code_fg: Rgb::new(0xD2, 0x7E, 0x99),
    syn_kw: Rgb::new(0x95, 0x7F, 0xB8),
    syn_fn: Rgb::new(0x7E, 0x9C, 0xD8),
    syn_str: Rgb::new(0x98, 0xBB, 0x6C),
    syn_num: Rgb::new(0xE6, 0xC3, 0x84),
    syn_type: Rgb::new(0x7F, 0xB4, 0xCA),
    syn_attr: Rgb::new(0x7A, 0xA8, 0x9F),
    syn_comment: Rgb::new(0x9E, 0x9B, 0x93),
    err_fg: Rgb::new(0xFF, 0x7A, 0x7E),
    edge_fg: Rgb::new(0x72, 0x71, 0x69),
    rule_strong: Rgb::new(0x54, 0x54, 0x6D),
    add_fg: Rgb::new(0x98, 0xBB, 0x6C),
    add_bg: Rgb::new(0x22, 0x25, 0x26),
    del_fg: Rgb::new(0xFF, 0x7A, 0x7E),
    del_bg: Rgb::new(0x2B, 0x1C, 0x22),
};

pub const KANAGAWA_LOTUS: Palette = Palette {
    slug: Cow::Borrowed("kanagawa_lotus"),
    dark: false,
    ansi: false,
    doc_bg: Rgb::new(0xF2, 0xEC, 0xBC),
    mantle_bg: Rgb::new(0xE8, 0xE1, 0xB4),
    bar_bg: Rgb::new(0xE0, 0xD9, 0xAC),
    node_bg: Rgb::new(0xE5, 0xDE, 0xA9),
    node_header_bg: Rgb::new(0xDA, 0xD2, 0x9E),
    node_stroke: Rgb::new(0xA0, 0x9C, 0x82),
    container_bg: Rgb::new(0xED, 0xE6, 0xB8),
    container_stroke: Rgb::new(0xC2, 0xBC, 0x98),
    active_row_bg: Rgb::new(0xDA, 0xD3, 0xA4),
    focus_bg: Rgb::new(0xE9, 0xE3, 0xB7),
    code_chip_bg: Rgb::new(0xE3, 0xDD, 0xB4),
    ink_primary: Rgb::new(0x39, 0x38, 0x56),
    ink_secondary: Rgb::new(0x48, 0x48, 0x64),
    ink_muted: Rgb::new(0x4E, 0x4D, 0x63),
    accent: Rgb::new(0x3D, 0x59, 0x8A),
    accent_fill: Rgb::new(0x3D, 0x59, 0x8A),
    accent_on_fill: Rgb::new(0xF9, 0xF6, 0xDF),
    heading_fg: Rgb::new(0x58, 0x3F, 0x7A),
    link_fg: Rgb::new(0x2D, 0x5C, 0x75),
    math_fg: Rgb::new(0x8C, 0x4B, 0x00),
    inline_code_fg: Rgb::new(0x7A, 0x32, 0x52),
    syn_kw: Rgb::new(0x58, 0x3F, 0x7A),
    syn_fn: Rgb::new(0x3D, 0x59, 0x8A),
    syn_str: Rgb::new(0x48, 0x61, 0x2B),
    syn_num: Rgb::new(0x8C, 0x4B, 0x00),
    syn_type: Rgb::new(0x32, 0x5D, 0x73),
    syn_attr: Rgb::new(0x2D, 0x5C, 0x75),
    syn_comment: Rgb::new(0x4E, 0x4D, 0x63),
    err_fg: Rgb::new(0xA3, 0x24, 0x35),
    edge_fg: Rgb::new(0x71, 0x6E, 0x61),
    rule_strong: Rgb::new(0xA0, 0x9C, 0x82),
    add_fg: Rgb::new(0x44, 0x5C, 0x28),
    add_bg: Rgb::new(0xDA, 0xD7, 0xA9),
    del_fg: Rgb::new(0xA3, 0x24, 0x35),
    del_bg: Rgb::new(0xE5, 0xD3, 0xAB),
};

pub const ROSE_PINE: Palette = Palette {
    slug: Cow::Borrowed("rose_pine"),
    dark: true,
    ansi: false,
    doc_bg: Rgb::new(0x19, 0x17, 0x24),
    mantle_bg: Rgb::new(0x1F, 0x1D, 0x2E),
    bar_bg: Rgb::new(0x15, 0x13, 0x20),
    node_bg: Rgb::new(0x26, 0x23, 0x3A),
    node_header_bg: Rgb::new(0x30, 0x2D, 0x48),
    node_stroke: Rgb::new(0x52, 0x4F, 0x67),
    container_bg: Rgb::new(0x1C, 0x1A, 0x29),
    container_stroke: Rgb::new(0x3E, 0x3B, 0x52),
    active_row_bg: Rgb::new(0x2A, 0x27, 0x3F),
    focus_bg: Rgb::new(0x23, 0x21, 0x2E),
    code_chip_bg: Rgb::new(0x29, 0x27, 0x35),
    ink_primary: Rgb::new(0xE0, 0xDE, 0xF4),
    ink_secondary: Rgb::new(0xC5, 0xC2, 0xDF),
    ink_muted: Rgb::new(0x9B, 0x97, 0xB8),
    accent: Rgb::new(0xC4, 0xA7, 0xE7),
    accent_fill: Rgb::new(0x31, 0x74, 0x8F),
    accent_on_fill: Rgb::new(0xF5, 0xF4, 0xFC),
    heading_fg: Rgb::new(0xEB, 0xBC, 0xBA),
    link_fg: Rgb::new(0x9C, 0xCF, 0xD8),
    math_fg: Rgb::new(0xF6, 0xC1, 0x77),
    inline_code_fg: Rgb::new(0xEB, 0xBC, 0xBA),
    syn_kw: Rgb::new(0xC4, 0xA7, 0xE7),
    syn_fn: Rgb::new(0x9C, 0xCF, 0xD8),
    syn_str: Rgb::new(0xF6, 0xC1, 0x77),
    syn_num: Rgb::new(0xF6, 0xC1, 0x77),
    syn_type: Rgb::new(0x9C, 0xCF, 0xD8),
    syn_attr: Rgb::new(0xEB, 0xBC, 0xBA),
    syn_comment: Rgb::new(0x9B, 0x97, 0xB8),
    err_fg: Rgb::new(0xEB, 0x6F, 0x92),
    edge_fg: Rgb::new(0x6E, 0x6A, 0x86),
    rule_strong: Rgb::new(0x52, 0x4F, 0x67),
    add_fg: Rgb::new(0x9C, 0xCF, 0xD8),
    add_bg: Rgb::new(0x2B, 0x2F, 0x3F),
    del_fg: Rgb::new(0xEB, 0x6F, 0x92),
    del_bg: Rgb::new(0x33, 0x25, 0x38),
};

pub const ROSE_PINE_DAWN: Palette = Palette {
    slug: Cow::Borrowed("rose_pine_dawn"),
    dark: false,
    ansi: false,
    doc_bg: Rgb::new(0xFA, 0xF4, 0xED),
    mantle_bg: Rgb::new(0xF2, 0xE9, 0xE1),
    bar_bg: Rgb::new(0xEB, 0xE1, 0xD8),
    node_bg: Rgb::new(0xED, 0xE4, 0xDC),
    node_header_bg: Rgb::new(0xE4, 0xDA, 0xD1),
    node_stroke: Rgb::new(0x98, 0x93, 0xA5),
    container_bg: Rgb::new(0xF5, 0xEE, 0xE7),
    container_stroke: Rgb::new(0xC7, 0xC1, 0xC8),
    active_row_bg: Rgb::new(0xE4, 0xDB, 0xD3),
    focus_bg: Rgb::new(0xF1, 0xEB, 0xE6),
    code_chip_bg: Rgb::new(0xEC, 0xE6, 0xE1),
    ink_primary: Rgb::new(0x46, 0x42, 0x61),
    ink_secondary: Rgb::new(0x57, 0x52, 0x79),
    ink_muted: Rgb::new(0x5C, 0x57, 0x7A),
    accent: Rgb::new(0x28, 0x69, 0x83),
    accent_fill: Rgb::new(0x28, 0x69, 0x83),
    accent_on_fill: Rgb::new(0xFF, 0xFA, 0xF3),
    heading_fg: Rgb::new(0x94, 0x46, 0x5B),
    link_fg: Rgb::new(0x28, 0x69, 0x83),
    math_fg: Rgb::new(0x91, 0x59, 0x08),
    inline_code_fg: Rgb::new(0x94, 0x46, 0x5B),
    syn_kw: Rgb::new(0x6E, 0x54, 0x8A),
    syn_fn: Rgb::new(0x28, 0x69, 0x83),
    syn_str: Rgb::new(0x2A, 0x6B, 0x60),
    syn_num: Rgb::new(0x91, 0x59, 0x08),
    syn_type: Rgb::new(0x28, 0x69, 0x83),
    syn_attr: Rgb::new(0x94, 0x46, 0x5B),
    syn_comment: Rgb::new(0x5C, 0x57, 0x7A),
    err_fg: Rgb::new(0x9E, 0x42, 0x5B),
    edge_fg: Rgb::new(0x79, 0x75, 0x93),
    rule_strong: Rgb::new(0x98, 0x93, 0xA5),
    add_fg: Rgb::new(0x21, 0x60, 0x6B),
    add_bg: Rgb::new(0xE2, 0xE0, 0xDA),
    del_fg: Rgb::new(0x9E, 0x42, 0x5B),
    del_bg: Rgb::new(0xEC, 0xDC, 0xD7),
};

pub const ANSI_THEME: Palette = Palette {
    slug: Cow::Borrowed("ansi"),
    dark: true,
    ansi: true,
    doc_bg: CATPPUCCIN_MOCHA.doc_bg,
    mantle_bg: CATPPUCCIN_MOCHA.mantle_bg,
    bar_bg: CATPPUCCIN_MOCHA.bar_bg,
    node_bg: CATPPUCCIN_MOCHA.node_bg,
    node_header_bg: CATPPUCCIN_MOCHA.node_header_bg,
    node_stroke: CATPPUCCIN_MOCHA.node_stroke,
    container_bg: CATPPUCCIN_MOCHA.container_bg,
    container_stroke: CATPPUCCIN_MOCHA.container_stroke,
    active_row_bg: CATPPUCCIN_MOCHA.active_row_bg,
    focus_bg: CATPPUCCIN_MOCHA.focus_bg,
    code_chip_bg: CATPPUCCIN_MOCHA.code_chip_bg,
    ink_primary: CATPPUCCIN_MOCHA.ink_primary,
    ink_secondary: CATPPUCCIN_MOCHA.ink_secondary,
    ink_muted: CATPPUCCIN_MOCHA.ink_muted,
    accent: CATPPUCCIN_MOCHA.accent,
    accent_fill: CATPPUCCIN_MOCHA.accent_fill,
    accent_on_fill: CATPPUCCIN_MOCHA.accent_on_fill,
    heading_fg: CATPPUCCIN_MOCHA.heading_fg,
    link_fg: CATPPUCCIN_MOCHA.link_fg,
    math_fg: CATPPUCCIN_MOCHA.math_fg,
    inline_code_fg: CATPPUCCIN_MOCHA.inline_code_fg,
    syn_kw: CATPPUCCIN_MOCHA.syn_kw,
    syn_fn: CATPPUCCIN_MOCHA.syn_fn,
    syn_str: CATPPUCCIN_MOCHA.syn_str,
    syn_num: CATPPUCCIN_MOCHA.syn_num,
    syn_type: CATPPUCCIN_MOCHA.syn_type,
    syn_attr: CATPPUCCIN_MOCHA.syn_attr,
    syn_comment: CATPPUCCIN_MOCHA.syn_comment,
    err_fg: CATPPUCCIN_MOCHA.err_fg,
    edge_fg: CATPPUCCIN_MOCHA.edge_fg,
    rule_strong: CATPPUCCIN_MOCHA.rule_strong,
    add_fg: CATPPUCCIN_MOCHA.add_fg,
    add_bg: CATPPUCCIN_MOCHA.add_bg,
    del_fg: CATPPUCCIN_MOCHA.del_fg,
    del_bg: CATPPUCCIN_MOCHA.del_bg,
};

pub const THEME_FAMILIES: [(&str, &str, &str, &str); 5] = [
    (
        "catppuccin",
        "Catppuccin",
        "catppuccin_mocha",
        "catppuccin_latte",
    ),
    (
        "tokyonight",
        "Tokyo Night",
        "tokyonight_night",
        "tokyonight_day",
    ),
    (
        "gruvbox",
        "Gruvbox",
        "gruvbox_dark_medium",
        "gruvbox_light_medium",
    ),
    ("kanagawa", "Kanagawa", "kanagawa_wave", "kanagawa_lotus"),
    ("rosepine", "Rosé Pine", "rose_pine", "rose_pine_dawn"),
];

pub fn custom_theme_toml_for_palette(base: &Palette) -> String {
    let inherits = if base.ansi || base.slug.ends_with(".toml") {
        "catppuccin_mocha"
    } else {
        base.slug.as_ref()
    };
    let doc_bg = base.doc_bg.to_hex();
    let mantle = base.mantle_bg.to_hex();
    let fg = base.ink_primary.to_hex();
    let accent = base.accent.to_hex();
    let heading = base.heading_fg.to_hex();
    let link = base.link_fg.to_hex();
    let keyword = base.syn_kw.to_hex();
    let constant = base.math_fg.to_hex();
    hortus_config::custom_theme_template(
        inherits,
        &[
            ("bg", &doc_bg),
            ("mantle", &mantle),
            ("fg", &fg),
            ("accent", &accent),
            ("heading", &heading),
            ("link", &link),
            ("keyword", &keyword),
            ("constant", &constant),
        ],
    )
}

pub const BUILTIN_PRESETS: [&Palette; 10] = [
    &CATPPUCCIN_MOCHA,
    &CATPPUCCIN_LATTE,
    &TOKYONIGHT_NIGHT,
    &TOKYONIGHT_DAY,
    &GRUVBOX_DARK_MEDIUM,
    &GRUVBOX_LIGHT_MEDIUM,
    &KANAGAWA_WAVE,
    &KANAGAWA_LOTUS,
    &ROSE_PINE,
    &ROSE_PINE_DAWN,
];

impl Default for Palette {
    fn default() -> Self {
        CATPPUCCIN_MOCHA.clone()
    }
}

pub fn preset_by_slug(slug: &str) -> Option<Palette> {
    let normalized = slug.trim().to_ascii_lowercase().replace('-', "_");
    match normalized.as_str() {
        "catppuccin_mocha" => Some(CATPPUCCIN_MOCHA.clone()),
        "catppuccin_latte" => Some(CATPPUCCIN_LATTE.clone()),
        "tokyonight_night" => Some(TOKYONIGHT_NIGHT.clone()),
        "tokyonight_day" => Some(TOKYONIGHT_DAY.clone()),
        "gruvbox_dark_medium" => Some(GRUVBOX_DARK_MEDIUM.clone()),
        "gruvbox_light_medium" => Some(GRUVBOX_LIGHT_MEDIUM.clone()),
        "kanagawa_wave" => Some(KANAGAWA_WAVE.clone()),
        "kanagawa_lotus" => Some(KANAGAWA_LOTUS.clone()),
        "rose_pine" => Some(ROSE_PINE.clone()),
        "rose_pine_dawn" => Some(ROSE_PINE_DAWN.clone()),
        "ansi" => Some(ANSI_THEME.clone()),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct ThemeResolution {
    pub palette: Palette,
    pub warning: Option<String>,
}

/// Resolves the active theme following priority: `--theme` > `config.toml [tui].theme` > `catppuccin_mocha`.
pub fn resolve_theme_from_env(explicit: Option<&str>) -> ThemeResolution {
    let config_dir = Directories::resolve_from_env().ok().map(|d| d.config);
    resolve_theme(explicit, config_dir.as_deref())
}

/// Resolves the active theme against an explicit config directory (safe for isolated tests).
pub fn resolve_theme(explicit: Option<&str>, config_dir: Option<&Path>) -> ThemeResolution {
    let mut warnings = Vec::new();
    let requested = if let Some(cli_theme) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        Some(cli_theme.to_owned())
    } else if let Some(dir) = config_dir {
        match read_tui_theme_from_config(dir) {
            Ok(val) => val,
            Err(err) => {
                warnings.push(format!("config theme ignored: {err}"));
                None
            }
        }
    } else {
        None
    };

    let Some(name) = requested else {
        return ThemeResolution {
            palette: CATPPUCCIN_MOCHA.clone(),
            warning: join_warnings(warnings),
        };
    };

    if let Some(preset) = preset_by_slug(&name) {
        return ThemeResolution {
            palette: preset,
            warning: join_warnings(warnings),
        };
    }

    let Some(dir) = config_dir else {
        warnings.push(format!(
            "unknown theme {name}; falling back to catppuccin_mocha"
        ));
        return ThemeResolution {
            palette: CATPPUCCIN_MOCHA.clone(),
            warning: join_warnings(warnings),
        };
    };

    match load_custom_theme(dir, &name) {
        Ok((palette, mut warn)) => {
            if let Some(w) = warn.take() {
                warnings.push(w);
            }
            ThemeResolution {
                palette,
                warning: join_warnings(warnings),
            }
        }
        Err(err) => {
            warnings.push(format!("{err}; falling back to catppuccin_mocha"));
            ThemeResolution {
                palette: CATPPUCCIN_MOCHA.clone(),
                warning: join_warnings(warnings),
            }
        }
    }
}

/// Loads a Helix-compatible custom theme from `<config_dir>/themes/<name>.toml`.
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

    let path = config_dir.join("themes").join(format!("{stem}.toml"));
    let file = read_tui_theme_file(&path)?;
    let mut warnings = file.warnings;

    let mut palette = if let Some(inherits) = file.inherits.as_deref() {
        if let Some(base) = preset_by_slug(inherits) {
            base
        } else {
            warnings.push(format!(
                "unknown inherits preset {inherits}; using catppuccin_mocha"
            ));
            CATPPUCCIN_MOCHA.clone()
        }
    } else {
        CATPPUCCIN_MOCHA.clone()
    };

    palette.ansi = false;
    palette.slug = Cow::Owned(format!("{stem}.toml"));

    let mut named_colors: HashMap<String, Rgb> = HashMap::new();
    for (key, raw) in &file.palette {
        match parse_css_rgb(raw) {
            Some(rgb) => {
                named_colors.insert(key.clone(), rgb);
            }
            None => warnings.push(format!("invalid color {raw:?} for palette.{key}")),
        }
    }

    let resolve_color = |raw: &str, warnings: &mut Vec<String>, label: &str| -> Option<Rgb> {
        if let Some(&rgb) = named_colors.get(raw) {
            return Some(rgb);
        }
        match parse_css_rgb(raw) {
            Some(rgb) => Some(rgb),
            None => {
                warnings.push(format!("invalid color reference {raw:?} for {label}"));
                None
            }
        }
    };

    let mut doc_bg_changed = false;
    let mut mantle_bg_changed = false;
    let mut bar_bg_set = false;
    let mut ink_changed = false;
    let mut selection_bg_set = false;

    for (key, val) in &file.styles {
        let (fg_ref, bg_ref) = match val {
            TuiThemeValue::Color(c) => (Some(c.as_str()), None),
            TuiThemeValue::Style { fg, bg, .. } => (fg.as_deref(), bg.as_deref()),
        };

        match key.as_str() {
            "ui.background" => {
                if let Some(r) =
                    bg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.background.bg"))
                {
                    palette.doc_bg = r;
                    doc_bg_changed = true;
                }
                if let Some(r) =
                    fg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.background.fg"))
                {
                    palette.ink_primary = r;
                    ink_changed = true;
                }
            }
            "ui.panel" => {
                if let Some(r) = bg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.panel.bg"))
                {
                    palette.mantle_bg = r;
                    mantle_bg_changed = true;
                }
            }
            "ui.statusline" => {
                if let Some(r) =
                    bg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.statusline.bg"))
                {
                    palette.bar_bg = r;
                    bar_bg_set = true;
                }
            }
            "ui.text" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.text")) {
                    palette.ink_primary = r;
                    ink_changed = true;
                }
            }
            "ui.text.focus" => {
                if let Some(r) =
                    fg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.text.focus"))
                {
                    palette.ink_secondary = r;
                }
            }
            "ui.text.inactive" => {
                if let Some(r) =
                    fg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.text.inactive"))
                {
                    palette.ink_muted = r;
                    palette.syn_comment = r;
                }
            }
            "ui.selection" => {
                if let Some(r) =
                    fg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.selection.fg"))
                {
                    palette.accent = r;
                }
                if let Some(r) =
                    bg_ref.and_then(|c| resolve_color(c, &mut warnings, "ui.selection.bg"))
                {
                    palette.active_row_bg = r;
                    palette.focus_bg = palette.doc_bg.mix(r, 0.72);
                    selection_bg_set = true;
                }
            }
            "markup.heading" => {
                if let Some(r) =
                    fg_ref.and_then(|c| resolve_color(c, &mut warnings, "markup.heading"))
                {
                    palette.heading_fg = r;
                }
            }
            "markup.link.url" | "markup.link.text" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, key)) {
                    palette.link_fg = r;
                }
            }
            "markup.raw" | "markup.raw.inline" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, key)) {
                    palette.inline_code_fg = r;
                }
            }
            "keyword" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "keyword")) {
                    palette.syn_kw = r;
                }
            }
            "function" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "function")) {
                    palette.syn_fn = r;
                }
            }
            "string" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "string")) {
                    palette.syn_str = r;
                }
            }
            "constant.numeric" | "constant" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, key)) {
                    palette.math_fg = r;
                    palette.syn_num = r;
                }
            }
            "type" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "type")) {
                    palette.syn_type = r;
                }
            }
            "attribute" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "attribute")) {
                    palette.syn_attr = r;
                }
            }
            "comment" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, "comment")) {
                    palette.syn_comment = r;
                }
            }
            "error" | "diagnostic.error" => {
                if let Some(r) = fg_ref.and_then(|c| resolve_color(c, &mut warnings, key)) {
                    palette.err_fg = r;
                }
            }
            _ => {}
        }
    }

    if doc_bg_changed {
        palette.dark = palette.doc_bg.relative_luminance() < 0.45;
    }
    if mantle_bg_changed && !bar_bg_set {
        let anchor = if palette.dark {
            Rgb::new(0, 0, 0)
        } else {
            Rgb::new(0x40, 0x40, 0x40)
        };
        palette.bar_bg = palette
            .mantle_bg
            .mix(anchor, if palette.dark { 0.16 } else { 0.06 });
    }
    if doc_bg_changed || ink_changed {
        palette.node_bg = palette
            .doc_bg
            .mix(palette.ink_primary, if palette.dark { 0.08 } else { 0.05 });
        palette.node_header_bg = palette
            .doc_bg
            .mix(palette.ink_primary, if palette.dark { 0.13 } else { 0.09 });
        palette.container_bg = palette.doc_bg.mix(palette.mantle_bg, 0.5);
        palette.code_chip_bg = palette.doc_bg.mix(palette.ink_primary, 0.08);
        palette.node_stroke = palette.doc_bg.mix(palette.ink_primary, 0.24);
        palette.container_stroke = palette.doc_bg.mix(palette.ink_primary, 0.16);
        palette.rule_strong = palette.doc_bg.mix(palette.ink_primary, 0.22);
        palette.edge_fg = palette.doc_bg.mix(palette.ink_primary, 0.52);
        if !selection_bg_set {
            palette.focus_bg = palette.doc_bg.mix(palette.ink_primary, 0.05);
            palette.active_row_bg = palette.doc_bg.mix(palette.ink_primary, 0.10);
        }
    }

    Ok((palette, join_warnings(warnings)))
}

fn parse_css_rgb(raw: &str) -> Option<Rgb> {
    let color = csscolorparser::parse(raw.trim()).ok()?;
    let [r, g, b, _] = color.to_rgba8();
    Some(Rgb::new(r, g, b))
}

fn join_warnings(warnings: Vec<String>) -> Option<String> {
    (!warnings.is_empty()).then(|| warnings.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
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
                    "{} {label} contrast on doc_bg too low: {on_doc:.2}",
                    preset.slug
                );
                assert!(
                    on_mantle >= 4.5,
                    "{} {label} contrast on mantle_bg too low: {on_mantle:.2}",
                    preset.slug
                );
            }
        }
    }

    #[test]
    fn ansi_theme_uses_native_ansi_colors_without_rgb_overrides() {
        let res = resolve_theme(Some("ansi"), None);
        let p = &res.palette;
        assert_eq!(p.slug, "ansi");
        assert!(p.ansi);
        assert_eq!(p.doc_bg_color(), RgbColor::Reset);
        assert_eq!(p.mantle_bg_color(), RgbColor::Reset);
        assert_eq!(p.bar_bg_color(), RgbColor::Reset);
        assert_eq!(p.ink_primary_color(), RgbColor::Reset);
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
                "ansi theme leaked RGB color: {c:?}"
            );
        }
    }

    #[test]
    fn custom_theme_loads_from_isolated_config_dir_and_handles_corrupt_toml() {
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
        assert!(from_cfg.warning.is_none(), "{:?}", from_cfg.warning);
        assert_eq!(from_cfg.palette.slug, "custom.toml");
        assert_eq!(from_cfg.palette.doc_bg, Rgb::new(0x14, 0x20, 0x28));
        assert_eq!(from_cfg.palette.mantle_bg, Rgb::new(0x10, 0x18, 0x20));
        assert_eq!(from_cfg.palette.ink_primary, Rgb::new(0xE6, 0xED, 0xF3));
        assert_eq!(from_cfg.palette.accent, Rgb::new(0x58, 0xA6, 0xFF));
        assert_eq!(from_cfg.palette.heading_fg, Rgb::new(0xD2, 0xA8, 0xFF));
        assert_eq!(from_cfg.palette.link_fg, Rgb::new(0x79, 0xC0, 0xFF));
        assert_eq!(from_cfg.palette.syn_kw, Rgb::new(0xFF, 0x7B, 0x72));
        assert_eq!(from_cfg.palette.syn_fn, Rgb::new(0x79, 0xC0, 0xFF));
        assert_eq!(from_cfg.palette.syn_str, Rgb::new(0xA5, 0xD6, 0xFF));
        assert_eq!(from_cfg.palette.math_fg, Rgb::new(0xFF, 0xA6, 0x57));
        assert_ne!(
            from_cfg.palette.cache_fingerprint(),
            KANAGAWA_WAVE.cache_fingerprint()
        );

        // Path form "themes/custom.toml" works too.
        let by_path = resolve_theme(Some("themes/custom.toml"), Some(dir.path()));
        assert_eq!(by_path.palette.slug, "custom.toml");
        assert_eq!(by_path.palette.doc_bg, from_cfg.palette.doc_bg);

        // CLI override beats config.toml.
        let override_res = resolve_theme(Some("gruvbox_light_medium"), Some(dir.path()));
        assert_eq!(override_res.palette.slug, "gruvbox_light_medium");

        // Corrupt TOML falls back cleanly without panicking.
        fs::write(themes_dir.join("broken.toml"), "inherits = [invalid").unwrap();
        let broken = resolve_theme(Some("broken"), Some(dir.path()));
        assert_eq!(broken.palette.slug, "catppuccin_mocha");
        assert!(broken.warning.is_some());

        // Path traversal is rejected cleanly.
        let traversal = resolve_theme(Some("../secret"), Some(dir.path()));
        assert_eq!(traversal.palette.slug, "catppuccin_mocha");
        assert!(traversal.warning.is_some());

        // Directories::from_lookup respects HORTUS_CONFIG_DIR.
        let dirs = Directories::resolve_from_lookup(|key| match key {
            "HOME" => Some("/nonexistent-home".into()),
            "HORTUS_CONFIG_DIR" => Some(dir.path().to_path_buf()),
            _ => None,
        })
        .unwrap();
        assert_eq!(dirs.config, dir.path());
    }
}
