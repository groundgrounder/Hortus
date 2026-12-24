// SPDX-License-Identifier: AGPL-3.0-only
@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
package io.github.groundgrounder.hortus.reader.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.agent.AgentPanel
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.focus.DiagramFocusActivity
import io.github.groundgrounder.hortus.focus.FocusPayload
import io.github.groundgrounder.hortus.focus.FocusPayloads
import io.github.groundgrounder.hortus.reader.editor.EditorPane
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.model.KnowledgeState
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import io.github.groundgrounder.hortus.reader.model.ReaderCallbacks
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.model.readerPalette
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import io.github.groundgrounder.hortus.reader.state.isMarkdownSourceToggleable
import io.github.groundgrounder.hortus.reader.state.usesReadOnlySourceView
import kotlinx.coroutines.launch

@Composable
internal fun ReaderApp(
    viewModel: ReaderViewModel,
    hasAccess: Boolean,
    onRequestPermission: () -> Unit,
    onRegisterShortcuts: (((GlobalShortcut) -> Boolean)?) -> Unit = {},
) {
    val state by viewModel.readerState.collectAsStateWithLifecycle()
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val settingsOpen by viewModel.settingsOpen.collectAsStateWithLifecycle()
    var scaffoldShortcuts by remember { mutableStateOf<((GlobalShortcut) -> Boolean)?>(null) }
    val latestScaffoldShortcuts by rememberUpdatedState(scaffoldShortcuts)
    DisposableEffect(onRegisterShortcuts, viewModel) {
        val handler: (GlobalShortcut) -> Boolean = { shortcut ->
            if (shortcut == GlobalShortcut.ESCAPE && viewModel.settingsOpen.value) {
                viewModel.closeSettings()
                true
            } else {
                latestScaffoldShortcuts?.invoke(shortcut) ?: false
            }
        }
        onRegisterShortcuts(handler)
        onDispose { onRegisterShortcuts(null) }
    }
    val palette = readerPalette()
    val dark = when (settings.themeMode) {
        ThemeMode.SYSTEM -> isSystemInDarkTheme()
        ThemeMode.LIGHT -> false
        ThemeMode.DARK -> true
    }
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
        Box(Modifier.fillMaxSize()) {
            if (state.vaultPath == null && state.content == null) {
                HomeScreen(viewModel, hasAccess, onRequestPermission, state)
            } else {
                ReaderScaffold(
                    viewModel = viewModel,
                    state = state,
                    palette = palette,
                    dark = dark,
                    onRegisterShortcuts = { scaffoldShortcuts = it },
                )
            }
            if (settingsOpen) SettingsScreen(viewModel)
        }
    }
}

@Composable
private fun ReaderScaffold(
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    palette: ReaderPalette,
    dark: Boolean,
    onRegisterShortcuts: (((GlobalShortcut) -> Boolean)?) -> Unit,
) {
    val context = LocalContext.current
    val snackbarHost = remember { SnackbarHostState() }
    val tablet = LocalConfiguration.current.screenWidthDp >= 600
    val searchState by viewModel.searchState.collectAsStateWithLifecycle()
    val editState by viewModel.editState.collectAsStateWithLifecycle()
    val sourceModeByPath by viewModel.sourceModeByPath.collectAsStateWithLifecycle()
    val knowledge by viewModel.knowledgeState.collectAsStateWithLifecycle()
    val newNoteState by viewModel.newNoteState.collectAsStateWithLifecycle()
    val bodySizePx by viewModel.bodySizePx.collectAsStateWithLifecycle()
    val fontScale = LocalDensity.current.fontScale
    LaunchedEffect(fontScale) {
        viewModel.setFontScale(fontScale)
    }
    var chooseFolder by remember { mutableStateOf(false) }
    var fileRequest by remember { mutableStateOf<FileRequest?>(null) }
    var phoneAgent by remember { mutableStateOf(false) }
    var editorFindOpen by remember { mutableStateOf(false) }
    var tableOverlay by remember { mutableStateOf<(@Composable () -> Unit)?>(null) }

    LaunchedEffect(editState.active, editState.sessionId) {
        editorFindOpen = false
        tableOverlay = null
    }

    if (DebugProbes.enabled) {
        LaunchedEffect(tablet) { DebugProbes.recordLayoutMode(if (tablet) "tablet" else "phone") }
    }
    LaunchedEffect(state.vaultPath, state.content?.path) { viewModel.loadWorkspaceKnowledge() }
    val callbacks = remember(viewModel, dark, context) {
        ReaderCallbacks(
            onLink = { link, path, text -> viewModel.followLink(link, path, text) },
            onTag = viewModel::openTagInText,
            onOpenPath = viewModel::openPath,
            onFocus = { item, scene, collapsed ->
                val current = viewModel.readerState.value.content
                val token = FocusPayloads.put(
                    FocusPayload(
                        vaultPath = current?.vaultPath.orEmpty(),
                        notePath = item.documentKey,
                        documentKey = item.documentKey,
                        engineText = item.engineText,
                        mmd = item.mmd,
                        ordinal = item.ordinal,
                        revision = current?.revision ?: 0,
                        dark = dark,
                        collapsed = collapsed,
                        title = current?.title.orEmpty(),
                        renderWidth = scene.width,
                    ),
                )
                DiagramFocusActivity.start(context, token)
            },
            onNotice = viewModel::notice,
            onDoubleTapEdit = { sourceOffset, offsetPx ->
                if (viewModel.canEdit) viewModel.startEditingAt(sourceOffset, offsetPx)
            },
        )
    }

    val keyboard = LocalSoftwareKeyboardController.current
    val toggleEdit: () -> Unit = {
        if (editState.active) keyboard?.hide()
        viewModel.toggleEditing()
    }
    val latestShortcutHandler by rememberUpdatedState<(GlobalShortcut) -> Boolean> { shortcut ->
        val blockedByModal = viewModel.settingsOpen.value || newNoteState.open || editState.issue != null ||
            tableOverlay != null
        when (shortcut) {
            GlobalShortcut.ESCAPE -> when (
                resolveEscapeTarget(
                    settingsOpen = viewModel.settingsOpen.value,
                    searchOpen = searchState.open,
                    editing = editState.active,
                    editorFindOpen = editorFindOpen,
                    knowledgeOpen = knowledge.open,
                    phoneAgentOpen = phoneAgent,
                    tablet = tablet,
                )
            ) {
                EscapeTarget.SETTINGS -> {
                    viewModel.closeSettings()
                    true
                }
                EscapeTarget.SEARCH -> {
                    viewModel.closeSearch()
                    true
                }
                EscapeTarget.EDITOR_FIND -> {
                    editorFindOpen = false
                    true
                }
                EscapeTarget.KNOWLEDGE -> {
                    viewModel.closeKnowledge()
                    true
                }
                EscapeTarget.PHONE_AGENT -> {
                    phoneAgent = false
                    true
                }
                EscapeTarget.NONE -> false
            }
            GlobalShortcut.TOGGLE_EDIT -> {
                if (!blockedByModal && state.content != null && viewModel.canEdit && !state.loading) {
                    toggleEdit()
                    true
                } else {
                    false
                }
            }
            GlobalShortcut.TOGGLE_SOURCE_MODE -> {
                if (!blockedByModal && isMarkdownSourceToggleable(state.content) && !state.loading) {
                    viewModel.toggleSourceMode()
                    true
                } else {
                    false
                }
            }
            GlobalShortcut.OPEN_SEARCH -> {
                if (!blockedByModal) {
                    viewModel.openSearch()
                    true
                } else {
                    false
                }
            }
            GlobalShortcut.FIND_OR_SEARCH -> {
                if (!blockedByModal) {
                    if (editState.active) {
                        editorFindOpen = !editorFindOpen
                    } else {
                        viewModel.openSearch()
                    }
                    true
                } else {
                    false
                }
            }
            GlobalShortcut.SAVE -> {
                if (!blockedByModal && editState.active) {
                    viewModel.saveEditedNote()
                    true
                } else {
                    false
                }
            }
        }
    }
    DisposableEffect(onRegisterShortcuts) {
        onRegisterShortcuts { shortcut -> latestShortcutHandler(shortcut) }
        onDispose { onRegisterShortcuts(null) }
    }
    BackHandler(enabled = phoneAgent || searchState.open || viewModel.canGoBack()) {
        when {
            phoneAgent -> phoneAgent = false
            searchState.open -> viewModel.closeSearch()
            editState.active -> toggleEdit()
            else -> viewModel.back()
        }
    }
    LaunchedEffect(state.notice ?: state.error) {
        (state.notice ?: state.error)?.let {
            snackbarHost.showSnackbar(it)
            viewModel.clearNotice()
        }
    }

    val detail: @Composable (ReaderUiState, Boolean, Modifier) -> Unit = { initial, focused, modifier ->
        val content = initial.content
        if (content == null) {
            Box(modifier) { WorkspaceEmpty(R.string.workspace_no_file) }
        } else if (editState.active && focused && editState.path == content.path) {
            key(editState.sessionId) {
                EditorPane(
                    viewModel = viewModel,
                    content = content,
                    edit = editState,
                    bodySize = bodySizePx,
                    palette = palette,
                    dark = dark,
                    tablet = tablet,
                    modifier = modifier.imePadding(),
                    scrollTarget = initial.scrollTarget,
                    findOpen = editorFindOpen,
                    onFindOpenChange = { editorFindOpen = it },
                    onTableOverlayChange = { tableOverlay = it },
                )
            }
        } else if (usesReadOnlySourceView(editing = false, content = content, sourceModeByPath = sourceModeByPath)) {
            key(content.path, content.vaultPath) {
                val readOnlyInitial = remember(content.path, content.vaultPath, content.revision) {
                    val saved = viewModel.readOnlySourceAnchor(content.path)
                        ?: viewModel.restoreTarget(content)?.let { target ->
                            val offset = target.sourceAnchor
                                ?: content.items.getOrNull(target.itemIndex)?.sourceStart
                                ?: 0
                            offset to target.offsetPx
                        }
                    EditState(
                        active = false,
                        path = content.path,
                        sourceMode = true,
                        initialOffset = saved?.first ?: 0,
                        initialOffsetPx = saved?.second ?: 0,
                        sessionId = content.revision,
                        readOnlyReason = content.readOnlyReason,
                        fullTextLength = content.sourceText.length,
                    )
                }
                EditorPane(
                    viewModel = viewModel,
                    content = content,
                    edit = readOnlyInitial,
                    bodySize = bodySizePx,
                    palette = palette,
                    dark = dark,
                    tablet = tablet,
                    modifier = modifier,
                    scrollTarget = initial.scrollTarget.takeIf { focused },
                    readOnly = true,
                    focused = focused,
                )
            }
        } else {
            ReaderDetail(viewModel, initial, bodySizePx, callbacks, palette, dark, modifier, tablet, focused)
        }
    }
    Box(Modifier.fillMaxSize()) {
        when {
            searchState.open -> SearchOverlay(viewModel, searchState, palette)
            phoneAgent && !tablet -> AgentPanel(
                viewModel, state, Modifier.statusBarsPadding(),
                onBack = { phoneAgent = false },
            )
            tablet -> TabletWorkspace(
                viewModel, state, knowledge, editState, dark, toggleEdit, { chooseFolder = true }, { fileRequest = it }, detail,
            )
            else -> PhoneWorkspace(
                viewModel, state, knowledge, editState, dark, toggleEdit, { chooseFolder = true }, { fileRequest = it }, { phoneAgent = true },
                detail = { modifier -> detail(state, true, modifier) },
            )
        }
        SnackbarHost(snackbarHost, Modifier.align(Alignment.BottomCenter).navigationBarsPadding())
        tableOverlay?.invoke()
    }
    if (knowledge.open) KnowledgeSheet(viewModel, knowledge)
    if (newNoteState.open) NewNoteDialog(viewModel, state, newNoteState)
    if (chooseFolder) VaultPickerDialog(
        onDismiss = { chooseFolder = false },
        onPick = { chosen -> chooseFolder = false; viewModel.openVaultFromPicker(chosen) },
    )
    fileRequest?.let { request -> FileOperationDialog(viewModel, request) { fileRequest = null } }
    ConflictDialog(viewModel, editState)
}

@Composable
private fun PhoneWorkspace(
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    knowledge: KnowledgeState,
    edit: EditState,
    dark: Boolean,
    onToggleEdit: () -> Unit,
    onPickFolder: () -> Unit,
    onFileRequest: (FileRequest) -> Unit,
    onAgent: () -> Unit,
    detail: @Composable (Modifier) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val drawerState = rememberDrawerState(DrawerValue.Closed)
    val tools = remember { listOf(WorkspaceTool.FILES, WorkspaceTool.SEARCH, WorkspaceTool.TAGS) }
    var drawerTool by remember { mutableStateOf(WorkspaceTool.FILES) }
    val closeDrawer: () -> Unit = { scope.launch { drawerState.close() } }
    val scheme = MaterialTheme.colorScheme
    ModalNavigationDrawer(
        drawerState = drawerState,
        gesturesEnabled = drawerState.isOpen,
        drawerContent = {
            ModalDrawerSheet(
                Modifier.widthIn(max = 312.dp),
                drawerContainerColor = scheme.surfaceContainerLow,
            ) {
                TabRow(
                    selectedTabIndex = tools.indexOf(drawerTool),
                    containerColor = scheme.surfaceContainerLow,
                    divider = { HorizontalDivider(color = scheme.outlineVariant) },
                ) {
                    tools.forEach { tool ->
                        Tab(
                            selected = tool == drawerTool,
                            onClick = { drawerTool = tool },
                            text = { Text(stringResource(tool.label), maxLines = 1) },
                        )
                    }
                }
                WorkspacePanel(
                    drawerTool, viewModel, state, knowledge, dark, onFileRequest,
                    onOpen = { viewModel.openNote(it); closeDrawer() },
                    onSwitchFolder = { closeDrawer(); onPickFolder() },
                    showHeader = false,
                    closeDrawer = closeDrawer,
                )
            }
        },
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .background(scheme.surfaceContainerLowest)
                .statusBarsPadding()
                .navigationBarsPadding(),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .height(48.dp)
                    .background(scheme.surfaceContainerLowest)
                    .padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                WorkspaceButton(WorkspaceGlyph.MENU, R.string.reader_menu) { scope.launch { drawerState.open() } }
                Text(
                    state.content?.title ?: state.vaultPath?.substringAfterLast('/') ?: stringResource(R.string.app_name),
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    overflow = TextOverflow.Ellipsis,
                    maxLines = 1,
                    modifier = Modifier.weight(1f).padding(horizontal = 4.dp),
                )
                if (edit.active) {
                    WorkspaceButton(WorkspaceGlyph.OUTLINE, R.string.knowledge_outline) {
                        viewModel.openKnowledge(KnowledgeTab.OUTLINE)
                    }
                }
                WorkspaceEditorButton(viewModel, state, edit, onToggleEdit, sourceOnly = true)
                WorkspaceEditorButton(viewModel, state, edit, onToggleEdit, sourceOnly = false)
                WorkspaceMore(viewModel, state, onPickFolder, showResetWorkspace = false)
            }
            HorizontalDivider(color = scheme.outlineVariant)
            detail(Modifier.weight(1f).fillMaxWidth())
            if (!edit.active) {
                HorizontalDivider(color = scheme.outlineVariant)
                Row(
                    Modifier
                        .fillMaxWidth()
                        .height(46.dp)
                        .background(scheme.surfaceContainerLow)
                        .padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        PhoneBottomPill(WorkspaceGlyph.OUTLINE, R.string.knowledge_outline) {
                            viewModel.openKnowledge(KnowledgeTab.OUTLINE)
                        }
                        PhoneBottomPill(WorkspaceGlyph.LINKS, R.string.knowledge_backlinks) {
                            viewModel.openKnowledge(KnowledgeTab.BACKLINKS)
                        }
                        PhoneBottomPill(WorkspaceGlyph.CHANGES, R.string.workspace_changes) {
                            viewModel.openKnowledge(KnowledgeTab.CHANGES)
                        }
                    }
                    PhoneBottomPill(WorkspaceGlyph.AGENT, R.string.workspace_agent, raised = true, onClick = onAgent)
                }
            }
        }
    }
}

@Composable
private fun PhoneBottomPill(
    glyph: WorkspaceGlyph,
    labelRes: Int,
    raised: Boolean = false,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val shape = MaterialTheme.shapes.small
    val bg = if (raised) scheme.surfaceContainerLowest else Color.Transparent
    val borderMod = if (raised) Modifier.border(1.dp, scheme.outlineVariant, shape) else Modifier
    val tint = if (raised) scheme.primary else scheme.onSurfaceVariant
    Row(
        Modifier
            .height(32.dp)
            .clip(shape)
            .background(bg)
            .then(borderMod)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        WorkspaceIcon(glyph, Modifier.size(15.dp), tint)
        Text(
            stringResource(labelRes),
            style = MaterialTheme.typography.labelMedium,
            color = tint,
            maxLines = 1,
        )
    }
}

@Composable
internal fun WorkspaceMore(
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    onPickFolder: () -> Unit,
    showResetWorkspace: Boolean = true,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        WorkspaceButton(WorkspaceGlyph.MORE, R.string.reader_more) { menu = true }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            WorkspaceMenuItem(R.string.search_tab_quick) { menu = false; viewModel.openSearch() }
            WorkspaceMenuItem(R.string.reader_open_folder) { menu = false; onPickFolder() }
            if (viewModel.canGoBack()) {
                WorkspaceMenuItem(R.string.reader_back) { menu = false; viewModel.back() }
            }
            WorkspaceMenuItem(R.string.shortcut_pin, enabled = state.content?.externalPreview == false) {
                menu = false
                viewModel.pinCurrentNote()
            }
            if (showResetWorkspace) {
                WorkspaceMenuItem(R.string.workspace_reset) { menu = false; viewModel.resetWorkspace() }
            }
            WorkspaceMenuItem(R.string.settings_title) { menu = false; viewModel.openSettings() }
        }
    }
}

@Composable
internal fun WorkspaceEditorButton(
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    edit: EditState,
    onToggleEdit: () -> Unit,
    sourceOnly: Boolean,
) {
    val content = state.content
    val sourceModeByPath by viewModel.sourceModeByPath.collectAsStateWithLifecycle()
    if (sourceOnly) {
        val toggleable = isMarkdownSourceToggleable(content)
        val active = toggleable && sourceModeByPath[content?.path] == true
        WorkspaceButton(
            WorkspaceGlyph.CODE, R.string.workspace_source,
            enabled = toggleable && !state.loading,
            active = active,
            onClick = viewModel::toggleSourceMode,
        )
    } else {
        WorkspaceButton(
            WorkspaceGlyph.EDIT, if (edit.active) R.string.editor_done else R.string.reader_edit,
            enabled = viewModel.canEdit && !state.loading,
            active = edit.active,
            onClick = onToggleEdit,
        )
    }
}
