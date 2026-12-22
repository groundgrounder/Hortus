// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.TextPaint
import android.text.style.LeadingMarginSpan
import android.text.style.LineHeightSpan
import android.text.style.MetricAffectingSpan
import android.text.style.ReplacementSpan
import android.text.style.UpdateLayout
import androidx.compose.ui.graphics.toArgb
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.render.SceneRenderer
import io.github.groundgrounder.hortus.reader.render.previewDrawZoom
import kotlin.math.ceil
import kotlin.math.roundToInt

internal interface EditorSpan
internal interface SearchHighlight

internal class ZeroWidthHiddenSpan : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) = 0
    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) = Unit
}

internal class EditorTextSpan(
    private val mask: Int,
    private val palette: ReaderPalette,
    private val sourceMode: Boolean,
) : MetricAffectingSpan(), EditorSpan {
    override fun updateMeasureState(paint: TextPaint) {
        val heading = SourceMask.heading(mask)
        if (!sourceMode && heading > 0) paint.textSize *= headingScale[heading - 1]
        val mono = mask and (SourceMask.INLINE_CODE or SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE) != 0
        val bold = mask and SourceMask.STRONG != 0 || !sourceMode && heading > 0
        val italic = mask and SourceMask.EMPHASIS != 0
        if (mono || bold || italic) {
            val mode = (if (bold) Typeface.BOLD else Typeface.NORMAL) or
                (if (italic) Typeface.ITALIC else Typeface.NORMAL)
            paint.typeface = Typeface.create(if (mono) Typeface.MONOSPACE else paint.typeface, mode)
        }
    }

    override fun updateDrawState(paint: TextPaint) {
        updateMeasureState(paint)
        when {
            mask and (SourceMask.MARKER or SourceMask.COMMENT or SourceMask.FRONTMATTER) != 0 ->
                paint.color = palette.mutedArgb
            mask and (SourceMask.LINK or SourceMask.TAG or SourceMask.CALLOUT) != 0 ->
                paint.color = palette.accentArgb
        }
        paint.isUnderlineText = mask and SourceMask.LINK != 0 && mask and SourceMask.MARKER == 0
        paint.isStrikeThruText = mask and SourceMask.STRIKE != 0
        when {
            mask and SourceMask.INLINE_CODE != 0 -> paint.bgColor = palette.codeBackgroundArgb
            mask and SourceMask.HIGHLIGHT != 0 -> paint.bgColor = palette.highlight.toArgb()
            mask and SourceMask.TAG != 0 -> paint.bgColor = palette.tagBackground.toArgb()
        }
    }

    companion object {
        private val headingScale = floatArrayOf(1.65f, 1.38f, 1.22f, 1.12f, 1.06f, 1f)
    }
}

internal class EditorColorSpan(private val color: Int, private val bold: Boolean = false) : MetricAffectingSpan(), EditorSpan {
    override fun updateDrawState(paint: TextPaint) {
        updateMeasureState(paint)
        paint.color = color
    }

    override fun updateMeasureState(paint: TextPaint) {
        if (bold) paint.typeface = Typeface.create(paint.typeface, Typeface.BOLD)
    }
}

internal class EditorSearchSpan(private val color: Int) : android.text.style.CharacterStyle(), SearchHighlight {
    override fun updateDrawState(paint: TextPaint) { paint.bgColor = color }
}

internal class QuoteMargin(private val inset: Int, private val tint: Int, private val background: Int) :
    LeadingMarginSpan, UpdateLayout, EditorSpan {
    private val paint = Paint()

    override fun getLeadingMargin(first: Boolean): Int = inset

    override fun drawLeadingMargin(
        canvas: Canvas, p: Paint, x: Int, dir: Int, top: Int, baseline: Int, bottom: Int,
        text: CharSequence, start: Int, end: Int, first: Boolean, layout: Layout,
    ) {
        val edge = x.toFloat()
        val opposite = if (dir > 0) layout.width.toFloat() else 0f
        paint.color = background
        canvas.drawRect(minOf(edge, opposite), top.toFloat(), maxOf(edge, opposite), bottom.toFloat(), paint)
        paint.color = tint
        val line = edge + dir * maxOf(1f, inset / 7f)
        canvas.drawRect(minOf(edge, line), top.toFloat(), maxOf(edge, line), bottom.toFloat(), paint)
    }
}

internal class TaskCheckboxSpan(val checked: Boolean, private val color: Int) : ReplacementSpan(), EditorSpan {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) =
        ceil(paint.textSize * 1.38f).toInt()

    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
        val pen = Paint(paint).apply {
            this.color = this@TaskCheckboxSpan.color
            strokeWidth = maxOf(1f, textSize / 12f)
            isAntiAlias = true
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
        }
        val size = paint.textSize * 0.72f
        val box = RectF(x + pen.strokeWidth, y - size, x + size + pen.strokeWidth, y.toFloat())
        canvas.drawRoundRect(box, size / 6, size / 6, pen)
        if (checked) {
            canvas.drawLine(box.left + size * 0.20f, box.top + size * 0.51f, box.left + size * 0.43f, box.top + size * 0.72f, pen)
            canvas.drawLine(box.left + size * 0.43f, box.top + size * 0.72f, box.left + size * 0.81f, box.top + size * 0.28f, pen)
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
): Int {
    if (naturalHeight <= 0 || !multiplier.isFinite() || multiplier <= 1.0f) return 0
    val reference = minOf(naturalHeight, maxReferenceHeight.coerceAtLeast(1))
    return (reference * (multiplier - 1.0f)).roundToInt().coerceAtLeast(0)
}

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
) : LineHeightSpan, UpdateLayout, EditorSpan {
    override fun chooseHeight(
        text: CharSequence,
        start: Int,
        end: Int,
        spanstartv: Int,
        v: Int,
        fm: Paint.FontMetricsInt,
    ) {
        val extra = computeLineSpacingExtraPx(fm.descent - fm.ascent, multiplier, maxReferenceHeightPx)
        if (extra <= 0) return
        val topExtra = extra / 2
        val bottomExtra = extra - topExtra
        fm.ascent -= topExtra
        fm.descent += bottomExtra
        fm.top = minOf(fm.top, fm.ascent)
        fm.bottom = maxOf(fm.bottom, fm.descent)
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
) : ReplacementSpan(), EditorSpan {
    private val width: Float = when (preview) {
        is EditorPreview.Math -> preview.prepared?.width ?: 1f
        is EditorPreview.Diagram -> preview.scene.width.toFloat()
        is EditorPreview.Image -> preview.bitmap.width.toFloat()
    }.coerceAtLeast(1f)
    private val height: Float = when (preview) {
        is EditorPreview.Math -> preview.prepared?.height ?: 1f
        is EditorPreview.Diagram -> preview.scene.height.toFloat()
        is EditorPreview.Image -> preview.bitmap.height.toFloat()
    }.coerceAtLeast(1f)
    val drawScale: Float = mediaDrawScale(preview, width, availableWidth, unitScale)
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
        val centered = if (preview.block) (availableWidth - width * drawScale) / 2f else 0f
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
        }
    }
}
