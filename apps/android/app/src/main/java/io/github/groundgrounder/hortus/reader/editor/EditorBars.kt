// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.MarkdownFormatAction
import io.github.groundgrounder.hortus.core.MarkdownFormatContext
import io.github.groundgrounder.hortus.core.markdownFormatContext
import io.github.groundgrounder.hortus.reader.ui.WorkspaceButton
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.ui.HortusCompactTextField
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private enum class FormatTool(
    val action: MarkdownFormatAction,
    val title: Int,
    val icon: WorkspaceGlyph,
    val block: Boolean = false,
    val separatorAfter: Boolean = false,
    val active: (MarkdownFormatContext) -> Boolean = { false },
) {
    HEADING(MarkdownFormatAction.HEADING2, R.string.editor_heading, WorkspaceGlyph.FMT_H2, block = true, active = { it.headingLevel.toInt() == 2 }),
    BOLD(MarkdownFormatAction.BOLD, R.string.editor_bold, WorkspaceGlyph.FMT_BOLD, active = { it.bold }),
    ITALIC(MarkdownFormatAction.ITALIC, R.string.editor_italic, WorkspaceGlyph.FMT_ITALIC, active = { it.italic }),
    CODE(MarkdownFormatAction.INLINE_CODE, R.string.editor_code, WorkspaceGlyph.FMT_CODE, active = { it.inlineCode }),
    WIKI(MarkdownFormatAction.WIKILINK, R.string.editor_wikilink, WorkspaceGlyph.FMT_WIKILINK, separatorAfter = true, active = { it.wikilink }),
    LIST(MarkdownFormatAction.UNORDERED_LIST, R.string.editor_list, WorkspaceGlyph.FMT_LIST, block = true, active = { it.unorderedList }),
    TASK(MarkdownFormatAction.TASK_LIST, R.string.editor_task, WorkspaceGlyph.FMT_TASK, block = true, active = { it.taskList }),
    QUOTE(MarkdownFormatAction.BLOCKQUOTE, R.string.editor_quote, WorkspaceGlyph.FMT_QUOTE, block = true, active = { it.blockquote }),
    TABLE(MarkdownFormatAction.TABLE, R.string.editor_table, WorkspaceGlyph.FMT_TABLE, block = true, active = { it.table }),
    MATH(MarkdownFormatAction.INLINE_MATH, R.string.editor_math, WorkspaceGlyph.FMT_MATH, separatorAfter = true, active = { it.inlineMath }),
}

@Composable
internal fun EditorFormatBar(
    markdown: Boolean,
    sourceMode: Boolean,
    value: TextFieldValue,
    editable: Boolean,
    canUndo: Boolean,
    canRedo: Boolean,
    searchOpen: Boolean,
    saving: Boolean,
    dirty: Boolean,
    format: (MarkdownFormatAction) -> Unit,
    undo: () -> Unit,
    redo: () -> Unit,
    find: () -> Unit,
) {
    var context by remember { mutableStateOf<MarkdownFormatContext?>(null) }
    LaunchedEffect(markdown, value.text, value.selection, value.composition) {
        if (!markdown || value.composition != null) {
            if (!markdown) context = null
            return@LaunchedEffect
        }
        context = withContext(Dispatchers.Default) {
            val window = EditorHeavyDocPolicy.sliceFormatContextWindow(
                text = value.text,
                selectionStart = value.selection.min,
                selectionEnd = value.selection.max,
            ) ?: return@withContext null
            markdownFormatContext(window.text, window.selStart.toULong(), window.selEnd.toULong())
        }
    }
    val scheme = MaterialTheme.colorScheme
    HorizontalDivider(color = scheme.outlineVariant)
    Row(
        Modifier
            .fillMaxWidth()
            .height(44.dp)
            .background(scheme.surfaceContainerLow)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier
                .weight(1f)
                .horizontalScroll(rememberScrollState()),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            if (markdown) FormatTool.entries.forEach { tool ->
                val active = context?.let(tool.active) == true
                val opensExistingTable = tool == FormatTool.TABLE && context?.table == true && !sourceMode
                val enabled = editable && context?.formattingDisabled != true &&
                    (!tool.block || context?.blockFormattingDisabled != true || opensExistingTable)
                WorkspaceButton(
                    glyph = tool.icon,
                    label = tool.title,
                    enabled = enabled,
                    active = active,
                    iconSize = 16.dp,
                ) { format(tool.action) }
                if (tool.separatorAfter) {
                    VerticalDivider(
                        Modifier.height(16.dp).padding(horizontal = 4.dp),
                        color = scheme.outline,
                    )
                }
            }
            WorkspaceButton(WorkspaceGlyph.UNDO, R.string.editor_undo, enabled = canUndo, iconSize = 16.dp, onClick = undo)
            WorkspaceButton(WorkspaceGlyph.REDO, R.string.editor_redo, enabled = canRedo, iconSize = 16.dp, onClick = redo)
        }
        if (saving || dirty) {
            Text(
                stringResource(if (saving) R.string.editor_saving else R.string.editor_unsaved),
                Modifier.padding(horizontal = 6.dp),
                color = scheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1,
            )
        }
        WorkspaceButton(
            glyph = WorkspaceGlyph.SEARCH,
            label = R.string.editor_find_replace,
            enabled = true,
            active = searchOpen,
            iconSize = 16.dp,
            onClick = find,
        )
    }
}

@Composable
internal fun EditorFindBar(
    query: String,
    replacement: String,
    index: Int,
    count: Int,
    canChange: Boolean,
    onQuery: (String) -> Unit,
    onReplacement: (String) -> Unit,
    previous: () -> Unit,
    next: () -> Unit,
    replace: () -> Unit,
    replaceAll: () -> Unit,
    close: () -> Unit,
) {
    val focus = remember { FocusRequester() }
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .height(44.dp)
            .background(scheme.surfaceContainerLow)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        val findLabel = stringResource(R.string.editor_find)
        val replaceLabel = stringResource(R.string.editor_replace)
        HortusCompactTextField(
            value = query,
            onValueChange = onQuery,
            contentDescription = findLabel,
            placeholder = findLabel,
            height = 30.dp,
            horizontalPadding = 8.dp,
            showBorder = false,
            focusRequester = focus,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { next() }),
            modifier = Modifier.weight(1f),
        )
        Text(
            if (count == 0) "0/0" else "${index + 1}/$count",
            Modifier.padding(horizontal = 4.dp),
            style = MaterialTheme.typography.labelSmall,
            color = scheme.onSurfaceVariant,
        )
        WorkspaceButton(WorkspaceGlyph.ARROW_UP, R.string.editor_previous_match, enabled = count > 0 && canChange, size = 28.dp, iconSize = 16.dp, onClick = previous)
        WorkspaceButton(WorkspaceGlyph.ARROW_DOWN, R.string.editor_next_match, enabled = count > 0 && canChange, size = 28.dp, iconSize = 16.dp, onClick = next)
        HortusCompactTextField(
            value = replacement,
            onValueChange = onReplacement,
            contentDescription = replaceLabel,
            placeholder = replaceLabel,
            height = 30.dp,
            horizontalPadding = 8.dp,
            showBorder = false,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { replace() }),
            modifier = Modifier.weight(1f),
        )
        WorkspaceButton(WorkspaceGlyph.REPLACE, R.string.editor_replace_match, enabled = count > 0 && canChange, size = 28.dp, iconSize = 16.dp, onClick = replace)
        WorkspaceButton(WorkspaceGlyph.REPLACE_ALL, R.string.editor_replace_all, enabled = count > 0 && canChange, size = 28.dp, iconSize = 16.dp, onClick = replaceAll)
        WorkspaceButton(WorkspaceGlyph.CLOSE, R.string.editor_close_find, enabled = true, size = 28.dp, iconSize = 16.dp, onClick = close)
    }
    HorizontalDivider(color = scheme.outlineVariant)
    LaunchedEffect(Unit) { focus.requestFocus() }
}
