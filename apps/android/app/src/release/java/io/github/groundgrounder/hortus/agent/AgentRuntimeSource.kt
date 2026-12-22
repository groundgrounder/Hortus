// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.core.ApiAgentRuntimeHandle

internal object AgentRuntimeSource {
    fun open() = ApiAgentRuntimeHandle()
}
