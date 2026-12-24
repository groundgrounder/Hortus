// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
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
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.TableColumnAlignment
import io.github.groundgrounder.hortus.reader.editor.TableModel
import io.github.groundgrounder.hortus.reader.editor.syntaxTokenColor
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.readerPalette
import io.github.groundgrounder.hortus.reader.ui.CodeBlockCard

/**
 * 流式增量分块缓存：只对未封闭尾段重新解析块结构与行内样式，已封闭前缀块复用既有结果。
 */
internal class AgentMarkdownStreamCache {
    private var stablePrefix: String = ""
    private var stableBlocks: List<RenderedAgentBlock> = emptyList()

    fun update(source: String): List<RenderedAgentBlock> {
        if (stablePrefix.isNotEmpty() && !source.startsWith(stablePrefix)) {
            stablePrefix = ""
            stableBlocks = emptyList()
        }
        val tail = source.substring(stablePrefix.length)
        val split = findClosedMarkdownPrefixEnd(tail)
        if (split > 0) {
            val closedChunk = tail.substring(0, split)
            val frozen = agentMarkdownBlocks(closedChunk).map(::renderAgentBlock)
            stablePrefix += closedChunk
            stableBlocks = stableBlocks + frozen
            val openTail = tail.substring(split)
            return if (openTail.isEmpty()) stableBlocks
            else stableBlocks + agentMarkdownBlocks(openTail).map(::renderAgentBlock)
        }
        val tailBlocks = agentMarkdownBlocks(tail).map(::renderAgentBlock)
        return if (stableBlocks.isEmpty()) tailBlocks else stableBlocks + tailBlocks
    }
}

internal data class RenderedAgentBlock(
    val block: AgentMarkdownBlock,
    val inlineText: AnnotatedString? = null,
    val tableHeaders: List<AnnotatedString> = emptyList(),
    val tableRows: List<List<AnnotatedString>> = emptyList(),
)

private fun renderAgentBlock(block: AgentMarkdownBlock): RenderedAgentBlock = when (block) {
    is AgentMarkdownBlock.Heading -> RenderedAgentBlock(block, inlineText = agentInlineMarkdown(block.text))
    is AgentMarkdownBlock.ListItem -> RenderedAgentBlock(block, inlineText = agentInlineMarkdown(block.text))
    is AgentMarkdownBlock.Text -> RenderedAgentBlock(block, inlineText = agentInlineMarkdown(block.text))
    is AgentMarkdownBlock.CodeBlock -> RenderedAgentBlock(block)
    is AgentMarkdownBlock.Table -> RenderedAgentBlock(
        block = block,
        tableHeaders = block.headers.map { agentInlineMarkdown(TableModel.unescapeCellForDisplay(it)) },
        tableRows = block.rows.map { row ->
            row.map { agentInlineMarkdown(TableModel.unescapeCellForDisplay(it)) }
        },
    )
}

private fun isFenceClose(marker: String?, line: String, fence: String): Boolean =
    marker != null && marker[0] == fence[0] && marker.length >= fence.length && line.trim().length == marker.length

internal fun findClosedMarkdownPrefixEnd(source: String): Int {
    if (source.isEmpty()) return 0
    var fence: String? = null
    var lastClosedEnd = 0
    var lineStart = 0
    var seenContent = false
    while (lineStart < source.length) {
        val nl = source.indexOf('\n', lineStart)
        val nextStart = if (nl >= 0) nl + 1 else source.length
        val line = source.substring(lineStart, if (nl >= 0) nl else source.length).trimEnd('\r')
        val openMatch = fenceStart.find(line)
        when {
            fence != null -> if (isFenceClose(openMatch?.groupValues?.get(1), line, fence)) {
                fence = null; seenContent = false
                if (nl >= 0) lastClosedEnd = nextStart
            }
            openMatch != null -> openMatch.groupValues[1].let { m ->
                if (!(m[0] == '`' && openMatch.groupValues[2].contains('`'))) { fence = m; seenContent = true }
            }
            line.isBlank() -> if (seenContent && nl >= 0) { lastClosedEnd = nextStart; seenContent = false }
            else -> seenContent = true
        }
        lineStart = nextStart
    }
    return lastClosedEnd
}

@Composable
internal fun AgentMarkdown(markdown: String, streaming: Boolean = false) {
    val streamCache = remember { AgentMarkdownStreamCache() }
    val rendered = remember(markdown, streaming) {
        if (streaming) streamCache.update(markdown)
        else agentMarkdownBlocks(markdown).map(::renderAgentBlock)
    }
    val palette = readerPalette()
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            rendered.forEachIndexed { index, item ->
                key(index, item.block::class) {
                    when (val block = item.block) {
                        is AgentMarkdownBlock.Heading -> {
                            val style = when (block.level) {
                                1, 2 -> MaterialTheme.typography.titleMedium
                                else -> MaterialTheme.typography.titleSmall
                            }
                            Text(item.inlineText ?: AnnotatedString(block.text), style = style)
                        }
                        is AgentMarkdownBlock.ListItem -> {
                            Text(
                                item.inlineText ?: AnnotatedString(block.text),
                                Modifier.padding(start = 8.dp),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                        is AgentMarkdownBlock.Text -> {
                            Text(item.inlineText ?: AnnotatedString(block.text), style = MaterialTheme.typography.bodyMedium)
                        }
                        is AgentMarkdownBlock.CodeBlock -> CodeBlockCard(
                            block.language, block.code, palette,
                            cornerRadius = 10.dp, headerHeight = 30.dp, headerStartPadding = 10.dp,
                            headerEndPadding = 6.dp, innerHorizontalPadding = 10.dp, innerVerticalPadding = 8.dp,
                        ) { runs ->
                            val highlighted = remember(block.code, runs, palette) {
                                if (runs.isEmpty()) AnnotatedString(block.code) else buildAnnotatedString {
                                    append(block.code)
                                    for (run in runs) {
                                        val s = run.range.start.coerceIn(0, block.code.length)
                                        val e = run.range.end.coerceIn(s, block.code.length)
                                        if (e > s) addStyle(
                                            SpanStyle(
                                                color = Color(syntaxTokenColor(run.token, palette)),
                                                fontWeight = if (run.token == PlainToken.HEADER || run.token == PlainToken.KEYWORD) FontWeight.SemiBold else null,
                                            ),
                                            s, e,
                                        )
                                    }
                                }
                            }
                            Text(highlighted, style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace, color = palette.text))
                        }
                        is AgentMarkdownBlock.Table -> {
                            AgentTableBlock(
                                block = block,
                                headers = item.tableHeaders,
                                rows = item.tableRows,
                                palette = palette,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AgentTableBlock(
    block: AgentMarkdownBlock.Table,
    headers: List<AnnotatedString>,
    rows: List<List<AnnotatedString>>,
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
    Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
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
                    val cells = if (r == 0) headers else rows[r - 1]
                    for (c in 0 until columnCount) {
                        val textAlign = when (block.alignments[c]) {
                            TableColumnAlignment.LEFT -> TextAlign.Start
                            TableColumnAlignment.CENTER -> TextAlign.Center
                            TableColumnAlignment.RIGHT -> TextAlign.End
                        }
                        Text(
                            text = cells.getOrNull(c) ?: AnnotatedString(""),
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
            for (r in 0 until rowCount) rowHeights[r] = heights[r]
            layout(colWidths.sum(), heights.sum()) {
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
                        p.placeRelative(x + hPadPx + dx, y + (rowH - p.height) / 2)
                        x += colW
                    }
                    y += rowH
                }
            }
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
            if (fence != null) add(AgentMarkdownBlock.CodeBlock(paragraph.toString(), fenceLanguage))
            else add(AgentMarkdownBlock.Text(paragraph.toString()))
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
            if (isFenceClose(openMatch?.groupValues?.get(1), line, fence)) {
                flush(); fence = null; fenceLanguage = null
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
                fenceLanguage = info.trim().takeWhile { it != ' ' && it != '\t' }.lowercase().ifEmpty { null }
                index++
                continue
            }
        }
        if (line.isBlank()) {
            flush()
            index++
            continue
        }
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
                        if (rowLine.isBlank() || !rowLine.contains('|') ||
                            fenceStart.containsMatchIn(rowLine) ||
                            headingStart.containsMatchIn(rowLine) ||
                            listStart.containsMatchIn(rowLine)
                        ) break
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
