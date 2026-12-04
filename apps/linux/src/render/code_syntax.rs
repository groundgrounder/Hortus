// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 零外部依赖纯 Rust 代码块词法高亮器与 Markdown 围栏起始行解析。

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
    pub char_start: i32,
    pub char_end: i32,
    pub kind: SyntaxKind,
}

/// 从围栏代码块正文起始字节 `body_b0` 向前最多回溯 4 行定位起始围栏行（跳过空白与引用 `>` 前缀），
/// 返回 `(围栏行首字节偏移, 围栏行切片)`，供阅读态与编辑态共享。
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
                // Rust lifetime 标注 `'a` / `'static`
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

