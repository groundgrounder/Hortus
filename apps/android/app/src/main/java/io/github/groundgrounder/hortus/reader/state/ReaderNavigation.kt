// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.reader.model.ReaderAnchor
import io.github.groundgrounder.hortus.reader.model.ScrollTarget
import java.util.concurrent.atomic.AtomicLong

internal data class NavigationDestination(val path: String, val heading: String?)

/**
 * 管理笔记浏览历史栈、滚动锚点与标题/源码偏移跳转计算。
 */
internal class ReaderNavigation {
    private val stack = ArrayList<NavigationDestination>()
    private val anchors = HashMap<String, ReaderAnchor>()
    private val requestSequence = AtomicLong(1L)

    var pendingScroll: Pair<String, Int>? = null
    var lastVisibleBlockId: Long? = null
        private set
    var lastVisibleOffsetPx: Int = 0
        private set
    var lastVisibleSourceOffset: Int? = null
        private set
    var lastVisibleLineOffsetPx: Int? = null
        private set
    var lastVisiblePath: String? = null
        private set

    fun nextRequestId(): Long = requestSequence.incrementAndGet()

    fun clearPending() {
        pendingScroll = null
    }

    fun resetForVault() {
        stack.clear()
        anchors.clear()
        pendingScroll = null
    }

    fun canPop(): Boolean = stack.size > 1

    fun recordVisit(path: String, heading: String?, push: Boolean) {
        val destination = NavigationDestination(path, heading)
        when {
            push || stack.isEmpty() -> stack.add(destination)
            else -> stack[stack.lastIndex] = destination
        }
    }

    fun popPrevious(currentContent: NoteContent?): NavigationDestination? {
        if (stack.size <= 1) return null
        if (currentContent != null) {
            lastVisibleBlockId?.let {
                anchors[currentContent.path] = ReaderAnchor(
                    blockId = it,
                    offsetPx = lastVisibleOffsetPx,
                    sourceOffset = lastVisibleSourceOffset,
                    lineOffsetPx = lastVisibleLineOffsetPx,
                )
            }
        }
        stack.removeAt(stack.lastIndex)
        return stack.last()
    }

    fun updateAnchor(
        path: String?,
        blockId: Long,
        offsetPx: Int,
        focused: Boolean = true,
        sourceOffset: Int? = null,
        lineOffsetPx: Int? = null,
    ) {
        if (focused) {
            lastVisibleBlockId = blockId
            lastVisibleOffsetPx = offsetPx
            lastVisibleSourceOffset = sourceOffset
            lastVisibleLineOffsetPx = lineOffsetPx
            lastVisiblePath = path
        }
        if (path != null) {
            anchors[path] = ReaderAnchor(
                blockId = blockId,
                offsetPx = offsetPx,
                sourceOffset = sourceOffset,
                lineOffsetPx = lineOffsetPx,
            )
        }
    }

    fun restoreTarget(content: NoteContent): ScrollTarget? {
        val anchor = anchors[content.path] ?: return null
        return resolveAnchorTarget(content, anchor)
    }

    fun resolveOpenTarget(content: NoteContent, heading: String?, restoreAnchor: Boolean): ScrollTarget? {
        val pending = pendingScroll
        if (pending != null && pending.first == content.path) {
            pendingScroll = null
            return sourceOffsetTarget(content, pending.second)
                ?: scrollTargetFor(content, heading, restoreAnchor)
        }
        return scrollTargetFor(content, heading, restoreAnchor)
    }

    fun scrollTargetFor(content: NoteContent, heading: String?, restoreAnchor: Boolean): ScrollTarget? {
        // Explicit heading navigation always takes precedence over any historical scroll anchor.
        if (heading != null) {
            headingTarget(content, heading)?.let { return it }
        }
        val anchor = if (restoreAnchor) anchors[content.path] else null
        if (anchor != null) {
            resolveAnchorTarget(content, anchor)?.let { return it }
        }
        return null
    }

    private fun resolveAnchorTarget(content: NoteContent, anchor: ReaderAnchor): ScrollTarget? {
        val sourceOffset = anchor.sourceOffset?.coerceIn(0, content.sourceText.length)
        if (sourceOffset != null) {
            val matchedIndex = content.items.indexOfFirst { item ->
                sourceOffset >= item.sourceStart && sourceOffset < item.sourceStart + item.sourceLength
            }
            if (matchedIndex >= 0) {
                return ScrollTarget(
                    itemIndex = matchedIndex,
                    offsetPx = (anchor.lineOffsetPx ?: anchor.offsetPx).coerceAtLeast(0),
                    sourceAnchor = sourceOffset,
                    requestId = nextRequestId(),
                )
            }
        }
        val index = itemIndexForBlock(content, anchor.blockId) ?: return null
        val fallbackOffset = sourceOffset ?: content.items.getOrNull(index)?.sourceStart
        return ScrollTarget(
            itemIndex = index,
            offsetPx = anchor.offsetPx.coerceAtLeast(0),
            sourceAnchor = fallbackOffset,
            requestId = nextRequestId(),
        )
    }

    fun headingTarget(content: NoteContent, heading: String): ScrollTarget? {
        val normalized = heading.trim()
        if (normalized.isEmpty()) return null
        val match = content.outline.headings.firstOrNull {
            it.title.trim().equals(normalized, ignoreCase = true) ||
                slug(it.title) == slug(normalized)
        } ?: return null
        val start = match.start.toInt().coerceIn(0, content.sourceText.length)
        val block = content.model.blocks.firstOrNull {
            start in it.sourceStart until (it.sourceStart + it.sourceLength)
        } ?: content.model.blocks.firstOrNull { it.sourceStart >= start }
            ?: return null
        val index = itemIndexForBlock(content, block.id) ?: return null
        return ScrollTarget(index, 0, sourceAnchor = start, requestId = nextRequestId())
    }

    fun sourceLineTarget(content: NoteContent, lines: SourceLines): ScrollTarget? {
        val offsets = lines.offsets(content.sourceText)
        val clampedStart = offsets.first.coerceIn(0, content.sourceText.length)
        val index = content.items.indexOfFirst { item ->
            item.sourceStart + item.sourceLength > clampedStart
        }.takeIf { it >= 0 } ?: content.items.lastIndex.takeIf { it >= 0 } ?: 0
        return ScrollTarget(
            itemIndex = index,
            offsetPx = 0,
            highlightSource = offsets,
            sourceAnchor = clampedStart,
            requestId = nextRequestId(),
        )
    }

    fun removePaths(paths: Set<String>) {
        stack.removeAll { it.path in paths }
        anchors.keys.removeAll(paths)
        if (lastVisiblePath in paths) lastVisiblePath = null
    }

    fun renamePaths(transform: (String) -> String) {
        stack.replaceAll { it.copy(path = transform(it.path)) }
        val movedAnchors = anchors.mapKeys { transform(it.key) }
        anchors.clear()
        anchors.putAll(movedAnchors)
        lastVisiblePath = lastVisiblePath?.let(transform)
    }

    fun sourceOffsetTarget(content: NoteContent, offset: Int): ScrollTarget? {
        val clampedOffset = offset.coerceIn(0, content.sourceText.length)
        content.items.forEachIndexed { index, item ->
            if (clampedOffset >= item.sourceStart && clampedOffset < item.sourceStart + item.sourceLength) {
                return ScrollTarget(index, 0, sourceAnchor = clampedOffset, requestId = nextRequestId())
            }
        }
        val heading = content.outline.headings.lastOrNull { it.start.toInt() <= clampedOffset }
        if (heading != null) {
            val block = content.model.blocks.firstOrNull {
                heading.start.toInt() >= it.sourceStart &&
                    heading.start.toInt() < it.sourceStart + it.sourceLength
            }
            if (block != null) {
                val index = itemIndexForBlock(content, block.id)
                if (index != null) {
                    return ScrollTarget(index, 0, sourceAnchor = clampedOffset, requestId = nextRequestId())
                }
            }
        }
        val fallbackIndex = if (content.items.isEmpty()) 0 else {
            content.items.indexOfLast { it.sourceStart <= clampedOffset }.coerceAtLeast(0)
        }
        return ScrollTarget(fallbackIndex, 0, sourceAnchor = clampedOffset, requestId = nextRequestId())
    }

    private fun itemIndexForBlock(content: NoteContent, blockId: Long): Int? {
        val index = content.items.indexOfFirst { it.blockId == blockId }
        return index.takeIf { it >= 0 }
    }

    private fun slug(value: String): String = value.trim().lowercase().replace(' ', '-')
}
