// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.graphics.Color
import android.os.Environment
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.compose.ui.graphics.Color as ComposeColor
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import io.github.groundgrounder.hortus.core.model.TableItem
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.editor.EditorHeavyDocPolicy
import io.github.groundgrounder.hortus.reader.editor.EditorTextSpan
import io.github.groundgrounder.hortus.reader.editor.FrontmatterSummarySpan
import io.github.groundgrounder.hortus.reader.editor.MediaSpan
import io.github.groundgrounder.hortus.reader.editor.NativeEditor
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.ui.TableCellLinks
import io.github.groundgrounder.hortus.reader.ui.buildTable
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.atomic.AtomicReference

@RunWith(AndroidJUnit4::class)
class And160IStabilityAndNavigationTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)
    private val tablet = context.resources.configuration.screenWidthDp >= 600

    @Test
    fun heavyDocumentOpensEditsSavesFullTextAndViewsSourceWithoutCrash() {
        val heavyText = buildString {
            append("# Heavy Regression Doc\n\n")
            // 15,000-character zero-newline single line
            append("longword_".repeat(1_670))
            append("\n\n")
            // Mermaid fence
            append("```mermaid\nflowchart LR\n    A[Start] --> B[End]\n```\n\n")
            // 110-row wide table
            append("| C1 | C2 | C3 | C4 | C5 | C6 |\n")
            append("| :--- | :---: | ---: | :--- | :--- | :--- |\n")
            repeat(110) { r ->
                append("| R${r}A | R${r}B | R${r}C | R${r}D | R${r}E | R${r}F |\n")
            }
            append("\n")
            // >= 5,000 lines and >= 300 KB total
            repeat(5_100) { i ->
                append("Paragraph line $i with enough filler text to cross three hundred kilobytes smoothly.\n")
            }
        }
        assertTrue("Expected >= 300 KB synthesized doc, got ${heavyText.length}", heavyText.length >= 300_000)
        val metrics = EditorHeavyDocPolicy.measureDocument(heavyText)
        assertTrue(metrics.isHeavy)
        assertTrue(metrics.hasLongLines)
        assertTrue(metrics.lineCount >= 5_000)

        val fileName = "Heavy.md"
        withVault(mapOf(fileName to heavyText), fileName) { vault, activity ->
            clickDesc(R.string.reader_edit)
            await(activity, 20_000) {
                viewModel.editState.value.active && nativeEditor() != null
            }
            assertNotNull(
                "Heavy-mode banner should appear in editor",
                device.wait(Until.findObject(By.text(context.getString(R.string.editor_heavy_mode_banner))), 6_000),
            )
            // Verify simple break strategy on long-line heavy editor.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                assertEquals(
                    android.graphics.text.LineBreaker.BREAK_STRATEGY_SIMPLE,
                    editor.breakStrategy,
                )
            }

            // Prepend a marker and save; full disk file must remain byte-for-byte intact.
            val marker = "PREFIX_OK "
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.setSelection(0)
                editor.editableText.insert(0, marker)
                editor.publish()
            }
            instrumentation.waitForIdleSync()
            clickDesc(R.string.editor_done)
            await(activity, 20_000) {
                !viewModel.editState.value.active && nativeEditor() == null
            }
            val saved = File(vault, fileName).readText()
            assertEquals("Saved heavy doc must keep full exact text without truncation", marker + heavyText, saved)

            // Switch to read-only source mode (chunked LazyColumn virtualization) without crashing.
            clickDesc(R.string.workspace_source)
            assertNotNull(
                "Read-only source view should render",
                device.wait(Until.findObject(By.desc(context.getString(R.string.source_view_body))), 8_000),
            )
            assertNull("Must stay out of edit mode", activity.read { viewModel.editState.value.active }.takeIf { it })
        }
    }

    @Test
    fun outlineJumpWorksWhileEditingWithShiftedDraftAndInReadOnlySourceMode() {
        val doc = buildString {
            append("# Intro Heading\n\n")
            repeat(40) { i ->
                append("Filler paragraph $i with enough words to force scrolling far down the document.\n\n")
            }
            append("## Final Target Heading\n\n")
            append("Bottom line content.\n")
        }
        val originalTargetOffset = doc.indexOf("## Final Target Heading")
        withVault(mapOf("OutlineNote.md" to doc), "OutlineNote.md") { _, activity ->
            clickDesc(R.string.reader_edit)
            await(activity) { viewModel.editState.value.active && nativeEditor() != null }

            // Prepend lines before the heading so saved snapshot offsets drift relative to live draft.
            val prepend = "Inserted draft line A\nInserted draft line B\n\n"
            val expectedShiftedOffset = originalTargetOffset + prepend.length
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.setSelection(0)
                editor.editableText.insert(0, prepend)
                editor.publish()
            }
            await(activity, 15_000) {
                val targetRow = viewModel.knowledgeState.value.outline.firstOrNull {
                    it.title.contains("Final Target Heading")
                }
                targetRow != null && targetRow.start == expectedShiftedOffset
            }

            // On phone, tap the reachable outline entry while editing; on tablet, open outline tab/sheet.
            if (!tablet) {
                clickDesc(R.string.knowledge_outline)
            } else {
                activity.onActivity { it.viewModel.openKnowledge(KnowledgeTab.OUTLINE, sheet = true) }
            }
            val headingNode = checkNotNull(
                device.wait(Until.findObject(By.textContains("Final Target Heading")), 6_000),
            ) { "Outline entry should be visible while editing" }
            headingNode.click()

            await(activity) {
                val edit = viewModel.editState.value
                val editor = nativeEditor() ?: return@await false
                edit.active &&
                    edit.dirty &&
                    edit.field.text.startsWith(prepend) &&
                    viewModel.readerState.value.scrollTarget == null &&
                    editor.selectionStart == expectedShiftedOffset &&
                    editor.scrollY > 0
            }

            // Save and switch to Read-Only Source mode, then jump via outline again.
            clickDesc(R.string.editor_done)
            await(activity) { !viewModel.editState.value.active }
            clickDesc(R.string.workspace_source)
            assertNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.source_view_body))), 6_000))

            if (!tablet) {
                val outlineLabel = context.getString(R.string.knowledge_outline)
                checkNotNull(
                    device.wait(Until.findObject(By.text(outlineLabel)), 6_000)
                        ?: device.findObject(By.desc(outlineLabel)),
                ) { "Missing control: $outlineLabel" }.click()
            } else {
                activity.onActivity { it.viewModel.openKnowledge(KnowledgeTab.OUTLINE, sheet = true) }
            }
            val sourceHeadingNode = checkNotNull(
                device.wait(Until.findObject(By.textContains("Final Target Heading")), 6_000),
            )
            sourceHeadingNode.click()
            await(activity) {
                viewModel.readerState.value.scrollTarget == null &&
                    (viewModel.readOnlySourceAnchor("OutlineNote.md")?.first ?: 0) > 0
            }
        }
    }

    @Test
    fun tableCellLinksNavigateOnTapAndIgnoreBlankOrHorizontalDrag() {
        val index = buildString {
            append("# Guide\n\n")
            append("| Note | Alias | Extra1 | Extra2 | Extra3 |\n")
            append("| :--- | :---: | :--- | :--- | :--- |\n")
            append("| [[01-target]] | [[02-target#Target Heading\\|别名]] | widen column alpha | widen column beta | widen column gamma |\n")
        }
        val target1 = "# Target One\n\nBody of target one.\n"
        val target2 = "# Target Two\n\n" + "Filler.\n\n".repeat(15) + "## Target Heading\n\nReached heading.\n"
        withVault(
            mapOf(
                "00-index.md" to index,
                "01-target.md" to target1,
                "02-target.md" to target2,
            ),
            "00-index.md",
        ) { _, activity ->
            // Verify TableCellLinks extracted both links cleanly from the loaded TableItem.
            await(activity) {
                val content = viewModel.readerState.value.content ?: return@await false
                val table = content.items.filterIsInstance<TableItem>().firstOrNull() ?: return@await false
                val extracted = TableCellLinks.extractAll(table.media)
                extracted.flatten().any { it.target == "01-target" } &&
                    extracted.flatten().any { it.target == "02-target" && it.heading == "Target Heading" }
            }

            data class TableTapGeometry(
                val tableLeft: Int,
                val tableTop: Int,
                val col0TapX: Int,
                val col1TapX: Int,
                val row1TapY: Int,
                val blankTapX: Int,
                val blankTapY: Int,
                val rowHeight0: Int,
                val tableHeight: Int,
            )

            fun MainActivity.computeTableTapGeometry(): TableTapGeometry {
                val content = checkNotNull(viewModel.readerState.value.content)
                val table = content.items.filterIsInstance<TableItem>().first()
                val media = table.media
                val density = resources.displayMetrics.density
                val bodySizePx = viewModel.bodySizePx.value
                val headingView = checkNotNull(findTextViewContaining("Guide")) {
                    "Expected Guide heading ReaderTextView"
                }
                val loc = IntArray(2).also(headingView::getLocationOnScreen)
                // Heading item has vertical(1.dp) + table item vertical(1.dp) + table inner top padding(6.dp).
                val tableLeft = loc[0]
                val tableTop = loc[1] + headingView.height + (8f * density).toInt()
                val dummyPalette = ReaderPalette(
                    text = ComposeColor(Color.BLACK),
                    muted = ComposeColor(Color.GRAY),
                    accent = ComposeColor(Color.BLUE),
                    codeBackground = ComposeColor(Color.LTGRAY),
                    codeHeaderBackground = ComposeColor(Color.LTGRAY),
                    highlight = ComposeColor(Color.YELLOW),
                    tagBackground = ComposeColor(Color.CYAN),
                    quoteBackground = ComposeColor(Color.LTGRAY),
                    calloutBackground = ComposeColor(Color.LTGRAY),
                    rule = ComposeColor(Color.GRAY),
                    error = ComposeColor(Color.RED),
                    surface = ComposeColor(Color.WHITE),
                    chrome = ComposeColor(Color.WHITE),
                    dark = false,
                )
                val links = TableCellLinks.extractAll(media)
                val prepared = buildTable(media, bodySizePx * 0.94f, dummyPalette, density, emptyMap(), links)
                val col0Width = media.columns[0].toFloat()
                val col1Width = media.columns[1].toFloat()
                val padX = 10f * density
                val padY = 8f * density
                val row0H = prepared.rowHeights[0]
                val row1H = prepared.rowHeights[1]
                val col0Layout = prepared.layouts[media.columns.size]
                val col1Layout = prepared.layouts[media.columns.size + 1]
                val col0Align = media.alignments.getOrNull(0)?.toInt() ?: 0
                val col1Align = media.alignments.getOrNull(1)?.toInt() ?: 0
                fun alignOffset(colW: Float, layoutW: Float, align: Int): Float {
                    val avail = (colW - 2f * padX).coerceAtLeast(0f)
                    return when (align) {
                        1 -> (avail - layoutW) / 2f
                        2 -> avail - layoutW
                        else -> 0f
                    }
                }
                val col0X = tableLeft + (padX + alignOffset(col0Width, col0Layout.width.toFloat(), col0Align) + col0Layout.getLineRight(0) * 0.5f).toInt()
                val col1X = tableLeft + (col0Width + padX + alignOffset(col1Width, col1Layout.width.toFloat(), col1Align) + col1Layout.getLineRight(0) * 0.5f).toInt()
                val row1Y = tableTop + (row0H + padY + col0Layout.height * 0.5f).toInt()
                val blankX = tableLeft + 3
                val blankY = tableTop + (row0H + 2f).toInt()
                return TableTapGeometry(
                    tableLeft = tableLeft,
                    tableTop = tableTop,
                    col0TapX = col0X,
                    col1TapX = col1X,
                    row1TapY = row1Y,
                    blankTapX = blankX,
                    blankTapY = blankY,
                    rowHeight0 = row0H.toInt(),
                    tableHeight = prepared.totalHeight.toInt(),
                )
            }

            // Allow one extra frame so ReaderTextView layout settles cleanly before measuring screen coordinates.
            SystemClock.sleep(300)
            instrumentation.waitForIdleSync()
            val geom = activity.read { computeTableTapGeometry() }

            // Tap blank padding inside table -> must NOT navigate.
            assertTrue(device.click(geom.blankTapX, geom.blankTapY))
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()
            assertEquals("00-index.md", activity.read { viewModel.readerState.value.content?.path })

            // Horizontal swipe across the table -> must NOT trigger accidental navigation.
            device.swipe(geom.tableLeft + 260, geom.row1TapY, geom.tableLeft + 40, geom.row1TapY, 12)
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()
            assertEquals("00-index.md", activity.read { viewModel.readerState.value.content?.path })

            // Scroll back to left edge so col 0 and col 1 coordinates match origin, then tap [[01-target]].
            device.swipe(geom.tableLeft + 40, geom.row1TapY, geom.tableLeft + 340, geom.row1TapY, 12)
            SystemClock.sleep(250)
            instrumentation.waitForIdleSync()
            val geomBare = activity.read { computeTableTapGeometry() }
            assertTrue(device.click(geomBare.col0TapX, geomBare.row1TapY))
            await(activity) { viewModel.readerState.value.content?.path == "01-target.md" }

            // Navigate back and tap [[02-target#Target Heading|别名]] via real touch event.
            activity.onActivity { it.viewModel.back() }
            await(activity) { viewModel.readerState.value.content?.path == "00-index.md" }
            SystemClock.sleep(300)
            instrumentation.waitForIdleSync()
            val geomAlias = activity.read { computeTableTapGeometry() }
            assertTrue(device.click(geomAlias.col1TapX, geomAlias.row1TapY))
            await(activity) { viewModel.readerState.value.content?.path == "02-target.md" }

            assertFalse(activity.read { viewModel.readerState.value.content?.path == "01-target.md" })
        }
    }

    @Test
    fun phoneEditorVerticalAndDiagonalSwipesDoNotOpenDrawerAndMenuButtonStillWorks() {
        if (tablet) return
        val doc = buildString {
            append("# Drawer Isolation\n\n")
            repeat(80) { i ->
                append("Paragraph $i with enough text to scroll vertically and diagonally inside the editor.\n\n")
            }
        }
        withVault(mapOf("Drawer.md" to doc), "Drawer.md") { _, _ ->
            clickDesc(R.string.reader_edit)
            assertNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.editor_body))), 8_000))
            val searchTab = context.getString(R.string.workspace_search)
            val width = device.displayWidth
            val height = device.displayHeight

            // Vertical swipe inside editor.
            device.swipe(width / 2, (height * 0.65f).toInt(), width / 2, (height * 0.25f).toInt(), 12)
            instrumentation.waitForIdleSync()
            assertNull("Vertical swipe must not open drawer", device.findObject(By.text(searchTab)))

            // Diagonal swipe starting inside the editor (past system Back edge gesture inset).
            val safeLeftX = (width * 0.14f).toInt()
            device.swipe(safeLeftX, (height * 0.55f).toInt(), (width * 0.78f).toInt(), (height * 0.25f).toInt(), 14)
            instrumentation.waitForIdleSync()
            assertNull("Diagonal right swipe must not open drawer", device.findObject(By.text(searchTab)))
            assertNotNull("Diagonal swipe must keep editor active", device.findObject(By.desc(context.getString(R.string.editor_body))))

            // Horizontal right swipe inside editor.
            device.swipe(safeLeftX, (height * 0.45f).toInt(), (width * 0.80f).toInt(), (height * 0.45f).toInt(), 12)
            instrumentation.waitForIdleSync()
            assertNull("Horizontal right swipe must not open drawer", device.findObject(By.text(searchTab)))
            assertNotNull("Horizontal swipe must keep editor active", device.findObject(By.desc(context.getString(R.string.editor_body))))

            // Menu button still opens the drawer, and left swipe inside open drawer closes it.
            clickDesc(R.string.reader_menu)
            assertNotNull("Menu button must still open drawer", device.wait(Until.findObject(By.text(searchTab)), 5_000))
            device.swipe((width * 0.65f).toInt(), (height * 0.45f).toInt(), 16, (height * 0.45f).toInt(), 12)
            assertTrue(
                "Left swipe inside open drawer must close it",
                device.wait(Until.gone(By.text(searchTab)), 5_000),
            )
        }
    }

    @Test
    fun editorScrollbarRangeStaysStableAcrossElementFocusSwitches() {
        val doc = buildString {
            append("---\ntitle: Stable Scroll\nauthor: Hortus\ntags: [a, b]\nstatus: draft\n---\n\n")
            append("# Scroll Stability\n\n")
            append("Regular paragraph one.\n\n")
            append("```kotlin\nfun sample() {\n    val x = 1\n    val y = 2\n    println(x + y)\n}\n```\n\n")
            append("| ColA | ColB | ColC |\n| :--- | :---: | ---: |\n")
            repeat(5) { r -> append("| R${r}A | R${r}B | R${r}C |\n") }
            append("\n$$\n\\frac{a+b}{c+d}\n$$\n\n")
            append("```mermaid\nflowchart LR\n    A[Start] --> B[End]\n```\n\n")
            repeat(50) { i ->
                append("Trailing paragraph $i with enough lines to ensure vertical scrolling is active.\n\n")
            }
        }
        withVault(mapOf("StableScroll.md" to doc), "StableScroll.md") { _, activity ->
            clickDesc(R.string.reader_edit)
            await(activity, 20_000) {
                val editor = nativeEditor() ?: return@await false
                val buf = editor.text
                editor.layout != null &&
                    buf.getSpans(0, buf.length, MediaSpan::class.java).size >= 3
            }
            // Move out of frontmatter (initial sel=0 sits inside frontmatter) to ensure FrontmatterSummarySpan collapses.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.setSelection(doc.indexOf("Regular paragraph one."))
                editor.publish()
            }
            await(activity, 10_000) {
                val editor = nativeEditor() ?: return@await false
                editor.text.getSpans(0, editor.length(), FrontmatterSummarySpan::class.java).isNotEmpty()
            }
            instrumentation.waitForIdleSync()
            SystemClock.sleep(250)

            val focusOffsets = listOf(
                "frontmatter" to doc.indexOf("author: Hortus"),
                "paragraph" to doc.indexOf("Regular paragraph one."),
                "code" to doc.indexOf("val x = 1"),
                "table" to doc.indexOf("R2B"),
                "math" to doc.indexOf("\\frac"),
                "mermaid" to doc.indexOf("A[Start]"),
                "trailing" to doc.indexOf("Trailing paragraph 1 with"),
            )
            val ranges = linkedMapOf<String, Int>()
            for ((label, offset) in focusOffsets) {
                assertTrue("Missing target offset for $label", offset >= 0)
                activity.onActivity { host ->
                    val editor = checkNotNull(host.nativeEditor())
                    editor.setSelection(offset)
                    editor.publish()
                }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(120)
                val range = activity.read {
                    val editor = checkNotNull(nativeEditor())
                    val layout = checkNotNull(editor.layout)
                    val rawMax = (layout.height + editor.totalPaddingTop + editor.totalPaddingBottom - editor.height).coerceAtLeast(0)
                    val physicalCanDown = editor.scrollY < rawMax - 1
                    assertEquals("canScrollVertically(1) mismatch at $label", physicalCanDown, editor.canScrollVertically(1))
                    val rangeMethod = View::class.java.getDeclaredMethod("computeVerticalScrollRange").apply {
                        isAccessible = true
                    }
                    rangeMethod.invoke(editor) as Int
                }
                ranges[label] = range
            }
            val unique = ranges.values.toSet()
            assertEquals("Expected constant vertical scroll range across focus switches, got $ranges", 1, unique.size)
        }
    }

    @Test
    fun editorScrollingAdvancesSmoothlyWithoutSnappingBack() {
        val doc = buildString {
            append("# Smooth Scroll\n\n")
            repeat(45) { section ->
                append("## Section $section\n\n")
                repeat(8) { p ->
                    append("Section $section paragraph $p with filler prose for multi-screen smooth scrolling verification across preview windows.\n\n")
                }
                if (section % 5 == 0) {
                    append("| H1 | H2 | H3 |\n| :--- | :--- | :--- |\n")
                    append("| S$section | V1 | V2 |\n| S$section | V3 | V4 |\n\n")
                }
                if (section == 6 || section == 18 || section == 30) {
                    append("```mermaid\nflowchart LR\n    N${section}A --> N${section}B\n```\n\n")
                }
            }
        }
        withVault(mapOf("ScrollSmooth.md" to doc), "ScrollSmooth.md") { _, activity ->
            clickDesc(R.string.reader_edit)
            await(activity, 20_000) {
                val editor = nativeEditor() ?: return@await false
                editor.layout != null && editor.text.getSpans(0, editor.length(), MediaSpan::class.java).isNotEmpty()
            }
            fun topVisibleOffset(): Int = activity.read {
                val editor = checkNotNull(nativeEditor())
                val layout = checkNotNull(editor.layout)
                val line = layout.getLineForVertical((editor.scrollY - editor.totalPaddingTop).coerceAtLeast(0))
                layout.getLineStart(line)
            }
            val editorSwipe = activity.read {
                val editor = checkNotNull(nativeEditor())
                val loc = IntArray(2).also(editor::getLocationOnScreen)
                intArrayOf(loc[0] + editor.width / 2, loc[1] + (editor.height * 0.78f).toInt(), loc[1] + (editor.height * 0.22f).toInt())
            }
            var previousOffset = topVisibleOffset()
            repeat(8) { step ->
                device.swipe(editorSwipe[0], editorSwipe[1], editorSwipe[0], editorSwipe[2], 28)
                instrumentation.waitForIdleSync()
                val immediatelyAfter = topVisibleOffset()
                SystemClock.sleep(650)
                instrumentation.waitForIdleSync()
                val settled = topVisibleOffset()
                assertTrue(
                    "Step $step did not advance forward: prev=$previousOffset, after=$immediatelyAfter (docLen=${doc.length})",
                    immediatelyAfter > previousOffset,
                )
                assertTrue(
                    "Step $step snapped backward after async preview settle: after=$immediatelyAfter, settled=$settled",
                    settled >= immediatelyAfter - 80,
                )
                previousOffset = settled
            }
            // Confirm we crossed multiple preview windows (> 15 lines) and stayed strictly monotonic.
            assertTrue("Expected multi-screen scroll progress, ended at $previousOffset", previousOffset > 1_500)
        }
    }

    @Test
    fun readOnlySourceHighlightsFirstScreenAndOutlineJumpHandlesWrappedParagraphs() {
        val doc = buildString {
            append("# Wrapped Source Title\n\n")
            repeat(10) { i ->
                append("Wrapped paragraph $i: ")
                append("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi ".repeat(5))
                append("\n\n")
            }
            append("## Wrapped Target Heading\n\n")
            append("Reached wrapped target line.\n")
        }
        withVault(mapOf("WrappedSource.md" to doc), "WrappedSource.md") { _, activity ->
            clickDesc(R.string.workspace_source)
            assertNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.source_view_body))), 8_000))
            // First-screen chunk must upgrade from plain text to syntax-highlighted EditorTextSpan.
            await(activity, 15_000) {
                val firstChunk = findTextViewContaining("Wrapped Source Title") ?: return@await false
                val spanned = firstChunk.text as? android.text.Spanned ?: return@await false
                spanned.getSpans(0, spanned.length, EditorTextSpan::class.java).isNotEmpty()
            }

            if (!tablet) {
                val outlineLabel = context.getString(R.string.knowledge_outline)
                checkNotNull(
                    device.wait(Until.findObject(By.text(outlineLabel)), 6_000)
                        ?: device.findObject(By.desc(outlineLabel)),
                ) { "Missing control: $outlineLabel" }.click()
            } else {
                activity.onActivity { it.viewModel.openKnowledge(KnowledgeTab.OUTLINE, sheet = true) }
            }
            val targetHeadingNode = checkNotNull(
                device.wait(Until.findObject(By.textContains("Wrapped Target Heading")), 6_000),
            )
            targetHeadingNode.click()

            await(activity, 12_000) {
                if (viewModel.readerState.value.scrollTarget != null) return@await false
                val targetView = findTextViewContaining("## Wrapped Target Heading") ?: return@await false
                val layout = targetView.layout ?: return@await false
                val text = targetView.text?.toString() ?: return@await false
                val localOffset = text.indexOf("## Wrapped Target Heading")
                if (localOffset < 0) return@await false
                val line = layout.getLineForOffset(localOffset)
                val loc = IntArray(2).also(targetView::getLocationOnScreen)
                val lineTopScreen = loc[1] + targetView.totalPaddingTop + layout.getLineTop(line)
                val lineBottomScreen = loc[1] + targetView.totalPaddingTop + layout.getLineBottom(line)
                val screenHeight = resources.displayMetrics.heightPixels
                lineTopScreen >= 0 && lineBottomScreen <= screenHeight
            }
        }
    }

    private fun withVault(
        files: Map<String, String>,
        initialNote: String,
        block: (File, ActivityScenario<MainActivity>) -> Unit,
    ) {
        instrumentation.uiAutomation.executeShellCommand(
            "appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow",
        ).close()
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "and160i-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            files.forEach { (rel, text) ->
                val target = File(vault, rel)
                target.parentFile?.mkdirs()
                target.writeText(text)
            }
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                putExtra(LaunchExtras.EXTRA_OPEN_VAULT, vault.absolutePath)
                putExtra(LaunchExtras.EXTRA_OPEN_NOTE, initialNote)
            }
            ActivityScenario.launch<MainActivity>(intent).use { activity ->
                await(activity, 15_000) { viewModel.readerState.value.content?.path == initialNote }
                activity.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
                activity.onActivity { it.viewModel.resetWorkspace() }
                instrumentation.waitForIdleSync()
                block(vault, activity)
            }
        } finally {
            vault.deleteRecursively()
        }
    }

    private fun MainActivity.findTextViewContaining(needle: String): TextView? {
        fun find(view: View): TextView? {
            if (view is TextView && view.text?.contains(needle) == true) return view
            if (view is ViewGroup) {
                for (index in 0 until view.childCount) find(view.getChildAt(index))?.let { return it }
            }
            return null
        }
        return find(window.decorView)
    }

    private fun MainActivity.nativeEditor(): NativeEditor? {
        fun find(view: View): NativeEditor? {
            if (view is NativeEditor) return view
            if (view is ViewGroup) {
                for (index in 0 until view.childCount) find(view.getChildAt(index))?.let { return it }
            }
            return null
        }
        return find(window.decorView)
    }

    private fun clickDesc(label: Int) {
        val desc = context.getString(label)
        checkNotNull(device.wait(Until.findObject(By.desc(desc)), 6_000)) {
            "Missing control: $desc"
        }.click()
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
            SystemClock.sleep(80)
        }
        val state = activity.read {
            val edit = viewModel.editState.value
            val reader = viewModel.readerState.value
            "path=${reader.content?.path}, scrollTarget=${reader.scrollTarget}, " +
                "editActive=${edit.active}, dirty=${edit.dirty}, issue=${edit.issue}, " +
                "sel=${nativeEditor()?.selectionStart}, scrollY=${nativeEditor()?.scrollY}"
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
