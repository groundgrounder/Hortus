// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

internal enum class PlainToken { KEY, KEYWORD, TYPE, STRING, NUMBER, LITERAL, COMMENT, SEPARATOR, HEADER }
internal data class PlainRun(val range: SourceRange, val token: PlainToken)

internal object PlainTextStyles {
    private val number = Regex("[+-]?(?:0[xX][0-9a-fA-F_]+|[0-9][0-9_]*(?:\\.[0-9_]+)?(?:[eE][+-]?[0-9_]+)?)")
    private val configLiterals = setOf("true", "false", "null", "~")

    private val languageAliases = mapOf(
        "rs" to "rust", "rust" to "rust",
        "kt" to "kotlin", "kts" to "kotlin", "kotlin" to "kotlin",
        "java" to "java",
        "swift" to "swift",
        "py" to "python", "python" to "python", "pyi" to "python",
        "js" to "javascript", "jsx" to "javascript", "mjs" to "javascript", "cjs" to "javascript", "javascript" to "javascript",
        "ts" to "typescript", "tsx" to "typescript", "mts" to "typescript", "cts" to "typescript", "typescript" to "typescript",
        "go" to "go", "golang" to "go",
        "c" to "c", "h" to "c",
        "cpp" to "cpp", "cc" to "cpp", "cxx" to "cpp", "hpp" to "cpp", "hh" to "cpp", "c++" to "cpp",
        "sh" to "shell", "bash" to "shell", "zsh" to "shell", "shell" to "shell",
        "sql" to "sql",
        "yaml" to "yaml", "yml" to "yaml",
        "toml" to "toml",
        "json" to "json", "jsonc" to "json",
    )

    private data class LanguageSpec(
        val keywords: Set<String>,
        val literals: Set<String>,
        val types: Set<String> = emptySet(),
        val lineComment: String? = "//",
        val blockComment: Boolean = true,
        val tripleQuotes: Boolean = false,
        val backtickStrings: Boolean = false,
        val singleQuoteMode: SingleQuoteMode = SingleQuoteMode.STRING,
        val caseInsensitive: Boolean = false,
    )

    private enum class SingleQuoteMode { STRING, CHAR_OR_LIFETIME, SQL_STRING }

    private val specs: Map<String, LanguageSpec> = mapOf(
        "rust" to LanguageSpec(
            keywords = setOf(
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
                "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
                "pub", "ref", "return", "self", "static", "struct", "super", "trait", "type", "unsafe",
                "use", "where", "while",
            ),
            literals = setOf("true", "false", "Some", "None", "Ok", "Err"),
            types = setOf(
                "Self", "bool", "char", "str", "String", "Vec", "Option", "Result", "Box", "Rc", "Arc",
                "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
                "f32", "f64", "HashMap", "BTreeMap", "HashSet", "Path", "PathBuf",
            ),
            singleQuoteMode = SingleQuoteMode.CHAR_OR_LIFETIME,
        ),
        "kotlin" to LanguageSpec(
            keywords = setOf(
                "abstract", "actual", "annotation", "as", "break", "by", "catch", "class", "companion",
                "const", "constructor", "continue", "crossinline", "data", "do", "else", "enum", "expect",
                "external", "final", "finally", "for", "fun", "get", "if", "import", "in", "infix",
                "init", "inline", "inner", "interface", "internal", "is", "lateinit", "noinline", "object",
                "open", "operator", "out", "override", "package", "private", "protected", "public",
                "reified", "return", "sealed", "set", "super", "suspend", "this", "throw", "try",
                "typealias", "typeof", "val", "var", "vararg", "when", "where", "while",
            ),
            literals = setOf("true", "false", "null"),
            types = setOf(
                "Any", "Boolean", "Byte", "Char", "Double", "Float", "Int", "Long", "Nothing", "Number",
                "Short", "String", "Unit", "List", "MutableList", "Map", "MutableMap", "Set", "Pair", "Triple",
            ),
            tripleQuotes = true,
        ),
        "java" to LanguageSpec(
            keywords = setOf(
                "abstract", "assert", "break", "case", "catch", "class", "continue", "default", "do",
                "else", "enum", "extends", "final", "finally", "for", "if", "implements", "import",
                "instanceof", "interface", "native", "new", "package", "private", "protected", "public",
                "record", "return", "sealed", "static", "super", "switch", "synchronized", "this", "throw",
                "throws", "transient", "try", "var", "void", "volatile", "while",
            ),
            literals = setOf("true", "false", "null"),
            types = setOf(
                "boolean", "byte", "char", "double", "float", "int", "long", "short", "Object", "String",
                "Integer", "Long", "Double", "Boolean", "List", "Map", "Set", "Optional",
            ),
        ),
        "swift" to LanguageSpec(
            keywords = setOf(
                "actor", "as", "async", "await", "break", "case", "catch", "class", "continue", "default",
                "defer", "do", "else", "enum", "extension", "fallthrough", "fileprivate", "for", "func",
                "guard", "if", "import", "in", "init", "inout", "internal", "is", "let", "mutating",
                "open", "operator", "override", "private", "protocol", "public", "repeat", "rethrows",
                "return", "self", "static", "struct", "subscript", "super", "switch", "throw", "throws",
                "try", "typealias", "var", "where", "while",
            ),
            literals = setOf("true", "false", "nil"),
            types = setOf(
                "Any", "AnyObject", "Bool", "Character", "Double", "Float", "Int", "Optional", "Self",
                "String", "UInt", "Void", "Array", "Dictionary", "Set",
            ),
            tripleQuotes = true,
        ),
        "python" to LanguageSpec(
            keywords = setOf(
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
                "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
                "lambda", "match", "case", "nonlocal", "not", "or", "pass", "raise", "return", "try",
                "while", "with", "yield",
            ),
            literals = setOf("True", "False", "None"),
            types = setOf("bool", "bytes", "dict", "float", "int", "list", "object", "set", "str", "tuple"),
            lineComment = "#",
            blockComment = false,
            tripleQuotes = true,
        ),
        "javascript" to LanguageSpec(
            keywords = setOf(
                "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
                "default", "delete", "do", "else", "export", "extends", "finally", "for", "from",
                "function", "if", "import", "in", "instanceof", "let", "new", "of", "return", "static",
                "super", "switch", "this", "throw", "try", "typeof", "var", "void", "while", "with", "yield",
            ),
            literals = setOf("true", "false", "null", "undefined", "NaN", "Infinity"),
            backtickStrings = true,
        ),
        "typescript" to LanguageSpec(
            keywords = setOf(
                "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue",
                "declare", "default", "delete", "do", "else", "enum", "export", "extends", "finally",
                "for", "from", "function", "if", "implements", "import", "in", "infer", "instanceof",
                "interface", "is", "keyof", "let", "namespace", "new", "of", "private", "protected",
                "public", "readonly", "return", "satisfies", "static", "super", "switch", "this", "throw",
                "try", "type", "typeof", "var", "void", "while", "with", "yield",
            ),
            literals = setOf("true", "false", "null", "undefined", "NaN", "Infinity"),
            types = setOf("any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown", "void"),
            backtickStrings = true,
        ),
        "go" to LanguageSpec(
            keywords = setOf(
                "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough",
                "for", "func", "go", "goto", "if", "import", "interface", "map", "package", "range",
                "return", "select", "struct", "switch", "type", "var",
            ),
            literals = setOf("true", "false", "nil", "iota"),
            types = setOf(
                "any", "bool", "byte", "comparable", "error", "float32", "float64", "int", "int8",
                "int16", "int32", "int64", "rune", "string", "uint", "uint8", "uint16", "uint32", "uint64",
            ),
            backtickStrings = true,
        ),
        "c" to LanguageSpec(
            keywords = setOf(
                "auto", "break", "case", "const", "continue", "default", "do", "else", "enum", "extern",
                "for", "goto", "if", "inline", "register", "restrict", "return", "sizeof", "static",
                "struct", "switch", "typedef", "union", "volatile", "while",
            ),
            literals = setOf("true", "false", "NULL"),
            types = setOf(
                "bool", "char", "double", "float", "int", "long", "short", "signed", "size_t", "ssize_t",
                "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t",
                "unsigned", "void",
            ),
        ),
        "cpp" to LanguageSpec(
            keywords = setOf(
                "alignas", "alignof", "auto", "break", "case", "catch", "class", "const", "consteval",
                "constexpr", "continue", "co_await", "co_return", "co_yield", "decltype", "default",
                "delete", "do", "else", "enum", "explicit", "export", "extern", "final", "for", "friend",
                "goto", "if", "inline", "mutable", "namespace", "new", "noexcept", "operator", "override",
                "private", "protected", "public", "return", "sizeof", "static", "struct", "switch",
                "template", "this", "throw", "try", "typedef", "typename", "union", "using", "virtual",
                "volatile", "while",
            ),
            literals = setOf("true", "false", "nullptr", "NULL"),
            types = setOf(
                "bool", "char", "double", "float", "int", "long", "short", "signed", "size_t", "string",
                "string_view", "unsigned", "vector", "void",
            ),
        ),
        "shell" to LanguageSpec(
            keywords = setOf(
                "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if",
                "in", "local", "readonly", "return", "select", "set", "shift", "then", "unset", "until",
                "while",
            ),
            literals = setOf("true", "false"),
            lineComment = "#",
            blockComment = false,
            backtickStrings = true,
        ),
        "sql" to LanguageSpec(
            keywords = setOf(
                "select", "from", "where", "insert", "into", "values", "update", "set", "delete",
                "create", "alter", "drop", "table", "index", "view", "join", "inner", "left", "right",
                "full", "outer", "on", "group", "by", "order", "having", "limit", "offset", "union",
                "all", "distinct", "as", "and", "or", "not", "in", "is", "like", "between", "exists",
                "case", "when", "then", "else", "end", "primary", "key", "foreign", "references",
                "unique", "default", "begin", "commit", "rollback", "with", "asc", "desc", "count",
            ),
            literals = setOf("true", "false", "null"),
            types = setOf("int", "integer", "bigint", "text", "varchar", "boolean", "real", "float", "blob", "date", "timestamp"),
            lineComment = "--",
            singleQuoteMode = SingleQuoteMode.SQL_STRING,
            caseInsensitive = true,
        ),
    )

    fun normalizeLanguage(language: String?): String? {
        val raw = language?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
        return languageAliases[raw]
    }

    fun runs(text: String, syntaxLanguage: String?, extension: String): List<PlainRun> {
        val normalized = normalizeLanguage(syntaxLanguage)
        return when {
            normalized in setOf("yaml", "toml", "json") -> configuration(text, normalized.orEmpty())
            normalized != null && normalized in specs -> code(text, specs.getValue(normalized))
            extension == "csv" || extension == "tsv" -> delimited(text, if (extension == "csv") ',' else '\t')
            else -> emptyList()
        }
    }

    private fun configuration(text: String, language: String): List<PlainRun> = buildList {
        val delimiter = if (language == "toml") '=' else ':'
        val n = text.length
        var i = 0
        while (i < n) {
            val ch = text[i]
            val start = i
            val end: Int
            when {
                ch == '"' -> {
                    i++
                    while (i < n) {
                        val c = text[i]
                        if (c == '\\' && i + 1 < n) {
                            val escaped = text[i + 1]
                            if (escaped == '\n' || escaped == '\r') {
                                i++
                            } else {
                                i += 2
                            }
                            continue
                        }
                        if (c == '"') {
                            i++
                            break
                        }
                        i++
                    }
                    end = i
                }
                ch == '\'' -> {
                    i++
                    while (i < n) {
                        if (text[i] == '\'') {
                            if (i + 1 < n && text[i + 1] == '\'') {
                                i += 2
                                continue
                            }
                            i++
                            break
                        }
                        i++
                    }
                    end = i
                }
                ch == '#' -> {
                    i++
                    while (i < n && text[i] != '\n' && text[i] != '\r') i++
                    end = i
                }
                ch.isWhitespace() || ch == ',' || ch == ':' || ch == '=' ||
                    ch == '[' || ch == ']' || ch == '{' || ch == '}' -> {
                    i++
                    continue
                }
                else -> {
                    i++
                    while (i < n) {
                        val c = text[i]
                        if (c.isWhitespace() || c == ',' || c == ':' || c == '=' ||
                            c == '[' || c == ']' || c == '{' || c == '}' ||
                            c == '#' || c == '"' || c == '\''
                        ) break
                        i++
                    }
                    end = i
                }
            }
            var next = end
            while (next < n && (text[next] == ' ' || text[next] == '\t')) next++
            val kind = when {
                ch == '#' && language != "json" -> PlainToken.COMMENT
                next < n && text[next] == delimiter && ch != '#' -> PlainToken.KEY
                ch == '"' || ch == '\'' -> PlainToken.STRING
                else -> {
                    val raw = text.substring(start, end)
                    when {
                        raw.lowercase() in configLiterals -> PlainToken.LITERAL
                        number.matches(raw) -> PlainToken.NUMBER
                        else -> continue
                    }
                }
            }
            add(PlainRun(SourceRange(start, end), kind))
        }
    }

    private fun code(text: String, spec: LanguageSpec): List<PlainRun> = buildList {
        val n = text.length
        var i = 0
        while (i < n) {
            val ch = text[i]
            val lineComment = spec.lineComment
            if (lineComment != null && text.startsWith(lineComment, i)) {
                val start = i
                i += lineComment.length
                while (i < n && text[i] != '\n' && text[i] != '\r') i++
                add(PlainRun(SourceRange(start, i), PlainToken.COMMENT))
                continue
            }
            if (spec.blockComment && ch == '/' && i + 1 < n && text[i + 1] == '*') {
                val start = i
                val close = text.indexOf("*/", i + 2)
                i = if (close >= 0) close + 2 else n
                add(PlainRun(SourceRange(start, i), PlainToken.COMMENT))
                continue
            }
            if (spec.tripleQuotes && (text.startsWith("\"\"\"", i) || text.startsWith("'''", i))) {
                val delim = text.substring(i, i + 3)
                val start = i
                val close = text.indexOf(delim, i + 3)
                i = if (close >= 0) close + 3 else n
                add(PlainRun(SourceRange(start, i), PlainToken.STRING))
                continue
            }
            if (ch == '"') {
                val start = i
                i = scanEscapedString(text, i, '"')
                add(PlainRun(SourceRange(start, i), PlainToken.STRING))
                continue
            }
            if (ch == '\'') {
                when (spec.singleQuoteMode) {
                    SingleQuoteMode.STRING -> {
                        val start = i
                        i = scanEscapedString(text, i, '\'')
                        add(PlainRun(SourceRange(start, i), PlainToken.STRING))
                        continue
                    }
                    SingleQuoteMode.SQL_STRING -> {
                        val start = i
                        i++
                        while (i < n) {
                            if (text[i] == '\'') {
                                if (i + 1 < n && text[i + 1] == '\'') {
                                    i += 2
                                    continue
                                }
                                i++
                                break
                            }
                            i++
                        }
                        add(PlainRun(SourceRange(start, i), PlainToken.STRING))
                        continue
                    }
                    SingleQuoteMode.CHAR_OR_LIFETIME -> {
                        val charEnd = scanRustCharLiteralEnd(text, i)
                        if (charEnd > i) {
                            add(PlainRun(SourceRange(i, charEnd), PlainToken.STRING))
                            i = charEnd
                            continue
                        }
                        i++
                        continue
                    }
                }
            }
            if (spec.backtickStrings && ch == '`') {
                val start = i
                i = scanEscapedString(text, i, '`')
                add(PlainRun(SourceRange(start, i), PlainToken.STRING))
                continue
            }
            if (ch.isDigit()) {
                val start = i
                if (ch == '0' && i + 1 < n && text[i + 1] in "xXbBoO") {
                    i += 2
                    while (i < n && (text[i].isLetterOrDigit() || text[i] == '_')) i++
                } else {
                    while (i < n && (text[i].isDigit() || text[i] == '_')) i++
                    if (i + 1 < n && text[i] == '.' && text[i + 1].isDigit()) {
                        i++
                        while (i < n && (text[i].isDigit() || text[i] == '_')) i++
                    }
                    if (i < n && text[i] in "eE") {
                        val exp = i
                        i++
                        if (i < n && text[i] in "+-") i++
                        if (i < n && text[i].isDigit()) {
                            while (i < n && (text[i].isDigit() || text[i] == '_')) i++
                        } else {
                            i = exp
                        }
                    }
                }
                add(PlainRun(SourceRange(start, i), PlainToken.NUMBER))
                continue
            }
            if (ch.isLetter() || ch == '_') {
                val start = i
                i++
                while (i < n && (text[i].isLetterOrDigit() || text[i] == '_')) i++
                val word = text.substring(start, i)
                val lookup = if (spec.caseInsensitive) word.lowercase() else word
                val token = when {
                    lookup in spec.literals -> PlainToken.LITERAL
                    lookup in spec.keywords -> PlainToken.KEYWORD
                    lookup in spec.types -> PlainToken.TYPE
                    else -> null
                }
                if (token != null) add(PlainRun(SourceRange(start, i), token))
                continue
            }
            i++
        }
    }

    private fun scanEscapedString(text: String, start: Int, quote: Char): Int {
        val n = text.length
        var i = start + 1
        while (i < n) {
            val ch = text[i]
            if (ch == '\\' && i + 1 < n) {
                i += 2
                continue
            }
            if (ch == quote) return i + 1
            if (quote != '`' && (ch == '\n' || ch == '\r')) return i
            i++
        }
        return n
    }

    private fun scanRustCharLiteralEnd(text: String, start: Int): Int {
        val n = text.length
        if (start + 2 >= n) return start
        return if (text[start + 1] == '\\') {
            var i = start + 2
            val limit = minOf(n, start + 12)
            while (i < limit && text[i] != '\n' && text[i] != '\r') {
                if (text[i] == '\'') return i + 1
                i++
            }
            start
        } else if (text[start + 2] == '\'' && text[start + 1] != '\n' && text[start + 1] != '\r') {
            start + 3
        } else {
            start
        }
    }

    private fun delimited(text: String, separator: Char): List<PlainRun> = buildList {
        var quoted = false
        var header = true
        var fieldStart = 0
        fun headerField(end: Int) {
            if (header && fieldStart < end) add(PlainRun(SourceRange(fieldStart, end), PlainToken.HEADER))
        }
        for ((index, char) in text.withIndex()) {
            when {
                char == '"' -> quoted = !quoted
                !quoted && char == separator -> {
                    headerField(index)
                    add(PlainRun(SourceRange(index, index + 1), PlainToken.SEPARATOR))
                    fieldStart = index + 1
                }
                !quoted && char in "\r\n" -> {
                    headerField(index)
                    header = false
                }
            }
        }
        headerField(text.length)
    }
}
