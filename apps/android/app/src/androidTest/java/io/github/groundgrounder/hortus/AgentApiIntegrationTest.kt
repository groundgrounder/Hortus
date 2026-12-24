// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.os.Environment
import android.os.SystemClock
import android.system.Os
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import io.github.groundgrounder.hortus.agent.AgentKeyChange
import io.github.groundgrounder.hortus.agent.AgentMessage
import io.github.groundgrounder.hortus.agent.AgentRuntimeSource
import io.github.groundgrounder.hortus.agent.AgentStep
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.CoreEnvironment
import io.github.groundgrounder.hortus.core.settings.ConfigJson
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AgentApiIntegrationTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val services = HortusServices.get(context)
    private val device = UiDevice.getInstance(instrumentation)
    private val capture = InstrumentationRegistry.getArguments().getString("agentScreenshots") == "true"
    private val sampleKey = "instrumentation-credential-value"

    @Test
    fun settingsEncryptKeyShareModelsAndProbeStreaming() = withVault { _, activity ->
        AgentRuntimeSource.installMock(
            script(reply(JSONObject().put("data", JSONArray().put(JSONObject().put("id", "offline-model"))).toString())),
            script(reply(stream(text = "OK"))),
        )
        activity.onActivity { it.viewModel.openAgentSettings() }
        node(R.string.agent_add_api).click()
        field(R.string.agent_name, "Offline provider")
        field(R.string.agent_base_url, "https://example.invalid/v1")
        field(R.string.agent_api_key, sampleKey)
        field(R.string.agent_model, "offline-model")
        node(R.string.agent_fetch_models).click()
        find(By.text(context.getString(R.string.agent_models_loaded, 1)))
        node(R.string.agent_test_connection).click()
        find(By.textContains("mock-confirmed"))
        screenshot("agent-settings")
        node(R.string.agent_save_profile).click()
        await {
            services.agentProfiles.state.value.profiles.any { it.name == "Offline provider" }
        }
        val profile = services.agentProfiles.state.value.profiles.first { it.name == "Offline provider" }
        try {
            val encrypted = File(CoreEnvironment.configDir, "api-keys.enc")
            assertTrue(encrypted.isFile)
            assertEquals(384, Os.stat(encrypted.path).st_mode and 511)
            assertFalse(encrypted.readText(Charsets.ISO_8859_1).contains(sampleKey))
            assertFalse(File(CoreEnvironment.configDir, "config.toml").readText().contains(sampleKey))
            assertEquals(sampleKey, services.agentProfiles.secrets.get(profile.id))
            assertEquals(listOf("offline-model"), services.agentProfiles.models.get("OPEN_AI|https://example.invalid/v1"))
        } finally {
            removeProfile(profile.id)
        }
    }

    @Test
    fun chatApprovesWritesRefreshesNotesAndPersistsTranscript() = withVault { vault, activity ->
        val id = installProfile()
        try {
            AgentRuntimeSource.installMock(script(
                reply(stream(thought = "Checking the folder") + tool("1", "create_note", "Created.md", "new body")),
                reply(tool("2", "write_note", "Anchor.md", "# Updated by Agent")),
                reply(stream(text = "## Mock reply\n\nThe note is **updated**.")),
                reply(tool("3", "create_note", "Denied.md", "must not exist")),
                reply(stream(text = "Denied request finished")),
                reply(tool("4", "create_note", "ReadOnly.md", "must not exist")),
                reply(stream(text = "Read-only request finished")),
                reply(stream(text = "Late reply"), delay = 7000),
            ))
            openChat(activity)
            typePrompt(activity, "Update the current note")
            await {
                activity.sample {
                    val state = agentSession.state.value
                    assertNull(state.error, state.error)
                    state.conversation.items.isNotEmpty()
                }
            }
            node(R.string.agent_allow).click()
            node(R.string.agent_allow_session).click()
            await {
                activity.sample {
                    !agentSession.state.value.busy && readerState.value.tree.any { it.path == "Created.md" } &&
                        readerState.value.content?.sourceText == "# Updated by Agent"
                }
            }
            assertEquals("new body", File(vault, "Created.md").readText())
            val session = runBlocking { services.withWorkspace { it.listAgentSessions(vault.path).single() } }
            assertEquals("running", session.state)
            assertTrue(session.usable)
            assertEquals("# Original", File(session.snapshotPath, "Anchor.md").readText())
            val transcript = runBlocking { services.withWorkspace { it.loadAgentTranscript(session.id) } }
            assertNotNull(transcript)
            val json = ConfigJson.read(checkNotNull(transcript))
            assertEquals(1.0, json["version"])
            assertTrue(transcript.contains("trace_group"))
            assertTrue(transcript.contains("Mock reply"))
            assertFalse(transcript.contains(sampleKey))
            assertTrue(File(CoreEnvironment.dataDir, "agent-sessions/${session.id}/transcript.json").isFile)

            val trace = find(By.textContains(context.getString(R.string.agent_trace, 3)))
            assertFalse(device.hasObject(By.text("Checking the folder")))
            trace.click()
            find(By.text("Checking the folder"))
            trace.click()
            find(By.text("Mock reply"))
            val tablet = activity.sample { tabletLayout }
            screenshot(if (tablet) "agent-tablet-light" else "agent-phone")
            if (tablet) {
                runBlocking { activity.sample { setThemeMode(ThemeMode.DARK) }.join() }
                if (capture) {
                    await {
                        val bitmap = instrumentation.uiAutomation.takeScreenshot() ?: return@await false
                        try {
                            val pixel = bitmap.getPixel(bitmap.width / 2, bitmap.height / 2)
                            android.graphics.Color.red(pixel) < 80
                        } finally {
                            bitmap.recycle()
                        }
                    }
                    screenshot("agent-tablet-dark")
                }
            }

            typePrompt(activity, "Deny the next change")
            node(R.string.agent_deny).click()
            await { activity.sample { !agentSession.state.value.busy } }
            assertFalse(File(vault, "Denied.md").exists())
            assertEquals("denied", activity.sample { latestReply().approvals.single().disposition })

            node(R.string.agent_permission, description = true).click()
            node(R.string.agent_read_only).click()
            typePrompt(activity, "Try this in read-only mode")
            await { activity.sample { !agentSession.state.value.busy && latestReply().text.contains("Read-only") } }
            assertFalse(File(vault, "ReadOnly.md").exists())
            val blocked = activity.sample { latestReply().steps.filterIsInstance<AgentStep.Tool>().single() }
            assertEquals("tool.read_only", blocked.output)

            typePrompt(activity, "Stop this reply")
            await { activity.sample { agentSession.state.value.busy && latestReply().text.isEmpty() } }
            node(R.string.agent_stop, description = true).click()
            await { activity.sample { !agentSession.state.value.busy } }
            node(R.string.agent_new_session, description = true).click()
            await {
                runBlocking { services.withWorkspace { it.listAgentSessions(vault.path).single().state } } == "cancelled"
            }

            AgentRuntimeSource.installMock()
            activity.onActivity {
                it.viewModel.agentSession.setDraft("Snapshot must fail")
                it.viewModel.agentSession.send(File(vault, "missing").path, null)
            }
            await { activity.sample { agentSession.state.value.error == "agent.snapshot_failed" } }
            assertTrue(activity.sample { agentSession.state.value.conversation.items.isEmpty() })
        } finally {
            removeProfile(id)
        }
    }

    @Test
    fun externalRefreshClampsSelectionOnShorterNote() = withVault { vault, activity ->
        activity.onActivity { it.viewModel.startEditing() }
        await { activity.sample { editState.value.active } }
        activity.onActivity {
            val vm = it.viewModel
            val text = vm.editState.value.field.text
            vm.updateEditText(TextFieldValue(text, TextRange(text.length, text.length - 1)))
        }
        File(vault, "Anchor.md").writeText("x")
        activity.onActivity { it.viewModel.refresh() }
        await { activity.sample { editState.value.field.text == "x" } }
        assertEquals(TextRange(1), activity.sample { editState.value.field.selection })
    }

    private fun installProfile(): String = runBlocking {
        val loaded = services.agentProfiles.reload()
        val profile = ApiAgentProfileInfo(
            "agent-integration-test", "Offline agent", ApiProviderFormat.OPEN_AI,
            "https://example.invalid/v1", "offline-model", null, null, null, null, null, null, null,
        )
        services.agentProfiles.save(profile, checkNotNull(loaded.digest), AgentKeyChange.REPLACE, sampleKey)
        services.agentProfiles.setDefault(profile.id, checkNotNull(services.agentProfiles.state.value.digest))
        profile.id
    }

    private fun removeProfile(id: String) = runBlocking {
        val loaded = services.agentProfiles.reload()
        if (loaded.profiles.any { it.id == id }) services.agentProfiles.delete(id, checkNotNull(loaded.digest))
    }

    private fun openChat(activity: ActivityScenario<MainActivity>) {
        if (activity.sample { tabletLayout }) {
            activity.onActivity { it.viewModel.activateTool(SidebarSide.RIGHT, WorkspaceTool.AGENT) }
        } else {
            node(R.string.workspace_agent).click()
        }
        node(R.string.agent_input, description = true)
    }

    private val ReaderViewModel.tabletLayout: Boolean
        get() = context.resources.configuration.screenWidthDp >= 600

    private fun typePrompt(activity: ActivityScenario<MainActivity>, text: String) {
        activity.onActivity { it.viewModel.agentSession.setDraft(text) }
        node(R.string.agent_send, description = true).click()
    }

    private fun ReaderViewModel.latestReply() =
        agentSession.state.value.conversation.items.last() as AgentMessage.Assistant

    private fun field(id: Int, value: String) {
        val name = context.getString(id)
        val descSelector = By.clazz("android.widget.EditText").desc(name)
        val editable = device.wait(Until.findObject(descSelector), 1500)
            ?: run {
                val label = node(id)
                val bounds = label.visibleBounds
                device.findObject(descSelector)
                    ?: device.findObjects(By.clazz("android.widget.EditText"))
                        .firstOrNull { it.visibleBounds.contains(bounds.centerX(), bounds.centerY()) }
                    ?: device.findObjects(By.clazz("android.widget.EditText"))
                        .filter {
                            val box = it.visibleBounds
                            box.top >= bounds.top && box.left <= bounds.right && box.right >= bounds.left
                        }
                        .minByOrNull { it.visibleBounds.top - bounds.bottom }
                    ?: find(descSelector)
            }
        editable.text = value
        device.waitForIdle()
    }

    private fun node(res: Int, description: Boolean = false): UiObject2 =
        find(context.getString(res).let { if (description) By.desc(it) else By.text(it) })

    private fun find(selector: BySelector): UiObject2 {
        device.wait(Until.findObject(selector), 2500)?.let { return it }
        val display = device.displayHeight
        val column = device.displayWidth / 2
        repeat(4) {
            device.swipe(column, display * 2 / 3, column, display / 2, 28)
            device.wait(Until.findObject(selector), 750)?.let { return it }
        }
        repeat(6) {
            device.swipe(column, display / 3, column, display * 2 / 3, 28)
            device.wait(Until.findObject(selector), 750)?.let { return it }
        }
        error("Missing UI element $selector")
    }

    private fun screenshot(name: String) {
        if (capture) assertTrue(device.takeScreenshot(File(context.filesDir, "$name.png")))
    }

    private fun withVault(test: (File, ActivityScenario<MainActivity>) -> Unit) {
        android.os.ParcelFileDescriptor.AutoCloseInputStream(
            instrumentation.uiAutomation.executeShellCommand("appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow"),
        ).use { it.readBytes() }
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "agent-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            File(vault, "Anchor.md").writeText("# Original")
            File(vault, "AGENTS.md").writeText("Keep the conversation focused on the notes.")
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                putExtra(LaunchExtras.EXTRA_OPEN_VAULT, vault.path)
                putExtra(LaunchExtras.EXTRA_OPEN_NOTE, "Anchor.md")
            }
            ActivityScenario.launch<MainActivity>(intent).use { activity ->
                await { activity.sample { readerState.value.content?.path == "Anchor.md" } }
                runBlocking { activity.sample { setThemeMode(ThemeMode.LIGHT) }.join() }
                activity.onActivity { it.viewModel.resetWorkspace() }
                test(vault, activity)
            }
        } finally {
            AgentRuntimeSource.clearMock()
            vault.deleteRecursively()
        }
    }

    private fun await(condition: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + 15000
        while (SystemClock.elapsedRealtime() < end) {
            if (condition()) return
            Thread.sleep(45)
        }
        fail("Expected Agent state was not reached")
    }

    private fun <T> ActivityScenario<MainActivity>.sample(block: ReaderViewModel.() -> T): T {
        val result = AtomicReference<T>()
        onActivity { result.set(it.viewModel.block()) }
        return result.get()
    }

    private fun reply(body: String, delay: Long = 0) =
        JSONObject().put("body", body).put("delay_ms", delay)

    private fun script(vararg replies: JSONObject) = JSONArray(replies.toList()).toString()

    private fun stream(text: String? = null, thought: String? = null): String {
        val delta = JSONObject().apply {
            text?.let { put("content", it) }
            thought?.let { put("reasoning_content", it) }
        }
        return event(delta, if (text == null) JSONObject.NULL else "stop") +
            if (text == null) "" else "data: [DONE]\n\n"
    }

    private fun tool(id: String, name: String, path: String, content: String): String {
        val arguments = JSONObject().put("path", path).put("content", content)
        val function = JSONObject().put("name", name).put("arguments", arguments.toString())
        val tool = JSONObject().put("index", 0).put("id", id).put("function", function)
        return event(JSONObject().put("tool_calls", JSONArray().put(tool)), "tool_calls") + "data: [DONE]\n\n"
    }

    private fun event(delta: JSONObject, finish: Any): String {
        val choice = JSONObject().put("delta", delta).put("finish_reason", finish)
        val frame = JSONObject().put("model", "mock-confirmed").put("choices", JSONArray().put(choice))
        return "data: $frame\n\n"
    }
}
