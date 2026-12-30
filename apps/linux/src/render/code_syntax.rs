// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Thin adapter over `hortus_document::code_syntax` providing `i32` GTK offsets.

pub use hortus_document::code_syntax::{
    CodeLanguage, extract_fence_language, find_opening_fence_line,
};
pub type SyntaxKind = hortus_document::code_syntax::SyntaxTokenKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxSpan {
    pub char_start: i32,
    pub char_end: i32,
    pub kind: SyntaxKind,
}

/// Scans `code` via the shared lexer and converts Unicode scalar offsets to `i32`.
pub fn highlight_code(code: &str, language: Option<&str>) -> Vec<SyntaxSpan> {
    hortus_document::code_syntax::scan_code_tokens(code, language)
        .into_iter()
        .filter_map(|span| {
            let char_start = i32::try_from(span.char_start).ok()?;
            let char_end = i32::try_from(span.char_end).ok()?;
            (char_end > char_start).then_some(SyntaxSpan {
                char_start,
                char_end,
                kind: span.kind,
            })
        })
        .collect()
}
