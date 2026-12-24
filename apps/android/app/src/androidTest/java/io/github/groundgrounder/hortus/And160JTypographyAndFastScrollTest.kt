// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.graphics.Path
import android.graphics.RectF
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.text.TextPaint
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ReaderSpacing
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.editor.EditorColorSpan
import io.github.groundgrounder.hortus.reader.editor.EditorInlineBackgroundSpan
import io.github.groundgrounder.hortus.reader.editor.EditorStrikethroughSpan
import io.github.groundgrounder.hortus.reader.editor.EditorTextSpan
import io.github.groundgrounder.hortus.reader.editor.HeadingBottomRuleSpan
import io.github.groundgrounder.hortus.reader.editor.MediaSpan
import io.github.groundgrounder.hortus.reader.editor.NativeEditor
import io.github.groundgrounder.hortus.reader.editor.QuoteMargin
import io.github.groundgrounder.hortus.reader.editor.TaskCheckboxSpan
import io.github.groundgrounder.hortus.reader.editor.TextLineSpacingSpan
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.RoundedInlineBackgroundSpan
import io.github.groundgrounder.hortus.reader.model.forEachInlineBackgroundPill
import io.github.groundgrounder.hortus.reader.ui.ReaderTextView
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs

@RunWith(AndroidJUnit4::class)
class And160JTypographyAndFastScrollTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)

    @Test
    fun typographyParityAndInlinePillHeightDecoupleFromLineSpacing() {
        val doc = buildString {
            append("# Heading One\n\n")
            append("Intro with `inlineCode()` and ==marked== text.\n\n")
            append("- [ ] Open task item\n")
            append("- [x] Completed task item\n\n")
            append("> Quoted line content\n\n")
            append("```kotlin\nval answer = 42\n```\n\n")
            repeat(35) { i ->
                append("## Section $i\n\n")
                append("Paragraph $i with filler words so both reading and editing scroll across multiple viewports smoothly.\n\n")
            }
        }
        withVault(mapOf("Parity.md" to doc), "Parity.md") { _, activity ->
            activity.join { viewModel.setReaderSpacing(ReaderSpacing.COMPACT) }
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()

            // Verify reading includeFontPadding=false, code block scaling, and compact inline pill height.
            val readingCompact = activity.read {
                val density = resources.displayMetrics.density
                val bodySize = viewModel.bodySizePx.value
                val expectedMetrics = ReaderTypographyMetrics.compute(bodySize, density, ReaderSpacing.COMPACT.multiplier)
                val paraView = checkNotNull(findReaderTextView("inlineCode()")) {
                    "Missing reading paragraph with inline code"
                }
                assertFalse("ReaderTextView must set includeFontPadding=false", paraView.includeFontPadding)
                val pillHeights = measureInlinePillHeights(paraView)
                assertTrue("Expected inline pill heights in reading view, got $pillHeights", pillHeights.isNotEmpty())
                val codeCardView = findTextViewContaining("val answer = 42")
                if (codeCardView != null) {
                    assertEquals(expectedMetrics.codeBlockSizePx, codeCardView.textSize, 0.5f)
                    assertEquals(expectedMetrics.codeBlockLineSpacing, codeCardView.lineSpacingMultiplier, 0.01f)
                }
                Triple(pillHeights.first(), expectedMetrics.containerTopPaddingPx, paraView.includeFontPadding)
            }
            val readingCompactPillH = readingCompact.first
            val expectedTopPad = readingCompact.second

            // Change spacing to RELAXED (1.95x) -> reading inline pill height must stay identical.
            activity.join { viewModel.setReaderSpacing(ReaderSpacing.RELAXED) }
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()
            val readingRelaxedPillH = activity.read {
                val paraView = checkNotNull(findReaderTextView("inlineCode()"))
                measureInlinePillHeights(paraView).first()
            }
            assertTrue(
                "Reading inline pill height must not stretch with line spacing ($readingCompactPillH vs $readingRelaxedPillH)",
                abs(readingRelaxedPillH - readingCompactPillH) <= 1.0f,
            )

            // Switch to Live Preview Edit mode and verify parity properties.
            activity.join { viewModel.setReaderSpacing(ReaderSpacing.COMPACT) }
            clickDesc(R.string.reader_edit)
            await(activity, 15_000) {
                val editor = nativeEditor() ?: return@await false
                val text = editor.text
                editor.layout != null &&
                    text.getSpans(0, text.length, HeadingBottomRuleSpan::class.java).isNotEmpty() &&
                    text.getSpans(0, text.length, EditorInlineBackgroundSpan::class.java).isNotEmpty() &&
                    text.getSpans(0, text.length, EditorStrikethroughSpan::class.java).isNotEmpty()
            }
            val editorCompactPillH = activity.read {
                val editor = checkNotNull(nativeEditor())
                assertFalse("NativeEditor must set includeFontPadding=false", editor.includeFontPadding)
                assertEquals("NativeEditor top padding must match metrics", expectedTopPad, editor.paddingTop)
                val buf = editor.text
                val layout = checkNotNull(editor.layout)
                val h1End = doc.indexOf("\n")
                assertTrue(
                    "H1 must have HeadingBottomRuleSpan",
                    buf.getSpans(0, h1End, HeadingBottomRuleSpan::class.java).isNotEmpty(),
                )
                val doneStart = doc.indexOf("Completed task item")
                assertTrue(
                    "Completed task must have EditorStrikethroughSpan",
                    buf.getSpans(doneStart, doneStart + 5, EditorStrikethroughSpan::class.java).isNotEmpty(),
                )
                assertTrue(
                    "Completed task must have muted EditorColorSpan",
                    buf.getSpans(doneStart, doneStart + 5, EditorColorSpan::class.java).isNotEmpty(),
                )
                val quoteStart = doc.indexOf("Quoted line")
                assertTrue(
                    "Quote must have QuoteMargin",
                    buf.getSpans(quoteStart, quoteStart + 5, QuoteMargin::class.java).isNotEmpty(),
                )
                assertTrue(
                    "Inline code / highlight must use EditorInlineBackgroundSpan",
                    buf.getSpans(0, buf.length, EditorInlineBackgroundSpan::class.java).size >= 2,
                )
                val codeStart = doc.indexOf("inlineCode()")
                val codeBgSpans = buf.getSpans(codeStart, codeStart + 6, RoundedInlineBackgroundSpan::class.java)
                assertTrue("Expected RoundedInlineBackgroundSpan on inline code", codeBgSpans.isNotEmpty())
                val heights = ArrayList<Float>()
                forEachInlineBackgroundPill(
                    layout = layout,
                    text = buf,
                    clipTopY = 0,
                    clipBottomY = layout.height,
                    scratchPaint = TextPaint(),
                    scratchPath = Path(),
                    scratchRect = RectF(),
                ) { span, bounds ->
                    if (span === codeBgSpans.first()) heights.add(bounds.height)
                }
                assertTrue("Expected measured editor inline pill height", heights.isNotEmpty())
                heights.first()
            }

            // Switch editor spacing to RELAXED (1.95x) -> pill height must stay decoupled from line spacing.
            activity.join { viewModel.setReaderSpacing(ReaderSpacing.RELAXED) }
            SystemClock.sleep(300)
            instrumentation.waitForIdleSync()
            val editorRelaxedPillH = activity.read {
                val editor = checkNotNull(nativeEditor())
                val buf = editor.text
                val layout = checkNotNull(editor.layout)
                val codeStart = doc.indexOf("inlineCode()")
                val codeBgSpans = buf.getSpans(codeStart, codeStart + 6, RoundedInlineBackgroundSpan::class.java)
                val heights = ArrayList<Float>()
                forEachInlineBackgroundPill(
                    layout = layout,
                    text = buf,
                    clipTopY = 0,
                    clipBottomY = layout.height,
                    scratchPaint = TextPaint(),
                    scratchPath = Path(),
                    scratchRect = RectF(),
                ) { span, bounds ->
                    if (span === codeBgSpans.first()) heights.add(bounds.height)
                }
                heights.first()
            }
            assertTrue(
                "Editor inline pill height must not stretch with line spacing ($editorCompactPillH vs $editorRelaxedPillH)",
                abs(editorRelaxedPillH - editorCompactPillH) <= 1.0f,
            )

            // Exit edit, scroll down to Section 18 in Reading, switch to Edit and back -> minimal viewport jump.
            clickDesc(R.string.editor_done)
            await(activity) { !viewModel.editState.value.active }
            val section18Offset = doc.indexOf("## Section 18")
            activity.onActivity { it.viewModel.openOutline(section18Offset) }
            await(activity) {
                val content = viewModel.readerState.value.content ?: return@await false
                viewModel.readerState.value.scrollTarget == null &&
                    (viewModel.restoreTarget(content)?.sourceAnchor ?: 0) >= section18Offset - 40
            }
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()
            val readAnchorBefore = activity.read {
                val content = checkNotNull(viewModel.readerState.value.content)
                viewModel.restoreTarget(content)?.sourceAnchor ?: 0
            }
            clickDesc(R.string.reader_edit)
            await(activity) { nativeEditor()?.layout != null && (nativeEditor()?.scrollY ?: 0) > 0 }
            SystemClock.sleep(200)
            instrumentation.waitForIdleSync()
            val editOffset = activity.read {
                val editor = checkNotNull(nativeEditor())
                val layout = checkNotNull(editor.layout)
                val line = layout.getLineForVertical((editor.scrollY - editor.totalPaddingTop).coerceAtLeast(0))
                layout.getLineStart(line)
            }
            assertTrue(
                "Read->Edit anchor jumped too far: read=$readAnchorBefore, edit=$editOffset",
                abs(editOffset - readAnchorBefore) <= 220,
            )
            clickDesc(R.string.editor_done)
            await(activity) { !viewModel.editState.value.active }
            SystemClock.sleep(200)
            instrumentation.waitForIdleSync()
            val readAnchorAfter = activity.read {
                val content = checkNotNull(viewModel.readerState.value.content)
                viewModel.restoreTarget(content)?.sourceAnchor ?: 0
            }
            assertTrue(
                "Edit->Read anchor jumped too far: edit=$editOffset, readAfter=$readAnchorAfter",
                abs(readAnchorAfter - editOffset) <= 220,
            )
        }
    }

    @Test
    fun editorFlingScrollbarDragAndBodyInteractionsWorkWithoutRegressions() {
        val doc = buildString {
            append("# Fast Scroll Lab\n\n")
            append("- [ ] Toggle me task\n\n")
            append("| ColA | ColB |\n| :--- | :--- |\n| Cell1 | Cell2 |\n\n")
            repeat(90) { i ->
                append("## Block $i\n\n")
                append("Paragraph $i provides substantial scrollable length for inertia fling and scrollbar dragging verification.\n\n")
            }
        }
        withVault(mapOf("FastScroll.md" to doc), "FastScroll.md") { _, activity ->
            clickDesc(R.string.reader_edit)
            await(activity, 15_000) {
                val editor = nativeEditor() ?: return@await false
                editor.layout != null &&
                    editor.text.getSpans(0, editor.length(), TaskCheckboxSpan::class.java).isNotEmpty() &&
                    editor.text.getSpans(0, editor.length(), MediaSpan::class.java).isNotEmpty()
            }
            // Move cursor cleanly to the start and hide any soft keyboard before testing scrollbar drag.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.setSelection(0, 0)
                editor.publish()
                editor.scrollTo(0, 0)
            }
            if (activity.read { imeBottomPx() > 0 }) {
                device.pressBack()
                await(activity) { imeBottomPx() == 0 }
            }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val layout = editor.layout ?: return@await false
                if (editor.isFlingRunning() || editor.scrollY != 0) return@await false
                val buf = editor.text
                val task = buf.getSpans(0, buf.length, TaskCheckboxSpan::class.java).singleOrNull()
                    ?: return@await false
                val media = buf.getSpans(0, buf.length, MediaSpan::class.java).firstOrNull()
                    ?: return@await false
                val visible = editor.visibleLineRange() ?: return@await false
                layout.getLineForOffset(buf.getSpanStart(task)) in visible &&
                    layout.getLineForOffset(buf.getSpanStart(media)) in visible
            }

            val editorGeom = activity.read {
                val editor = checkNotNull(nativeEditor())
                val loc = IntArray(2).also(editor::getLocationOnScreen)
                val layout = checkNotNull(editor.layout)
                val maxScroll = (layout.height + editor.totalPaddingTop + editor.totalPaddingBottom - editor.height).coerceAtLeast(0)
                intArrayOf(loc[0], loc[1], editor.width, editor.height, maxScroll)
            }
            val left = editorGeom[0]
            val top = editorGeom[1]
            val width = editorGeom[2]
            val height = editorGeom[3]
            val maxScroll = editorGeom[4]
            assertTrue("Expected scrollable long document, maxScroll=$maxScroll", maxScroll > height)

            // 1. Right-edge 20dp scrollbar drag from top to bottom jumps near end without moving selection or popping IME.
            val density = activity.read { resources.displayMetrics.density }
            val dragX = left + width - (6f * density).toInt()
            val dragTopY = top + (20f * density).toInt()
            val dragBottomY = top + height - (20f * density).toInt()
            assertTrue(device.swipe(dragX, dragTopY, dragX, dragBottomY, 18))
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                !editor.isFlingRunning() && editor.scrollY >= (maxScroll * 0.85f).toInt()
            }
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                val layout = checkNotNull(editor.layout)
                val currentMax = (layout.height + editor.totalPaddingTop + editor.totalPaddingBottom - editor.height).coerceAtLeast(0)
                assertTrue(
                    "Scrollbar drag did not jump close to end: scrollY=${editor.scrollY}, max=$currentMax",
                    editor.scrollY >= (currentMax * 0.85f).toInt(),
                )
                assertEquals("Scrollbar drag must not move selection start", 0, editor.selectionStart)
                assertEquals("Scrollbar drag must not move selection end", 0, editor.selectionEnd)
                assertEquals("Scrollbar drag must not pop soft keyboard", 0, host.imeBottomPx())
            }

            val afterDragDown = activity.read { checkNotNull(nativeEditor()).scrollY }
            // Drag back to top.
            assertTrue(device.swipe(dragX, dragBottomY, dragX, dragTopY, 18))
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                !editor.isFlingRunning() && editor.scrollY <= (height * 0.20f).toInt()
            }
            val (afterDragTop, curMaxAfterTop) = activity.read {
                val e = checkNotNull(nativeEditor())
                val l = checkNotNull(e.layout)
                val m = (l.height + e.totalPaddingTop + e.totalPaddingBottom - e.height).coerceAtLeast(0)
                e.scrollY to m
            }
            assertTrue(
                "Scrollbar drag back to top failed: scrollY=$afterDragTop, afterDragDown=$afterDragDown, max=$curMaxAfterTop, height=$height, top=$top, dragTopY=$dragTopY, dragBottomY=$dragBottomY",
                afterDragTop <= (height * 0.20f).toInt(),
            )

            // 2. Fast upward fling in body continues advancing scrollY after release.
            val bodyX = left + (width * 0.45f).toInt()
            val swipeLowY = top + (height * 0.78f).toInt()
            val swipeHighY = top + (height * 0.20f).toInt()
            val upFlingCount = activity.read { checkNotNull(nativeEditor()).flingCount() }
            assertTrue(device.swipe(bodyX, swipeLowY, bodyX, swipeHighY, 4))
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                editor.flingCount() > upFlingCount && !editor.isFlingRunning()
            }
            val (atReleaseUp, afterFlingUp) = activity.read {
                val editor = checkNotNull(nativeEditor())
                editor.lastFlingStartScrollY() to editor.scrollY
            }
            assertTrue(
                "Expected upward inertia fling to continue advancing: atRelease=$atReleaseUp, settled=$afterFlingUp",
                afterFlingUp > atReleaseUp,
            )

            // Fast downward fling from mid-document continues scrolling back toward top after release.
            val midScroll = activity.read {
                val editor = checkNotNull(nativeEditor())
                val layout = checkNotNull(editor.layout)
                val currentMax = (layout.height + editor.totalPaddingTop + editor.totalPaddingBottom - editor.height).coerceAtLeast(0)
                currentMax / 2
            }
            activity.onActivity { it.nativeEditor()?.scrollTo(0, midScroll) }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val layout = editor.layout ?: return@await false
                if (editor.isFlingRunning()) return@await false
                val currentMax = (layout.height + editor.totalPaddingTop + editor.totalPaddingBottom - editor.height).coerceAtLeast(0)
                editor.scrollY > editor.height && editor.scrollY < currentMax - editor.height
            }
            val downFlingCount = activity.read { checkNotNull(nativeEditor()).flingCount() }
            assertTrue(device.swipe(bodyX, swipeHighY, bodyX, swipeLowY, 4))
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                editor.flingCount() > downFlingCount && !editor.isFlingRunning()
            }
            val (atReleaseDown, afterFlingDown) = activity.read {
                val editor = checkNotNull(nativeEditor())
                editor.lastFlingStartScrollY() to editor.scrollY
            }
            assertTrue(
                "Expected downward inertia fling to continue scrolling up: atRelease=$atReleaseDown, settled=$afterFlingDown",
                atReleaseDown > 0 && afterFlingDown < atReleaseDown,
            )

            // Return to top for body interaction checks.
            activity.onActivity { it.nativeEditor()?.scrollTo(0, 0) }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val layout = editor.layout ?: return@await false
                if (editor.isFlingRunning() || editor.scrollY != 0) return@await false
                val buf = editor.text
                val task = buf.getSpans(0, buf.length, TaskCheckboxSpan::class.java).singleOrNull()
                    ?: return@await false
                val media = buf.getSpans(0, buf.length, MediaSpan::class.java).firstOrNull()
                    ?: return@await false
                val visible = editor.visibleLineRange() ?: return@await false
                layout.getLineForOffset(buf.getSpanStart(task)) in visible &&
                    layout.getLineForOffset(buf.getSpanStart(media)) in visible
            }

            // 3. Task checkbox toggle still works.
            val taskPoint = activity.read {
                val editor = checkNotNull(nativeEditor())
                val task = editor.text.getSpans(0, editor.length(), TaskCheckboxSpan::class.java).single()
                val offset = editor.text.getSpanStart(task)
                val layout = checkNotNull(editor.layout)
                val line = layout.getLineForOffset(offset)
                val loc = IntArray(2).also(editor::getLocationOnScreen)
                intArrayOf(
                    loc[0] + editor.totalPaddingLeft + layout.getPrimaryHorizontal(offset).toInt() + (editor.textSize / 3).toInt(),
                    loc[1] + editor.totalPaddingTop + (layout.getLineTop(line) + layout.getLineBottom(line)) / 2 - editor.scrollY,
                )
            }
            assertTrue(device.click(taskPoint[0], taskPoint[1]))
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val buf = editor.text
                !editor.isFlingRunning() && editor.isAnalysisCurrent() &&
                    buf.contains("- [x] Toggle me task") &&
                    buf.getSpans(0, buf.length, MediaSpan::class.java).isNotEmpty()
            }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val layout = editor.layout ?: return@await false
                if (editor.isFlingRunning() || !editor.isAnalysisCurrent()) return@await false
                val media = editor.text.getSpans(0, editor.length(), MediaSpan::class.java).firstOrNull()
                    ?: return@await false
                val line = layout.getLineForOffset(editor.text.getSpanStart(media))
                val visible = editor.visibleLineRange() ?: return@await false
                line in visible
            }

            // 4. Table card tap opens table editor sheet.
            val tablePoint = activity.read {
                val editor = checkNotNull(nativeEditor())
                val span = editor.text.getSpans(0, editor.length(), MediaSpan::class.java).first()
                val offset = editor.text.getSpanStart(span)
                val layout = checkNotNull(editor.layout)
                val line = layout.getLineForOffset(offset)
                val loc = IntArray(2).also(editor::getLocationOnScreen)
                intArrayOf(
                    loc[0] + editor.totalPaddingLeft + 48,
                    loc[1] + editor.totalPaddingTop + (layout.getLineTop(line) + layout.getLineBottom(line)) / 2 - editor.scrollY,
                    loc[1],
                    editor.height,
                )
            }
            assertTrue(
                "Table card must be inside viewport before tap: $tablePoint",
                tablePoint[1] in tablePoint[2] until (tablePoint[2] + tablePoint[3]),
            )
            assertTrue(device.click(tablePoint[0], tablePoint[1]))
            assertNotNull(
                "Table card tap should open table editor (tapped ${tablePoint[0]},${tablePoint[1]})",
                device.wait(Until.findObject(By.desc(context.getString(R.string.editor_table_source))), 5_000)
                    ?: device.wait(Until.findObject(By.text(context.getString(R.string.editor_table_source))), 2_000),
            )
            val cancelLabel = context.getString(R.string.reader_cancel)
            checkNotNull(
                device.findObject(By.text(cancelLabel)) ?: device.findObject(By.desc(cancelLabel)),
            ) { "Missing table editor cancel button" }.click()
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                !editor.isFlingRunning() && editor.visibleLineRange()?.first == 0
            }

            // 5. Normal body tap + typing inserts text without regression.
            val bodyTapPoint = activity.read {
                val editor = checkNotNull(nativeEditor())
                val offset = editor.text.toString().indexOf("Fast Scroll Lab") + "Fast Scroll Lab".length
                val layout = checkNotNull(editor.layout)
                val line = layout.getLineForOffset(offset)
                val loc = IntArray(2).also(editor::getLocationOnScreen)
                intArrayOf(
                    loc[0] + editor.totalPaddingLeft + layout.getPrimaryHorizontal(offset).toInt() + 4,
                    loc[1] + editor.totalPaddingTop + (layout.getLineTop(line) + layout.getLineBottom(line)) / 2 - editor.scrollY,
                )
            }
            assertTrue(device.click(bodyTapPoint[0], bodyTapPoint[1]))
            instrumentation.waitForIdleSync()
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.editableText.insert(editor.selectionStart, " OK")
                editor.publish()
            }
            await(activity) { nativeEditor()?.text?.contains("Fast Scroll Lab OK") == true }

            // 6. Exit edit and verify reading-mode VerticalScrollbar drag still jumps to bottom cleanly.
            clickDesc(R.string.editor_done)
            await(activity) { !viewModel.editState.value.active }
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()
            val readerBefore = activity.read {
                val content = checkNotNull(viewModel.readerState.value.content)
                viewModel.restoreTarget(content)?.itemIndex ?: 0
            }
            val readingArea = activity.read {
                val heading = checkNotNull(findTextViewContaining("Fast Scroll Lab"))
                val loc = IntArray(2).also(heading::getLocationOnScreen)
                val rightEdge = loc[0] + heading.width + (24f * resources.displayMetrics.density).toInt()
                intArrayOf(
                    (rightEdge - 5f * resources.displayMetrics.density).toInt(),
                    loc[1] + (24f * resources.displayMetrics.density).toInt(),
                    window.decorView.height - (64f * resources.displayMetrics.density).toInt(),
                )
            }
            assertTrue(device.swipe(readingArea[0], readingArea[1], readingArea[0], readingArea[2], 20))
            await(activity) {
                val content = viewModel.readerState.value.content ?: return@await false
                (viewModel.restoreTarget(content)?.itemIndex ?: 0) >= readerBefore + 20
            }
        }
    }

    @Test
    fun unifiedSourceModeHasUniformSpacingNoPillsAndFullSyntaxHighlighting() {
        val doc = buildString {
            append("---\ntitle: Source Test\ntags: [one, two]\n---\n\n")
            append("# Bold Heading\n\n")
            append("Text with `code()`, ==highlight==, and [[WikiLink]].\n\n")
            append("```kotlin\nfun greet(name: String): String = \"hi\"\n```\n")
        }
        withVault(mapOf("UnifiedSource.md" to doc), "UnifiedSource.md") { _, activity ->
            clickDesc(R.string.workspace_source)
            await(activity, 15_000) {
                val editor = nativeEditor() ?: return@await false
                editor.isReadOnlyMode() &&
                    editor.layout != null &&
                    editor.text.getSpans(0, editor.length(), EditorTextSpan::class.java).isNotEmpty() &&
                    editor.text.getSpans(0, editor.length(), EditorColorSpan::class.java).isNotEmpty()
            }
            fun MainActivity.assertUnifiedSourceInvariants(expectedReadOnly: Boolean) {
                val editor = checkNotNull(nativeEditor())
                assertEquals(expectedReadOnly, editor.isReadOnlyMode())
                assertFalse("Native scrollbar must be disabled in favor of unified Compose scrollbar", editor.isVerticalScrollBarEnabled)
                assertEquals(android.graphics.Typeface.MONOSPACE, editor.typeface)
                assertFalse(editor.includeFontPadding)
                val buf = editor.text
                assertTrue(
                    "sourceMode must not attach rounded inline pills",
                    buf.getSpans(0, buf.length, EditorInlineBackgroundSpan::class.java).isEmpty(),
                )
                val fmStart = doc.indexOf("title: Source Test")
                val codeStart = doc.indexOf("fun greet")
                val bodyStart = doc.indexOf("Text with")
                val fmLine = checkNotNull(editor.layout).getLineForOffset(fmStart)
                val codeLine = checkNotNull(editor.layout).getLineForOffset(codeStart)
                val bodyLine = checkNotNull(editor.layout).getLineForOffset(bodyStart)
                val layout = checkNotNull(editor.layout)
                val fmH = layout.getLineBottom(fmLine) - layout.getLineTop(fmLine)
                val codeH = layout.getLineBottom(codeLine) - layout.getLineTop(codeLine)
                val bodyH = layout.getLineBottom(bodyLine) - layout.getLineTop(bodyLine)
                assertEquals("Frontmatter and body line heights must match in sourceMode", bodyH, fmH)
                assertEquals("Code block and body line heights must match in sourceMode", bodyH, codeH)
                assertTrue(
                    "Frontmatter YAML must have syntax color spans",
                    buf.getSpans(fmStart, fmStart + 5, EditorColorSpan::class.java).isNotEmpty(),
                )
                assertTrue(
                    "Fenced code block must have syntax color spans",
                    buf.getSpans(codeStart, codeStart + 3, EditorColorSpan::class.java).isNotEmpty(),
                )
                assertTrue(
                    "TextLineSpacingSpan must be applied uniformly",
                    buf.getSpans(0, buf.length, TextLineSpacingSpan::class.java).isNotEmpty(),
                )
            }
            activity.onActivity { it.assertUnifiedSourceInvariants(expectedReadOnly = true) }

            // Enter Edit mode while keeping sourceMode=true -> identical engine and invariants.
            clickDesc(R.string.reader_edit)
            await(activity, 15_000) {
                val editor = nativeEditor() ?: return@await false
                viewModel.editState.value.active &&
                    viewModel.editState.value.sourceMode &&
                    !editor.isReadOnlyMode() &&
                    editor.text.getSpans(0, editor.length(), EditorColorSpan::class.java).isNotEmpty()
            }
            activity.onActivity { it.assertUnifiedSourceInvariants(expectedReadOnly = false) }
        }
    }

    @Test
    fun softWrappedParagraphSpacingIsConstantAndHighlightPillHugsFirstChar() {
        val longParagraph = buildString {
            append("Long wrapped paragraph start ")
            repeat(18) { i -> append("segment$i alpha beta gamma delta ") }
            append("end.")
        }
        // 生成多个前置逐字递增的跨行高亮候选并放在首屏，确保手机与平板均必有 ==高亮跨行测试标记文字== 跨软折行换行。
        val highlightWord = "高亮跨行测试标记文字"
        val wrapSamples = (0..18).map { pad ->
            "P$pad: " + "甲".repeat(pad) + "常规说明文字 ==$highlightWord== 后续说明。"
        }
        val doc = buildString {
            append("# Very Long Wrapped Heading One That Spans Multiple Visual Lines On Mobile\n\n")
            for (line in wrapSamples) append(line).append("\n\n")
            append("$longParagraph\n\n")
            append("Tail paragraph to keep caret away from heading and samples.\n")
        }
        withVault(mapOf("WrapParity.md" to doc), "WrapParity.md") { _, activity ->
            activity.join { viewModel.setReaderSpacing(ReaderSpacing.COMFORTABLE) }
            SystemClock.sleep(200)
            instrumentation.waitForIdleSync()

            // 1. 阅读态跨软折行高亮首行左缘须紧贴高亮首字而非从 x=0 铺满整行。
            val readingChecked = activity.read {
                var checked = 0
                for (index in wrapSamples.indices) {
                    val view = findReaderTextView("P$index:") ?: continue
                    val layout = view.layout ?: continue
                    val text = view.text
                    val hlStart = text.indexOf(highlightWord)
                    if (hlStart < 0) continue
                    val hlEnd = hlStart + highlightWord.length
                    if (layout.getLineForOffset(hlStart) == layout.getLineForOffset(hlEnd - 1)) continue
                    val spans = (text as android.text.Spanned).getSpans(hlStart, hlEnd, RoundedInlineBackgroundSpan::class.java)
                    if (spans.isEmpty()) continue
                    val targetSpan = spans.first()
                    val firstLinePills = ArrayList<io.github.groundgrounder.hortus.reader.model.InlinePillBounds>()
                    forEachInlineBackgroundPill(
                        layout = layout,
                        text = text,
                        clipTopY = 0,
                        clipBottomY = layout.height,
                        scratchPaint = TextPaint(),
                        scratchPath = Path(),
                        scratchRect = RectF(),
                    ) { span, bounds ->
                        if (span === targetSpan) firstLinePills.add(bounds)
                    }
                    assertTrue("Expected multi-line pill segments on P$index", firstLinePills.size >= 2)
                    val firstCharX = layout.getPrimaryHorizontal(hlStart)
                    val firstPill = firstLinePills.first()
                    assertTrue(
                        "Reading wrapped highlight left=${firstPill.left} should hug firstCharX=$firstCharX (width=${layout.width})",
                        abs(firstPill.left - (firstCharX - targetSpan.horizontalPaddingPx)) <= 6f &&
                            firstPill.left > layout.width * 0.15f,
                    )
                    checked++
                    break
                }
                checked
            }
            assertTrue("Expected at least one soft-wrapped highlight sample in Reading view", readingChecked >= 1)

            // 2. 切入实时预览编辑态，移走光标确保全部段落处于预览状态并验证底部无永久裁切白边。
            clickDesc(R.string.reader_edit)
            await(activity, 15_000) {
                val editor = nativeEditor() ?: return@await false
                editor.layout != null &&
                    editor.text.getSpans(0, editor.length(), EditorInlineBackgroundSpan::class.java).isNotEmpty()
            }
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.setSelection(doc.indexOf("Tail paragraph"))
                editor.publish()
            }
            instrumentation.waitForIdleSync()
            SystemClock.sleep(250)

            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                assertEquals("Editor bottom padding must be 0 to avoid floating clip band", 0, editor.paddingBottom)
                val layout = checkNotNull(editor.layout)
                val buf = editor.text

                // 2a. 长段落 5+ 软折行相邻基线间距必须恒定（误差 <= 1 px），折行 H1 的 topExtraPx 不得泄漏至第 2 行。
                val h1End = doc.indexOf("\n")
                val h1First = layout.getLineForOffset(0)
                val h1Last = layout.getLineForOffset((h1End - 1).coerceAtLeast(0))
                if (h1Last > h1First) {
                    val h1Line0H = layout.getLineBottom(h1First) - layout.getLineTop(h1First)
                    val h1Line1H = layout.getLineBottom(h1First + 1) - layout.getLineTop(h1First + 1)
                    assertTrue(
                        "Wrapped H1 topExtraPx leaked into line 2: line0=$h1Line0H, line1=$h1Line1H",
                        h1Line1H <= h1Line0H,
                    )
                }
                val pStart = doc.indexOf("Long wrapped paragraph start")
                val pEnd = pStart + longParagraph.length
                val pFirst = layout.getLineForOffset(pStart)
                val pLast = layout.getLineForOffset((pEnd - 1).coerceAtLeast(pStart))
                assertTrue("Expected >= 5 wrapped lines in long paragraph, got ${pLast - pFirst + 1}", pLast - pFirst + 1 >= 5)
                val deltas = (pFirst until pLast).map { line ->
                    layout.getLineBaseline(line + 1) - layout.getLineBaseline(line)
                }
                val refDelta = deltas.first()
                for ((i, delta) in deltas.withIndex()) {
                    assertTrue(
                        "Wrapped line baseline delta drifted at line offset $i: expected $refDelta, got $delta (all=$deltas)",
                        abs(delta - refDelta) <= 1,
                    )
                }

                // 2b. 跨软折行高亮首行左缘须紧贴高亮首字而非从 x=0 铺满整行。
                var editorChecked = 0
                for (index in wrapSamples.indices) {
                    val sampleOffset = doc.indexOf("P$index:")
                    if (sampleOffset < 0) continue
                    val hlStart = doc.indexOf(highlightWord, sampleOffset)
                    if (hlStart < 0) continue
                    val hlEnd = hlStart + highlightWord.length
                    if (layout.getLineForOffset(hlStart) == layout.getLineForOffset(hlEnd - 1)) continue
                    val spans = buf.getSpans(hlStart, hlEnd, RoundedInlineBackgroundSpan::class.java)
                    if (spans.isEmpty()) continue
                    val targetSpan = spans.first()
                    val pills = ArrayList<io.github.groundgrounder.hortus.reader.model.InlinePillBounds>()
                    forEachInlineBackgroundPill(
                        layout = layout,
                        text = buf,
                        clipTopY = 0,
                        clipBottomY = layout.height,
                        scratchPaint = TextPaint(),
                        scratchPath = Path(),
                        scratchRect = RectF(),
                    ) { span, bounds ->
                        if (span === targetSpan) pills.add(bounds)
                    }
                    assertTrue("Expected multi-line editor pill segments on P$index", pills.size >= 2)
                    val firstCharX = layout.getPrimaryHorizontal(hlStart)
                    val firstPill = pills.first()
                    assertTrue(
                        "Editor wrapped highlight left=${firstPill.left} should hug firstCharX=$firstCharX (width=${layout.width})",
                        abs(firstPill.left - (firstCharX - targetSpan.horizontalPaddingPx)) <= 6f &&
                            firstPill.left > layout.width * 0.15f,
                    )
                    editorChecked++
                    break
                }
                assertTrue("Expected at least one soft-wrapped highlight sample in Editor view", editorChecked >= 1)
            }
        }
    }

    private fun measureInlinePillHeights(view: ReaderTextView): List<Float> {
        val layout = view.layout ?: return emptyList()
        val heights = ArrayList<Float>()
        forEachInlineBackgroundPill(
            layout = layout,
            text = view.text,
            clipTopY = 0,
            clipBottomY = layout.height,
            scratchPaint = TextPaint(),
            scratchPath = Path(),
            scratchRect = RectF(),
        ) { _, bounds ->
            heights.add(bounds.height)
        }
        return heights
    }

    private fun MainActivity.imeBottomPx(): Int {
        val insets = ViewCompat.getRootWindowInsets(window.decorView) ?: return 0
        return insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
    }

    private fun MainActivity.findReaderTextView(needle: String): ReaderTextView? {
        fun find(view: View): ReaderTextView? {
            if (view is ReaderTextView && view.text.toString().contains(needle)) return view
            if (view is ViewGroup) {
                for (i in 0 until view.childCount) find(view.getChildAt(i))?.let { return it }
            }
            return null
        }
        return find(window.decorView)
    }

    private fun MainActivity.findTextViewContaining(needle: String): TextView? {
        fun find(view: View): TextView? {
            if (view is TextView && view.text?.toString()?.contains(needle) == true) return view
            if (view is ViewGroup) {
                for (i in 0 until view.childCount) find(view.getChildAt(i))?.let { return it }
            }
            return null
        }
        return find(window.decorView)
    }

    private fun MainActivity.nativeEditor(): NativeEditor? {
        fun find(view: View): NativeEditor? {
            if (view is NativeEditor) return view
            if (view is ViewGroup) {
                for (i in 0 until view.childCount) find(view.getChildAt(i))?.let { return it }
            }
            return null
        }
        return find(window.decorView)
    }

    private fun clickDesc(labelRes: Int) {
        val text = context.getString(labelRes)
        checkNotNull(device.wait(Until.findObject(By.desc(text)), 8_000)) {
            "Missing control: $text"
        }.click()
    }

    private fun withVault(
        files: Map<String, String>,
        initialNote: String,
        block: (File, ActivityScenario<MainActivity>) -> Unit,
    ) {
        ParcelFileDescriptor.AutoCloseInputStream(
            instrumentation.uiAutomation.executeShellCommand("appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow"),
        ).use { it.readBytes() }
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "and160j-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            files.forEach { (name, text) -> File(vault, name).writeText(text) }
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                putExtra(LaunchExtras.EXTRA_OPEN_VAULT, vault.absolutePath)
                putExtra(LaunchExtras.EXTRA_OPEN_NOTE, initialNote)
            }
            ActivityScenario.launch<MainActivity>(intent).use { activity ->
                await(activity) { viewModel.readerState.value.content?.path == initialNote }
                activity.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
                activity.onActivity { it.viewModel.resetWorkspace() }
                instrumentation.waitForIdleSync()
                block(vault, activity)
            }
        } finally {
            vault.deleteRecursively()
        }
    }

    private fun await(
        activity: ActivityScenario<MainActivity>,
        timeoutMs: Long = 14_000,
        predicate: MainActivity.() -> Boolean,
    ) {
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            if (activity.read(predicate)) return
            SystemClock.sleep(50)
        }
        val state = activity.read {
            val editor = nativeEditor()
            "active=${viewModel.editState.value.active}, scrollY=${editor?.scrollY}, " +
                "fling=${editor?.isFlingRunning()}, note=${viewModel.readerState.value.content?.path}"
        }
        fail("Timed out waiting for expected state ($state)")
    }

    private fun ActivityScenario<MainActivity>.join(action: MainActivity.() -> Job?) {
        val job = read(action)
        runBlocking { withTimeout(15_000) { checkNotNull(job).join() } }
        instrumentation.waitForIdleSync()
    }

    private fun <T> ActivityScenario<MainActivity>.read(action: MainActivity.() -> T): T {
        val result = AtomicReference<T>()
        onActivity { result.set(it.action()) }
        return result.get()
    }
}
