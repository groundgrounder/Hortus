// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.graphics.Typeface
import android.os.SystemClock
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.MarkdownFormatAction
import io.github.groundgrounder.hortus.core.applyMarkdownFormat
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ScrollTarget
import io.github.groundgrounder.hortus.reader.render.DiagramStateBus
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.ui.ReadOnlyBanner
import io.github.groundgrounder.hortus.ui.EditorScrollbarState
import io.github.groundgrounder.hortus.ui.verticalScrollbar
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private data class TextAnalysisRequest(
    val text: String,
    val textRevision: Long,
    val width: Int,
    val bodySize: Float,
    val preview: Boolean,
    val windowGeneration: Long,
    val allowFrontmatter: Boolean,
    val initialFence: PrefixFenceState?,
)

private data class PreviewKey(
    val width: Int,
    val bodySize: Float,
    val dark: Boolean,
    val paletteArgb: Int,
    val diagramVersion: Int,
)

private data class PreviewRequest(
    val analysis: EditorAnalysis?,
    val preview: Boolean,
    val width: Int,
    val bodySize: Float,
    val dark: Boolean,
    val paletteArgb: Int,
    val visibleLines: IntRange?,
    val diagramVersion: Int,
)

private data class PreviewBatch(
    val analysis: EditorAnalysis,
    val previews: List<EditorPreview>,
    val previewKey: PreviewKey,
    val incremental: Boolean,
    val seq: Long,
)

private data class SearchMatchState(
    val query: String,
    val matches: List<SourceRange>,
)

private data class PendingSlideAnchor(
    val fullOffset: Int,
    val inlinePx: Int,
    val fromGeneration: Long,
)

@Composable
internal fun EditorPane(
    viewModel: ReaderViewModel,
    content: NoteContent,
    edit: EditState,
    bodySize: Float,
    palette: ReaderPalette,
    dark: Boolean,
    tablet: Boolean,
    modifier: Modifier,
    scrollTarget: ScrollTarget? = null,
    findOpen: Boolean = false,
    onFindOpenChange: (Boolean) -> Unit = {},
    onTableOverlayChange: ((@Composable () -> Unit)?) -> Unit = {},
    readOnly: Boolean = false,
    focused: Boolean = true,
) {
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val markdown = !content.isMmd && !content.isPlainText
    val effectiveSourceMode = readOnly || edit.sourceMode
    val font = when (settings.readerFont) {
        ReaderFont.SANS -> Typeface.DEFAULT
        ReaderFont.SERIF -> Typeface.SERIF
        ReaderFont.MONO -> Typeface.MONOSPACE
    }

    // 只读源码态下同样按需启用透明滑窗（避免 5 MB 全文直接塞入单一 EditText）。
    val readOnlyBuffer = remember(readOnly, content.path, content.vaultPath, content.revision) {
        if (!readOnly) null
        else {
            val metrics = EditorHeavyDocPolicy.measureDocument(content.sourceText)
            if (metrics.requiresWindowedEditor) {
                WindowedTextBuffer.fromText(content.sourceText, edit.initialOffset, metrics)
            } else null
        }
    }
    var readOnlyWindowVersion by remember(readOnly, content.path, content.vaultPath, content.revision) {
        mutableIntStateOf(0)
    }
    var readOnlyWindowState by remember(readOnly, content.path, content.vaultPath, content.revision) {
        mutableStateOf(readOnlyBuffer?.snapshot())
    }
    var readOnlyField by remember(readOnly, content.path, content.vaultPath, content.revision) {
        val text = readOnlyBuffer?.currentWindowText ?: if (readOnly) content.sourceText else ""
        mutableStateOf(TextFieldValue(text))
    }

    val activeField = if (readOnly) readOnlyField else edit.field
    val activeWindow = if (readOnly) readOnlyWindowState else edit.window
    val windowed = activeWindow != null
    val latestWindow by rememberUpdatedState(activeWindow)
    val latestReadOnly by rememberUpdatedState(readOnly)
    val latestFocused by rememberUpdatedState(focused)

    var editor by remember { mutableStateOf<NativeEditor?>(null) }
    var editorTextRevision by remember(edit.sessionId, readOnly) { mutableLongStateOf(0L) }
    var lastLoadedWindowGen by remember(edit.sessionId, readOnly) {
        mutableLongStateOf(activeWindow?.windowGeneration ?: 0L)
    }
    var visibleLines by remember(edit.sessionId, readOnly) { mutableStateOf<IntRange?>(null) }
    var activeHasLongLines by remember(edit.sessionId, readOnly) {
        mutableStateOf(EditorHeavyDocPolicy.measureDocument(activeField.text).hasLongLines)
    }
    LaunchedEffect(edit.sessionId, readOnly, activeField.text.length, activeWindow?.windowGeneration) {
        val hasLong = withContext(Dispatchers.Default) {
            EditorHeavyDocPolicy.measureDocument(activeField.text).hasLongLines
        }
        activeHasLongLines = hasLong
    }
    var latestAnalysis by remember(edit.sessionId, readOnly) { mutableStateOf<EditorAnalysis?>(null) }
    var activeAnalyzerRef by remember(edit.sessionId, readOnly) { mutableStateOf<EditorAnalyzer?>(null) }
    var previewBatch by remember(edit.sessionId, readOnly) { mutableStateOf<PreviewBatch?>(null) }
    val initialLocalOffset = remember(edit.sessionId, readOnly) {
        val win = activeWindow
        if (win != null) {
            (edit.initialOffset - win.windowStart).coerceIn(0, activeField.text.length)
        } else {
            edit.initialOffset.coerceIn(0, activeField.text.length)
        }
    }
    val initialAnchorOffset = remember(edit.sessionId, readOnly) {
        edit.initialOffset.takeIf { it > 0 } ?: activeField.selection.min
    }
    val effectiveHasLongLines = activeHasLongLines || latestAnalysis?.hasLongLines == true
    val latestPalette by rememberUpdatedState(palette)
    var lastOutlinePushMs by remember(edit.sessionId, readOnly) { mutableLongStateOf(0L) }
    var canUndo by remember { mutableStateOf(false) }
    var canRedo by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var replacement by remember { mutableStateOf("") }
    var resultIndex by remember { mutableStateOf(0) }
    var wasFindOpen by remember { mutableStateOf(findOpen) }
    var activeTable by remember { mutableStateOf<TableEditorSession?>(null) }
    var committingTable by remember { mutableStateOf(false) }
    var pendingWindowJump by remember(edit.sessionId, readOnly) { mutableStateOf<Pair<Long, Int>?>(null) }
    var pendingLocalFind by remember(edit.sessionId, readOnly) { mutableStateOf<SourceRange?>(null) }
    var pendingSlideAnchor by remember(edit.sessionId, readOnly) { mutableStateOf<PendingSlideAnchor?>(null) }
    val latestActiveTable by rememberUpdatedState(activeTable != null)
    val latestPendingSlide by rememberUpdatedState(pendingSlideAnchor != null)
    val scrollbarState = remember(edit.sessionId, readOnly) { EditorScrollbarState() }
    val scope = rememberCoroutineScope()
    val currentText = activeField.text
    val effectiveFindOpen = !readOnly && findOpen
    var searchResult by remember(edit.sessionId, readOnly) { mutableStateOf(SearchMatchState("", emptyList())) }
    var pendingJumpAfterMatch by remember(edit.sessionId, readOnly) { mutableStateOf(false) }
    var pendingReplaceSeekOffset by remember(edit.sessionId, readOnly) { mutableStateOf<Int?>(null) }
    val matches = if (effectiveFindOpen && searchResult.query == query) searchResult.matches else emptyList()

    fun relocateCurrentWindow(
        targetFullOffset: Int,
        centerBias: Float = 0.25f,
        preserveSelectionFullOffset: Int? = null,
    ): Boolean {
        return if (readOnly) {
            val buf = readOnlyBuffer ?: return false
            val prevGen = readOnlyWindowState?.windowGeneration ?: -1L
            val next = buf.relocateToOffset(targetFullOffset, centerBias = centerBias)
            readOnlyWindowState = next
            readOnlyField = TextFieldValue(buf.currentWindowText)
            if (next.windowGeneration > prevGen) {
                readOnlyWindowVersion += 1
                true
            } else false
        } else {
            val prevGen = latestWindow?.windowGeneration ?: -1L
            val next = viewModel.relocateEditorWindow(
                edit.sessionId,
                targetFullOffset,
                centerBias = centerBias,
                preserveSelectionFullOffset = preserveSelectionFullOffset,
            )
            next != null && next.windowGeneration > prevGen
        }
    }

    DisposableEffect(scrollbarState, editor) {
        scrollbarState.onLocalScrollFraction = { fraction ->
            editor?.scrollToLocalFraction(fraction)
        }
        scrollbarState.onRelocateWindow = { targetFullOffset ->
            val view = editor
            val win = latestWindow
            if (win != null && (latestReadOnly || view?.isComposing() != true) && !latestActiveTable) {
                if (!latestReadOnly) view?.publish()
                pendingSlideAnchor = null
                relocateCurrentWindow(
                    targetFullOffset = targetFullOffset,
                    centerBias = 0.1f,
                    preserveSelectionFullOffset = if (latestReadOnly) null else {
                        val caret = (win.windowStart + (view?.currentSelection()?.start ?: 0)).coerceIn(0, win.fullLength)
                        caret
                    },
                )
            }
        }
        onDispose {
            scrollbarState.onLocalScrollFraction = {}
            scrollbarState.onRelocateWindow = {}
        }
    }

    fun navigateToMatch(hit: SourceRange) {
        val win = latestWindow
        if (win != null) {
            if (hit.start >= win.windowStart && hit.end <= win.windowEnd) {
                pendingLocalFind = null
                editor?.find(SourceRange(hit.start - win.windowStart, hit.end - win.windowStart))
            } else if (editor?.isComposing() != true) {
                editor?.publish()
                pendingLocalFind = hit
                relocateCurrentWindow(hit.start)
            }
        } else {
            editor?.find(hit)
        }
    }

    LaunchedEffect(effectiveFindOpen, currentText, query, activeWindow?.windowGeneration, activeWindow?.fullLength, edit.sessionId) {
        if (!effectiveFindOpen || query.isEmpty()) {
            searchResult = SearchMatchState("", emptyList())
            pendingJumpAfterMatch = false
            pendingReplaceSeekOffset = null
            pendingLocalFind = null
            return@LaunchedEffect
        }
        val activeQuery = query
        val found = withContext(Dispatchers.Default) {
            if (windowed) {
                viewModel.findInEditorBuffer(edit.sessionId, activeQuery)
            } else {
                EditorCommands.matches(currentText, activeQuery)
            }
        }
        searchResult = SearchMatchState(activeQuery, found)
        val seekOffset = pendingReplaceSeekOffset
        if (seekOffset != null) {
            pendingReplaceSeekOffset = null
            pendingJumpAfterMatch = false
            val nextIndex = found.indexOfFirst { it.start >= seekOffset }.coerceAtLeast(0)
            resultIndex = nextIndex
            found.getOrNull(nextIndex)?.let(::navigateToMatch)
        } else if (pendingJumpAfterMatch) {
            pendingJumpAfterMatch = false
            val start = (latestWindow?.windowStart ?: 0) + activeField.selection.min
            val nextIndex = found.indexOfFirst { it.start >= start }.coerceAtLeast(0)
            resultIndex = nextIndex
            found.getOrNull(nextIndex)?.let(::navigateToMatch)
        }
    }
    LaunchedEffect(effectiveFindOpen) {
        if (wasFindOpen && !effectiveFindOpen && !readOnly) editor?.requestFocus()
        wasFindOpen = effectiveFindOpen
    }
    LaunchedEffect(effectiveSourceMode, edit.sessionId) {
        if (effectiveSourceMode) activeTable = null
    }
    LaunchedEffect(editor, activeTable != null, readOnly) {
        val view = editor ?: return@LaunchedEffect
        if (readOnly) return@LaunchedEffect
        val open = activeTable != null
        view.isCursorVisible = !open
        if (open) view.clearFocus()
    }
    val index = if (matches.isEmpty()) -1 else resultIndex.coerceIn(matches.indices)
    val density = LocalDensity.current
    val gutter = with(density) { 24.dp.roundToPx() }
    val canChange = !readOnly && activeField.composition == null && !edit.saving

    fun openTableAtRange(view: NativeEditor, rawRange: SourceRange) {
        if (readOnly) return
        val text = view.text.toString()
        val parsed = TableModel.locateAndParse(text, rawRange) ?: return
        val (fullRange, model) = parsed
        activeTable = TableEditorSession(
            range = fullRange,
            model = model,
            originalSlice = text.substring(fullRange.start, fullRange.end),
        )
    }

    fun handleFormatAction(action: MarkdownFormatAction) {
        if (readOnly) return
        val view = editor ?: return
        if (action == MarkdownFormatAction.TABLE && markdown && !effectiveSourceMode) {
            val text = view.text.toString()
            val caret = view.currentSelection().start
            val existing = TableModel.findTableAtOffset(text, caret)
            if (existing != null) {
                val (fullRange, model) = existing
                activeTable = TableEditorSession(
                    range = fullRange,
                    model = model,
                    originalSlice = text.substring(fullRange.start, fullRange.end),
                )
                return
            }
            view.format(action)
            val updatedText = view.text.toString()
            val updatedCaret = view.currentSelection().start
            val inserted = TableModel.findTableAtOffset(updatedText, updatedCaret)
            if (inserted != null) {
                val (fullRange, model) = inserted
                activeTable = TableEditorSession(
                    range = fullRange,
                    model = model,
                    originalSlice = updatedText.substring(fullRange.start, fullRange.end),
                )
            }
            return
        }
        view.format(action)
    }

    fun commitTable(session: TableEditorSession, updatedModel: TableModel) {
        if (committingTable || readOnly) return
        val view = editor ?: run {
            activeTable = null
            return
        }
        val originalText = view.text.toString()
        if (session.range.end > originalText.length ||
            originalText.substring(session.range.start, session.range.end) != session.originalSlice
        ) {
            activeTable = null
            return
        }
        val serialized = updatedModel.serialize()
        committingTable = true
        scope.launch {
            try {
                val finalReplacement = reconcileTableWithSession(
                    analyzer = activeAnalyzerRef,
                    originalText = originalText,
                    tableRange = session.range,
                    serialized = serialized,
                )
                val latestText = view.text.toString()
                if (finalReplacement != session.originalSlice &&
                    session.range.end <= latestText.length &&
                    latestText.substring(session.range.start, session.range.end) == session.originalSlice
                ) {
                    val sel = view.currentSelection()
                    val delta = finalReplacement.length - session.range.length
                    val newDocLen = latestText.length + delta
                    val nextSelection = when {
                        sel.end <= session.range.start -> sel
                        sel.start >= session.range.end ->
                            EditorSelection((sel.start + delta).coerceIn(0, newDocLen), (sel.end + delta).coerceIn(0, newDocLen))
                        else -> {
                            val after = session.range.start + finalReplacement.length
                            val target = if (after < newDocLen && latestText.getOrNull(session.range.end) == '\n') {
                                after + 1
                            } else {
                                after
                            }.coerceIn(0, newDocLen)
                            EditorSelection(target)
                        }
                    }
                    view.replace(session.range, finalReplacement, nextSelection)
                }
            } finally {
                committingTable = false
                activeTable = null
            }
        }
    }

    fun findAt(target: Int) {
        if (matches.isEmpty()) return
        resultIndex = Math.floorMod(target, matches.size)
        navigateToMatch(matches[resultIndex])
    }

    fun replaceMatch() {
        val range = matches.getOrNull(index) ?: return
        val win = latestWindow
        if (win != null) {
            if (range.start >= win.windowStart && range.end <= win.windowEnd) {
                val localRange = SourceRange(range.start - win.windowStart, range.end - win.windowStart)
                val matchedText = currentText.substring(localRange.start, localRange.end)
                if (matchedText == replacement) {
                    resultIndex = Math.floorMod(index + 1, matches.size)
                    navigateToMatch(matches[resultIndex])
                    return
                }
                pendingReplaceSeekOffset = range.start + replacement.length
                editor?.replace(localRange, replacement)
            } else if (editor?.isComposing() != true) {
                editor?.publish()
                scope.launch {
                    pendingReplaceSeekOffset = range.start + replacement.length
                    viewModel.replaceRangeInEditorBuffer(edit.sessionId, range, replacement)
                }
            }
            return
        }
        val matchedText = currentText.substring(range.start, range.end)
        if (matchedText == replacement) {
            if (matches.isNotEmpty()) {
                resultIndex = Math.floorMod(index + 1, matches.size)
                editor?.find(matches[resultIndex])
            }
            return
        }
        pendingReplaceSeekOffset = range.start + replacement.length
        editor?.replace(range, replacement)
    }

    Column(modifier) {
        if (readOnly && content.readOnlyReason != null) {
            ReadOnlyBanner(content)
        }
        if (effectiveFindOpen) {
            EditorFindBar(
                query = query, replacement = replacement, index = index, count = matches.size,
                canChange = canChange,
                onQuery = {
                    query = it
                    pendingJumpAfterMatch = true
                },
                onReplacement = { replacement = it },
                previous = { findAt(index - 1) }, next = { findAt(index + 1) },
                replace = ::replaceMatch,
                replaceAll = {
                    val snapshotMatches = matches
                    if (snapshotMatches.isNotEmpty()) {
                        if (windowed) {
                            if (editor?.isComposing() != true) {
                                editor?.publish()
                                val activeQuery = query
                                val repl = replacement
                                scope.launch {
                                    viewModel.replaceAllInEditorBuffer(edit.sessionId, activeQuery, repl)
                                    resultIndex = 0
                                }
                            }
                        } else {
                            val updated = EditorCommands.replaceAll(currentText, snapshotMatches, replacement)
                            val (range, value) = EditorCommands.difference(currentText, updated)
                            editor?.replace(range, value)
                            resultIndex = 0
                        }
                    }
                },
                close = { onFindOpenChange(false) },
            )
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
            val columnWidth = if (tablet) maxWidth.coerceAtMost(740.dp) else maxWidth
            val sidePaddingPx = with(density) { ((maxWidth - columnWidth) / 2).coerceAtLeast(0.dp).roundToPx() }
            val width = with(density) { columnWidth.roundToPx() - 2 * gutter }.coerceAtLeast(1)
            val horizontalGutter = sidePaddingPx + gutter

            LaunchedEffect(width, readOnly, focused) {
                if (readOnly && focused) viewModel.setContentWidth(width)
            }

            val latestTextRequest by rememberUpdatedState(
                TextAnalysisRequest(
                    text = currentText,
                    textRevision = editorTextRevision,
                    width = width,
                    bodySize = bodySize,
                    preview = markdown && !effectiveSourceMode,
                    windowGeneration = activeWindow?.windowGeneration ?: 0L,
                    allowFrontmatter = (activeWindow?.windowStart ?: 0) == 0,
                    initialFence = activeWindow?.prefixFence,
                ),
            )
            // 管线 1：统一使用纯内存会话分析当前文本或 32–48 KB 活跃窗口（零第二份 5 MB 全文会话、零磁盘重读）。
            LaunchedEffect(edit.sessionId, content.path, content.vaultPath, readOnly) {
                var analyzer: EditorAnalyzer? = null
                var analyzerWindowGen = -1L
                var lastAnalyzedRevision = -1L
                var lastOutlineRevision = -1L
                try {
                    snapshotFlow { latestTextRequest }.collectLatest { request ->
                        if (request.textRevision <= 0L) return@collectLatest
                        try {
                            val firstRun = analyzer == null || analyzerWindowGen != request.windowGeneration
                            if (firstRun) {
                                val previous = analyzer
                                analyzer = null
                                activeAnalyzerRef = null
                                withContext(NonCancellable + Dispatchers.IO) {
                                    previous?.close()
                                    val document = viewModel.openMemoryDocument(
                                        vaultPath = content.vaultPath,
                                        path = content.path,
                                        text = request.text,
                                    )
                                    analyzer = EditorAnalyzer(document, content)
                                }
                                analyzerWindowGen = request.windowGeneration
                                activeAnalyzerRef = analyzer
                            } else if (lastAnalyzedRevision != request.textRevision) {
                                delay(45)
                            }
                            val activeAnalyzer = checkNotNull(analyzer)
                            val parsed = withContext(Dispatchers.IO) {
                                activeAnalyzer.analyze(
                                    next = request.text,
                                    textRevision = request.textRevision,
                                    width = request.width,
                                    bodySize = request.bodySize,
                                    preview = request.preview,
                                    allowFrontmatter = request.allowFrontmatter,
                                    initialFence = request.initialFence,
                                )
                            }
                            lastAnalyzedRevision = request.textRevision
                            latestAnalysis = parsed
                            if (!readOnly && !windowed) {
                                val outlineChanged = firstRun || lastOutlineRevision != request.textRevision
                                if (outlineChanged) {
                                    val waitMs = if (firstRun) {
                                        0L
                                    } else {
                                        (350L - (SystemClock.uptimeMillis() - lastOutlinePushMs)).coerceAtLeast(0L)
                                    }
                                    if (waitMs > 0L) delay(waitMs)
                                    val outlineRows = withContext(Dispatchers.IO) {
                                        runCatching { activeAnalyzer.outlineRows() }.getOrNull()
                                    }
                                    if (outlineRows != null) {
                                        lastOutlinePushMs = SystemClock.uptimeMillis()
                                        lastOutlineRevision = request.textRevision
                                        viewModel.updateLiveOutline(content.path, edit.sessionId, outlineRows)
                                    }
                                }
                            }
                        } catch (failure: CancellationException) {
                            throw failure
                        } catch (_: Exception) {
                            // Keep the analysis collector alive; the native editor stays usable after a single error.
                        }
                    }
                } finally {
                    activeAnalyzerRef = null
                    withContext(NonCancellable + Dispatchers.IO) { analyzer?.close() }
                }
            }
            // 滑窗编辑模式下保留全文轻量 O(N) 实时大纲扫描。
            if (!readOnly && windowed) {
                LaunchedEffect(edit.sessionId, content.path, content.vaultPath) {
                    var firstScan = true
                    snapshotFlow { editorTextRevision to (latestWindow?.windowGeneration ?: 0L) }
                        .collectLatest {
                            if (!firstScan) delay(220)
                            firstScan = false
                            val outlineRows = withContext(Dispatchers.Default) {
                                viewModel.scanEditorOutline(edit.sessionId)
                            }
                            if (outlineRows != null) {
                                lastOutlinePushMs = SystemClock.uptimeMillis()
                                viewModel.updateLiveOutline(content.path, edit.sessionId, outlineRows)
                            }
                        }
                }
            }

            val latestPreviewRequest by rememberUpdatedState(
                PreviewRequest(
                    analysis = latestAnalysis,
                    preview = markdown && !effectiveSourceMode,
                    width = width,
                    bodySize = bodySize,
                    dark = dark,
                    paletteArgb = palette.textArgb,
                    visibleLines = visibleLines,
                    diagramVersion = DiagramStateBus.version,
                ),
            )
            // 管线 2：媒体预览按需管线（滚屏/主题/图表版本变化时复用缓存并增量合入）。
            LaunchedEffect(edit.sessionId, content.path, content.vaultPath, readOnly) {
                var cachedTextRevision = -1L
                var cachedAnalysisRevision = -1L
                var cachedPreviewKey: PreviewKey? = null
                val previewCache = HashMap<PreviewCacheKey, EditorPreview>()
                var lastCommittedTextRevision = -1L
                var lastCommittedPreview = false
                var batchSeq = 0L
                snapshotFlow { latestPreviewRequest }.collectLatest { request ->
                    val parsed = request.analysis ?: return@collectLatest
                    val previewKey = PreviewKey(request.width, request.bodySize, request.dark, request.paletteArgb, request.diagramVersion)
                    val previewKeyChanged = cachedPreviewKey != previewKey
                    if (cachedTextRevision != parsed.textRevision ||
                        cachedAnalysisRevision != parsed.revision ||
                        previewKeyChanged
                    ) {
                        previewCache.clear()
                        cachedTextRevision = parsed.textRevision
                        cachedAnalysisRevision = parsed.revision
                        cachedPreviewKey = previewKey
                    }
                    val preparedPreviews = if (!request.preview) {
                        previewCache.clear()
                        emptyList()
                    } else {
                        try {
                            prepareEditorPreviews(
                                analysis = parsed,
                                content = content,
                                renderBridge = viewModel.renderBridge,
                                width = request.width,
                                bodySize = request.bodySize,
                                density = density.density,
                                palette = latestPalette,
                                dark = request.dark,
                                visibleLines = request.visibleLines,
                                initialAnchorOffset = initialAnchorOffset,
                                existingPreviews = previewCache,
                            )
                        } catch (failure: CancellationException) {
                            throw failure
                        } catch (_: Exception) {
                            previewBatch
                                ?.takeIf { it.analysis.textRevision == parsed.textRevision && it.analysis.revision == parsed.revision }
                                ?.previews
                                .orEmpty()
                        }
                    }
                    val isInitialOrTextChange =
                        lastCommittedTextRevision != parsed.textRevision || lastCommittedPreview != request.preview
                    if (!isInitialOrTextChange && !previewKeyChanged) {
                        val sameSet = preparedPreviews.size == previewCache.size &&
                            preparedPreviews.all { item ->
                                val cached = previewCache[previewCacheKey(item)]
                                cached === item
                            }
                        if (sameSet) return@collectLatest
                    }
                    previewCache.clear()
                    for (item in preparedPreviews) {
                        previewCache[previewCacheKey(item)] = item
                    }
                    lastCommittedTextRevision = parsed.textRevision
                    lastCommittedPreview = request.preview
                    batchSeq += 1L
                    previewBatch = PreviewBatch(
                        analysis = parsed,
                        previews = preparedPreviews,
                        previewKey = previewKey,
                        incremental = !isInitialOrTextChange,
                        seq = batchSeq,
                    )
                }
            }
            val bottomPaddingPx = 0
            AndroidView(
                factory = { context ->
                    NativeEditor(context).apply {
                        this.scrollbarState = scrollbarState
                        onValue = { value -> if (!latestReadOnly) viewModel.updateEditText(value) }
                        onValueRevision = { editorTextRevision = it }
                        onVisibleLinesChanged = { visibleLines = it }
                        onHistory = { undo, redo -> canUndo = undo; canRedo = redo }
                        onViewport = { offset, offsetPx ->
                            val base = latestWindow?.windowStart ?: 0
                            if (latestReadOnly) {
                                if (latestFocused) {
                                    viewModel.updateReadOnlySourceAnchor(content.path, base + offset, offsetPx)
                                }
                            } else {
                                viewModel.updateEditorAnchor(edit.sessionId, base + offset, offsetPx)
                            }
                        }
                        onOpenTable = { preview -> if (!latestReadOnly) openTableAtRange(this, preview.range) }
                        onNearEdge = { directionDown, anchorLocalOffset, anchorInlinePx ->
                            val win = latestWindow
                            if (win == null || latestActiveTable || latestPendingSlide) {
                                false
                            } else {
                                val fullAnchor = (win.windowStart + anchorLocalOffset).coerceIn(0, win.fullLength)
                                val bias = if (directionDown) 0.25f else 0.75f
                                if (!latestReadOnly) publish()
                                pendingSlideAnchor = PendingSlideAnchor(
                                    fullOffset = fullAnchor,
                                    inlinePx = anchorInlinePx,
                                    fromGeneration = win.windowGeneration,
                                )
                                val moved = relocateCurrentWindow(
                                    targetFullOffset = fullAnchor,
                                    centerBias = bias,
                                    preserveSelectionFullOffset = if (latestReadOnly) null else {
                                        val caret = (win.windowStart + currentSelection().start).coerceIn(0, win.fullLength)
                                        if (caret in 0..win.fullLength) caret else fullAnchor
                                    },
                                )
                                if (!moved) pendingSlideAnchor = null
                                moved
                            }
                        }
                        onAsyncFormat = if (readOnly) null else { fullText, selectionRange, expectedRevision, action ->
                            scope.launch {
                                val mapped = withContext(Dispatchers.Default) {
                                    val result = applyMarkdownFormat(
                                        fullText,
                                        selectionRange.start.toULong(),
                                        selectionRange.end.toULong(),
                                        action,
                                    )
                                    if (!result.changed) return@withContext null
                                    val fullWindow = FormatContextWindow(fullText, selectionRange.start, selectionRange.end, baseOffset = 0)
                                    EditorHeavyDocPolicy.mapFormatResultFromWindow(
                                        window = fullWindow,
                                        replaceStart = result.replaceStart.toInt(),
                                        replaceLength = result.replaceLength.toInt(),
                                        replacement = result.replacement,
                                        selectionStart = result.selectionStart.toInt(),
                                        selectionEnd = result.selectionEnd.toInt(),
                                        documentLength = fullText.length,
                                    )
                                } ?: return@launch
                                applyAsyncFormatResult(expectedRevision, mapped)
                            }
                        }
                        contentDescription = context.getString(
                            if (readOnly) R.string.source_view_body else R.string.editor_body,
                        )
                        configure(
                            palette = palette,
                            bodySize = bodySize,
                            horizontalGutter = horizontalGutter,
                            font = font,
                            spacing = settings.readerSpacing.multiplier,
                            markdown = markdown,
                            sourceMode = effectiveSourceMode,
                            density = density.density,
                            hasLongLines = effectiveHasLongLines,
                            readOnly = readOnly,
                            bottomPaddingPx = bottomPaddingPx,
                        )
                        activeWindow?.let { setWindowInfo(it.windowStart, it.windowEnd, it.fullLength) } ?: clearWindowInfo()
                        install(activeField, initialLocalOffset, edit.initialOffsetPx)
                        editorTextRevision = currentTextRevision()
                        editor = this
                    }
                },
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScrollbar(scrollbarState),
                update = { view ->
                    view.scrollbarState = scrollbarState
                    view.contentDescription = view.context.getString(
                        if (readOnly) R.string.source_view_body else R.string.editor_body,
                    )
                    view.configure(
                        palette = palette,
                        bodySize = bodySize,
                        horizontalGutter = horizontalGutter,
                        font = font,
                        spacing = settings.readerSpacing.multiplier,
                        markdown = markdown,
                        sourceMode = effectiveSourceMode,
                        density = density.density,
                        hasLongLines = effectiveHasLongLines,
                        readOnly = readOnly,
                        bottomPaddingPx = bottomPaddingPx,
                    )
                    activeWindow?.let { view.setWindowInfo(it.windowStart, it.windowEnd, it.fullLength) } ?: view.clearWindowInfo()
                },
            )
            val externalVersion = if (readOnly) readOnlyWindowVersion else edit.externalTextVersion
            LaunchedEffect(editor, externalVersion, activeWindow?.windowGeneration) {
                val view = editor ?: return@LaunchedEffect
                if (externalVersion <= 0) return@LaunchedEffect
                val win = activeWindow
                if (win != null && win.windowGeneration != lastLoadedWindowGen) {
                    val jumpTarget = pendingWindowJump
                    val findTarget = pendingLocalFind
                    val slideAnchor = pendingSlideAnchor?.takeIf { win.windowGeneration > it.fromGeneration }
                    val restoreAnchor = slideAnchor?.let {
                        (it.fullOffset - win.windowStart).coerceIn(0, activeField.text.length) to it.inlinePx
                    }
                    val focusLocal = when {
                        jumpTarget != null -> (jumpTarget.second - win.windowStart).coerceIn(0, activeField.text.length)
                        findTarget != null -> (findTarget.start - win.windowStart).coerceIn(0, activeField.text.length)
                        else -> activeField.selection.min.coerceIn(0, activeField.text.length)
                    }
                    val reloaded = view.syncExternal(
                        value = activeField,
                        forceReload = true,
                        focusOffset = if (restoreAnchor != null && jumpTarget == null && findTarget == null) null else focusLocal,
                        restoreAnchor = restoreAnchor,
                    )
                    if (reloaded) {
                        lastLoadedWindowGen = win.windowGeneration
                        view.setWindowInfo(win.windowStart, win.windowEnd, win.fullLength)
                        if (slideAnchor != null) pendingSlideAnchor = null
                        if (jumpTarget != null) {
                            pendingWindowJump = null
                            view.jumpToOffset(focusLocal) {
                                viewModel.consumeScrollTarget(jumpTarget.first)
                            }
                        }
                        if (findTarget != null) {
                            pendingLocalFind = null
                            if (findTarget.start >= win.windowStart && findTarget.end <= win.windowEnd) {
                                view.find(SourceRange(findTarget.start - win.windowStart, findTarget.end - win.windowStart))
                            }
                        }
                    }
                } else if (win == null && !readOnly) {
                    view.syncExternal(activeField)
                }
            }
            LaunchedEffect(editor, previewBatch) {
                val batch = previewBatch ?: return@LaunchedEffect
                if (batch.incremental) {
                    editor?.updatePreviews(batch.analysis.textRevision, batch.previews)
                } else {
                    editor?.setAnalysis(batch.analysis, batch.previews)
                }
            }
            LaunchedEffect(editor, scrollTarget, activeTable != null, activeWindow?.windowGeneration, activeField.composition == null) {
                val target = scrollTarget ?: return@LaunchedEffect
                val view = editor ?: return@LaunchedEffect
                if (activeTable != null) return@LaunchedEffect
                val fullOffset = target.sourceAnchor
                    ?: content.items.getOrNull(target.itemIndex)?.sourceStart
                    ?: 0
                val win = activeWindow
                if (win != null) {
                    if (lastLoadedWindowGen != win.windowGeneration) return@LaunchedEffect
                    if (!readOnly && view.isComposing()) return@LaunchedEffect
                    val inWindow = fullOffset in win.windowStart..win.windowEnd &&
                        (fullOffset < win.windowEnd || win.windowEnd >= win.fullLength)
                    if (inWindow) {
                        pendingWindowJump = null
                        view.jumpToOffset((fullOffset - win.windowStart).coerceIn(0, view.length())) {
                            viewModel.consumeScrollTarget(target.requestId)
                        }
                    } else if (pendingWindowJump?.first != target.requestId) {
                        if (!readOnly) view.publish()
                        pendingSlideAnchor = null
                        pendingWindowJump = target.requestId to fullOffset
                        relocateCurrentWindow(fullOffset)
                    }
                } else {
                    view.jumpToOffset(fullOffset) {
                        viewModel.consumeScrollTarget(target.requestId)
                    }
                }
            }
        }
        LaunchedEffect(editor, matches, index, activeWindow?.windowStart, activeWindow?.windowEnd, readOnly) {
            val view = editor ?: return@LaunchedEffect
            if (readOnly) {
                view.setSearch(emptyList(), -1)
                return@LaunchedEffect
            }
            val win = activeWindow
            if (win != null) {
                var activeLocal = -1
                val localMatches = ArrayList<SourceRange>()
                matches.forEachIndexed { idx, range ->
                    if (range.start >= win.windowStart && range.end <= win.windowEnd) {
                        if (idx == index) activeLocal = localMatches.size
                        localMatches.add(SourceRange(range.start - win.windowStart, range.end - win.windowStart))
                    }
                }
                view.setSearch(localMatches, activeLocal)
            } else {
                view.setSearch(matches, index)
            }
        }
        if (!readOnly) {
            EditorFormatBar(
                markdown = markdown, sourceMode = effectiveSourceMode, value = activeField, editable = canChange,
                canUndo = canChange && canUndo, canRedo = canChange && canRedo,
                searchOpen = effectiveFindOpen, saving = edit.saving, dirty = edit.dirty,
                format = ::handleFormatAction, undo = { editor?.undo() }, redo = { editor?.redo() },
                find = { onFindOpenChange(!findOpen) },
            )
        }
    }
    val latestOnTableOverlay by rememberUpdatedState(onTableOverlayChange)
    val tableOverlayContent: (@Composable () -> Unit)? = if (readOnly) null else activeTable?.let { session ->
        {
            TableEditorSheet(
                initialModel = session.model,
                palette = palette,
                tablet = tablet,
                committing = committingTable,
                onCommit = { updated -> commitTable(session, updated) },
                onSource = {
                    activeTable = null
                    editor?.let { view ->
                        view.isCursorVisible = true
                        view.post { view.openSourceAt(session.range.start) }
                    }
                },
                onCancel = {
                    if (!committingTable) activeTable = null
                },
            )
        }
    }
    DisposableEffect(activeTable, committingTable, palette, tablet, readOnly) {
        latestOnTableOverlay(tableOverlayContent)
        onDispose {}
    }
    DisposableEffect(Unit) {
        onDispose { latestOnTableOverlay(null) }
    }
}

private suspend fun reconcileTableWithSession(
    analyzer: EditorAnalyzer?,
    originalText: String,
    tableRange: SourceRange,
    serialized: String,
): String = withContext(Dispatchers.IO) {
    analyzer?.alignTableSlice(originalText, tableRange, serialized) ?: serialized
}
