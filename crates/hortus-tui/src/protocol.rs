// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Terminal graphics and text-sizing protocol probes and encoders.
//!
//! Supports Kitty Graphics Unicode Placeholders (`U+10EEEE`) for smooth scrolling
//! with partial viewport clipping and `OSC 66` heading sizing.

use base64::Engine as _;
use ratatui_core::style::Color;
use std::fmt::Write as _;

/// Private-use base codepoint for Kitty Graphics Unicode Placeholders.
pub const PLACEHOLDER_CHAR: char = '\u{10EEEE}';

/// Official Kitty row/column combining diacritics table (297 codepoints,
/// matching Kitty's `gen/rowcolumn-diacritics.txt`).
pub const ROWCOLUMN_DIACRITICS: [u32; 297] = [
    0x0305, 0x030D, 0x030E, 0x0310, 0x0312, 0x033D, 0x033E, 0x033F, 0x0346, 0x034A, 0x034B, 0x034C,
    0x0350, 0x0351, 0x0352, 0x0357, 0x035B, 0x0363, 0x0364, 0x0365, 0x0366, 0x0367, 0x0368, 0x0369,
    0x036A, 0x036B, 0x036C, 0x036D, 0x036E, 0x036F, 0x0483, 0x0484, 0x0485, 0x0486, 0x0487, 0x0592,
    0x0593, 0x0594, 0x0595, 0x0597, 0x0598, 0x0599, 0x059C, 0x059D, 0x059E, 0x059F, 0x05A0, 0x05A1,
    0x05A8, 0x05A9, 0x05AB, 0x05AC, 0x05AF, 0x05C4, 0x0610, 0x0611, 0x0612, 0x0613, 0x0614, 0x0615,
    0x0616, 0x0617, 0x0657, 0x0658, 0x0659, 0x065A, 0x065B, 0x065D, 0x065E, 0x06D6, 0x06D7, 0x06D8,
    0x06D9, 0x06DA, 0x06DB, 0x06DC, 0x06DF, 0x06E0, 0x06E1, 0x06E2, 0x06E4, 0x06E7, 0x06E8, 0x06EB,
    0x06EC, 0x0730, 0x0732, 0x0733, 0x0735, 0x0736, 0x073A, 0x073D, 0x073F, 0x0740, 0x0741, 0x0743,
    0x0745, 0x0747, 0x0749, 0x074A, 0x07EB, 0x07EC, 0x07ED, 0x07EE, 0x07EF, 0x07F0, 0x07F1, 0x07F3,
    0x0816, 0x0817, 0x0818, 0x0819, 0x081B, 0x081C, 0x081D, 0x081E, 0x081F, 0x0820, 0x0821, 0x0822,
    0x0823, 0x0825, 0x0826, 0x0827, 0x0829, 0x082A, 0x082B, 0x082C, 0x082D, 0x0951, 0x0953, 0x0954,
    0x0F82, 0x0F83, 0x0F86, 0x0F87, 0x135D, 0x135E, 0x135F, 0x17DD, 0x193A, 0x1A17, 0x1A75, 0x1A76,
    0x1A77, 0x1A78, 0x1A79, 0x1A7A, 0x1A7B, 0x1A7C, 0x1B6B, 0x1B6D, 0x1B6E, 0x1B6F, 0x1B70, 0x1B71,
    0x1B72, 0x1B73, 0x1CD0, 0x1CD1, 0x1CD2, 0x1CDA, 0x1CDB, 0x1CE0, 0x1DC0, 0x1DC1, 0x1DC3, 0x1DC4,
    0x1DC5, 0x1DC6, 0x1DC7, 0x1DC8, 0x1DC9, 0x1DCB, 0x1DCC, 0x1DD1, 0x1DD2, 0x1DD3, 0x1DD4, 0x1DD5,
    0x1DD6, 0x1DD7, 0x1DD8, 0x1DD9, 0x1DDA, 0x1DDB, 0x1DDC, 0x1DDD, 0x1DDE, 0x1DDF, 0x1DE0, 0x1DE1,
    0x1DE2, 0x1DE3, 0x1DE4, 0x1DE5, 0x1DE6, 0x1DFE, 0x20D0, 0x20D1, 0x20D4, 0x20D5, 0x20D6, 0x20D7,
    0x20DB, 0x20DC, 0x20E1, 0x20E7, 0x20E9, 0x20F0, 0x2CEF, 0x2CF0, 0x2CF1, 0x2DE0, 0x2DE1, 0x2DE2,
    0x2DE3, 0x2DE4, 0x2DE5, 0x2DE6, 0x2DE7, 0x2DE8, 0x2DE9, 0x2DEA, 0x2DEB, 0x2DEC, 0x2DED, 0x2DEE,
    0x2DEF, 0x2DF0, 0x2DF1, 0x2DF2, 0x2DF3, 0x2DF4, 0x2DF5, 0x2DF6, 0x2DF7, 0x2DF8, 0x2DF9, 0x2DFA,
    0x2DFB, 0x2DFC, 0x2DFD, 0x2DFE, 0x2DFF, 0xA66F, 0xA67C, 0xA67D, 0xA6F0, 0xA6F1, 0xA8E0, 0xA8E1,
    0xA8E2, 0xA8E3, 0xA8E4, 0xA8E5, 0xA8E6, 0xA8E7, 0xA8E8, 0xA8E9, 0xA8EA, 0xA8EB, 0xA8EC, 0xA8ED,
    0xA8EE, 0xA8EF, 0xA8F0, 0xA8F1, 0xAAB0, 0xAAB2, 0xAAB3, 0xAAB7, 0xAAB8, 0xAABE, 0xAABF, 0xAAC1,
    0xFE20, 0xFE21, 0xFE22, 0xFE23, 0xFE24, 0xFE25, 0xFE26, 0x10A0F, 0x10A38, 0x1D185, 0x1D186,
    0x1D187, 0x1D188, 0x1D189, 0x1D1AA, 0x1D1AB, 0x1D1AC, 0x1D1AD, 0x1D242, 0x1D243, 0x1D244,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProtoArg {
    #[default]
    Auto,
    Kitty,
    Ascii,
}

impl ProtoArg {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "kitty" => Ok(Self::Kitty),
            "ascii" => Ok(Self::Ascii),
            other => Err(format!(
                "invalid --proto value {other}; expected auto, kitty, or ascii"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Kitty,
    Ascii,
}

impl Proto {
    pub fn resolve(arg: ProtoArg) -> Self {
        match arg {
            ProtoArg::Kitty => Self::Kitty,
            ProtoArg::Ascii => Self::Ascii,
            ProtoArg::Auto => detect_kitty_from_env(),
        }
    }

    pub fn supports_images(self) -> bool {
        self == Self::Kitty
    }

    pub fn supports_osc66(self) -> bool {
        self == Self::Kitty
    }
}

pub fn detect_kitty_from_env() -> Proto {
    let lookup = |k: &str| std::env::var(k).ok();
    detect_kitty_with(lookup)
}

pub fn detect_kitty_with(lookup: impl Fn(&str) -> Option<String>) -> Proto {
    if lookup("SSH_TTY").is_some() || lookup("SSH_CONNECTION").is_some() {
        // Only keep Kitty protocol over SSH if explicit Kitty/Ghostty identifiers survived.
        if lookup("KITTY_WINDOW_ID").is_none()
            && !lookup("TERM_PROGRAM").is_some_and(|v| {
                v.eq_ignore_ascii_case("ghostty") || v.eq_ignore_ascii_case("wezterm")
            })
        {
            return Proto::Ascii;
        }
    }
    if lookup("KITTY_WINDOW_ID").is_some_and(|v| !v.is_empty())
        || lookup("GHOSTTY_RESOURCES_DIR").is_some_and(|v| !v.is_empty())
        || lookup("WEZTERM_EXECUTABLE").is_some_and(|v| !v.is_empty())
    {
        return Proto::Kitty;
    }
    if let Some(prog) = lookup("TERM_PROGRAM") {
        let lower = prog.to_ascii_lowercase();
        if lower.contains("ghostty") || lower.contains("kitty") || lower.contains("wezterm") {
            return Proto::Kitty;
        }
    }
    if let Some(term) = lookup("TERM") {
        let lower = term.to_ascii_lowercase();
        if lower.contains("kitty") || lower.contains("ghostty") {
            return Proto::Kitty;
        }
    }
    Proto::Ascii
}

/// Returns the combining diacritic representing a 0-based row or column index.
pub fn diacritic_for(index: usize) -> char {
    let clamped = index.min(ROWCOLUMN_DIACRITICS.len() - 1);
    char::from_u32(ROWCOLUMN_DIACRITICS[clamped]).unwrap()
}

/// Encodes a single cell symbol containing `U+10EEEE` + row + column (+ optional image MSB) diacritics.
pub fn placeholder_symbol(image_id: u32, row: usize, col: usize) -> String {
    let mut s = String::with_capacity(16);
    s.push(PLACEHOLDER_CHAR);
    s.push(diacritic_for(row));
    s.push(diacritic_for(col));
    let msb = ((image_id >> 24) & 0xFF) as usize;
    if msb > 0 {
        s.push(diacritic_for(msb));
    }
    s
}

/// Encodes the lower 24 bits of a Kitty image ID into truecolor foreground RGB.
pub fn image_id_fg(image_id: u32) -> Color {
    Color::Rgb(
        ((image_id >> 16) & 0xFF) as u8,
        ((image_id >> 8) & 0xFF) as u8,
        (image_id & 0xFF) as u8,
    )
}

/// Encodes a Kitty placement ID into underline color RGB.
pub fn placement_id_underline(placement_id: u32) -> Color {
    Color::Rgb(
        ((placement_id >> 16) & 0xFF) as u8,
        ((placement_id >> 8) & 0xFF) as u8,
        (placement_id & 0xFF) as u8,
    )
}

/// Encodes a chunked PNG image transfer (`a=t,f=100`) in quiet mode (`q=2`).
pub fn encode_image_upload(image_id: u32, png_bytes: &[u8]) -> String {
    let id = image_id.max(1);
    let encoded = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    const CHUNK: usize = 4096;
    let mut out = String::with_capacity(encoded.len() + 64);
    if encoded.len() <= CHUNK {
        let _ = write!(out, "\x1b_Ga=t,f=100,i={id},q=2,m=0;{encoded}\x1b\\");
    } else {
        let mut offset = 0;
        let mut first = true;
        while offset < encoded.len() {
            let end = (offset + CHUNK).min(encoded.len());
            let more = u8::from(end < encoded.len());
            let chunk = &encoded[offset..end];
            if first {
                let _ = write!(out, "\x1b_Ga=t,f=100,i={id},q=2,m={more};{chunk}\x1b\\");
                first = false;
            } else {
                let _ = write!(out, "\x1b_Gm={more};{chunk}\x1b\\");
            }
            offset = end;
        }
    }
    out
}

/// Encodes a virtual placement (`a=p,U=1`) binding an image ID and placement ID to a cell grid.
pub fn encode_virtual_placement(image_id: u32, placement_id: u32, cols: u16, rows: u16) -> String {
    let id = image_id.max(1);
    let pid = placement_id.max(1);
    format!("\x1b_Ga=p,U=1,i={id},p={pid},c={cols},r={rows},q=2\x1b\\")
}

/// Encodes chunked PNG upload + virtual placement (`U=1`) sequences in quiet mode (`q=2`).
pub fn encode_virtual_upload(
    image_id: u32,
    placement_id: u32,
    cols: u16,
    rows: u16,
    png_bytes: &[u8],
) -> String {
    let mut out = encode_image_upload(image_id, png_bytes);
    out.push_str(&encode_virtual_placement(
        image_id,
        placement_id,
        cols,
        rows,
    ));
    out
}

/// Deletes a previously uploaded Kitty image by ID.
pub fn encode_virtual_delete(image_id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={image_id},q=2\x1b\\")
}

/// Emits a clipped visible slice of a virtual placement grid at 0-based screen coordinates.
///
/// Only rows in `img_row_start..img_row_end` and cols in `img_col_start..img_col_end`
/// are emitted, preserving exact row/column diacritics when partially scrolled off-screen.
#[allow(clippy::too_many_arguments)]
pub fn encode_placeholder_slice(
    image_id: u32,
    placement_id: u32,
    screen_x: u16,
    screen_y: u16,
    img_row_start: usize,
    img_row_end: usize,
    img_col_start: usize,
    img_col_end: usize,
) -> String {
    if img_row_start >= img_row_end || img_col_start >= img_col_end {
        return String::new();
    }
    let r = (image_id >> 16) & 0xFF;
    let g = (image_id >> 8) & 0xFF;
    let b = image_id & 0xFF;
    let pr = (placement_id >> 16) & 0xFF;
    let pg = (placement_id >> 8) & 0xFF;
    let pb = placement_id & 0xFF;
    let mut out = String::new();
    let _ = write!(out, "\x1b[38;2;{r};{g};{b}m\x1b[58;2;{pr};{pg};{pb}m");
    for (dy, img_row) in (img_row_start..img_row_end).enumerate() {
        let term_row = screen_y as usize + dy + 1;
        let term_col = screen_x as usize + 1;
        let _ = write!(out, "\x1b[{term_row};{term_col}H");
        for img_col in img_col_start..img_col_end {
            out.push_str(&placeholder_symbol(image_id, img_row, img_col));
        }
    }
    out.push_str("\x1b[59m\x1b[39m");
    out
}

/// Encodes an `OSC 66` text-sizing escape sequence for scaled terminal headings.
///
/// The text payload is stripped of control characters and truncated to 4096 bytes per spec.
pub fn encode_osc66_heading(
    scale: u8,
    text: &str,
    screen_row_0: u16,
    screen_col_0: u16,
    fg: crate::theme::Rgb,
    bg: crate::theme::Rgb,
    ansi: bool,
) -> String {
    let clamped_scale = scale.clamp(1, 7);
    let mut sanitized = String::with_capacity(text.len().min(4096));
    for ch in text.chars() {
        if ch.is_control() || ch == ';' {
            sanitized.push(' ');
        } else if sanitized.len() + ch.len_utf8() <= 4096 {
            sanitized.push(ch);
        } else {
            break;
        }
    }
    if ansi {
        format!(
            "\x1b[{};{}H\x1b[1;35m\x1b]66;s={clamped_scale};{sanitized}\x1b\\\x1b[0m",
            screen_row_0 + 1,
            screen_col_0 + 1,
        )
    } else {
        format!(
            "\x1b[{};{}H\x1b[1;38;2;{};{};{};48;2;{};{};{}m\x1b]66;s={clamped_scale};{sanitized}\x1b\\\x1b[0m",
            screen_row_0 + 1,
            screen_col_0 + 1,
            fg.r,
            fg.g,
            fg.b,
            bg.r,
            bg.g,
            bg.b,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_detection_handles_kitty_ghostty_wezterm_and_ssh() {
        let with = |pairs: &[(&str, &str)]| {
            let map: std::collections::HashMap<String, String> = pairs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect();
            detect_kitty_with(|k| map.get(k).cloned())
        };
        assert_eq!(with(&[("TERM_PROGRAM", "ghostty")]), Proto::Kitty);
        assert_eq!(with(&[("KITTY_WINDOW_ID", "7")]), Proto::Kitty);
        assert_eq!(
            with(&[("WEZTERM_EXECUTABLE", "/usr/bin/wezterm")]),
            Proto::Kitty
        );
        assert_eq!(with(&[("TERM", "xterm-256color")]), Proto::Ascii);
        assert_eq!(
            with(&[("SSH_TTY", "/dev/pts/1"), ("TERM", "xterm-256color")]),
            Proto::Ascii
        );
        assert_eq!(
            with(&[("SSH_TTY", "/dev/pts/1"), ("TERM_PROGRAM", "ghostty")]),
            Proto::Kitty
        );
    }

    #[test]
    fn virtual_upload_and_clipped_placeholder_slices_match_spec() {
        let payload = vec![0x89u8; 5000];
        let seq = encode_virtual_upload(42, 3, 20, 6, &payload);
        assert!(seq.contains("\x1b_Ga=t,f=100,i=42,q=2,m=1;"));
        assert!(seq.contains("\x1b_Gm=0;"));
        assert!(seq.ends_with("\x1b_Ga=p,U=1,i=42,p=3,c=20,r=6,q=2\x1b\\"));

        // Crop top half: rows 3..6 of a 6-row image
        let slice = encode_placeholder_slice(42, 3, 2, 0, 3, 6, 0, 4);
        let row3_mark = diacritic_for(3);
        let row0_mark = diacritic_for(0);
        let row2_mark = diacritic_for(2);
        let col0_mark = diacritic_for(0);
        let col3_mark = diacritic_for(3);
        let first_cell = format!("{PLACEHOLDER_CHAR}{row3_mark}{col0_mark}");
        let last_cell = format!("{PLACEHOLDER_CHAR}{row3_mark}{col3_mark}");
        assert!(slice.contains(&first_cell));
        assert!(slice.contains(&last_cell));
        assert!(!slice.contains(&format!("{PLACEHOLDER_CHAR}{row0_mark}{col0_mark}")));
        assert!(!slice.contains(&format!("{PLACEHOLDER_CHAR}{row2_mark}{col0_mark}")));
        assert_eq!(slice.matches(PLACEHOLDER_CHAR).count(), 3 * 4);
        assert_eq!(image_id_fg(0x123456), Color::Rgb(0x12, 0x34, 0x56));
    }

    #[test]
    fn osc66_heading_sanitizes_and_encodes_scale() {
        let seq = encode_osc66_heading(
            2,
            "Title;with\nctrl",
            1,
            2,
            crate::theme::CATPPUCCIN_MOCHA.heading_fg,
            crate::theme::CATPPUCCIN_MOCHA.doc_bg,
            false,
        );
        assert!(seq.contains("\x1b]66;s=2;Title with ctrl\x1b\\"));
    }

    #[test]
    fn diacritics_are_all_unique_valid_chars() {
        let mut seen = std::collections::HashSet::new();
        for cp in ROWCOLUMN_DIACRITICS {
            let ch = char::from_u32(cp).expect("valid char");
            assert!(seen.insert(ch), "duplicate diacritic U+{cp:04X}");
        }
        assert_eq!(seen.len(), 297);
    }
}
