// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import android.app.Application
import androidx.compose.ui.text.input.TextFieldValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.agent.AgentFailure
import io.github.groundgrounder.hortus.agent.AgentSessionController
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.app.IntentRouter
import io.github.groundgrounder.hortus.app.ReadableFile
import io.github.groundgrounder.hortus.core.TreeEntry
import io.github.groundgrounder.hortus.core.resolveSourceLink
import io.github.groundgrounder.hortus.core.extractMarkdownLinkAtUtf16
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.core.settings.ReaderSpacing
import io.github.groundgrounder.hortus.data.matchesEntry
import io.github.groundgrounder.hortus.core.model.BacklinkRow
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.RecentNote
import io.github.groundgrounder.hortus.core.model.TagNoteRow
import io.github.groundgrounder.hortus.core.model.TextLink
import io.github.groundgrounder.hortus.core.settings.AppSettings
import io.github.groundgrounder.hortus.core.settings.ReaderPreferenceState
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.KnowledgeState
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import io.github.groundgrounder.hortus.reader.model.NewNoteState
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.model.ScrollTarget
import io.github.groundgrounder.hortus.reader.model.SearchState
import io.github.groundgrounder.hortus.reader.model.SearchTab
import io.github.groundgrounder.hortus.reader.model.selectRollbackStagingDirectory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.atomic.AtomicLong

internal fun evictHiddenPaneContents(
    contents: Map<String, NoteContent>,
    visiblePaths: Set<String>,
    dirtyEditorPath: String?,
): Map<String, NoteContent> {
    if (contents.isEmpty()) return contents
    val keep = if (dirtyEditorPath != null) visiblePaths + dirtyEditorPath else visiblePaths
    val retained = contents.filterKeys { it in keep }
    return if (retained.size == contents.size) contents else retained
}

/**
 * 阅读与轻编辑主 ViewModel：跨配置变更存活，协调 VaultRepository、DocumentRepository、
 * EditorSessionController、SearchKnowledgeController 与 NewNoteShortcutController，
 * 并在 onCleared() 确定性关闭全部原生句柄。
 */
internal class ReaderViewModel(application: Application) : AndroidViewModel(application) {
    private val appContext = application.applicationContext
    private val services = HortusServices.get(appContext)
    val agentProfiles = services.agentProfiles
    private val settingsRepository = services.settingsRepository
    private val shortcuts = services.shortcutStore
    private val diagramService = services.diagramService
    private val mathService = services.mathService

    private lateinit var embedRepository: io.github.groundgrounder.hortus.data.EmbedRepository
    private val vaultRepository = services.createVaultRepository {
        if (::embedRepository.isInitialized) embedRepository.invalidate()
    }
    private val documentRepository = services.createDocumentRepository(vaultRepository) {
        if (::embedRepository.isInitialized) embedRepository.invalidate()
    }

    init {
        embedRepository = services.createEmbedRepository(vaultRepository)
        viewModelScope.launch {
            settingsRepository.preload()
            shortcuts.load()
        }
    }

    private val layoutRepository = WorkspaceLayoutRepository(File(appContext.filesDir, "config"))
    private val layoutWriteMutex = Mutex()
    private var layoutUserChanged = false
    private val _workspaceLayout = MutableStateFlow(WorkspaceLayout())
    val workspaceLayout: StateFlow<WorkspaceLayout> = _workspaceLayout.asStateFlow()
    private val _documentPanes = MutableStateFlow(DocumentPanes())
    val documentPanes: StateFlow<DocumentPanes> = _documentPanes.asStateFlow()
    private val _paneContents = MutableStateFlow<Map<String, NoteContent>>(emptyMap())
    val paneContents: StateFlow<Map<String, NoteContent>> = _paneContents.asStateFlow()

    private val loadMutex = Mutex()
    private val openRequestSeq = AtomicLong(0)
    private val navigation = ReaderNavigation()
    private var persistSessionPreference = true
    private var previewReturn: NoteContent? = null

    private val _readerState = MutableStateFlow(ReaderUiState())
    val readerState: StateFlow<ReaderUiState> = _readerState.asStateFlow()

    private val _settingsOpen = MutableStateFlow(false)
    val settingsOpen: StateFlow<Boolean> = _settingsOpen.asStateFlow()
    var agentSettingsFirst = false
        private set

    private val _changesRevision = MutableStateFlow(0L)
    val changesRevision: StateFlow<Long> = _changesRevision.asStateFlow()

    private val _sourceModeByPath = MutableStateFlow<Map<String, Boolean>>(emptyMap())
    val sourceModeByPath: StateFlow<Map<String, Boolean>> = _sourceModeByPath.asStateFlow()
    private val sourceAnchors = mutableMapOf<String, Pair<Int, Int>>()

    val agentSession: AgentSessionController = AgentSessionController(
        services = services,
        stagingDirectory = ::agentStagingDirectory,
        onVaultWritten = { root ->
            refreshAgentWrites(root)
            _changesRevision.value += 1L
        },
        currentVault = { _readerState.value.vaultPath },
        onHistoryChanged = { _changesRevision.value += 1L },
    )

    val changesController: ChangesController = ChangesController(
        context = appContext,
        scope = viewModelScope,
        services = services,
        currentVault = { _readerState.value.vaultPath },
        preferredSessionId = { agentSession.state.value.activeSessionId },
        stagingDirectory = ::rollbackStagingDirectoryOrNull,
        hasUnsavedEdits = { paths ->
            editorController.isActive && editorController.isDirty &&
                _readerState.value.content?.path in paths
        },
        draftGeneration = { editorController.draftGeneration },
        onAfterRollback = { root, _ -> refreshVaultAfterMutation(root, closeCleanEditorOnDelete = true) },
    )

    init {
        viewModelScope.launch {
            val layout = withContext(Dispatchers.IO) { layoutRepository.read() }
            if (!layoutUserChanged) {
                _workspaceLayout.value = layout
            }
        }
        viewModelScope.launch {
            readerState.collect { state ->
                val content = state.content ?: return@collect
                if (!content.externalPreview && _documentPanes.value.panes.any { content.path in it.tabs }) {
                    _paneContents.value = prunePaneContents(_paneContents.value + (content.path to content))
                }
            }
        }
    }

    private lateinit var editorController: EditorSessionController

    private val syncController = ReaderSyncController(
        context = appContext,
        scope = viewModelScope,
        settingsRepository = settingsRepository,
        diagramService = diagramService,
        vaultRepository = vaultRepository,
        documentRepository = documentRepository,
        embedVersion = embedRepository.mutationVersion,
        loadMutex = loadMutex,
        readerState = _readerState,
        onClearCaches = { services.clearCaches() },
        isEditorActive = { ::editorController.isInitialized && editorController.isActive },
        onHandleExternalRefreshWhileEditing = { editorController.handleExternalRefreshWhileEditing() },
    )

    val appSettings: StateFlow<AppSettings> = syncController.appSettings
    val bodySizePx: StateFlow<Float> = syncController.bodySizePx
    val cacheClearedCount: StateFlow<Long> = syncController.cacheClearedCount

    init {
        editorController = EditorSessionController(
            context = appContext,
            scope = viewModelScope,
            documentRepository = documentRepository,
            loadMutex = loadMutex,
            onNotice = ::notice,
            onRefreshLocked = { syncController.refreshInternal() },
            onOpenConflictCopyLocked = { copyPath ->
                openInternal(copyPath, null, push = true, restoreAnchor = false)
            },
        )
    }

    val editState: StateFlow<EditState> = editorController.editState

    @Volatile
    private var liveOutlineRows: List<io.github.groundgrounder.hortus.core.model.OutlineRow>? = null
    @Volatile
    private var liveOutlineKey: Pair<String, Long>? = null

    private val searchKnowledgeController = SearchKnowledgeController(
        scope = viewModelScope,
        vaultRepository = vaultRepository,
        documentRepository = documentRepository,
        currentContent = { _readerState.value.content },
        liveOutline = {
            val edit = editorController.editState.value
            val key = liveOutlineKey
            if (edit.active && key != null && key.first == edit.path && key.second == edit.sessionId) {
                liveOutlineRows
            } else {
                null
            }
        },
    )
    val searchState: StateFlow<SearchState> = searchKnowledgeController.searchState
    val sidebarSearchState: StateFlow<SearchState> = searchKnowledgeController.sidebarSearchState
    val knowledgeState: StateFlow<KnowledgeState> = searchKnowledgeController.knowledgeState

    private val newNoteShortcuts = NewNoteShortcutController(
        context = appContext,
        scope = viewModelScope,
        vaultRepository = vaultRepository,
        shortcuts = shortcuts,
        currentContent = { _readerState.value.content },
        onNotice = ::notice,
        onCreatedAndOpen = { path ->
            val token = openRequestSeq.incrementAndGet()
            openNoteInternal(path, null, token)
        },
    )
    val newNoteState: StateFlow<NewNoteState> = newNoteShortcuts.newNoteState

    val renderBridge: ItemRenderBridge = ReaderRenderBridge(
        mathService = mathService,
        diagramService = diagramService,
        embedRepository = embedRepository,
        documentRepository = documentRepository,
    )

    val contentWidthPx: Int get() = syncController.contentWidthPx
    val lastVisibleBlockId: Long? get() = navigation.lastVisibleBlockId
    val lastVisibleOffsetPx: Int get() = navigation.lastVisibleOffsetPx

    val preferencesState: ReaderPreferenceState get() = settingsRepository.currentReaderState()
    val preferencesFlow: StateFlow<ReaderPreferenceState> = settingsRepository.readerState
    val isPreferencesLoaded: Boolean get() = settingsRepository.isPreloaded

    suspend fun awaitPreferences(): ReaderPreferenceState {
        settingsRepository.preload()
        return settingsRepository.readerState.value
    }

    val canEdit: Boolean
        get() = _readerState.value.content?.let {
            !it.externalPreview && it.readOnlyReason == null && !_readerState.value.loading
        } ?: false

    fun setThemeMode(mode: ThemeMode): Job = syncController.setThemeMode(mode)
    fun setFontSizeSp(fontSizeSp: Float): Job = syncController.setFontSizeSp(fontSizeSp)
    fun setFontScale(fontScale: Float): Job? = syncController.setFontScale(fontScale)
    fun clearCaches(): Job = syncController.clearCaches()
    fun openSettings() {
        agentSettingsFirst = false
        _settingsOpen.value = true
    }

    fun openAgentSettings() {
        agentSettingsFirst = true
        _settingsOpen.value = true
    }
    fun closeSettings() { _settingsOpen.value = false }

    fun setReaderFont(font: ReaderFont): Job = viewModelScope.launch {
        settingsRepository.setReaderFont(font)
    }

    fun setReaderSpacing(spacing: ReaderSpacing): Job = viewModelScope.launch {
        settingsRepository.setReaderSpacing(spacing)
    }

    fun toggleSidebar(side: SidebarSide) {
        val current = _workspaceLayout.value
        updateWorkspace(current.update(side, current[side].copy(visible = !current[side].visible)))
    }

    fun activateTool(side: SidebarSide, tool: WorkspaceTool) {
        val current = _workspaceLayout.value
        updateWorkspace(current.update(side, current[side].activate(tool)))
    }

    fun moveTool(tool: WorkspaceTool, side: SidebarSide, group: Int) {
        updateWorkspace(_workspaceLayout.value.move(tool, side, group))
    }

    fun mergeSidebar(side: SidebarSide) {
        val current = _workspaceLayout.value
        updateWorkspace(current.update(side, current[side].merge()))
    }

    fun resizeSidebar(side: SidebarSide, fraction: Float) {
        val current = _workspaceLayout.value
        updateWorkspace(current.update(side, current[side].copy(upperFraction = fraction.coerceIn(0f, 1f))))
    }

    fun resetWorkspace() {
        updateWorkspace(WorkspaceLayout())
        _documentPanes.value = _documentPanes.value.reset()
        _paneContents.value = prunePaneContents(_paneContents.value)
    }

    private fun prunePaneContents(contents: Map<String, NoteContent>): Map<String, NoteContent> {
        val visiblePaths = _documentPanes.value.panes.mapNotNullTo(hashSetOf()) { it.active }
        _readerState.value.content?.takeUnless { it.externalPreview }?.path?.let(visiblePaths::add)
        val dirtyPath = if (::editorController.isInitialized && editorController.isActive && editorController.isDirty) {
            editorController.editState.value.path
        } else null
        return evictHiddenPaneContents(contents, visiblePaths, dirtyPath)
    }

    private fun updateWorkspace(layout: WorkspaceLayout) {
        if (layout == _workspaceLayout.value) return
        layoutUserChanged = true
        _workspaceLayout.value = layout
        viewModelScope.launch {
            layoutWriteMutex.withLock {
                val latest = _workspaceLayout.value
                withContext(Dispatchers.IO) { runCatching { layoutRepository.write(latest) } }
            }
        }
    }

    fun focusPane(id: Int) {
        val pane = _documentPanes.value.panes.firstOrNull { it.id == id } ?: return
        pane.active?.let { openNote(it) }
    }

    private fun scheduleMissingPaneReload() {
        val vaultRoot = vaultRepository.vaultRoot ?: return
        val missing = _documentPanes.value.panes
            .mapNotNull { it.active }
            .distinct()
            .filter { it !in _paneContents.value }
        if (missing.isEmpty()) return
        val width = syncController.resolvedWidthPx()
        val size = bodySizePx.value
        viewModelScope.launch {
            loadMutex.withLock {
                if (vaultRepository.vaultRoot != vaultRoot) return@withLock
                for (path in missing) {
                    val activePaths = _documentPanes.value.panes.mapNotNullTo(hashSetOf()) { it.active }
                    if (path !in activePaths || path in _paneContents.value) continue
                    val loaded = runCatching {
                        documentRepository.openNote(vaultRoot, path, width, size, activate = false)
                    }.getOrNull() ?: continue
                    val currentActive = _documentPanes.value.panes.mapNotNullTo(hashSetOf()) { it.active }
                    if (vaultRepository.vaultRoot == vaultRoot && path in currentActive) {
                        _paneContents.value = prunePaneContents(_paneContents.value + (path to loaded))
                    }
                }
            }
        }
    }

    fun moveTab(path: String, id: Int) {
        _documentPanes.value = _documentPanes.value.move(path, id)
        _paneContents.value = prunePaneContents(_paneContents.value)
        scheduleMissingPaneReload()
        openNote(path)
    }

    fun splitTab(path: String) {
        val next = _documentPanes.value.split(path)
        if (next != _documentPanes.value) {
            _documentPanes.value = next
            _paneContents.value = prunePaneContents(_paneContents.value)
            scheduleMissingPaneReload()
            openNote(path)
        }
    }

    fun openInNewPane(path: String): Job {
        val token = openRequestSeq.incrementAndGet()
        return viewModelScope.launch {
            if (!editorController.flushBeforeNavigation()) return@launch
            loadMutex.withLock {
                if (openRequestSeq.get() != token) return@withLock
                openInternal(path, null, push = true, restoreAnchor = true, beside = true)
            }
        }
    }

    fun closeTab(path: String): Job = viewModelScope.launch {
        if (!editorController.flushBeforeNavigation()) return@launch
        loadMutex.withLock {
            val next = _documentPanes.value.close(path)
            if (next == _documentPanes.value) return@withLock
            _documentPanes.value = next
            _paneContents.value = prunePaneContents(_paneContents.value - path)
            navigation.removePaths(setOf(path))
            _sourceModeByPath.value = _sourceModeByPath.value - path
            sourceAnchors.remove(path)
            documentRepository.closeTab(path)
            if (_readerState.value.content?.path == path) openRemainingTab()
            scheduleMissingPaneReload()
        }
    }

    private suspend fun openRemainingTab() {
        val next = _documentPanes.value.focused.active
        if (next != null) {
            openInternal(next, null, push = false, restoreAnchor = true)
        } else {
            _readerState.value = _readerState.value.copy(content = null, scrollTarget = null)
            if (persistSessionPreference) settingsRepository.saveReaderState(vaultRepository.vaultRoot, null)
        }
    }

    fun showSidebarSearch() = searchKnowledgeController.showSidebarSearch()
    fun setSidebarSearchQuery(query: String) = searchKnowledgeController.setSidebarSearchQuery(query)
    fun loadWorkspaceKnowledge() = searchKnowledgeController.loadKnowledge(
        knowledgeState.value.tab, knowledgeState.value.selectedTag,
    )

    fun openSearch() = searchKnowledgeController.openSearch(editorController.isActive)
    fun closeSearch() = searchKnowledgeController.closeSearch()
    fun setSearchTab(tab: SearchTab) = searchKnowledgeController.setSearchTab(tab)
    fun setSearchQuery(query: String) = searchKnowledgeController.setSearchQuery(query)

    fun openKnowledge(tab: KnowledgeTab, tag: String? = null, sheet: Boolean = true) =
        searchKnowledgeController.openKnowledge(tab, tag, sheet, editorController.isActive)

    fun closeKnowledge() = searchKnowledgeController.closeKnowledge()
    fun selectKnowledgeTab(tab: KnowledgeTab) = searchKnowledgeController.selectKnowledgeTab(tab)
    fun selectTag(tag: String) = searchKnowledgeController.selectTag(tag)

    fun updateLiveOutline(
        path: String,
        sessionId: Long,
        rows: List<io.github.groundgrounder.hortus.core.model.OutlineRow>,
    ) {
        val edit = editorController.editState.value
        if (!edit.active || edit.path != path || edit.sessionId != sessionId) return
        liveOutlineKey = path to sessionId
        liveOutlineRows = rows
        searchKnowledgeController.updateLiveOutline(rows)
    }

    fun openOutline(start: Int) {
        closeKnowledge()
        val content = _readerState.value.content ?: return
        scrollToSourceOffset(content, start)
    }

    fun openBacklink(row: BacklinkRow) {
        closeKnowledge()
        openNoteAt(row.source, row.startUtf16)
    }

    fun openTagNote(row: TagNoteRow) {
        closeKnowledge()
        openNote(row.path)
    }

    fun openTagInText(tag: String) = openKnowledge(KnowledgeTab.TAGS, tag)

    fun openNoteAt(path: String, offset: Int) {
        val current = _readerState.value.content
        if (current != null && current.path == path && !current.externalPreview) {
            scrollToSourceOffset(current, offset)
            return
        }
        navigation.pendingScroll = path to offset
        openNote(path)
    }

    private fun scrollToSourceOffset(content: NoteContent, offset: Int) {
        val edit = editorController.editState.value
        val target = if (edit.active && edit.path == content.path) {
            val maxOffset = if (edit.window != null) edit.fullTextLength else edit.field.text.length
            ScrollTarget(
                itemIndex = 0,
                offsetPx = 0,
                sourceAnchor = offset.coerceIn(0, maxOffset),
                requestId = navigation.nextRequestId(),
            )
        } else {
            navigation.sourceOffsetTarget(content, offset) ?: return
        }
        DebugProbes.recordOpenTarget(target)
        _readerState.value = _readerState.value.copy(scrollTarget = target)
        DebugProbes.recordAction("scroll_source:$offset")
    }

    val isAnyInputComposing: Boolean
        get() = (editState.value.active && editState.value.field.composition != null) ||
            agentSession.isInputComposing

    fun isSourceMode(content: NoteContent? = _readerState.value.content): Boolean = when {
        content == null -> false
        content.isMmd || content.isPlainText -> true
        else -> _sourceModeByPath.value[content.path] == true
    }

    /** 仅切换当前 Markdown 笔记的源码模式，绝不开启或退出编辑态。 */
    fun toggleSourceMode() {
        val content = _readerState.value.content ?: return
        if (!isMarkdownSourceToggleable(content)) return
        val next = _sourceModeByPath.value[content.path] != true
        _sourceModeByPath.value = _sourceModeByPath.value + (content.path to next)
        if (editorController.isActive && editorController.editState.value.path == content.path) {
            editorController.setSourceMode(next)
        }
    }

    fun startEditing() {
        if (editorController.isActive) return
        val content = _readerState.value.content ?: return
        if (!canEdit) {
            editorController.startEditing(content, canEdit = false)
            return
        }
        closeSearch()
        closeKnowledge()
        newNoteShortcuts.dismissNewNoteDialog()
        val source = isSourceMode(content)
        val savedSourceAnchor = if (source && isMarkdownSourceToggleable(content)) {
            sourceAnchors[content.path]
        } else {
            null
        }
        val target = if (savedSourceAnchor == null) restoreTarget(content) else null
        val offset = savedSourceAnchor?.first
            ?: target?.sourceAnchor
            ?: content.items.getOrNull(target?.itemIndex ?: 0)?.sourceStart
            ?: 0
        val offsetPx = savedSourceAnchor?.second ?: target?.offsetPx ?: 0
        editorAnchor = null
        editorController.startEditing(
            content, canEdit = true, sourceMode = source,
            offset = offset.coerceIn(0, content.sourceText.length),
            offsetPx = offsetPx.coerceAtLeast(0),
        )
    }

    /** 双击阅读态正文时按精确源文本偏移进入编辑，保留当前正交源码模式。 */
    fun startEditingAt(sourceOffset: Int, offsetPx: Int = 0) {
        if (editorController.isActive) return
        val content = _readerState.value.content ?: return
        if (!canEdit) {
            editorController.startEditing(content, canEdit = false)
            return
        }
        closeSearch()
        closeKnowledge()
        newNoteShortcuts.dismissNewNoteDialog()
        val source = isSourceMode(content)
        editorAnchor = null
        editorController.startEditing(
            content,
            canEdit = true,
            sourceMode = source,
            offset = sourceOffset.coerceIn(0, content.sourceText.length),
            offsetPx = offsetPx.coerceAtLeast(0),
        )
    }

    fun toggleEditing() {
        if (editorController.isActive) finishEditing() else startEditing()
    }

    fun updateReadOnlySourceAnchor(path: String, offset: Int, offsetPx: Int) {
        if (!editState.value.active) {
            sourceAnchors[path] = offset.coerceAtLeast(0) to offsetPx.coerceAtLeast(0)
        }
    }

    fun readOnlySourceAnchor(path: String): Pair<Int, Int>? {
        val edit = editState.value
        val anchor = editorAnchor
        if (!edit.active && edit.path == path && anchor?.sessionId == edit.sessionId) {
            return anchor.offset to anchor.offsetPx
        }
        return sourceAnchors[path]
    }

    suspend fun openEditorDocument(content: NoteContent) =
        documentRepository.openEditorDocument(content.vaultPath, content.path)

    suspend fun openMemoryDocument(vaultPath: String?, path: String, text: String) =
        documentRepository.openMemoryDocument(vaultPath, path, text)

    fun updateEditText(value: TextFieldValue) = editorController.updateEditText(value)
    fun relocateEditorWindow(
        sessionId: Long,
        targetFullOffset: Int,
        centerBias: Float = 0.25f,
        preserveSelectionFullOffset: Int? = null,
    ) = editorController.relocateWindow(sessionId, targetFullOffset, centerBias, preserveSelectionFullOffset)
    fun moveEditorWindow(sessionId: Long, previous: Boolean) =
        editorController.moveWindow(sessionId, previous)
    fun scanEditorOutline(sessionId: Long) = editorController.scanOutline(sessionId)
    fun findInEditorBuffer(sessionId: Long, query: String) = editorController.findInBuffer(sessionId, query)
    suspend fun replaceRangeInEditorBuffer(
        sessionId: Long,
        range: io.github.groundgrounder.hortus.reader.editor.SourceRange,
        replacement: String,
    ) = editorController.replaceRangeInBuffer(sessionId, range, replacement)
    suspend fun replaceAllInEditorBuffer(sessionId: Long, query: String, replacement: String) =
        editorController.replaceAllInBuffer(sessionId, query, replacement)
    private var editorAnchor: EditorAnchor? = null

    fun updateEditorAnchor(sessionId: Long, offset: Int, offsetPx: Int) {
        if (editState.value.active && editState.value.sessionId == sessionId) {
            editorAnchor = EditorAnchor(sessionId, offset, offsetPx)
        }
    }

    private data class EditorAnchor(val sessionId: Long, val offset: Int, val offsetPx: Int)

    fun finishEditing(): Job? = editorController.finishEditing()
    fun saveEditedNote(): Job? = editorController.saveEditedNote()
    fun keepMine(): Job? = editorController.keepMine()
    fun useDiskVersion(): Job? = editorController.useDiskVersion()
    fun saveConflictCopy(): Job? = editorController.saveConflictCopy()
    fun recoverDraft(restore: Boolean): Job? = editorController.recoverDraft(restore)
    fun autoSaveEdit(): Job? = editorController.autoSaveEdit()

    fun openNewNoteDialog(parent: String? = null) = newNoteShortcuts.openNewNoteDialog(parent)
    fun dismissNewNoteDialog() = newNoteShortcuts.dismissNewNoteDialog()
    fun updateNewNoteName(name: String) = newNoteShortcuts.updateNewNoteName(name)
    fun selectNewNoteParent(parent: String) = newNoteShortcuts.selectNewNoteParent(parent)
    fun createNewNote(): Job? = newNoteShortcuts.createNewNote()
    fun pinCurrentNote(): Job? = newNoteShortcuts.pinCurrentNote()
    fun launchShortcutAsync(index: Int): Job = newNoteShortcuts.launchShortcutAsync(index)
    fun knownShortcutVaults(): Set<String> = newNoteShortcuts.knownShortcutVaults()
    fun shortcutNotesSync(): List<RecentNote> = newNoteShortcuts.shortcutNotesSync()

    fun openExternalPreview(fileName: String, text: String): Job {
        val requestToken = openRequestSeq.incrementAndGet()
        return viewModelScope.launch {
            settingsRepository.preload()
            if (openRequestSeq.get() != requestToken) return@launch
            if (!editorController.flushBeforeNavigation()) {
                clearPendingNavigation()
                return@launch
            }
            loadMutex.withLock {
                if (openRequestSeq.get() != requestToken) return@withLock
                val previous = _readerState.value.content
                if (previous != null && !previous.externalPreview) previewReturn = previous
                val width = syncController.resolvedWidthPx()
                val content = try {
                    documentRepository.openExternalPreview(
                        fileName = fileName,
                        text = text,
                        width = width,
                        bodySize = bodySizePx.value,
                        activeVaultPath = vaultRepository.vaultRoot,
                    )
                } catch (error: Exception) {
                    notice(error.message ?: "preview.failed")
                    return@withLock
                }
                DebugProbes.recordExternalMode("readonly_stream")
                val current = _readerState.value
                _readerState.value = current.copy(
                    loading = false,
                    error = null,
                    content = content,
                    scrollTarget = null,
                    openSequence = current.openSequence + 1,
                )
                DebugProbes.markContentInstalled()
                DebugProbes.recordAction("external_preview:$fileName")
            }
        }
    }

    fun setForeground(value: Boolean) {
        if (!value) autoSaveEdit()
    }

    fun start(
        vaultPath: String?,
        notePath: String?,
        persistPreference: Boolean = true,
    ): Job? {
        if (vaultPath == null) return null
        if (!IntentRouter.isValidVaultDirectory(vaultPath)) {
            notice(appContext.getString(R.string.vault_root_forbidden))
            return null
        }
        val requestToken = openRequestSeq.incrementAndGet()
        return viewModelScope.launch {
            if (openRequestSeq.get() != requestToken) return@launch
            if (!editorController.flushBeforeNavigation()) {
                clearPendingNavigation()
                return@launch
            }
            loadMutex.withLock {
                if (openRequestSeq.get() != requestToken) return@withLock
                startLocked(vaultPath, notePath, persistPreference = persistPreference)
            }
        }
    }

    fun openVaultAndPath(
        vaultPath: String,
        notePath: String,
        heading: String? = null,
        persistPreference: Boolean = true,
    ): Job {
        if (!IntentRouter.isValidVaultDirectory(vaultPath)) {
            notice(appContext.getString(R.string.vault_root_forbidden))
            return viewModelScope.launch { }
        }
        val requestToken = openRequestSeq.incrementAndGet()
        return viewModelScope.launch {
            if (openRequestSeq.get() != requestToken) return@launch
            if (!editorController.flushBeforeNavigation()) {
                clearPendingNavigation()
                return@launch
            }
            loadMutex.withLock {
                if (openRequestSeq.get() != requestToken) return@withLock
                if (_readerState.value.vaultPath != vaultPath) {
                    startLocked(vaultPath, notePath = null, persistPreference = persistPreference)
                }
                if (openRequestSeq.get() != requestToken) return@withLock
                val resolved = vaultRepository.resolveLink("", notePath) ?: notePath
                if (isReadablePath(resolved)) {
                    openInternal(resolved, heading, push = true, restoreAnchor = false)
                } else {
                    clearPendingNavigation()
                    notice(appContext.getString(R.string.link_not_found))
                }
            }
        }
    }

    private suspend fun startLocked(
        vaultPath: String,
        notePath: String?,
        persistPreference: Boolean,
    ) {
        if (!IntentRouter.isValidVaultDirectory(vaultPath)) {
            _readerState.value = _readerState.value.copy(
                loading = false,
                error = appContext.getString(R.string.vault_root_forbidden),
            )
            return
        }
        if (_readerState.value.vaultPath != vaultPath) {
            agentSession.newSession()
            changesController.reset()
        }
        settingsRepository.preload()
        DebugProbes.incrementOpenCount()
        persistSessionPreference = persistPreference
        searchKnowledgeController.reset()
        newNoteShortcuts.reset()
        previewReturn = null
        navigation.resetForVault()
        documentRepository.cleanupExternalPreview()
        documentRepository.closeDocument()
        _documentPanes.value = DocumentPanes()
        _paneContents.value = emptyMap()
        _sourceModeByPath.value = emptyMap()
        sourceAnchors.clear()
        val previous = _readerState.value
        _readerState.value = ReaderUiState(
            loading = true, openSequence = previous.openSequence, embedVersion = previous.embedVersion,
        )
        try {
            vaultRepository.openVault(vaultPath)
            vaultRepository.awaitScan()
            _readerState.value = _readerState.value.copy(
                vaultPath = vaultPath,
                tree = vaultRepository.tree.value,
            )
            if (persistPreference) {
                val saved = settingsRepository.currentReaderState()
                settingsRepository.saveReaderState(vaultPath, notePath ?: saved.notePath.takeIf { saved.vaultPath == vaultPath })
            }
            syncController.observeRepository()
            if (notePath != null) {
                openInternal(notePath, null, push = true, restoreAnchor = true)
            } else {
                _readerState.value = _readerState.value.copy(loading = false)
            }
        } catch (error: Exception) {
            _readerState.value = _readerState.value.copy(
                loading = false,
                error = error.message ?: "vault.open_failed",
            )
        }
    }

    fun openNote(path: String, heading: String? = null): Job {
        val requestToken = openRequestSeq.incrementAndGet()
        return viewModelScope.launch {
            openNoteInternal(path, heading, requestToken)
        }
    }

    private suspend fun openNoteInternal(
        path: String, heading: String?, requestToken: Long, sourceLines: SourceLines? = null,
    ) {
        if (openRequestSeq.get() != requestToken) return
        if (!editorController.flushBeforeNavigation()) {
            clearPendingNavigation()
            return
        }
        loadMutex.withLock {
            if (openRequestSeq.get() != requestToken) return@withLock
            val current = _readerState.value.content
            if (current?.path == path && !current.externalPreview) {
                val target = sourceLines?.let { navigation.sourceLineTarget(current, it) }
                    ?: heading?.let { navigation.headingTarget(current, it) }
                if (target != null) {
                    DebugProbes.recordOpenTarget(target)
                    _readerState.value = _readerState.value.copy(
                        scrollTarget = target,
                        openSequence = _readerState.value.openSequence + 1,
                    )
                }
                return@withLock
            }
            openInternal(path, heading, push = true, restoreAnchor = true, sourceLines = sourceLines)
        }
    }

    fun openPath(path: String, heading: String?): Job? {
        val content = _readerState.value.content
        val raw = if (heading != null) "$path#$heading" else path
        if (content != null && SourceLines.fromTarget(raw) != null) {
            return followLink(TextLink(0, 0, path, heading, null, "wiki", null, false))
        }
        val requestToken = openRequestSeq.incrementAndGet()
        if (content == null) {
            return viewModelScope.launch {
                if (openRequestSeq.get() != requestToken) return@launch
                if (!editorController.flushBeforeNavigation()) {
                    clearPendingNavigation()
                    return@launch
                }
                loadMutex.withLock {
                    if (openRequestSeq.get() != requestToken) return@withLock
                    val resolved = vaultRepository.resolveLink("", path) ?: path
                    if (openRequestSeq.get() != requestToken) return@withLock
                    if (isReadablePath(resolved)) {
                        openInternal(resolved, heading, push = true, restoreAnchor = false)
                    } else {
                        clearPendingNavigation()
                        notice(appContext.getString(R.string.link_not_found))
                    }
                }
            }
        }
        if (path == content.path) {
            if (heading != null) {
                navigation.headingTarget(content, heading)?.let {
                    _readerState.value = _readerState.value.copy(scrollTarget = it)
                }
            }
            return null
        }
        val sourcePath = content.path
        return viewModelScope.launch {
            val resolved = vaultRepository.resolveLink(sourcePath, path) ?: path
            if (openRequestSeq.get() != requestToken || _readerState.value.content?.path != sourcePath) {
                return@launch
            }
            if (isReadablePath(resolved)) {
                openNoteInternal(resolved, heading, requestToken)
            } else {
                clearPendingNavigation()
                notice(appContext.getString(R.string.link_not_found))
            }
        }
    }

    fun followLink(link: TextLink): Job? =
        _readerState.value.content?.let { followLink(link, it.path, it.sourceText) }

    fun followLink(link: TextLink, sourcePath: String, sourceText: String): Job? {
        val root = _readerState.value.content?.vaultPath ?: return null
        val token = openRequestSeq.incrementAndGet()
        return viewModelScope.launch {
            val resolution = when (link.resolution) {
                "markdown" -> withContext(Dispatchers.IO) {
                    val offset = link.sourceOffset ?: return@withContext null
                    val hit = extractMarkdownLinkAtUtf16(sourceText, offset.toULong())
                        ?: return@withContext null
                    resolveSourceLink(
                        hit.destination, File(root, sourcePath).absolutePath, root, false,
                    )
                }
                "markdown_direct" -> withContext(Dispatchers.IO) {
                    if (link.target.isBlank()) return@withContext null
                    resolveSourceLink(
                        link.target, File(root, sourcePath).absolutePath, root, false,
                    )
                }
                else -> vaultRepository.resolveWikiSourceLink(sourcePath, link.target, link.heading)
            }
            if (openRequestSeq.get() != token) return@launch
            val path = when (resolution?.kind) {
                "same_document" -> sourcePath
                "vault_note" -> resolution.vaultRelativePath
                else -> null
            }
            if (path == null) {
                if (link.resolution == "note" && link.resolvedPath != null && resolution == null) {
                    openNoteInternal(link.resolvedPath, link.heading, token)
                } else notice(appContext.getString(R.string.link_not_found))
                return@launch
            }
            DebugProbes.recordAction("link_open:$path")
            val resolved = resolution ?: return@launch
            val start = resolved.startLine?.toInt()
            val anchor = start?.takeIf { it > 0 }?.let { SourceLines(it, resolved.endLine?.toInt() ?: it) }
            openNoteInternal(path, resolved.heading, token, anchor)
        }
    }

    private suspend fun openInternal(
        path: String,
        heading: String?,
        push: Boolean,
        restoreAnchor: Boolean,
        beside: Boolean = false,
        sourceLines: SourceLines? = null,
    ) {
        DebugProbes.markOpenStarted()
        val vaultRoot = vaultRepository.vaultRoot ?: run {
            _readerState.value = _readerState.value.copy(loading = false, error = "vault not opened")
            return
        }
        if (_readerState.value.content?.externalPreview == true) {
            documentRepository.cleanupExternalPreview()
        }
        _readerState.value = _readerState.value.copy(loading = true, error = null, notice = null)
        val width = syncController.resolvedWidthPx()
        try {
            val content = documentRepository.openNote(vaultRoot, path, width, bodySizePx.value)
            navigation.recordVisit(path, heading, push)
            previewReturn = null
            val target = sourceLines?.let { navigation.sourceLineTarget(content, it) }
                ?: navigation.resolveOpenTarget(content, heading, restoreAnchor)
            val panes = _documentPanes.value
            val nextPanes = if (beside) panes.openBeside(path) else panes.open(path)
            _documentPanes.value = nextPanes
            val visiblePaths = nextPanes.panes.mapNotNullTo(hashSetOf()) { it.active }.apply { add(path) }
            val dirtyPath = if (::editorController.isInitialized && editorController.isActive && editorController.isDirty) {
                editorController.editState.value.path
            } else null
            _paneContents.value = evictHiddenPaneContents(_paneContents.value + (path to content), visiblePaths, dirtyPath)
            DebugProbes.recordOpenTarget(target)
            val prev = _readerState.value
            _readerState.value = prev.copy(
                loading = false,
                error = null,
                content = content,
                vaultPath = content.vaultPath,
                scrollTarget = target,
                openSequence = prev.openSequence + 1,
            )
            DebugProbes.markContentInstalled()
            if (persistSessionPreference) {
                settingsRepository.saveReaderState(content.vaultPath, content.path)
            }
            DebugProbes.clearAllHits()
            newNoteShortcuts.rememberShortcut(content)
            liveOutlineKey = null
            liveOutlineRows = null
            if (newNoteShortcuts.pendingEditPath == content.path) {
                newNoteShortcuts.pendingEditPath = null
                startEditing()
            } else if (!content.externalPreview && content.readOnlyReason == null &&
                documentRepository.initialIssue(content.path) == io.github.groundgrounder.hortus.core.DocumentIssue.RECOVERY
            ) {
                editorController.startEditing(content, canEdit = true, initialIssue = "recovery")
            }
        } catch (error: Exception) {
            clearPendingNavigation()
            _readerState.value = _readerState.value.copy(
                loading = false,
                error = error.message ?: "document.open_failed",
            )
        }
    }

    fun consumeScrollTarget(requestId: Long? = null) {
        val current = _readerState.value.scrollTarget ?: return
        if (requestId == null || current.requestId == requestId) {
            _readerState.value = _readerState.value.copy(scrollTarget = null)
        }
    }

    fun updateAnchor(blockId: Long, offsetPx: Int) =
        navigation.updateAnchor(_readerState.value.content?.path, blockId, offsetPx)

    fun updateAnchor(
        path: String,
        blockId: Long,
        offsetPx: Int,
        focused: Boolean,
        sourceOffset: Int? = null,
        lineOffsetPx: Int? = null,
    ) {
        if (focused && !editState.value.active && editState.value.path == path) editorAnchor = null
        navigation.updateAnchor(path, blockId, offsetPx, focused, sourceOffset, lineOffsetPx)
    }

    fun restoreTarget(content: NoteContent): ScrollTarget? {
        val edit = editState.value
        val anchor = editorAnchor
        if (!edit.active && edit.path == content.path && anchor?.sessionId == edit.sessionId) {
            val clampedOffset = anchor.offset.coerceIn(0, content.sourceText.length)
            val index = content.items.indexOfFirst {
                clampedOffset >= it.sourceStart && clampedOffset < it.sourceStart + it.sourceLength
            }.takeIf { it >= 0 }
                ?: content.items.indexOfFirst { it.sourceStart + it.sourceLength > clampedOffset }
            val item = content.items.getOrNull(index) ?: content.items.lastOrNull()
            if (item != null) {
                val offsetPx = if (index >= 0) anchor.offsetPx.coerceAtLeast(0) else 0
                navigation.updateAnchor(
                    path = content.path,
                    blockId = item.blockId,
                    offsetPx = offsetPx,
                    sourceOffset = clampedOffset,
                    lineOffsetPx = offsetPx,
                )
                val targetIndex = if (index >= 0) index else content.items.lastIndex
                return ScrollTarget(
                    itemIndex = targetIndex,
                    offsetPx = offsetPx,
                    sourceAnchor = clampedOffset,
                    requestId = navigation.nextRequestId(),
                )
            }
        }
        return navigation.restoreTarget(content)
    }

    fun setContentWidth(width: Int) = syncController.setContentWidth(width)
    fun refresh() = syncController.refresh()

    fun back(): Boolean {
        if (_settingsOpen.value) {
            _settingsOpen.value = false
            return true
        }
        if (editorController.isActive) {
            finishEditing()
            return true
        }
        val current = _readerState.value.content
        if (current?.externalPreview == true) {
            if (previewReturn == null) return false
            val requestToken = openRequestSeq.incrementAndGet()
            viewModelScope.launch {
                loadMutex.withLock {
                    if (openRequestSeq.get() != requestToken) return@withLock
                    val previous = previewReturn ?: return@withLock
                    previewReturn = null
                    documentRepository.cleanupExternalPreview()
                    openInternal(previous.path, null, push = false, restoreAnchor = true)
                }
            }
            return true
        }
        if (!navigation.canPop()) return false
        val requestToken = openRequestSeq.incrementAndGet()
        viewModelScope.launch {
            loadMutex.withLock {
                if (openRequestSeq.get() != requestToken) return@withLock
                val previous = navigation.popPrevious(_readerState.value.content) ?: return@withLock
                openInternal(previous.path, null, push = false, restoreAnchor = true)
            }
        }
        return true
    }

    fun canGoBack(): Boolean =
        _settingsOpen.value ||
            editorController.isActive ||
            (_readerState.value.content?.externalPreview == true && previewReturn != null) ||
            navigation.canPop()

    fun notice(message: String) = syncController.notice(message)
    fun clearNotice() = syncController.clearNotice()

    fun markFirstFrame() {
        if (_readerState.value.content != null) DebugProbes.markFirstFrame()
    }

    fun markFullyDrawn() = DebugProbes.markFullyDrawn()
    fun markActivityCreated() = DebugProbes.markActivityCreated()
    fun recordAction(action: String) = DebugProbes.recordAction(action)
    fun openVaultFromPicker(path: String) { start(path, null) }
    fun onActivityStop() { autoSaveEdit() }

    private fun clearPendingNavigation() {
        navigation.clearPending()
        newNoteShortcuts.pendingEditPath = null
    }

    private fun isReadablePath(path: String): Boolean = ReadableFile.fromPath(path) != null

    fun createFolder(parent: String, name: String): Job = mutateFiles {
        checkNotNull(vaultRepository.createFolder(parent, name.trim()))
    }

    fun renameEntry(entry: TreeEntry, name: String): Job = mutateFiles {
        val root = checkNotNull(vaultRepository.vaultRoot)
        val temporary = withContext(Dispatchers.IO) { rollbackStagingDirectoryOrNull(root) ?: appContext.cacheDir.path }
        val result = checkNotNull(vaultRepository.renameEntry(entry, name.trim(), temporary))
        if (result.entry.path != entry.path) {
            val transform = { path: String ->
                if (matchesEntry(path, entry)) result.entry.path + path.removePrefix(entry.path) else path
            }
            val moved = _documentPanes.value.panes.flatMap { it.tabs }.filter { matchesEntry(it, entry) }
            moved.forEach { documentRepository.closeTab(it) }
            navigation.renamePaths(transform)
            _sourceModeByPath.value = _sourceModeByPath.value.mapKeys { (path, _) -> transform(path) }
            val renamedAnchors = sourceAnchors.mapKeys { (path, _) -> transform(path) }
            sourceAnchors.clear()
            sourceAnchors.putAll(renamedAnchors)
            _documentPanes.value = _documentPanes.value.replacePaths(transform)
            val remainingContents = prunePaneContents(
                _paneContents.value - (moved + result.rewrittenPaths).toSet(),
            ).toMutableMap()
            runCatching {
                services.withWorkspace { it.renameDiagramState(root, entry.path, result.entry.path, entry.directory) }
            }.onFailure { notice(appContext.getString(R.string.file_operation_failed)) }
            _documentPanes.value.panes.mapNotNull { it.active }
                .filter { it != _documentPanes.value.focused.active && it !in remainingContents }
                .forEach { path ->
                    remainingContents[path] = documentRepository.openNote(
                        root, path, syncController.resolvedWidthPx(), bodySizePx.value, activate = false,
                    )
                }
            _paneContents.value = prunePaneContents(remainingContents)
            openRemainingTab()
            if (result.incompleteLinks) notice(appContext.getString(R.string.file_rename_incomplete))
        }
    }

    private fun rollbackStagingDirectoryOrNull(vault: String): String? =
        selectRollbackStagingDirectory(
            vault = File(vault),
            externalFilesDirs = appContext.getExternalFilesDirs(null).filterNotNull(),
            dataDir = File(appContext.dataDir.path),
            externalCacheDirs = appContext.externalCacheDirs.filterNotNull(),
            internalCacheDir = appContext.cacheDir,
            internalFilesDir = appContext.filesDir,
            deviceOf = { dir -> runCatching { android.system.Os.stat(dir.path).st_dev }.getOrNull() },
            canWrite = { dir -> dir.canWrite() },
        )?.path

    private fun agentStagingDirectory(vault: String): String =
        rollbackStagingDirectoryOrNull(vault) ?: throw AgentFailure("agent.staging_failed")

    private fun refreshAgentWrites(root: String) {
        viewModelScope.launch {
            refreshVaultAfterMutation(root, closeCleanEditorOnDelete = false)
        }
    }

    private suspend fun refreshVaultAfterMutation(root: String, closeCleanEditorOnDelete: Boolean) {
        loadMutex.withLock {
            if (_readerState.value.vaultPath != root) return@withLock
            try {
                vaultRepository.openVault(root, rescan = true)
                vaultRepository.awaitScan()
                val paths = vaultRepository.tree.value.mapTo(hashSetOf()) { it.path }
                val editing = editorController.isActive
                val focusedPath = _readerState.value.content?.path
                val keepFocusedEditor = editing && (!closeCleanEditorOnDelete || editorController.isDirty)
                val removed = _documentPanes.value.panes.flatMap { it.tabs }
                    .filterNot { it in paths || (keepFocusedEditor && it == focusedPath) }.toSet()
                if (closeCleanEditorOnDelete && editing && !editorController.isDirty && focusedPath in removed) {
                    editorController.reset()
                }
                removed.forEach { path ->
                    documentRepository.closeTab(path)
                    _documentPanes.value = _documentPanes.value.close(path)
                }
                navigation.removePaths(removed)
                _sourceModeByPath.value = _sourceModeByPath.value - removed
                removed.forEach(sourceAnchors::remove)
                _paneContents.value = _paneContents.value - removed
                if (focusedPath in removed) {
                    openRemainingTab()
                } else {
                    syncController.refreshInternal()
                }
                val focused = _readerState.value.content?.path
                val updated = prunePaneContents(_paneContents.value).toMutableMap()
                for (path in _documentPanes.value.panes.mapNotNull { it.active }.distinct()) {
                    if (path == focused) continue
                    updated[path] = documentRepository.openNote(
                        root, path, syncController.resolvedWidthPx(), bodySizePx.value, activate = false,
                    )
                }
                _paneContents.value = prunePaneContents(updated)
                loadWorkspaceKnowledge()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                notice(appContext.getString(R.string.file_operation_failed))
            }
        }
    }

    suspend fun resolveDeleteTarget(entry: TreeEntry): String? =
        runCatching { vaultRepository.resolveDeleteTarget(entry) }.getOrNull()

    fun deleteEntry(entry: TreeEntry, confirmedPath: String): Job = mutateFiles {
        check(vaultRepository.deleteEntry(entry, confirmedPath))
        val removed = _documentPanes.value.panes.flatMap { it.tabs }.filter { matchesEntry(it, entry) }.toSet()
        removed.forEach { path ->
            documentRepository.closeTab(path)
            _documentPanes.value = _documentPanes.value.close(path)
        }
        _paneContents.value = _paneContents.value - removed
        navigation.removePaths(removed)
        _sourceModeByPath.value = _sourceModeByPath.value - removed
        removed.forEach(sourceAnchors::remove)
        if (_readerState.value.content?.path in removed) openRemainingTab()
    }

    private fun mutateFiles(operation: suspend () -> Unit): Job = viewModelScope.launch {
        if (!editorController.flushBeforeNavigation()) return@launch
        loadMutex.withLock {
            try {
                operation()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                notice(appContext.getString(R.string.file_operation_failed))
            }
        }
    }

    internal suspend fun awaitSearchIdle() = searchKnowledgeController.awaitSearchIdle()
    internal suspend fun awaitKnowledgeIdle() = searchKnowledgeController.awaitKnowledgeIdle()
    internal suspend fun awaitSaveIdle() = editorController.awaitSaveIdle()

    override fun onCleared() {
        changesController.cancelScans()
        agentSession.close()
        syncController.cancelAll()
        searchKnowledgeController.cancelAll()
        documentRepository.close()
        vaultRepository.close()
        super.onCleared()
    }
}
