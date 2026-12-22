// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.os.Environment
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.editor.EditorColorSpan
import io.github.groundgrounder.hortus.reader.editor.EditorPreview
import io.github.groundgrounder.hortus.reader.editor.MediaSpan
import io.github.groundgrounder.hortus.reader.editor.NativeEditor
import io.github.groundgrounder.hortus.reader.editor.TaskCheckboxSpan
import io.github.groundgrounder.hortus.reader.editor.ZeroWidthHiddenSpan
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import java.util.regex.Pattern

@RunWith(AndroidJUnit4::class)
class LivePreviewEditorTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)
    private val tablet = context.resources.configuration.screenWidthDp >= 600

    @Test
    fun workspacePreviewFormattingFindAndSave() = withVault { vault, activity ->
        click(R.string.reader_edit)
        await(activity) { nativeEditor()?.let { it.hiddenCount() > 0 && it.mediaCount() >= 4 } == true }
        assertNotNull(node(R.string.workspace_source))
        assertNotNull(node(R.string.editor_find_replace))
        assertNotNull(node(R.string.editor_done))
        if (tablet) {
            assertNotNull(device.findObject(By.text("Preview.md")))
            assertNotNull(device.findObject(By.desc(context.getString(R.string.workspace_hide_left))))
            assertNotNull(device.findObject(By.desc(context.getString(R.string.workspace_hide_right))))
        }

        activity.onActivity { host ->
            val editor = checkNotNull(host.nativeEditor())
            val current = editor.text.toString()
            val styled = current.indexOf("**sample**")
            editor.setSelection(styled + 3)
            editor.publish()
            assertFalse(editor.hasHiddenAt(styled))
            editor.setSelection(0)
            editor.publish()
            assertTrue(editor.hasHiddenAt(styled))
            assertEquals(current, editor.text.toString())
            editor.scrollTo(0, 0)
        }
        instrumentation.waitForIdleSync()
        activity.onActivity { it.nativeEditor()?.scrollTo(0, 0) }
        capture(if (tablet) "tablet-light-preview" else "phone-light-preview")

        val taskLocation = activity.read {
            val editor = checkNotNull(nativeEditor())
            val task = editor.text.getSpans(0, editor.length(), TaskCheckboxSpan::class.java).single()
            val offset = editor.text.getSpanStart(task)
            val layout = checkNotNull(editor.layout)
            val line = layout.getLineForOffset(offset)
            val location = IntArray(2).also(editor::getLocationOnScreen)
            location[0] += editor.totalPaddingLeft + layout.getPrimaryHorizontal(offset).toInt() + (editor.textSize / 3).toInt()
            location[1] += editor.totalPaddingTop + (layout.getLineTop(line) + layout.getLineBottom(line)) / 2 - editor.scrollY
            location
        }
        assertTrue(device.click(taskLocation[0], taskLocation[1]))
        await(activity) { nativeEditor()?.text?.contains("- [x] verify") == true }

        activity.onActivity { host ->
            val editor = checkNotNull(host.nativeEditor())
            val start = editor.text.indexOf("Beta")
            editor.setSelection(start, start + 4)
            editor.publish()
        }
        click(R.string.editor_bold)
        await(activity) { nativeEditor()?.text?.contains("**Beta**") == true }
        activity.onActivity { host ->
            val editor = checkNotNull(host.nativeEditor())
            val start = editor.text.indexOf("Target")
            editor.setSelection(start, start + 6)
            editor.publish()
        }
        click(R.string.editor_wikilink)
        await(activity) { nativeEditor()?.text?.contains("[[Target]]") == true }

        if (tablet) activity.join { viewModel.setThemeMode(ThemeMode.DARK) }
        click(R.string.workspace_source)
        await(activity) { viewModel.editState.value.sourceMode && nativeEditor()?.hiddenCount() == 0 }
        click(R.string.editor_find_replace)
        checkNotNull(node(R.string.editor_find)).click()
        type("BETA")
        val initialMatch = checkNotNull(device.wait(Until.findObject(By.text(Pattern.compile("[12]/2"))), 5_000))
        if (initialMatch.text == "2/2") click(R.string.editor_previous_match)
        assertNotNull(device.wait(Until.findObject(By.text("1/2")), 5_000))
        if (tablet) capture("tablet-dark-source-find")
        click(R.string.editor_next_match)
        assertNotNull(device.wait(Until.findObject(By.text("2/2")), 5_000))
        val replaceField = device.wait(Until.findObject(By.text(context.getString(R.string.editor_replace))), 5_000)
        checkNotNull(replaceField).click()
        type("Gamma")
        click(R.string.editor_replace_match)
        await(activity) { nativeEditor()?.text?.contains("gamma end", ignoreCase = true) == true }
        click(R.string.editor_replace_all)
        await(activity) { nativeEditor()?.text?.contains("**Gamma**") == true }
        click(R.string.editor_close_find)
        activity.onActivity { host ->
            val editor = checkNotNull(host.nativeEditor())
            assertTrue(editor.undo())
            assertTrue(editor.text.contains("**Beta**"))
            assertTrue(editor.redo())
            assertTrue(editor.text.contains("**Gamma**"))
        }
        click(R.string.workspace_source)
        await(activity) { !viewModel.editState.value.sourceMode && nativeEditor()?.hiddenCount()?.let { it > 0 } == true }
        val finalText = activity.read { checkNotNull(nativeEditor()).text.toString() }
        click(R.string.editor_done)
        await(activity) { !viewModel.editState.value.active && nativeEditor() == null }
        assertEquals(finalText, File(vault, "Preview.md").readText())
        if (tablet) {
            activity.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
            activity.onActivity { it.viewModel.openSettings() }
            assertNotNull(device.wait(Until.findObject(By.text(context.getString(R.string.settings_appearance))), 5_000))
            capture("tablet-settings")
        }
    }

    @Test
    fun readerAnchorAndPlainFileImeRoundTrip() = withVault { vault, activity ->
        activity.join { viewModel.openNote("Long.md", "Section 15") }
        await(activity) {
            val content = viewModel.readerState.value.content ?: return@await false
            (viewModel.restoreTarget(content)?.itemIndex ?: 0) >= 14
        }
        click(R.string.reader_edit)
        await(activity) { (nativeEditor()?.scrollY ?: 0) > 0 }
        val start = activity.read { nativeEditor()?.selectionStart ?: 0 }
        assertTrue(start >= File(vault, "Long.md").readText().indexOf("## Section 14"))
        device.pressBack()
        await(activity) {
            val content = viewModel.readerState.value.content ?: return@await false
            !viewModel.editState.value.active && (viewModel.restoreTarget(content)?.itemIndex ?: 0) >= 14
        }

        activity.join { viewModel.openNote("config.yaml") }
        val sourceToggle = checkNotNull(node(R.string.workspace_source))
        assertFalse(sourceToggle.isEnabled)
        click(R.string.reader_edit)
        await(activity) {
            nativeEditor()?.let { editor ->
                editor.text.getSpans(0, editor.length(), EditorColorSpan::class.java).isNotEmpty()
            } == true
        }
        activity.onActivity { host ->
            val editor = checkNotNull(host.nativeEditor())
            assertTrue(host.viewModel.editState.value.sourceMode)
            assertEquals(0, editor.hiddenCount())
            editor.setSelection(editor.length())
            val input = checkNotNull(editor.onCreateInputConnection(EditorInfo()))
            assertTrue(input.setComposingText("ni", 1))
            assertTrue(input.setComposingText("nihao", 1))
            assertNotNull(host.viewModel.editState.value.field.composition)
            assertNull(host.viewModel.autoSaveEdit())
            assertTrue(input.commitText("你好", 1))
            assertNull(host.viewModel.editState.value.field.composition)
            assertTrue(editor.undo())
            assertEquals("label: ", editor.text.toString())
            assertTrue(editor.redo())
            assertEquals("label: 你好", editor.text.toString())
        }
        click(R.string.editor_done)
        await(activity) { !viewModel.editState.value.active }
        assertEquals("label: 你好", File(vault, "config.yaml").readText())
    }

    private fun withVault(block: (File, ActivityScenario<MainActivity>) -> Unit) {
        instrumentation.uiAutomation.executeShellCommand("appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow").close()
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "editor-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            File(vault, "Preview.md").writeText(
                "# Live preview\n\n- [ ] verify\n\n**sample** and [[Page]] with $" + "x^2" + "$.\n\n" +
                    "Beta and Target.\n\n$$\n\\frac{a}{b}\n$$\n\n" +
                    "![Local image](grid.svg)\n\n```mermaid\nflowchart LR\n    A[Draft] --> B[Review]\n```\n\n" +
                    "> [!NOTE] Draft status\n> Details\n\nbeta end\n",
            )
            File(vault, "grid.svg").writeText(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"96\" height=\"32\">" +
                    "<rect width=\"96\" height=\"32\" fill=\"#c5dbd0\"/></svg>",
            )
            File(vault, "config.yaml").writeText("label: ")
            File(vault, "Long.md").writeText((1..28).joinToString("\n\n") { "## Section $it\n\nParagraph $it." })
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                putExtra(LaunchExtras.EXTRA_OPEN_VAULT, vault.absolutePath)
                putExtra(LaunchExtras.EXTRA_OPEN_NOTE, "Preview.md")
            }
            ActivityScenario.launch<MainActivity>(intent).use { activity ->
                await(activity) { viewModel.readerState.value.content?.path == "Preview.md" }
                activity.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
                activity.onActivity { it.viewModel.resetWorkspace() }
                block(vault, activity)
            }
        } finally {
            vault.deleteRecursively()
        }
    }

    private fun NativeEditor.hiddenCount() = text.getSpans(0, length(), ZeroWidthHiddenSpan::class.java).size
    private fun NativeEditor.mediaCount() = text.getSpans(0, length(), MediaSpan::class.java).map { it.preview }
        .count { it !is EditorPreview.Math || it.prepared != null }
    private fun NativeEditor.hasHiddenAt(offset: Int) =
        text.getSpans(offset, offset + 1, ZeroWidthHiddenSpan::class.java).isNotEmpty()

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

    private fun type(text: String) {
        val command = instrumentation.uiAutomation.executeShellCommand("input text $text")
        android.os.ParcelFileDescriptor.AutoCloseInputStream(command).use { it.readBytes() }
        instrumentation.waitForIdleSync()
    }

    private fun click(label: Int) {
        checkNotNull(node(label)) { "Missing control: ${context.getString(label)}" }.click()
    }
    private fun node(label: Int) = device.wait(Until.findObject(By.desc(context.getString(label))), 6_000)

    private fun capture(name: String) {
        if (InstrumentationRegistry.getArguments().getString("editorCapture") != "true") return
        val folder = File(context.filesDir, "editor-evidence").apply { mkdirs() }
        assertTrue(device.takeScreenshot(File(folder, "$name.png")))
    }

    private fun await(activity: ActivityScenario<MainActivity>, predicate: MainActivity.() -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 14_000
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            if (activity.read(predicate)) return
            SystemClock.sleep(50)
        }
        val state = activity.read {
            val edit = viewModel.editState.value
            "active=${edit.active}, dirty=${edit.dirty}, saving=${edit.saving}, issue=${edit.issue}, " +
                "composition=${edit.field.composition}, scroll=${nativeEditor()?.scrollY}"
        }
        fail("Editor did not reach the expected state ($state)")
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
