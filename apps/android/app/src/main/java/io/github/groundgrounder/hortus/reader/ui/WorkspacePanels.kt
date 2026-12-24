// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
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
internal fun PanelHeader(
    label: Int? = null,
    labelText: String? = null,
    onLabelClick: (() -> Unit)? = null,
    labelContentDescription: String? = null,
    showDivider: Boolean = false,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val text = labelText ?: label?.let { stringResource(it) }
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().height(38.dp).padding(start = 10.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (text != null) {
            Row(
                Modifier
                    .weight(1f, fill = true)
                    .then(
                        if (onLabelClick != null) {
                            Modifier
                                .clip(RoundedCornerShape(6.dp))
                                .clickable(role = Role.Button, onClick = onLabelClick)
                                .semantics {
                                    if (labelContentDescription != null) contentDescription = labelContentDescription
                                }
                                .padding(horizontal = 4.dp, vertical = 4.dp)
                        } else {
                            Modifier.padding(start = 4.dp)
                        },
                    ),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    text,
                    modifier = Modifier.weight(1f, fill = false),
                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                    color = scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (onLabelClick != null) {
                    WorkspaceIcon(
                        WorkspaceGlyph.CHEVRON_DOWN,
                        Modifier.size(12.dp),
                        scheme.onSurfaceVariant,
                    )
                }
            }
        } else Spacer(Modifier.weight(1f))
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
            content = actions,
        )
    }
    if (showDivider) HorizontalDivider(color = scheme.outlineVariant)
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
    onSwitchFolder: (() -> Unit)? = null,
    showHeader: Boolean = true,
    closeDrawer: (() -> Unit)? = null,
) {
    Column(Modifier.fillMaxSize()) {
        if (tool != WorkspaceTool.FILES && tool != WorkspaceTool.AGENT && showHeader) {
            PanelHeader(label = tool.label, showDivider = false)
        }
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
                vaultName = state.vaultPath?.trimEnd('/')?.substringAfterLast('/'),
                onSwitchFolder = onSwitchFolder,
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
    Box(Modifier.fillMaxSize().padding(14.dp), contentAlignment = Alignment.TopStart) {
        Text(
            stringResource(label),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun SidebarSearch(viewModel: ReaderViewModel, closeDrawer: (() -> Unit)?) {
    val search by viewModel.sidebarSearchState.collectAsStateWithLifecycle()
    val palette = readerPalette()
    val scheme = MaterialTheme.colorScheme
    val hint = stringResource(R.string.search_hint)
    LaunchedEffect(viewModel) { viewModel.showSidebarSearch() }
    Column(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime)),
    ) {
        val shape = RoundedCornerShape(9.dp)
        Row(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = 6.dp)
                .height(34.dp)
                .background(scheme.surfaceContainerLowest, shape)
                .border(1.dp, scheme.outlineVariant, shape)
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(7.dp),
        ) {
            WorkspaceIcon(WorkspaceGlyph.SEARCH, Modifier.size(15.dp), scheme.onSurfaceVariant)
            BasicTextField(
                value = search.query,
                onValueChange = viewModel::setSidebarSearchQuery,
                singleLine = true,
                modifier = Modifier.weight(1f).semantics { contentDescription = hint },
                textStyle = MaterialTheme.typography.bodySmall.copy(color = scheme.onSurface),
                cursorBrush = SolidColor(scheme.primary),
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (search.query.isEmpty()) {
                            Text(hint, style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1)
                        }
                        inner()
                    }
                },
            )
            if (search.query.isNotEmpty()) {
                WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.search_clear, Modifier.size(22.dp)) {
                    viewModel.setSidebarSearchQuery("")
                }
            }
        }
        if (search.running) {
            LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp))
        }
        if (search.query.isNotBlank()) {
            FullResults(search.full, palette) { row, snippet ->
                viewModel.openNoteAt(row.path, snippet.start)
                closeDrawer?.invoke()
            }
        }
    }
}
