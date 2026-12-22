// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Half-open UTF-16 offsets as used by Android Editable and DocumentSession. */
internal data class SourceRange(val start: Int, val end: Int) {
    val length: Int get() = end - start
    fun overlaps(other: SourceRange): Boolean = start < other.end && other.start < end
    fun intersect(other: SourceRange) = SourceRange(maxOf(start, other.start), minOf(end, other.end))
}

internal data class StyleRun(val range: SourceRange, val mask: Int)

internal object SourceMask {
    const val MARKER = 1
    const val STRONG = 2
    const val EMPHASIS = 4
    const val STRIKE = 8
    const val INLINE_CODE = 16
    const val CODE_BLOCK = 32
    const val QUOTE = 64
    const val LINK = 128
    const val IMAGE = 256
    const val TAG = 512
    const val HIGHLIGHT = 1024
    const val COMMENT = 2048
    const val CALLOUT = 4096
    const val FOOTNOTE = 8192
    const val FRONTMATTER = 16384
    const val RULE = 32768
    const val FENCED_CODE = 65536
    const val WIKI = 1 shl 18
    const val PROTECTED = CODE_BLOCK or FENCED_CODE or FRONTMATTER or COMMENT

    fun heading(mask: Int): Int = (mask ushr 24).coerceIn(0, 6)
}

internal fun decodeSourceStyles(bytes: ByteArray, textLength: Int): List<StyleRun> {
    require(bytes.size % 20 == 0)
    val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
    var previousEnd = 0
    return List(bytes.size / 20) {
        val start = input.long
        val length = input.long
        val mask = input.int
        require(start in previousEnd.toLong()..textLength.toLong() && length in 1..(textLength - start))
        previousEnd = (start + length).toInt()
        StyleRun(SourceRange(start.toInt(), previousEnd), mask)
    }
}

internal class LivePreviewProjection(private val text: String, private val runs: List<StyleRun>) {
    private val starts = buildList {
        add(0)
        for (offset in text.indices) {
            if (text[offset] == '\n' || (text[offset] == '\r' && text.getOrNull(offset + 1) != '\n')) {
                add(offset + 1)
            }
        }
    }

    val lineCount: Int get() = starts.size

    fun lineAt(offset: Int): Int {
        val result = starts.binarySearch(offset.coerceIn(0, text.length))
        return if (result >= 0) result else -result - 2
    }

    fun lineRange(line: Int): SourceRange = SourceRange(starts[line], starts.getOrElse(line + 1) { text.length })

    fun lineContent(line: Int): SourceRange {
        val range = lineRange(line)
        var end = range.end
        while (end > range.start && text[end - 1] in "\r\n") end--
        return SourceRange(range.start, end)
    }

    fun coveredLines(range: SourceRange): IntRange =
        lineAt(range.start)..lineAt(if (range.length > 0) range.end - 1 else range.start)

    fun activeLines(selection: SourceRange?, composition: SourceRange?): Set<Int> = buildSet {
        if (selection != null) addAll(coveredLines(selection))
        if (composition != null) addAll(coveredLines(composition))
    }

    fun lineRuns(line: Int): List<StyleRun> {
        val range = lineContent(line)
        val first = runs.binarySearchBy(range.start + 1) { it.range.end }
        var index = if (first >= 0) first else -first - 1
        return buildList {
            while (index < runs.size && runs[index].range.start < range.end) {
                val run = runs[index++]
                add(StyleRun(run.range.intersect(range), run.mask))
            }
        }
    }

    private fun marked(range: SourceRange, lineRuns: List<StyleRun>, flags: Int = 0): Boolean =
        lineRuns.filter { it.range.overlaps(range) }.let { touched ->
            touched.sumOf { it.range.intersect(range).length } == range.length &&
                touched.all { it.mask and SourceMask.MARKER != 0 &&
                    it.mask and SourceMask.PROTECTED == 0 && (flags == 0 || it.mask and flags != 0) }
        }

    fun taskMarker(line: Int, lineRuns: List<StyleRun>): SourceRange? {
        val range = lineContent(line)
        val match = task.find(text.substring(range.start, range.end)) ?: return null
        val start = range.start + match.groups[1]!!.range.first
        val end = range.start + match.range.last + 1
        // Rust marks the list prefix and the three checkbox characters. The gap
        // after the checkbox is only layout whitespace.
        val markers = SourceRange(start, start + match.groupValues[1].trimEnd().length)
        return SourceRange(start, end).takeIf { marked(markers, lineRuns) }
    }

    fun hiddenMarkers(
        line: Int,
        active: Set<Int>,
        lineRuns: List<StyleRun>,
        reserved: List<SourceRange> = emptyList(),
    ): List<SourceRange> {
        if (line in active) return emptyList()
        val range = lineContent(line)
        if (lineRuns.any { it.mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE or SourceMask.FRONTMATTER) != 0 }) {
            return emptyList()
        }
        val source = text.substring(range.start, range.end)
        return buildList {
            structural.find(source)?.let { match ->
                val group = match.groups[1]!!
                val marker = SourceRange(range.start + group.range.first, range.start + group.range.last + 1)
                val quote = group.value.startsWith('>')
                val structuralStyle = if (quote) lineRuns.any { it.mask and SourceMask.QUOTE != 0 }
                    else lineRuns.any { SourceMask.heading(it.mask) > 0 }
                if (structuralStyle && marked(marker, lineRuns) && reserved.none(marker::overlaps)
                ) add(marker)
            }
            if (lineRuns.any { it.mask and SourceMask.CALLOUT != 0 }) {
                callout.find(source)?.groups?.get(1)?.let { marker ->
                    val title = marker.range.last + 1
                    if (source.substring(title).isNotBlank()) {
                        val prefix = SourceRange(range.start + marker.range.first, range.start + title)
                        if (marked(prefix, lineRuns) && reserved.none(prefix::overlaps)) add(prefix)
                    }
                }
            }
            for (match in inline.findAll(source)) {
                val marker = SourceRange(range.start + match.range.first, range.start + match.range.last + 1)
                val token = match.value
                val flags = when (token.first()) {
                    '*', '_' -> SourceMask.STRONG or SourceMask.EMPHASIS
                    '~' -> SourceMask.STRIKE
                    '=' -> SourceMask.HIGHLIGHT
                    '`' -> SourceMask.INLINE_CODE
                    else -> SourceMask.WIKI
                }
                // Inline delimiters can carry just MARKER. Require the matching
                // semantic run on the corresponding inside edge in that case.
                val inside = when (token) {
                    "[[" -> lineRuns.firstOrNull { it.range.start == marker.end }
                    "]]" -> lineRuns.lastOrNull { it.range.end == marker.start }
                    else -> lineRuns.firstOrNull { it.range.start == marker.end && it.mask and flags != 0 }
                        ?: lineRuns.lastOrNull { it.range.end == marker.start }
                }
                val blocked = SourceMask.IMAGE or SourceMask.FOOTNOTE or
                    (if (flags == SourceMask.INLINE_CODE) 0 else SourceMask.INLINE_CODE)
                if (reserved.any(marker::overlaps) || any { it.overlaps(marker) } ||
                    lineRuns.any { it.range.overlaps(marker) && it.mask and blocked != 0 } ||
                    !marked(marker, lineRuns)
                ) continue
                if (marked(marker, lineRuns, flags) ||
                    inside?.mask?.let { it and flags != 0 && it and SourceMask.IMAGE == 0 } == true
                ) add(marker)
            }
        }
    }

    fun rule(line: Int, lineRuns: List<StyleRun>): SourceRange? {
        val range = lineContent(line)
        return range.takeIf { it.length > 0 && marked(it, lineRuns, SourceMask.RULE) }
    }

    companion object {
        private val structural = Regex("^[ \\t]{0,3}(#{1,6}(?:[ \\t]+|$)|>[ \\t]?)")
        private val callout = Regex("""^[ 	]{0,3}>[ 	]*(\[![a-zA-Z-]+\][ 	]*)""")
        private val inline = Regex("\\*{1,3}|_{1,3}|~~|==|`+|\\[\\[|]]")
        private val task = Regex("^[ \\t]*([-+*][ \\t]+\\[[ xX]\\])(?:[ \\t]+|$)")

        fun symmetricDifference(old: Set<Int>, new: Set<Int>): Set<Int> = (old - new) + (new - old)
    }
}
