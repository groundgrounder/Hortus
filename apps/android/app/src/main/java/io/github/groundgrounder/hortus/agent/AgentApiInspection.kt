// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProbeResultInfo
import io.github.groundgrounder.hortus.core.ApiRequestCancellation
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal suspend fun inspectAgentApi(
    profile: ApiAgentProfileInfo,
    cancellation: ApiRequestCancellation,
    key: () -> String,
    cache: AgentModelCache,
    probe: Boolean,
): AgentInspection = withContext(Dispatchers.IO) {
    val connection = profile.connection(key()).usingAndroidProxy()
    AgentRuntimeSource.open().use { runtime ->
        if (probe) {
            AgentInspection.Probe(runtime.probeApi(connection, profile.model.trim(), cancellation))
        } else {
            val models = runtime.listApiModels(connection, cancellation).models
            cache.put(profile.endpoint(), models)
            AgentInspection.Models(models)
        }
    }
}

internal sealed interface AgentInspection {
    data class Probe(val result: ApiProbeResultInfo) : AgentInspection
    data class Models(val models: List<String>) : AgentInspection
}
