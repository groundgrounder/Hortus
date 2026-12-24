// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import io.github.groundgrounder.hortus.core.model.OutlineRow

internal const val WINDOW_TARGET_CHARS = 36_864
internal const val WINDOW_MAX_CHARS = 49_152
internal const val WINDOW_LONG_LINE_CHARS = 16_384
internal const val WINDOW_OVERLAP_CHARS = 1_024
internal const val WINDOW_LINE_SNAP_LIMIT = 4_096
private const val MAX_CLUSTER_WALK_UNITS = 128

internal data class EditorWindowState(
    val windowStart: Int,
    val windowEnd: Int,
    val fullLength: Int,
    val startLine: Int,
    val endLine: Int,
    val totalLines: Int,
    val maxLineLength: Int,
    val windowGeneration: Long,
    val prefixFence: PrefixFenceState? = null,
) {
    val canMovePrev: Boolean get() = windowStart > 0
    val canMoveNext: Boolean get() = windowEnd < fullLength
}

internal data class WindowBounds(
    val start: Int,
    val end: Int,
)

/**
 * 超限文档的三段式权威全文缓冲（prefix + activeWindow + suffix）。
 * - 常规编辑仅替换 activeWindow（<= 48 KB，超长单行 <= 16 KB），零全文拼接与零全文等值比对；
 * - 窗口边界严格对齐行边界并守护 CRLF / UTF-16 代理对 / ZWJ Emoji 与组合序列不拆字；
 * - 保存、大纲扫描、查找替换均基于完整权威全文坐标。
 */
internal class WindowedTextBuffer private constructor(
    private var prefix: String,
    private var activeWindow: String,
    private var suffix: String,
    private var prefixBreaks: Int,
    private var activeBreaks: Int,
    private var suffixBreaks: Int,
    private var maxLineLength: Int,
    private val targetChars: Int,
    private val maxChars: Int,
    private val longLineChars: Int,
    private val overlapChars: Int,
) {
    private var generation: Long = 1L
    private var version: Long = 0L
    private var savedVersion: Long = 0L
    private var dirtyOutsideWindow: Boolean = false
    private var baselineWindowText: String = activeWindow
    private var cachedPrefixFence: PrefixFenceState? = scanPrefixFenceState(prefix)

    val windowStart: Int get() = prefix.length
    val windowEnd: Int get() = prefix.length + activeWindow.length
    val fullLength: Int get() = prefix.length + activeWindow.length + suffix.length
    val currentWindowText: String get() = activeWindow
    val currentVersion: Long get() = version
    val currentGeneration: Long get() = generation
    val isDirty: Boolean get() = dirtyOutsideWindow || activeWindow != baselineWindowText

    fun snapshot(): EditorWindowState {
        val total = totalDisplayLines()
        val startLine = (prefixBreaks + 1).coerceIn(1, total)
        val innerActiveBreaks = if (activeWindow.isNotEmpty() && endsWithLineBreak(activeWindow)) {
            (activeBreaks - 1).coerceAtLeast(0)
        } else {
            activeBreaks
        }
        val endLine = (startLine + innerActiveBreaks).coerceIn(startLine, total)
        return EditorWindowState(
            windowStart = windowStart,
            windowEnd = windowEnd,
            fullLength = fullLength,
            startLine = startLine,
            endLine = endLine,
            totalLines = total,
            maxLineLength = maxLineLength,
            windowGeneration = generation,
            prefixFence = cachedPrefixFence,
        )
    }

    /** O(windowStart) 返回当前窗口起始位置是否位于未闭合代码围栏内及其语言。 */
    fun prefixFenceState(): PrefixFenceState? = cachedPrefixFence

    /** 仅替换当前活动窗口切片，不复制 prefix/suffix。返回文本是否发生实际变化。 */
    fun spliceActiveWindow(editedSlice: String): Boolean {
        if (editedSlice == activeWindow) return false
        activeWindow = editedSlice
        activeBreaks = countLineBreaks(editedSlice)
        val editedMaxLine = computeMaxLineLength(editedSlice)
        if (editedMaxLine > maxLineLength) maxLineLength = editedMaxLine
        version += 1L
        return true
    }

    /** 组装完整权威全文，仅用于落盘保存、检查点或明确切窗。 */
    fun fullText(): String {
        val totalLen = fullLength
        if (totalLen == 0) return ""
        val sb = StringBuilder(totalLen)
        sb.append(prefix)
        sb.append(activeWindow)
        sb.append(suffix)
        return sb.toString()
    }

    fun fullTextWithVersion(): Pair<String, Long> = fullText() to version

    fun markSaved(savedVersionSnapshot: Long) {
        savedVersion = savedVersionSnapshot
        if (savedVersionSnapshot == version) {
            dirtyOutsideWindow = false
            baselineWindowText = activeWindow
        } else {
            dirtyOutsideWindow = true
        }
    }

    fun markDirty() {
        dirtyOutsideWindow = true
    }

    fun containsOffset(offset: Int): Boolean {
        val start = windowStart
        val end = windowEnd
        return offset in start..end && (offset < end || suffix.isEmpty())
    }

    fun containsRange(start: Int, end: Int): Boolean =
        start >= windowStart && end <= windowEnd

    /** 将活动窗口重定位至目标全文偏移附近，先提交当前窗口再切分。 */
    fun relocateToOffset(targetOffset: Int, centerBias: Float = 0.25f): EditorWindowState {
        val assembled = fullText()
        val clamped = snapBackward(assembled, targetOffset.coerceIn(0, assembled.length), 0)
        val anchorBias = centerBias.coerceIn(0.1f, 0.9f)
        val desiredStart = (clamped - (targetChars * anchorBias).toInt()).coerceAtLeast(0)
        var bounds = computeWindowBounds(
            text = assembled,
            anchorOffset = clamped,
            preferEnd = null,
            targetChars = targetChars,
            maxChars = maxChars,
            longLineChars = longLineChars,
            preferredStart = desiredStart,
        )
        if (clamped !in bounds.start..bounds.end) {
            bounds = computeWindowBounds(
                text = assembled,
                anchorOffset = clamped,
                preferEnd = null,
                targetChars = targetChars,
                maxChars = maxChars,
                longLineChars = longLineChars,
            )
        }
        applyBounds(assembled, bounds)
        return snapshot()
    }

    /** 向后翻至下一段窗口，保证窗口严格前移。 */
    fun moveNext(): EditorWindowState? {
        if (suffix.isEmpty()) return null
        val assembled = fullText()
        val curStart = windowStart
        val curEnd = windowEnd
        val desiredStart = (curEnd - overlapChars).coerceAtLeast(curStart + 1).coerceAtMost(assembled.length - 1)
        val bounds = computeNextWindowBounds(
            text = assembled,
            currentStart = curStart,
            currentEnd = curEnd,
            desiredStart = desiredStart,
            targetChars = targetChars,
            maxChars = maxChars,
            longLineChars = longLineChars,
        )
        if (bounds.start == curStart && bounds.end == curEnd) return null
        applyBounds(assembled, bounds)
        return snapshot()
    }

    /** 向前翻至上一段窗口，保证窗口严格后退。 */
    fun movePrev(): EditorWindowState? {
        if (prefix.isEmpty()) return null
        val assembled = fullText()
        val curStart = windowStart
        val curEnd = windowEnd
        val desiredEnd = (curStart + overlapChars).coerceAtMost(curEnd - 1).coerceAtLeast(1)
        val bounds = computePrevWindowBounds(
            text = assembled,
            currentStart = curStart,
            currentEnd = curEnd,
            desiredEnd = desiredEnd,
            targetChars = targetChars,
            maxChars = maxChars,
            longLineChars = longLineChars,
        )
        if (bounds.start == curStart && bounds.end == curEnd) return null
        applyBounds(assembled, bounds)
        return snapshot()
    }

    /** 在完整权威全文坐标上执行替换并重新围绕替换终点定位窗口。 */
    fun replaceFullRange(start: Int, end: Int, replacement: String, anchorAfter: Int = start + replacement.length): EditorWindowState {
        val assembled = fullText()
        val safeStart = snapBackward(assembled, start.coerceIn(0, assembled.length), 0)
        val safeEnd = snapForward(assembled, end.coerceIn(safeStart, assembled.length), assembled.length)
        val sb = StringBuilder(assembled.length - (safeEnd - safeStart) + replacement.length)
        sb.append(assembled, 0, safeStart)
        sb.append(replacement)
        sb.append(assembled, safeEnd, assembled.length)
        val updated = sb.toString()
        dirtyOutsideWindow = true
        version += 1L
        val metrics = EditorHeavyDocPolicy.measureDocument(updated)
        maxLineLength = metrics.maxLineLength
        val bounds = computeWindowBounds(
            text = updated,
            anchorOffset = anchorAfter.coerceIn(0, updated.length),
            preferEnd = null,
            targetChars = targetChars,
            maxChars = maxChars,
            longLineChars = longLineChars,
        )
        applyBounds(updated, bounds, forceAdvanceGeneration = true)
        return snapshot()
    }

    /** 在完整权威全文中执行批量替换并保留当前窗口附近位置。 */
    fun replaceAll(query: String, replacement: String): Pair<Int, EditorWindowState> {
        val found = findAll(query)
        if (found.isEmpty()) return 0 to snapshot()
        val assembled = fullText()
        val updated = EditorCommands.replaceAll(assembled, found, replacement)
        val currentAnchor = windowStart.coerceIn(0, updated.length)
        dirtyOutsideWindow = true
        version += 1L
        maxLineLength = EditorHeavyDocPolicy.measureDocument(updated).maxLineLength
        val bounds = computeWindowBounds(
            text = updated,
            anchorOffset = currentAnchor,
            preferEnd = null,
            targetChars = targetChars,
            maxChars = maxChars,
            longLineChars = longLineChars,
        )
        applyBounds(updated, bounds, forceAdvanceGeneration = true)
        return found.size to snapshot()
    }

    /** 不拼接整篇 5 MB 字符串，直接跨三段缓冲区执行忽略大小写全文查找（含跨段边界）。 */
    fun findAll(query: String): List<SourceRange> =
        findAllInSegments(prefix, activeWindow, suffix, query)

    /** 轻量 O(N) 标题扫描：直接遍历三段缓冲，无需打开第二份 Rust DocumentSession 或拼接全文。 */
    fun scanOutline(): List<OutlineRow> = scanMarkdownOutline(prefix, activeWindow, suffix)

    /** 取当前活动窗口对应的三段快照（用于后台无锁扫描/查找）。 */
    fun segmentsSnapshot(): Triple<String, String, String> = Triple(prefix, activeWindow, suffix)

    private fun applyBounds(
        assembled: String,
        bounds: WindowBounds,
        forceAdvanceGeneration: Boolean = false,
    ) {
        val nextStart = bounds.start.coerceIn(0, assembled.length)
        val nextEnd = bounds.end.coerceIn(nextStart, assembled.length)
        val moved = nextStart != prefix.length || nextEnd != prefix.length + activeWindow.length
        if (!dirtyOutsideWindow && activeWindow != baselineWindowText) {
            dirtyOutsideWindow = true
        }
        prefix = if (nextStart == 0) "" else assembled.substring(0, nextStart)
        activeWindow = if (nextStart == nextEnd) "" else assembled.substring(nextStart, nextEnd)
        suffix = if (nextEnd >= assembled.length) "" else assembled.substring(nextEnd)
        prefixBreaks = countLineBreaks(prefix)
        activeBreaks = countLineBreaks(activeWindow)
        suffixBreaks = countLineBreaks(suffix)
        cachedPrefixFence = scanPrefixFenceState(prefix)
        if (!dirtyOutsideWindow) {
            baselineWindowText = activeWindow
        }
        if (moved || forceAdvanceGeneration) {
            generation += 1L
        }
    }

    private fun totalDisplayLines(): Int {
        if (fullLength == 0) return 1
        val totalRawBreaks = prefixBreaks + activeBreaks + suffixBreaks
        val lastChar = when {
            suffix.isNotEmpty() -> suffix[suffix.length - 1]
            activeWindow.isNotEmpty() -> activeWindow[activeWindow.length - 1]
            else -> prefix[prefix.length - 1]
        }
        val hasTrailingBreak = lastChar == '\n' || lastChar == '\r'
        return (if (hasTrailingBreak) totalRawBreaks else totalRawBreaks + 1).coerceAtLeast(1)
    }

    companion object {
        fun fromText(
            fullText: String,
            anchorOffset: Int = 0,
            metrics: DocumentMetrics = EditorHeavyDocPolicy.measureDocument(fullText),
            targetChars: Int = WINDOW_TARGET_CHARS,
            maxChars: Int = WINDOW_MAX_CHARS,
            longLineChars: Int = WINDOW_LONG_LINE_CHARS,
            overlapChars: Int = WINDOW_OVERLAP_CHARS,
        ): WindowedTextBuffer {
            val bounds = computeWindowBounds(
                text = fullText,
                anchorOffset = anchorOffset,
                preferEnd = null,
                targetChars = targetChars,
                maxChars = maxChars,
                longLineChars = longLineChars,
            )
            val prefix = if (bounds.start == 0) "" else fullText.substring(0, bounds.start)
            val active = if (bounds.start == bounds.end) "" else fullText.substring(bounds.start, bounds.end)
            val suffix = if (bounds.end >= fullText.length) "" else fullText.substring(bounds.end)
            return WindowedTextBuffer(
                prefix = prefix,
                activeWindow = active,
                suffix = suffix,
                prefixBreaks = countLineBreaks(prefix),
                activeBreaks = countLineBreaks(active),
                suffixBreaks = countLineBreaks(suffix),
                maxLineLength = metrics.maxLineLength,
                targetChars = targetChars,
                maxChars = maxChars,
                longLineChars = longLineChars,
                overlapChars = overlapChars,
            )
        }

        internal fun countLineBreaks(text: CharSequence, start: Int = 0, end: Int = text.length): Int {
            var count = 0
            var i = start.coerceAtLeast(0)
            val limit = end.coerceAtMost(text.length)
            while (i < limit) {
                val ch = text[i]
                if (ch == '\n') {
                    count++
                    i++
                } else if (ch == '\r') {
                    count++
                    i += if (i + 1 < limit && text[i + 1] == '\n') 2 else 1
                } else {
                    i++
                }
            }
            return count
        }

        private fun computeMaxLineLength(text: CharSequence): Int {
            if (text.isEmpty()) return 0
            var current = 0
            var max = 0
            var i = 0
            val len = text.length
            while (i < len) {
                val ch = text[i]
                if (ch == '\n') {
                    if (current > max) max = current
                    current = 0
                    i++
                } else if (ch == '\r') {
                    if (current > max) max = current
                    current = 0
                    i += if (i + 1 < len && text[i + 1] == '\n') 2 else 1
                } else {
                    current++
                    i++
                }
            }
            if (current > max) max = current
            return max
        }

        private fun endsWithLineBreak(text: CharSequence): Boolean {
            if (text.isEmpty()) return false
            val last = text[text.length - 1]
            return last == '\n' || last == '\r'
        }

        private fun isRegionalIndicator(cp: Int): Boolean = cp in 0x1F1E6..0x1F1FF

        private fun isCombiningOrExtendCodePoint(cp: Int): Boolean {
            if (cp == 0x200D || cp == 0xFE0E || cp == 0xFE0F || cp == 0x20E3) return true
            if (cp in 0x1F3FB..0x1F3FF) return true // Emoji skin tone modifiers
            if (cp in 0xE0100..0xE01EF) return true // Variation selectors supplement
            if (cp in 0xE0020..0xE007F) return true // Emoji tag sequence
            return when (Character.getType(cp).toByte()) {
                Character.NON_SPACING_MARK,
                Character.COMBINING_SPACING_MARK,
                Character.ENCLOSING_MARK,
                -> true
                else -> false
            }
        }

        /** 判断在 offset 处切分是否会拆断 CRLF、UTF-16 代理对、ZWJ Emoji 或组合字符序列。 */
        internal fun isUnsafeSplit(text: CharSequence, offset: Int): Boolean {
            val len = text.length
            if (offset <= 0 || offset >= len) return false
            val prev = text[offset - 1]
            val curr = text[offset]
            if (prev == '\r' && curr == '\n') return true
            if (prev.isHighSurrogate() && curr.isLowSurrogate()) return true
            if (prev == '\u200D' || curr == '\u200D') return true
            if (curr == '\uFE0E' || curr == '\uFE0F' || curr == '\u20E3') return true
            val currCp = Character.codePointAt(text, offset)
            if (isCombiningOrExtendCodePoint(currCp)) return true
            if (isRegionalIndicator(currCp)) {
                val prevCp = Character.codePointBefore(text, offset)
                if (isRegionalIndicator(prevCp)) {
                    var count = 0
                    var cursor = offset
                    while (cursor > 0 && count < MAX_CLUSTER_WALK_UNITS) {
                        val cp = Character.codePointBefore(text, cursor)
                        if (!isRegionalIndicator(cp)) break
                        count++
                        cursor -= Character.charCount(cp)
                    }
                    if (count % 2 == 1) return true
                }
            }
            return false
        }

        internal fun snapBackward(text: CharSequence, rawOffset: Int, minOffset: Int = 0): Int {
            var pos = rawOffset.coerceIn(minOffset.coerceAtLeast(0), text.length)
            // A requested floor inside a cluster is not a safe stopping point: keep walking
            // back past minOffset until the cut lands on a real cluster boundary.
            while (pos > 0 && isUnsafeSplit(text, pos)) {
                pos--
            }
            return pos
        }

        internal fun snapForward(text: CharSequence, rawOffset: Int, maxOffset: Int = text.length): Int {
            val upper = maxOffset.coerceAtMost(text.length)
            var pos = rawOffset.coerceIn(0, upper)
            // A requested ceiling inside a cluster is not a safe stopping point: keep walking
            // forward past maxOffset until the cut lands on a real cluster boundary.
            while (pos < text.length && isUnsafeSplit(text, pos)) {
                pos++
            }
            return pos
        }

        private fun findLineStartBounded(text: CharSequence, from: Int, limitChars: Int): Int {
            val floor = (from - limitChars).coerceAtLeast(0)
            var i = from.coerceIn(0, text.length)
            while (i > floor) {
                val ch = text[i - 1]
                if (ch == '\n' || ch == '\r') return i
                i--
            }
            return floor
        }

        private fun findLineEndBounded(text: CharSequence, from: Int, limitChars: Int): Int {
            val ceil = (from + limitChars).coerceAtMost(text.length)
            var i = from.coerceIn(0, text.length)
            while (i < ceil) {
                val ch = text[i]
                if (ch == '\n') return i + 1
                if (ch == '\r') {
                    return if (i + 1 < text.length && text[i + 1] == '\n') i + 2 else i + 1
                }
                i++
            }
            return ceil
        }

        private fun isAtLineStart(text: CharSequence, offset: Int): Boolean {
            if (offset <= 0) return true
            val prev = text[offset - 1]
            return prev == '\n' || prev == '\r'
        }

        private fun lineIsUltraLong(text: CharSequence, offset: Int, longLineChars: Int): Boolean {
            val len = text.length
            val probeStart = findLineStartBounded(text, offset, longLineChars + 1)
            val probeEnd = findLineEndBounded(text, offset, longLineChars + 1)
            return (probeEnd - probeStart > longLineChars) ||
                !isAtLineStart(text, probeStart) ||
                (probeEnd < len && text[probeEnd - 1] != '\n' && text[probeEnd - 1] != '\r')
        }

        internal fun computeWindowBounds(
            text: CharSequence,
            anchorOffset: Int,
            preferEnd: Int? = null,
            targetChars: Int = WINDOW_TARGET_CHARS,
            maxChars: Int = WINDOW_MAX_CHARS,
            longLineChars: Int = WINDOW_LONG_LINE_CHARS,
            preferredStart: Int? = null,
        ): WindowBounds {
            val len = text.length
            if (len == 0) return WindowBounds(0, 0)
            val anchor = snapBackward(text, anchorOffset.coerceIn(0, len), 0)

            // Check if the anchor resides inside an ultra-long line (> longLineChars).
            if (lineIsUltraLong(text, anchor, longLineChars)) {
                val probeStart = findLineStartBounded(text, anchor, longLineChars + 1)
                val probeEnd = findLineEndBounded(text, anchor, longLineChars + 1)
                var fullLineStart = probeStart
                while (fullLineStart > 0 && text[fullLineStart - 1] != '\n' && text[fullLineStart - 1] != '\r') {
                    fullLineStart--
                }
                var fullLineEnd = probeEnd
                while (fullLineEnd < len && text[fullLineEnd] != '\n' && text[fullLineEnd] != '\r') {
                    fullLineEnd++
                }
                if (fullLineEnd < len) {
                    fullLineEnd += if (text[fullLineEnd] == '\r' && fullLineEnd + 1 < len && text[fullLineEnd + 1] == '\n') 2 else 1
                }
                if (fullLineEnd - fullLineStart > longLineChars) {
                    val rawStart = (anchor - longLineChars / 2).coerceAtLeast(fullLineStart)
                    var start = snapBackward(text, rawStart, fullLineStart)
                    var end = snapForward(text, (start + longLineChars).coerceAtMost(fullLineEnd), fullLineEnd)
                    if (end > fullLineEnd) end = snapBackward(text, fullLineEnd, 0)
                    if (end < start) end = snapForward(text, (start + 1).coerceAtMost(len), len)
                    if (end - start > longLineChars) {
                        val trimmed = snapBackward(text, start + longLineChars, start)
                        if (trimmed >= anchor && trimmed > start) {
                            end = trimmed
                        }
                    }
                    if (end == fullLineEnd && end - start < longLineChars) {
                        start = snapForward(text, (fullLineEnd - longLineChars).coerceAtLeast(fullLineStart), anchor)
                    }
                    return WindowBounds(start.coerceIn(0, len), end.coerceIn(start, len))
                }
            }

            val rawStart = when {
                preferEnd != null -> (preferEnd - targetChars).coerceAtLeast(0)
                preferredStart != null -> preferredStart.coerceIn(0, anchor)
                else -> (anchor - targetChars / 4).coerceAtLeast(0)
            }
            var start = if (rawStart == 0) 0 else snapStartToLine(text, rawStart, anchor)
            val rawEnd = (if (preferEnd != null) preferEnd else start + targetChars).coerceAtMost(len)
            var end = if (rawEnd >= len) len else snapEndToLine(text, rawEnd, start, anchor, maxChars)

            // If we hit EOF with extra budget remaining, expand backward cleanly to fill targetChars.
            if (end == len && start > 0 && end - start < targetChars) {
                val expandedRaw = (len - targetChars).coerceAtLeast(0)
                val expandedStart = if (expandedRaw == 0) 0 else snapStartToLine(text, expandedRaw, start)
                if (len - expandedStart <= maxChars) {
                    start = expandedStart
                }
            }

            // Guarantee we never leave an ultra-long line > longLineChars unsplit when len <= maxChars is false,
            // or even when len <= maxChars (e.g. a 24,500-char single line doc like sample 05).
            if (end - start > maxChars) {
                end = snapBackward(text, start + maxChars, anchor.coerceAtLeast(start))
            }
            start = snapBackward(text, start, 0)
            end = snapForward(text, end, len)
            if (end < start) end = start
            if (end <= start && len > 0) {
                val nextStart = if (start >= len) snapBackward(text, len - 1, 0) else start
                start = nextStart
                end = snapForward(text, (nextStart + 1).coerceAtMost(len), len)
            }
            return WindowBounds(start, end)
        }

        private fun computeNextWindowBounds(
            text: CharSequence,
            currentStart: Int,
            currentEnd: Int,
            desiredStart: Int,
            targetChars: Int,
            maxChars: Int,
            longLineChars: Int,
        ): WindowBounds {
            val len = text.length
            val probeStart = desiredStart.coerceIn(0, len)
            val desiredLongLine = lineIsUltraLong(text, probeStart, longLineChars) &&
                findLineEndBounded(text, probeStart, longLineChars + 1) - probeStart > longLineChars
            var start = if (desiredLongLine) {
                snapBackward(text, probeStart, 0)
            } else {
                snapStartToLine(text, probeStart, currentEnd.coerceAtMost(len))
            }
            if (start <= currentStart) {
                val fallback = snapBackward(text, currentEnd.coerceAtMost(len - 1), 0)
                start = if (fallback > currentStart) {
                    fallback
                } else {
                    snapForward(text, (currentStart + 1).coerceAtMost(currentEnd), currentEnd)
                }
            }
            if (start >= len) {
                start = snapBackward(text, (len - 1).coerceAtLeast(0), 0)
            }
            // If starting inside or at an ultra-long line, slice strictly at longLineChars.
            val lineEnd = findLineEndBounded(text, start, longLineChars + 1)
            val isLong = lineEnd - start > longLineChars || (lineEnd < len && text[lineEnd - 1] != '\n' && text[lineEnd - 1] != '\r')
            if (isLong) {
                var end = snapBackward(text, (start + longLineChars).coerceAtMost(len), start)
                if (end <= currentEnd && currentEnd < len) {
                    val fallback = snapBackward(text, currentEnd.coerceAtMost(len - 1), 0)
                    start = if (fallback > currentStart) {
                        fallback
                    } else {
                        snapForward(text, (currentStart + 1).coerceAtMost(currentEnd), currentEnd)
                    }
                    end = snapBackward(text, (start + longLineChars).coerceAtMost(len), start)
                }
                if (end <= start) end = snapForward(text, (start + 1).coerceAtMost(len), len)
                if (end - start > maxChars) end = snapBackward(text, start + maxChars, start)
                if (end <= start) end = snapForward(text, (start + 1).coerceAtMost(len), len)
                return WindowBounds(start, end.coerceAtMost(len))
            }
            val rawEnd = (start + targetChars).coerceAtMost(len)
            var end = if (rawEnd >= len) len else snapEndToLine(text, rawEnd, start, start, maxChars)
            if (end <= currentEnd && currentEnd < len) {
                end = snapEndToLine(text, (currentEnd + targetChars / 2).coerceAtMost(len), start, currentEnd, maxChars)
            }
            if (end <= currentEnd && currentEnd < len) {
                end = snapForward(text, (currentEnd + 1).coerceAtMost(len), len)
            }
            if (end - start > maxChars) {
                end = snapBackward(text, start + maxChars, start)
            }
            if (end <= start) {
                end = snapForward(text, (start + 1).coerceAtMost(len), len)
            }
            return WindowBounds(start, end.coerceAtMost(len))
        }

        private fun computePrevWindowBounds(
            text: CharSequence,
            currentStart: Int,
            currentEnd: Int,
            desiredEnd: Int,
            targetChars: Int,
            maxChars: Int,
            longLineChars: Int,
        ): WindowBounds {
            val len = text.length
            if (len == 0) return WindowBounds(0, 0)
            // Right edge retreats inside the current window so the new window never skips
            // text ahead of it: currentStart <= end < currentEnd.
            val lastAllowedEnd = (currentEnd - 1).coerceIn(0, len)
            val lowerEnd = currentStart.coerceAtMost(lastAllowedEnd)
            val clamped = desiredEnd.coerceIn(lowerEnd, lastAllowedEnd)
            val end = if (isAtLineStart(text, clamped) && !isUnsafeSplit(text, clamped)) {
                clamped
            } else {
                val backLimit = (clamped - currentStart).coerceIn(0, WINDOW_LINE_SNAP_LIMIT)
                val back = findLineStartBounded(text, clamped, backLimit)
                val backIsLineBoundary = back >= currentStart && back < currentEnd &&
                    isAtLineStart(text, back) && !isUnsafeSplit(text, back)
                val forwardLimit = (lastAllowedEnd - clamped).coerceIn(0, WINDOW_LINE_SNAP_LIMIT)
                val forward = findLineEndBounded(text, clamped, forwardLimit)
                val forwardIsLineBoundary = forward > clamped && forward >= currentStart && forward < currentEnd &&
                    isAtLineStart(text, forward) && !isUnsafeSplit(text, forward)
                when {
                    backIsLineBoundary && forwardIsLineBoundary ->
                        if (clamped - back <= forward - clamped) back else forward
                    backIsLineBoundary -> back
                    forwardIsLineBoundary -> forward
                    else -> {
                        val backSafe = snapBackward(text, clamped, 0)
                        val forwardSafe = snapForward(text, clamped, len)
                        val backValid = backSafe >= currentStart && backSafe < currentEnd
                        val forwardValid = forwardSafe >= currentStart && forwardSafe < currentEnd
                        when {
                            backValid && forwardValid ->
                                if (clamped - backSafe <= forwardSafe - clamped) backSafe else forwardSafe
                            backValid -> backSafe
                            forwardValid -> forwardSafe
                            else -> clamped.coerceIn(lowerEnd, lastAllowedEnd)
                        }
                    }
                }
            }.coerceIn(lowerEnd, lastAllowedEnd)

            val lineStart = findLineStartBounded(text, (end - 1).coerceAtLeast(0), longLineChars + 1)
            val isLong = end - lineStart > longLineChars || !isAtLineStart(text, lineStart)
            var start: Int
            if (isLong) {
                var rawStart = (end - longLineChars).coerceAtLeast(0)
                if (rawStart >= currentStart) {
                    rawStart = (currentStart - longLineChars).coerceAtLeast(0)
                }
                start = snapBackward(text, rawStart, 0)
            } else {
                var rawStart = (end - targetChars).coerceAtLeast(0)
                if (rawStart >= currentStart) {
                    rawStart = (currentStart - 1).coerceAtLeast(0)
                }
                val upperStart = (currentStart - 1).coerceAtLeast(0)
                start = if (rawStart == 0) 0 else snapStartToLine(text, rawStart, upperStart)
            }
            if (end - start > maxChars) {
                start = snapForward(text, (end - maxChars).coerceAtLeast(0), end)
            }
            if (start >= currentStart) {
                start = snapBackward(text, (currentStart - 1).coerceAtLeast(0), 0)
            }
            if (start >= end) {
                start = snapBackward(text, (end - 1).coerceAtLeast(0), 0)
            }
            return WindowBounds(start.coerceIn(0, len), end.coerceIn(start, len))
        }

        private fun isBlankLineBefore(text: CharSequence, lineStart: Int): Boolean {
            if (lineStart <= 0) return false
            var p = lineStart
            if (text[p - 1] == '\n') {
                p--
                if (p > 0 && text[p - 1] == '\r') p--
            } else if (text[p - 1] == '\r') {
                p--
            } else {
                return false
            }
            while (p > 0) {
                val ch = text[p - 1]
                if (ch == '\n' || ch == '\r') return true
                if (ch != ' ' && ch != '\t') return false
                p--
            }
            return true
        }

        private fun findBlankBoundaryBackward(
            text: CharSequence,
            fromLineStart: Int,
            minOffset: Int,
            limitChars: Int,
        ): Int? {
            val floor = maxOf(minOffset, (fromLineStart - limitChars).coerceAtLeast(0))
            var cursor = fromLineStart
            while (cursor > floor) {
                if (isBlankLineBefore(text, cursor) && !isUnsafeSplit(text, cursor)) {
                    return cursor
                }
                if (cursor <= 0) break
                val prevBreakEnd = if (text[cursor - 1] == '\n') {
                    if (cursor >= 2 && text[cursor - 2] == '\r') cursor - 2 else cursor - 1
                } else if (text[cursor - 1] == '\r') {
                    cursor - 1
                } else {
                    break
                }
                val prevStart = findLineStartBounded(text, prevBreakEnd, limitChars)
                if (prevStart >= cursor || !isAtLineStart(text, prevStart)) break
                cursor = prevStart
            }
            return null
        }

        private fun findBlankBoundaryForward(
            text: CharSequence,
            fromLineStart: Int,
            maxOffset: Int,
            limitChars: Int,
        ): Int? {
            val len = text.length
            val ceil = minOf(maxOffset, (fromLineStart + limitChars).coerceAtMost(len))
            var cursor = fromLineStart
            while (cursor < ceil) {
                val nextStart = findLineEndBounded(text, cursor, (ceil - cursor).coerceAtLeast(1))
                if (nextStart <= cursor || nextStart > ceil) break
                if (nextStart < len && isAtLineStart(text, nextStart) &&
                    isBlankLineBefore(text, nextStart) && !isUnsafeSplit(text, nextStart)
                ) {
                    return nextStart
                }
                cursor = nextStart
            }
            return null
        }

        private fun snapStartToLine(text: CharSequence, rawStart: Int, upperBound: Int): Int {
            val clamped = rawStart.coerceIn(0, text.length)
            if (clamped == 0) return 0
            if (isAtLineStart(text, clamped)) {
                val safe = snapBackward(text, clamped, 0)
                if (safe == clamped) {
                    val blockBack = findBlankBoundaryBackward(text, safe, 0, WINDOW_LINE_SNAP_LIMIT / 2)
                    if (blockBack != null && blockBack <= upperBound) return blockBack
                    val blockFwd = findBlankBoundaryForward(text, safe, upperBound, WINDOW_LINE_SNAP_LIMIT / 2)
                    if (blockFwd != null && blockFwd <= upperBound) return blockFwd
                }
                return safe
            }
            // Prefer moving backward to a blank-line/block boundary, then line start within WINDOW_LINE_SNAP_LIMIT.
            val back = findLineStartBounded(text, clamped, WINDOW_LINE_SNAP_LIMIT)
            if (isAtLineStart(text, back) && !isUnsafeSplit(text, back)) {
                val blockBack = findBlankBoundaryBackward(text, back, 0, WINDOW_LINE_SNAP_LIMIT / 2)
                if (blockBack != null && blockBack <= upperBound) return blockBack
                val blockFwd = findBlankBoundaryForward(text, back, upperBound, WINDOW_LINE_SNAP_LIMIT / 2)
                if (blockFwd != null && blockFwd <= upperBound) return blockFwd
                return back
            }
            // Otherwise try moving forward to the next line start without passing upperBound.
            val forward = findLineEndBounded(text, clamped, WINDOW_LINE_SNAP_LIMIT)
            if (forward <= upperBound && isAtLineStart(text, forward) && !isUnsafeSplit(text, forward)) return forward
            return snapBackward(text, clamped, 0)
        }

        private fun snapEndToLine(
            text: CharSequence,
            rawEnd: Int,
            start: Int,
            minEnd: Int,
            maxChars: Int,
        ): Int {
            val len = text.length
            val clamped = rawEnd.coerceIn(minEnd, len)
            val maxAllowedEnd = (start + maxChars).coerceAtMost(len)
            if (clamped >= len) return len
            if (isAtLineStart(text, clamped) && !isUnsafeSplit(text, clamped)) {
                val blockBack = findBlankBoundaryBackward(text, clamped, maxOf(start + 1, minEnd), WINDOW_LINE_SNAP_LIMIT / 2)
                if (blockBack != null && blockBack - start <= maxChars) return blockBack
                val blockFwd = findBlankBoundaryForward(text, clamped, maxAllowedEnd, WINDOW_LINE_SNAP_LIMIT / 2)
                if (blockFwd != null && blockFwd - start <= maxChars) return blockFwd
                return clamped
            }
            val backLimit = (clamped - minEnd).coerceAtMost(WINDOW_LINE_SNAP_LIMIT)
            if (backLimit > 0) {
                val back = findLineStartBounded(text, clamped, backLimit)
                if (back > start && back >= minEnd && isAtLineStart(text, back) && !isUnsafeSplit(text, back)) {
                    val blockBack = findBlankBoundaryBackward(text, back, maxOf(start + 1, minEnd), WINDOW_LINE_SNAP_LIMIT / 2)
                    if (blockBack != null && blockBack - start <= maxChars) return blockBack
                    val blockFwd = findBlankBoundaryForward(text, back, maxAllowedEnd, WINDOW_LINE_SNAP_LIMIT / 2)
                    if (blockFwd != null && blockFwd - start <= maxChars) return blockFwd
                    return back
                }
            }
            val forwardBudget = (maxAllowedEnd - clamped).coerceAtMost(WINDOW_LINE_SNAP_LIMIT)
            if (forwardBudget > 0) {
                val forward = findLineEndBounded(text, clamped, forwardBudget)
                if (forward - start <= maxChars && (forward == len || isAtLineStart(text, forward)) && !isUnsafeSplit(text, forward)) {
                    return forward
                }
            }
            return snapBackward(text, clamped.coerceAtMost(maxAllowedEnd), minEnd)
        }

        /** 轻量 O(windowStart) 前缀围栏扫描：识别 prefix 结尾是否位于未闭合代码围栏内及其语言。 */
        internal fun scanPrefixFenceState(prefix: String): PrefixFenceState? {
            if (prefix.isEmpty()) return null
            var inFrontmatter = false
            var lineIndex = 0
            var openFence: PrefixFenceState? = null
            var pos = 0
            val len = prefix.length
            while (pos < len) {
                var lineEnd = pos
                while (lineEnd < len && prefix[lineEnd] != '\n' && prefix[lineEnd] != '\r') {
                    lineEnd++
                }
                val rawEnd = minOf(lineEnd, pos + 512)
                val line = prefix.substring(pos, rawEnd)
                val trimmed = line.trimEnd(' ', '\t')
                if (lineIndex == 0 && trimmed == "---") {
                    inFrontmatter = true
                } else if (inFrontmatter) {
                    if (trimmed == "---" || trimmed == "...") {
                        inFrontmatter = false
                    }
                } else {
                    val fenceInfo = parseFenceMarker(line)
                    val current = openFence
                    if (current != null) {
                        if (fenceInfo != null &&
                            fenceInfo.first == current.fenceChar &&
                            fenceInfo.second >= current.fenceLen &&
                            fenceInfo.third.isBlank()
                        ) {
                            openFence = null
                        }
                    } else if (fenceInfo != null) {
                        val info = fenceInfo.third
                        if (fenceInfo.first != '`' || !info.contains('`')) {
                            val langStart = info.indexOfFirst { it != ' ' && it != '\t' }
                            val lang = if (langStart >= 0) {
                                var langEnd = langStart
                                while (langEnd < info.length && info[langEnd] != ' ' && info[langEnd] != '\t') langEnd++
                                info.substring(langStart, langEnd).lowercase()
                            } else null
                            openFence = PrefixFenceState(fenceInfo.first, fenceInfo.second, lang)
                        }
                    }
                }
                lineIndex++
                if (lineEnd >= len) break
                pos = if (prefix[lineEnd] == '\r' && lineEnd + 1 < len && prefix[lineEnd + 1] == '\n') {
                    lineEnd + 2
                } else {
                    lineEnd + 1
                }
            }
            return openFence
        }

        /** O(N) 忽略大小写跨三段全文查找（含跨段边界），避免拼接整篇 5 MB 字符串。 */
        internal fun findAllInSegments(
            prefix: String,
            active: String,
            suffix: String,
            query: String,
        ): List<SourceRange> {
            if (query.isEmpty()) return emptyList()
            val baseOffsets = intArrayOf(0, prefix.length, prefix.length + active.length)
            val qLen = query.length
            val result = ArrayList<SourceRange>()
            var lastEnd = 0

            fun scanString(text: String, base: Int) {
                var pos = 0
                val maxStart = text.length - qLen
                while (pos <= maxStart) {
                    val found = text.indexOf(query, pos, ignoreCase = true)
                    if (found < 0) break
                    val absStart = base + found
                    val absEnd = absStart + qLen
                    if (absStart >= lastEnd) {
                        result.add(SourceRange(absStart, absEnd))
                        lastEnd = absEnd
                        pos = found + qLen
                    } else {
                        pos = found + 1
                    }
                }
            }

            fun scanBoundary(left: String, leftEndOffset: Int, right: String) {
                if (qLen <= 1 || left.isEmpty() || right.isEmpty()) return
                val takeLeft = minOf(qLen - 1, left.length)
                val takeRight = minOf(qLen - 1, right.length)
                val seam = left.substring(left.length - takeLeft) + right.substring(0, takeRight)
                val seamBase = leftEndOffset - takeLeft
                scanString(seam, seamBase)
            }

            scanString(prefix, baseOffsets[0])
            scanBoundary(prefix, baseOffsets[1], active)
            scanString(active, baseOffsets[1])
            scanBoundary(active, baseOffsets[2], suffix)
            scanString(suffix, baseOffsets[2])
            return result
        }

        /** O(N) 轻量 Markdown 标题扫描：忽略 frontmatter 与围栏代码块，直接遍历三段字符缓冲。 */
        internal fun scanMarkdownOutline(prefix: String, active: String, suffix: String): List<OutlineRow> {
            val rows = ArrayList<OutlineRow>()
            val segments = arrayOf(prefix, active, suffix)
            val totalLen = prefix.length + active.length + suffix.length
            if (totalLen == 0) return rows

            var offset = 0
            var lineIndex = 0
            var inFrontmatter = false
            var fenceChar = '\u0000'
            var fenceLen = 0
            val lineBuf = StringBuilder(128)
            var lineStartOffset = 0
            var pendingCarriage = false

            fun flushLine() {
                val raw = lineBuf.toString()
                lineBuf.setLength(0)
                val trimmed = raw.trimEnd(' ', '\t')
                if (lineIndex == 0 && (trimmed == "---")) {
                    inFrontmatter = true
                } else if (inFrontmatter) {
                    if (trimmed == "---" || trimmed == "...") {
                        inFrontmatter = false
                    }
                } else {
                    val fenceInfo = parseFenceMarker(raw)
                    if (fenceChar != '\u0000') {
                        if (fenceInfo != null && fenceInfo.first == fenceChar && fenceInfo.second >= fenceLen && fenceInfo.third.isBlank()) {
                            fenceChar = '\u0000'
                            fenceLen = 0
                        }
                    } else if (fenceInfo != null) {
                        fenceChar = fenceInfo.first
                        fenceLen = fenceInfo.second
                    } else {
                        parseAtxHeading(raw)?.let { (level, title) ->
                            rows.add(OutlineRow(level, title, lineStartOffset))
                        }
                    }
                }
                lineIndex++
            }

            for (seg in segments) {
                var i = 0
                val segLen = seg.length
                while (i < segLen) {
                    val ch = seg[i]
                    if (pendingCarriage) {
                        pendingCarriage = false
                        if (ch == '\n') {
                            offset++
                            i++
                            lineStartOffset = offset
                            continue
                        }
                    }
                    when (ch) {
                        '\n' -> {
                            flushLine()
                            offset++
                            lineStartOffset = offset
                        }
                        '\r' -> {
                            flushLine()
                            offset++
                            pendingCarriage = true
                            lineStartOffset = offset
                        }
                        else -> {
                            // Limit buffered line length to avoid wasting memory on 24 KB non-heading lines.
                            if (lineBuf.length < 512) lineBuf.append(ch)
                            offset++
                        }
                    }
                    i++
                }
            }
            if (lineBuf.isNotEmpty()) {
                flushLine()
            }
            return rows
        }

        private fun parseFenceMarker(line: String): Triple<Char, Int, String>? {
            var i = 0
            while (i < line.length && i < 3 && line[i] == ' ') i++
            if (i >= line.length) return null
            val ch = line[i]
            if (ch != '`' && ch != '~') return null
            var count = 0
            while (i + count < line.length && line[i + count] == ch) count++
            if (count < 3) return null
            return Triple(ch, count, line.substring(i + count))
        }

        private fun parseAtxHeading(line: String): Pair<Int, String>? {
            var i = 0
            while (i < line.length && i < 3 && line[i] == ' ') i++
            var level = 0
            while (i < line.length && line[i] == '#') {
                level++
                i++
            }
            if (level !in 1..6) return null
            if (i < line.length && line[i] != ' ' && line[i] != '\t') return null
            while (i < line.length && (line[i] == ' ' || line[i] == '\t')) i++
            var end = line.length
            while (end > i && (line[end - 1] == ' ' || line[end - 1] == '\t')) end--
            // Strip optional closing ATX hashes preceded by whitespace.
            var closeStart = end
            while (closeStart > i && line[closeStart - 1] == '#') closeStart--
            if (closeStart < end && (closeStart == i || line[closeStart - 1] == ' ' || line[closeStart - 1] == '\t')) {
                end = closeStart
                while (end > i && (line[end - 1] == ' ' || line[end - 1] == '\t')) end--
            }
            val title = line.substring(i, end)
            return level to title
        }
    }
}
