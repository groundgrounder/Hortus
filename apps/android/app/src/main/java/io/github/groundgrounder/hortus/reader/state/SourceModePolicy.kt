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
