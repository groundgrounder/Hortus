// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.SystemClock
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
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class And160HUiPolishTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device = UiDevice.getInstance(instrumentation)
    private val tablet = context.resources.configuration.screenWidthDp >= 600
    private val shouldCapture = InstrumentationRegistry.getArguments().getString("and160hCapture") == "true"

    private val sampleGuide = buildString {
        append("---\n")
        append("title: Markdown Guide\n")
        append("tags: [reading, syntax]\n")
        append("aliases: [typography]\n")
        append("---\n\n")
        append("# Markdown Guide\n\n")
        append("Reading view hides syntax markers while keeping `UTF-8`, ==highlight==, and [[Workflow]].\n\n")
        append("## Typography\n\n")
        append("- [x] Paper surface separates cleanly from sidebars\n")
        append("- [ ] Reading and live preview share checkboxes and code headers\n\n")
        append("> [!tip] Keep context connected\n")
        append("> Link related notes to [[Workflow]] so outline and backlinks stay synced.\n\n")
        append("| Stage | Output | Notes |\n")
        append("| :--- | :--- | :--- |\n")
        append("| Read | Core ideas | Inline math & links |\n")
        append("| Edit | Live preview | Native inline sheet |\n\n")
        append("```kotlin\n")
        append("fun nextStep(topic: String): String {\n")
        append("    // Shared header and copy action\n")
        append("    return \"Verify \$topic details\"\n")
        append("}\n")
        append("```\n")
    }

    private val expectedCodeBody = "fun nextStep(topic: String): String {\n    // Shared header and copy action\n    return \"Verify \$topic details\"\n}"

    @Test
    fun tabletInnerSeamSymmetryCodeCopyAndWorkspaceScreenshots() {
        if (!tablet) return
        val files = mapOf(
            "Guide.md" to sampleGuide,
            "Workflow.md" to "# Workflow\n\nSee [[Guide]].\n",
            "roadmap.yaml" to "release: 1.6.0\nplatform: android\n",
        )
        withVault(files, initialNote = "Guide.md") { _, activity ->
            val services = HortusServices.get(context)
            val profileId = installTempProfile(services)
            try {
                // Verify inner-seam mirror symmetry of sidebar toggle buttons.
                val hideLeft = waitDesc(R.string.workspace_hide_left)
                val hideRight = waitDesc(R.string.workspace_hide_right)
                val filesBtn = waitDesc(R.string.side_files)
                val searchBtn = waitDesc(R.string.workspace_search)
                val tagsBtn = waitDesc(R.string.knowledge_tags)
                val outlineBtn = waitDesc(R.string.knowledge_outline)
                val agentBtn = waitDesc(R.string.workspace_agent)

                assertTrue(
                    "Left toggle (${hideLeft.visibleBounds.left}) must sit right of Files (${filesBtn.visibleBounds.right})",
                    hideLeft.visibleBounds.left >= filesBtn.visibleBounds.right - 2,
                )
                assertTrue(
                    "Left toggle must sit right of Search",
                    hideLeft.visibleBounds.left >= searchBtn.visibleBounds.right - 2,
                )
                assertTrue(
                    "Left toggle must sit right of Tags",
                    hideLeft.visibleBounds.left >= tagsBtn.visibleBounds.right - 2,
                )
                assertTrue(
                    "Right toggle (${hideRight.visibleBounds.right}) must sit left of Outline (${outlineBtn.visibleBounds.left})",
                    hideRight.visibleBounds.right <= outlineBtn.visibleBounds.left + 2,
                )
                assertTrue(
                    "Right toggle must sit left of Agent",
                    hideRight.visibleBounds.right <= agentBtn.visibleBounds.left + 2,
                )
                // Verify no standalone split button exists in the top bar.
                assertNull(device.findObject(By.descContains("Split screen")))
                assertNull(device.findObject(By.descContains("分屏")))

                // Verify reading-mode code block header & copy action writes clipboard.
                val copyBtn = waitForCodeCopyButton()
                copyBtn.click()
                awaitClipboardEquals(activity, expectedCodeBody)
                clearClipboard(activity)
                scrollReaderToTop()

                // Trigger a mock Agent turn with a tool call + pending approval card for screenshot verification.
                val toolRead = mockToolCallFrame("call-read", "read_note", """{"path":"Guide.md"}""")
                val toolCreate = mockToolCallFrame("call-create", "create_note", """{"path":"Todo.md","content":"# Todo\n- Check tablet"}""")
                AgentRuntimeSource.installMock(
                    JSONArray()
                        .put(JSONObject().put("body", toolRead))
                        .put(JSONObject().put("body", toolCreate))
                        .put(JSONObject().put("body", mockTextFrame("Updated plan ready for review.")))
                        .toString(),
                )
                activity.onActivity { host ->
                    val vm = host.viewModel
                    if (!vm.workspaceLayout.value.right.visible) vm.toggleSidebar(SidebarSide.RIGHT)
                    vm.activateTool(SidebarSide.RIGHT, WorkspaceTool.AGENT)
                    vm.agentSession.setDraft("Summarize Guide and prepare Todo.md")
                }
                await(activity) { viewModel.agentSession.state.value.draft.isNotEmpty() }
                clickDesc(R.string.agent_send)
                await(activity) {
                    viewModel.agentSession.state.value.conversation.items
                        .filterIsInstance<io.github.groundgrounder.hortus.agent.AgentMessage.Assistant>()
                        .any { it.approvals.any { a -> a.disposition == null } }
                }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(450)
                // Approval card must not expose raw JSON.
                assertNull(device.findObject(By.textContains("{\"path\":")))
                capture("tablet-workspace-light")

                // Dark mode + live preview editing mode with vector format bar.
                activity.onActivity { it.viewModel.agentSession.stop() }
                activity.join { viewModel.setThemeMode(ThemeMode.DARK) }
                clickDesc(R.string.reader_edit)
                await(activity) { viewModel.editState.value.active }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(450)
                capture("tablet-workspace-dark")

                // Tablet Settings light screenshot with grouped cards.
                activity.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
                activity.onActivity { it.viewModel.openSettings() }
                assertNotNull(device.wait(Until.findObject(By.text(context.getString(R.string.agent_profiles_title))), 5_000))
                val profileRow = device.findObject(By.text("Demo API"))
                profileRow?.click()
                instrumentation.waitForIdleSync()
                SystemClock.sleep(400)
                capture("tablet-settings-light")
                activity.onActivity { it.viewModel.closeSettings() }
            } finally {
                AgentRuntimeSource.clearMock()
                clearClipboard(activity)
                deleteTempProfile(services, profileId)
            }
        }
    }

    @Test
    fun phoneEditingAgentAndHomeScreenshots() {
        if (tablet) return
        val files = mapOf(
            "Guide.md" to sampleGuide,
            "Workflow.md" to "# Workflow\n\nSee [[Guide]].\n",
        )
        withVault(files, initialNote = "Guide.md") { vault, activity ->
            val services = HortusServices.get(context)
            val profileId = installTempProfile(services)
            try {
                // On phone reading mode, Frontmatter starts collapsed as compact summary bar.
                val summary = context.getString(R.string.editor_frontmatter_summary, 3)
                assertNotNull(device.wait(Until.findObject(By.text(summary)), 5_000))

                // Reading code block copy writes clipboard (scroll code block into view first).
                val copyBtn = waitForCodeCopyButton()
                copyBtn.click()
                awaitClipboardEquals(activity, expectedCodeBody)
                clearClipboard(activity)
                scrollReaderToTop()

                // Switch to live-preview edit mode to capture vector format bar + collapsed frontmatter.
                clickDesc(R.string.reader_edit)
                await(activity) { viewModel.editState.value.active }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(400)
                capture("phone-editing-light")
                clickDesc(R.string.editor_done)
                await(activity) { !viewModel.editState.value.active }

                // Open full-screen Agent with tool call + approval card.
                val toolRead = mockToolCallFrame("call-read", "read_note", """{"path":"Guide.md"}""")
                val toolCreate = mockToolCallFrame("call-create", "create_note", """{"path":"Todo.md","content":"# Todo"}""")
                AgentRuntimeSource.installMock(
                    JSONArray()
                        .put(JSONObject().put("body", toolRead))
                        .put(JSONObject().put("body", toolCreate))
                        .put(JSONObject().put("body", mockTextFrame("Ready to apply.")))
                        .toString(),
                )
                waitText(R.string.workspace_agent).click()
                waitDesc(R.string.agent_input)
                activity.onActivity { it.viewModel.agentSession.setDraft("Organize Guide and create Todo.md") }
                await(activity) { viewModel.agentSession.state.value.draft.isNotEmpty() }
                clickDesc(R.string.agent_send)
                await(activity) {
                    viewModel.agentSession.state.value.conversation.items
                        .filterIsInstance<io.github.groundgrounder.hortus.agent.AgentMessage.Assistant>()
                        .any { it.approvals.any { a -> a.disposition == null } }
                }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(300)
                // Expand process disclosure so screenshot shows structured tool cards.
                val stepsLabel = context.getString(R.string.agent_trace, 2)
                val toggle = checkNotNull(device.wait(Until.findObject(By.text(stepsLabel)), 5_000)) {
                    "Missing process disclosure: $stepsLabel"
                }
                toggle.click()
                instrumentation.waitForIdleSync()
                SystemClock.sleep(350)
                // Ensure raw JSON is NOT shown anywhere in default structured view.
                assertNull(device.findObject(By.textContains("{\"path\":")))
                assertNotNull(device.wait(Until.findObject(By.text(context.getString(R.string.agent_tool_read_note))), 5_000))
                assertNotNull(device.wait(Until.findObject(By.text(context.getString(R.string.agent_approval_create_note))), 5_000))
                capture("phone-agent-light")

                activity.onActivity { it.viewModel.agentSession.stop() }
                assertTrue(vault.exists())
            } finally {
                AgentRuntimeSource.clearMock()
                clearClipboard(activity)
                deleteTempProfile(services, profileId)
            }
        }

        // Capture Home screen with friendly path formatting.
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val demoVault = File(documents, "and160h-home-${System.nanoTime()}").apply { mkdirs() }
        try {
            File(demoVault, "Guide.md").writeText(sampleGuide)
            val services = HortusServices.get(context)
            runBlocking {
                services.settingsRepository.saveReaderState(demoVault.absolutePath, "Guide.md")
            }
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            ActivityScenario.launch<MainActivity>(intent).use { scenario ->
                scenario.join { viewModel.setThemeMode(ThemeMode.LIGHT) }
                waitText(R.string.home_recent_folders)
                instrumentation.waitForIdleSync()
                SystemClock.sleep(350)
                val friendlyPrefix = context.getString(R.string.home_internal_storage)
                assertNotNull(
                    "Expected friendly storage path prefix",
                    device.wait(Until.findObject(By.textContains(friendlyPrefix)), 5_000),
                )
                assertNull(
                    "Raw /storage/emulated/0 must not leak on Home screen",
                    device.findObject(By.textContains("/storage/emulated/0")),
                )
                capture("phone-home-light")
            }
        } finally {
            demoVault.deleteRecursively()
        }
    }

    private fun mockToolCallFrame(id: String, name: String, argsJson: String): String {
        val fn = JSONObject().put("name", name).put("arguments", argsJson)
        val call = JSONObject().put("index", 0).put("id", id).put("type", "function").put("function", fn)
        val delta = JSONObject().put("tool_calls", JSONArray().put(call))
        val choice = JSONObject().put("delta", delta).put("finish_reason", "tool_calls")
        val frame = JSONObject().put("model", "mock").put("choices", JSONArray().put(choice))
        return "data: $frame\n\ndata: [DONE]\n\n"
    }

    private fun mockTextFrame(text: String): String {
        val delta = JSONObject().put("content", text)
        val choice = JSONObject().put("delta", delta).put("finish_reason", "stop")
        val frame = JSONObject().put("model", "mock").put("choices", JSONArray().put(choice))
        return "data: $frame\n\ndata: [DONE]\n\n"
    }

    private fun installTempProfile(services: HortusServices): String = runBlocking {
        val loaded = services.agentProfiles.reload()
        val profile = ApiAgentProfileInfo(
            "agent-and160h-test",
            "Demo API",
            ApiProviderFormat.OPEN_AI,
            "https://example.invalid/v1",
            "demo-model",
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

    private fun deleteTempProfile(services: HortusServices, profileId: String) = runBlocking {
        val loaded = services.agentProfiles.reload()
        if (loaded.profiles.any { it.id == profileId }) {
            services.agentProfiles.delete(profileId, checkNotNull(loaded.digest))
        }
    }

    private fun waitForCodeCopyButton() = run {
        val desc = context.getString(R.string.settings_copy_link)
        val cx = device.displayWidth / 2
        val startY = (device.displayHeight * 0.72f).toInt()
        val endY = (device.displayHeight * 0.25f).toInt()
        var found = device.wait(Until.findObject(By.desc(desc)), 2_500)
        var attempts = 0
        while (found == null && attempts < 4) {
            device.swipe(cx, startY, cx, endY, 16)
            instrumentation.waitForIdleSync()
            found = device.wait(Until.findObject(By.desc(desc)), 2_000)
            attempts++
        }
        assertNotNull("Expected reading-mode code block copy button on screen", found)
        checkNotNull(found)
    }

    private fun scrollReaderToTop() {
        val cx = device.displayWidth / 2
        val startY = (device.displayHeight * 0.30f).toInt()
        val endY = (device.displayHeight * 0.80f).toInt()
        repeat(2) {
            device.swipe(cx, startY, cx, endY, 14)
        }
        instrumentation.waitForIdleSync()
        SystemClock.sleep(250)
    }

    private fun awaitClipboardEquals(activity: ActivityScenario<MainActivity>, expected: String) {
        val deadline = SystemClock.elapsedRealtime() + 6_000
        var last: String? = null
        while (SystemClock.elapsedRealtime() < deadline) {
            last = activity.read {
                getSystemService(ClipboardManager::class.java)
                    ?.primaryClip?.getItemAt(0)?.coerceToText(this)?.toString()
            }
            if (last == expected) return
            SystemClock.sleep(80)
        }
        assertEquals("Clipboard content mismatch after clicking code block copy button", expected, last)
    }

    private fun clearClipboard(activity: ActivityScenario<MainActivity>) {
        activity.onActivity {
            it.getSystemService(ClipboardManager::class.java)
                ?.setPrimaryClip(ClipData.newPlainText("", ""))
        }
    }

    private fun waitDesc(resId: Int) = checkNotNull(
        device.wait(Until.findObject(By.desc(context.getString(resId))), 6_000),
    ) { "Missing desc=${context.getString(resId)}" }

    private fun waitText(resId: Int) = checkNotNull(
        device.wait(Until.findObject(By.text(context.getString(resId))), 6_000),
    ) { "Missing text=${context.getString(resId)}" }

    private fun clickDesc(resId: Int) = waitDesc(resId).click()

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
        val vault = File(documents, "and160h-test-${System.nanoTime()}").apply { mkdirs() }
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
        val folder = File(context.filesDir, "and160h-evidence").apply { mkdirs() }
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
            "active=${viewModel.editState.value.active}, busy=${viewModel.agentSession.state.value.busy}, note=${viewModel.readerState.value.content?.path}"
        }
        fail("Did not reach expected state within timeout ($state)")
    }

    private fun ActivityScenario<MainActivity>.join(action: MainActivity.() -> Job?) {
        val job = read(action)
        runBlocking { withTimeout(15_000) { checkNotNull(job).join() } }
        instrumentation.waitForIdleSync()
    }

    private fun <T> ActivityScenario<MainActivity>.read(block: MainActivity.() -> T): T {
        val out = AtomicReference<T>()
        onActivity { out.set(it.block()) }
        return out.get()
    }
}
