// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.core.extractMarkdownLinkAtUtf16
import io.github.groundgrounder.hortus.core.model.EmbeddedContent
import io.github.groundgrounder.hortus.core.model.TextLink
import io.github.groundgrounder.hortus.core.model.buildEmbeddedItems
import io.github.groundgrounder.hortus.core.prepareInlineMarkdown
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.focus.DiagramFocusActivity
import io.github.groundgrounder.hortus.focus.FocusPayload
import io.github.groundgrounder.hortus.focus.FocusPayloads
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.TableColumnAlignment
import io.github.groundgrounder.hortus.reader.editor.TableModel
import io.github.groundgrounder.hortus.reader.editor.syntaxTokenColor
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.ReaderCallbacks
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.readerPalette
import io.github.groundgrounder.hortus.reader.ui.CodeBlockCard
import io.github.groundgrounder.hortus.reader.ui.LocalReaderTypography
import io.github.groundgrounder.hortus.reader.ui.ReaderItemView
import io.github.groundgrounder.hortus.reader.ui.ReaderTypography
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val AGENT_VIRTUAL_DOC = "__agent_msg__.md"
private const val AGENT_MARKDOWN_CACHE_LIMIT = 32
private val AllowedExternalSchemes = setOf("http", "https", "mailto")

private val agentRenderedCache = object : LinkedHashMap<String, EmbeddedContent>(24, 0.75f, true) {
    override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, EmbeddedContent>): Boolean =
        size > AGENT_MARKDOWN_CACHE_LIMIT
}

private fun cachedAgentMarkdown(key: String): EmbeddedContent? =
    synchronized(agentRenderedCache) { agentRenderedCache[key] }

private fun cacheAgentMarkdown(key: String, content: EmbeddedContent) {
    synchronized(agentRenderedCache) { agentRenderedCache[key] = content }
}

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
    val tablePreview: String? = null,
)

private fun renderAgentBlock(block: AgentMarkdownBlock): RenderedAgentBlock = when (block) {
    is AgentMarkdownBlock.Heading -> RenderedAgentBlock(block, inlineText = agentInlineMarkdown(block.text))
    is AgentMarkdownBlock.ListItem -> RenderedAgentBlock(block, inlineText = agentInlineMarkdown(block.text))
    is AgentMarkdownBlock.Text -> RenderedAgentBlock(block, inlineText = agentInlineMarkdown(block.text))
    is AgentMarkdownBlock.CodeBlock -> RenderedAgentBlock(block)
    is AgentMarkdownBlock.Table -> RenderedAgentBlock(
        block = block,
        tablePreview = formatStreamingTablePreview(block),
    )
}

private fun formatStreamingTablePreview(block: AgentMarkdownBlock.Table): String = buildString {
    append("| ")
    append(block.headers.joinToString(" | ") { TableModel.unescapeCellForDisplay(it) })
    append(" |")
    for (row in block.rows) {
        append("\n| ")
        append(row.joinToString(" | ") { TableModel.unescapeCellForDisplay(it) })
        append(" |")
    }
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
internal fun AgentMarkdown(
    markdown: String,
    streaming: Boolean = false,
    renderBridge: ItemRenderBridge? = null,
) {
    val palette = readerPalette()
    if (!streaming && renderBridge != null) {
        CompletedAgentMarkdown(
            markdown = markdown,
            palette = palette,
            renderBridge = renderBridge,
        )
        return
    }
    StreamingAgentMarkdown(
        markdown = markdown,
        palette = palette,
    )
}

@Composable
private fun CompletedAgentMarkdown(
    markdown: String,
    palette: ReaderPalette,
    renderBridge: ItemRenderBridge,
) {
    val context = LocalContext.current
    val density = LocalDensity.current
    val bodySizeSp = MaterialTheme.typography.bodyMedium.fontSize
    val bodySizePx = with(density) { bodySizeSp.toPx() }.coerceAtLeast(1f)
    val callbacks = remember(context, palette.dark) {
        ReaderCallbacks(
            onLink = { link, _, sourceText -> openAllowedExternalLink(context, link, sourceText) },
            onTag = {},
            onOpenPath = { _, _ -> },
            onFocus = { item, scene, collapsed ->
                val token = FocusPayloads.put(
                    FocusPayload(
                        vaultPath = "",
                        notePath = item.documentKey,
                        documentKey = item.documentKey,
                        engineText = item.engineText,
                        mmd = item.mmd,
                        ordinal = item.ordinal,
                        revision = 0L,
                        dark = palette.dark,
                        collapsed = collapsed,
                        title = "",
                        renderWidth = scene.width,
                    ),
                )
                DiagramFocusActivity.start(context, token)
            },
            onNotice = {},
            onDoubleTapEdit = null,
        )
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val widthPx = with(density) { maxWidth.roundToPx() }.coerceAtLeast(1)
        val cacheKey = remember(markdown, widthPx, bodySizePx) {
            "$widthPx|${bodySizePx.roundToInt()}|$markdown"
        }
        var rendered by remember(cacheKey) { mutableStateOf(cachedAgentMarkdown(cacheKey)) }
        var failed by remember(cacheKey) { mutableStateOf(false) }

        LaunchedEffect(cacheKey) {
            if (rendered != null) return@LaunchedEffect
            val built = withContext(Dispatchers.Default) {
                runCatching {
                    val info = prepareInlineMarkdown(
                        markdown,
                        null,
                        widthPx.toDouble(),
                        bodySizePx.toDouble(),
                    )
                    buildEmbeddedItems(info, AGENT_VIRTUAL_DOC)
                }.getOrNull()
            }
            if (built != null) {
                cacheAgentMarkdown(cacheKey, built)
                rendered = built
            } else {
                failed = true
            }
        }

        val content = rendered
        when {
            content != null -> {
                val typography = remember { ReaderTypography(ReaderFont.SANS, 1.5f, tablet = false) }
                CompositionLocalProvider(LocalReaderTypography provides typography) {
                    Column(
                        Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        for (item in content.items) {
                            androidx.compose.runtime.key(item.key) {
                                ReaderItemView(
                                    item = item,
                                    engineText = content.info.content,
                                    contentWidth = widthPx,
                                    bodySizePx = bodySizePx,
                                    dark = palette.dark,
                                    palette = palette,
                                    renderBridge = renderBridge,
                                    vaultPath = "",
                                    notePath = AGENT_VIRTUAL_DOC,
                                    revision = 0L,
                                    embedVersion = 0L,
                                    ancestors = emptyList(),
                                    callbacks = callbacks,
                                )
                            }
                        }
                    }
                }
            }
            failed -> StreamingAgentMarkdown(markdown = markdown, palette = palette)
            else -> {
                val firstFrame = remember(markdown) { agentInlineMarkdown(markdown) }
                SelectionContainer {
                    Text(
                        firstFrame,
                        style = MaterialTheme.typography.bodyMedium,
                        color = palette.text,
                    )
                }
            }
        }
    }
}

private fun openAllowedExternalLink(context: Context, link: TextLink, sourceText: String) {
    val destination = when (link.resolution) {
        "markdown" -> {
            val offset = link.sourceOffset ?: return
            runCatching { extractMarkdownLinkAtUtf16(sourceText, offset.toULong())?.destination }.getOrNull()
        }
        "markdown_direct" -> link.target
        else -> link.target.takeIf { it.contains("://") || it.startsWith("mailto:", ignoreCase = true) }
    } ?: return
    val uri = runCatching { Uri.parse(destination) }.getOrNull() ?: return
    val scheme = uri.scheme?.lowercase() ?: return
    if (scheme !in AllowedExternalSchemes) return
    runCatching {
        context.startActivity(Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
}

@Composable
private fun StreamingAgentMarkdown(
    markdown: String,
    palette: ReaderPalette,
) {
    val streamCache = remember { AgentMarkdownStreamCache() }
    val rendered = remember(markdown) { streamCache.update(markdown) }
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            rendered.forEachIndexed { index, item ->
                androidx.compose.runtime.key(index, item.block::class) {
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
                            language = block.language,
                            code = block.code,
                            palette = palette,
                            innerHorizontalPadding = 10.dp,
                            innerVerticalPadding = 8.dp,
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
                            Text(
                                item.tablePreview ?: formatStreamingTablePreview(block),
                                style = MaterialTheme.typography.bodySmall.copy(
                                    fontFamily = FontFamily.Monospace,
                                    color = palette.text,
                                ),
                            )
                        }
                    }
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
