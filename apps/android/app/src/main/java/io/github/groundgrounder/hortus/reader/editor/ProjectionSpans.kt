// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.text.Editable
import android.text.Spanned
import androidx.compose.ui.graphics.toArgb
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.calloutAccent
import io.github.groundgrounder.hortus.reader.model.calloutBackground
import io.github.groundgrounder.hortus.reader.model.calloutBorder
import io.github.groundgrounder.hortus.reader.model.toArgbCompat
import kotlin.math.roundToInt

internal fun isValidParagraphBoundary(text: CharSequence, start: Int, end: Int): Boolean {
    if (start < 0 || end > text.length || start >= end) return false
    val startsAtBoundary = start == 0 || text[start - 1] == '\n'
    val endsAtBoundary = end == text.length || text[end - 1] == '\n'
    return startsAtBoundary && endsAtBoundary
}

internal enum class BlockLineMode {
    TEXT_LINE,
    BLOCK_MEDIA_LINE,
    COLLAPSED_LINE,
}

internal fun classifyBlockLineMode(
    line: Int,
    content: SourceRange,
    blockPreviews: List<Pair<SourceRange, Boolean>>,
    projection: LivePreviewProjection,
): BlockLineMode {
    var hasBlockMedia = false
    for ((range, isBlock) in blockPreviews) {
        if (!isBlock) continue
        val firstLine = projection.lineAt(range.start)
        if (line == firstLine) {
            hasBlockMedia = true
        } else if (line > firstLine && range.start <= content.start && range.end >= content.end) {
            return BlockLineMode.COLLAPSED_LINE
        }
    }
    return if (hasBlockMedia) BlockLineMode.BLOCK_MEDIA_LINE else BlockLineMode.TEXT_LINE
}

internal fun resolveEditorInlineBackgroundColor(
    mask: Int,
    palette: ReaderPalette,
    sourceMode: Boolean,
): Int? {
    if (sourceMode) return null
    val isBlockCode = mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE) != 0
    return when {
        mask and SourceMask.INLINE_CODE != 0 && !isBlockCode ->
            palette.codeBackground.copy(alpha = 0.9f).toArgb()
        mask and SourceMask.HIGHLIGHT != 0 -> palette.highlight.toArgb()
        mask and SourceMask.TAG != 0 -> palette.tagBackground.toArgb()
        else -> null
    }
}

internal fun resolveActiveBlockLineSpacing(
    userSpacing: Float,
    blockSpacing: Float,
    sourceMode: Boolean,
): Float = if (sourceMode) userSpacing else blockSpacing

/** Keeps an index of lines touched by each preview/block so crossing a fence unfolds the entire block. */
internal class ProjectionSpans(
    private val editable: Editable,
    private val analysis: EditorAnalysis,
    previews: List<EditorPreview>,
    private val palette: ReaderPalette,
    private val sourceMode: Boolean,
    private val width: Int,
    private val bodySize: Float,
    private val lineSpacing: Float = 1.0f,
    private val unitScale: Float = 1.0f,
    private val blockMediaPaddingPx: Int = 0,
    private val density: Float = 1.0f,
    private val metrics: ReaderTypographyMetrics = ReaderTypographyMetrics.compute(bodySize, density, lineSpacing),
    private val frontmatterSummaryLabel: (Int) -> String = { "Properties · $it" },
    private val tableSummaryLabel: (Int, Int) -> String = { rows, cols -> "$rows × $cols" },
) {
    private val projection = analysis.projection
    private val maxSpacingRefHeightPx = metrics.maxSpacingRefHeightPx
    private val frontmatter = analysis.frontmatter
    private val media = HashMap<Int, MutableList<EditorPreview>>()
    private val previewEntries = HashMap<PreviewCacheKey, EditorPreview>()
    private val diagramLines = HashSet<Int>()
    private val plain = HashMap<Int, MutableList<PlainRun>>()
    private val codeRunsByLine = HashMap<Int, MutableList<PlainRun>>()
    private val math = HashMap<Int, MutableList<SourceRange>>()
    private val fencedByLine = HashMap<Int, FencedCodeBlock>()
    private val calloutByLine = HashMap<Int, CalloutBlock>()

    init {
        for (preview in previews) {
            previewEntries[previewCacheKey(preview)] = preview
            val isDiagram = preview is EditorPreview.Diagram
            for (line in projection.coveredLines(preview.range)) {
                media.getOrPut(line) { ArrayList(2) }.add(preview)
                if (isDiagram) diagramLines.add(line)
            }
        }
        for (run in analysis.plainRuns) {
            for (line in projection.coveredLines(run.range)) {
                plain.getOrPut(line) { ArrayList(4) }.add(run)
            }
        }
        for (run in analysis.codeRuns) {
            for (line in projection.coveredLines(run.range)) {
                codeRunsByLine.getOrPut(line) { ArrayList(4) }.add(run)
            }
        }
        for (range in analysis.mathRanges) {
            for (line in projection.coveredLines(range)) {
                math.getOrPut(line) { ArrayList(2) }.add(range)
            }
        }
        rebuildFencedIndex()
        for (block in analysis.callouts) {
            for (line in block.lines) calloutByLine[line] = block
        }
    }

    private fun rebuildFencedIndex() {
        fencedByLine.clear()
        for (block in analysis.fencedBlocks) {
            if (block.isMermaid) continue
            var coveredByDiagram = false
            for (line in block.lines) {
                if (line in diagramLines) {
                    coveredByDiagram = true
                    break
                }
            }
            if (coveredByDiagram) continue
            for (line in block.lines) fencedByLine[line] = block
        }
    }

    private fun samePreviewVisual(a: EditorPreview, b: EditorPreview): Boolean = when {
        a is EditorPreview.Math && b is EditorPreview.Math -> a.block == b.block && a.prepared === b.prepared
        a is EditorPreview.Image && b is EditorPreview.Image -> a.bitmap === b.bitmap
        a is EditorPreview.Diagram && b is EditorPreview.Diagram -> a.scene === b.scene
        a is EditorPreview.Table && b is EditorPreview.Table ->
            a.isSummary == b.isSummary && a.tableLayout === b.tableLayout && a.media == b.media
        else -> false
    }

    private var active = emptySet<Int>()
    private var composing: SourceRange? = null
    private var rendered = false
    private val appliedLines = HashSet<Int>()
    private var activeFrontmatter = false
    private val activeFenced = HashSet<FencedCodeBlock>()

    private fun recomputeActiveBlocks() {
        activeFrontmatter = sourceMode || (frontmatter != null && frontmatter.lines.any(active::contains))
        activeFenced.clear()
        if (!sourceMode) {
            for (line in active) {
                fencedByLine[line]?.let(activeFenced::add)
            }
        }
    }

    private fun expandWindow(raw: IntRange): IntRange {
        if (raw.isEmpty() || projection.lineCount <= 0) return IntRange.EMPTY
        var first = raw.first.coerceIn(0, projection.lineCount - 1)
        var last = raw.last.coerceIn(first, projection.lineCount - 1)
        fun widenFor(range: IntRange) {
            if (range.first < first) first = range.first.coerceAtLeast(0)
            if (range.last > last) last = range.last.coerceAtMost(projection.lineCount - 1)
        }
        frontmatter?.let { if (it.lines.last >= first && it.lines.first <= last) widenFor(it.lines) }
        for (boundary in listOf(first, last)) {
            media[boundary]?.forEach { widenFor(projection.coveredLines(it.range)) }
            fencedByLine[boundary]?.let { widenFor(it.lines) }
            calloutByLine[boundary]?.let { widenFor(it.lines) }
        }
        return first..last
    }

    private fun widenDirty(dirty: Set<Int>): Set<Int> {
        val widened = HashSet<Int>(dirty.size * 2)
        widened.addAll(dirty)
        for (line in dirty) {
            media[line]?.forEach { preview -> widened.addAll(projection.coveredLines(preview.range)) }
            fencedByLine[line]?.let { block -> for (l in block.lines) widened.add(l) }
            calloutByLine[line]?.let { block -> for (l in block.lines) widened.add(l) }
            frontmatter?.takeIf { line in it.lines }?.let { block -> for (l in block.lines) widened.add(l) }
        }
        return widened
    }

    fun update(selection: SourceRange?, composition: SourceRange?, visibleWindow: IntRange? = null) {
        if (editable.length != analysis.text.length) return
        val next = if (sourceMode) emptySet() else projection.activeLines(selection, composition)
        val rawWindow = if (visibleWindow == null || visibleWindow.isEmpty()) {
            0 until projection.lineCount
        } else {
            visibleWindow
        }
        val window = expandWindow(rawWindow)
        val activeDirty = LivePreviewProjection.symmetricDifference(active, next).toMutableSet()
        if (composing != composition) {
            composing?.let { activeDirty.addAll(projection.coveredLines(it)) }
            composition?.let { activeDirty.addAll(projection.coveredLines(it)) }
        }
        active = next
        composing = composition
        recomputeActiveBlocks()
        if (!rendered) {
            removeIn(SourceRange(0, editable.length))
            appliedLines.clear()
            for (line in window) {
                applyLine(line)
                appliedLines.add(line)
            }
            rendered = true
            return
        }
        val toRemove = ArrayList<Int>()
        for (line in appliedLines) {
            if (line !in window) toRemove.add(line)
        }
        if (toRemove.isNotEmpty()) {
            for (line in toRemove) {
                removeIn(projection.lineRange(line))
                appliedLines.remove(line)
            }
        }
        val incoming = ArrayList<Int>()
        for (line in window) {
            if (line !in appliedLines) incoming.add(line)
        }
        val widenedDirty = if (activeDirty.isNotEmpty()) widenDirty(activeDirty) else emptySet()
        val toReapply = HashSet<Int>(incoming.size + widenedDirty.size)
        toReapply.addAll(incoming)
        for (line in widenedDirty) {
            if (line in window) toReapply.add(line)
        }
        if (toReapply.isEmpty()) return
        for (line in toReapply) {
            if (line in appliedLines) removeIn(projection.lineRange(line))
        }
        for (line in toReapply) {
            applyLine(line)
            appliedLines.add(line)
        }
    }

    /**
     * 原地合入新的媒体预览集合，仅重刷发生变更且落在当前窗口内的行，避免重建 `ProjectionSpans` 全删全挂。
     * 返回是否有实际 Span 改动。
     */
    fun updatePreviews(
        nextPreviews: List<EditorPreview>,
        selection: SourceRange?,
        composition: SourceRange?,
        visibleWindow: IntRange? = null,
    ): Boolean {
        if (editable.length != analysis.text.length) return false
        if (!rendered) {
            previewEntries.clear()
            media.clear()
            diagramLines.clear()
            for (preview in nextPreviews) {
                previewEntries[previewCacheKey(preview)] = preview
                val isDiagram = preview is EditorPreview.Diagram
                for (line in projection.coveredLines(preview.range)) {
                    media.getOrPut(line) { ArrayList(2) }.add(preview)
                    if (isDiagram) diagramLines.add(line)
                }
            }
            rebuildFencedIndex()
            update(selection, composition, visibleWindow)
            return true
        }
        val nextMap = HashMap<PreviewCacheKey, EditorPreview>(nextPreviews.size)
        for (preview in nextPreviews) {
            nextMap[previewCacheKey(preview)] = preview
        }
        val dirtyLines = HashSet<Int>()
        val removed = ArrayList<EditorPreview>()
        val added = ArrayList<EditorPreview>()
        var diagramTouched = false
        for ((key, old) in previewEntries) {
            val next = nextMap[key]
            if (next == null || !samePreviewVisual(old, next)) {
                removed.add(old)
                if (old is EditorPreview.Diagram) diagramTouched = true
                for (line in projection.coveredLines(old.range)) dirtyLines.add(line)
            }
        }
        for ((key, next) in nextMap) {
            val old = previewEntries[key]
            if (old == null || !samePreviewVisual(old, next)) {
                added.add(next)
                if (next is EditorPreview.Diagram) diagramTouched = true
                for (line in projection.coveredLines(next.range)) dirtyLines.add(line)
            }
        }
        if (removed.isEmpty() && added.isEmpty()) return false
        for (old in removed) {
            previewEntries.remove(previewCacheKey(old))
            for (line in projection.coveredLines(old.range)) {
                media[line]?.let { list ->
                    list.remove(old)
                    if (list.isEmpty()) media.remove(line)
                }
            }
        }
        for (next in added) {
            previewEntries[previewCacheKey(next)] = next
            for (line in projection.coveredLines(next.range)) {
                media.getOrPut(line) { ArrayList(2) }.add(next)
            }
        }
        if (diagramTouched) {
            val previousFenced = HashMap(fencedByLine)
            diagramLines.clear()
            for (entry in previewEntries.values) {
                if (entry is EditorPreview.Diagram) {
                    for (line in projection.coveredLines(entry.range)) diagramLines.add(line)
                }
            }
            rebuildFencedIndex()
            for ((line, block) in previousFenced) {
                if (fencedByLine[line] !== block) dirtyLines.add(line)
            }
            for ((line, block) in fencedByLine) {
                if (previousFenced[line] !== block) dirtyLines.add(line)
            }
        }
        val nextActive = if (sourceMode) emptySet() else projection.activeLines(selection, composition)
        val activeDirty = LivePreviewProjection.symmetricDifference(active, nextActive)
        dirtyLines.addAll(activeDirty)
        if (composing != composition) {
            composing?.let { dirtyLines.addAll(projection.coveredLines(it)) }
            composition?.let { dirtyLines.addAll(projection.coveredLines(it)) }
        }
        active = nextActive
        composing = composition
        recomputeActiveBlocks()
        val rawWindow = if (visibleWindow == null || visibleWindow.isEmpty()) {
            0 until projection.lineCount
        } else {
            visibleWindow
        }
        val window = expandWindow(rawWindow)
        var changed = false
        val toRemove = ArrayList<Int>()
        for (line in appliedLines) {
            if (line !in window) toRemove.add(line)
        }
        if (toRemove.isNotEmpty()) {
            changed = true
            for (line in toRemove) {
                removeIn(projection.lineRange(line))
                appliedLines.remove(line)
            }
        }
        val widenedDirty = widenDirty(dirtyLines)
        val toReapply = HashSet<Int>(widenedDirty.size)
        for (line in widenedDirty) {
            if (line in window) toReapply.add(line)
        }
        for (line in window) {
            if (line !in appliedLines) toReapply.add(line)
        }
        if (toReapply.isEmpty()) return changed
        for (line in toReapply) {
            if (line in appliedLines) removeIn(projection.lineRange(line))
        }
        for (line in toReapply) {
            applyLine(line)
            appliedLines.add(line)
        }
        return true
    }

    fun clearAll() {
        removeIn(SourceRange(0, editable.length))
        appliedLines.clear()
        rendered = false
    }

    private fun removeIn(range: SourceRange) {
        for (span in editable.getSpans(range.start, range.end, EditorSpan::class.java)) {
            val existing = SourceRange(editable.getSpanStart(span), editable.getSpanEnd(span))
            if (existing.overlaps(range) && composing?.overlaps(existing) != true) editable.removeSpan(span)
        }
    }

    private fun add(span: EditorSpan, range: SourceRange) {
        if (range.length > 0 && composing?.overlaps(range) != true) {
            editable.setSpan(span, range.start, range.end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
    }

    private fun addParagraphSpan(span: EditorSpan, range: SourceRange) {
        if (range.length <= 0 || composing?.overlaps(range) == true) return
        val flags = if (isValidParagraphBoundary(editable, range.start, range.end)) {
            Spanned.SPAN_PARAGRAPH
        } else {
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
        }
        editable.setSpan(span, range.start, range.end, flags)
    }

    private fun addTextLineSpacing(
        full: SourceRange,
        multiplier: Float = lineSpacing,
        topExtraPx: Int = 0,
        bottomExtraPx: Int = 0,
    ) {
        if (multiplier > 1.0f || topExtraPx > 0 || bottomExtraPx > 0) {
            addParagraphSpan(
                TextLineSpacingSpan(multiplier, maxSpacingRefHeightPx, topExtraPx, bottomExtraPx),
                full,
            )
        }
    }

    private fun applyPlainRuns(content: SourceRange, runs: List<PlainRun>) {
        for (run in runs) {
            val target = run.range.intersect(content)
            if (target.length <= 0) continue
            add(
                EditorColorSpan(
                    color = syntaxTokenColor(run.token, palette),
                    bold = run.token == PlainToken.HEADER || run.token == PlainToken.KEYWORD,
                ),
                target,
            )
        }
    }

    private fun applyLine(line: Int) {
        val full = projection.lineRange(line)
        val content = projection.lineContent(line)
        if (full.length == 0 || composing?.overlaps(full) == true) return
        if (EditorHeavyDocPolicy.isLongLine(content.length)) return
        val runs = projection.lineRuns(line)
        applyPlainRuns(content, plain[line].orEmpty())

        val front = frontmatter?.takeIf { line in it.lines }
        if (front != null) {
            val frontActive = activeFrontmatter
            if (!frontActive) {
                if (line == front.openingLine) {
                    val label = frontmatterSummaryLabel(front.propertyCount)
                    add(
                        FrontmatterSummarySpan(
                            label = label,
                            textColor = palette.mutedArgb,
                            backgroundColor = palette.codeBackgroundArgb,
                            horizontalPadPx = 8f * density,
                            cornerRadiusPx = 6f * density,
                        ),
                        content,
                    )
                    addTextLineSpacing(full, multiplier = 1.0f, topExtraPx = (2f * density).roundToInt(), bottomExtraPx = (2f * density).roundToInt())
                } else {
                    add(ZeroWidthHiddenSpan(), content)
                    addParagraphSpan(CollapsedPreviewLine(), full)
                }
                return
            }
            addTextLineSpacing(
                full,
                multiplier = resolveActiveBlockLineSpacing(lineSpacing, 1.18f, sourceMode),
            )
            applyText(runs, emptyList())
            applyPlainRuns(content, codeRunsByLine[line].orEmpty())
            return
        }

        val codeBlock = fencedByLine[line]
        if (codeBlock != null) {
            val blockActive = sourceMode || codeBlock in activeFenced
            if (!blockActive) {
                val insetPx = metrics.codeBlockInnerHorizontalPaddingPx
                val cornerPx = 8f * density
                val hasLanguage = !codeBlock.isContinuation && !codeBlock.language.isNullOrBlank() && codeBlock.languageRange != null
                val firstVisibleLine = when {
                    codeBlock.isContinuation -> codeBlock.openingLine
                    hasLanguage -> codeBlock.openingLine
                    else -> codeBlock.openingLine + 1
                }
                val lastVisibleLine = when {
                    codeBlock.closingLine == null -> codeBlock.lastLine
                    codeBlock.closingLine - 1 >= firstVisibleLine -> codeBlock.closingLine - 1
                    else -> firstVisibleLine
                }
                if (line == codeBlock.closingLine || (!codeBlock.isContinuation && line == codeBlock.openingLine && !hasLanguage)) {
                    add(ZeroWidthHiddenSpan(), content)
                    addParagraphSpan(CollapsedPreviewLine(), full)
                    return
                }
                val isFirstVisible = line == firstVisibleLine
                val isLastVisible = line == lastVisibleLine
                addParagraphSpan(
                    CodeBlockBackgroundSpan(
                        insetPx = insetPx,
                        backgroundColor = palette.codeBackgroundArgb,
                        cornerRadiusPx = cornerPx,
                        roundTop = isFirstVisible && !codeBlock.isContinuation,
                        roundBottom = isLastVisible,
                    ),
                    full,
                )
                val topPad = if (isFirstVisible && !codeBlock.isContinuation) metrics.codeBlockInnerVerticalPaddingPx else 0
                val bottomPad = if (isLastVisible) metrics.codeBlockInnerVerticalPaddingPx else 0
                addTextLineSpacing(
                    full,
                    multiplier = metrics.codeBlockLineSpacing,
                    topExtraPx = topPad,
                    bottomExtraPx = bottomPad,
                )
                if (!codeBlock.isContinuation && line == codeBlock.openingLine && hasLanguage) {
                    add(ZeroWidthHiddenSpan(), codeBlock.fenceMarkerRange)
                    codeBlock.trailingInfoRange?.let { add(ZeroWidthHiddenSpan(), it) }
                    val hiddenOpening = listOfNotNull(codeBlock.fenceMarkerRange, codeBlock.trailingInfoRange)
                    applyText(runs, hiddenOpening)
                    add(
                        EditorColorSpan(color = palette.mutedArgb, bold = false, relativeSize = 0.80f),
                        codeBlock.languageRange,
                    )
                } else {
                    applyText(runs, emptyList())
                    applyPlainRuns(content, codeRunsByLine[line].orEmpty())
                }
                return
            }
            addTextLineSpacing(
                full,
                multiplier = resolveActiveBlockLineSpacing(lineSpacing, metrics.codeBlockLineSpacing, sourceMode),
            )
            applyText(runs, emptyList())
            applyPlainRuns(content, codeRunsByLine[line].orEmpty())
            return
        }

        val headingLevel = runs.maxOfOrNull { SourceMask.heading(it.mask) } ?: 0
        if (sourceMode || line in active) {
            addTextLineSpacing(full)
            if (!sourceMode && headingLevel == 1) {
                addParagraphSpan(HeadingBottomRuleSpan(palette.ruleArgb, metrics.h1RuleThicknessPx), full)
            }
            applyText(runs, emptyList())
            return
        }

        val replacements = mutableListOf<SourceRange>()
        val visibleBlockPreviews = mutableListOf<Pair<SourceRange, Boolean>>()
        for (preview in media[line].orEmpty()) {
            if (projection.coveredLines(preview.range).any(active::contains)) continue
            val range = preview.range.intersect(content)
            if (preview is EditorPreview.Math && preview.prepared == null) {
                add(EditorColorSpan(palette.errorArgb), range)
                continue
            }
            if (preview.block) {
                visibleBlockPreviews.add(preview.range to true)
            }
            if (range.length > 0 && replacements.none(range::overlaps)) {
                val firstLine = projection.lineAt(preview.range.start) == line
                add(
                    if (firstLine) {
                        MediaSpan(
                            preview = preview,
                            availableWidth = width,
                            foreground = palette.textArgb,
                            unitScale = unitScale,
                            blockPaddingPx = blockMediaPaddingPx,
                            palette = palette,
                            density = density,
                            tableSummaryLabel = tableSummaryLabel,
                        )
                    } else {
                        ZeroWidthHiddenSpan()
                    },
                    range,
                )
                replacements.add(range)
            }
        }

        val callout = calloutByLine[line]
        when (classifyBlockLineMode(line, content, visibleBlockPreviews, projection)) {
            BlockLineMode.COLLAPSED_LINE -> addParagraphSpan(CollapsedPreviewLine(), full)
            BlockLineMode.TEXT_LINE -> {
                if (content.length == 0 && callout == null) {
                    addParagraphSpan(
                        CompactBlankLineSpan(
                            lineSpacing = metrics.lineSpacing,
                            maxReferenceHeightPx = metrics.maxSpacingRefHeightPx,
                            targetParagraphGapPx = metrics.paragraphGapPx,
                            minHeightPx = metrics.minBlankLineHeightPx,
                        ),
                        full,
                    )
                } else {
                    val (topExtra, bottomExtra) = when {
                        headingLevel > 0 -> metrics.editorHeadingExtraPx(headingLevel)
                        callout != null -> {
                            val top = if (line == callout.headerLine) metrics.calloutOuterVerticalPaddingPx else 0
                            val bot = if (line == callout.lines.last) metrics.calloutOuterVerticalPaddingPx else 0
                            top to bot
                        }
                        else -> 0 to 0
                    }
                    addTextLineSpacing(full, topExtraPx = topExtra, bottomExtraPx = bottomExtra)
                    if (headingLevel == 1) {
                        addParagraphSpan(HeadingBottomRuleSpan(palette.ruleArgb, metrics.h1RuleThicknessPx), full)
                    }
                }
            }
            BlockLineMode.BLOCK_MEDIA_LINE -> Unit
        }

        val reserved = replacements + math[line].orEmpty()
        val checked = projection.taskMarker(line, runs)
        val taskChecked = if (checked != null && reserved.none(checked::overlaps)) {
            val mark = analysis.text.indexOf('[', checked.start) + 1
            val isDone = mark in analysis.text.indices && analysis.text[mark].equals('x', ignoreCase = true)
            add(TaskCheckboxSpan(isDone, palette.accentArgb), checked)
            replacements.add(checked)
            isDone
        } else {
            false
        }
        val rule = projection.rule(line, runs)
        if (rule != null && reserved.none(rule::overlaps)) {
            add(RuleSpan(width, palette.ruleArgb), rule)
            replacements.add(rule)
        }
        if (checked == null && rule == null) {
            val bullet = projection.unorderedListBullet(line, runs)
            if (bullet != null && reserved.none(bullet::overlaps)) {
                add(BulletMarkerSpan(palette.mutedArgb), bullet)
                replacements.add(bullet)
            }
        }
        val calloutTag = if (callout != null && line == callout.headerLine) {
            projection.calloutTagRange(line, runs)?.takeIf { reserved.none(it::overlaps) }
        } else null
        if (callout != null && calloutTag != null) {
            val accentArgb = calloutAccent(callout.kind, palette).toArgbCompat()
            val hasTitle = calloutTag.end < content.end &&
                analysis.text.substring(calloutTag.end, content.end).isNotBlank()
            val display = if (hasTitle) "${callout.kind.uppercase()} ·" else callout.kind.uppercase()
            add(CalloutLabelSpan(display, accentArgb), calloutTag)
            replacements.add(calloutTag)
        }
        val hidden = projection.hiddenMarkers(line, active, runs, replacements + math[line].orEmpty())
        for (range in hidden) add(ZeroWidthHiddenSpan(), range)
        val excluded = replacements + hidden
        if (callout != null) {
            val inset = metrics.quoteIndentPx
            val accentArgb = calloutAccent(callout.kind, palette).toArgbCompat()
            val bgArgb = calloutBackground(callout.kind, palette).toArgbCompat()
            val borderArgb = calloutBorder(callout.kind, palette).toArgbCompat()
            addParagraphSpan(
                QuoteMargin(
                    inset = inset,
                    tint = accentArgb,
                    background = bgArgb,
                    borderColor = borderArgb,
                    drawTopBorder = line == callout.lines.first,
                    drawBottomBorder = line == callout.lines.last,
                ),
                full,
            )
            applyText(runs, excluded)
            if (line == callout.headerLine) {
                applyOverlay(content, excluded) { EditorColorSpan(palette.textArgb, bold = true) }
            }
        } else {
            if (runs.any { it.mask and SourceMask.QUOTE != 0 }) {
                addParagraphSpan(
                    QuoteMargin(
                        inset = metrics.quoteIndentPx,
                        tint = palette.ruleArgb,
                        background = palette.quoteBackground.toArgb(),
                        ruleWidthPx = metrics.quoteRuleWidthPx,
                    ),
                    full,
                )
            }
            applyText(runs, excluded)
        }
        if (taskChecked && checked != null) {
            var textStart = checked.end
            while (textStart < content.end && analysis.text[textStart] == ' ') textStart++
            if (textStart < content.end) {
                val taskRange = SourceRange(textStart, content.end)
                applyOverlay(taskRange, excluded) { EditorColorSpan(palette.mutedArgb) }
                applyOverlay(taskRange, excluded) { EditorStrikethroughSpan() }
            }
        }
    }

    private fun applyOverlay(range: SourceRange, excluded: List<SourceRange>, spanFactory: () -> EditorSpan) {
        if (excluded.isEmpty()) {
            add(spanFactory(), range)
            return
        }
        val ordered = if (excluded.size <= 1) excluded else excluded.sortedBy { it.start }
        var start = range.start
        for (skip in ordered) {
            if (skip.end <= start) continue
            if (skip.start >= range.end) break
            if (skip.start > start) add(spanFactory(), SourceRange(start, skip.start))
            start = maxOf(start, skip.end)
        }
        if (start < range.end) add(spanFactory(), SourceRange(start, range.end))
    }

    private fun applyText(runs: List<StyleRun>, excluded: List<SourceRange>) {
        if (runs.isEmpty()) return
        val ordered = if (excluded.size <= 1) excluded else excluded.sortedBy { it.start }
        var skipIndex = 0
        var pendingBgStart = -1
        var pendingBgEnd = -1
        var pendingBgColor = 0
        fun flushBg() {
            if (pendingBgEnd > pendingBgStart) {
                add(
                    EditorInlineBackgroundSpan(
                        color = pendingBgColor,
                        cornerRadiusPx = metrics.inlineBackgroundCornerRadiusPx,
                        verticalPaddingPx = metrics.inlineBackgroundVerticalPaddingPx,
                        horizontalPaddingPx = metrics.inlineBackgroundHorizontalPaddingPx,
                    ),
                    SourceRange(pendingBgStart, pendingBgEnd),
                )
            }
            pendingBgStart = -1
            pendingBgEnd = -1
            pendingBgColor = 0
        }
        fun emitSegment(mask: Int, start: Int, end: Int) {
            add(EditorTextSpan(mask, palette, sourceMode), SourceRange(start, end))
            val bgColor = resolveEditorInlineBackgroundColor(mask, palette, sourceMode)
            if (bgColor != null) {
                if (pendingBgEnd == start && pendingBgColor == bgColor) {
                    pendingBgEnd = end
                } else {
                    flushBg()
                    pendingBgStart = start
                    pendingBgEnd = end
                    pendingBgColor = bgColor
                }
            } else {
                flushBg()
            }
        }
        for (run in runs) {
            if (run.mask == 0) {
                flushBg()
                continue
            }
            if (ordered.isEmpty()) {
                emitSegment(run.mask, run.range.start, run.range.end)
                continue
            }
            var start = run.range.start
            while (skipIndex < ordered.size && ordered[skipIndex].end <= start) skipIndex++
            var idx = skipIndex
            while (idx < ordered.size) {
                val range = ordered[idx]
                if (range.start >= run.range.end) break
                if (range.start > start) {
                    emitSegment(run.mask, start, range.start)
                }
                flushBg()
                start = maxOf(start, range.end)
                if (start >= run.range.end) break
                idx++
            }
            if (start < run.range.end) {
                emitSegment(run.mask, start, run.range.end)
            }
        }
        flushBg()
    }
}
