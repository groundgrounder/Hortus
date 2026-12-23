// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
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
import io.github.groundgrounder.hortus.reader.ui.RecessedSegmentedRow
import io.github.groundgrounder.hortus.reader.ui.SettingsCard
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens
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
    val scheme = MaterialTheme.colorScheme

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

    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
        val cardShape = RoundedCornerShape(16.dp)
        Column(
            Modifier
                .fillMaxWidth()
                .clip(cardShape)
                .background(scheme.surfaceContainerLowest, cardShape)
                .border(1.dp, scheme.outlineVariant, cardShape),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    stringResource(R.string.agent_profiles_title),
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = scheme.onSurface,
                )
                Box(
                    Modifier
                        .height(32.dp)
                        .clip(RoundedCornerShape(9.dp))
                        .background(scheme.primaryContainer)
                        .clickable(enabled = profiles.digest != null && !saving, role = Role.Button) {
                            error = null
                            editing = ApiAgentProfileInfo(
                                UUID.randomUUID().toString(), "", ApiProviderFormat.OPEN_AI,
                                "", "", AgentProxyMode.FOLLOW, null, null, null, null, null, null,
                            )
                        }
                        .padding(horizontal = 12.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        stringResource(R.string.agent_add_api),
                        style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                        color = scheme.onPrimaryContainer,
                    )
                }
            }
            if (profiles.profiles.isNotEmpty()) {
                profiles.profiles.forEach { profile ->
                    HorizontalDivider(color = scheme.outlineVariant)
                    val isDefault = profile.id == profiles.defaultId
                    val isEditing = editing?.id == profile.id
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .background(if (isEditing) scheme.primaryContainer.copy(alpha = 0.5f) else androidx.compose.ui.graphics.Color.Transparent)
                            .clickable(enabled = !saving) { editing = profile }
                            .padding(start = 16.dp, end = 8.dp, top = 11.dp, bottom = 11.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Box(
                            Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(if (isDefault) scheme.primary else scheme.outline),
                        )
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                            Text(
                                profile.name,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.SemiBold),
                                color = scheme.onSurface,
                            )
                            Text(
                                "${stringResource(formatLabel(profile.format))} · ${profile.model}",
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                style = MaterialTheme.typography.labelSmall,
                                color = scheme.onSurfaceVariant,
                            )
                        }
                        if (isDefault) {
                            Text(
                                stringResource(R.string.agent_default),
                                Modifier
                                    .background(scheme.primaryContainer, RoundedCornerShape(6.dp))
                                    .padding(horizontal = 7.dp, vertical = 2.dp),
                                style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                                color = scheme.onPrimaryContainer,
                            )
                        }
                        QuietMenu(null, stringResource(R.string.agent_profile_actions), enabled = !saving) { close ->
                            DropdownMenuItem(text = { Text(stringResource(R.string.agent_edit_profile)) }, onClick = {
                                close()
                                editing = profile
                            })
                            if (!isDefault) DropdownMenuItem(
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
                }
            }
        }

        editing?.let { profile ->
            androidx.compose.runtime.key(profile.id) {
                AgentProfileEditor(
                    store = store,
                    initial = profile,
                    presets = presets,
                    saving = saving,
                    canDelete = profiles.profiles.any { it.id == profile.id },
                    onDelete = { delete = profile },
                    onCancel = { editing = null },
                ) { updated, digest, change, key ->
                    mutate {
                        store.save(updated, digest, change, key)
                        editing = null
                    }
                }
            }
        }
        error?.let { AgentErrorText(it, Modifier.padding(horizontal = 4.dp)) }
        Text(
            stringResource(R.string.agent_guide_note),
            style = MaterialTheme.typography.labelSmall,
            color = scheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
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
                }) {
                    Text(
                        stringResource(R.string.agent_delete_profile),
                        color = MaterialTheme.colorScheme.error,
                    )
                }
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
    canDelete: Boolean,
    onDelete: () -> Unit,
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
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f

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
    SettingsCard(
        title = stringResource(R.string.agent_profile_editor_title),
        trailing = if (canDelete) {
            {
                TextButton(
                    enabled = enabled,
                    onClick = onDelete,
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                    modifier = Modifier.height(28.dp),
                ) {
                    Text(
                        stringResource(R.string.agent_delete_profile),
                        style = MaterialTheme.typography.labelMedium,
                        color = scheme.error,
                    )
                }
            }
        } else null,
    ) {
        AgentField(profile.name, R.string.agent_name, enabled) { profile = profile.copy(name = it) }
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(stringResource(R.string.agent_provider), style = MaterialTheme.typography.labelMedium, color = scheme.onSurfaceVariant)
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
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(stringResource(R.string.agent_format), style = MaterialTheme.typography.labelMedium, color = scheme.onSurfaceVariant)
            RecessedSegmentedRow(
                options = ApiProviderFormat.entries.map { it to stringResource(formatLabel(it)) },
                selectedValue = profile.format,
                enabled = enabled,
                onSelect = { profile = profile.copy(format = it) },
            )
        }
        AgentField(profile.baseUrl, R.string.agent_base_url, enabled, KeyboardType.Uri) {
            profile = profile.copy(baseUrl = it)
            result = null
        }
        AgentField(
            value = key,
            label = R.string.agent_api_key,
            hint = stringResource(R.string.agent_api_key_hint),
            enabled = enabled,
            keyboard = KeyboardType.Password,
            password = true,
        ) {
            key = it
            keyChange = if (it.isEmpty()) AgentKeyChange.KEEP else AgentKeyChange.REPLACE
        }
        if (keySaved) Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                stringResource(if (keyChange == AgentKeyChange.CLEAR) R.string.agent_key_will_clear else R.string.agent_key_saved),
                Modifier.weight(1f),
                style = MaterialTheme.typography.labelSmall,
                color = scheme.onSurfaceVariant,
            )
            TextButton(
                enabled = enabled,
                onClick = {
                    key = ""
                    keyChange = if (keyChange == AgentKeyChange.CLEAR) AgentKeyChange.KEEP else AgentKeyChange.CLEAR
                },
                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                modifier = Modifier.height(28.dp),
            ) {
                Text(
                    stringResource(if (keyChange == AgentKeyChange.CLEAR) R.string.agent_keep_key else R.string.agent_clear_key),
                    style = MaterialTheme.typography.labelSmall,
                )
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(stringResource(R.string.agent_model), style = MaterialTheme.typography.labelMedium, color = scheme.onSurfaceVariant)
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(Modifier.weight(1f)) {
                    AgentInputBox(profile.model, stringResource(R.string.agent_model), enabled, KeyboardType.Text, false) {
                        profile = profile.copy(model = it)
                    }
                }
                OutlinedButton(
                    enabled = enabled,
                    onClick = { inspect(probe = false) },
                    shape = RoundedCornerShape(9.dp),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 0.dp),
                    modifier = Modifier.height(38.dp),
                ) {
                    Text(stringResource(R.string.agent_fetch_models), style = MaterialTheme.typography.labelMedium, maxLines = 1)
                }
            }
            val candidates = (cachedModels + preset?.models.orEmpty()).distinct()
            if (candidates.isNotEmpty()) QuietMenu(stringResource(R.string.agent_choose_model), enabled = enabled) { close ->
                for (model in candidates) DropdownMenuItem(text = { Text(model) }, onClick = {
                    profile = profile.copy(model = model)
                    close()
                })
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(stringResource(R.string.agent_proxy), style = MaterialTheme.typography.labelMedium, color = scheme.onSurfaceVariant)
            RecessedSegmentedRow(
                options = listOf(
                    AgentProxyMode.FOLLOW to stringResource(R.string.agent_proxy_system),
                    AgentProxyMode.FORCE_DIRECT to stringResource(R.string.agent_proxy_direct),
                    AgentProxyMode.FORCE_PROXY to stringResource(R.string.agent_proxy_custom),
                ),
                selectedValue = profile.proxyMode ?: AgentProxyMode.FOLLOW,
                enabled = enabled,
                onSelect = { profile = profile.copy(proxyMode = it) },
            )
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
        val status = when (val value = result) {
            is AgentInspection.Models -> if (value.models.isEmpty()) stringResource(R.string.agent_models_empty)
                else stringResource(R.string.agent_models_loaded, value.models.size)
            is AgentInspection.Probe -> stringResource(R.string.agent_probe_result, value.result.model, value.result.elapsedMs.toLong())
            null -> null
        }
        if (status != null) {
            val ok = if (dark) HortusPaletteTokens.darkSuccess else HortusPaletteTokens.lightSuccess
            val okSoft = if (dark) HortusPaletteTokens.darkSuccessSoft else HortusPaletteTokens.lightSuccessSoft
            val okBorder = if (dark) HortusPaletteTokens.darkSuccessBorder else HortusPaletteTokens.lightSuccessBorder
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(okSoft, RoundedCornerShape(10.dp))
                    .border(1.dp, okBorder, RoundedCornerShape(10.dp))
                    .padding(horizontal = 12.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                WorkspaceIcon(WorkspaceGlyph.CHECK_CIRCLE, Modifier.size(16.dp), ok)
                Text(status, style = MaterialTheme.typography.labelMedium, color = ok)
            }
        }
        error?.let { code ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(if (dark) HortusPaletteTokens.darkDangerSoft else HortusPaletteTokens.lightDangerSoft, RoundedCornerShape(10.dp))
                    .padding(horizontal = 12.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                AgentErrorText(code)
            }
        }
        HorizontalDivider(color = scheme.outlineVariant)
        if (request.value != null) {
            TextButton(onClick = { request.value?.cancel() }) {
                Text(stringResource(R.string.agent_cancel_request))
            }
        } else {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                TextButton(enabled = enabled, onClick = onCancel) {
                    Text(stringResource(R.string.agent_cancel), color = scheme.onSurfaceVariant)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedButton(
                        enabled = enabled,
                        onClick = { inspect(probe = true) },
                        shape = RoundedCornerShape(9.dp),
                        contentPadding = PaddingValues(horizontal = 13.dp, vertical = 0.dp),
                        modifier = Modifier.height(36.dp),
                    ) {
                        Text(stringResource(R.string.agent_test_connection), style = MaterialTheme.typography.labelMedium)
                    }
                    Button(
                        enabled = enabled,
                        onClick = {
                            error = null
                            try {
                                if (profile.name.isBlank()) throw AgentFailure("agent.invalid_config")
                                onSave(prepare(true), digest, keyChange, key)
                            } catch (failure: AgentFailure) {
                                error = failure.code
                            }
                        },
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = scheme.primary,
                            contentColor = scheme.onPrimary,
                        ),
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 0.dp),
                        modifier = Modifier.height(36.dp),
                    ) {
                        Text(
                            stringResource(R.string.agent_save_profile),
                            style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun AgentField(
    value: String,
    label: Int,
    enabled: Boolean,
    keyboard: KeyboardType = KeyboardType.Text,
    password: Boolean = false,
    hint: String? = null,
    onChange: (String) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val name = stringResource(label)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(name, style = MaterialTheme.typography.labelMedium, color = scheme.onSurfaceVariant)
            if (hint != null) {
                Text(hint, style = MaterialTheme.typography.labelSmall, color = scheme.onSurfaceVariant)
            }
        }
        AgentInputBox(value, name, enabled, keyboard, password, onChange)
    }
}

@Composable
private fun AgentInputBox(
    value: String,
    contentDesc: String,
    enabled: Boolean,
    keyboard: KeyboardType,
    password: Boolean,
    onChange: (String) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(10.dp)
    BasicTextField(
        value = value,
        onValueChange = onChange,
        enabled = enabled,
        singleLine = true,
        textStyle = MaterialTheme.typography.bodySmall.copy(
            color = if (enabled) scheme.onSurface else scheme.onSurfaceVariant,
        ),
        cursorBrush = SolidColor(scheme.primary),
        keyboardOptions = KeyboardOptions(keyboardType = keyboard),
        visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
        modifier = Modifier
            .fillMaxWidth()
            .onFocusChanged { focused = it.isFocused }
            .semantics { contentDescription = contentDesc },
        decorationBox = { inner ->
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(38.dp)
                    .clip(shape)
                    .background(if (focused) scheme.surfaceContainerLowest else scheme.surfaceContainerLow, shape)
                    .border(1.dp, if (focused) scheme.primary else scheme.outlineVariant, shape)
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                inner()
            }
        },
    )
}

private fun formatLabel(format: ApiProviderFormat) = when (format) {
    ApiProviderFormat.OPEN_AI -> R.string.agent_openai
    ApiProviderFormat.ANTHROPIC -> R.string.agent_anthropic
}
