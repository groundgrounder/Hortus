// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.MarkdownFormatAction
import io.github.groundgrounder.hortus.core.MarkdownFormatContext
import io.github.groundgrounder.hortus.core.markdownFormatContext
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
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
    heavyMode: Boolean = false,
    format: (MarkdownFormatAction) -> Unit,
    undo: () -> Unit,
    redo: () -> Unit,
    find: () -> Unit,
) {
    var context by remember { mutableStateOf<MarkdownFormatContext?>(null) }
    LaunchedEffect(markdown, heavyMode, value.text, value.selection, value.composition) {
        if (!markdown || value.composition != null) {
            if (!markdown) context = null
            return@LaunchedEffect
        }
        if (heavyMode) {
            context = null
            delay(150)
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
                ToolButton(tool.title, tool.icon, enabled, active) { format(tool.action) }
                if (tool.separatorAfter) {
                    VerticalDivider(
                        Modifier.height(16.dp).padding(horizontal = 4.dp),
                        color = scheme.outline,
                    )
                }
            }
            ToolButton(R.string.editor_undo, WorkspaceGlyph.UNDO, canUndo, onClick = undo)
            ToolButton(R.string.editor_redo, WorkspaceGlyph.REDO, canRedo, onClick = redo)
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
        ToolButton(R.string.editor_find_replace, WorkspaceGlyph.SEARCH, enabled = true, active = searchOpen, onClick = find)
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
        FindField(R.string.editor_find, query, onQuery, Modifier.weight(1f).focusRequester(focus), next)
        Text(
            if (count == 0) "0/0" else "${index + 1}/$count",
            Modifier.padding(horizontal = 4.dp),
            style = MaterialTheme.typography.labelSmall,
            color = scheme.onSurfaceVariant,
        )
        ToolButton(R.string.editor_previous_match, WorkspaceGlyph.ARROW_UP, count > 0 && canChange, compact = true, onClick = previous)
        ToolButton(R.string.editor_next_match, WorkspaceGlyph.ARROW_DOWN, count > 0 && canChange, compact = true, onClick = next)
        FindField(R.string.editor_replace, replacement, onReplacement, Modifier.weight(1f), replace)
        ToolButton(R.string.editor_replace_match, WorkspaceGlyph.REPLACE, count > 0 && canChange, compact = true, onClick = replace)
        ToolButton(R.string.editor_replace_all, WorkspaceGlyph.REPLACE_ALL, count > 0 && canChange, compact = true, onClick = replaceAll)
        ToolButton(R.string.editor_close_find, WorkspaceGlyph.CLOSE, enabled = true, compact = true, onClick = close)
    }
    HorizontalDivider(color = scheme.outlineVariant)
    LaunchedEffect(Unit) { focus.requestFocus() }
}

@Composable
private fun FindField(label: Int, value: String, onValue: (String) -> Unit, modifier: Modifier, action: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val style = MaterialTheme.typography.bodySmall
    val description = stringResource(label)
    BasicTextField(
        value = value, onValueChange = onValue, singleLine = true,
        modifier = modifier.semantics { contentDescription = description },
        textStyle = style.copy(color = colors.onSurface),
        cursorBrush = SolidColor(colors.primary),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { action() }),
        decorationBox = { field ->
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(30.dp)
                    .background(colors.surfaceContainerLowest, RoundedCornerShape(7.dp))
                    .padding(horizontal = 8.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) Text(description, color = colors.onSurfaceVariant, style = style, maxLines = 1)
                field()
            }
        },
    )
}

@Composable
private fun ToolButton(
    label: Int,
    icon: WorkspaceGlyph,
    enabled: Boolean,
    active: Boolean = false,
    compact: Boolean = false,
    onClick: () -> Unit,
) {
    val description = stringResource(label)
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(8.dp)
    val background = if (active) colors.primaryContainer else Color.Transparent
    val color = when {
        !enabled -> colors.onSurfaceVariant.copy(alpha = 0.36f)
        active -> colors.onPrimaryContainer
        else -> colors.onSurfaceVariant
    }
    Box(
        Modifier
            .size(width = if (compact) 28.dp else 34.dp, height = 32.dp)
            .clip(shape)
            .background(background)
            .semantics { contentDescription = description; selected = active }
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        WorkspaceIcon(icon, Modifier.size(16.dp), color)
    }
}
