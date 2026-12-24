// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.core.ApiAgentEventInfo
import io.github.groundgrounder.hortus.core.ApiHistoryMessageInfo
import io.github.groundgrounder.hortus.core.settings.ConfigJson

internal data class DecodedAgentTranscript(
    val conversation: AgentConversation = AgentConversation(),
    val apiMessages: List<ApiHistoryMessageInfo> = emptyList(),
    val truncated: Boolean = false,
    val corrupt: Boolean = false,
)

/**
 * 解析本地 `transcript.json`（兼容 Android/Linux 与 macOS Swift Codable 两种格式），
 * 还原界面对话时间线与用于续聊的 `ApiHistoryMessageInfo` 历史列表。
 * 损坏或截断 JSON 会安全降级返回空对话并标记 `corrupt = true`，不会抛出异常。
 */
internal fun decodeAgentTranscript(json: String?): DecodedAgentTranscript {
    if (json.isNullOrBlank()) return DecodedAgentTranscript()
    val root = runCatching { ConfigJson.read(json) }.getOrNull()
        ?: return DecodedAgentTranscript(corrupt = true)
    val rawItems = root["items"] as? List<*>
        ?: return DecodedAgentTranscript(corrupt = true)
    val truncated = root["truncated"] as? Boolean ?: false

    val messages = mutableListOf<AgentMessage>()
    val apiMessages = mutableListOf<ApiHistoryMessageInfo>()
    var pendingSteps = mutableListOf<AgentStep>()
    var nextToolId = 1uL
    var skippedMalformed = false

    fun flushPendingSteps() {
        if (pendingSteps.isNotEmpty()) {
            messages.add(AgentMessage.Assistant(text = "", steps = pendingSteps.toList()))
            pendingSteps = mutableListOf()
        }
    }

    for (entry in rawItems) {
        val obj = entry as? Map<*, *> ?: run {
            skippedMalformed = true
            continue
        }
        val kind = obj["kind"] as? String
        when {
            kind == "user" -> {
                val text = obj["text"] as? String ?: run {
                    skippedMalformed = true
                    continue
                }
                flushPendingSteps()
                messages.add(AgentMessage.User(text, obj["note_path"] as? String))
                if (text.isNotBlank()) apiMessages.add(ApiHistoryMessageInfo.User(text))
            }
            kind == "assistant" -> {
                val text = obj["text"] as? String ?: run {
                    skippedMalformed = true
                    continue
                }
                val steps = pendingSteps.toList()
                pendingSteps = mutableListOf()
                messages.add(AgentMessage.Assistant(text = text, steps = steps))
                if (text.isNotBlank()) apiMessages.add(ApiHistoryMessageInfo.Assistant(text))
            }
            kind == "trace_group" -> {
                val rawSteps = obj["steps"] as? List<*> ?: run {
                    skippedMalformed = true
                    continue
                }
                decodeTraceSteps(rawSteps, pendingSteps) { nextToolId++ }.also {
                    if (it) skippedMalformed = true
                }
            }
            kind == null -> {
                val userPayload = swiftPayload(obj, "user")
                val assistantPayload = swiftPayload(obj, "assistant")
                val tracePayload = swiftPayload(obj, "traceGroup")
                when {
                    userPayload != null -> {
                        val text = userPayload["text"] as? String ?: run { skippedMalformed = true; continue }
                        flushPendingSteps()
                        val notePath = (userPayload["note_path"] as? String) ?: (userPayload["notePath"] as? String)
                        messages.add(AgentMessage.User(text, notePath))
                        if (text.isNotBlank()) apiMessages.add(ApiHistoryMessageInfo.User(text))
                    }
                    assistantPayload != null -> {
                        val text = assistantPayload["text"] as? String ?: run {
                            skippedMalformed = true
                            continue
                        }
                        val steps = pendingSteps.toList()
                        pendingSteps = mutableListOf()
                        messages.add(AgentMessage.Assistant(text = text, steps = steps))
                        if (text.isNotBlank()) apiMessages.add(ApiHistoryMessageInfo.Assistant(text))
                    }
                    tracePayload != null -> {
                        val rawSteps = tracePayload["steps"] as? List<*> ?: run {
                            skippedMalformed = true
                            continue
                        }
                        decodeTraceSteps(rawSteps, pendingSteps) { nextToolId++ }.also {
                            if (it) skippedMalformed = true
                        }
                    }
                    else -> skippedMalformed = true
                }
            }
            else -> skippedMalformed = true
        }
    }
    flushPendingSteps()
    return DecodedAgentTranscript(
        conversation = AgentConversation(messages),
        apiMessages = apiMessages,
        truncated = truncated,
        corrupt = skippedMalformed && messages.isEmpty(),
    )
}

private fun swiftPayload(obj: Map<*, *>, key: String): Map<*, *>? {
    val outer = obj[key] as? Map<*, *> ?: return null
    return (outer["_0"] as? Map<*, *>) ?: outer
}

private fun decodeToolStep(step: Map<*, *>, nextId: () -> ULong): AgentStep.Tool {
    val inputSummary = (step["input_summary"] as? String) ?: (step["inputSummary"] as? String) ?: ""
    return AgentStep.Tool(
        id = nextId(),
        kind = step["kind"] as? String ?: "",
        title = step["title"] as? String ?: "",
        status = step["status"] as? String ?: "",
        output = step["output"] as? String ?: "",
        inputSummary = inputSummary,
    )
}

private fun decodeTraceSteps(rawSteps: List<*>, target: MutableList<AgentStep>, nextId: () -> ULong): Boolean {
    var skipped = false
    for (rawStep in rawSteps) {
        val step = rawStep as? Map<*, *> ?: run { skipped = true; continue }
        when (step["step_kind"] as? String) {
            "thought" -> (step["text"] as? String)?.let { if (it.isNotEmpty()) target.add(AgentStep.Thought(it)) } ?: run { skipped = true }
            "tool" -> target.add(decodeToolStep(step, nextId))
            null -> {
                val thought = swiftPayload(step, "thought")
                val tool = swiftPayload(step, "tool")
                when {
                    thought != null -> (thought["text"] as? String)?.let { if (it.isNotEmpty()) target.add(AgentStep.Thought(it)) } ?: run { skipped = true }
                    tool != null -> target.add(decodeToolStep(tool, nextId))
                    else -> skipped = true
                }
            }
            else -> skipped = true
        }
    }
    return skipped
}

internal data class AgentConversation(val items: List<AgentMessage> = emptyList()) {
    fun send(text: String, notePath: String? = null) =
        copy(items = items + AgentMessage.User(text, notePath) + AgentMessage.Assistant())

    fun applyDeltas(events: List<ApiAgentEventInfo>): AgentConversation {
        if (events.isEmpty()) return this
        val current = items.lastOrNull() as? AgentMessage.Assistant ?: return this
        val text = StringBuilder(current.text)
        val thought = StringBuilder()
        for (event in events) when (event) {
            is ApiAgentEventInfo.TextDelta -> text.append(event.text)
            is ApiAgentEventInfo.ThoughtDelta -> thought.append(event.text)
            else -> Unit
        }
        val next = if (thought.isEmpty()) current.copy(text = text.toString())
        else current.withThought(thought.toString()).copy(text = text.toString())
        return if (next == current) this else copy(items = items.dropLast(1) + next)
    }

    fun update(event: ApiAgentEventInfo): AgentConversation {
        val current = items.lastOrNull() as? AgentMessage.Assistant ?: return this
        val updated = when (event) {
            is ApiAgentEventInfo.TextDelta -> current.copy(text = current.text + event.text)
            is ApiAgentEventInfo.ThoughtDelta -> current.withThought(event.text)
            is ApiAgentEventInfo.ToolUpdated -> current.withTool(event)
            is ApiAgentEventInfo.ApprovalRequested -> current.copy(
                approvals = current.approvals + AgentApproval(event.approvalId, event.title.orEmpty()),
            )
            is ApiAgentEventInfo.ApprovalResolved -> current.copy(approvals = current.approvals.map {
                if (it.id == event.approvalId) it.copy(disposition = event.disposition) else it
            })
            is ApiAgentEventInfo.TurnFinished -> current.finish(event.status)
            else -> current
        }
        return if (updated == current) this else copy(items = items.dropLast(1) + updated)
    }

    fun finish(status: String): AgentConversation {
        val last = items.lastOrNull() as? AgentMessage.Assistant ?: return this
        return copy(items = items.dropLast(1) + last.finish(status))
    }

    fun transcript(): String = ConfigJson.write(
        mapOf("version" to 1, "items" to items.flatMap { message ->
            when (message) {
                is AgentMessage.User -> listOf(
                    if (message.notePath == null) mapOf("kind" to "user", "text" to message.text)
                    else mapOf("kind" to "user", "text" to message.text, "note_path" to message.notePath),
                )
                is AgentMessage.Assistant -> buildList {
                    if (message.steps.isNotEmpty()) {
                        add(mapOf("kind" to "trace_group", "steps" to message.steps.map { step ->
                            when (step) {
                                is AgentStep.Thought -> mapOf("step_kind" to "thought", "text" to step.text)
                                is AgentStep.Tool -> mapOf(
                                    "step_kind" to "tool", "kind" to step.kind, "title" to step.title,
                                    "status" to step.status, "output" to step.output, "input_summary" to step.inputSummary,
                                )
                            }
                        }))
                    }
                    if (message.text.isNotEmpty()) add(mapOf("kind" to "assistant", "text" to message.text))
                }
            }
        }),
    )
}

internal sealed interface AgentMessage {
    data class User(val text: String, val notePath: String? = null) : AgentMessage

    data class Assistant(
        val text: String = "",
        val steps: List<AgentStep> = emptyList(),
        val approvals: List<AgentApproval> = emptyList(),
    ) : AgentMessage {
        fun withThought(text: String): Assistant {
            val thought = steps.lastOrNull() as? AgentStep.Thought
            return copy(steps = if (thought == null) steps + AgentStep.Thought(text)
            else steps.dropLast(1) + AgentStep.Thought(thought.text + text))
        }

        fun withTool(event: ApiAgentEventInfo.ToolUpdated): Assistant {
            val existing = steps.filterIsInstance<AgentStep.Tool>().firstOrNull { it.id == event.itemId }
            val nextContent = event.content.takeIf { it.isNotEmpty() }?.joinToString("\n").orEmpty()
            val status = event.status ?: existing?.status.orEmpty()
            val capturedInput = when {
                !existing?.inputSummary.isNullOrEmpty() -> existing!!.inputSummary
                status == "pending" || status == "in_progress" -> nextContent
                else -> ""
            }
            val step = AgentStep.Tool(
                id = event.itemId,
                kind = event.kind ?: existing?.kind.orEmpty(),
                title = event.title ?: existing?.title.orEmpty(),
                status = status,
                output = nextContent.ifEmpty { existing?.output.orEmpty() },
                inputSummary = capturedInput,
            )
            return copy(steps = if (existing == null) steps + step else steps.map {
                if (it == existing) step else it
            })
        }

        fun finish(status: String) = copy(approvals = approvals.map {
            if (it.disposition == null) it.copy(disposition = if (status == "cancelled") status else "expired") else it
        })
    }
}

internal sealed interface AgentStep {
    data class Thought(val text: String) : AgentStep
    data class Tool(
        val id: ULong,
        val kind: String,
        val title: String,
        val status: String,
        val output: String,
        val inputSummary: String = "",
    ) : AgentStep
}

internal data class AgentApproval(val id: ULong, val title: String, val disposition: String? = null)
