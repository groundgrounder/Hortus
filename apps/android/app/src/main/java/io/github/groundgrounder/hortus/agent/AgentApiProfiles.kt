// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.AgentProxyMode
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiConnectionConfigInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.ApiProviderPresetInfo
import io.github.groundgrounder.hortus.core.EditableConfigInputInfo
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.URI
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext

internal data class AgentProfiles(
    val profiles: List<ApiAgentProfileInfo> = emptyList(),
    val defaultId: String? = null,
    val digest: String? = null,
) {
    fun preferred() = profiles.firstOrNull { it.id == defaultId } ?: profiles.firstOrNull()
}

internal enum class AgentKeyChange { KEEP, CLEAR, REPLACE }

internal class AgentApiProfiles(
    private val services: HortusServices,
    val secrets: AgentApiSecretStore,
    val models: AgentModelCache,
) {
    private val _state = MutableStateFlow(AgentProfiles())
    val state = _state.asStateFlow()

    suspend fun reload() = services.withWorkspace { core ->
        val config = core.editableConfigStructured()
        AgentProfiles(core.apiAgentProfiles(), config.agentDefaultProfile, config.digest)
            .also { _state.value = it }
    }

    suspend fun save(
        profile: ApiAgentProfileInfo,
        expected: String,
        change: AgentKeyChange,
        entered: String,
    ) = mutate(expected) { current ->
        val oldProfile = current.profiles.firstOrNull { it.id == profile.id }
        val oldKey = secrets.get(profile.id)
        val newKey = changedKey(change, entered, oldKey)
        if (oldKey != null && change == AgentKeyChange.KEEP && oldProfile?.endpoint() != profile.endpoint()) {
            throw AgentFailure("agent.key_confirm_endpoint")
        }
        if (newKey != null &&
            listOfNotNull(profile.name, profile.model, profile.baseUrl, profile.proxyUrl).any { newKey in it }
        ) {
            throw AgentFailure("agent.key_in_profile")
        }
        profile.connection(newKey.orEmpty(), requireCredential = false)
        val profiles = if (oldProfile == null) current.profiles + profile
        else current.profiles.map { if (it.id == profile.id) profile else it }
        Change(profiles, current.defaultId ?: profile.id, profile.id, oldKey, newKey)
    }

    suspend fun delete(id: String, expected: String) = mutate(expected) { current ->
        val profiles = current.profiles.filterNot { it.id == id }
        val defaultId = if (current.defaultId == id) profiles.firstOrNull()?.id else current.defaultId
        Change(profiles, defaultId, id, secrets.get(id), null)
    }

    suspend fun setDefault(id: String, expected: String) = mutate(expected) { current ->
        if (current.profiles.none { it.id == id }) throw AgentFailure("agent.profile_changed")
        Change(current.profiles, id)
    }

    suspend fun keyExists(id: String) = withContext(Dispatchers.IO) { secrets.get(id) != null }

    private suspend fun mutate(expected: String, change: (AgentProfiles) -> Change) =
        services.withWorkspace { core ->
            val editable = core.editableConfigStructured()
            if (editable.digest != expected) throw AgentFailure("agent.profile_changed")
            val externalEditor = core.externalEditorConfig().takeIf { it.configured }
            val current = AgentProfiles(core.apiAgentProfiles(), editable.agentDefaultProfile, editable.digest)
            val updated = change(current)
            val id = updated.keyId
            val keyChanged = id != null && updated.oldKey != updated.newKey
            if (id != null && keyChanged) secrets.set(id, updated.newKey)
            val saved = try {
                core.saveEditableConfigWithAllProfiles(
                    EditableConfigInputInfo(
                        editable.fontSize, editable.defaultView, editable.bodyFont, editable.codeFont,
                        editable.terminalFont, editable.agentCommand, editable.agentArgs,
                    ),
                    editable.agentProfiles, updated.profiles, updated.defaultId, externalEditor, expected,
                )
            } catch (failure: Exception) {
                if (id != null && keyChanged) secrets.set(id, updated.oldKey)
                if (failure.agentCode() == "config.externally_modified") throw AgentFailure("agent.profile_changed")
                throw failure
            }
            _state.value = AgentProfiles(updated.profiles, saved.agentDefaultProfile, saved.digest)
        }

    private class Change(
        val profiles: List<ApiAgentProfileInfo>,
        val defaultId: String?,
        val keyId: String? = null,
        val oldKey: String? = null,
        val newKey: String? = null,
    )
}

internal fun changedKey(change: AgentKeyChange, entered: String, saved: String?) = when (change) {
    AgentKeyChange.KEEP -> saved
    AgentKeyChange.CLEAR -> null
    AgentKeyChange.REPLACE -> entered.trim().ifEmpty { null }
}

internal fun ApiAgentProfileInfo.endpoint(): String =
    "${format.name}|${normalizedEndpoint(baseUrl)}"

internal fun ApiAgentProfileInfo.preset(presets: List<ApiProviderPresetInfo>) = presets.firstOrNull {
    runCatching { normalizedEndpoint(it.baseUrl) == normalizedEndpoint(baseUrl) }.getOrDefault(false)
}

internal fun normalizedEndpoint(base: String): String {
    val uri = validUri(base, setOf("http", "https"), "agent.base_url_invalid")
    if (uri.rawUserInfo != null) throw AgentFailure("agent.base_url_invalid")
    val scheme = uri.scheme.lowercase(Locale.ROOT)
    val port = when {
        scheme == "http" && uri.port == 80 || scheme == "https" && uri.port == 443 -> -1
        else -> uri.port
    }
    var path = uri.normalize().rawPath.trimEnd('/')
    for (suffix in listOf("/chat/completions", "/messages", "/models")) {
        if (path.endsWith(suffix)) {
            path = path.removeSuffix(suffix).trimEnd('/')
            break
        }
    }
    val host = uri.host.lowercase(Locale.ROOT)
    return "$scheme://$host${if (port == -1) "" else ":$port"}${path.ifEmpty { "/v1" }}"
}

private fun validUri(raw: String, schemes: Set<String>, error: String): URI {
    val uri = runCatching { URI(raw.trim()) }.getOrNull() ?: throw AgentFailure(error)
    if (uri.scheme?.lowercase(Locale.ROOT) !in schemes ||
        uri.host.isNullOrEmpty() || uri.port !in -1..65535 ||
        uri.rawQuery != null || uri.rawFragment != null
    ) throw AgentFailure(error)
    return uri
}

internal fun ApiAgentProfileInfo.connection(key: String, requireCredential: Boolean = true): ApiConnectionConfigInfo {
    val mode = proxyMode ?: AgentProxyMode.FOLLOW
    val base = normalizedEndpoint(baseUrl)
    val host = URI(base).host.removePrefix("[").removeSuffix("]")
    val local = host == "localhost" || (host.startsWith("127.") && host.all { it.isDigit() || it == '.' }) ||
        (':' in host && runCatching { java.net.InetAddress.getByName(host).isLoopbackAddress }.getOrDefault(false))
    if (requireCredential && key.isEmpty() && !(local && format == ApiProviderFormat.OPEN_AI)) {
        throw AgentFailure("agent.auth_required")
    }
    if (key.any { it.code !in 32..126 } || (key.isNotEmpty() && (key in baseUrl || proxyUrl?.contains(key) == true))) {
        throw AgentFailure("agent.key_invalid")
    }
    val proxy = if (mode == AgentProxyMode.FORCE_PROXY) {
        val uri = validUri(
            proxyUrl.orEmpty(), setOf("http", "https", "socks4", "socks4a", "socks5", "socks5h"),
            "agent.proxy_url_invalid",
        )
        if (uri.rawPath !in listOf("", "/")) throw AgentFailure("agent.proxy_url_invalid")
        proxyUrl?.trim()
    } else null
    return ApiConnectionConfigInfo(format, baseUrl, key, mode, proxy, null, null, null)
}

internal fun ApiConnectionConfigInfo.usingAndroidProxy(): ApiConnectionConfigInfo {
    if (proxyMode != AgentProxyMode.FOLLOW) return this
    val proxy = ProxySelector.getDefault()?.select(URI(baseUrl))?.firstOrNull()
    val address = proxy?.address() as? InetSocketAddress
    return if (address == null || proxy.type() == Proxy.Type.DIRECT) {
        copy(proxyMode = AgentProxyMode.FORCE_DIRECT)
    } else {
        val scheme = if (proxy.type() == Proxy.Type.SOCKS) "socks5h" else "http"
        copy(
            proxyMode = AgentProxyMode.FORCE_PROXY,
            proxyUrl = URI(scheme, null, address.hostString, address.port, null, null, null).toString(),
        )
    }
}
