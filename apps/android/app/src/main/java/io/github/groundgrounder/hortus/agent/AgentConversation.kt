// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.core.ApiAgentEventInfo
import io.github.groundgrounder.hortus.core.settings.ConfigJson

internal data class AgentConversation(val items: List<AgentMessage> = emptyList()) {
    fun send(text: String) = copy(items = items + AgentMessage.User(text) + AgentMessage.Assistant())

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
                is AgentMessage.User -> listOf(mapOf("kind" to "user", "text" to message.text))
                is AgentMessage.Assistant -> buildList {
                    if (message.steps.isNotEmpty()) {
                        add(mapOf("kind" to "trace_group", "steps" to message.steps.map { step ->
                            when (step) {
                                is AgentStep.Thought -> mapOf("step_kind" to "thought", "text" to step.text)
                                is AgentStep.Tool -> mapOf(
                                    "step_kind" to "tool", "title" to step.title,
                                    "status" to step.status, "output" to step.output,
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
    data class User(val text: String) : AgentMessage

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
            val step = AgentStep.Tool(
                event.itemId, event.kind ?: existing?.kind.orEmpty(),
                event.title ?: existing?.title.orEmpty(), event.status ?: existing?.status.orEmpty(),
                event.content.takeIf { it.isNotEmpty() }?.joinToString("\n") ?: existing?.output.orEmpty(),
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
    data class Tool(val id: ULong, val kind: String, val title: String, val status: String, val output: String) : AgentStep
}

internal data class AgentApproval(val id: ULong, val title: String, val disposition: String? = null)
