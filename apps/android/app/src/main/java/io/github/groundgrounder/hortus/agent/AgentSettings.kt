// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.AgentProxyMode
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.ApiProviderPresetInfo
import io.github.groundgrounder.hortus.core.ApiRequestCancellation
import io.github.groundgrounder.hortus.core.apiProviderPresets
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
internal fun AgentSettings(store: AgentApiProfiles) {
    val profiles by store.state.collectAsStateWithLifecycle()
    val scope = rememberCoroutineScope()
    var editing by remember { mutableStateOf<ApiAgentProfileInfo?>(null) }
    var delete by remember { mutableStateOf<ApiAgentProfileInfo?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    val presets = remember { apiProviderPresets() }

    LaunchedEffect(store) {
        try {
            store.reload()
        } catch (failure: Exception) {
            if (failure is CancellationException) throw failure
            error = failure.agentCode()
        }
    }

    fun mutate(action: suspend () -> Unit) {
        if (saving) return
        saving = true
        error = null
        scope.launch {
            try {
                action()
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                error = failure.agentCode()
                if (error == "agent.profile_changed") {
                    editing = null
                    runCatching { store.reload() }
                }
            } finally {
                saving = false
            }
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                stringResource(R.string.workspace_agent),
                Modifier.weight(1f),
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.primary,
            )
            TextButton(enabled = profiles.digest != null && !saving, onClick = {
                error = null
                editing = ApiAgentProfileInfo(
                    UUID.randomUUID().toString(), "", ApiProviderFormat.OPEN_AI,
                    "", "", AgentProxyMode.FOLLOW, null, null, null, null, null, null,
                )
            }) { Text(stringResource(R.string.agent_add_api)) }
        }
        for (profile in profiles.profiles) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(
                    Modifier.weight(1f).clickable(enabled = !saving) { editing = profile }
                        .padding(vertical = 8.dp),
                ) {
                    Text(profile.name, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
                    Text(profile.model, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
                }
                if (profile.id == profiles.defaultId) {
                    Text(stringResource(R.string.agent_default), style = MaterialTheme.typography.labelMedium)
                }
                QuietMenu(null, stringResource(R.string.agent_profile_actions), enabled = !saving) { close ->
                    DropdownMenuItem(text = { Text(stringResource(R.string.agent_edit_profile)) }, onClick = {
                        close()
                        editing = profile
                    })
                    if (profile.id != profiles.defaultId) DropdownMenuItem(
                        text = { Text(stringResource(R.string.agent_make_default)) },
                        onClick = {
                            close()
                            mutate { store.setDefault(profile.id, checkNotNull(profiles.digest)) }
                        },
                    )
                    DropdownMenuItem(text = { Text(stringResource(R.string.agent_delete_profile)) }, onClick = {
                        close()
                        delete = profile
                    })
                }
            }
            HorizontalDivider()
        }

        editing?.let { profile ->
            androidx.compose.runtime.key(profile.id) {
                AgentProfileEditor(store, profile, presets, saving, onCancel = { editing = null }) { updated, digest, change, key ->
                    mutate {
                        store.save(updated, digest, change, key)
                        editing = null
                    }
                }
            }
        }
        error?.let { AgentErrorText(it) }
        Text(
            stringResource(R.string.agent_guide_note), style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }

    delete?.let { profile ->
        AlertDialog(
            onDismissRequest = { delete = null },
            title = { Text(stringResource(R.string.agent_delete_profile)) },
            text = { Text(profile.name) },
            confirmButton = {
                TextButton(onClick = {
                    delete = null
                    mutate {
                        store.delete(profile.id, checkNotNull(profiles.digest))
                        if (editing?.id == profile.id) editing = null
                    }
                }) { Text(stringResource(R.string.agent_delete_profile)) }
            },
            dismissButton = {
                TextButton(onClick = { delete = null }) { Text(stringResource(R.string.agent_cancel)) }
            },
        )
    }
}

@Composable
private fun AgentProfileEditor(
    store: AgentApiProfiles,
    initial: ApiAgentProfileInfo,
    presets: List<ApiProviderPresetInfo>,
    saving: Boolean,
    onCancel: () -> Unit,
    onSave: (ApiAgentProfileInfo, String, AgentKeyChange, String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val digest = remember { checkNotNull(store.state.value.digest) }
    var profile by remember { mutableStateOf(initial) }
    var key by remember { mutableStateOf("") }
    var keyChange by remember { mutableStateOf(AgentKeyChange.KEEP) }
    var keySaved by remember { mutableStateOf(false) }
    var steps by remember { mutableStateOf(initial.maxSteps?.toString().orEmpty()) }
    var temperature by remember { mutableStateOf(initial.temperature?.toString().orEmpty()) }
    var tokens by remember { mutableStateOf(initial.maxTokens?.toString().orEmpty()) }
    var advanced by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<AgentInspection?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val request = remember { mutableStateOf<ApiRequestCancellation?>(null) }
    var cachedModels by remember { mutableStateOf(emptyList<String>()) }
    val preset = profile.preset(presets)
    val endpoint = runCatching { profile.endpoint() }.getOrNull()

    LaunchedEffect(initial.id) {
        try {
            keySaved = store.keyExists(initial.id)
        } catch (failure: Exception) {
            if (failure is CancellationException) throw failure
            error = failure.agentCode()
        }
    }
    LaunchedEffect(endpoint) {
        cachedModels = withContext(Dispatchers.IO) { endpoint?.let(store.models::get).orEmpty() }
    }
    DisposableEffect(Unit) { onDispose { request.value?.cancel() } }

    fun prepare(requireModel: Boolean): ApiAgentProfileInfo {
        val maxSteps = steps.trim().toUIntOrNull()
        val temp = temperature.trim().toDoubleOrNull()
        val maxTokens = tokens.trim().toUIntOrNull()
        if ((steps.isNotBlank() && (maxSteps == null || maxSteps !in 1u..32u)) ||
            (temperature.isNotBlank() && (temp == null || temp !in 0.0..2.0)) ||
            (tokens.isNotBlank() && (maxTokens == null || maxTokens == 0u)) ||
            (requireModel && profile.model.isBlank())
        ) throw AgentFailure("agent.invalid_config")
        return profile.copy(
            name = profile.name.trim(), baseUrl = profile.baseUrl.trim(), model = profile.model.trim(),
            proxyUrl = profile.proxyUrl?.trim().takeIf { profile.proxyMode == AgentProxyMode.FORCE_PROXY },
            maxSteps = maxSteps, temperature = temp, maxTokens = maxTokens,
        )
    }

    fun inspect(probe: Boolean) {
        if (request.value != null) return
        result = null
        error = null
        val snapshot = try {
            prepare(probe)
        } catch (failure: AgentFailure) {
            error = failure.code
            return
        }
        val cancellation = ApiRequestCancellation()
        request.value = cancellation
        val entered = key
        val change = keyChange
        scope.launch {
            try {
                result = inspectAgentApi(snapshot, cancellation, {
                    val previous = if (change == AgentKeyChange.KEEP) store.secrets.get(initial.id) else null
                    if (previous != null && initial.endpoint() != snapshot.endpoint()) {
                        throw AgentFailure("agent.key_confirm_endpoint")
                    }
                    changedKey(change, entered, previous).orEmpty()
                }, store.models, probe)
                (result as? AgentInspection.Models)?.let { cachedModels = it.models }
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                error = failure.agentCode()
            } finally {
                request.value = null
                cancellation.close()
            }
        }
    }

    val enabled = request.value == null && !saving
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        AgentField(profile.name, R.string.agent_name, enabled) { profile = profile.copy(name = it) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.agent_provider), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
            QuietMenu(preset?.displayName ?: stringResource(R.string.agent_custom_endpoint), enabled = enabled) { close ->
                for (option in presets) DropdownMenuItem(text = { Text(option.displayName) }, onClick = {
                    profile = profile.copy(
                        name = option.displayName, format = option.format,
                        baseUrl = option.baseUrl, model = option.models.firstOrNull().orEmpty(),
                    )
                    result = null
                    close()
                })
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.agent_format), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
            QuietMenu(stringResource(formatLabel(profile.format)), enabled = enabled) { close ->
                for (option in ApiProviderFormat.entries) DropdownMenuItem(text = { Text(stringResource(formatLabel(option))) },
                    onClick = { profile = profile.copy(format = option); close() })
            }
        }
        AgentField(profile.baseUrl, R.string.agent_base_url, enabled, KeyboardType.Uri) {
            profile = profile.copy(baseUrl = it)
            result = null
        }
        AgentField(key, R.string.agent_api_key, enabled, KeyboardType.Password, password = true) {
            key = it
            keyChange = if (it.isEmpty()) AgentKeyChange.KEEP else AgentKeyChange.REPLACE
        }
        if (keySaved) Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                stringResource(if (keyChange == AgentKeyChange.CLEAR) R.string.agent_key_will_clear else R.string.agent_key_saved),
                Modifier.weight(1f), style = MaterialTheme.typography.bodySmall,
            )
            TextButton(enabled = enabled, onClick = {
                key = ""
                keyChange = if (keyChange == AgentKeyChange.CLEAR) AgentKeyChange.KEEP else AgentKeyChange.CLEAR
            }) { Text(stringResource(if (keyChange == AgentKeyChange.CLEAR) R.string.agent_keep_key else R.string.agent_clear_key)) }
        }
        AgentField(profile.model, R.string.agent_model, enabled) { profile = profile.copy(model = it) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            val candidates = (cachedModels + preset?.models.orEmpty()).distinct()
            if (candidates.isNotEmpty()) QuietMenu(stringResource(R.string.agent_choose_model), enabled = enabled) { close ->
                for (model in candidates) DropdownMenuItem(text = { Text(model) }, onClick = {
                    profile = profile.copy(model = model)
                    close()
                })
            }
            TextButton(enabled = enabled, onClick = { inspect(probe = false) }) { Text(stringResource(R.string.agent_fetch_models)) }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.agent_proxy), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
            QuietMenu(stringResource(proxyLabel(profile.proxyMode)), enabled = enabled) { close ->
                for (mode in AgentProxyMode.entries) DropdownMenuItem(text = { Text(stringResource(proxyLabel(mode))) },
                    onClick = { profile = profile.copy(proxyMode = mode); close() })
            }
        }
        if (profile.proxyMode == AgentProxyMode.FORCE_PROXY) {
            AgentField(profile.proxyUrl.orEmpty(), R.string.agent_proxy_url, enabled, KeyboardType.Uri) {
                profile = profile.copy(proxyUrl = it)
            }
        }
        QuietDisclosure(stringResource(R.string.agent_advanced), advanced) { advanced = !advanced }
        if (advanced) {
            AgentField(steps, R.string.agent_max_steps, enabled, KeyboardType.Number) { steps = it }
            AgentField(temperature, R.string.agent_temperature, enabled, KeyboardType.Decimal) { temperature = it }
            AgentField(tokens, R.string.agent_max_tokens, enabled, KeyboardType.Number) { tokens = it }
        }
        if (request.value != null) {
            TextButton(onClick = { request.value?.cancel() }) { Text(stringResource(R.string.agent_cancel_request)) }
        } else {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                TextButton(enabled = enabled, onClick = onCancel) { Text(stringResource(R.string.agent_cancel)) }
                TextButton(enabled = enabled, onClick = { inspect(probe = true) }) { Text(stringResource(R.string.agent_test_connection)) }
                TextButton(enabled = enabled, onClick = {
                    error = null
                    try {
                        if (profile.name.isBlank()) throw AgentFailure("agent.invalid_config")
                        onSave(prepare(true), digest, keyChange, key)
                    } catch (failure: AgentFailure) {
                        error = failure.code
                    }
                }) { Text(stringResource(R.string.agent_save_profile)) }
            }
        }
        error?.let { AgentErrorText(it) }
        val status = when (val value = result) {
            is AgentInspection.Models -> if (value.models.isEmpty()) stringResource(R.string.agent_models_empty)
                else stringResource(R.string.agent_models_loaded, value.models.size)
            is AgentInspection.Probe -> stringResource(R.string.agent_probe_result, value.result.model, value.result.elapsedMs.toLong())
            null -> null
        }
        status?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
    }
}

@Composable
private fun AgentField(
    value: String, label: Int, enabled: Boolean,
    keyboard: KeyboardType = KeyboardType.Text, password: Boolean = false,
    onChange: (String) -> Unit,
) {
    val name = stringResource(label)
    OutlinedTextField(
        value, onChange, Modifier.fillMaxWidth(),
        enabled = enabled, singleLine = true,
        label = { Text(name) },
        keyboardOptions = KeyboardOptions(keyboardType = keyboard),
        visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
    )
}

private fun formatLabel(format: ApiProviderFormat) = when (format) {
    ApiProviderFormat.OPEN_AI -> R.string.agent_openai
    ApiProviderFormat.ANTHROPIC -> R.string.agent_anthropic
}

private fun proxyLabel(mode: AgentProxyMode?) = when (mode) {
    AgentProxyMode.FORCE_PROXY -> R.string.agent_proxy_custom
    AgentProxyMode.FORCE_DIRECT -> R.string.agent_proxy_direct
    else -> R.string.agent_proxy_system
}
