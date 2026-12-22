// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.AgentHistoryCleanupPreviewInfo
import io.github.groundgrounder.hortus.core.AgentHistoryItemInfo
import io.github.groundgrounder.hortus.core.AgentHistorySearchQueryInfo
import java.util.Locale
import kotlin.math.roundToLong

internal enum class AgentHistoryStateFilter(val labelRes: Int) {
    ALL(R.string.agent_history_filter_all),
    RECOVERABLE(R.string.agent_history_filter_recoverable),
    RUNNING(R.string.agent_history_state_running),
    ENDED(R.string.agent_history_filter_ended),
    FAILED(R.string.agent_history_state_failed);

    val queryStates: List<String>
        get() = when (this) {
            ALL, RECOVERABLE -> emptyList()
            RUNNING -> listOf("running", "preparing", "ready")
            ENDED -> listOf("exited", "interrupted")
            FAILED -> listOf("failed", "cancelled")
        }

    val onlyRecoverable: Boolean
        get() = this == RECOVERABLE
}

internal enum class AgentHistoryProtocolFilter(val labelRes: Int, val adapter: String?) {
    ALL(R.string.agent_history_protocol_all, null),
    OPENAI(R.string.agent_history_protocol_openai, "openai"),
    ANTHROPIC(R.string.agent_history_protocol_anthropic, "anthropic"),
}

internal enum class AgentHistoryFeedbackKind { INFO, ERROR }

internal data class AgentHistoryFeedback(
    val messageRes: Int,
    val args: List<Any> = emptyList(),
    val kind: AgentHistoryFeedbackKind = AgentHistoryFeedbackKind.INFO,
)

internal data class AgentHistoryCleanupDialogState(
    val preview: AgentHistoryCleanupPreviewInfo,
    val excludedIds: List<String>,
)

internal data class AgentHistoryState(
    val items: List<AgentHistoryItemInfo> = emptyList(),
    val query: String = "",
    val stateFilter: AgentHistoryStateFilter = AgentHistoryStateFilter.ALL,
    val protocolFilter: AgentHistoryProtocolFilter = AgentHistoryProtocolFilter.ALL,
    val loading: Boolean = false,
    val busy: Boolean = false,
    val errorCode: String? = null,
    val feedback: AgentHistoryFeedback? = null,
    val renameTarget: AgentHistoryItemInfo? = null,
    val deleteTarget: AgentHistoryItemInfo? = null,
    val cleanupDialog: AgentHistoryCleanupDialogState? = null,
) {
    val hasActiveFilters: Boolean
        get() = hasActiveHistoryFilters(query, stateFilter, protocolFilter)
}

internal fun hasActiveHistoryFilters(
    query: String,
    stateFilter: AgentHistoryStateFilter,
    protocolFilter: AgentHistoryProtocolFilter,
): Boolean = query.isNotBlank() || stateFilter != AgentHistoryStateFilter.ALL ||
    protocolFilter != AgentHistoryProtocolFilter.ALL

internal fun buildHistorySearchQuery(
    vault: String?,
    query: String,
    stateFilter: AgentHistoryStateFilter,
    protocolFilter: AgentHistoryProtocolFilter,
    limit: UInt = 200u,
): AgentHistorySearchQueryInfo = AgentHistorySearchQueryInfo(
    vault = vault,
    query = query,
    adapter = protocolFilter.adapter,
    states = stateFilter.queryStates,
    onlyRecoverable = stateFilter.onlyRecoverable,
    limit = limit,
)

/** 十进制字节体积格式化（严格使用 B / KB / MB / GB，禁止 KiB / MiB）。 */
internal fun formatDecimalBytes(bytes: ULong): String {
    if (bytes < 1_000uL) return "$bytes B"
    val value = bytes.toDouble()
    val kb = value / 1_000.0
    if (bytes < 1_000_000uL) {
        return if (kb < 10.0) {
            String.format(Locale.ROOT, "%.1f KB", kb)
        } else {
            val rounded = kb.roundToLong()
            if (rounded >= 1_000L) "1.0 MB" else "$rounded KB"
        }
    }
    val mb = value / 1_000_000.0
    if (bytes < 1_000_000_000uL) {
        return if (mb < 10.0) {
            String.format(Locale.ROOT, "%.1f MB", mb)
        } else {
            val rounded = mb.roundToLong()
            if (rounded >= 1_000L) "1.00 GB" else "$rounded MB"
        }
    }
    val gb = value / 1_000_000_000.0
    return String.format(Locale.ROOT, "%.2f GB", gb)
}

internal fun adapterDisplayName(adapter: String?): String {
    val trimmed = adapter?.trim().orEmpty()
    return when (trimmed.lowercase(Locale.ROOT)) {
        "openai" -> "OpenAI"
        "anthropic" -> "Anthropic"
        "codex" -> "Codex"
        "acp" -> "ACP"
        else -> trimmed
    }
}

/** 运行中 / 准备中 / 当前活跃会话严禁删除。 */
internal fun canDeleteHistoryItem(
    state: String,
    sessionId: String,
    activeSessionId: String?,
): Boolean {
    if (state == "running" || state == "preparing") return false
    if (activeSessionId != null && sessionId == activeSessionId) return false
    return true
}

/** 仅带完整快照且属于内置本地 API 协议（或未绑定适配器）的会话允许原位续聊。 */
internal fun canResumeHistoryItem(
    hasUsableSnapshot: Boolean,
    adapter: String?,
): Boolean {
    if (!hasUsableSnapshot) return false
    val normalized = adapter?.trim()?.lowercase(Locale.ROOT).orEmpty()
    return normalized.isEmpty() || normalized == "openai" || normalized == "anthropic"
}

internal fun activeCleanupExcludeIds(activeSessionId: String?, activeBusy: Boolean): List<String> =
    if (activeSessionId != null && activeBusy) listOf(activeSessionId) else emptyList()

internal data class RelativeTimeDisplay(val kind: RelativeTimeKind, val value: Long = 0L)

internal enum class RelativeTimeKind { JUST_NOW, MINUTES, HOURS, DAYS }

internal fun computeRelativeTime(timestampMs: Long, nowMs: Long): RelativeTimeDisplay {
    val elapsedSeconds = (nowMs - timestampMs) / 1_000L
    if (elapsedSeconds in -60L..59L) return RelativeTimeDisplay(RelativeTimeKind.JUST_NOW)
    val absSeconds = kotlin.math.abs(elapsedSeconds)
    return when {
        absSeconds < 3_600L -> RelativeTimeDisplay(RelativeTimeKind.MINUTES, (absSeconds / 60L).coerceAtLeast(1L))
        absSeconds < 86_400L -> RelativeTimeDisplay(RelativeTimeKind.HOURS, (absSeconds / 3_600L).coerceAtLeast(1L))
        else -> RelativeTimeDisplay(RelativeTimeKind.DAYS, (absSeconds / 86_400L).coerceAtLeast(1L))
    }
}

internal fun historyStateLabel(state: String): Int = when (state) {
    "preparing" -> R.string.agent_history_state_preparing
    "ready" -> R.string.agent_history_state_ready
    "running" -> R.string.agent_history_state_running
    "exited" -> R.string.agent_history_state_exited
    "interrupted" -> R.string.agent_history_state_interrupted
    "cancelled" -> R.string.agent_history_state_cancelled
    "failed" -> R.string.agent_history_state_failed
    else -> R.string.agent_history_state_exited
}

internal fun historyErrorLabel(code: String): Int = when (code) {
    "history.invalid_title" -> R.string.history_error_invalid_title
    "history.session_active" -> R.string.history_error_session_active
    "history.session_missing", "history.invalid_session" -> R.string.history_error_session_missing
    "history.incomplete_session", "history.session_unusable" -> R.string.history_error_incomplete_session
    "history.snapshot_corrupt" -> R.string.history_error_snapshot_corrupt
    "history.invalid_transcript" -> R.string.history_error_transcript_corrupt
    "history.transcript_too_large" -> R.string.history_error_transcript_large
    else -> R.string.agent_error_history
}

internal fun isHistoryCancellation(code: String): Boolean = code == "history.cancelled"
