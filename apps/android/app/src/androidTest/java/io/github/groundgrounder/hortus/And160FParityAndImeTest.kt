// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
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
import io.github.groundgrounder.hortus.reader.editor.BulletMarkerSpan
import io.github.groundgrounder.hortus.reader.editor.CodeBlockBackgroundSpan
import io.github.groundgrounder.hortus.reader.editor.CollapsedPreviewLine
import io.github.groundgrounder.hortus.reader.editor.EditorColorSpan
import io.github.groundgrounder.hortus.reader.editor.FrontmatterSummarySpan
import io.github.groundgrounder.hortus.reader.editor.NativeEditor
import io.github.groundgrounder.hortus.reader.editor.QuoteMargin
import io.github.groundgrounder.hortus.reader.editor.TaskCheckboxSpan
import io.github.groundgrounder.hortus.reader.editor.ZeroWidthHiddenSpan
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import io.github.groundgrounder.hortus.reader.ui.ReaderTextView
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class And160FParityAndImeTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)
    private val tablet = context.resources.configuration.screenWidthDp >= 600
    private val shouldCapture = InstrumentationRegistry.getArguments().getString("and160fCapture") == "true"

    @Test
    fun tabletSplitSidebarAgentImeLiftsComposerAndRestoresRatio() {
        assumeTrue("Tablet-only split sidebar IME check", tablet)
        shell("settings put secure show_ime_with_hard_keyboard 1")
        withVault(
            mapOf("Anchor.md" to "# Workspace Anchor\n\nBody text for tablet split check.\n"),
            initialNote = "Anchor.md",
        ) { _, activity ->
            val services = HortusServices.get(context)
            val profileId = runBlocking {
                val loaded = services.agentProfiles.reload()
                val profile = ApiAgentProfileInfo(
                    "agent-ime-test",
                    "Offline IME",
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
                        JSONObject().put(
                            "body",
                            "data: {\"model\":\"mock\",\"choices\":[{\"delta\":{\"content\":\"Composer stayed visible above the keyboard.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                        ),
                    ).toString(),
                )
                activity.onActivity { host ->
                    val vm = host.viewModel
                    if (!vm.workspaceLayout.value.right.visible) vm.toggleSidebar(SidebarSide.RIGHT)
                    vm.moveTool(WorkspaceTool.OUTLINE, SidebarSide.RIGHT, 0)
                    vm.moveTool(WorkspaceTool.AGENT, SidebarSide.RIGHT, 1)
                    vm.resizeSidebar(SidebarSide.RIGHT, 0.55f)
                }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(300)

                val beforeFraction = activity.read { viewModel.workspaceLayout.value.right.upperFraction }
                assertEquals(0.55f, beforeFraction, 0.01f)

                val input = checkNotNull(
                    device.wait(Until.findObject(By.desc(context.getString(R.string.agent_input))), 8_000),
                ) { "Missing docked Agent input field" }

                // Seed one short conversation exchange so recent message + composer are verified visually.
                activity.onActivity { it.viewModel.agentSession.setDraft("Check keyboard inset") }
                await(activity) { viewModel.agentSession.state.value.draft == "Check keyboard inset" }
                checkNotNull(
                    device.wait(Until.findObject(By.desc(context.getString(R.string.agent_send))), 6_000),
                ).click()
                await(activity) {
                    val s = viewModel.agentSession.state.value
                    !s.busy && s.conversation.items.size >= 2
                }
                SystemClock.sleep(250)

                val restingComposerBottom = checkNotNull(
                    device.wait(Until.findObject(By.desc(context.getString(R.string.agent_input))), 6_000),
                ).visibleBounds.bottom

                // Focus the composer and bring up the real system soft keyboard.
                input.click()
                await(activity) { imeBottomPx() > 0 }
                SystemClock.sleep(450)
                instrumentation.waitForIdleSync()

                // Type into the composer to verify active text stays visible above the keyboard.
                activity.onActivity { it.viewModel.agentSession.setDraft("Visible above keyboard") }
                SystemClock.sleep(250)
                instrumentation.waitForIdleSync()

                val imeBottom = activity.read { imeBottomPx() }
                val windowHeight = activity.read { window.decorView.height }
                val imeTopY = windowHeight - imeBottom
                val composerBounds = checkNotNull(
                    device.wait(Until.findObject(By.desc(context.getString(R.string.agent_input))), 6_000),
                ).visibleBounds
                val sendBounds = checkNotNull(
                    device.wait(Until.findObject(By.desc(context.getString(R.string.agent_send))), 6_000),
                ).visibleBounds

                assertTrue("Expected soft keyboard bottom inset > 0, got $imeBottom", imeBottom > 0)
                assertTrue(
                    "Expected Agent composer bottom (${composerBounds.bottom}) to rise strictly above IME top ($imeTopY); restingBottom=$restingComposerBottom, windowHeight=$windowHeight",
                    composerBounds.bottom <= imeTopY,
                )
                assertTrue(
                    "Expected Agent send button bottom (${sendBounds.bottom}) to stay above IME top ($imeTopY)",
                    sendBounds.bottom <= imeTopY,
                )
                assertTrue(
                    "Expected Agent composer to actually lift above resting bottom ($restingComposerBottom -> ${composerBounds.bottom})",
                    composerBounds.bottom < restingComposerBottom,
                )
                capture("tablet-split-agent-ime")

                // Dismiss keyboard and verify stored/rendered split ratio returns cleanly.
                device.pressBack()
                await(activity) { imeBottomPx() == 0 }
                SystemClock.sleep(300)
                instrumentation.waitForIdleSync()
                val afterFraction = activity.read { viewModel.workspaceLayout.value.right.upperFraction }
                assertEquals(beforeFraction, afterFraction, 0.01f)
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

    @Test
    fun readingDoubleTapAndLivePreviewParity() {
        val original = buildString {
            append("---\n")
            append("title: Parity Demo\n")
            append("tags:\n")
            append("  - android\n")
            append("author: Hortus\n")
            append("---\n\n")
            append("# Visual Parity\n\n")
            append("Normal paragraph with [Hortus Docs](https://example.com/docs) and `inline()` plus **bold**.\n\n")
            append("- First bullet item\n")
            append("* Second bullet item\n")
            append("+ Third bullet item\n")
            append("- [ ] Unchecked task item\n\n")
            append("> [!WARNING] Watch carefully\n")
            append("> Warning body continues on a second line.\n\n")
            append("> [!TIP] Helpful hint\n")
            append("> Tip body with guidance.\n\n")
            append("```kotlin\n")
            append("fun greet(name: String): String {\n")
            append("    // Greeting helper\n")
            append("    return \"hello\"\n")
            append("}\n")
            append("```\n\n")
            append("After code block paragraph.\n")
        }
        withVault(mapOf("Parity.md" to original), initialNote = "Parity.md") { _, activity ->
            SystemClock.sleep(350)
            instrumentation.waitForIdleSync()
            if (tablet) capture("tablet-reading-parity")

            // Double-tap on plain reading text ("Normal paragraph") to enter live preview edit in place.
            val tapPoint = activity.read {
                val target = checkNotNull(findReaderTextView(window.decorView, "Normal paragraph")) {
                    "Missing reading paragraph view"
                }
                val layout = checkNotNull(target.layout)
                val offset = target.text.toString().indexOf("paragraph").coerceAtLeast(0)
                val line = layout.getLineForOffset(offset)
                val loc = IntArray(2).also(target::getLocationOnScreen)
                intArrayOf(
                    loc[0] + target.totalPaddingLeft + layout.getPrimaryHorizontal(offset).toInt() + 12,
                    loc[1] + target.totalPaddingTop + (layout.getLineTop(line) + layout.getLineBottom(line)) / 2,
                )
            }
            assertTrue(device.click(tapPoint[0], tapPoint[1]))
            SystemClock.sleep(60)
            assertTrue(device.click(tapPoint[0], tapPoint[1]))

            await(activity) { viewModel.editState.value.active && nativeEditor() != null }
            val entrySelection = activity.read { checkNotNull(nativeEditor()).selectionStart }
            val paragraphStart = original.indexOf("Normal paragraph")
            val paragraphEnd = paragraphStart + "Normal paragraph with".length
            assertTrue(
                "Expected double-tap edit cursor inside paragraph ($paragraphStart..$paragraphEnd), got $entrySelection",
                entrySelection in paragraphStart..paragraphEnd,
            )
            assertFalse(activity.read { viewModel.editState.value.sourceMode })

            // Move cursor to the final paragraph so all structured blocks stay inactive.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                val endOffset = editor.text.toString().indexOf("After code block")
                editor.setSelection(endOffset)
                editor.publish()
            }
            await(activity) {
                val editor = nativeEditor() ?: return@await false
                val text = editor.text
                text.getSpans(0, text.length, FrontmatterSummarySpan::class.java).isNotEmpty() &&
                    text.getSpans(0, text.length, CodeBlockBackgroundSpan::class.java).isNotEmpty() &&
                    text.getSpans(0, text.length, BulletMarkerSpan::class.java).size == 3
            }
            activity.onActivity { it.nativeEditor()?.scrollTo(0, 0) }
            instrumentation.waitForIdleSync()
            SystemClock.sleep(300)

            // Verify all inactive live-preview visual parity spans.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                val buf = editor.text
                val layout = checkNotNull(editor.layout)
                assertEquals(original, buf.toString())

                // 1. Frontmatter collapsed to quiet single summary line; lines 1..closing are 0 px.
                val summarySpans = buf.getSpans(0, buf.length, FrontmatterSummarySpan::class.java)
                assertEquals(1, summarySpans.size)
                val fmClosingEnd = buf.toString().indexOf("---\n\n# Visual Parity") + 3
                val fmBodyCollapsed = buf.getSpans(4, fmClosingEnd, CollapsedPreviewLine::class.java)
                assertTrue("Expected collapsed frontmatter lines >= 5, got ${fmBodyCollapsed.size}", fmBodyCollapsed.size >= 5)
                fmBodyCollapsed.forEach { span ->
                    val line = layout.getLineForOffset(buf.getSpanStart(span))
                    assertEquals(0, layout.getLineBottom(line) - layout.getLineTop(line))
                }

                // 2. Ordinary link URL hidden while link label remains visible.
                val linkOpen = buf.toString().indexOf("[Hortus Docs]")
                val linkLabel = linkOpen + 1
                val linkTail = buf.toString().indexOf("](https://example.com/docs)")
                assertTrue(buf.getSpans(linkOpen, linkOpen + 1, ZeroWidthHiddenSpan::class.java).isNotEmpty())
                assertTrue(buf.getSpans(linkLabel, linkLabel + 6, ZeroWidthHiddenSpan::class.java).isEmpty())
                assertTrue(buf.getSpans(linkTail, linkTail + 1, ZeroWidthHiddenSpan::class.java).isNotEmpty())

                // 3. Unordered list bullets projected (3) and task item uses checkbox (1).
                assertEquals(3, buf.getSpans(0, buf.length, BulletMarkerSpan::class.java).size)
                assertEquals(1, buf.getSpans(0, buf.length, TaskCheckboxSpan::class.java).size)

                // 4. Callouts use distinct semantic colors across both header and body lines.
                val warnStart = buf.toString().indexOf("> [!WARNING]")
                val warnBody = buf.toString().indexOf("> Warning body")
                val tipStart = buf.toString().indexOf("> [!TIP]")
                val tipBody = buf.toString().indexOf("> Tip body")
                val warnHeaderMargin = buf.getSpans(warnStart, warnStart + 2, QuoteMargin::class.java).single()
                val warnBodyMargin = buf.getSpans(warnBody, warnBody + 2, QuoteMargin::class.java).single()
                val tipHeaderMargin = buf.getSpans(tipStart, tipStart + 2, QuoteMargin::class.java).single()
                val tipBodyMargin = buf.getSpans(tipBody, tipBody + 2, QuoteMargin::class.java).single()
                assertEquals(warnHeaderMargin.tint, warnBodyMargin.tint)
                assertEquals(tipHeaderMargin.tint, tipBodyMargin.tint)
                assertNotEquals(warnHeaderMargin.tint, tipHeaderMargin.tint)

                // 5. Fenced code block card background, hidden opening backticks, collapsed closing fence, syntax highlight.
                val fenceStart = buf.toString().indexOf("```kotlin")
                val codeStart = buf.toString().indexOf("fun greet")
                val closingStart = buf.toString().indexOf("```\n\nAfter code")
                assertTrue(buf.getSpans(fenceStart, fenceStart + 3, ZeroWidthHiddenSpan::class.java).isNotEmpty())
                assertTrue(buf.getSpans(fenceStart + 3, fenceStart + 9, ZeroWidthHiddenSpan::class.java).isEmpty())
                assertTrue(buf.getSpans(fenceStart, fenceStart + 9, CodeBlockBackgroundSpan::class.java).isNotEmpty())
                assertTrue(buf.getSpans(codeStart, codeStart + 9, CodeBlockBackgroundSpan::class.java).isNotEmpty())
                val closingCollapsed = buf.getSpans(closingStart, closingStart + 3, CollapsedPreviewLine::class.java)
                assertEquals(1, closingCollapsed.size)
                val closingLine = layout.getLineForOffset(closingStart)
                assertEquals(0, layout.getLineBottom(closingLine) - layout.getLineTop(closingLine))
                assertTrue(
                    "Expected syntax highlight EditorColorSpan inside kotlin block",
                    buf.getSpans(codeStart, closingStart, EditorColorSpan::class.java).size >= 4,
                )
            }
            capture(if (tablet) "tablet-editing-parity" else "phone-editing-parity")

            // Cursor entry unfolds each block accurately without mutating source text.
            activity.onActivity { host ->
                val editor = checkNotNull(host.nativeEditor())
                val fmLine = editor.text.toString().indexOf("title: Parity Demo")
                editor.setSelection(fmLine)
                editor.publish()
                assertTrue(editor.text.getSpans(0, editor.length(), FrontmatterSummarySpan::class.java).isEmpty())

                val linkTail = editor.text.toString().indexOf("](https://example.com/docs)")
                editor.setSelection(linkTail + 2)
                editor.publish()
                assertTrue(editor.text.getSpans(linkTail, linkTail + 1, ZeroWidthHiddenSpan::class.java).isEmpty())

                val firstBullet = editor.text.toString().indexOf("- First bullet")
                editor.setSelection(firstBullet + 2)
                editor.publish()
                assertEquals(2, editor.text.getSpans(0, editor.length(), BulletMarkerSpan::class.java).size)

                val codeLine = editor.text.toString().indexOf("fun greet")
                editor.setSelection(codeLine + 2)
                editor.publish()
                val closingStart = editor.text.toString().indexOf("```\n\nAfter code")
                assertTrue(editor.text.getSpans(closingStart, closingStart + 3, CollapsedPreviewLine::class.java).isEmpty())

                assertEquals(original, editor.text.toString())
            }
        }
    }

    private fun MainActivity.imeBottomPx(): Int {
        val insets = ViewCompat.getRootWindowInsets(window.decorView) ?: return 0
        return insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
    }

    private fun findReaderTextView(root: View, needle: String): ReaderTextView? {
        if (root is ReaderTextView && root.text.toString().contains(needle)) return root
        if (root is ViewGroup) {
            for (index in 0 until root.childCount) {
                findReaderTextView(root.getChildAt(index), needle)?.let { return it }
            }
        }
        return null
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
        val vault = File(documents, "and160f-test-${System.nanoTime()}").apply { mkdirs() }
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
        val folder = File(context.filesDir, "and160f-evidence").apply { mkdirs() }
        assertTrue(device.takeScreenshot(File(folder, "$name.png")))
    }

    private fun await(
        activity: ActivityScenario<MainActivity>,
        predicate: MainActivity.() -> Boolean,
    ) {
        val deadline = SystemClock.elapsedRealtime() + 14_000
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            if (activity.read(predicate)) return
            SystemClock.sleep(50)
        }
        val state = activity.read {
            "active=${viewModel.editState.value.active}, ime=${imeBottomPx()}, note=${viewModel.readerState.value.content?.path}"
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
