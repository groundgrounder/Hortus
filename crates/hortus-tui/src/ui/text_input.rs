// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared grapheme-aware single-line input with horizontal scrolling, masking, paste sanitization,
//! and draft rollback (`Esc` restores the pre-edit snapshot without committing).

use crate::ui::text_wrap::window_slice;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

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
        if ch.is_control() {
            return false;
        }
        let mut buf = [0u8; 4];
        self.insert_str(ch.encode_utf8(&mut buf))
    }

    pub fn move_left(&mut self) {
        let pos = self.snap_cursor();
        self.cursor = self.value[..pos]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(idx, _)| idx);
    }

    pub fn move_right(&mut self) {
        let pos = self.snap_cursor();
        if pos >= self.value.len() {
            return;
        }
        self.cursor = self.value[pos..]
            .grapheme_indices(true)
            .next()
            .map_or(self.value.len(), |(_, g)| pos + g.len());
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
        let prev = self.value[..pos]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(idx, _)| idx);
        self.value.drain(prev..pos);
        self.cursor = prev;
        true
    }

    pub fn delete(&mut self) -> bool {
        let pos = self.snap_cursor();
        if pos >= self.value.len() {
            return false;
        }
        let next = self.value[pos..]
            .grapheme_indices(true)
            .next()
            .map_or(self.value.len(), |(_, g)| pos + g.len());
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
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => InputAction::Cancel,
            KeyCode::Enter => InputAction::Submit,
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
            KeyCode::Char(ch) if !ctrl && !alt => {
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
        let target = self.cursor.min(self.value.len());
        if self.value.is_char_boundary(target)
            && (target == 0
                || target == self.value.len()
                || self.value.grapheme_indices(true).any(|(i, _)| i == target))
        {
            return target;
        }
        self.value
            .grapheme_indices(true)
            .take_while(|(i, _)| *i <= target)
            .last()
            .map_or(0, |(i, _)| i)
    }
}

pub fn sanitize_single_line(raw: &str) -> String {
    raw.chars().filter(|ch| !ch.is_control()).collect()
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
