// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.text.Editable
import android.text.Spanned
import androidx.compose.ui.graphics.toArgb
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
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

/** Keeps an index of lines touched by each preview so crossing a fence unfolds the entire block. */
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
) {
    private val projection = analysis.projection
    private val maxSpacingRefHeightPx = ceil(bodySize * 2.1f).toInt().coerceAtLeast(1)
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
    private val math = buildMap<Int, List<SourceRange>> {
        for (range in analysis.mathRanges) {
            for (line in projection.coveredLines(range)) put(line, get(line).orEmpty() + range)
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

    private fun addTextLineSpacing(full: SourceRange) {
        if (lineSpacing > 1.0f) {
            addParagraphSpan(TextLineSpacingSpan(lineSpacing, maxSpacingRefHeightPx), full)
        }
    }

    private fun applyLine(line: Int) {
        val full = projection.lineRange(line)
        val content = projection.lineContent(line)
        if (full.length == 0 || composing?.overlaps(full) == true) return
        val runs = projection.lineRuns(line)
        for (run in plain[line].orEmpty()) {
            val color = when (run.token) {
                PlainToken.KEY, PlainToken.HEADER -> palette.accentArgb
                PlainToken.COMMENT, PlainToken.SEPARATOR -> palette.mutedArgb
                PlainToken.STRING -> palette.accent.copy(alpha = 0.85f).toArgb()
                PlainToken.NUMBER, PlainToken.LITERAL -> palette.errorArgb
            }
            add(EditorColorSpan(color, run.token == PlainToken.HEADER), run.range.intersect(content))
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
                    if (firstLine) MediaSpan(preview, width, palette.textArgb, unitScale, blockMediaPaddingPx)
                    else ZeroWidthHiddenSpan(),
                    range,
                )
                replacements.add(range)
            }
        }

        when (classifyBlockLineMode(line, content, visibleBlockPreviews, projection)) {
            BlockLineMode.COLLAPSED_LINE -> addParagraphSpan(CollapsedPreviewLine(), full)
            BlockLineMode.TEXT_LINE -> addTextLineSpacing(full)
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
        val hidden = projection.hiddenMarkers(line, active, runs, replacements + math[line].orEmpty())
        for (range in hidden) add(ZeroWidthHiddenSpan(), range)
        if (runs.any { it.mask and SourceMask.QUOTE != 0 }) {
            val callout = runs.any { it.mask and SourceMask.CALLOUT != 0 }
            val inset = (bodySize * 0.8f).roundToInt().coerceAtLeast(1)
            val background = (if (callout) palette.calloutBackground else palette.quoteBackground).toArgb()
            addParagraphSpan(QuoteMargin(inset, palette.accentArgb, background), full)
        }
        applyText(runs, replacements + hidden)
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
