// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.agent.AgentMarkdownBlock
import io.github.groundgrounder.hortus.agent.agentMarkdownBlocks
import io.github.groundgrounder.hortus.reader.editor.BlockLineMode
import io.github.groundgrounder.hortus.reader.editor.LivePreviewProjection
import io.github.groundgrounder.hortus.reader.editor.SourceRange
import io.github.groundgrounder.hortus.reader.editor.TableCellCoord
import io.github.groundgrounder.hortus.reader.editor.TableColumnAlignment
import io.github.groundgrounder.hortus.reader.editor.TableModel
import io.github.groundgrounder.hortus.reader.editor.classifyBlockLineMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class And160GTableAndAgentMarkdownTest {
    @Test
    fun tableModelParsesSerializesCjkWidthsAndPreservesPrefixAndTrailingCells() {
        val raw = buildString {
            append("> | 名称 | Score | Right | Extra |\r\n")
            append("> | :--- | :---: | ---: |\r\n")
            append("> | 中文 | 1 | 2 | tail-a | tail-b |\r\n")
            append("> | a\\|b | 100 | 3 |\r\n")
        }
        val model = checkNotNull(TableModel.parse(raw, prefix = "> "))
        assertEquals("> ", model.prefix)
        assertEquals("\r\n", model.lineEnding)
        assertTrue(model.hasTrailingNewline)
        assertEquals(
            listOf(TableColumnAlignment.LEFT, TableColumnAlignment.CENTER, TableColumnAlignment.RIGHT, TableColumnAlignment.LEFT),
            model.alignments,
        )
        assertEquals(4, model.columnCount)
        assertEquals(3, model.rowCount)
        assertEquals(listOf("tail-b"), model.trailingCells[1])

        // Double-width CJK calculation matches Rust media.rs::source_width.
        assertEquals(4, TableModel.sourceWidth("中文"))
        assertEquals(5, TableModel.sourceWidth("abc😀"))
        assertEquals(1, TableModel.sourceWidth("e\u0301"))

        val serialized = model.serialize()
        assertTrue(serialized.endsWith("\r\n"))
        val lines = serialized.removeSuffix("\r\n").split("\r\n")
        assertTrue(lines.all { it.startsWith("> |") })
        assertTrue(lines[1].contains(":---:") && lines[1].contains("---:"))
        assertTrue(lines[2].endsWith("| tail-b |"))

        // Unescaped pipe boundaries line up by sourceWidth on header/sep/body rows.
        fun pipeWidths(line: String): List<Int> {
            val result = mutableListOf<Int>()
            var escaped = false
            for (i in line.indices) {
                val ch = line[i]
                if (ch == '|' && !escaped) result += TableModel.sourceWidth(line.substring(0, i))
                escaped = (ch == '\\') && !escaped
            }
            return result
        }
        val headerPipes = pipeWidths(lines[0])
        assertEquals(headerPipes, pipeWidths(lines[1]))
        assertEquals(headerPipes, pipeWidths(lines[3]))
    }

    @Test
    fun escapeCellHandlesNewlinesAndPipesWithoutDoubleEscaping() {
        assertEquals("a<br>b<br>c", TableModel.escapeCell("  a\r\nb\nc\t"))
        assertEquals("a\\|b", TableModel.escapeCell("a|b"))
        assertEquals("a\\|b", TableModel.escapeCell("a\\|b"))
        assertEquals("a\\\\\\|b", TableModel.escapeCell("a\\\\|b"))
        assertEquals("a|b\nc\nd", TableModel.unescapeCellForDisplay("a\\|b<br>c<br/>d"))
    }

    @Test
    fun tableModelStructuralEditsProtectHeaderAndLastColumn() {
        val base = checkNotNull(TableModel.parse("| A | B |\n| --- | --- |\n| 1 | 2 |"))

        // Header row cannot be deleted or have a row inserted above it.
        assertFalse(base.canInsertRowAbove(0))
        assertFalse(base.canDeleteRow(0))
        assertNull(base.insertingRowAbove(TableCellCoord(0, 0)))
        assertNull(base.deletingRow(TableCellCoord(0, 0)))

        // Row below header inserts data row 1.
        val (withRowBelow, rowFocus) = checkNotNull(base.insertingRowBelow(TableCellCoord(0, 1)))
        assertEquals(3, withRowBelow.rowCount)
        assertEquals(TableCellCoord(1, 1), rowFocus)
        assertTrue(withRowBelow.canInsertRowAbove(1))
        assertTrue(withRowBelow.canDeleteRow(1))

        val (withRowAbove, aboveFocus) = checkNotNull(withRowBelow.insertingRowAbove(TableCellCoord(1, 0)))
        assertEquals(4, withRowAbove.rowCount)
        assertEquals(TableCellCoord(1, 0), aboveFocus)

        val (afterDeleteRow, delRowFocus) = checkNotNull(withRowAbove.deletingRow(TableCellCoord(1, 0)))
        assertEquals(3, afterDeleteRow.rowCount)
        assertEquals(TableCellCoord(1, 0), delRowFocus)

        // Column edits and single-column guard.
        val (withColLeft, leftFocus) = checkNotNull(base.insertingColumnLeft(TableCellCoord(1, 0)))
        assertEquals(3, withColLeft.columnCount)
        assertEquals(TableCellCoord(1, 0), leftFocus)
        assertEquals(listOf("", "1", "2"), withColLeft.rows[1])

        val (withColRight, rightFocus) = checkNotNull(base.insertingColumnRight(TableCellCoord(1, 0)))
        assertEquals(3, withColRight.columnCount)
        assertEquals(TableCellCoord(1, 1), rightFocus)

        val (oneCol, _) = checkNotNull(base.deletingColumn(TableCellCoord(0, 1)))
        assertEquals(1, oneCol.columnCount)
        assertFalse(oneCol.canDeleteColumn(0))
        assertNull(oneCol.deletingColumn(TableCellCoord(0, 0)))

        // Alignment switch updates target column only.
        val (aligned, changed) = base.settingAlignment(TableColumnAlignment.RIGHT, column = 1)
        assertTrue(changed)
        assertEquals(listOf(TableColumnAlignment.LEFT, TableColumnAlignment.RIGHT), aligned.alignments)
        assertFalse(aligned.settingAlignment(TableColumnAlignment.RIGHT, column = 1).second)
    }

    @Test
    fun tablePreviewRangeBacktracksAndCollapsesSubsequentRows() {
        val doc = buildString {
            append("Intro\n\n")
            append("  | H1 | H2 |\n")
            append("  | -- | -- |\n")
            append("  | v1 | v2 |  \n")
            append("\nAfter\n")
        }
        // Simulate Rust media.source_start pointing to first cell ("H1") rather than line start.
        val cellStart = doc.indexOf("H1")
        val tableEnd = doc.indexOf("v2 |") + "v2 |".length
        val range = checkNotNull(TableModel.previewRange(doc, cellStart, tableEnd - cellStart))
        assertEquals(doc.indexOf("  | H1"), range.start)
        assertEquals(doc.indexOf("\n\nAfter"), range.end)

        val projection = LivePreviewProjection(doc, emptyList())
        assertEquals(
            BlockLineMode.BLOCK_MEDIA_LINE,
            classifyBlockLineMode(2, projection.lineContent(2), listOf(range to true), projection),
        )
        assertEquals(
            BlockLineMode.COLLAPSED_LINE,
            classifyBlockLineMode(3, projection.lineContent(3), listOf(range to true), projection),
        )
        assertEquals(
            BlockLineMode.COLLAPSED_LINE,
            classifyBlockLineMode(4, projection.lineContent(4), listOf(range to true), projection),
        )
        assertEquals(
            BlockLineMode.TEXT_LINE,
            classifyBlockLineMode(5, projection.lineContent(5), listOf(range to true), projection),
        )

        // findTableAtOffset locates table when cursor sits inside header or body row.
        val found = checkNotNull(TableModel.findTableAtOffset(doc, doc.indexOf("v1")))
        assertEquals(doc.indexOf("  | H1"), found.first.start)
        assertEquals("  ", found.second.prefix)
        assertEquals(2, found.second.rowCount)
        assertNull(TableModel.findTableAtOffset(doc, doc.indexOf("After")))

        // Non-table gap rejects backtracking.
        assertNull(TableModel.previewRange("prefix | a | b |\n|---|---|\n", 7, 10))
        // Table starting right after leading quote/pipe.
        val quoted = "> | A | B |\n> |---|---|\n> | 1 | 2 |\n"
        val qRange = checkNotNull(TableModel.previewRange(quoted, quoted.indexOf('A'), quoted.length - quoted.indexOf('A')))
        assertEquals(SourceRange(0, quoted.length - 1), qRange)
    }

    @Test
    fun agentMarkdownParsesTablesStreamingFragmentsAndCodeBlocks() {
        val sample = buildString {
            append("Before\n\n")
            append("| Col | Center | Right |\n")
            append("| :--- | :---: | ---: |\n")
            append("| a\\|b | **hi** | 42 |\n")
            append("After without blank line\n\n")
            append("```kotlin title=\"demo\"\n")
            append("fun demo() = \"ok\"\n")
            append("```\n\n")
            append("Title\n")
            append("---\n")
            append("```rust\n")
            append("fn stream() {")
        }
        val blocks = agentMarkdownBlocks(sample)
        assertEquals(6, blocks.size)
        assertEquals(AgentMarkdownBlock.Text("Before"), blocks[0])
        assertEquals(
            AgentMarkdownBlock.Table(
                headers = listOf("Col", "Center", "Right"),
                alignments = listOf(TableColumnAlignment.LEFT, TableColumnAlignment.CENTER, TableColumnAlignment.RIGHT),
                rows = listOf(listOf("a\\|b", "**hi**", "42")),
            ),
            blocks[1],
        )
        assertEquals(AgentMarkdownBlock.Text("After without blank line"), blocks[2])
        assertEquals(AgentMarkdownBlock.CodeBlock("fun demo() = \"ok\"", language = "kotlin"), blocks[3])
        // Single-column `---` without pipes must not be misparsed as a table.
        assertEquals(AgentMarkdownBlock.Text("Title\n---"), blocks[4])
        // Unclosed streaming fenced code block still produces a CodeBlock card.
        assertEquals(AgentMarkdownBlock.CodeBlock("fn stream() {", language = "rust"), blocks[5])

        // Incomplete streaming table header stays plain text until delimiter completes.
        val partial = agentMarkdownBlocks("| A | B |\n| ---")
        assertEquals(1, partial.size)
        assertTrue(partial[0] is AgentMarkdownBlock.Text)

        // Backtick inside backtick fence info string is inline code, not a fenced block.
        val inlineFence = agentMarkdownBlocks("```foo`bar\nplain")
        assertTrue(inlineFence.single() is AgentMarkdownBlock.Text)

        // Empty streaming fence still produces a card with language label.
        val openingOnly = agentMarkdownBlocks("```python")
        assertEquals(listOf(AgentMarkdownBlock.CodeBlock("", language = "python")), openingOnly)
        assertNotNull(openingOnly.single())
    }
}
