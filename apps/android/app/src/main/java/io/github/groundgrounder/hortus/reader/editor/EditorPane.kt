// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.graphics.Typeface
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.DocumentSession
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.render.DiagramStateBus
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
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
    findOpen: Boolean = false,
    onFindOpenChange: (Boolean) -> Unit = {},
) {
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val markdown = !content.isMmd && !content.isPlainText
    val font = when (settings.readerFont) {
        ReaderFont.SANS -> Typeface.DEFAULT
        ReaderFont.SERIF -> Typeface.SERIF
        ReaderFont.MONO -> Typeface.MONOSPACE
    }
    var editor by remember { mutableStateOf<NativeEditor?>(null) }
    var analysis by remember { mutableStateOf<EditorAnalysis?>(null) }
    var previews by remember { mutableStateOf<List<EditorPreview>>(emptyList()) }
    var canUndo by remember { mutableStateOf(false) }
    var canRedo by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var replacement by remember { mutableStateOf("") }
    var resultIndex by remember { mutableStateOf(0) }
    var wasFindOpen by remember { mutableStateOf(findOpen) }
    val currentText = edit.field.text
    val matches = remember(currentText, query, findOpen) {
        if (findOpen) EditorCommands.matches(currentText, query) else emptyList()
    }
    LaunchedEffect(findOpen) {
        if (wasFindOpen && !findOpen) editor?.requestFocus()
        wasFindOpen = findOpen
    }
    val index = if (matches.isEmpty()) -1 else resultIndex.coerceIn(matches.indices)
    val density = LocalDensity.current
    val gutter = with(density) { 24.dp.roundToPx() }
    val canChange = edit.field.composition == null && !edit.saving

    fun findAt(target: Int) {
        if (matches.isEmpty()) return
        resultIndex = Math.floorMod(target, matches.size)
        editor?.find(matches[resultIndex])
    }

    fun replaceMatch() {
        val range = matches.getOrNull(index) ?: return
        editor?.replace(range, replacement)
        val newText = currentText.replaceRange(range.start, range.end, replacement)
        val next = EditorCommands.matches(newText, query)
        val nextIndex = next.indexOfFirst { it.start >= range.start + replacement.length }
        resultIndex = nextIndex.coerceAtLeast(0)
        next.getOrNull(resultIndex)?.let { editor?.find(it) }
    }

    Column(modifier) {
        if (findOpen) {
            EditorFindBar(
                query = query, replacement = replacement, index = index, count = matches.size,
                canChange = canChange,
                onQuery = {
                    query = it
                    val found = EditorCommands.matches(currentText, it)
                    val start = edit.field.selection.min
                    resultIndex = found.indexOfFirst { hit -> hit.start >= start }.coerceAtLeast(0)
                    found.getOrNull(resultIndex)?.let { hit -> editor?.find(hit) }
                },
                onReplacement = { replacement = it },
                previous = { findAt(index - 1) }, next = { findAt(index + 1) },
                replace = ::replaceMatch,
                replaceAll = {
                    val updated = EditorCommands.replaceAll(currentText, matches, replacement)
                    val (range, value) = EditorCommands.difference(currentText, updated)
                    editor?.replace(range, value)
                    resultIndex = 0
                },
                close = {
                    onFindOpenChange(false)
                },
            )
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            val columnWidth = if (tablet) maxWidth.coerceAtMost(740.dp) else maxWidth
            val width = with(density) { columnWidth.roundToPx() - 2 * gutter }.coerceAtLeast(1)
            val latestRequest by rememberUpdatedState(
                AnalysisRequest(currentText, width, bodySize, markdown && !edit.sourceMode),
            )
            LaunchedEffect(edit.sessionId, content.path, content.vaultPath) {
                var analyzer: EditorAnalyzer? = null
                var session: DocumentSession? = null
                try {
                    snapshotFlow { latestRequest }.collectLatest { request ->
                        if (analyzer == null) {
                            withContext(NonCancellable + Dispatchers.IO) {
                                val document = viewModel.openEditorDocument(content)
                                session = document
                                analyzer = EditorAnalyzer(document, content)
                            }
                        } else if (analysis?.text != request.text) {
                            delay(45)
                        }
                        val parsed = withContext(Dispatchers.IO) {
                            checkNotNull(analyzer).analyze(request.text, request.width, request.bodySize, request.preview)
                        }
                        analysis = parsed
                    }
                } catch (failure: Exception) {
                    if (failure is CancellationException) throw failure
                    // The native source editor remains usable if the analysis session is unavailable.
                } finally {
                    withContext(NonCancellable + Dispatchers.IO) { session?.close() }
                }
            }
            LaunchedEffect(analysis, width, bodySize, dark, edit.sourceMode, DiagramStateBus.version) {
                if (!markdown || edit.sourceMode) {
                    previews = emptyList()
                } else {
                    val parsed = analysis ?: return@LaunchedEffect
                    try {
                        previews = prepareEditorPreviews(
                            parsed, content, viewModel.renderBridge, width, bodySize, density.density, dark,
                        )
                    } catch (failure: CancellationException) {
                        throw failure
                    } catch (_: Exception) {
                        // Keep the existing previews until a new analysis can replace them.
                    }
                }
            }
            AndroidView(
                factory = { context ->
                    NativeEditor(context).apply {
                        onValue = viewModel::updateEditText
                        onHistory = { undo, redo -> canUndo = undo; canRedo = redo }
                        onViewport = { offset, offsetPx -> viewModel.updateEditorAnchor(edit.sessionId, offset, offsetPx) }
                        contentDescription = context.getString(R.string.editor_body)
                        install(edit.field, edit.initialOffset, edit.initialOffsetPx)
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
                    )
                },
            )
            LaunchedEffect(editor, edit.externalTextVersion) {
                if (edit.externalTextVersion > 0) editor?.syncExternal(edit.field)
            }
            LaunchedEffect(editor, analysis, previews) {
                val parsed = analysis ?: return@LaunchedEffect
                editor?.setAnalysis(parsed, previews)
            }
        }
        LaunchedEffect(editor, matches, index) { editor?.setSearch(matches, index) }
        EditorFormatBar(
            markdown = markdown, value = edit.field, editable = canChange,
            canUndo = canChange && canUndo, canRedo = canChange && canRedo,
            searchOpen = findOpen, saving = edit.saving, dirty = edit.dirty,
            format = { editor?.format(it) }, undo = { editor?.undo() }, redo = { editor?.redo() },
            find = {
                onFindOpenChange(!findOpen)
            },
        )
    }
}

private data class AnalysisRequest(val text: String, val width: Int, val bodySize: Float, val preview: Boolean)
