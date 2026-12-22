// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.reader.editor.*
import io.github.groundgrounder.hortus.reader.state.SourceLines
import org.junit.Assert.*
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class LivePreviewProjectionTest {
    @Test
    fun selectionAndCompositionTrackPhysicalLinesAtNewlines() {
        val projection = LivePreviewProjection("one\r\ntwo\nthree\r", emptyList())
        assertEquals(4, projection.lineCount)
        assertEquals(setOf(0), projection.activeLines(SourceRange(4, 4), null))
        assertEquals(setOf(1), projection.activeLines(SourceRange(5, 5), null))
        assertEquals(setOf(0, 1), projection.activeLines(SourceRange(2, 9), null))
        assertEquals(setOf(0, 3), projection.activeLines(SourceRange(15, 15), SourceRange(1, 3)))
        assertEquals(setOf(0, 3), LivePreviewProjection.symmetricDifference(setOf(0, 1, 2), setOf(1, 2, 3)))
    }

    @Test
    fun onlySemanticAllowlistedMarkersAreHidden() {
        val text = "---\nfront: '**'\n---\n# Heading\n**Bold** [[Page]] `** literal`\n- [ ] Task\n***\n```text\n# code\n```\n$**math**$"
        val runs = mutableListOf<StyleRun>()
        fun mark(value: String, mask: Int, from: Int = 0) {
            val start = text.indexOf(value, from)
            require(start >= 0)
            runs.add(StyleRun(SourceRange(start, start + value.length), mask))
        }
        val marker = SourceMask.MARKER
        val frontEnd = text.indexOf("# Heading")
        runs.add(StyleRun(SourceRange(0, frontEnd), SourceMask.FRONTMATTER or marker))
        mark("# ", marker or (1 shl 24))
        mark("Heading", 1 shl 24)
        mark("**", marker, text.indexOf("**Bold"))
        mark("Bold", SourceMask.STRONG)
        mark("**", marker, text.indexOf("Bold") + 4)
        mark("[[", marker)
        mark("Page", SourceMask.WIKI or SourceMask.LINK)
        mark("]]", marker)
        mark("`", marker, text.indexOf("]]"))
        mark("** literal", SourceMask.INLINE_CODE)
        mark("`", marker, text.indexOf("literal"))
        mark("- [ ]", marker)
        mark("***", marker or SourceMask.RULE)
        mark("```text\n# code\n```", marker or SourceMask.FENCED_CODE)
        mark("**", marker or SourceMask.STRONG, text.indexOf('$'))
        val p = LivePreviewProjection(text, runs.sortedBy { it.range.start })
        fun hidden(line: Int, active: Set<Int> = emptySet(), reserved: List<SourceRange> = emptyList()) =
            p.hiddenMarkers(line, active, p.lineRuns(line), reserved).map { text.substring(it.start, it.end) }

        assertEquals(listOf("# "), hidden(3))
        assertEquals(listOf("**", "**", "[[", "]]", "`", "`"), hidden(4))
        assertTrue(hidden(4, setOf(4)).isEmpty())
        assertEquals("- [ ] ", p.taskMarker(5, p.lineRuns(5))?.let { text.substring(it.start, it.end) })
        assertEquals("***", p.rule(6, p.lineRuns(6))?.let { text.substring(it.start, it.end) })
        for (line in listOf(0, 1, 2, 7, 8, 9)) assertTrue(hidden(line).isEmpty())
        assertTrue(hidden(10, reserved = listOf(p.lineContent(10))).isEmpty())
    }

    @Test
    fun decodesPackedUtf16RunsAndRejectsMalformedRanges() {
        val packed = ByteBuffer.allocate(40).order(ByteOrder.LITTLE_ENDIAN)
            .putLong(0).putLong(2).putInt(0x06040101)
            .putLong(2).putLong(3).putInt(0)
            .array()
        assertEquals(
            listOf(StyleRun(SourceRange(0, 2), 0x06040101), StyleRun(SourceRange(2, 5), 0)),
            decodeSourceStyles(packed, "😀abc".length),
        )
        assertThrows(IllegalArgumentException::class.java) { decodeSourceStyles(packed.copyOf(39), 5) }
        assertThrows(IllegalArgumentException::class.java) { decodeSourceStyles(packed, 4) }
    }

    @Test
    fun emptyAndTrailingSourceLinesUseSafeRanges() {
        assertTrue(SourceLines(1, 1).offsets("").isEmpty())
        assertTrue(SourceLines(2, 4).offsets("a\r\n").isEmpty())
        assertEquals(3 until 5, SourceLines(2, 2).offsets("a\r\nb\nc"))
    }
}
