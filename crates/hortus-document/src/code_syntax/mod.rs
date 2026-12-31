// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Zero-dependency pure-Rust syntax lexer for 16 languages and lossless fenced code block model.

/// Hard byte ceiling above which `scan_code_tokens` degrades safely to plain text.
pub const MAX_HIGHLIGHT_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodeLanguage {
    Rust,
    Python,
    JsTs,
    C,
    Cpp,
    Go,
    Java,
    Swift,
    Shell,
    Json,
    Toml,
    Yaml,
    Sql,
    Html,
    Css,
    Generic,
}

impl CodeLanguage {
    pub fn from_label(label: Option<&str>) -> Self {
        let Some(raw) = label else {
            return Self::Generic;
        };
        match raw.trim().to_ascii_lowercase().as_str() {
            "rs" | "rust" => Self::Rust,
            "py" | "python" | "py3" | "python3" => Self::Python,
            "js" | "javascript" | "mjs" | "cjs" | "ts" | "typescript" | "jsx" | "tsx" => Self::JsTs,
            "c" | "h" => Self::C,
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "c++" => Self::Cpp,
            "go" | "golang" => Self::Go,
            "java" | "kt" | "kotlin" => Self::Java,
            "swift" => Self::Swift,
            "sh" | "bash" | "zsh" | "shell" | "fish" | "console" => Self::Shell,
            "json" | "jsonc" | "json5" => Self::Json,
            "toml" => Self::Toml,
            "yaml" | "yml" => Self::Yaml,
            "sql" | "sqlite" | "postgres" | "postgresql" | "mysql" => Self::Sql,
            "html" | "htm" | "xml" | "svg" => Self::Html,
            "css" | "scss" | "less" => Self::Css,
            _ => Self::Generic,
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        let label = label_for_extension(ext)?;
        Some(Self::from_label(Some(label)))
    }
}

/// Returns the canonical syntax language label for known plain-text/source file extensions.
pub fn label_for_extension(ext: &str) -> Option<&'static str> {
    match ext
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "rs" => Some("rust"),
        "py" | "py3" => Some("python"),
        "js" | "mjs" | "cjs" | "jsx" => Some("javascript"),
        "ts" | "tsx" => Some("typescript"),
        "c" | "h" => Some("c"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => Some("cpp"),
        "go" => Some("go"),
        "java" | "kt" => Some("java"),
        "swift" => Some("swift"),
        "sh" | "bash" | "zsh" | "fish" => Some("sh"),
        "json" | "jsonc" | "json5" => Some("json"),
        "toml" => Some("toml"),
        "yaml" | "yml" => Some("yaml"),
        "sql" => Some("sql"),
        "html" | "htm" | "xml" | "svg" => Some("html"),
        "css" | "scss" | "less" => Some("css"),
        _ => None,
    }
}

/// Extracts the language token from a Markdown opening fence line (handling optional
/// indentation, blockquote `>`, and list item prefixes).
pub fn extract_fence_language(opening_line: &str) -> Option<String> {
    let mut s = opening_line.trim_end_matches(['\r', '\n']);
    loop {
        let trimmed = s.trim_start_matches([' ', '\t']);
        if let Some(rest) = trimmed.strip_prefix('>') {
            s = rest;
            continue;
        }
        s = trimmed;
        break;
    }
    if let Some(rest) = s
        .strip_prefix("- ")
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("+ "))
    {
        s = rest.trim_start_matches([' ', '\t']);
    } else {
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(after_num) = s.get(digits..)
            && let Some(rest) = after_num
                .strip_prefix(". ")
                .or_else(|| after_num.strip_prefix(") "))
        {
            s = rest.trim_start_matches([' ', '\t']);
        }
    }

    let first_byte = *s.as_bytes().first()?;
    if first_byte != b'`' && first_byte != b'~' {
        return None;
    }
    let fence_len = s.bytes().take_while(|&b| b == first_byte).count();
    if fence_len < 3 {
        return None;
    }
    let info = s[fence_len..].trim();
    if info.is_empty() {
        return None;
    }
    let token = info
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';' | '{'))
        .next()
        .unwrap_or("")
        .trim();
    if token.is_empty() {
        return None;
    }
    Some(token.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SyntaxTokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Attribute,
}

impl SyntaxTokenKind {
    pub fn tag_name(self) -> &'static str {
        match self {
            Self::Keyword => "syn_keyword",
            Self::String => "syn_string",
            Self::Comment => "syn_comment",
            Self::Number => "syn_number",
            Self::Type => "syn_type",
            Self::Function => "syn_function",
            Self::Attribute => "syn_attribute",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxSpan {
    /// Inclusive start Unicode scalar index in the scanned source.
    pub char_start: usize,
    /// Exclusive end Unicode scalar index in the scanned source.
    pub char_end: usize,
    pub kind: SyntaxTokenKind,
}

/// Walks up to 4 lines back from `body_b0` to locate the opening fence line.
pub fn find_opening_fence_line(
    source_text: &str,
    blk_b0: usize,
    body_b0: usize,
) -> Option<(usize, &str)> {
    let prefix = source_text.get(blk_b0..body_b0)?;
    let mut end = prefix.len();
    for _ in 0..4 {
        let trimmed = prefix[..end].trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return None;
        }
        let line_start = trimmed.rfind('\n').map_or(0, |i| i + 1);
        let line = &trimmed[line_start..];
        let stripped = line.trim_start_matches([' ', '\t', '>']).trim_end();
        if stripped.is_empty() {
            end = line_start;
            continue;
        }
        return Some((blk_b0 + line_start, line));
    }
    None
}

/// Extracts the leading ASCII space/tab indentation prefix of a line.
pub fn leading_indent_prefix(line: &str) -> &str {
    let len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    &line[..len]
}

/// Lossless fenced code block model preserving fence char, length, indentation, info string,
mod fence;
mod keywords;
mod lexer;
mod markup_lexer;
mod scanner;

pub use fence::{
    FencedCodeModel, blockquote_depth_and_prefix, single_fenced_block_byte_len,
    strip_blockquote_prefix_len, strip_n_quote_levels,
};
pub use lexer::scan_code_tokens;

#[cfg(test)]
mod tests;
