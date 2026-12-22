// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool

internal sealed interface WorkspaceDragItem {
    data class Tool(val tool: WorkspaceTool) : WorkspaceDragItem
    data class Tab(val path: String) : WorkspaceDragItem
}

internal sealed interface WorkspaceDrop {
    data class Group(val side: SidebarSide, val group: Int, val region: DropRegion) : WorkspaceDrop
    data class Pane(val id: Int) : WorkspaceDrop
    data object SplitRight : WorkspaceDrop
}

internal enum class DropRegion { TOGGLE, STRIP, PANEL, BOTTOM }

internal class WorkspaceDrag {
    private val targets = mutableMapOf<WorkspaceDrop, Rect>()
    var item by mutableStateOf<WorkspaceDragItem?>(null)
        private set
    var hovered by mutableStateOf<WorkspaceDrop?>(null)
        private set

    fun register(target: WorkspaceDrop, bounds: Rect) {
        targets[target] = bounds
    }

    fun unregister(target: WorkspaceDrop) {
        targets.remove(target)
    }

    fun move(item: WorkspaceDragItem, point: Offset) {
        this.item = item
        hovered = targets.entries.asSequence()
            .filter { (_, rect) -> rect.contains(point) }
            .filter { (target, _) -> (item is WorkspaceDragItem.Tool) == (target is WorkspaceDrop.Group) }
            .minByOrNull { (_, rect) -> rect.width * rect.height }?.key
    }

    fun clear() {
        item = null
        hovered = null
    }
}

@Composable
internal fun Modifier.workspaceDrag(
    drag: WorkspaceDrag,
    item: WorkspaceDragItem,
    onMenu: () -> Unit,
    onDrop: (WorkspaceDragItem, WorkspaceDrop) -> Unit,
): Modifier {
    var origin by remember { mutableStateOf(Offset.Zero) }
    val menu by rememberUpdatedState(onMenu)
    val drop by rememberUpdatedState(onDrop)
    return onGloballyPositioned { origin = it.positionInRoot() }
        .rightClick(onMenu)
        .semantics { onLongClick { menu(); true } }
        .pointerInput(drag, item) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val hold = awaitLongPressOrCancellation(down.id) ?: return@awaitEachGesture
                hold.consume()
                var dragging = false
                try {
                    while (true) {
                        val event = awaitPointerEvent()
                        val pointer = event.changes.firstOrNull { it.id == down.id } ?: break
                        pointer.consume()
                        if (!pointer.pressed) {
                            if (dragging) drag.hovered?.let { drop(item, it) } else menu()
                            break
                        }
                        if (!dragging) {
                            dragging = (pointer.position - hold.position).getDistance() > viewConfiguration.touchSlop
                        }
                        if (dragging) drag.move(item, origin + pointer.position)
                    }
                } finally {
                    drag.clear()
                }
            }
        }
}

@Composable
internal fun Modifier.workspaceDrop(drag: WorkspaceDrag, target: WorkspaceDrop): Modifier {
    DisposableEffect(drag, target) { onDispose { drag.unregister(target) } }
    return onGloballyPositioned { drag.register(target, it.boundsInRoot()) }
}

@Composable
internal fun DropOutline(color: Color, active: Boolean) {
    Canvas(Modifier.fillMaxSize()) {
        drawRect(color.copy(alpha = if (active) 0.18f else 0.08f))
        drawRect(
            color, style = Stroke(
                width = 1.5.dp.toPx(),
                pathEffect = PathEffect.dashPathEffect(floatArrayOf(6.dp.toPx(), 4.dp.toPx())),
            ),
        )
    }
}
