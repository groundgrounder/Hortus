// SPDX-License-Identifier: AGPL-3.0-only
@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.app.ReadableFile
import io.github.groundgrounder.hortus.core.TreeEntry
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens
import io.github.groundgrounder.hortus.ui.verticalScrollbar
import kotlinx.coroutines.launch

private data class TreeRow(val entry: TreeEntry, val depth: Int)
internal enum class FileAction { FOLDER, RENAME, DELETE }
internal data class FileRequest(val action: FileAction, val entry: TreeEntry? = null)

internal fun isConfigDataFile(name: String): Boolean {
    val ext = name.substringAfterLast('.', "").lowercase()
    return ext in setOf("yaml", "yml", "toml", "json", "jsonc")
}

@Composable
internal fun FileTreeList(
    entries: List<TreeEntry>,
    currentPath: String?,
    dark: Boolean,
    onOpen: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: ReaderViewModel,
    onFileRequest: (FileRequest) -> Unit,
    onOpenBeside: ((String) -> Unit)? = null,
    showHeader: Boolean = true,
    vaultName: String? = null,
    onSwitchFolder: (() -> Unit)? = null,
) {
    val children = remember(entries) {
        entries.filter { it.directory || ReadableFile.fromPath(it.name) != null }
            .groupBy { it.parent }
    }
    var expanded by remember { mutableStateOf(setOf<String>()) }
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    var locate by remember { mutableStateOf(false) }
    val rows = remember(children, expanded) {
        buildList {
            fun append(parent: String, depth: Int) {
                for (entry in children[parent].orEmpty()) {
                    add(TreeRow(entry, depth))
                    if (entry.directory && entry.path in expanded) append(entry.path, depth + 1)
                }
            }
            append("", 0)
        }
    }
    LaunchedEffect(currentPath) {
        currentPath?.let { path ->
            val parts = path.split('/')
            expanded += (1 until parts.size).map { parts.take(it).joinToString("/") }
        }
    }
    LaunchedEffect(locate, rows) {
        if (locate) {
            val index = rows.indexOfFirst { it.entry.path == currentPath }
            if (index >= 0) {
                list.scrollToItem(index)
                locate = false
            }
        }
    }
    Column(modifier.fillMaxSize()) {
        val headerTitle = if (showHeader || onSwitchFolder != null) {
            vaultName?.takeIf { it.isNotBlank() } ?: stringResource(R.string.side_files)
        } else null
        PanelHeader(
            labelText = headerTitle,
            onLabelClick = onSwitchFolder,
            labelContentDescription = if (onSwitchFolder != null) stringResource(R.string.reader_open_folder) else null,
            showDivider = false,
        ) {
            WorkspaceButton(WorkspaceGlyph.ADD_FILE, R.string.new_note, Modifier.size(28.dp)) { viewModel.openNewNoteDialog("") }
            WorkspaceButton(WorkspaceGlyph.ADD_FOLDER, R.string.file_new_folder, Modifier.size(28.dp)) {
                onFileRequest(FileRequest(FileAction.FOLDER))
            }
            WorkspaceButton(WorkspaceGlyph.COLLAPSE, if (expanded.isEmpty()) R.string.file_expand else R.string.file_collapse, Modifier.size(28.dp)) {
                expanded = if (expanded.isEmpty()) entries.filter { it.directory }.map { it.path }.toSet()
                else emptySet()
            }
            WorkspaceButton(WorkspaceGlyph.LOCATE, R.string.file_locate, Modifier.size(28.dp), enabled = currentPath != null) {
                val parts = currentPath.orEmpty().split('/')
                expanded += (1 until parts.size).map { parts.take(it).joinToString("/") }
                val index = rows.indexOfFirst { it.entry.path == currentPath }
                if (index >= 0) scope.launch { list.scrollToItem(index) }
                else locate = true
            }
        }
        LazyColumn(
            state = list,
            modifier = Modifier
                .fillMaxSize()
                .verticalScrollbar(list),
            contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 2.dp, bottom = 14.dp),
        ) {
            items(rows, key = { it.entry.path }) { row ->
                val entry = row.entry
                var menu by remember { mutableStateOf(false) }
                val kind = ReadableFile.fromPath(entry.name)
                val isSelected = entry.path == currentPath
                val onClick = {
                    if (entry.directory) {
                        expanded = if (entry.path in expanded) expanded - entry.path else expanded + entry.path
                    } else onOpen(entry.path)
                }
                Box {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(
                                if (isSelected) MaterialTheme.colorScheme.surfaceContainerHigh
                                else Color.Transparent,
                            )
                            .rightClick { menu = true }
                            .combinedClickable(onLongClick = { menu = true }, onClick = onClick)
                            .heightIn(min = 32.dp)
                            .padding(horizontal = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val guide = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.08f)
                        Canvas(Modifier.width((row.depth * 14).dp).height(32.dp)) {
                            for (depth in 0 until row.depth) {
                                val x = (depth * 14 + 6).dp.toPx()
                                drawLine(guide, Offset(x, 0f), Offset(x, size.height), 1.dp.toPx())
                            }
                        }
                        Box(Modifier.size(14.dp), contentAlignment = Alignment.Center) {
                            if (entry.directory) WorkspaceIcon(
                                if (entry.path in expanded) WorkspaceGlyph.CHEVRON_DOWN else WorkspaceGlyph.CHEVRON_RIGHT,
                                Modifier.size(12.dp),
                                MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        val isConfig = !entry.directory && isConfigDataFile(entry.name)
                        val glyph = when {
                            entry.directory -> WorkspaceGlyph.FOLDER
                            kind == ReadableFile.MERMAID -> WorkspaceGlyph.DIAGRAM
                            isConfig -> WorkspaceGlyph.CONFIG
                            kind == ReadableFile.PLAIN_TEXT -> WorkspaceGlyph.TEXT
                            else -> WorkspaceGlyph.FILE
                        }
                        val tint = when (glyph) {
                            WorkspaceGlyph.FOLDER -> if (dark) HortusPaletteTokens.darkTreeFolder else HortusPaletteTokens.lightTreeFolder
                            WorkspaceGlyph.DIAGRAM -> if (dark) HortusPaletteTokens.darkTreeMmd else HortusPaletteTokens.lightTreeMmd
                            WorkspaceGlyph.CONFIG -> if (dark) HortusPaletteTokens.darkTreeConfig else HortusPaletteTokens.lightTreeConfig
                            else -> if (dark) HortusPaletteTokens.darkTreeMd else HortusPaletteTokens.lightTreeMd
                        }
                        Spacer(Modifier.width(4.dp))
                        WorkspaceIcon(glyph, Modifier.size(15.dp), tint)
                        Text(
                            entry.name,
                            Modifier.padding(start = 7.dp),
                            style = MaterialTheme.typography.bodySmall.copy(
                                fontWeight = if (isSelected) FontWeight.Medium else FontWeight.Normal,
                            ),
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        if (!entry.directory && onOpenBeside != null) {
                            WorkspaceMenuItem(R.string.file_open_pane) { menu = false; onOpenBeside(entry.path) }
                        }
                        val parent = if (entry.directory) entry.path else entry.parent
                        WorkspaceMenuItem(R.string.new_note) { menu = false; viewModel.openNewNoteDialog(parent) }
                        WorkspaceMenuItem(R.string.file_new_folder) {
                            menu = false
                            onFileRequest(FileRequest(FileAction.FOLDER, entry))
                        }
                        WorkspaceMenuItem(R.string.file_rename) {
                            menu = false
                            onFileRequest(FileRequest(FileAction.RENAME, entry))
                        }
                        WorkspaceMenuItem(R.string.file_delete) {
                            menu = false
                            onFileRequest(FileRequest(FileAction.DELETE, entry))
                        }
                    }
                }
            }
        }
    }
}

internal fun Modifier.rightClick(onClick: () -> Unit): Modifier = pointerInput(onClick) {
    awaitPointerEventScope {
        while (true) {
            val event = awaitPointerEvent()
            if (event.type == PointerEventType.Press && event.buttons.isSecondaryPressed) {
                event.changes.forEach { it.consume() }
                onClick()
            }
        }
    }
}

@Composable
internal fun FileOperationDialog(viewModel: ReaderViewModel, request: FileRequest, dismiss: () -> Unit) {
    val entry = request.entry
    var name by remember(request) { mutableStateOf(if (request.action == FileAction.RENAME) entry?.name.orEmpty() else "") }
    var verified by remember(request) { mutableStateOf<String?>(null) }
    var ready by remember(request) { mutableStateOf(false) }
    LaunchedEffect(request) {
        if (request.action == FileAction.DELETE && entry != null) {
            verified = viewModel.resolveDeleteTarget(entry)
            ready = true
        }
    }
    val label = when (request.action) {
        FileAction.FOLDER -> R.string.file_new_folder
        FileAction.RENAME -> R.string.file_rename
        FileAction.DELETE -> R.string.file_delete
    }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(stringResource(label)) },
        text = {
            if (request.action == FileAction.DELETE) {
                Text(
                    if (ready && verified == null) stringResource(R.string.file_operation_failed)
                    else stringResource(R.string.file_delete_confirm, entry?.name.orEmpty()),
                )
            } else {
                OutlinedTextField(
                    name, { name = it }, singleLine = true, label = { Text(stringResource(R.string.file_name)) },
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = if (request.action == FileAction.DELETE) verified != null else name.isNotBlank(),
                onClick = {
                    when (request.action) {
                        FileAction.FOLDER -> viewModel.createFolder(
                            if (entry?.directory == true) entry.path else entry?.parent.orEmpty(), name,
                        )
                        FileAction.RENAME -> if (entry != null) viewModel.renameEntry(entry, name)
                        FileAction.DELETE -> if (entry != null) verified?.let { viewModel.deleteEntry(entry, it) }
                    }
                    dismiss()
                },
            ) { Text(stringResource(if (request.action == FileAction.DELETE) label else R.string.editor_save)) }
        },
        dismissButton = { TextButton(onClick = dismiss) { Text(stringResource(R.string.reader_cancel)) } },
    )
}
