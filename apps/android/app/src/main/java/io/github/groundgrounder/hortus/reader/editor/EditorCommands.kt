// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

internal data class EditorSelection(val start: Int, val end: Int = start) {
    fun range() = SourceRange(minOf(start, end), maxOf(start, end))
}

internal data class EditorChange(
    val start: Int,
    val removed: String,
    val inserted: String,
    val before: EditorSelection,
    val after: EditorSelection,
)

internal class EditorHistory {
    private val undo = ArrayDeque<EditorChange>()
    private val redo = ArrayDeque<EditorChange>()
    private var lastTypingTime: Long? = null

    val canUndo: Boolean get() = undo.isNotEmpty()
    val canRedo: Boolean get() = redo.isNotEmpty()

    fun record(change: EditorChange, typingTime: Long? = null) {
        if (change.removed == change.inserted) return
        val previous = undo.lastOrNull()
        val lastTime = lastTypingTime
        val merge = previous != null && typingTime != null && lastTime != null &&
            typingTime - lastTime in 0..750 && previous.after == change.before &&
            previous.removed.isEmpty() && change.removed.isEmpty() &&
            previous.start + previous.inserted.length == change.start
        if (merge) {
            undo.removeLast()
            undo.addLast(previous.copy(inserted = previous.inserted + change.inserted, after = change.after))
        } else {
            undo.addLast(change)
            if (undo.size > 150) undo.removeFirst()
        }
        lastTypingTime = typingTime
        redo.clear()
    }

    fun undo(): EditorChange? = undo.removeLastOrNull()?.also {
        redo.addLast(it)
        stopMerging()
    }

    fun redo(): EditorChange? = redo.removeLastOrNull()?.also {
        undo.addLast(it)
        stopMerging()
    }

    fun stopMerging() { lastTypingTime = null }

    fun clear() {
        undo.clear()
        redo.clear()
        stopMerging()
    }
}

internal object EditorCommands {
    private val list = Regex("^([ \\t]*)([-*+]|[0-9]{1,9}\\.)([ \\t]+)(?:\\[([ xX])\\]([ \\t]+|$))?")

    /** Called after the native input connection inserts a single newline. */
    fun listContinuation(text: CharSequence, newline: Int): Pair<SourceRange, String>? {
        if (newline !in text.indices || text[newline] != '\n') return null
        var start = newline
        while (start > 0 && text[start - 1] !in "\r\n") start--
        val prefix = list.find(text.subSequence(start, newline)) ?: return null
        val (indent, marker, gap, task, _) = prefix.destructured
        val bodyStart = start + prefix.value.length
        if (text.subSequence(bodyStart, newline).isBlank()) {
            return SourceRange(start, newline + 1) to ""
        }
        val next = if (marker.endsWith('.')) "${marker.dropLast(1).toInt() + 1}." else marker
        return SourceRange(newline + 1, newline + 1) to
            (indent + next + gap + if (task.isNotEmpty()) "[ ] " else "")
    }

    fun matches(text: String, query: String): List<SourceRange> {
        if (query.isEmpty()) return emptyList()
        return buildList {
            var offset = 0
            while (offset <= text.length - query.length) {
                val found = text.indexOf(query, offset, ignoreCase = true)
                if (found < 0) break
                offset = found + query.length
                add(SourceRange(found, offset))
            }
        }
    }

    fun replaceAll(text: String, matches: List<SourceRange>, replacement: String): String = buildString {
        var offset = 0
        for (match in matches) {
            append(text, offset, match.start)
            append(replacement)
            offset = match.end
        }
        append(text, offset, text.length)
    }

    fun difference(before: String, after: String): Pair<SourceRange, String> {
        var start = 0
        val commonLength = minOf(before.length, after.length)
        while (start < commonLength && before[start] == after[start]) start++
        if (start > 0 && before[start - 1].isHighSurrogate()) start--
        var oldEnd = before.length
        var newEnd = after.length
        while (oldEnd > start && newEnd > start && before[oldEnd - 1] == after[newEnd - 1]) {
            oldEnd--
            newEnd--
        }
        if (before.getOrNull(oldEnd)?.isLowSurrogate() == true ||
            after.getOrNull(newEnd)?.isLowSurrogate() == true
        ) {
            oldEnd++
            newEnd++
        }
        return SourceRange(start, oldEnd) to after.substring(start, newEnd)
    }
}
