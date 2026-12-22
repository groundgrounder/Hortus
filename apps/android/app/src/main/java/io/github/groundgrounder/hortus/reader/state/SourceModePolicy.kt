// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import io.github.groundgrounder.hortus.core.model.NoteContent

internal fun isMarkdownSourceToggleable(content: NoteContent?): Boolean =
    content != null && !content.isMmd && !content.isPlainText

internal fun usesReadOnlySourceView(
    editing: Boolean,
    content: NoteContent?,
    sourceModeByPath: Map<String, Boolean>,
): Boolean = !editing && content != null && !content.isMmd && !content.isPlainText &&
    sourceModeByPath[content.path] == true

/**
 * 阅读/编辑（`editing`）与渲染/源码（`sourceModeByPath`）两个完全正交的视图状态机。
 * 源码模式按笔记路径独立记忆；`.mmd` 与 7 种伴随纯文本文件始终是源码视图，不可切换。
 */
internal data class ViewModeState(
    val editing: Boolean = false,
    val sourceModeByPath: Map<String, Boolean> = emptyMap(),
) {
    fun isSourceMode(path: String?, isMarkdown: Boolean): Boolean = when {
        path == null -> false
        !isMarkdown -> true
        else -> sourceModeByPath[path] == true
    }

    fun toggleSourceMode(path: String?, isMarkdown: Boolean): ViewModeState {
        if (path == null || !isMarkdown) return this
        val next = sourceModeByPath[path] != true
        return copy(sourceModeByPath = sourceModeByPath + (path to next))
    }

    fun toggleEditing(): ViewModeState = copy(editing = !editing)

    fun setEditing(active: Boolean): ViewModeState = copy(editing = active)

    fun usesReadOnlySource(path: String?, isMarkdown: Boolean): Boolean =
        !editing && path != null && isMarkdown && sourceModeByPath[path] == true

    fun renamePaths(transform: (String) -> String): ViewModeState {
        if (sourceModeByPath.isEmpty()) return this
        return copy(sourceModeByPath = sourceModeByPath.mapKeys { (path, _) -> transform(path) })
    }

    fun removePaths(paths: Set<String>): ViewModeState {
        if (paths.isEmpty() || sourceModeByPath.isEmpty()) return this
        return copy(sourceModeByPath = sourceModeByPath - paths)
    }
}
