// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.agent.AgentPanel
import io.github.groundgrounder.hortus.reader.model.KnowledgeState
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.model.readerPalette
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool

internal val WorkspaceTool.label: Int
    get() = when (this) {
        WorkspaceTool.FILES -> R.string.side_files
        WorkspaceTool.SEARCH -> R.string.workspace_search
        WorkspaceTool.TAGS -> R.string.knowledge_tags
        WorkspaceTool.OUTLINE -> R.string.knowledge_outline
        WorkspaceTool.BACKLINKS -> R.string.knowledge_backlinks
        WorkspaceTool.CHANGES -> R.string.workspace_changes
        WorkspaceTool.AGENT -> R.string.workspace_agent
    }

internal val WorkspaceTool.glyph: WorkspaceGlyph
    get() = when (this) {
        WorkspaceTool.FILES -> WorkspaceGlyph.FOLDER
        WorkspaceTool.SEARCH -> WorkspaceGlyph.SEARCH
        WorkspaceTool.TAGS -> WorkspaceGlyph.TAG
        WorkspaceTool.OUTLINE -> WorkspaceGlyph.OUTLINE
        WorkspaceTool.BACKLINKS -> WorkspaceGlyph.LINKS
        WorkspaceTool.CHANGES -> WorkspaceGlyph.CHANGES
        WorkspaceTool.AGENT -> WorkspaceGlyph.AGENT
    }

@Composable
internal fun WorkspaceMenuItem(label: Int, enabled: Boolean = true, onClick: () -> Unit) {
    DropdownMenuItem(text = { Text(stringResource(label)) }, onClick = onClick, enabled = enabled)
}

@Composable
internal fun PanelHeader(label: Int?, actions: @Composable RowScope.() -> Unit = {}) {
    Row(
        Modifier.fillMaxWidth().height(34.dp).padding(horizontal = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (label != null) {
            Text(
                stringResource(label),
                modifier = Modifier.weight(1f).padding(start = 3.dp),
                style = MaterialTheme.typography.labelLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        } else Spacer(Modifier.weight(1f))
        actions()
    }
    HorizontalDivider()
}

@Composable
internal fun WorkspacePanel(
    tool: WorkspaceTool,
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    knowledge: KnowledgeState,
    dark: Boolean,
    onFileRequest: (FileRequest) -> Unit,
    onOpen: (String) -> Unit,
    onOpenBeside: ((String) -> Unit)? = null,
    showHeader: Boolean = true,
    closeDrawer: (() -> Unit)? = null,
) {
    Column(Modifier.fillMaxSize()) {
        if (tool != WorkspaceTool.FILES && tool != WorkspaceTool.AGENT && showHeader) PanelHeader(tool.label)
        when (tool) {
            WorkspaceTool.FILES -> FileTreeList(
                entries = state.tree,
                dark = dark,
                currentPath = state.content?.path,
                onOpen = onOpen,
                viewModel = viewModel,
                onFileRequest = onFileRequest,
                onOpenBeside = onOpenBeside,
                showHeader = showHeader,
            )
            WorkspaceTool.SEARCH -> SidebarSearch(viewModel, closeDrawer)
            WorkspaceTool.AGENT -> AgentPanel(viewModel, state)
            WorkspaceTool.CHANGES -> ChangesPanel(viewModel, state)
            else -> {
                val tab = when (tool) {
                    WorkspaceTool.OUTLINE -> KnowledgeTab.OUTLINE
                    WorkspaceTool.BACKLINKS -> KnowledgeTab.BACKLINKS
                    else -> KnowledgeTab.TAGS
                }
                KnowledgeTabContent(
                    viewModel,
                    knowledge.copy(tab = tab),
                    scope = "side",
                    modifier = Modifier.fillMaxSize(),
                    onOpenTagNote = { note -> viewModel.openTagNote(note); closeDrawer?.invoke() },
                    keepTagList = tool == WorkspaceTool.TAGS,
                )
            }
        }
    }
}

@Composable
internal fun WorkspaceEmpty(label: Int) {
    Box(Modifier.fillMaxSize().padding(12.dp), contentAlignment = Alignment.TopStart) {
        Text(
            stringResource(label),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun SidebarSearch(viewModel: ReaderViewModel, closeDrawer: (() -> Unit)?) {
    val search by viewModel.searchState.collectAsStateWithLifecycle()
    val palette = readerPalette()
    LaunchedEffect(viewModel) { viewModel.showSidebarSearch() }
    Column(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime)),
    ) {
        OutlinedTextField(
            value = search.query,
            onValueChange = viewModel::setSearchQuery,
            placeholder = { Text(stringResource(R.string.search_hint), maxLines = 1) },
            leadingIcon = {
                WorkspaceIcon(WorkspaceGlyph.SEARCH, Modifier.size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant)
            },
            singleLine = true,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
        )
        if (search.running) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        if (search.query.isNotBlank()) {
            FullResults(search.full, palette) { row, snippet ->
                viewModel.openNoteAt(row.path, snippet.start)
                closeDrawer?.invoke()
            }
        }
    }
}
