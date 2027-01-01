// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Terminal capability selection, cell pixel probing, frame writer, and Kitty encoders.

pub mod clipboard;
pub mod frame_writer;
pub mod image_registry;
pub mod kitty;

pub use clipboard::{
    ClipboardFallbackResult, MAX_CLIPBOARD_BYTES, encode_osc52, is_in_tmux_from_env,
    terminal_likely_lacks_osc52, truncate_clipboard_utf8, try_linux_clipboard_fallback,
};
pub use frame_writer::{FrameCommit, FrameWriter, TerminalGuard};
pub use image_registry::{AssetKind, FrameImageRef, ImageAssetKey, ImageRegistry};
pub use kitty::{
    PLACEHOLDER_CHAR, ROWCOLUMN_DIACRITICS, diacritic_for, encode_image_upload,
    encode_osc66_heading, encode_virtual_delete, encode_virtual_placement, image_id_fg,
    placeholder_symbol, placement_id_underline,
};

pub const SYNC_BEGIN: &str = "\x1b[?2026h";
pub const SYNC_END: &str = "\x1b[?2026l";
pub const ALT_SCREEN_ENTER: &str = "\x1b[?1049h";
pub const ALT_SCREEN_LEAVE: &str = "\x1b[?1049l";
pub const MOUSE_ENABLE: &str = "\x1b[?1000h\x1b[?1006h";
pub const MOUSE_DISABLE: &str = "\x1b[?1006l\x1b[?1000l";
pub const BRACKETED_PASTE_ENABLE: &str = "\x1b[?2004h";
pub const KEYBOARD_ENHANCE_ENABLE: &str = "\x1b[>1u";
pub const KEYBOARD_ENHANCE_DISABLE: &str = "\x1b[<1u";
pub const BRACKETED_PASTE_DISABLE: &str = "\x1b[?2004l";
pub const CURSOR_HIDE: &str = "\x1b[?25l";
pub const CURSOR_SHOW: &str = "\x1b[?25h";
pub const CURSOR_RESET_SHAPE: &str = "\x1b[0 q";
pub const CURSOR_STEADY_BLOCK: &str = "\x1b[2 q";
pub const CURSOR_STEADY_BAR: &str = "\x1b[6 q";
pub const CLEAR_SCREEN_HOME: &str = "\x1b[2J\x1b[H";
pub const SGR_RESET: &str = "\x1b[0m";

/// Hardware cursor style emitted via `DECSCUSR` only when the visible shape changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Bar,
    Block,
}

impl CursorShape {
    pub fn decscusr(self) -> &'static str {
        match self {
            Self::Block => CURSOR_STEADY_BLOCK,
            Self::Bar => CURSOR_STEADY_BAR,
        }
    }
}

/// Pixel dimensions of one terminal cell (default `16x32` for deterministic headless dumps).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellMetrics {
    pub width_px: u32,
    pub height_px: u32,
}

impl CellMetrics {
    pub const DEFAULT: Self = Self {
        width_px: 16,
        height_px: 32,
    };

    /// Computes clamped cell pixel dimensions from raw `TIOCGWINSZ` values.
    ///
    /// Falls back to `16x32` when the terminal reports zero or out-of-range dimensions.
    /// Scales likely 1x logical pixel reports up by `2x` so rendered canvases stay crisp
    /// while preserving the exact cell aspect ratio.
    pub fn from_window_px(width_px: u16, height_px: u16, cols: u16, rows: u16) -> Self {
        if width_px == 0 || height_px == 0 || cols == 0 || rows == 0 {
            return Self::DEFAULT;
        }
        let mut cw = f32::from(width_px) / f32::from(cols);
        let mut ch = f32::from(height_px) / f32::from(rows);
        if !cw.is_finite()
            || !ch.is_finite()
            || !(4.0..=96.0).contains(&cw)
            || !(8.0..=192.0).contains(&ch)
        {
            return Self::DEFAULT;
        }
        if cw < 12.0 && ch < 24.0 {
            cw *= 2.0;
            ch *= 2.0;
        }
        Self {
            width_px: (cw.round() as u32).clamp(8, 64),
            height_px: (ch.round() as u32).clamp(16, 128),
        }
    }
}

impl Default for CellMetrics {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Probes current terminal cell pixel dimensions via `TIOCGWINSZ`.
pub fn probe_cell_metrics() -> CellMetrics {
    match crossterm::terminal::window_size() {
        Ok(ws) => CellMetrics::from_window_px(ws.width, ws.height, ws.columns, ws.rows),
        Err(_) => CellMetrics::DEFAULT,
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalCaps {
    pub proto: Proto,
    pub default_osc66: bool,
    pub kitty_keyboard: bool,
}

pub fn detect_kitty_from_env() -> Proto {
    detect_terminal_caps_from_env().proto
}

pub fn supports_kitty_keyboard_from_env() -> bool {
    detect_terminal_caps_from_env().kitty_keyboard
}

pub fn detect_terminal_caps_from_env() -> TerminalCaps {
    detect_terminal_caps_with(|k| std::env::var(k).ok())
}

pub fn detect_terminal_caps_with(lookup: impl Fn(&str) -> Option<String>) -> TerminalCaps {
    let in_multiplexer = ["TMUX", "STY", "ZELLIJ"]
        .iter()
        .any(|var| lookup(var).is_some_and(|v| !v.is_empty()));
    let term_lower = lookup("TERM")
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_default();
    let term_program_lower = lookup("TERM_PROGRAM")
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_default();
    let is_linux_vt = term_lower == "linux";
    let is_kitty = lookup("KITTY_WINDOW_ID").is_some_and(|v| !v.is_empty())
        || term_program_lower.contains("kitty")
        || term_lower.contains("kitty");
    let is_ghostty_or_wezterm = lookup("GHOSTTY_RESOURCES_DIR").is_some_and(|v| !v.is_empty())
        || lookup("WEZTERM_EXECUTABLE").is_some_and(|v| !v.is_empty())
        || term_program_lower.contains("ghostty")
        || term_program_lower.contains("wezterm")
        || term_lower.contains("ghostty");
    let is_foot = term_lower.contains("foot") || term_program_lower.contains("foot");
    let kitty_keyboard =
        !in_multiplexer && !is_linux_vt && (is_kitty || is_ghostty_or_wezterm || is_foot);

    // Follow no-color.org: a non-empty NO_COLOR disables color-capable auto protocol.
    if lookup("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return TerminalCaps {
            proto: Proto::Ascii,
            default_osc66: false,
            kitty_keyboard,
        };
    }
    // Multiplexers inherit host terminal env vars; fall back cleanly in auto mode.
    if in_multiplexer {
        return TerminalCaps {
            proto: Proto::Ascii,
            default_osc66: false,
            kitty_keyboard: false,
        };
    }
    if (lookup("SSH_TTY").is_some() || lookup("SSH_CONNECTION").is_some())
        && !is_kitty
        && !is_ghostty_or_wezterm
    {
        return TerminalCaps {
            proto: Proto::Ascii,
            default_osc66: false,
            kitty_keyboard,
        };
    }
    if is_kitty {
        TerminalCaps {
            proto: Proto::Kitty,
            default_osc66: true,
            kitty_keyboard,
        }
    } else if is_ghostty_or_wezterm {
        TerminalCaps {
            proto: Proto::Kitty,
            default_osc66: false,
            kitty_keyboard,
        }
    } else {
        TerminalCaps {
            proto: Proto::Ascii,
            default_osc66: false,
            kitty_keyboard,
        }
    }
}

pub fn detect_kitty_with(lookup: impl Fn(&str) -> Option<String>) -> Proto {
    detect_terminal_caps_with(lookup).proto
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn env_detection_handles_kitty_ghostty_wezterm_and_ssh() {
        let caps = |pairs: &[(&str, &str)]| {
            let map: HashMap<String, String> = pairs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect();
            detect_terminal_caps_with(|k| map.get(k).cloned())
        };
        assert_eq!(
            caps(&[("TERM_PROGRAM", "ghostty")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("GHOSTTY_RESOURCES_DIR", "/Applications/Ghostty.app")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("KITTY_WINDOW_ID", "7")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: true,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("TERM", "xterm-kitty")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: true,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("WEZTERM_EXECUTABLE", "/usr/bin/wezterm")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("TERM", "foot")]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("TERM", "xterm-256color")]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: false,
            }
        );
        assert_eq!(
            caps(&[
                ("TERM", "xterm-kitty"),
                ("TMUX", "/tmp/tmux-1000/default,1,0")
            ]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: false,
            }
        );
        assert_eq!(
            caps(&[("TERM", "linux")]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: false,
            }
        );
        assert_eq!(
            caps(&[("SSH_TTY", "/dev/pts/1"), ("TERM", "xterm-256color")]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: false,
            }
        );
        assert_eq!(
            caps(&[("SSH_TTY", "/dev/pts/1"), ("TERM_PROGRAM", "ghostty")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("TERM_PROGRAM", "ghostty"), ("NO_COLOR", "1")]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("KITTY_WINDOW_ID", "7"), ("NO_COLOR", "1")]),
            TerminalCaps {
                proto: Proto::Ascii,
                default_osc66: false,
                kitty_keyboard: true,
            }
        );
        assert_eq!(
            caps(&[("KITTY_WINDOW_ID", "7"), ("NO_COLOR", "")]),
            TerminalCaps {
                proto: Proto::Kitty,
                default_osc66: true,
                kitty_keyboard: true,
            }
        );
    }
}
