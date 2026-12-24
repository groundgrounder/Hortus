// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.ui

import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.view.View
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.SuspendingPointerInputModifierNode
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.node.DelegatingNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.ModifierNodeElement
import androidx.compose.ui.platform.InspectorInfo
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.roundToInt

internal const val SCROLLBAR_VERTICAL_PADDING_DP = 4f
internal const val SCROLLBAR_MIN_THUMB_HEIGHT_DP = 32f
internal const val SCROLLBAR_TOUCH_TARGET_WIDTH_DP = 20f
internal const val SCROLLBAR_THUMB_HIT_SLOP_DP = 8f

private const val DEFAULT_RESTING_ALPHA = 0.24f
private const val DEFAULT_ACTIVE_ALPHA = 0.54f
private const val DEFAULT_IDLE_DELAY_MS = 1_200L
private const val NATIVE_THUMB_ALPHA = 0.28f
private const val OVERFLOW_EPSILON_PX = 1f
private val DEFAULT_RESTING_WIDTH = 3.dp
private val DEFAULT_ACTIVE_WIDTH = 4.5.dp
private val DEFAULT_END_INSET = 3.dp
private val DEFAULT_VERTICAL_PADDING = SCROLLBAR_VERTICAL_PADDING_DP.dp
private val DEFAULT_MIN_THUMB_HEIGHT = SCROLLBAR_MIN_THUMB_HEIGHT_DP.dp
private val DEFAULT_TOUCH_TARGET_WIDTH = SCROLLBAR_TOUCH_TARGET_WIDTH_DP.dp
private val DEFAULT_THUMB_HIT_SLOP = SCROLLBAR_THUMB_HIT_SLOP_DP.dp

/** 垂直滚动条几何结果：供绘制、热区命中与纯 JVM 单测共用。 */
internal data class ScrollbarMetrics(
    val visible: Boolean,
    val thumbHeightPx: Float,
    val thumbOffsetPx: Float,
    val maxThumbOffsetPx: Float,
    val scrollFraction: Float,
)

internal data class LazyListEstimation(
    val averageItemSizePx: Float,
    val estimatedContentSizePx: Float,
    val estimatedScrollOffsetPx: Float,
    val canInferOverflow: Boolean,
)

internal data class LazyScrollTarget(val itemIndex: Int, val itemOffsetPx: Int)

internal fun computeScrollbarMetrics(
    viewportSizePx: Float,
    contentSizePx: Float,
    scrollOffsetPx: Float,
    minThumbSizePx: Float,
    verticalPaddingPx: Float = 0f,
): ScrollbarMetrics {
    val trackLength = (viewportSizePx - verticalPaddingPx * 2f).coerceAtLeast(0f)
    if (viewportSizePx <= 0f || contentSizePx <= viewportSizePx + OVERFLOW_EPSILON_PX || trackLength <= 0f) {
        return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }
    val maxScroll = (contentSizePx - viewportSizePx).coerceAtLeast(0f)
    val fraction = if (maxScroll > 0f) (scrollOffsetPx / maxScroll).coerceIn(0f, 1f) else 0f
    val thumbHeight = (trackLength * (viewportSizePx / contentSizePx))
        .coerceIn(minThumbSizePx.coerceIn(0f, trackLength), trackLength)
    val maxThumbOffset = (trackLength - thumbHeight).coerceAtLeast(0f)
    return ScrollbarMetrics(true, thumbHeight, maxThumbOffset * fraction, maxThumbOffset, fraction)
}

internal fun computePointerScrollFraction(
    pointerYPx: Float,
    grabOffsetPx: Float,
    verticalPaddingPx: Float,
    maxThumbOffsetPx: Float,
): Float = if (maxThumbOffsetPx <= 0f) 0f
else ((pointerYPx - verticalPaddingPx - grabOffsetPx) / maxThumbOffsetPx).coerceIn(0f, 1f)

internal fun estimateLazyListMetrics(
    totalItemsCount: Int,
    firstVisibleIndex: Int,
    firstVisibleScrollOffsetPx: Int,
    visibleItemSizesPx: List<Int>,
    itemSpacingPx: Float,
    viewportSizePx: Float,
    beforeContentPaddingPx: Float,
    afterContentPaddingPx: Float,
    lastVisibleItemIndex: Int,
    lastVisibleItemBottomPx: Float,
    canScrollForward: Boolean,
    canScrollBackward: Boolean,
    ignoreAfterPadding: Boolean = false,
): LazyListEstimation = estimateLazyListMetrics(
    totalItemsCount, firstVisibleIndex, firstVisibleScrollOffsetPx, visibleItemSizesPx.size,
    visibleItemSizesPx.sum(), itemSpacingPx, viewportSizePx, beforeContentPaddingPx, afterContentPaddingPx,
    lastVisibleItemIndex, lastVisibleItemBottomPx, canScrollForward, canScrollBackward, ignoreAfterPadding,
)

internal fun estimateLazyListMetrics(
    totalItemsCount: Int,
    firstVisibleIndex: Int,
    firstVisibleScrollOffsetPx: Int,
    visibleItemCount: Int,
    visibleItemsTotalSizePx: Int,
    itemSpacingPx: Float,
    viewportSizePx: Float,
    beforeContentPaddingPx: Float,
    afterContentPaddingPx: Float,
    lastVisibleItemIndex: Int,
    lastVisibleItemBottomPx: Float,
    canScrollForward: Boolean,
    canScrollBackward: Boolean,
    ignoreAfterPadding: Boolean = false,
): LazyListEstimation {
    if (totalItemsCount <= 0 || visibleItemCount <= 0 || viewportSizePx <= 0f) {
        return LazyListEstimation(0f, 0f, 0f, canInferOverflow = false)
    }
    val visibleTotal = visibleItemsTotalSizePx.toFloat()
    val avgItemSize = (visibleTotal / visibleItemCount).coerceAtLeast(1f)
    val safeSpacing = itemSpacingPx.coerceAtLeast(0f)
    val safeBefore = beforeContentPaddingPx.coerceAtLeast(0f)
    val effectiveAfter = if (ignoreAfterPadding) 0f else afterContentPaddingPx.coerceAtLeast(0f)
    val contentSize = (visibleTotal + (totalItemsCount - visibleItemCount).coerceAtLeast(0) * avgItemSize +
        safeSpacing * (totalItemsCount - 1).coerceAtLeast(0) + safeBefore + effectiveAfter).coerceAtLeast(0f)
    val maxScroll = (contentSize - viewportSizePx).coerceAtLeast(0f)
    val atTop = firstVisibleIndex <= 0 && firstVisibleScrollOffsetPx <= 0 && !canScrollBackward
    val atBottom = lastVisibleItemIndex >= totalItemsCount - 1 &&
        (if (ignoreAfterPadding) lastVisibleItemBottomPx <= viewportSizePx + OVERFLOW_EPSILON_PX else !canScrollForward)
    val scrollOffset = when {
        maxScroll <= 0f || atTop -> 0f
        atBottom -> maxScroll
        else -> {
            val raw = safeBefore + firstVisibleIndex.coerceAtLeast(0) * (avgItemSize + safeSpacing) +
                firstVisibleScrollOffsetPx.coerceAtLeast(0)
            // 尚未到达真实底部时钳制在略小于 maxScroll 的位置，避免变高块导致滑块提前触底。
            val upper = if (lastVisibleItemIndex < totalItemsCount - 1 || canScrollForward) {
                (maxScroll * 0.995f).coerceAtLeast(0f)
            } else maxScroll
            raw.coerceIn(0f, upper)
        }
    }
    return LazyListEstimation(avgItemSize, contentSize, scrollOffset, canInferOverflow = true)
}

internal fun computeLazyScrollTarget(
    fraction: Float,
    totalItemsCount: Int,
    averageItemSizePx: Float,
    itemSpacingPx: Float,
    viewportSizePx: Float,
    beforeContentPaddingPx: Float,
    afterContentPaddingPx: Float,
    ignoreAfterPadding: Boolean = false,
): LazyScrollTarget {
    val clamped = fraction.coerceIn(0f, 1f)
    if (totalItemsCount <= 0 || clamped <= 0f) return LazyScrollTarget(0, 0)
    val safeAvg = averageItemSizePx.coerceAtLeast(1f)
    val safeSpacing = itemSpacingPx.coerceAtLeast(0f)
    val safeBefore = beforeContentPaddingPx.coerceAtLeast(0f)
    val safeAfter = if (ignoreAfterPadding) 0f else afterContentPaddingPx.coerceAtLeast(0f)
    val content = safeBefore + totalItemsCount * safeAvg + (totalItemsCount - 1).coerceAtLeast(0) * safeSpacing + safeAfter
    val maxScroll = (content - viewportSizePx.coerceAtLeast(0f)).coerceAtLeast(0f)
    if (maxScroll <= 0f) return LazyScrollTarget(0, 0)
    val targetPx = (clamped * maxScroll - safeBefore).coerceAtLeast(0f)
    val stride = (safeAvg + safeSpacing).coerceAtLeast(1f)
    val index = (targetPx / stride).toInt().coerceIn(0, totalItemsCount - 1)
    return LazyScrollTarget(index, (targetPx - index * stride).roundToInt().coerceAtLeast(0))
}

private data class ScrollbarStyle(
    val color: Color,
    val restingWidth: Dp,
    val activeWidth: Dp,
    val endInset: Dp,
    val verticalPadding: Dp,
    val minThumbHeight: Dp,
    val touchTargetWidth: Dp,
    val idleDelayMs: Long,
)

private interface ScrollbarSource {
    val scrollState: ScrollableState
    fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics
    suspend fun scrollToFraction(fraction: Float)
}

private data class LazyListScrollbarSource(val state: LazyListState, val ignoreAfterPadding: Boolean) : ScrollbarSource {
    override val scrollState: ScrollableState get() = state

    private fun estimate(): LazyListEstimation {
        val info = state.layoutInfo
        val visible = info.visibleItemsInfo
        var visibleTotal = 0
        for (item in visible) visibleTotal += item.size
        val last = visible.lastOrNull()
        val lastBottom = if (last != null) (last.offset + last.size - info.viewportStartOffset).toFloat() else 0f
        return estimateLazyListMetrics(
            info.totalItemsCount, state.firstVisibleItemIndex, state.firstVisibleItemScrollOffset,
            visible.size, visibleTotal, info.mainAxisItemSpacing.toFloat(), info.viewportSize.height.toFloat(),
            info.beforeContentPadding.toFloat(), info.afterContentPadding.toFloat(), last?.index ?: 0,
            lastBottom, state.canScrollForward, state.canScrollBackward, ignoreAfterPadding,
        )
    }

    override fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics {
        val est = estimate()
        if (!est.canInferOverflow) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
        return computeScrollbarMetrics(
            state.layoutInfo.viewportSize.height.toFloat(), est.estimatedContentSizePx,
            est.estimatedScrollOffsetPx, minThumbSizePx, verticalPaddingPx,
        )
    }

    override suspend fun scrollToFraction(fraction: Float) {
        val info = state.layoutInfo
        val est = estimate()
        if (info.totalItemsCount <= 0 || !est.canInferOverflow) return
        if (fraction >= 0.999f && !ignoreAfterPadding) {
            val lastIdx = info.totalItemsCount - 1
            val lastSize = info.visibleItemsInfo.lastOrNull { it.index == lastIdx }?.size
                ?: est.averageItemSizePx.roundToInt().coerceAtLeast(1)
            state.scrollToItem(lastIdx, lastSize + info.afterContentPadding)
        } else {
            val target = computeLazyScrollTarget(
                fraction, info.totalItemsCount, est.averageItemSizePx, info.mainAxisItemSpacing.toFloat(),
                info.viewportSize.height.toFloat(), info.beforeContentPadding.toFloat(),
                info.afterContentPadding.toFloat(), ignoreAfterPadding,
            )
            state.scrollToItem(target.itemIndex, target.itemOffsetPx)
        }
    }
}

private data class ScrollStateScrollbarSource(val state: ScrollState) : ScrollbarSource {
    override val scrollState: ScrollableState get() = state

    override fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics {
        val max = state.maxValue
        val viewport = state.viewportSize
        if (max !in 1 until Int.MAX_VALUE || viewport <= 0) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
        return computeScrollbarMetrics(
            viewport.toFloat(), (viewport + max).toFloat(), state.value.toFloat(), minThumbSizePx, verticalPaddingPx,
        )
    }

    override suspend fun scrollToFraction(fraction: Float) {
        val max = state.maxValue
        if (max in 1 until Int.MAX_VALUE) state.scrollTo((fraction.coerceIn(0f, 1f) * max).roundToInt().coerceIn(0, max))
    }
}

private data class VerticalScrollbarElement(
    val source: ScrollbarSource,
    val style: ScrollbarStyle,
) : ModifierNodeElement<VerticalScrollbarNode>() {
    override fun create() = VerticalScrollbarNode(source, style)
    override fun update(node: VerticalScrollbarNode) = node.update(source, style)
    override fun InspectorInfo.inspectableProperties() { name = "verticalScrollbar" }
}

private class VerticalScrollbarNode(
    private var source: ScrollbarSource,
    private var style: ScrollbarStyle,
) : DelegatingNode(), DrawModifierNode {
    private val widthAnim = Animatable(style.restingWidth.value)
    private val alphaAnim = Animatable(DEFAULT_RESTING_ALPHA)
    private val dragChannel = Channel<Float>(Channel.CONFLATED)
    private var dragging = false
    private var recentlyScrolling = false
    private var observerJob: Job? = null
    private var dragJob: Job? = null
    private var animJob: Job? = null

    init {
        delegate(SuspendingPointerInputModifierNode {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                val vertPad = style.verticalPadding.toPx()
                val minThumb = style.minThumbHeight.toPx()
                val start = source.metrics(minThumb, vertPad)
                if (!start.visible || down.position.x < size.width - style.touchTargetWidth.toPx()) return@awaitEachGesture
                val thumbTop = vertPad + start.thumbOffsetPx
                val slopPx = DEFAULT_THUMB_HIT_SLOP.toPx()
                val onThumb = down.position.y in (thumbTop - slopPx)..(thumbTop + start.thumbHeightPx + slopPx)
                val grabOffset = if (onThumb) down.position.y - thumbTop else start.thumbHeightPx / 2f
                var isDragging = false
                var totalDx = 0f
                var totalDy = 0f
                try {
                    while (true) {
                        val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) break
                        val delta = change.positionChange()
                        totalDx += delta.x
                        totalDy += delta.y
                        if (!isDragging) {
                            val touchSlop = viewConfiguration.touchSlop
                            if (abs(totalDy) >= touchSlop && abs(totalDy) >= abs(totalDx)) {
                                isDragging = true
                                setDragging(true)
                            } else if (abs(totalDx) >= touchSlop && abs(totalDx) > abs(totalDy)) break
                        }
                        if (isDragging) {
                            change.consume()
                            val latest = source.metrics(minThumb, vertPad)
                            if (latest.visible && latest.maxThumbOffsetPx > 0f) {
                                dragChannel.trySend(computePointerScrollFraction(change.position.y, grabOffset, vertPad, latest.maxThumbOffsetPx))
                            }
                        }
                    }
                } finally {
                    if (isDragging) setDragging(false)
                }
            }
        })
    }

    override fun onAttach() = startObservers()

    override fun onDetach() {
        dragging = false
        recentlyScrolling = false
        observerJob = null
        dragJob = null
        animJob = null
    }

    fun update(nextSource: ScrollbarSource, nextStyle: ScrollbarStyle) {
        val restart = source.scrollState !== nextSource.scrollState || style.idleDelayMs != nextStyle.idleDelayMs
        val widthChanged = style.restingWidth != nextStyle.restingWidth || style.activeWidth != nextStyle.activeWidth
        source = nextSource
        style = nextStyle
        if (isAttached) {
            if (restart) startObservers()
            if (widthChanged) animateVisualState()
        }
    }

    private fun startObservers() {
        observerJob?.cancel()
        dragJob?.cancel()
        observerJob = coroutineScope.launch {
            snapshotFlow { source.scrollState.isScrollInProgress }.distinctUntilChanged().collectLatest { scrolling ->
                if (scrolling) {
                    recentlyScrolling = true
                    animateVisualState()
                } else if (recentlyScrolling) {
                    delay(style.idleDelayMs)
                    recentlyScrolling = false
                    animateVisualState()
                }
            }
        }
        dragJob = coroutineScope.launch {
            dragChannel.receiveAsFlow().collect { source.scrollToFraction(it) }
        }
    }

    private fun setDragging(value: Boolean) {
        if (dragging == value) return
        dragging = value
        if (isAttached) animateVisualState()
    }

    private fun animateVisualState() {
        val active = dragging || recentlyScrolling
        animJob?.cancel()
        animJob = coroutineScope.launch {
            launch { widthAnim.animateTo(if (active) style.activeWidth.value else style.restingWidth.value, tween(if (active) 120 else 220)) }
            launch { alphaAnim.animateTo(if (active) DEFAULT_ACTIVE_ALPHA else DEFAULT_RESTING_ALPHA, tween(if (active) 120 else 240)) }
        }
    }

    override fun ContentDrawScope.draw() {
        drawContent()
        val vertPad = style.verticalPadding.toPx()
        val metrics = source.metrics(style.minThumbHeight.toPx(), vertPad)
        if (!metrics.visible || metrics.thumbHeightPx <= 0f) return
        val thumbWidth = widthAnim.value.dp.toPx()
        val left = (size.width - style.endInset.toPx() - thumbWidth).coerceAtLeast(0f)
        drawRoundRect(
            color = style.color.copy(alpha = alphaAnim.value),
            topLeft = Offset(left, vertPad + metrics.thumbOffsetPx),
            size = Size(thumbWidth, metrics.thumbHeightPx),
            cornerRadius = CornerRadius(thumbWidth / 2f, thumbWidth / 2f),
        )
    }
}

/** 为 [LazyListState] 叠加右缘垂直胶囊滚动条，滚动期仅触发绘制阶段更新而零重组。 */
@Composable
internal fun Modifier.verticalScrollbar(
    state: LazyListState,
    ignoreAfterPadding: Boolean = false,
    restingWidth: Dp = DEFAULT_RESTING_WIDTH,
    activeWidth: Dp = DEFAULT_ACTIVE_WIDTH,
    endInset: Dp = DEFAULT_END_INSET,
    verticalPadding: Dp = DEFAULT_VERTICAL_PADDING,
    minThumbHeight: Dp = DEFAULT_MIN_THUMB_HEIGHT,
    touchTargetWidth: Dp = DEFAULT_TOUCH_TARGET_WIDTH,
    idleDelayMs: Long = DEFAULT_IDLE_DELAY_MS,
): Modifier = this then VerticalScrollbarElement(
    LazyListScrollbarSource(state, ignoreAfterPadding),
    ScrollbarStyle(MaterialTheme.colorScheme.onSurfaceVariant, restingWidth, activeWidth, endInset, verticalPadding, minThumbHeight, touchTargetWidth, idleDelayMs),
)

/** 为 [ScrollState] 叠加与 [LazyListState] 共用核心的右缘垂直滚动条。 */
@Composable
internal fun Modifier.verticalScrollbar(
    state: ScrollState,
    restingWidth: Dp = DEFAULT_RESTING_WIDTH,
    activeWidth: Dp = DEFAULT_ACTIVE_WIDTH,
    endInset: Dp = DEFAULT_END_INSET,
    verticalPadding: Dp = DEFAULT_VERTICAL_PADDING,
    minThumbHeight: Dp = DEFAULT_MIN_THUMB_HEIGHT,
    touchTargetWidth: Dp = DEFAULT_TOUCH_TARGET_WIDTH,
    idleDelayMs: Long = DEFAULT_IDLE_DELAY_MS,
): Modifier = this then VerticalScrollbarElement(
    ScrollStateScrollbarSource(state),
    ScrollbarStyle(MaterialTheme.colorScheme.onSurfaceVariant, restingWidth, activeWidth, endInset, verticalPadding, minThumbHeight, touchTargetWidth, idleDelayMs),
)

/** 为原生 `EditText` / `ScrollView` 应用与 Compose 一致的细圆角垂直滚动条。 */
internal fun applyHortusVerticalScrollbar(
    view: View,
    baseColorArgb: Int,
    density: Float,
    active: Boolean = false,
) {
    val safeDensity = density.coerceAtLeast(1f)
    val widthDp = if (active) DEFAULT_ACTIVE_WIDTH.value else DEFAULT_RESTING_WIDTH.value
    val alphaFactor = if (active) DEFAULT_ACTIVE_ALPHA else NATIVE_THUMB_ALPHA
    val thumbWidthPx = (widthDp * safeDensity).roundToInt().coerceAtLeast(2)
    val endInsetPx = (DEFAULT_END_INSET.value * safeDensity).roundToInt().coerceAtLeast(1)
    val verticalInsetPx = (DEFAULT_VERTICAL_PADDING.value * safeDensity).roundToInt().coerceAtLeast(1)
    val thumbColor = android.graphics.Color.argb(
        (alphaFactor * 255f).roundToInt().coerceIn(0, 255),
        android.graphics.Color.red(baseColorArgb),
        android.graphics.Color.green(baseColorArgb),
        android.graphics.Color.blue(baseColorArgb),
    )
    val pill = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = thumbWidthPx / 2f
        setColor(thumbColor)
        setSize(thumbWidthPx, thumbWidthPx * 6)
    }
    view.isVerticalScrollBarEnabled = true
    view.isScrollbarFadingEnabled = false
    view.scrollBarStyle = View.SCROLLBARS_INSIDE_OVERLAY
    view.scrollBarSize = thumbWidthPx + endInsetPx
    view.verticalScrollbarThumbDrawable = InsetDrawable(pill, 0, verticalInsetPx, endInsetPx, verticalInsetPx)
    view.verticalScrollbarTrackDrawable = null
}
