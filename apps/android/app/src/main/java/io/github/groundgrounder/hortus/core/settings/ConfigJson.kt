// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.core.settings

/**
 * Reads and writes private settings on Android and the host JVM.
 */
internal object ConfigJson {
    fun read(source: String): Map<String, Any?> {
        val parser = Parser(source)
        val result = parser.readObject(0)
        require(parser.next() == null)
        return result
    }

    fun write(values: Map<String, Any?>): String = buildString { appendValue(values) }

    private fun StringBuilder.appendValue(value: Any?) {
        when (value) {
            null -> append("null")
            is String -> appendString(value)
            is Number, is Boolean -> append(value)
            is List<*> -> {
                append('[')
                value.forEachIndexed { index, item ->
                    if (index > 0) append(',')
                    appendValue(item)
                }
                append(']')
            }
            is Map<*, *> -> {
                append('{')
                value.entries.forEachIndexed { index, (key, item) ->
                    if (index > 0) append(',')
                    appendString(key as String)
                    append(':')
                    appendValue(item)
                }
                append('}')
            }
            else -> error("Unsupported JSON value")
        }
    }

    private fun StringBuilder.appendString(value: String) {
        append('"')
        for (character in value) {
            when {
                character == '"' || character == '\\' -> append('\\').append(character)
                character.code < 32 -> append("\\u").append(character.code.toString(16).padStart(4, '0'))
                else -> append(character)
            }
        }
        append('"')
    }

    private class Parser(private val source: String) {
        private var offset = 0

        fun next(): Char? {
            while (source.getOrNull(offset)?.let(whitespace::contains) == true) offset++
            return source.getOrNull(offset)
        }

        private fun take(character: Char): Boolean {
            if (next() != character) return false
            offset++
            return true
        }

        fun readObject(depth: Int): Map<String, Any?> {
            require(take('{'))
            val result = linkedMapOf<String, Any?>()
            if (!take('}')) {
                do {
                    val key = string()
                    require(key !in result && take(':'))
                    result[key] = value(depth + 1)
                } while (take(','))
                require(take('}'))
            }
            return result
        }

        private fun value(depth: Int): Any? {
            require(depth <= 12)
            return when (next()) {
                '{' -> readObject(depth)
                '[' -> {
                    offset++
                    buildList {
                        if (!take(']')) {
                            do { add(value(depth + 1)) } while (take(','))
                            require(take(']'))
                        }
                    }
                }
                '"' -> string()
                't' -> literal("true", true)
                'f' -> literal("false", false)
                'n' -> literal("null", null)
                else -> number()
            }
        }

        private fun <T> literal(token: String, result: T): T {
            require(source.startsWith(token, offset))
            offset += token.length
            return result
        }

        private fun number(): Double {
            val match = numeric.matchAt(source, offset) ?: error("Invalid JSON number")
            offset += match.value.length
            return match.value.toDouble()
        }

        private fun string(): String {
            require(take('"'))
            return buildString {
                while (true) {
                    val character = source[offset++]
                    when {
                        character == '"' -> break
                        character == '\\' -> append(escape())
                        character.code >= 32 -> append(character)
                        else -> error("Unescaped JSON character")
                    }
                }
            }
        }

        private fun escape(): Char = when (val character = source[offset++]) {
            '"', '\\', '/' -> character
            'b' -> '\b'
            'f' -> '\u000c'
            'n' -> '\n'
            'r' -> '\r'
            't' -> '\t'
            'u' -> source.substring(offset, offset + 4).toInt(16).toChar().also { offset += 4 }
            else -> error("Invalid JSON escape")
        }
    }

    private val whitespace = setOf(' ', '\t', '\n', '\r')
    private val numeric = Regex("-?(?:0|[1-9][0-9]*)(?:\\.[0-9]+)?(?:[eE][+-]?[0-9]+)?")
}
