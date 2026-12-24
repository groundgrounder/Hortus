// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.app.Activity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.DebugProbes.debugItemBounds
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.model.DiagramItem
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.reader.model.ReaderCallbacks
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.model.ScrollTarget
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.buildWeightPrefixSums
import io.github.groundgrounder.hortus.ui.estimateReaderItemWeights
import io.github.groundgrounder.hortus.ui.verticalScrollbar
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest

@Composable
internal fun ReaderDetail(
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    bodySizePx: Float,
    callbacks: ReaderCallbacks,
    palette: ReaderPalette,
    dark: Boolean,
    modifier: Modifier = Modifier,
    tablet: Boolean = false,
    focused: Boolean = true,
) {
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    Column(modifier) {
        val content = state.content
        if (content?.readOnlyReason != null) {
            ReadOnlyBanner(content)
        }
        BoxWithConstraints(Modifier.fillMaxWidth().weight(1f)) {
            val columnWidth = if (tablet && content?.isMmd != true) maxWidth.coerceAtMost(740.dp) else maxWidth
            val sidePadding = ((maxWidth - columnWidth) / 2).coerceAtLeast(0.dp)
            val density = LocalDensity.current
            val gutter = if (content?.isMmd == true) 8.dp else 24.dp
            val contentWidth = with(density) { (columnWidth - gutter * 2).roundToPx() }.coerceAtLeast(1)
            val typography = ReaderTypography(
                font = if (content?.isPlainText == true) ReaderFont.MONO else settings.readerFont,
                spacing = settings.readerSpacing.multiplier,
                tablet = tablet,
            )
            CompositionLocalProvider(LocalReaderTypography provides typography) {
                ReaderContent(
                    viewModel = viewModel,
                    content = content,
                    loading = state.loading,
                    scrollTarget = state.scrollTarget,
                    openSequence = state.openSequence,
                    embedVersion = state.embedVersion,
                    bodySizePx = bodySizePx,
                    dark = dark,
                    palette = palette,
                    callbacks = callbacks,
                    contentWidthPx = contentWidth,
                    bottomPadding = maxHeight + 72.dp,
                    horizontalPadding = sidePadding + gutter,
                    focused = focused,
                )
            }
        }
    }
}

@Composable
internal fun ReadOnlyBanner(content: NoteContent) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceVariant)
            .padding(horizontal = 20.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            if (content.externalPreview) {
                stringResource(R.string.reader_external_preview)
            } else {
                stringResource(
                    R.string.reader_read_only_reason,
                    content.readOnlyReason ?: "",
                )
            },
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun ReaderContent(
    viewModel: ReaderViewModel,
    content: NoteContent?,
    loading: Boolean,
    scrollTarget: ScrollTarget?,
    openSequence: Long,
    embedVersion: Long,
    bodySizePx: Float,
    dark: Boolean,
    palette: ReaderPalette,
    callbacks: ReaderCallbacks,
    contentWidthPx: Int,
    bottomPadding: Dp,
    horizontalPadding: Dp,
    focused: Boolean,
) {
    if (content == null) return
    LaunchedEffect(contentWidthPx, focused) {
        if (focused) viewModel.setContentWidth(contentWidthPx)
    }
    val typography = LocalReaderTypography.current
    val density = LocalDensity.current
    val metrics = remember(bodySizePx, density.density, typography.spacing) {
        ReaderTypographyMetrics.compute(bodySizePx, density.density, typography.spacing)
    }
    val topPaddingDp = with(density) { metrics.containerTopPaddingPx.toDp() }
    val itemVerticalPaddingDp = with(density) { metrics.itemVerticalPaddingPx.toDp() }
    val visibleTextViews = remember(content.path) { mutableMapOf<String, ReaderTextView>() }
    val initialTarget = remember(content.path) { scrollTarget ?: viewModel.restoreTarget(content) }
    val listState = remember(content.path) {
        LazyListState(
            firstVisibleItemIndex = initialTarget?.itemIndex?.coerceAtLeast(0) ?: 0,
            firstVisibleItemScrollOffset = initialTarget?.offsetPx?.coerceAtLeast(0) ?: 0,
        )
    }
    var highlight by remember(content.path) { mutableStateOf<IntRange?>(null) }
    var sourceAnchor by remember(content.path) { mutableStateOf(initialTarget?.sourceAnchor) }
    var anchorOffsetPx by remember(content.path) { mutableStateOf(initialTarget?.offsetPx ?: 0) }
    var measuredOffset by remember(content.path, openSequence) { mutableStateOf<Pair<Int, Int>?>(null) }
    LaunchedEffect(scrollTarget?.requestId, scrollTarget, content.items.size, openSequence) {
        val target = scrollTarget ?: return@LaunchedEffect
        if (content.items.isEmpty()) return@LaunchedEffect
        val index = target.itemIndex.coerceIn(content.items.indices)
        highlight = target.highlightSource
        sourceAnchor = target.sourceAnchor
        anchorOffsetPx = target.offsetPx.coerceAtLeast(0)
        listState.scrollToItem(index, target.offsetPx)
        if (focused) viewModel.consumeScrollTarget(target.requestId)
    }
    LaunchedEffect(measuredOffset) {
        measuredOffset?.let { (index, offset) ->
            sourceAnchor = null
            anchorOffsetPx = 0
            listState.scrollToItem(index, offset)
        }
    }
    LaunchedEffect(highlight, openSequence) {
        if (highlight != null) {
            delay(1_900)
            highlight = null
        }
    }
    LaunchedEffect(listState, content) {
        snapshotFlow {
            if (listState.layoutInfo.visibleItemsInfo.isEmpty()) null
            else listState.firstVisibleItemIndex to listState.firstVisibleItemScrollOffset
        }.collect { value ->
            if (value != null) {
                content.items.getOrNull(value.first)?.let { item ->
                    val scrollOffset = value.second.coerceAtLeast(0)
                    val tv = (item as? TextItem)?.let { visibleTextViews[it.key] }
                    val layout = tv?.layout
                    val (sourceOffset, lineOffsetPx) = if (item is TextItem && tv != null && layout != null && layout.lineCount > 0) {
                        if (scrollOffset < tv.totalPaddingTop) {
                            item.sourceStart to scrollOffset
                        } else {
                            val localY = (scrollOffset - tv.totalPaddingTop).coerceAtLeast(0)
                            val line = layout.getLineForVertical(localY).coerceIn(0, layout.lineCount - 1)
                            val displayOffset = layout.getLineStart(line)
                            val mappedSource = displayOffsetToSourceOffset(item, displayOffset, content.sourceText.length)
                            val lineTopInItem = tv.totalPaddingTop + layout.getLineTop(line)
                            mappedSource to (scrollOffset - lineTopInItem).coerceAtLeast(0)
                        }
                    } else {
                        item.sourceStart to scrollOffset
                    }
                    viewModel.updateAnchor(
                        path = content.path,
                        blockId = item.blockId,
                        offsetPx = scrollOffset,
                        focused = focused,
                        sourceOffset = sourceOffset,
                        lineOffsetPx = lineOffsetPx,
                    )
                }
            }
        }
    }
    if (DebugProbes.enabled && focused) {
        LaunchedEffect(listState, content) {
            snapshotFlow {
                listState.layoutInfo.visibleItemsInfo.count { info ->
                    content.items.getOrNull(info.index) is DiagramItem
                }
            }.collectLatest { count ->
                DebugProbes.setVisibleDiagramCount(count)
            }
        }
    }
    val activity = LocalContext.current as? Activity
    LaunchedEffect(openSequence, content.revision, focused) {
        if (!focused) return@LaunchedEffect
        withFrameNanos { }
        viewModel.markFirstFrame()
        // reportFullyDrawn 在独立 UI 消息里调用，随后再排一帧，Macrobenchmark
        // 才能把这次上报关联到之后的 RenderThread 帧切片。
        withFrameNanos { }
        val decor = activity?.window?.decorView ?: return@LaunchedEffect
        decor.post {
            viewModel.markFullyDrawn()
            activity.reportFullyDrawn()
            decor.invalidate()
        }
    }
    val ancestors = remember(content.path) { listOf(content.path) }
    val itemWeights = remember(content.path, content.revision, contentWidthPx, bodySizePx, typography.spacing, density.density) {
        estimateReaderItemWeights(content.items, contentWidthPx, bodySizePx, density.density, typography.spacing)
    }
    val weightPrefixSums = remember(itemWeights) {
        buildWeightPrefixSums(itemWeights)
    }
    CompositionLocalProvider(LocalVisibleTextViewRegistry provides visibleTextViews) {
        Box(Modifier.fillMaxSize()) {
            LazyColumn(
                state = listState,
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScrollbar(listState, itemWeights, weightPrefixSums, ignoreAfterPadding = true),
                contentPadding = PaddingValues(
                    start = horizontalPadding,
                    end = horizontalPadding,
                    top = topPaddingDp,
                    bottom = bottomPadding,
                ),
            ) {
                itemsIndexed(
                    content.items,
                    key = { _, item -> item.key },
                ) { index, item ->
                    val range = highlight?.takeIf {
                        it.first < item.sourceStart + item.sourceLength && it.last >= item.sourceStart
                    }
                    val measureSource = sourceAnchor?.takeIf {
                        it in item.sourceStart until item.sourceStart + item.sourceLength
                    }
                    val lineMeasure: ((Int) -> Unit)? = when {
                        measureSource != null -> { offset -> measuredOffset = index to (offset + anchorOffsetPx) }
                        range != null && range.first in item.sourceStart until item.sourceStart + item.sourceLength ->
                            { offset -> if (offset > 0) measuredOffset = index to offset }
                        else -> null
                    }
                    ReaderItemView(
                        item = item,
                        engineText = content.sourceText,
                        contentWidth = contentWidthPx,
                        bodySizePx = bodySizePx,
                        dark = dark,
                        palette = palette,
                        renderBridge = viewModel.renderBridge,
                        vaultPath = content.vaultPath,
                        notePath = content.path,
                        revision = content.revision,
                        embedVersion = embedVersion,
                        ancestors = ancestors,
                        callbacks = if (focused && !content.externalPreview && content.readOnlyReason == null) {
                            callbacks
                        } else {
                            callbacks.copy(onDoubleTapEdit = null)
                        },
                        modifier = Modifier
                            .then(
                                if (range != null && item !is TextItem) Modifier.background(palette.tagBackground)
                                else Modifier,
                            )
                            .padding(vertical = itemVerticalPaddingDp)
                            .debugItemBounds(item.key, item.blockId),
                        sourceHighlight = range,
                        measureSource = measureSource,
                        onSourceLineMeasured = lineMeasure,
                    )
                }
            }
            if (loading) {
                CircularProgressIndicator(Modifier.align(Alignment.TopCenter).padding(8.dp).size(20.dp))
            }
        }
    }
}
