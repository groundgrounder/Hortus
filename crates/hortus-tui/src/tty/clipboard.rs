// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Safe clipboard encoding (`OSC 52` with `tmux` DCS passthrough and 64 KiB cap)
//! plus optional non-blocking Linux `wl-copy` / `xclip` fallback.

use base64::Engine as _;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Maximum UTF-8 byte count sent via `OSC 52` (64 KiB).
pub const MAX_CLIPBOARD_BYTES: usize = 64 * 1024;

/// Truncates `text` cleanly on a UTF-8 character boundary to at most `MAX_CLIPBOARD_BYTES`.
pub fn truncate_clipboard_utf8(text: &str) -> (&str, bool) {
    if text.len() <= MAX_CLIPBOARD_BYTES {
        return (text, false);
    }
    let mut end = MAX_CLIPBOARD_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

/// Returns `true` when running inside a `tmux` session.
pub fn is_in_tmux_from_env() -> bool {
    std::env::var_os("TMUX").is_some_and(|v| !v.is_empty())
}

/// Returns `true` when the terminal likely ignores `OSC 52` (for example bare Linux VT).
pub fn terminal_likely_lacks_osc52() -> bool {
    let term = std::env::var("TERM").unwrap_or_default();
    term.eq_ignore_ascii_case("linux")
}

/// Encodes `text` into an `OSC 52` escape sequence, applying the 64 KiB cap and wrapping in
/// `tmux` DCS passthrough (`\x1bPtmux;...\x1b\\`) with doubled ESC when `in_tmux` is `true`.
pub fn encode_osc52(text: &str, in_tmux: bool) -> (String, bool) {
    let (capped, truncated) = truncate_clipboard_utf8(text);
    let b64 = base64::engine::general_purpose::STANDARD.encode(capped.as_bytes());
    let seq = if in_tmux {
        format!("\x1bPtmux;\x1b\x1b]52;c;{b64}\x07\x1b\\")
    } else {
        format!("\x1b]52;c;{b64}\x07")
    };
    (seq, truncated)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardFallbackResult {
    Copied,
    Unavailable,
    Failed,
}

fn find_in_path(program: &str) -> Option<std::path::PathBuf> {
    let path_env = std::env::var_os("PATH")?;
    std::env::split_paths(&path_env)
        .map(|dir| dir.join(program))
        .find(|cand| hortus_config::is_executable_file(cand))
}

fn pipe_to_command(exe: &Path, args: &[&str], text: &str) -> bool {
    let Ok(mut child) = Command::new(exe)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let Some(mut stdin) = child.stdin.take() else {
        return false;
    };
    let payload = text.as_bytes().to_vec();
    std::thread::Builder::new()
        .name("hortus-tui-clip".into())
        .spawn(move || {
            let _ = stdin.write_all(&payload);
            drop(stdin);
            let _ = child.wait();
        })
        .is_ok()
}

/// Attempts non-blocking copy through Linux `wl-copy` (Wayland) or `xclip` (X11).
pub fn try_linux_clipboard_fallback(text: &str) -> ClipboardFallbackResult {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    let mut attempted = false;
    if has_wayland && let Some(wl_copy) = find_in_path("wl-copy") {
        attempted = true;
        if pipe_to_command(&wl_copy, &[], text) {
            return ClipboardFallbackResult::Copied;
        }
    }
    if has_x11 && let Some(xclip) = find_in_path("xclip") {
        attempted = true;
        if pipe_to_command(&xclip, &["-selection", "clipboard"], text) {
            return ClipboardFallbackResult::Copied;
        }
    }
    if attempted {
        ClipboardFallbackResult::Failed
    } else {
        ClipboardFallbackResult::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_osc52_wraps_tmux_dcs_and_caps_at_64kib_utf8_boundary() {
        let (plain, trunc) = encode_osc52("hello", false);
        assert!(!trunc);
        assert!(plain.starts_with("\x1b]52;c;"));
        assert!(plain.ends_with('\x07'));

        let (tmux, trunc_t) = encode_osc52("hello", true);
        assert!(!trunc_t);
        assert!(tmux.starts_with("\x1bPtmux;\x1b\x1b]52;c;"));
        assert!(tmux.ends_with("\x07\x1b\\"));

        // Build > 64 KiB of 3-byte CJK chars to verify UTF-8 boundary truncation.
        let big = "界".repeat((MAX_CLIPBOARD_BYTES / 3) + 100);
        let (capped, was_trunc) = truncate_clipboard_utf8(&big);
        assert!(was_trunc);
        assert!(capped.len() <= MAX_CLIPBOARD_BYTES);
        assert!(capped.len() % 3 == 0);
        let (_, seq_trunc) = encode_osc52(&big, false);
        assert!(seq_trunc);
    }
}
