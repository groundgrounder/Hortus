// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.settings.ConfigJson

internal enum class AgentToolAction(val wireName: String, val labelRes: Int, val approvalLabelRes: Int = labelRes) {
    LIST_FILES("list_files", R.string.agent_tool_list_files),
    READ_NOTE("read_note", R.string.agent_tool_read_note),
    SEARCH_NOTES("search_notes", R.string.agent_tool_search_notes),
    BACKLINKS("backlinks", R.string.agent_tool_backlinks),
    OUTLINE("outline", R.string.agent_tool_outline),
    TAGS("tags", R.string.agent_tool_tags),
    BROKEN_LINKS("broken_links", R.string.agent_tool_broken_links),
    MERMAID_CHECK("mermaid_check", R.string.agent_tool_mermaid_check),
    CREATE_NOTE("create_note", R.string.agent_tool_create_note, R.string.agent_approval_create_note),
    EDIT_NOTE("edit_note", R.string.agent_tool_edit_note, R.string.agent_approval_edit_note),
    WRITE_NOTE("write_note", R.string.agent_tool_write_note, R.string.agent_approval_write_note),
    MOVE_NOTE("move_note", R.string.agent_tool_move_note, R.string.agent_approval_move_note),
    DELETE_NOTE("delete_note", R.string.agent_tool_delete_note, R.string.agent_approval_delete_note),
    UNKNOWN("", R.string.agent_tool_unknown, R.string.agent_approval_title);

    companion object {
        fun fromName(raw: String): AgentToolAction {
            val normalized = raw.trim().lowercase()
            return entries.firstOrNull { it.wireName.isNotEmpty() && it.wireName == normalized } ?: UNKNOWN
        }
    }
}

internal data class AgentToolSummary(
    val action: AgentToolAction,
    val labelRes: Int,
    val target: String,
    val rawDetails: String,
    val hasExpandableDetails: Boolean,
)

internal data class AgentApprovalSummary(
    val action: AgentToolAction,
    val titleRes: Int,
    val targetPath: String?,
    val secondaryTarget: String?,
)

internal fun parseAgentToolDisplay(
    kind: String,
    title: String,
    inputSummary: String = "",
    output: String = "",
): AgentToolSummary {
    val split = splitToolNameAndPayload(if (kind.isNotBlank()) kind else title)
    val action = AgentToolAction.fromName(split.name)
    val target = extractTargetSummary(action, inputSummary)
        ?: extractTargetSummary(action, split.payload)
        ?: extractTargetSummary(action, output)
        ?: if (action == AgentToolAction.UNKNOWN && title.isNotBlank() && !looksLikeJson(title)) {
            split.name.take(48)
        } else ""
    val rawDetails = buildString {
        val inp = inputSummary.ifBlank { split.payload }
        if (inp.isNotBlank()) append(inp)
        if (output.isNotBlank() && output != inp) {
            if (isNotEmpty()) append("\n\n")
            append(output)
        }
    }
    return AgentToolSummary(
        action = action,
        labelRes = action.labelRes,
        target = target,
        rawDetails = rawDetails,
        hasExpandableDetails = rawDetails.isNotBlank(),
    )
}

internal fun parseAgentApprovalDisplay(rawTitle: String): AgentApprovalSummary {
    val split = splitToolNameAndPayload(rawTitle)
    val action = AgentToolAction.fromName(split.name)
    val parsedJson = if (split.payload.startsWith("{")) {
        runCatching { ConfigJson.read(split.payload) }.getOrNull()
    } else null
    val path = (parsedJson?.get("path") as? String)?.takeIf { it.isNotBlank() }
        ?: extractRegexString(split.payload, "path")
    val newPath = (parsedJson?.get("new_path") as? String)?.takeIf { it.isNotBlank() }
        ?: extractRegexString(split.payload, "new_path")
    return AgentApprovalSummary(
        action = action,
        titleRes = action.approvalLabelRes,
        targetPath = path,
        secondaryTarget = newPath,
    )
}

private data class ToolSplit(val name: String, val payload: String)

private fun splitToolNameAndPayload(raw: String): ToolSplit {
    val trimmed = raw.trim()
    val braceIndex = trimmed.indexOf('{')
    val spaceIndex = trimmed.indexOf(' ')
    return when {
        braceIndex > 0 && (spaceIndex < 0 || braceIndex < spaceIndex) ->
            ToolSplit(trimmed.substring(0, braceIndex).trim(), trimmed.substring(braceIndex).trim())
        spaceIndex > 0 ->
            ToolSplit(trimmed.substring(0, spaceIndex).trim(), trimmed.substring(spaceIndex + 1).trim())
        else -> ToolSplit(trimmed, "")
    }
}

private fun extractTargetSummary(action: AgentToolAction, candidate: String): String? {
    val trimmed = candidate.trim()
    if (trimmed.isEmpty() || !trimmed.startsWith("{")) return null
    val map = runCatching { ConfigJson.read(trimmed) }.getOrNull() ?: emptyMap()
    fun str(key: String): String? =
        (map[key] as? String)?.takeIf { it.isNotBlank() } ?: extractRegexString(trimmed, key)

    val path = str("path") ?: str("edited") ?: str("created") ?: str("written") ?: str("deleted")
    val from = str("from")
    val to = str("to") ?: str("new_path")
    val query = str("query")
    val tag = str("tag")
    val prefix = str("prefix")
    val suffix = str("suffix")

    return when (action) {
        AgentToolAction.MOVE_NOTE -> when {
            path != null && to != null -> "$path → $to"
            from != null && to != null -> "$from → $to"
            else -> path ?: to
        }
        AgentToolAction.SEARCH_NOTES -> query
        AgentToolAction.TAGS -> tag?.let { if (it.startsWith("#")) it else "#$it" }
        AgentToolAction.LIST_FILES -> listOfNotNull(prefix, suffix?.let { "*$it" })
            .joinToString(" · ")
            .ifBlank { null }
        else -> path ?: query ?: tag
    }
}

private fun looksLikeJson(text: String): Boolean {
    val t = text.trim()
    return (t.startsWith("{") && t.contains(":")) || (t.startsWith("[") && t.contains("{"))
}

private fun extractRegexString(source: String, key: String): String? {
    val regex = Regex(""""${Regex.escape(key)}"\s*:\s*"((?:\\.|[^"\\])*)"""")
    val raw = regex.find(source)?.groupValues?.getOrNull(1) ?: return null
    return raw.replace("\\\"", "\"").replace("\\\\", "\\").takeIf { it.isNotBlank() }
}
