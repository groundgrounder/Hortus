// SPDX-License-Identifier: AGPL-3.0-only
@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CornerSize
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Tab
import androidx.compose.material3.TabRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.DebugProbes.debugPanel
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.model.TagNoteRow
import io.github.groundgrounder.hortus.reader.model.KnowledgeState
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.runtime.getValue
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.HortusEmptyState
import io.github.groundgrounder.hortus.ui.verticalScrollbar

@Composable
internal fun KnowledgeSheet(
    viewModel: ReaderViewModel,
    knowledge: KnowledgeState,
) {
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = viewModel::closeKnowledge,
        sheetState = sheetState,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.extraLarge.copy(
            bottomStart = CornerSize(0.dp),
            bottomEnd = CornerSize(0.dp),
        ),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 380.dp, max = 640.dp)
                .padding(bottom = 12.dp),
        ) {
            val tabs = if (knowledge.tab == KnowledgeTab.TAGS) {
                listOf(KnowledgeTab.OUTLINE, KnowledgeTab.BACKLINKS, KnowledgeTab.TAGS)
            } else listOf(KnowledgeTab.OUTLINE, KnowledgeTab.BACKLINKS, KnowledgeTab.CHANGES)
            TabRow(
                selectedTabIndex = tabs.indexOf(knowledge.tab),
                containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            ) {
                for (tab in tabs) {
                    Tab(
                        selected = knowledge.tab == tab,
                        onClick = { viewModel.selectKnowledgeTab(tab) },
                        text = { Text(stringResource(tab.label()), maxLines = 1) },
                    )
                }
            }
            KnowledgeTabContent(
                viewModel = viewModel,
                knowledge = knowledge,
                scope = "sheet",
                modifier = Modifier.fillMaxWidth().weight(1f),
            )
        }
    }
}

@Composable
internal fun KnowledgeTabContent(
    viewModel: ReaderViewModel,
    knowledge: KnowledgeState,
    scope: String,
    modifier: Modifier = Modifier,
    onOpenTagNote: (TagNoteRow) -> Unit = viewModel::openTagNote,
    keepTagList: Boolean = false,
) {
    Box(modifier) {
        if (knowledge.loading && knowledge.tab == KnowledgeTab.OUTLINE &&
            knowledge.outline.isEmpty()
        ) {
            Row(Modifier.padding(20.dp), verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                Text(
                    stringResource(R.string.knowledge_loading),
                    modifier = Modifier.padding(start = 10.dp),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
        when (knowledge.tab) {
            KnowledgeTab.OUTLINE -> OutlineList(viewModel, knowledge, scope)
            KnowledgeTab.BACKLINKS -> BacklinkList(viewModel, knowledge, scope)
            KnowledgeTab.TAGS -> TagList(viewModel, knowledge, scope, onOpenTagNote, keepTagList)
            KnowledgeTab.CHANGES -> {
                val reader: ReaderUiState by viewModel.readerState.collectAsStateWithLifecycle()
                ChangesPanel(
                    viewModel = viewModel,
                    reader = reader,
                    onOpenedFile = viewModel::closeKnowledge,
                )
            }
        }
    }
}

@Composable
private fun OutlineList(viewModel: ReaderViewModel, knowledge: KnowledgeState, scope: String) {
    val rows = knowledge.outline
    if (DebugProbes.enabled) {
        LaunchedEffect(rows) { DebugProbes.retainPanels(scope, rows.map { "outline:${it.start}" }) }
        DisposableEffect(scope) { onDispose { DebugProbes.clearPanels(scope) } }
    }
    if (rows.isEmpty()) {
        EmptyRow(stringResource(R.string.knowledge_empty_outline))
        return
    }
    val listState = rememberLazyListState()
    LazyColumn(Modifier.fillMaxSize().verticalScrollbar(listState), state = listState) {
        items(rows, key = { it.start }) { row ->
            Text(
                row.title,
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { viewModel.openOutline(row.start) }
                    .padding(
                        start = (16 + (row.level - 1).coerceAtLeast(0) * 16).dp,
                        end = 16.dp,
                        top = 9.dp,
                        bottom = 9.dp,
                    )
                    .debugPanel(
                        scope = scope,
                        key = "outline:${row.start}",
                        kind = "outline",
                        label = row.title,
                        target = row.start.toString(),
                        tab = "outline",
                    ),
            )
        }
    }
}

@Composable
private fun BacklinkList(viewModel: ReaderViewModel, knowledge: KnowledgeState, scope: String) {
    val rows = knowledge.backlinks
    if (DebugProbes.enabled) {
        LaunchedEffect(rows) { DebugProbes.retainPanels(scope, rows.map { "backlink:${it.source}:${it.startUtf16}" }) }
        DisposableEffect(scope) { onDispose { DebugProbes.clearPanels(scope) } }
    }
    if (rows.isEmpty()) {
        EmptyRow(stringResource(R.string.knowledge_empty_backlinks))
        return
    }
    val listState = rememberLazyListState()
    LazyColumn(Modifier.fillMaxSize().verticalScrollbar(listState), state = listState) {
        items(rows, key = { "${it.source}:${it.startUtf16}" }) { row ->
            Column(
                Modifier
                    .fillMaxWidth()
                    .clickable { viewModel.openBacklink(row) }
                    .padding(horizontal = 16.dp, vertical = 9.dp)
                    .debugPanel(
                        scope = scope,
                        key = "backlink:${row.source}:${row.startUtf16}",
                        kind = "backlink",
                        label = row.title,
                        target = row.source,
                        tab = "backlinks",
                    ),
            ) {
                Text(
                    row.title,
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    "${row.source} · ${stringResource(R.string.knowledge_line, row.line)}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (row.context.isNotBlank()) {
                    Text(
                        row.context,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(top = 2.dp),
                    )
                }
                val badges = ArrayList<String>(2)
                if (row.inDiagram) badges.add(stringResource(R.string.knowledge_in_diagram))
                if (row.embed) badges.add(stringResource(R.string.knowledge_embed))
                if (badges.isNotEmpty()) {
                    Text(
                        badges.joinToString(" · "),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(top = 2.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun TagList(
    viewModel: ReaderViewModel,
    knowledge: KnowledgeState,
    scope: String,
    onOpen: (TagNoteRow) -> Unit,
    keepTagList: Boolean,
) {
    val selected = knowledge.selectedTag
    if (DebugProbes.enabled) {
        DisposableEffect(scope) { onDispose { DebugProbes.clearPanels(scope) } }
    }
    val listState = rememberLazyListState()
    LazyColumn(Modifier.fillMaxSize().verticalScrollbar(listState), state = listState) {
        if (keepTagList || selected == null) {
            if (knowledge.tags.isEmpty()) item { EmptyRow(stringResource(R.string.knowledge_empty_tags)) }
            items(knowledge.tags, key = { "tag:${it.tag}" }) { row ->
                val active = selected == row.tag
                Row(
                    Modifier.fillMaxWidth()
                        .background(if (active) MaterialTheme.colorScheme.primaryContainer else Color.Transparent)
                        .clickable { viewModel.selectTag(row.tag) }
                        .padding(start = (12 + row.tag.count { it == '/' } * 12).dp, end = 12.dp, top = 8.dp, bottom = 8.dp)
                        .debugPanel(
                            scope = scope, key = "tag:${row.tag}", kind = "tag",
                            label = row.tag, target = row.tag, tab = "tags",
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "#${row.tag}", style = MaterialTheme.typography.bodySmall,
                        maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
                    )
                    Text(
                        stringResource(R.string.knowledge_tag_count, row.count),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
        if (selected != null) {
            item {
                HorizontalDivider()
                if (!keepTagList) {
                    TextButton(onClick = { viewModel.selectTag("") }) {
                        Text(stringResource(R.string.knowledge_back_to_tags))
                    }
                }
            }
            items(knowledge.tagNotes, key = { "tag-note:${it.path}" }) { note ->
                Column(
                    Modifier.fillMaxWidth().clickable { onOpen(note) }
                        .padding(horizontal = 12.dp, vertical = 8.dp)
                        .debugPanel(
                            scope = scope, key = "tag-note:${note.path}", kind = "tag-note",
                            label = note.title, target = note.path, tab = "tags",
                        ),
                ) {
                    Text(note.title, style = MaterialTheme.typography.bodySmall)
                    Text(
                        note.path, style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
private fun EmptyRow(text: String) {
    HortusEmptyState(message = text)
}

private fun KnowledgeTab.label(): Int = when (this) {
    KnowledgeTab.OUTLINE -> R.string.knowledge_outline
    KnowledgeTab.BACKLINKS -> R.string.knowledge_backlinks
    KnowledgeTab.TAGS -> R.string.knowledge_tags
    KnowledgeTab.CHANGES -> R.string.workspace_changes
}
