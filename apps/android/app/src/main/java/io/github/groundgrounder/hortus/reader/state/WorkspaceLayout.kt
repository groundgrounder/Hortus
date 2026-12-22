// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

internal enum class SidebarSide { LEFT, RIGHT }
internal enum class WorkspaceTool { FILES, SEARCH, TAGS, OUTLINE, BACKLINKS, CHANGES, AGENT }

internal data class ToolGroup(val tools: List<WorkspaceTool>, val active: WorkspaceTool) {
    fun without(tool: WorkspaceTool): ToolGroup? {
        val remaining = tools - tool
        return remaining.firstOrNull()?.let {
            ToolGroup(remaining, active.takeIf(remaining::contains) ?: it)
        }
    }
}

internal data class SidebarLayout(
    val groups: List<ToolGroup>,
    val visible: Boolean = true,
    val upperFraction: Float = 0.5f,
) {
    fun groupOf(tool: WorkspaceTool): Int = groups.indexOfFirst { tool in it.tools }

    fun activate(tool: WorkspaceTool): SidebarLayout = copy(
        groups = groups.map { if (tool in it.tools) it.copy(active = tool) else it },
    )

    fun merge(): SidebarLayout = if (groups.size == 2) {
        copy(groups = listOf(ToolGroup(groups.flatMap { it.tools }, groups.first().active)))
    } else {
        this
    }
}

internal data class WorkspaceLayout(
    val left: SidebarLayout = SidebarLayout(
        listOf(ToolGroup(
            listOf(WorkspaceTool.FILES, WorkspaceTool.SEARCH, WorkspaceTool.TAGS),
            WorkspaceTool.FILES,
        )),
    ),
    val right: SidebarLayout = SidebarLayout(
        groups = listOf(
            ToolGroup(listOf(WorkspaceTool.OUTLINE, WorkspaceTool.BACKLINKS), WorkspaceTool.OUTLINE),
            ToolGroup(listOf(WorkspaceTool.CHANGES, WorkspaceTool.AGENT), WorkspaceTool.AGENT),
        ),
        upperFraction = 0.36f,
    ),
) {
    operator fun get(side: SidebarSide): SidebarLayout =
        if (side == SidebarSide.LEFT) left else right

    fun update(side: SidebarSide, layout: SidebarLayout): WorkspaceLayout =
        if (side == SidebarSide.LEFT) copy(left = layout) else copy(right = layout)

    fun move(tool: WorkspaceTool, destination: SidebarSide, group: Int): WorkspaceLayout {
        val source = if (left.groupOf(tool) >= 0) SidebarSide.LEFT else SidebarSide.RIGHT
        val sourceLayout = this[source]
        val sourceIndex = sourceLayout.groupOf(tool)
        val target = this[destination]
        if (sourceIndex < 0 || group !in 0..1 || group > target.groups.size) return this
        if (source == destination && sourceIndex == group) {
            return update(source, sourceLayout.activate(tool))
        }
        if (source != destination && sourceLayout.groups.sumOf { it.tools.size } == 1) return this
        if (source == destination && group == target.groups.size &&
            sourceLayout.groups[sourceIndex].tools.size == 1
        ) return this

        val groups = sourceLayout.groups.map { it.without(tool) }
        val removed = sourceLayout.copy(groups = groups.filterNotNull())
        if (source == destination) {
            val result = groups.toMutableList()
            val groupBeforeMove = target.groups.getOrNull(group)
            val newGroup = ToolGroup(groupBeforeMove.orEmpty() + tool, tool)
            if (group == result.size) result.add(newGroup) else result[group] = newGroup
            return update(source, removed.copy(groups = result.filterNotNull(), visible = true))
        }
        val result = target.groups.toMutableList()
        val newGroup = ToolGroup(target.groups.getOrNull(group).orEmpty() + tool, tool)
        if (group == result.size) result.add(newGroup) else result[group] = newGroup
        return update(source, removed).update(destination, target.copy(groups = result, visible = true))
    }

    private fun ToolGroup?.orEmpty(): List<WorkspaceTool> = this?.tools.orEmpty()
}

internal data class DocumentPane(
    val id: Int,
    val tabs: List<String> = emptyList(),
    val active: String? = null,
) {
    fun add(path: String): DocumentPane = copy(tabs = tabs + path, active = path)

    fun remove(path: String): DocumentPane {
        val index = tabs.indexOf(path)
        val next = tabs - path
        return copy(
            tabs = next,
            active = if (path == active) next.getOrNull(index.coerceAtMost(next.lastIndex)) else active,
        )
    }
}

internal data class DocumentPanes(
    val panes: List<DocumentPane> = listOf(DocumentPane(0)),
    val focusedId: Int = 0,
    val nextId: Int = 1,
) {
    val focused: DocumentPane get() = panes.first { it.id == focusedId }

    fun open(path: String, destination: Int = focusedId): DocumentPanes {
        val existing = panes.firstOrNull { path in it.tabs }
        return if (existing != null) focus(existing.id, path) else {
            copy(
                panes = panes.map { if (it.id == destination) it.add(path) else it },
                focusedId = destination,
            )
        }
    }

    fun focus(id: Int, path: String? = null): DocumentPanes {
        val pane = panes.firstOrNull { it.id == id } ?: return this
        if (path != null && path !in pane.tabs) return this
        return copy(
            panes = panes.map { if (it.id == id) pane.copy(active = path ?: pane.active) else it },
            focusedId = id,
        )
    }

    fun close(path: String): DocumentPanes {
        val source = panes.indexOfFirst { path in it.tabs }
        if (source < 0) return this
        val result = panes.toMutableList()
        result[source] = result[source].remove(path)
        if (result.size == 1 || result[source].tabs.isNotEmpty()) return copy(panes = result)
        val removed = result.removeAt(source)
        return copy(
            panes = result,
            focusedId = if (removed.id == focusedId) {
                result[source.coerceAtMost(result.lastIndex)].id
            } else focusedId,
        )
    }

    fun move(path: String, destination: Int): DocumentPanes {
        val source = panes.firstOrNull { path in it.tabs } ?: return this
        if (panes.none { it.id == destination }) return this
        if (source.id == destination) return focus(destination, path)
        return close(path).open(path, destination)
    }

    fun split(path: String): DocumentPanes {
        val source = panes.indexOfFirst { path in it.tabs }
        if (source < 0 || panes[source].tabs.size < 2) return this
        val result = panes.toMutableList()
        result[source] = result[source].remove(path)
        result.add(source + 1, DocumentPane(nextId).add(path))
        return DocumentPanes(result, nextId, nextId + 1)
    }

    fun openBeside(path: String): DocumentPanes {
        if (panes.any { path in it.tabs }) return split(path)
        if (focused.active == null) return open(path)
        return open(path).split(path)
    }

    fun replacePaths(transform: (String) -> String): DocumentPanes = copy(
        panes = panes.map { pane ->
            pane.copy(tabs = pane.tabs.map(transform), active = pane.active?.let(transform))
        },
    )

    fun reset(): DocumentPanes = DocumentPanes(
        panes = listOf(DocumentPane(0, panes.flatMap { it.tabs }, focused.active)),
    )
}
