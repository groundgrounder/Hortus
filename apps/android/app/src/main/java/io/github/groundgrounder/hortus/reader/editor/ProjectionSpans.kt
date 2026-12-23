// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.text.Editable
import android.text.Spanned
import androidx.compose.ui.graphics.toArgb
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.calloutAccent
import io.github.groundgrounder.hortus.reader.model.calloutBackground
import io.github.groundgrounder.hortus.reader.model.calloutBorder
import io.github.groundgrounder.hortus.reader.model.toArgbCompat
import kotlin.math.ceil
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
    private val frontmatterSummaryLabel: (Int) -> String = { "Properties · $it" },
) {
    private val projection = analysis.projection
    private val maxSpacingRefHeightPx = ceil(bodySize * 2.1f).toInt().coerceAtLeast(1)
    private val frontmatter = analysis.frontmatter
    private val media = buildMap<Int, List<EditorPreview>> {
        for (preview in previews) {
            for (line in projection.coveredLines(preview.range)) put(line, get(line).orEmpty() + preview)
        }
    }
    private val plain = buildMap<Int, List<PlainRun>> {
        for (run in analysis.plainRuns) {
            for (line in projection.coveredLines(run.range)) put(line, get(line).orEmpty() + run)
        }
    }
    private val codeRunsByLine = buildMap<Int, List<PlainRun>> {
        for (run in analysis.codeRuns) {
            for (line in projection.coveredLines(run.range)) put(line, get(line).orEmpty() + run)
        }
    }
    private val math = buildMap<Int, List<SourceRange>> {
        for (range in analysis.mathRanges) {
            for (line in projection.coveredLines(range)) put(line, get(line).orEmpty() + range)
        }
    }
    private val fencedByLine = buildMap<Int, FencedCodeBlock> {
        for (block in analysis.fencedBlocks) {
            if (block.isMermaid) continue
            val coveredByDiagram = block.lines.any { line ->
                media[line].orEmpty().any { it is EditorPreview.Diagram }
            }
            if (coveredByDiagram) continue
            for (line in block.lines) put(line, block)
        }
    }
    private val calloutByLine = buildMap<Int, CalloutBlock> {
        for (block in analysis.callouts) {
            for (line in block.lines) put(line, block)
        }
    }
    private var active = emptySet<Int>()
    private var composing: SourceRange? = null
    private var rendered = false

    fun update(selection: SourceRange?, composition: SourceRange?) {
        if (editable.length != analysis.text.length) return
        val next = if (sourceMode) emptySet() else projection.activeLines(selection, composition)
        val dirty = LivePreviewProjection.symmetricDifference(active, next).toMutableSet()
        if (composing != composition) {
            composing?.let { dirty.addAll(projection.coveredLines(it)) }
            composition?.let { dirty.addAll(projection.coveredLines(it)) }
        }
        active = next
        composing = composition
        if (!rendered) {
            removeIn(SourceRange(0, editable.length))
            for (line in 0 until projection.lineCount) applyLine(line)
            rendered = true
            return
        }
        if (dirty.isEmpty()) return
        val widened = dirty.toMutableSet()
        for (line in dirty) {
            for (preview in media[line].orEmpty()) widened.addAll(projection.coveredLines(preview.range))
            fencedByLine[line]?.let { block -> for (l in block.lines) widened.add(l) }
            calloutByLine[line]?.let { block -> for (l in block.lines) widened.add(l) }
            frontmatter?.takeIf { line in it.lines }?.let { block -> for (l in block.lines) widened.add(l) }
        }
        widened.forEach { removeIn(projection.lineRange(it)) }
        widened.forEach(::applyLine)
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
        val runs = projection.lineRuns(line)
        applyPlainRuns(content, plain[line].orEmpty())

        val front = frontmatter?.takeIf { line in it.lines }
        if (front != null) {
            val frontActive = sourceMode || front.lines.any(active::contains)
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
            addTextLineSpacing(full, multiplier = 1.18f)
            applyText(runs, emptyList())
            applyPlainRuns(content, codeRunsByLine[line].orEmpty())
            return
        }

        val codeBlock = fencedByLine[line]
        if (codeBlock != null) {
            val blockActive = sourceMode || codeBlock.lines.any(active::contains)
            if (!blockActive) {
                val insetPx = (10f * density).roundToInt().coerceAtLeast(1)
                val cornerPx = 8f * density
                val hasLanguage = !codeBlock.language.isNullOrBlank() && codeBlock.languageRange != null
                val firstVisibleLine = if (hasLanguage) codeBlock.openingLine else codeBlock.openingLine + 1
                val lastVisibleLine = when {
                    codeBlock.closingLine == null -> codeBlock.lastLine
                    codeBlock.closingLine - 1 >= firstVisibleLine -> codeBlock.closingLine - 1
                    else -> firstVisibleLine
                }
                if (line == codeBlock.closingLine || (line == codeBlock.openingLine && !hasLanguage)) {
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
                        roundTop = isFirstVisible,
                        roundBottom = isLastVisible,
                    ),
                    full,
                )
                val topPad = if (isFirstVisible) (6f * density).roundToInt() else 0
                val bottomPad = if (isLastVisible) (6f * density).roundToInt() else 0
                addTextLineSpacing(full, multiplier = 1.18f, topExtraPx = topPad, bottomExtraPx = bottomPad)
                if (line == codeBlock.openingLine && hasLanguage) {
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
            addTextLineSpacing(full, multiplier = 1.18f)
            applyText(runs, emptyList())
            applyPlainRuns(content, codeRunsByLine[line].orEmpty())
            return
        }

        if (sourceMode || line in active) {
            addTextLineSpacing(full)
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
                            bodySize = bodySize,
                            density = density,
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
        val headingLevel = runs.maxOfOrNull { SourceMask.heading(it.mask) } ?: 0
        when (classifyBlockLineMode(line, content, visibleBlockPreviews, projection)) {
            BlockLineMode.COLLAPSED_LINE -> addParagraphSpan(CollapsedPreviewLine(), full)
            BlockLineMode.TEXT_LINE -> {
                if (content.length == 0 && callout == null) {
                    addParagraphSpan(CompactBlankLineSpan(0.45f), full)
                } else {
                    val (topExtra, bottomExtra) = when {
                        headingLevel > 0 -> (6f * density).roundToInt() to (2f * density).roundToInt()
                        callout != null -> {
                            val top = if (line == callout.headerLine) (6f * density).roundToInt() else 0
                            val bot = if (line == callout.lines.last) (6f * density).roundToInt() else 0
                            top to bot
                        }
                        else -> 0 to 0
                    }
                    addTextLineSpacing(full, topExtraPx = topExtra, bottomExtraPx = bottomExtra)
                }
            }
            BlockLineMode.BLOCK_MEDIA_LINE -> Unit
        }

        val reserved = replacements + math[line].orEmpty()
        val checked = projection.taskMarker(line, runs)
        if (checked != null && reserved.none(checked::overlaps)) {
            val mark = analysis.text.indexOf('[', checked.start) + 1
            add(TaskCheckboxSpan(analysis.text[mark].equals('x', ignoreCase = true), palette.accentArgb), checked)
            replacements.add(checked)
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
            val inset = (bodySize * 0.8f).roundToInt().coerceAtLeast(1)
            val accentArgb = calloutAccent(callout.kind, palette).toArgbCompat()
            val bgArgb = calloutBackground(callout.kind, palette).toArgbCompat()
            val borderArgb = calloutBorder(callout.kind, palette).toArgbCompat()
            addParagraphSpan(
                QuoteMargin(
                    inset,
                    accentArgb,
                    bgArgb,
                    borderColor = borderArgb,
                    drawTopBorder = line == callout.lines.first,
                    drawBottomBorder = line == callout.lines.last,
                ),
                full,
            )
            applyText(runs, excluded)
            if (line == callout.headerLine) {
                applyOverlay(content, excluded, EditorColorSpan(palette.textArgb, bold = true))
            }
        } else {
            if (runs.any { it.mask and SourceMask.QUOTE != 0 }) {
                val inset = (bodySize * 0.8f).roundToInt().coerceAtLeast(1)
                addParagraphSpan(QuoteMargin(inset, palette.accentArgb, palette.quoteBackground.toArgb()), full)
            }
            applyText(runs, excluded)
        }
    }

    private fun applyOverlay(range: SourceRange, excluded: List<SourceRange>, span: EditorSpan) {
        val ordered = excluded.sortedBy { it.start }
        var start = range.start
        for (skip in ordered) {
            if (!skip.overlaps(range)) continue
            if (skip.start > start) add(span, SourceRange(start, skip.start))
            start = maxOf(start, skip.end)
        }
        if (start < range.end) add(span, SourceRange(start, range.end))
    }

    private fun applyText(runs: List<StyleRun>, excluded: List<SourceRange>) {
        val ordered = excluded.sortedBy { it.start }
        for (run in runs) {
            if (run.mask == 0) continue
            var start = run.range.start
            for (range in ordered) {
                if (!range.overlaps(run.range)) continue
                add(EditorTextSpan(run.mask, palette, sourceMode), SourceRange(start, range.start))
                start = maxOf(start, range.end)
            }
            add(EditorTextSpan(run.mask, palette, sourceMode), SourceRange(start, run.range.end))
        }
    }
}
