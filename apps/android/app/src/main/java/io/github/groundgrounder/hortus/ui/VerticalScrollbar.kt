// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.ui

import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.view.View
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.receiveAsFlow
import kotlin.math.abs
import kotlin.math.roundToInt

private const val DEFAULT_RESTING_ALPHA = 0.24f
private const val DEFAULT_ACTIVE_ALPHA = 0.54f
private const val DEFAULT_IDLE_DELAY_MS = 1_200L
private const val NATIVE_THUMB_ALPHA = 0.28f
private val DEFAULT_RESTING_WIDTH = 3.dp
private val DEFAULT_ACTIVE_WIDTH = 4.5.dp
private val DEFAULT_END_INSET = 3.dp
private val DEFAULT_VERTICAL_PADDING = 4.dp
private val DEFAULT_MIN_THUMB_HEIGHT = 32.dp
private val DEFAULT_TOUCH_TARGET_WIDTH = 20.dp
private val DEFAULT_THUMB_HIT_SLOP = 8.dp
private const val OVERFLOW_EPSILON_PX = 1f

/**
 * 垂直滚动条几何结果：供绘制、热区命中与纯 JVM 单测共用。
 */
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

internal data class LazyScrollTarget(
    val itemIndex: Int,
    val itemOffsetPx: Int,
)

internal fun computeScrollbarMetrics(
    viewportSizePx: Float,
    contentSizePx: Float,
    scrollOffsetPx: Float,
    minThumbSizePx: Float,
    verticalPaddingPx: Float = 0f,
): ScrollbarMetrics {
    if (viewportSizePx <= 0f || contentSizePx <= viewportSizePx + OVERFLOW_EPSILON_PX) {
        return ScrollbarMetrics(
            visible = false,
            thumbHeightPx = 0f,
            thumbOffsetPx = 0f,
            maxThumbOffsetPx = 0f,
            scrollFraction = 0f,
        )
    }
    val trackLength = (viewportSizePx - verticalPaddingPx * 2f).coerceAtLeast(0f)
    if (trackLength <= 0f) {
        return ScrollbarMetrics(
            visible = false,
            thumbHeightPx = 0f,
            thumbOffsetPx = 0f,
            maxThumbOffsetPx = 0f,
            scrollFraction = 0f,
        )
    }
    val maxScroll = (contentSizePx - viewportSizePx).coerceAtLeast(0f)
    val scrollFraction = if (maxScroll > 0f) (scrollOffsetPx / maxScroll).coerceIn(0f, 1f) else 0f
    val effectiveMinThumb = minThumbSizePx.coerceIn(0f, trackLength)
    val rawThumbHeight = trackLength * (viewportSizePx / contentSizePx)
    val thumbHeight = rawThumbHeight.coerceIn(effectiveMinThumb, trackLength)
    val maxThumbOffset = (trackLength - thumbHeight).coerceAtLeast(0f)
    val thumbOffset = maxThumbOffset * scrollFraction
    return ScrollbarMetrics(
        visible = true,
        thumbHeightPx = thumbHeight,
        thumbOffsetPx = thumbOffset,
        maxThumbOffsetPx = maxThumbOffset,
        scrollFraction = scrollFraction,
    )
}

internal fun computeDragScrollFraction(
    currentThumbOffsetPx: Float,
    deltaYPx: Float,
    maxThumbOffsetPx: Float,
): Float {
    if (maxThumbOffsetPx <= 0f) return 0f
    return ((currentThumbOffsetPx + deltaYPx) / maxThumbOffsetPx).coerceIn(0f, 1f)
}

internal fun computePointerScrollFraction(
    pointerYPx: Float,
    grabOffsetPx: Float,
    verticalPaddingPx: Float,
    maxThumbOffsetPx: Float,
): Float {
    if (maxThumbOffsetPx <= 0f) return 0f
    return ((pointerYPx - verticalPaddingPx - grabOffsetPx) / maxThumbOffsetPx).coerceIn(0f, 1f)
}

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
): LazyListEstimation {
    if (totalItemsCount <= 0 || visibleItemSizesPx.isEmpty() || viewportSizePx <= 0f) {
        return LazyListEstimation(0f, 0f, 0f, canInferOverflow = false)
    }
    val visibleTotal = visibleItemSizesPx.sum().toFloat()
    val visibleCount = visibleItemSizesPx.size
    val avgItemSize = (visibleTotal / visibleCount).coerceAtLeast(1f)
    val effectiveAfterPadding = if (ignoreAfterPadding) 0f else afterContentPaddingPx.coerceAtLeast(0f)
    val totalSpacing = itemSpacingPx.coerceAtLeast(0f) * (totalItemsCount - 1).coerceAtLeast(0)
    val unmeasuredCount = (totalItemsCount - visibleCount).coerceAtLeast(0)
    val estimatedContentSize = (
        visibleTotal +
            unmeasuredCount * avgItemSize +
            totalSpacing +
            beforeContentPaddingPx.coerceAtLeast(0f) +
            effectiveAfterPadding
        ).coerceAtLeast(0f)
    val maxScroll = (estimatedContentSize - viewportSizePx).coerceAtLeast(0f)
    val atTop = firstVisibleIndex <= 0 && firstVisibleScrollOffsetPx <= 0 && !canScrollBackward
    val atBottom = lastVisibleItemIndex >= totalItemsCount - 1 && (
        if (ignoreAfterPadding) lastVisibleItemBottomPx <= viewportSizePx + OVERFLOW_EPSILON_PX
        else !canScrollForward
        )
    val estimatedScrollOffset = when {
        maxScroll <= 0f || atTop -> 0f
        atBottom -> maxScroll
        else -> {
            val stride = avgItemSize + itemSpacingPx.coerceAtLeast(0f)
            val raw = beforeContentPaddingPx.coerceAtLeast(0f) +
                firstVisibleIndex.coerceAtLeast(0) * stride +
                firstVisibleScrollOffsetPx.coerceAtLeast(0)
            // 尚未到达真实底部时钳制在略小于 maxScroll 的位置，避免变高块导致滑块提前触底。
            val upper = if (lastVisibleItemIndex < totalItemsCount - 1 || canScrollForward) {
                (maxScroll * 0.995f).coerceAtLeast(0f)
            } else {
                maxScroll
            }
            raw.coerceIn(0f, upper)
        }
    }
    return LazyListEstimation(
        averageItemSizePx = avgItemSize,
        estimatedContentSizePx = estimatedContentSize,
        estimatedScrollOffsetPx = estimatedScrollOffset,
        canInferOverflow = true,
    )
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
    if (totalItemsCount <= 0) return LazyScrollTarget(0, 0)
    val clampedFraction = fraction.coerceIn(0f, 1f)
    if (clampedFraction <= 0f) return LazyScrollTarget(0, 0)

    val safeAvg = averageItemSizePx.coerceAtLeast(1f)
    val safeSpacing = itemSpacingPx.coerceAtLeast(0f)
    val safeBefore = beforeContentPaddingPx.coerceAtLeast(0f)
    val safeAfter = if (ignoreAfterPadding) 0f else afterContentPaddingPx.coerceAtLeast(0f)
    val estimatedContent = safeBefore +
        totalItemsCount * safeAvg +
        (totalItemsCount - 1).coerceAtLeast(0) * safeSpacing +
        safeAfter
    val maxScroll = (estimatedContent - viewportSizePx.coerceAtLeast(0f)).coerceAtLeast(0f)
    if (maxScroll <= 0f) return LazyScrollTarget(0, 0)

    val targetPx = (clampedFraction * maxScroll - safeBefore).coerceAtLeast(0f)
    val stride = (safeAvg + safeSpacing).coerceAtLeast(1f)
    val rawIndex = (targetPx / stride).toInt().coerceIn(0, totalItemsCount - 1)
    val rawOffset = (targetPx - rawIndex * stride).roundToInt().coerceAtLeast(0)
    return LazyScrollTarget(rawIndex, rawOffset)
}

/**
 * 为 [LazyListState] 叠加克制的右缘垂直圆角胶囊滚动条：
 * - 内容未溢出时完全隐藏；
 * - 静置宽 3 dp、低透明度常驻可见位置，滚动或拖拽时加宽至 4.5 dp；
 * - 右缘窄热区仅在发起纵向拖拽时消费事件，不影响普通点击、长按与横向滚动。
 */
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
): Modifier = composed {
    val density = LocalDensity.current
    val baseColor = MaterialTheme.colorScheme.onSurfaceVariant
    val verticalPaddingPx = with(density) { verticalPadding.toPx() }
    val minThumbHeightPx = with(density) { minThumbHeight.toPx() }
    val touchTargetPx = with(density) { touchTargetWidth.toPx() }
    val thumbHitSlopPx = with(density) { DEFAULT_THUMB_HIT_SLOP.toPx() }

    val layoutInfo = state.layoutInfo
    val visibleItems = layoutInfo.visibleItemsInfo
    val viewportSizePx = layoutInfo.viewportSize.height.toFloat()
    val lastVisible = visibleItems.lastOrNull()
    val lastVisibleBottomPx = if (lastVisible != null) {
        (lastVisible.offset + lastVisible.size - layoutInfo.viewportStartOffset).toFloat()
    } else {
        0f
    }
    val estimation = estimateLazyListMetrics(
        totalItemsCount = layoutInfo.totalItemsCount,
        firstVisibleIndex = state.firstVisibleItemIndex,
        firstVisibleScrollOffsetPx = state.firstVisibleItemScrollOffset,
        visibleItemSizesPx = visibleItems.map { it.size },
        itemSpacingPx = layoutInfo.mainAxisItemSpacing.toFloat(),
        viewportSizePx = viewportSizePx,
        beforeContentPaddingPx = layoutInfo.beforeContentPadding.toFloat(),
        afterContentPaddingPx = layoutInfo.afterContentPadding.toFloat(),
        lastVisibleItemIndex = lastVisible?.index ?: 0,
        lastVisibleItemBottomPx = lastVisibleBottomPx,
        canScrollForward = state.canScrollForward,
        canScrollBackward = state.canScrollBackward,
        ignoreAfterPadding = ignoreAfterPadding,
    )
    val metrics = if (estimation.canInferOverflow) {
        computeScrollbarMetrics(
            viewportSizePx = viewportSizePx,
            contentSizePx = estimation.estimatedContentSizePx,
            scrollOffsetPx = estimation.estimatedScrollOffsetPx,
            minThumbSizePx = minThumbHeightPx,
            verticalPaddingPx = verticalPaddingPx,
        )
    } else {
        ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }

    val currentMetrics by rememberUpdatedState(metrics)
    val currentEstimation by rememberUpdatedState(estimation)
    val currentLayoutInfo by rememberUpdatedState(layoutInfo)
    val dragChannel = remember(state) { Channel<Float>(Channel.CONFLATED) }

    LaunchedEffect(state, ignoreAfterPadding) {
        dragChannel.receiveAsFlow().collect { fraction ->
            val info = currentLayoutInfo
            val est = currentEstimation
            if (info.totalItemsCount <= 0 || !est.canInferOverflow) return@collect
            if (fraction >= 0.999f && !ignoreAfterPadding) {
                val lastIdx = info.totalItemsCount - 1
                val lastItemSize = info.visibleItemsInfo.lastOrNull { it.index == lastIdx }?.size
                    ?: est.averageItemSizePx.roundToInt().coerceAtLeast(1)
                state.scrollToItem(lastIdx, lastItemSize + info.afterContentPadding)
            } else {
                val target = computeLazyScrollTarget(
                    fraction = fraction,
                    totalItemsCount = info.totalItemsCount,
                    averageItemSizePx = est.averageItemSizePx,
                    itemSpacingPx = info.mainAxisItemSpacing.toFloat(),
                    viewportSizePx = info.viewportSize.height.toFloat(),
                    beforeContentPaddingPx = info.beforeContentPadding.toFloat(),
                    afterContentPaddingPx = info.afterContentPadding.toFloat(),
                    ignoreAfterPadding = ignoreAfterPadding,
                )
                state.scrollToItem(target.itemIndex, target.itemOffsetPx)
            }
        }
    }

    val visual = rememberScrollbarVisualState(
        state = state,
        restingWidth = restingWidth,
        activeWidth = activeWidth,
        idleDelayMs = idleDelayMs,
    )

    this
        .pointerInput(state, touchTargetPx, verticalPaddingPx, thumbHitSlopPx) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                val startMetrics = currentMetrics
                if (!startMetrics.visible || down.position.x < size.width - touchTargetPx) {
                    return@awaitEachGesture
                }
                val thumbTop = verticalPaddingPx + startMetrics.thumbOffsetPx
                val thumbBottom = thumbTop + startMetrics.thumbHeightPx
                val startedOnThumb = down.position.y in (thumbTop - thumbHitSlopPx)..(thumbBottom + thumbHitSlopPx)
                val grabOffsetPx = if (startedOnThumb) {
                    down.position.y - thumbTop
                } else {
                    startMetrics.thumbHeightPx / 2f
                }
                var dragging = false
                var totalDx = 0f
                var totalDy = 0f
                val pointerId = down.id
                try {
                    while (true) {
                        val event = awaitPointerEvent(pass = PointerEventPass.Initial)
                        val change = event.changes.firstOrNull { it.id == pointerId } ?: break
                        if (!change.pressed) break
                        val delta = change.positionChange()
                        totalDx += delta.x
                        totalDy += delta.y
                        if (!dragging) {
                            val slop = viewConfiguration.touchSlop
                            if (abs(totalDy) >= slop && abs(totalDy) >= abs(totalDx)) {
                                dragging = true
                                visual.onDraggingChange(true)
                            } else if (abs(totalDx) >= slop && abs(totalDx) > abs(totalDy)) {
                                break
                            }
                        }
                        if (dragging) {
                            change.consume()
                            val latest = currentMetrics
                            if (latest.visible && latest.maxThumbOffsetPx > 0f) {
                                val fraction = computePointerScrollFraction(
                                    pointerYPx = change.position.y,
                                    grabOffsetPx = grabOffsetPx,
                                    verticalPaddingPx = verticalPaddingPx,
                                    maxThumbOffsetPx = latest.maxThumbOffsetPx,
                                )
                                dragChannel.trySend(fraction)
                            }
                        }
                    }
                } finally {
                    if (dragging) visual.onDraggingChange(false)
                }
            }
        }
        .drawScrollbarThumb(
            metrics = metrics,
            color = baseColor,
            width = visual.thumbWidth,
            alpha = visual.thumbAlpha,
            endInset = endInset,
            verticalPadding = verticalPadding,
        )
}

/**
 * 为 [ScrollState] 叠加与 [LazyListState] 完全一致的克制右缘垂直滚动条。
 */
internal fun Modifier.verticalScrollbar(
    state: ScrollState,
    restingWidth: Dp = DEFAULT_RESTING_WIDTH,
    activeWidth: Dp = DEFAULT_ACTIVE_WIDTH,
    endInset: Dp = DEFAULT_END_INSET,
    verticalPadding: Dp = DEFAULT_VERTICAL_PADDING,
    minThumbHeight: Dp = DEFAULT_MIN_THUMB_HEIGHT,
    touchTargetWidth: Dp = DEFAULT_TOUCH_TARGET_WIDTH,
    idleDelayMs: Long = DEFAULT_IDLE_DELAY_MS,
): Modifier = composed {
    val density = LocalDensity.current
    val baseColor = MaterialTheme.colorScheme.onSurfaceVariant
    val verticalPaddingPx = with(density) { verticalPadding.toPx() }
    val minThumbHeightPx = with(density) { minThumbHeight.toPx() }
    val touchTargetPx = with(density) { touchTargetWidth.toPx() }
    val thumbHitSlopPx = with(density) { DEFAULT_THUMB_HIT_SLOP.toPx() }

    val maxValue = state.maxValue
    val viewportSize = state.viewportSize
    val metrics = if (maxValue in 1 until Int.MAX_VALUE && viewportSize > 0) {
        computeScrollbarMetrics(
            viewportSizePx = viewportSize.toFloat(),
            contentSizePx = (viewportSize + maxValue).toFloat(),
            scrollOffsetPx = state.value.toFloat(),
            minThumbSizePx = minThumbHeightPx,
            verticalPaddingPx = verticalPaddingPx,
        )
    } else {
        ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }

    val currentMetrics by rememberUpdatedState(metrics)
    val dragChannel = remember(state) { Channel<Float>(Channel.CONFLATED) }

    LaunchedEffect(state) {
        dragChannel.receiveAsFlow().collect { fraction ->
            val max = state.maxValue
            if (max in 1 until Int.MAX_VALUE) {
                state.scrollTo((fraction.coerceIn(0f, 1f) * max).roundToInt().coerceIn(0, max))
            }
        }
    }

    val visual = rememberScrollbarVisualState(
        state = state,
        restingWidth = restingWidth,
        activeWidth = activeWidth,
        idleDelayMs = idleDelayMs,
    )

    this
        .pointerInput(state, touchTargetPx, verticalPaddingPx, thumbHitSlopPx) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                val startMetrics = currentMetrics
                if (!startMetrics.visible || down.position.x < size.width - touchTargetPx) {
                    return@awaitEachGesture
                }
                val thumbTop = verticalPaddingPx + startMetrics.thumbOffsetPx
                val thumbBottom = thumbTop + startMetrics.thumbHeightPx
                val startedOnThumb = down.position.y in (thumbTop - thumbHitSlopPx)..(thumbBottom + thumbHitSlopPx)
                val grabOffsetPx = if (startedOnThumb) {
                    down.position.y - thumbTop
                } else {
                    startMetrics.thumbHeightPx / 2f
                }
                var dragging = false
                var totalDx = 0f
                var totalDy = 0f
                val pointerId = down.id
                try {
                    while (true) {
                        val event = awaitPointerEvent(pass = PointerEventPass.Initial)
                        val change = event.changes.firstOrNull { it.id == pointerId } ?: break
                        if (!change.pressed) break
                        val delta = change.positionChange()
                        totalDx += delta.x
                        totalDy += delta.y
                        if (!dragging) {
                            val slop = viewConfiguration.touchSlop
                            if (abs(totalDy) >= slop && abs(totalDy) >= abs(totalDx)) {
                                dragging = true
                                visual.onDraggingChange(true)
                            } else if (abs(totalDx) >= slop && abs(totalDx) > abs(totalDy)) {
                                break
                            }
                        }
                        if (dragging) {
                            change.consume()
                            val latest = currentMetrics
                            if (latest.visible && latest.maxThumbOffsetPx > 0f) {
                                val fraction = computePointerScrollFraction(
                                    pointerYPx = change.position.y,
                                    grabOffsetPx = grabOffsetPx,
                                    verticalPaddingPx = verticalPaddingPx,
                                    maxThumbOffsetPx = latest.maxThumbOffsetPx,
                                )
                                dragChannel.trySend(fraction)
                            }
                        }
                    }
                } finally {
                    if (dragging) visual.onDraggingChange(false)
                }
            }
        }
        .drawScrollbarThumb(
            metrics = metrics,
            color = baseColor,
            width = visual.thumbWidth,
            alpha = visual.thumbAlpha,
            endInset = endInset,
            verticalPadding = verticalPadding,
        )
}

private class ScrollbarVisualState(
    val thumbWidth: Dp,
    val thumbAlpha: Float,
    val onDraggingChange: (Boolean) -> Unit,
)

@Composable
private fun rememberScrollbarVisualState(
    state: androidx.compose.foundation.gestures.ScrollableState,
    restingWidth: Dp,
    activeWidth: Dp,
    idleDelayMs: Long,
): ScrollbarVisualState {
    var dragging by remember(state) { mutableStateOf(false) }
    var recentlyScrolling by remember(state) { mutableStateOf(false) }
    LaunchedEffect(state, idleDelayMs) {
        snapshotFlow { state.isScrollInProgress }
            .distinctUntilChanged()
            .collectLatest { scrolling ->
                if (scrolling) {
                    recentlyScrolling = true
                } else if (recentlyScrolling) {
                    delay(idleDelayMs)
                    recentlyScrolling = false
                }
            }
    }
    val active = dragging || recentlyScrolling
    val width by animateDpAsState(
        targetValue = if (active) activeWidth else restingWidth,
        animationSpec = tween(durationMillis = if (active) 120 else 220),
        label = "hortusScrollbarWidth",
    )
    val alpha by animateFloatAsState(
        targetValue = if (active) DEFAULT_ACTIVE_ALPHA else DEFAULT_RESTING_ALPHA,
        animationSpec = tween(durationMillis = if (active) 120 else 240),
        label = "hortusScrollbarAlpha",
    )
    return ScrollbarVisualState(width, alpha) { dragging = it }
}

private fun Modifier.drawScrollbarThumb(
    metrics: ScrollbarMetrics,
    color: Color,
    width: Dp,
    alpha: Float,
    endInset: Dp,
    verticalPadding: Dp,
): Modifier = drawWithContent {
    drawContent()
    if (!metrics.visible || metrics.thumbHeightPx <= 0f) return@drawWithContent
    val thumbWidthPx = width.toPx()
    val endInsetPx = endInset.toPx()
    val verticalPaddingPx = verticalPadding.toPx()
    val left = (size.width - endInsetPx - thumbWidthPx).coerceAtLeast(0f)
    val top = verticalPaddingPx + metrics.thumbOffsetPx
    val radius = thumbWidthPx / 2f
    drawRoundRect(
        color = color.copy(alpha = alpha),
        topLeft = Offset(left, top),
        size = Size(thumbWidthPx, metrics.thumbHeightPx),
        cornerRadius = CornerRadius(radius, radius),
    )
}

/**
 * 为原生 `EditText` / `ScrollView` 应用与 Compose 一致的细圆角垂直滚动条（无轨道、可滚动时常驻低对比度可见）。
 */
internal fun applyHortusVerticalScrollbar(
    view: View,
    baseColorArgb: Int,
    density: Float,
) {
    val safeDensity = density.coerceAtLeast(1f)
    val thumbWidthPx = (3f * safeDensity).roundToInt().coerceAtLeast(2)
    val endInsetPx = (3f * safeDensity).roundToInt().coerceAtLeast(1)
    val verticalInsetPx = (4f * safeDensity).roundToInt().coerceAtLeast(1)
    val alpha = (NATIVE_THUMB_ALPHA * 255f).roundToInt().coerceIn(0, 255)
    val thumbColor = android.graphics.Color.argb(
        alpha,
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
