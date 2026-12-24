// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.ui

import android.os.SystemClock
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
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
import io.github.groundgrounder.hortus.core.model.DiagramItem
import io.github.groundgrounder.hortus.core.model.EmbedItem
import io.github.groundgrounder.hortus.core.model.ImageItem
import io.github.groundgrounder.hortus.core.model.MathItem
import io.github.groundgrounder.hortus.core.model.ReaderItem
import io.github.groundgrounder.hortus.core.model.TableItem
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.roundToInt

internal const val SCROLLBAR_VERTICAL_PADDING_DP = 4f
internal const val SCROLLBAR_MIN_THUMB_HEIGHT_DP = 32f
internal const val SCROLLBAR_TOUCH_TARGET_WIDTH_DP = 20f
internal const val SCROLLBAR_THUMB_HIT_SLOP_DP = 8f

private const val DEFAULT_RESTING_ALPHA = 0.24f
private const val DEFAULT_ACTIVE_ALPHA = 0.54f
private const val DEFAULT_IDLE_DELAY_MS = 1_200L
private const val WINDOWED_DRAG_THROTTLE_MS = 120L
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

internal data class WindowedScrollbarTarget(
    val fullOffset: Int,
    val localScrollFraction: Float,
    val withinCurrentWindow: Boolean,
)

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

internal fun buildWeightPrefixSums(weights: FloatArray): FloatArray {
    val prefix = FloatArray(weights.size + 1)
    var sum = 0f
    for (i in weights.indices) {
        val w = if (weights[i].isFinite() && weights[i] > 1f) weights[i] else 1f
        sum += w
        prefix[i + 1] = sum
    }
    return prefix
}

/**
 * 基于文档级静态权重前缀和的零抖动阅读列表滚动条几何计算：
 * - 总权重恒定不变，滑块高度 0.0 px 抖动；
 * - 位置按 `prefix[firstIndex] + (firstScrollOffset / firstItemSize) * weights[firstIndex]` C⁰ 连续插值；
 * - 触顶精确 0f、真实触底精确 1f，短笔记不溢出时隐藏。
 */
internal fun computeWeightedLazyListMetrics(
    weights: FloatArray,
    prefix: FloatArray,
    firstVisibleIndex: Int,
    firstVisibleScrollOffsetPx: Int,
    firstVisibleItemSizePx: Int,
    lastVisibleItemIndex: Int,
    lastVisibleItemBottomPx: Float,
    itemSpacingPx: Float,
    viewportSizePx: Float,
    beforeContentPaddingPx: Float,
    afterContentPaddingPx: Float,
    canScrollForward: Boolean,
    canScrollBackward: Boolean,
    minThumbSizePx: Float,
    verticalPaddingPx: Float = 0f,
    ignoreAfterPadding: Boolean = false,
): ScrollbarMetrics {
    val count = weights.size
    if (count <= 0 || prefix.size != count + 1 || viewportSizePx <= 0f) {
        return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }
    val safeBefore = beforeContentPaddingPx.coerceAtLeast(0f)
    val safeAfter = if (ignoreAfterPadding) 0f else afterContentPaddingPx.coerceAtLeast(0f)
    val safeSpacing = itemSpacingPx.coerceAtLeast(0f)
    val totalWeight = prefix[count]
    val spacingTotal = safeSpacing * (count - 1).coerceAtLeast(0)
    val estimatedContent = safeBefore + totalWeight + spacingTotal + safeAfter

    val atTop = firstVisibleIndex <= 0 && firstVisibleScrollOffsetPx <= 0 && !canScrollBackward
    val atBottom = lastVisibleItemIndex >= count - 1 &&
        (if (ignoreAfterPadding) lastVisibleItemBottomPx <= viewportSizePx + OVERFLOW_EPSILON_PX else !canScrollForward)
    if (atTop && atBottom) {
        return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }
    val contentSize = maxOf(estimatedContent, viewportSizePx + 1f)
    val trackLength = (viewportSizePx - verticalPaddingPx * 2f).coerceAtLeast(0f)
    if (trackLength <= 0f) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)

    val maxScrollWeight = (contentSize - viewportSizePx).coerceAtLeast(1f)
    val clampedFirst = firstVisibleIndex.coerceIn(0, count - 1)
    val itemWeight = (prefix[clampedFirst + 1] - prefix[clampedFirst]).coerceAtLeast(1f)
    val inItemProgress = if (firstVisibleItemSizePx > 0) {
        (firstVisibleScrollOffsetPx.toFloat() / firstVisibleItemSizePx.toFloat()).coerceIn(0f, 1f)
    } else {
        0f
    }
    val topWeight = prefix[clampedFirst] + clampedFirst * safeSpacing + inItemProgress * itemWeight
    val fraction = when {
        atTop -> 0f
        atBottom -> 1f
        else -> (topWeight / maxScrollWeight).coerceIn(0f, 0.995f)
    }
    val thumbHeight = (trackLength * (viewportSizePx / contentSize))
        .coerceIn(minThumbSizePx.coerceIn(0f, trackLength), trackLength)
    val maxThumbOffset = (trackLength - thumbHeight).coerceAtLeast(0f)
    return ScrollbarMetrics(true, thumbHeight, maxThumbOffset * fraction, maxThumbOffset, fraction)
}

/** 在静态权重前缀和上二分反查拖拽进度对应的 `(itemIndex, itemOffsetPx)`。 */
internal fun computeWeightedLazyScrollTarget(
    weights: FloatArray,
    prefix: FloatArray,
    fraction: Float,
    itemSpacingPx: Float,
    viewportSizePx: Float,
    beforeContentPaddingPx: Float,
    afterContentPaddingPx: Float,
    ignoreAfterPadding: Boolean = false,
    visibleItemSizeLookup: (Int) -> Int? = { null },
): LazyScrollTarget {
    val count = weights.size
    val clamped = fraction.coerceIn(0f, 1f)
    if (count <= 0 || prefix.size != count + 1 || clamped <= 0f) return LazyScrollTarget(0, 0)
    val safeBefore = beforeContentPaddingPx.coerceAtLeast(0f)
    val safeAfter = if (ignoreAfterPadding) 0f else afterContentPaddingPx.coerceAtLeast(0f)
    val safeSpacing = itemSpacingPx.coerceAtLeast(0f)
    val totalWeight = prefix[count]
    val spacingTotal = safeSpacing * (count - 1).coerceAtLeast(0)
    val contentSize = safeBefore + totalWeight + spacingTotal + safeAfter
    val maxScrollWeight = (contentSize - viewportSizePx.coerceAtLeast(0f)).coerceAtLeast(0f)
    if (maxScrollWeight <= 0f) return LazyScrollTarget(0, 0)
    if (clamped >= 0.999f) {
        val lastIdx = count - 1
        val lastSize = visibleItemSizeLookup(lastIdx) ?: weights[lastIdx].roundToInt().coerceAtLeast(1)
        val tailOffset = (lastSize - viewportSizePx.roundToInt().coerceAtLeast(0)).coerceAtLeast(0)
        return LazyScrollTarget(lastIdx, if (ignoreAfterPadding) tailOffset else lastSize + safeAfter.roundToInt())
    }
    val targetWeight = (clamped * maxScrollWeight - safeBefore).coerceIn(0f, totalWeight + spacingTotal)
    var low = 0
    var high = count - 1
    while (low < high) {
        val mid = (low + high + 1) ushr 1
        val startAtMid = prefix[mid] + mid * safeSpacing
        if (startAtMid <= targetWeight) low = mid else high = mid - 1
    }
    val index = low.coerceIn(0, count - 1)
    val itemStartWeight = prefix[index] + index * safeSpacing
    val itemWeight = (prefix[index + 1] - prefix[index]).coerceAtLeast(1f)
    val inItemFraction = ((targetWeight - itemStartWeight) / itemWeight).coerceIn(0f, 1f)
    val effectiveSize = (visibleItemSizeLookup(index)?.toFloat() ?: itemWeight).coerceAtLeast(1f)
    return LazyScrollTarget(index, (inItemFraction * effectiveSize).roundToInt().coerceAtLeast(0))
}

/** 根据条目类型与正文排版度量一次性估算确定性静态高度（px），确保整次滚动总权重恒定。 */
internal fun estimateReaderItemWeights(
    items: List<ReaderItem>,
    contentWidthPx: Int,
    bodySizePx: Float,
    density: Float,
    lineSpacing: Float,
): FloatArray {
    val safeWidth = contentWidthPx.coerceAtLeast(1).toFloat()
    val safeBody = bodySizePx.coerceAtLeast(1f)
    val safeDensity = density.coerceAtLeast(0.5f)
    val metrics = ReaderTypographyMetrics.compute(safeBody, safeDensity, lineSpacing)
    val itemVertPad = metrics.itemVerticalPaddingPx * 2f
    val weights = FloatArray(items.size)
    for (i in items.indices) {
        val item = items[i]
        val estimated = when (item) {
            is TextItem -> estimateTextItemHeightPx(item, safeWidth, safeBody, safeDensity, metrics)
            is TableItem -> {
                val rows = item.media.rows.toInt().coerceAtLeast(1)
                rows * 36f * safeDensity + 20f * safeDensity + itemVertPad
            }
            is DiagramItem -> {
                (safeWidth * 0.56f).coerceIn(180f * safeDensity, 520f * safeDensity) +
                    metrics.blockMediaPaddingPx * 2f + itemVertPad
            }
            is MathItem -> {
                val count = item.formulas.size.coerceAtLeast(1)
                count * (safeBody * 2.8f + metrics.blockMediaPaddingPx * 2f) + itemVertPad
            }
            is ImageItem -> {
                val requested = item.media.imageWidth?.toFloat()?.times(safeDensity) ?: safeWidth
                (minOf(requested, safeWidth) * 0.62f).coerceIn(96f * safeDensity, 480f * safeDensity) +
                    metrics.blockMediaPaddingPx * 2f + itemVertPad
            }
            is EmbedItem -> 140f * safeDensity + metrics.blockMediaPaddingPx * 2f + itemVertPad
        }
        weights[i] = estimated.coerceAtLeast(16f)
    }
    return weights
}

private fun estimateTextItemHeightPx(
    item: TextItem,
    contentWidthPx: Float,
    bodySizePx: Float,
    density: Float,
    metrics: ReaderTypographyMetrics,
): Float {
    val itemVertPad = metrics.itemVerticalPaddingPx * 2f
    if (item.rule) return bodySizePx * 0.9f + itemVertPad
    val scale = when {
        item.headingLevel > 0 -> ReaderTypographyMetrics.headingScale(item.headingLevel)
        item.code -> ReaderTypographyMetrics.CODE_BLOCK_SCALE
        else -> 1f
    }
    val textSize = bodySizePx * scale
    val usableWidth = when {
        item.code -> (contentWidthPx - metrics.codeBlockInnerHorizontalPaddingPx * 2f).coerceAtLeast(textSize * 4f)
        item.quote || item.callout != null -> (contentWidthPx - metrics.quoteIndentPx).coerceAtLeast(textSize * 4f)
        else -> contentWidthPx
    }
    val avgGlyphWidth = textSize * if (item.code) 0.60f else 0.56f
    val wrappedLines = countEstimatedWrappedLines(item.text, usableWidth / avgGlyphWidth)
    val lineMultiplier = if (item.code) metrics.codeBlockLineSpacing else metrics.lineSpacing
    val lineHeight = textSize * ReaderTypographyMetrics.DEFAULT_NATURAL_LINE_HEIGHT_RATIO * lineMultiplier
    val extraPad = when {
        item.headingLevel > 0 -> {
            val (top, bot) = metrics.readerHeadingPaddingPx(item.headingLevel)
            (top + bot).toFloat()
        }
        item.code -> (metrics.codeBlockOuterVerticalPaddingPx * 2f + metrics.codeBlockInnerVerticalPaddingPx * 2f)
        item.callout != null -> metrics.calloutOuterVerticalPaddingPx * 2f + metrics.calloutTextVerticalPaddingPx * 2f
        item.quote -> metrics.quoteVerticalPaddingPx * 2f
        else -> (metrics.paragraphTopPx + metrics.paragraphBottomPx).toFloat()
    }
    val taskAllowance = if (item.taskLine) 2f * density else 0f
    return wrappedLines * lineHeight + extraPad + taskAllowance + itemVertPad
}

private fun countEstimatedWrappedLines(text: String, unitsPerLine: Float): Int {
    if (text.isEmpty()) return 1
    val capacity = unitsPerLine.coerceAtLeast(6f)
    var totalLines = 0
    var currentUnits = 0f
    var i = 0
    val len = text.length
    while (i < len) {
        val ch = text[i]
        if (ch == '\n') {
            totalLines += ceil(currentUnits / capacity).toInt().coerceAtLeast(1)
            currentUnits = 0f
            i++
        } else if (ch == '\r') {
            totalLines += ceil(currentUnits / capacity).toInt().coerceAtLeast(1)
            currentUnits = 0f
            i += if (i + 1 < len && text[i + 1] == '\n') 2 else 1
        } else {
            currentUnits += if (ch.code > 0x2E7F) 1.78f else 1.0f
            i++
        }
    }
    totalLines += ceil(currentUnits / capacity).toInt().coerceAtLeast(1)
    return totalLines.coerceAtLeast(1)
}

/** 将透明滑窗编辑器的窗口内滚动位置映射到整篇全文滚动条几何。 */
internal fun computeWindowedScrollbarMetrics(
    viewportSizePx: Float,
    windowStart: Int,
    windowEnd: Int,
    fullLength: Int,
    windowScrollOffsetPx: Float,
    windowMaxScrollPx: Float,
    minThumbSizePx: Float,
    verticalPaddingPx: Float = 0f,
): ScrollbarMetrics {
    val safeFull = fullLength.coerceAtLeast(0)
    val safeStart = windowStart.coerceIn(0, safeFull)
    val safeEnd = windowEnd.coerceIn(safeStart, safeFull)
    val windowLen = (safeEnd - safeStart).coerceAtLeast(1)
    val trackLength = (viewportSizePx - verticalPaddingPx * 2f).coerceAtLeast(0f)
    if (viewportSizePx <= 0f || safeFull <= 0 || trackLength <= 0f) {
        return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }
    if (safeStart == 0 && safeEnd >= safeFull && windowMaxScrollPx <= OVERFLOW_EPSILON_PX) {
        return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
    }
    val localFrac = if (windowMaxScrollPx > 0f) {
        (windowScrollOffsetPx / windowMaxScrollPx).coerceIn(0f, 1f)
    } else {
        0f
    }
    val visibleRatioInWindow = if (windowMaxScrollPx > 0f) {
        (viewportSizePx / (viewportSizePx + windowMaxScrollPx)).coerceIn(0.01f, 1f)
    } else {
        1f
    }
    val visibleChars = (windowLen * visibleRatioInWindow).coerceAtLeast(1f)
    val docTopChar = safeStart + localFrac * (windowLen - visibleChars).coerceAtLeast(0f)
    val docMaxTopChar = (safeFull - visibleChars).coerceAtLeast(1f)
    val fraction = when {
        safeStart == 0 && windowScrollOffsetPx <= OVERFLOW_EPSILON_PX -> 0f
        safeEnd >= safeFull && windowMaxScrollPx <= windowScrollOffsetPx + OVERFLOW_EPSILON_PX -> 1f
        else -> (docTopChar / docMaxTopChar).coerceIn(0f, 1f)
    }
    val contentSizePx = maxOf(viewportSizePx * (safeFull / visibleChars), viewportSizePx + 1f)
    val thumbHeight = (trackLength * (viewportSizePx / contentSizePx))
        .coerceIn(minThumbSizePx.coerceIn(0f, trackLength), trackLength)
    val maxThumbOffset = (trackLength - thumbHeight).coerceAtLeast(0f)
    return ScrollbarMetrics(true, thumbHeight, maxThumbOffset * fraction, maxThumbOffset, fraction)
}

/** 将全文滚动条拖拽进度 `fraction ∈ [0, 1]` 映射回窗口内滚动或跨窗重定位目标。 */
internal fun mapWindowedScrollFractionToTarget(
    fraction: Float,
    windowStart: Int,
    windowEnd: Int,
    fullLength: Int,
    windowScrollExtentPx: Float,
    windowMaxScrollPx: Float,
): WindowedScrollbarTarget {
    val safeFull = fullLength.coerceAtLeast(0)
    val safeStart = windowStart.coerceIn(0, safeFull)
    val safeEnd = windowEnd.coerceIn(safeStart, safeFull)
    val windowLen = (safeEnd - safeStart).coerceAtLeast(1)
    val clamped = fraction.coerceIn(0f, 1f)
    val visibleRatioInWindow = if (windowMaxScrollPx > 0f && windowScrollExtentPx > 0f) {
        (windowScrollExtentPx / (windowScrollExtentPx + windowMaxScrollPx)).coerceIn(0.01f, 1f)
    } else {
        1f
    }
    val visibleChars = (windowLen * visibleRatioInWindow).coerceAtLeast(1f)
    val maxTopChar = (safeFull - visibleChars).coerceAtLeast(0f)
    val targetTopChar = (clamped * maxTopChar).coerceIn(0f, safeFull.toFloat())
    val windowScrollableChars = (windowLen - visibleChars).coerceAtLeast(0f)
    if (windowMaxScrollPx > 0f && windowScrollableChars > 0f &&
        targetTopChar >= safeStart && targetTopChar <= safeStart + windowScrollableChars
    ) {
        val localFrac = ((targetTopChar - safeStart) / windowScrollableChars).coerceIn(0f, 1f)
        return WindowedScrollbarTarget(
            fullOffset = targetTopChar.roundToInt().coerceIn(0, safeFull),
            localScrollFraction = localFrac,
            withinCurrentWindow = true,
        )
    }
    if (clamped >= 0.999f && safeEnd >= safeFull && windowMaxScrollPx > 0f) {
        return WindowedScrollbarTarget(safeFull, 1f, withinCurrentWindow = true)
    }
    if (clamped <= 0.001f && safeStart == 0 && windowMaxScrollPx > 0f) {
        return WindowedScrollbarTarget(0, 0f, withinCurrentWindow = true)
    }
    return WindowedScrollbarTarget(
        fullOffset = targetTopChar.roundToInt().coerceIn(0, safeFull),
        localScrollFraction = 0f,
        withinCurrentWindow = false,
    )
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

/** 面向 `NativeEditor`（含透明滑窗全文坐标）的统一 Compose 滚动条状态容器。 */
@Stable
internal class EditorScrollbarState {
    var viewportHeightPx by mutableIntStateOf(0)
        private set
    var rawScrollYPx by mutableIntStateOf(0)
        private set
    var rawMaxScrollPx by mutableIntStateOf(0)
        private set
    var contentRangePx by mutableIntStateOf(0)
        private set
    var stableOffsetPx by mutableIntStateOf(0)
        private set
    var isScrollInProgress by mutableStateOf(false)
        private set
    var windowed by mutableStateOf(false)
        private set
    var windowStart by mutableIntStateOf(0)
        private set
    var windowEnd by mutableIntStateOf(0)
        private set
    var fullLength by mutableIntStateOf(0)
        private set
    var dragging by mutableStateOf(false)
        internal set

    private var lastRelocateAtMs: Long = 0L
    internal var onLocalScrollFraction: (Float) -> Unit = {}
    internal var onRelocateWindow: (Int) -> Unit = {}

    fun updateSingleWindow(
        viewportHeightPx: Int,
        rawScrollYPx: Int,
        rawMaxScrollPx: Int,
        contentRangePx: Int,
        stableOffsetPx: Int,
        scrolling: Boolean,
    ) {
        this.windowed = false
        this.viewportHeightPx = viewportHeightPx.coerceAtLeast(0)
        this.rawScrollYPx = rawScrollYPx.coerceAtLeast(0)
        this.rawMaxScrollPx = rawMaxScrollPx.coerceAtLeast(0)
        this.contentRangePx = contentRangePx.coerceAtLeast(0)
        this.stableOffsetPx = stableOffsetPx.coerceAtLeast(0)
        this.isScrollInProgress = scrolling
    }

    fun updateWindowed(
        viewportHeightPx: Int,
        rawScrollYPx: Int,
        rawMaxScrollPx: Int,
        windowStart: Int,
        windowEnd: Int,
        fullLength: Int,
        scrolling: Boolean,
    ) {
        this.windowed = true
        this.viewportHeightPx = viewportHeightPx.coerceAtLeast(0)
        this.rawScrollYPx = rawScrollYPx.coerceAtLeast(0)
        this.rawMaxScrollPx = rawMaxScrollPx.coerceAtLeast(0)
        this.windowStart = windowStart.coerceAtLeast(0)
        this.windowEnd = windowEnd.coerceAtLeast(this.windowStart)
        this.fullLength = fullLength.coerceAtLeast(this.windowEnd)
        this.isScrollInProgress = scrolling
    }

    fun setScrolling(scrolling: Boolean) {
        if (isScrollInProgress != scrolling) isScrollInProgress = scrolling
    }

    suspend fun scrollToFraction(fraction: Float, forceFinal: Boolean = false) {
        val clamped = fraction.coerceIn(0f, 1f)
        if (!windowed) {
            onLocalScrollFraction(clamped)
            return
        }
        val target = mapWindowedScrollFractionToTarget(
            fraction = clamped,
            windowStart = windowStart,
            windowEnd = windowEnd,
            fullLength = fullLength,
            windowScrollExtentPx = viewportHeightPx.toFloat(),
            windowMaxScrollPx = rawMaxScrollPx.toFloat(),
        )
        if (target.withinCurrentWindow) {
            onLocalScrollFraction(target.localScrollFraction)
            return
        }
        val now = SystemClock.uptimeMillis()
        val elapsed = now - lastRelocateAtMs
        if (!forceFinal && elapsed < WINDOWED_DRAG_THROTTLE_MS) {
            delay(WINDOWED_DRAG_THROTTLE_MS - elapsed)
        }
        lastRelocateAtMs = SystemClock.uptimeMillis()
        onRelocateWindow(target.fullOffset)
    }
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
    val identityKey: Any
    val isScrollInProgress: Boolean
    fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics
    suspend fun scrollToFraction(fraction: Float, forceFinal: Boolean = false)
    fun onDraggingChanged(dragging: Boolean) = Unit
}

private data class LazyListScrollbarSource(val state: LazyListState, val ignoreAfterPadding: Boolean) : ScrollbarSource {
    override val identityKey: Any get() = state
    override val isScrollInProgress: Boolean get() = state.isScrollInProgress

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

    override suspend fun scrollToFraction(fraction: Float, forceFinal: Boolean) {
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

private class WeightedLazyListScrollbarSource(
    val state: LazyListState,
    val weights: FloatArray,
    val prefix: FloatArray,
    val ignoreAfterPadding: Boolean,
) : ScrollbarSource {
    override val identityKey: Any get() = state
    override val isScrollInProgress: Boolean get() = state.isScrollInProgress

    override fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics {
        val info = state.layoutInfo
        val visible = info.visibleItemsInfo
        if (info.totalItemsCount <= 0 || visible.isEmpty() || weights.isEmpty()) {
            return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
        }
        val first = visible.first()
        val last = visible.last()
        val lastBottom = (last.offset + last.size - info.viewportStartOffset).toFloat()
        return computeWeightedLazyListMetrics(
            weights = weights,
            prefix = prefix,
            firstVisibleIndex = state.firstVisibleItemIndex,
            firstVisibleScrollOffsetPx = state.firstVisibleItemScrollOffset,
            firstVisibleItemSizePx = first.size,
            lastVisibleItemIndex = last.index,
            lastVisibleItemBottomPx = lastBottom,
            itemSpacingPx = info.mainAxisItemSpacing.toFloat(),
            viewportSizePx = info.viewportSize.height.toFloat(),
            beforeContentPaddingPx = info.beforeContentPadding.toFloat(),
            afterContentPaddingPx = info.afterContentPadding.toFloat(),
            canScrollForward = state.canScrollForward,
            canScrollBackward = state.canScrollBackward,
            minThumbSizePx = minThumbSizePx,
            verticalPaddingPx = verticalPaddingPx,
            ignoreAfterPadding = ignoreAfterPadding,
        )
    }

    override suspend fun scrollToFraction(fraction: Float, forceFinal: Boolean) {
        val info = state.layoutInfo
        if (info.totalItemsCount <= 0 || weights.isEmpty()) return
        val visible = info.visibleItemsInfo
        val target = computeWeightedLazyScrollTarget(
            weights = weights,
            prefix = prefix,
            fraction = fraction,
            itemSpacingPx = info.mainAxisItemSpacing.toFloat(),
            viewportSizePx = info.viewportSize.height.toFloat(),
            beforeContentPaddingPx = info.beforeContentPadding.toFloat(),
            afterContentPaddingPx = info.afterContentPadding.toFloat(),
            ignoreAfterPadding = ignoreAfterPadding,
            visibleItemSizeLookup = { idx -> visible.firstOrNull { it.index == idx }?.size },
        )
        state.scrollToItem(target.itemIndex, target.itemOffsetPx)
    }

    override fun equals(other: Any?): Boolean =
        other is WeightedLazyListScrollbarSource &&
            state === other.state &&
            weights === other.weights &&
            prefix === other.prefix &&
            ignoreAfterPadding == other.ignoreAfterPadding

    override fun hashCode(): Int =
        ((state.hashCode() * 31 + weights.hashCode()) * 31 + prefix.hashCode()) * 31 + ignoreAfterPadding.hashCode()
}

private data class ScrollStateScrollbarSource(val state: ScrollState) : ScrollbarSource {
    override val identityKey: Any get() = state
    override val isScrollInProgress: Boolean get() = state.isScrollInProgress

    override fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics {
        val max = state.maxValue
        val viewport = state.viewportSize
        if (max !in 1 until Int.MAX_VALUE || viewport <= 0) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
        return computeScrollbarMetrics(
            viewport.toFloat(), (viewport + max).toFloat(), state.value.toFloat(), minThumbSizePx, verticalPaddingPx,
        )
    }

    override suspend fun scrollToFraction(fraction: Float, forceFinal: Boolean) {
        val max = state.maxValue
        if (max in 1 until Int.MAX_VALUE) state.scrollTo((fraction.coerceIn(0f, 1f) * max).roundToInt().coerceIn(0, max))
    }
}

private data class EditorScrollbarSource(val state: EditorScrollbarState) : ScrollbarSource {
    override val identityKey: Any get() = state
    override val isScrollInProgress: Boolean get() = state.isScrollInProgress

    override fun metrics(minThumbSizePx: Float, verticalPaddingPx: Float): ScrollbarMetrics {
        val viewport = state.viewportHeightPx.toFloat()
        if (viewport <= 0f) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
        return if (state.windowed) {
            computeWindowedScrollbarMetrics(
                viewportSizePx = viewport,
                windowStart = state.windowStart,
                windowEnd = state.windowEnd,
                fullLength = state.fullLength,
                windowScrollOffsetPx = state.rawScrollYPx.toFloat(),
                windowMaxScrollPx = state.rawMaxScrollPx.toFloat(),
                minThumbSizePx = minThumbSizePx,
                verticalPaddingPx = verticalPaddingPx,
            )
        } else {
            val contentSize = maxOf(state.contentRangePx, state.viewportHeightPx + state.rawMaxScrollPx).toFloat()
            if (state.rawMaxScrollPx <= 0) return ScrollbarMetrics(false, 0f, 0f, 0f, 0f)
            computeScrollbarMetrics(
                viewportSizePx = viewport,
                contentSizePx = contentSize,
                scrollOffsetPx = state.stableOffsetPx.toFloat(),
                minThumbSizePx = minThumbSizePx,
                verticalPaddingPx = verticalPaddingPx,
            )
        }
    }

    override suspend fun scrollToFraction(fraction: Float, forceFinal: Boolean) {
        state.scrollToFraction(fraction, forceFinal = forceFinal)
    }

    override fun onDraggingChanged(dragging: Boolean) {
        state.dragging = dragging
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
    private val dragChannel = Channel<Pair<Float, Boolean>>(Channel.CONFLATED)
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
                var lastFraction = start.scrollFraction
                var totalDx = 0f
                var totalDy = 0f
                try {
                    while (true) {
                        val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) {
                            if (isDragging) {
                                lastFraction = computePointerScrollFraction(change.position.y, grabOffset, vertPad, source.metrics(minThumb, vertPad).maxThumbOffsetPx)
                                dragChannel.trySend(lastFraction to true)
                            }
                            break
                        }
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
                                lastFraction = computePointerScrollFraction(change.position.y, grabOffset, vertPad, latest.maxThumbOffsetPx)
                                dragChannel.trySend(lastFraction to false)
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
        source.onDraggingChanged(false)
        observerJob = null
        dragJob = null
        animJob = null
    }

    fun update(nextSource: ScrollbarSource, nextStyle: ScrollbarStyle) {
        val restart = source.identityKey !== nextSource.identityKey || style.idleDelayMs != nextStyle.idleDelayMs
        val widthChanged = style.restingWidth != nextStyle.restingWidth || style.activeWidth != nextStyle.activeWidth
        if (source.identityKey !== nextSource.identityKey) source.onDraggingChanged(false)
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
            snapshotFlow { source.isScrollInProgress }.distinctUntilChanged().collectLatest { scrolling ->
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
            dragChannel.receiveAsFlow().collect { (fraction, forceFinal) ->
                source.scrollToFraction(fraction, forceFinal = forceFinal)
            }
        }
    }

    private fun setDragging(value: Boolean) {
        if (dragging == value) return
        dragging = value
        source.onDraggingChanged(value)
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

/** 为阅读态变高 [LazyListState] 叠加基于静态权重前缀和的零抖动右缘垂直胶囊滚动条。 */
@Composable
internal fun Modifier.verticalScrollbar(
    state: LazyListState,
    itemWeights: FloatArray,
    weightPrefixSums: FloatArray,
    ignoreAfterPadding: Boolean = false,
    restingWidth: Dp = DEFAULT_RESTING_WIDTH,
    activeWidth: Dp = DEFAULT_ACTIVE_WIDTH,
    endInset: Dp = DEFAULT_END_INSET,
    verticalPadding: Dp = DEFAULT_VERTICAL_PADDING,
    minThumbHeight: Dp = DEFAULT_MIN_THUMB_HEIGHT,
    touchTargetWidth: Dp = DEFAULT_TOUCH_TARGET_WIDTH,
    idleDelayMs: Long = DEFAULT_IDLE_DELAY_MS,
): Modifier = this then VerticalScrollbarElement(
    WeightedLazyListScrollbarSource(state, itemWeights, weightPrefixSums, ignoreAfterPadding),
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

/** 为 [EditorScrollbarState]（`NativeEditor` 与透明滑窗全文）叠加全应用唯一右缘垂直胶囊滚动条。 */
@Composable
internal fun Modifier.verticalScrollbar(
    state: EditorScrollbarState,
    restingWidth: Dp = DEFAULT_RESTING_WIDTH,
    activeWidth: Dp = DEFAULT_ACTIVE_WIDTH,
    endInset: Dp = DEFAULT_END_INSET,
    verticalPadding: Dp = DEFAULT_VERTICAL_PADDING,
    minThumbHeight: Dp = DEFAULT_MIN_THUMB_HEIGHT,
    touchTargetWidth: Dp = DEFAULT_TOUCH_TARGET_WIDTH,
    idleDelayMs: Long = DEFAULT_IDLE_DELAY_MS,
): Modifier = this then VerticalScrollbarElement(
    EditorScrollbarSource(state),
    ScrollbarStyle(MaterialTheme.colorScheme.onSurfaceVariant, restingWidth, activeWidth, endInset, verticalPadding, minThumbHeight, touchTargetWidth, idleDelayMs),
)
