// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared grapheme-aware single-line input with horizontal scrolling, masking, paste sanitization,
//! and draft rollback (`Esc` restores the pre-edit snapshot without committing).

use crate::doc::{next_grapheme_boundary, prev_grapheme_boundary, snap_to_grapheme_boundary};
use crate::ui::text_wrap::window_slice;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_core::buffer::Buffer;
use ratatui_core::style::{Color, Style};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

pub fn has_shortcut_modifier(mods: KeyModifiers) -> bool {
    mods.intersects(
        KeyModifiers::CONTROL
            | KeyModifiers::ALT
            | KeyModifiers::SUPER
            | KeyModifiers::HYPER
            | KeyModifiers::META,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputAction {
    Ignored,
    Changed,
    Submit,
    Cancel,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SingleLineInput {
    value: String,
    cursor: usize,
    backup: Option<String>,
}

impl SingleLineInput {
    pub fn new(initial: impl Into<String>) -> Self {
        let mut s = Self::default();
        s.set(initial.into());
        s
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set(&mut self, value: impl Into<String>) {
        self.value = sanitize_single_line(&value.into());
        self.cursor = self.value.len();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    pub fn begin_edit(&mut self) {
        self.backup = Some(self.value.clone());
        self.cursor = self.value.len();
    }

    pub fn commit_edit(&mut self) {
        self.backup = None;
    }

    pub fn rollback_edit(&mut self) {
        if let Some(prev) = self.backup.take() {
            self.value = prev;
            self.cursor = self.value.len();
        }
    }

    pub fn insert_str(&mut self, raw: &str) -> bool {
        let clean = sanitize_single_line(raw);
        if clean.is_empty() {
            return false;
        }
        let pos = self.snap_cursor();
        self.value.insert_str(pos, &clean);
        self.cursor = pos + clean.len();
        true
    }

    pub fn insert_char(&mut self, ch: char) -> bool {
        if is_c0_or_c1_control(ch) || is_private_use(ch) {
            return false;
        }
        let mut buf = [0u8; 4];
        self.insert_str(ch.encode_utf8(&mut buf))
    }

    pub fn move_left(&mut self) {
        let pos = self.snap_cursor();
        self.cursor = prev_grapheme_boundary(&self.value, pos);
    }

    pub fn move_right(&mut self) {
        let pos = self.snap_cursor();
        if pos >= self.value.len() {
            return;
        }
        self.cursor = next_grapheme_boundary(&self.value, pos);
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.value.len();
    }

    pub fn backspace(&mut self) -> bool {
        let pos = self.snap_cursor();
        if pos == 0 {
            return false;
        }
        let prev = prev_grapheme_boundary(&self.value, pos);
        self.value.drain(prev..pos);
        self.cursor = prev;
        true
    }

    pub fn delete(&mut self) -> bool {
        let pos = self.snap_cursor();
        if pos >= self.value.len() {
            return false;
        }
        let next = next_grapheme_boundary(&self.value, pos);
        self.value.drain(pos..next);
        self.cursor = pos;
        true
    }

    pub fn kill_to_start(&mut self) -> bool {
        let pos = self.snap_cursor();
        if pos == 0 {
            return false;
        }
        self.value.drain(..pos);
        self.cursor = 0;
        true
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> InputAction {
        if key.kind == crossterm::event::KeyEventKind::Release {
            return InputAction::Ignored;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shortcut = has_shortcut_modifier(key.modifiers);
        match key.code {
            KeyCode::Esc => InputAction::Cancel,
            KeyCode::Enter if !shortcut => InputAction::Submit,
            KeyCode::Left => {
                self.move_left();
                InputAction::Ignored
            }
            KeyCode::Right => {
                self.move_right();
                InputAction::Ignored
            }
            KeyCode::Home => {
                self.move_home();
                InputAction::Ignored
            }
            KeyCode::End => {
                self.move_end();
                InputAction::Ignored
            }
            KeyCode::Backspace => {
                if self.backspace() {
                    InputAction::Changed
                } else {
                    InputAction::Ignored
                }
            }
            KeyCode::Delete => {
                if self.delete() {
                    InputAction::Changed
                } else {
                    InputAction::Ignored
                }
            }
            KeyCode::Char('u') if ctrl => {
                if self.kill_to_start() {
                    InputAction::Changed
                } else {
                    InputAction::Ignored
                }
            }
            KeyCode::Char(ch) if !shortcut => {
                if self.insert_char(ch) {
                    InputAction::Changed
                } else {
                    InputAction::Ignored
                }
            }
            _ => InputAction::Ignored,
        }
    }

    /// Returns `(visible_text, cursor_col_offset)` scrolled to keep the caret within `max_width`.
    pub fn viewport(&self, max_width: usize, masked: bool) -> (Cow<'_, str>, usize) {
        if masked {
            let graphemes: Vec<(usize, &str)> = self.value.grapheme_indices(true).collect();
            let caret_g = graphemes
                .iter()
                .take_while(|(b, _)| *b < self.cursor)
                .count();
            let total = graphemes.len();
            let limit = max_width.max(1);
            let mut start = caret_g.saturating_sub(limit.saturating_sub(1));
            let visible_count = total.min(limit);
            if start + visible_count > total {
                start = total.saturating_sub(visible_count);
            }
            let count = (total - start).min(limit);
            let caret_col = caret_g.saturating_sub(start).min(limit.saturating_sub(1));
            (Cow::Owned("•".repeat(count)), caret_col)
        } else {
            let (slice, col) = window_slice(&self.value, self.cursor, max_width);
            (Cow::Borrowed(slice), col)
        }
    }

    fn snap_cursor(&self) -> usize {
        snap_to_grapheme_boundary(&self.value, self.cursor)
    }
}

pub(crate) struct SingleLineInputView<'a> {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub input: &'a SingleLineInput,
    pub placeholder: &'a str,
    pub masked: bool,
    pub show_cursor: bool,
    pub text_style: Style,
    pub placeholder_style: Style,
    pub rule_color: Option<Color>,
    pub bg: Color,
}

/// Shared renderer for all single-line inputs (placeholder, masking/scrolling, optional bottom rule,
/// and clamped hardware cursor coordinates).
pub(crate) fn render_single_line_input(
    buf: &mut Buffer,
    view: SingleLineInputView<'_>,
) -> Option<(u16, u16)> {
    let right = view.x.saturating_add(view.width);
    let cursor = if view.width > 0 {
        if view.input.is_empty() {
            crate::ui::put_str(
                buf,
                view.x,
                view.y,
                right,
                view.placeholder,
                view.placeholder_style,
            );
            view.show_cursor
                .then_some((view.x.min(right.saturating_sub(1)), view.y))
        } else {
            let (vis, caret_col) = view.input.viewport(view.width as usize, view.masked);
            crate::ui::put_str(buf, view.x, view.y, right, &vis, view.text_style);
            view.show_cursor.then_some((
                view.x
                    .saturating_add(caret_col as u16)
                    .min(right.saturating_sub(1)),
                view.y,
            ))
        }
    } else {
        view.show_cursor.then_some((view.x, view.y))
    };
    if let Some(rule_color) = view.rule_color {
        crate::ui::draw_hrule(buf, view.x, view.y + 1, view.width, rule_color, view.bg);
    }
    cursor
}

/// Returns `true` for C0/C1 control characters (`U+0000..=U+001F`, `U+007F..=U+009F`).
pub fn is_c0_or_c1_control(ch: char) -> bool {
    ch.is_control()
}

/// Returns `true` for Unicode Private Use Area codepoints (BMP, Plane 15, and Plane 16).
pub fn is_private_use(ch: char) -> bool {
    matches!(
        ch as u32,
        0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD
    )
}

pub fn sanitize_single_line(raw: &str) -> String {
    raw.chars()
        .filter(|&ch| !is_c0_or_c1_control(ch) && !is_private_use(ch))
        .collect()
}

/// Normalizes CRLF/CR to LF, keeps `\n` and `\t`, and strips C0/C1 controls and PUA codepoints.
pub fn sanitize_doc_text(raw: &str) -> String {
    let normalized = if raw.contains('\r') {
        std::borrow::Cow::Owned(raw.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(raw)
    };
    normalized
        .chars()
        .filter(|&ch| {
            matches!(ch, '\n' | '\t') || (!is_c0_or_c1_control(ch) && !is_private_use(ch))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_cjk_emoji_mid_string_edit_scroll_paste_and_rollback() {
        let mut input = SingleLineInput::new("你好世界");
        input.move_left();
        input.move_left();
        input.insert_str("🚀\r\n!");
        assert_eq!(input.as_str(), "你好🚀!世界");
        input.backspace();
        assert_eq!(input.as_str(), "你好🚀世界");
        input.move_right();
        input.delete();
        assert_eq!(input.as_str(), "你好🚀世");
        input.move_home();
        input.delete();
        assert_eq!(input.as_str(), "好🚀世");

        // Horizontal scroll keeps caret visible when exceeding viewport width.
        let mut long = SingleLineInput::new("https://api.example.com/v1/very/long/endpoint/path");
        let (vis, col) = long.viewport(16, false);
        assert!(col < 16 && vis.len() <= 16);
        long.move_home();
        let (vis_home, col_home) = long.viewport(16, false);
        assert_eq!(col_home, 0);
        assert!(vis_home.starts_with("https://"));

        // Masked viewport respects width and caret offset.
        let masked = SingleLineInput::new("sk-1234567890abcdef");
        let (mvis, mcol) = masked.viewport(8, true);
        assert_eq!(mvis.chars().count(), 8);
        assert!(mcol < 8);

        // Esc rollback restores backup draft without mutating committed value.
        let mut field = SingleLineInput::new("https://saved.example/v1");
        field.begin_edit();
        field.kill_to_start();
        field.insert_str("https://oops.example");
        field.rollback_edit();
        assert_eq!(field.as_str(), "https://saved.example/v1");
    }
}
