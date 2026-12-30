// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::{SyntaxSpan, SyntaxTokenKind};

pub(super) struct Scanner<'a> {
    pub(super) src: &'a str,
    pub(super) byte_pos: usize,
    pub(super) char_pos: usize,
}

impl<'a> Scanner<'a> {
    pub(super) fn new(src: &'a str) -> Self {
        Self {
            src,
            byte_pos: 0,
            char_pos: 0,
        }
    }

    pub(super) fn is_eof(&self) -> bool {
        self.byte_pos >= self.src.len()
    }

    pub(super) fn rest(&self) -> &'a str {
        &self.src[self.byte_pos..]
    }

    pub(super) fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    pub(super) fn starts_with(&self, pat: &str) -> bool {
        self.rest().starts_with(pat)
    }

    pub(super) fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.byte_pos += ch.len_utf8();
        self.char_pos += 1;
        Some(ch)
    }

    pub(super) fn bump_str(&mut self, pat: &str) {
        debug_assert!(self.starts_with(pat));
        self.byte_pos += pat.len();
        self.char_pos += pat.chars().count();
    }

    pub(super) fn consume_to_eol(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == '\n' {
                break;
            }
            self.bump();
        }
    }

    pub(super) fn consume_until(&mut self, delim: &str) {
        while !self.is_eof() {
            if self.starts_with(delim) {
                self.bump_str(delim);
                return;
            }
            self.bump();
        }
    }

    pub(super) fn consume_quoted(&mut self, quote: char, multiline: bool) {
        self.bump();
        while let Some(ch) = self.bump() {
            if ch == '\\' {
                let _ = self.bump();
                continue;
            }
            if ch == quote {
                return;
            }
            if !multiline && ch == '\n' {
                return;
            }
        }
    }

    pub(super) fn consume_triple_quoted(&mut self, delim: &str) {
        self.bump_str(delim);
        while !self.is_eof() {
            if self.starts_with(delim) {
                self.bump_str(delim);
                return;
            }
            if let Some(ch) = self.bump()
                && ch == '\\'
            {
                let _ = self.bump();
            }
        }
    }

    pub(super) fn consume_number(&mut self, allow_css_unit: bool) {
        if self.starts_with("0x")
            || self.starts_with("0X")
            || self.starts_with("0b")
            || self.starts_with("0B")
            || self.starts_with("0o")
            || self.starts_with("0O")
        {
            self.bump();
            self.bump();
            while let Some(ch) = self.peek() {
                if ch.is_ascii_hexdigit() || ch == '_' {
                    self.bump();
                } else {
                    break;
                }
            }
        } else {
            while let Some(ch) = self.peek() {
                if ch.is_ascii_digit() || ch == '_' {
                    self.bump();
                } else {
                    break;
                }
            }
            if self.peek() == Some('.') {
                let after_dot = self.rest()[1..].chars().next();
                if after_dot.is_some_and(|c| c.is_ascii_digit()) {
                    self.bump();
                    while let Some(ch) = self.peek() {
                        if ch.is_ascii_digit() || ch == '_' {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
            }
            if matches!(self.peek(), Some('e' | 'E')) {
                let mut look = self.rest()[1..].chars();
                let next = look.next();
                let valid_exp = match next {
                    Some('+' | '-') => look.next().is_some_and(|c| c.is_ascii_digit()),
                    Some(c) => c.is_ascii_digit(),
                    None => false,
                };
                if valid_exp {
                    self.bump();
                    if matches!(self.peek(), Some('+' | '-')) {
                        self.bump();
                    }
                    while let Some(ch) = self.peek() {
                        if ch.is_ascii_digit() || ch == '_' {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        if allow_css_unit {
            if self.peek() == Some('%') {
                self.bump();
            } else {
                while let Some(ch) = self.peek() {
                    if ch.is_ascii_alphabetic() {
                        self.bump();
                    } else {
                        break;
                    }
                }
            }
        } else {
            while let Some(ch) = self.peek() {
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    self.bump();
                } else {
                    break;
                }
            }
        }
    }
}

pub(super) fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

pub(super) fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

pub(super) fn is_pascal_case(ident: &str) -> bool {
    let mut chars = ident.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.any(|c| c.is_ascii_lowercase())
}

pub(super) fn next_non_ws_char(s: &str) -> Option<char> {
    s.chars().find(|c| !matches!(c, ' ' | '\t'))
}

pub(super) fn push_span(
    spans: &mut Vec<SyntaxSpan>,
    start: usize,
    end: usize,
    kind: SyntaxTokenKind,
) {
    if end > start {
        spans.push(SyntaxSpan {
            char_start: start,
            char_end: end,
            kind,
        });
    }
}
