// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import android.content.Intent
import android.os.Environment
import android.os.SystemClock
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
import io.github.groundgrounder.hortus.agent.formatDecimalBytes
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.CoreEnvironment
import io.github.groundgrounder.hortus.core.ReviewCancellation
import io.github.groundgrounder.hortus.core.settings.ConfigJson
import io.github.groundgrounder.hortus.core.settings.LaunchExtras
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.runBlocking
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
class AgentHistoryAndChangesTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val services = HortusServices.get(context)
    private val device = UiDevice.getInstance(instrumentation)
    private val capture = InstrumentationRegistry.getArguments().getString("wave4Screenshots") == "true"
    private val captureFontScale = InstrumentationRegistry.getArguments().getString("captureFontScale") == "true"
    private val sampleKey = "offline-wave4-test-key"

    @Test
    fun historySearchFilterRenameDeleteCleanupAndResumeFlow() = withSharedVault { vault, activity ->
        val openAiId = installProfile("w4-openai", "Offline OpenAI", ApiProviderFormat.OPEN_AI)
        val anthropicId = installProfile("w4-anthropic", "Offline Anthropic", ApiProviderFormat.ANTHROPIC)
        val createdIds = mutableListOf<String>()
        try {
            val s1 = seedSession(
                vault = vault,
                adapter = "openai",
                profileId = openAiId,
                title = "Roadmap review",
                state = "exited",
                userText = "Check our roadmap",
                assistantText = "Found quartz-compass milestone details.",
            )
            val s2 = seedSession(
                vault = vault,
                adapter = "anthropic",
                profileId = anthropicId,
                title = "Schema check",
                state = "exited",
                userText = "Inspect schema",
                assistantText = "Verified amber-lantern tables.",
            )
            val s3 = seedSession(
                vault = vault,
                adapter = "openai",
                profileId = openAiId,
                title = "Failed draft",
                state = "failed",
                userText = "Draft note",
                assistantText = "Stopped at cobalt-ridge error.",
            )
            val s4 = seedSession(
                vault = vault,
                adapter = "openai",
                profileId = openAiId,
                title = "Active background",
                state = "running",
                userText = "Ongoing work",
                assistantText = "Still processing notes.",
            )
            val s5 = seedSession(
                vault = vault,
                adapter = "openai",
                profileId = openAiId,
                title = "Interrupted snapshot",
                state = "interrupted",
                userText = "Paused work",
                assistantText = "Interrupted before finish.",
            )
            createdIds.addAll(listOf(s1, s2, s3, s4, s5))

            val tablet = activity.sample { tabletLayout }
            openChat(activity)
            node(R.string.agent_history, description = true).click()
            find(By.text(context.getString(R.string.agent_history_title)))
            await {
                activity.sample { agentSession.history.state.value.items.size == 5 }
            }
            device.waitForIdle()

            // Verify decimal units only (no KiB/MiB).
            val s1Item = activity.sample { agentSession.history.state.value.items.first { it.detail.base.id == s1 } }
            val formattedSize = formatDecimalBytes(s1Item.diskBytes)
            assertFalse(formattedSize.contains("KiB") || formattedSize.contains("MiB"))

            // 1) Search title (brings S1 into top slot regardless of screen height).
            setHistoryQuery(activity, "Roadmap")
            await({ "search Roadmap failed: items=${activity.sample { agentSession.history.state.value.items.map { it.detail.title to it.matchedInTitle } }} query=${activity.sample { agentSession.history.state.value.query }} err=${activity.sample { agentSession.history.state.value.errorCode }}" }) {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s1 && items.single().matchedInTitle
                }
            }
            find(By.text(formattedSize))

            // 2) Search body + verify snippet.
            setHistoryQuery(activity, "quartz-compass")
            await({ "search body failed: items=${activity.sample { agentSession.history.state.value.items.map { it.detail.title to it.matchedSnippet } }} query=${activity.sample { agentSession.history.state.value.query }}" }) {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s1 &&
                        items.single().matchedSnippet?.contains("quartz-compass") == true
                }
            }
            find(By.textContains("quartz-compass"))
            if (tablet) {
                screenshot("tablet-history-search-filter")
            }

            // Clear search.
            node(R.string.search_clear, description = true).click()
            await { activity.sample { agentSession.history.state.value.items.size == 5 } }

            // 3) Status filter (Failed) & Protocol filter (Anthropic).
            node(R.string.agent_history_filter_status, description = true).click()
            find(By.text(context.getString(R.string.agent_history_state_failed))).click()
            await {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s3
                }
            }
            node(R.string.agent_history_filter_status, description = true).click()
            find(By.text(context.getString(R.string.agent_history_filter_all))).click()
            await { activity.sample { agentSession.history.state.value.items.size == 5 } }

            node(R.string.agent_history_filter_protocol, description = true).click()
            find(By.text(context.getString(R.string.agent_history_protocol_anthropic))).click()
            await {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s2
                }
            }
            node(R.string.agent_history_filter_protocol, description = true).click()
            find(By.text(context.getString(R.string.agent_history_protocol_all))).click()
            await { activity.sample { agentSession.history.state.value.items.size == 5 } }

            // 4) Rename S2 with empty validation check.
            val s2Target = activity.sample { agentSession.history.state.value.items.first { it.detail.base.id == s2 } }
            activity.onActivity { it.viewModel.agentSession.history.openRename(s2Target) }
            find(By.text(context.getString(R.string.agent_history_rename_title)))
            val renameInput = device.wait(Until.findObject(By.clazz("android.widget.EditText")), 2500)
                ?: error("Missing rename input")
            renameInput.text = "   "
            find(By.text(context.getString(R.string.agent_history_save))).click()
            find(By.text(context.getString(R.string.history_error_invalid_title)))
            renameInput.text = "Renamed Anthropic"
            find(By.text(context.getString(R.string.agent_history_save))).click()
            await {
                activity.sample {
                    agentSession.history.state.value.items.firstOrNull { it.detail.base.id == s2 }?.detail?.title ==
                        "Renamed Anthropic"
                }
            }

            // 5) Verify running session cannot be deleted (filter to Running so row is guaranteed visible).
            node(R.string.agent_history_filter_status, description = true).click()
            find(By.text(context.getString(R.string.agent_history_state_running))).click()
            await {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s4
                }
            }
            find(By.text(context.getString(R.string.agent_history_active_no_delete)))
            val s4Target = activity.sample { agentSession.history.state.value.items.first { it.detail.base.id == s4 } }
            activity.onActivity { it.viewModel.agentSession.history.requestDelete(s4Target) }
            await {
                activity.sample {
                    agentSession.history.state.value.deleteTarget == null &&
                        agentSession.history.state.value.errorCode == "history.session_active"
                }
            }
            node(R.string.agent_history_filter_status, description = true).click()
            find(By.text(context.getString(R.string.agent_history_filter_all))).click()
            await { activity.sample { agentSession.history.state.value.items.size == 5 } }

            // 6) Single delete with snapshot secondary confirmation (S5 interrupted has usable snapshot).
            val s5Target = activity.sample { agentSession.history.state.value.items.first { it.detail.base.id == s5 } }
            assertTrue("Expected interrupted session S5 to have usable snapshot", s5Target.hasUsableSnapshot)
            activity.onActivity { it.viewModel.agentSession.history.requestDelete(s5Target) }
            find(By.text(context.getString(R.string.agent_history_delete_title)))
            val deleteWarnText = device.wait(
                Until.findObject(By.textContains(formatDecimalBytes(s5Target.diskBytes))),
                2500,
            )
            assertNotNull("Expected snapshot delete confirmation to show decimal freed size", deleteWarnText)
            device.findObjects(By.text(context.getString(R.string.agent_history_delete)))
                .last().click()
            await {
                activity.sample {
                    agentSession.history.state.value.items.none { it.detail.base.id == s5 }
                }
            }
            assertFalse(File(CoreEnvironment.dataDir, "agent-sessions/$s5").exists())

            // 7) Resume S1 via UI button, verify restored transcript, and send follow-up turn on same session ID.
            AgentRuntimeSource.installMock(
                script(reply(stream(text = "Follow-up confirmed"))),
            )
            setHistoryQuery(activity, "Roadmap")
            await {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s1
                }
            }
            find(By.text(context.getString(R.string.agent_history_resume))).click()
            await {
                activity.sample {
                    agentSession.state.value.activeSessionId == s1 &&
                        agentSession.state.value.conversation.items.size == 2
                }
            }
            assertEquals(
                "Found quartz-compass milestone details.",
                (activity.sample { agentSession.state.value.conversation.items[1] } as AgentMessage.Assistant).text,
            )
            activity.onActivity { it.viewModel.agentSession.setDraft("Continue quartz plan") }
            node(R.string.agent_send, description = true).click()
            await {
                activity.sample {
                    !agentSession.state.value.busy &&
                        agentSession.state.value.conversation.items.size == 4 &&
                        (agentSession.state.value.conversation.items.last() as AgentMessage.Assistant).text ==
                        "Follow-up confirmed"
                }
            }
            assertEquals(s1, activity.sample { agentSession.state.value.activeSessionId })
            val mergedTranscript = runBlocking { services.withWorkspace { it.loadAgentTranscript(s1) } }
            assertNotNull(mergedTranscript)
            assertTrue(mergedTranscript!!.contains("quartz-compass"))
            assertTrue(mergedTranscript.contains("Follow-up confirmed"))
            val updatedRecord = runBlocking { services.withWorkspace { it.searchAgentHistory(
                io.github.groundgrounder.hortus.core.AgentHistorySearchQueryInfo(vault.path, "Roadmap", null, emptyList(), false, 10u),
                ReviewCancellation(),
            ) } }
            assertEquals("Roadmap review", updatedRecord.single().detail.title)

            // End resumed session S1 so batch cleanup handles both S1 and S2 while skipping running S4.
            activity.onActivity { it.viewModel.agentSession.newSession() }
            await {
                runBlocking { services.withWorkspace { it.listAgentSessions(vault.path).first { s -> s.id == s1 }.state } } == "exited"
            }

            // 8) Batch cleanup ended sessions preview + execute (S1, S2, S3 cleaned; S4 running kept).
            node(R.string.agent_history, description = true).click()
            find(By.text(context.getString(R.string.agent_history_title)))
            if (activity.sample { agentSession.history.state.value.query.isNotEmpty() }) {
                node(R.string.search_clear, description = true).click()
            }
            await { activity.sample { agentSession.history.state.value.items.size == 4 } }
            find(By.text(context.getString(R.string.agent_history_cleanup))).click()
            find(By.text(context.getString(R.string.agent_history_cleanup_title)))
            find(By.text(context.getString(R.string.agent_history_cleanup_action))).click()
            await {
                activity.sample {
                    val items = agentSession.history.state.value.items
                    items.size == 1 && items.single().detail.base.id == s4
                }
            }
            // Empty cleanup preview shows hint instead of dialog.
            find(By.text(context.getString(R.string.agent_history_cleanup))).click()
            find(By.text(context.getString(R.string.agent_history_cleanup_empty)))

            // 9) Settings screenshot with saved profiles (verifies Agent section title style parity).
            if (capture && !tablet && !captureFontScale) {
                activity.onActivity { it.viewModel.openAgentSettings() }
                find(By.text("Offline OpenAI"))
                find(By.text("Offline Anthropic"))
                screenshot("settings-profiles-list")
                activity.onActivity { it.viewModel.closeSettings() }
            }
        } finally {
            runBlocking {
                services.withWorkspace { core ->
                    for (id in createdIds) {
                        runCatching { core.markAgentSession(id, "exited", null) }
                        runCatching { core.deleteAgentSessionChecked(id) }
                    }
                }
            }
            removeProfile(openAiId)
            removeProfile(anthropicId)
        }
    }

    @Test
    fun changesReviewThreeLevelRestoreStaleGuardAndRefresh() = withSharedVault { vault, activity ->
        val originalAnchor = buildString {
            appendLine("# Anchor")
            appendLine("Line two original")
            for (i in 3..17) appendLine("Context line $i")
            appendLine("Line eighteen original")
            appendLine("Tail line")
        }
        val originalKeep = "# Keep\nOriginal keep line\n"
        File(vault, "Anchor.md").writeText(originalAnchor)
        File(vault, "Keep.md").writeText(originalKeep)
        val openAiId = installProfile("w4-changes-openai", "Changes Agent", ApiProviderFormat.OPEN_AI)
        var sessionId: String? = null
        try {
            val reviewCancel = ReviewCancellation()
            val record = runBlocking {
                services.withWorkspace { core ->
                    val created = core.beginAgentSessionWithCancellation(vault.path, reviewCancel)
                    core.bindAgentSessionMeta(created.id, "openai", created.id, openAiId, "Refactor notes")
                    core.markAgentSession(created.id, "running", null)
                    created
                }
            }
            reviewCancel.close()
            sessionId = record.id

            // Simulate Agent edits: two separated hunks in Anchor.md, new Added.md, modified Keep.md.
            val modifiedAnchor = originalAnchor
                .replace("Line two original", "Line two changed")
                .replace("Line eighteen original", "Line eighteen changed")
            File(vault, "Anchor.md").writeText(modifiedAnchor)
            File(vault, "Added.md").writeText("# Added\n\nNew heading\n")
            File(vault, "Keep.md").writeText("# Keep\nModified keep line\n")

            // Refresh tree and open Added.md so rollback deletion sync can be verified.
            activity.onActivity { it.viewModel.start(vault.path, "Added.md") }
            await { activity.sample { readerState.value.content?.path == "Added.md" } }
            val tablet = activity.sample { tabletLayout }

            // While running: read-only review works, restore buttons disabled.
            openChanges(activity, tablet)
            await {
                activity.sample {
                    changesController.state.value.summary?.entries?.size == 3 &&
                        changesController.state.value.sessionActive &&
                        !changesController.state.value.canRestoreAll
                }
            }
            find(By.text(context.getString(R.string.changes_active_readonly)))

            // Mark session exited and refresh.
            runBlocking { services.withWorkspace { it.markAgentSession(record.id, "exited", null) } }
            activity.onActivity { it.viewModel.changesController.refresh() }
            await {
                activity.sample {
                    !changesController.state.value.sessionActive &&
                        changesController.state.value.canRestoreAll
                }
            }

            // Select Anchor.md and verify 2 hunks + on-demand lineStats (Keep.md must NOT be scanned eagerly).
            activity.onActivity { it.viewModel.changesController.selectEntry("Anchor.md") }
            await({
                val s = activity.sample { changesController.state.value }
                "changes detail/stats failed: entry=${s.detail?.entry?.id} hunks=${s.detail?.hunks?.size} stats=${s.lineStats} entries=${s.summary?.entries?.map { "${it.id}:text=${it.text}:ident=${it.contentIdentical}" }} err=${s.errorCode}"
            }) {
                activity.sample {
                    val state = changesController.state.value
                    state.detail?.entry?.id == "Anchor.md" &&
                        state.detail?.hunks?.size == 2 &&
                        state.lineStats.keys.any { it.contains("|Anchor.md|") } &&
                        state.lineStats.keys.none { it.contains("|Keep.md|") }
                }
            }
            device.waitForIdle()
            if (tablet) {
                screenshot("tablet-changes-light")
                runBlocking { activity.sample { setThemeMode(ThemeMode.DARK) }.join() }
                awaitDarkSurface()
                screenshot("tablet-workspace-dark")
                runBlocking { activity.sample { setThemeMode(ThemeMode.LIGHT) }.join() }
            } else if (captureFontScale) {
                screenshot("phone-font-scale-130")
            } else {
                screenshot("phone-changes-sheet")
            }

            // 1) review_stale guard: modify Keep.md on disk after review, try restoring it.
            activity.onActivity { it.viewModel.changesController.selectEntry("Keep.md") }
            await {
                activity.sample {
                    val s = changesController.state.value
                    s.detail?.entry?.id == "Keep.md" && s.lineStats.keys.any { it.contains("|Keep.md|") }
                }
            }
            val keepEntry = activity.sample { changesController.state.value.selectedEntry!! }
            File(vault, "Keep.md").writeText("# Keep\nExternal edit after review\n")
            activity.onActivity { it.viewModel.changesController.requestRestoreEntry(keepEntry) }
            val staleAction = activity.sample { changesController.state.value.pendingRestore!! }
            activity.onActivity { it.viewModel.changesController.confirmRestore(staleAction) }
            await({
                val s = activity.sample { changesController.state.value }
                "stale guard failed: err=${s.errorCode} restoring=${s.restoring} loadingSummary=${s.loadingSummary} feedback=${s.feedback}"
            }) {
                activity.sample { changesController.state.value.errorCode == "history.review_stale" }
            }
            find(By.text(context.getString(R.string.changes_error_stale)))
            // Ensure auto-refresh completed.
            await { activity.sample { !changesController.state.value.loadingSummary } }

            // 2) Level 1: Hunk restore (restore hunk 1 of Anchor.md only).
            activity.onActivity { it.viewModel.changesController.selectEntry("Anchor.md") }
            await {
                activity.sample {
                    changesController.state.value.detail?.entry?.id == "Anchor.md" &&
                        changesController.state.value.detail?.hunks?.size == 2
                }
            }
            val firstHunk = activity.sample { changesController.state.value.detail!!.hunks[0] }
            activity.onActivity { it.viewModel.changesController.requestRestoreHunk(0, firstHunk) }
            val hunkAction = activity.sample { changesController.state.value.pendingRestore!! }
            activity.onActivity { it.viewModel.changesController.confirmRestore(hunkAction) }
            await {
                File(vault, "Anchor.md").readText().contains("Line two original") &&
                    activity.sample { !changesController.state.value.restoring && !changesController.state.value.loadingSummary }
            }
            assertTrue(File(vault, "Anchor.md").readText().contains("Line eighteen changed"))

            // 3) Level 2: Entry restore on Added.md (currently open in tab -> deletes file & closes tab).
            activity.onActivity { it.viewModel.changesController.selectEntry("Added.md") }
            await { activity.sample { changesController.state.value.detail?.entry?.id == "Added.md" } }
            val addedEntry = activity.sample { changesController.state.value.selectedEntry!! }
            activity.onActivity { it.viewModel.changesController.requestRestoreEntry(addedEntry) }
            val entryAction = activity.sample { changesController.state.value.pendingRestore!! }
            activity.onActivity { it.viewModel.changesController.confirmRestore(entryAction) }
            await {
                !File(vault, "Added.md").exists() &&
                    activity.sample {
                        readerState.value.tree.none { it.path == "Added.md" } &&
                            readerState.value.content?.path != "Added.md" &&
                            documentPanes.value.panes.none { "Added.md" in it.tabs } &&
                            !changesController.state.value.restoring
                    }
            }

            // 4) Level 3: Entire session restore (restores remaining Anchor.md hunk 2 and Keep.md).
            await { activity.sample { changesController.state.value.summary?.entries?.size == 2 } }
            activity.onActivity { it.viewModel.changesController.requestRestoreAll() }
            val allAction = activity.sample { changesController.state.value.pendingRestore!! }
            activity.onActivity { it.viewModel.changesController.confirmRestore(allAction) }
            await {
                activity.sample {
                    changesController.state.value.summary?.entries?.isEmpty() == true &&
                        !changesController.state.value.restoring
                }
            }
            assertEquals(originalAnchor, File(vault, "Anchor.md").readText())
            assertEquals(originalKeep, File(vault, "Keep.md").readText())
            find(By.text(context.getString(R.string.workspace_empty_changes)))

            // Confirm zero rollback temp leftovers in vault or parent Documents directory.
            assertTrue(vault.listFiles().orEmpty().none { it.name.startsWith("hortus-rollback-") })
            val docs = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
            assertTrue(docs.listFiles().orEmpty().none { it.name.startsWith("hortus-rollback-") })
        } finally {
            sessionId?.let { id ->
                runBlocking {
                    services.withWorkspace { core ->
                        runCatching { core.markAgentSession(id, "exited", null) }
                        runCatching { core.deleteAgentSessionChecked(id) }
                    }
                }
            }
            removeProfile(openAiId)
        }
    }

    private fun seedSession(
        vault: File,
        adapter: String,
        profileId: String,
        title: String,
        state: String,
        userText: String,
        assistantText: String,
    ): String = runBlocking {
        val cancel = ReviewCancellation()
        try {
            services.withWorkspace { core ->
                val record = core.beginAgentSessionWithCancellation(vault.path, cancel)
                core.bindAgentSessionMeta(record.id, adapter, record.id, profileId, title)
                val transcript = ConfigJson.write(
                    mapOf(
                        "version" to 1,
                        "items" to listOf(
                            mapOf("kind" to "user", "text" to userText),
                            mapOf(
                                "kind" to "trace_group",
                                "steps" to listOf(
                                    mapOf("step_kind" to "thought", "text" to "Inspecting note"),
                                ),
                            ),
                            mapOf("kind" to "assistant", "text" to assistantText),
                        ),
                    ),
                )
                core.saveAgentTranscriptBounded(record.id, transcript)
                core.markAgentSession(record.id, state, null)
                record.id
            }
        } finally {
            cancel.close()
        }
    }

    private fun setHistoryQuery(activity: ActivityScenario<MainActivity>, text: String) {
        val label = context.getString(R.string.agent_history_search)
        val input = device.wait(Until.findObject(By.clazz("android.widget.EditText").desc(label)), 2500)
            ?: device.wait(Until.findObject(By.clazz("android.widget.EditText")), 2500)
            ?: error("Missing history search EditText (label=$label)")
        input.click()
        device.waitForIdle()
        val refocused = device.wait(Until.findObject(By.clazz("android.widget.EditText")), 1500) ?: input
        refocused.text = text
        device.waitForIdle()
        if (activity.sample { agentSession.history.state.value.query } != text) {
            device.executeShellCommand("input text ${text.replace(" ", "%s")}")
            device.waitForIdle()
        }
        if (activity.sample { agentSession.history.state.value.query } != text) {
            fail("Search box did not accept text='$text'; node=${refocused.className} focused=${refocused.isFocused} enabled=${refocused.isEnabled} bounds=${refocused.visibleBounds} actualQuery='${activity.sample { agentSession.history.state.value.query }}'")
        }
        // Dismiss soft keyboard if shown so filtered rows and screenshots aren't covered by IME.
        if (device.executeShellCommand("dumpsys input_method").contains("mInputShown=true")) {
            device.pressBack()
            device.waitForIdle()
        }
    }

    private fun installProfile(id: String, name: String, format: ApiProviderFormat): String = runBlocking {
        val loaded = services.agentProfiles.reload()
        val profile = ApiAgentProfileInfo(
            id, name, format,
            if (format == ApiProviderFormat.OPEN_AI) "https://example.invalid/v1" else "https://anthropic.invalid",
            if (format == ApiProviderFormat.OPEN_AI) "offline-model" else "claude-offline",
            null, null, null, null, null, null, null,
        )
        services.agentProfiles.save(profile, checkNotNull(loaded.digest), AgentKeyChange.REPLACE, sampleKey)
        if (loaded.defaultId == null) {
            services.agentProfiles.setDefault(profile.id, checkNotNull(services.agentProfiles.state.value.digest))
        }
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
        node(R.string.agent_history, description = true)
    }

    private fun openChanges(activity: ActivityScenario<MainActivity>, tablet: Boolean) {
        if (tablet) {
            activity.onActivity { it.viewModel.activateTool(SidebarSide.RIGHT, WorkspaceTool.CHANGES) }
        } else {
            activity.onActivity { it.viewModel.openKnowledge(KnowledgeTab.CHANGES) }
        }
        node(R.string.changes_refresh, description = true)
    }

    private val ReaderViewModel.tabletLayout: Boolean
        get() = context.resources.configuration.screenWidthDp >= 600

    private fun node(res: Int, description: Boolean = false): UiObject2 =
        find(context.getString(res).let { if (description) By.desc(it) else By.text(it) })

    private fun find(selector: BySelector): UiObject2 {
        device.wait(Until.findObject(selector), 4000)?.let { return it }
        val texts = device.findObjects(By.pkg(context.packageName)).mapNotNull { it.text }.distinct().take(40)
        error("Missing UI element $selector; visibleTexts=$texts")
    }

    private fun screenshot(name: String) {
        val shouldSave = if (name == "phone-font-scale-130") captureFontScale else capture
        if (shouldSave) {
            device.waitForIdle()
            SystemClock.sleep(350)
            assertTrue(device.takeScreenshot(File(context.filesDir, "$name.png")))
        }
    }

    private fun awaitDarkSurface() {
        await {
            val bitmap = instrumentation.uiAutomation.takeScreenshot() ?: return@await false
            try {
                val pixel = bitmap.getPixel(bitmap.width / 2, bitmap.height / 2)
                android.graphics.Color.red(pixel) < 80
            } finally {
                bitmap.recycle()
            }
        }
    }

    private fun withSharedVault(test: (File, ActivityScenario<MainActivity>) -> Unit) {
        android.os.ParcelFileDescriptor.AutoCloseInputStream(
            instrumentation.uiAutomation.executeShellCommand(
                "appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow",
            ),
        ).use { it.readBytes() }
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val vault = File(documents, "wave4-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            File(vault, "Anchor.md").writeText("# Original\n\nBody text.")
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

    private fun await(
        message: () -> String = { "Expected Wave 4 state was not reached" },
        condition: () -> Boolean,
    ) {
        val end = SystemClock.elapsedRealtime() + 18_000L
        while (SystemClock.elapsedRealtime() < end) {
            if (condition()) return
            Thread.sleep(50)
        }
        fail(message())
    }

    private fun <T> ActivityScenario<MainActivity>.sample(block: ReaderViewModel.() -> T): T {
        val result = AtomicReference<T>()
        onActivity { result.set(it.viewModel.block()) }
        return result.get()
    }

    private fun reply(body: String, delay: Long = 0) =
        JSONObject().put("body", body).put("delay_ms", delay)

    private fun script(vararg replies: JSONObject) = JSONArray(replies.toList()).toString()

    private fun stream(text: String): String {
        val delta = JSONObject().put("content", text)
        val choice = JSONObject().put("delta", delta).put("finish_reason", "stop")
        val frame = JSONObject().put("model", "mock-confirmed").put("choices", JSONArray().put(choice))
        return "data: $frame\n\ndata: [DONE]\n\n"
    }
}
