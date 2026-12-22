// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.core.model.ReadingRun
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.reader.editor.LivePreviewProjection
import io.github.groundgrounder.hortus.reader.editor.PlainTextStyles
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.SourceMask
import io.github.groundgrounder.hortus.reader.editor.SourceRange
import io.github.groundgrounder.hortus.reader.editor.StyleRun
import io.github.groundgrounder.hortus.reader.editor.parseCalloutBlocks
import io.github.groundgrounder.hortus.reader.editor.parseFencedCodeBlocks
import io.github.groundgrounder.hortus.reader.editor.parseFrontmatterBlock
import io.github.groundgrounder.hortus.reader.ui.computeSidebarSplitPlan
import io.github.groundgrounder.hortus.reader.ui.displayOffsetToSourceOffset
import io.github.groundgrounder.hortus.reader.ui.headingScale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class And160FParityAndImeTest {
    @Test
    fun calloutBlocksRecognizeMultipleKindsAndStopAtBoundaries() {
        val doc = buildString {
            append("> [!WARNING] Caution title\n")
            append("> Second line\n")
            append("> Third line\n")
            append("\n")
            append("> [!TIP] Quick hint\n")
            append("> [!DANGER] Immediate split\n")
            append("> Follow up\n")
            append("Plain paragraph\n")
            append("```md\n")
            append("> [!EXAMPLE] Not a callout\n")
            append("```\n")
        }
        val runs = mutableListOf<StyleRun>()
        fun addRun(snippet: String, mask: Int) {
            val start = doc.indexOf(snippet)
            require(start >= 0) { "Missing snippet: $snippet" }
            runs.add(StyleRun(SourceRange(start, start + snippet.length), mask))
        }
        addRun("> [!WARNING] Caution title", SourceMask.CALLOUT or SourceMask.QUOTE)
        addRun("> Second line", SourceMask.QUOTE)
        addRun("> Third line", SourceMask.QUOTE)
        addRun("> [!TIP] Quick hint", SourceMask.CALLOUT or SourceMask.QUOTE)
        addRun("> [!DANGER] Immediate split", SourceMask.CALLOUT or SourceMask.QUOTE)
        addRun("> Follow up", SourceMask.QUOTE)
        addRun("```md\n> [!EXAMPLE] Not a callout\n```", SourceMask.FENCED_CODE or SourceMask.CODE_BLOCK)
        val projection = LivePreviewProjection(doc, runs.sortedBy { it.range.start })
        val fences = parseFencedCodeBlocks(doc, projection)
        val callouts = parseCalloutBlocks(doc, projection, fencedBlocks = fences)

        assertEquals(3, callouts.size)
        assertEquals("warning", callouts[0].kind)
        assertEquals(0, callouts[0].headerLine)
        assertEquals(0..2, callouts[0].lines)

        assertEquals("tip", callouts[1].kind)
        assertEquals(4, callouts[1].headerLine)
        assertEquals(4..4, callouts[1].lines)

        assertEquals("danger", callouts[2].kind)
        assertEquals(5, callouts[2].headerLine)
        assertEquals(5..6, callouts[2].lines)
    }

    @Test
    fun inlineLinksHideMarkersWhileExcludingImagesWikilinksAndInlineCode() {
        val line = "See [label](https://example.com/a_(b) \"t\") and ![pic](a.png) and [[Note]] and `[raw](u)`"
        val runs = mutableListOf<StyleRun>()
        fun mark(start: Int, length: Int, mask: Int) {
            runs.add(StyleRun(SourceRange(start, start + length), mask))
        }
        // [label](https://example.com/a_(b) "t")
        val linkStart = line.indexOf("[label]")
        val labelStart = linkStart + 1
        val labelEnd = labelStart + "label".length
        val urlEnd = line.indexOf(" and ![pic]")
        mark(linkStart, 1, SourceMask.MARKER)
        mark(labelStart, labelEnd - labelStart, SourceMask.LINK)
        mark(labelEnd, urlEnd - labelEnd, SourceMask.MARKER)

        // ![pic](a.png)
        val imgStart = line.indexOf("![pic]")
        val imgLabelStart = imgStart + 2
        val imgLabelEnd = imgLabelStart + "pic".length
        val imgEnd = line.indexOf(" and [[Note]]")
        mark(imgStart, 2, SourceMask.MARKER)
        mark(imgLabelStart, imgLabelEnd - imgLabelStart, SourceMask.IMAGE)
        mark(imgLabelEnd, imgEnd - imgLabelEnd, SourceMask.MARKER)

        // [[Note]]
        val wikiStart = line.indexOf("[[Note]]")
        mark(wikiStart, 2, SourceMask.MARKER)
        mark(wikiStart + 2, 4, SourceMask.WIKI or SourceMask.LINK)
        mark(wikiStart + 6, 2, SourceMask.MARKER)

        // `[raw](u)`
        val codeStart = line.indexOf("`[raw](u)`")
        mark(codeStart, 1, SourceMask.MARKER)
        mark(codeStart + 1, "[raw](u)".length, SourceMask.INLINE_CODE)
        mark(codeStart + "[raw](u)".length + 1, 1, SourceMask.MARKER)

        val projection = LivePreviewProjection(line, runs.sortedBy { it.range.start })
        val hiddenLink = projection.inlineLinkHiddenMarkers(0, projection.lineRuns(0))
            .map { line.substring(it.start, it.end) }
        assertEquals(listOf("[", "](https://example.com/a_(b) \"t\")"), hiddenLink)

        // Active line unfolds all markers including inline link URL.
        assertTrue(projection.hiddenMarkers(0, setOf(0), projection.lineRuns(0)).isEmpty())
    }

    @Test
    fun unorderedListBulletProjectsDashStarPlusAndExcludesTasksCodeAndRules() {
        val doc = "- dash\n  * star\n+ plus\n- [ ] task\n*italic*\n***\n```txt\n- code\n```"
        val runs = mutableListOf<StyleRun>()
        fun addRun(start: Int, end: Int, mask: Int) {
            runs.add(StyleRun(SourceRange(start, end), mask))
        }
        val projectionEmpty = LivePreviewProjection(doc, emptyList())
        // Line 0: "- " marker
        addRun(projectionEmpty.lineContent(0).start, projectionEmpty.lineContent(0).start + 2, SourceMask.MARKER)
        // Line 1: "  * " marker
        addRun(projectionEmpty.lineContent(1).start, projectionEmpty.lineContent(1).start + 4, SourceMask.MARKER)
        // Line 2: "+ " marker
        addRun(projectionEmpty.lineContent(2).start, projectionEmpty.lineContent(2).start + 2, SourceMask.MARKER)
        // Line 3: "- [ ]" task marker
        addRun(projectionEmpty.lineContent(3).start, projectionEmpty.lineContent(3).start + 5, SourceMask.MARKER)
        // Line 4: "*italic*" emphasis
        addRun(projectionEmpty.lineContent(4).start, projectionEmpty.lineContent(4).start + 1, SourceMask.MARKER or SourceMask.EMPHASIS)
        addRun(projectionEmpty.lineContent(4).start + 1, projectionEmpty.lineContent(4).end - 1, SourceMask.EMPHASIS)
        addRun(projectionEmpty.lineContent(4).end - 1, projectionEmpty.lineContent(4).end, SourceMask.MARKER or SourceMask.EMPHASIS)
        // Line 5: "***" rule
        addRun(projectionEmpty.lineContent(5).start, projectionEmpty.lineContent(5).end, SourceMask.MARKER or SourceMask.RULE)
        // Line 6-8: fenced code
        addRun(projectionEmpty.lineRange(6).start, projectionEmpty.lineRange(8).end, SourceMask.FENCED_CODE or SourceMask.CODE_BLOCK)

        val projection = LivePreviewProjection(doc, runs.sortedBy { it.range.start })
        assertEquals("-", projection.unorderedListBullet(0, projection.lineRuns(0))?.let { doc.substring(it.start, it.end) })
        assertEquals("*", projection.unorderedListBullet(1, projection.lineRuns(1))?.let { doc.substring(it.start, it.end) })
        assertEquals("+", projection.unorderedListBullet(2, projection.lineRuns(2))?.let { doc.substring(it.start, it.end) })
        assertNull(projection.unorderedListBullet(3, projection.lineRuns(3)))
        assertNull(projection.unorderedListBullet(4, projection.lineRuns(4)))
        assertNull(projection.unorderedListBullet(5, projection.lineRuns(5)))
        assertNull(projection.unorderedListBullet(7, projection.lineRuns(7)))
    }

    @Test
    fun fencedCodeBlocksAndExtendedLexerHighlightCommonLanguages() {
        val doc = buildString {
            append("Intro\n")
            append("```kotlin title=\"demo\"\n")
            append("fun greet(name: String) = \"hi\"\n")
            append("```\n")
            append("```\n")
            append("bare line\n")
            append("```\n")
            append("```mermaid\n")
            append("flowchart LR\n")
            append("```\n")
        }
        val projection = LivePreviewProjection(doc, emptyList())
        val blocks = parseFencedCodeBlocks(doc, projection)
        assertEquals(3, blocks.size)

        val kt = blocks[0]
        assertEquals("kotlin", kt.language)
        assertFalse(kt.isMermaid)
        assertEquals("kotlin", kt.languageRange?.let { doc.substring(it.start, it.end) })
        assertEquals("```", doc.substring(kt.fenceMarkerRange.start, kt.fenceMarkerRange.end))
        assertEquals(" title=\"demo\"", kt.trailingInfoRange?.let { doc.substring(it.start, it.end) })
        assertEquals(3, kt.closingLine)

        val bare = blocks[1]
        assertNull(bare.language)
        assertNull(bare.languageRange)
        assertEquals(4..6, bare.lines)

        assertTrue(blocks[2].isMermaid)

        // Extended lexical highlighting across Rust (lifetime vs char), Python, JS/TS, Shell, SQL.
        val rustCode = "fn main<'a>(x: &'a str) -> i32 { let c = 'z'; // note\n  42 }"
        val rustRuns = PlainTextStyles.runs(rustCode, "rs", "")
        fun tokensOf(code: String, runs: List<io.github.groundgrounder.hortus.reader.editor.PlainRun>) =
            runs.map { code.substring(it.range.start, it.range.end) to it.token }
        val rustTokens = tokensOf(rustCode, rustRuns)
        assertTrue(rustTokens.contains("fn" to PlainToken.KEYWORD))
        assertTrue(rustTokens.contains("i32" to PlainToken.TYPE))
        assertTrue(rustTokens.contains("'z'" to PlainToken.STRING))
        assertTrue(rustTokens.contains("// note" to PlainToken.COMMENT))
        assertTrue(rustTokens.contains("42" to PlainToken.NUMBER))
        assertTrue(rustTokens.none { it.first.startsWith("'a)") })

        val sqlCode = "SELECT count FROM notes WHERE title = 'it''s' -- filter\nLIMIT 10;"
        val sqlTokens = tokensOf(sqlCode, PlainTextStyles.runs(sqlCode, "sql", ""))
        assertTrue(sqlTokens.contains("SELECT" to PlainToken.KEYWORD))
        assertTrue(sqlTokens.contains("'it''s'" to PlainToken.STRING))
        assertTrue(sqlTokens.contains("-- filter" to PlainToken.COMMENT))
        assertTrue(sqlTokens.contains("10" to PlainToken.NUMBER))

        val pyCode = "def add(x: int):\n  # sum\n  return True\n"
        val pyTokens = tokensOf(pyCode, PlainTextStyles.runs(pyCode, "py", ""))
        assertTrue(pyTokens.contains("def" to PlainToken.KEYWORD))
        assertTrue(pyTokens.contains("int" to PlainToken.TYPE))
        assertTrue(pyTokens.contains("# sum" to PlainToken.COMMENT))
        assertTrue(pyTokens.contains("True" to PlainToken.LITERAL))

        val tsCode = "export const msg: string = `hi`; /* ok */"
        val tsTokens = tokensOf(tsCode, PlainTextStyles.runs(tsCode, "ts", ""))
        assertTrue(tsTokens.contains("export" to PlainToken.KEYWORD))
        assertTrue(tsTokens.contains("string" to PlainToken.TYPE))
        assertTrue(tsTokens.contains("`hi`" to PlainToken.STRING))
        assertTrue(tsTokens.contains("/* ok */" to PlainToken.COMMENT))

        val shCode = "if true; then echo \"ok\"; fi # end"
        val shTokens = tokensOf(shCode, PlainTextStyles.runs(shCode, "bash", ""))
        assertTrue(shTokens.contains("if" to PlainToken.KEYWORD))
        assertTrue(shTokens.contains("\"ok\"" to PlainToken.STRING))
        assertTrue(shTokens.contains("# end" to PlainToken.COMMENT))
    }

    @Test
    fun frontmatterCountsTopLevelPropertiesAndRejectsIncompleteBlocks() {
        val doc = buildString {
            append("---\n")
            append("title: Note\n")
            append("# comment line\n")
            append("tags:\n")
            append("  - alpha\n")
            append("  - beta\n")
            append("nested:\n")
            append("  child: value\n")
            append("日期: 2026-12-22\n")
            append("---\n")
            append("# Body\n")
        }
        val projection = LivePreviewProjection(doc, emptyList())
        val front = parseFrontmatterBlock(doc, projection)
        assertNotNull(front)
        assertEquals(0, front!!.openingLine)
        assertEquals(9, front.closingLine)
        assertEquals(4, front.propertyCount)

        val unclosed = "---\ntitle: Oops\n# Body\n"
        assertNull(parseFrontmatterBlock(unclosed, LivePreviewProjection(unclosed, emptyList())))

        val notAtStart = "\n---\ntitle: Mid\n---\n"
        assertNull(parseFrontmatterBlock(notAtStart, LivePreviewProjection(notAtStart, emptyList())))

        // Ellipsis closing marker is also supported per Rust body_start.
        val ellipsis = "---\na: 1\nb: 2\n...\nBody\n"
        val parsedEllipsis = parseFrontmatterBlock(ellipsis, LivePreviewProjection(ellipsis, emptyList()))
        assertNotNull(parsedEllipsis)
        assertEquals(2, parsedEllipsis!!.propertyCount)
        assertEquals(3, parsedEllipsis.closingLine)
    }

    @Test
    fun sidebarSplitPlanProtectsFocusedGroupWhenKeyboardIsVisibleAndRestoresFraction() {
        // Keyboard hidden: keeps requested upper fraction.
        val resting = computeSidebarSplitPlan(
            groupCount = 2,
            totalHeightDp = 700f,
            handleHeightDp = 7f,
            minGroupHeightDp = 110f,
            minFocusedHeightDp = 240f,
            requestedUpperFraction = 0.6f,
            imeVisible = false,
            focusedGroupIndex = null,
        )
        assertTrue(resting.showUpper && resting.showLower && resting.showHandle)
        assertEquals((700f - 7f) * 0.6f, resting.upperHeightDp, 0.01f)

        // Keyboard visible with room for both groups: lower Agent group gets clamped up to minFocusedHeightDp.
        val lifted = computeSidebarSplitPlan(
            groupCount = 2,
            totalHeightDp = 400f,
            handleHeightDp = 7f,
            minGroupHeightDp = 110f,
            minFocusedHeightDp = 240f,
            requestedUpperFraction = 0.65f,
            imeVisible = true,
            focusedGroupIndex = 1,
        )
        assertTrue(lifted.showUpper && lifted.showLower && lifted.showHandle)
        assertEquals(240f, lifted.lowerHeightDp, 0.01f)
        assertEquals(400f - 7f - 240f, lifted.upperHeightDp, 0.01f)

        // Keyboard visible with tight space: collapses upper group so lower Agent group gets full height.
        val collapsedUpper = computeSidebarSplitPlan(
            groupCount = 2,
            totalHeightDp = 300f,
            handleHeightDp = 7f,
            minGroupHeightDp = 110f,
            minFocusedHeightDp = 240f,
            requestedUpperFraction = 0.5f,
            imeVisible = true,
            focusedGroupIndex = 1,
        )
        assertFalse(collapsedUpper.showUpper)
        assertTrue(collapsedUpper.showLower)
        assertFalse(collapsedUpper.showHandle)
        assertEquals(300f, collapsedUpper.lowerHeightDp, 0.01f)

        // Keyboard dismissed: exact original ratio is restored.
        val restored = computeSidebarSplitPlan(
            groupCount = 2,
            totalHeightDp = 700f,
            handleHeightDp = 7f,
            minGroupHeightDp = 110f,
            minFocusedHeightDp = 240f,
            requestedUpperFraction = 0.6f,
            imeVisible = false,
            focusedGroupIndex = null,
        )
        assertEquals(resting, restored)
    }

    @Test
    fun displayOffsetMapsBackToSourceOffsetAndHeadingScalesMatchReader() {
        val item = TextItem(
            key = "p1",
            blockId = 1L,
            sourceStart = 10,
            sourceLength = 14, // "**bold** plain"
            displayStart = 20,
            text = "bold plain",
            runs = listOf(
                ReadingRun(displayStart = 20, displayEnd = 24, sourceStart = 2, sourceEnd = 6, mask = 0),
                ReadingRun(displayStart = 24, displayEnd = 30, sourceStart = 8, sourceEnd = 14, mask = 0),
            ),
            headingLevel = 0,
            quote = false,
            callout = null,
            code = false,
            fenced = false,
            rule = false,
            taskLine = false,
            links = emptyList(),
            tags = emptyList(),
            inlineMath = emptyList(),
            inlineImages = emptyList(),
        )
        assertEquals(12, displayOffsetToSourceOffset(item, 0, 50))
        assertEquals(14, displayOffsetToSourceOffset(item, 2, 50))
        assertEquals(19, displayOffsetToSourceOffset(item, 5, 50))
        assertEquals(24, displayOffsetToSourceOffset(item, 10, 50))

        // Heading scales match Reader TextSpannableBuilder contract.
        assertEquals(1.6f, headingScale(1), 0.0001f)
        assertEquals(1.35f, headingScale(2), 0.0001f)
        assertEquals(1.15f, headingScale(3), 0.0001f)
        assertEquals(1.0f, headingScale(4), 0.0001f)
        assertEquals(1.0f, headingScale(5), 0.0001f)
        assertEquals(1.0f, headingScale(6), 0.0001f)
    }
}
