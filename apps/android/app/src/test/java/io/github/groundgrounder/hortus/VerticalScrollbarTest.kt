// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.ui.buildWeightPrefixSums
import io.github.groundgrounder.hortus.ui.computeLazyScrollTarget
import io.github.groundgrounder.hortus.ui.computePointerScrollFraction
import io.github.groundgrounder.hortus.ui.computeScrollbarMetrics
import io.github.groundgrounder.hortus.ui.computeWeightedLazyListMetrics
import io.github.groundgrounder.hortus.ui.computeWeightedLazyScrollTarget
import io.github.groundgrounder.hortus.ui.computeWindowedScrollbarMetrics
import io.github.groundgrounder.hortus.ui.estimateLazyListMetrics
import io.github.groundgrounder.hortus.ui.mapWindowedScrollFractionToTarget
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VerticalScrollbarTest {
    @Test
    fun hidesWhenContentFitsViewportOrViewportIsEmpty() {
        val exact = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 1000f,
            scrollOffsetPx = 0f,
            minThumbSizePx = 64f,
            verticalPaddingPx = 8f,
        )
        assertFalse(exact.visible)
        assertEquals(0f, exact.thumbHeightPx, 0.001f)

        val withinEpsilon = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 1000.8f,
            scrollOffsetPx = 0f,
            minThumbSizePx = 64f,
        )
        assertFalse(withinEpsilon.visible)

        val emptyViewport = computeScrollbarMetrics(
            viewportSizePx = 0f,
            contentSizePx = 2000f,
            scrollOffsetPx = 0f,
            minThumbSizePx = 64f,
        )
        assertFalse(emptyViewport.visible)
    }

    @Test
    fun computesThumbSizeOffsetAndExtremePositions() {
        val top = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 4000f,
            scrollOffsetPx = 0f,
            minThumbSizePx = 60f,
            verticalPaddingPx = 10f,
        )
        assertTrue(top.visible)
        // track = 980, ratio = 1/4 => thumb = 245, maxThumbOffset = 735
        assertEquals(245f, top.thumbHeightPx, 0.01f)
        assertEquals(735f, top.maxThumbOffsetPx, 0.01f)
        assertEquals(0f, top.thumbOffsetPx, 0.01f)
        assertEquals(0f, top.scrollFraction, 0.01f)

        val middle = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 4000f,
            scrollOffsetPx = 1500f,
            minThumbSizePx = 60f,
            verticalPaddingPx = 10f,
        )
        assertEquals(0.5f, middle.scrollFraction, 0.001f)
        assertEquals(367.5f, middle.thumbOffsetPx, 0.01f)

        val bottomClamped = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 4000f,
            scrollOffsetPx = 9999f,
            minThumbSizePx = 60f,
            verticalPaddingPx = 10f,
        )
        assertEquals(1f, bottomClamped.scrollFraction, 0.001f)
        assertEquals(735f, bottomClamped.thumbOffsetPx, 0.01f)

        val negativeClamped = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 4000f,
            scrollOffsetPx = -200f,
            minThumbSizePx = 60f,
            verticalPaddingPx = 10f,
        )
        assertEquals(0f, negativeClamped.scrollFraction, 0.001f)
        assertEquals(0f, negativeClamped.thumbOffsetPx, 0.01f)
    }

    @Test
    fun clampsThumbHeightToMinimumAndTrackBounds() {
        val hugeDoc = computeScrollbarMetrics(
            viewportSizePx = 1000f,
            contentSizePx = 100_000f,
            scrollOffsetPx = 0f,
            minThumbSizePx = 80f,
            verticalPaddingPx = 10f,
        )
        assertTrue(hugeDoc.visible)
        assertEquals(80f, hugeDoc.thumbHeightPx, 0.01f)
        assertEquals(900f, hugeDoc.maxThumbOffsetPx, 0.01f)

        val tinyViewport = computeScrollbarMetrics(
            viewportSizePx = 60f,
            contentSizePx = 500f,
            scrollOffsetPx = 0f,
            minThumbSizePx = 80f,
            verticalPaddingPx = 10f,
        )
        // track = 40, minThumb clamped to track => thumb = 40, maxThumbOffset = 0
        assertTrue(tinyViewport.visible)
        assertEquals(40f, tinyViewport.thumbHeightPx, 0.01f)
        assertEquals(0f, tinyViewport.maxThumbOffsetPx, 0.01f)
    }

    @Test
    fun pointerFractionMappingClampsSafely() {
        assertEquals(0f, computePointerScrollFraction(5f, 20f, 10f, 400f), 0.001f)
        assertEquals(0.5f, computePointerScrollFraction(230f, 20f, 10f, 400f), 0.001f)
        assertEquals(1f, computePointerScrollFraction(900f, 20f, 10f, 400f), 0.001f)
        assertEquals(0f, computePointerScrollFraction(100f, 10f, 10f, 0f), 0.001f)
    }

    @Test
    fun zeroAllocationLazyEstimationMatchesListOverload() {
        val sizes = listOf(80, 120, 60, 200)
        val fromList = estimateLazyListMetrics(
            totalItemsCount = 12,
            firstVisibleIndex = 2,
            firstVisibleScrollOffsetPx = 35,
            visibleItemSizesPx = sizes,
            itemSpacingPx = 6f,
            viewportSizePx = 600f,
            beforeContentPaddingPx = 12f,
            afterContentPaddingPx = 24f,
            lastVisibleItemIndex = 5,
            lastVisibleItemBottomPx = 560f,
            canScrollForward = true,
            canScrollBackward = true,
        )
        val fromScalar = estimateLazyListMetrics(
            totalItemsCount = 12,
            firstVisibleIndex = 2,
            firstVisibleScrollOffsetPx = 35,
            visibleItemCount = sizes.size,
            visibleItemsTotalSizePx = sizes.sum(),
            itemSpacingPx = 6f,
            viewportSizePx = 600f,
            beforeContentPaddingPx = 12f,
            afterContentPaddingPx = 24f,
            lastVisibleItemIndex = 5,
            lastVisibleItemBottomPx = 560f,
            canScrollForward = true,
            canScrollBackward = true,
        )
        assertEquals(fromList, fromScalar)
    }

    @Test
    fun lazyEstimationHandlesVariableHeightsAndIgnoresReaderTrailingPadding() {
        // Short note in ReaderContent has trailing bottomPadding = viewport + 72dp.
        val shortReader = estimateLazyListMetrics(
            totalItemsCount = 3,
            firstVisibleIndex = 0,
            firstVisibleScrollOffsetPx = 0,
            visibleItemSizesPx = listOf(80, 120, 60),
            itemSpacingPx = 0f,
            viewportSizePx = 1000f,
            beforeContentPaddingPx = 0f,
            afterContentPaddingPx = 1144f,
            lastVisibleItemIndex = 2,
            lastVisibleItemBottomPx = 260f,
            canScrollForward = true,
            canScrollBackward = false,
            ignoreAfterPadding = true,
        )
        assertTrue(shortReader.canInferOverflow)
        assertEquals(260f, shortReader.estimatedContentSizePx, 0.01f)
        val shortMetrics = computeScrollbarMetrics(1000f, shortReader.estimatedContentSizePx, shortReader.estimatedScrollOffsetPx, 64f)
        assertFalse(shortMetrics.visible)

        // Long reader scrolled so the last item's bottom aligns with viewport bottom reports 100%.
        val longReaderBottom = estimateLazyListMetrics(
            totalItemsCount = 30,
            firstVisibleIndex = 20,
            firstVisibleScrollOffsetPx = 0,
            visibleItemSizesPx = List(10) { 100 },
            itemSpacingPx = 0f,
            viewportSizePx = 1000f,
            beforeContentPaddingPx = 0f,
            afterContentPaddingPx = 1144f,
            lastVisibleItemIndex = 29,
            lastVisibleItemBottomPx = 1000f,
            canScrollForward = true,
            canScrollBackward = true,
            ignoreAfterPadding = true,
        )
        val bottomMetrics = computeScrollbarMetrics(1000f, longReaderBottom.estimatedContentSizePx, longReaderBottom.estimatedScrollOffsetPx, 64f)
        assertTrue(bottomMetrics.visible)
        assertEquals(1f, bottomMetrics.scrollFraction, 0.001f)

        // Variable-height block while still scrollable forward must not jump prematurely to 1.0f.
        val variableMid = estimateLazyListMetrics(
            totalItemsCount = 20,
            firstVisibleIndex = 18,
            firstVisibleScrollOffsetPx = 40,
            visibleItemSizesPx = listOf(800, 120),
            itemSpacingPx = 8f,
            viewportSizePx = 900f,
            beforeContentPaddingPx = 16f,
            afterContentPaddingPx = 16f,
            lastVisibleItemIndex = 18,
            lastVisibleItemBottomPx = 860f,
            canScrollForward = true,
            canScrollBackward = true,
            ignoreAfterPadding = false,
        )
        val variableMetrics = computeScrollbarMetrics(900f, variableMid.estimatedContentSizePx, variableMid.estimatedScrollOffsetPx, 64f)
        assertTrue(variableMetrics.visible)
        assertTrue("Expected < 1.0 while canScrollForward=true, got ${variableMetrics.scrollFraction}", variableMetrics.scrollFraction < 1f)

        // Empty list returns non-inferable.
        assertFalse(
            estimateLazyListMetrics(0, 0, 0, emptyList(), 0f, 1000f, 0f, 0f, 0, 0f, false, false).canInferOverflow,
        )
    }

    @Test
    fun lazyScrollTargetMapsFractionToValidItemIndexAndOffset() {
        val top = computeLazyScrollTarget(
            fraction = 0f,
            totalItemsCount = 40,
            averageItemSizePx = 100f,
            itemSpacingPx = 0f,
            viewportSizePx = 1000f,
            beforeContentPaddingPx = 0f,
            afterContentPaddingPx = 0f,
        )
        assertEquals(0, top.itemIndex)
        assertEquals(0, top.itemOffsetPx)

        // content = 4000, maxScroll = 3000, fraction 0.5 => scroll = 1500 => index 15, offset 0
        val mid = computeLazyScrollTarget(
            fraction = 0.5f,
            totalItemsCount = 40,
            averageItemSizePx = 100f,
            itemSpacingPx = 0f,
            viewportSizePx = 1000f,
            beforeContentPaddingPx = 0f,
            afterContentPaddingPx = 0f,
        )
        assertEquals(15, mid.itemIndex)
        assertEquals(0, mid.itemOffsetPx)

        // With spacing + padding + clamped >1f fraction
        val end = computeLazyScrollTarget(
            fraction = 1.5f,
            totalItemsCount = 20,
            averageItemSizePx = 100f,
            itemSpacingPx = 10f,
            viewportSizePx = 800f,
            beforeContentPaddingPx = 20f,
            afterContentPaddingPx = 20f,
            ignoreAfterPadding = true,
        )
        // total = 20 + 2000 + 190 = 2210, maxScroll = 1410, target = 1390, stride = 110 => idx 12, off 70
        assertEquals(12, end.itemIndex)
        assertEquals(70, end.itemOffsetPx)
    }

    @Test
    fun weightedLazyListScrollbarKeepsConstantThumbHeightAndIsStrictlyMonotonic() {
        val weights = floatArrayOf(60f, 900f, 80f, 650f, 120f, 70f, 840f, 90f, 400f, 100f)
        val prefix = buildWeightPrefixSums(weights)
        val viewport = 1000f
        var expectedThumbHeight: Float? = null
        var prevOffset = -1f
        for (i in weights.indices) {
            for (step in 0..4) {
                val frac = step / 4f
                val itemSize = weights[i].toInt()
                val scrollInItem = (itemSize * frac).toInt()
                val isTop = i == 0 && scrollInItem == 0
                val isBottom = i == weights.lastIndex && step == 4
                val m = computeWeightedLazyListMetrics(
                    weights = weights,
                    prefix = prefix,
                    firstVisibleIndex = i,
                    firstVisibleScrollOffsetPx = scrollInItem,
                    firstVisibleItemSizePx = itemSize,
                    lastVisibleItemIndex = if (isBottom) weights.lastIndex else minOf(i + 1, weights.lastIndex),
                    lastVisibleItemBottomPx = if (isBottom) viewport else viewport + 200f,
                    itemSpacingPx = 0f,
                    viewportSizePx = viewport,
                    beforeContentPaddingPx = 0f,
                    afterContentPaddingPx = 1000f,
                    canScrollForward = !isBottom,
                    canScrollBackward = !isTop,
                    minThumbSizePx = 64f,
                    verticalPaddingPx = 8f,
                    ignoreAfterPadding = true,
                )
                assertTrue(m.visible)
                if (expectedThumbHeight == null) {
                    expectedThumbHeight = m.thumbHeightPx
                } else {
                    assertEquals(
                        "Thumb height must have 0.0px jitter at item=$i step=$step",
                        expectedThumbHeight,
                        m.thumbHeightPx,
                        0.0f,
                    )
                }
                assertTrue(
                    "Thumb offset must be strictly non-decreasing (prev=$prevOffset, cur=${m.thumbOffsetPx})",
                    m.thumbOffsetPx >= prevOffset - 0.0001f,
                )
                if (isTop) assertEquals(0f, m.scrollFraction, 0.0001f)
                if (isBottom) assertEquals(1f, m.scrollFraction, 0.0001f)
                prevOffset = m.thumbOffsetPx
            }
        }

        // Binary-search drag targets map accurately onto variable-height items.
        val topTarget = computeWeightedLazyScrollTarget(weights, prefix, 0f, 0f, viewport, 0f, 0f, ignoreAfterPadding = true)
        assertEquals(0, topTarget.itemIndex)
        assertEquals(0, topTarget.itemOffsetPx)

        val midTarget = computeWeightedLazyScrollTarget(weights, prefix, 0.5f, 0f, viewport, 0f, 0f, ignoreAfterPadding = true)
        // total=3310, maxScroll=2310, target=1155 -> prefix[3]=1040..1690 -> index 3, offset 115
        assertEquals(3, midTarget.itemIndex)
        assertEquals(115, midTarget.itemOffsetPx)

        val bottomTarget = computeWeightedLazyScrollTarget(weights, prefix, 1f, 0f, viewport, 0f, 0f, ignoreAfterPadding = true)
        assertEquals(weights.lastIndex, bottomTarget.itemIndex)
    }

    @Test
    fun windowedScrollbarMapsFullDocumentCoordinatesAndCrossWindowTargets() {
        val full = 500_000
        val viewport = 1000f
        val windowMax = 4000f
        val top = computeWindowedScrollbarMetrics(
            viewportSizePx = viewport,
            windowStart = 0,
            windowEnd = 36_000,
            fullLength = full,
            windowScrollOffsetPx = 0f,
            windowMaxScrollPx = windowMax,
            minThumbSizePx = 64f,
            verticalPaddingPx = 8f,
        )
        assertTrue(top.visible)
        assertEquals(0f, top.scrollFraction, 0.001f)

        val mid = computeWindowedScrollbarMetrics(
            viewportSizePx = viewport,
            windowStart = 230_000,
            windowEnd = 266_000,
            fullLength = full,
            windowScrollOffsetPx = 2000f,
            windowMaxScrollPx = windowMax,
            minThumbSizePx = 64f,
            verticalPaddingPx = 8f,
        )
        assertTrue(mid.scrollFraction in 0.45f..0.55f)

        val bottom = computeWindowedScrollbarMetrics(
            viewportSizePx = viewport,
            windowStart = 464_000,
            windowEnd = full,
            fullLength = full,
            windowScrollOffsetPx = windowMax,
            windowMaxScrollPx = windowMax,
            minThumbSizePx = 64f,
            verticalPaddingPx = 8f,
        )
        assertEquals(1f, bottom.scrollFraction, 0.001f)
        assertTrue(bottom.thumbOffsetPx > mid.thumbOffsetPx && mid.thumbOffsetPx > top.thumbOffsetPx)

        // Short single-window doc that fits viewport hides scrollbar.
        val fits = computeWindowedScrollbarMetrics(1000f, 0, 200, 200, 0f, 0f, 64f)
        assertFalse(fits.visible)

        // Dragging inside current window maps to local scroll fraction without relocating.
        val inWin = mapWindowedScrollFractionToTarget(
            fraction = 0.50f,
            windowStart = 230_000,
            windowEnd = 266_000,
            fullLength = full,
            windowScrollExtentPx = viewport,
            windowMaxScrollPx = windowMax,
        )
        assertTrue(inWin.withinCurrentWindow)
        assertTrue(inWin.localScrollFraction in 0.1f..0.9f)

        // Dragging far outside current window requests cross-window relocation.
        val outWin = mapWindowedScrollFractionToTarget(
            fraction = 0.90f,
            windowStart = 0,
            windowEnd = 36_000,
            fullLength = full,
            windowScrollExtentPx = viewport,
            windowMaxScrollPx = windowMax,
        )
        assertFalse(outWin.withinCurrentWindow)
        assertTrue(outWin.fullOffset > 400_000)
    }
}
