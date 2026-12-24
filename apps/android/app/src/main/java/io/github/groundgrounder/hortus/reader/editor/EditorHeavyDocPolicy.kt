// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import kotlin.math.roundToInt

internal const val HEAVY_DOC_MAX_CHARS = 200_000
internal const val HEAVY_DOC_MAX_LINES = 4_000
internal const val LONG_LINE_MAX_CHARS = 8_000
internal const val VISIBLE_SPAN_BUFFER_LINES = 60
internal const val PREVIEW_BUFFER_LINES = 80
internal const val INITIAL_VIEWPORT_ESTIMATE_LINES = 40
internal const val FORMAT_CONTEXT_WINDOW_CHARS = 4_096
internal const val FORMAT_CONTEXT_WINDOW_MAX_CHARS = 16_384
internal const val LARGE_TABLE_MAX_CELLS = 200
internal const val LARGE_TABLE_MAX_ESTIMATED_HEIGHT_PX = 2_000f
internal const val READ_ONLY_CHUNK_LINES = 60
internal const val READ_ONLY_MAX_CACHED_CHUNKS = 24

internal data class StableScrollMetrics(
    val range: Int,
    val offset: Int,
)

internal data class MappedFormatResult(
    val replaceStart: Int,
    val replaceLength: Int,
    val replacement: String,
    val selectionStart: Int,
    val selectionEnd: Int,
)

internal data class DocumentMetrics(
    val length: Int,
    val lineCount: Int,
    val maxLineLength: Int,
) {
    val isHeavy: Boolean
        get() = length > HEAVY_DOC_MAX_CHARS || lineCount > HEAVY_DOC_MAX_LINES

    val hasLongLines: Boolean
        get() = maxLineLength > LONG_LINE_MAX_CHARS

    val requiresWindowedEditor: Boolean
        get() = isHeavy || hasLongLines
}

internal data class FormatContextWindow(
    val text: String,
    val selStart: Int,
    val selEnd: Int,
    val baseOffset: Int = 0,
)

internal data class SourceChunk(
    val index: Int,
    val startLine: Int,
    val endLine: Int,
    val startOffset: Int,
    val endOffset: Int,
    val hasLongLine: Boolean,
)

internal object EditorHeavyDocPolicy {
    fun measureDocument(text: CharSequence): DocumentMetrics {
        val len = text.length
        if (len == 0) return DocumentMetrics(length = 0, lineCount = 1, maxLineLength = 0)
        var lines = 1
        var currentLine = 0
        var maxLine = 0
        var i = 0
        while (i < len) {
            val ch = text[i]
            if (ch == '\n') {
                if (currentLine > maxLine) maxLine = currentLine
                currentLine = 0
                lines++
                i++
            } else if (ch == '\r') {
                if (currentLine > maxLine) maxLine = currentLine
                currentLine = 0
                lines++
                i += if (i + 1 < len && text[i + 1] == '\n') 2 else 1
            } else {
                currentLine++
                i++
            }
        }
        if (currentLine > maxLine) maxLine = currentLine
        return DocumentMetrics(length = len, lineCount = lines, maxLineLength = maxLine)
    }

    fun isLongLine(length: Int): Boolean = length > LONG_LINE_MAX_CHARS

    fun shouldDegradeTable(rows: Int, columns: Int, estimatedHeightPx: Float = 0f): Boolean {
        if (rows <= 0 || columns <= 0) return false
        val cells = rows.toLong() * columns.toLong()
        return cells > LARGE_TABLE_MAX_CELLS || estimatedHeightPx > LARGE_TABLE_MAX_ESTIMATED_HEIGHT_PX
    }

    fun estimateTableHeightPx(rows: Int, density: Float): Float =
        rows.coerceAtLeast(0).toFloat() * 36f * density.coerceAtLeast(0.5f)

    fun visibleLineWindow(
        firstVisibleLine: Int,
        lastVisibleLine: Int,
        lineCount: Int,
        bufferLines: Int = VISIBLE_SPAN_BUFFER_LINES,
    ): IntRange {
        if (lineCount <= 0) return IntRange.EMPTY
        val first = firstVisibleLine.coerceIn(0, lineCount - 1)
        val last = lastVisibleLine.coerceIn(first, lineCount - 1)
        val start = (first - bufferLines).coerceAtLeast(0)
        val end = (last + bufferLines).coerceAtMost(lineCount - 1)
        return start..end
    }

    /** 仅围绕当前可见视口扩缓冲，严禁将视口外旧光标拉通进窗口。 */
    fun computeSpanWindowLines(
        firstVisibleLogicalLine: Int,
        lastVisibleLogicalLine: Int,
        lineCount: Int,
        bufferLines: Int = VISIBLE_SPAN_BUFFER_LINES,
    ): IntRange = visibleLineWindow(firstVisibleLogicalLine, lastVisibleLogicalLine, lineCount, bufferLines)

    /** 初入编辑态 `visibleLines == null` 时，以初始偏移/光标所在行构造首屏窗口。 */
    fun initialVisibleLineWindow(
        anchorOffset: Int,
        lineCount: Int,
        lineAtOffset: (Int) -> Int,
        viewportEstimateLines: Int = INITIAL_VIEWPORT_ESTIMATE_LINES,
        bufferLines: Int = PREVIEW_BUFFER_LINES,
    ): IntRange {
        if (lineCount <= 0) return IntRange.EMPTY
        val anchorLine = lineAtOffset(anchorOffset.coerceAtLeast(0)).coerceIn(0, lineCount - 1)
        val lastLine = (anchorLine + viewportEstimateLines.coerceAtLeast(0)).coerceAtMost(lineCount - 1)
        return visibleLineWindow(anchorLine, lastLine, lineCount, bufferLines)
    }

    /**
     * 冻结编辑态滚动条总高参考值 `stableRange`，并按物理进度映射 offset，
     * 同时保证触顶/触底与 `View.canScrollVertically(±1)` 语义严格等价。
     */
    fun computeStableScrollMetrics(
        rawRange: Int,
        extent: Int,
        rawScrollY: Int,
        stableRange: Int,
    ): StableScrollMetrics {
        val safeExtent = extent.coerceAtLeast(0)
        val rawMax = (rawRange - safeExtent).coerceAtLeast(0)
        if (rawMax == 0) {
            return StableScrollMetrics(range = safeExtent, offset = 0)
        }
        val clampedRawY = rawScrollY.coerceIn(0, rawMax)
        if (rawMax == 1) {
            return StableScrollMetrics(range = safeExtent + 1, offset = clampedRawY)
        }
        val stableMax = (stableRange - safeExtent).coerceAtLeast(0)
        if (stableMax < 3) {
            return StableScrollMetrics(range = safeExtent + rawMax, offset = clampedRawY)
        }
        val mappedOffset = when {
            clampedRawY == 0 -> 0
            clampedRawY >= rawMax -> stableMax
            clampedRawY == rawMax - 1 -> stableMax - 1
            else -> {
                val scaled = (clampedRawY.toDouble() / rawMax.toDouble()) * stableMax.toDouble()
                scaled.roundToInt().coerceIn(1, stableMax - 2)
            }
        }
        return StableScrollMetrics(range = safeExtent + stableMax, offset = mappedOffset)
    }

    fun shouldRebuildStyledChunk(
        existingHighlighted: Boolean?,
        existingRevision: Long?,
        targetHighlighted: Boolean,
        targetRevision: Long,
    ): Boolean {
        if (existingHighlighted == null || existingRevision == null) return true
        if (!existingHighlighted && targetHighlighted) return true
        return existingHighlighted != targetHighlighted || existingRevision != targetRevision
    }

    fun <T> pruneChunkCache(
        cache: MutableMap<Int, T>,
        window: IntRange,
        maxEntries: Int = READ_ONLY_MAX_CACHED_CHUNKS,
    ) {
        val cap = maxEntries.coerceAtLeast(1)
        if (cache.size <= cap) return
        val center = if (window.isEmpty()) 0 else (window.first + window.last) / 2
        val keep = cache.keys
            .sortedWith(
                compareBy<Int> { if (!window.isEmpty() && it in window) 0 else 1 }
                    .thenBy { kotlin.math.abs(it - center) }
                    .thenBy { it },
            )
            .take(cap)
            .toHashSet()
        cache.keys.retainAll(keep)
    }

    fun clampUtf16Offset(text: CharSequence, offset: Int): Int {
        val len = text.length
        if (len == 0) return 0
        val clamped = offset.coerceIn(0, len)
        if (clamped in 1 until len && text[clamped].isLowSurrogate() && text[clamped - 1].isHighSurrogate()) {
            return clamped - 1
        }
        return clamped
    }

    fun sliceFormatContextWindow(
        text: String,
        selectionStart: Int,
        selectionEnd: Int,
        radiusChars: Int = FORMAT_CONTEXT_WINDOW_CHARS,
        maxWindowChars: Int = FORMAT_CONTEXT_WINDOW_MAX_CHARS,
    ): FormatContextWindow? {
        val len = text.length
        val rawStart = minOf(selectionStart, selectionEnd)
        val rawEnd = maxOf(selectionStart, selectionEnd)
        val selStart = clampUtf16Offset(text, rawStart)
        val selEnd = clampUtf16Offset(text, rawEnd)
        if (len <= radiusChars * 2 && len <= maxWindowChars) {
            return FormatContextWindow(text, selStart, selEnd, baseOffset = 0)
        }
        if (selEnd - selStart > maxWindowChars || selEnd - selStart > radiusChars * 4) {
            return null
        }
        var winStart = (selStart - radiusChars).coerceAtLeast(0)
        while (winStart > 0 && text[winStart - 1] != '\n' && text[winStart - 1] != '\r') {
            winStart--
        }
        winStart = clampUtf16Offset(text, winStart)
        var winEnd = (selEnd + radiusChars).coerceAtMost(len)
        while (winEnd < len && text[winEnd] != '\n' && text[winEnd] != '\r') {
            winEnd++
        }
        winEnd = clampUtf16Offset(text, winEnd)
        if (winEnd < selEnd || winStart > selStart || winEnd - winStart > maxWindowChars) {
            return null
        }
        return FormatContextWindow(
            text = text.substring(winStart, winEnd),
            selStart = selStart - winStart,
            selEnd = selEnd - winStart,
            baseOffset = winStart,
        )
    }

    fun mapFormatResultFromWindow(
        window: FormatContextWindow,
        replaceStart: Int,
        replaceLength: Int,
        replacement: String,
        selectionStart: Int,
        selectionEnd: Int,
        documentLength: Int,
    ): MappedFormatResult? {
        if (window.baseOffset < 0 || replaceStart < 0 || replaceLength < 0) return null
        if (replaceStart + replaceLength > window.text.length) return null
        if (selectionStart < 0 || selectionEnd < 0) return null
        val docReplaceStart = window.baseOffset + replaceStart
        val docReplaceEnd = docReplaceStart + replaceLength
        if (docReplaceStart < 0 || docReplaceEnd > documentLength) return null
        val newDocLength = documentLength - replaceLength + replacement.length
        if (newDocLength < 0) return null
        val docSelStart = (window.baseOffset + selectionStart).coerceIn(0, newDocLength)
        val docSelEnd = (window.baseOffset + selectionEnd).coerceIn(0, newDocLength)
        return MappedFormatResult(
            replaceStart = docReplaceStart,
            replaceLength = replaceLength,
            replacement = replacement,
            selectionStart = docSelStart,
            selectionEnd = docSelEnd,
        )
    }

    /**
     * 单趟 O(N) 将排序后的 UTF-8 字节偏移转换为 UTF-16 单元偏移。
     * 仅分配 O(目标数) 结果数组，彻底消除全字符装箱 Map。
     */
    fun utf8ByteOffsetsToUtf16(text: String, sortedTargets: IntArray): IntArray {
        val result = IntArray(sortedTargets.size) { -1 }
        if (sortedTargets.isEmpty()) return result
        val len = text.length
        var byteOffset = 0
        var unit = 0
        var targetIndex = 0
        while (targetIndex < sortedTargets.size && sortedTargets[targetIndex] < 0) {
            targetIndex++
        }
        while (unit < len && targetIndex < sortedTargets.size) {
            while (targetIndex < sortedTargets.size && sortedTargets[targetIndex] == byteOffset) {
                result[targetIndex] = unit
                targetIndex++
            }
            while (targetIndex < sortedTargets.size && sortedTargets[targetIndex] < byteOffset) {
                targetIndex++
            }
            if (targetIndex >= sortedTargets.size) break
            val point = text.codePointAt(unit)
            val charCount = Character.charCount(point)
            val byteStep = when {
                point < 0x80 -> 1
                point < 0x800 -> 2
                point < 0x10000 -> 3
                else -> 4
            }
            val nextByte = byteOffset + byteStep
            while (targetIndex < sortedTargets.size && sortedTargets[targetIndex] < nextByte) {
                if (sortedTargets[targetIndex] == byteOffset) {
                    result[targetIndex] = unit
                }
                targetIndex++
            }
            byteOffset = nextByte
            unit += charCount
        }
        while (targetIndex < sortedTargets.size && sortedTargets[targetIndex] == byteOffset) {
            result[targetIndex] = unit
            targetIndex++
        }
        return result
    }

    fun splitSourceChunks(text: String, linesPerChunk: Int = READ_ONLY_CHUNK_LINES): List<SourceChunk> {
        val step = linesPerChunk.coerceAtLeast(1)
        val len = text.length
        if (len == 0) {
            return listOf(SourceChunk(0, 0, 0, 0, 0, false))
        }
        val chunks = ArrayList<SourceChunk>()
        var chunkIndex = 0
        var chunkStartOffset = 0
        var chunkStartLine = 0
        var line = 0
        var lineLen = 0
        var chunkHasLongLine = false
        var i = 0
        while (i < len) {
            val ch = text[i]
            if (ch == '\n' || ch == '\r') {
                if (lineLen > LONG_LINE_MAX_CHARS) chunkHasLongLine = true
                val nextI = if (ch == '\r' && i + 1 < len && text[i + 1] == '\n') i + 2 else i + 1
                val lineEnded = line
                line++
                lineLen = 0
                if (line - chunkStartLine >= step && nextI < len) {
                    chunks.add(
                        SourceChunk(
                            index = chunkIndex++,
                            startLine = chunkStartLine,
                            endLine = lineEnded,
                            startOffset = chunkStartOffset,
                            endOffset = nextI,
                            hasLongLine = chunkHasLongLine,
                        ),
                    )
                    chunkStartOffset = nextI
                    chunkStartLine = line
                    chunkHasLongLine = false
                }
                i = nextI
            } else {
                lineLen++
                i++
            }
        }
        if (lineLen > LONG_LINE_MAX_CHARS) chunkHasLongLine = true
        chunks.add(
            SourceChunk(
                index = chunkIndex,
                startLine = chunkStartLine,
                endLine = line,
                startOffset = chunkStartOffset,
                endOffset = len,
                hasLongLine = chunkHasLongLine,
            ),
        )
        return chunks
    }
}
