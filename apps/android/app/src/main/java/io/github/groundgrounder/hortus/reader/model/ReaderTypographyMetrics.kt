// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.model

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.text.Layout
import android.text.Spanned
import android.text.TextPaint
import android.text.style.CharacterStyle
import android.text.style.MetricAffectingSpan
import android.text.style.ReplacementSpan
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * 纯函数圆角胶囊边界结果：严格基于字形自身 ascent/descent 与固定微内垫，不受行距与段距影响。
 */
internal data class InlinePillBounds(
    val left: Float,
    val top: Float,
    val right: Float,
    val bottom: Float,
) {
    val height: Float get() = (bottom - top).coerceAtLeast(0f)
}

/**
 * 阅读态与实时预览编辑态共用的单一排版度量真相源。
 * 全部数值由正文像素字号、屏幕密度与行距倍率纯函数推导，可在纯 JVM 单测中直接核验。
 */
internal data class ReaderTypographyMetrics(
    val bodySizePx: Float,
    val density: Float,
    val lineSpacing: Float,
    val containerTopPaddingPx: Int,
    val itemVerticalPaddingPx: Int,
    val paragraphTopPx: Int,
    val paragraphBottomPx: Int,
    val paragraphGapPx: Int,
    val h1RuleThicknessPx: Float,
    val quoteIndentPx: Int,
    val quoteRuleWidthPx: Float,
    val quoteVerticalPaddingPx: Int,
    val calloutOuterVerticalPaddingPx: Int,
    val calloutTextVerticalPaddingPx: Int,
    val inlineCodeSizePx: Float,
    val codeBlockSizePx: Float,
    val codeBlockLineSpacing: Float,
    val codeBlockOuterVerticalPaddingPx: Int,
    val codeBlockInnerHorizontalPaddingPx: Int,
    val codeBlockInnerVerticalPaddingPx: Int,
    val taskCheckboxWidthScale: Float,
    val blockMediaPaddingPx: Int,
    val editorBlockMediaPaddingPx: Int,
    val inlineBackgroundVerticalPaddingPx: Float,
    val inlineBackgroundHorizontalPaddingPx: Float,
    val inlineBackgroundCornerRadiusPx: Float,
    val minBlankLineHeightPx: Int,
    val maxSpacingRefHeightPx: Int,
    val blankLineHeightPx: Int,
) {
    fun computeLineSpacingExtraPx(naturalLineHeightPx: Int, multiplier: Float = lineSpacing): Int =
        Companion.computeLineSpacingExtraPx(naturalLineHeightPx, multiplier, maxSpacingRefHeightPx)

    fun computeBlankLineHeightPx(naturalLineHeightPx: Int): Int =
        Companion.computeBlankLineHeightPx(
            naturalLineHeightPx = naturalLineHeightPx,
            lineSpacing = lineSpacing,
            targetParagraphGapPx = paragraphGapPx,
            maxReferenceHeightPx = maxSpacingRefHeightPx,
            minBlankLineHeightPx = minBlankLineHeightPx,
        )

    fun taskCheckboxWidthPx(textSizePx: Float): Int =
        ceil(textSizePx * taskCheckboxWidthScale).toInt().coerceAtLeast(1)

    fun readerHeadingPaddingPx(level: Int): Pair<Int, Int> {
        val safeDensity = density.coerceAtLeast(0.5f)
        return if (level == 1) {
            (H1_TOP_DP * safeDensity).roundToInt() to (H1_BOTTOM_DP * safeDensity).roundToInt()
        } else {
            (HEADING_TOP_DP * safeDensity).roundToInt() to (HEADING_BOTTOM_DP * safeDensity).roundToInt()
        }
    }

    fun editorHeadingExtraPx(level: Int): Pair<Int, Int> {
        val safeDensity = density.coerceAtLeast(0.5f)
        return if (level == 1) {
            (EDITOR_H1_TOP_EXTRA_DP * safeDensity).roundToInt() to
                (EDITOR_H1_BOTTOM_EXTRA_DP * safeDensity).roundToInt()
        } else {
            (EDITOR_HEADING_TOP_EXTRA_DP * safeDensity).roundToInt() to
                (EDITOR_HEADING_BOTTOM_EXTRA_DP * safeDensity).roundToInt()
        }
    }

    /** 将 Rust/Markdown 逻辑宽单位（dp/pt）统一换算为目标像素宽。 */
    fun imageRequestedWidthPx(points: UInt?): Int? =
        Companion.imageRequestedWidthPx(points, density)

    companion object {
        const val CONTAINER_TOP_PADDING_DP = 12f
        const val ITEM_VERTICAL_PADDING_DP = 1f
        const val PARAGRAPH_TOP_DP = 2f
        const val PARAGRAPH_BOTTOM_DP = 8f
        const val H1_TOP_DP = 12f
        const val H1_BOTTOM_DP = 12f
        const val HEADING_TOP_DP = 16f
        const val HEADING_BOTTOM_DP = 6f
        const val EDITOR_H1_TOP_EXTRA_DP = 10f
        const val EDITOR_H1_BOTTOM_EXTRA_DP = 8f
        const val EDITOR_HEADING_TOP_EXTRA_DP = 14f
        const val EDITOR_HEADING_BOTTOM_EXTRA_DP = 2f
        const val H1_RULE_THICKNESS_DP = 0.8f
        const val QUOTE_INDENT_DP = 14f
        const val QUOTE_RULE_WIDTH_DP = 2.5f
        const val QUOTE_VERTICAL_PADDING_DP = 6f
        const val CALLOUT_OUTER_VERTICAL_PADDING_DP = 6f
        const val CALLOUT_TEXT_VERTICAL_PADDING_DP = 4f
        const val INLINE_CODE_SCALE = 0.93f
        const val CODE_BLOCK_SCALE = 0.88f
        const val CODE_BLOCK_LINE_SPACING = 1.32f
        const val CODE_BLOCK_OUTER_VERTICAL_PADDING_DP = 8f
        const val CODE_BLOCK_INNER_HORIZONTAL_PADDING_DP = 12f
        const val CODE_BLOCK_INNER_VERTICAL_PADDING_DP = 10f
        const val TASK_CHECKBOX_WIDTH_SCALE = 1.20f
        const val BLOCK_MEDIA_PADDING_DP = 6f
        const val INLINE_BACKGROUND_VERTICAL_PADDING_DP = 1.75f
        const val INLINE_BACKGROUND_HORIZONTAL_PADDING_DP = 2f
        const val INLINE_BACKGROUND_CORNER_RADIUS_DP = 4f
        const val MIN_BLANK_LINE_HEIGHT_DP = 1.5f
        const val MAX_SPACING_REF_HEIGHT_SCALE = 2.1f
        const val DEFAULT_NATURAL_LINE_HEIGHT_RATIO = 1.18f

        fun headingScale(level: Int): Float = when (level) {
            1 -> 1.6f
            2 -> 1.35f
            3 -> 1.15f
            else -> 1f
        }

        fun computeLineSpacingExtraPx(
            naturalLineHeightPx: Int,
            multiplier: Float,
            maxReferenceHeightPx: Int = naturalLineHeightPx,
        ): Int {
            if (naturalLineHeightPx <= 0 || !multiplier.isFinite() || multiplier <= 1.0f) return 0
            val reference = minOf(naturalLineHeightPx, maxReferenceHeightPx.coerceAtLeast(1))
            return (reference * (multiplier - 1.0f)).roundToInt().coerceAtLeast(0)
        }

        fun computeBlankLineHeightPx(
            naturalLineHeightPx: Int,
            lineSpacing: Float,
            targetParagraphGapPx: Int,
            maxReferenceHeightPx: Int,
            minBlankLineHeightPx: Int,
        ): Int {
            val safeMin = minBlankLineHeightPx.coerceAtLeast(1)
            val lineExtra = computeLineSpacingExtraPx(naturalLineHeightPx, lineSpacing, maxReferenceHeightPx)
            val nextTopExtra = lineExtra / 2
            val prevBottomExtra = lineExtra - nextTopExtra
            return (targetParagraphGapPx - prevBottomExtra - nextTopExtra).coerceAtLeast(safeMin)
        }

        fun imageRequestedWidthPx(points: UInt?, density: Float): Int? {
            val value = points?.takeIf { it > 0u } ?: return null
            val safeDensity = density.coerceAtLeast(0.5f)
            return (value.toFloat() * safeDensity).roundToInt().coerceAtLeast(1)
        }

        fun computeInlinePillBounds(
            leftPx: Float,
            rightPx: Float,
            baselinePx: Float,
            glyphAscentPx: Float,
            glyphDescentPx: Float,
            verticalPaddingPx: Float,
            horizontalPaddingPx: Float,
            minLeftPx: Float = -horizontalPaddingPx,
            maxRightPx: Float = Float.MAX_VALUE,
        ): InlinePillBounds {
            val safeVert = verticalPaddingPx.coerceAtLeast(0f)
            val safeHoriz = horizontalPaddingPx.coerceAtLeast(0f)
            val rawLeft = minOf(leftPx, rightPx) - safeHoriz
            val rawRight = maxOf(leftPx, rightPx) + safeHoriz
            return InlinePillBounds(
                left = rawLeft.coerceAtLeast(minLeftPx),
                top = baselinePx + glyphAscentPx - safeVert,
                right = rawRight.coerceAtMost(maxRightPx),
                bottom = baselinePx + glyphDescentPx + safeVert,
            )
        }

        fun compute(
            bodySizePx: Float,
            density: Float,
            lineSpacing: Float,
        ): ReaderTypographyMetrics {
            val safeBody = bodySizePx.coerceAtLeast(1f)
            val safeDensity = density.coerceAtLeast(0.5f)
            val safeSpacing = if (lineSpacing.isFinite()) lineSpacing.coerceAtLeast(1f) else 1f
            val itemVert = (ITEM_VERTICAL_PADDING_DP * safeDensity).roundToInt().coerceAtLeast(1)
            val paraTop = (PARAGRAPH_TOP_DP * safeDensity).roundToInt()
            val paraBottom = (PARAGRAPH_BOTTOM_DP * safeDensity).roundToInt()
            val paraGap = paraBottom + itemVert * 2 + paraTop
            val blockMedia = (BLOCK_MEDIA_PADDING_DP * safeDensity).roundToInt()
            val minBlank = (MIN_BLANK_LINE_HEIGHT_DP * safeDensity).roundToInt().coerceAtLeast(1)
            val maxRef = ceil(safeBody * MAX_SPACING_REF_HEIGHT_SCALE).toInt().coerceAtLeast(1)
            val estimatedNatural = ceil(safeBody * DEFAULT_NATURAL_LINE_HEIGHT_RATIO).toInt().coerceAtLeast(1)
            return ReaderTypographyMetrics(
                bodySizePx = safeBody,
                density = safeDensity,
                lineSpacing = safeSpacing,
                containerTopPaddingPx = (CONTAINER_TOP_PADDING_DP * safeDensity).roundToInt(),
                itemVerticalPaddingPx = itemVert,
                paragraphTopPx = paraTop,
                paragraphBottomPx = paraBottom,
                paragraphGapPx = paraGap,
                h1RuleThicknessPx = max(1f, H1_RULE_THICKNESS_DP * safeDensity),
                quoteIndentPx = (QUOTE_INDENT_DP * safeDensity).roundToInt().coerceAtLeast(1),
                quoteRuleWidthPx = max(1f, QUOTE_RULE_WIDTH_DP * safeDensity),
                quoteVerticalPaddingPx = (QUOTE_VERTICAL_PADDING_DP * safeDensity).roundToInt(),
                calloutOuterVerticalPaddingPx = (CALLOUT_OUTER_VERTICAL_PADDING_DP * safeDensity).roundToInt(),
                calloutTextVerticalPaddingPx = (CALLOUT_TEXT_VERTICAL_PADDING_DP * safeDensity).roundToInt(),
                inlineCodeSizePx = safeBody * INLINE_CODE_SCALE,
                codeBlockSizePx = safeBody * CODE_BLOCK_SCALE,
                codeBlockLineSpacing = CODE_BLOCK_LINE_SPACING,
                codeBlockOuterVerticalPaddingPx = (CODE_BLOCK_OUTER_VERTICAL_PADDING_DP * safeDensity).roundToInt(),
                codeBlockInnerHorizontalPaddingPx = (CODE_BLOCK_INNER_HORIZONTAL_PADDING_DP * safeDensity).roundToInt().coerceAtLeast(1),
                codeBlockInnerVerticalPaddingPx = (CODE_BLOCK_INNER_VERTICAL_PADDING_DP * safeDensity).roundToInt().coerceAtLeast(1),
                taskCheckboxWidthScale = TASK_CHECKBOX_WIDTH_SCALE,
                blockMediaPaddingPx = blockMedia,
                editorBlockMediaPaddingPx = blockMedia + itemVert,
                inlineBackgroundVerticalPaddingPx = INLINE_BACKGROUND_VERTICAL_PADDING_DP * safeDensity,
                inlineBackgroundHorizontalPaddingPx = INLINE_BACKGROUND_HORIZONTAL_PADDING_DP * safeDensity,
                inlineBackgroundCornerRadiusPx = INLINE_BACKGROUND_CORNER_RADIUS_DP * safeDensity,
                minBlankLineHeightPx = minBlank,
                maxSpacingRefHeightPx = maxRef,
                blankLineHeightPx = computeBlankLineHeightPx(
                    naturalLineHeightPx = estimatedNatural,
                    lineSpacing = safeSpacing,
                    targetParagraphGapPx = paraGap,
                    maxReferenceHeightPx = maxRef,
                    minBlankLineHeightPx = minBlank,
                ),
            )
        }
    }
}

/**
 * 标记式内联背景 Span（不写入 paint.bgColor），由阅读与编辑视图共用相对 baseline 的圆角胶囊绘制，
 * 避免被行距倍率或标题段距拉成整行高竖条，同时保持跨行折行、光标与输入法原生体验。
 */
internal open class RoundedInlineBackgroundSpan(
    val color: Int,
    val cornerRadiusPx: Float,
    val verticalPaddingPx: Float,
    val horizontalPaddingPx: Float,
) : CharacterStyle() {
    override fun updateDrawState(tp: TextPaint) = Unit
}

internal fun forEachInlineBackgroundPill(
    layout: Layout,
    text: CharSequence,
    clipTopY: Int,
    clipBottomY: Int,
    scratchPaint: TextPaint,
    scratchPath: Path,
    scratchRect: RectF,
    onPill: (span: RoundedInlineBackgroundSpan, bounds: InlinePillBounds) -> Unit,
) {
    val spanned = text as? Spanned ?: return
    val lineCount = layout.lineCount
    if (lineCount <= 0) return
    val firstLine = layout.getLineForVertical(clipTopY.coerceAtLeast(0)).coerceIn(0, lineCount - 1)
    val lastLine = layout.getLineForVertical(clipBottomY.coerceAtLeast(0)).coerceIn(firstLine, lineCount - 1)
    val windowStart = layout.getLineStart(firstLine)
    val windowEnd = layout.getLineEnd(lastLine)
    if (windowEnd <= windowStart) return
    val spans = spanned.getSpans(windowStart, windowEnd, RoundedInlineBackgroundSpan::class.java)
    if (spans.isEmpty()) return
    for (span in spans) {
        val rawStart = spanned.getSpanStart(span)
        val rawEnd = spanned.getSpanEnd(span)
        val clampedStart = max(rawStart, windowStart)
        val clampedEnd = min(rawEnd, windowEnd)
        if (clampedEnd <= clampedStart) continue
        val spanFirstLine = layout.getLineForOffset(clampedStart).coerceIn(firstLine, lastLine)
        val spanLastLine = layout.getLineForOffset((clampedEnd - 1).coerceAtLeast(clampedStart))
            .coerceIn(spanFirstLine, lastLine)
        for (line in spanFirstLine..spanLastLine) {
            val lineStart = layout.getLineStart(line)
            val lineEnd = layout.getLineEnd(line)
            val lineVisibleEnd = layout.getLineVisibleEnd(line)
            val segStart = max(clampedStart, lineStart)
            val visSegEnd = min(clampedEnd, lineVisibleEnd)
            if (visSegEnd <= segStart) continue
            val segLeft: Float
            val segRight: Float
            if (visSegEnd < lineEnd) {
                scratchPath.reset()
                layout.getSelectionPath(segStart, visSegEnd, scratchPath)
                if (scratchPath.isEmpty) continue
                scratchPath.computeBounds(scratchRect, true)
                if (scratchRect.width() <= 0.5f) continue
                segLeft = scratchRect.left
                segRight = scratchRect.right
            } else {
                // visSegEnd == lineEnd 时紧贴软折行末尾，传入 lineEnd 会让 getSelectionPath 跨入下一行整宽涂满。
                val lastCharStart = if (visSegEnd - 2 >= segStart &&
                    Character.isLowSurrogate(text[visSegEnd - 1]) &&
                    Character.isHighSurrogate(text[visSegEnd - 2])
                ) {
                    visSegEnd - 2
                } else {
                    visSegEnd - 1
                }
                val lastStartX = layout.getPrimaryHorizontal(lastCharStart)
                val lastEdgeX = if (layout.isRtlCharAt(lastCharStart)) {
                    layout.getLineLeft(line)
                } else {
                    layout.getLineRight(line)
                }
                var left = min(lastStartX, lastEdgeX)
                var right = max(lastStartX, lastEdgeX)
                if (lastCharStart > segStart) {
                    scratchPath.reset()
                    layout.getSelectionPath(segStart, lastCharStart, scratchPath)
                    if (!scratchPath.isEmpty) {
                        scratchPath.computeBounds(scratchRect, true)
                        left = min(left, scratchRect.left)
                        right = max(right, scratchRect.right)
                    }
                }
                if (right - left <= 0.5f) continue
                segLeft = left
                segRight = right
            }
            scratchPaint.set(layout.paint)
            val metricSpans = spanned.getSpans(segStart, visSegEnd, MetricAffectingSpan::class.java)
            for (ms in metricSpans) {
                if (ms is ReplacementSpan) continue
                if (spanned.getSpanStart(ms) <= segStart && spanned.getSpanEnd(ms) >= visSegEnd) {
                    ms.updateMeasureState(scratchPaint)
                }
            }
            val fm = scratchPaint.fontMetrics
            val bounds = ReaderTypographyMetrics.computeInlinePillBounds(
                leftPx = segLeft,
                rightPx = segRight,
                baselinePx = layout.getLineBaseline(line).toFloat(),
                glyphAscentPx = fm.ascent,
                glyphDescentPx = fm.descent,
                verticalPaddingPx = span.verticalPaddingPx,
                horizontalPaddingPx = span.horizontalPaddingPx,
                minLeftPx = -span.horizontalPaddingPx,
                maxRightPx = layout.width.toFloat() + span.horizontalPaddingPx,
            )
            onPill(span, bounds)
        }
    }
}

internal fun drawInlineBackgrounds(
    canvas: Canvas,
    layout: Layout,
    text: CharSequence,
    totalPaddingLeft: Int,
    totalPaddingTop: Int,
    clipTopY: Int,
    clipBottomY: Int,
    scratchPaint: TextPaint,
    scratchPath: Path,
    scratchRect: RectF,
    bgPaint: Paint,
) {
    canvas.save()
    canvas.translate(totalPaddingLeft.toFloat(), totalPaddingTop.toFloat())
    try {
        forEachInlineBackgroundPill(
            layout = layout,
            text = text,
            clipTopY = clipTopY,
            clipBottomY = clipBottomY,
            scratchPaint = scratchPaint,
            scratchPath = scratchPath,
            scratchRect = scratchRect,
        ) { span, bounds ->
            bgPaint.color = span.color
            scratchRect.set(bounds.left, bounds.top, bounds.right, bounds.bottom)
            canvas.drawRoundRect(scratchRect, span.cornerRadiusPx, span.cornerRadiusPx, bgPaint)
        }
    } finally {
        canvas.restore()
    }
}
