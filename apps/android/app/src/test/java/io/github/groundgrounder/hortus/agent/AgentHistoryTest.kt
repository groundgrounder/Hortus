// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.ApiAgentEventInfo
import io.github.groundgrounder.hortus.core.ApiHistoryMessageInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentHistoryTest {
    @Test
    fun transcriptRoundTripRestoresConversationAndApiMessages() {
        val original = AgentConversation()
            .send("Summarize Roadmap.md", notePath = "Roadmap.md")
            .update(ApiAgentEventInfo.ThoughtDelta(1u, "Reading note"))
            .update(ApiAgentEventInfo.ToolUpdated(1u, 1u, "read_note", "read_note", "pending", listOf("path=Roadmap.md")))
            .update(ApiAgentEventInfo.ToolUpdated(1u, 1u, null, null, "completed", listOf("ok")))
            .update(ApiAgentEventInfo.TextDelta(1u, "Done summarizing."))
            .update(ApiAgentEventInfo.TurnFinished(1u, "completed"))
            .send("   ")
            .update(ApiAgentEventInfo.ToolUpdated(2u, 2u, "write_note", "write_note", "completed", listOf("saved")))
            .update(ApiAgentEventInfo.TurnFinished(2u, "completed"))

        val decoded = decodeAgentTranscript(original.transcript())
        assertFalse(decoded.corrupt)
        assertFalse(decoded.truncated)
        assertEquals(4, decoded.conversation.items.size)
        val firstUser = decoded.conversation.items[0] as AgentMessage.User
        assertEquals("Roadmap.md", firstUser.notePath)
        val firstAssistant = decoded.conversation.items[1] as AgentMessage.Assistant
        assertEquals("Done summarizing.", firstAssistant.text)
        assertEquals(2, firstAssistant.steps.size)
        assertEquals(AgentStep.Thought("Reading note"), firstAssistant.steps[0])
        val tool = firstAssistant.steps[1] as AgentStep.Tool
        assertEquals("read_note", tool.kind)
        assertEquals("read_note", tool.title)
        assertEquals("completed", tool.status)
        assertEquals("ok", tool.output)
        assertEquals("path=Roadmap.md", tool.inputSummary)

        val secondAssistant = decoded.conversation.items[3] as AgentMessage.Assistant
        assertEquals("", secondAssistant.text)
        assertEquals(1, secondAssistant.steps.size)

        assertEquals(
            listOf(
                ApiHistoryMessageInfo.User("Summarize Roadmap.md"),
                ApiHistoryMessageInfo.Assistant("Done summarizing."),
            ),
            decoded.apiMessages,
        )
    }

    @Test
    fun transcriptDecodesSwiftCodableAndTruncatedFlag() {
        val swiftJson = """
            {
              "version": 1,
              "truncated": true,
              "items": [
                {"user": {"_0": {"text": "Hello"}}},
                {"traceGroup": {"_0": {"steps": [
                  {"thought": {"_0": {"text": "Thinking"}}},
                  {"tool": {"_0": {"title": "search", "status": "completed", "output": "found"}}}
                ]}}},
                {"assistant": {"_0": {"text": "World"}}}
              ]
            }
        """.trimIndent()
        val decoded = decodeAgentTranscript(swiftJson)
        assertFalse(decoded.corrupt)
        assertTrue(decoded.truncated)
        assertEquals(2, decoded.conversation.items.size)
        val reply = decoded.conversation.items[1] as AgentMessage.Assistant
        assertEquals("World", reply.text)
        assertEquals(2, reply.steps.size)
        assertEquals(
            listOf(
                ApiHistoryMessageInfo.User("Hello"),
                ApiHistoryMessageInfo.Assistant("World"),
            ),
            decoded.apiMessages,
        )
    }

    @Test
    fun transcriptHandlesNullBlankCorruptAndTruncatedJsonSafely() {
        for (empty in listOf(null, "", "   ")) {
            val decoded = decodeAgentTranscript(empty)
            assertFalse(decoded.corrupt)
            assertTrue(decoded.conversation.items.isEmpty())
            assertTrue(decoded.apiMessages.isEmpty())
        }
        val corruptSamples = listOf(
            "{",
            "{not valid json}",
            """{"version":1}""",
            """{"items":"wrong"}""",
            """{"items":[{"kind":"user","text":"truncated""",
            """{"items":[42,{"kind":"unknown"},{"kind":"user"}]}""",
        )
        for (sample in corruptSamples) {
            val decoded = decodeAgentTranscript(sample)
            assertTrue("Expected corrupt flag for $sample", decoded.corrupt)
            assertTrue(decoded.conversation.items.isEmpty())
            assertTrue(decoded.apiMessages.isEmpty())
        }
        val partial = decodeAgentTranscript(
            """{"items":[{"kind":"user","text":"Valid"},{"kind":"bad"},{"kind":"assistant","text":"Reply"}]}""",
        )
        assertFalse(partial.corrupt)
        assertEquals(2, partial.apiMessages.size)
    }

    @Test
    fun decimalByteFormattingCoversAllBoundariesWithoutBinaryUnits() {
        val cases = listOf(
            0uL to "0 B",
            1uL to "1 B",
            999uL to "999 B",
            1_000uL to "1.0 KB",
            1_024uL to "1.0 KB",
            1_500uL to "1.5 KB",
            9_949uL to "9.9 KB",
            10_000uL to "10 KB",
            999_499uL to "999 KB",
            999_500uL to "1.0 MB",
            1_000_000uL to "1.0 MB",
            1_500_000uL to "1.5 MB",
            10_000_000uL to "10 MB",
            999_500_000uL to "1.00 GB",
            1_000_000_000uL to "1.00 GB",
            1_250_000_000uL to "1.25 GB",
        )
        for ((bytes, expected) in cases) {
            val formatted = formatDecimalBytes(bytes)
            assertEquals("bytes=$bytes", expected, formatted)
            assertFalse(formatted.contains("KiB"))
            assertFalse(formatted.contains("MiB"))
            assertFalse(formatted.contains("GiB"))
        }
    }

    @Test
    fun historyFiltersAndDeleteResumeGuardsWorkCorrectly() {
        val query = buildHistorySearchQuery(
            vault = "/notes",
            query = "quartz",
            stateFilter = AgentHistoryStateFilter.FAILED,
            protocolFilter = AgentHistoryProtocolFilter.ANTHROPIC,
        )
        assertEquals("/notes", query.vault)
        assertEquals("quartz", query.query)
        assertEquals("anthropic", query.adapter)
        assertEquals(listOf("failed", "cancelled"), query.states)
        assertFalse(query.onlyRecoverable)
        assertTrue(hasActiveHistoryFilters("quartz", AgentHistoryStateFilter.ALL, AgentHistoryProtocolFilter.ALL))
        assertTrue(hasActiveHistoryFilters("", AgentHistoryStateFilter.RECOVERABLE, AgentHistoryProtocolFilter.ALL))
        assertTrue(hasActiveHistoryFilters("", AgentHistoryStateFilter.ALL, AgentHistoryProtocolFilter.OPENAI))
        assertFalse(hasActiveHistoryFilters("  ", AgentHistoryStateFilter.ALL, AgentHistoryProtocolFilter.ALL))
        assertTrue(AgentHistoryStateFilter.RECOVERABLE.onlyRecoverable)
        assertEquals(listOf("running", "preparing", "ready"), AgentHistoryStateFilter.RUNNING.queryStates)
        assertEquals(listOf("exited", "interrupted"), AgentHistoryStateFilter.ENDED.queryStates)

        assertFalse(canDeleteHistoryItem("running", "s1", null))
        assertFalse(canDeleteHistoryItem("preparing", "s1", null))
        assertFalse(canDeleteHistoryItem("exited", "s1", "s1"))
        assertTrue(canDeleteHistoryItem("exited", "s1", "s2"))
        assertTrue(canDeleteHistoryItem("failed", "s1", null))
        assertTrue(canDeleteHistoryItem("cancelled", "s1", null))

        assertTrue(canResumeHistoryItem(hasUsableSnapshot = true, adapter = "openai"))
        assertTrue(canResumeHistoryItem(hasUsableSnapshot = true, adapter = "Anthropic"))
        assertTrue(canResumeHistoryItem(hasUsableSnapshot = true, adapter = null))
        assertFalse(canResumeHistoryItem(hasUsableSnapshot = false, adapter = "openai"))
        assertFalse(canResumeHistoryItem(hasUsableSnapshot = true, adapter = "codex"))
        assertFalse(canResumeHistoryItem(hasUsableSnapshot = true, adapter = "acp"))

        assertEquals(listOf("s1"), activeCleanupExcludeIds("s1", activeBusy = true))
        assertEquals(emptyList<String>(), activeCleanupExcludeIds("s1", activeBusy = false))
        assertNull(AgentHistoryProtocolFilter.ALL.adapter)
        assertEquals("OpenAI", adapterDisplayName("openai"))
        assertEquals("Anthropic", adapterDisplayName("ANTHROPIC"))

        val now = 10_000_000L
        assertEquals(RelativeTimeDisplay(RelativeTimeKind.JUST_NOW), computeRelativeTime(now - 30_000L, now))
        assertEquals(RelativeTimeDisplay(RelativeTimeKind.MINUTES, 5L), computeRelativeTime(now - 300_000L, now))
        assertEquals(RelativeTimeDisplay(RelativeTimeKind.HOURS, 2L), computeRelativeTime(now - 7_200_000L, now))
        assertEquals(RelativeTimeDisplay(RelativeTimeKind.DAYS, 3L), computeRelativeTime(now - 259_200_000L, now))

        val errorCodes = listOf(
            "history.invalid_title",
            "history.session_active",
            "history.session_missing",
            "history.incomplete_session",
            "history.snapshot_corrupt",
            "history.invalid_transcript",
            "history.transcript_too_large",
        )
        val labels = errorCodes.map(::historyErrorLabel)
        assertEquals(errorCodes.size, labels.distinct().size)
        assertEquals(R.string.history_error_session_active, agentErrorLabel("history.session_active"))
        assertEquals(R.string.agent_no_profiles, agentErrorLabel("agent.no_profiles"))
        assertTrue(isHistoryCancellation("history.cancelled"))
    }
}
