// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.AgentApprovalDecisionInput
import io.github.groundgrounder.hortus.core.AgentPermissionMode
import io.github.groundgrounder.hortus.core.apiProviderPresets
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.ui.WorkspaceButton
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.ui.verticalScrollbar

@Composable
internal fun AgentPanel(
    viewModel: ReaderViewModel,
    reader: ReaderUiState,
    modifier: Modifier = Modifier,
    onBack: (() -> Unit)? = null,
) {
    val controller = viewModel.agentSession
    val state by controller.state.collectAsStateWithLifecycle()
    val profiles by viewModel.agentProfiles.state.collectAsStateWithLifecycle()
    val selected = profiles.profiles.firstOrNull { it.id == state.profileId }
    val presets = remember { apiProviderPresets() }
    val note = reader.content?.takeUnless { it.externalPreview }?.path
    val messages = state.conversation.items
    val list = rememberLazyListState()
    var historyOpen by remember { mutableStateOf(false) }
    var composerComposing by remember { mutableStateOf(false) }
    var historyComposing by remember { mutableStateOf(false) }
    var composerFocused by remember { mutableStateOf(false) }
    val imeBottomPx = WindowInsets.ime.getBottom(LocalDensity.current)
    LaunchedEffect(controller) { controller.loadProfiles() }
    LaunchedEffect(composerComposing, historyComposing) {
        controller.setInputComposing(composerComposing || historyComposing)
    }
    LaunchedEffect(messages.size, historyOpen) {
        if (!historyOpen && messages.isNotEmpty()) list.scrollToItem(messages.lastIndex)
    }
    LaunchedEffect(imeBottomPx > 0, composerFocused, historyOpen) {
        if (!historyOpen && messages.isNotEmpty() && (imeBottomPx > 0 || composerFocused)) {
            list.animateScrollToItem(messages.lastIndex)
        }
    }
    DisposableEffect(historyOpen) {
        onDispose {
            if (historyOpen) controller.history.cancelInFlight()
        }
    }
    DisposableEffect(controller) {
        onDispose { controller.setInputComposing(false) }
    }
    BackHandler(enabled = historyOpen) { historyOpen = false }

    val panelModifier = modifier
        .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime))
        .onPreviewKeyEvent { event ->
        val latest = controller.state.value
        val latestCanStop = latest.busy || latest.conversation.items.any { message ->
            message is AgentMessage.Assistant && message.approvals.any { it.disposition == null }
        }
        val decision = classifyAgentPanelKey(
            key = androidKeyCodeToAgentKey(event.nativeKeyEvent.keyCode),
            isKeyDown = event.type == KeyEventType.KeyDown,
            isComposing = if (historyOpen) historyComposing else composerComposing,
            isShift = event.isShiftPressed,
            isCtrl = event.isCtrlPressed,
            isMeta = event.isMetaPressed,
            isAlt = event.isAltPressed,
            historyOpen = historyOpen,
            canStop = latestCanStop,
            hasBack = onBack != null,
            hasProfile = selected != null,
        )
        when (decision.action) {
            AgentPanelAction.CLOSE_HISTORY -> historyOpen = false
            AgentPanelAction.STOP_ACTIVE -> controller.stop()
            AgentPanelAction.BACK_TO_NOTE -> onBack?.invoke()
            AgentPanelAction.NEW_SESSION -> {
                historyOpen = false
                controller.newSession()
            }
            AgentPanelAction.NONE -> Unit
        }
        decision.consume
    }

    if (historyOpen) {
        AgentHistoryPanel(
            controller = controller,
            activeSessionId = state.activeSessionId,
            onBack = { historyOpen = false },
            onResumed = { historyOpen = false },
            modifier = panelModifier,
            onComposingChange = { historyComposing = it },
        )
        return
    }

    Column(panelModifier.fillMaxSize()) {
        Row(
            Modifier.height(44.dp).fillMaxWidth().padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (onBack != null) WorkspaceButton(WorkspaceGlyph.BACK, R.string.reader_back, onClick = onBack)
            Box(Modifier.weight(1f)) {
                if (selected == null) {
                    Text(
                        stringResource(R.string.workspace_agent),
                        Modifier.padding(horizontal = 6.dp),
                        style = MaterialTheme.typography.labelLarge,
                    )
                } else QuietMenu(selected.name, stringResource(R.string.agent_profile)) { close ->
                    for (profile in profiles.profiles) DropdownMenuItem(text = { Text(profile.name) }, onClick = {
                        controller.selectProfile(profile)
                        close()
                    })
                }
            }
            WorkspaceButton(WorkspaceGlyph.AGENT_NEW, R.string.agent_new_session, enabled = selected != null) {
                historyOpen = false
                controller.newSession()
            }
            WorkspaceButton(WorkspaceGlyph.AGENT_HISTORY, R.string.agent_history) {
                historyOpen = true
            }
            WorkspaceButton(WorkspaceGlyph.SETTINGS, R.string.agent_settings) { viewModel.openAgentSettings() }
        }
        HorizontalDivider()
        state.notice?.let { notice ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(MaterialTheme.colorScheme.surfaceContainerLow)
                    .padding(start = 10.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    if (notice.arg == null) stringResource(notice.messageRes)
                    else stringResource(notice.messageRes, notice.arg),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                WorkspaceButton(
                    WorkspaceGlyph.CLOSE,
                    R.string.agent_history_dismiss,
                    Modifier.size(24.dp),
                    onClick = controller::dismissNotice,
                )
            }
            HorizontalDivider()
        }
        if (selected == null) {
            Column(Modifier.padding(10.dp)) {
                state.error?.let { AgentErrorText(it) }
                Text(stringResource(R.string.agent_no_profiles), style = MaterialTheme.typography.bodySmall)
                TextButton(onClick = viewModel::openAgentSettings) { Text(stringResource(R.string.agent_open_settings)) }
            }
            return@Column
        }
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth().verticalScrollbar(list),
            state = list,
            contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 10.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            itemsIndexed(messages) { _, message ->
                when (message) {
                    is AgentMessage.User -> Column {
                        HorizontalDivider()
                        Text(message.text, Modifier.padding(top = 6.dp), style = MaterialTheme.typography.bodyMedium)
                    }
                    is AgentMessage.Assistant -> AgentReply(message, controller::resolve)
                }
            }
        }
        state.error?.let { AgentErrorText(it, Modifier.padding(horizontal = 10.dp, vertical = 4.dp)) }
        if (state.modelsEmpty) Text(
            stringResource(R.string.agent_models_empty), Modifier.padding(horizontal = 10.dp),
            style = MaterialTheme.typography.bodySmall,
        )
        val model = state.model ?: selected.model
        val models = (state.modelList + selected.preset(presets)?.models.orEmpty() + model).distinct()
        val effort = if (state.effortOverridden) state.effort else selected.reasoningEffort
        AgentComposer(
            state, model, models, effort,
            note?.takeUnless { it == state.detachedNote },
            controller,
            onSend = { controller.send(reader.vaultPath, note) },
            onComposingChange = { composerComposing = it },
            onFocusChange = { composerFocused = it },
        )
    }
}

@Composable
private fun AgentComposer(
    state: AgentPanelState,
    model: String,
    models: List<String>,
    effort: String?,
    note: String?,
    controller: AgentSessionController,
    onSend: () -> Unit,
    onComposingChange: (Boolean) -> Unit,
    onFocusChange: (Boolean) -> Unit = {},
) {
    var fieldValue by remember(state.activeSessionId) {
        mutableStateOf(TextFieldValue(state.draft, TextRange(state.draft.length)))
    }
    if (fieldValue.text != state.draft) {
        fieldValue = TextFieldValue(state.draft, TextRange(state.draft.length))
    }
    LaunchedEffect(fieldValue.composition) {
        onComposingChange(fieldValue.composition != null)
    }
    DisposableEffect(Unit) {
        onDispose { onComposingChange(false) }
    }
    HorizontalDivider()
    Column(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, bottom = 8.dp)) {
        if (note != null) Row(
            Modifier.fillMaxWidth().padding(start = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.agent_context, note), Modifier.weight(1f), maxLines = 1,
                overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.agent_remove_context) { controller.detachNote(note) }
        }
        val label = stringResource(R.string.agent_input)
        BasicTextField(
            value = fieldValue,
            onValueChange = { next ->
                fieldValue = next
                if (next.text != state.draft) controller.setDraft(next.text)
            },
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 4.dp, vertical = 6.dp)
                .onFocusChanged { onFocusChange(it.isFocused) }
                .onPreviewKeyEvent { event ->
                    val latest = controller.state.value
                    val currentDraft = latest.draft
                    val matchesLocal = fieldValue.text == currentDraft
                    val decision = classifyAgentComposerKey(
                        key = androidKeyCodeToAgentKey(event.nativeKeyEvent.keyCode),
                        isKeyDown = event.type == KeyEventType.KeyDown,
                        isComposing = matchesLocal && fieldValue.composition != null,
                        isShift = event.isShiftPressed,
                        isCtrl = event.isCtrlPressed,
                        isMeta = event.isMetaPressed,
                        isAlt = event.isAltPressed,
                        busy = latest.busy,
                        hasDraft = currentDraft.isNotBlank(),
                    )
                    when (decision.action) {
                        AgentComposerAction.SEND -> onSend()
                        AgentComposerAction.INSERT_NEWLINE -> {
                            val selection = if (matchesLocal) fieldValue.selection else TextRange(currentDraft.length)
                            val (updated, cursor) = insertNewlineAtRange(
                                currentDraft,
                                selection.start,
                                selection.end,
                            )
                            fieldValue = TextFieldValue(updated, TextRange(cursor))
                            controller.setDraft(updated)
                        }
                        AgentComposerAction.NONE -> Unit
                    }
                    decision.consume
                }
                .semantics {
                    contentDescription = label
                },
            textStyle = MaterialTheme.typography.bodyMedium.copy(color = MaterialTheme.colorScheme.onSurface),
            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
            maxLines = 5,
            decorationBox = { input ->
                Box {
                    if (fieldValue.text.isEmpty()) Text(label, style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                    input()
                }
            },
        )
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                QuietMenu(model, stringResource(R.string.agent_model), Modifier.weight(1f, fill = false)) { close ->
                    for (name in models) DropdownMenuItem(text = { Text(name) }, onClick = {
                        controller.setModel(name)
                        close()
                    })
                    DropdownMenuItem(text = {
                        Text(stringResource(if (state.refreshing) R.string.agent_cancel_request else R.string.agent_refresh_models))
                    }, onClick = { controller.refreshModels(); close() })
                }
                QuietMenu(stringResource(effortLabel(effort)), stringResource(R.string.agent_effort)) { close ->
                    for (value in listOf(null, "low", "medium", "high")) DropdownMenuItem(
                        text = { Text(stringResource(effortLabel(value))) },
                        onClick = { controller.setEffort(value); close() },
                    )
                }
            }
            QuietMenu(stringResource(modeLabel(state.mode)), stringResource(R.string.agent_permission)) { close ->
                for (mode in listOf(AgentPermissionMode.READ_ONLY, AgentPermissionMode.INTERACTIVE, AgentPermissionMode.AUTO_APPROVE)) {
                    DropdownMenuItem(text = { Text(stringResource(modeLabel(mode))) }, onClick = {
                        controller.setMode(mode)
                        close()
                    })
                }
            }
            WorkspaceButton(
                if (state.busy) WorkspaceGlyph.AGENT_STOP else WorkspaceGlyph.AGENT_SEND,
                if (state.busy) R.string.agent_stop else R.string.agent_send,
                enabled = state.busy || state.draft.isNotBlank(),
                onClick = if (state.busy) controller::stop else onSend,
            )
        }
    }
}

@Composable
private fun AgentReply(message: AgentMessage.Assistant, resolve: (ULong, AgentApprovalDecisionInput) -> Unit) {
    var expanded by remember(message.steps.isNotEmpty()) { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (message.steps.isNotEmpty()) {
            QuietDisclosure(stringResource(R.string.agent_trace, message.steps.size), expanded) { expanded = !expanded }
            if (expanded) Column(
                Modifier.padding(start = 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                for (step in message.steps) when (step) {
                    is AgentStep.Thought -> Text(step.text, style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                    is AgentStep.Tool -> {
                        Text(step.title, style = MaterialTheme.typography.labelMedium)
                        val status = when (step.status) {
                            "pending" -> R.string.agent_tool_pending
                            "in_progress" -> R.string.agent_tool_running
                            "completed" -> R.string.agent_tool_completed
                            else -> R.string.agent_tool_failed
                        }
                        Text(stringResource(status), style = MaterialTheme.typography.bodySmall)
                        if (step.output == "tool.read_only") {
                            Text(stringResource(R.string.agent_tool_read_only), style = MaterialTheme.typography.bodySmall)
                        } else if (step.output.isNotEmpty()) {
                            Text(step.output, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
        }
        if (message.text.isNotBlank()) AgentMarkdown(message.text)
        for (approval in message.approvals) {
            HorizontalDivider()
            Text(approval.title.ifBlank { stringResource(R.string.agent_approval_title) }, style = MaterialTheme.typography.labelLarge)
            if (approval.disposition == null) {
                Column {
                    Row {
                        TextButton(onClick = { resolve(approval.id, AgentApprovalDecisionInput.Deny) }) {
                            Text(stringResource(R.string.agent_deny))
                        }
                        TextButton(onClick = { resolve(approval.id, AgentApprovalDecisionInput.AllowOnce) }) {
                            Text(stringResource(R.string.agent_allow))
                        }
                    }
                    TextButton(onClick = { resolve(approval.id, AgentApprovalDecisionInput.AllowAlways) }) {
                        Text(stringResource(R.string.agent_allow_session))
                    }
                }
            } else {
                Text(stringResource(when (approval.disposition) {
                    "allowed" -> R.string.agent_approval_allowed
                    "denied" -> R.string.agent_approval_denied
                    "cancelled" -> R.string.agent_error_cancelled
                    else -> R.string.agent_error_expired
                }), style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

@Composable
internal fun QuietMenu(
    title: String?,
    label: String? = null,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    content: @Composable (() -> Unit) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Box(modifier) {
        Row(
            Modifier.heightIn(min = 36.dp).clickable(enabled = enabled, role = Role.Button) { open = true }
                .semantics { if (label != null) contentDescription = label }
                .padding(horizontal = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (enabled) 1f else 0.38f)
            if (title != null) Text(title, Modifier.weight(1f, fill = false).widthIn(max = 210.dp),
                maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelMedium, color = color)
            Canvas(Modifier.padding(start = 3.dp).size(8.dp)) {
                val middle = Offset(size.width / 2, size.height * 0.70f)
                drawLine(color, Offset(0f, size.height * 0.30f), middle, 1.dp.toPx(), StrokeCap.Round)
                drawLine(color, middle, Offset(size.width, size.height * 0.30f), 1.dp.toPx(), StrokeCap.Round)
            }
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) { content { open = false } }
    }
}

@Composable
internal fun QuietDisclosure(title: String, expanded: Boolean, onClick: () -> Unit) {
    Text(
        if (expanded) "▾  $title" else "▸  $title",
        Modifier.clickable(role = Role.Button, onClick = onClick).padding(vertical = 5.dp),
        style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
internal fun AgentErrorText(code: String, modifier: Modifier = Modifier) {
    Text(stringResource(agentErrorLabel(code)), modifier, style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.error)
}

private fun effortLabel(effort: String?) = when (effort) {
    "low" -> R.string.agent_effort_low
    "medium" -> R.string.agent_effort_medium
    "high" -> R.string.agent_effort_high
    else -> R.string.agent_effort_default
}

private fun modeLabel(mode: AgentPermissionMode) = when (mode) {
    AgentPermissionMode.READ_ONLY -> R.string.agent_read_only
    AgentPermissionMode.INTERACTIVE -> R.string.agent_interactive
    AgentPermissionMode.AUTO_APPROVE -> R.string.agent_auto_approve
}
