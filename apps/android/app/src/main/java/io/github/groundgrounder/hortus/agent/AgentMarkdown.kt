// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.reader.editor.PlainTextStyles
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.TableColumnAlignment
import io.github.groundgrounder.hortus.reader.editor.TableModel
import io.github.groundgrounder.hortus.reader.editor.syntaxTokenColor
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.readerPalette
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon
import kotlinx.coroutines.delay

@Composable
internal fun AgentMarkdown(markdown: String) {
    val blocks = remember(markdown) { agentMarkdownBlocks(markdown) }
    val palette = readerPalette()
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (block in blocks) {
                when (block) {
                    is AgentMarkdownBlock.Heading -> {
                        val style = when (block.level) {
                            1, 2 -> MaterialTheme.typography.titleMedium
                            else -> MaterialTheme.typography.titleSmall
                        }
                        Text(agentInlineMarkdown(block.text), style = style)
                    }
                    is AgentMarkdownBlock.ListItem -> {
                        Text(
                            agentInlineMarkdown(block.text),
                            Modifier.padding(start = 8.dp),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                    is AgentMarkdownBlock.Text -> {
                        Text(agentInlineMarkdown(block.text), style = MaterialTheme.typography.bodyMedium)
                    }
                    is AgentMarkdownBlock.CodeBlock -> {
                        AgentCodeBlock(block = block, palette = palette)
                    }
                    is AgentMarkdownBlock.Table -> {
                        AgentTableBlock(block = block, palette = palette)
                    }
                }
            }
        }
    }
}

@Composable
private fun AgentCodeBlock(
    block: AgentMarkdownBlock.CodeBlock,
    palette: ReaderPalette,
) {
    val context = LocalContext.current
    var copied by remember(block.code) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1_500L)
            copied = false
        }
    }
    val highlighted = remember(block.code, block.language, palette) {
        highlightAgentCode(block.code, block.language, palette)
    }
    val shape = RoundedCornerShape(10.dp)
    val copyLabel = stringResource(if (copied) R.string.agent_code_copied else R.string.settings_copy_link)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(palette.codeBackground, shape)
            .border(1.dp, palette.rule, shape),
    ) {
        DisableSelection {
            Row(
                Modifier
                    .fillMaxWidth()
                    .height(30.dp)
                    .background(palette.codeHeaderBackground)
                    .padding(start = 10.dp, end = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    block.language.orEmpty(),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                    color = palette.muted,
                    maxLines = 1,
                )
                Row(
                    Modifier
                        .height(22.dp)
                        .clip(RoundedCornerShape(5.dp))
                        .clickable(role = Role.Button) {
                            val clipboard = context.getSystemService(ClipboardManager::class.java)
                            clipboard?.setPrimaryClip(ClipData.newPlainText("code", block.code))
                            copied = true
                        }
                        .padding(horizontal = 6.dp)
                        .semantics { contentDescription = copyLabel },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    WorkspaceIcon(
                        if (copied) WorkspaceGlyph.CHECK else WorkspaceGlyph.COPY,
                        Modifier.size(12.dp),
                        if (copied) palette.accent else palette.muted,
                    )
                    Text(
                        copyLabel,
                        style = MaterialTheme.typography.labelSmall,
                        color = if (copied) palette.accent else palette.muted,
                        maxLines = 1,
                    )
                }
            }
        }
        HorizontalDivider(color = palette.rule)
        Box(
            Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 10.dp, vertical = 8.dp),
        ) {
            Text(
                highlighted,
                style = MaterialTheme.typography.bodySmall.copy(
                    fontFamily = FontFamily.Monospace,
                    color = palette.text,
                ),
            )
        }
    }
}

@Composable
private fun AgentTableBlock(
    block: AgentMarkdownBlock.Table,
    palette: ReaderPalette,
) {
    val density = LocalDensity.current
    val columnCount = block.alignments.size
    val rowCount = 1 + block.rows.size
    if (columnCount <= 0) return

    val hPadPx = with(density) { 10.dp.roundToPx() }
    val vPadPx = with(density) { 7.dp.roundToPx() }
    val minColWidthPx = with(density) { 64.dp.roundToPx() }
    val maxColWidthPx = with(density) { 220.dp.roundToPx() }
    val ruleHeightPx = with(density) { 1.dp.toPx().coerceAtLeast(1f) }
    val headerBg = palette.codeBackground.copy(alpha = 0.55f)
    val ruleColor = palette.rule

    val rowHeights = remember(block) { IntArray(rowCount) }
    Box(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
    ) {
        Layout(
            modifier = Modifier.drawBehind {
                var y = 0f
                for (r in rowHeights.indices) {
                    val h = rowHeights[r].toFloat()
                    if (r == 0) {
                        drawRect(color = headerBg, topLeft = Offset(0f, y), size = Size(size.width, h))
                    }
                    y += h
                    drawRect(
                        color = ruleColor,
                        topLeft = Offset(0f, y - ruleHeightPx),
                        size = Size(size.width, ruleHeightPx),
                    )
                }
            },
            content = {
                for (r in 0 until rowCount) {
                    val cells = if (r == 0) block.headers else block.rows[r - 1]
                    for (c in 0 until columnCount) {
                        val raw = cells.getOrNull(c).orEmpty()
                        val display = TableModel.unescapeCellForDisplay(raw)
                        val alignment = block.alignments[c]
                        val textAlign = when (alignment) {
                            TableColumnAlignment.LEFT -> TextAlign.Start
                            TableColumnAlignment.CENTER -> TextAlign.Center
                            TableColumnAlignment.RIGHT -> TextAlign.End
                        }
                        Text(
                            text = agentInlineMarkdown(display),
                            style = MaterialTheme.typography.bodySmall.copy(
                                fontWeight = if (r == 0) FontWeight.Bold else FontWeight.Normal,
                                textAlign = textAlign,
                                color = palette.text,
                            ),
                        )
                    }
                }
            },
        ) { measurables, _ ->
            val maxContentWidth = (maxColWidthPx - hPadPx * 2).coerceAtLeast(1)
            val cellConstraints = Constraints(maxWidth = maxContentWidth)
            val placeables = measurables.map { it.measure(cellConstraints) }
            val colWidths = IntArray(columnCount) { minColWidthPx }
            val heights = IntArray(rowCount)
            for (r in 0 until rowCount) {
                for (c in 0 until columnCount) {
                    val p = placeables[r * columnCount + c]
                    val neededW = p.width + hPadPx * 2
                    if (neededW > colWidths[c]) colWidths[c] = neededW
                    val neededH = p.height + vPadPx * 2
                    if (neededH > heights[r]) heights[r] = neededH
                }
            }
            for (r in 0 until rowCount) {
                rowHeights[r] = heights[r]
            }
            val totalWidth = colWidths.sum()
            val totalHeight = heights.sum()
            layout(totalWidth, totalHeight) {
                var y = 0
                for (r in 0 until rowCount) {
                    var x = 0
                    val rowH = heights[r]
                    for (c in 0 until columnCount) {
                        val p = placeables[r * columnCount + c]
                        val colW = colWidths[c]
                        val availableW = (colW - hPadPx * 2).coerceAtLeast(0)
                        val dx = when (block.alignments[c]) {
                            TableColumnAlignment.LEFT -> 0
                            TableColumnAlignment.CENTER -> (availableW - p.width) / 2
                            TableColumnAlignment.RIGHT -> availableW - p.width
                        }
                        val dy = (rowH - p.height) / 2
                        p.placeRelative(x + hPadPx + dx, y + dy)
                        x += colW
                    }
                    y += rowH
                }
            }
        }
    }
}

private fun highlightAgentCode(
    code: String,
    language: String?,
    palette: ReaderPalette,
): AnnotatedString {
    val normalized = PlainTextStyles.normalizeLanguage(language) ?: return AnnotatedString(code)
    val runs = PlainTextStyles.runs(code, normalized, "")
    if (runs.isEmpty()) return AnnotatedString(code)
    return buildAnnotatedString {
        append(code)
        for (run in runs) {
            val start = run.range.start.coerceIn(0, code.length)
            val end = run.range.end.coerceIn(start, code.length)
            if (end <= start) continue
            addStyle(
                SpanStyle(
                    color = Color(syntaxTokenColor(run.token, palette)),
                    fontWeight = if (run.token == PlainToken.HEADER || run.token == PlainToken.KEYWORD) {
                        FontWeight.SemiBold
                    } else {
                        null
                    },
                ),
                start = start,
                end = end,
            )
        }
    }
}

internal sealed interface AgentMarkdownBlock {
    data class Text(val text: String) : AgentMarkdownBlock
    data class Heading(val text: String, val level: Int) : AgentMarkdownBlock
    data class ListItem(val text: String) : AgentMarkdownBlock
    data class CodeBlock(val code: String, val language: String? = null) : AgentMarkdownBlock
    data class Table(
        val headers: List<String>,
        val alignments: List<TableColumnAlignment>,
        val rows: List<List<String>>,
    ) : AgentMarkdownBlock
}

internal fun agentMarkdownBlocks(source: String): List<AgentMarkdownBlock> = buildList {
    val lines = source.lines()
    val paragraph = StringBuilder()
    var fence: String? = null
    var fenceLanguage: String? = null

    fun flush() {
        if (paragraph.isNotEmpty()) {
            if (fence != null) {
                add(AgentMarkdownBlock.CodeBlock(paragraph.toString(), fenceLanguage))
            } else {
                add(AgentMarkdownBlock.Text(paragraph.toString()))
            }
            paragraph.clear()
        } else if (fence != null) {
            // 空围栏代码块也保留卡片，避免静默丢失。
            add(AgentMarkdownBlock.CodeBlock("", fenceLanguage))
        }
    }

    var index = 0
    while (index < lines.size) {
        val line = lines[index]
        val openMatch = fenceStart.find(line)
        if (fence != null) {
            val marker = openMatch?.groupValues?.get(1)
            if (marker != null && marker[0] == fence[0] && marker.length >= fence.length &&
                line.trim().length == marker.length
            ) {
                flush()
                fence = null
                fenceLanguage = null
            } else {
                if (paragraph.isNotEmpty()) paragraph.append('\n')
                paragraph.append(line)
            }
            index++
            continue
        }

        if (openMatch != null) {
            val marker = openMatch.groupValues[1]
            val info = openMatch.groupValues[2]
            if (!(marker[0] == '`' && info.contains('`'))) {
                flush()
                fence = marker
                fenceLanguage = info.trim().takeWhile { it != ' ' && it != '\t' }
                    .lowercase()
                    .ifEmpty { null }
                index++
                continue
            }
        }

        if (line.isBlank()) {
            flush()
            index++
            continue
        }

        // GFM 表格探测：需要表头含 `|`，次行为合法分隔行且列数严格一致。
        if (index + 1 < lines.size && line.contains('|')) {
            val alignments = TableModel.parseDelimiterAlignments(lines[index + 1])
            if (alignments != null) {
                val headers = TableModel.sourceColumns(line)
                if (headers.size == alignments.size) {
                    flush()
                    val columnCount = alignments.size
                    val bodyRows = mutableListOf<List<String>>()
                    index += 2
                    while (index < lines.size) {
                        val rowLine = lines[index]
                        if (rowLine.isBlank() ||
                            !rowLine.contains('|') ||
                            fenceStart.containsMatchIn(rowLine) ||
                            headingStart.containsMatchIn(rowLine) ||
                            listStart.containsMatchIn(rowLine)
                        ) {
                            break
                        }
                        val parsed = TableModel.sourceColumns(rowLine)
                        bodyRows += when {
                            parsed.size == columnCount -> parsed
                            parsed.size > columnCount -> parsed.subList(0, columnCount).toList()
                            else -> parsed + List(columnCount - parsed.size) { "" }
                        }
                        index++
                    }
                    add(AgentMarkdownBlock.Table(headers, alignments, bodyRows))
                    continue
                }
            }
        }

        val heading = headingStart.find(line)
        val item = listStart.find(line)
        when {
            heading != null -> {
                flush()
                add(AgentMarkdownBlock.Heading(line.substring(heading.range.last + 1), heading.groupValues[1].length))
            }
            item != null -> {
                flush()
                val bullet = item.groupValues[1].let { if (it.length == 1) "•" else it }
                add(AgentMarkdownBlock.ListItem("$bullet ${line.substring(item.range.last + 1)}"))
            }
            else -> {
                if (paragraph.isNotEmpty()) paragraph.append('\n')
                paragraph.append(line)
            }
        }
        index++
    }
    flush()
}

private val fenceStart = Regex("^ {0,3}(`{3,}|~{3,})(.*)$")
private val headingStart = Regex("^ {0,3}(#{1,6})[ \\t]+")
private val listStart = Regex("^ {0,3}([-+*]|[0-9]+[.)])[ \\t]+")
private val inline = Regex("""(`+)(.+?)\1|(\*\*\*|___|\*\*|__|\*|_)(?=\S)(.+?)(?<=\S)\3""")

internal fun agentInlineMarkdown(text: String) = buildAnnotatedString {
    var offset = 0
    for (match in inline.findAll(text)) {
        append(text.substring(offset, match.range.first))
        val code = match.groupValues[1].isNotEmpty()
        val marker = match.groupValues[3]
        val style = if (code) SpanStyle(fontFamily = FontFamily.Monospace) else SpanStyle(
            fontWeight = if (marker.length >= 2) FontWeight.Bold else null,
            fontStyle = if (marker.length % 2 == 1) FontStyle.Italic else null,
        )
        withStyle(style) { append(if (code) match.groupValues[2] else match.groupValues[4]) }
        offset = match.range.last + 1
    }
    append(text.substring(offset))
}
