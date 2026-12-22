// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

internal enum class PlainToken { KEY, STRING, NUMBER, LITERAL, COMMENT, SEPARATOR, HEADER }
internal data class PlainRun(val range: SourceRange, val token: PlainToken)

internal object PlainTextStyles {
    private val number = Regex("[+-]?(?:0[xX][0-9a-fA-F_]+|[0-9][0-9_]*(?:\\.[0-9_]+)?(?:[eE][+-]?[0-9_]+)?)")
    private val literals = setOf("true", "false", "null", "~")

    fun runs(text: String, syntaxLanguage: String?, extension: String): List<PlainRun> = when {
        syntaxLanguage in setOf("yaml", "toml", "json") -> configuration(text, syntaxLanguage.orEmpty())
        extension == "csv" || extension == "tsv" -> delimited(text, if (extension == "csv") ',' else '\t')
        else -> emptyList()
    }

    private fun configuration(text: String, language: String): List<PlainRun> = buildList {
        val delimiter = if (language == "toml") '=' else ':'
        val bare = "[^\\s,:=\\[\\]{}#\"']+"
        val token = Regex("""(?:"(?:\\.|[^"\\])*"?|'(?:''|[^'])*'?|#[^\r\n]*|$bare)""")
        for (match in token.findAll(text)) {
            val raw = match.value
            val start = match.range.first
            val end = match.range.last + 1
            var next = end
            while (text.getOrNull(next) == ' ' || text.getOrNull(next) == '\t') next++
            val kind = when {
                raw.startsWith('#') && language != "json" -> PlainToken.COMMENT
                text.getOrNull(next) == delimiter && !raw.startsWith('#') -> PlainToken.KEY
                raw.startsWith('"') || raw.startsWith('\'') -> PlainToken.STRING
                raw.lowercase() in literals -> PlainToken.LITERAL
                number.matches(raw) -> PlainToken.NUMBER
                else -> continue
            }
            add(PlainRun(SourceRange(start, end), kind))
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
