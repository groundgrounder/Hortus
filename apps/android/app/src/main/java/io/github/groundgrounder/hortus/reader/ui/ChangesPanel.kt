// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.agent.QuietMenu
import io.github.groundgrounder.hortus.agent.adapterDisplayName
import io.github.groundgrounder.hortus.agent.computeRelativeTime
import io.github.groundgrounder.hortus.agent.RelativeTimeKind
import io.github.groundgrounder.hortus.agent.formatDecimalBytes
import io.github.groundgrounder.hortus.agent.historyStateLabel
import io.github.groundgrounder.hortus.app.ReadableFile
import io.github.groundgrounder.hortus.core.ReviewDiffHunk
import io.github.groundgrounder.hortus.core.ReviewDiffLine
import io.github.groundgrounder.hortus.core.ReviewEntryDetail
import io.github.groundgrounder.hortus.core.ReviewEntryInfo
import io.github.groundgrounder.hortus.core.ReviewMetadata
import io.github.groundgrounder.hortus.reader.model.ChangesSessionOption
import io.github.groundgrounder.hortus.reader.model.PendingRestoreAction
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.model.changesChangeLabel
import io.github.groundgrounder.hortus.reader.model.changesErrorLabel
import io.github.groundgrounder.hortus.reader.model.changesKindLabel
import io.github.groundgrounder.hortus.reader.model.entryLineStatsKey
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.verticalScrollbar

@Composable
internal fun ChangesPanel(
    viewModel: ReaderViewModel,
    reader: ReaderUiState,
    onOpenedFile: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val controller = viewModel.changesController
    val state by controller.state.collectAsStateWithLifecycle()
    val changesRevision by viewModel.changesRevision.collectAsStateWithLifecycle()
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surface.luminance() < 0.5f

    LaunchedEffect(reader.vaultPath, changesRevision) {
        controller.activate()
    }
    DisposableEffect(controller) {
        onDispose { controller.cancelScans() }
    }

    Column(modifier.fillMaxSize()) {
        if (state.loadingSessions || state.loadingSummary || state.restoring) {
            LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp))
        }

        // Quiet session selector + refresh + restore all
        Row(
            Modifier.fillMaxWidth().padding(start = 8.dp, end = 4.dp, top = 2.dp, bottom = 0.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (state.sessions.isEmpty()) {
                Text(
                    stringResource(R.string.changes_no_sessions),
                    Modifier.weight(1f).padding(start = 2.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                )
            } else {
                val selectedLabel = state.selectedOption?.let { sessionOptionLabel(it) }
                    ?: stringResource(R.string.changes_select_session)
                QuietMenu(
                    title = selectedLabel,
                    label = stringResource(R.string.changes_select_session),
                    modifier = Modifier.weight(1f),
                    enabled = !state.restoring,
                ) { close ->
                    for (option in state.sessions) {
                        DropdownMenuItem(
                            text = {
                                Text(
                                    sessionOptionLabel(option),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            onClick = {
                                controller.selectSession(option.session.id)
                                close()
                            },
                        )
                    }
                }
            }
            WorkspaceButton(
                WorkspaceGlyph.REFRESH,
                R.string.changes_refresh,
                enabled = !state.loadingSessions && !state.loadingSummary && !state.restoring,
                onClick = { controller.refresh() },
            )
        }

        val summary = state.summary
        if (state.selectedSession != null && summary != null && summary.entries.isNotEmpty()) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 0.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    stringResource(
                        R.string.changes_counts_summary,
                        summary.counts.added.toInt(),
                        summary.counts.modified.toInt(),
                        summary.counts.deleted.toInt(),
                    ),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                    color = scheme.onSurfaceVariant,
                    maxLines = 1,
                )
                TextButton(
                    onClick = controller::requestRestoreAll,
                    enabled = state.canRestoreAll,
                    modifier = Modifier.heightIn(min = 30.dp),
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                ) {
                    Text(
                        stringResource(R.string.changes_restore_all),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (state.canRestoreAll) scheme.error else scheme.onSurfaceVariant.copy(alpha = 0.45f),
                        maxLines = 1,
                    )
                }
            }
        }

        if (state.sessionActive) {
            Text(
                stringResource(R.string.changes_active_readonly),
                Modifier
                    .fillMaxWidth()
                    .background(if (dark) Color(0x21E2B46A) else Color(0x178A5600))
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                style = MaterialTheme.typography.bodySmall,
                color = if (dark) Color(0xFFE2B46A) else Color(0xFF8A5600),
            )
        }

        state.errorCode?.let { code ->
            ChangesFeedbackStrip(
                message = stringResource(changesErrorLabel(code)),
                isError = true,
                details = emptyList(),
                onDismiss = controller::clearFeedback,
            )
        } ?: state.feedback?.let { feedback ->
            ChangesFeedbackStrip(
                message = feedback.message,
                isError = feedback.isError,
                details = feedback.details,
                onDismiss = controller::clearFeedback,
            )
        }

        HorizontalDivider()

        val selectedSession = state.selectedSession
        when {
            reader.vaultPath == null || state.sessions.isEmpty() -> WorkspaceEmpty(R.string.workspace_empty_changes)
            selectedSession != null && !selectedSession.usable -> Box(Modifier.fillMaxSize().padding(12.dp)) {
                Text(
                    stringResource(R.string.changes_no_snapshot),
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                )
            }
            summary == null && state.loadingSummary -> Box(Modifier.fillMaxSize().padding(12.dp)) {
                Text(
                    stringResource(R.string.knowledge_loading),
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                )
            }
            summary == null || summary.entries.isEmpty() -> WorkspaceEmpty(R.string.workspace_empty_changes)
            else -> {
                val selectedSessionId = selectedSession?.id.orEmpty()
                val addFg = if (dark) Color(0xFF9CE3BE) else Color(0xFF134B2F)
                val delFg = if (dark) Color(0xFFFFCBC8) else Color(0xFF8C1A13)
                val selectedEntry = state.selectedEntry
                val listState = rememberLazyListState()
                LazyColumn(Modifier.weight(1f).fillMaxWidth().verticalScrollbar(listState), state = listState) {
                    items(summary.entries, key = { it.id }) { entry ->
                        val stats = state.lineStats[entryLineStatsKey(selectedSessionId, entry)]
                        ChangesEntryRow(
                            entry = entry,
                            selected = entry.id == state.selectedEntryId,
                            addedLines = stats?.added,
                            removedLines = stats?.removed,
                            addColor = addFg,
                            delColor = delFg,
                            onClick = { controller.selectEntry(entry.id) },
                        )
                        HorizontalDivider()
                    }
                    item(key = "changes-detail-divider") {
                        HorizontalDivider(thickness = 1.dp, color = scheme.outline)
                    }
                    if (selectedEntry != null) {
                        changesDetailItems(
                            entry = selectedEntry,
                            detail = state.detail?.takeIf { it.entry.id == selectedEntry.id },
                            loading = state.loadingDetail,
                            canRestoreEntry = state.canRestoreSelectedEntry,
                            canRestoreHunks = state.canRestoreCurrentHunks,
                            restoring = state.restoring,
                            dark = dark,
                            onOpenFile = {
                                val path = selectedEntry.newPath ?: return@changesDetailItems
                                viewModel.openNote(path)
                                onOpenedFile?.invoke()
                            },
                            onRestoreFile = { controller.requestRestoreEntry(selectedEntry) },
                            onRestoreHunk = { index, hunk -> controller.requestRestoreHunk(index, hunk) },
                        )
                    }
                }
            }
        }
    }

    state.pendingRestore?.let { action ->
        RestoreConfirmDialog(
            action = action,
            restoring = state.restoring,
            onDismiss = controller::dismissRestore,
            onConfirm = { controller.confirmRestore(action) },
        )
    }
}

@Composable
private fun sessionOptionLabel(option: ChangesSessionOption): String {
    val stateText = stringResource(historyStateLabel(option.session.state))
    val title = option.title?.takeIf { it.isNotBlank() }
    if (title != null) return "$title · $stateText"
    val relative = remember(option.session.createdAtMs) {
        computeRelativeTime(option.session.createdAtMs, System.currentTimeMillis())
    }
    val whenText = when (relative.kind) {
        RelativeTimeKind.JUST_NOW -> stringResource(R.string.agent_history_just_now)
        RelativeTimeKind.MINUTES -> stringResource(R.string.agent_history_minutes_ago, relative.value.toInt())
        RelativeTimeKind.HOURS -> stringResource(R.string.agent_history_hours_ago, relative.value.toInt())
        RelativeTimeKind.DAYS -> stringResource(R.string.agent_history_days_ago, relative.value.toInt())
    }
    val protocol = adapterDisplayName(option.adapter)
    return if (protocol.isNotEmpty()) "$whenText · $protocol · $stateText" else "$whenText · $stateText"
}

@Composable
private fun ChangesFeedbackStrip(
    message: String,
    isError: Boolean,
    details: List<String>,
    onDismiss: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .background(if (isError) scheme.error.copy(alpha = 0.08f) else scheme.surfaceContainerLow)
            .padding(start = 10.dp, end = 4.dp, top = 5.dp, bottom = 5.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                message,
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodySmall,
                color = if (isError) scheme.error else scheme.onSurfaceVariant,
            )
            WorkspaceButton(
                WorkspaceGlyph.CLOSE,
                R.string.agent_history_dismiss,
                Modifier.size(24.dp),
                onClick = onDismiss,
            )
        }
        for (line in details) {
            Text(
                line,
                Modifier.padding(end = 8.dp),
                style = MaterialTheme.typography.labelSmall,
                color = if (isError) scheme.error else scheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ChangesEntryRow(
    entry: ReviewEntryInfo,
    selected: Boolean,
    addedLines: Int?,
    removedLines: Int?,
    addColor: Color,
    delColor: Color,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val displayPath = if (entry.change == "renamed" && entry.oldPath != null) {
        "${entry.oldPath} → ${entry.id}"
    } else entry.id
    val statusColor = when (entry.change) {
        "added" -> addColor
        "deleted" -> delColor
        else -> scheme.primary
    }
    Column(
        Modifier
            .fillMaxWidth()
            .background(if (selected) scheme.onSurface.copy(alpha = 0.06f) else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 5.dp),
        verticalArrangement = Arrangement.spacedBy(1.dp),
    ) {
        Text(
            displayPath,
            style = MaterialTheme.typography.bodySmall.copy(
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(changesChangeLabel(entry.change)),
                style = MaterialTheme.typography.labelSmall,
                color = statusColor,
            )
            if (addedLines != null && removedLines != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(
                        "+$addedLines",
                        style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                        color = if (addedLines > 0) addColor else scheme.onSurfaceVariant,
                    )
                    Text(
                        "-$removedLines",
                        style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                        color = if (removedLines > 0) delColor else scheme.onSurfaceVariant,
                    )
                }
            } else {
                val sizeBytes = entry.after?.size ?: entry.before?.size
                if (sizeBytes != null) {
                    Text(
                        formatDecimalBytes(sizeBytes),
                        style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                        color = scheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

private fun LazyListScope.changesDetailItems(
    entry: ReviewEntryInfo,
    detail: ReviewEntryDetail?,
    loading: Boolean,
    canRestoreEntry: Boolean,
    canRestoreHunks: Boolean,
    restoring: Boolean,
    dark: Boolean,
    onOpenFile: () -> Unit,
    onRestoreFile: () -> Unit,
    onRestoreHunk: (Int, ReviewDiffHunk) -> Unit,
) {
    val canOpen = entry.newPath?.let { path ->
        entry.after?.kind == "file" && ReadableFile.fromPath(path) != null &&
            (detail == null || detail.entry.id != entry.id || detail.text)
    } ?: false

    item(key = "changes-detail-header") {
        ChangesDetailSlot(top = 5.dp) {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        entry.id,
                        style = MaterialTheme.typography.labelLarge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val oldPath = entry.oldPath
                    if (entry.change == "renamed" && oldPath != null) {
                        Text(
                            stringResource(R.string.changes_renamed_from, oldPath),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                TextButton(
                    onClick = onRestoreFile,
                    enabled = canRestoreEntry,
                    modifier = Modifier.heightIn(min = 28.dp),
                    contentPadding = PaddingValues(horizontal = 5.dp, vertical = 0.dp),
                ) {
                    Text(
                        stringResource(R.string.changes_restore_file),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (canRestoreEntry) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f),
                        maxLines = 1,
                    )
                }
                if (canOpen) {
                    TextButton(
                        onClick = onOpenFile,
                        modifier = Modifier.heightIn(min = 28.dp),
                        contentPadding = PaddingValues(horizontal = 5.dp, vertical = 0.dp),
                    ) {
                        Text(
                            stringResource(R.string.changes_open_file),
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }

    if (loading && detail == null) {
        item(key = "changes-detail-loading") {
            ChangesDetailSlot {
                SummaryNote(R.string.knowledge_loading)
            }
        }
    } else if (detail != null) {
        when {
            detail.large -> item(key = "changes-detail-summary") {
                ChangesDetailSlot { SummaryNote(R.string.changes_large_summary) }
            }
            detail.binary -> item(key = "changes-detail-summary") {
                ChangesDetailSlot { SummaryNote(R.string.changes_binary_summary) }
            }
            detail.text -> {
                val summaryRes: Int? = when {
                    detail.contentIdentical -> R.string.changes_identical_summary
                    detail.lineEndingsChanged && detail.hunks.isEmpty() -> R.string.changes_line_endings_summary
                    detail.hunks.isEmpty() -> {
                        val size = if (entry.change == "deleted") entry.before?.size else entry.after?.size
                        if (size == 0uL) R.string.changes_empty_file_summary
                        else R.string.changes_identical_summary
                    }
                    else -> null
                }
                if (summaryRes != null) {
                    item(key = "changes-detail-summary") {
                        ChangesDetailSlot { SummaryNote(summaryRes) }
                    }
                }
                detail.hunks.forEachIndexed { index, hunk ->
                    item(key = "changes-detail-hunk-$index") {
                        ChangesDetailSlot {
                            DiffBlockView(
                                index = index,
                                hunk = hunk,
                                dark = dark,
                                canRestore = canRestoreHunks && !restoring,
                                onRestore = { onRestoreHunk(index, hunk) },
                            )
                        }
                    }
                }
                if (detail.oldNoFinalNewline || detail.newNoFinalNewline) {
                    item(key = "changes-detail-final-newline") {
                        ChangesDetailSlot { SummaryNote(R.string.changes_no_final_newline) }
                    }
                }
            }
            entry.before?.kind == "symlink" || entry.after?.kind == "symlink" -> item(key = "changes-detail-summary") {
                ChangesDetailSlot { SummaryNote(R.string.changes_symlink_summary) }
            }
            entry.after?.kind == "directory" || entry.before?.kind == "directory" -> item(key = "changes-detail-summary") {
                ChangesDetailSlot { SummaryNote(R.string.changes_directory_summary) }
            }
        }
    }

    if (entry.before != null || entry.after != null) {
        item(key = "changes-detail-side-divider") {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(start = 10.dp, end = 10.dp, top = 4.dp, bottom = 4.dp),
            ) {
                HorizontalDivider()
            }
        }
        item(key = "changes-detail-side") {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(start = 10.dp, end = 10.dp, bottom = 4.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                entry.before?.let { EntrySideSummary(R.string.changes_before_label, it) }
                entry.after?.let { EntrySideSummary(R.string.changes_after_label, it) }
            }
        }
    }
    item(key = "changes-detail-spacer") {
        Spacer(Modifier.fillMaxWidth().height(17.dp))
    }
}

@Composable
private fun ChangesDetailSlot(
    top: Dp = 0.dp,
    content: @Composable () -> Unit,
) {
    Box(
        Modifier
            .fillMaxWidth()
            .padding(start = 10.dp, end = 10.dp, top = top, bottom = 4.dp),
    ) {
        content()
    }
}

@Composable
private fun SummaryNote(textRes: Int) {
    Text(
        stringResource(textRes),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
private fun EntrySideSummary(labelRes: Int, info: ReviewMetadata) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            stringResource(labelRes),
            Modifier.width(56.dp),
            style = MaterialTheme.typography.labelSmall,
            color = scheme.onSurfaceVariant,
        )
        Text(
            "${stringResource(changesKindLabel(info.kind))} · ${formatDecimalBytes(info.size)}",
            style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
            color = scheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun DiffBlockView(
    index: Int,
    hunk: ReviewDiffHunk,
    dark: Boolean,
    canRestore: Boolean,
    onRestore: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val addBg = if (dark) Color(0x217BD0A5) else Color(0x1A1F6A44)
    val addFg = if (dark) Color(0xFF9CE3BE) else Color(0xFF134B2F)
    val delBg = if (dark) Color(0x24F2B8B5) else Color(0x17B3261E)
    val delFg = if (dark) Color(0xFFFFCBC8) else Color(0xFF8C1A13)
    val lineNum = if (hunk.newStart > 0u) hunk.newStart.toInt() else hunk.oldStart.toInt()

    Column(
        Modifier
            .fillMaxWidth()
            .background(scheme.surfaceContainerLow, RoundedCornerShape(8.dp))
            .padding(vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(1.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = 8.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.changes_block_header, index + 1, lineNum),
                Modifier.weight(1f),
                style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                color = scheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            TextButton(
                onClick = onRestore,
                enabled = canRestore,
                modifier = Modifier.heightIn(min = 26.dp),
                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
            ) {
                Text(
                    stringResource(R.string.changes_restore_block),
                    style = MaterialTheme.typography.labelSmall,
                    color = if (canRestore) scheme.primary else scheme.onSurfaceVariant.copy(alpha = 0.45f),
                )
            }
        }
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val viewportWidth = maxWidth
            Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
                Column(Modifier.widthIn(min = viewportWidth).width(IntrinsicSize.Max)) {
                    for (line in hunk.lines) {
                        DiffLineRow(line, addBg, addFg, delBg, delFg)
                    }
                }
            }
        }
    }
}

@Composable
private fun DiffLineRow(
    line: ReviewDiffLine,
    addBg: Color,
    addFg: Color,
    delBg: Color,
    delFg: Color,
) {
    val scheme = MaterialTheme.colorScheme
    val added = line.kind == "added"
    val removed = line.kind == "removed"
    val bg = when {
        added -> addBg
        removed -> delBg
        else -> Color.Transparent
    }
    val fg = when {
        added -> addFg
        removed -> delFg
        else -> scheme.onSurface
    }
    val marker = when {
        added -> "+"
        removed -> "−"
        else -> " "
    }
    Row(
        Modifier
            .fillMaxWidth()
            .background(bg)
            .padding(horizontal = 6.dp, vertical = 1.dp),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Text(
            line.oldLine?.toString().orEmpty(),
            Modifier.width(24.dp),
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            color = if (added || removed) fg else scheme.onSurfaceVariant,
            textAlign = TextAlign.End,
            softWrap = false,
        )
        Text(
            line.newLine?.toString().orEmpty(),
            Modifier.width(24.dp),
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            color = if (added || removed) fg else scheme.onSurfaceVariant,
            textAlign = TextAlign.End,
            softWrap = false,
        )
        Text(
            marker,
            Modifier.width(12.dp),
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            color = fg,
            textAlign = TextAlign.Center,
            softWrap = false,
        )
        Text(
            if (line.text.isEmpty()) " " else line.text,
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            color = fg,
            softWrap = false,
        )
    }
}

@Composable
private fun RestoreConfirmDialog(
    action: PendingRestoreAction,
    restoring: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val titleRes = when (action) {
        is PendingRestoreAction.Hunk -> R.string.changes_restore_block_title
        is PendingRestoreAction.Entry -> R.string.changes_restore_file_title
        is PendingRestoreAction.Session -> R.string.changes_restore_all_title
    }
    val message = when (action) {
        is PendingRestoreAction.Hunk -> {
            val line = if (action.hunk.newStart > 0u) action.hunk.newStart.toInt() else action.hunk.oldStart.toInt()
            stringResource(R.string.changes_restore_block_body, line, action.path)
        }
        is PendingRestoreAction.Entry ->
            stringResource(R.string.changes_restore_file_body, action.expectation.path)
        is PendingRestoreAction.Session ->
            stringResource(R.string.changes_restore_all_body, action.expectations.size)
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(titleRes)) },
        text = { Text(message, style = MaterialTheme.typography.bodyMedium) },
        confirmButton = {
            TextButton(enabled = !restoring, onClick = onConfirm) {
                Text(
                    stringResource(R.string.changes_restore_confirm_action),
                    color = MaterialTheme.colorScheme.error,
                )
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.agent_cancel))
            }
        },
    )
}
