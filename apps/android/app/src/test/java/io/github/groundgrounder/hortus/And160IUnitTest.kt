// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.core.DocumentHeading
import io.github.groundgrounder.hortus.core.DocumentIssue
import io.github.groundgrounder.hortus.core.DocumentOutline
import io.github.groundgrounder.hortus.core.MediaRun
import io.github.groundgrounder.hortus.reader.state.ExternalRefreshDecision
import io.github.groundgrounder.hortus.reader.state.decideExternalRefresh
import io.github.groundgrounder.hortus.reader.state.mapDocumentIssueToEditorIssue
import io.github.groundgrounder.hortus.core.model.DecodedReadingModel
import io.github.groundgrounder.hortus.core.model.MASK_LINK
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.ReadingBlock
import io.github.groundgrounder.hortus.core.model.ReadingRun
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.data.ImageLoader
import io.github.groundgrounder.hortus.data.ManagedVaultHandle
import io.github.groundgrounder.hortus.reader.editor.EditorHeavyDocPolicy
import io.github.groundgrounder.hortus.reader.editor.EditorWindowState
import io.github.groundgrounder.hortus.reader.editor.FORMAT_CONTEXT_WINDOW_MAX_CHARS
import io.github.groundgrounder.hortus.reader.editor.HEAVY_DOC_MAX_CHARS
import io.github.groundgrounder.hortus.reader.editor.HEAVY_DOC_MAX_LINES
import io.github.groundgrounder.hortus.reader.editor.LONG_LINE_MAX_CHARS
import io.github.groundgrounder.hortus.reader.editor.LivePreviewProjection
import io.github.groundgrounder.hortus.reader.editor.PlainTextStyles
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.PrefixFenceState
import io.github.groundgrounder.hortus.reader.editor.SourceMask
import io.github.groundgrounder.hortus.reader.editor.SourceRange
import io.github.groundgrounder.hortus.reader.editor.StyleRun
import io.github.groundgrounder.hortus.reader.editor.WINDOW_LONG_LINE_CHARS
import io.github.groundgrounder.hortus.reader.editor.WINDOW_MAX_CHARS
import io.github.groundgrounder.hortus.reader.editor.WindowedTextBuffer
import io.github.groundgrounder.hortus.reader.editor.parseFencedCodeBlocks
import io.github.groundgrounder.hortus.reader.editor.resolvePreviewWindow
import io.github.groundgrounder.hortus.reader.editor.selectWindowedRanges
import io.github.groundgrounder.hortus.reader.render.DiagramExporter
import io.github.groundgrounder.hortus.reader.state.ReaderNavigation
import io.github.groundgrounder.hortus.reader.state.SourceLines
import io.github.groundgrounder.hortus.reader.ui.ExtractedMarkdownLink
import io.github.groundgrounder.hortus.reader.ui.ExtractedWikiLink
import io.github.groundgrounder.hortus.reader.ui.PreparedInlineCell
import io.github.groundgrounder.hortus.reader.ui.PreparedInlineLink
import io.github.groundgrounder.hortus.reader.ui.PreparedInlineRun
import io.github.groundgrounder.hortus.reader.ui.TableCellLinkExtractor
import io.github.groundgrounder.hortus.reader.ui.TableCellLinks
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class And160IUnitTest {
    // --- M1: D1 Heavy Document Policy, Linear Scanner, UTF-8 Offset Mapping, Windowing ---

    @Test
    fun heavyDocumentThresholdsRouteCorrectly() {
        val empty = EditorHeavyDocPolicy.measureDocument("")
        assertEquals(0, empty.length)
        assertEquals(1, empty.lineCount)
        assertFalse(empty.isHeavy)
        assertFalse(empty.hasLongLines)

        val normal = EditorHeavyDocPolicy.measureDocument("# Title\n\nBody line.\r\nLast.")
        assertEquals(4, normal.lineCount)
        assertFalse(normal.isHeavy)
        assertFalse(normal.hasLongLines)

        val overChars = "a".repeat(HEAVY_DOC_MAX_CHARS + 1)
        val charMetrics = EditorHeavyDocPolicy.measureDocument(overChars)
        assertTrue(charMetrics.isHeavy)
        assertTrue(charMetrics.hasLongLines)

        val overLines = buildString {
            repeat(HEAVY_DOC_MAX_LINES) { append("x\n") }
            append("tail")
        }
        val lineMetrics = EditorHeavyDocPolicy.measureDocument(overLines)
        assertEquals(HEAVY_DOC_MAX_LINES + 1, lineMetrics.lineCount)
        assertTrue(lineMetrics.isHeavy)
        assertFalse(lineMetrics.hasLongLines)

        val longLineOnly = "a".repeat(LONG_LINE_MAX_CHARS + 10)
        val longLineMetrics = EditorHeavyDocPolicy.measureDocument(longLineOnly)
        assertFalse(longLineMetrics.isHeavy)
        assertTrue(longLineMetrics.hasLongLines)
    }

    @Test
    fun tableDegradationChecksCellsHeightAndOverflow() {
        assertFalse(EditorHeavyDocPolicy.shouldDegradeTable(rows = 10, columns = 5, estimatedHeightPx = 500f))
        assertTrue(EditorHeavyDocPolicy.shouldDegradeTable(rows = 30, columns = 8, estimatedHeightPx = 500f))
        assertTrue(EditorHeavyDocPolicy.shouldDegradeTable(rows = 5, columns = 2, estimatedHeightPx = 2_500f))
        assertTrue(EditorHeavyDocPolicy.shouldDegradeTable(rows = 100_000, columns = 100_000, estimatedHeightPx = 100f))
    }

    @Test
    fun plainTextConfigurationHandlesLongQuotedStringsLinearlyWithoutStackOverflow() {
        val longEscaped = buildString {
            append("key: \"")
            repeat(12_500) { append("a\\\"") }
            append("\"\n")
            append("unterminated: '")
            repeat(10_000) { append("b''") }
        }
        val runs = PlainTextStyles.runs(longEscaped, "yaml", "yaml")
        assertTrue(runs.any { it.token == PlainToken.KEY })
        assertTrue(runs.count { it.token == PlainToken.STRING } == 2)
    }

    @Test
    fun utf8ByteOffsetsConvertInSinglePassAcrossAsciiCjkAndEmoji() {
        val text = "ab中文😀!\n```mermaid\nA-->B\n```"
        val utf8 = text.toByteArray(Charsets.UTF_8)
        val expectedFenceStart = text.indexOf("```mermaid")
        val expectedFenceEnd = text.length
        val fenceStartByte = text.substring(0, expectedFenceStart).toByteArray(Charsets.UTF_8).size
        val fenceEndByte = utf8.size
        val targets = intArrayOf(0, fenceStartByte, fenceEndByte, 9999)
        val converted = EditorHeavyDocPolicy.utf8ByteOffsetsToUtf16(text, targets)
        assertArrayEquals(intArrayOf(0, expectedFenceStart, expectedFenceEnd, -1), converted)
    }

    @Test
    fun formatContextWindowSlicesLineAlignedAroundSelection() {
        val small = "# Head\nBody\n"
        val smallWin = EditorHeavyDocPolicy.sliceFormatContextWindow(small, 2, 6)
        assertNotNull(smallWin)
        assertEquals(small, smallWin!!.text)
        assertEquals(2, smallWin.selStart)
        assertEquals(6, smallWin.selEnd)

        val line = "0123456789abcdef\n"
        val big = line.repeat(2_000) // ~34 KB
        val selStart = big.length / 2
        val selEnd = selStart + 5
        val bigWin = EditorHeavyDocPolicy.sliceFormatContextWindow(big, selStart, selEnd, radiusChars = 1_024)
        assertNotNull(bigWin)
        assertTrue(bigWin!!.text.length < 4_096)
        assertEquals(big.substring(selStart, selEnd), bigWin.text.substring(bigWin.selStart, bigWin.selEnd))

        assertNull(EditorHeavyDocPolicy.sliceFormatContextWindow(big, 0, 10_000, radiusChars = 1_024))
    }

    @Test
    fun clampUtf16OffsetProtectsSurrogatePairs() {
        val emoji = "a😀b"
        assertEquals(1, EditorHeavyDocPolicy.clampUtf16Offset(emoji, 2))
        assertEquals(3, EditorHeavyDocPolicy.clampUtf16Offset(emoji, 3))
    }

    @Test
    fun livePreviewProjectionSkipsLongLinesAndHandlesUnmatchedBrackets() {
        val longLine = "**bold** ".repeat(1_200)
        val runs = listOf(StyleRun(SourceRange(0, 2), SourceMask.MARKER or SourceMask.STRONG))
        val projection = LivePreviewProjection(longLine, runs)
        assertTrue(projection.hiddenMarkers(0, emptySet(), projection.lineRuns(0)).isEmpty())

        val unmatched = "[".repeat(400)
        val unmatchedProjection = LivePreviewProjection(unmatched, emptyList())
        assertTrue(unmatchedProjection.inlineLinkHiddenMarkers(0, emptyList()).isEmpty())
    }

    @Test
    fun livePreviewInlineLinksHideAfterUnclosedMarkersAndStayLinear() {
        fun linkRuns(text: String, vararg links: Triple<Int, Int, Int>): List<StyleRun> =
            links.flatMap { (open, closeBracket, closeParen) ->
                listOf(
                    StyleRun(SourceRange(open, open + 1), SourceMask.MARKER),
                    StyleRun(SourceRange(open + 1, closeBracket), SourceMask.LINK),
                    StyleRun(SourceRange(closeBracket, closeParen + 1), SourceMask.MARKER),
                )
            }.sortedBy { it.range.start }

        fun hiddenLinks(text: String, vararg links: Triple<Int, Int, Int>): List<SourceRange> {
            val runs = linkRuns(text, *links)
            val projection = LivePreviewProjection(text, runs)
            return projection.inlineLinkHiddenMarkers(0, projection.lineRuns(0))
        }

        val leadingBracket = "see [ abc [x](y)"
        assertEquals(
            listOf(SourceRange(10, 11), SourceRange(12, 16)),
            hiddenLinks(leadingBracket, Triple(10, 12, 15)),
        )

        val unclosedParen = "see [a](unclosed [c](d)"
        assertEquals(
            listOf(SourceRange(17, 18), SourceRange(19, 23)),
            hiddenLinks(unclosedParen, Triple(4, 6, 6), Triple(17, 19, 22)),
        )

        val innerParen = "see [a](unclosed (inner) [c](d)"
        assertEquals(
            listOf(SourceRange(25, 26), SourceRange(27, 31)),
            hiddenLinks(innerParen, Triple(4, 6, 23), Triple(25, 27, 30)),
        )

        val doubleLink = "see [a](b) and [c](d)"
        assertEquals(
            listOf(
                SourceRange(4, 5), SourceRange(6, 10),
                SourceRange(15, 16), SourceRange(17, 21),
            ),
            hiddenLinks(doubleLink, Triple(4, 6, 9), Triple(15, 17, 20)),
        )

        val quotedDestination = "[x](\"a)b\")"
        assertEquals(
            listOf(SourceRange(0, 1), SourceRange(2, 10)),
            hiddenLinks(quotedDestination, Triple(0, 2, 9)),
        )
        val unclosedQuote = "[x](\"a)b)"
        assertTrue(hiddenLinks(unclosedQuote, Triple(0, 2, 8)).isEmpty())
        val quotedLine = "\"see [x](y)\""
        assertEquals(
            listOf(SourceRange(5, 6), SourceRange(7, 11)),
            hiddenLinks(quotedLine, Triple(5, 7, 10)),
        )

        val stress = "[a](".repeat(2_000)
        assertEquals(8_000, stress.length)
        val stressProjection = LivePreviewProjection(stress, emptyList())
        assertTrue(stressProjection.inlineLinkHiddenMarkers(0, emptyList()).isEmpty())
        val started = System.nanoTime()
        repeat(400) {
            assertTrue(stressProjection.inlineLinkHiddenMarkers(0, emptyList()).isEmpty())
        }
        val elapsedMs = (System.nanoTime() - started) / 1_000_000
        assertTrue("linear scan took ${elapsedMs}ms", elapsedMs < 3_000)
    }

    // --- M2: D2 ScrollTarget requestId, sourceAnchor, heading precedence ---

    @Test
    fun navigationScrollTargetAssignsUniqueRequestIdsAndPrioritizesHeading() {
        val source = "# One\n\nPara one.\n\n## Two\n\nPara two.\n"
        val h1Start = source.indexOf("# One")
        val h2Start = source.indexOf("## Two")
        val p2Start = source.indexOf("Para two.")
        val block0 = ReadingBlock(1L, 0, source.indexOf("## Two"), 0, source.indexOf("## Two"), emptyList(), false)
        val block1 = ReadingBlock(2L, h2Start, source.length - h2Start, h2Start, source.length - h2Start, emptyList(), false)
        val model = DecodedReadingModel(1L, 1L, source, listOf(block0, block1), 2)
        val item0 = TextItem("x1_0", 1L, 0, block0.sourceLength, "# One", 0, emptyList(), 1, false, false, false, false, null, emptyList(), emptyList(), emptyList(), emptyList(), false)
        val item1 = TextItem("x2_0", 2L, h2Start, block1.sourceLength, "## Two", h2Start, emptyList(), 2, false, false, false, false, null, emptyList(), emptyList(), emptyList(), emptyList(), false)
        val content = NoteContent(
            vaultPath = "/v",
            path = "Note.md",
            revision = 1L,
            model = model,
            items = listOf(item0, item1),
            media = emptyList(),
            math = emptyList(),
            knowledge = io.github.groundgrounder.hortus.core.KnowledgeMarkupInfo(emptyList(), emptyList()),
            sourceText = source,
            outline = DocumentOutline(1uL, listOf(DocumentHeading(1u, "One", h1Start.toULong()), DocumentHeading(2u, "Two", h2Start.toULong()))),
            readOnlyReason = null,
            diagramBlocks = emptyList(),
            width = 700,
            bodySize = 17f,
            isMmd = false,
        )

        val nav = ReaderNavigation()
        val first = nav.headingTarget(content, "Two")
        val second = nav.headingTarget(content, "Two")
        assertNotNull(first)
        assertNotNull(second)
        assertNotEquals(first!!.requestId, second!!.requestId)
        assertEquals(h2Start, first.sourceAnchor)

        // Historical anchor on block 1 should NOT override explicit heading "One".
        nav.updateAnchor("Note.md", 2L, 120)
        val explicit = nav.scrollTargetFor(content, "One", restoreAnchor = true)
        assertNotNull(explicit)
        assertEquals(0, explicit!!.itemIndex)
        assertEquals(h1Start, explicit.sourceAnchor)

        val offsetTarget = nav.sourceOffsetTarget(content, p2Start)
        assertNotNull(offsetTarget)
        assertEquals(p2Start, offsetTarget!!.sourceAnchor)

        val lineTarget = nav.sourceLineTarget(content, SourceLines(5, 5))
        assertNotNull(lineTarget)
        assertEquals(h2Start, lineTarget!!.sourceAnchor)
    }

    // --- M3: D3 TableCellLinks extraction & geometric hit testing ---

    private val fakeExtractor = object : TableCellLinkExtractor {
        override fun extractWiki(text: String, utf16Offset: Int): ExtractedWikiLink? {
            if (!text.startsWith("[[") || !text.endsWith("]]")) return null
            val inner = text.removePrefix("[[").removeSuffix("]]").substringBefore('|')
            val target = inner.substringBefore('#')
            val heading = inner.substringAfter('#', "").ifEmpty { null }
            return ExtractedWikiLink(target, heading)
        }

        override fun extractMarkdown(text: String, utf16Offset: Int): ExtractedMarkdownLink? {
            if (utf16Offset !in text.indices) return null
            var search = 0
            while (search < text.length) {
                val open = text.indexOf('[', search).takeIf { it >= 0 } ?: return null
                val closeBracket = text.indexOf(']', open + 1).takeIf { it > open } ?: return null
                if (text.getOrNull(closeBracket + 1) == '(') {
                    val closeParen = text.indexOf(')', closeBracket + 2).takeIf { it > closeBracket + 2 } ?: return null
                    if (utf16Offset in open..closeParen) {
                        return ExtractedMarkdownLink(text.substring(closeBracket + 2, closeParen), "inline")
                    }
                    search = closeParen + 1
                } else {
                    search = open + 1
                }
            }
            return null
        }

        override fun prepareInline(markdown: String): PreparedInlineCell? {
            // Simple deterministic stub supporting "X " + "[[A]] · [[B#H|Alias]]" and "X [[A]] · [Doc](doc.md)".
            return when (markdown) {
                "X [[A]] · [[B#H|Alias]]" -> PreparedInlineCell(
                    text = "X A · Alias",
                    runs = listOf(
                        PreparedInlineRun(0, 2, 0, 2, 0),
                        PreparedInlineRun(2, 1, 4, 1, MASK_LINK),
                        PreparedInlineRun(3, 3, 7, 3, 0),
                        PreparedInlineRun(6, 5, 16, 5, MASK_LINK),
                    ),
                    links = listOf(
                        PreparedInlineLink(2, 5, "A", null, null, "wiki", null, false),
                        PreparedInlineLink(10, 13, "B", "H", "Alias", "wiki", null, false),
                    ),
                )
                "X [[A]] · [Doc](doc.md)" -> PreparedInlineCell(
                    text = "X A · Doc",
                    runs = listOf(
                        PreparedInlineRun(0, 2, 0, 2, 0),
                        PreparedInlineRun(2, 1, 4, 1, MASK_LINK),
                        PreparedInlineRun(3, 3, 7, 3, 0),
                        PreparedInlineRun(6, 3, 11, 3, MASK_LINK),
                    ),
                    links = listOf(
                        PreparedInlineLink(2, 5, "A", null, null, "wiki", null, false),
                    ),
                )
                else -> null
            }
        }
    }

    @Test
    fun tableCellLinksExtractAllSupportedFormatsAndRejectMismatch() {
        // Bare wikilink
        val bare = TableCellLinks.extractForCell(
            "[[01-target]]",
            "01-target",
            listOf(MediaRun(0uL, 9uL, MASK_LINK.toUInt())),
            fakeExtractor,
        )
        assertEquals(1, bare.size)
        assertEquals("01-target", bare[0].target)
        assertNull(bare[0].heading)

        // #heading and #L42
        val lineRef = TableCellLinks.extractForCell(
            "[[01-target#L42]]",
            "01-target#L42",
            listOf(MediaRun(0uL, 13uL, MASK_LINK.toUInt())),
            fakeExtractor,
        )
        assertEquals(1, lineRef.size)
        assertEquals("01-target", lineRef[0].target)
        assertEquals("L42", lineRef[0].heading)

        // Alias with escaped pipe inside GFM table cell
        val aliased = TableCellLinks.extractForCell(
            "[[02-target#heading\\|别名]]",
            "别名",
            listOf(MediaRun(0uL, 2uL, MASK_LINK.toUInt())),
            fakeExtractor,
        )
        assertEquals(1, aliased.size)
        assertEquals("02-target", aliased[0].target)
        assertEquals("heading", aliased[0].heading)
        assertEquals("别名", aliased[0].alias)

        // Inline Markdown link
        val mdLink = TableCellLinks.extractForCell(
            "[Guide](docs/guide.md)",
            "Guide",
            listOf(MediaRun(0uL, 5uL, MASK_LINK.toUInt())),
            fakeExtractor,
        )
        assertEquals(1, mdLink.size)
        assertEquals("markdown_direct", mdLink[0].resolution)
        assertEquals("docs/guide.md", mdLink[0].target)

        // Multi-link cell (two wikilinks)
        val multiWiki = TableCellLinks.extractForCell(
            "[[A]] · [[B#H|Alias]]",
            "A · Alias",
            listOf(
                MediaRun(0uL, 1uL, MASK_LINK.toUInt()),
                MediaRun(4uL, 5uL, MASK_LINK.toUInt()),
            ),
            fakeExtractor,
        )
        assertEquals(2, multiWiki.size)
        assertEquals("A", multiWiki[0].target)
        assertEquals("B", multiWiki[1].target)
        assertEquals("H", multiWiki[1].heading)

        // Multi-link cell (wikilink + inline markdown link)
        val mixed = TableCellLinks.extractForCell(
            "[[A]] · [Doc](doc.md)",
            "A · Doc",
            listOf(
                MediaRun(0uL, 1uL, MASK_LINK.toUInt()),
                MediaRun(4uL, 3uL, MASK_LINK.toUInt()),
            ),
            fakeExtractor,
        )
        assertEquals(2, mixed.size)
        assertEquals("A", mixed[0].target)
        assertEquals("doc.md", mixed[1].target)
        assertEquals("markdown_direct", mixed[1].resolution)

        // Mismatch refuses to guess
        val mismatched = TableCellLinks.extractForCell(
            "[[A]]",
            "DifferentText",
            listOf(MediaRun(0uL, 13uL, MASK_LINK.toUInt())),
            fakeExtractor,
        )
        assertTrue(mismatched.isEmpty())

        // No link runs
        val plain = TableCellLinks.extractForCell("plain text", "plain text", emptyList(), fakeExtractor)
        assertTrue(plain.isEmpty())
    }

    @Test
    fun tableCellHitTestRespectsAlignmentAndPadding() {
        val columns = listOf(100f, 100f, 100f)
        val rowHeights = listOf(40f, 40f)
        val alignments = listOf(0, 1, 2) // left, center, right
        val layoutWidth = { _: Int, _: Int -> 40f }

        // Inside padding returns null
        assertNull(TableCellLinks.hitTestCell(5f, 20f, columns, rowHeights, alignments, layoutWidth, 10f, 8f))
        assertNull(TableCellLinks.hitTestCell(20f, 4f, columns, rowHeights, alignments, layoutWidth, 10f, 8f))

        // Left-aligned col 0: content spans [10, 50]
        val hitLeft = TableCellLinks.hitTestCell(25f, 20f, columns, rowHeights, alignments, layoutWidth, 10f, 8f)
        assertNotNull(hitLeft)
        assertEquals(0, hitLeft!!.row)
        assertEquals(0, hitLeft.column)
        assertEquals(15f, hitLeft.localX, 0.01f)

        // Center-aligned col 1: available=80, layout=40 -> offset=20 -> content spans [130, 170]
        assertNull(TableCellLinks.hitTestCell(115f, 55f, columns, rowHeights, alignments, layoutWidth, 10f, 8f))
        val hitCenter = TableCellLinks.hitTestCell(140f, 55f, columns, rowHeights, alignments, layoutWidth, 10f, 8f)
        assertNotNull(hitCenter)
        assertEquals(1, hitCenter!!.row)
        assertEquals(1, hitCenter.column)
        assertEquals(10f, hitCenter.localX, 0.01f)

        // Right-aligned col 2: available=80, layout=40 -> offset=40 -> content spans [250, 290]
        val hitRight = TableCellLinks.hitTestCell(260f, 20f, columns, rowHeights, alignments, layoutWidth, 10f, 8f)
        assertNotNull(hitRight)
        assertEquals(2, hitRight!!.column)
        assertEquals(10f, hitRight.localX, 0.01f)
    }

    // --- M4: Pixel budgets & ManagedVaultHandle concurrency ---

    @Test
    fun imageLoaderAndDiagramExporterEnforcePixelCaps() {
        assertEquals(16 * 1024 * 1024, ImageLoader.computeCacheBudgetBytes(64))
        assertEquals(32 * 1024 * 1024, ImageLoader.computeCacheBudgetBytes(256))
        assertEquals(48 * 1024 * 1024, ImageLoader.computeCacheBudgetBytes(1024))

        // Ultra-tall bitmap (1000 x 20000) must stay within MAX_IMAGE_PIXELS and MAX_IMAGE_DIMENSION_PX.
        val tallPlan = ImageLoader.computeBitmapDecodePlan(1000, 20_000, 1000)
        assertNotNull(tallPlan)
        assertTrue(tallPlan!!.outputHeight <= ImageLoader.MAX_IMAGE_DIMENSION_PX)
        assertTrue(tallPlan.outputWidth.toLong() * tallPlan.outputHeight.toLong() <= ImageLoader.MAX_IMAGE_PIXELS)

        // 8192 x 8192 SVG must clamp down cleanly.
        val svgSize = ImageLoader.computeSvgOutputSize(8192f, 8192f, 8192)
        assertNotNull(svgSize)
        assertTrue(svgSize!!.first <= ImageLoader.MAX_IMAGE_DIMENSION_PX)
        assertTrue(svgSize.second <= ImageLoader.MAX_IMAGE_DIMENSION_PX)
        assertTrue(svgSize.first.toLong() * svgSize.second.toLong() <= ImageLoader.MAX_IMAGE_PIXELS)

        val exportPlan = DiagramExporter.computeExportBitmapPlan(4000.0, 4000.0, requestedScale = 2f)
        assertTrue(exportPlan.widthPx <= DiagramExporter.MAX_EXPORT_DIMENSION_PX)
        assertTrue(exportPlan.heightPx <= DiagramExporter.MAX_EXPORT_DIMENSION_PX)
        assertTrue(exportPlan.widthPx.toLong() * exportPlan.heightPx.toLong() <= DiagramExporter.MAX_EXPORT_PIXELS)
    }

    @Test(expected = IllegalArgumentException::class)
    fun diagramExporterRejectsNonFiniteSize() {
        DiagramExporter.computeExportBitmapPlan(Double.NaN, 100.0)
    }

    @Test
    fun managedVaultHandleClosesExactlyOnceAfterConcurrentCallsExit() {
        val stopCount = AtomicInteger(0)
        val closeCount = AtomicInteger(0)
        val insideCall = CountDownLatch(1)
        val allowFinish = CountDownLatch(1)

        val managed = ManagedVaultHandle(
            handle = Any(),
            stopWatching = { stopCount.incrementAndGet() },
            closeNative = { closeCount.incrementAndGet() },
        )

        val executor = Executors.newSingleThreadExecutor()
        try {
            val future = executor.submit {
                assertTrue(managed.tryAcquire())
                insideCall.countDown()
                allowFinish.await(5, TimeUnit.SECONDS)
                managed.release()
            }
            assertTrue(insideCall.await(5, TimeUnit.SECONDS))
            managed.retire()
            assertEquals(1, stopCount.get())
            assertEquals(0, closeCount.get())
            assertFalse(managed.tryAcquire())

            allowFinish.countDown()
            future.get(5, TimeUnit.SECONDS)
            assertEquals(1, closeCount.get())
            managed.retire()
            assertEquals(1, closeCount.get())
            assertTrue(managed.isClosed)
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun recoveryIssueAndExternalRefreshRaceDecisionsAreSafe() {
        // DocumentIssue.RECOVERY must map to "recovery", never "save_failed".
        assertEquals("recovery", mapDocumentIssueToEditorIssue(DocumentIssue.RECOVERY))
        assertEquals("save_failed", mapDocumentIssueToEditorIssue(DocumentIssue.SAVE_FAILED))
        assertEquals("conflict", mapDocumentIssueToEditorIssue(DocumentIssue.CONFLICT))
        assertEquals("missing", mapDocumentIssueToEditorIssue(DocumentIssue.MISSING))
        assertNull(mapDocumentIssueToEditorIssue(DocumentIssue.NONE))

        // Unchanged clean session accepts external update.
        assertEquals(
            ExternalRefreshDecision.APPLY,
            decideExternalRefresh(
                stillActive = true,
                sameSession = true,
                expectedGeneration = 3L,
                currentGeneration = 3L,
                accepted = true,
                dirty = false,
                composing = false,
            ),
        )
        // Typing while acceptExternal was suspended must NOT overwrite user input with dirty=false.
        assertEquals(
            ExternalRefreshDecision.KEEP_CONFLICT,
            decideExternalRefresh(
                stillActive = true,
                sameSession = true,
                expectedGeneration = 3L,
                currentGeneration = 4L,
                accepted = true,
                dirty = false,
                composing = false,
            ),
        )
        // Failed acceptExternal or active composition keeps conflict state.
        assertEquals(
            ExternalRefreshDecision.KEEP_CONFLICT,
            decideExternalRefresh(true, true, 3L, 3L, accepted = false, dirty = false, composing = false),
        )
        assertEquals(
            ExternalRefreshDecision.KEEP_CONFLICT,
            decideExternalRefresh(true, true, 3L, 3L, accepted = true, dirty = false, composing = true),
        )
        // Session closed or switched ignores the stale external refresh.
        assertEquals(
            ExternalRefreshDecision.IGNORE,
            decideExternalRefresh(false, true, 3L, 3L, accepted = true, dirty = false, composing = false),
        )
        assertEquals(
            ExternalRefreshDecision.IGNORE,
            decideExternalRefresh(true, false, 3L, 3L, accepted = true, dirty = false, composing = false),
        )
    }

    // --- v3: Stable scrollbar, viewport windowing, initial preview quota, format mapping, source cache ---

    @Test
    fun stableScrollMetricsFreezeRangeStayMonotonicAndMatchCanScrollVertically() {
        val extent = 1_000
        val stableRange = 4_500
        val rawRanges = listOf(3_600, 4_000, 4_500, 5_200, 6_500)
        for (rawRange in rawRanges) {
            val rawMax = rawRange - extent
            var prevOffset = -1
            for (y in listOf(-50, 0, 1, 2, rawMax / 4, rawMax / 2, rawMax - 2, rawMax - 1, rawMax, rawMax + 50)) {
                val clampedY = y.coerceIn(0, rawMax)
                val metrics = EditorHeavyDocPolicy.computeStableScrollMetrics(rawRange, extent, y, stableRange)
                assertEquals("rawRange=$rawRange must keep stable range", stableRange, metrics.range)
                val mMax = metrics.range - extent
                assertTrue("offset=${metrics.offset} must be non-decreasing (prev=$prevOffset)", metrics.offset >= prevOffset)
                prevOffset = metrics.offset
                assertEquals("atTop mismatch rawRange=$rawRange y=$y", clampedY == 0, metrics.offset == 0)
                assertEquals("atBottom mismatch rawRange=$rawRange y=$y", clampedY == rawMax, metrics.offset == mMax)
                assertEquals("canScroll(-1) mismatch rawRange=$rawRange y=$y", clampedY > 0, metrics.offset > 0)
                assertEquals(
                    "canScroll(1) mismatch rawRange=$rawRange y=$y",
                    clampedY < rawMax - 1,
                    metrics.offset < mMax - 1,
                )
            }
        }

        // Degenerate cases (rawMax = 0, 1, 2) and tiny stableMax (< 3) must stay safe and exact.
        for (rawRange in listOf(800, 1_000, 1_001, 1_002, 1_005)) {
            val rawMax = (rawRange - extent).coerceAtLeast(0)
            for (stable in listOf(0, 1_000, 1_001, 1_002, 1_003, 5_000)) {
                for (y in 0..rawMax) {
                    val m = EditorHeavyDocPolicy.computeStableScrollMetrics(rawRange, extent, y, stable)
                    val mMax = m.range - extent
                    assertEquals(y > 0, mMax > 0 && m.offset > 0)
                    assertEquals(y < rawMax - 1, mMax > 0 && m.offset < mMax - 1)
                }
            }
        }
    }

    @Test
    fun spanWindowTracksViewportWithoutPullingDistantCursor() {
        assertEquals(140..290, EditorHeavyDocPolicy.computeSpanWindowLines(200, 230, lineCount = 500))
        assertEquals(0..85, EditorHeavyDocPolicy.computeSpanWindowLines(0, 25, lineCount = 500))
        assertEquals(420..499, EditorHeavyDocPolicy.computeSpanWindowLines(480, 499, lineCount = 500))
        assertEquals(IntRange.EMPTY, EditorHeavyDocPolicy.computeSpanWindowLines(0, 10, lineCount = 0))
    }

    @Test
    fun initialPreviewWindowAndQuotaFavorMidAndLateDocumentAnchor() {
        val lines = List(600) { "line $it" }
        val text = lines.joinToString("\n")
        val projection = LivePreviewProjection(text, emptyList())
        val earlyTables = (0 until 10).map { idx ->
            val line = 10 + idx * 18
            val start = projection.lineRange(line).start
            SourceRange(start, projection.lineRange(line + 2).end)
        }
        val lateTables = (0 until 5).map { idx ->
            val line = 430 + idx * 16
            val start = projection.lineRange(line).start
            SourceRange(start, projection.lineRange(line + 2).end)
        }
        val allTables = earlyTables + lateTables
        val anchorOffset = projection.lineRange(440).start
        val prepWindow = resolvePreviewWindow(projection, visibleLines = null, initialAnchorOffset = anchorOffset)
        assertNotNull(prepWindow)
        val center = (prepWindow!!.first + prepWindow.last) / 2
        val selected = selectWindowedRanges(
            items = allTables,
            projection = projection,
            window = prepWindow,
            centerLine = center,
            maxCount = 8,
            rangeOf = { it },
        ).map { it.second }
        assertTrue("All late tables near initial anchor must receive quota", selected.containsAll(lateTables))
        assertTrue("Early off-screen tables must not starve late anchor", earlyTables.none { it in selected })

        // Dense tables inside the same buffered window: closest to viewport center win the 8-table quota.
        val denseTables = (0 until 12).map { idx ->
            val line = 380 + idx * 12
            val start = projection.lineRange(line).start
            SourceRange(start, projection.lineRange(line + 1).end)
        }
        val denseSelected = selectWindowedRanges(
            items = denseTables,
            projection = projection,
            window = prepWindow,
            centerLine = 440,
            maxCount = 8,
            rangeOf = { it },
        ).map { it.second }
        assertEquals(8, denseSelected.size)
        val centerTable = denseTables[5] // line 440
        assertTrue(centerTable in denseSelected)
    }

    @Test
    fun formatWindowMapsOffsetsBackAndGuardsBoundaries() {
        val line = "0123456789abcdef\n"
        val big = line.repeat(2_500) // 42.5 KB
        val docSelStart = big.indexOf("abcdef", startIndex = 20_000)
        val docSelEnd = docSelStart + 6
        val window = EditorHeavyDocPolicy.sliceFormatContextWindow(big, docSelStart, docSelEnd, radiusChars = 1_024)
        assertNotNull(window)
        assertTrue(window!!.baseOffset > 0)
        assertEquals('\n', big[window.baseOffset - 1])
        assertEquals("abcdef", window.text.substring(window.selStart, window.selEnd))

        val mapped = EditorHeavyDocPolicy.mapFormatResultFromWindow(
            window = window,
            replaceStart = window.selStart,
            replaceLength = 6,
            replacement = "**abcdef**",
            selectionStart = window.selStart + 2,
            selectionEnd = window.selStart + 8,
            documentLength = big.length,
        )
        assertNotNull(mapped)
        assertEquals(docSelStart, mapped!!.replaceStart)
        assertEquals(6, mapped.replaceLength)
        assertEquals(docSelStart + 2, mapped.selectionStart)
        assertEquals(docSelStart + 8, mapped.selectionEnd)
        val updated = big.replaceRange(mapped.replaceStart, mapped.replaceStart + mapped.replaceLength, mapped.replacement)
        assertEquals("abcdef", updated.substring(mapped.selectionStart, mapped.selectionEnd))
        assertEquals("**abcdef**", updated.substring(mapped.replaceStart, mapped.replaceStart + 10))

        // Boundary guards
        assertNull(EditorHeavyDocPolicy.mapFormatResultFromWindow(window, -1, 1, "x", 0, 1, big.length))
        assertNull(
            EditorHeavyDocPolicy.mapFormatResultFromWindow(window, window.text.length, 2, "x", 0, 1, big.length),
        )
        assertNull(EditorHeavyDocPolicy.mapFormatResultFromWindow(window, 0, 1, "x", 0, 1, window.baseOffset))
        assertNull(EditorHeavyDocPolicy.sliceFormatContextWindow(big, 0, 10_000, radiusChars = 1_024))
    }

    // --- v4: WindowedTextBuffer, grapheme/ZWJ/CRLF safety, outline scan, format 16 KB cap ---

    @Test
    fun windowedBufferPrefersBlankLineBlockBoundariesAndScansPrefixFenceState() {
        // Build paragraphs separated by blank lines so block-boundary snapping activates.
        val blockPara = "Paragraph content line A with words.\nParagraph content line B with words.\n\n"
        val doc = blockPara.repeat(1_200)
        val buf = WindowedTextBuffer.fromText(doc, anchorOffset = 0)
        val win = buf.snapshot()
        assertTrue(win.windowEnd <= WINDOW_MAX_CHARS)
        assertTrue(
            "Window end should snap to blank line boundary: preceding='${doc.substring(win.windowEnd - 4, win.windowEnd)}'",
            doc.substring(0, win.windowEnd).endsWith("\n\n"),
        )
        assertNull(buf.prefixFenceState())

        // Prefix fence scan: skips YAML frontmatter, handles closed fence, and detects unclosed fence language.
        val prefixClosed = "---\ntitle: demo\n# ```python\n---\n```js\nconst x = 1;\n```\n\nplain\n"
        assertNull(WindowedTextBuffer.scanPrefixFenceState(prefixClosed))

        val prefixOpen = "---\ntitle: demo\n---\n\n```kotlin title=\"sample\"\nfun main() {\n"
        val fence = checkNotNull(WindowedTextBuffer.scanPrefixFenceState(prefixOpen))
        assertEquals(PrefixFenceState('`', 3, "kotlin"), fence)

        // Continuation fence inside active window highlights body from line 0 until matching closing fence.
        val windowText = "    println(1)\n    println(2)\n```\n\nAfter fence.\n"
        val projection = LivePreviewProjection(windowText, emptyList())
        val blocks = parseFencedCodeBlocks(windowText, projection, frontmatter = null, initialFence = fence)
        assertEquals(1, blocks.size)
        assertTrue(blocks[0].isContinuation)
        assertEquals("kotlin", blocks[0].language)
        assertEquals(0, blocks[0].openingLine)
        assertEquals(2, blocks[0].closingLine)
        assertEquals(0, blocks[0].contentRange.start)
        assertEquals(windowText.indexOf("```"), blocks[0].contentRange.end)

        // Backtick info string containing backticks is ignored per CommonMark.
        assertNull(WindowedTextBuffer.scanPrefixFenceState("```foo`bar\nnot a fence\n"))
    }

    @Test
    fun formatContextWindowEnforcesHard16KbCapOnSingleLongLine() {
        val ultraLongSingleLine = "x".repeat(FORMAT_CONTEXT_WINDOW_MAX_CHARS + 4_000)
        val win = EditorHeavyDocPolicy.sliceFormatContextWindow(ultraLongSingleLine, 100, 104)
        assertNull("Single line exceeding 16 KB must fall back to async format", win)

        val exactBoundary = "a".repeat(FORMAT_CONTEXT_WINDOW_MAX_CHARS)
        val boundaryWin = EditorHeavyDocPolicy.sliceFormatContextWindow(exactBoundary, 10, 14)
        assertNotNull(boundaryWin)
        assertEquals(FORMAT_CONTEXT_WINDOW_MAX_CHARS, boundaryWin!!.text.length)

        val longLineMetrics = EditorHeavyDocPolicy.measureDocument("a".repeat(LONG_LINE_MAX_CHARS + 1))
        assertTrue(longLineMetrics.requiresWindowedEditor)
    }

    @Test
    fun windowedBufferNeverSplitsCrlfSurrogatesOrZwjEmojiClusters() {
        val zwj = "\uD83D\uDC68\u200D\uD83D\uDC69\u200D\uD83D\uDC67\u200D\uD83D\uDC66" // 👨‍👩‍👧‍👦
        val extB = "\uD840\uDC00\uD840\uDC01" // 𠀀𠀁
        val flag = "\uD83C\uDDE8\uD83C\uDDF3" // 🇨🇳
        val crlf = "A\r\nB"

        // Every interior split inside ZWJ family emoji must be flagged unsafe.
        for (i in 1 until zwj.length) {
            assertTrue("ZWJ cut at $i must be unsafe", WindowedTextBuffer.isUnsafeSplit(zwj, i))
        }
        assertFalse(WindowedTextBuffer.isUnsafeSplit(zwj, 0))
        assertFalse(WindowedTextBuffer.isUnsafeSplit(zwj, zwj.length))
        assertEquals(0, WindowedTextBuffer.snapBackward(zwj, 5))
        assertEquals(zwj.length, WindowedTextBuffer.snapForward(zwj, 5))

        // Ext-B surrogate pairs must never split mid-pair.
        assertTrue(WindowedTextBuffer.isUnsafeSplit(extB, 1))
        assertFalse(WindowedTextBuffer.isUnsafeSplit(extB, 2))
        assertTrue(WindowedTextBuffer.isUnsafeSplit(extB, 3))

        // Regional indicator flag pair must never split.
        assertTrue(WindowedTextBuffer.isUnsafeSplit(flag, 2))
        assertEquals(0, WindowedTextBuffer.snapBackward(flag, 2))
        assertEquals(flag.length, WindowedTextBuffer.snapForward(flag, 2))

        // CRLF must never split between \r and \n.
        assertTrue(WindowedTextBuffer.isUnsafeSplit(crlf, 2))
        assertEquals(1, WindowedTextBuffer.snapBackward(crlf, 2))
        assertEquals(3, WindowedTextBuffer.snapForward(crlf, 2))

        // Single 24,500-char line packed with ZWJ + Ext-B + flag emojis slices safely <= 16 KB.
        val unit = "中$zwj$extB$flag"
        val longSingleLine = unit.repeat((24_500 / unit.length) + 1)
        assertTrue(longSingleLine.length > 24_500)
        val buf = WindowedTextBuffer.fromText(longSingleLine, anchorOffset = 10_000)
        val win = buf.snapshot()
        assertTrue("Long-line window must stay <= 16 KB, got ${win.windowEnd - win.windowStart}", win.windowEnd - win.windowStart <= WINDOW_LONG_LINE_CHARS)
        assertFalse(WindowedTextBuffer.isUnsafeSplit(longSingleLine, win.windowStart))
        assertFalse(WindowedTextBuffer.isUnsafeSplit(longSingleLine, win.windowEnd))
        assertEquals(longSingleLine, buf.fullText())

        // Page forward across the entire long line and verify every slice boundary stays safe.
        var steps = 0
        while (buf.moveNext() != null) {
            val s = buf.snapshot()
            assertFalse(WindowedTextBuffer.isUnsafeSplit(longSingleLine, s.windowStart))
            assertFalse(WindowedTextBuffer.isUnsafeSplit(longSingleLine, s.windowEnd))
            assertTrue(s.windowEnd - s.windowStart <= WINDOW_MAX_CHARS)
            steps++
            assertTrue("Pagination did not terminate", steps < 20)
        }
        assertTrue(steps >= 1)
        assertEquals(longSingleLine, buf.fullText())
    }

    @Test
    fun windowedBufferSplicesEditsRelocatesAndPreservesUntouchedFullText() {
        val zwj = "\uD83D\uDC68\u200D\uD83D\uDC69\u200D\uD83D\uDC67\u200D\uD83D\uDC66"
        val extB = "\uD840\uDC00\uD840\uDC01"
        val lines = (1..4_600).map { i ->
            if (i % 100 == 0) {
                "## Section $i · 标题 $zwj $extB"
            } else {
                "Line $i: 中文内容测试段落 $zwj $extB with mixed ASCII filler words to grow document past 200k."
            }
        }
        val original = lines.joinToString("\r\n") + "\r\n"
        assertTrue(original.length > 350_000)

        val buf = WindowedTextBuffer.fromText(original, anchorOffset = 0)
        val initialWin = buf.snapshot()
        assertEquals(0, initialWin.windowStart)
        assertEquals(1, initialWin.startLine)
        assertEquals(4_600, initialWin.totalLines)
        assertTrue(initialWin.windowEnd <= WINDOW_MAX_CHARS)
        assertFalse(initialWin.canMovePrev)
        assertTrue(initialWin.canMoveNext)
        assertFalse(buf.isDirty)
        assertNotEquals("Window slice must never pretend to be full doc", original.length, buf.currentWindowText.length)

        // Edit head window and verify dirty flips true immediately without full equality scan.
        val headMarker = "HEAD_EDIT_"
        assertTrue(buf.spliceActiveWindow(headMarker + buf.currentWindowText))
        assertTrue(buf.isDirty)
        var expected = headMarker + original
        assertEquals(expected, buf.fullText())

        // Undo inside same window restores clean state (dirty == false).
        assertTrue(buf.spliceActiveWindow(buf.currentWindowText.removePrefix(headMarker)))
        assertFalse(buf.isDirty)
        expected = original

        // Re-apply head edit, then moveNext -> movePrev -> relocate to middle and end.
        assertTrue(buf.spliceActiveWindow(headMarker + buf.currentWindowText))
        expected = headMarker + original
        assertTrue(buf.isDirty)

        val win2 = checkNotNull(buf.moveNext())
        assertTrue(win2.windowStart > initialWin.windowStart)
        assertTrue(win2.windowEnd > initialWin.windowEnd)
        assertTrue(win2.canMovePrev)
        assertTrue(buf.isDirty) // dirty outside window must remain sticky

        val winBack = checkNotNull(buf.movePrev())
        assertTrue(winBack.windowStart < win2.windowStart)
        assertEquals(expected, buf.fullText())

        // Jump to middle heading (Section 2300).
        val midNeedle = "## Section 2300"
        val midOffset = expected.indexOf(midNeedle)
        assertTrue(midOffset > WINDOW_MAX_CHARS)
        val midWin = buf.relocateToOffset(midOffset)
        assertTrue(buf.containsOffset(midOffset))
        assertTrue(midWin.startLine in 2100..2310)
        val midMarker = "[MID_EDIT] "
        val localMid = midOffset - midWin.windowStart
        val editedMidWindow = buf.currentWindowText.substring(0, localMid) + midMarker + buf.currentWindowText.substring(localMid)
        assertTrue(buf.spliceActiveWindow(editedMidWindow))
        expected = expected.substring(0, midOffset) + midMarker + expected.substring(midOffset)
        assertEquals(expected, buf.fullText())

        // Save snapshot version marks clean; typing with stale version stays dirty.
        val (_, savedVer) = buf.fullTextWithVersion()
        buf.markSaved(savedVer)
        assertFalse(buf.isDirty)
        val staleVer = savedVer
        assertTrue(buf.spliceActiveWindow(buf.currentWindowText + "\r\n"))
        val editedEnd = buf.snapshot().windowEnd
        val beforeTail = buf.fullText()
        buf.markSaved(staleVer)
        assertTrue("Stale save must keep dirty true", buf.isDirty)
        assertTrue(editedEnd > 0 && beforeTail.length == expected.length + 2)

        // Jump to tail heading (Section 4600) and verify full end preservation.
        val tailOffset = beforeTail.indexOf("## Section 4600")
        val tailWin = buf.relocateToOffset(tailOffset)
        assertFalse(tailWin.canMoveNext)
        assertEquals(4_601, tailWin.totalLines)
        assertEquals(4_601, tailWin.endLine)
        assertEquals(beforeTail, buf.fullText())

        // Segmented findAll matches cross-segment hits identically to EditorCommands.matches.
        val allMid = buf.findAll("Section 2300")
        assertEquals(1, allMid.size)
        assertEquals(beforeTail.indexOf("Section 2300"), allMid[0].start)

        // ReplaceAll updates full buffer cleanly.
        val (replacedCount, _) = buf.replaceAll("Section 4600", "Section 4600 DONE")
        assertEquals(1, replacedCount)
        assertEquals(beforeTail.replace("Section 4600", "Section 4600 DONE"), buf.fullText())
    }

    @Test
    fun windowedBufferFindAllDetectsCrossSegmentBoundaryMatches() {
        val text = buildString {
            repeat(800) { i ->
                append("line_$i padding words for window boundary testing.\n")
            }
        }
        val buf = WindowedTextBuffer.fromText(text, anchorOffset = 0)
        val boundary = buf.windowEnd
        val needle = text.substring(boundary - 4, boundary + 5)
        assertEquals(9, needle.length)
        val hits = buf.findAll(needle)
        assertTrue("Expected cross-boundary hit at $boundary", hits.any { it.start == boundary - 4 && it.end == boundary + 5 })
    }

    @Test
    fun windowedBufferOutlineScanSkipsFrontmatterAndFencesWithExactOffsets() {
        val doc = buildString {
            append("---\n")
            append("# yaml comment not heading\n")
            append("title: Test\n")
            append("---\n")
            append("# Heading One ###\n")
            append("```md\n")
            append("## Fake Fence Heading\n")
            append("```\n")
            append("~~~\n")
            append("### Fake Tilde Heading\n")
            append("~~~\n")
            append("  ## Heading Two\r\n")
            append("body\n")
            append("#### Heading Four")
        }
        val buf = WindowedTextBuffer.fromText(doc, anchorOffset = 0, targetChars = 40, maxChars = 60, longLineChars = 60)
        val outline = buf.scanOutline()
        assertEquals(3, outline.size)
        assertEquals(1, outline[0].level)
        assertEquals("Heading One", outline[0].title)
        assertEquals(doc.indexOf("# Heading One"), outline[0].start)
        assertEquals(2, outline[1].level)
        assertEquals("Heading Two", outline[1].title)
        assertEquals(doc.indexOf("  ## Heading Two"), outline[1].start)
        assertEquals(4, outline[2].level)
        assertEquals("Heading Four", outline[2].title)
        assertEquals(doc.indexOf("#### Heading Four"), outline[2].start)
    }

    // --- v5: cluster-safe window boundaries for movePrev / moveNext / relocate ---

    private fun v5ClusterCases(): List<String> = listOf(
        "\uD83D\uDC68\u200D\uD83D\uDC69\u200D\uD83D\uDC67\u200D\uD83D\uDC66", // 👨‍👩‍👧‍👦
        "e\u0301", // e + combining acute
        "\uD83C\uDDE8\uD83C\uDDF3", // 🇨🇳
        "\uD83D\uDC4D\uD83C\uDFFD", // 👍🏽
        "\uD840\uDC00", // 𠀀
        "\r\n",
    )

    private fun v5BuildClusterDoc(cluster: String, padBefore: Int, lineLength: Int, lineStart: Int): String {
        val sb = StringBuilder()
        while (sb.length < lineStart) {
            val remaining = lineStart - sb.length
            if (remaining >= 41) {
                sb.append("P".repeat(40)).append('\n')
            } else {
                sb.append("p".repeat(remaining - 1)).append('\n')
            }
        }
        sb.append("a".repeat(padBefore))
        sb.append(cluster)
        sb.append("b".repeat(lineLength - padBefore - cluster.length))
        sb.append('\n')
        var i = 0
        while (sb.length < lineStart + lineLength + 46_000) {
            sb.append("Tail filler line $i 0123456789abcdef\n")
            i++
        }
        return sb.toString()
    }

    @Test
    fun windowedBufferMovePrevKeepsZwjFamilyBoundarySafeAtExactOverlapOffset() {
        val zwj = "\uD83D\uDC68\u200D\uD83D\uDC69\u200D\uD83D\uDC67\u200D\uD83D\uDC66"
        val s = 60_060
        val doc = buildString {
            val line = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\n"
            while (length + line.length <= s) append(line)
            val rest = s - length
            if (rest > 0) append("b".repeat(rest - 1)).append('\n')
            append("x".repeat(1022))
            append(zwj)
            append('\n')
            var i = 0
            while (length < s + 100_000) {
                append("Tail line $i with filler text and emoji $zwj.\n")
                i++
            }
        }
        assertEquals('\n', doc[s - 1])
        val buffer = WindowedTextBuffer.fromText(doc, anchorOffset = 0)
        val relocated = buffer.relocateToOffset(s + 9_216)
        assertEquals(s, relocated.windowStart)
        val rawDesiredEnd = s + 1_024
        assertTrue(WindowedTextBuffer.isUnsafeSplit(doc, rawDesiredEnd))
        val raw = buffer.movePrev()
        assertNotNull(raw)
        val prev = raw!!
        assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, prev.windowStart))
        assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, prev.windowEnd))
        assertTrue(prev.windowStart < relocated.windowStart)
        assertNotEquals(rawDesiredEnd, prev.windowEnd)
        assertEquals(doc, buffer.fullText())
    }

    @Test
    fun windowedBufferSnapHonorsClusterBoundariesOverUnsafeMinMaxOffsets() {
        for (cluster in v5ClusterCases()) {
            val context = "a${cluster}b"
            val clusterStart = 1
            for (k in 1 until cluster.length) {
                val interior = clusterStart + k
                assertTrue("$cluster cut at $k must be unsafe", WindowedTextBuffer.isUnsafeSplit(context, interior))
                val back = WindowedTextBuffer.snapBackward(context, interior, interior)
                val forward = WindowedTextBuffer.snapForward(context, interior, interior)
                assertFalse("snapBackward still unsafe for $cluster@$k", WindowedTextBuffer.isUnsafeSplit(context, back))
                assertFalse("snapForward still unsafe for $cluster@$k", WindowedTextBuffer.isUnsafeSplit(context, forward))
                assertTrue(back <= clusterStart)
                assertTrue(forward >= clusterStart + cluster.length)
            }
        }
    }

    @Test
    fun windowedBufferMovePrevDesiredEndInsideClusterFallsBackSafely() {
        val lineStart = 2_000
        val lineLength = 15_000
        val padBefore = 5_000
        for (cluster in v5ClusterCases()) {
            val doc = v5BuildClusterDoc(cluster, padBefore, lineLength, lineStart)
            val clusterOffset = lineStart + padBefore
            for (k in 1 until cluster.length) {
                val overlap = padBefore + k
                val buffer = WindowedTextBuffer.fromText(
                    doc,
                    anchorOffset = lineStart + 9_216,
                    overlapChars = overlap,
                )
                val current = buffer.snapshot()
                assertEquals(lineStart, current.windowStart)
                val desiredEnd = current.windowStart + overlap
                assertEquals(clusterOffset + k, desiredEnd)
                assertTrue(WindowedTextBuffer.isUnsafeSplit(doc, desiredEnd))
                val raw = buffer.movePrev()
                assertNotNull("Expected movePrev for $cluster@$k", raw)
                val prev = raw!!
                assertFalse("windowStart unsafe for $cluster@$k", WindowedTextBuffer.isUnsafeSplit(doc, prev.windowStart))
                assertFalse("windowEnd unsafe for $cluster@$k", WindowedTextBuffer.isUnsafeSplit(doc, prev.windowEnd))
                assertTrue(
                    "windowEnd must fall outside cluster interior for $cluster@$k",
                    prev.windowEnd <= clusterOffset || prev.windowEnd >= clusterOffset + cluster.length,
                )
                assertTrue(prev.windowStart < current.windowStart)
                assertEquals(doc, buffer.fullText())
            }
        }
    }

    @Test
    fun windowedBufferMoveNextDesiredStartInsideClusterFallsBackSafely() {
        val lineStart = 2_000
        val lineLength = 15_000
        val padBefore = 5_000
        for (cluster in v5ClusterCases()) {
            val doc = v5BuildClusterDoc(cluster, padBefore, lineLength, lineStart)
            val clusterOffset = lineStart + padBefore
            for (k in 1 until cluster.length) {
                val probe = WindowedTextBuffer.fromText(doc, anchorOffset = 0, overlapChars = 1)
                val probeState = probe.snapshot()
                val desiredStart = clusterOffset + k
                assertTrue(WindowedTextBuffer.isUnsafeSplit(doc, desiredStart))
                assertTrue(probeState.windowStart < desiredStart)
                assertTrue(probeState.windowEnd > desiredStart)
                val overlap = probeState.windowEnd - desiredStart
                assertTrue(overlap > 0)
                val buffer = WindowedTextBuffer.fromText(doc, anchorOffset = 0, overlapChars = overlap)
                val current = buffer.snapshot()
                assertEquals(probeState.windowEnd, current.windowEnd)
                val raw = buffer.moveNext()
                assertNotNull("Expected moveNext for $cluster@$k", raw)
                val next = raw!!
                assertFalse("windowStart unsafe for $cluster@$k", WindowedTextBuffer.isUnsafeSplit(doc, next.windowStart))
                assertFalse("windowEnd unsafe for $cluster@$k", WindowedTextBuffer.isUnsafeSplit(doc, next.windowEnd))
                assertEquals(clusterOffset, next.windowStart)
                assertTrue(next.windowStart > current.windowStart)
                assertEquals(doc, buffer.fullText())
            }
        }
    }

    @Test
    fun windowedBufferRelocateInsideEveryClusterStaysBoundarySafe() {
        val sb = StringBuilder()
        val interiors = ArrayList<Int>()
        for ((idx, cluster) in v5ClusterCases().withIndex()) {
            sb.append("line $idx prefix ")
            val start = sb.length
            for (k in 1 until cluster.length) interiors.add(start + k)
            sb.append(cluster).append(" suffix text\n")
        }
        repeat(200) { sb.append("Filler line $it 0123456789abcdefghijklmnopqrstuvwxyz\n") }
        val doc = sb.toString()
        val buffer = WindowedTextBuffer.fromText(doc, anchorOffset = 0)
        for (offset in interiors) {
            val state = buffer.relocateToOffset(offset)
            assertFalse("relocate start unsafe at $offset", WindowedTextBuffer.isUnsafeSplit(doc, state.windowStart))
            assertFalse("relocate end unsafe at $offset", WindowedTextBuffer.isUnsafeSplit(doc, state.windowEnd))
            assertEquals(doc, buffer.fullText())
        }
    }

    @Test
    fun windowedBufferBoundariesStayClusterSafeAcrossBothDirections() {
        val clusters = v5ClusterCases()
        val doc = buildString {
            var idx = 0
            while (length < 6_000) {
                val cluster = clusters[idx % clusters.size]
                when (idx % 6) {
                    0 -> append("## Heading $idx ").append(cluster).append(" tail words\n")
                    1 -> append("short ").append(cluster).append('\n')
                    2 -> append("mixed ").append(cluster).append(cluster).append(" alpha beta gamma delta epsilon\n")
                    3 -> append("x".repeat(40)).append(cluster).append("y".repeat(10)).append('\n')
                    4 -> append("prefix ").append(cluster).append(" suffix text 中文\n")
                    else -> append("L".repeat(70)).append(cluster).append("M".repeat(70)).append('\n')
                }
                idx++
            }
        }
        val target = 120
        val maxChars = 180
        val longLine = 64
        for (overlap in 1..24) {
            val buffer = WindowedTextBuffer.fromText(
                doc,
                anchorOffset = 0,
                targetChars = target,
                maxChars = maxChars,
                longLineChars = longLine,
                overlapChars = overlap,
            )
            var prev = buffer.snapshot()
            assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, prev.windowStart))
            assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, prev.windowEnd))
            assertTrue(prev.windowEnd - prev.windowStart <= maxChars)
            var nextSteps = 0
            while (true) {
                val next = buffer.moveNext() ?: break
                assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, next.windowStart))
                assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, next.windowEnd))
                assertTrue("moveNext start must advance", next.windowStart > prev.windowStart)
                assertTrue("moveNext end must advance (overlap=$overlap prev=$prev next=$next)", next.windowEnd > prev.windowEnd)
                assertTrue("window length ${next.windowEnd - next.windowStart} > $maxChars", next.windowEnd - next.windowStart <= maxChars)
                assertEquals(doc, buffer.fullText())
                prev = next
                nextSteps++
                assertTrue("moveNext did not terminate", nextSteps < 2_000)
            }
            assertTrue("expected several next steps", nextSteps > 5)
            var prevSteps = 0
            while (true) {
                val back = buffer.movePrev() ?: break
                assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, back.windowStart))
                assertFalse(WindowedTextBuffer.isUnsafeSplit(doc, back.windowEnd))
                assertTrue("movePrev start must retreat", back.windowStart < prev.windowStart)
                assertTrue("movePrev end must retreat", back.windowEnd < prev.windowEnd)
                assertTrue("window length ${back.windowEnd - back.windowStart} > $maxChars", back.windowEnd - back.windowStart <= maxChars)
                assertEquals(doc, buffer.fullText())
                prev = back
                prevSteps++
                assertTrue("movePrev did not terminate", prevSteps < 2_000)
            }
            assertTrue("expected several prev steps", prevSteps > 5)
            assertEquals(0, prev.windowStart)
            assertEquals(doc, buffer.fullText())
        }

        val buffer = WindowedTextBuffer.fromText(
            doc,
            anchorOffset = 0,
            targetChars = target,
            maxChars = maxChars,
            longLineChars = longLine,
            overlapChars = 7,
        )
        val raw = buffer.moveNext()
        assertNotNull(raw)
        val moved = raw!!
        val localText = buffer.currentWindowText
        val edited = "[EDIT]" + localText + "[END]"
        assertTrue(buffer.spliceActiveWindow(edited))
        val expected = doc.substring(0, moved.windowStart) + edited + doc.substring(moved.windowEnd)
        assertEquals(expected, buffer.fullText())
        assertTrue(buffer.spliceActiveWindow(localText))
        assertEquals(doc, buffer.fullText())
    }

    // --- v6: movePrev never teleports or truncates when desiredEnd > maxChars; bidirectional zero-gap ---

    private fun assertWindowSafe(full: String, state: EditorWindowState, maxChars: Int) {
        assertTrue("window bounds out of doc: $state", state.windowStart in 0..state.windowEnd && state.windowEnd <= full.length)
        assertFalse("windowStart unsafe at ${state.windowStart}", WindowedTextBuffer.isUnsafeSplit(full, state.windowStart))
        assertFalse("windowEnd unsafe at ${state.windowEnd}", WindowedTextBuffer.isUnsafeSplit(full, state.windowEnd))
        assertTrue("window width ${state.windowEnd - state.windowStart} > $maxChars", state.windowEnd - state.windowStart <= maxChars)
    }

    private fun assertBidirectionalRoundTrip(
        full: String,
        targetChars: Int,
        maxChars: Int,
        longLineChars: Int,
        overlapChars: Int,
    ) {
        val buffer = WindowedTextBuffer.fromText(
            full,
            anchorOffset = 0,
            targetChars = targetChars,
            maxChars = maxChars,
            longLineChars = longLineChars,
            overlapChars = overlapChars,
        )
        var current = buffer.snapshot()
        assertEquals(0, current.windowStart)
        assertWindowSafe(full, current, maxChars)
        assertEquals(full, buffer.fullText())

        var coveredEnd = current.windowEnd
        var nextSteps = 0
        while (true) {
            val next = buffer.moveNext() ?: break
            assertWindowSafe(full, next, maxChars)
            assertTrue("moveNext start must advance: prev=$current next=$next", next.windowStart > current.windowStart)
            assertTrue("moveNext end must advance: prev=$current next=$next", next.windowEnd > current.windowEnd)
            assertTrue(
                "moveNext zero-gap violated: nextStart=${next.windowStart} > prevEnd=${current.windowEnd} (overlap=$overlapChars)",
                next.windowStart <= current.windowEnd,
            )
            assertTrue("coverage regressed: coveredEnd=$coveredEnd nextStart=${next.windowStart}", next.windowStart <= coveredEnd)
            coveredEnd = maxOf(coveredEnd, next.windowEnd)
            assertEquals(full, buffer.fullText())
            current = next
            nextSteps++
            assertTrue("moveNext did not terminate", nextSteps < 5_000)
        }
        assertTrue("expected forward pagination", nextSteps >= 1)
        assertEquals(full.length, coveredEnd)
        assertEquals(full.length, current.windowEnd)

        var coveredStart = current.windowStart
        var prevSteps = 0
        while (true) {
            val back = buffer.movePrev() ?: break
            assertWindowSafe(full, back, maxChars)
            assertTrue("movePrev start must retreat: prev=$current back=$back", back.windowStart < current.windowStart)
            assertTrue("movePrev end must retreat: prev=$current back=$back", back.windowEnd < current.windowEnd)
            assertTrue(
                "movePrev zero-gap violated: prevEnd=${back.windowEnd} < curStart=${current.windowStart} (overlap=$overlapChars)",
                back.windowEnd >= current.windowStart,
            )
            assertTrue(
                "coverage regressed: coveredStart=$coveredStart prevEnd=${back.windowEnd}",
                back.windowEnd >= coveredStart,
            )
            coveredStart = minOf(coveredStart, back.windowStart)
            assertEquals(full, buffer.fullText())
            current = back
            prevSteps++
            assertTrue("movePrev did not terminate", prevSteps < 5_000)
        }
        assertEquals(0, coveredStart)
        assertEquals(0, current.windowStart)
        assertEquals(full.length, current.fullLength)
        assertEquals(full, buffer.fullText())
    }

    @Test
    fun windowedBufferMovePrevSingle200kLineKeepsOverlapAndContinuity() {
        val doc = "a".repeat(200_000)
        val buffer = WindowedTextBuffer.fromText(doc, anchorOffset = 180_000)
        val cur = buffer.snapshot()
        assertEquals(171_808, cur.windowStart)
        assertEquals(188_192, cur.windowEnd)
        val prev = checkNotNull(buffer.movePrev())
        assertWindowSafe(doc, prev, WINDOW_MAX_CHARS)
        assertTrue("movePrev must not skip ahead of next window: prev=$prev cur=$cur", prev.windowEnd >= cur.windowStart)
        assertTrue(prev.windowEnd < cur.windowEnd)
        assertTrue(prev.windowStart < cur.windowStart)
        assertEquals(172_832, prev.windowEnd)
        assertTrue(prev.windowStart < prev.windowEnd)
        assertEquals(doc, buffer.fullText())
    }

    @Test
    fun windowedBufferMovePrevMixed120kLongLineAtEndKeepsContinuity() {
        val doc = buildString {
            for (i in 1..60) {
                append("short line $i ").append('0' + (i % 10)).append(" filler\n")
            }
            append("x".repeat(120_000))
        }
        val buffer = WindowedTextBuffer.fromText(doc, anchorOffset = 0)
        while (buffer.moveNext() != null) {
            // Page to the tail before exercising movePrev.
        }
        val cur = buffer.snapshot()
        assertEquals(doc.length, cur.windowEnd)
        assertTrue("cur.windowStart=${cur.windowStart} must force desiredEnd > maxChars", cur.windowStart + 1_024 > WINDOW_MAX_CHARS)
        val prev = checkNotNull(buffer.movePrev())
        assertWindowSafe(doc, prev, WINDOW_MAX_CHARS)
        assertTrue("movePrev must not skip ahead of next window: prev=$prev cur=$cur", prev.windowEnd >= cur.windowStart)
        assertTrue(prev.windowEnd < cur.windowEnd)
        assertTrue(prev.windowStart < cur.windowStart)
        assertEquals(cur.windowStart + 1_024, prev.windowEnd)
        assertTrue(prev.windowEnd > WINDOW_MAX_CHARS)
        assertTrue(prev.windowStart < prev.windowEnd)
        assertEquals(doc, buffer.fullText())
    }

    @Test
    fun windowedBufferMovePrevNormal12kLinesKeepsContinuity() {
        val doc = buildString {
            repeat(12) {
                append("a".repeat(12_000)).append('\n')
            }
        }
        assertTrue(doc.lines().all { it.length <= 12_000 })
        val buffer = WindowedTextBuffer.fromText(doc, anchorOffset = 75_221)
        val cur = buffer.snapshot()
        assertEquals(66_005, cur.windowStart)
        assertEquals(102_869, cur.windowEnd)
        assertTrue(cur.windowStart + 1_024 > WINDOW_MAX_CHARS)
        val prev = checkNotNull(buffer.movePrev())
        assertWindowSafe(doc, prev, WINDOW_MAX_CHARS)
        assertTrue("movePrev must not skip ahead of next window: prev=$prev cur=$cur", prev.windowEnd >= cur.windowStart)
        assertTrue(prev.windowEnd < cur.windowEnd)
        assertTrue(prev.windowStart < cur.windowStart)
        assertEquals(cur.windowStart + 1_024, prev.windowEnd)
        assertTrue(prev.windowStart < prev.windowEnd)
        assertEquals(doc, buffer.fullText())
    }

    @Test
    fun windowedBufferMovePrevSmallParamsSingleLineKeepsContinuity() {
        val doc = "b".repeat(1_000)
        val buffer = WindowedTextBuffer.fromText(
            doc,
            anchorOffset = 800,
            targetChars = 120,
            maxChars = 180,
            longLineChars = 64,
            overlapChars = 10,
        )
        val cur = buffer.snapshot()
        assertEquals(768, cur.windowStart)
        assertEquals(832, cur.windowEnd)
        val prev = checkNotNull(buffer.movePrev())
        assertWindowSafe(doc, prev, 180)
        assertTrue("movePrev must not skip ahead of next window: prev=$prev cur=$cur", prev.windowEnd >= cur.windowStart)
        assertTrue(prev.windowEnd < cur.windowEnd)
        assertTrue(prev.windowStart < cur.windowStart)
        assertEquals(cur.windowStart + 10, prev.windowEnd)
        assertTrue(prev.windowStart < prev.windowEnd)
        assertEquals(doc, buffer.fullText())
    }

    @Test
    fun windowedBufferDefaultParamsRoundTripAcrossMixedClusterDocument() {
        val zwj = "\uD83D\uDC68\u200D\uD83D\uDC69\u200D\uD83D\uDC67\u200D\uD83D\uDC66"
        val flag = "\uD83C\uDDE8\uD83C\uDDF3"
        val extB = "\uD840\uDC00"
        val clusterUnit = "a\u0301$zwj$flag$extB"
        val doc = buildString {
            repeat(200) { append("short line $it $clusterUnit 中文\n") }
            append(clusterUnit.repeat(2_000))
            append('\n')
            repeat(100) { append("crlf line $it $clusterUnit\r\n") }
            append(clusterUnit.repeat(3_000))
            append('\n')
            repeat(200) { append("tail line $it $clusterUnit\n") }
        }
        assertTrue(doc.length > WINDOW_MAX_CHARS * 2)
        assertBidirectionalRoundTrip(doc, 36_864, WINDOW_MAX_CHARS, WINDOW_LONG_LINE_CHARS, 1_024)
    }

    @Test
    fun windowedBufferSmallParamsRoundTripAcrossMixedClusterDocument() {
        val clusters = v5ClusterCases()
        val doc = buildString {
            var idx = 0
            while (length < 6_000) {
                val cluster = clusters[idx % clusters.size]
                when (idx % 6) {
                    0 -> append("## Heading $idx ").append(cluster).append(" tail words\n")
                    1 -> append("short ").append(cluster).append('\n')
                    2 -> append("mixed ").append(cluster).append(cluster).append(" alpha beta gamma delta epsilon\n")
                    3 -> append("x".repeat(40)).append(cluster).append("y".repeat(10)).append('\n')
                    4 -> append("prefix ").append(cluster).append(" suffix text 中文\r\n")
                    else -> append("L".repeat(70)).append(cluster).append("M".repeat(70)).append('\n')
                }
                idx++
            }
        }
        assertBidirectionalRoundTrip(doc, 120, 180, 64, 10)
    }
}
