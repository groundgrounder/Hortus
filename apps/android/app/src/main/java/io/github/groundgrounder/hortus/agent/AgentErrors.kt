// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.CoreException

internal fun Exception.agentCode(): String = when (this) {
    is AgentFailure -> code
    is CoreException.Failure -> kind
    else -> "agent.local_failure"
}

internal fun agentErrorLabel(code: String): Int = when (code) {
    "agent.auth_required" -> R.string.agent_error_auth
    "agent.rate_limited" -> R.string.agent_error_rate
    "agent.network_error" -> R.string.agent_error_network
    "agent.timeout" -> R.string.agent_error_timeout
    "agent.invalid_config" -> R.string.agent_error_config
    "agent.tools_unsupported" -> R.string.agent_error_tools
    "agent.protocol_error" -> R.string.agent_error_protocol
    "agent.turn_busy" -> R.string.agent_error_busy
    "agent.approval_expired" -> R.string.agent_error_expired
    "agent.cancelled" -> R.string.agent_error_cancelled
    "agent.closed" -> R.string.agent_error_closed
    "agent.step_limit" -> R.string.agent_error_limit
    "agent.base_url_invalid" -> R.string.agent_error_url
    "agent.proxy_url_invalid" -> R.string.agent_error_proxy
    "agent.key_invalid" -> R.string.agent_error_key_invalid
    "agent.key_unavailable" -> R.string.agent_error_key_unavailable
    "agent.key_corrupt" -> R.string.agent_error_key_corrupt
    "agent.key_write_failed" -> R.string.agent_error_key_write
    "agent.key_confirm_endpoint" -> R.string.agent_error_key_endpoint
    "agent.key_in_profile" -> R.string.agent_error_key_in_profile
    "agent.cache_write_failed" -> R.string.agent_error_cache
    "agent.staging_failed" -> R.string.agent_error_staging
    "agent.snapshot_failed" -> R.string.agent_error_snapshot
    "agent.history_failed" -> R.string.agent_error_history
    "agent.no_vault" -> R.string.agent_error_vault
    "agent.no_profiles" -> R.string.agent_no_profiles
    "agent.profile_changed", "config.externally_modified" -> R.string.agent_error_profile_changed
    else -> if (code.startsWith("history.")) historyErrorLabel(code) else R.string.agent_error_local
}
