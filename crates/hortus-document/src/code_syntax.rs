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
/// line ending style, and expanding both fences automatically when body lines collide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencedCodeModel {
    fence_char: char,
    opening_fence_len: usize,
    closing_fence_len: usize,
    has_closing_fence: bool,
    opening_indent: String,
    body_indent: String,
    info_string: String,
    closing_indent: String,
    closing_trailing: String,
    line_ending: &'static str,
    trailing_newline: bool,
    had_zero_body_lines: bool,
    body: String,
}

impl FencedCodeModel {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_newline = raw.ends_with("\r\n") || raw.ends_with('\n');
        let trimmed_eof = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        let lines: Vec<&str> = trimmed_eof
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        if lines.is_empty() {
            return None;
        }

        let open_line = lines[0];
        let indent_len = open_line.bytes().take_while(|&b| b == b' ').count();
        if indent_len > 3 {
            return None;
        }
        let rest = &open_line[indent_len..];
        let first_char = rest.chars().next()?;
        if first_char != '`' && first_char != '~' {
            return None;
        }
        let opening_fence_len = rest.chars().take_while(|&c| c == first_char).count();
        if opening_fence_len < 3 {
            return None;
        }
        let info_string = &rest[opening_fence_len..];
        if first_char == '`' && info_string.contains('`') {
            return None;
        }

        let (has_closing_fence, closing_indent, closing_fence_len, closing_trailing, body_lines) =
            if lines.len() >= 2
                && let Some((c_indent, c_len, c_trail)) =
                    parse_closing_fence_line(lines[lines.len() - 1], first_char, opening_fence_len)
            {
                (true, c_indent, c_len, c_trail, &lines[1..lines.len() - 1])
            } else {
                (
                    false,
                    String::new(),
                    opening_fence_len,
                    String::new(),
                    &lines[1..],
                )
            };

        let opening_indent = open_line[..indent_len].to_string();
        let body_indent = if !opening_indent.is_empty()
            && !body_lines.is_empty()
            && body_lines
                .iter()
                .all(|l| l.is_empty() || l.starts_with(opening_indent.as_str()))
        {
            opening_indent.clone()
        } else {
            String::new()
        };

        let body = if body_indent.is_empty() {
            body_lines.join("\n")
        } else {
            body_lines
                .iter()
                .map(|l| l.strip_prefix(body_indent.as_str()).unwrap_or(l))
                .collect::<Vec<_>>()
                .join("\n")
        };

        Some(Self {
            fence_char: first_char,
            opening_fence_len,
            closing_fence_len,
            has_closing_fence,
            opening_indent,
            body_indent,
            info_string: info_string.to_string(),
            closing_indent,
            closing_trailing,
            line_ending,
            trailing_newline,
            had_zero_body_lines: body_lines.is_empty(),
            body,
        })
    }

    pub fn fence_char(&self) -> char {
        self.fence_char
    }

    pub fn opening_fence_len(&self) -> usize {
        self.opening_fence_len
    }

    pub fn closing_fence_len(&self) -> usize {
        self.closing_fence_len
    }

    pub fn has_closing_fence(&self) -> bool {
        self.has_closing_fence
    }

    pub fn info_string(&self) -> &str {
        &self.info_string
    }

    pub fn body_indent(&self) -> &str {
        &self.body_indent
    }

    pub fn had_zero_body_lines(&self) -> bool {
        self.had_zero_body_lines
    }

    pub fn language(&self) -> Option<String> {
        let fence: String = std::iter::repeat_n(self.fence_char, self.opening_fence_len).collect();
        let open_line = format!("{}{}{}", self.opening_indent, fence, self.info_string);
        extract_fence_language(&open_line)
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn set_body(&mut self, new_body: &str) -> bool {
        let normalized = normalize_body_line_endings(new_body);
        if normalized == self.body {
            return false;
        }
        self.had_zero_body_lines = normalized.is_empty();
        self.body = normalized;
        true
    }

    /// Returns the effective fence run length, expanding to `max_body_run + 1` on collision.
    pub fn effective_fence_len(&self) -> usize {
        let max_run = max_fence_run_in_body(&self.body, self.fence_char);
        if max_run >= self.opening_fence_len {
            max_run + 1
        } else {
            self.opening_fence_len
        }
    }

    pub fn serialize(&self) -> String {
        let eff_open = self.effective_fence_len();
        let eff_close = self.closing_fence_len.max(eff_open);
        let open_fence: String = std::iter::repeat_n(self.fence_char, eff_open).collect();
        let close_fence: String = std::iter::repeat_n(self.fence_char, eff_close).collect();

        let mut out = String::with_capacity(self.body.len() + 32);
        out.push_str(&self.opening_indent);
        out.push_str(&open_fence);
        out.push_str(&self.info_string);

        if !(self.body.is_empty() && self.had_zero_body_lines) {
            for line in self.body.split('\n') {
                out.push_str(self.line_ending);
                if !line.is_empty() && !self.body_indent.is_empty() {
                    out.push_str(&self.body_indent);
                }
                out.push_str(line);
            }
        }

        if self.has_closing_fence {
            out.push_str(self.line_ending);
            out.push_str(&self.closing_indent);
            out.push_str(&close_fence);
            out.push_str(&self.closing_trailing);
        }

        if self.trailing_newline {
            out.push_str(self.line_ending);
        }
        out
    }

    /// Maps a Unicode scalar offset in `body` to the corresponding offset in `serialize()`.
    pub fn body_char_offset_to_source_offset(&self, body_char_off: usize) -> usize {
        let eff_open = self.effective_fence_len();
        let line_ending_chars = self.line_ending.chars().count();
        let mut src_off =
            self.opening_indent.chars().count() + eff_open + self.info_string.chars().count();
        if self.body.is_empty() && self.had_zero_body_lines {
            return src_off;
        }
        let body_indent_chars = self.body_indent.chars().count();
        let mut rem = body_char_off.min(self.body.chars().count());
        for line in self.body.split('\n') {
            src_off += line_ending_chars;
            let line_chars = line.chars().count();
            if !line.is_empty() {
                src_off += body_indent_chars;
            }
            if rem <= line_chars {
                return src_off + rem;
            }
            src_off += line_chars;
            rem = rem.saturating_sub(line_chars + 1);
        }
        src_off
    }
}

fn parse_closing_fence_line(
    line: &str,
    fence_char: char,
    min_len: usize,
) -> Option<(String, usize, String)> {
    let indent_len = line.bytes().take_while(|&b| b == b' ').count();
    if indent_len > 3 {
        return None;
    }
    let rest = &line[indent_len..];
    let run = rest.chars().take_while(|&c| c == fence_char).count();
    if run < min_len {
        return None;
    }
    let trailing = &rest[run..];
    if !trailing.bytes().all(|b| b == b' ' || b == b'\t') {
        return None;
    }
    Some((line[..indent_len].to_string(), run, trailing.to_string()))
}

fn normalize_body_line_endings(input: &str) -> String {
    if !input.contains('\r') {
        return input.to_string();
    }
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn max_fence_run_in_body(body: &str, fence_char: char) -> usize {
    let mut max_run = 0usize;
    for line in body.split('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let run = trimmed.chars().take_while(|&c| c == fence_char).count();
        if run > max_run {
            max_run = run;
        }
    }
    max_run
}

struct Scanner<'a> {
    src: &'a str,
    byte_pos: usize,
    char_pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            byte_pos: 0,
            char_pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.byte_pos >= self.src.len()
    }

    fn rest(&self) -> &'a str {
        &self.src[self.byte_pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.rest().starts_with(pat)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.byte_pos += ch.len_utf8();
        self.char_pos += 1;
        Some(ch)
    }

    fn bump_str(&mut self, pat: &str) {
        debug_assert!(self.starts_with(pat));
        self.byte_pos += pat.len();
        self.char_pos += pat.chars().count();
    }

    fn consume_to_eol(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == '\n' {
                break;
            }
            self.bump();
        }
    }

    fn consume_until(&mut self, delim: &str) {
        while !self.is_eof() {
            if self.starts_with(delim) {
                self.bump_str(delim);
                return;
            }
            self.bump();
        }
    }

    fn consume_quoted(&mut self, quote: char, multiline: bool) {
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

    fn consume_triple_quoted(&mut self, delim: &str) {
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

    fn consume_number(&mut self, allow_css_unit: bool) {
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

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_pascal_case(ident: &str) -> bool {
    let mut chars = ident.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.any(|c| c.is_ascii_lowercase())
}

fn next_non_ws_char(s: &str) -> Option<char> {
    s.chars().find(|c| !matches!(c, ' ' | '\t'))
}

fn push_span(spans: &mut Vec<SyntaxSpan>, start: usize, end: usize, kind: SyntaxTokenKind) {
    if end > start {
        spans.push(SyntaxSpan {
            char_start: start,
            char_end: end,
            kind,
        });
    }
}

fn is_keyword(lang: CodeLanguage, word: &str) -> bool {
    match lang {
        CodeLanguage::Rust => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        CodeLanguage::Python => matches!(
            word,
            "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "case"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "False"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "match"
                | "None"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "self"
                | "cls"
                | "True"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        CodeLanguage::JsTs => matches!(
            word,
            "abstract"
                | "as"
                | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "declare"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "keyof"
                | "let"
                | "module"
                | "namespace"
                | "new"
                | "null"
                | "of"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "satisfies"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        CodeLanguage::C => matches!(
            word,
            "auto"
                | "break"
                | "case"
                | "const"
                | "continue"
                | "default"
                | "do"
                | "else"
                | "enum"
                | "extern"
                | "for"
                | "goto"
                | "if"
                | "inline"
                | "NULL"
                | "register"
                | "restrict"
                | "return"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "true"
                | "false"
                | "typedef"
                | "union"
                | "volatile"
                | "while"
        ),
        CodeLanguage::Cpp => matches!(
            word,
            "auto"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "co_await"
                | "co_return"
                | "co_yield"
                | "concept"
                | "const"
                | "constexpr"
                | "continue"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "explicit"
                | "extern"
                | "false"
                | "final"
                | "for"
                | "friend"
                | "if"
                | "inline"
                | "mutable"
                | "namespace"
                | "new"
                | "noexcept"
                | "nullptr"
                | "operator"
                | "override"
                | "private"
                | "protected"
                | "public"
                | "requires"
                | "return"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "template"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typedef"
                | "typename"
                | "union"
                | "using"
                | "virtual"
                | "volatile"
                | "while"
        ),
        CodeLanguage::Go => matches!(
            word,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "false"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "map"
                | "nil"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "true"
                | "type"
                | "var"
        ),
        CodeLanguage::Java => matches!(
            word,
            "abstract"
                | "assert"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "continue"
                | "default"
                | "do"
                | "else"
                | "enum"
                | "extends"
                | "false"
                | "final"
                | "finally"
                | "for"
                | "fun"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "new"
                | "null"
                | "object"
                | "override"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "record"
                | "return"
                | "sealed"
                | "static"
                | "super"
                | "switch"
                | "synchronized"
                | "this"
                | "throw"
                | "throws"
                | "true"
                | "try"
                | "val"
                | "var"
                | "void"
                | "when"
                | "while"
        ),
        CodeLanguage::Swift => matches!(
            word,
            "actor"
                | "as"
                | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "continue"
                | "default"
                | "defer"
                | "do"
                | "else"
                | "enum"
                | "extension"
                | "false"
                | "fileprivate"
                | "for"
                | "func"
                | "guard"
                | "if"
                | "import"
                | "in"
                | "init"
                | "internal"
                | "is"
                | "let"
                | "mutating"
                | "nil"
                | "open"
                | "override"
                | "private"
                | "protocol"
                | "public"
                | "repeat"
                | "return"
                | "self"
                | "Self"
                | "some"
                | "static"
                | "struct"
                | "super"
                | "switch"
                | "throw"
                | "throws"
                | "true"
                | "try"
                | "typealias"
                | "var"
                | "where"
                | "while"
        ),
        CodeLanguage::Shell => matches!(
            word,
            "case"
                | "do"
                | "done"
                | "elif"
                | "else"
                | "esac"
                | "eval"
                | "exec"
                | "exit"
                | "export"
                | "false"
                | "fi"
                | "for"
                | "function"
                | "if"
                | "in"
                | "local"
                | "readonly"
                | "return"
                | "set"
                | "shift"
                | "source"
                | "then"
                | "trap"
                | "true"
                | "unset"
                | "until"
                | "while"
        ),
        CodeLanguage::Json => matches!(word, "true" | "false" | "null"),
        CodeLanguage::Toml => matches!(word, "true" | "false"),
        CodeLanguage::Yaml => matches!(word, "true" | "false" | "null" | "yes" | "no"),
        CodeLanguage::Sql => matches!(
            word.to_ascii_uppercase().as_str(),
            "ADD"
                | "ALL"
                | "ALTER"
                | "AND"
                | "AS"
                | "ASC"
                | "BEGIN"
                | "BETWEEN"
                | "BY"
                | "CASE"
                | "COMMIT"
                | "CREATE"
                | "DEFAULT"
                | "DELETE"
                | "DESC"
                | "DISTINCT"
                | "DROP"
                | "ELSE"
                | "END"
                | "EXISTS"
                | "FALSE"
                | "FOREIGN"
                | "FROM"
                | "GROUP"
                | "HAVING"
                | "IN"
                | "INDEX"
                | "INNER"
                | "INSERT"
                | "INTO"
                | "IS"
                | "JOIN"
                | "KEY"
                | "LEFT"
                | "LIKE"
                | "LIMIT"
                | "NOT"
                | "NULL"
                | "OFFSET"
                | "ON"
                | "OR"
                | "ORDER"
                | "OUTER"
                | "PRIMARY"
                | "REFERENCES"
                | "RETURNING"
                | "RIGHT"
                | "ROLLBACK"
                | "SELECT"
                | "SET"
                | "TABLE"
                | "THEN"
                | "TRUE"
                | "UNION"
                | "UNIQUE"
                | "UPDATE"
                | "VALUES"
                | "VIEW"
                | "WHEN"
                | "WHERE"
                | "WITH"
        ),
        CodeLanguage::Generic => matches!(
            word,
            "async"
                | "await"
                | "break"
                | "case"
                | "class"
                | "const"
                | "continue"
                | "def"
                | "else"
                | "enum"
                | "export"
                | "false"
                | "False"
                | "fn"
                | "for"
                | "from"
                | "func"
                | "function"
                | "if"
                | "import"
                | "in"
                | "let"
                | "match"
                | "nil"
                | "none"
                | "None"
                | "null"
                | "pub"
                | "return"
                | "struct"
                | "switch"
                | "true"
                | "True"
                | "type"
                | "use"
                | "var"
                | "while"
        ),
        CodeLanguage::Html | CodeLanguage::Css => false,
    }
}

fn is_builtin_type(lang: CodeLanguage, word: &str) -> bool {
    match lang {
        CodeLanguage::Rust => matches!(
            word,
            "bool"
                | "char"
                | "str"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "f32"
                | "f64"
                | "String"
                | "Vec"
                | "Option"
                | "Result"
                | "Box"
                | "Rc"
                | "Arc"
                | "RefCell"
                | "Cell"
                | "HashMap"
                | "HashSet"
        ),
        CodeLanguage::Python => matches!(
            word,
            "str"
                | "int"
                | "float"
                | "bool"
                | "bytes"
                | "list"
                | "dict"
                | "set"
                | "tuple"
                | "object"
                | "Any"
                | "Optional"
                | "Union"
                | "Sequence"
                | "Mapping"
                | "Callable"
        ),
        CodeLanguage::JsTs => matches!(
            word,
            "string"
                | "number"
                | "boolean"
                | "bigint"
                | "symbol"
                | "any"
                | "unknown"
                | "never"
                | "object"
                | "Array"
                | "Promise"
                | "Record"
                | "Map"
                | "Set"
        ),
        CodeLanguage::C | CodeLanguage::Cpp => matches!(
            word,
            "void"
                | "bool"
                | "char"
                | "short"
                | "int"
                | "long"
                | "float"
                | "double"
                | "signed"
                | "unsigned"
                | "size_t"
                | "ssize_t"
                | "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "int8_t"
                | "int16_t"
                | "int32_t"
                | "int64_t"
                | "string"
                | "vector"
        ),
        CodeLanguage::Go => matches!(
            word,
            "bool"
                | "byte"
                | "error"
                | "float32"
                | "float64"
                | "int"
                | "int8"
                | "int16"
                | "int32"
                | "int64"
                | "rune"
                | "string"
                | "uint"
                | "uint8"
                | "uint16"
                | "uint32"
                | "uint64"
                | "uintptr"
                | "any"
        ),
        CodeLanguage::Java => matches!(
            word,
            "boolean"
                | "byte"
                | "char"
                | "double"
                | "float"
                | "int"
                | "long"
                | "short"
                | "String"
                | "List"
                | "Map"
                | "Set"
                | "Optional"
        ),
        CodeLanguage::Swift => matches!(
            word,
            "Bool"
                | "Int"
                | "UInt"
                | "Float"
                | "Double"
                | "String"
                | "Character"
                | "Array"
                | "Dictionary"
                | "Set"
                | "Optional"
                | "Result"
                | "Void"
                | "Any"
        ),
        CodeLanguage::Sql => matches!(
            word.to_ascii_uppercase().as_str(),
            "INT"
                | "INTEGER"
                | "BIGINT"
                | "SMALLINT"
                | "TEXT"
                | "VARCHAR"
                | "CHAR"
                | "BOOLEAN"
                | "BOOL"
                | "FLOAT"
                | "DOUBLE"
                | "REAL"
                | "NUMERIC"
                | "DECIMAL"
                | "DATE"
                | "TIMESTAMP"
                | "JSON"
                | "JSONB"
                | "UUID"
                | "BLOB"
        ),
        _ => false,
    }
}

fn is_shell_builtin(word: &str) -> bool {
    matches!(
        word,
        "echo"
            | "printf"
            | "cd"
            | "pwd"
            | "test"
            | "read"
            | "grep"
            | "sed"
            | "awk"
            | "find"
            | "xargs"
            | "curl"
            | "git"
            | "cargo"
            | "nix"
            | "python3"
            | "mkdir"
            | "rm"
            | "cp"
            | "mv"
            | "ls"
            | "cat"
            | "chmod"
    )
}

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

fn highlight_json(code: &str) -> Vec<SyntaxSpan> {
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

fn highlight_toml(code: &str) -> Vec<SyntaxSpan> {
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

fn highlight_yaml(code: &str) -> Vec<SyntaxSpan> {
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

fn highlight_html(code: &str) -> Vec<SyntaxSpan> {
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

fn highlight_css(code: &str) -> Vec<SyntaxSpan> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn slice_span(src: &str, span: SyntaxSpan) -> String {
        src.chars()
            .skip(span.char_start)
            .take(span.char_end - span.char_start)
            .collect()
    }

    fn has_token(src: &str, lang: &str, text: &str, kind: SyntaxTokenKind) -> bool {
        let spans = scan_code_tokens(src, Some(lang));
        spans
            .iter()
            .any(|s| s.kind == kind && slice_span(src, *s) == text)
    }

    #[test]
    fn scans_all_sixteen_languages_accurately() {
        let cases: &[(&str, &str, &str, SyntaxTokenKind)] = &[
            (
                "rust",
                "#[derive(Debug)]\npub fn run(x: usize) -> String { let s = \"中文\"; println!(\"{}\", x); /* 注 */ s } // 42\n",
                "fn",
                SyntaxTokenKind::Keyword,
            ),
            (
                "python",
                "@cache\ndef greet(n: int) -> str:\n    # 注释\n    return f\"hi {n}\"\n",
                "def",
                SyntaxTokenKind::Keyword,
            ),
            (
                "ts",
                "export function render(v: number): string { return `ok ${v}`; }\n",
                "export",
                SyntaxTokenKind::Keyword,
            ),
            (
                "c",
                "#include <stdio.h>\nint main() { return 0; }\n",
                "#include",
                SyntaxTokenKind::Attribute,
            ),
            (
                "cpp",
                "constexpr int add(int a, int b) { return a + b; }\n",
                "constexpr",
                SyntaxTokenKind::Keyword,
            ),
            (
                "go",
                "func main() { msg := `hello`; _ = msg }\n",
                "func",
                SyntaxTokenKind::Keyword,
            ),
            (
                "java",
                "public class App { String name = \"a\"; }\n",
                "class",
                SyntaxTokenKind::Keyword,
            ),
            (
                "swift",
                "struct View { let count: Int = 3 }\n",
                "struct",
                SyntaxTokenKind::Keyword,
            ),
            (
                "sh",
                "export PATH=\"$HOME/bin\"\necho --flag\n",
                "export",
                SyntaxTokenKind::Keyword,
            ),
            (
                "json",
                "{ \"theme\": \"mocha\", \"count\": 42, \"ok\": true }\n",
                "\"theme\"",
                SyntaxTokenKind::Attribute,
            ),
            (
                "toml",
                "inherits = \"kanagawa_wave\"\n\"ui.background\" = { bg = \"bg\" }\n[palette]\nbg = \"#1F1F28\"\n",
                "\"ui.background\"",
                SyntaxTokenKind::Attribute,
            ),
            (
                "yaml",
                "title: \"demo\"\nenabled: true\ncount: 7\n",
                "title",
                SyntaxTokenKind::Attribute,
            ),
            (
                "sql",
                "-- query\nSELECT id FROM notes WHERE active = TRUE;\n",
                "SELECT",
                SyntaxTokenKind::Keyword,
            ),
            (
                "html",
                "<!-- c -->\n<div class=\"card\">hi</div>\n",
                "div",
                SyntaxTokenKind::Keyword,
            ),
            (
                "css",
                ".panel { color: #1e1e2e; padding: 12px; }\n",
                "padding",
                SyntaxTokenKind::Attribute,
            ),
            (
                "unknown",
                "# note\nfn demo() { return 1; }\n",
                "return",
                SyntaxTokenKind::Keyword,
            ),
        ];
        assert_eq!(cases.len(), 16);
        for &(lang, src, expected, kind) in cases {
            assert!(
                has_token(src, lang, expected, kind),
                "lang={lang} missing {expected:?} ({kind:?}) in {:?}",
                scan_code_tokens(src, Some(lang))
                    .into_iter()
                    .map(|s| (slice_span(src, s), s.kind))
                    .collect::<Vec<_>>()
            );
        }

        // Verify extra detail tokens on Rust, TOML, CSS, JSON.
        let rust_src = "pub fn f() { /* 中文😀 */ let v = 42u32; println!(\"hi\"); }";
        assert!(has_token(
            rust_src,
            "rust",
            "/* 中文😀 */",
            SyntaxTokenKind::Comment
        ));
        assert!(has_token(
            rust_src,
            "rust",
            "42u32",
            SyntaxTokenKind::Number
        ));
        assert!(has_token(
            rust_src,
            "rust",
            "println!",
            SyntaxTokenKind::Attribute
        ));

        let toml_src = "[[agent.profiles]]\nname = \"a\"\n";
        assert!(has_token(
            toml_src,
            "toml",
            "[[agent.profiles]]",
            SyntaxTokenKind::Type
        ));
        assert!(has_token(
            toml_src,
            "toml",
            "name",
            SyntaxTokenKind::Attribute
        ));
        assert!(has_token(
            toml_src,
            "toml",
            "\"a\"",
            SyntaxTokenKind::String
        ));
    }

    #[test]
    fn oversize_code_block_falls_back_to_plain_text() {
        let ok = "a".repeat(16) + " fn ok() {}\n";
        assert!(!scan_code_tokens(&ok, Some("rust")).is_empty());

        let mut big = "fn main() { let x = 1; }\n".repeat(6000);
        assert!(big.len() > MAX_HIGHLIGHT_BYTES);
        assert!(scan_code_tokens(&big, Some("rust")).is_empty());

        big.truncate(MAX_HIGHLIGHT_BYTES + 1);
        assert!(scan_code_tokens(&big, Some("rust")).is_empty());
    }

    #[test]
    fn extract_fence_language_handles_prefixes_and_fences() {
        assert_eq!(extract_fence_language("```rust"), Some("rust".into()));
        assert_eq!(
            extract_fence_language("  ~~~python title=demo"),
            Some("python".into())
        );
        assert_eq!(
            extract_fence_language("> - ```toml,copy"),
            Some("toml".into())
        );
        assert_eq!(extract_fence_language("1. ```js"), Some("js".into()));
        assert_eq!(extract_fence_language("```"), None);
        assert_eq!(extract_fence_language("    indented"), None);
    }

    #[test]
    fn fenced_code_model_expands_on_collision_and_maps_offsets() {
        let raw = "  ```rust title=x\r\n  fn main() {}\r\n  ```\r\n";
        let mut model = FencedCodeModel::parse(raw).expect("valid fence");
        assert_eq!(model.fence_char(), '`');
        assert_eq!(model.opening_fence_len(), 3);
        assert_eq!(model.language().as_deref(), Some("rust"));
        assert_eq!(model.body(), "fn main() {}");
        assert_eq!(model.serialize(), raw);

        // Collision with triple backticks expands both fences to 4.
        assert!(model.set_body("let s = \"\";\n```\nnested\n```"));
        assert_eq!(model.effective_fence_len(), 4);
        let expanded = model.serialize();
        assert!(expanded.starts_with("  ````rust title=x\r\n"));
        assert!(expanded.ends_with("\r\n  ````\r\n"));

        let body_off = model.body().find("nested").unwrap();
        let src_off = model.body_char_offset_to_source_offset(body_off);
        let extracted: String = expanded.chars().skip(src_off).take(6).collect();
        assert_eq!(extracted, "nested");

        // Tilde collision expands to 4 tildes.
        let mut tilde = FencedCodeModel::parse("~~~sh\necho hi\n~~~").unwrap();
        tilde.set_body("~~~\necho");
        assert_eq!(tilde.effective_fence_len(), 4);
        assert!(tilde.serialize().starts_with("~~~~sh\n"));
        assert!(tilde.serialize().ends_with("\n~~~~"));

        // Empty block round-trips without adding phantom blank line.
        let empty = FencedCodeModel::parse("```toml\n```\n").unwrap();
        assert_eq!(empty.body(), "");
        assert_eq!(empty.serialize(), "```toml\n```\n");
    }

    #[test]
    fn extension_mapping_covers_companion_plain_text_files() {
        assert_eq!(label_for_extension("toml"), Some("toml"));
        assert_eq!(label_for_extension(".JSON"), Some("json"));
        assert_eq!(label_for_extension("yaml"), Some("yaml"));
        assert_eq!(label_for_extension("yml"), Some("yaml"));
        assert_eq!(label_for_extension("sh"), Some("sh"));
        assert_eq!(
            CodeLanguage::from_extension("toml"),
            Some(CodeLanguage::Toml)
        );
        assert_eq!(label_for_extension("txt"), None);
    }
}
