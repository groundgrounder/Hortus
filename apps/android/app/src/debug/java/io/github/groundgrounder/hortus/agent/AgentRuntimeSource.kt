// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.core.ApiAgentRuntimeHandle
import java.util.concurrent.ConcurrentLinkedQueue

internal object AgentRuntimeSource {
    @Volatile
    private var scripts: ConcurrentLinkedQueue<String>? = null

    fun installMock(vararg responses: String) {
        scripts = ConcurrentLinkedQueue(responses.toList())
    }

    fun clearMock() { scripts = null }

    fun open(): ApiAgentRuntimeHandle {
        val mock = scripts ?: return ApiAgentRuntimeHandle()
        return ApiAgentRuntimeHandle.newMock(mock.poll() ?: "[]")
    }
}
