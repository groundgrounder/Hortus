// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.luminance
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.AgentApprovalDecisionInput
import io.github.groundgrounder.hortus.core.AgentPermissionMode
import io.github.groundgrounder.hortus.core.apiProviderPresets
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.ui.WorkspaceButton
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens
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

    val scheme = MaterialTheme.colorScheme
    Column(panelModifier.fillMaxSize().background(scheme.surfaceContainerLow)) {
        Row(
            Modifier.height(42.dp).fillMaxWidth().padding(start = 8.dp, end = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            if (onBack != null) WorkspaceButton(WorkspaceGlyph.BACK, R.string.reader_back, onClick = onBack)
            Box(Modifier.weight(1f)) {
                if (selected == null) {
                    Text(
                        stringResource(R.string.workspace_agent),
                        Modifier.padding(horizontal = 6.dp),
                        style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    )
                } else QuietMenu(selected.name, stringResource(R.string.agent_profile)) { close ->
                    for (profile in profiles.profiles) DropdownMenuItem(text = { Text(profile.name) }, onClick = {
                        controller.selectProfile(profile)
                        close()
                    })
                }
            }
            WorkspaceButton(WorkspaceGlyph.AGENT_NEW, R.string.agent_new_session, Modifier.size(28.dp), enabled = selected != null) {
                historyOpen = false
                controller.newSession()
            }
            WorkspaceButton(WorkspaceGlyph.AGENT_HISTORY, R.string.agent_history, Modifier.size(28.dp)) {
                historyOpen = true
            }
            WorkspaceButton(WorkspaceGlyph.AGENT_TUNING, R.string.agent_settings, Modifier.size(28.dp)) {
                viewModel.openAgentSettings()
            }
        }
        HorizontalDivider(color = scheme.outlineVariant)
        state.notice?.let { notice ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(scheme.surfaceContainer)
                    .padding(start = 12.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    if (notice.arg == null) stringResource(notice.messageRes)
                    else stringResource(notice.messageRes, notice.arg),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                )
                WorkspaceButton(
                    WorkspaceGlyph.CLOSE,
                    R.string.agent_history_dismiss,
                    Modifier.size(24.dp),
                    onClick = controller::dismissNotice,
                )
            }
            HorizontalDivider(color = scheme.outlineVariant)
        }
        if (selected == null) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                state.error?.let { AgentErrorText(it) }
                Text(stringResource(R.string.agent_no_profiles), style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant)
                TextButton(onClick = viewModel::openAgentSettings) { Text(stringResource(R.string.agent_open_settings)) }
            }
            return@Column
        }
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth().verticalScrollbar(list),
            state = list,
            contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 12.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            itemsIndexed(
                messages,
                key = { index, message ->
                    val kind = if (message is AgentMessage.User) "u" else "a"
                    "${state.activeSessionId.orEmpty()}-$index-$kind"
                },
            ) { index, message ->
                when (message) {
                    is AgentMessage.User -> UserTurnBubble(message.text, message.notePath)
                    is AgentMessage.Assistant -> AgentReply(
                        message = message,
                        streaming = state.busy && index == messages.lastIndex,
                        renderBridge = viewModel.renderBridge,
                        resolve = controller::resolve,
                    )
                }
            }
        }
        state.error?.let { AgentErrorText(it, Modifier.padding(horizontal = 12.dp, vertical = 4.dp)) }
        if (state.modelsEmpty) Text(
            stringResource(R.string.agent_models_empty),
            Modifier.padding(horizontal = 12.dp, vertical = 2.dp),
            style = MaterialTheme.typography.bodySmall,
            color = scheme.onSurfaceVariant,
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
private fun UserTurnBubble(text: String, notePath: String?) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .background(scheme.surfaceContainer, MaterialTheme.shapes.medium)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (!notePath.isNullOrBlank()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                WorkspaceIcon(WorkspaceGlyph.FILE, Modifier.size(13.dp), scheme.onSurfaceVariant)
                Text(
                    notePath.substringAfterLast('/'),
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                    color = scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        Text(
            text,
            style = MaterialTheme.typography.bodyMedium,
            color = scheme.onSurface,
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
    val scheme = MaterialTheme.colorScheme
    var focused by remember { mutableStateOf(false) }
    val cardShape = MaterialTheme.shapes.medium
    val borderColor = if (focused) scheme.primary else scheme.outline
    Box(
        Modifier
            .fillMaxWidth()
            .background(scheme.surfaceContainerLow)
            .padding(start = 10.dp, end = 10.dp, top = 6.dp, bottom = 10.dp),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .clip(cardShape)
                .background(scheme.surfaceContainerLowest, cardShape)
                .border(1.dp, borderColor, cardShape)
                .padding(start = 10.dp, end = 8.dp, top = 8.dp, bottom = 7.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            if (note != null) Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                WorkspaceIcon(WorkspaceGlyph.FILE, Modifier.size(12.dp), scheme.onSurfaceVariant)
                Text(
                    stringResource(R.string.agent_context, note.substringAfterLast('/')),
                    Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.labelSmall,
                    color = scheme.onSurfaceVariant,
                )
                WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.agent_remove_context, Modifier.size(20.dp)) {
                    controller.detachNote(note)
                }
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
                    .heightIn(min = 34.dp)
                    .padding(vertical = 2.dp)
                    .onFocusChanged {
                        focused = it.isFocused
                        onFocusChange(it.isFocused)
                    }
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
                textStyle = MaterialTheme.typography.bodyMedium.copy(color = scheme.onSurface),
                cursorBrush = SolidColor(scheme.primary),
                maxLines = 5,
                decorationBox = { input ->
                    Box {
                        if (fieldValue.text.isEmpty()) Text(
                            label,
                            style = MaterialTheme.typography.bodyMedium,
                            color = scheme.onSurfaceVariant,
                        )
                        input()
                    }
                },
            )
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    Modifier.weight(1f),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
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
                val canAct = state.busy || state.draft.isNotBlank()
                val sendBg = when {
                    state.busy -> scheme.error
                    canAct -> scheme.primary
                    else -> scheme.surfaceContainerHigh
                }
                val sendFg = when {
                    state.busy -> scheme.onError
                    canAct -> scheme.onPrimary
                    else -> scheme.onSurfaceVariant
                }
                val sendLabel = stringResource(if (state.busy) R.string.agent_stop else R.string.agent_send)
                Box(
                    Modifier
                        .size(30.dp)
                        .clip(CircleShape)
                        .background(sendBg)
                        .semantics { contentDescription = sendLabel }
                        .clickable(
                            enabled = canAct,
                            role = Role.Button,
                            onClick = if (state.busy) controller::stop else onSend,
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    WorkspaceIcon(
                        if (state.busy) WorkspaceGlyph.AGENT_STOP else WorkspaceGlyph.AGENT_SEND,
                        Modifier.size(15.dp),
                        sendFg,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AgentReply(
    message: AgentMessage.Assistant,
    streaming: Boolean,
    renderBridge: ItemRenderBridge,
    resolve: (ULong, AgentApprovalDecisionInput) -> Unit,
) {
    var expanded by remember(message.steps.isNotEmpty()) { mutableStateOf(false) }
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (message.steps.isNotEmpty()) {
            QuietDisclosure(stringResource(R.string.agent_trace, message.steps.size), expanded) { expanded = !expanded }
            if (expanded) Column(
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                for (step in message.steps) when (step) {
                    is AgentStep.Thought -> Text(
                        step.text,
                        Modifier.padding(horizontal = 4.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = scheme.onSurfaceVariant,
                    )
                    is AgentStep.Tool -> ToolStepRow(step, dark)
                }
            }
        }
        if (message.text.isNotBlank()) {
            AgentMarkdown(
                markdown = message.text,
                streaming = streaming,
                renderBridge = renderBridge,
            )
        }
        for (approval in message.approvals) {
            ApprovalCard(approval, dark, resolve)
        }
    }
}

@Composable
private fun ToolStepRow(step: AgentStep.Tool, dark: Boolean) {
    val scheme = MaterialTheme.colorScheme
    val summary = remember(step.kind, step.title, step.inputSummary, step.output) {
        parseAgentToolDisplay(step.kind, step.title, step.inputSummary, step.output)
    }
    var detailOpen by remember(step.id) { mutableStateOf(false) }
    val statusRes = when (step.status) {
        "pending" -> R.string.agent_tool_pending
        "in_progress" -> R.string.agent_tool_running
        "completed" -> R.string.agent_tool_completed
        else -> R.string.agent_tool_failed
    }
    val dotColor = when (step.status) {
        "completed" -> if (dark) HortusPaletteTokens.darkSuccess else HortusPaletteTokens.lightSuccess
        "pending", "in_progress" -> if (dark) HortusPaletteTokens.darkAmber else HortusPaletteTokens.lightAmber
        else -> scheme.error
    }
    val cardShape = MaterialTheme.shapes.small
    Column(
        Modifier
            .fillMaxWidth()
            .clip(cardShape)
            .background(scheme.surfaceContainerLowest, cardShape)
            .border(1.dp, scheme.outlineVariant, cardShape)
            .clickable(enabled = summary.hasExpandableDetails) { detailOpen = !detailOpen }
            .padding(horizontal = 10.dp, vertical = 7.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(dotColor))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(
                    stringResource(summary.labelRes),
                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                    color = scheme.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (summary.target.isNotBlank()) {
                    Text(
                        summary.target,
                        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                        color = scheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Text(
                stringResource(statusRes),
                style = MaterialTheme.typography.labelSmall,
                color = if (step.status == "failed") scheme.error else scheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        if (step.output == "tool.read_only") {
            Text(
                stringResource(R.string.agent_tool_read_only),
                style = MaterialTheme.typography.labelSmall,
                color = scheme.onSurfaceVariant,
            )
        } else if (detailOpen && summary.rawDetails.isNotBlank()) {
            HorizontalDivider(color = scheme.outlineVariant)
            Text(
                summary.rawDetails,
                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                color = scheme.onSurfaceVariant,
                maxLines = 12,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ApprovalCard(
    approval: AgentApproval,
    dark: Boolean,
    resolve: (ULong, AgentApprovalDecisionInput) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val amber = if (dark) HortusPaletteTokens.darkAmber else HortusPaletteTokens.lightAmber
    val amberBorder = if (dark) HortusPaletteTokens.darkAmberBorder else HortusPaletteTokens.lightAmberBorder
    val success = if (dark) HortusPaletteTokens.darkSuccess else HortusPaletteTokens.lightSuccess
    val summary = remember(approval.title) { parseAgentApprovalDisplay(approval.title) }
    val shape = MaterialTheme.shapes.medium
    Column(
        Modifier
            .fillMaxWidth()
            .background(scheme.surfaceContainerLowest, shape)
            .border(1.dp, if (approval.disposition == null) amberBorder else scheme.outlineVariant, shape)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            WorkspaceIcon(
                WorkspaceGlyph.WARNING,
                Modifier.size(15.dp),
                if (approval.disposition == null) amber else scheme.onSurfaceVariant,
            )
            Text(
                stringResource(summary.titleRes),
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                color = if (approval.disposition == null) amber else scheme.onSurfaceVariant,
            )
        }
        val targetLine = when {
            summary.targetPath != null && summary.secondaryTarget != null ->
                "${summary.targetPath} → ${summary.secondaryTarget}"
            summary.targetPath != null -> summary.targetPath
            else -> null
        }
        if (targetLine != null) {
            Text(
                targetLine,
                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                color = scheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (approval.disposition == null) {
            FlowRow(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.End),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    Modifier
                        .height(30.dp)
                        .clip(MaterialTheme.shapes.small)
                        .clickable(role = Role.Button) {
                            resolve(approval.id, AgentApprovalDecisionInput.Deny)
                        }
                        .padding(horizontal = 10.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        stringResource(R.string.agent_deny),
                        style = MaterialTheme.typography.labelMedium,
                        color = scheme.onSurfaceVariant,
                    )
                }
                Box(
                    Modifier
                        .height(30.dp)
                        .clip(MaterialTheme.shapes.small)
                        .background(scheme.surfaceContainerLowest)
                        .border(1.dp, scheme.outline, MaterialTheme.shapes.small)
                        .clickable(role = Role.Button) {
                            resolve(approval.id, AgentApprovalDecisionInput.AllowOnce)
                        }
                        .padding(horizontal = 10.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        stringResource(R.string.agent_allow),
                        style = MaterialTheme.typography.labelMedium,
                        color = scheme.onSurface,
                    )
                }
                Box(
                    Modifier
                        .height(30.dp)
                        .clip(MaterialTheme.shapes.small)
                        .background(scheme.primaryContainer)
                        .clickable(role = Role.Button) {
                            resolve(approval.id, AgentApprovalDecisionInput.AllowAlways)
                        }
                        .padding(horizontal = 10.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        stringResource(R.string.agent_allow_session),
                        style = MaterialTheme.typography.labelMedium,
                        color = scheme.onPrimaryContainer,
                    )
                }
            }
        } else {
            val statusColor = when (approval.disposition) {
                "allowed" -> success
                "denied" -> scheme.error
                else -> scheme.onSurfaceVariant
            }
            Text(
                stringResource(when (approval.disposition) {
                    "allowed" -> R.string.agent_approval_allowed
                    "denied" -> R.string.agent_approval_denied
                    "cancelled" -> R.string.agent_error_cancelled
                    else -> R.string.agent_error_expired
                }),
                style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                color = statusColor,
            )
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
            Modifier.heightIn(min = 32.dp).clip(MaterialTheme.shapes.small)
                .clickable(enabled = enabled, role = Role.Button) { open = true }
                .semantics { if (label != null) contentDescription = label }
                .padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (enabled) 1f else 0.38f)
            if (title != null) Text(
                title,
                Modifier.weight(1f, fill = false).widthIn(max = 210.dp),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.labelMedium,
                color = color,
            )
            Canvas(Modifier.padding(start = 3.dp).size(8.dp)) {
                val middle = Offset(size.width / 2, size.height * 0.70f)
                drawLine(color, Offset(0f, size.height * 0.30f), middle, 1.2.dp.toPx(), StrokeCap.Round)
                drawLine(color, middle, Offset(size.width, size.height * 0.30f), 1.2.dp.toPx(), StrokeCap.Round)
            }
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) { content { open = false } }
    }
}

@Composable
internal fun QuietDisclosure(title: String, expanded: Boolean, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .clip(MaterialTheme.shapes.extraSmall)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        WorkspaceIcon(
            if (expanded) WorkspaceGlyph.CHEVRON_DOWN else WorkspaceGlyph.CHEVRON_RIGHT,
            Modifier.size(13.dp),
            scheme.onSurfaceVariant,
        )
        Text(
            title,
            style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
            color = scheme.onSurfaceVariant,
        )
    }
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
