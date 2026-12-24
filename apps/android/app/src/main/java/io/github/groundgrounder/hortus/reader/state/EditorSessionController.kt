// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import android.content.Context
import android.os.SystemClock
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.coerceIn
import androidx.compose.ui.text.input.TextFieldValue
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.DocumentIssue
import io.github.groundgrounder.hortus.core.DocumentUpdate
import io.github.groundgrounder.hortus.core.SaveChoice
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.OutlineRow
import io.github.groundgrounder.hortus.data.DocumentRepository
import io.github.groundgrounder.hortus.reader.editor.EditorHeavyDocPolicy
import io.github.groundgrounder.hortus.reader.editor.EditorWindowState
import io.github.groundgrounder.hortus.reader.editor.SourceRange
import io.github.groundgrounder.hortus.reader.editor.WindowedTextBuffer
import io.github.groundgrounder.hortus.reader.model.EditState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal enum class ExternalRefreshDecision { APPLY, KEEP_CONFLICT, IGNORE }

internal fun mapDocumentIssueToEditorIssue(issue: DocumentIssue): String? = when (issue) {
    DocumentIssue.CONFLICT -> "conflict"
    DocumentIssue.MISSING -> "missing"
    DocumentIssue.RECOVERY -> "recovery"
    DocumentIssue.SAVE_FAILED -> "save_failed"
    DocumentIssue.NONE -> null
}

internal fun decideExternalRefresh(
    stillActive: Boolean,
    sameSession: Boolean,
    expectedGeneration: Long,
    currentGeneration: Long,
    accepted: Boolean,
    dirty: Boolean,
    composing: Boolean,
): ExternalRefreshDecision {
    if (!stillActive || !sameSession) return ExternalRefreshDecision.IGNORE
    if (!accepted || currentGeneration != expectedGeneration || dirty || composing) {
        return ExternalRefreshDecision.KEEP_CONFLICT
    }
    return ExternalRefreshDecision.APPLY
}

/**
 * 独立管理纯文本轻编辑状态机、单飞 saveMutex 保存队列、自动保存与冲突处理。
 */
internal class EditorSessionController(
    context: Context,
    private val scope: CoroutineScope,
    private val documentRepository: DocumentRepository,
    private val loadMutex: Mutex,
    private val onNotice: (String) -> Unit,
    private val onRefreshLocked: suspend () -> Unit,
    private val onOpenConflictCopyLocked: suspend (String) -> Unit,
) {
    private val appContext = context.applicationContext
    private val saveMutex = Mutex()
    private val bufferLock = Any()
    private var windowedBuffer: WindowedTextBuffer? = null
    private var activeSaveJob: Job? = null
    @Volatile
    private var pendingAutoSaveAfterComposition = false
    @Volatile
    private var draftGenerationCounter: Long = 0L

    private val _editState = MutableStateFlow(EditState())
    val editState: StateFlow<EditState> = _editState.asStateFlow()

    val isActive: Boolean get() = _editState.value.active
    val isDirty: Boolean get() = _editState.value.dirty
    val draftGeneration: Long get() = draftGenerationCounter

    fun reset() {
        pendingAutoSaveAfterComposition = false
        draftGenerationCounter += 1L
        synchronized(bufferLock) { windowedBuffer = null }
        _editState.value = EditState()
    }

    private fun applyFullTextState(
        base: EditState,
        fullText: String,
        fullOffset: Int,
        dirty: Boolean,
        issue: String?,
        externalTextVersion: Int,
        savedTextOverride: String? = null,
    ): EditState {
        val metrics = EditorHeavyDocPolicy.measureDocument(fullText)
        return if (metrics.requiresWindowedEditor) {
            val buf = WindowedTextBuffer.fromText(fullText, fullOffset, metrics)
            if (dirty) buf.markDirty()
            val win = buf.snapshot()
            synchronized(bufferLock) { windowedBuffer = buf }
            val localOffset = (fullOffset - win.windowStart).coerceIn(0, buf.currentWindowText.length)
            base.copy(
                field = TextFieldValue(buf.currentWindowText, TextRange(localOffset)),
                savedText = "",
                dirty = dirty,
                saving = false,
                issue = issue,
                externalTextVersion = externalTextVersion,
                window = win,
                fullTextLength = win.fullLength,
            )
        } else {
            synchronized(bufferLock) { windowedBuffer = null }
            val clamped = EditorHeavyDocPolicy.clampUtf16Offset(fullText, fullOffset)
            base.copy(
                field = TextFieldValue(fullText, TextRange(clamped)),
                savedText = savedTextOverride ?: if (dirty) base.savedText else fullText,
                dirty = dirty,
                saving = false,
                issue = issue,
                externalTextVersion = externalTextVersion,
                window = null,
                fullTextLength = fullText.length,
            )
        }
    }

    private fun authoritativeTextWithVersion(): Pair<String, Long?> = synchronized(bufferLock) {
        val buf = windowedBuffer
        if (buf != null) {
            val (text, version) = buf.fullTextWithVersion()
            text to version
        } else {
            _editState.value.field.text to null
        }
    }

    fun relocateWindow(
        sessionId: Long,
        targetFullOffset: Int,
        centerBias: Float = 0.25f,
        preserveSelectionFullOffset: Int? = null,
    ): EditorWindowState? {
        val current = _editState.value
        if (!current.active || current.sessionId != sessionId || current.field.composition != null) return null
        val (win, windowText, dirty) = synchronized(bufferLock) {
            val buf = windowedBuffer ?: return null
            val next = buf.relocateToOffset(targetFullOffset, centerBias = centerBias)
            Triple(next, buf.currentWindowText, buf.isDirty)
        }
        val desiredSelection = preserveSelectionFullOffset ?: targetFullOffset
        val localOffset = (desiredSelection - win.windowStart).coerceIn(0, windowText.length)
        _editState.value = current.copy(
            field = TextFieldValue(windowText, TextRange(localOffset)),
            externalTextVersion = current.externalTextVersion + 1,
            window = win,
            fullTextLength = win.fullLength,
            dirty = dirty,
        )
        return win
    }

    fun moveWindow(sessionId: Long, previous: Boolean): EditorWindowState? {
        val current = _editState.value
        if (!current.active || current.sessionId != sessionId || current.field.composition != null) return null
        val (win, windowText, dirty) = synchronized(bufferLock) {
            val buf = windowedBuffer ?: return null
            val next = (if (previous) buf.movePrev() else buf.moveNext()) ?: return null
            Triple(next, buf.currentWindowText, buf.isDirty)
        }
        _editState.value = current.copy(
            field = TextFieldValue(windowText, TextRange(0)),
            externalTextVersion = current.externalTextVersion + 1,
            window = win,
            fullTextLength = win.fullLength,
            dirty = dirty,
        )
        return win
    }

    fun scanOutline(sessionId: Long): List<OutlineRow>? {
        val current = _editState.value
        if (!current.active || current.sessionId != sessionId) return null
        val segments = synchronized(bufferLock) { windowedBuffer?.segmentsSnapshot() } ?: return null
        return WindowedTextBuffer.scanMarkdownOutline(segments.first, segments.second, segments.third)
    }

    fun findInBuffer(sessionId: Long, query: String): List<SourceRange> {
        val current = _editState.value
        if (!current.active || current.sessionId != sessionId || query.isEmpty()) return emptyList()
        val segments = synchronized(bufferLock) { windowedBuffer?.segmentsSnapshot() }
            ?: return io.github.groundgrounder.hortus.reader.editor.EditorCommands.matches(current.field.text, query)
        return WindowedTextBuffer.findAllInSegments(segments.first, segments.second, segments.third, query)
    }

    suspend fun replaceRangeInBuffer(
        sessionId: Long,
        range: SourceRange,
        replacement: String,
    ): EditorWindowState? = withContext(Dispatchers.Default) {
        val current = _editState.value
        if (!current.active || current.sessionId != sessionId || current.field.composition != null) return@withContext null
        val (win, windowText, dirty) = synchronized(bufferLock) {
            val latest = _editState.value
            if (!latest.active || latest.sessionId != sessionId || latest.field.composition != null) return@withContext null
            val buf = windowedBuffer ?: return@withContext null
            val next = buf.replaceFullRange(range.start, range.end, replacement, range.start + replacement.length)
            draftGenerationCounter += 1L
            Triple(next, buf.currentWindowText, buf.isDirty)
        }
        withContext(Dispatchers.Main.immediate) {
            val latest = _editState.value
            if (!latest.active || latest.sessionId != sessionId) return@withContext null
            val localOffset = (range.start + replacement.length - win.windowStart).coerceIn(0, windowText.length)
            _editState.value = latest.copy(
                field = TextFieldValue(windowText, TextRange(localOffset)),
                externalTextVersion = latest.externalTextVersion + 1,
                window = win,
                fullTextLength = win.fullLength,
                dirty = dirty,
            )
            win
        }
    }

    suspend fun replaceAllInBuffer(
        sessionId: Long,
        query: String,
        replacement: String,
    ): Pair<Int, EditorWindowState?> = withContext(Dispatchers.Default) {
        if (query.isEmpty()) return@withContext 0 to null
        val current = _editState.value
        if (!current.active || current.sessionId != sessionId || current.field.composition != null) {
            return@withContext 0 to null
        }
        val result = synchronized(bufferLock) {
            val latest = _editState.value
            if (!latest.active || latest.sessionId != sessionId || latest.field.composition != null) return@synchronized null
            val buf = windowedBuffer ?: return@synchronized null
            val (count, next) = buf.replaceAll(query, replacement)
            if (count > 0) draftGenerationCounter += 1L
            Triple(count, next, buf.currentWindowText to buf.isDirty)
        } ?: return@withContext 0 to null
        val (count, win, payload) = result
        if (count == 0) return@withContext 0 to win
        withContext(Dispatchers.Main.immediate) {
            val latest = _editState.value
            if (!latest.active || latest.sessionId != sessionId) return@withContext 0 to null
            _editState.value = latest.copy(
                field = TextFieldValue(payload.first, TextRange(0)),
                externalTextVersion = latest.externalTextVersion + 1,
                window = win,
                fullTextLength = win.fullLength,
                dirty = payload.second,
            )
            count to win
        }
    }

    fun startEditing(
        content: NoteContent,
        canEdit: Boolean,
        sourceMode: Boolean = false,
        offset: Int = 0,
        offsetPx: Int = 0,
        initialIssue: String? = null,
    ) {
        if (isActive) return
        if (!canEdit) {
            onNotice(
                appContext.getString(
                    R.string.editor_read_only_reason,
                    content.readOnlyReason ?: "external",
                ),
            )
            return
        }
        val effectiveIssue = initialIssue
            ?: mapDocumentIssueToEditorIssue(documentRepository.initialIssue(content.path))
                ?.takeIf { it == "recovery" }
        pendingAutoSaveAfterComposition = false
        draftGenerationCounter += 1L
        val base = EditState(
            active = true,
            path = content.path,
            sourceMode = sourceMode || content.isMmd || content.isPlainText,
            initialOffset = offset,
            initialOffsetPx = offsetPx,
            sessionId = SystemClock.uptimeMillis(),
            readOnlyReason = content.readOnlyReason,
        )
        _editState.value = applyFullTextState(
            base = base,
            fullText = content.sourceText,
            fullOffset = offset,
            dirty = false,
            issue = effectiveIssue,
            externalTextVersion = 0,
            savedTextOverride = content.sourceText,
        )
        DebugProbes.recordAction("edit_start:${content.path}")
    }

    fun setSourceMode(sourceMode: Boolean) {
        val current = _editState.value
        if (current.active && current.sourceMode != sourceMode) {
            _editState.value = current.copy(sourceMode = sourceMode)
        }
    }

    fun updateEditText(value: TextFieldValue) {
        val current = _editState.value
        if (!current.active) return
        val windowedUpdate = synchronized(bufferLock) {
            val buf = windowedBuffer ?: return@synchronized null
            val changed = buf.spliceActiveWindow(value.text)
            Triple(changed, buf.snapshot(), buf.isDirty)
        }
        if (windowedUpdate != null) {
            val (textChanged, win, dirty) = windowedUpdate
            if (textChanged) draftGenerationCounter += 1L
            _editState.value = current.copy(
                field = value,
                dirty = dirty,
                window = win,
                fullTextLength = win.fullLength,
            )
            if (pendingAutoSaveAfterComposition && value.composition == null) {
                pendingAutoSaveAfterComposition = false
                if (dirty && _editState.value.issue == null) autoSaveEdit()
            }
            return
        }
        val textChanged = value.text != current.field.text
        if (textChanged) draftGenerationCounter += 1L
        val dirty = value.text != current.savedText
        _editState.value = current.copy(
            field = value,
            dirty = dirty,
            fullTextLength = value.text.length,
        )
        if (pendingAutoSaveAfterComposition && value.composition == null) {
            pendingAutoSaveAfterComposition = false
            if (dirty && _editState.value.issue == null) autoSaveEdit()
        }
    }

    fun finishEditing(): Job? {
        val current = _editState.value
        if (!current.active) return null
        val job = scope.launch {
            while (_editState.value.active && (_editState.value.dirty || _editState.value.issue != null)) {
                if (!saveEditSuspending(SaveChoice.NORMAL)) return@launch
            }
            if (_editState.value.active && !_editState.value.dirty && _editState.value.issue == null) {
                pendingAutoSaveAfterComposition = false
                synchronized(bufferLock) { windowedBuffer = null }
                _editState.value = _editState.value.copy(active = false, window = null)
                onNotice(appContext.getString(R.string.editor_saved))
            }
        }
        activeSaveJob = job
        return job
    }

    fun saveEditedNote(): Job? {
        if (!_editState.value.active) return null
        val job = scope.launch {
            if (saveEditSuspending(SaveChoice.NORMAL)) {
                onNotice(appContext.getString(R.string.editor_saved))
            }
        }
        activeSaveJob = job
        return job
    }

    fun keepMine(): Job? {
        val current = _editState.value
        if (!current.active) return null
        val choice = if (current.issue == "missing") SaveChoice.RECREATE else SaveChoice.KEEP_MINE
        val job = scope.launch {
            if (saveEditSuspending(choice)) {
                synchronized(bufferLock) { windowedBuffer = null }
                _editState.value = _editState.value.copy(active = false, window = null)
                onNotice(appContext.getString(R.string.editor_saved))
            }
        }
        activeSaveJob = job
        return job
    }

    fun useDiskVersion(): Job? {
        if (!_editState.value.active) return null
        val job = scope.launch {
            saveMutex.withLock {
                if (!_editState.value.active) return@withLock
                _editState.value = _editState.value.copy(saving = true)
                val update = try {
                    loadMutex.withLock {
                        withContext(Dispatchers.IO) { documentRepository.useDiskVersion() }
                    }
                } catch (_: Exception) {
                    null
                }
                val text = update?.text
                if (text != null) {
                    synchronized(bufferLock) { windowedBuffer = null }
                    _editState.value = _editState.value.copy(
                        active = false,
                        field = TextFieldValue(text, _editState.value.field.selection.coerceIn(0, text.length)),
                        savedText = text,
                        dirty = false,
                        saving = false,
                        issue = null,
                        lastSaveOk = false,
                        window = null,
                        fullTextLength = text.length,
                    )
                    loadMutex.withLock { onRefreshLocked() }
                    onNotice(appContext.getString(R.string.editor_disk_loaded))
                } else {
                    _editState.value = _editState.value.copy(saving = false, issue = "save_failed")
                }
            }
        }
        activeSaveJob = job
        return job
    }

    fun saveConflictCopy(): Job? {
        if (!_editState.value.active) return null
        val job = scope.launch {
            if (saveEditSuspending(SaveChoice.CONFLICT_COPY)) {
                synchronized(bufferLock) { windowedBuffer = null }
                _editState.value = _editState.value.copy(active = false, window = null)
            }
        }
        activeSaveJob = job
        return job
    }

    fun recoverDraft(restore: Boolean): Job? {
        val current = _editState.value
        if (!current.active || current.issue != "recovery") return null
        val job = scope.launch {
            saveMutex.withLock {
                val active = _editState.value
                if (!active.active || active.issue != "recovery") return@withLock
                val sessionId = active.sessionId
                _editState.value = active.copy(saving = true)
                val update = try {
                    loadMutex.withLock {
                        withContext(Dispatchers.IO) { documentRepository.recoverDraft(restore) }
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    null
                }
                val latest = _editState.value
                if (!latest.active || latest.sessionId != sessionId) return@withLock
                if (update == null) {
                    reportSaveFailed("recovery.failed")
                    _editState.value = latest.copy(saving = false, lastSaveOk = false)
                    return@withLock
                }
                if (restore) {
                    val recoveredText = update.text
                    if (recoveredText != null) {
                        draftGenerationCounter += 1L
                        val targetOffset = (latest.window?.windowStart ?: 0) + latest.field.selection.min
                        _editState.value = applyFullTextState(
                            base = latest,
                            fullText = recoveredText,
                            fullOffset = targetOffset.coerceIn(0, recoveredText.length),
                            dirty = true,
                            issue = null,
                            externalTextVersion = latest.externalTextVersion + 1,
                            savedTextOverride = latest.savedText,
                        )
                    } else {
                        _editState.value = latest.copy(saving = false, issue = null, dirty = update.dirty)
                    }
                } else {
                    val dirtyNow = synchronized(bufferLock) {
                        windowedBuffer?.isDirty ?: (latest.field.text != latest.savedText)
                    }
                    _editState.value = latest.copy(
                        saving = false,
                        issue = null,
                        dirty = dirtyNow,
                    )
                }
            }
        }
        activeSaveJob = job
        return job
    }

    fun prepareCloseOnBackground(): Job? {
        val current = _editState.value
        if (!current.active || (!current.dirty && current.field.composition == null)) return null
        val (text, _) = authoritativeTextWithVersion()
        val temporary = (appContext.externalCacheDir ?: appContext.cacheDir).path
        return scope.launch {
            saveMutex.withLock {
                val latest = _editState.value
                if (!latest.active || latest.sessionId != current.sessionId) return@withLock
                val update = try {
                    loadMutex.withLock {
                        withContext(Dispatchers.IO) {
                            documentRepository.prepareClose(text = text, temporary = temporary, writeNote = false)
                        }
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    null
                }
                if (update == null || update.issue == DocumentIssue.SAVE_FAILED) {
                    reportSaveFailed("checkpoint.failed")
                }
            }
        }
    }

    fun autoSaveEdit(): Job? {
        val current = _editState.value
        if (!current.active || !current.dirty || current.saving || current.issue == "recovery") return null
        if (current.field.composition != null) {
            pendingAutoSaveAfterComposition = true
            prepareCloseOnBackground()
            return null
        }
        val job = scope.launch { saveEditSuspending(SaveChoice.NORMAL, skipIfComposing = true) }
        activeSaveJob = job
        return job
    }

    suspend fun flushBeforeNavigation(): Boolean {
        val ok = saveMutex.withLock {
            var attempts = 0
            while (_editState.value.active && (_editState.value.dirty || _editState.value.issue != null)) {
                if (attempts >= 3) return@withLock false
                attempts += 1
                if (!saveEditLocked(SaveChoice.NORMAL, skipIfComposing = false)) {
                    return@withLock false
                }
            }
            if (!_editState.value.active || (!_editState.value.dirty && _editState.value.issue == null)) {
                pendingAutoSaveAfterComposition = false
                synchronized(bufferLock) { windowedBuffer = null }
                _editState.value = EditState()
                true
            } else {
                false
            }
        }
        return ok
    }

    suspend fun saveEditSuspending(
        choice: SaveChoice,
        skipIfComposing: Boolean = false,
    ): Boolean {
        var needsResave = false
        val result = saveMutex.withLock {
            val ok = saveEditLocked(choice, skipIfComposing)
            val latest = _editState.value
            if (ok && latest.active && latest.dirty && latest.issue == null) {
                needsResave = true
            }
            ok
        }
        if (needsResave) {
            autoSaveEdit()
        }
        return result
    }

    private suspend fun saveEditLocked(choice: SaveChoice, skipIfComposing: Boolean): Boolean {
        val current = _editState.value
        if (!current.active) return true
        if (skipIfComposing && current.field.composition != null) {
            pendingAutoSaveAfterComposition = true
            return false
        }
        if (choice == SaveChoice.NORMAL && !current.dirty && current.issue == null) {
            return true
        }
        val (text, bufferVersion) = authoritativeTextWithVersion()
        val sessionId = current.sessionId
        _editState.value = current.copy(saving = true, issue = null, choice = choice.name)
        val temporary = (appContext.externalCacheDir ?: appContext.cacheDir).path
        val update: DocumentUpdate? = try {
            loadMutex.withLock {
                withContext(Dispatchers.IO) {
                    DebugProbes.traceMainThread("save") {
                        documentRepository.replaceAndSave(text, temporary, choice)
                    }
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            null
        }
        if (update == null) {
            reportSaveFailed("io.failure")
            _editState.value = _editState.value.copy(saving = false, issue = "save_failed", lastSaveOk = false)
            return false
        }
        DebugProbes.recordSaveIssue(update.issue.name)
        val copy = update.copyPath
        if (copy != null) {
            val diskUpdate = if (update.issue == DocumentIssue.MISSING) {
                null
            } else {
                try {
                    loadMutex.withLock {
                        withContext(Dispatchers.IO) { documentRepository.useDiskVersion() }
                    }
                } catch (_: Exception) {
                    null
                }
            }
            if (diskUpdate?.text == null) {
                pendingAutoSaveAfterComposition = false
                synchronized(bufferLock) { windowedBuffer = null }
                _editState.value = _editState.value.copy(
                    active = false,
                    saving = false,
                    dirty = false,
                    copyPath = copy,
                    lastSaveOk = true,
                    issue = null,
                    window = null,
                )
                loadMutex.withLock { onOpenConflictCopyLocked(copy) }
            } else {
                _editState.value = _editState.value.copy(
                    saving = false,
                    dirty = false,
                    copyPath = copy,
                    lastSaveOk = true,
                    issue = null,
                )
                loadMutex.withLock { onRefreshLocked() }
            }
            onNotice(appContext.getString(R.string.editor_copy_saved, copy))
            return true
        }
        return when (update.issue) {
            DocumentIssue.CONFLICT -> {
                _editState.value = _editState.value.copy(saving = false, issue = "conflict", lastSaveOk = false)
                false
            }
            DocumentIssue.MISSING -> {
                _editState.value = _editState.value.copy(saving = false, issue = "missing", lastSaveOk = false)
                false
            }
            DocumentIssue.RECOVERY -> {
                _editState.value = _editState.value.copy(saving = false, issue = "recovery", lastSaveOk = false)
                false
            }
            DocumentIssue.SAVE_FAILED -> {
                reportSaveFailed(update.issue.name)
                _editState.value = _editState.value.copy(saving = false, issue = "save_failed", lastSaveOk = false)
                false
            }
            DocumentIssue.NONE -> {
                val latest = _editState.value
                val (dirtyAfterSave, savedTextAfter) = if (bufferVersion != null) {
                    val dirtyNow = synchronized(bufferLock) {
                        val buf = windowedBuffer
                        if (buf != null && latest.active && latest.sessionId == sessionId) {
                            buf.markSaved(bufferVersion)
                            buf.isDirty
                        } else {
                            false
                        }
                    }
                    dirtyNow to ""
                } else {
                    val changedDuringSave = latest.active && latest.sessionId == sessionId && latest.field.text != text
                    changedDuringSave to text
                }
                _editState.value = latest.copy(
                    savedText = savedTextAfter,
                    dirty = dirtyAfterSave,
                    saving = false,
                    issue = null,
                    lastSaveOk = true,
                    lastSaveMicros = update.saveMicros.toLong(),
                )
                loadMutex.withLock { onRefreshLocked() }
                true
            }
        }
    }

    private fun reportSaveFailed(issue: String) {
        DebugProbes.recordSaveIssue(issue)
        onNotice(appContext.getString(R.string.editor_save_failed))
    }

    suspend fun handleExternalRefreshWhileEditing(): Boolean {
        val before = _editState.value
        if (!before.active || before.issue == "recovery") return false
        val sessionId = before.sessionId
        val observedGeneration = draftGenerationCounter
        if (before.dirty || before.field.composition != null) {
            val update = try {
                withContext(Dispatchers.IO) { documentRepository.refreshSession() }
            } catch (_: Exception) {
                null
            } ?: return false
            when (update.issue) {
                DocumentIssue.CONFLICT -> _editState.value = _editState.value.copy(issue = "conflict")
                DocumentIssue.MISSING -> _editState.value = _editState.value.copy(issue = "missing")
                else -> Unit
            }
            return false
        }
        val update = try {
            withContext(Dispatchers.IO) { documentRepository.refreshSession() }
        } catch (_: Exception) {
            null
        } ?: return false
        val mid = _editState.value
        if (!mid.active || mid.sessionId != sessionId) return false
        if (draftGenerationCounter != observedGeneration || mid.dirty || mid.field.composition != null) {
            when (update.issue) {
                DocumentIssue.CONFLICT -> _editState.value = mid.copy(issue = "conflict")
                DocumentIssue.MISSING -> _editState.value = mid.copy(issue = "missing")
                else -> Unit
            }
            return false
        }
        val text = update.text ?: return true
        val accepted = try {
            withContext(Dispatchers.IO) { documentRepository.acceptExternal(update.revision.toLong()) }
        } catch (_: Exception) {
            false
        }
        val after = _editState.value
        when (
            decideExternalRefresh(
                stillActive = after.active,
                sameSession = after.sessionId == sessionId,
                expectedGeneration = observedGeneration,
                currentGeneration = draftGenerationCounter,
                accepted = accepted,
                dirty = after.dirty,
                composing = after.field.composition != null,
            )
        ) {
            ExternalRefreshDecision.IGNORE -> return false
            ExternalRefreshDecision.KEEP_CONFLICT -> {
                // Preserve edits typed while acceptExternal was suspended instead of resetting dirty = false.
                _editState.value = after.copy(issue = "conflict")
                return false
            }
            ExternalRefreshDecision.APPLY -> {
                draftGenerationCounter += 1L
                val targetOffset = (after.window?.windowStart ?: 0) + after.field.selection.min
                _editState.value = applyFullTextState(
                    base = after,
                    fullText = text,
                    fullOffset = targetOffset.coerceIn(0, text.length),
                    dirty = false,
                    issue = null,
                    externalTextVersion = after.externalTextVersion + 1,
                    savedTextOverride = text,
                )
                return true
            }
        }
    }

    suspend fun awaitSaveIdle() {
        activeSaveJob?.join()
    }
}
