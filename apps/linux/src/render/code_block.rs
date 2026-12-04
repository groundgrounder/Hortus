// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读态独立原生代码块卡片与零外部依赖轻量词法高亮器。
//!
//! 内部采用只读原生 `gtk4::TextView` + `gtk4::TextBuffer`（零 WebView），
//! 保留自由框选、复制、`FindBar` 跨段全文查找与横向滚动（挂载纵滚透传）。

#[cfg(any(test, feature = "automation"))]
use crate::platform::style::contrast_ratio;
use crate::platform::style::{
    ThemeContext, adjust_for_contrast, blend_rgba, composite_over, palette_for_theme_with,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const CODE_CARD_DARK_BASE: gdk::RGBA =
    gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
const CODE_CARD_LIGHT_BASE: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
const CODE_CARD_DARK_TINT_ALPHA: f32 = 0.058;
const CODE_CARD_LIGHT_TINT_ALPHA: f32 = 0.058;
const COPY_FEEDBACK_MS: u64 = 1600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

/// 从 Markdown 围栏起始行（可带前导空格、引用 `>` 或列表标记）提取语言标识。
/// 缩进代码块或无标注围栏返回 `None`。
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
    // 兼容列表项内围栏（如 "- ```rust" 或 "1. ```python"）。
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Attribute,
}

impl SyntaxKind {
    fn tag_name(self) -> &'static str {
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
    pub char_start: i32,
    pub char_end: i32,
    pub kind: SyntaxKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeSyntaxPalette {
    pub card_bg: gdk::RGBA,
    pub plain: gdk::RGBA,
    pub keyword: gdk::RGBA,
    pub string: gdk::RGBA,
    pub comment: gdk::RGBA,
    pub number: gdk::RGBA,
    pub type_name: gdk::RGBA,
    pub function: gdk::RGBA,
    pub attribute: gdk::RGBA,
}

/// 按当前暗色/亮色/高对比度与强调色上下文合成代码卡片语法高亮调色板。
/// 通过共享 WCAG 2.1 对比度函数保证各词法类别在代码卡片底色上清晰易读：
/// - 标准模式：正文/关键字/字符串/数字/类型/函数/属性 `>= 4.5:1`，注释 `>= 3.5:1`；
/// - 高对比度：主要类别 `>= 7.0:1`，注释 `>= 4.5:1`。
pub fn code_syntax_palette_for(ctx: ThemeContext) -> CodeSyntaxPalette {
    let card_bg = if ctx.is_dark {
        composite_over(
            &gdk::RGBA::new(1.0, 1.0, 1.0, CODE_CARD_DARK_TINT_ALPHA),
            &CODE_CARD_DARK_BASE,
        )
    } else {
        composite_over(
            &gdk::RGBA::new(
                51.0 / 255.0,
                51.0 / 255.0,
                56.0 / 255.0,
                CODE_CARD_LIGHT_TINT_ALPHA,
            ),
            &CODE_CARD_LIGHT_BASE,
        )
    };
    let min_main = if ctx.high_contrast { 7.0 } else { 4.8 };
    let min_plain = if ctx.high_contrast { 9.0 } else { 7.0 };
    let min_comment = if ctx.high_contrast { 4.6 } else { 3.6 };

    let accent_opaque =
        gdk::RGBA::new(ctx.accent.red(), ctx.accent.green(), ctx.accent.blue(), 1.0);

    if ctx.is_dark {
        let fn_base = blend_rgba(&gdk::RGBA::new(0.49, 0.74, 0.98, 1.0), &accent_opaque, 0.25);
        CodeSyntaxPalette {
            card_bg,
            plain: adjust_for_contrast(gdk::RGBA::new(0.93, 0.94, 0.96, 1.0), &card_bg, min_plain),
            keyword: adjust_for_contrast(gdk::RGBA::new(0.79, 0.59, 0.97, 1.0), &card_bg, min_main),
            string: adjust_for_contrast(gdk::RGBA::new(0.55, 0.85, 0.61, 1.0), &card_bg, min_main),
            comment: adjust_for_contrast(
                gdk::RGBA::new(0.58, 0.62, 0.68, 1.0),
                &card_bg,
                min_comment,
            ),
            number: adjust_for_contrast(gdk::RGBA::new(0.95, 0.70, 0.47, 1.0), &card_bg, min_main),
            type_name: adjust_for_contrast(
                gdk::RGBA::new(0.47, 0.82, 0.87, 1.0),
                &card_bg,
                min_main,
            ),
            function: adjust_for_contrast(fn_base, &card_bg, min_main),
            attribute: adjust_for_contrast(
                gdk::RGBA::new(0.94, 0.58, 0.62, 1.0),
                &card_bg,
                min_main,
            ),
        }
    } else {
        let fn_base = blend_rgba(&gdk::RGBA::new(0.11, 0.36, 0.74, 1.0), &accent_opaque, 0.25);
        CodeSyntaxPalette {
            card_bg,
            plain: adjust_for_contrast(gdk::RGBA::new(0.14, 0.15, 0.18, 1.0), &card_bg, min_plain),
            keyword: adjust_for_contrast(gdk::RGBA::new(0.44, 0.18, 0.67, 1.0), &card_bg, min_main),
            string: adjust_for_contrast(gdk::RGBA::new(0.11, 0.44, 0.23, 1.0), &card_bg, min_main),
            comment: adjust_for_contrast(
                gdk::RGBA::new(0.38, 0.42, 0.47, 1.0),
                &card_bg,
                min_comment,
            ),
            number: adjust_for_contrast(gdk::RGBA::new(0.65, 0.30, 0.04, 1.0), &card_bg, min_main),
            type_name: adjust_for_contrast(
                gdk::RGBA::new(0.05, 0.41, 0.46, 1.0),
                &card_bg,
                min_main,
            ),
            function: adjust_for_contrast(fn_base, &card_bg, min_main),
            attribute: adjust_for_contrast(
                gdk::RGBA::new(0.64, 0.15, 0.28, 1.0),
                &card_bg,
                min_main,
            ),
        }
    }
}

/// 格式化代码卡片底色与各语法类别的 WCAG 2.1 对比度摘要（用于遥测与验收日志）。
#[cfg(any(test, feature = "automation"))]
pub fn format_contrast_report(ctx: ThemeContext) -> String {
    let p = code_syntax_palette_for(ctx);
    let fmt_rgb = |c: &gdk::RGBA| {
        format!(
            "rgb({},{},{})",
            (c.red() * 255.0).round() as u8,
            (c.green() * 255.0).round() as u8,
            (c.blue() * 255.0).round() as u8
        )
    };
    format!(
        "dark={} high_contrast={} card_bg={} plain={:.2}:1 keyword={:.2}:1 string={:.2}:1 number={:.2}:1 type={:.2}:1 function={:.2}:1 attribute={:.2}:1 comment={:.2}:1",
        ctx.is_dark,
        ctx.high_contrast,
        fmt_rgb(&p.card_bg),
        contrast_ratio(&p.plain, &p.card_bg),
        contrast_ratio(&p.keyword, &p.card_bg),
        contrast_ratio(&p.string, &p.card_bg),
        contrast_ratio(&p.number, &p.card_bg),
        contrast_ratio(&p.type_name, &p.card_bg),
        contrast_ratio(&p.function, &p.card_bg),
        contrast_ratio(&p.attribute, &p.card_bg),
        contrast_ratio(&p.comment, &p.card_bg),
    )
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
        // 可选数字类型后缀（如 Rust `u32`/`f64`、C `UL`）或 CSS 单位（`px`/`em`/`%`）。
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

fn push_span(spans: &mut Vec<SyntaxSpan>, start: usize, end: usize, kind: SyntaxKind) {
    if end > start {
        spans.push(SyntaxSpan {
            char_start: start as i32,
            char_end: end as i32,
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

/// 对源码文本执行确定性、零外部依赖的轻量词法高亮，返回以 Unicode 字符偏移表示的语义区间。
pub fn highlight_code(code: &str, language: Option<&str>) -> Vec<SyntaxSpan> {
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

        // 注释
        if lang == CodeLanguage::Sql && s.starts_with("--") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            at_line_start = false;
            continue;
        }
        if matches!(lang, CodeLanguage::Python | CodeLanguage::Generic) && ch == '#' {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            at_line_start = false;
            continue;
        }
        if !matches!(lang, CodeLanguage::Python) && s.starts_with("//") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            at_line_start = false;
            continue;
        }
        if !matches!(lang, CodeLanguage::Python) && s.starts_with("/*") {
            s.bump_str("/*");
            s.consume_until("*/");
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            at_line_start = false;
            continue;
        }

        // Rust 属性 `#[...]` / `#![...]`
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            at_line_start = false;
            continue;
        }

        // C/C++ 预处理指令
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            at_line_start = false;
            continue;
        }

        // 装饰器 / 注解（Python / JS/TS / Java / Swift）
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            }
            at_line_start = false;
            continue;
        }

        // Python 三引号与前缀字符串（f"...", r"...", b"...", fr"..."）
        if lang == CodeLanguage::Python {
            if s.starts_with("\"\"\"") {
                s.consume_triple_quoted("\"\"\"");
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
                at_line_start = false;
                continue;
            }
            if s.starts_with("'''") {
                s.consume_triple_quoted("'''");
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
                at_line_start = false;
                continue;
            }
        }

        // Rust 原始字符串 `r#"..."#` / `r"..."` 或字节字符串 `b"..."`
        if lang == CodeLanguage::Rust {
            if let Some(hashes) = rust_raw_string_hashes(s.rest()) {
                s.bump(); // 'r'
                for _ in 0..hashes {
                    s.bump(); // '#'
                }
                s.bump(); // '"'
                let closing = format!("\"{}", "#".repeat(hashes));
                s.consume_until(&closing);
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
                at_line_start = false;
                continue;
            }
            if s.starts_with("b\"") {
                s.bump();
                s.consume_quoted('"', true);
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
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

        // 常规字符串与模板字符串
        if ch == '"'
            || (ch == '\'' && lang != CodeLanguage::Rust)
            || (ch == '`' && matches!(lang, CodeLanguage::JsTs | CodeLanguage::Go))
        {
            let multiline = ch == '`' || lang == CodeLanguage::Rust || lang == CodeLanguage::Sql;
            s.consume_quoted(ch, multiline);
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
            at_line_start = false;
            prev_decl_fn = false;
            continue;
        }

        // 数字
        if ch.is_ascii_digit() {
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Number);
            at_line_start = false;
            prev_decl_fn = false;
            continue;
        }

        // 标识符、关键字、类型、宏、函数名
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
            // Rust 宏调用 `ident!`
            if lang == CodeLanguage::Rust && s.peek() == Some('!') {
                s.bump();
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
                at_line_start = false;
                prev_decl_fn = false;
                continue;
            }

            let next_non_ws = next_non_ws_char(s.rest());
            if is_keyword(lang, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Keyword);
                prev_decl_fn = matches!(word, "fn" | "def" | "func" | "function");
            } else if is_builtin_type(lang, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Type);
                prev_decl_fn = false;
            } else if prev_decl_fn || next_non_ws == Some('(') {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Function);
                prev_decl_fn = false;
            } else if is_pascal_case(word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Type);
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

fn consume_rust_tick(s: &mut Scanner<'_>) -> Option<SyntaxKind> {
    let rest = s.rest();
    let mut chars = rest.chars();
    let _ = chars.next()?; // '\''
    match chars.next() {
        Some('\\') => {
            s.bump(); // '\''
            s.bump(); // '\\'
            while let Some(c) = s.bump() {
                if c == '\'' || c == '\n' {
                    break;
                }
            }
            Some(SyntaxKind::String)
        }
        Some(c) if c != '\'' && c != '\n' => {
            if chars.next() == Some('\'') {
                // 字符字面量 `'a'`
                s.bump();
                s.bump();
                s.bump();
                Some(SyntaxKind::String)
            } else if is_ident_start(c) {
                // 生命周期 `'a` / `'static`
                s.bump();
                while let Some(ch) = s.peek() {
                    if is_ident_continue(ch) {
                        s.bump();
                    } else {
                        break;
                    }
                }
                Some(SyntaxKind::Attribute)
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            prev_ws_or_start = false;
            continue;
        }
        if matches!(ch, '"' | '\'' | '`') {
            s.consume_quoted(ch, false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            prev_ws_or_start = false;
            continue;
        }
        if ch.is_ascii_digit() && prev_ws_or_start {
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Number);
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            } else if is_keyword(CodeLanguage::Shell, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Keyword);
            } else if is_shell_builtin(word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Function);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            continue;
        }
        if s.starts_with("/*") {
            s.bump_str("/*");
            s.consume_until("*/");
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            continue;
        }
        if ch == '"' {
            s.consume_quoted('"', false);
            let kind = if next_non_ws_char(s.rest()) == Some(':') {
                SyntaxKind::Attribute
            } else {
                SyntaxKind::String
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Number);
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Keyword);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Type);
            at_line_start = false;
            continue;
        }
        if s.starts_with("\"\"\"") {
            s.consume_triple_quoted("\"\"\"");
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
            at_line_start = false;
            continue;
        }
        if s.starts_with("'''") {
            s.consume_triple_quoted("'''");
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
            at_line_start = false;
            continue;
        }
        if matches!(ch, '"' | '\'') {
            s.consume_quoted(ch, false);
            let kind = if at_line_start && next_non_ws_char(s.rest()) == Some('=') {
                SyntaxKind::Attribute
            } else {
                SyntaxKind::String
            };
            push_span(&mut spans, start_char, s.char_pos, kind);
            at_line_start = false;
            continue;
        }
        if ch.is_ascii_digit() {
            s.consume_number(false);
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Number);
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            } else if is_keyword(CodeLanguage::Toml, word) {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Keyword);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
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
                SyntaxKind::Attribute
            } else {
                SyntaxKind::String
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
                    SyntaxKind::Attribute,
                );
                s.bump(); // ':'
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Number);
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Keyword);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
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
                SyntaxKind::Keyword
            } else {
                SyntaxKind::Attribute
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
            continue;
        }
        if s.starts_with("//") {
            s.consume_to_eol();
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Comment);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::String);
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
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Keyword);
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
                    SyntaxKind::Number
                } else {
                    SyntaxKind::Type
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Type);
            }
            continue;
        }
        if ch.is_ascii_digit() {
            s.consume_number(true);
            push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Number);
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
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Function);
            } else if in_block && next == Some(':') {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Attribute);
            } else if !in_block {
                push_span(&mut spans, start_char, s.char_pos, SyntaxKind::Type);
            }
            continue;
        }
        s.bump();
    }
    spans
}

fn create_code_tag_table(ctx: ThemeContext) -> gtk4::TextTagTable {
    let table = gtk4::TextTagTable::new();
    table.add(&gtk4::TextTag::builder().name("syn_plain").build());
    table.add(
        &gtk4::TextTag::builder()
            .name("syn_keyword")
            .weight(600)
            .build(),
    );
    table.add(&gtk4::TextTag::builder().name("syn_string").build());
    table.add(
        &gtk4::TextTag::builder()
            .name("syn_comment")
            .style(pango::Style::Italic)
            .build(),
    );
    table.add(&gtk4::TextTag::builder().name("syn_number").build());
    table.add(&gtk4::TextTag::builder().name("syn_type").build());
    table.add(&gtk4::TextTag::builder().name("syn_function").build());
    table.add(&gtk4::TextTag::builder().name("syn_attribute").build());
    // 查找高亮标签置于最高优先级，确保 Ctrl+F 命中覆盖语法着色。
    table.add(&gtk4::TextTag::builder().name("find_match").build());
    table.add(&gtk4::TextTag::builder().name("find_current").build());
    apply_code_tag_table_theme(&table, ctx);
    table
}

pub fn apply_code_tag_table_theme(table: &gtk4::TextTagTable, ctx: ThemeContext) {
    let syn = code_syntax_palette_for(ctx);
    let base = palette_for_theme_with(ctx.is_dark, ctx.accent, ctx.high_contrast);
    let set_fg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_foreground_rgba(Some(rgba));
        }
    };
    let set_bg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_background_rgba(Some(rgba));
        }
    };
    set_fg("syn_plain", &syn.plain);
    set_fg("syn_keyword", &syn.keyword);
    set_fg("syn_string", &syn.string);
    set_fg("syn_comment", &syn.comment);
    set_fg("syn_number", &syn.number);
    set_fg("syn_type", &syn.type_name);
    set_fg("syn_function", &syn.function);
    set_fg("syn_attribute", &syn.attribute);
    set_bg("find_match", &base.find_match_bg);
    set_bg("find_current", &base.find_current_bg);
}

/// 超过 128 KiB 的超大代码块自动降级为纯文本着色，防止主线程词法扫描卡顿。
pub const MAX_CODE_HIGHLIGHT_BYTES: usize = 128 * 1024;

/// 供代码卡片（初始化与编辑态实时词法刷新）共享的零副作用语法着色函数：
/// 仅增删 `syn_*` 标签，绝不触碰 `find_match`/`find_current` 与缓冲区原生撤销栈。
pub fn apply_code_syntax_highlighting(buffer: &gtk4::TextBuffer, language: Option<&str>) {
    apply_code_plain_only(buffer);
    let max_chars = buffer.char_count();
    if max_chars <= 0 || (max_chars as usize) > MAX_CODE_HIGHLIGHT_BYTES {
        return;
    }
    let full_start = buffer.start_iter();
    let full_end = buffer.end_iter();
    let code = buffer.text(&full_start, &full_end, false);
    if code.len() > MAX_CODE_HIGHLIGHT_BYTES {
        return;
    }

    let table = buffer.tag_table();
    let tags = [
        table.lookup(SyntaxKind::Keyword.tag_name()),
        table.lookup(SyntaxKind::String.tag_name()),
        table.lookup(SyntaxKind::Comment.tag_name()),
        table.lookup(SyntaxKind::Number.tag_name()),
        table.lookup(SyntaxKind::Type.tag_name()),
        table.lookup(SyntaxKind::Function.tag_name()),
        table.lookup(SyntaxKind::Attribute.tag_name()),
    ];

    let spans = highlight_code(&code, language);
    let mut cursor = buffer.start_iter();
    let mut cursor_off = 0i32;
    for span in spans {
        let cs = span.char_start.clamp(0, max_chars);
        let ce = span.char_end.clamp(0, max_chars);
        if cs >= ce {
            continue;
        }
        let tag_idx = match span.kind {
            SyntaxKind::Keyword => 0,
            SyntaxKind::String => 1,
            SyntaxKind::Comment => 2,
            SyntaxKind::Number => 3,
            SyntaxKind::Type => 4,
            SyntaxKind::Function => 5,
            SyntaxKind::Attribute => 6,
        };
        let Some(ref tag) = tags[tag_idx] else {
            continue;
        };
        if cs >= cursor_off {
            cursor.forward_chars(cs - cursor_off);
        } else {
            cursor.set_offset(cs);
        }
        let mut e_it = cursor;
        e_it.forward_chars(ce - cs);
        buffer.apply_tag(tag, &cursor, &e_it);
        cursor = e_it;
        cursor_off = ce;
    }
}

/// 仅清空语法高亮标签并应用基础正文色（用于超大代码块防卡顿降级路径）。
pub fn apply_code_plain_only(buffer: &gtk4::TextBuffer) {
    const SYN_TAGS: [&str; 8] = [
        "syn_plain",
        "syn_keyword",
        "syn_string",
        "syn_comment",
        "syn_number",
        "syn_type",
        "syn_function",
        "syn_attribute",
    ];
    let full_start = buffer.start_iter();
    let full_end = buffer.end_iter();
    let table = buffer.tag_table();
    for name in SYN_TAGS {
        if let Some(tag) = table.lookup(name) {
            buffer.remove_tag(&tag, &full_start, &full_end);
        }
    }
    buffer.apply_tag_by_name("syn_plain", &full_start, &full_end);
}

/// 阅读态与编辑态共享原生代码块卡片句柄：保留只读 `GtkTextView` 交互、`FindBar` 查找、编辑按钮挂载与主题实时刷新。
#[derive(Clone)]
pub struct CodeBlockCard {
    root: gtk4::Widget,
    text_view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    tools_box: gtk4::Box,
    copy_btn: gtk4::Button,
    has_header: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    hscroll: gtk4::ScrolledWindow,
    language: Option<String>,
}

impl CodeBlockCard {
    pub fn widget(&self) -> &gtk4::Widget {
        &self.root
    }

    pub fn text_view(&self) -> &gtk4::TextView {
        &self.text_view
    }

    pub fn buffer(&self) -> &gtk4::TextBuffer {
        &self.buffer
    }

    pub fn tools_box(&self) -> &gtk4::Box {
        &self.tools_box
    }

    #[cfg(test)]
    pub fn hscroll(&self) -> &gtk4::ScrolledWindow {
        &self.hscroll
    }

    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    pub fn contains_widget(&self, widget: &gtk4::Widget) -> bool {
        widget == &self.root || widget.is_ancestor(&self.root)
    }

    pub fn code_text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false)
            .to_string()
    }

    /// 原地重刷全部词法高亮标签（不干扰缓冲区原生撤销栈）。
    pub fn rehighlight(&self) {
        apply_code_syntax_highlighting(&self.buffer, self.language.as_deref());
    }

    /// 在右上角工具区（有语言顶栏时位于复制按钮左侧，无顶栏时置于轻量悬浮胶囊内）前置附加动作按钮（如编辑态“编辑源码”铅笔钮）。
    pub fn prepend_action_button(&self, btn: &gtk4::Button) {
        btn.add_css_class("flat");
        btn.add_css_class("hortus-code-copy-btn");
        btn.set_focus_on_click(false);
        btn.set_valign(gtk4::Align::Center);
        if !self.has_header {
            self.copy_btn.remove_css_class("hortus-code-copy-floating");
            self.copy_btn.set_valign(gtk4::Align::Center);
            self.tools_box.add_css_class("hortus-code-tools-floating");
            self.text_view.set_right_margin(72);
        }
        self.tools_box.prepend(btn);
    }

    /// 原地同步代码卡片语法高亮与查找高亮配色（无控件重建、无引用循环）。
    pub fn apply_theme(&self, ctx: ThemeContext) {
        apply_code_tag_table_theme(&self.buffer.tag_table(), ctx);
    }
}

fn build_copy_button(buffer: &gtk4::TextBuffer, floating: bool) -> gtk4::Button {
    let btn = gtk4::Button::from_icon_name("edit-copy-symbolic");
    btn.add_css_class("flat");
    btn.add_css_class("hortus-code-copy-btn");
    if floating {
        btn.add_css_class("hortus-code-copy-floating");
        btn.set_halign(gtk4::Align::End);
        btn.set_valign(gtk4::Align::Start);
    } else {
        btn.set_halign(gtk4::Align::End);
        btn.set_valign(gtk4::Align::Center);
    }
    btn.set_focus_on_click(false);
    btn.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::CodeCopyTooltip)));

    let buf_weak = buffer.downgrade();
    let feedback_gen = Rc::new(Cell::new(0u64));
    btn.connect_clicked(move |button| {
        let Some(buf) = buf_weak.upgrade() else {
            return;
        };
        let code = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&code);
        }
        let next_gen = feedback_gen.get().wrapping_add(1);
        feedback_gen.set(next_gen);
        button.set_icon_name("emblem-ok-symbolic");
        button.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::CodeCopiedTooltip)));

        let btn_weak = button.downgrade();
        let gen_cb = Rc::clone(&feedback_gen);
        glib::timeout_add_local_once(Duration::from_millis(COPY_FEEDBACK_MS), move || {
            if gen_cb.get() != next_gen {
                return;
            }
            if let Some(b) = btn_weak.upgrade() {
                b.set_icon_name("edit-copy-symbolic");
                b.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::CodeCopyTooltip)));
            }
        });
    });
    btn
}

fn attach_double_click_open_source(
    target: &impl IsA<gtk4::Widget>,
    source_byte_start: u64,
    source_byte_end: u64,
    on_open_source: Rc<dyn Fn(u64, u64)>,
) {
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_pressed(move |gesture, n_press, _, _| {
        if n_press == 2 {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            (on_open_source)(source_byte_start, source_byte_end);
        }
    });
    target.add_controller(click);
}

/// 构造阅读态独立原生代码块卡片（只读，双击卡片任意非按钮区进入编辑源码）。
pub fn build_code_block_card(
    code: &str,
    language: Option<String>,
    source_byte_start: u64,
    source_byte_end: u64,
    on_open_source: Rc<dyn Fn(u64, u64)>,
) -> CodeBlockCard {
    build_code_block_card_inner(
        code,
        language,
        source_byte_start,
        source_byte_end,
        Some(on_open_source),
        true,
    )
}

/// 构造编辑态原位可编辑代码块卡片：保留完全一致的视觉外壳、顶栏与语法高亮，
/// 仅在顶栏语言区支持双击展开原始围栏 Markdown，代码正文区保留双击选词与单击原位编辑。
pub fn build_editable_code_block_card(
    code: &str,
    language: Option<String>,
    on_open_source: Rc<dyn Fn()>,
) -> CodeBlockCard {
    build_code_block_card_inner(
        code,
        language,
        0,
        0,
        Some(Rc::new(move |_, _| on_open_source())),
        false,
    )
}

fn build_code_block_card_inner(
    code: &str,
    language: Option<String>,
    source_byte_start: u64,
    source_byte_end: u64,
    on_open_source: Option<Rc<dyn Fn(u64, u64)>>,
    double_click_body_opens_source: bool,
) -> CodeBlockCard {
    let ctx = ThemeContext::current();
    let table = create_code_tag_table(ctx);
    let buffer = gtk4::TextBuffer::new(Some(&table));
    buffer.set_enable_undo(false);
    buffer.set_text(code);
    apply_code_syntax_highlighting(&buffer, language.as_deref());
    buffer.set_enable_undo(true);

    let has_header = language.as_deref().is_some_and(|l| !l.trim().is_empty());
    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::None)
        .left_margin(14)
        .right_margin(if has_header { 14 } else { 42 })
        .top_margin(10)
        .bottom_margin(10)
        .pixels_above_lines(0)
        .pixels_below_lines(0)
        .hexpand(true)
        .vexpand(false)
        .build();
    text_view.add_css_class("hortus-code-view");

    let hscroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(120)
        .hexpand(true)
        .halign(gtk4::Align::Fill)
        .child(&text_view)
        .build();
    hscroll.add_css_class("hortus-code-scroll");
    crate::platform::viewport::install_vertical_scroll_passthrough(&hscroll);

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    card.add_css_class("hortus-code-card");
    card.set_overflow(gtk4::Overflow::Hidden);
    card.set_hexpand(true);
    card.set_halign(gtk4::Align::Fill);

    let tools_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    let copy_btn;

    if let Some(ref lang_text) = language
        && !lang_text.trim().is_empty()
    {
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("hortus-code-header");
        header.set_hexpand(true);

        let lang_lbl = gtk4::Label::new(Some(lang_text.trim()));
        lang_lbl.add_css_class("hortus-code-lang");
        lang_lbl.set_halign(gtk4::Align::Start);
        lang_lbl.set_hexpand(true);
        lang_lbl.set_ellipsize(pango::EllipsizeMode::End);

        copy_btn = build_copy_button(&buffer, false);
        tools_box.set_halign(gtk4::Align::End);
        tools_box.set_valign(gtk4::Align::Center);
        tools_box.append(&copy_btn);
        header.append(&lang_lbl);
        header.append(&tools_box);
        if let Some(ref cb) = on_open_source {
            attach_double_click_open_source(
                &lang_lbl,
                source_byte_start,
                source_byte_end,
                Rc::clone(cb),
            );
        }
        card.append(&header);
        card.append(&hscroll);
    } else {
        let overlay = gtk4::Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_halign(gtk4::Align::Fill);
        overlay.set_child(Some(&hscroll));

        copy_btn = build_copy_button(&buffer, true);
        tools_box.set_halign(gtk4::Align::End);
        tools_box.set_valign(gtk4::Align::Start);
        tools_box.append(&copy_btn);
        overlay.add_overlay(&tools_box);
        overlay.set_measure_overlay(&tools_box, false);
        card.append(&overlay);
    }

    if double_click_body_opens_source && let Some(cb) = on_open_source {
        attach_double_click_open_source(&card, source_byte_start, source_byte_end, cb);
    }

    CodeBlockCard {
        root: card.upcast(),
        text_view,
        buffer,
        tools_box,
        copy_btn,
        has_header,
        hscroll,
        language: language.filter(|l| !l.trim().is_empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::style::DEFAULT_ACCENT_RGBA;

    #[test]
    fn extract_fence_language_handles_variants_and_indented_blocks() {
        assert_eq!(extract_fence_language("```python\n"), Some("python".into()));
        assert_eq!(
            extract_fence_language("  ```rust,no_run\n"),
            Some("rust".into())
        );
        assert_eq!(
            extract_fence_language("~~~ts title=\"demo.ts\"\r\n"),
            Some("ts".into())
        );
        assert_eq!(extract_fence_language("```c++\n"), Some("c++".into()));
        assert_eq!(
            extract_fence_language("> ```bash {.line-numbers}\n"),
            Some("bash".into())
        );
        assert_eq!(extract_fence_language("- ```json\n"), Some("json".into()));
        assert_eq!(extract_fence_language("```\n"), None);
        assert_eq!(extract_fence_language("~~~   \n"), None);
        assert_eq!(extract_fence_language("    let x = 1;\n"), None);
    }

    #[test]
    fn syntax_highlighter_covers_multiple_languages_with_unicode_safety() {
        let py = "# 注释：示例\n@dataclass\ndef next_step(question: str) -> str:\n    count = 42\n    return f\"Try {question} 🎉\"\n";
        let py_spans = highlight_code(py, Some("python"));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Function));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(py_spans.iter().any(|s| s.kind == SyntaxKind::String));
        let py_chars = py.chars().count() as i32;
        assert!(
            py_spans
                .iter()
                .all(|s| s.char_start >= 0 && s.char_end <= py_chars && s.char_start < s.char_end)
        );

        let rs = "#[derive(Debug)]\npub fn run<'a>(items: Vec<usize>) -> bool {\n    println!(\"ok {}\", 0x2A);\n    true // done\n}\n";
        let rs_spans = highlight_code(rs, Some("rust"));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Function));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(rs_spans.iter().any(|s| s.kind == SyntaxKind::Comment));

        let json = "{\n  \"name\": \"hortus\",\n  \"port\": 8080,\n  \"enabled\": true\n}\n";
        let json_spans = highlight_code(json, Some("json"));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(json_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));

        let sh =
            "# deploy\nexport MODE=\"fast\"\nif true; then\n  cargo test --offline $MODE\nfi\n";
        let sh_spans = highlight_code(sh, Some("bash"));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(sh_spans.iter().any(|s| s.kind == SyntaxKind::Function));

        let sql = "-- query\nSELECT id, title FROM notes WHERE count >= 3;\n";
        let sql_spans = highlight_code(sql, Some("sql"));
        assert!(sql_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(sql_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(sql_spans.iter().any(|s| s.kind == SyntaxKind::Number));

        let toml = "[package]\nname = \"hortus\"\nversion = 2\nedition = true\n";
        let toml_spans = highlight_code(toml, Some("toml"));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(toml_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));

        let yaml = "title: \"demo\"\ncount: 12\nactive: true # flag\n";
        let yaml_spans = highlight_code(yaml, Some("yaml"));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::String));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Number));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(yaml_spans.iter().any(|s| s.kind == SyntaxKind::Comment));

        let html = "<!-- note --><div class=\"card\">hi</div>";
        let html_spans = highlight_code(html, Some("html"));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::Comment));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::Keyword));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(html_spans.iter().any(|s| s.kind == SyntaxKind::String));

        let css = ".card { border-radius: 10px; color: #3584e4; }";
        let css_spans = highlight_code(css, Some("css"));
        assert!(css_spans.iter().any(|s| s.kind == SyntaxKind::Type));
        assert!(css_spans.iter().any(|s| s.kind == SyntaxKind::Attribute));
        assert!(css_spans.iter().any(|s| s.kind == SyntaxKind::Number));
    }

    #[test]
    fn code_syntax_palette_meets_wcag_in_dark_light_and_high_contrast() {
        let accents = [
            DEFAULT_ACCENT_RGBA,
            gdk::RGBA::new(0.90, 0.38, 0.0, 1.0),
            gdk::RGBA::new(0.18, 0.72, 0.44, 1.0),
        ];
        for is_dark in [false, true] {
            for high_contrast in [false, true] {
                let min_main = if high_contrast { 7.0 } else { 4.5 };
                let min_comment = if high_contrast { 4.5 } else { 3.5 };
                for accent in accents {
                    let ctx = ThemeContext {
                        is_dark,
                        high_contrast,
                        accent,
                    };
                    let p = code_syntax_palette_for(ctx);
                    for (name, color) in [
                        ("plain", &p.plain),
                        ("keyword", &p.keyword),
                        ("string", &p.string),
                        ("number", &p.number),
                        ("type_name", &p.type_name),
                        ("function", &p.function),
                        ("attribute", &p.attribute),
                    ] {
                        let ratio = contrast_ratio(color, &p.card_bg);
                        assert!(
                            ratio >= min_main,
                            "{name} contrast {ratio:.2} < {min_main} (dark={is_dark}, hc={high_contrast})"
                        );
                    }
                    let comment_ratio = contrast_ratio(&p.comment, &p.card_bg);
                    assert!(
                        comment_ratio >= min_comment,
                        "comment contrast {comment_ratio:.2} < {min_comment} (dark={is_dark}, hc={high_contrast})"
                    );
                }
                let report = format_contrast_report(ThemeContext {
                    is_dark,
                    high_contrast,
                    accent: DEFAULT_ACCENT_RGBA,
                });
                assert!(report.contains("card_bg=rgb("));
                assert!(report.contains("keyword="));
            }
        }
    }

    #[test]
    fn code_block_card_supports_theme_refresh_scroll_passthrough_and_zero_cycles() {
        if !crate::platform::style::ensure_gtk_test_thread() {
            return;
        }
        let code = "def next_step(question: str) -> str:\n    return f\"Try {question}\"  # comment with very long tail to verify WrapMode::None horizontal scrolling behavior\n";
        let card = build_code_block_card(code, Some("python".into()), 10, 120, Rc::new(|_, _| {}));
        assert_eq!(card.language(), Some("python"));
        assert_eq!(card.code_text(), code);
        assert_eq!(card.text_view().wrap_mode(), gtk4::WrapMode::None);
        assert!(!card.text_view().is_editable());
        assert_eq!(
            card.hscroll().hscrollbar_policy(),
            gtk4::PolicyType::Automatic
        );
        assert_eq!(card.hscroll().vscrollbar_policy(), gtk4::PolicyType::Never);

        let table = card.buffer().tag_table();
        let kw_tag = table.lookup("syn_keyword").expect("syn_keyword missing");
        assert!(card.buffer().start_iter().has_tag(&kw_tag));
        assert!(table.lookup("find_match").is_some());
        assert!(table.lookup("find_current").is_some());

        // 切换暗色/亮色主题同步刷新语法色
        card.apply_theme(ThemeContext {
            is_dark: false,
            high_contrast: false,
            accent: DEFAULT_ACCENT_RGBA,
        });
        let light_kw = kw_tag.foreground_rgba().unwrap();
        card.apply_theme(ThemeContext {
            is_dark: true,
            high_contrast: false,
            accent: DEFAULT_ACCENT_RGBA,
        });
        let dark_kw = kw_tag.foreground_rgba().unwrap();
        assert_ne!(light_kw, dark_kw);

        // 无语言标注的代码块卡片也能干净销毁、零循环引用
        let plain_card = build_code_block_card("echo hi", None, 0, 7, Rc::new(|_, _| {}));
        assert_eq!(plain_card.language(), None);

        let root_weak = card.widget().downgrade();
        let plain_weak = plain_card.widget().downgrade();
        drop(card);
        drop(plain_card);
        let ctx = glib::MainContext::default();
        while ctx.pending() {
            ctx.iteration(false);
        }
        assert!(
            root_weak.upgrade().is_none(),
            "CodeBlockCard leaked reference cycle"
        );
        assert!(
            plain_weak.upgrade().is_none(),
            "Unlabeled CodeBlockCard leaked reference cycle"
        );
    }

    #[test]
    fn l17b_f28_double_click_no_duplicate_header_controller_and_oversized_plain_degrade() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17b_f28_double_click_no_duplicate_header_controller_and_oversized_plain_degrade",
            || {
                let card = build_code_block_card(
                    "fn demo() -> i32 { 42 }",
                    Some("rust".into()),
                    0,
                    23,
                    Rc::new(|_, _| {}),
                );
                // 阅读态带语言顶栏时 header 不得再重复挂载双击 GestureClick（由 lang_lbl Claimed + card 兜底）
                let header = card
                    .widget()
                    .first_child()
                    .expect("card with language must have header");
                let controllers = header.observe_controllers();
                let mut click_gestures = 0usize;
                for i in 0..controllers.n_items() {
                    if controllers
                        .item(i)
                        .and_then(|o| o.downcast::<gtk4::GestureClick>().ok())
                        .is_some()
                    {
                        click_gestures += 1;
                    }
                }
                assert_eq!(
                    click_gestures, 0,
                    "double_click_body_opens_source=true 时 header 不得重复挂载双击手势"
                );

                // 超过 128 KiB 的大代码块自动降级为 syn_plain（零 syn_keyword 标签）
                let big_code = "fn large() -> i32 { 1 }\n".repeat(6000);
                assert!(big_code.len() > MAX_CODE_HIGHLIGHT_BYTES);
                let big_card = build_code_block_card(
                    &big_code,
                    Some("rust".into()),
                    0,
                    big_code.len() as u64,
                    Rc::new(|_, _| {}),
                );
                let tbl = big_card.buffer().tag_table();
                let kw = tbl.lookup("syn_keyword").expect("syn_keyword");
                let plain = tbl.lookup("syn_plain").expect("syn_plain");
                let start = big_card.buffer().start_iter();
                assert!(start.has_tag(&plain), "超大代码块应保留 syn_plain");
                assert!(!start.has_tag(&kw), "超大代码块应跳过全量词法高亮避免卡顿");
            },
        );
    }
}
