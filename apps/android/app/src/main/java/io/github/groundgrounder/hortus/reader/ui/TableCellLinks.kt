// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import io.github.groundgrounder.hortus.core.EmbedContentInfo
import io.github.groundgrounder.hortus.core.MediaBlock
import io.github.groundgrounder.hortus.core.MediaRun
import io.github.groundgrounder.hortus.core.TableCell
import io.github.groundgrounder.hortus.core.extractMarkdownLinkAtUtf16
import io.github.groundgrounder.hortus.core.extractWikiLinkAtUtf16
import io.github.groundgrounder.hortus.core.model.MASK_LINK
import io.github.groundgrounder.hortus.core.model.TextLink
import io.github.groundgrounder.hortus.core.prepareInlineMarkdown
import kotlin.math.max

internal data class ExtractedWikiLink(
    val target: String,
    val heading: String?,
)

internal data class ExtractedMarkdownLink(
    val destination: String,
    val kind: String,
)

internal data class PreparedInlineRun(
    val displayStart: Int,
    val displayLength: Int,
    val sourceStartUtf16: Int,
    val sourceLengthUtf16: Int,
    val mask: Int,
)

internal data class PreparedInlineLink(
    val sourceStartUtf16: Int,
    val sourceLengthUtf16: Int,
    val target: String,
    val heading: String?,
    val alias: String?,
    val resolutionKind: String,
    val resolvedPath: String?,
    val embed: Boolean,
)

internal data class PreparedInlineCell(
    val text: String,
    val runs: List<PreparedInlineRun>,
    val links: List<PreparedInlineLink>,
)

internal interface TableCellLinkExtractor {
    fun extractWiki(text: String, utf16Offset: Int): ExtractedWikiLink?
    fun extractMarkdown(text: String, utf16Offset: Int): ExtractedMarkdownLink?
    fun prepareInline(markdown: String): PreparedInlineCell?
}

internal object NativeTableCellLinkExtractor : TableCellLinkExtractor {
    override fun extractWiki(text: String, utf16Offset: Int): ExtractedWikiLink? =
        runCatching {
            extractWikiLinkAtUtf16(text, utf16Offset.toULong())?.let {
                ExtractedWikiLink(it.target, it.heading)
            }
        }.getOrNull()

    override fun extractMarkdown(text: String, utf16Offset: Int): ExtractedMarkdownLink? =
        runCatching {
            extractMarkdownLinkAtUtf16(text, utf16Offset.toULong())?.let {
                ExtractedMarkdownLink(it.destination, it.kind)
            }
        }.getOrNull()

    override fun prepareInline(markdown: String): PreparedInlineCell? =
        runCatching {
            val info: EmbedContentInfo = prepareInlineMarkdown(markdown, null, 700.0, 15.0)
            val runs = info.blocks.flatMap { block ->
                val displayBase = block.displayStart.toInt()
                val sourceBase = block.sourceStartUtf16.toInt()
                block.runs.map { run ->
                    PreparedInlineRun(
                        displayStart = displayBase + run.start.toInt(),
                        displayLength = run.length.toInt(),
                        sourceStartUtf16 = sourceBase + run.sourceStartUtf16.toInt(),
                        sourceLengthUtf16 = run.sourceLengthUtf16.toInt(),
                        mask = run.mask.toInt(),
                    )
                }
            }
            val links = info.links.map { link ->
                PreparedInlineLink(
                    sourceStartUtf16 = link.startUtf16.toInt(),
                    sourceLengthUtf16 = link.lengthUtf16.toInt(),
                    target = link.target,
                    heading = link.heading,
                    alias = link.alias,
                    resolutionKind = link.resolutionKind,
                    resolvedPath = link.resolvedPath,
                    embed = link.embed,
                )
            }
            PreparedInlineCell(text = info.text, runs = runs, links = links)
        }.getOrNull()
}

internal sealed interface RawCellLink {
    val start: Int
    val end: Int

    data class Wiki(override val start: Int, override val end: Int, val inner: String) : RawCellLink
    data class Markdown(override val start: Int, override val end: Int, val labelStart: Int, val labelEnd: Int) : RawCellLink
}

internal data class TableCellHit(
    val row: Int,
    val column: Int,
    val localX: Float,
    val localY: Float,
)

internal object TableCellLinks {
    private const val INLINE_PREFIX = "X "

    fun extractAll(
        media: MediaBlock,
        extractor: TableCellLinkExtractor = NativeTableCellLinkExtractor,
    ): List<List<TextLink>> =
        media.cells.map { cell ->
            extractForCell(cell, extractor)
        }

    fun extractForCell(
        cell: TableCell,
        extractor: TableCellLinkExtractor = NativeTableCellLinkExtractor,
    ): List<TextLink> = extractForCell(
        cellSource = cell.source,
        cellText = cell.text,
        runs = cell.runs,
        extractor = extractor,
    )

    fun extractForCell(
        cellSource: String,
        cellText: String,
        runs: List<MediaRun>,
        extractor: TableCellLinkExtractor = NativeTableCellLinkExtractor,
    ): List<TextLink> {
        val linkRuns = runs.filter { it.mask.toInt() and MASK_LINK != 0 && it.length > 0uL }
            .sortedBy { it.start }
        if (linkRuns.isEmpty() || cellSource.isBlank() || cellText.isEmpty()) return emptyList()

        val displaySegments = mergeAdjacentDisplaySegments(linkRuns, cellText.length)
        if (displaySegments.isEmpty()) return emptyList()

        val rawLinks = scanCellSourceLinks(cellSource)
        if (rawLinks.isEmpty()) return emptyList()

        val normalizedSource = normalizeEscapedPipesInWikiLinks(cellSource)
        if (rawLinks.size == 1 && displaySegments.size == 1) {
            val seg = displaySegments[0]
            val displaySlice = cellText.substring(seg.first, seg.last + 1)
            val resolved = resolveSingleLink(
                raw = rawLinks[0],
                normalizedSource = normalizedSource,
                displayStart = seg.first,
                displayEnd = seg.last + 1,
                displaySlice = displaySlice,
                extractor = extractor,
            )
            if (resolved != null) return listOf(resolved)
        }

        return resolveViaPrepareInline(
            normalizedSource = normalizedSource,
            cellText = cellText,
            displaySegments = displaySegments,
            extractor = extractor,
        )
    }

    internal fun normalizeEscapedPipesInWikiLinks(source: String): String {
        if (!source.contains("\\|") || !source.contains("[[")) return source
        val out = StringBuilder(source.length)
        var i = 0
        val n = source.length
        while (i < n) {
            val ch = source[i]
            if (ch == '`' ) {
                var ticks = 0
                while (i + ticks < n && source[i + ticks] == '`') ticks++
                val close = source.indexOf("`".repeat(ticks), i + ticks)
                val end = if (close >= 0) close + ticks else n
                out.append(source, i, end)
                i = end
                continue
            }
            if (ch == '[' && i + 1 < n && source[i + 1] == '[' && (i == 0 || source[i - 1] != '!')) {
                val close = source.indexOf("]]", i + 2)
                if (close > i + 1) {
                    val inner = source.substring(i + 2, close).replace("\\|", "|")
                    out.append("[[").append(inner).append("]]")
                    i = close + 2
                    continue
                }
            }
            out.append(ch)
            i++
        }
        return out.toString()
    }

    internal fun scanCellSourceLinks(source: String): List<RawCellLink> = buildList {
        var i = 0
        val n = source.length
        while (i < n) {
            val ch = source[i]
            if (ch == '\\' && i + 1 < n) {
                i += 2
                continue
            }
            if (ch == '`') {
                var ticks = 0
                while (i + ticks < n && source[i + ticks] == '`') ticks++
                val close = source.indexOf("`".repeat(ticks), i + ticks)
                i = if (close >= 0) close + ticks else i + ticks
                continue
            }
            if (ch == '!' && i + 1 < n && source[i + 1] == '[') {
                if (i + 2 < n && source[i + 2] == '[') {
                    val close = source.indexOf("]]", i + 3)
                    i = if (close >= 0) close + 2 else i + 3
                    continue
                }
                val closeBracket = findClosingBracket(source, i + 1)
                if (closeBracket > i + 1 && source.getOrNull(closeBracket + 1) == '(') {
                    val closeParen = findClosingParen(source, closeBracket + 1)
                    if (closeParen > closeBracket + 1) {
                        i = closeParen + 1
                        continue
                    }
                }
                i += 2
                continue
            }
            if (ch == '[' && i + 1 < n && source[i + 1] == '[') {
                val close = source.indexOf("]]", i + 2)
                if (close > i + 2) {
                    add(RawCellLink.Wiki(i, close + 2, source.substring(i + 2, close)))
                    i = close + 2
                    continue
                }
            }
            if (ch == '[') {
                val closeBracket = findClosingBracket(source, i)
                if (closeBracket > i && source.getOrNull(closeBracket + 1) == '(') {
                    val closeParen = findClosingParen(source, closeBracket + 1)
                    if (closeParen > closeBracket + 1) {
                        add(RawCellLink.Markdown(i, closeParen + 1, i + 1, closeBracket))
                        i = closeParen + 1
                        continue
                    }
                }
            }
            i++
        }
    }

    private fun resolveSingleLink(
        raw: RawCellLink,
        normalizedSource: String,
        displayStart: Int,
        displayEnd: Int,
        displaySlice: String,
        extractor: TableCellLinkExtractor,
    ): TextLink? {
        return when (raw) {
            is RawCellLink.Wiki -> {
                val unescapedInner = raw.inner.replace("\\|", "|")
                val pipeIndex = unescapedInner.indexOf('|')
                val alias = if (pipeIndex >= 0) unescapedInner.substring(pipeIndex + 1) else null
                val targetPart = if (pipeIndex >= 0) unescapedInner.substring(0, pipeIndex) else unescapedInner
                val wikiToken = "[[$unescapedInner]]"
                val extracted = extractor.extractWiki(wikiToken, 0) ?: return null
                val expectedDisplay = if (alias != null && alias.isNotBlank()) alias else targetPart
                if (expectedDisplay != displaySlice && stripSimpleFormatting(expectedDisplay) != displaySlice) {
                    null
                } else {
                    TextLink(
                        start = displayStart,
                        end = displayEnd,
                        target = extracted.target,
                        heading = extracted.heading,
                        alias = alias?.takeIf { it.isNotBlank() },
                        resolution = "wiki",
                        resolvedPath = null,
                        embed = false,
                    )
                }
            }
            is RawCellLink.Markdown -> {
                val labelRaw = normalizedSource.substring(
                    raw.labelStart.coerceIn(0, normalizedSource.length),
                    raw.labelEnd.coerceIn(0, normalizedSource.length),
                )
                val labelMatches = labelRaw == displaySlice || stripSimpleFormatting(labelRaw) == displaySlice
                if (!labelMatches) return null
                val hit = extractor.extractMarkdown(normalizedSource, raw.start) ?: return null
                if (hit.kind != "inline" || hit.destination.isBlank()) return null
                TextLink(
                    start = displayStart,
                    end = displayEnd,
                    target = hit.destination,
                    heading = null,
                    alias = labelRaw.takeIf { it.isNotEmpty() },
                    resolution = "markdown_direct",
                    resolvedPath = null,
                    embed = false,
                )
            }
        }
    }

    private fun resolveViaPrepareInline(
        normalizedSource: String,
        cellText: String,
        displaySegments: List<IntRange>,
        extractor: TableCellLinkExtractor,
    ): List<TextLink> {
        val prefixed = INLINE_PREFIX + normalizedSource
        val prepared = extractor.prepareInline(prefixed) ?: return emptyList()
        if (!prepared.text.startsWith(INLINE_PREFIX)) return emptyList()
        val strippedText = prepared.text.removePrefix(INLINE_PREFIX)
        if (strippedText != cellText) return emptyList()

        val prefixLen = INLINE_PREFIX.length
        val result = ArrayList<TextLink>()

        for (link in prepared.links) {
            if (link.embed) continue
            val displayRange = mapPreparedSourceToDisplay(
                prepared.runs,
                link.sourceStartUtf16,
                link.sourceLengthUtf16,
                prefixLen,
                cellText.length,
            ) ?: continue
            result.add(
                TextLink(
                    start = displayRange.first,
                    end = displayRange.last + 1,
                    target = link.target,
                    heading = link.heading,
                    alias = link.alias,
                    resolution = link.resolutionKind,
                    resolvedPath = link.resolvedPath,
                    embed = false,
                ),
            )
        }

        val sortedRuns = prepared.runs
            .filter { it.mask and MASK_LINK != 0 && it.displayLength > 0 }
            .sortedBy { it.displayStart }
        val mergedPreparedLinkRuns = ArrayList<PreparedInlineRun>()
        for (run in sortedRuns) {
            val prev = mergedPreparedLinkRuns.lastOrNull()
            if (prev != null &&
                prev.displayStart + prev.displayLength == run.displayStart &&
                prev.sourceStartUtf16 + prev.sourceLengthUtf16 == run.sourceStartUtf16
            ) {
                mergedPreparedLinkRuns[mergedPreparedLinkRuns.lastIndex] = prev.copy(
                    displayLength = prev.displayLength + run.displayLength,
                    sourceLengthUtf16 = prev.sourceLengthUtf16 + run.sourceLengthUtf16,
                )
            } else {
                mergedPreparedLinkRuns.add(run)
            }
        }
        for (run in mergedPreparedLinkRuns) {
            val localStart = (run.displayStart - prefixLen).coerceIn(0, cellText.length)
            val localEnd = (run.displayStart + run.displayLength - prefixLen).coerceIn(localStart, cellText.length)
            if (localEnd <= localStart) continue
            if (result.any { localStart < it.end && localEnd > it.start }) continue
            val sourceOffset = run.sourceStartUtf16 - prefixLen
            if (sourceOffset !in 0 until normalizedSource.length) continue
            val hit = extractor.extractMarkdown(normalizedSource, sourceOffset) ?: continue
            if (hit.kind != "inline" || hit.destination.isBlank()) continue
            result.add(
                TextLink(
                    start = localStart,
                    end = localEnd,
                    target = hit.destination,
                    heading = null,
                    alias = cellText.substring(localStart, localEnd).takeIf { it.isNotEmpty() },
                    resolution = "markdown_direct",
                    resolvedPath = null,
                    embed = false,
                ),
            )
        }

        // Reject any candidate that does not land cleanly inside the table cell's MASK_LINK display spans.
        return result.filter { link ->
            displaySegments.any { seg -> link.start >= seg.first && link.end <= seg.last + 1 }
        }.sortedBy { it.start }
    }

    private fun mapPreparedSourceToDisplay(
        runs: List<PreparedInlineRun>,
        sourceStart: Int,
        sourceLength: Int,
        prefixLen: Int,
        maxDisplayLen: Int,
    ): IntRange? {
        val sourceEnd = sourceStart + sourceLength
        var minDisplay = Int.MAX_VALUE
        var maxDisplay = Int.MIN_VALUE
        for (run in runs) {
            val runSourceStart = run.sourceStartUtf16
            val runSourceEnd = run.sourceStartUtf16 + run.sourceLengthUtf16
            if (runSourceEnd <= sourceStart || runSourceStart >= sourceEnd) continue
            val overlapStart = maxOf(sourceStart, runSourceStart) - runSourceStart
            val overlapEnd = minOf(sourceEnd, runSourceEnd) - runSourceStart
            val dispStart = run.displayStart + overlapStart - prefixLen
            val dispEnd = run.displayStart + overlapEnd - prefixLen
            if (dispEnd > dispStart) {
                minDisplay = minOf(minDisplay, dispStart)
                maxDisplay = maxOf(maxDisplay, dispEnd)
            }
        }
        val clampedStart = minDisplay.coerceIn(0, maxDisplayLen)
        val clampedEnd = maxDisplay.coerceIn(0, maxDisplayLen)
        return if (clampedEnd > clampedStart) clampedStart until clampedEnd else null
    }

    private fun mergeAdjacentDisplaySegments(runs: List<MediaRun>, textLength: Int): List<IntRange> {
        val merged = ArrayList<IntRange>()
        for (run in runs) {
            val start = run.start.toInt().coerceIn(0, textLength)
            val end = (run.start + run.length).toInt().coerceIn(start, textLength)
            if (end <= start) continue
            val prev = merged.lastOrNull()
            if (prev != null && prev.last + 1 == start) {
                merged[merged.lastIndex] = prev.first until end
            } else {
                merged.add(start until end)
            }
        }
        return merged
    }

    private fun stripSimpleFormatting(value: String): String {
        val out = StringBuilder(value.length)
        var i = 0
        while (i < value.length) {
            val ch = value[i]
            if (ch == '\\' && i + 1 < value.length) {
                out.append(value[i + 1])
                i += 2
                continue
            }
            if (ch != '*' && ch != '_' && ch != '`' && ch != '~' && ch != '=') {
                out.append(ch)
            }
            i++
        }
        return out.toString()
    }

    private fun findClosingBracket(source: String, openIndex: Int): Int {
        var depth = 0
        var i = openIndex
        while (i < source.length) {
            val ch = source[i]
            if (ch == '\\') {
                i += 2
                continue
            }
            if (ch == '[') depth++
            else if (ch == ']') {
                depth--
                if (depth == 0) return i
            }
            i++
        }
        return -1
    }

    private fun findClosingParen(source: String, openIndex: Int): Int {
        var depth = 0
        var inQuote: Char? = null
        var i = openIndex
        while (i < source.length) {
            val ch = source[i]
            if (ch == '\\') {
                i += 2
                continue
            }
            if (inQuote != null) {
                if (ch == inQuote) inQuote = null
                i++
                continue
            }
            if (ch == '"' || ch == '\'') {
                inQuote = ch
                i++
                continue
            }
            if (ch == '(') depth++
            else if (ch == ')') {
                depth--
                if (depth == 0) return i
            }
            i++
        }
        return -1
    }

    /**
     * 复用 drawTable 的行高、列宽、对齐补偿与 padding 几何反算表格内点击坐标。
     * 命中 padding 区域、表外空白或超出单元格内容宽度时返回 null。
     */
    fun hitTestCell(
        x: Float,
        y: Float,
        columns: List<Float>,
        rowHeights: List<Float>,
        alignments: List<Int>,
        layoutWidthAt: (row: Int, col: Int) -> Float?,
        paddingX: Float,
        paddingY: Float,
    ): TableCellHit? {
        if (x < 0f || y < 0f || columns.isEmpty() || rowHeights.isEmpty()) return null
        var rowTop = 0f
        var hitRow = -1
        var hitRowHeight = 0f
        for (r in rowHeights.indices) {
            val h = rowHeights[r]
            if (y < rowTop + h) {
                hitRow = r
                hitRowHeight = h
                break
            }
            rowTop += h
        }
        if (hitRow < 0) return null
        val localY = y - rowTop - paddingY
        val innerHeight = hitRowHeight - 2f * paddingY
        if (localY < 0f || localY >= innerHeight) return null

        var colLeft = 0f
        var hitCol = -1
        var hitColWidth = 0f
        for (c in columns.indices) {
            val w = columns[c]
            if (x < colLeft + w) {
                hitCol = c
                hitColWidth = w
                break
            }
            colLeft += w
        }
        if (hitCol < 0) return null
        val layoutWidth = layoutWidthAt(hitRow, hitCol) ?: return null
        val available = max(0f, hitColWidth - 2f * paddingX)
        val alignment = alignments.getOrNull(hitCol) ?: 0
        val alignOffset = when (alignment) {
            1 -> (available - layoutWidth) / 2f
            2 -> available - layoutWidth
            else -> 0f
        }
        val localX = x - (colLeft + paddingX + alignOffset)
        if (localX < 0f || localX > layoutWidth) return null
        return TableCellHit(hitRow, hitCol, localX, localY)
    }
}
