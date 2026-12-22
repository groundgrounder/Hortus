// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import android.view.ViewConfiguration
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.reader.DebugSessionMetrics
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class AndroidWorkspaceTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext

    @Test
    fun createFolderRenameLinksAndDeleteCurrentTab() = withWorkspace { vault, activity ->
        activity.run { createFolder("", "Projects") }
        assertTrue(File(vault, "Projects").isDirectory)

        val original = activity.sample { readerState.value.tree.first { it.path == "Anchor.md" } }
        activity.run { renameEntry(original, "Renamed.md") }
        assertEquals("Renamed.md", activity.sample { readerState.value.content?.path })
        assertEquals(listOf("Renamed.md"), activity.sample { documentPanes.value.focused.tabs })
        assertEquals("# Reference\n\nSee [[Renamed]].\n", File(vault, "Reference.md").readText())
        assertFalse(File(vault, "Anchor.md").exists())

        val renamed = activity.sample { readerState.value.tree.first { it.path == "Renamed.md" } }
        val verified = runBlocking { activity.sample { this }.resolveDeleteTarget(renamed) }
        assertEquals(File(vault, "Renamed.md").canonicalPath, verified)
        activity.run { deleteEntry(renamed, checkNotNull(verified)) }
        assertFalse(File(vault, "Renamed.md").exists())
        assertNull(activity.sample { readerState.value.content })
        assertTrue(activity.sample { documentPanes.value.focused.tabs.isEmpty() })
    }

    @Test
    fun companionTabRemainsIndependentAndInternalLinksReachSourceLines() = withWorkspace { _, activity ->
        val link = activity.sample {
            readerState.value.content?.items?.filterIsInstance<TextItem>()
                ?.flatMap { it.links }?.firstOrNull { it.target.contains("settings.yaml") }
        }
        assertNotNull(link)
        activity.run { followLink(checkNotNull(link)) }
        assertEquals("settings.yaml", activity.sample { readerState.value.content?.path })
        assertTrue(activity.sample { readerState.value.content?.isPlainText == true })
        val text = activity.sample { readerState.value.content?.sourceText.orEmpty() }
        val range = DebugSessionMetrics.lastOpenTarget?.highlightSource
        assertEquals(text.indexOf("line_42:"), range?.first)
        assertEquals(text.indexOf("line_45:") - 1, range?.last)

        activity.onActivity { it.viewModel.splitTab("settings.yaml") }
        assertEquals(2, activity.sample { documentPanes.value.panes.size })
        assertEquals("Anchor.md", activity.sample { documentPanes.value.panes.first().active })
        assertEquals("settings.yaml", activity.sample { documentPanes.value.panes.last().active })
        assertTrue(activity.sample { paneContents.value.containsKey("Anchor.md") && paneContents.value.containsKey("settings.yaml") })

        val first = activity.sample { documentPanes.value.panes.first().id }
        activity.onActivity { it.viewModel.focusPane(first) }
        waitFor(activity) { readerState.value.content?.path == "Anchor.md" }
        val markdownLink = activity.sample {
            readerState.value.content?.items?.filterIsInstance<TextItem>()
                ?.flatMap { it.links }?.firstOrNull { it.resolution == "markdown" }
        }
        assertNotNull(markdownLink)
        activity.run { followLink(checkNotNull(markdownLink)) }
        waitFor(activity) { readerState.value.content?.path == "settings.yaml" }
        assertEquals(text.indexOf("line_42:"), DebugSessionMetrics.lastOpenTarget?.highlightSource?.first)
        assertEquals(2, activity.sample { documentPanes.value.panes.size })
        activity.run { closeTab("settings.yaml") }
        assertEquals("Anchor.md", activity.sample { readerState.value.content?.path })
        assertEquals(1, activity.sample { documentPanes.value.panes.size })
        assertFalse(activity.sample { paneContents.value.containsKey("settings.yaml") })
    }

    @Test
    fun tabletLongPressDragMovesTabAndSidebarTool() = withWorkspace { _, activity ->
        if (context.resources.configuration.screenWidthDp < 600) return@withWorkspace
        activity.onActivity { it.viewModel.resetWorkspace() }
        activity.run { openNote("Reference.md") }
        val device = UiDevice.getInstance(instrumentation)
        val referenceTabs = device.wait(Until.findObjects(By.text("Reference.md")), 5_000L)
        val reference = referenceTabs.minByOrNull { it.visibleBounds.centerY() }
            ?: error("tab is missing")
        val bounds = reference.visibleBounds
        drag(bounds.centerX(), bounds.centerY(), device.displayWidth * 69 / 100, device.displayHeight / 2)
        assertEquals(2, activity.sample { documentPanes.value.panes.size })
        assertEquals("Reference.md", activity.sample { documentPanes.value.panes.last().active })

        val files = device.wait(Until.findObject(By.desc("Files")), 5_000L) ?: error("Files tool is missing")
        val tool = files.visibleBounds
        drag(tool.centerX(), tool.centerY(), device.displayWidth * 82 / 100, device.displayHeight * 94 / 100)
        val layout = activity.sample { workspaceLayout.value }
        assertTrue(layout.right.groups.last().tools.contains(io.github.groundgrounder.hortus.reader.state.WorkspaceTool.FILES))
        assertTrue(layout.left.groups.none { it.tools.contains(io.github.groundgrounder.hortus.reader.state.WorkspaceTool.FILES) })
        activity.onActivity { it.viewModel.resetWorkspace() }
    }

    private fun drag(startX: Int, startY: Int, endX: Int, endY: Int) {
        val start = SystemClock.uptimeMillis()
        fun send(action: Int, x: Float, y: Float) {
            val event = MotionEvent.obtain(start, SystemClock.uptimeMillis(), action, x, y, 0)
            try {
                event.source = InputDevice.SOURCE_TOUCHSCREEN
                assertTrue(instrumentation.uiAutomation.injectInputEvent(event, true))
            } finally {
                event.recycle()
            }
        }
        send(MotionEvent.ACTION_DOWN, startX.toFloat(), startY.toFloat())
        SystemClock.sleep(ViewConfiguration.getLongPressTimeout().toLong() + 180)
        for (step in 1..18) {
            val progress = step / 18f
            send(MotionEvent.ACTION_MOVE, startX + progress * (endX - startX), startY + progress * (endY - startY))
            SystemClock.sleep(20)
        }
        send(MotionEvent.ACTION_UP, endX.toFloat(), endY.toFloat())
        instrumentation.waitForIdleSync()
    }

    private fun withWorkspace(test: (File, ActivityScenario<MainActivity>) -> Unit) {
        instrumentation.uiAutomation.executeShellCommand(
            "appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow",
        ).close()
        val vault = File(context.getExternalFilesDir(null), "workspace-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            File(vault, "Anchor.md").writeText(
                "# Anchor\n\n[[settings.yaml#L42-L44]]\n\n[Configuration](settings.yaml:42)\n",
            )
            File(vault, "Reference.md").writeText("# Reference\n\nSee [[Anchor]].\n")
            File(vault, "settings.yaml").writeText((1..65).joinToString("\n") { "line_$it: value" })
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                putExtra(LaunchExtras.EXTRA_OPEN_VAULT, vault.absolutePath)
                putExtra(LaunchExtras.EXTRA_OPEN_NOTE, "Anchor.md")
            }
            ActivityScenario.launch<MainActivity>(intent).use { activity ->
                waitFor(activity) { readerState.value.content?.path == "Anchor.md" }
                test(vault, activity)
            }
        } finally {
            vault.deleteRecursively()
        }
    }

    private fun waitFor(activity: ActivityScenario<MainActivity>, predicate: ReaderViewModel.() -> Boolean) {
        val deadline = android.os.SystemClock.elapsedRealtime() + 12_000L
        while (android.os.SystemClock.elapsedRealtime() < deadline) {
            if (activity.sample(predicate)) return
            Thread.sleep(50)
        }
        fail("workspace did not reach the expected state")
    }

    private fun ActivityScenario<MainActivity>.run(action: ReaderViewModel.() -> Job?) {
        val job = sample(action)
        assertNotNull(job)
        runBlocking { withTimeout(12_000) { job?.join() } }
        instrumentation.waitForIdleSync()
    }

    private fun <T> ActivityScenario<MainActivity>.sample(read: ReaderViewModel.() -> T): T {
        val result = java.util.concurrent.atomic.AtomicReference<T>()
        onActivity { result.set(it.viewModel.read()) }
        return result.get()
    }
}
