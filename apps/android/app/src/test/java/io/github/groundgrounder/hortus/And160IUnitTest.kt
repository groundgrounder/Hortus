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
import io.github.groundgrounder.hortus.reader.editor.HEAVY_DOC_MAX_CHARS
import io.github.groundgrounder.hortus.reader.editor.HEAVY_DOC_MAX_LINES
import io.github.groundgrounder.hortus.reader.editor.LONG_LINE_MAX_CHARS
import io.github.groundgrounder.hortus.reader.editor.LivePreviewProjection
import io.github.groundgrounder.hortus.reader.editor.PlainTextStyles
import io.github.groundgrounder.hortus.reader.editor.PlainToken
import io.github.groundgrounder.hortus.reader.editor.READ_ONLY_MAX_CACHED_CHUNKS
import io.github.groundgrounder.hortus.reader.editor.SourceMask
import io.github.groundgrounder.hortus.reader.editor.SourceRange
import io.github.groundgrounder.hortus.reader.editor.StyleRun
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
    fun clampUtf16OffsetProtectsSurrogatePairsAndSplitChunksFlagsLongLines() {
        val emoji = "a😀b"
        assertEquals(1, EditorHeavyDocPolicy.clampUtf16Offset(emoji, 2))
        assertEquals(3, EditorHeavyDocPolicy.clampUtf16Offset(emoji, 3))

        val text = buildString {
            repeat(65) { append("line $it\n") }
            append("x".repeat(LONG_LINE_MAX_CHARS + 5))
        }
        val chunks = EditorHeavyDocPolicy.splitSourceChunks(text, linesPerChunk = 60)
        assertEquals(2, chunks.size)
        assertFalse(chunks[0].hasLongLine)
        assertTrue(chunks[1].hasLongLine)
        assertEquals(0, chunks[0].startOffset)
        assertEquals(text.length, chunks[1].endOffset)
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

    @Test
    fun readOnlySourceChunkCacheEvictsFarEntriesAndRebuildsAfterAnalysisArrives() {
        // First-frame unhighlighted chunk must be rebuilt when background analysis arrives.
        assertTrue(EditorHeavyDocPolicy.shouldRebuildStyledChunk(null, null, false, -1L))
        assertTrue(EditorHeavyDocPolicy.shouldRebuildStyledChunk(false, -1L, true, 1L))
        assertFalse(EditorHeavyDocPolicy.shouldRebuildStyledChunk(true, 1L, true, 1L))
        assertTrue(EditorHeavyDocPolicy.shouldRebuildStyledChunk(true, 1L, true, 2L))
        assertFalse(EditorHeavyDocPolicy.shouldRebuildStyledChunk(false, -1L, false, -1L))

        val cache = (0 until 40).associateWith { "chunk-$it" }.toMutableMap()
        EditorHeavyDocPolicy.pruneChunkCache(cache, window = 28..32, maxEntries = READ_ONLY_MAX_CACHED_CHUNKS)
        assertEquals(READ_ONLY_MAX_CACHED_CHUNKS, cache.size)
        for (visible in 28..32) {
            assertTrue("Visible chunk $visible must stay cached", visible in cache)
        }
        for (far in 0..5) {
            assertFalse("Far chunk $far must be evicted", far in cache)
        }
    }
}
