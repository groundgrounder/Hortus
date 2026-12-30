// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Terminal capability selection and Kitty graphics / `OSC 66` encoders.

pub mod kitty;

pub use kitty::{
    PLACEHOLDER_CHAR, ROWCOLUMN_DIACRITICS, diacritic_for, encode_image_upload,
    encode_osc66_heading, encode_placeholder_slice, encode_virtual_delete,
    encode_virtual_placement, image_id_fg, placeholder_symbol, placement_id_underline,
};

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
    detect_kitty_with(|k| std::env::var(k).ok())
}

pub fn detect_kitty_with(lookup: impl Fn(&str) -> Option<String>) -> Proto {
    if (lookup("SSH_TTY").is_some() || lookup("SSH_CONNECTION").is_some())
        && lookup("KITTY_WINDOW_ID").is_none()
        && !lookup("TERM_PROGRAM")
            .is_some_and(|v| v.eq_ignore_ascii_case("ghostty") || v.eq_ignore_ascii_case("wezterm"))
    {
        return Proto::Ascii;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn env_detection_handles_kitty_ghostty_wezterm_and_ssh() {
        let with = |pairs: &[(&str, &str)]| {
            let map: HashMap<String, String> = pairs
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
}
