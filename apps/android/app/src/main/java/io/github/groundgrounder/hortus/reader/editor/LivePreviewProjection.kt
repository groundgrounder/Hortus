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

    private fun firstRunTouching(lineRuns: List<StyleRun>, offset: Int): Int {
        var low = 0
        var high = lineRuns.size
        while (low < high) {
            val mid = (low + high) ushr 1
            if (lineRuns[mid].range.end <= offset) low = mid + 1 else high = mid
        }
        return low
    }

    private fun runStartingAt(lineRuns: List<StyleRun>, offset: Int): StyleRun? {
        val index = firstRunTouching(lineRuns, offset)
        return lineRuns.getOrNull(index)?.takeIf { it.range.start == offset }
    }

    private fun runEndingAt(lineRuns: List<StyleRun>, offset: Int): StyleRun? {
        if (offset <= 0) return null
        val index = firstRunTouching(lineRuns, offset - 1)
        return lineRuns.getOrNull(index)?.takeIf { it.range.end == offset }
    }

    private fun hasOverlapWithMask(lineRuns: List<StyleRun>, range: SourceRange, blockedMask: Int): Boolean {
        var index = firstRunTouching(lineRuns, range.start)
        while (index < lineRuns.size) {
            val run = lineRuns[index++]
            if (run.range.start >= range.end) break
            if (run.mask and blockedMask != 0) return true
        }
        return false
    }

    private fun allCoveredWithMask(lineRuns: List<StyleRun>, range: SourceRange, requiredMask: Int, blockedMask: Int): Boolean {
        if (range.length <= 0) return false
        var covered = 0
        var index = firstRunTouching(lineRuns, range.start)
        while (index < lineRuns.size) {
            val run = lineRuns[index++]
            if (run.range.start >= range.end) break
            val overlap = run.range.intersect(range)
            if (overlap.length <= 0) continue
            if (run.mask and requiredMask == 0 || run.mask and blockedMask != 0) return false
            covered += overlap.length
        }
        return covered == range.length
    }

    private fun marked(range: SourceRange, lineRuns: List<StyleRun>, flags: Int = 0): Boolean {
        if (range.length <= 0) return false
        var covered = 0
        var index = firstRunTouching(lineRuns, range.start)
        while (index < lineRuns.size) {
            val run = lineRuns[index++]
            if (run.range.start >= range.end) break
            val overlap = run.range.intersect(range)
            if (overlap.length <= 0) continue
            if (run.mask and SourceMask.MARKER == 0 ||
                run.mask and SourceMask.PROTECTED != 0 ||
                (flags != 0 && run.mask and flags == 0)
            ) return false
            covered += overlap.length
        }
        return covered == range.length
    }

    fun taskMarker(line: Int, lineRuns: List<StyleRun>): SourceRange? {
        val range = lineContent(line)
        if (EditorHeavyDocPolicy.isLongLine(range.length)) return null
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
        if (EditorHeavyDocPolicy.isLongLine(range.length)) return emptyList()
        if (lineRuns.any { it.mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE or SourceMask.FRONTMATTER) != 0 }) {
            return emptyList()
        }
        val source = text.substring(range.start, range.end)
        val sortedReserved = if (reserved.size <= 1) reserved else reserved.sortedBy { it.start }
        fun overlapsReserved(target: SourceRange): Boolean {
            for (item in sortedReserved) {
                if (item.start >= target.end) return false
                if (item.overlaps(target)) return true
            }
            return false
        }
        val collected = ArrayList<SourceRange>()
        structural.find(source)?.let { match ->
            val group = match.groups[1]!!
            val marker = SourceRange(range.start + group.range.first, range.start + group.range.last + 1)
            val quote = group.value.startsWith('>')
            val structuralStyle = if (quote) lineRuns.any { it.mask and SourceMask.QUOTE != 0 }
                else lineRuns.any { SourceMask.heading(it.mask) > 0 }
            if (structuralStyle && marked(marker, lineRuns) && !overlapsReserved(marker)) {
                collected.add(marker)
            }
        }
        if (lineRuns.any { it.mask and SourceMask.CALLOUT != 0 }) {
            calloutTagRange(line, lineRuns)?.let { tagRange ->
                val afterTag = tagRange.end
                if (afterTag < range.end && text.substring(afterTag, range.end).isNotBlank()) {
                    if (!overlapsReserved(tagRange)) collected.add(tagRange)
                }
            }
        }
        for (linkMarker in inlineLinkHiddenMarkers(line, lineRuns, sortedReserved)) {
            if (collected.none { it.overlaps(linkMarker) }) collected.add(linkMarker)
        }
        val existingSorted = if (collected.size <= 1) collected else collected.sortedBy { it.start }
        var existingIdx = 0
        var reservedIdx = 0
        var lastAddedEnd = -1
        val inlineHits = ArrayList<SourceRange>()
        for (match in inline.findAll(source)) {
            val marker = SourceRange(range.start + match.range.first, range.start + match.range.last + 1)
            if (marker.start < lastAddedEnd) continue
            while (reservedIdx < sortedReserved.size && sortedReserved[reservedIdx].end <= marker.start) reservedIdx++
            if (reservedIdx < sortedReserved.size && sortedReserved[reservedIdx].start < marker.end) continue
            while (existingIdx < existingSorted.size && existingSorted[existingIdx].end <= marker.start) existingIdx++
            if (existingIdx < existingSorted.size && existingSorted[existingIdx].start < marker.end) continue

            val token = match.value
            val flags = when (token.first()) {
                '*', '_' -> SourceMask.STRONG or SourceMask.EMPHASIS
                '~' -> SourceMask.STRIKE
                '=' -> SourceMask.HIGHLIGHT
                '`' -> SourceMask.INLINE_CODE
                else -> SourceMask.WIKI
            }
            val blocked = SourceMask.IMAGE or SourceMask.FOOTNOTE or
                (if (flags == SourceMask.INLINE_CODE) 0 else SourceMask.INLINE_CODE)
            if (hasOverlapWithMask(lineRuns, marker, blocked) || !marked(marker, lineRuns)) continue
            val inside = when (token) {
                "[[" -> runStartingAt(lineRuns, marker.end)
                "]]" -> runEndingAt(lineRuns, marker.start)
                else -> runStartingAt(lineRuns, marker.end)?.takeIf { it.mask and flags != 0 }
                    ?: runEndingAt(lineRuns, marker.start)
            }
            if (marked(marker, lineRuns, flags) ||
                inside?.mask?.let { it and flags != 0 && it and SourceMask.IMAGE == 0 } == true
            ) {
                inlineHits.add(marker)
                lastAddedEnd = marker.end
            }
        }
        if (inlineHits.isNotEmpty()) collected.addAll(inlineHits)
        return collected
    }

    /**
     * 查找非激活行中普通 Markdown 行内链接 `[text](destination)` 的待隐藏标记范围（`[` 与 `](destination)`）。
     * 排除图片 `![alt](url)`、双链 `[[...]]`、行内代码、受保护块及已预留范围。
     */
    fun inlineLinkHiddenMarkers(
        line: Int,
        lineRuns: List<StyleRun>,
        reserved: List<SourceRange> = emptyList(),
    ): List<SourceRange> {
        val range = lineContent(line)
        if (EditorHeavyDocPolicy.isLongLine(range.length)) return emptyList()
        if (lineRuns.any { it.mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE or SourceMask.FRONTMATTER) != 0 }) {
            return emptyList()
        }
        val source = text.substring(range.start, range.end)
        val blocked = SourceMask.IMAGE or SourceMask.FOOTNOTE or SourceMask.INLINE_CODE or SourceMask.PROTECTED
        val sortedReserved = if (reserved.size <= 1) reserved else reserved.sortedBy { it.start }
        var reservedIdx = 0
        fun overlapsReserved(target: SourceRange): Boolean {
            var idx = reservedIdx
            while (idx < sortedReserved.size && sortedReserved[idx].end <= target.start) idx++
            return idx < sortedReserved.size && sortedReserved[idx].start < target.end
        }
        val escaped = escapedFlags(source)
        val bracketMatch = matchingBrackets(source, escaped)
        val parenMatch = matchingParens(source, escaped)
        return buildList {
            var i = 0
            while (i < source.length) {
                val ch = source[i]
                if (ch == '\\') {
                    i += 2
                    continue
                }
                if (ch == '`') {
                    var tickCount = 0
                    while (i + tickCount < source.length && source[i + tickCount] == '`') tickCount++
                    val close = source.indexOf("`".repeat(tickCount), i + tickCount)
                    i = if (close >= 0) close + tickCount else i + tickCount
                    continue
                }
                if (ch == '[' && (i == 0 || source[i - 1] != '!') && source.getOrNull(i + 1) != '[' &&
                    bracketMatch[i] > i && source.getOrNull(bracketMatch[i] + 1) == '('
                ) {
                    val closeBracket = bracketMatch[i]
                    val closeParen = parenMatch[closeBracket + 1]
                    if (closeParen > closeBracket + 1) {
                        val openRange = SourceRange(range.start + i, range.start + i + 1)
                        val labelRange = SourceRange(range.start + i + 1, range.start + closeBracket)
                        val tailRange = SourceRange(range.start + closeBracket, range.start + closeParen + 1)
                        val labelOk = labelRange.length == 0 || allCoveredWithMask(
                            lineRuns,
                            labelRange,
                            SourceMask.LINK,
                            SourceMask.IMAGE or SourceMask.WIKI,
                        )
                        val markersOk = marked(openRange, lineRuns) && marked(tailRange, lineRuns) &&
                            !hasOverlapWithMask(lineRuns, openRange, blocked) &&
                            !hasOverlapWithMask(lineRuns, tailRange, blocked)
                        while (reservedIdx < sortedReserved.size && sortedReserved[reservedIdx].end <= openRange.start) {
                            reservedIdx++
                        }
                        if (labelOk && markersOk &&
                            !overlapsReserved(openRange) && !overlapsReserved(tailRange)
                        ) {
                            add(openRange)
                            add(tailRange)
                        }
                        i = closeParen + 1
                        continue
                    }
                }
                i++
            }
        }
    }

    /**
     * 查找非激活行中无序列表前缀符号（`-`、`*`、`+`）的范围；排除任务列表、代码块与强调/分割线。
     */
    fun unorderedListBullet(line: Int, lineRuns: List<StyleRun>): SourceRange? {
        val range = lineContent(line)
        if (EditorHeavyDocPolicy.isLongLine(range.length)) return null
        if (lineRuns.any { it.mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE or SourceMask.FRONTMATTER or SourceMask.RULE) != 0 }) {
            return null
        }
        val source = text.substring(range.start, range.end)
        if (task.containsMatchIn(source)) return null
        val match = unorderedBullet.find(source) ?: return null
        val group = match.groups[1] ?: return null
        val bulletRange = SourceRange(range.start + group.range.first, range.start + group.range.last + 1)
        val nonBulletFlags = SourceMask.STRONG or SourceMask.EMPHASIS or SourceMask.QUOTE or SourceMask.PROTECTED
        return bulletRange.takeIf { allCoveredWithMask(lineRuns, it, SourceMask.MARKER, nonBulletFlags) }
    }

    fun calloutTagRange(line: Int, lineRuns: List<StyleRun>): SourceRange? {
        val range = lineContent(line)
        if (EditorHeavyDocPolicy.isLongLine(range.length)) return null
        val source = text.substring(range.start, range.end)
        val match = callout.find(source) ?: return null
        val group = match.groups[1] ?: return null
        val tagRange = SourceRange(range.start + group.range.first, range.start + group.range.last + 1)
        return tagRange.takeIf { marked(it, lineRuns) }
    }

    fun rule(line: Int, lineRuns: List<StyleRun>): SourceRange? {
        val range = lineContent(line)
        return range.takeIf { it.length > 0 && marked(it, lineRuns, SourceMask.RULE) }
    }

    companion object {
        private val structural = Regex("^[ \\t]{0,3}(#{1,6}(?:[ \\t]+|$)|>[ \\t]?)")
        private val callout = Regex("""^[ \t]{0,3}>[ \t]*(\[![a-zA-Z-]+\])[+-]?""")
        private val inline = Regex("\\*{1,3}|_{1,3}|~~|==|`+|\\[\\[|]]")
        private val task = Regex("^[ \\t]*([-+*][ \\t]+\\[[ xX]\\])(?:[ \\t]+|$)")
        private val unorderedBullet = Regex("^[ \\t]*([-+*])[ \\t]+")

        private fun escapedFlags(source: String): BooleanArray {
            val escaped = BooleanArray(source.length)
            var i = 0
            while (i < source.length) {
                if (source[i] == '\\') {
                    if (i + 1 < source.length) escaped[i + 1] = true
                    i += 2
                } else {
                    i++
                }
            }
            return escaped
        }

        private fun matchingBrackets(source: String, escaped: BooleanArray): IntArray {
            val match = IntArray(source.length) { -1 }
            val stack = IntArray(source.length)
            var top = 0
            for (i in source.indices) {
                if (escaped[i]) continue
                when (source[i]) {
                    '[' -> stack[top++] = i
                    ']' -> if (top > 0) match[stack[--top]] = i
                }
            }
            return match
        }

        /**
         * 与 findClosingParen 语义一致的线性预计算：返回每个 `(` 的配对 `)` 下标，未闭合为 -1。
         * `nextParen` 链跳过转义与成对引号区间，`close` 以右向左 DP 计算嵌套括号的闭合位置。
         */
        private fun matchingParens(source: String, escaped: BooleanArray): IntArray {
            val length = source.length
            val quotePartner = IntArray(length) { -1 }
            var nextDouble = -1
            var nextSingle = -1
            for (i in length - 1 downTo 0) {
                if (escaped[i]) continue
                when (source[i]) {
                    '"' -> {
                        quotePartner[i] = nextDouble
                        nextDouble = i
                    }
                    '\'' -> {
                        quotePartner[i] = nextSingle
                        nextSingle = i
                    }
                }
            }
            val noParen = -1
            val unreachable = -2
            val nextParen = IntArray(length + 1) { noParen }
            for (i in length - 1 downTo 0) {
                if (escaped[i]) {
                    nextParen[i] = nextParen[i + 1]
                    continue
                }
                nextParen[i] = when (source[i]) {
                    '(', ')' -> i
                    '"', '\'' -> {
                        val partner = quotePartner[i]
                        if (partner < 0) unreachable else nextParen[partner + 1]
                    }
                    else -> nextParen[i + 1]
                }
            }
            val close = IntArray(length + 1) { noParen }
            for (i in length - 1 downTo 0) {
                val q = nextParen[i]
                close[i] = when {
                    q < 0 -> noParen
                    source[q] == ')' -> q
                    else -> {
                        val innerClose = close[q + 1]
                        if (innerClose < 0) noParen else close[innerClose + 1]
                    }
                }
            }
            val match = IntArray(length) { -1 }
            for (i in 0 until length) {
                if (!escaped[i] && source[i] == '(') match[i] = close[i + 1]
            }
            return match
        }

        fun symmetricDifference(old: Set<Int>, new: Set<Int>): Set<Int> = (old - new) + (new - old)
    }
}
