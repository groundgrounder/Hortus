// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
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
import kotlinx.coroutines.withContext

private enum class FormatTool(
    val action: MarkdownFormatAction,
    val title: Int,
    val glyph: String,
    val block: Boolean = false,
    val active: (MarkdownFormatContext) -> Boolean = { false },
) {
    HEADING(MarkdownFormatAction.HEADING2, R.string.editor_heading, "H2", true, { it.headingLevel.toInt() == 2 }),
    BOLD(MarkdownFormatAction.BOLD, R.string.editor_bold, "B", active = { it.bold }),
    ITALIC(MarkdownFormatAction.ITALIC, R.string.editor_italic, "I", active = { it.italic }),
    CODE(MarkdownFormatAction.INLINE_CODE, R.string.editor_code, "</>", active = { it.inlineCode }),
    WIKI(MarkdownFormatAction.WIKILINK, R.string.editor_wikilink, "[[]]", active = { it.wikilink }),
    LIST(MarkdownFormatAction.UNORDERED_LIST, R.string.editor_list, "≡", true, { it.unorderedList }),
    TASK(MarkdownFormatAction.TASK_LIST, R.string.editor_task, "☑", true, { it.taskList }),
    QUOTE(MarkdownFormatAction.BLOCKQUOTE, R.string.editor_quote, "❯", true, { it.blockquote }),
    TABLE(MarkdownFormatAction.TABLE, R.string.editor_table, "▤", true, { it.table }),
    MATH(MarkdownFormatAction.INLINE_MATH, R.string.editor_math, "$", active = { it.inlineMath }),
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
        if (markdown && value.composition == null) {
            context = withContext(Dispatchers.Default) {
                markdownFormatContext(value.text, value.selection.min.toULong(), value.selection.max.toULong())
            }
        }
    }
    HorizontalDivider()
    Row(
        Modifier.fillMaxWidth().height(42.dp).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).horizontalScroll(rememberScrollState()),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (markdown) FormatTool.entries.forEach { tool ->
                val active = context?.let(tool.active) == true
                val opensExistingTable = tool == FormatTool.TABLE && context?.table == true && !sourceMode
                val enabled = editable && context?.formattingDisabled != true &&
                    (!tool.block || context?.blockFormattingDisabled != true || opensExistingTable)
                ToolButton(tool.title, tool.glyph, enabled, active, tool == FormatTool.ITALIC) { format(tool.action) }
            }
            ToolButton(R.string.editor_undo, "↶", canUndo, onClick = undo)
            ToolButton(R.string.editor_redo, "↷", canRedo, onClick = redo)
        }
        if (saving || dirty) {
            Text(
                stringResource(if (saving) R.string.editor_saving else R.string.editor_unsaved),
                Modifier.padding(horizontal = 4.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelSmall, maxLines = 1,
            )
        }
        ToolButton(R.string.editor_find_replace, enabled = true, active = searchOpen, icon = WorkspaceGlyph.SEARCH, onClick = find)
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
    Row(
        Modifier.fillMaxWidth().height(42.dp).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FindField(R.string.editor_find, query, onQuery, Modifier.weight(1f).focusRequester(focus), next)
        Text("${index + 1}/$count", Modifier.padding(horizontal = 4.dp), style = MaterialTheme.typography.labelSmall)
        ToolButton(R.string.editor_previous_match, "↑", count > 0 && canChange, compact = true, onClick = previous)
        ToolButton(R.string.editor_next_match, "↓", count > 0 && canChange, compact = true, onClick = next)
        FindField(R.string.editor_replace, replacement, onReplacement, Modifier.weight(1f), replace)
        ToolButton(R.string.editor_replace_match, "↵", count > 0 && canChange, compact = true, onClick = replace)
        ToolButton(R.string.editor_replace_all, "↵↵", count > 0 && canChange, compact = true, onClick = replaceAll)
        ToolButton(R.string.editor_close_find, enabled = true, icon = WorkspaceGlyph.CLOSE, compact = true, onClick = close)
    }
    HorizontalDivider()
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
            Column(Modifier.padding(horizontal = 2.dp)) {
                Box(Modifier.padding(vertical = 4.dp)) {
                    if (value.isEmpty()) Text(description, color = colors.onSurfaceVariant, style = style, maxLines = 1)
                    field()
                }
                HorizontalDivider()
            }
        },
    )
}

@Composable
private fun ToolButton(
    label: Int,
    glyph: String = "",
    enabled: Boolean,
    active: Boolean = false,
    italic: Boolean = false,
    icon: WorkspaceGlyph? = null,
    compact: Boolean = false,
    onClick: () -> Unit,
) {
    val description = stringResource(label)
    val colors = MaterialTheme.colorScheme
    val color = when {
        !enabled -> colors.onSurfaceVariant.copy(alpha = 0.38f)
        active -> colors.primary
        else -> colors.onSurfaceVariant
    }
    Box(
        Modifier.width(if (compact) 28.dp else 37.dp).fillMaxHeight()
            .semantics { contentDescription = description; selected = active }
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        if (icon != null) WorkspaceIcon(icon, Modifier.size(17.dp), color)
        else Text(
            glyph, color = color, style = MaterialTheme.typography.labelLarge,
            fontStyle = if (italic) FontStyle.Italic else FontStyle.Normal,
            fontWeight = if (active || glyph == "B") FontWeight.Bold else FontWeight.Medium,
        )
        if (active) Box(Modifier.align(Alignment.BottomCenter).width(20.dp).height(2.dp).background(color))
    }
}
