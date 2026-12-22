// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

internal data class SourceLines(val start: Int, val end: Int) {
    fun offsets(text: String): IntRange {
        var line = 1
        var offset = 0
        var first = 0
        while (offset < text.length) {
            val character = text[offset++]
            if (character != '\n' && character != '\r') continue
            if (character == '\r' && text.getOrNull(offset) == '\n') offset++
            if (line >= end.coerceAtLeast(start)) return first until offset
            line++
            if (line <= start) first = offset
        }
        return first until text.length.coerceAtLeast(first + 1)
    }

    companion object {
        private val fragment = Regex("#L([0-9]+)(?:-L([0-9]+))?$", RegexOption.IGNORE_CASE)
        private val colon = Regex(":([0-9]+)$")

        fun fromTarget(target: String): SourceLines? {
            val match = fragment.find(target) ?: colon.find(target) ?: return null
            val start = match.groupValues[1].toIntOrNull()?.takeIf { it > 0 } ?: return null
            val end = match.groupValues.getOrNull(2)?.toIntOrNull() ?: start
            return SourceLines(start, end.coerceAtLeast(start))
        }
    }
}
