// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Point
import android.graphics.Rect
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import io.github.groundgrounder.hortus.agent.AgentKeyChange
import io.github.groundgrounder.hortus.agent.AgentRuntimeSource
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.editor.CollapsedPreviewLine
import io.github.groundgrounder.hortus.reader.editor.EditorPreview
import io.github.groundgrounder.hortus.reader.editor.MediaSpan
import io.github.groundgrounder.hortus.reader.editor.NativeEditor
import io.github.groundgrounder.hortus.reader.editor.TableModel
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class And160GTableAndAgentMarkdownTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)
    private val tablet = context.resources.configuration.screenWidthDp >= 600
    private val shouldCapture = InstrumentationRegistry.getArguments().getString("and160gCapture") == "true"

    @Test
    fun livePreviewTableRendersEditsAndUndoRestores() {
        val original = buildString {
            append("# Table Demo\n\n")
            append("| Item | Status | Notes | Extra |\n")
            append("| :--- | :---: | ---: | :--- |\n")
            append("| Parse | Ready | \$x^2\$ | Core |\n")
            append("| Edit | Draft | 中文对齐 | Sheet |\n\n")
            append("Following paragraph right below.\n")
        }
        withVault(mapOf("Table.md" to original), initialNote = "Table.md") { _, activity ->
            clickDesc(R.string.reader_edit)
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                editor.text.getSpans(0, editor.length(), MediaSpan::class.java)
                    .any { it.preview is EditorPreview.Table }
            }

            // Place caret on the trailing paragraph so the entire table renders inline in preview mode.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                val afterOffset = editor.text.toString().indexOf("Following paragraph")
                editor.setSelection(afterOffset)
                editor.publish()
                editor.scrollTo(0, 0)
            }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val buf = editor.text
                buf.getSpans(0, buf.length, MediaSpan::class.java).any { it.preview is EditorPreview.Table } &&
                    buf.getSpans(0, buf.length, CollapsedPreviewLine::class.java).size >= 3
            }
            instrumentation.waitForIdleSync()
            SystemClock.sleep(300)

            // Assert MediaSpan exists and rows 2..N of the table collapse to 0 px height.
            val tapPoint = activity.read {
                val editor = checkNotNull(nativeEditor())
                val buf = editor.text
                val layout = checkNotNull(editor.layout)
                val tableSpan = buf.getSpans(0, buf.length, MediaSpan::class.java)
                    .single { it.preview is EditorPreview.Table }
                val tablePreview = tableSpan.preview as EditorPreview.Table
                assertEquals(3uL, tablePreview.media.rows)

                val firstLine = layout.getLineForOffset(buf.getSpanStart(tableSpan))
                val collapsedSpans = buf.getSpans(
                    tablePreview.range.start,
                    tablePreview.range.end,
                    CollapsedPreviewLine::class.java,
                )
                assertEquals("Expected separator + 2 data rows collapsed", 3, collapsedSpans.size)
                for (span in collapsedSpans) {
                    val line = layout.getLineForOffset(buf.getSpanStart(span))
                    assertEquals(
                        "Collapsed table row $line must have zero height",
                        0,
                        layout.getLineBottom(line) - layout.getLineTop(line),
                    )
                }

                // Confirm no giant leftover blank space between the table bottom and following paragraph.
                val afterOffset = buf.toString().indexOf("Following paragraph")
                val afterLine = layout.getLineForOffset(afterOffset)
                val tableBottom = layout.getLineBottom(firstLine)
                val gapPx = layout.getLineTop(afterLine) - tableBottom
                val maxAllowedGapPx = (editor.textSize * 2.2f).toInt()
                assertTrue(
                    "Unexpected blank gap below table: gapPx=$gapPx, maxAllowed=$maxAllowedGapPx",
                    gapPx <= maxAllowedGapPx,
                )

                val loc = IntArray(2).also(editor::getLocationOnScreen)
                intArrayOf(
                    loc[0] + editor.totalPaddingLeft + (layout.width * 0.40f).toInt(),
                    loc[1] + editor.totalPaddingTop + (layout.getLineTop(firstLine) + layout.getLineBottom(firstLine)) / 2 - editor.scrollY,
                )
            }
            if (tablet) capture("tablet-editing-table-preview")

            // Tap rendered table to open the native in-cell table editor.
            assertTrue(device.click(tapPoint[0], tapPoint[1]))
            assertNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.editor_table_row_below))), 6_000))
            assertNotNull(device.findObject(By.desc(context.getString(R.string.editor_done))))
            // Cancel and Done must remain visible without truncation on both tablet and phone.
            assertNotNull(device.findObject(By.desc(context.getString(R.string.reader_cancel))))
            SystemClock.sleep(200)
            instrumentation.waitForIdleSync()

            // Edit cell "Draft" -> "Done", capture clean focused editor state before adding a row.
            // Transient system clipboard/overlay windows or IME animation can swallow the first tap; retry
            // until the Draft cell itself reports focus so toolbar alignment targets Status (column 1).
            focusCellByText("Draft")
            SystemClock.sleep(450)
            instrumentation.waitForIdleSync()
            capture(if (tablet) "tablet-table-editor" else "phone-table-editor")

            val draftCell = checkNotNull(device.wait(Until.findObject(By.text("Draft")), 5_000))
            draftCell.text = "Done"
            instrumentation.waitForIdleSync()
            SystemClock.sleep(300)

            // Switch current column (Status, index 1) alignment to right, then insert a row below.
            // Wait for the button bounds to settle fully inside the 411 dp phone toolbar (IME/scroll must not race the tap).
            val alignRightDesc = context.getString(R.string.editor_table_align_right)
            val alignRightNode = awaitStableDesc(R.string.editor_table_align_right)
            alignRightNode.click()
            instrumentation.waitForIdleSync()
            val selectedRight = checkNotNull(
                device.wait(Until.findObject(By.desc(alignRightDesc).selected(true)), 3_000),
            ) { "Align right button did not become selected; focused column did not stay on Status" }
            assertTrue("Align right button should expose selected state", selectedRight.isSelected)
            clickDesc(R.string.editor_table_row_below)
            instrumentation.waitForIdleSync()
            // Type into the newly focused cell inside the inserted row (Status column of row 3).
            shell("input text Added")
            instrumentation.waitForIdleSync()

            clickDesc(R.string.editor_done)
            await(activity) {
                val text = nativeEditor()?.text?.toString().orEmpty()
                text.contains("Done") && text.contains("Added")
            }

            // Verify aligned Markdown writeback and immediate live preview update.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                val updated = editor.text.toString()
                assertTrue("Expected updated cell text in Markdown:\n$updated", updated.contains("Done"))
                assertTrue("Expected inserted row cell in Markdown:\n$updated", updated.contains("Added"))
                val lines = updated.lines()
                val headerLine = lines.first { it.startsWith("| Item") }
                val sepLine = lines[lines.indexOf(headerLine) + 1]
                val statusSepCell = TableModel.sourceColumns(sepLine)[1]
                assertTrue(
                    "Expected Status column right-aligned (---:), got '$statusSepCell'",
                    statusSepCell.endsWith(":") && !statusSepCell.startsWith(":"),
                )

                // Every unescaped pipe boundary lines up by sourceWidth.
                fun pipeWidths(line: String): List<Int> {
                    val result = mutableListOf<Int>()
                    var escaped = false
                    for (i in line.indices) {
                        if (line[i] == '|' && !escaped) result += TableModel.sourceWidth(line.substring(0, i))
                        escaped = (line[i] == '\\') && !escaped
                    }
                    return result
                }
                val expectedPipes = pipeWidths(headerLine)
                assertEquals(expectedPipes, pipeWidths(sepLine))
                assertEquals(expectedPipes, pipeWidths(lines[lines.indexOf(headerLine) + 2]))
                assertEquals(expectedPipes, pipeWidths(lines[lines.indexOf(headerLine) + 3]))
                assertEquals(expectedPipes, pipeWidths(lines[lines.indexOf(headerLine) + 4]))
            }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val tableSpan = editor.text.getSpans(0, editor.length(), MediaSpan::class.java)
                    .firstOrNull { it.preview is EditorPreview.Table } ?: return@await false
                (tableSpan.preview as EditorPreview.Table).media.rows == 4uL
            }

            // Single undo must completely restore the original table Markdown.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                assertTrue("Expected single undo to succeed", editor.undo())
                assertEquals(original, editor.text.toString())
            }

            // Toolbar table button opens editor when caret is inside an existing table, and Source button jumps to raw line.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                editor.setSelection(original.indexOf("Ready"))
                editor.publish()
            }
            instrumentation.waitForIdleSync()
            clickDesc(R.string.editor_table)
            val rowBelowBtn = checkNotNull(
                device.wait(Until.findObject(By.desc(context.getString(R.string.editor_table_row_below))), 5_000),
            )
            var sourceBtn = device.wait(Until.findObject(By.desc(context.getString(R.string.editor_table_source))), 1_500)
            if (sourceBtn == null || !isFullyVisible(sourceBtn)) {
                val barY = rowBelowBtn.visibleBounds.centerY()
                device.swipe(device.displayWidth * 6 / 10, barY, device.displayWidth / 10, barY, 12)
                instrumentation.waitForIdleSync()
                sourceBtn = device.wait(Until.findObject(By.desc(context.getString(R.string.editor_table_source))), 4_000)
            }
            checkNotNull(sourceBtn) { "Missing Source button in table editor action bar" }.click()
            val expectedStart = original.indexOf("| Item")
            await(activity, {
                val ed = nativeEditor()
                "selection=${ed?.selectionStart}, expected=$expectedStart, textLen=${ed?.length()}"
            }) {
                val editor = nativeEditor() ?: return@await false
                editor.selectionStart == expectedStart
            }
            assertTrue(
                "Table editor did not close after clicking Source",
                device.wait(Until.gone(By.desc(context.getString(R.string.editor_table_row_below))), 5_000),
            )
        }
    }

    @Test
    fun agentMarkdownRendersTableAndCodeBlockCopyButton() {
        val codeBody = "fun align(name: String): String {\n    // Format table cell\n    return \"ok: \$name\"\n}"
        val replyMarkdown = buildString {
            append("Here is the summary:\n\n")
            append("| Column | Align | Note |\n")
            append("| :--- | :---: | ---: |\n")
            append("| Header | Center | **Bold** |\n")
            append("| Cell | Middle | `ok` |\n\n")
            append("```kotlin\n")
            append(codeBody)
            append("\n```\n\n")
            append("All checks stay local.")
        }
        withVault(mapOf("Anchor.md" to "# Anchor\n\nBody.\n"), initialNote = "Anchor.md") { _, activity ->
            val services = HortusServices.get(context)
            val profileId = runBlocking {
                val loaded = services.agentProfiles.reload()
                val profile = ApiAgentProfileInfo(
                    "agent-and160g-test",
                    "Offline G",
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
                val sseDelta = JSONObject().put("content", replyMarkdown)
                val choice = JSONObject().put("delta", sseDelta).put("finish_reason", "stop")
                val frame = JSONObject().put("model", "mock").put("choices", JSONArray().put(choice))
                AgentRuntimeSource.installMock(
                    JSONArray().put(
                        JSONObject().put("body", "data: $frame\n\ndata: [DONE]\n\n"),
                    ).toString(),
                )
                if (tablet) {
                    activity.onActivity { host ->
                        val vm = host.viewModel
                        if (!vm.workspaceLayout.value.right.visible) vm.toggleSidebar(SidebarSide.RIGHT)
                        vm.activateTool(SidebarSide.RIGHT, WorkspaceTool.AGENT)
                    }
                } else {
                    checkNotNull(device.wait(Until.findObject(By.text(context.getString(R.string.workspace_agent))), 6_000)).click()
                }
                // Wait on instrumentation thread (never call UiDevice inside activity.onActivity!).
                assertNotNull(
                    "Missing Agent input field",
                    device.wait(Until.findObject(By.desc(context.getString(R.string.agent_input))), 10_000),
                )
                activity.onActivity { it.viewModel.agentSession.setDraft("Show table and code") }
                await(activity) { viewModel.agentSession.state.value.draft == "Show table and code" }
                val sendDesc = context.getString(R.string.agent_send)
                val sendDeadline = SystemClock.elapsedRealtime() + 10_000
                var sendButton: androidx.test.uiautomator.UiObject2? = null
                while (SystemClock.elapsedRealtime() < sendDeadline) {
                    instrumentation.waitForIdleSync()
                    val candidate = device.findObject(By.desc(sendDesc))
                    if (candidate != null && candidate.isEnabled) {
                        sendButton = candidate
                        break
                    }
                    SystemClock.sleep(80)
                }
                if (sendButton == null) {
                    val anyBtn = device.findObject(By.desc(sendDesc))
                    val stateDiag = activity.read {
                        val s = viewModel.agentSession.state.value
                        val p = viewModel.agentProfiles.state.value
                        "draft='${s.draft}', busy=${s.busy}, profileId=${s.profileId}, profiles=${p.profiles.map { it.id }}, error=${s.error}, btnPresent=${anyBtn != null}, btnEnabled=${anyBtn?.isEnabled}, btnBounds=${anyBtn?.visibleBounds}, btnClickable=${anyBtn?.isClickable}"
                    }
                    fail("Send button did not become enabled after setting draft ($stateDiag)")
                }
                checkNotNull(sendButton).click()
                await(activity, {
                    val s = viewModel.agentSession.state.value
                    "draft=${s.draft}, items=${s.conversation.items.size}, error=${s.error}, profileId=${s.profileId}"
                }) {
                    val s = viewModel.agentSession.state.value
                    !s.busy && s.conversation.items.size >= 2
                }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(350)

                assertNotNull(device.wait(Until.findObject(By.descContains("Column")), 5_000))
                assertNotNull(device.findObject(By.descContains("Header")))
                assertNotNull(device.findObject(By.text("kotlin")))
                val copyButton = checkNotNull(device.wait(Until.findObject(By.desc(context.getString(R.string.settings_copy_link))), 5_000))
                if (tablet) capture("tablet-agent-markdown-table-code")

                copyButton.click()
                val clipboardDeadline = SystemClock.elapsedRealtime() + 6_000
                var clipped: String? = null
                while (SystemClock.elapsedRealtime() < clipboardDeadline) {
                    clipped = activity.read {
                        val clipboard = getSystemService(ClipboardManager::class.java)
                        clipboard?.primaryClip?.getItemAt(0)?.coerceToText(this)?.toString()
                    }
                    if (clipped == codeBody) break
                    SystemClock.sleep(80)
                }
                assertEquals(codeBody, clipped)
                // 清理剪贴板，避免后续测试中输入法弹出历史剪贴板芯片干扰点击。
                activity.onActivity {
                    it.getSystemService(ClipboardManager::class.java)
                        ?.setPrimaryClip(ClipData.newPlainText("", ""))
                }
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
    }

    private fun clickDesc(resId: Int) {
        checkNotNull(device.wait(Until.findObject(By.desc(context.getString(resId))), 6_000)) {
            "Missing control with contentDescription=${context.getString(resId)}"
        }.click()
    }

    private fun awaitStableDesc(resId: Int, timeoutMs: Long = 6_000): UiObject2 {
        val desc = context.getString(resId)
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        var lastBounds: Rect? = null
        var stableSamples = 0
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            val node = device.findObject(By.desc(desc))
            if (node != null) {
                val bounds = node.visibleBounds
                val fullyVisible = bounds.width() > 0 && bounds.height() > 0 &&
                    bounds.left >= 0 && bounds.top >= 0 &&
                    bounds.right <= device.displayWidth && bounds.bottom <= device.displayHeight
                stableSamples = if (fullyVisible && bounds == lastBounds) stableSamples + 1 else 0
                lastBounds = bounds
                if (fullyVisible && stableSamples >= 2) return node
            } else {
                lastBounds = null
                stableSamples = 0
            }
            SystemClock.sleep(70)
        }
        fail("Control '$desc' did not settle fully inside the visible screen within ${timeoutMs}ms (lastBounds=$lastBounds)")
        throw AssertionError("unreachable")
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

    private fun shell(command: String) {
        ParcelFileDescriptor.AutoCloseInputStream(
            instrumentation.uiAutomation.executeShellCommand(command),
        ).use { it.readBytes() }
    }

    private fun withVault(
        files: Map<String, String>,
        initialNote: String,
        block: (File, ActivityScenario<MainActivity>) -> Unit,
    ) {
        shell("appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow")
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "and160g-test-${System.nanoTime()}").apply { mkdirs() }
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

    private fun capture(name: String) {
        if (!shouldCapture) return
        val folder = File(context.filesDir, "and160g-evidence").apply { mkdirs() }
        assertTrue(device.takeScreenshot(File(folder, "$name.png")))
    }

    private fun focusCellByText(text: String, timeoutMs: Long = 10_000): UiObject2 {
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        var lastState = "missing"
        var attempt = 0
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            val node = device.findObject(By.text(text))
            if (node != null) {
                if (node.isFocused) return node
                lastState = "bounds=${node.visibleBounds},focused=${node.isFocused},clickable=${node.isClickable},enabled=${node.isEnabled}"
                if (isFullyVisible(node)) {
                    // Cycle tap points inside the cell: a transient system clipboard pill (bottom-left)
                    // or IME transition can swallow the center tap; the right-side point stays clear.
                    val bounds = node.visibleBounds
                    val point = when (attempt % 3) {
                        0 -> Point(bounds.centerX(), bounds.centerY())
                        1 -> Point(bounds.left + bounds.width() * 3 / 4, bounds.centerY())
                        else -> Point(bounds.centerX(), bounds.top + bounds.height() / 3)
                    }
                    device.click(point.x, point.y)
                }
                attempt += 1
            }
            SystemClock.sleep(300)
        }
        fail("Cell '$text' did not gain focus within ${timeoutMs}ms ($lastState)")
        throw AssertionError("unreachable")
    }

    private fun isFullyVisible(node: UiObject2): Boolean {
        val bounds = node.visibleBounds
        return bounds.width() > 0 && bounds.height() > 0 &&
            bounds.left >= 0 && bounds.top >= 0 &&
            bounds.right <= device.displayWidth && bounds.bottom <= device.displayHeight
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
        val state = activity.read {
            "active=${viewModel.editState.value.active}, busy=${viewModel.agentSession.state.value.busy}, note=${viewModel.readerState.value.content?.path}, detail=${describe()}"
        }
        fail("Did not reach expected state within timeout ($state)")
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
