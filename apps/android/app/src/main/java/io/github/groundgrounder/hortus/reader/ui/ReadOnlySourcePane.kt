// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.graphics.Typeface
import android.text.SpannableString
import android.text.Spanned
import android.util.TypedValue
import android.view.Gravity
import android.view.ViewGroup
import android.widget.TextView
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.DocumentSession
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.reader.editor.EditorAnalysis
import io.github.groundgrounder.hortus.reader.editor.EditorAnalyzer
import io.github.groundgrounder.hortus.reader.editor.EditorHeavyDocPolicy
import io.github.groundgrounder.hortus.reader.editor.EditorTextSpan
import io.github.groundgrounder.hortus.reader.editor.READ_ONLY_CHUNK_LINES
import io.github.groundgrounder.hortus.reader.editor.READ_ONLY_MAX_CACHED_CHUNKS
import io.github.groundgrounder.hortus.reader.editor.SourceChunk
import io.github.groundgrounder.hortus.reader.editor.TextLineSpacingSpan
import io.github.groundgrounder.hortus.reader.editor.isValidParagraphBoundary
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ScrollTarget
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.verticalScrollbar
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlin.math.ceil

/**
 * 阅读态 + 源码模式下的只读等宽源码视图：
 * 后台按 chunk（默认 60 行）分段高亮并用 LazyColumn 虚拟化展示，
 * 保留文本选择、滚动锚点、平板 740 dp 居中列宽与大纲/源码偏移跳转。
 */
@Composable
internal fun ReadOnlySourcePane(
    viewModel: ReaderViewModel,
    content: NoteContent,
    bodySize: Float,
    palette: ReaderPalette,
    tablet: Boolean,
    modifier: Modifier = Modifier,
    scrollTarget: ScrollTarget? = null,
) {
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val density = LocalDensity.current
    val gutter = with(density) { 24.dp.roundToPx() }
    val sourceText = content.sourceText
    val sourceHash = sourceText.hashCode()
    val chunks = remember(content.path, content.vaultPath, content.revision, sourceText.length, sourceHash) {
        EditorHeavyDocPolicy.splitSourceChunks(sourceText, READ_ONLY_CHUNK_LINES)
    }
    val docMetrics = remember(content.path, content.vaultPath, content.revision, sourceText.length, sourceHash) {
        EditorHeavyDocPolicy.measureDocument(sourceText)
    }
    var analysis by remember(content.path, content.vaultPath, content.revision, sourceText.length, sourceHash) {
        mutableStateOf<EditorAnalysis?>(null)
    }
    val styledChunks = remember(
        content.path,
        content.vaultPath,
        content.revision,
        sourceText.length,
        sourceHash,
        palette,
        bodySize,
        settings.readerSpacing.multiplier,
    ) {
        mutableStateMapOf<Int, StyledSourceChunk>()
    }
    val chunkTextViews = remember(content.path, content.vaultPath) {
        mutableMapOf<Int, TextView>()
    }
    val initialAnchor = remember(content.path, content.vaultPath) {
        viewModel.readOnlySourceAnchor(content.path)
    }
    val initialChunkIndex = remember(chunks, initialAnchor) {
        val offset = initialAnchor?.first ?: return@remember 0
        chunkIndexForOffset(chunks, offset)
    }
    val listState = remember(content.path, content.vaultPath) {
        LazyListState(
            firstVisibleItemIndex = initialChunkIndex,
            firstVisibleItemScrollOffset = initialAnchor?.second?.coerceAtLeast(0) ?: 0,
        )
    }

    Column(modifier) {
        if (content.readOnlyReason != null) {
            ReadOnlyBanner(content)
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            val columnWidth = if (tablet) maxWidth.coerceAtMost(740.dp) else maxWidth
            val width = with(density) { columnWidth.roundToPx() - 2 * gutter }.coerceAtLeast(1)

            LaunchedEffect(width) {
                viewModel.setContentWidth(width)
            }
            LaunchedEffect(content.path, content.vaultPath, content.revision, sourceText.length, sourceHash, docMetrics.isHeavy) {
                if (docMetrics.isHeavy) {
                    analysis = null
                    return@LaunchedEffect
                }
                var session: DocumentSession? = null
                try {
                    val parsed = withContext(Dispatchers.IO) {
                        val document = viewModel.openEditorDocument(content)
                        session = document
                        EditorAnalyzer(document, content).analyze(
                            next = sourceText,
                            textRevision = content.revision,
                            width = width,
                            bodySize = bodySize,
                            preview = false,
                            heavyOverride = false,
                        )
                    }
                    analysis = parsed
                } catch (failure: Exception) {
                    if (failure is CancellationException) throw failure
                    analysis = null
                } finally {
                    withContext(NonCancellable + Dispatchers.IO) { session?.close() }
                }
            }

            // Prepare highlighted Spannable only for visible chunks + small buffer off the main thread.
            val activeAnalysis = analysis?.takeIf { it.text.length == sourceText.length }
            LaunchedEffect(listState, chunks, activeAnalysis, palette, bodySize, settings.readerSpacing.multiplier) {
                val targetHighlighted = activeAnalysis != null
                val targetRevision = activeAnalysis?.revision ?: -1L
                snapshotFlow {
                    val info = listState.layoutInfo.visibleItemsInfo
                    if (info.isEmpty()) 0..minOf(2, chunks.lastIndex)
                    else {
                        val first = (info.first().index - 2).coerceAtLeast(0)
                        val last = (info.last().index + 2).coerceAtMost(chunks.lastIndex)
                        first..last
                    }
                }.collect { window ->
                    for (index in window) {
                        val existing = styledChunks[index]
                        if (!EditorHeavyDocPolicy.shouldRebuildStyledChunk(
                                existingHighlighted = existing?.highlighted,
                                existingRevision = existing?.analysisRevision,
                                targetHighlighted = targetHighlighted,
                                targetRevision = targetRevision,
                            )
                        ) {
                            continue
                        }
                        val chunk = chunks.getOrNull(index) ?: continue
                        val built = withContext(Dispatchers.Default) {
                            buildSourceChunkSpannable(
                                sourceText = sourceText,
                                chunk = chunk,
                                analysis = activeAnalysis,
                                palette = palette,
                                bodySize = bodySize,
                                lineSpacing = settings.readerSpacing.multiplier,
                            )
                        }
                        styledChunks[index] = StyledSourceChunk(
                            text = built,
                            highlighted = targetHighlighted,
                            analysisRevision = targetRevision,
                        )
                    }
                    EditorHeavyDocPolicy.pruneChunkCache(styledChunks, window, READ_ONLY_MAX_CACHED_CHUNKS)
                }
            }

            LaunchedEffect(listState, chunks) {
                snapshotFlow {
                    val info = listState.layoutInfo.visibleItemsInfo
                    if (info.isEmpty()) null
                    else info.first().index to listState.firstVisibleItemScrollOffset
                }.collect { pair ->
                    val (index, offsetPx) = pair ?: return@collect
                    val chunk = chunks.getOrNull(index) ?: return@collect
                    viewModel.updateReadOnlySourceAnchor(content.path, chunk.startOffset, offsetPx)
                }
            }

            LaunchedEffect(scrollTarget, chunks) {
                val target = scrollTarget ?: return@LaunchedEffect
                val offset = (target.sourceAnchor
                    ?: content.items.getOrNull(target.itemIndex)?.sourceStart
                    ?: 0).coerceIn(0, sourceText.length)
                val targetChunkIndex = chunkIndexForOffset(chunks, offset)
                val chunk = chunks.getOrNull(targetChunkIndex)
                listState.scrollToItem(targetChunkIndex, 0)
                if (chunk != null) {
                    val expectedLen = chunkDisplaySlice(sourceText, chunk).length
                    var exactOffsetPx: Int? = null
                    for (attempt in 0 until 12) {
                        withFrameNanos { }
                        val targetView = chunkTextViews[targetChunkIndex] ?: continue
                        val layout = targetView.layout ?: continue
                        if (layout.lineCount <= 0 || targetView.text.length < expectedLen) continue
                        val localOffset = (offset - chunk.startOffset).coerceIn(0, targetView.text.length)
                        val line = layout.getLineForOffset(localOffset)
                        exactOffsetPx = layout.getLineTop(line).coerceAtLeast(0)
                        break
                    }
                    if (exactOffsetPx != null && exactOffsetPx > 0) {
                        listState.scrollToItem(targetChunkIndex, exactOffsetPx)
                    }
                }
                viewModel.consumeScrollTarget(target.requestId)
            }

            val bodyDescription = androidx.compose.ui.res.stringResource(R.string.source_view_body)
            LazyColumn(
                state = listState,
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScrollbar(listState)
                    .padding(horizontal = (maxWidth - columnWidth) / 2)
                    .semantics { contentDescription = bodyDescription },
                contentPadding = PaddingValues(top = 24.dp, bottom = 24.dp),
            ) {
                itemsIndexed(chunks, key = { _, chunk -> chunk.index }) { _, chunk ->
                    val chunkText = styledChunks[chunk.index]?.text
                        ?: remember(chunk.index, content.revision, sourceText.length, sourceHash) {
                            chunkDisplaySlice(sourceText, chunk)
                        }
                    AndroidView(
                        factory = { context ->
                            TextView(context).apply {
                                layoutParams = ViewGroup.LayoutParams(
                                    ViewGroup.LayoutParams.MATCH_PARENT,
                                    ViewGroup.LayoutParams.WRAP_CONTENT,
                                )
                                gravity = Gravity.TOP or Gravity.START
                                typeface = Typeface.MONOSPACE
                                setTextIsSelectable(true)
                                isFocusable = false
                                isFocusableInTouchMode = false
                                isVerticalScrollBarEnabled = false
                                setLineSpacing(0f, 1.0f)
                                setBackgroundColor(android.graphics.Color.TRANSPARENT)
                            }
                        },
                        update = { view ->
                            chunkTextViews[chunk.index] = view
                            view.setTextColor(palette.textArgb)
                            view.highlightColor = palette.accent.copy(alpha = 0.26f).toArgb()
                            if (view.textSize != bodySize) {
                                view.setTextSize(TypedValue.COMPLEX_UNIT_PX, bodySize)
                            }
                            if (view.paddingLeft != gutter) {
                                view.setPadding(gutter, 0, gutter, 0)
                            }
                            val desiredStrategy = if (chunk.hasLongLine || docMetrics.isHeavy) {
                                android.graphics.text.LineBreaker.BREAK_STRATEGY_SIMPLE
                            } else {
                                android.graphics.text.LineBreaker.BREAK_STRATEGY_HIGH_QUALITY
                            }
                            if (view.breakStrategy != desiredStrategy) {
                                view.breakStrategy = desiredStrategy
                            }
                            if (view.tag !== chunkText) {
                                view.tag = chunkText
                                view.setText(chunkText, TextView.BufferType.SPANNABLE)
                            }
                        },
                        onRelease = { view ->
                            if (chunkTextViews[chunk.index] === view) {
                                chunkTextViews.remove(chunk.index)
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
}

private data class StyledSourceChunk(
    val text: SpannableString,
    val highlighted: Boolean,
    val analysisRevision: Long,
)

private fun chunkIndexForOffset(chunks: List<SourceChunk>, offset: Int): Int {
    if (chunks.isEmpty()) return 0
    val clamped = offset.coerceAtLeast(0)
    var low = 0
    var high = chunks.lastIndex
    while (low <= high) {
        val mid = (low + high) ushr 1
        val chunk = chunks[mid]
        when {
            clamped < chunk.startOffset -> high = mid - 1
            clamped >= chunk.endOffset && mid < chunks.lastIndex -> low = mid + 1
            else -> return mid
        }
    }
    return 0
}

private fun chunkDisplaySlice(sourceText: String, chunk: SourceChunk): CharSequence {
    var end = chunk.endOffset.coerceIn(0, sourceText.length)
    val start = chunk.startOffset.coerceIn(0, end)
    // Trim the chunk's trailing newline so LazyColumn items do not show a blank extra line between chunks.
    if (end > start && sourceText[end - 1] == '\n') {
        end--
        if (end > start && sourceText[end - 1] == '\r') end--
    } else if (end > start && sourceText[end - 1] == '\r') {
        end--
    }
    return sourceText.substring(start, end)
}

private fun buildSourceChunkSpannable(
    sourceText: String,
    chunk: SourceChunk,
    analysis: EditorAnalysis?,
    palette: ReaderPalette,
    bodySize: Float,
    lineSpacing: Float,
): SpannableString {
    val slice = chunkDisplaySlice(sourceText, chunk).toString()
    val result = SpannableString(slice)
    if (slice.isEmpty()) return result
    val maxSpacingRefHeightPx = ceil(bodySize * 2.1f).toInt().coerceAtLeast(1)
    if (lineSpacing > 1.0f) {
        val flags = if (isValidParagraphBoundary(slice, 0, slice.length)) {
            Spanned.SPAN_PARAGRAPH
        } else {
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
        }
        result.setSpan(TextLineSpacingSpan(lineSpacing, maxSpacingRefHeightPx), 0, slice.length, flags)
    }
    if (analysis != null) {
        val projection = analysis.projection
        val chunkStart = chunk.startOffset
        val chunkEnd = chunkStart + slice.length
        for (line in chunk.startLine..chunk.endLine.coerceAtMost(projection.lineCount - 1)) {
            for (run in projection.lineRuns(line)) {
                if (run.mask == 0 || run.range.length <= 0) continue
                val start = (maxOf(run.range.start, chunkStart) - chunkStart).coerceIn(0, slice.length)
                val end = (minOf(run.range.end, chunkEnd) - chunkStart).coerceIn(start, slice.length)
                if (end > start) {
                    result.setSpan(
                        EditorTextSpan(run.mask, palette, sourceMode = true),
                        start,
                        end,
                        Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
                    )
                }
            }
        }
    }
    return result
}
