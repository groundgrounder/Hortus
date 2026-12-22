// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp

@Composable
internal fun AgentMarkdown(markdown: String) {
    val blocks = remember(markdown) { agentMarkdownBlocks(markdown) }
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
            for (block in blocks) {
                val style = when (block.heading) {
                    1, 2 -> MaterialTheme.typography.titleMedium
                    in 3..6 -> MaterialTheme.typography.titleSmall
                    else -> MaterialTheme.typography.bodyMedium
                }
                if (block.code) {
                    Text(block.text, Modifier.padding(start = 8.dp), style = style, fontFamily = FontFamily.Monospace)
                } else {
                    Text(
                        agentInlineMarkdown(block.text),
                        Modifier.padding(start = if (block.list) 8.dp else 0.dp),
                        style = style,
                    )
                }
            }
        }
    }
}

internal data class AgentMarkdownBlock(
    val text: String,
    val heading: Int = 0,
    val code: Boolean = false,
    val list: Boolean = false,
)

internal fun agentMarkdownBlocks(source: String): List<AgentMarkdownBlock> = buildList {
    val paragraph = StringBuilder()
    var fence: String? = null
    fun flush() {
        if (paragraph.isNotEmpty()) add(AgentMarkdownBlock(paragraph.toString(), code = fence != null))
        paragraph.clear()
    }
    for (line in source.lineSequence()) {
        val marker = fenceStart.find(line)?.value?.trimStart()
        if (fence != null) {
            if (marker != null && marker[0] == fence[0] && marker.length >= fence.length &&
                line.trim().length == marker.length
            ) {
                flush()
                fence = null
            } else {
                if (paragraph.isNotEmpty()) paragraph.append('\n')
                paragraph.append(line)
            }
            continue
        }
        val heading = headingStart.find(line)
        val item = listStart.find(line)
        when {
            marker != null -> { flush(); fence = marker }
            line.isBlank() -> flush()
            heading != null -> {
                flush()
                add(AgentMarkdownBlock(line.substring(heading.range.last + 1), heading.groupValues[1].length))
            }
            item != null -> {
                flush()
                val bullet = item.groupValues[1].let { if (it.length == 1) "•" else it }
                add(AgentMarkdownBlock("$bullet ${line.substring(item.range.last + 1)}", list = true))
            }
            else -> {
                if (paragraph.isNotEmpty()) paragraph.append('\n')
                paragraph.append(line)
            }
        }
    }
    flush()
}

private val fenceStart = Regex("^ {0,3}(`{3,}|~{3,})")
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
