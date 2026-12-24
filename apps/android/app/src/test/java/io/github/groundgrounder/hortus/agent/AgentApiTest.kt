// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.core.AgentProxyMode
import io.github.groundgrounder.hortus.core.ApiAgentEventInfo
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.settings.ConfigJson
import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import javax.crypto.KeyGenerator
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class AgentApiTest {
    @get:Rule val temp = TemporaryFolder()

    @Test
    fun encryptedFileRoundTripsWithFreshNonceAndPrivateMode() {
        val file = File(temp.root, "api-keys.enc")
        val master = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        val store = EncryptedAgentApiSecretStore(file) { master }
        val first = "test-key-with-quotes-\\\""
        assertNull(store.get("first"))
        assertFalse(file.exists())
        store.set("first", first)
        val before = file.readBytes()
        assertFalse(file.readText(Charsets.ISO_8859_1).contains(first))
        assertEquals("rw-------", PosixFilePermissions.toString(Files.getPosixFilePermissions(file.toPath())))
        store.set("second", "another key")
        assertFalse(before.copyOfRange(1, 13).contentEquals(file.readBytes().copyOfRange(1, 13)))
        assertEquals(first, EncryptedAgentApiSecretStore(file) { master }.get("first"))
        store.set("first", null)
        assertNull(store.get("first"))
        assertEquals("another key", store.get("second"))
        assertEquals(listOf(file), temp.root.listFiles()?.toList())
    }

    @Test
    fun encryptedFileRejectsCorruptionAndDoesNotRegenerateMissingKey() {
        val file = File(temp.root, "api-keys.enc")
        val master = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        EncryptedAgentApiSecretStore(file) { master }.set("profile", "test-only-key")
        val before = file.readBytes()
        val missing = EncryptedAgentApiSecretStore(file) { create ->
            assertFalse(create)
            throw AgentFailure("agent.key_unavailable")
        }
        assertCode("agent.key_unavailable") { missing.set("profile", null) }
        assertArrayEquals(before, file.readBytes())
        file.writeBytes(before.also { it[it.lastIndex] = (it.last().toInt() xor 1).toByte() })
        assertCode("agent.key_corrupt") { EncryptedAgentApiSecretStore(file) { master }.get("profile") }
    }

    @Test
    fun validatesBothFormatsAndLocalEmptyKeyWithoutResolvingRemoteHostnames() {
        val local = profile("http://127.0.0.1:11434/v1")
        assertEquals("", local.connection("").apiKey)
        assertEquals("", local.copy(baseUrl = "http://[::1]:11434").connection("").apiKey)
        assertEquals("", local.copy(baseUrl = "http://localhost:11434").connection("").apiKey)
        assertCode("agent.auth_required") { profile("http://127.example.org/v1").connection("") }
        assertCode("agent.auth_required") { local.copy(format = ApiProviderFormat.ANTHROPIC).connection("") }
        assertCode("agent.base_url_invalid") { profile("https://u:p@example.org/v1?q=1").connection("sample") }
        assertCode("agent.base_url_invalid") { profile("file:///tmp").connection("sample") }
        assertEquals("https://example.org/v1", normalizedEndpoint("https://EXAMPLE.org:443/v1/models/"))
        assertEquals("kept", changedKey(AgentKeyChange.KEEP, "", "kept"))
        assertNull(changedKey(AgentKeyChange.CLEAR, "", "kept"))
        assertEquals("different", changedKey(AgentKeyChange.REPLACE, " different ", "kept"))
    }

    @Test
    fun validatesProxySchemeAndPathAndRespectsDirectMode() {
        val local = profile("http://localhost:11434")
        val proxy = local.copy(proxyMode = AgentProxyMode.FORCE_PROXY)
        assertCode("agent.proxy_url_invalid") { proxy.connection("") }
        assertCode("agent.proxy_url_invalid") { proxy.copy(proxyUrl = "http://localhost/query").connection("") }
        assertCode("agent.proxy_url_invalid") { proxy.copy(proxyUrl = "ftp://localhost:21").connection("") }
        assertEquals("socks5h://localhost:1080", proxy.copy(proxyUrl = "socks5h://localhost:1080").connection("").proxyUrl)
        assertNull(local.copy(proxyMode = AgentProxyMode.FORCE_DIRECT, proxyUrl = "incorrect").connection("").proxyUrl)
    }

    @Test
    fun modelCacheMergesEntriesAndRecoversFromInvalidData() {
        val cache = AgentModelCache(temp.root)
        assertTrue(cache.get("first").isEmpty())
        cache.put("first", listOf("alpha", "alpha", "beta"))
        cache.put("second", listOf("gamma"))
        assertEquals(listOf("alpha", "beta"), AgentModelCache(temp.root).get("first"))
        assertEquals(listOf("gamma"), AgentModelCache(temp.root).get("second"))
        File(temp.root, "api-model-cache.json").writeText("{malformed}")
        assertTrue(cache.get("second").isEmpty())
        cache.put("third", listOf("new"))
        assertEquals(listOf("new"), cache.get("third"))
    }

    @Test
    fun eventsAccumulateStreamAndEncodeCompatibleTranscript() {
        val conversation = AgentConversation().send("Question")
            .update(ApiAgentEventInfo.TextDelta(1u, "First "))
            .update(ApiAgentEventInfo.ThoughtDelta(1u, "Consider "))
            .update(ApiAgentEventInfo.ThoughtDelta(1u, "this"))
            .update(ApiAgentEventInfo.ToolUpdated(1u, 1u, "write_note", "write_note", "pending", listOf("summary")))
            .update(ApiAgentEventInfo.ApprovalRequested(2u, 1u, 1u, "Write a note", emptyList()))
            .update(ApiAgentEventInfo.ApprovalResolved(2u, "allowed"))
            .update(ApiAgentEventInfo.ToolUpdated(1u, 1u, null, null, "completed", listOf("output")))
            .update(ApiAgentEventInfo.TextDelta(1u, "reply"))
            .update(ApiAgentEventInfo.TurnFinished(1u, "completed"))
        val reply = conversation.items.last() as AgentMessage.Assistant
        assertEquals("First reply", reply.text)
        assertEquals(2, reply.steps.size)
        assertEquals("allowed", reply.approvals.single().disposition)
        val json = ConfigJson.read(conversation.transcript())
        assertEquals(1.0, json["version"])
        val items = (json["items"] as List<*>).map { it as Map<*, *> }
        assertEquals(listOf("user", "trace_group", "assistant"), items.map { it["kind"] })
        assertEquals(
            listOf(
                mapOf("step_kind" to "thought", "text" to "Consider this"),
                mapOf(
                    "step_kind" to "tool",
                    "kind" to "write_note",
                    "title" to "write_note",
                    "status" to "completed",
                    "output" to "output",
                    "input_summary" to "summary",
                ),
            ),
            items[1]["steps"],
        )
    }

    @Test
    fun deniedApprovalAndTurnCancellationClearPendingActions() {
        val conversation = AgentConversation().send("Question")
            .update(ApiAgentEventInfo.ApprovalRequested(1u, 1u, null, null, emptyList()))
            .update(ApiAgentEventInfo.ApprovalRequested(2u, 1u, null, null, emptyList()))
            .update(ApiAgentEventInfo.ApprovalResolved(1u, "denied"))
            .update(ApiAgentEventInfo.TurnFinished(1u, "cancelled"))
        val reply = conversation.items.last() as AgentMessage.Assistant
        assertEquals(listOf("denied", "cancelled"), reply.approvals.map { it.disposition })
    }

    @Test
    fun allStableApiErrorsHaveDistinctLocalizedLabels() {
        val keys = listOf(
            "auth_required", "rate_limited", "network_error", "timeout", "invalid_config",
            "tools_unsupported", "protocol_error", "turn_busy", "approval_expired", "cancelled",
            "closed", "step_limit",
        )
        val labels = keys.map { agentErrorLabel("agent.$it") }
        assertEquals(12, labels.distinct().size)
        assertFalse(agentErrorLabel("unknown") in labels)
    }

    @Test
    fun rendersStreamingMarkdownWithoutWebContent() {
        val blocks = agentMarkdownBlocks("# Heading\n\nA **bold** and *italic* `inline` example.\n\n- First\n\n```kt\nprintln(1)")
        assertEquals(AgentMarkdownBlock.Heading("Heading", level = 1), blocks[0])
        val textBlock = blocks[1] as AgentMarkdownBlock.Text
        assertEquals("A bold and italic inline example.", agentInlineMarkdown(textBlock.text).text)
        assertEquals(3, agentInlineMarkdown(textBlock.text).spanStyles.size)
        assertEquals(AgentMarkdownBlock.ListItem("• First"), blocks[2])
        assertEquals(AgentMarkdownBlock.CodeBlock("println(1)", language = "kt"), blocks[3])
    }

    private fun profile(base: String) = ApiAgentProfileInfo(
        "id", "Name", ApiProviderFormat.OPEN_AI, base, "model",
        AgentProxyMode.FOLLOW, null, null, null, null, null, null,
    )

    private fun assertCode(code: String, block: () -> Unit) {
        assertEquals(code, assertThrows(AgentFailure::class.java, block).code)
    }
}
