// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import androidx.compose.ui.graphics.Color
import io.github.groundgrounder.hortus.core.DocumentHeading
import io.github.groundgrounder.hortus.core.DocumentOutline
import io.github.groundgrounder.hortus.core.KnowledgeMarkupInfo
import io.github.groundgrounder.hortus.core.model.DecodedReadingModel
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.ReadingBlock
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.reader.editor.EditorFastScrollPolicy
import io.github.groundgrounder.hortus.reader.editor.SourceMask
import io.github.groundgrounder.hortus.reader.editor.resolveActiveBlockLineSpacing
import io.github.groundgrounder.hortus.reader.editor.resolveEditorInlineBackgroundColor
import io.github.groundgrounder.hortus.reader.editor.resolveEditorSpanStyle
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.state.ReaderNavigation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.ceil
import kotlin.math.roundToInt

class And160JUnitTest {
    @Test
    fun blankLineCompensationMatchesParagraphGapAcrossSpacingsAndSizes() {
        val density = 3f
        val sizesSp = listOf(12f, 17f, 28f)
        val spacings = listOf(1.52f, 1.72f, 1.95f)
        for (sp in sizesSp) {
            val bodyPx = sp * density
            val naturalHeight = ceil(bodyPx * 1.18f).toInt()
            for (spacing in spacings) {
                val metrics = ReaderTypographyMetrics.compute(bodyPx, density, spacing)
                assertEquals((12f * density).roundToInt(), metrics.containerTopPaddingPx)
                assertEquals((12f * density).roundToInt(), metrics.paragraphGapPx)
                assertEquals(metrics.paragraphBottomPx + metrics.itemVerticalPaddingPx * 2 + metrics.paragraphTopPx, metrics.paragraphGapPx)
                assertEquals(bodyPx * 0.88f, metrics.codeBlockSizePx, 0.001f)
                assertEquals(1.32f, metrics.codeBlockLineSpacing, 0.001f)
                assertEquals(0.93f, ReaderTypographyMetrics.INLINE_CODE_SCALE, 0.001f)
                assertEquals(1.20f, metrics.taskCheckboxWidthScale, 0.001f)

                val extra = metrics.computeLineSpacingExtraPx(naturalHeight)
                val nextTop = extra / 2
                val prevBottom = extra - nextTop
                val blankHeight = metrics.computeBlankLineHeightPx(naturalHeight)
                assertTrue("Blank line must stay strictly positive", blankHeight >= metrics.minBlankLineHeightPx)
                if (metrics.paragraphGapPx - extra >= metrics.minBlankLineHeightPx) {
                    assertEquals(metrics.paragraphGapPx, prevBottom + blankHeight + nextTop)
                } else {
                    assertEquals(metrics.minBlankLineHeightPx, blankHeight)
                }
            }
        }
        // Specific regression check for 17sp / 1.72x at 3x: reading gap is 12dp (36px),
        // edit extra (43px) already exceeds 36px so blank line clamps to 1.5dp (5px) rather than ~8.5dp.
        val defaultMetrics = ReaderTypographyMetrics.compute(17f * density, density, 1.72f)
        val defaultBlank = defaultMetrics.computeBlankLineHeightPx(60)
        assertEquals(defaultMetrics.minBlankLineHeightPx, defaultBlank)
        assertTrue("Expected compact clamped blank line <= 6px, got $defaultBlank", defaultBlank <= 6)
    }

    @Test
    fun imageWidthUnitsHeadingProportionsAndInlinePillBoundsAreConsistent() {
        assertNull(ReaderTypographyMetrics.imageRequestedWidthPx(null, 3f))
        assertNull(ReaderTypographyMetrics.imageRequestedWidthPx(0u, 3f))
        assertEquals(360, ReaderTypographyMetrics.imageRequestedWidthPx(120u, 3f))
        assertEquals(240, ReaderTypographyMetrics.imageRequestedWidthPx(120u, 2f))
        assertEquals(120, ReaderTypographyMetrics.imageRequestedWidthPx(120u, 1f))

        val metrics = ReaderTypographyMetrics.compute(17f * 3f, 3f, 1.72f)
        val (h1ReadTop, h1ReadBot) = metrics.readerHeadingPaddingPx(1)
        val (h2ReadTop, h2ReadBot) = metrics.readerHeadingPaddingPx(2)
        assertEquals(h1ReadTop, h1ReadBot)
        assertTrue(h2ReadTop > h2ReadBot)
        val (h1EditTop, h1EditBot) = metrics.editorHeadingExtraPx(1)
        val (h2EditTop, h2EditBot) = metrics.editorHeadingExtraPx(2)
        assertTrue(h1EditTop >= h1EditBot && h1EditBot > h2EditBot)
        assertTrue(h2EditTop > h2EditBot)
        assertEquals(metrics.blockMediaPaddingPx + metrics.itemVerticalPaddingPx, metrics.editorBlockMediaPaddingPx)
        assertEquals(ceil(50f * 1.20f).toInt(), metrics.taskCheckboxWidthPx(50f))

        // Inline pill height depends only on glyph ascent/descent + fixed micro-padding, never line spacing.
        val compact = ReaderTypographyMetrics.compute(51f, 3f, 1.52f)
        val relaxed = ReaderTypographyMetrics.compute(51f, 3f, 1.95f)
        val pillCompact = ReaderTypographyMetrics.computeInlinePillBounds(
            leftPx = 10f,
            rightPx = 110f,
            baselinePx = 80f,
            glyphAscentPx = -42f,
            glyphDescentPx = 12f,
            verticalPaddingPx = compact.inlineBackgroundVerticalPaddingPx,
            horizontalPaddingPx = compact.inlineBackgroundHorizontalPaddingPx,
        )
        val pillRelaxed = ReaderTypographyMetrics.computeInlinePillBounds(
            leftPx = 10f,
            rightPx = 110f,
            baselinePx = 120f, // shifted by extra line spacing / heading topExtraPx
            glyphAscentPx = -42f,
            glyphDescentPx = 12f,
            verticalPaddingPx = relaxed.inlineBackgroundVerticalPaddingPx,
            horizontalPaddingPx = relaxed.inlineBackgroundHorizontalPaddingPx,
        )
        assertEquals(pillCompact.height, pillRelaxed.height, 0.001f)
        assertEquals(54f + 2f * compact.inlineBackgroundVerticalPaddingPx, pillCompact.height, 0.001f)
    }

    @Test
    fun flingVelocityBoundariesWork() {
        assertNull(EditorFastScrollPolicy.computeFlingVelocityY(-2000, 150, 8000, false, false, false, 1000))
        assertNull(EditorFastScrollPolicy.computeFlingVelocityY(-2000, 150, 8000, true, true, false, 1000))
        assertNull(EditorFastScrollPolicy.computeFlingVelocityY(-2000, 150, 8000, true, false, true, 1000))
        assertNull(EditorFastScrollPolicy.computeFlingVelocityY(-2000, 150, 8000, true, false, false, 0))
        assertNull(EditorFastScrollPolicy.computeFlingVelocityY(-120, 150, 8000, true, false, false, 1000))
        assertEquals(2000, EditorFastScrollPolicy.computeFlingVelocityY(-2000, 150, 8000, true, false, false, 1000))
        assertEquals(-8000, EditorFastScrollPolicy.computeFlingVelocityY(12000, 150, 8000, true, false, false, 1000))
    }

    @Test
    fun sourceModeUsesUniformSpacingNoInlinePillsAndSyntaxColors() {
        val palette = ReaderPalette(
            text = Color(0xFF1F2421),
            muted = Color(0xFF6B756F),
            accent = Color(0xFF236C47),
            codeBackground = Color(0xFFF4F7F5),
            codeHeaderBackground = Color(0xFFECF1EE),
            highlight = Color(0x57ECC85C),
            tagBackground = Color(0xFFDCEEE4),
            quoteBackground = Color(0xFFF2F5F3),
            calloutBackground = Color(0xFFE7F2EC),
            rule = Color(0xFFD2DBD6),
            error = Color(0xFFB42B23),
            surface = Color(0xFFFFFFFF),
            chrome = Color(0xFFF6F8F7),
            dark = false,
        )
        // Uniform single line spacing across frontmatter, fenced code, and body in sourceMode.
        assertEquals(1.72f, resolveActiveBlockLineSpacing(1.72f, 1.18f, sourceMode = true), 0.0001f)
        assertEquals(1.72f, resolveActiveBlockLineSpacing(1.72f, 1.32f, sourceMode = true), 0.0001f)
        assertEquals(1.18f, resolveActiveBlockLineSpacing(1.72f, 1.18f, sourceMode = false), 0.0001f)
        assertEquals(1.32f, resolveActiveBlockLineSpacing(1.72f, 1.32f, sourceMode = false), 0.0001f)

        // No rounded background pills in sourceMode; preserved in live preview.
        assertNull(resolveEditorInlineBackgroundColor(SourceMask.INLINE_CODE, palette, sourceMode = true))
        assertNull(resolveEditorInlineBackgroundColor(SourceMask.HIGHLIGHT, palette, sourceMode = true))
        assertNull(resolveEditorInlineBackgroundColor(SourceMask.TAG, palette, sourceMode = true))
        assertNotNull(resolveEditorInlineBackgroundColor(SourceMask.INLINE_CODE, palette, sourceMode = false))
        assertNotNull(resolveEditorInlineBackgroundColor(SourceMask.HIGHLIGHT, palette, sourceMode = false))
        assertNotNull(resolveEditorInlineBackgroundColor(SourceMask.TAG, palette, sourceMode = false))

        // Headings bolded at uniform 1.0x font size in sourceMode.
        val h1Source = resolveEditorSpanStyle(1 shl 24, palette, sourceMode = true)
        assertTrue(h1Source.bold)
        assertEquals(1f, h1Source.sizeScale, 0.0001f)

        val h1Live = resolveEditorSpanStyle(1 shl 24, palette, sourceMode = false)
        assertTrue(h1Live.bold)
        assertEquals(1.6f, h1Live.sizeScale, 0.0001f)

        // Inline code and highlight receive distinct foreground colors in sourceMode.
        val inlineCodeSource = resolveEditorSpanStyle(SourceMask.INLINE_CODE, palette, sourceMode = true)
        val highlightSource = resolveEditorSpanStyle(SourceMask.HIGHLIGHT, palette, sourceMode = true)
        assertNotNull(inlineCodeSource.colorArgb)
        assertNotNull(highlightSource.colorArgb)
        assertNotEquals(inlineCodeSource.colorArgb, highlightSource.colorArgb)
        assertEquals(1f, inlineCodeSource.sizeScale, 0.0001f)
    }

    @Test
    fun viewportRestoreTopPaddingSymmetryAndBoundaries() {
        val topPaddingPx = 36
        val maxScrollY = 5000
        // 顶部哨兵 (0,0) 始终回到 0，不随顶部留白偏移。
        assertEquals(0, EditorFastScrollPolicy.restoreScrollY(0, 0, 0, topPaddingPx, maxScrollY))
        // 其余行往返：viewport() 扣除 totalPaddingTop，restoreViewport() 对称加回。
        val lineTopPx = 1200
        val originalScrollY = topPaddingPx + lineTopPx + 18
        val localY = EditorFastScrollPolicy.viewportLocalY(originalScrollY, topPaddingPx)
        assertEquals(lineTopPx + 18, localY)
        val inlinePx = EditorFastScrollPolicy.viewportInlinePx(localY, lineTopPx)
        assertEquals(18, inlinePx)
        assertEquals(
            originalScrollY,
            EditorFastScrollPolicy.restoreScrollY(7, inlinePx, lineTopPx, topPaddingPx, maxScrollY),
        )
        // 顶部留白加回后不得越过最大滚动量。
        assertEquals(
            maxScrollY,
            EditorFastScrollPolicy.restoreScrollY(7, 10, maxScrollY, topPaddingPx, maxScrollY),
        )
        // 负滚动与负行内偏移均收敛到 0。
        assertEquals(0, EditorFastScrollPolicy.viewportLocalY(-24, topPaddingPx))
        assertEquals(0, EditorFastScrollPolicy.restoreScrollY(7, -500, 0, topPaddingPx, maxScrollY))
        // 无顶部留白时行为与旧公式一致。
        assertEquals(lineTopPx + 18, EditorFastScrollPolicy.restoreScrollY(7, 18, lineTopPx, 0, maxScrollY))
    }

    @Test
    fun navigationAnchorPrefersSourceOffsetOverSharedBlockId() {
        val nav = ReaderNavigation()
        val source = "0123456789abcdefghijklmno"
        val first = TextItem(
            key = "shared-a",
            blockId = 7L,
            sourceStart = 0,
            sourceLength = 10,
            text = "0123456789",
            displayStart = 0,
            runs = emptyList(),
            headingLevel = 0,
            quote = false,
            code = false,
            fenced = false,
            rule = false,
            callout = null,
            links = emptyList(),
            tags = emptyList(),
            inlineMath = emptyList(),
            inlineImages = emptyList(),
            taskLine = false,
        )
        val second = first.copy(
            key = "shared-b",
            sourceStart = 10,
            sourceLength = 15,
            text = "abcdefghijklmno",
            displayStart = 10,
        )
        val block = ReadingBlock(7L, 0, source.length, 0, source.length, emptyList(), false)
        val content = NoteContent(
            vaultPath = "/v",
            path = "Shared.md",
            revision = 1L,
            model = DecodedReadingModel(1L, 1L, source, listOf(block), 1),
            items = listOf(first, second),
            media = emptyList(),
            math = emptyList(),
            knowledge = KnowledgeMarkupInfo(emptyList(), emptyList()),
            sourceText = source,
            outline = DocumentOutline(1uL, emptyList<DocumentHeading>()),
            readOnlyReason = null,
            diagramBlocks = emptyList(),
            width = 700,
            bodySize = 17f,
            isMmd = false,
        )
        nav.updateAnchor(
            path = "Shared.md",
            blockId = 7L,
            offsetPx = 999,
            focused = true,
            sourceOffset = 14,
            lineOffsetPx = 18,
        )
        val target = nav.restoreTarget(content)
        assertNotNull(target)
        assertEquals(1, target!!.itemIndex)
        assertEquals(14, target.sourceAnchor)
        assertEquals(18, target.offsetPx)
    }
}
