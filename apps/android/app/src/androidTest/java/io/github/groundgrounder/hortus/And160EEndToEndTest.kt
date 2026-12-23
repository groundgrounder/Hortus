// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import io.github.groundgrounder.hortus.agent.AgentKeyChange
import io.github.groundgrounder.hortus.agent.AgentRuntimeSource
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.Inspection
import io.github.groundgrounder.hortus.reader.editor.CollapsedPreviewLine
import io.github.groundgrounder.hortus.reader.editor.EditorPreview
import io.github.groundgrounder.hortus.reader.editor.MediaSpan
import io.github.groundgrounder.hortus.reader.editor.NativeEditor
import io.github.groundgrounder.hortus.reader.render.diagramUnitScale
import io.github.groundgrounder.hortus.reader.render.previewDrawZoom
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.ceil
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class And160EEndToEndTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)
    private val tablet = context.resources.configuration.screenWidthDp >= 600
    private val shouldCapture = InstrumentationRegistry.getArguments().getString("and160eCapture") == "true"

    @Test
    fun mermaidReadingPersistsAndEditingHasNoGiantGap() = withVault(
        mapOf(
            "Mermaid.md" to (
                "# Mermaid Stability\n\n" +
                    "```mermaid\n" +
                    "flowchart LR\n" +
                    "    A[Draft] --> B[Review]\n" +
                    "\n" +
                    "    B --> C[Publish]\n" +
                    "    C --> D[Archive]\n" +
                    "    A --> E[Notes]\n" +
                    "    E --> F[Done]\n" +
                    "```\n\n" +
                    "Following paragraph directly below.\n"
                ),
        ),
        initialNote = "Mermaid.md",
    ) { _, activity ->
        await(activity) { Inspection.diagramRectsJson().length() > 0 }
        // Wait for the software GPU / initial frame to actually draw the diagram bitmap.
        await(activity, { "diagramRects=${Inspection.diagramRectsJson()}" }) {
            countNonBackgroundPixelsInDiagram(activity) > 200
        }
        val initialPixels = countNonBackgroundPixelsInDiagram(activity)
        assertTrue("Expected diagram pixels in reading mode, got $initialPixels", initialPixels > 200)

        activity.join { viewModel.setThemeMode(ThemeMode.DARK) }
        SystemClock.sleep(250)
        activity.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
        SystemClock.sleep(250)
        activity.onActivity {
            val w = it.viewModel.contentWidthPx
            if (w > 200) {
                it.viewModel.setContentWidth(w - 24)
                it.viewModel.setContentWidth(w)
            }
        }
        SystemClock.sleep(300)
        instrumentation.waitForIdleSync()

        val afterRefreshPixels = countNonBackgroundPixelsInDiagram(activity)
        assertTrue(
            "Diagram disappeared after redraw/width refresh (before=$initialPixels, after=$afterRefreshPixels)",
            afterRefreshPixels > 200,
        )
        capture(if (tablet) "tablet-reading-mermaid" else "phone-reading-mermaid")

        // Switch to live preview editing mode and measure diagram scale + gap below diagram.
        click(R.string.reader_edit)
        await(activity) {
            val editor = nativeEditor() ?: return@await false
            editor.text.getSpans(0, editor.length(), MediaSpan::class.java)
                .any { it.preview is EditorPreview.Diagram } &&
                editor.text.getSpans(0, editor.length(), CollapsedPreviewLine::class.java).isNotEmpty()
        }
        instrumentation.waitForIdleSync()
        activity.onActivity { it.nativeEditor()?.scrollTo(0, 0) }
        instrumentation.waitForIdleSync()
        SystemClock.sleep(250)

        val metrics = activity.read {
            val editor = checkNotNull(nativeEditor())
            val layout = checkNotNull(editor.layout)
            val buffer = editor.text
            val span = buffer.getSpans(0, buffer.length, MediaSpan::class.java)
                .first { it.preview is EditorPreview.Diagram }
            val diagramPreview = span.preview as EditorPreview.Diagram
            val start = buffer.getSpanStart(span)
            val diagramLine = layout.getLineForOffset(start)
            val lineBottom = layout.getLineBottom(diagramLine)
            val lineTop = layout.getLineTop(diagramLine)
            val nextParagraphOffset = buffer.toString().indexOf("Following paragraph")
            val nextParagraphLine = layout.getLineForOffset(nextParagraphOffset)
            val nextParagraphTop = layout.getLineTop(nextParagraphLine)
            val collapsedSpans = buffer.getSpans(0, buffer.length, CollapsedPreviewLine::class.java)
            val collapsedHeights = collapsedSpans.map { c ->
                val cLine = layout.getLineForOffset(buffer.getSpanStart(c))
                layout.getLineBottom(cLine) - layout.getLineTop(cLine)
            }
            val density = editor.resources.displayMetrics.density
            val availableWidth = (editor.width - editor.paddingLeft - editor.paddingRight).coerceAtLeast(1)
            val expectedScale = previewDrawZoom(
                diagramPreview.scene.width,
                availableWidth,
                diagramUnitScale(editor.textSize, density),
            )
            val drawnHeight = ceil(diagramPreview.scene.height.toFloat() * span.drawScale).toInt()
            DiagramEditMetrics(
                diagramLineHeight = lineBottom - lineTop,
                drawnHeight = drawnHeight,
                gapToNextParagraph = nextParagraphTop - lineBottom,
                collapsedHeights = collapsedHeights,
                actualScale = span.drawScale,
                expectedScale = expectedScale,
                density = density,
            )
        }
        assertTrue(
            "Expected collapsed fence lines (including blank line) to be 0px, got ${metrics.collapsedHeights}",
            metrics.collapsedHeights.size >= 7 && metrics.collapsedHeights.all { it == 0 },
        )
        assertEquals(metrics.expectedScale, metrics.actualScale, 0.02f)
        val extraLineSpace = metrics.diagramLineHeight - metrics.drawnHeight
        val maxPaddingAllowance = (26f * metrics.density).toInt()
        assertTrue(
            "Diagram line height inflated unexpectedly: lineH=${metrics.diagramLineHeight}, drawnH=${metrics.drawnHeight}, extra=$extraLineSpace, max=$maxPaddingAllowance",
            extraLineSpace in 0..maxPaddingAllowance,
        )
        val maxGapAllowance = (56f * metrics.density).toInt()
        assertTrue(
            "Unexpected large blank gap below Mermaid in editor: gap=${metrics.gapToNextParagraph}px (drawnH=${metrics.drawnHeight}px, max=$maxGapAllowance)",
            metrics.gapToNextParagraph in 0..maxGapAllowance,
        )
        capture(if (tablet) "tablet-editing-mermaid" else "phone-editing-mermaid")
    }

    @Test
    fun sourceModeDecoupledFromEditingAndGlobalShortcuts() = withVault(
        mapOf(
            "Doc.md" to "# Heading\n\n**Bold** paragraph.\n\n```mermaid\nflowchart LR\n    A[Start] --> B[End]\n```\n",
            "config.yaml" to "key: value\n",
        ),
        initialNote = "Doc.md",
    ) { _, activity ->
        assertFalse(activity.read { viewModel.editState.value.active })
        assertFalse(activity.read { viewModel.isSourceMode() })

        // Reading + rendered -> click [</>] -> Reading + read-only source (NO editing, NO format bar).
        click(R.string.workspace_source)
        await(activity) {
            !viewModel.editState.value.active &&
                viewModel.isSourceMode() &&
                nativeEditor() == null
        }
        assertNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.source_view_body))), 5_000))
        assertNull(device.findObject(By.desc(context.getString(R.string.editor_find_replace))))
        if (tablet) capture("tablet-readonly-source")

        // Click [Edit] -> Editing + source mode.
        click(R.string.reader_edit)
        await(activity) { viewModel.editState.value.active && viewModel.editState.value.sourceMode && nativeEditor() != null }

        // Click [Done] -> Reading + source mode preserved.
        click(R.string.editor_done)
        await(activity) { !viewModel.editState.value.active && viewModel.isSourceMode() && nativeEditor() == null }

        // Click [</>] -> Reading + rendered mode.
        click(R.string.workspace_source)
        await(activity) { !viewModel.editState.value.active && !viewModel.isSourceMode() }

        // Global Ctrl+/ toggles source mode orthogonally without entering edit.
        sendCtrlKey(activity, KeyEvent.KEYCODE_SLASH)
        await(activity) { !viewModel.editState.value.active && viewModel.isSourceMode() }

        // Global Ctrl+E toggles editing while preserving sourceMode.
        sendCtrlKey(activity, KeyEvent.KEYCODE_E)
        await(activity) { viewModel.editState.value.active && viewModel.editState.value.sourceMode }

        // Global Ctrl+/ inside editing toggles live preview without exiting edit.
        sendCtrlKey(activity, KeyEvent.KEYCODE_SLASH)
        await(activity) { viewModel.editState.value.active && !viewModel.editState.value.sourceMode }

        // Global Ctrl+E exits edit preserving live preview mode.
        sendCtrlKey(activity, KeyEvent.KEYCODE_E)
        await(activity) { !viewModel.editState.value.active && !viewModel.isSourceMode() }

        // Companion plain-text file disables [</>] and enters edit via [Edit].
        activity.join { viewModel.openNote("config.yaml") }
        val sourceBtn = checkNotNull(node(R.string.workspace_source))
        assertFalse(sourceBtn.isEnabled)
        click(R.string.reader_edit)
        await(activity) { viewModel.editState.value.active && viewModel.editState.value.sourceMode }
        click(R.string.editor_done)
        await(activity) { !viewModel.editState.value.active }
    }

    @Test
    fun agentKeyboardShiftEnterEnterAndEsc() = withVault(
        mapOf("Anchor.md" to "# Anchor\n"),
        initialNote = "Anchor.md",
    ) { _, activity ->
        val services = HortusServices.get(context)
        val profileId = runBlocking {
            val loaded = services.agentProfiles.reload()
            val profile = ApiAgentProfileInfo(
                "agent-kb-test",
                "Offline KB",
                ApiProviderFormat.OPEN_AI,
                "https://example.invalid/v1",
                "offline-model",
                null,
                null,
                null,
                null,
                null,
                null,
                null,
            )
            services.agentProfiles.save(profile, checkNotNull(loaded.digest), AgentKeyChange.REPLACE, "test-only-key")
            services.agentProfiles.setDefault(profile.id, checkNotNull(services.agentProfiles.state.value.digest))
            profile.id
        }
        try {
            AgentRuntimeSource.installMock(
                JSONArray().put(
                    JSONObject()
                        .put("body", "data: {\"model\":\"mock\",\"choices\":[{\"delta\":{\"content\":\"Slow\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
                        .put("delay_ms", 8000),
                ).toString(),
            )
            if (tablet) {
                activity.onActivity { it.viewModel.activateTool(SidebarSide.RIGHT, WorkspaceTool.AGENT) }
            } else {
                checkNotNull(
                    device.wait(Until.findObject(By.text(context.getString(R.string.workspace_agent))), 6_000),
                ) { "Missing phone Agent button" }.click()
            }
            val input = checkNotNull(node(R.string.agent_input))
            input.click()
            activity.onActivity { it.viewModel.agentSession.setDraft("Hello") }
            await(activity) { viewModel.agentSession.state.value.draft == "Hello" }
            instrumentation.waitForIdleSync()

            // Shift+Enter inserts newline without sending.
            sendKey(activity, KeyEvent.KEYCODE_ENTER, KeyEvent.META_SHIFT_ON)
            await(activity, {
                val s = viewModel.agentSession.state.value
                "afterShiftEnter draft=${s.draft.replace("\n", "\\n")}, items=${s.conversation.items.size}"
            }) {
                val state = viewModel.agentSession.state.value
                state.draft == "Hello\n" && state.conversation.items.isEmpty()
            }

            // Plain Enter sends the message.
            sendKey(activity, KeyEvent.KEYCODE_ENTER, 0)
            await(activity, {
                val s = viewModel.agentSession.state.value
                "draft=${s.draft.replace("\n", "\\n")}, busy=${s.busy}, items=${s.conversation.items.size}, error=${s.error}, profileId=${s.profileId}"
            }) {
                val state = viewModel.agentSession.state.value
                state.busy && state.conversation.items.isNotEmpty()
            }

            // Esc stops the active delayed turn.
            sendKey(activity, KeyEvent.KEYCODE_ESCAPE, 0)
            await(activity) { !viewModel.agentSession.state.value.busy }

            // Open history panel, then Esc closes history back to conversation.
            click(R.string.agent_history)
            assertNotNull(device.wait(Until.findObject(By.text(context.getString(R.string.agent_history_title))), 5_000))
            sendKey(activity, KeyEvent.KEYCODE_ESCAPE, 0)
            assertTrue(
                "Agent history panel did not close on Escape",
                device.wait(Until.gone(By.text(context.getString(R.string.agent_history_title))), 10_000),
            )
            assertNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.agent_input))), 5_000))
        } finally {
            AgentRuntimeSource.clearMock()
            runBlocking {
                val loaded = services.agentProfiles.reload()
                if (loaded.profiles.any { it.id == profileId }) {
                    services.agentProfiles.delete(profileId, checkNotNull(loaded.digest))
                }
            }
        }
    }

    @Test
    fun readerScrollbarHidesOnShortNoteShowsOnLongNoteAndDrags() = withVault(
        mapOf(
            "Short.md" to "# Short\n\nJust two short lines.\n",
            "Long.md" to (1..45).joinToString("\n\n") { idx ->
                "## Section $idx\n\nParagraph $idx with enough readable text to ensure a tall scrollable document across phone and tablet screens."
            } + "\n",
        ),
        initialNote = "Short.md",
    ) { _, activity ->
        if (tablet) {
            activity.onActivity {
                val layout = it.viewModel.workspaceLayout.value
                if (layout.left.visible) it.viewModel.toggleSidebar(SidebarSide.LEFT)
                if (layout.right.visible) it.viewModel.toggleSidebar(SidebarSide.RIGHT)
            }
            instrumentation.waitForIdleSync()
            SystemClock.sleep(250)
        }
        val (columnRightPx, density, screenHeightPx) = activity.read {
            val dm = resources.displayMetrics
            val colWidthPx = if (tablet) {
                minOf(dm.widthPixels, (740f * dm.density).toInt())
            } else {
                dm.widthPixels
            }
            Triple((dm.widthPixels + colWidthPx) / 2, dm.density, dm.heightPixels)
        }
        val navBottomPx = activity.read {
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                window.decorView.rootWindowInsets
                    ?.getInsets(android.view.WindowInsets.Type.navigationBars())?.bottom ?: 0
            } else {
                0
            }
        }
        val phoneBottomBarTopPx = if (tablet) {
            screenHeightPx
        } else {
            val agentPill = device.findObject(By.text(context.getString(R.string.workspace_agent)))
            if (agentPill != null) {
                agentPill.visibleBounds.top - (10f * density).toInt()
            } else {
                screenHeightPx - navBottomPx - (50f * density).toInt()
            }
        }
        val topY = (84f * density).toInt().coerceIn(0, screenHeightPx - 10)
        val rawBottomY = if (tablet) {
            screenHeightPx - maxOf((48f * density).toInt(), navBottomPx + (24f * density).toInt())
        } else {
            minOf(screenHeightPx - navBottomPx - (50f * density).toInt(), phoneBottomBarTopPx)
        }
        val bottomY = rawBottomY.coerceIn(topY + 40, screenHeightPx - 1)
        val stripLeft = (columnRightPx - 9f * density).toInt().coerceAtLeast(0)
        val stripRight = (columnRightPx - 1f * density).toInt().coerceAtLeast(stripLeft + 1)

        // Short note fits inside viewport -> scrollbar must stay completely hidden.
        val shortPixels = countScrollbarStripPixels(stripLeft, stripRight, topY, bottomY)
        assertEquals(
            "Expected no scrollbar thumb pixels on short note, got $shortPixels",
            0,
            shortPixels,
        )

        // Switch to long document -> resting restrained scrollbar must be visible on right edge.
        activity.join { viewModel.openNote("Long.md") }
        await(activity) { viewModel.readerState.value.content?.path == "Long.md" }
        SystemClock.sleep(400)
        instrumentation.waitForIdleSync()
        capture(if (tablet) "tablet-reading-scrollbar" else "phone-reading-scrollbar")

        val longPixels = countScrollbarStripPixels(stripLeft, stripRight, topY, bottomY)
        assertTrue(
            "Expected visible scrollbar thumb pixels on long note, got $longPixels (strip=$stripLeft..$stripRight, y=$topY..$bottomY)",
            longPixels > 12,
        )

        // Drag vertically down inside the right-edge scrollbar hit zone and verify significant jump.
        val beforeIndex = activity.read {
            val content = checkNotNull(viewModel.readerState.value.content)
            viewModel.restoreTarget(content)?.itemIndex ?: 0
        }
        val dragX = (columnRightPx - 5f * density).toInt()
        val dragStartY = topY + (24f * density).toInt()
        val dragEndY = bottomY - (24f * density).toInt()
        assertTrue(device.swipe(dragX, dragStartY, dragX, dragEndY, 24))
        await(activity, {
            val content = viewModel.readerState.value.content
            val idx = if (content != null) viewModel.restoreTarget(content)?.itemIndex ?: 0 else -1
            "beforeIndex=$beforeIndex, currentIndex=$idx, dragX=$dragX, y=$dragStartY..$dragEndY"
        }) {
            val content = viewModel.readerState.value.content ?: return@await false
            (viewModel.restoreTarget(content)?.itemIndex ?: 0) >= beforeIndex + 15
        }
    }

    private fun countScrollbarStripPixels(left: Int, right: Int, top: Int, bottom: Int): Int {
        val bitmap: Bitmap = checkNotNull(instrumentation.uiAutomation.takeScreenshot())
        try {
            val clampedLeft = left.coerceIn(0, bitmap.width - 1)
            val clampedRight = right.coerceIn(clampedLeft + 1, bitmap.width)
            val clampedTop = top.coerceIn(0, bitmap.height - 1)
            val clampedBottom = bottom.coerceIn(clampedTop + 1, bitmap.height)
            // Sample background slightly left of the scrollbar strip (still inside the 24dp gutter)
            // per row so horizontal top/bottom dividers cancel out cleanly.
            val bgX = (clampedLeft - 8).coerceIn(0, bitmap.width - 1)
            var count = 0
            var y = clampedTop
            while (y < clampedBottom) {
                val bg = bitmap.getPixel(bgX, y)
                var x = clampedLeft
                while (x < clampedRight) {
                    val px = bitmap.getPixel(x, y)
                    val delta = kotlin.math.abs(Color.red(px) - Color.red(bg)) +
                        kotlin.math.abs(Color.green(px) - Color.green(bg)) +
                        kotlin.math.abs(Color.blue(px) - Color.blue(bg))
                    if (delta > 24) count++
                    x += 2
                }
                y += 4
            }
            return count
        } finally {
            bitmap.recycle()
        }
    }

    private data class DiagramEditMetrics(
        val diagramLineHeight: Int,
        val drawnHeight: Int,
        val gapToNextParagraph: Int,
        val collapsedHeights: List<Int>,
        val actualScale: Float,
        val expectedScale: Float,
        val density: Float,
    )

    private fun countNonBackgroundPixelsInDiagram(activity: ActivityScenario<MainActivity>): Int {
        val rects = Inspection.diagramRectsJson()
        assertTrue("Missing diagram rects", rects.length() > 0)
        val rect = rects.getJSONObject(0)
        val bitmap: Bitmap = checkNotNull(instrumentation.uiAutomation.takeScreenshot())
        try {
            val left = rect.getDouble("x").toInt().coerceIn(0, bitmap.width - 1)
            val top = rect.getDouble("y").toInt().coerceIn(0, bitmap.height - 1)
            val right = (rect.getDouble("x") + rect.getDouble("width")).toInt().coerceIn(left + 1, bitmap.width)
            val bottom = (rect.getDouble("y") + rect.getDouble("height")).toInt().coerceIn(top + 1, bitmap.height)
            val bg = bitmap.getPixel(left, top)
            var count = 0
            val step = 2
            var y = top
            while (y < bottom) {
                var x = left
                while (x < right) {
                    val px = bitmap.getPixel(x, y)
                    val delta = kotlin.math.abs(Color.red(px) - Color.red(bg)) +
                        kotlin.math.abs(Color.green(px) - Color.green(bg)) +
                        kotlin.math.abs(Color.blue(px) - Color.blue(bg))
                    if (delta > 18) count++
                    x += step
                }
                y += step
            }
            return count
        } finally {
            bitmap.recycle()
        }
    }

    private fun sendCtrlKey(activity: ActivityScenario<MainActivity>, keyCode: Int) {
        sendKey(activity, keyCode, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
    }

    private fun sendKey(activity: ActivityScenario<MainActivity>, keyCode: Int, metaState: Int) {
        val now = SystemClock.uptimeMillis()
        activity.onActivity { host ->
            host.dispatchKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0, metaState))
            host.dispatchKeyEvent(KeyEvent(now, now + 10, KeyEvent.ACTION_UP, keyCode, 0, metaState))
        }
        instrumentation.waitForIdleSync()
    }

    private fun withVault(
        files: Map<String, String>,
        initialNote: String,
        block: (File, ActivityScenario<MainActivity>) -> Unit,
    ) {
        ParcelFileDescriptor.AutoCloseInputStream(
            instrumentation.uiAutomation.executeShellCommand(
                "appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow",
            ),
        ).use { it.readBytes() }
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "and160e-test-${System.nanoTime()}").apply { mkdirs() }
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

    private fun click(label: Int) {
        checkNotNull(node(label)) { "Missing control: ${context.getString(label)}" }.click()
        instrumentation.waitForIdleSync()
    }

    private fun node(label: Int) = device.wait(Until.findObject(By.desc(context.getString(label))), 6_000)

    private fun capture(name: String) {
        if (!shouldCapture) return
        val folder = File(context.filesDir, "and160e-evidence").apply { mkdirs() }
        assertTrue(device.takeScreenshot(File(folder, "$name.png")))
    }

    private fun await(
        activity: ActivityScenario<MainActivity>,
        describe: MainActivity.() -> String = { "" },
        predicate: MainActivity.() -> Boolean,
    ) {
        val deadline = SystemClock.elapsedRealtime() + 14_000
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            if (activity.read(predicate)) return
            SystemClock.sleep(50)
        }
        val detail = activity.read(describe)
        fail("Did not reach expected state within timeout ($detail)")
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
