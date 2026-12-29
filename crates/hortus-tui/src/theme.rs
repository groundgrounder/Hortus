// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Theme tokens shared by terminal cells and pure-Rust diagram/math rasterizers.

use ratatui_core::style::Color as RgbColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub slug: &'static str,
    pub dark: bool,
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
    pub err_fg: Rgb,
    pub edge_fg: Rgb,
    pub rule_strong: Rgb,
}

pub const CATPPUCCIN_MOCHA: Palette = Palette {
    slug: "catppuccin_mocha",
    dark: true,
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
    err_fg: Rgb::new(0xF3, 0x8B, 0xA8),
    edge_fg: Rgb::new(0x7F, 0x84, 0x9C),
    rule_strong: Rgb::new(0x45, 0x47, 0x5A),
};

impl Default for Palette {
    fn default() -> Self {
        CATPPUCCIN_MOCHA
    }
}
