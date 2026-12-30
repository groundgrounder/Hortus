// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::keywords::is_keyword;
use super::scanner::{Scanner, is_ident_continue, is_ident_start, next_non_ws_char, push_span};
use super::{CodeLanguage, SyntaxSpan, SyntaxTokenKind};

pub(super) fn highlight_json(code: &str) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };
        if ch.is_ascii_whitespace() {
            s.bump();
            continue;
        }
        if s.starts_with("//") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            continue;
        }
        if s.starts_with("/*") {
            s.bump_str("/*");
            s.consume_until("*/");
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            continue;
        }
        if ch == '"' {
            s.consume_quoted('"', false);
            let kind = if next_non_ws_char(s.rest()) == Some(':') {
                SyntaxTokenKind::Attribute
            } else {
                SyntaxTokenKind::String
            };
            push_span(&mut spans, start_char, s.char_pos, kind);
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '-'
                && s.rest()[1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit()))
        {
            if ch == '-' {
                s.bump();
            }
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Number);
            continue;
        }
        if is_ident_start(ch) {
            let start_byte = s.byte_pos;
            while let Some(c) = s.peek() {
                if is_ident_continue(c) {
                    s.bump();
                } else {
                    break;
                }
            }
            let word = &code[start_byte..s.byte_pos];
            if is_keyword(CodeLanguage::Json, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Keyword);
            }
            continue;
        }
        s.bump();
    }
    spans
}

pub(super) fn highlight_toml(code: &str) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    let mut at_line_start = true;
    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };
        if ch == '\n' {
            s.bump();
            at_line_start = true;
            continue;
        }
        if ch.is_ascii_whitespace() {
            s.bump();
            continue;
        }
        if ch == '#' {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            at_line_start = false;
            continue;
        }
        if at_line_start && ch == '[' {
            while let Some(c) = s.bump() {
                if c == '\n' {
                    break;
                }
                if c == ']' && s.peek() != Some(']') {
                    break;
                }
            }
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Type);
            at_line_start = false;
            continue;
        }
        if s.starts_with("\"\"\"") {
            s.consume_triple_quoted("\"\"\"");
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
            at_line_start = false;
            continue;
        }
        if s.starts_with("'''") {
            s.consume_triple_quoted("'''");
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
            at_line_start = false;
            continue;
        }
        if matches!(ch, '"' | '\'') {
            s.consume_quoted(ch, false);
            let kind = if at_line_start && next_non_ws_char(s.rest()) == Some('=') {
                SyntaxTokenKind::Attribute
            } else {
                SyntaxTokenKind::String
            };
            push_span(&mut spans, start_char, s.char_pos, kind);
            at_line_start = false;
            continue;
        }
        if ch.is_ascii_digit() {
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Number);
            at_line_start = false;
            continue;
        }
        if is_ident_start(ch) {
            let start_byte = s.byte_pos;
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '-' || c == '.' {
                    s.bump();
                } else {
                    break;
                }
            }
            let word = &code[start_byte..s.byte_pos];
            if next_non_ws_char(s.rest()) == Some('=') {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Attribute,
                );
            } else if is_keyword(CodeLanguage::Toml, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Keyword);
            }
            at_line_start = false;
            continue;
        }
        s.bump();
        at_line_start = false;
    }
    spans
}

pub(super) fn highlight_yaml(code: &str) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    let mut expect_key = true;
    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };
        if ch == '\n' {
            s.bump();
            expect_key = true;
            continue;
        }
        if ch.is_ascii_whitespace() {
            s.bump();
            continue;
        }
        if ch == '#' {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            expect_key = false;
            continue;
        }
        if expect_key && ch == '-' && s.rest()[1..].starts_with(' ') {
            s.bump();
            continue;
        }
        if matches!(ch, '"' | '\'') {
            s.consume_quoted(ch, false);
            let kind = if expect_key && next_non_ws_char(s.rest()) == Some(':') {
                expect_key = false;
                SyntaxTokenKind::Attribute
            } else {
                SyntaxTokenKind::String
            };
            push_span(&mut spans, start_char, s.char_pos, kind);
            continue;
        }
        if expect_key && (is_ident_start(ch) || ch.is_ascii_digit()) {
            let saved_byte = s.byte_pos;
            let saved_char = s.char_pos;
            while let Some(c) = s.peek() {
                if c == ':' || c == '\n' || c == '#' {
                    break;
                }
                s.bump();
            }
            if s.peek() == Some(':')
                && s.rest()[1..]
                    .chars()
                    .next()
                    .is_none_or(|c| c.is_ascii_whitespace())
            {
                let key_slice = code[saved_byte..s.byte_pos].trim_end();
                let key_chars = key_slice.chars().count();
                push_span(
                    &mut spans,
                    saved_char,
                    saved_char + key_chars,
                    SyntaxTokenKind::Attribute,
                );
                s.bump();
                expect_key = false;
                continue;
            }
            s.byte_pos = saved_byte;
            s.char_pos = saved_char;
        }
        if ch.is_ascii_digit()
            || (ch == '-'
                && s.rest()[1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit()))
        {
            if ch == '-' {
                s.bump();
            }
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Number);
            expect_key = false;
            continue;
        }
        if is_ident_start(ch) {
            let start_byte = s.byte_pos;
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '-' {
                    s.bump();
                } else {
                    break;
                }
            }
            let word = &code[start_byte..s.byte_pos];
            if is_keyword(CodeLanguage::Yaml, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Keyword);
            }
            expect_key = false;
            continue;
        }
        s.bump();
        expect_key = false;
    }
    spans
}

pub(super) fn highlight_html(code: &str) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    let mut in_tag = false;
    let mut expect_tag_name = false;

    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };
        if s.starts_with("<!--") {
            s.bump_str("<!--");
            s.consume_until("-->");
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            continue;
        }
        if !in_tag {
            if ch == '<' {
                s.bump();
                if matches!(s.peek(), Some('/' | '!')) {
                    s.bump();
                }
                in_tag = true;
                expect_tag_name = true;
            } else {
                s.bump();
            }
            continue;
        }
        if ch == '>' {
            s.bump();
            in_tag = false;
            expect_tag_name = false;
            continue;
        }
        if ch.is_ascii_whitespace() {
            s.bump();
            continue;
        }
        if matches!(ch, '"' | '\'') {
            s.consume_quoted(ch, true);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
            expect_tag_name = false;
            continue;
        }
        if is_ident_start(ch) {
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || matches!(c, '-' | ':') {
                    s.bump();
                } else {
                    break;
                }
            }
            let kind = if expect_tag_name {
                expect_tag_name = false;
                SyntaxTokenKind::Keyword
            } else {
                SyntaxTokenKind::Attribute
            };
            push_span(&mut spans, start_char, s.char_pos, kind);
            continue;
        }
        s.bump();
    }
    spans
}

pub(super) fn highlight_css(code: &str) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    let mut in_block = false;

    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };
        if ch.is_ascii_whitespace() {
            s.bump();
            continue;
        }
        if s.starts_with("/*") {
            s.bump_str("/*");
            s.consume_until("*/");
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            continue;
        }
        if s.starts_with("//") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            continue;
        }
        if ch == '{' {
            s.bump();
            in_block = true;
            continue;
        }
        if ch == '}' {
            s.bump();
            in_block = false;
            continue;
        }
        if matches!(ch, '"' | '\'') {
            s.consume_quoted(ch, false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
            continue;
        }
        if ch == '@' {
            s.bump();
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '-' {
                    s.bump();
                } else {
                    break;
                }
            }
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Keyword);
            continue;
        }
        if ch == '#' {
            s.bump();
            let hex_start = s.byte_pos;
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '-' {
                    s.bump();
                } else {
                    break;
                }
            }
            let tail = &code[hex_start..s.byte_pos];
            let is_hex_color = in_block
                && matches!(tail.len(), 3 | 4 | 6 | 8)
                && tail.bytes().all(|b| b.is_ascii_hexdigit());
            push_span(
                &mut spans,
                start_char,
                s.char_pos,
                if is_hex_color {
                    SyntaxTokenKind::Number
                } else {
                    SyntaxTokenKind::Type
                },
            );
            continue;
        }
        if !in_block && ch == '.' {
            s.bump();
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '-' {
                    s.bump();
                } else {
                    break;
                }
            }
            if s.char_pos > start_char + 1 {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Type);
            }
            continue;
        }
        if ch.is_ascii_digit() {
            s.consume_number(true);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Number);
            continue;
        }
        if is_ident_start(ch) || (in_block && ch == '-') {
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '-' {
                    s.bump();
                } else {
                    break;
                }
            }
            let next = next_non_ws_char(s.rest());
            if next == Some('(') {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Function,
                );
            } else if in_block && next == Some(':') {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Attribute,
                );
            } else if !in_block {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Type);
            }
            continue;
        }
        s.bump();
    }
    spans
}
