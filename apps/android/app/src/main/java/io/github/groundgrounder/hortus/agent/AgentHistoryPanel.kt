// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.AgentHistoryItemInfo
import io.github.groundgrounder.hortus.reader.ui.WorkspaceButton
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon
import io.github.groundgrounder.hortus.ui.verticalScrollbar

@Composable
internal fun AgentHistoryPanel(
    controller: AgentSessionController,
    activeSessionId: String?,
    onBack: () -> Unit,
    onResumed: () -> Unit,
    modifier: Modifier = Modifier,
    onComposingChange: (Boolean) -> Unit = {},
) {
    val historyController = controller.history
    val state by historyController.state.collectAsStateWithLifecycle()
    val untitled = stringResource(R.string.agent_history_untitled)
    var expandedId by remember { mutableStateOf<String?>(null) }
    val rootFocus = remember { FocusRequester() }

    LaunchedEffect(historyController) {
        historyController.refreshNow()
        rootFocus.requestFocus()
    }

    Column(
        modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.surfaceContainerLow)
            .focusRequester(rootFocus)
            .focusable(),
    ) {
        Row(
            Modifier.height(44.dp).fillMaxWidth().padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WorkspaceButton(WorkspaceGlyph.BACK, R.string.reader_back, onClick = onBack)
            Text(
                stringResource(R.string.agent_history_title),
                Modifier.weight(1f).padding(horizontal = 6.dp),
                style = MaterialTheme.typography.titleSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            TextButton(
                onClick = { historyController.requestCleanupPreview() },
                enabled = !state.busy,
                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
            ) {
                Text(
                    stringResource(R.string.agent_history_cleanup),
                    style = MaterialTheme.typography.labelMedium,
                    maxLines = 1,
                )
            }
        }
        HorizontalDivider()

        Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp)) {
            HistorySearchBox(
                query = state.query,
                onQueryChange = historyController::setQuery,
                onClear = { historyController.setQuery("") },
                onComposingChange = onComposingChange,
            )
            Spacer(Modifier.height(6.dp))
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                QuietMenu(
                    title = stringResource(state.stateFilter.labelRes),
                    label = stringResource(R.string.agent_history_filter_status),
                ) { close ->
                    for (option in AgentHistoryStateFilter.entries) {
                        DropdownMenuItem(
                            text = { Text(stringResource(option.labelRes)) },
                            onClick = {
                                historyController.setStateFilter(option)
                                close()
                            },
                        )
                    }
                }
                QuietMenu(
                    title = stringResource(state.protocolFilter.labelRes),
                    label = stringResource(R.string.agent_history_filter_protocol),
                ) { close ->
                    for (option in AgentHistoryProtocolFilter.entries) {
                        DropdownMenuItem(
                            text = { Text(stringResource(option.labelRes)) },
                            onClick = {
                                historyController.setProtocolFilter(option)
                                close()
                            },
                        )
                    }
                }
                Spacer(Modifier.weight(1f))
                Text(
                    stringResource(R.string.agent_history_count, state.items.size),
                    style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                )
            }
        }

        if (state.loading || state.busy) {
            LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp))
        }

        state.errorCode?.let { code ->
            HistoryFeedbackStrip(
                text = stringResource(historyErrorLabel(code)),
                isError = true,
                onDismiss = historyController::clearFeedback,
            )
        } ?: state.feedback?.let { feedback ->
            val args = feedback.args.toTypedArray()
            val message = if (args.isEmpty()) stringResource(feedback.messageRes)
            else stringResource(feedback.messageRes, *args)
            HistoryFeedbackStrip(
                text = message,
                isError = feedback.kind == AgentHistoryFeedbackKind.ERROR,
                onDismiss = historyController::clearFeedback,
            )
        }

        HorizontalDivider()

        if (state.items.isEmpty() && !state.loading) {
            Column(
                Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 20.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    stringResource(
                        if (state.hasActiveFilters) R.string.agent_history_empty_filtered
                        else R.string.agent_history_empty,
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (state.hasActiveFilters) {
                    TextButton(
                        onClick = historyController::resetFilters,
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                    ) {
                        Text(stringResource(R.string.agent_history_clear_filters))
                    }
                }
            }
        } else {
            val listState = rememberLazyListState()
            LazyColumn(
                Modifier.weight(1f).fillMaxWidth().verticalScrollbar(listState),
                state = listState,
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(state.items, key = { it.detail.base.id }) { item ->
                    val id = item.detail.base.id
                    val isCurrent = activeSessionId == id
                    val resumable = canResumeHistoryItem(item.hasUsableSnapshot, item.detail.adapter)
                    val deletable = canDeleteHistoryItem(item.detail.base.state, id, activeSessionId)
                    HistorySessionRow(
                        item = item,
                        title = item.detail.title?.takeIf { it.isNotBlank() } ?: untitled,
                        isCurrent = isCurrent,
                        resumable = resumable,
                        deletable = deletable,
                        busy = state.busy,
                        expanded = expandedId == id,
                        onPrimaryClick = {
                            if (resumable) {
                                controller.resumeSession(item, onResumed = onResumed)
                            } else {
                                expandedId = if (expandedId == id) null else id
                            }
                        },
                        onRename = { historyController.openRename(item) },
                        onDelete = { historyController.requestDelete(item) },
                    )
                }
            }
        }
    }

    state.renameTarget?.let { target ->
        RenameSessionDialog(
            initialTitle = target.detail.title.orEmpty(),
            busy = state.busy,
            onDismiss = historyController::dismissRename,
            onConfirm = { newTitle -> historyController.confirmRename(target.detail.base.id, newTitle) },
        )
    }

    state.deleteTarget?.let { target ->
        val displayTitle = target.detail.title?.takeIf { it.isNotBlank() } ?: untitled
        val snapshotSize = formatDecimalBytes(target.snapshotBytes)
        val totalSize = formatDecimalBytes(target.diskBytes)
        val message = if (target.hasUsableSnapshot) {
            stringResource(R.string.agent_history_delete_confirm_snapshot, displayTitle, snapshotSize, totalSize)
        } else {
            stringResource(R.string.agent_history_delete_confirm_plain, displayTitle)
        }
        AlertDialog(
            onDismissRequest = historyController::dismissDelete,
            title = { Text(stringResource(R.string.agent_history_delete_title)) },
            text = { Text(message, style = MaterialTheme.typography.bodyMedium) },
            confirmButton = {
                TextButton(
                    enabled = !state.busy,
                    onClick = { historyController.confirmDelete(target) },
                ) {
                    Text(
                        stringResource(R.string.agent_history_delete),
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            },
            dismissButton = {
                TextButton(onClick = historyController::dismissDelete) {
                    Text(stringResource(R.string.agent_cancel))
                }
            },
        )
    }

    state.cleanupDialog?.let { dialog ->
        val preview = dialog.preview
        val sizeText = formatDecimalBytes(preview.estimatedReclaimBytes)
        val message = if (preview.snapshotSessionCount > 0uL) {
            stringResource(
                R.string.agent_history_cleanup_confirm_snapshot,
                preview.sessionCount.toInt(),
                sizeText,
                preview.snapshotSessionCount.toInt(),
                preview.skippedActiveCount.toInt(),
            )
        } else {
            stringResource(
                R.string.agent_history_cleanup_confirm_plain,
                preview.sessionCount.toInt(),
                sizeText,
                preview.skippedActiveCount.toInt(),
            )
        }
        AlertDialog(
            onDismissRequest = historyController::dismissCleanup,
            title = { Text(stringResource(R.string.agent_history_cleanup_title)) },
            text = { Text(message, style = MaterialTheme.typography.bodyMedium) },
            confirmButton = {
                TextButton(
                    enabled = !state.busy,
                    onClick = { historyController.confirmCleanup(dialog) },
                ) {
                    Text(
                        stringResource(R.string.agent_history_cleanup_action),
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            },
            dismissButton = {
                TextButton(onClick = historyController::dismissCleanup) {
                    Text(stringResource(R.string.agent_cancel))
                }
            },
        )
    }
}

@Composable
private fun HistorySearchBox(
    query: String,
    onQueryChange: (String) -> Unit,
    onClear: () -> Unit,
    onComposingChange: (Boolean) -> Unit,
) {
    val label = stringResource(R.string.agent_history_search)
    val shape = RoundedCornerShape(8.dp)
    var fieldValue by remember { mutableStateOf(TextFieldValue(query, TextRange(query.length))) }
    LaunchedEffect(query) {
        if (fieldValue.text != query) {
            fieldValue = TextFieldValue(query, TextRange(query.length))
        }
    }
    LaunchedEffect(fieldValue.composition) {
        onComposingChange(fieldValue.composition != null)
    }
    androidx.compose.runtime.DisposableEffect(Unit) {
        onDispose { onComposingChange(false) }
    }
    Row(
        Modifier
            .fillMaxWidth()
            .height(34.dp)
            .background(MaterialTheme.colorScheme.surfaceContainerLowest, shape)
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, shape)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        WorkspaceIcon(
            WorkspaceGlyph.SEARCH,
            Modifier.size(15.dp),
            MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.width(6.dp))
        BasicTextField(
            value = fieldValue,
            onValueChange = { next ->
                fieldValue = next
                if (next.text != query) onQueryChange(next.text)
            },
            singleLine = true,
            modifier = Modifier.weight(1f).semantics { contentDescription = label },
            textStyle = MaterialTheme.typography.bodySmall.copy(color = MaterialTheme.colorScheme.onSurface),
            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
            decorationBox = { inner ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (fieldValue.text.isEmpty()) {
                        Text(
                            label,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    inner()
                }
            },
        )
        if (fieldValue.text.isNotEmpty()) {
            WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.search_clear, Modifier.size(24.dp), onClick = onClear)
        }
    }
}

@Composable
private fun HistoryFeedbackStrip(
    text: String,
    isError: Boolean,
    onDismiss: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .background(if (isError) scheme.error.copy(alpha = 0.08f) else scheme.surfaceContainerLow)
            .padding(start = 10.dp, end = 4.dp, top = 5.dp, bottom = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text,
            Modifier.weight(1f),
            style = MaterialTheme.typography.bodySmall,
            color = if (isError) scheme.error else scheme.onSurfaceVariant,
        )
        WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.agent_history_dismiss, Modifier.size(26.dp), onClick = onDismiss)
    }
}

@Composable
private fun HistorySessionRow(
    item: AgentHistoryItemInfo,
    title: String,
    isCurrent: Boolean,
    resumable: Boolean,
    deletable: Boolean,
    busy: Boolean,
    expanded: Boolean,
    onPrimaryClick: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surface.luminance() < 0.5f
    val state = item.detail.base.state
    val dotColor = when (state) {
        "running", "ready" -> if (dark) Color(0xFF7BD0A5) else Color(0xFF1F6A44)
        "preparing", "interrupted" -> if (dark) Color(0xFFE2B46A) else Color(0xFF8A5600)
        "failed", "cancelled" -> scheme.error
        else -> scheme.onSurfaceVariant.copy(alpha = 0.55f)
    }
    val timestampMs = item.detail.updatedAtMs ?: item.detail.base.createdAtMs
    val relative = remember(timestampMs) {
        computeRelativeTime(timestampMs, System.currentTimeMillis())
    }
    val relativeText = when (relative.kind) {
        RelativeTimeKind.JUST_NOW -> stringResource(R.string.agent_history_just_now)
        RelativeTimeKind.MINUTES -> stringResource(R.string.agent_history_minutes_ago, relative.value.toInt())
        RelativeTimeKind.HOURS -> stringResource(R.string.agent_history_hours_ago, relative.value.toInt())
        RelativeTimeKind.DAYS -> stringResource(R.string.agent_history_days_ago, relative.value.toInt())
    }
    val protocol = adapterDisplayName(item.detail.adapter)
    val stateText = stringResource(historyStateLabel(state))
    val metaParts = buildList {
        add(relativeText)
        if (protocol.isNotEmpty()) add(protocol)
        add(stateText)
        if (isCurrent) add(stringResource(R.string.agent_history_active_tag))
        if (item.hasUsableSnapshot) add(stringResource(R.string.agent_history_snapshot_available))
    }

    val cardShape = RoundedCornerShape(11.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(cardShape)
            .background(scheme.surfaceContainerLowest, cardShape)
            .border(1.dp, if (isCurrent) scheme.primary.copy(alpha = 0.45f) else scheme.outlineVariant, cardShape)
            .clickable(enabled = !busy, onClick = onPrimaryClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(Modifier.size(7.dp).clip(CircleShape).background(dotColor))
            Text(
                title,
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontWeight = if (isCurrent) FontWeight.SemiBold else FontWeight.Medium,
                ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                formatDecimalBytes(item.diskBytes),
                style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                color = scheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        Text(
            metaParts.joinToString(" · "),
            Modifier.padding(start = 13.dp),
            style = MaterialTheme.typography.labelSmall,
            color = if (state == "failed" || state == "cancelled") scheme.error else scheme.onSurfaceVariant,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        val snippet = item.matchedSnippet?.takeIf { it.isNotBlank() }
        if (snippet != null) {
            Row(
                Modifier.padding(start = 13.dp, top = 2.dp),
                verticalAlignment = Alignment.Top,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    Modifier
                        .width(2.dp)
                        .height(26.dp)
                        .background(scheme.primary.copy(alpha = 0.45f)),
                )
                Text(
                    snippet,
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (expanded && !resumable) {
            Text(
                stringResource(R.string.agent_history_cannot_resume),
                Modifier.padding(start = 13.dp, top = 2.dp),
                style = MaterialTheme.typography.labelSmall,
                color = scheme.onSurfaceVariant,
            )
        }
        Row(
            Modifier.fillMaxWidth().padding(start = 13.dp, top = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (resumable) {
                HistoryActionChip(
                    labelRes = R.string.agent_history_resume,
                    background = scheme.primaryContainer,
                    foreground = scheme.onPrimaryContainer,
                    enabled = !busy,
                    onClick = onPrimaryClick,
                )
            }
            HistoryActionChip(
                labelRes = R.string.agent_history_rename,
                background = scheme.surfaceContainerLow,
                foreground = scheme.onSurfaceVariant,
                enabled = !busy,
                onClick = onRename,
            )
            Spacer(Modifier.weight(1f))
            HistoryActionChip(
                labelRes = R.string.agent_history_delete,
                background = Color.Transparent,
                foreground = if (deletable && !busy) scheme.error else scheme.onSurfaceVariant.copy(alpha = 0.4f),
                enabled = deletable && !busy,
                onClick = onDelete,
            )
        }
        if (!deletable) {
            Text(
                stringResource(R.string.agent_history_active_no_delete),
                Modifier.padding(start = 13.dp),
                style = MaterialTheme.typography.labelSmall,
                color = scheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun HistoryActionChip(
    labelRes: Int,
    background: Color,
    foreground: Color,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(7.dp)
    Box(
        Modifier
            .height(26.dp)
            .clip(shape)
            .background(background)
            .clickable(enabled = enabled, role = androidx.compose.ui.semantics.Role.Button, onClick = onClick)
            .padding(horizontal = 9.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            stringResource(labelRes),
            style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
            color = foreground,
            maxLines = 1,
        )
    }
}

@Composable
private fun RenameSessionDialog(
    initialTitle: String,
    busy: Boolean,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    var draft by remember(initialTitle) { mutableStateOf(initialTitle) }
    var invalid by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.agent_history_rename_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                OutlinedTextField(
                    value = draft,
                    onValueChange = {
                        draft = it
                        if (invalid && it.isNotBlank()) invalid = false
                    },
                    singleLine = true,
                    label = { Text(stringResource(R.string.agent_history_rename_field)) },
                    isError = invalid,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (invalid) {
                    Text(
                        stringResource(R.string.history_error_invalid_title),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    if (draft.trim().isEmpty()) {
                        invalid = true
                    } else {
                        onConfirm(draft)
                    }
                },
            ) {
                Text(stringResource(R.string.agent_history_save))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.agent_cancel))
            }
        },
    )
}
