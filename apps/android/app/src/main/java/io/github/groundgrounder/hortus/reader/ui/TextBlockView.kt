// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.Selection
import android.text.Spannable
import android.text.SpannableString
import android.text.Spanned
import android.text.TextPaint
import android.text.style.BackgroundColorSpan
import android.text.style.ForegroundColorSpan
import android.text.style.StyleSpan
import android.util.TypedValue
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.widget.TextView
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.DebugProbes.debugTextHits
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.model.LoadedImage
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.core.model.TextLink
import io.github.groundgrounder.hortus.core.model.TextTag
import io.github.groundgrounder.hortus.reader.editor.EditorHeavyDocPolicy
import io.github.groundgrounder.hortus.reader.editor.PlainRun
import io.github.groundgrounder.hortus.reader.editor.PlainTextStyles
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.syntaxTokenColor
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.RoundedInlineBackgroundSpan
import io.github.groundgrounder.hortus.reader.model.calloutAccent
import io.github.groundgrounder.hortus.reader.model.calloutBackground
import io.github.groundgrounder.hortus.reader.model.calloutBorder
import io.github.groundgrounder.hortus.reader.model.drawInlineBackgrounds
import io.github.groundgrounder.hortus.reader.model.toArgbCompat
import io.github.groundgrounder.hortus.reader.render.MathRenderResult
import io.github.groundgrounder.hortus.reader.render.PreparedMath
import kotlinx.coroutines.delay
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * 将阅读态 TextItem 内的显示字符偏移反向映射为源文本 UTF-16 偏移。
 */
internal fun displayOffsetToSourceOffset(item: TextItem, displayOffset: Int, sourceLength: Int): Int {
    val maxSource = sourceLength.coerceAtLeast(0)
    val clamped = displayOffset.coerceIn(0, item.text.length)
    val absDisplay = item.displayStart + clamped
    val exactRun = item.runs.firstOrNull { absDisplay >= it.displayStart && absDisplay < it.displayEnd }
        ?: item.runs.firstOrNull { absDisplay == it.displayEnd }
    if (exactRun != null) {
        val localDisplay = (absDisplay - exactRun.displayStart).coerceIn(0, exactRun.displayLength)
        val mapped = if (exactRun.displayLength <= 0) 0
        else ((localDisplay.toDouble() / exactRun.displayLength) * exactRun.sourceLength).roundToInt()
        return (item.sourceStart + exactRun.sourceStart + mapped).coerceIn(0, maxSource)
    }
    if (item.runs.isNotEmpty()) {
        val previous = item.runs.lastOrNull { it.displayEnd <= absDisplay }
        if (previous != null) {
            return (item.sourceStart + previous.sourceEnd).coerceIn(0, maxSource)
        }
        return (item.sourceStart + item.runs.first().sourceStart).coerceIn(0, maxSource)
    }
    return (item.sourceStart + clamped).coerceIn(0, maxSource)
}

internal data class ReaderTypography(val font: ReaderFont, val spacing: Float, val tablet: Boolean = false)
internal val LocalReaderTypography = staticCompositionLocalOf { ReaderTypography(ReaderFont.SANS, 1.72f, false) }
internal val LocalVisibleTextViewRegistry = staticCompositionLocalOf<MutableMap<String, ReaderTextView>?> { null }

/**
 * 原生 TextView 承载阅读文本：系统负责选择手柄、复制工具栏和文本绘制。
 * 支持 AndroidView onReset 视图池复用，仅覆盖触摸以保留双链单击，并且不叠加任何自绘控件。
 */
internal class ReaderTextView(context: Context) : TextView(context) {
    var itemKey: String = ""
    var blockId: Long = 0
    var notePath: String = ""
    var onLink: ((TextLink) -> Unit)? = null
    var onTag: ((String) -> Unit)? = null
    var onDoubleTapOffset: ((Int) -> Unit)? = null
    var onLayoutReady: (() -> Unit)? = null

    private var item: TextItem? = null
    private var palette: ReaderPalette? = null
    internal var mathByOffset: Map<Int, PreparedMath?> = emptyMap()
        private set
    internal var mathLatex: Map<Int, String> = emptyMap()
        private set
    internal var links: List<TextLink> = emptyList()
        private set
    internal var tags: List<TextTag> = emptyList()
        private set
    private var appliedSpannable: SpannableString? = null
    private var hasInlineBackgrounds = false
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val scratchPaint = TextPaint()
    private val scratchPath = Path()
    private val scratchRect = RectF()
    private var metrics: ReaderTypographyMetrics? = null
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
    private var downX = 0f
    private var downY = 0f
    private var moved = false
    private var previousDownInteractive = false
    private var currentDownInteractive = false
    private var doubleTapConsumed = false
    private val doubleTapDetector = GestureDetector(
        context,
        object : GestureDetector.SimpleOnGestureListener() {
            override fun onDoubleTap(event: MotionEvent): Boolean {
                val callback = onDoubleTapOffset ?: return false
                if (previousDownInteractive || currentDownInteractive) return false
                if (linkAt(event.x, event.y) != null || tagAt(event.x, event.y) != null) return false
                val displayOffset = displayOffsetAt(event.x, event.y) ?: return false
                doubleTapConsumed = true
                callback(displayOffset)
                return true
            }
        },
    )

    init {
        includeFontPadding = false
        setTextIsSelectable(true)
        isVerticalScrollBarEnabled = false
        isHorizontalScrollBarEnabled = false
        setLineSpacing(0f, 1.34f)
        breakStrategy = android.graphics.text.LineBreaker.BREAK_STRATEGY_HIGH_QUALITY
        hyphenationFrequency = Layout.HYPHENATION_FREQUENCY_NONE
        gravity = Gravity.START or Gravity.TOP
        paint.isLinearText = true
        paint.isSubpixelText = true
        setBackgroundColor(android.graphics.Color.TRANSPARENT)
    }

    fun resetForReuse() {
        val previousKey = itemKey
        if (DebugProbes.enabled && previousKey.isNotEmpty()) {
            DebugProbes.clearTextHits("text:$previousKey")
        }
        val currentText = text
        if (currentText is Spannable) {
            Selection.removeSelection(currentText)
        }
        clearFocus()
        item = null
        itemKey = ""
        blockId = 0
        notePath = ""
        palette = null
        onLink = null
        onTag = null
        onDoubleTapOffset = null
        links = emptyList()
        tags = emptyList()
        mathByOffset = emptyMap()
        mathLatex = emptyMap()
        appliedSpannable = null
        hasInlineBackgrounds = false
        metrics = null
        moved = false
        previousDownInteractive = false
        currentDownInteractive = false
        doubleTapConsumed = false
        setText("", BufferType.SPANNABLE)
    }

    fun configure(
        item: TextItem,
        notePath: String,
        blockSize: Float,
        contentWidth: Int,
        palette: ReaderPalette,
        density: Float,
        spannable: SpannableString,
        math: Map<Int, PreparedMath?>,
        latex: Map<Int, String>,
        onLink: (TextLink) -> Unit,
        onTag: (String) -> Unit,
        onDoubleTapOffset: ((Int) -> Unit)? = null,
        typography: ReaderTypography = ReaderTypography(ReaderFont.SANS, 1.72f),
        metrics: ReaderTypographyMetrics = ReaderTypographyMetrics.compute(blockSize, density, typography.spacing),
    ) {
        this.item = item
        this.itemKey = item.key
        this.blockId = item.blockId
        this.notePath = notePath
        this.palette = palette
        this.metrics = metrics
        this.mathByOffset = math
        this.mathLatex = latex
        this.links = item.links
        this.tags = item.tags
        if (DebugProbes.enabled && item.links.isEmpty() && item.tags.isEmpty()) {
            DebugProbes.clearTextHits("text:${item.key}")
        }
        this.onLink = onLink
        this.onTag = onTag
        this.onDoubleTapOffset = onDoubleTapOffset
        val (left, right, _) = textBlockWidths(item, contentWidth.coerceAtLeast(1), density)
        val (top, bottom) = textBlockVerticalPadding(item, density)
        setPadding(left.toInt(), top.toInt(), right, bottom.toInt())
        setTextSize(TypedValue.COMPLEX_UNIT_PX, blockSize)
        typeface = when {
            item.code || typography.font == ReaderFont.MONO -> Typeface.MONOSPACE
            typography.font == ReaderFont.SERIF -> Typeface.SERIF
            else -> Typeface.DEFAULT
        }
        setTextColor(
            if (item.quote) palette.mutedArgb else palette.textArgb,
        )
        setLineSpacing(0f, if (item.code) metrics.codeBlockLineSpacing else typography.spacing)
        val desiredBreakStrategy = if (EditorHeavyDocPolicy.isLongLine(item.text.length)) {
            android.graphics.text.LineBreaker.BREAK_STRATEGY_SIMPLE
        } else {
            android.graphics.text.LineBreaker.BREAK_STRATEGY_HIGH_QUALITY
        }
        if (breakStrategy != desiredBreakStrategy) breakStrategy = desiredBreakStrategy
        if (appliedSpannable !== spannable) {
            appliedSpannable = spannable
            hasInlineBackgrounds = spannable
                .getSpans(0, spannable.length, RoundedInlineBackgroundSpan::class.java)
                .isNotEmpty()
            setText(spannable, BufferType.SPANNABLE)
        }
        if (DebugProbes.enabled) {
            post { DebugProbes.refreshTextLayout(this) }
        }
    }

    override fun onDraw(canvas: AndroidCanvas) {
        val item = item
        val palette = palette
        val activeMetrics = metrics
        if (item != null && palette != null) {
            val density = resources.displayMetrics.density
            val fullWidth = width.toFloat()
            if (item.quote && item.callout == null) {
                bgPaint.color = palette.quoteBackground.toArgbCompat()
                canvas.drawRect(0f, 0f, fullWidth, height.toFloat(), bgPaint)
                bgPaint.color = palette.ruleArgb
                val ruleWidth = activeMetrics?.quoteRuleWidthPx ?: (2.5f * density)
                canvas.drawRect(0f, 0f, ruleWidth, height.toFloat(), bgPaint)
            }
            if (item.headingLevel == 1) {
                bgPaint.color = palette.ruleArgb
                val thickness = activeMetrics?.h1RuleThicknessPx ?: max(1f, density * 0.8f)
                val y = height.toFloat() - thickness
                canvas.drawRect(0f, y, fullWidth, height.toFloat(), bgPaint)
            }
            if (item.rule) {
                bgPaint.color = palette.ruleArgb
                canvas.drawRect(
                    0f,
                    height / 2f,
                    fullWidth,
                    height / 2f + max(1f, density),
                    bgPaint,
                )
            }
        }
        val activeLayout = layout
        if (hasInlineBackgrounds && activeLayout != null) {
            drawInlineBackgrounds(
                canvas = canvas,
                layout = activeLayout,
                text = text,
                totalPaddingLeft = totalPaddingLeft,
                totalPaddingTop = totalPaddingTop,
                clipTopY = 0,
                clipBottomY = activeLayout.height,
                scratchPaint = scratchPaint,
                scratchPath = scratchPath,
                scratchRect = scratchRect,
                bgPaint = bgPaint,
            )
        }
        super.onDraw(canvas)
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        if (changed && DebugProbes.enabled) {
            post { onLayoutReady?.invoke() }
        }
    }

    private fun linkAt(x: Float, y: Float): TextLink? {
        val layout = layout ?: return null
        val vertical = (y - totalPaddingTop).toInt()
        if (vertical < 0 || vertical > layout.height) return null
        val line = layout.getLineForVertical(vertical)
        val horizontal = x - totalPaddingLeft
        if (horizontal < layout.getLineLeft(line) - 2f ||
            horizontal > layout.getLineRight(line) + 2f
        ) {
            return null
        }
        val offset = layout.getOffsetForHorizontal(line, horizontal)
        return links.firstOrNull { offset >= it.start && offset < it.end }
    }

    private fun tagAt(x: Float, y: Float): TextTag? {
        val layout = layout ?: return null
        val vertical = (y - totalPaddingTop).toInt()
        if (vertical < 0 || vertical > layout.height) return null
        val line = layout.getLineForVertical(vertical)
        val horizontal = x - totalPaddingLeft
        if (horizontal < layout.getLineLeft(line) - 2f ||
            horizontal > layout.getLineRight(line) + 2f
        ) {
            return null
        }
        val offset = layout.getOffsetForHorizontal(line, horizontal)
        return tags.firstOrNull { offset >= it.start && offset < it.end }
    }

    private fun displayOffsetAt(x: Float, y: Float): Int? {
        val layout = layout ?: return null
        if (layout.lineCount <= 0) return null
        val vertical = (y - totalPaddingTop).toInt().coerceIn(0, (layout.height - 1).coerceAtLeast(0))
        val line = layout.getLineForVertical(vertical)
        val horizontal = (x - totalPaddingLeft).coerceAtLeast(0f)
        return layout.getOffsetForHorizontal(line, horizontal).coerceIn(0, text.length)
    }

    override fun onTextContextMenuItem(id: Int): Boolean {
        if (id == android.R.id.copy && mathLatex.isNotEmpty()) {
            val start = min(selectionStart, selectionEnd).coerceAtLeast(0)
            val end = max(selectionStart, selectionEnd).coerceAtMost(text.length)
            if (end > start && (start until end).any { it in mathLatex }) {
                val source = text
                val resolved = buildString(end - start) {
                    for (offset in start until end) {
                        val latex = mathLatex[offset]
                        if (latex != null && (source[offset] == '\uFFFC' || source[offset] == '\u200B')) {
                            append(latex)
                        } else {
                            append(source[offset])
                        }
                    }
                }
                context.getSystemService(ClipboardManager::class.java)
                    ?.setPrimaryClip(ClipData.newPlainText("Hortus", resolved))
                if (source is Spannable) {
                    Selection.setSelection(source, end)
                }
                clearFocus()
                return true
            }
        }
        return super.onTextContextMenuItem(id)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            previousDownInteractive = currentDownInteractive
            currentDownInteractive = linkAt(event.x, event.y) != null || tagAt(event.x, event.y) != null
            doubleTapConsumed = false
            downX = event.x
            downY = event.y
            moved = false
        } else if (event.actionMasked == MotionEvent.ACTION_MOVE) {
            if (hypot(event.x - downX, event.y - downY) > touchSlop) moved = true
        }
        if (onDoubleTapOffset != null) {
            doubleTapDetector.onTouchEvent(event)
            if (doubleTapConsumed) {
                if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                    val cancel = MotionEvent.obtain(event)
                    cancel.action = MotionEvent.ACTION_CANCEL
                    try {
                        super.onTouchEvent(cancel)
                    } finally {
                        cancel.recycle()
                    }
                    (text as? Spannable)?.let(Selection::removeSelection)
                }
                return true
            }
        }
        val handled = super.onTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_UP && !moved) {
            val start = selectionStart
            val end = selectionEnd
            val hasSelection = start >= 0 && end >= 0 && start != end
            if (!hasSelection) {
                linkAt(event.x, event.y)?.let { link ->
                    onLink?.invoke(link)
                    return true
                }
                tagAt(event.x, event.y)?.let { tag ->
                    onTag?.invoke(tag.tag)
                    return true
                }
            }
        }
        return handled
    }
}

@Composable
internal fun TextBlockView(
    item: TextItem,
    contentWidth: Int,
    bodySizePx: Float,
    palette: ReaderPalette,
    renderBridge: ItemRenderBridge,
    notePath: String,
    onLink: (TextLink) -> Unit,
    onTag: (String) -> Unit,
    modifier: Modifier = Modifier,
    sourceHighlight: IntRange? = null,
    measureSource: Int? = null,
    onSourceLineMeasured: ((Int) -> Unit)? = null,
    onDoubleTapEdit: ((Int, Int) -> Unit)? = null,
    sourceLength: Int = item.sourceStart + item.sourceLength,
    engineText: String = "",
) {
    val typography = LocalReaderTypography.current
    val visibleRegistry = LocalVisibleTextViewRegistry.current
    val context = LocalContext.current
    val composeDensity = LocalDensity.current
    val density = composeDensity.density
    val bodyMetrics = remember(bodySizePx, density, typography.spacing) {
        ReaderTypographyMetrics.compute(bodySizePx, density, typography.spacing)
    }
    if (item.isFrontmatterBlock()) {
        val raw = if (engineText.isNotEmpty() && item.sourceStart in 0..engineText.length) {
            val end = (item.sourceStart + item.sourceLength).coerceIn(item.sourceStart, engineText.length)
            engineText.substring(item.sourceStart, end).ifBlank { item.text }
        } else {
            item.text
        }
        val properties = remember(raw) { parseFrontmatterProperties(raw) }
        if (properties.isNotEmpty()) {
            FrontmatterBar(
                properties = properties,
                tablet = typography.tablet,
                modifier = modifier,
                onDoubleTapEdit = onDoubleTapEdit?.let { cb ->
                    { cb(item.sourceStart.coerceIn(0, sourceLength), 0) }
                },
            )
            return
        }
    }
    if (item.code) {
        val (language, rawCode) = remember(item.key, engineText, item.sourceStart, item.sourceLength, item.text) {
            if (engineText.isNotEmpty() && item.fenced) extractFencedCodeMeta(engineText, item)
            else null to item.text
        }
        ReaderCodeBlockCard(
            language = language,
            code = rawCode.trimEnd('\n'),
            palette = palette,
            metrics = bodyMetrics,
            modifier = modifier,
        )
        return
    }
    val blockScale = headingScale(item.headingLevel)
    val blockSize = bodySizePx * blockScale
    val mathResults = remember(item.key, blockSize) { mutableStateMapOf<String, MathRenderResult>() }
    val images = remember(item.key) { mutableStateMapOf<String, LoadedImage>() }
    val hasInlineMedia = item.inlineMath.isNotEmpty() || item.inlineImages.isNotEmpty()
    if (hasInlineMedia) {
        LaunchedEffect(item.key, item.text, item.inlineMath, item.inlineImages, blockSize, contentWidth, density) {
            val pending = item.inlineMath.filter { mathKey(it) !in mathResults }
            if (pending.isNotEmpty()) {
                val values = renderBridge.prepareMath(pending, blockSize)
                pending.forEachIndexed { index, formula ->
                    values.getOrNull(index)?.let { mathResults[mathKey(formula)] = it }
                }
            }
            val imageTarget = max(1, contentWidth - (24f * density).toInt())
            for (media in item.inlineImages) {
                val key = mediaKey(media)
                if (key in images) continue
                val requestedWidthPx = bodyMetrics.imageRequestedWidthPx(media.imageWidth)
                images[key] = renderBridge.loadImage(
                    media.imagePath,
                    imageTarget,
                    requestedWidthPx,
                )
            }
        }
    }
    val mathByLocal = remember(item.key, item.inlineMath, mathResults.size) {
        if (item.inlineMath.isEmpty()) {
            emptyMap()
        } else {
            HashMap<Int, PreparedMath?>(item.inlineMath.size).apply {
                for (formula in item.inlineMath) {
                    val local = (formula.displayStart.toLong() - item.displayStart).toInt()
                    if (local in 0 until item.text.length) {
                        put(local, mathResults[mathKey(formula)]?.prepared)
                    }
                }
            }
        }
    }
    val mathLatex = remember(item.key, item.inlineMath) {
        if (item.inlineMath.isEmpty()) {
            emptyMap()
        } else {
            HashMap<Int, String>(item.inlineMath.size).apply {
                for (formula in item.inlineMath) {
                    val local = (formula.displayStart.toLong() - item.displayStart).toInt()
                    if (local in 0 until item.text.length) {
                        put(local, formula.displaySource.ifBlank { "\$${formula.latex}\$" })
                    }
                }
            }
        }
    }
    // 纯文本块不将 contentWidth 纳入 spannable 键，避免宽度微调引发无效重建。
    val spannableWidthKey = if (item.inlineImages.isNotEmpty()) contentWidth else 0
    val spannable = remember(
        item.key,
        item.text,
        spannableWidthKey,
        blockSize,
        palette,
        mathResults.size,
        images.size,
        density,
    ) {
        val preparedMath = if (item.inlineMath.isEmpty()) {
            emptyMap()
        } else {
            mathResults.mapValues { it.value.prepared }
        }
        buildTextSpannable(
            item = item,
            blockSize = blockSize,
            palette = palette,
            math = preparedMath,
            images = images,
            context = context,
            metrics = bodyMetrics,
        )
    }
    var textView by remember(item.key) { mutableStateOf<ReaderTextView?>(null) }
    val failures = if (item.inlineMath.isEmpty()) {
        emptyList()
    } else {
        item.inlineMath.mapNotNull { formula ->
            val result = mathResults[mathKey(formula)]
            if (result != null && result.prepared == null && result.reason != null) formula to result.reason else null
        }
    }
    val displayHighlight = remember(item, sourceHighlight) {
        sourceHighlight?.let { range ->
            item.runs.mapNotNull { run ->
                val sourceStart = item.sourceStart + run.sourceStart
                val start = maxOf(sourceStart, range.first)
                val end = minOf(item.sourceStart + run.sourceEnd, range.last + 1)
                if (start >= end) return@mapNotNull null
                val scale = run.displayLength.toDouble() / run.sourceLength.coerceAtLeast(1)
                val first = (run.displayStart - item.displayStart + ((start - sourceStart) * scale).toInt())
                    .coerceIn(0, item.text.length)
                val last = (run.displayStart - item.displayStart + ((end - sourceStart) * scale).toInt())
                    .coerceIn(first, item.text.length)
                (first until last).takeUnless { it.isEmpty() }
            }
        }.orEmpty()
    }
    val visibleText = remember(spannable, displayHighlight, palette) {
        if (displayHighlight.isEmpty()) spannable else SpannableString(spannable).apply {
            displayHighlight.forEach { range ->
                setSpan(
                    BackgroundColorSpan(palette.tagBackground.toArgbCompat()),
                    range.first, range.last + 1, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE,
                )
            }
        }
    }
    val callout = item.callout
    if (callout != null) {
        val cardShape = RoundedCornerShape(12.dp)
        val accentColor = calloutAccent(callout.kind, palette)
        val bgColor = calloutBackground(callout.kind, palette)
        val borderColor = calloutBorder(callout.kind, palette)
        val iconGlyph = when (callout.kind) {
            "warning", "caution", "attention", "danger", "error", "bug", "failure" -> WorkspaceGlyph.WARNING
            "tip", "hint", "success", "check", "done" -> WorkspaceGlyph.LIGHTBULB
            else -> WorkspaceGlyph.INFO
        }
        Column(
            modifier
                .fillMaxWidth()
                .padding(vertical = 6.dp)
                .clip(cardShape)
                .background(bgColor, cardShape)
                .border(1.dp, borderColor, cardShape)
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.Top,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                WorkspaceIcon(
                    iconGlyph,
                    Modifier.padding(top = 6.dp).size(16.dp),
                    accentColor,
                )
                AndroidView(
                    factory = { ctx ->
                        ReaderTextView(ctx).apply {
                            layoutParams = ViewGroup.LayoutParams(
                                ViewGroup.LayoutParams.MATCH_PARENT,
                                ViewGroup.LayoutParams.WRAP_CONTENT,
                            )
                            if (DebugProbes.enabled) {
                                onLayoutReady = { DebugProbes.refreshTextLayout(this) }
                            }
                            textView = this
                        }
                    },
                    update = { view ->
                        textView = view
                        visibleRegistry?.put(item.key, view)
                        view.configure(
                            item = item,
                            notePath = notePath,
                            blockSize = blockSize,
                            contentWidth = contentWidth,
                            palette = palette,
                            density = density,
                            spannable = visibleText,
                            math = mathByLocal,
                            latex = mathLatex,
                            onLink = onLink,
                            onTag = onTag,
                            onDoubleTapOffset = onDoubleTapEdit?.let { callback ->
                                { displayOffset ->
                                    callback(displayOffsetToSourceOffset(item, displayOffset, sourceLength), 0)
                                }
                            },
                            typography = typography,
                            metrics = bodyMetrics,
                        )
                        if (DebugProbes.enabled) DebugProbes.refreshTextLayout(view)
                    },
                    onReset = { view ->
                        if (visibleRegistry?.get(item.key) === view) visibleRegistry.remove(item.key)
                        textView = null
                        view.resetForReuse()
                    },
                    modifier = Modifier
                        .weight(1f)
                        .debugTextHits(item.links.isNotEmpty() || item.tags.isNotEmpty()) {
                            textView?.let(DebugProbes::refreshTextHits)
                        },
                )
            }
            for ((formula, reason) in failures) {
                Text(
                    "${formula.displaySource}: ${localizedRenderError(context, reason)}",
                    style = MaterialTheme.typography.labelSmall,
                    color = palette.error,
                    modifier = Modifier.padding(start = 24.dp),
                )
            }
        }
    } else Column(modifier.fillMaxWidth()) {
        AndroidView(
            factory = { context ->
                ReaderTextView(context).apply {
                    layoutParams = ViewGroup.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                    )
                    if (DebugProbes.enabled) {
                        onLayoutReady = { DebugProbes.refreshTextLayout(this) }
                    }
                    textView = this
                }
            },
            update = { view ->
                textView = view
                visibleRegistry?.put(item.key, view)
                view.configure(
                    item = item,
                    notePath = notePath,
                    blockSize = blockSize,
                    contentWidth = contentWidth,
                    palette = palette,
                    density = density,
                    spannable = visibleText,
                    math = mathByLocal,
                    latex = mathLatex,
                    onLink = onLink,
                    onTag = onTag,
                    onDoubleTapOffset = onDoubleTapEdit?.let { callback ->
                        { displayOffset ->
                            callback(displayOffsetToSourceOffset(item, displayOffset, sourceLength), 0)
                        }
                    },
                    typography = typography,
                    metrics = bodyMetrics,
                )
                val measure = onSourceLineMeasured
                val offset = if (measureSource == null) displayHighlight.firstOrNull()?.first else {
                    item.runs.firstOrNull { item.sourceStart + it.sourceEnd > measureSource }
                        ?.let { run ->
                            val relative = (measureSource - item.sourceStart - run.sourceStart).coerceAtLeast(0)
                            val scale = run.displayLength.toDouble() / run.sourceLength.coerceAtLeast(1)
                            (run.displayStart - item.displayStart + (relative * scale).toInt()).coerceIn(0, view.length())
                        } ?: 0
                }
                if (measure != null && offset != null) view.post {
                    if (view.itemKey == item.key && view.layout != null) {
                        val line = view.layout.getLineForOffset(offset)
                        val lineTop = view.layout.getLineTop(line)
                        measure(if (line > 0) view.totalPaddingTop + lineTop else lineTop)
                    }
                }
                if (DebugProbes.enabled) {
                    DebugProbes.refreshTextLayout(view)
                }
            },
            onReset = { view ->
                if (visibleRegistry?.get(item.key) === view) visibleRegistry.remove(item.key)
                textView = null
                view.resetForReuse()
            },
            modifier = Modifier
                .fillMaxWidth()
                .debugTextHits(item.links.isNotEmpty() || item.tags.isNotEmpty()) {
                    textView?.let(DebugProbes::refreshTextHits)
                },
        )
        for ((formula, reason) in failures) {
            Text(
                "${formula.displaySource}: ${localizedRenderError(context, reason)}",
                style = MaterialTheme.typography.labelSmall,
                color = palette.error,
                modifier = Modifier.padding(start = 8.dp),
            )
        }
    }
    DisposableEffect(item.key, visibleRegistry) {
        onDispose {
            visibleRegistry?.remove(item.key)
            if (DebugProbes.enabled) DebugProbes.clearTextHits("text:${item.key}")
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FrontmatterBar(
    properties: List<FrontmatterProperty>,
    tablet: Boolean,
    modifier: Modifier = Modifier,
    onDoubleTapEdit: (() -> Unit)? = null,
) {
    var expanded by remember(tablet, properties.size) { mutableStateOf(tablet) }
    val scheme = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(9.dp)
    val label = stringResource(R.string.frontmatter_label)
    val summary = stringResource(R.string.editor_frontmatter_summary, properties.size)
    Column(
        modifier
            .fillMaxWidth()
            .padding(top = 12.dp, bottom = 10.dp)
            .clip(shape)
            .background(scheme.surfaceContainerLow, shape)
            .clickable(role = Role.Button) { expanded = !expanded }
            .padding(horizontal = 11.dp, vertical = 8.dp),
    ) {
        if (!expanded) {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    summary,
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = scheme.onSurfaceVariant,
                )
                WorkspaceIcon(WorkspaceGlyph.CHEVRON_DOWN, Modifier.size(13.dp), scheme.onSurfaceVariant)
            }
        } else {
            FlowRow(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        label,
                        style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold),
                        color = scheme.onSurfaceVariant,
                    )
                    VerticalDivider(Modifier.height(12.dp), color = scheme.outline)
                }
                val tagsLabel = stringResource(R.string.knowledge_tags)
                for (prop in properties) {
                    val isTag = prop.key.equals("tags", ignoreCase = true) ||
                        prop.key.equals("tag", ignoreCase = true) ||
                        prop.key == tagsLabel
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Text(
                            prop.key,
                            style = MaterialTheme.typography.labelSmall,
                            color = scheme.onSurfaceVariant,
                        )
                        if (prop.isList && prop.values.isNotEmpty()) {
                            for (value in prop.values) {
                                Text(
                                    value,
                                    Modifier
                                        .background(
                                            if (isTag) scheme.primaryContainer else scheme.surfaceContainerLowest,
                                            RoundedCornerShape(5.dp),
                                        )
                                        .then(
                                            if (isTag) Modifier
                                            else Modifier.border(1.dp, scheme.outlineVariant, RoundedCornerShape(5.dp)),
                                        )
                                        .padding(horizontal = 7.dp, vertical = 1.dp),
                                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                                    color = if (isTag) scheme.onPrimaryContainer else scheme.onSurfaceVariant,
                                )
                            }
                        } else if (prop.values.isNotEmpty()) {
                            Text(
                                prop.values.joinToString(", "),
                                style = MaterialTheme.typography.labelSmall,
                                color = scheme.onSurface,
                            )
                        }
                    }
                }
            }
            if (onDoubleTapEdit != null) {
                // Keep click-to-collapse primary; long-tap or double-tap editing happens on body.
            }
        }
    }
}

internal fun plainCodeRuns(code: String, language: String?): List<PlainRun> {
    val normalized = PlainTextStyles.normalizeLanguage(language) ?: return emptyList()
    return PlainTextStyles.runs(code, normalized, "")
}

@Composable
internal fun CodeBlockCard(
    language: String?,
    code: String,
    palette: ReaderPalette,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 12.dp,
    headerHeight: Dp = 32.dp,
    headerStartPadding: Dp = 12.dp,
    headerEndPadding: Dp = 8.dp,
    innerHorizontalPadding: Dp = 12.dp,
    innerVerticalPadding: Dp = 10.dp,
    body: @Composable (runs: List<PlainRun>) -> Unit,
) {
    val context = LocalContext.current
    var copied by remember(code) { mutableStateOf(false) }
    LaunchedEffect(copied) { if (copied) { delay(2_200L); copied = false } }
    val runs = remember(code, language) { plainCodeRuns(code, language) }
    val shape = RoundedCornerShape(cornerRadius)
    val copyLabel = stringResource(if (copied) R.string.agent_code_copied else R.string.settings_copy_link)
    Column(modifier.fillMaxWidth().clip(shape).background(palette.codeBackground, shape).border(1.dp, palette.rule, shape)) {
        DisableSelection {
            Row(
                Modifier.fillMaxWidth().height(headerHeight).background(palette.codeHeaderBackground)
                    .padding(start = headerStartPadding, end = headerEndPadding),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    language.orEmpty(), Modifier.weight(1f),
                    style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Medium),
                    color = palette.muted, maxLines = 1,
                )
                Row(
                    Modifier.height(24.dp).clip(RoundedCornerShape(6.dp))
                        .clickable(role = Role.Button) {
                            context.getSystemService(ClipboardManager::class.java)
                                ?.setPrimaryClip(ClipData.newPlainText("code", code))
                            copied = true
                        }
                        .padding(horizontal = 7.dp).semantics { contentDescription = copyLabel },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val tint = if (copied) palette.accent else palette.muted
                    WorkspaceIcon(if (copied) WorkspaceGlyph.CHECK else WorkspaceGlyph.COPY, Modifier.size(13.dp), tint)
                    Text(copyLabel, style = MaterialTheme.typography.labelSmall, color = tint, maxLines = 1)
                }
            }
        }
        HorizontalDivider(color = palette.rule)
        Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(innerHorizontalPadding, innerVerticalPadding)) {
            body(runs)
        }
    }
}

@Composable
private fun ReaderCodeBlockCard(
    language: String?,
    code: String,
    palette: ReaderPalette,
    metrics: ReaderTypographyMetrics,
    modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    val outerVerticalPad = with(density) { metrics.codeBlockOuterVerticalPaddingPx.toDp() }
    val innerHorizontalPad = with(density) { metrics.codeBlockInnerHorizontalPaddingPx.toDp() }
    val innerVerticalPad = with(density) { metrics.codeBlockInnerVerticalPaddingPx.toDp() }
    CodeBlockCard(
        language = language,
        code = code,
        palette = palette,
        modifier = modifier.padding(vertical = outerVerticalPad),
        innerHorizontalPadding = innerHorizontalPad,
        innerVerticalPadding = innerVerticalPad,
    ) { runs ->
        val highlighted = remember(code, runs, palette) {
            SpannableString(code).apply {
                for (run in runs) {
                    val start = run.range.start.coerceIn(0, code.length)
                    val end = run.range.end.coerceIn(start, code.length)
                    if (end <= start) continue
                    setSpan(
                        ForegroundColorSpan(syntaxTokenColor(run.token, palette)),
                        start,
                        end,
                        Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
                    )
                    if (run.token == PlainToken.KEYWORD || run.token == PlainToken.HEADER) {
                        setSpan(StyleSpan(Typeface.BOLD), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    }
                }
            }
        }
        AndroidView(
            factory = { ctx ->
                TextView(ctx).apply {
                    typeface = Typeface.MONOSPACE
                    includeFontPadding = false
                    setTextIsSelectable(true)
                    setLineSpacing(0f, metrics.codeBlockLineSpacing)
                    setTextSize(TypedValue.COMPLEX_UNIT_PX, metrics.codeBlockSizePx)
                    setBackgroundColor(android.graphics.Color.TRANSPARENT)
                }
            },
            update = { view ->
                view.setLineSpacing(0f, metrics.codeBlockLineSpacing)
                if (view.textSize != metrics.codeBlockSizePx) {
                    view.setTextSize(TypedValue.COMPLEX_UNIT_PX, metrics.codeBlockSizePx)
                }
                view.setTextColor(palette.textArgb)
                view.setText(highlighted, TextView.BufferType.SPANNABLE)
            },
        )
    }
}
