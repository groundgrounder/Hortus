// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.DebugProbes.debugPaneWidth
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.model.KnowledgeState
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.state.DocumentPane
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.state.SidebarLayout
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool

private val TopRowHeight = 44.dp
private val MinimumPaneWidth = 260.dp
private val MinimumSidebarWidth = 150.dp
private val MinimumGroupHeight = 110.dp
private val MinimumFocusedGroupHeight = 240.dp
private val GroupHandleHeight = 7.dp

internal data class SidebarSplitPlan(
    val showUpper: Boolean,
    val showLower: Boolean,
    val upperHeightDp: Float,
    val lowerHeightDp: Float,
    val showHandle: Boolean,
)

/**
 * 计算平板侧栏上下分组的高度分配：
 * 软键盘不可见或无聚焦组时严格按比例分配；
 * 软键盘可见且某组持有输入焦点时，保底聚焦组可用高度，剩余不足时临时折叠非聚焦组。
 */
internal fun computeSidebarSplitPlan(
    groupCount: Int,
    totalHeightDp: Float,
    handleHeightDp: Float,
    minGroupHeightDp: Float,
    minFocusedHeightDp: Float,
    requestedUpperFraction: Float,
    imeVisible: Boolean,
    focusedGroupIndex: Int?,
): SidebarSplitPlan {
    val safeTotal = totalHeightDp.coerceAtLeast(0f)
    if (groupCount <= 1) {
        return SidebarSplitPlan(
            showUpper = true,
            showLower = false,
            upperHeightDp = safeTotal,
            lowerHeightDp = 0f,
            showHandle = false,
        )
    }
    val safeHandle = handleHeightDp.coerceAtLeast(0f)
    val available = (safeTotal - safeHandle).coerceAtLeast(0f)
    val clampedFraction = requestedUpperFraction.coerceIn(0f, 1f)
    if (imeVisible && focusedGroupIndex != null && focusedGroupIndex in 0..1) {
        val targetFocused = minFocusedHeightDp.coerceAtLeast(minGroupHeightDp)
        if (available - targetFocused >= minGroupHeightDp) {
            val rawUpper = (available * clampedFraction).coerceIn(minGroupHeightDp, available - minGroupHeightDp)
            val upper = if (focusedGroupIndex == 0) {
                rawUpper.coerceAtLeast(targetFocused)
            } else {
                rawUpper.coerceAtMost(available - targetFocused)
            }
            return SidebarSplitPlan(
                showUpper = true,
                showLower = true,
                upperHeightDp = upper,
                lowerHeightDp = (available - upper).coerceAtLeast(0f),
                showHandle = true,
            )
        }
        return if (focusedGroupIndex == 0) {
            SidebarSplitPlan(
                showUpper = true,
                showLower = false,
                upperHeightDp = safeTotal,
                lowerHeightDp = 0f,
                showHandle = false,
            )
        } else {
            SidebarSplitPlan(
                showUpper = false,
                showLower = true,
                upperHeightDp = 0f,
                lowerHeightDp = safeTotal,
                showHandle = false,
            )
        }
    }
    if (safeTotal >= minGroupHeightDp * 2f + safeHandle) {
        val upper = (available * clampedFraction).coerceIn(minGroupHeightDp, available - minGroupHeightDp)
        return SidebarSplitPlan(
            showUpper = true,
            showLower = true,
            upperHeightDp = upper,
            lowerHeightDp = (available - upper).coerceAtLeast(0f),
            showHandle = true,
        )
    }
    return SidebarSplitPlan(
        showUpper = true,
        showLower = false,
        upperHeightDp = safeTotal,
        lowerHeightDp = 0f,
        showHandle = false,
    )
}

@Composable
internal fun TabletWorkspace(
    viewModel: ReaderViewModel,
    state: ReaderUiState,
    knowledge: KnowledgeState,
    edit: EditState,
    dark: Boolean,
    onToggleEdit: () -> Unit,
    onPickFolder: () -> Unit,
    onFileRequest: (FileRequest) -> Unit,
    detail: @Composable (ReaderUiState, Boolean, Modifier) -> Unit,
) {
    val layout by viewModel.workspaceLayout.collectAsStateWithLifecycle()
    val documents by viewModel.documentPanes.collectAsStateWithLifecycle()
    val contents by viewModel.paneContents.collectAsStateWithLifecycle()
    val drag = remember { WorkspaceDrag() }
    val scheme = MaterialTheme.colorScheme
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val maxPanes = ((maxWidth.value + 1) / (MinimumPaneWidth.value + 1)).toInt().coerceAtLeast(1)
        val panes = if (state.content?.externalPreview == true) listOf(documents.focused) else {
            val focusIndex = documents.panes.indexOf(documents.focused)
            val start = (focusIndex - maxPanes + 1).coerceAtLeast(0)
            documents.panes.drop(start).take(maxPanes)
        }
        val available = (maxWidth - MinimumPaneWidth * panes.size - (panes.size + 1).dp).coerceAtLeast(0.dp)
        val leftVisible = layout.left.visible && available >= MinimumSidebarWidth
        val rightVisible = layout.right.visible && available >= MinimumSidebarWidth * if (leftVisible) 2 else 1
        val leftWidth = if (!leftVisible) 0.dp else {
            (available - if (rightVisible) MinimumSidebarWidth else 0.dp).coerceAtMost(268.dp)
        }
        val rightWidth = if (!rightVisible) 0.dp else (available - leftWidth).coerceAtMost(336.dp)
        val canSplit = documents.panes.size < maxPanes && state.content?.externalPreview != true
        LaunchedEffect(leftVisible) { if (!leftVisible) DebugProbes.clearSidePaneWidth() }
        val onDrop: (WorkspaceDragItem, WorkspaceDrop) -> Unit = { item, target ->
            when {
                item is WorkspaceDragItem.Tool && target is WorkspaceDrop.Group ->
                    viewModel.moveTool(item.tool, target.side, target.group)
                item is WorkspaceDragItem.Tab && target is WorkspaceDrop.Pane ->
                    viewModel.moveTab(item.path, target.id)
                item is WorkspaceDragItem.Tab && target == WorkspaceDrop.SplitRight && canSplit ->
                    viewModel.splitTab(item.path)
            }
        }
        val sideToggle: @Composable (SidebarSide) -> Unit = { side ->
            val left = side == SidebarSide.LEFT
            val visible = if (left) leftVisible else rightVisible
            val label = if (left) {
                if (visible) R.string.workspace_hide_left else R.string.workspace_show_left
            } else if (visible) R.string.workspace_hide_right else R.string.workspace_show_right
            WorkspaceButton(
                if (left) WorkspaceGlyph.LEFT else WorkspaceGlyph.RIGHT,
                label,
                Modifier.workspaceDrop(drag, WorkspaceDrop.Group(side, 0, DropRegion.TOGGLE)),
            ) { viewModel.toggleSidebar(side) }
        }
        Row(Modifier.fillMaxSize().background(scheme.surfaceContainerLow)) {
            if (leftVisible) {
                TabletSidebar(
                    viewModel = viewModel,
                    side = SidebarSide.LEFT,
                    layout = layout.left,
                    state = state,
                    knowledge = knowledge,
                    dark = dark,
                    drag = drag,
                    onDrop = onDrop,
                    onFileRequest = onFileRequest,
                    onOpenBeside = if (canSplit) ({ viewModel.openInNewPane(it) }) else null,
                    onSwitchFolder = onPickFolder,
                    modifier = Modifier.width(leftWidth).debugPaneWidth(isSide = true),
                    seamToggle = { sideToggle(SidebarSide.LEFT) },
                    outerEdgeAction = null,
                )
                VerticalDivider(color = scheme.outlineVariant)
            }
            Row(Modifier.weight(1f).fillMaxHeight().debugPaneWidth(isSide = false)) {
                panes.forEachIndexed { index, pane ->
                    key(pane.id) {
                        if (index > 0) VerticalDivider(color = scheme.outlineVariant)
                        val focused = documents.focusedId == pane.id
                        val shown = if (focused) state else state.copy(
                            content = pane.active?.let(contents::get),
                            loading = false,
                            scrollTarget = null,
                        )
                        Column(
                            Modifier.weight(1f).fillMaxHeight().background(scheme.surfaceContainerLowest)
                                .workspaceDrop(drag, WorkspaceDrop.Pane(pane.id)),
                        ) {
                            Row(
                                Modifier.fillMaxWidth()
                                    .background(if (focused) scheme.surfaceContainerLowest else scheme.surfaceContainerLow)
                                    .statusBarsPadding().height(TopRowHeight).padding(horizontal = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(3.dp),
                            ) {
                                if (index == 0 && !leftVisible) {
                                    sideToggle(SidebarSide.LEFT)
                                }
                                if (index == 0) {
                                    WorkspaceEditorButton(viewModel, state, edit, onToggleEdit, sourceOnly = true)
                                }
                                Row(
                                    Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(horizontal = 3.dp),
                                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    if (state.content?.externalPreview == true) {
                                        Text(state.content.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    } else pane.tabs.forEach { path ->
                                        key(path) {
                                            DocumentTab(
                                                viewModel, pane, path, focused, documents.panes,
                                                canSplit, drag, onDrop,
                                            )
                                        }
                                    }
                                }
                                if (index == panes.lastIndex) {
                                    WorkspaceEditorButton(viewModel, state, edit, onToggleEdit, sourceOnly = false)
                                }
                                if (index == panes.lastIndex && !rightVisible) {
                                    sideToggle(SidebarSide.RIGHT)
                                    WorkspaceMore(viewModel, state, onPickFolder)
                                }
                            }
                            HorizontalDivider(color = scheme.outlineVariant)
                            val focusOnTouch = if (focused) Modifier else Modifier.pointerInput(pane.id) {
                                awaitPointerEventScope {
                                    while (true) {
                                        val event = awaitPointerEvent(PointerEventPass.Initial)
                                        if (event.type == PointerEventType.Press) viewModel.focusPane(pane.id)
                                    }
                                }
                            }
                            Box(
                                Modifier.weight(1f).fillMaxWidth().navigationBarsPadding().then(focusOnTouch),
                            ) {
                                detail(shown, focused, Modifier.fillMaxSize())
                                if (index == panes.lastIndex && canSplit && drag.item is WorkspaceDragItem.Tab) {
                                    val target = WorkspaceDrop.SplitRight
                                    Box(
                                        Modifier.align(Alignment.CenterEnd).fillMaxHeight().fillMaxWidth(0.25f)
                                            .workspaceDrop(drag, target),
                                    ) {
                                        DropOutline(scheme.primary, drag.hovered == target)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if (rightVisible) {
                VerticalDivider(color = scheme.outlineVariant)
                TabletSidebar(
                    viewModel = viewModel,
                    side = SidebarSide.RIGHT,
                    layout = layout.right,
                    state = state,
                    knowledge = knowledge,
                    dark = dark,
                    drag = drag,
                    onDrop = onDrop,
                    onFileRequest = onFileRequest,
                    onOpenBeside = if (canSplit) ({ viewModel.openInNewPane(it) }) else null,
                    onSwitchFolder = onPickFolder,
                    modifier = Modifier.width(rightWidth),
                    seamToggle = { sideToggle(SidebarSide.RIGHT) },
                    outerEdgeAction = { WorkspaceMore(viewModel, state, onPickFolder) },
                )
            }
        }
    }
}

@Composable
private fun TabletSidebar(
    viewModel: ReaderViewModel,
    side: SidebarSide,
    layout: SidebarLayout,
    state: ReaderUiState,
    knowledge: KnowledgeState,
    dark: Boolean,
    drag: WorkspaceDrag,
    onDrop: (WorkspaceDragItem, WorkspaceDrop) -> Unit,
    onFileRequest: (FileRequest) -> Unit,
    onOpenBeside: ((String) -> Unit)?,
    onSwitchFolder: (() -> Unit)?,
    modifier: Modifier,
    seamToggle: @Composable RowScope.() -> Unit,
    outerEdgeAction: (@Composable RowScope.() -> Unit)?,
) {
    val scheme = MaterialTheme.colorScheme
    Column(modifier.fillMaxHeight().background(scheme.surfaceContainerLow)) {
        Row(
            Modifier.fillMaxWidth().statusBarsPadding().height(TopRowHeight).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            if (side == SidebarSide.RIGHT) {
                // 内缝镜像对称：右栏开关停靠在右栏最左，紧贴正文右缝。
                seamToggle()
                Spacer(Modifier.weight(1f))
            }
            Row(
                Modifier
                    .then(if (side == SidebarSide.LEFT) Modifier.weight(1f) else Modifier)
                    .horizontalScroll(rememberScrollState()),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                layout.groups.forEachIndexed { index, group ->
                    if (index > 0) {
                        VerticalDivider(
                            Modifier.padding(horizontal = 4.dp).height(16.dp),
                            color = scheme.outline,
                        )
                    }
                    Row(
                        Modifier.workspaceDrop(drag, WorkspaceDrop.Group(side, index, DropRegion.STRIP)),
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        group.tools.forEach { tool ->
                            key(tool) {
                                ToolSlot(viewModel, tool, side, layout, group.active == tool, drag, onDrop)
                            }
                        }
                    }
                }
            }
            if (side == SidebarSide.LEFT) {
                // 内缝镜像对称：左栏开关停靠在左栏最右，紧贴正文左缝。
                seamToggle()
            } else if (outerEdgeAction != null) {
                outerEdgeAction()
            }
        }
        HorizontalDivider(color = scheme.outlineVariant)
        val density = LocalDensity.current
        val imeVisible = WindowInsets.ime.getBottom(density) > 0
        var focusedGroup by remember { mutableStateOf<Int?>(null) }
        LaunchedEffect(imeVisible) {
            if (!imeVisible) focusedGroup = null
        }
        BoxWithConstraints(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime)),
        ) {
            val available = (maxHeight - GroupHandleHeight).coerceAtLeast(0.dp)
            val pixels = with(density) { available.toPx() }
            var fraction by remember(layout.upperFraction, pixels) { mutableFloatStateOf(layout.upperFraction) }
            val plan = computeSidebarSplitPlan(
                groupCount = layout.groups.size,
                totalHeightDp = maxHeight.value,
                handleHeightDp = GroupHandleHeight.value,
                minGroupHeightDp = MinimumGroupHeight.value,
                minFocusedHeightDp = MinimumFocusedGroupHeight.value,
                requestedUpperFraction = fraction,
                imeVisible = imeVisible,
                focusedGroupIndex = focusedGroup,
            )
            Column(Modifier.fillMaxSize()) {
                if (plan.showUpper) {
                    val index = 0
                    val group = layout.groups[index]
                    key(index) {
                        Box(
                            (if (plan.showLower) Modifier.height(plan.upperHeightDp.dp) else Modifier.weight(1f))
                                .fillMaxWidth()
                                .onFocusChanged { focusState ->
                                    if (focusState.hasFocus) focusedGroup = index
                                    else if (focusedGroup == index) focusedGroup = null
                                }
                                .workspaceDrop(drag, WorkspaceDrop.Group(side, index, DropRegion.PANEL)),
                        ) {
                            key(group.active) {
                                WorkspacePanel(
                                    group.active, viewModel, state, knowledge, dark, onFileRequest,
                                    onOpen = { viewModel.openNote(it) },
                                    onOpenBeside = onOpenBeside,
                                    onSwitchFolder = onSwitchFolder,
                                )
                            }
                        }
                    }
                }
                if (plan.showHandle) {
                    val dragHandle = rememberDraggableState { delta ->
                        if (pixels > 0f && available.value > 0f) {
                            val minimum = (MinimumGroupHeight.value / available.value).coerceIn(0f, 0.5f)
                            fraction = (fraction + delta / pixels).coerceIn(minimum, 1f - minimum)
                        }
                    }
                    Box(
                        Modifier.fillMaxWidth().height(GroupHandleHeight).draggable(
                            state = dragHandle, orientation = Orientation.Vertical,
                            onDragStopped = { viewModel.resizeSidebar(side, fraction) },
                        ),
                        contentAlignment = Alignment.Center,
                    ) { HorizontalDivider(color = scheme.outlineVariant) }
                }
                if (plan.showLower && layout.groups.size > 1) {
                    val index = 1
                    val group = layout.groups[index]
                    key(index) {
                        Box(
                            Modifier
                                .weight(1f)
                                .fillMaxWidth()
                                .onFocusChanged { focusState ->
                                    if (focusState.hasFocus) focusedGroup = index
                                    else if (focusedGroup == index) focusedGroup = null
                                }
                                .workspaceDrop(drag, WorkspaceDrop.Group(side, index, DropRegion.PANEL)),
                        ) {
                            key(group.active) {
                                WorkspacePanel(
                                    group.active, viewModel, state, knowledge, dark, onFileRequest,
                                    onOpen = { viewModel.openNote(it) },
                                    onOpenBeside = onOpenBeside,
                                    onSwitchFolder = onSwitchFolder,
                                )
                            }
                        }
                    }
                }
            }
            if (drag.item is WorkspaceDragItem.Tool) {
                val target = WorkspaceDrop.Group(side, 1, DropRegion.BOTTOM)
                Box(
                    Modifier.align(Alignment.BottomCenter).padding(8.dp).fillMaxWidth().height(38.dp)
                        .workspaceDrop(drag, target),
                    contentAlignment = Alignment.Center,
                ) {
                    DropOutline(scheme.primary, drag.hovered == target)
                    Text(stringResource(R.string.workspace_drop_below), style = MaterialTheme.typography.labelMedium)
                }
            }
        }
    }
}

@Composable
private fun ToolSlot(
    viewModel: ReaderViewModel,
    tool: WorkspaceTool,
    side: SidebarSide,
    layout: SidebarLayout,
    active: Boolean,
    drag: WorkspaceDrag,
    onDrop: (WorkspaceDragItem, WorkspaceDrop) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val label = stringResource(tool.label)
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    val group = layout.groupOf(tool)
    val shape = RoundedCornerShape(8.dp)
    val bg = when {
        !active -> Color.Transparent
        dark -> scheme.surfaceContainerHigh
        else -> scheme.surfaceContainerLowest
    }
    val borderMod = if (active && !dark) {
        Modifier.border(1.dp, scheme.outlineVariant, shape)
    } else Modifier
    Box {
        Box(
            Modifier.size(32.dp).clip(shape)
                .background(bg)
                .then(borderMod)
                .workspaceDrag(drag, WorkspaceDragItem.Tool(tool), { menu = true }, onDrop)
                .semantics { contentDescription = label; selected = active }
                .clickable(role = Role.Button) { viewModel.activateTool(side, tool) },
            contentAlignment = Alignment.Center,
        ) {
            WorkspaceIcon(
                tool.glyph, Modifier.size(18.dp),
                if (active) scheme.primary else scheme.onSurfaceVariant,
            )
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.workspace_split_tool, label)) },
                enabled = group == 0 && (layout.groups.size == 2 || layout.groups[group].tools.size > 1),
                onClick = { menu = false; viewModel.moveTool(tool, side, 1) },
            )
            WorkspaceMenuItem(R.string.workspace_merge, enabled = layout.groups.size == 2) {
                menu = false
                viewModel.mergeSidebar(side)
            }
            val other = if (side == SidebarSide.LEFT) SidebarSide.RIGHT else SidebarSide.LEFT
            WorkspaceMenuItem(
                if (other == SidebarSide.LEFT) R.string.workspace_move_left else R.string.workspace_move_right,
                enabled = layout.groups.sumOf { it.tools.size } > 1,
            ) {
                menu = false
                viewModel.moveTool(tool, other, 0)
            }
        }
    }
}

@Composable
private fun DocumentTab(
    viewModel: ReaderViewModel,
    pane: DocumentPane,
    path: String,
    focused: Boolean,
    panes: List<DocumentPane>,
    canSplit: Boolean,
    drag: WorkspaceDrag,
    onDrop: (WorkspaceDragItem, WorkspaceDrop) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val active = pane.active == path
    val scheme = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(8.dp)
    val selectedTab = active && focused
    Box {
        Row(
            Modifier.height(30.dp).widthIn(max = 196.dp).clip(shape)
                .then(
                    if (selectedTab) {
                        Modifier
                            .background(scheme.surfaceContainerLow)
                            .border(1.dp, scheme.outlineVariant, shape)
                    } else Modifier,
                )
                .drawBehind {
                    if (selectedTab && panes.size > 1) {
                        val y = size.height - 1.dp.toPx()
                        drawLine(scheme.primary, Offset(10.dp.toPx(), y), Offset(size.width - 10.dp.toPx(), y), 2.dp.toPx())
                    }
                }
                .workspaceDrag(drag, WorkspaceDragItem.Tab(path), { menu = true }, onDrop)
                .semantics { selected = active }
                .clickable { viewModel.openNote(path) }
                .padding(start = 11.dp, end = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Text(
                path.substringAfterLast('/'),
                modifier = Modifier.weight(1f, fill = false),
                style = MaterialTheme.typography.labelMedium,
                color = if (selectedTab) scheme.onSurface else scheme.onSurfaceVariant,
                fontWeight = FontWeight.Medium,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.workspace_close_tab, Modifier.size(18.dp)) {
                viewModel.closeTab(path)
            }
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            WorkspaceMenuItem(R.string.workspace_split_right, enabled = canSplit && pane.tabs.size > 1) {
                menu = false
                viewModel.splitTab(path)
            }
            panes.forEachIndexed { index, destination ->
                if (destination.id != pane.id) {
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.workspace_move_pane, index + 1)) },
                        onClick = { menu = false; viewModel.moveTab(path, destination.id) },
                    )
                }
            }
            WorkspaceMenuItem(R.string.workspace_close_tab) { menu = false; viewModel.closeTab(path) }
        }
    }
}
