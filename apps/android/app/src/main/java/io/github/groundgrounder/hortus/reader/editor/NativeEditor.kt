// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.os.SystemClock
import android.text.Editable
import android.text.InputType
import android.text.Layout
import android.text.SpanWatcher
import android.text.Spannable
import android.text.Spanned
import android.text.TextPaint
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.ViewConfiguration
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputConnectionWrapper
import android.widget.EditText
import android.widget.OverScroller
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.core.view.doOnPreDraw
import io.github.groundgrounder.hortus.core.MarkdownFormatAction
import io.github.groundgrounder.hortus.core.applyMarkdownFormat
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.drawInlineBackgrounds
import io.github.groundgrounder.hortus.reader.render.diagramUnitScale
import io.github.groundgrounder.hortus.ui.SCROLLBAR_MIN_THUMB_HEIGHT_DP
import io.github.groundgrounder.hortus.ui.SCROLLBAR_THUMB_HIT_SLOP_DP
import io.github.groundgrounder.hortus.ui.SCROLLBAR_TOUCH_TARGET_WIDTH_DP
import io.github.groundgrounder.hortus.ui.SCROLLBAR_VERTICAL_PADDING_DP
import io.github.groundgrounder.hortus.ui.ScrollbarMetrics
import io.github.groundgrounder.hortus.ui.applyHortusVerticalScrollbar
import io.github.groundgrounder.hortus.ui.computePointerScrollFraction
import io.github.groundgrounder.hortus.ui.computeScrollbarMetrics
import kotlin.math.abs
import kotlin.math.roundToInt

internal data class ScrollbarDragStart(
    val onThumb: Boolean,
    val grabOffsetPx: Float,
    val initialScrollY: Int,
)

/**
 * 编辑态快速滚动纯函数策略：右缘 20 dp 热区命中、拖拽 scrollY 映射与惯性甩动速度边界。
 */
internal object EditorFastScrollPolicy {
    const val TOUCH_TARGET_WIDTH_DP = SCROLLBAR_TOUCH_TARGET_WIDTH_DP
    const val THUMB_HIT_SLOP_DP = SCROLLBAR_THUMB_HIT_SLOP_DP

    fun isInRightEdgeHotZone(
        xPx: Float,
        viewWidthPx: Int,
        density: Float,
        maxScrollY: Int,
    ): Boolean {
        if (maxScrollY <= 0 || viewWidthPx <= 0) return false
        val touchTargetPx = TOUCH_TARGET_WIDTH_DP * density.coerceAtLeast(1f)
        return xPx >= viewWidthPx - touchTargetPx
    }

    fun beginScrollbarDrag(
        pointerYPx: Float,
        metrics: ScrollbarMetrics,
        verticalPaddingPx: Float,
        thumbHitSlopPx: Float,
        currentScrollY: Int,
        maxScrollY: Int,
    ): ScrollbarDragStart? {
        if (!metrics.visible || maxScrollY <= 0) return null
        val thumbTop = verticalPaddingPx + metrics.thumbOffsetPx
        val thumbBottom = thumbTop + metrics.thumbHeightPx
        val onThumb = pointerYPx in (thumbTop - thumbHitSlopPx)..(thumbBottom + thumbHitSlopPx)
        val grabOffsetPx = if (onThumb) {
            pointerYPx - thumbTop
        } else {
            metrics.thumbHeightPx / 2f
        }
        val initialScrollY = if (onThumb) {
            currentScrollY.coerceIn(0, maxScrollY)
        } else {
            mapScrollbarDragScrollY(
                pointerYPx = pointerYPx,
                grabOffsetPx = grabOffsetPx,
                verticalPaddingPx = verticalPaddingPx,
                maxThumbOffsetPx = metrics.maxThumbOffsetPx,
                maxScrollY = maxScrollY,
            )
        }
        return ScrollbarDragStart(
            onThumb = onThumb,
            grabOffsetPx = grabOffsetPx,
            initialScrollY = initialScrollY,
        )
    }

    fun mapScrollbarDragScrollY(
        pointerYPx: Float,
        grabOffsetPx: Float,
        verticalPaddingPx: Float,
        maxThumbOffsetPx: Float,
        maxScrollY: Int,
    ): Int {
        if (maxScrollY <= 0 || maxThumbOffsetPx <= 0f) return 0
        val fraction = computePointerScrollFraction(
            pointerYPx = pointerYPx,
            grabOffsetPx = grabOffsetPx,
            verticalPaddingPx = verticalPaddingPx,
            maxThumbOffsetPx = maxThumbOffsetPx,
        )
        return (fraction * maxScrollY).roundToInt().coerceIn(0, maxScrollY)
    }

    fun computeFlingVelocityY(
        pointerVelocityYPxPerSec: Int,
        minFlingVelocity: Int,
        maxFlingVelocity: Int,
        scrolledVertically: Boolean,
        isScrollbarDragging: Boolean,
        isSelectionDrag: Boolean,
        maxScrollY: Int,
    ): Int? {
        if (!scrolledVertically || isScrollbarDragging || isSelectionDrag || maxScrollY <= 0) {
            return null
        }
        val safeMax = maxFlingVelocity.coerceAtLeast(0)
        val clamped = pointerVelocityYPxPerSec.coerceIn(-safeMax, safeMax)
        if (abs(clamped) < minFlingVelocity.coerceAtLeast(0)) return null
        return -clamped
    }

    fun viewportLocalY(scrollY: Int, totalPaddingTopPx: Int): Int =
        (scrollY - totalPaddingTopPx).coerceAtLeast(0)

    fun viewportInlinePx(localY: Int, lineTopPx: Int): Int =
        (localY - lineTopPx).coerceAtLeast(0)

    fun restoreScrollY(
        anchorStart: Int,
        anchorInlinePx: Int,
        lineTopPx: Int,
        totalPaddingTopPx: Int,
        maxScrollY: Int,
    ): Int {
        if (anchorStart == 0 && anchorInlinePx == 0) return 0
        return (totalPaddingTopPx + lineTopPx + anchorInlinePx).coerceIn(0, maxScrollY)
    }
}

internal class NativeEditor(context: Context) : EditText(context) {
    private var ready = false
    private var textInitialized = false
    private var mutating = false
    private var scheduled = false
    private var inputNesting = 0
    private var composingEdit: TextFieldValue? = null
    private var published = TextFieldValue("")
    private var projection: ProjectionSpans? = null
    private var analysis: EditorAnalysis? = null
    private var previews = emptyList<EditorPreview>()
    private var initialAnchor: Pair<Int, Int>? = null
    private var pendingInitialSelection: EditorSelection? = null
    private var touchActive = false
    private var allowBringPointIntoView = false
    private var revealCaretOnNextPreDraw = false
    private var palette: ReaderPalette? = null
    private var searchRanges = emptyList<SourceRange>()
    private var searchIndex = -1
    private var touch = 0f to 0f
    private var touchStart = 0L
    private var touchedReplacement: EditorSpan? = null
    private var searchDirty = false
    private var markdown = true
    private var sourceMode = false
    private var heavyMode = false
    private var hasLongLines = false
    private var textRevision: Long = 0L
    private var cachedText: String = ""
    private var cachedTextRevision: Long = -1L
    private var lastScrollWindow: IntRange = IntRange.EMPTY
    private var pendingJump: Pair<Int, () -> Unit>? = null
    private var compensatingScroll = false
    private var stableScrollRange = 0
    private var stableScrollRangeKey: ScrollRangeKey? = null
    private var stableScrollRangeProjected = false
    private var lineSpacing = 1.0f
    private var displayDensity = context.resources.displayMetrics.density
    private var typographyMetrics = ReaderTypographyMetrics.compute(textSize, displayDensity, lineSpacing)
    private var scrollbarAppliedColor: Int? = null
    private var scrollbarAppliedDensity: Float? = null
    private var scrollbarAppliedActive: Boolean = false
    private val viewConfig = ViewConfiguration.get(context)
    private val overScroller = OverScroller(context)
    private var velocityTracker: VelocityTracker? = null
    private var flingAnchorOffsetPx = 0
    private var flingStartScrollY = 0
    private var flingCount = 0L
    private var advancingFling = false
    private var scrollbarDragging = false
    private var scrollbarGrabOffsetPx = 0f
    private var scrollbarMaxThumbOffsetPx = 0f
    private var downScrollY = 0
    private var touchMovedPastSlop = false
    private var selectionAtDown = EditorSelection(0)
    private var selectionChangedDuringDrag = false
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val scratchPaint = TextPaint()
    private val scratchPath = Path()
    private val scratchRect = RectF()
    private val compositionObserver = object : SpanWatcher {
        override fun onSpanAdded(text: Spannable, what: Any, start: Int, end: Int) {
            if (text.getSpanFlags(what) and Spanned.SPAN_COMPOSING != 0) schedulePublish()
        }

        override fun onSpanRemoved(text: Spannable, what: Any, start: Int, end: Int) {
            if (what !is EditorSpan && what !is SearchHighlight) schedulePublish()
        }

        override fun onSpanChanged(text: Spannable, what: Any, oldStart: Int, oldEnd: Int, newStart: Int, newEnd: Int) {
            if (text.getSpanFlags(what) and Spanned.SPAN_COMPOSING != 0) schedulePublish()
        }
    }
    var onValue: (TextFieldValue) -> Unit = {}
    var onValueRevision: (Long) -> Unit = {}
    var onHistory: (Boolean, Boolean) -> Unit = { _, _ -> }
    var onViewport: (Int, Int) -> Unit = { _, _ -> }
    var onVisibleLinesChanged: (IntRange) -> Unit = {}
    var onOpenTable: (EditorPreview.Table) -> Unit = {}
    var onAsyncFormat: ((String, SourceRange, Long, MarkdownFormatAction) -> Unit)? = null
    private val history = EditorHistory()

    private data class ScrollRangeKey(
        val textRevision: Long,
        val width: Int,
        val textSize: Float,
        val lineSpacing: Float,
        val sourceMode: Boolean,
        val heavyMode: Boolean,
    )

    init {
        includeFontPadding = false
        background = null
        gravity = Gravity.TOP or Gravity.START
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_ACTION_NONE
        setSingleLine(false)
        isVerticalScrollBarEnabled = true
        applyHortusVerticalScrollbar(this, currentTextColor, displayDensity)
        scrollbarAppliedColor = currentTextColor
        scrollbarAppliedDensity = displayDensity
        setHorizontallyScrolling(false)
        showSoftInputOnFocus = false
        setLineSpacing(0f, 1.0f)
        addTextChangedListener(object : TextWatcher {
            private var previousSelection = EditorSelection(0)

            override fun beforeTextChanged(s: CharSequence, start: Int, count: Int, after: Int) {
                if (mutating) return
                previousSelection = selection()
            }

            override fun onTextChanged(s: CharSequence, start: Int, before: Int, count: Int) {
                if (mutating) return
                pendingChangeStart = start
                pendingChangeCount = count
            }

            override fun afterTextChanged(s: Editable) {
                if (mutating || !ready) return
                textInitialized = true
        textRevision += 1L
                val composing = composition()
                val start = pendingChangeStart
                if (start >= 0) {
                    val end = (start + pendingChangeCount).coerceAtMost(s.length)
                    val safeStart = start.coerceIn(0, end)
                    val inserted = s.subSequence(safeStart, end).toString()
                    clearChangedLines(s, SourceRange(safeStart, end), composing)
                    if (markdown && !heavyMode && composing == null && inserted == "\n" &&
                        previousSelection.start == previousSelection.end && inputNesting <= 1
                    ) {
                        EditorCommands.listContinuation(s, safeStart)?.let { (range, replacement) ->
                            mutate {
                                s.replace(range.start, range.end, replacement)
                                textInitialized = true
        textRevision += 1L
                                setSelection(EditorHeavyDocPolicy.clampUtf16Offset(s, range.start + replacement.length))
                            }
                        }
                    }
                }
                searchDirty = true
                if (!touchActive) revealCaretOnNextPreDraw = true
                if (inputNesting == 0) publish()
            }

            private var pendingChangeStart = -1
            private var pendingChangeCount = 0

        })
        ready = true
    }

    fun install(value: TextFieldValue, initialOffset: Int, initialInLinePx: Int) {
        installText(value)
        initialAnchor = initialOffset to initialInLinePx
        pendingInitialSelection = selection()
        requestFocus()
        doOnPreDraw {
            showSoftInputOnFocus = true
            val anchor = initialAnchor
            val desiredSel = pendingInitialSelection
            initialAnchor = null
            pendingInitialSelection = null
            if (desiredSel != null) {
                editableText?.let { buffer ->
                    mutate {
                        setSelection(
                            EditorHeavyDocPolicy.clampUtf16Offset(buffer, desiredSel.start),
                            EditorHeavyDocPolicy.clampUtf16Offset(buffer, desiredSel.end),
                        )
                    }
                }
            }
            if (anchor != null) restoreViewport(anchor)
            if (analysis != null) reportViewport()
        }
    }

    override fun onFocusChanged(focused: Boolean, direction: Int, previouslyFocusedRect: android.graphics.Rect?) {
        // ArrowKeyMovementMethod.onTakeFocus 会在 layout 未就绪或方向缺失时将光标强行跳到文末，这里保留原选区。
        val preserve = if (focused) pendingInitialSelection ?: selection() else null
        super.onFocusChanged(focused, direction, previouslyFocusedRect)
        if (focused && preserve != null) {
            pendingInitialSelection = null
            editableText?.let { buffer ->
                mutate {
                    setSelection(
                        EditorHeavyDocPolicy.clampUtf16Offset(buffer, preserve.start),
                        EditorHeavyDocPolicy.clampUtf16Offset(buffer, preserve.end),
                    )
                }
            }
        }
    }

    fun configure(
        palette: ReaderPalette,
        bodySize: Float,
        gutter: Int,
        font: Typeface,
        spacing: Float,
        markdown: Boolean,
        sourceMode: Boolean,
        density: Float = resources.displayMetrics.density,
        heavyMode: Boolean = false,
        hasLongLines: Boolean = false,
    ) {
        val colorsChanged = this.palette != palette
        val modeChanged = this.sourceMode != sourceMode
        val heavyChanged = this.heavyMode != heavyMode
        val spacingChanged = this.lineSpacing != spacing || this.displayDensity != density
        this.palette = palette
        this.markdown = markdown
        this.sourceMode = sourceMode
        this.heavyMode = heavyMode
        this.hasLongLines = hasLongLines
        this.lineSpacing = spacing
        this.displayDensity = density
        val desiredBreakStrategy = if (heavyMode || hasLongLines) {
            android.graphics.text.LineBreaker.BREAK_STRATEGY_SIMPLE
        } else {
            android.graphics.text.LineBreaker.BREAK_STRATEGY_HIGH_QUALITY
        }
        if (breakStrategy != desiredBreakStrategy) breakStrategy = desiredBreakStrategy
        if (colorsChanged) {
            setTextColor(palette.textArgb)
            highlightColor = palette.accent.copy(alpha = 0.26f).toArgb()
        }
        val mutedArgb = palette.mutedArgb
        if (scrollbarAppliedColor != mutedArgb || scrollbarAppliedDensity != density || scrollbarAppliedActive != scrollbarDragging) {
            applyHortusVerticalScrollbar(this, mutedArgb, density, active = scrollbarDragging)
            scrollbarAppliedColor = mutedArgb
            scrollbarAppliedDensity = density
            scrollbarAppliedActive = scrollbarDragging
        }
        val sizeChanged = bodySize != textSize
        if (sizeChanged) setTextSize(TypedValue.COMPLEX_UNIT_PX, bodySize)
        val face = if (!markdown || sourceMode || heavyMode) Typeface.MONOSPACE else font
        if (typeface != face) typeface = face
        if (lineSpacingMultiplier != 1.0f || lineSpacingExtra != 0f) setLineSpacing(0f, 1.0f)
        typographyMetrics = ReaderTypographyMetrics.compute(bodySize, density, spacing)
        val topPadding = typographyMetrics.containerTopPaddingPx
        if (paddingLeft != gutter || paddingTop != topPadding) {
            setPadding(gutter, topPadding, gutter, gutter / 2)
        }
        if (!textInitialized) return
        if (heavyChanged && heavyMode) {
            projection?.clearAll()
            projection = null
            analysis = null
            previews = emptyList()
            clearProjection(editableText, SourceRange(0, editableText.length), composition())
        } else if (colorsChanged || modeChanged || spacingChanged || sizeChanged || heavyChanged) {
            searchDirty = true
            rebuildProjection(keepAnchor = modeChanged || spacingChanged || sizeChanged)
        }
    }

    fun isComposing(): Boolean = composition() != null

    internal fun isFlingRunning(): Boolean = !overScroller.isFinished

    internal fun isAnalysisCurrent(): Boolean =
        analysis?.let { it.textRevision == textRevision && it.text.length == editableText.length } ?: true

    internal fun lastFlingStartScrollY(): Int = flingStartScrollY

    internal fun flingCount(): Long = flingCount

    private fun abortFling() {
        overScroller.abortAnimation()
        flingAnchorOffsetPx = 0
    }

    fun syncExternal(value: TextFieldValue, forceReload: Boolean = false, focusOffset: Int? = null): Boolean {
        abortFling()
        if (composition() != null) return false
        if (!forceReload && (published.text == value.text || currentTextCached() != published.text)) {
            return false
        }
        installText(value)
        if (focusOffset != null) {
            val clamped = EditorHeavyDocPolicy.clampUtf16Offset(editableText, focusOffset)
            mutate { setSelection(clamped) }
            published = TextFieldValue(value.text, TextRange(clamped))
            doOnPreDraw {
                val activeLayout = layout
                if (activeLayout != null && activeLayout.lineCount > 0) {
                    val line = activeLayout.getLineForOffset(clamped.coerceIn(0, length()))
                    val maximum = rawMaxScroll(activeLayout)
                    val targetY = (activeLayout.getLineTop(line) - (height * 0.08f).toInt()).coerceIn(0, maximum)
                    scrollTo(0, targetY)
                } else {
                    forceBringPointIntoView(clamped)
                }
                reportViewport()
            }
        } else {
            doOnPreDraw {
                scrollTo(0, 0)
                reportViewport()
            }
        }
        return true
    }

    private fun currentTextCached(): String {
        if (cachedTextRevision != textRevision) {
            cachedText = editableText.toString()
            cachedTextRevision = textRevision
        }
        return cachedText
    }

    private fun installText(value: TextFieldValue) {
        abortFling()
        mutate {
            setText(value.text, BufferType.EDITABLE)
            val buffer = editableText
            buffer.setSpan(compositionObserver, 0, buffer.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
            val sStart = EditorHeavyDocPolicy.clampUtf16Offset(buffer, value.selection.start)
            val sEnd = EditorHeavyDocPolicy.clampUtf16Offset(buffer, value.selection.end)
            setSelection(sStart, sEnd)
        }
        textInitialized = true
        textRevision += 1L
        cachedText = value.text
        cachedTextRevision = textRevision
        published = value
        composingEdit = null
        analysis = null
        projection = null
        previews = emptyList()
        lastScrollWindow = IntRange.EMPTY
        pendingJump = null
        history.clear()
        onValueRevision(textRevision)
        reportHistory()
    }

    fun currentTextRevision(): Long = textRevision

    fun visibleLineRange(): IntRange? {
        val layout = layout ?: return null
        val lineCount = layout.lineCount
        if (lineCount <= 0) return null
        val topY = (scrollY - totalPaddingTop).coerceAtLeast(0)
        val bottomY = (topY + (height - totalPaddingTop - totalPaddingBottom).coerceAtLeast(1)).coerceAtLeast(topY)
        val first = layout.getLineForVertical(topY).coerceIn(0, lineCount - 1)
        val last = layout.getLineForVertical(bottomY).coerceIn(first, lineCount - 1)
        return first..last
    }

    private fun resolveStableScrollMetrics(): StableScrollMetrics {
        val rawRange = super.computeVerticalScrollRange()
        val extent = super.computeVerticalScrollExtent()
        val rawScrollY = super.computeVerticalScrollOffset()
        val key = ScrollRangeKey(textRevision, width, textSize, lineSpacing, sourceMode, heavyMode)
        if (key != stableScrollRangeKey) {
            stableScrollRangeKey = key
            stableScrollRange = 0
            stableScrollRangeProjected = false
        }
        val hasProjectionNow = !sourceMode && !heavyMode && projection != null
        if (stableScrollRange <= 0 || (hasProjectionNow && !stableScrollRangeProjected)) {
            if (rawRange > extent) {
                stableScrollRange = rawRange
                stableScrollRangeProjected = hasProjectionNow
            }
        }
        val reference = if (stableScrollRange > 0) stableScrollRange else rawRange
        return EditorHeavyDocPolicy.computeStableScrollMetrics(rawRange, extent, rawScrollY, reference)
    }

    override fun computeVerticalScrollRange(): Int {
        if (!ready || layout == null) return super.computeVerticalScrollRange()
        return resolveStableScrollMetrics().range
    }

    override fun computeVerticalScrollOffset(): Int {
        if (!ready || layout == null) return super.computeVerticalScrollOffset()
        return resolveStableScrollMetrics().offset
    }

    fun visibleLogicalLineRange(): IntRange? {
        val parsed = analysis ?: return null
        val activeLayout = layout ?: return null
        val lineCount = parsed.projection.lineCount
        if (lineCount <= 0) return null
        val visible = visibleLineRange() ?: return null
        val firstVisChar = activeLayout.getLineStart(visible.first.coerceIn(0, activeLayout.lineCount - 1))
        val lastVisChar = activeLayout.getLineEnd(visible.last.coerceIn(0, activeLayout.lineCount - 1))
        val firstLogical = parsed.projection.lineAt(firstVisChar)
        val lastLogical = parsed.projection.lineAt(lastVisChar.coerceAtMost(parsed.text.length))
        return firstLogical.coerceIn(0, lineCount - 1)..lastLogical.coerceIn(0, lineCount - 1)
    }

    fun setAnalysis(result: EditorAnalysis, media: List<EditorPreview>) {
        if (heavyMode || result.isHeavy) {
            projection?.clearAll()
            projection = null
            analysis = null
            previews = emptyList()
            clearProjection(editableText, SourceRange(0, editableText.length), composition())
            return
        }
        if (result.textRevision != textRevision || result.text.length != editableText.length) return
        analysis = result
        previews = media
        rebuildProjection(keepAnchor = initialAnchor == null && pendingJump == null)
    }

    /** 滚屏补媒体或主题/图表状态增量刷新：原地合入预览，不重建 ProjectionSpans，不回拉视口。 */
    fun updatePreviews(resultRevision: Long, media: List<EditorPreview>) {
        if (heavyMode) return
        val parsed = analysis ?: return
        if (parsed.textRevision != resultRevision || parsed.text.length != editableText.length) return
        previews = media
        val activeProjection = projection ?: return
        val anchor = captureScrollAnchor()
        val changed = activeProjection.updatePreviews(
            nextPreviews = media,
            selection = selection().range(),
            composition = composition(),
            visibleWindow = computeSpanWindow(),
        )
        if (changed && anchor != null && compensateScrollAnchor(anchor)) {
            reportViewport()
        }
    }

    private fun rebuildProjection(keepAnchor: Boolean) {
        if (heavyMode) {
            projection?.clearAll()
            projection = null
            clearProjection(editableText, SourceRange(0, editableText.length), composition())
            return
        }
        val colors = palette ?: return
        val buffer = editableText
        val parsed = analysis?.takeIf { it.textRevision == textRevision && it.text.length == buffer.length }
        val anchor = if (keepAnchor) viewport() else null
        val columns = (width - paddingLeft - paddingRight).coerceAtLeast(1)
        if (parsed != null) {
            val unitScale = diagramUnitScale(textSize, displayDensity)
            val metrics = ReaderTypographyMetrics.compute(textSize, displayDensity, lineSpacing)
            typographyMetrics = metrics
            projection = ProjectionSpans(
                editable = buffer,
                analysis = parsed,
                previews = previews,
                palette = colors,
                sourceMode = sourceMode,
                width = columns,
                bodySize = textSize,
                lineSpacing = lineSpacing,
                unitScale = unitScale,
                blockMediaPaddingPx = metrics.editorBlockMediaPaddingPx,
                density = displayDensity,
                metrics = metrics,
                frontmatterSummaryLabel = { count ->
                    context.getString(io.github.groundgrounder.hortus.R.string.editor_frontmatter_summary, count)
                },
                tableSummaryLabel = { rows, cols ->
                    context.getString(io.github.groundgrounder.hortus.R.string.editor_table_summary, rows, cols)
                },
            )
            lastScrollWindow = IntRange.EMPTY
            updateProjection()
        } else if (sourceMode) {
            clearProjection(buffer, SourceRange(0, buffer.length), composition())
        }
        if (anchor != null) doOnPreDraw { restoreViewport(anchor) }
        else doOnPreDraw { reportViewport() }
    }

    private fun computeSpanWindow(): IntRange? {
        val parsed = analysis ?: return null
        val lineCount = parsed.projection.lineCount
        if (lineCount <= 0) return null
        val visibleLogical = visibleLogicalLineRange() ?: return null
        return EditorHeavyDocPolicy.computeSpanWindowLines(
            firstVisibleLogicalLine = visibleLogical.first,
            lastVisibleLogicalLine = visibleLogical.last,
            lineCount = lineCount,
        )
    }

    private fun updateProjection() {
        if (heavyMode) return
        val window = computeSpanWindow()
        if (window != null) lastScrollWindow = window
        val anchor = if (initialAnchor == null && pendingJump == null) captureScrollAnchor() else null
        projection?.update(selection().range(), composition(), visibleWindow = window)
        if (anchor != null) compensateScrollAnchor(anchor)
        applySearch()
    }

    fun setSearch(matches: List<SourceRange>, index: Int) {
        searchRanges = matches
        searchIndex = index
        searchDirty = true
        applySearch()
    }

    private fun applySearch() {
        val composing = composition()
        if (!searchDirty || composing != null) return
        val buffer = editableText
        buffer.getSpans(0, buffer.length, SearchHighlight::class.java).forEach(buffer::removeSpan)
        searchRanges.forEachIndexed { index, range ->
            if (range.end <= buffer.length) {
                val color = if (index == searchIndex) highlightColor else palette?.highlight?.toArgb() ?: highlightColor
                buffer.setSpan(EditorSearchSpan(color), range.start, range.end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
        }
        searchDirty = false
    }

    private fun clearChangedLines(buffer: Editable, changed: SourceRange, composing: SourceRange?) {
        var start = changed.start
        while (start > 0 && buffer[start - 1] !in "\r\n") start--
        var end = changed.end
        while (end < buffer.length && buffer[end] !in "\r\n") end++
        clearProjection(buffer, SourceRange(start, end), composing)
    }

    private fun clearProjection(buffer: Editable, range: SourceRange, composing: SourceRange?) {
        for (span in buffer.getSpans(range.start, range.end, EditorSpan::class.java)) {
            val covered = SourceRange(buffer.getSpanStart(span), buffer.getSpanEnd(span))
            if (composing?.overlaps(covered) != true) buffer.removeSpan(span)
        }
    }

    fun find(range: SourceRange) {
        abortFling()
        if (composition() != null) return
        val buffer = editableText
        val start = EditorHeavyDocPolicy.clampUtf16Offset(buffer, range.start)
        val end = EditorHeavyDocPolicy.clampUtf16Offset(buffer, range.end).coerceAtLeast(start)
        setSelection(start, end)
        updateProjection()
        doOnPreDraw { if (!forceBringPointIntoView(start)) reportViewport() }
    }

    fun jumpToOffset(offset: Int, onConsumed: () -> Unit) {
        abortFling()
        if (composition() != null) {
            pendingJump = offset to onConsumed
            return
        }
        pendingJump = null
        initialAnchor = null
        val buffer = editableText
        val clamped = EditorHeavyDocPolicy.clampUtf16Offset(buffer, offset)
        requestFocus()
        setSelection(clamped)
        publish()
        updateProjection()
        doOnPreDraw {
            val activeLayout = layout
            if (activeLayout != null && activeLayout.lineCount > 0) {
                val line = activeLayout.getLineForOffset(clamped.coerceIn(0, length()))
                val maximum = (activeLayout.height - height + totalPaddingTop + totalPaddingBottom).coerceAtLeast(0)
                val targetY = (activeLayout.getLineTop(line) - (height * 0.08f).toInt()).coerceIn(0, maximum)
                scrollTo(0, targetY)
                updateProjection()
                visibleLogicalLineRange()?.let(onVisibleLinesChanged)
            } else {
                forceBringPointIntoView(clamped)
            }
            reportViewport()
            onConsumed()
        }
    }

    fun currentSelection(): EditorSelection = selection()

    fun openSourceAt(offset: Int) {
        abortFling()
        val clamped = EditorHeavyDocPolicy.clampUtf16Offset(editableText, offset)
        // 从模态表格编辑器切回源码时清除输入法残留的 composing 标记（不删除任何字符），确保光标稳定落到表首。
        editableText?.let(BaseInputConnection::removeComposingSpans)
        requestFocus()
        setSelection(clamped)
        publish()
        doOnPreDraw { forceBringPointIntoView(clamped) }
    }

    fun format(action: MarkdownFormatAction) {
        if (!markdown || composition() != null) return
        val selection = selection().range()
        val fullText = currentTextCached()
        val window = EditorHeavyDocPolicy.sliceFormatContextWindow(fullText, selection.start, selection.end)
        if (window == null) {
            onAsyncFormat?.invoke(fullText, selection, textRevision, action)
            return
        }
        val result = applyMarkdownFormat(window.text, window.selStart.toULong(), window.selEnd.toULong(), action)
        if (!result.changed) return
        val mapped = EditorHeavyDocPolicy.mapFormatResultFromWindow(
            window = window,
            replaceStart = result.replaceStart.toInt(),
            replaceLength = result.replaceLength.toInt(),
            replacement = result.replacement,
            selectionStart = result.selectionStart.toInt(),
            selectionEnd = result.selectionEnd.toInt(),
            documentLength = fullText.length,
        ) ?: return
        replace(
            SourceRange(mapped.replaceStart, mapped.replaceStart + mapped.replaceLength),
            mapped.replacement,
            EditorSelection(mapped.selectionStart, mapped.selectionEnd),
        )
    }

    fun applyAsyncFormatResult(expectedRevision: Long, result: MappedFormatResult) {
        if (expectedRevision != textRevision || composition() != null) return
        if (result.replaceStart < 0 || result.replaceStart + result.replaceLength > length()) return
        replace(
            SourceRange(result.replaceStart, result.replaceStart + result.replaceLength),
            result.replacement,
            EditorSelection(result.selectionStart, result.selectionEnd),
        )
    }

    fun replace(range: SourceRange, replacement: String, selection: EditorSelection = EditorSelection(range.start + replacement.length)) {
        if (composition() != null || range.end > length()) return
        publish()
        replaceRaw(range, replacement, selection)
        publish(typing = false)
    }

    private fun replaceRaw(range: SourceRange, replacement: String, selection: EditorSelection) {
        mutate {
            val buffer = editableText
            val start = EditorHeavyDocPolicy.clampUtf16Offset(buffer, range.start)
            val end = EditorHeavyDocPolicy.clampUtf16Offset(buffer, range.end).coerceAtLeast(start)
            buffer.replace(start, end, replacement)
            textInitialized = true
        textRevision += 1L
            clearChangedLines(buffer, SourceRange(start, start + replacement.length), null)
            val selStart = EditorHeavyDocPolicy.clampUtf16Offset(buffer, selection.start)
            val selEnd = EditorHeavyDocPolicy.clampUtf16Offset(buffer, selection.end)
            setSelection(selStart, selEnd)
        }
        cachedTextRevision = -1L
        searchDirty = true
    }

    fun undo(): Boolean = applyHistory(undo = true)
    fun redo(): Boolean = applyHistory(undo = false)

    private fun applyHistory(undo: Boolean): Boolean {
        if (composition() != null) return false
        publish()
        val change = (if (undo) history.undo() else history.redo()) ?: return false
        val old = if (undo) change.inserted else change.removed
        val new = if (undo) change.removed else change.inserted
        replaceRaw(SourceRange(change.start, change.start + old.length), new, if (undo) change.before else change.after)
        publish(record = false)
        return true
    }

    override fun onTextContextMenuItem(id: Int): Boolean = when (id) {
        android.R.id.undo -> undo()
        android.R.id.redo -> redo()
        else -> super.onTextContextMenuItem(id)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (!touchActive) revealCaretOnNextPreDraw = true
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyShortcut(keyCode: Int, event: KeyEvent): Boolean = when {
        event.isCtrlPressed && keyCode == KeyEvent.KEYCODE_Z -> if (event.isShiftPressed) redo() else undo()
        event.isCtrlPressed && keyCode == KeyEvent.KEYCODE_Y -> redo()
        else -> super.onKeyShortcut(keyCode, event)
    }

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? {
        val base = super.onCreateInputConnection(outAttrs) ?: return null
        return object : InputConnectionWrapper(base, false) {
            override fun setComposingText(text: CharSequence, newCursorPosition: Int): Boolean = duringInput {
                super.setComposingText(text, newCursorPosition)
            }

            override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean = duringInput {
                super.commitText(text, newCursorPosition)
            }

            override fun finishComposingText(): Boolean = duringInput { super.finishComposingText() }

        }
    }

    private inline fun duringInput(block: () -> Boolean): Boolean {
        inputNesting++
        return try {
            if (!touchActive) revealCaretOnNextPreDraw = true
            block()
        } finally {
            inputNesting--
            if (inputNesting == 0) publish()
        }
    }

    override fun onSelectionChanged(selStart: Int, selEnd: Int) {
        super.onSelectionChanged(selStart, selEnd)
        schedulePublish()
    }

    override fun bringPointIntoView(offset: Int): Boolean {
        if (touchActive) return false
        if (!allowBringPointIntoView && !revealCaretOnNextPreDraw) return false
        revealCaretOnNextPreDraw = false
        return super.bringPointIntoView(offset)
    }

    private fun forceBringPointIntoView(offset: Int): Boolean {
        val previous = allowBringPointIntoView
        allowBringPointIntoView = true
        return try {
            super.bringPointIntoView(offset)
        } finally {
            allowBringPointIntoView = previous
        }
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        if (!ready || compensatingScroll) return
        if (touchActive) revealCaretOnNextPreDraw = false
        reportViewport()
        if (!heavyMode) {
            val window = computeSpanWindow()
            if (window != null && !window.isEmpty()) {
                val movedFar = lastScrollWindow.isEmpty() ||
                    window.first < lastScrollWindow.first - 15 ||
                    window.last > lastScrollWindow.last + 15 ||
                    (window.first - lastScrollWindow.first) > 30 ||
                    (lastScrollWindow.last - window.last) > 30
                if (movedFar) {
                    lastScrollWindow = window
                    val anchor = captureScrollAnchor()
                    projection?.update(selection().range(), composition(), visibleWindow = window)
                    if (anchor != null && compensateScrollAnchor(anchor)) {
                        reportViewport()
                    }
                    visibleLogicalLineRange()?.let(onVisibleLinesChanged)
                }
            }
        }
    }

    fun publish(typing: Boolean = true, record: Boolean = true) {
        if (!ready || mutating) return
        val snapshot = snapshot()
        val old = published
        val textChanged = cachedTextRevision != -1L && snapshot.text !== old.text && snapshot.text != old.text
        if (textChanged && searchDirty) searchRanges = emptyList()
        published = snapshot
        val composition = snapshot.composition
        if (composition != null) {
            if (composingEdit == null) composingEdit = old
        } else {
            val before = composingEdit ?: old
            composingEdit = null
            if (record && before.text !== snapshot.text && before.text != snapshot.text) {
                val (range, replacement) = EditorCommands.difference(before.text, snapshot.text)
                val edit = EditorChange(
                    range.start, before.text.substring(range.start, range.end), replacement,
                    EditorSelection(before.selection.start, before.selection.end), selection(),
                )
                val simple = typing && before === old && replacement.length in 1..2 &&
                    replacement.none { it == '\n' || it == '\r' }
                history.record(edit, SystemClock.uptimeMillis().takeIf { simple })
            } else if (before.selection != snapshot.selection) {
                history.stopMerging()
            }
            val pending = pendingJump
            if (pending != null) {
                pendingJump = null
                jumpToOffset(pending.first, pending.second)
                return
            }
        }
        updateProjection()
        if (snapshot != old) {
            onValueRevision(textRevision)
            onValue(snapshot)
        }
        reportHistory()
    }

    private fun reportHistory() {
        val enabled = composition() == null
        onHistory(enabled && history.canUndo, enabled && history.canRedo)
    }

    private fun schedulePublish() {
        if (!ready || scheduled || mutating) return
        scheduled = true
        post {
            scheduled = false
            if (isAttachedToWindow) publish()
        }
    }

    private fun snapshot(): TextFieldValue {
        val selection = selection()
        return TextFieldValue(
            currentTextCached(), TextRange(selection.start, selection.end),
            composition()?.let { TextRange(it.start, it.end) },
        )
    }

    private fun selection(): EditorSelection {
        val length = text?.length ?: 0
        return EditorSelection(selectionStart.coerceIn(0, length), selectionEnd.coerceIn(0, length))
    }

    private fun composition(): SourceRange? {
        val buffer = editableText ?: return null
        val start = BaseInputConnection.getComposingSpanStart(buffer)
        val end = BaseInputConnection.getComposingSpanEnd(buffer)
        return if (start >= 0 && end > start) SourceRange(start, end) else null
    }

    private inline fun mutate(block: () -> Unit) {
        mutating = true
        try {
            block()
        } finally {
            mutating = false
        }
    }

    private fun captureScrollAnchor(): Pair<Int, Int>? {
        val activeLayout = layout ?: return null
        if (activeLayout.lineCount <= 0) return null
        val line = activeLayout.getLineForVertical((scrollY - totalPaddingTop).coerceAtLeast(0))
            .coerceIn(0, activeLayout.lineCount - 1)
        return activeLayout.getLineStart(line) to activeLayout.getLineTop(line)
    }

    private fun compensateScrollAnchor(anchor: Pair<Int, Int>): Boolean {
        if (scrollbarDragging || scrollY == 0) return false
        val activeLayout = layout ?: return false
        if (activeLayout.lineCount <= 0) return false
        val newLine = activeLayout.getLineForOffset(anchor.first.coerceIn(0, length()))
            .coerceIn(0, activeLayout.lineCount - 1)
        val deltaY = activeLayout.getLineTop(newLine) - anchor.second
        if (deltaY == 0) return false
        val maximum = rawMaxScroll(activeLayout)
        val targetY = (scrollY + deltaY).coerceIn(0, maximum)
        val appliedDelta = targetY - scrollY
        if (appliedDelta == 0) return false
        if (!overScroller.isFinished) {
            flingAnchorOffsetPx += appliedDelta
        }
        compensatingScroll = true
        try {
            scrollTo(scrollX, targetY)
        } finally {
            compensatingScroll = false
        }
        return true
    }

    private fun rawMaxScroll(activeLayout: Layout): Int =
        (activeLayout.height + totalPaddingTop + totalPaddingBottom - height).coerceAtLeast(0)

    private fun viewport(): Pair<Int, Int>? {
        val activeLayout = layout ?: return null
        if (activeLayout.lineCount <= 0) return null
        val localY = EditorFastScrollPolicy.viewportLocalY(scrollY, totalPaddingTop)
        val line = activeLayout.getLineForVertical(localY).coerceIn(0, activeLayout.lineCount - 1)
        return activeLayout.getLineStart(line) to
            EditorFastScrollPolicy.viewportInlinePx(localY, activeLayout.getLineTop(line))
    }

    private fun restoreViewport(anchor: Pair<Int, Int>) {
        abortFling()
        val activeLayout = layout ?: return
        if (activeLayout.lineCount <= 0) return
        val line = activeLayout.getLineForOffset(anchor.first.coerceIn(0, length()))
            .coerceIn(0, activeLayout.lineCount - 1)
        val maximum = rawMaxScroll(activeLayout)
        scrollTo(
            0,
            EditorFastScrollPolicy.restoreScrollY(
                anchorStart = anchor.first,
                anchorInlinePx = anchor.second,
                lineTopPx = activeLayout.getLineTop(line),
                totalPaddingTopPx = totalPaddingTop,
                maxScrollY = maximum,
            ),
        )
        reportViewport()
    }

    private fun reportViewport() {
        if (initialAnchor == null) viewport()?.let { onViewport(it.first, it.second) }
    }

    override fun onDraw(canvas: Canvas) {
        val activeLayout = layout
        if (!heavyMode && activeLayout != null && text is Spanned) {
            val clipTopY = (scrollY - totalPaddingTop).coerceAtLeast(0)
            val clipBottomY = (clipTopY + height).coerceAtLeast(clipTopY)
            drawInlineBackgrounds(
                canvas = canvas,
                layout = activeLayout,
                text = text,
                totalPaddingLeft = totalPaddingLeft,
                totalPaddingTop = totalPaddingTop,
                clipTopY = clipTopY,
                clipBottomY = clipBottomY,
                scratchPaint = scratchPaint,
                scratchPath = scratchPath,
                scratchRect = scratchRect,
                bgPaint = bgPaint,
            )
        }
        super.onDraw(canvas)
    }

    override fun scrollTo(x: Int, y: Int) {
        if (!advancingFling && !compensatingScroll) abortFling()
        super.scrollTo(x, y)
    }

    override fun computeScroll() {
        if (overScroller.computeScrollOffset()) {
            val activeLayout = layout
            val maxScroll = if (activeLayout != null) rawMaxScroll(activeLayout) else 0
            val desiredY = overScroller.currY + flingAnchorOffsetPx
            val nextY = desiredY.coerceIn(0, maxScroll)
            if (nextY != scrollY) {
                advancingFling = true
                try {
                    scrollTo(scrollX, nextY)
                } finally {
                    advancingFling = false
                }
            }
            if (nextY != desiredY || overScroller.isFinished) {
                if (nextY != desiredY) overScroller.abortAnimation()
                flingAnchorOffsetPx = 0
            } else {
                postInvalidateOnAnimation()
            }
        } else {
            flingAnchorOffsetPx = 0
            super.computeScroll()
        }
    }

    override fun onDetachedFromWindow() {
        abortFling()
        velocityTracker?.recycle()
        velocityTracker = null
        setScrollbarActive(false)
        super.onDetachedFromWindow()
    }

    private fun setScrollbarActive(active: Boolean) {
        if (scrollbarAppliedActive == active) return
        val baseColor = palette?.mutedArgb ?: currentTextColor
        applyHortusVerticalScrollbar(this, baseColor, displayDensity, active = active)
        scrollbarAppliedColor = baseColor
        scrollbarAppliedDensity = displayDensity
        scrollbarAppliedActive = active
        awakenScrollBars()
        invalidate()
    }

    private fun currentScrollbarMetrics(maxScrollY: Int): ScrollbarMetrics {
        if (maxScrollY <= 0 || height <= 0) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
        val stable = resolveStableScrollMetrics()
        val extent = super.computeVerticalScrollExtent().coerceAtLeast(1)
        val vertPadPx = SCROLLBAR_VERTICAL_PADDING_DP * displayDensity
        val minThumbPx = SCROLLBAR_MIN_THUMB_HEIGHT_DP * displayDensity
        return computeScrollbarMetrics(
            viewportSizePx = height.toFloat(),
            contentSizePx = maxOf(stable.range, extent + maxScrollY).toFloat(),
            scrollOffsetPx = stable.offset.toFloat(),
            minThumbSizePx = minThumbPx,
            verticalPaddingPx = vertPadPx,
        )
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val activeLayout = layout
        val maxScroll = if (activeLayout != null) rawMaxScroll(activeLayout) else 0
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (isFlingRunning()) abortFling()
                touchActive = true
                revealCaretOnNextPreDraw = false
                parent?.requestDisallowInterceptTouchEvent(true)
                touch = event.x to event.y
                touchStart = event.eventTime
                downScrollY = scrollY
                touchMovedPastSlop = false
                selectionAtDown = selection()
                selectionChangedDuringDrag = false
                touchedReplacement = null
                if (EditorFastScrollPolicy.isInRightEdgeHotZone(event.x, width, displayDensity, maxScroll)) {
                    val metrics = currentScrollbarMetrics(maxScroll)
                    val vertPadPx = SCROLLBAR_VERTICAL_PADDING_DP * displayDensity
                    val hitSlopPx = SCROLLBAR_THUMB_HIT_SLOP_DP * displayDensity
                    val dragStart = EditorFastScrollPolicy.beginScrollbarDrag(
                        pointerYPx = event.y,
                        metrics = metrics,
                        verticalPaddingPx = vertPadPx,
                        thumbHitSlopPx = hitSlopPx,
                        currentScrollY = scrollY,
                        maxScrollY = maxScroll,
                    )
                    if (dragStart != null) {
                        scrollbarDragging = true
                        scrollbarGrabOffsetPx = dragStart.grabOffsetPx
                        scrollbarMaxThumbOffsetPx = metrics.maxThumbOffsetPx
                        setScrollbarActive(true)
                        if (!dragStart.onThumb) {
                            scrollTo(scrollX, dragStart.initialScrollY)
                        }
                        return true
                    }
                }
                touchedReplacement = replacementAt(event.x, event.y)
                velocityTracker?.clear() ?: run { velocityTracker = VelocityTracker.obtain() }
                velocityTracker?.addMovement(event)
            }
            MotionEvent.ACTION_MOVE -> {
                if (scrollbarDragging) {
                    val targetY = EditorFastScrollPolicy.mapScrollbarDragScrollY(
                        pointerYPx = event.y,
                        grabOffsetPx = scrollbarGrabOffsetPx,
                        verticalPaddingPx = SCROLLBAR_VERTICAL_PADDING_DP * displayDensity,
                        maxThumbOffsetPx = scrollbarMaxThumbOffsetPx,
                        maxScrollY = maxScroll,
                    )
                    if (targetY != scrollY) scrollTo(scrollX, targetY)
                    awakenScrollBars()
                    return true
                }
                touchActive = true
                parent?.requestDisallowInterceptTouchEvent(true)
                if (abs(event.y - touch.second) >= viewConfig.scaledTouchSlop) {
                    touchMovedPastSlop = true
                }
                velocityTracker?.addMovement(event)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                if (scrollbarDragging) {
                    if (event.actionMasked == MotionEvent.ACTION_UP) {
                        val targetY = EditorFastScrollPolicy.mapScrollbarDragScrollY(
                            pointerYPx = event.y,
                            grabOffsetPx = scrollbarGrabOffsetPx,
                            verticalPaddingPx = SCROLLBAR_VERTICAL_PADDING_DP * displayDensity,
                            maxThumbOffsetPx = scrollbarMaxThumbOffsetPx,
                            maxScrollY = maxScroll,
                        )
                        if (targetY != scrollY) scrollTo(scrollX, targetY)
                    }
                    scrollbarDragging = false
                    setScrollbarActive(false)
                    touchActive = false
                    parent?.requestDisallowInterceptTouchEvent(false)
                    return true
                }
                touchActive = false
                parent?.requestDisallowInterceptTouchEvent(false)
                velocityTracker?.addMovement(event)
            }
        }
        val isTapCandidate = event.actionMasked == MotionEvent.ACTION_UP &&
            event.eventTime - touchStart < ViewConfiguration.getLongPressTimeout() &&
            composition() == null && !hasSelection() &&
            abs(event.x - touch.first) + abs(event.y - touch.second) < 12 * resources.displayMetrics.density
        if (isTapCandidate) {
            val hit = touchedReplacement
            touchedReplacement = null
            if (hit is TaskCheckboxSpan && text.getSpanStart(hit) >= 0) {
                velocityTracker?.recycle()
                velocityTracker = null
                val start = text.getSpanStart(hit)
                val mark = text.indexOf('[', start) + 1
                cancelNativeTouch(event)
                replace(SourceRange(mark, mark + 1), if (hit.checked) " " else "x", selection())
                performClick()
                return true
            }
            if (hit is MediaSpan && hit.preview is EditorPreview.Table && !sourceMode && text.getSpanStart(hit) >= 0) {
                velocityTracker?.recycle()
                velocityTracker = null
                cancelNativeTouch(event)
                onOpenTable(hit.preview)
                performClick()
                return true
            }
            if ((hit is MediaSpan || hit is FrontmatterSummarySpan) && text.getSpanStart(hit) >= 0) {
                velocityTracker?.recycle()
                velocityTracker = null
                val start = text.getSpanStart(hit)
                cancelNativeTouch(event)
                setSelection(start)
                publish()
                doOnPreDraw { forceBringPointIntoView(start) }
                performClick()
                return true
            }
        }
        val handled = super.onTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_MOVE && selection() != selectionAtDown) {
            selectionChangedDuringDrag = true
        }
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            val tracker = velocityTracker
            velocityTracker = null
            if (tracker != null) {
                tracker.computeCurrentVelocity(1000, viewConfig.scaledMaximumFlingVelocity.toFloat())
                val startVelocityY = EditorFastScrollPolicy.computeFlingVelocityY(
                    pointerVelocityYPxPerSec = tracker.yVelocity.roundToInt(),
                    minFlingVelocity = viewConfig.scaledMinimumFlingVelocity,
                    maxFlingVelocity = viewConfig.scaledMaximumFlingVelocity,
                    scrolledVertically = touchMovedPastSlop && abs(scrollY - downScrollY) > 0,
                    isScrollbarDragging = scrollbarDragging,
                    isSelectionDrag = selectionChangedDuringDrag,
                    maxScrollY = maxScroll,
                )
                tracker.recycle()
                if (startVelocityY != null) {
                    flingAnchorOffsetPx = 0
                    flingStartScrollY = scrollY
                    flingCount += 1L
                    overScroller.fling(0, scrollY, 0, startVelocityY, 0, 0, 0, maxScroll)
                    postInvalidateOnAnimation()
                }
            }
        } else if (event.actionMasked == MotionEvent.ACTION_CANCEL) {
            velocityTracker?.recycle()
            velocityTracker = null
        }
        return handled
    }

    private fun cancelNativeTouch(event: MotionEvent) {
        val cancel = MotionEvent.obtain(event)
        cancel.action = MotionEvent.ACTION_CANCEL
        try {
            super.onTouchEvent(cancel)
        } finally {
            cancel.recycle()
        }
    }

    private fun replacementAt(x: Float, y: Float): EditorSpan? {
        val layout = layout ?: return null
        val localX = x - totalPaddingLeft + scrollX
        val localY = (y - totalPaddingTop + scrollY).toInt()
        if (localY !in 0 until layout.height) return null
        val line = layout.getLineForVertical(localY)
        val start = layout.getLineStart(line)
        val end = layout.getLineEnd(line)
        return text.getSpans(start, end, EditorSpan::class.java).firstOrNull { span ->
            if (span !is TaskCheckboxSpan && span !is MediaSpan && span !is FrontmatterSummarySpan) {
                return@firstOrNull false
            }
            val spanStart = text.getSpanStart(span)
            val spanEnd = text.getSpanEnd(span)
            if (spanStart !in start until end) return@firstOrNull false
            val left = layout.getPrimaryHorizontal(spanStart)
            val right = if (span is TaskCheckboxSpan || span is FrontmatterSummarySpan ||
                (span is MediaSpan && span.preview.block)
            ) {
                left + span.getSize(paint, text, spanStart, spanEnd, null)
            } else if (spanEnd < end) layout.getPrimaryHorizontal(spanEnd) else layout.getLineRight(line)
            localX in minOf(left, right)..maxOf(left, right)
        }
    }
}
