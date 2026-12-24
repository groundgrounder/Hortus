// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.TextPaint
import android.text.style.LeadingMarginSpan
import android.text.style.LineBackgroundSpan
import android.text.style.LineHeightSpan
import android.text.style.MetricAffectingSpan
import android.text.style.ReplacementSpan
import android.text.style.StrikethroughSpan
import android.text.style.UpdateLayout
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.RoundedInlineBackgroundSpan
import io.github.groundgrounder.hortus.reader.render.SceneRenderer
import io.github.groundgrounder.hortus.reader.render.previewDrawZoom
import io.github.groundgrounder.hortus.reader.ui.TableLayout
import io.github.groundgrounder.hortus.reader.ui.drawTable
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens
import androidx.compose.ui.graphics.toArgb
import kotlin.math.ceil
import kotlin.math.roundToInt

internal interface EditorSpan
internal interface SearchHighlight

internal class ZeroWidthHiddenSpan : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) = 0
    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) = Unit
}

internal data class EditorSpanStyle(
    val colorArgb: Int?,
    val bold: Boolean,
    val italic: Boolean,
    val mono: Boolean,
    val sizeScale: Float,
    val underline: Boolean,
    val strike: Boolean,
)

internal fun resolveEditorSpanStyle(
    mask: Int,
    palette: ReaderPalette,
    sourceMode: Boolean,
): EditorSpanStyle {
    val heading = SourceMask.heading(mask)
    val inlineCode = mask and SourceMask.INLINE_CODE != 0
    val blockCode = mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE) != 0
    val sizeScale = if (sourceMode) {
        1f
    } else when {
        heading > 0 -> ReaderTypographyMetrics.headingScale(heading)
        blockCode -> ReaderTypographyMetrics.CODE_BLOCK_SCALE
        inlineCode -> ReaderTypographyMetrics.INLINE_CODE_SCALE
        else -> 1f
    }
    val colorArgb = when {
        mask and (SourceMask.MARKER or SourceMask.COMMENT or SourceMask.FRONTMATTER) != 0 ->
            palette.mutedArgb
        mask and (SourceMask.LINK or SourceMask.TAG or SourceMask.CALLOUT) != 0 ->
            palette.accentArgb
        sourceMode && inlineCode ->
            syntaxTokenColor(PlainToken.TYPE, palette)
        sourceMode && mask and SourceMask.HIGHLIGHT != 0 ->
            syntaxTokenColor(PlainToken.NUMBER, palette)
        else -> null
    }
    return EditorSpanStyle(
        colorArgb = colorArgb,
        bold = mask and SourceMask.STRONG != 0 || heading > 0,
        italic = mask and SourceMask.EMPHASIS != 0,
        mono = inlineCode || blockCode,
        sizeScale = sizeScale,
        underline = mask and SourceMask.LINK != 0 && mask and SourceMask.MARKER == 0,
        strike = mask and SourceMask.STRIKE != 0,
    )
}

internal class EditorTextSpan(
    private val mask: Int,
    private val palette: ReaderPalette,
    private val sourceMode: Boolean,
) : MetricAffectingSpan(), EditorSpan {
    override fun updateMeasureState(paint: TextPaint) {
        val style = resolveEditorSpanStyle(mask, palette, sourceMode)
        if (style.sizeScale != 1f) paint.textSize *= style.sizeScale
        if (style.mono || style.bold || style.italic) {
            val mode = (if (style.bold) Typeface.BOLD else Typeface.NORMAL) or
                (if (style.italic) Typeface.ITALIC else Typeface.NORMAL)
            paint.typeface = Typeface.create(if (style.mono) Typeface.MONOSPACE else paint.typeface, mode)
        }
    }

    override fun updateDrawState(paint: TextPaint) {
        updateMeasureState(paint)
        val style = resolveEditorSpanStyle(mask, palette, sourceMode)
        style.colorArgb?.let { paint.color = it }
        if (style.underline) paint.isUnderlineText = true
        if (style.strike) paint.isStrikeThruText = true
    }
}

internal class EditorInlineBackgroundSpan(
    color: Int,
    cornerRadiusPx: Float,
    verticalPaddingPx: Float,
    horizontalPaddingPx: Float,
) : RoundedInlineBackgroundSpan(color, cornerRadiusPx, verticalPaddingPx, horizontalPaddingPx), EditorSpan

internal class EditorStrikethroughSpan : StrikethroughSpan(), EditorSpan

internal class HeadingBottomRuleSpan(
    private val color: Int,
    private val thicknessPx: Float,
) : LineBackgroundSpan, EditorSpan {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

    override fun drawBackground(
        canvas: Canvas,
        p: Paint,
        left: Int,
        right: Int,
        top: Int,
        baseline: Int,
        bottom: Int,
        text: CharSequence,
        start: Int,
        end: Int,
        lineNumber: Int,
    ) {
        if (bottom <= top) return
        val isLastLineOfParagraph = end >= text.length || text.getOrNull(end - 1) == '\n'
        if (!isLastLineOfParagraph) return
        paint.color = color
        val stroke = maxOf(1f, thicknessPx)
        canvas.drawRect(left.toFloat(), bottom.toFloat() - stroke, right.toFloat(), bottom.toFloat(), paint)
    }
}

internal class EditorColorSpan(
    private val color: Int,
    private val bold: Boolean = false,
    private val relativeSize: Float = 1f,
) : MetricAffectingSpan(), EditorSpan {
    override fun updateDrawState(paint: TextPaint) {
        updateMeasureState(paint)
        paint.color = color
    }

    override fun updateMeasureState(paint: TextPaint) {
        if (relativeSize != 1f) paint.textSize *= relativeSize
        if (bold) paint.typeface = Typeface.create(paint.typeface, Typeface.BOLD)
    }
}

internal class EditorSearchSpan(private val color: Int) : android.text.style.CharacterStyle(), SearchHighlight {
    override fun updateDrawState(paint: TextPaint) { paint.bgColor = color }
}

internal class BulletMarkerSpan(private val color: Int) : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int =
        ceil(paint.measureText("•")).toInt().coerceAtLeast(1)

    override fun draw(
        canvas: Canvas,
        text: CharSequence,
        start: Int,
        end: Int,
        x: Float,
        top: Int,
        y: Int,
        bottom: Int,
        paint: Paint,
    ) {
        val width = paint.measureText("•")
        val radius = (paint.textSize * 0.125f).coerceAtLeast(1.5f)
        val centerY = y - paint.textSize * 0.30f
        val dotPaint = Paint(paint).apply {
            isAntiAlias = true
            style = Paint.Style.FILL
            this.color = this@BulletMarkerSpan.color
        }
        canvas.drawCircle(x + width * 0.5f, centerY, radius, dotPaint)
    }
}

internal class CodeBlockBackgroundSpan(
    private val insetPx: Int,
    private val backgroundColor: Int,
    private val cornerRadiusPx: Float,
    private val roundTop: Boolean,
    private val roundBottom: Boolean,
) : LineBackgroundSpan, LeadingMarginSpan, UpdateLayout, EditorSpan {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val rect = RectF()

    override fun getLeadingMargin(first: Boolean): Int = insetPx

    override fun drawLeadingMargin(
        canvas: Canvas,
        p: Paint,
        x: Int,
        dir: Int,
        top: Int,
        baseline: Int,
        bottom: Int,
        text: CharSequence,
        start: Int,
        end: Int,
        first: Boolean,
        layout: Layout,
    ) = Unit

    override fun drawBackground(
        canvas: Canvas,
        p: Paint,
        left: Int,
        right: Int,
        top: Int,
        baseline: Int,
        bottom: Int,
        text: CharSequence,
        start: Int,
        end: Int,
        lineNumber: Int,
    ) {
        if (bottom <= top) return
        paint.color = backgroundColor
        val topPx = top.toFloat()
        val bottomPx = bottom.toFloat()
        val leftPx = left.toFloat()
        val rightPx = right.toFloat()
        val isFirstLineOfParagraph = start == 0 || text.getOrNull(start - 1) == '\n'
        val isLastLineOfParagraph = end >= text.length || text.getOrNull(end - 1) == '\n'
        val drawTopRound = roundTop && isFirstLineOfParagraph && cornerRadiusPx > 0f
        val drawBottomRound = roundBottom && isLastLineOfParagraph && cornerRadiusPx > 0f
        if (!drawTopRound && !drawBottomRound) {
            canvas.drawRect(leftPx, topPx, rightPx, bottomPx, paint)
            return
        }
        val radius = minOf(cornerRadiusPx, (bottomPx - topPx) * 0.5f)
        rect.set(leftPx, topPx, rightPx, bottomPx)
        canvas.drawRoundRect(rect, radius, radius, paint)
        // 用矩形补平不需要圆角的那一侧，使多行代码块拼合成无接缝整块底板。
        if (!drawTopRound) {
            canvas.drawRect(leftPx, topPx, rightPx, topPx + radius, paint)
        }
        if (!drawBottomRound) {
            canvas.drawRect(leftPx, bottomPx - radius, rightPx, bottomPx, paint)
        }
    }
}

internal class FrontmatterSummarySpan(
    private val label: String,
    private val textColor: Int,
    private val backgroundColor: Int,
    private val horizontalPadPx: Float,
    private val cornerRadiusPx: Float,
) : ReplacementSpan(), EditorSpan {
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val rect = RectF()

    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
        val originalSize = paint.textSize
        paint.textSize = originalSize * SUMMARY_SCALE
        val width = ceil(paint.measureText(label) + horizontalPadPx * 2f).toInt().coerceAtLeast(1)
        paint.textSize = originalSize
        return width
    }

    override fun draw(
        canvas: Canvas,
        text: CharSequence,
        start: Int,
        end: Int,
        x: Float,
        top: Int,
        y: Int,
        bottom: Int,
        paint: Paint,
    ) {
        val textPaint = Paint(paint).apply {
            isAntiAlias = true
            textSize = paint.textSize * SUMMARY_SCALE
            color = this@FrontmatterSummarySpan.textColor
        }
        val labelWidth = textPaint.measureText(label)
        val metrics = textPaint.fontMetrics
        val pillTop = y + metrics.ascent - verticalPadPx(textPaint.textSize)
        val pillBottom = y + metrics.descent + verticalPadPx(textPaint.textSize)
        bgPaint.color = backgroundColor
        rect.set(x, pillTop, x + labelWidth + horizontalPadPx * 2f, pillBottom)
        canvas.drawRoundRect(rect, cornerRadiusPx, cornerRadiusPx, bgPaint)
        canvas.drawText(label, x + horizontalPadPx, y.toFloat(), textPaint)
    }

    private fun verticalPadPx(textSize: Float): Float = (textSize * 0.16f).coerceAtLeast(2f)

    companion object {
        private const val SUMMARY_SCALE = 0.84f
    }
}

internal class QuoteMargin(
    private val inset: Int,
    val tint: Int,
    val background: Int,
    private val ruleWidthPx: Float = 0f,
    private val borderColor: Int? = null,
    private val drawTopBorder: Boolean = true,
    private val drawBottomBorder: Boolean = true,
) : LeadingMarginSpan, UpdateLayout, EditorSpan {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

    override fun getLeadingMargin(first: Boolean): Int = inset

    override fun drawLeadingMargin(
        canvas: Canvas, p: Paint, x: Int, dir: Int, top: Int, baseline: Int, bottom: Int,
        text: CharSequence, start: Int, end: Int, first: Boolean, layout: Layout,
    ) {
        if (bottom <= top) return
        val edge = x.toFloat()
        val opposite = if (dir > 0) layout.width.toFloat() else 0f
        val left = minOf(edge, opposite)
        val right = maxOf(edge, opposite)
        paint.style = Paint.Style.FILL
        paint.color = background
        canvas.drawRect(left, top.toFloat(), right, bottom.toFloat(), paint)
        if (borderColor != null) {
            paint.color = borderColor
            val stroke = 2f
            canvas.drawRect(left, top.toFloat(), left + stroke, bottom.toFloat(), paint)
            canvas.drawRect(right - stroke, top.toFloat(), right, bottom.toFloat(), paint)
            val isFirstLine = start == 0 || text.getOrNull(start - 1) == '\n'
            val isLastLine = end >= text.length || text.getOrNull(end - 1) == '\n'
            if (drawTopBorder && isFirstLine) canvas.drawRect(left, top.toFloat(), right, top.toFloat() + stroke, paint)
            if (drawBottomBorder && isLastLine) canvas.drawRect(left, bottom.toFloat() - stroke, right, bottom.toFloat(), paint)
        } else {
            paint.color = tint
            val thickness = if (ruleWidthPx > 0f) ruleWidthPx else maxOf(1f, inset / 6.5f)
            val line = edge + dir * thickness
            canvas.drawRect(minOf(edge, line), top.toFloat(), maxOf(edge, line), bottom.toFloat(), paint)
        }
    }
}

internal class TaskCheckboxSpan(val checked: Boolean, private val color: Int) : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) =
        ceil(paint.textSize * ReaderTypographyMetrics.TASK_CHECKBOX_WIDTH_SCALE).toInt().coerceAtLeast(1)

    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
        val boxSize = paint.textSize * 0.88f
        val fm = paint.fontMetrics
        val centerY = y + (fm.ascent + fm.descent) * 0.5f
        val left = x + maxOf(1f, paint.textSize * 0.08f)
        val boxTop = centerY - boxSize * 0.5f
        val box = RectF(left, boxTop, left + boxSize, boxTop + boxSize)
        val radius = boxSize * 0.28f
        val pen = Paint(paint).apply {
            isAntiAlias = true
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }
        if (checked) {
            pen.color = color
            pen.style = Paint.Style.FILL
            canvas.drawRoundRect(box, radius, radius, pen)
            val luminance = 0.2126f * ((color shr 16) and 0xFF) / 255f +
                0.7152f * ((color shr 8) and 0xFF) / 255f +
                0.0722f * (color and 0xFF) / 255f
            pen.color = if (luminance > 0.5f) HortusPaletteTokens.darkCheckboxCheck.toArgb() else HortusPaletteTokens.lightCheckboxCheck.toArgb()
            pen.style = Paint.Style.STROKE
            pen.strokeWidth = maxOf(1.5f, boxSize * 0.13f)
            val path = android.graphics.Path().apply {
                moveTo(box.left + boxSize * 0.24f, box.top + boxSize * 0.52f)
                lineTo(box.left + boxSize * 0.43f, box.top + boxSize * 0.70f)
                lineTo(box.left + boxSize * 0.77f, box.top + boxSize * 0.31f)
            }
            canvas.drawPath(path, pen)
        } else {
            pen.color = color
            pen.alpha = 140
            pen.style = Paint.Style.STROKE
            pen.strokeWidth = maxOf(1.2f, boxSize * 0.09f)
            canvas.drawRoundRect(box, radius, radius, pen)
        }
    }
}

internal class RuleSpan(private val width: Int, private val color: Int) : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) = width
    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
        val middle = (top + bottom) / 2f
        canvas.drawLine(x, middle, x + width, middle, Paint().apply { this.color = this@RuleSpan.color })
    }
}

internal fun computeLineSpacingExtraPx(
    naturalHeight: Int,
    multiplier: Float,
    maxReferenceHeight: Int = naturalHeight,
): Int = ReaderTypographyMetrics.computeLineSpacingExtraPx(naturalHeight, multiplier, maxReferenceHeight)

internal fun mediaDrawScale(
    preview: EditorPreview,
    intrinsicWidth: Float,
    availableWidth: Int,
    unitScale: Float,
): Float = when (preview) {
    is EditorPreview.Diagram ->
        previewDrawZoom(preview.scene.width, availableWidth, unitScale).coerceAtLeast(0.01f)
    else ->
        (availableWidth / intrinsicWidth.coerceAtLeast(1f)).coerceAtMost(1f).coerceAtLeast(0.01f)
}

internal class TextLineSpacingSpan(
    private val multiplier: Float,
    private val maxReferenceHeightPx: Int,
    private val topExtraPx: Int = 0,
    private val bottomExtraPx: Int = 0,
) : LineHeightSpan.WithDensity, UpdateLayout, EditorSpan {
    private var hasBaseMetrics = false
    private var baseTop = 0
    private var baseAscent = 0
    private var baseDescent = 0
    private var baseBottom = 0
    private val scratchPaint = TextPaint()
    private val replacementMetrics = Paint.FontMetricsInt()

    override fun chooseHeight(
        text: CharSequence,
        start: Int,
        end: Int,
        spanstartv: Int,
        v: Int,
        fm: Paint.FontMetricsInt,
    ) {
        chooseHeight(text, start, end, spanstartv, v, fm, null)
    }

    override fun chooseHeight(
        text: CharSequence,
        start: Int,
        end: Int,
        spanstartv: Int,
        v: Int,
        fm: Paint.FontMetricsInt,
        paint: TextPaint?,
    ) {
        val isFirstVisualLine = start == 0 || text.getOrNull(start - 1) == '\n'
        val isLastVisualLine = end >= text.length || text.getOrNull(end - 1) == '\n'
        val spanned = text as? android.text.Spanned
        val lineReplacements = if (spanned != null && end > start) {
            spanned.getSpans(start, end, ReplacementSpan::class.java)
                .filter { it !is ZeroWidthHiddenSpan }
        } else {
            emptyList()
        }
        // StaticLayout 仅在段落首视觉行重置 fm，后续软折行复用上一行已修改过的 fm；
        // 因此首行快照未膨胀基准，后续每行均基于基准直接赋值，避免行距逐行累加膨胀。
        if (isFirstVisualLine || !hasBaseMetrics) {
            if (isFirstVisualLine && lineReplacements.isEmpty()) {
                baseTop = fm.top
                baseAscent = fm.ascent
                baseDescent = fm.descent
                baseBottom = fm.bottom
            } else if (paint != null) {
                scratchPaint.set(paint)
                if (spanned != null) {
                    val metricSpans = spanned.getSpans(start, end, MetricAffectingSpan::class.java)
                    for (ms in metricSpans) {
                        if (ms is ReplacementSpan) continue
                        if (spanned.getSpanStart(ms) <= start && spanned.getSpanEnd(ms) >= end) {
                            ms.updateMeasureState(scratchPaint)
                        }
                    }
                }
                val fresh = scratchPaint.fontMetricsInt
                baseTop = fresh.top
                baseAscent = fresh.ascent
                baseDescent = fresh.descent
                baseBottom = fresh.bottom
            } else {
                baseTop = fm.top
                baseAscent = fm.ascent
                baseDescent = fm.descent
                baseBottom = fm.bottom
            }
            hasBaseMetrics = true
        }
        var lineTop = baseTop
        var lineAscent = baseAscent
        var lineDescent = baseDescent
        var lineBottom = baseBottom
        if (spanned != null && paint != null && lineReplacements.isNotEmpty()) {
            scratchPaint.set(paint)
            for (span in lineReplacements) {
                val sStart = spanned.getSpanStart(span)
                val sEnd = spanned.getSpanEnd(span)
                if (sStart >= sEnd || sStart < 0 || sEnd > text.length) continue
                replacementMetrics.top = baseTop
                replacementMetrics.ascent = baseAscent
                replacementMetrics.descent = baseDescent
                replacementMetrics.bottom = baseBottom
                replacementMetrics.leading = 0
                span.getSize(scratchPaint, text, sStart, sEnd, replacementMetrics)
                lineAscent = minOf(lineAscent, replacementMetrics.ascent)
                lineDescent = maxOf(lineDescent, replacementMetrics.descent)
                lineTop = minOf(lineTop, replacementMetrics.top)
                lineBottom = maxOf(lineBottom, replacementMetrics.bottom)
            }
        }
        val extra = computeLineSpacingExtraPx(lineDescent - lineAscent, multiplier, maxReferenceHeightPx)
        val topFromLine = extra / 2
        val bottomFromLine = extra - topFromLine
        val totalTop = topFromLine + if (isFirstVisualLine) topExtraPx.coerceAtLeast(0) else 0
        val totalBottom = bottomFromLine + if (isLastVisualLine) bottomExtraPx.coerceAtLeast(0) else 0
        fm.ascent = lineAscent - totalTop
        fm.descent = lineDescent + totalBottom
        fm.top = minOf(lineTop, fm.ascent)
        fm.bottom = maxOf(lineBottom, fm.descent)
    }
}

internal class CalloutLabelSpan(
    private val label: String,
    private val color: Int,
) : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
        val prev = paint.typeface
        paint.typeface = Typeface.create(prev, Typeface.BOLD)
        val width = ceil(paint.measureText(label)).toInt().coerceAtLeast(1)
        paint.typeface = prev
        return width
    }

    override fun draw(
        canvas: Canvas,
        text: CharSequence,
        start: Int,
        end: Int,
        x: Float,
        top: Int,
        y: Int,
        bottom: Int,
        paint: Paint,
    ) {
        val drawPaint = Paint(paint).apply {
            isAntiAlias = true
            color = this@CalloutLabelSpan.color
            typeface = Typeface.create(paint.typeface, Typeface.BOLD)
        }
        canvas.drawText(label, x, y.toFloat(), drawPaint)
    }
}

internal class CompactBlankLineSpan(
    private val lineSpacing: Float,
    private val maxReferenceHeightPx: Int,
    private val targetParagraphGapPx: Int,
    private val minHeightPx: Int,
) : LineHeightSpan, UpdateLayout, EditorSpan {
    override fun chooseHeight(text: CharSequence, start: Int, end: Int, spanstartv: Int, v: Int, fm: Paint.FontMetricsInt) {
        val natural = (fm.descent - fm.ascent).coerceAtLeast(1)
        val target = ReaderTypographyMetrics.computeBlankLineHeightPx(
            naturalLineHeightPx = natural,
            lineSpacing = lineSpacing,
            targetParagraphGapPx = targetParagraphGapPx,
            maxReferenceHeightPx = maxReferenceHeightPx,
            minBlankLineHeightPx = minHeightPx,
        )
        val newDescent = (target.toLong() * fm.descent / natural).toInt().coerceIn(0, target)
        val newAscent = -(target - newDescent)
        fm.ascent = newAscent
        fm.descent = newDescent
        fm.top = newAscent
        fm.bottom = newDescent
        fm.leading = 0
    }
}

internal class CollapsedPreviewLine : LineHeightSpan, UpdateLayout, EditorSpan {
    override fun chooseHeight(text: CharSequence, start: Int, end: Int, spanstartv: Int, v: Int, fm: Paint.FontMetricsInt) {
        fm.ascent = 0
        fm.descent = 0
        fm.top = 0
        fm.bottom = 0
        fm.leading = 0
    }
}

internal class MediaSpan(
    val preview: EditorPreview,
    private val availableWidth: Int,
    private val foreground: Int,
    private val unitScale: Float = 1f,
    private val blockPaddingPx: Int = 0,
    private val palette: ReaderPalette? = null,
    private val density: Float = 1f,
    private val tableSummaryLabel: ((Int, Int) -> String)? = null,
) : ReplacementSpan(), EditorSpan {
    private val tableLayout: TableLayout? = (preview as? EditorPreview.Table)?.tableLayout
    private val summaryText: String? = if (preview is EditorPreview.Table && preview.isSummary) {
        val rows = preview.media.rows.toInt()
        val cols = preview.media.columns.size
        tableSummaryLabel?.invoke(rows, cols) ?: "$rows × $cols"
    } else {
        null
    }
    private val summaryHeightPx: Float = if (summaryText != null) {
        (40f * density).coerceAtLeast(32f)
    } else {
        0f
    }
    private val width: Float = when (preview) {
        is EditorPreview.Math -> preview.prepared?.width ?: 1f
        is EditorPreview.Diagram -> preview.scene.width.toFloat()
        is EditorPreview.Image -> preview.bitmap.width.toFloat()
        is EditorPreview.Table -> if (preview.isSummary) availableWidth.toFloat() else tableLayout?.totalWidth ?: 1f
    }.coerceAtLeast(1f)
    private val height: Float = when (preview) {
        is EditorPreview.Math -> preview.prepared?.height ?: 1f
        is EditorPreview.Diagram -> preview.scene.height.toFloat()
        is EditorPreview.Image -> preview.bitmap.height.toFloat()
        is EditorPreview.Table -> if (preview.isSummary) summaryHeightPx else tableLayout?.totalHeight ?: 1f
    }.coerceAtLeast(1f)
    val drawScale: Float = if (preview is EditorPreview.Table && preview.isSummary) {
        1f
    } else {
        mediaDrawScale(preview, width, availableWidth, unitScale)
    }
    private val descent = (preview as? EditorPreview.Math)?.prepared?.descent?.times(drawScale) ?: 0f

    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
        if (fm != null) {
            val padding = if (preview.block) blockPaddingPx.coerceAtLeast(0) else 0
            val ascent = -(ceil(height * drawScale - descent).toInt() + padding)
            val desc = ceil(descent).toInt() + padding
            if (preview.block) {
                fm.ascent = ascent
                fm.descent = desc
                fm.top = ascent
                fm.bottom = desc
            } else {
                fm.ascent = minOf(fm.ascent, ascent)
                fm.descent = maxOf(fm.descent, desc)
                fm.top = minOf(fm.top, fm.ascent)
                fm.bottom = maxOf(fm.bottom, fm.descent)
            }
        }
        return if (preview.block) availableWidth else ceil(width * drawScale).toInt().coerceAtMost(availableWidth)
    }

    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
        val centered = if (preview.block && preview !is EditorPreview.Table) {
            (availableWidth - width * drawScale) / 2f
        } else {
            0f
        }
        val topY = y + descent - height * drawScale
        when (preview) {
            is EditorPreview.Diagram -> SceneRenderer.draw(
                canvas,
                preview.scene,
                foreground,
                zoom = drawScale,
                translateX = x + centered,
                translateY = topY,
            )
            is EditorPreview.Math -> {
                canvas.save()
                canvas.translate(x + centered, topY)
                canvas.scale(drawScale, drawScale)
                preview.prepared?.draw(canvas, 0f, 0f, foreground)
                canvas.restore()
            }
            is EditorPreview.Image -> {
                canvas.save()
                canvas.translate(x + centered, topY)
                canvas.scale(drawScale, drawScale)
                val bounds = RectF(0f, 0f, width, height)
                canvas.drawBitmap(preview.bitmap, null, bounds, Paint(Paint.FILTER_BITMAP_FLAG))
                canvas.restore()
            }
            is EditorPreview.Table -> {
                val colors = palette ?: return
                if (preview.isSummary) {
                    val label = summaryText ?: return
                    val rect = RectF(x, topY, x + availableWidth, topY + summaryHeightPx)
                    val corner = 10f * density
                    val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                        color = colors.codeBackgroundArgb
                        style = Paint.Style.FILL
                    }
                    val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                        color = colors.ruleArgb
                        style = Paint.Style.STROKE
                        strokeWidth = maxOf(1f, density)
                    }
                    val labelPaint = Paint(paint).apply {
                        isAntiAlias = true
                        color = colors.mutedArgb
                        textSize = paint.textSize * 0.88f
                    }
                    canvas.drawRoundRect(rect, corner, corner, fillPaint)
                    canvas.drawRoundRect(rect, corner, corner, borderPaint)
                    val fm = labelPaint.fontMetrics
                    val baseline = rect.centerY() - (fm.ascent + fm.descent) * 0.5f
                    canvas.drawText(label, rect.left + 14f * density, baseline, labelPaint)
                    return
                }
                val layout = tableLayout ?: return
                val drawWidth = if (drawScale < 1f) width else maxOf(width, availableWidth.toFloat())
                canvas.save()
                canvas.translate(x, topY)
                canvas.scale(drawScale, drawScale)
                drawTable(canvas, preview.media, layout, colors, density, drawWidth)
                canvas.restore()
            }
        }
    }
}
