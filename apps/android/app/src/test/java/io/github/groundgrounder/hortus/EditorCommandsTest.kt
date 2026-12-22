// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.reader.editor.*
import org.junit.Assert.*
import org.junit.Test

class EditorCommandsTest {
    @Test
    fun continuesListsAndExitsEmptyItems() {
        for ((line, expected) in listOf("- item" to "- ", "  * item" to "  * ", "9. item" to "10. ", "- [x] done" to "- [ ] ")) {
            val original = "$line\n"
            val (range, inserted) = checkNotNull(EditorCommands.listContinuation(original, original.lastIndex))
            assertEquals(original + expected, original.replaceRange(range.start, range.end, inserted))
        }
        for (line in listOf("- ", "* ", "10. ", "- [ ] ")) {
            val (range, value) = checkNotNull(EditorCommands.listContinuation("a\n$line\n", line.length + 2))
            assertEquals(SourceRange(2, line.length + 3), range)
            assertEquals("", value)
        }
        assertNull(EditorCommands.listContinuation("paragraph\n", 9))
    }

    @Test
    fun typingMergesAndFormattingPreservesBothSelections() {
        val history = EditorHistory()
        history.record(EditorChange(0, "", "a", EditorSelection(0), EditorSelection(1)), 100)
        history.record(EditorChange(1, "", "b", EditorSelection(1), EditorSelection(2)), 140)
        val bold = EditorChange(0, "ab", "**ab**", EditorSelection(0, 2), EditorSelection(2, 4))
        history.record(bold)
        assertEquals(bold, history.undo())
        val typed = EditorChange(0, "", "ab", EditorSelection(0), EditorSelection(2))
        assertEquals(typed, history.undo())
        assertFalse(history.canUndo)
        assertEquals(typed, history.redo())
        assertEquals(bold, history.redo())
        assertFalse(history.canRedo)
        history.undo()
        history.record(EditorChange(2, "", "x", EditorSelection(2), EditorSelection(3)), 400)
        assertFalse(history.canRedo)
    }

    @Test
    fun searchIsCaseInsensitiveNonOverlappingAndHandlesEmptyQueries() {
        val text = "中文 AaaAa 中文 aAa"
        val matches = EditorCommands.matches(text, "aa")
        assertEquals(listOf(SourceRange(3, 5), SourceRange(5, 7), SourceRange(12, 14)), matches)
        val first = matches.first()
        assertEquals("中文 !aAa 中文 aAa", text.replaceRange(first.start, first.end, "!"))
        assertEquals("中文 !!a 中文 !a", EditorCommands.replaceAll(text, matches, "!"))
        assertEquals(2, EditorCommands.matches(text, "中文").size)
        assertTrue(EditorCommands.matches(text, "").isEmpty())
        assertEquals(text, EditorCommands.replaceAll(text, emptyList(), "!"))
    }

    @Test
    fun minimalReplacementKeepsSurrogatePairsWhole() {
        assertEquals(SourceRange(1, 3) to "😁", EditorCommands.difference("é😀字", "é😁字"))
        assertEquals(SourceRange(1, 1) to "😀", EditorCommands.difference("ab", "a😀b"))
        assertEquals(SourceRange(1, 3) to "", EditorCommands.difference("a😀b", "ab"))
    }

    @Test
    fun companionLexicalStylesRecognizeValuesCommentsAndQuotedCsvFields() {
        fun tokens(text: String, language: String?, extension: String) =
            PlainTextStyles.runs(text, language, extension).map { it.token to text.substring(it.range.start, it.range.end) }

        assertEquals(
            listOf(PlainToken.KEY to "name", PlainToken.STRING to "\"x#y\"", PlainToken.COMMENT to "# note", PlainToken.KEY to "count", PlainToken.NUMBER to "42"),
            tokens("name: \"x#y\" # note\ncount: 42", "yaml", "yml"),
        )
        assertEquals(
            listOf(PlainToken.KEY to "\"x\"", PlainToken.LITERAL to "null", PlainToken.KEY to "\"ok\"", PlainToken.LITERAL to "true"),
            tokens("{\"x\":null,\"ok\":true}", "json", "json"),
        )
        assertEquals(listOf(PlainToken.KEY to "flag", PlainToken.LITERAL to "false"), tokens("flag = false", "toml", "toml"))
        assertEquals(
            listOf(PlainToken.HEADER to "\"a,b\"", PlainToken.SEPARATOR to ",", PlainToken.HEADER to "c", PlainToken.SEPARATOR to ","),
            tokens("\"a,b\",c\r\nx,y", null, "csv"),
        )
        assertEquals(2, tokens("a\tb\n1\t2", null, "tsv").count { it.first == PlainToken.SEPARATOR })
        assertTrue(tokens("plain true 42", null, "txt").isEmpty())
    }
}
