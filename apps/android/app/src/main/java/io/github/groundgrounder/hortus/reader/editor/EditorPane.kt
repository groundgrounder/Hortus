// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.graphics.Typeface
import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.DocumentSession
import io.github.groundgrounder.hortus.core.MarkdownFormatAction
import io.github.groundgrounder.hortus.core.applyMarkdownFormat
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ScrollTarget
import io.github.groundgrounder.hortus.reader.render.DiagramStateBus
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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
) {
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val markdown = !content.isMmd && !content.isPlainText
    val font = when (settings.readerFont) {
        ReaderFont.SANS -> Typeface.DEFAULT
        ReaderFont.SERIF -> Typeface.SERIF
        ReaderFont.MONO -> Typeface.MONOSPACE
    }
    var editor by remember { mutableStateOf<NativeEditor?>(null) }
    var editorTextRevision by remember(edit.sessionId) { mutableLongStateOf(0L) }
    var visibleLines by remember(edit.sessionId) { mutableStateOf<IntRange?>(null) }
    var docMetrics by remember(edit.sessionId) {
        mutableStateOf(
            DocumentMetrics(
                length = edit.field.text.length,
                lineCount = if (edit.field.text.length > HEAVY_DOC_MAX_CHARS) HEAVY_DOC_MAX_LINES + 1 else 1,
                maxLineLength = 0,
            ),
        )
    }
    LaunchedEffect(edit.sessionId, edit.field.text.length) {
        val computed = withContext(Dispatchers.Default) {
            EditorHeavyDocPolicy.measureDocument(edit.field.text)
        }
        docMetrics = computed
    }
    val heavyMode = docMetrics.isHeavy
    val hasLongLines = docMetrics.hasLongLines
    var latestAnalysis by remember(edit.sessionId) { mutableStateOf<EditorAnalysis?>(null) }
    var previewBatch by remember(edit.sessionId) { mutableStateOf<PreviewBatch?>(null) }
    val initialAnchorOffset = remember(edit.sessionId) {
        edit.initialOffset.takeIf { it > 0 } ?: edit.field.selection.min
    }
    val effectiveHasLongLines = hasLongLines || latestAnalysis?.hasLongLines == true
    val latestPalette by rememberUpdatedState(palette)
    var lastOutlinePushMs by remember(edit.sessionId) { mutableLongStateOf(0L) }
    var canUndo by remember { mutableStateOf(false) }
    var canRedo by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var replacement by remember { mutableStateOf("") }
    var resultIndex by remember { mutableStateOf(0) }
    var wasFindOpen by remember { mutableStateOf(findOpen) }
    var activeTable by remember { mutableStateOf<TableEditorSession?>(null) }
    var committingTable by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val currentText = edit.field.text
    var searchResult by remember(edit.sessionId) { mutableStateOf(SearchMatchState("", emptyList())) }
    var pendingJumpAfterMatch by remember(edit.sessionId) { mutableStateOf(false) }
    var pendingReplaceSeekOffset by remember(edit.sessionId) { mutableStateOf<Int?>(null) }
    val matches = if (findOpen && searchResult.query == query) searchResult.matches else emptyList()
    LaunchedEffect(findOpen, currentText, query) {
        if (!findOpen || query.isEmpty()) {
            searchResult = SearchMatchState("", emptyList())
            pendingJumpAfterMatch = false
            pendingReplaceSeekOffset = null
            return@LaunchedEffect
        }
        val activeQuery = query
        val found = withContext(Dispatchers.Default) {
            EditorCommands.matches(currentText, activeQuery)
        }
        searchResult = SearchMatchState(activeQuery, found)
        val seekOffset = pendingReplaceSeekOffset
        if (seekOffset != null) {
            pendingReplaceSeekOffset = null
            pendingJumpAfterMatch = false
            val nextIndex = found.indexOfFirst { it.start >= seekOffset }.coerceAtLeast(0)
            resultIndex = nextIndex
            found.getOrNull(nextIndex)?.let { hit -> editor?.find(hit) }
        } else if (pendingJumpAfterMatch) {
            pendingJumpAfterMatch = false
            val start = edit.field.selection.min
            val nextIndex = found.indexOfFirst { it.start >= start }.coerceAtLeast(0)
            resultIndex = nextIndex
            found.getOrNull(nextIndex)?.let { hit -> editor?.find(hit) }
        }
    }
    LaunchedEffect(findOpen) {
        if (wasFindOpen && !findOpen) editor?.requestFocus()
        wasFindOpen = findOpen
    }
    LaunchedEffect(edit.sourceMode, edit.sessionId) {
        if (edit.sourceMode) activeTable = null
    }
    LaunchedEffect(editor, activeTable != null) {
        val view = editor ?: return@LaunchedEffect
        val open = activeTable != null
        view.isCursorVisible = !open
        if (open) view.clearFocus()
    }
    val index = if (matches.isEmpty()) -1 else resultIndex.coerceIn(matches.indices)
    val density = LocalDensity.current
    val gutter = with(density) { 24.dp.roundToPx() }
    val canChange = edit.field.composition == null && !edit.saving

    fun openTableAtRange(view: NativeEditor, rawRange: SourceRange) {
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
        val view = editor ?: return
        if (action == MarkdownFormatAction.TABLE && markdown && !edit.sourceMode) {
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
        if (committingTable) return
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
                    viewModel = viewModel,
                    content = content,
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
        editor?.find(matches[resultIndex])
    }

    fun replaceMatch() {
        val range = matches.getOrNull(index) ?: return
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
        if (heavyMode) {
            Text(
                stringResource(R.string.editor_heavy_mode_banner),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier
                    .fillMaxWidth()
                    .background(MaterialTheme.colorScheme.surfaceVariant)
                    .padding(horizontal = 20.dp, vertical = 7.dp),
            )
        }
        if (findOpen) {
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
                        val updated = EditorCommands.replaceAll(currentText, snapshotMatches, replacement)
                        val (range, value) = EditorCommands.difference(currentText, updated)
                        editor?.replace(range, value)
                        resultIndex = 0
                    }
                },
                close = {
                    onFindOpenChange(false)
                },
            )
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            val columnWidth = if (tablet) maxWidth.coerceAtMost(740.dp) else maxWidth
            val width = with(density) { columnWidth.roundToPx() - 2 * gutter }.coerceAtLeast(1)
            val latestTextRequest by rememberUpdatedState(
                TextAnalysisRequest(
                    text = currentText,
                    textRevision = editorTextRevision,
                    width = width,
                    bodySize = bodySize,
                    preview = markdown && !edit.sourceMode && !heavyMode,
                    heavy = heavyMode,
                ),
            )
            // 管线 1：纯文本分析与实时大纲（严格不包含 visibleLines，滚屏绝不重分析文本）。
            LaunchedEffect(edit.sessionId, content.path, content.vaultPath) {
                var analyzer: EditorAnalyzer? = null
                var session: DocumentSession? = null
                var lastAnalyzedRevision = -1L
                var lastOutlineRevision = -1L
                try {
                    snapshotFlow { latestTextRequest }.collectLatest { request ->
                        if (request.textRevision <= 0L) return@collectLatest
                        try {
                            val firstRun = analyzer == null
                            if (firstRun) {
                                withContext(NonCancellable + Dispatchers.IO) {
                                    val document = viewModel.openEditorDocument(content)
                                    session = document
                                    analyzer = EditorAnalyzer(document, content)
                                }
                            } else if (lastAnalyzedRevision != request.textRevision) {
                                delay(if (request.heavy) 180 else 45)
                            }
                            val activeAnalyzer = checkNotNull(analyzer)
                            val parsed = withContext(Dispatchers.IO) {
                                activeAnalyzer.analyze(
                                    next = request.text,
                                    textRevision = request.textRevision,
                                    width = request.width,
                                    bodySize = request.bodySize,
                                    preview = request.preview,
                                    heavyOverride = request.heavy,
                                )
                            }
                            lastAnalyzedRevision = request.textRevision
                            latestAnalysis = parsed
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
                        } catch (failure: CancellationException) {
                            throw failure
                        } catch (_: Exception) {
                            // Keep the analysis collector alive; the native editor stays usable after a single error.
                        }
                    }
                } finally {
                    withContext(NonCancellable + Dispatchers.IO) { session?.close() }
                }
            }
            val latestPreviewRequest by rememberUpdatedState(
                PreviewRequest(
                    analysis = latestAnalysis,
                    preview = markdown && !edit.sourceMode && !heavyMode,
                    width = width,
                    bodySize = bodySize,
                    dark = dark,
                    paletteArgb = palette.textArgb,
                    visibleLines = visibleLines,
                    diagramVersion = DiagramStateBus.version,
                ),
            )
            // 管线 2：媒体预览按需管线（滚屏/主题/图表版本变化时复用缓存并增量合入，严禁重建 ProjectionSpans）。
            LaunchedEffect(edit.sessionId, content.path, content.vaultPath) {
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
                    val preparedPreviews = if (!request.preview || parsed.isHeavy) {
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
            AndroidView(
                factory = { context ->
                    NativeEditor(context).apply {
                        onValue = viewModel::updateEditText
                        onValueRevision = { editorTextRevision = it }
                        onVisibleLinesChanged = { visibleLines = it }
                        onHistory = { undo, redo -> canUndo = undo; canRedo = redo }
                        onViewport = { offset, offsetPx -> viewModel.updateEditorAnchor(edit.sessionId, offset, offsetPx) }
                        onOpenTable = { preview -> openTableAtRange(this, preview.range) }
                        onAsyncFormat = { fullText, selectionRange, expectedRevision, action ->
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
                        contentDescription = context.getString(R.string.editor_body)
                        install(edit.field, edit.initialOffset, edit.initialOffsetPx)
                        editorTextRevision = currentTextRevision()
                        editor = this
                    }
                },
                modifier = Modifier.fillMaxSize().padding(horizontal = (maxWidth - columnWidth) / 2),
                update = { view ->
                    view.configure(
                        palette = palette,
                        bodySize = bodySize,
                        gutter = gutter,
                        font = font,
                        spacing = settings.readerSpacing.multiplier,
                        markdown = markdown,
                        sourceMode = edit.sourceMode,
                        density = density.density,
                        heavyMode = heavyMode,
                        hasLongLines = effectiveHasLongLines,
                    )
                },
            )
            LaunchedEffect(editor, edit.externalTextVersion) {
                if (edit.externalTextVersion > 0) editor?.syncExternal(edit.field)
            }
            LaunchedEffect(editor, previewBatch) {
                val batch = previewBatch ?: return@LaunchedEffect
                if (batch.incremental) {
                    editor?.updatePreviews(batch.analysis.textRevision, batch.previews)
                } else {
                    editor?.setAnalysis(batch.analysis, batch.previews)
                }
            }
            LaunchedEffect(editor, scrollTarget, activeTable != null) {
                val target = scrollTarget ?: return@LaunchedEffect
                val view = editor ?: return@LaunchedEffect
                if (activeTable != null) return@LaunchedEffect
                val offset = target.sourceAnchor
                    ?: content.items.getOrNull(target.itemIndex)?.sourceStart
                    ?: 0
                view.jumpToOffset(offset) {
                    viewModel.consumeScrollTarget(target.requestId)
                }
            }
        }
        LaunchedEffect(editor, matches, index) { editor?.setSearch(matches, index) }
        EditorFormatBar(
            markdown = markdown, sourceMode = edit.sourceMode, value = edit.field, editable = canChange,
            canUndo = canChange && canUndo, canRedo = canChange && canRedo,
            searchOpen = findOpen, saving = edit.saving, dirty = edit.dirty,
            heavyMode = heavyMode,
            format = ::handleFormatAction, undo = { editor?.undo() }, redo = { editor?.redo() },
            find = {
                onFindOpenChange(!findOpen)
            },
        )
    }
    val latestOnTableOverlay by rememberUpdatedState(onTableOverlayChange)
    val tableOverlayContent: (@Composable () -> Unit)? = activeTable?.let { session ->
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
    DisposableEffect(activeTable, committingTable, palette, tablet) {
        latestOnTableOverlay(tableOverlayContent)
        onDispose {}
    }
    DisposableEffect(Unit) {
        onDispose { latestOnTableOverlay(null) }
    }
}

private suspend fun reconcileTableWithSession(
    viewModel: ReaderViewModel,
    content: NoteContent,
    originalText: String,
    tableRange: SourceRange,
    serialized: String,
): String = withContext(Dispatchers.IO) {
    val candidate = originalText.replaceRange(tableRange.start, tableRange.end, serialized)
    val tempSession = try {
        viewModel.openEditorDocument(content)
    } catch (failure: Exception) {
        if (failure is CancellationException) throw failure
        null
    } ?: return@withContext serialized
    try {
        val initial = tempSession.initial().text.orEmpty()
        if (initial != candidate) {
            val (diffRange, diffValue) = EditorCommands.difference(initial, candidate)
            tempSession.replace(diffRange.start.toULong(), diffRange.length.toULong(), diffValue)
        }
        val patch = tempSession.alignTable(tableRange.start.toULong()) ?: return@withContext serialized
        val patchStart = patch.start.toInt()
        val patchEnd = (patch.start + patch.length).toInt()
        val expectedEnd = tableRange.start + serialized.length
        if (patchStart == tableRange.start && patchEnd >= expectedEnd && patchEnd <= candidate.length) {
            val alignedFull = candidate.replaceRange(patchStart, patchEnd, patch.replacement)
            val sliceEnd = (expectedEnd + (alignedFull.length - candidate.length))
                .coerceIn(tableRange.start, alignedFull.length)
            alignedFull.substring(tableRange.start, sliceEnd)
        } else {
            serialized
        }
    } catch (failure: Exception) {
        if (failure is CancellationException) throw failure
        serialized
    } finally {
        tempSession.close()
    }
}

private data class SearchMatchState(
    val query: String,
    val matches: List<SourceRange>,
)

private data class TextAnalysisRequest(
    val text: String,
    val textRevision: Long,
    val width: Int,
    val bodySize: Float,
    val preview: Boolean,
    val heavy: Boolean,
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

private data class PreviewKey(
    val width: Int,
    val bodySize: Float,
    val dark: Boolean,
    val paletteArgb: Int,
    val diagramVersion: Int,
)

private data class PreviewBatch(
    val analysis: EditorAnalysis,
    val previews: List<EditorPreview>,
    val previewKey: PreviewKey,
    val incremental: Boolean,
    val seq: Long,
)
