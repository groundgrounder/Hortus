// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::keywords::{is_builtin_type, is_keyword, is_shell_builtin};
use super::markup_lexer::{
    highlight_css, highlight_html, highlight_json, highlight_toml, highlight_yaml,
};
use super::scanner::{
    Scanner, is_ident_continue, is_ident_start, is_pascal_case, next_non_ws_char, push_span,
};
use super::{CodeLanguage, MAX_HIGHLIGHT_BYTES, SyntaxSpan, SyntaxTokenKind};

/// Scans `code` for semantic syntax spans expressed in Unicode scalar offsets.
///
/// Returns an empty vector when `code.len() > MAX_HIGHLIGHT_BYTES` (128 KiB).
pub fn scan_code_tokens(code: &str, language: Option<&str>) -> Vec<SyntaxSpan> {
    if code.len() > MAX_HIGHLIGHT_BYTES {
        return Vec::new();
    }
    let lang = CodeLanguage::from_label(language);
    match lang {
        CodeLanguage::Html => highlight_html(code),
        CodeLanguage::Css => highlight_css(code),
        CodeLanguage::Toml => highlight_toml(code),
        CodeLanguage::Yaml => highlight_yaml(code),
        CodeLanguage::Json => highlight_json(code),
        CodeLanguage::Shell => highlight_shell(code),
        _ => highlight_code_family(code, lang),
    }
}

fn highlight_code_family(code: &str, lang: CodeLanguage) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    let mut at_line_start = true;
    let mut prev_decl_fn = false;

    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };

        if ch == '\n' {
            s.bump();
            at_line_start = true;
            prev_decl_fn = false;
            continue;
        }
        if ch.is_ascii_whitespace() {
            s.bump();
            continue;
        }

        if lang == CodeLanguage::Sql && s.starts_with("--") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            at_line_start = false;
            continue;
        }
        if matches!(lang, CodeLanguage::Python | CodeLanguage::Generic) && ch == '#' {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            at_line_start = false;
            continue;
        }
        if !matches!(lang, CodeLanguage::Python) && s.starts_with("//") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            at_line_start = false;
            continue;
        }
        if !matches!(lang, CodeLanguage::Python) && s.starts_with("/*") {
            s.bump_str("/*");
            s.consume_until("*/");
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            at_line_start = false;
            continue;
        }

        if lang == CodeLanguage::Rust && (s.starts_with("#[") || s.starts_with("#![")) {
            let mut depth = 0usize;
            while let Some(c) = s.bump() {
                if c == '[' {
                    depth += 1;
                } else if c == ']' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                } else if c == '\n' && depth == 0 {
                    break;
                }
            }
            push_span(
                &mut spans,
                start_char,
                s.char_pos,
                SyntaxTokenKind::Attribute,
            );
            at_line_start = false;
            continue;
        }

        if matches!(lang, CodeLanguage::C | CodeLanguage::Cpp) && at_line_start && ch == '#' {
            s.bump();
            while let Some(c) = s.peek() {
                if c == ' ' || c == '\t' {
                    s.bump();
                } else {
                    break;
                }
            }
            while let Some(c) = s.peek() {
                if is_ident_continue(c) {
                    s.bump();
                } else {
                    break;
                }
            }
            push_span(
                &mut spans,
                start_char,
                s.char_pos,
                SyntaxTokenKind::Attribute,
            );
            at_line_start = false;
            continue;
        }

        if matches!(
            lang,
            CodeLanguage::Python | CodeLanguage::JsTs | CodeLanguage::Java | CodeLanguage::Swift
        ) && ch == '@'
        {
            s.bump();
            while let Some(c) = s.peek() {
                if is_ident_continue(c) || c == '.' {
                    s.bump();
                } else {
                    break;
                }
            }
            if s.char_pos > start_char + 1 {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Attribute,
                );
            }
            at_line_start = false;
            continue;
        }

        if lang == CodeLanguage::Python {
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
            let prefix_len = python_string_prefix_len(s.rest());
            if prefix_len > 0 {
                for _ in 0..prefix_len {
                    s.bump();
                }
                if s.starts_with("\"\"\"") {
                    s.consume_triple_quoted("\"\"\"");
                } else if s.starts_with("'''") {
                    s.consume_triple_quoted("'''");
                } else if let Some(q) = s.peek() {
                    s.consume_quoted(q, false);
                }
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
                at_line_start = false;
                continue;
            }
        }

        if lang == CodeLanguage::Rust {
            if let Some(hashes) = rust_raw_string_hashes(s.rest()) {
                s.bump();
                for _ in 0..hashes {
                    s.bump();
                }
                s.bump();
                let closing = format!("\"{}", "#".repeat(hashes));
                s.consume_until(&closing);
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
                at_line_start = false;
                continue;
            }
            if s.starts_with("b\"") {
                s.bump();
                s.consume_quoted('"', true);
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
                at_line_start = false;
                continue;
            }
            if ch == '\'' {
                if let Some(span_kind) = consume_rust_tick(&mut s) {
                    push_span(&mut spans, start_char, s.char_pos, span_kind);
                }
                at_line_start = false;
                continue;
            }
        }

        if ch == '"'
            || (ch == '\'' && lang != CodeLanguage::Rust)
            || (ch == '`' && matches!(lang, CodeLanguage::JsTs | CodeLanguage::Go))
        {
            let multiline = ch == '`' || lang == CodeLanguage::Rust || lang == CodeLanguage::Sql;
            s.consume_quoted(ch, multiline);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
            at_line_start = false;
            prev_decl_fn = false;
            continue;
        }

        if ch.is_ascii_digit() {
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Number);
            at_line_start = false;
            prev_decl_fn = false;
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
            if lang == CodeLanguage::Rust && s.peek() == Some('!') {
                s.bump();
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Attribute,
                );
                at_line_start = false;
                prev_decl_fn = false;
                continue;
            }

            let next_non_ws = next_non_ws_char(s.rest());
            if is_keyword(lang, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Keyword);
                prev_decl_fn = matches!(word, "fn" | "def" | "func" | "function");
            } else if is_builtin_type(lang, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Type);
                prev_decl_fn = false;
            } else if prev_decl_fn || next_non_ws == Some('(') {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Function,
                );
                prev_decl_fn = false;
            } else if is_pascal_case(word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Type);
                prev_decl_fn = false;
            } else {
                prev_decl_fn = false;
            }
            at_line_start = false;
            continue;
        }

        s.bump();
        at_line_start = false;
        if !matches!(ch, ' ' | '\t') {
            prev_decl_fn = false;
        }
    }

    spans
}

fn python_string_prefix_len(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    for len in [2usize, 1usize] {
        if bytes.len() > len
            && matches!(bytes[len], b'"' | b'\'')
            && bytes[..len]
                .iter()
                .all(|b| matches!(b.to_ascii_lowercase(), b'f' | b'r' | b'b' | b'u'))
        {
            return len;
        }
    }
    0
}

fn rust_raw_string_hashes(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'r') {
        return None;
    }
    let mut hashes = 0usize;
    while bytes.get(1 + hashes) == Some(&b'#') {
        hashes += 1;
    }
    (bytes.get(1 + hashes) == Some(&b'"')).then_some(hashes)
}

fn consume_rust_tick(s: &mut Scanner<'_>) -> Option<SyntaxTokenKind> {
    let rest = s.rest();
    let mut chars = rest.chars();
    let _ = chars.next()?;
    match chars.next() {
        Some('\\') => {
            s.bump();
            s.bump();
            while let Some(c) = s.bump() {
                if c == '\'' || c == '\n' {
                    break;
                }
            }
            Some(SyntaxTokenKind::String)
        }
        Some(c) if c != '\'' && c != '\n' => {
            if chars.next() == Some('\'') {
                s.bump();
                s.bump();
                s.bump();
                Some(SyntaxTokenKind::String)
            } else if is_ident_start(c) {
                s.bump();
                while let Some(ch) = s.peek() {
                    if is_ident_continue(ch) {
                        s.bump();
                    } else {
                        break;
                    }
                }
                Some(SyntaxTokenKind::Attribute)
            } else {
                s.bump();
                None
            }
        }
        _ => {
            s.bump();
            None
        }
    }
}

fn highlight_shell(code: &str) -> Vec<SyntaxSpan> {
    let mut s = Scanner::new(code);
    let mut spans = Vec::new();
    let mut prev_ws_or_start = true;

    while !s.is_eof() {
        let start_char = s.char_pos;
        let Some(ch) = s.peek() else {
            break;
        };
        if ch.is_ascii_whitespace() {
            s.bump();
            prev_ws_or_start = true;
            continue;
        }
        if ch == '#' && prev_ws_or_start {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Comment);
            prev_ws_or_start = false;
            continue;
        }
        if matches!(ch, '"' | '\'' | '`') {
            s.consume_quoted(ch, false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::String);
            prev_ws_or_start = false;
            continue;
        }
        if ch == '$' {
            s.bump();
            if s.peek() == Some('{') {
                s.bump();
                while let Some(c) = s.bump() {
                    if c == '}' || c == '\n' {
                        break;
                    }
                }
            } else {
                while let Some(c) = s.peek() {
                    if is_ident_continue(c) || matches!(c, '?' | '@' | '*' | '#' | '!') {
                        s.bump();
                    } else {
                        break;
                    }
                }
            }
            push_span(
                &mut spans,
                start_char,
                s.char_pos,
                SyntaxTokenKind::Attribute,
            );
            prev_ws_or_start = false;
            continue;
        }
        if ch == '-'
            && prev_ws_or_start
            && s.rest()[1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            while let Some(c) = s.peek() {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    s.bump();
                } else {
                    break;
                }
            }
            push_span(
                &mut spans,
                start_char,
                s.char_pos,
                SyntaxTokenKind::Attribute,
            );
            prev_ws_or_start = false;
            continue;
        }
        if ch.is_ascii_digit() && prev_ws_or_start {
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Number);
            prev_ws_or_start = false;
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
            if s.peek() == Some('=') {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Attribute,
                );
            } else if is_keyword(CodeLanguage::Shell, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxTokenKind::Keyword);
            } else if is_shell_builtin(word) {
                push_span(
                    &mut spans,
                    start_char,
                    s.char_pos,
                    SyntaxTokenKind::Function,
                );
            }
            prev_ws_or_start = false;
            continue;
        }
        s.bump();
        prev_ws_or_start = matches!(ch, ';' | '|' | '&' | '(' | '{');
    }
    spans
}
