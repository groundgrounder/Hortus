// SPDX-License-Identifier: AGPL-3.0-only
@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.app.IntentRouter
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.verticalScrollbar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

@Composable
internal fun HomeScreen(
    viewModel: ReaderViewModel,
    hasAccess: Boolean,
    onRequestPermission: () -> Unit,
    state: ReaderUiState,
) {
    val preferences by viewModel.preferencesFlow.collectAsStateWithLifecycle()
    val displayed by produceState(preferences, preferences, hasAccess) {
        val saved = preferences
        value = if (!hasAccess) saved else withContext(Dispatchers.IO) {
            val recent = saved.recentFolders.filter(IntentRouter::isValidVaultDirectory)
            val folder = saved.lastReadFolder
            val file = saved.lastReadFile
            val readingAvailable = folder != null && file != null &&
                IntentRouter.isValidVaultDirectory(folder) &&
                IntentRouter.isValidRelativeNotePath(file) && File(folder, file).isFile
            saved.copy(
                recentFolders = recent,
                lastReadFolder = folder.takeIf { readingAvailable },
                lastReadFile = file.takeIf { readingAvailable },
            )
        }
    }
    val snackbar = remember { SnackbarHostState() }
    LaunchedEffect(state.notice) {
        state.notice?.let {
            snackbar.showSnackbar(it)
            viewModel.clearNotice()
        }
    }
    var pickerOpen by remember { mutableStateOf(false) }
    Scaffold(
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            Column {
                TopAppBar(
                    title = { Text(stringResource(R.string.app_name)) },
                    actions = {
                        IconButton(onClick = viewModel::openSettings) {
                            Icon(Icons.Default.Settings, stringResource(R.string.settings_title))
                        }
                    },
                )
                HorizontalDivider()
                if (!hasAccess) {
                    Row(
                        modifier = Modifier.fillMaxWidth()
                            .background(MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.30f))
                            .padding(start = 16.dp, end = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            stringResource(R.string.permission_body),
                            modifier = Modifier.weight(1f),
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        TextButton(onClick = onRequestPermission) {
                            Text(stringResource(R.string.permission_grant_action))
                        }
                    }
                }
            }
        },
    ) { insets ->
        Box(Modifier.fillMaxSize().padding(insets), contentAlignment = Alignment.TopCenter) {
            val listState = rememberLazyListState()
            LazyColumn(
                Modifier
                    .widthIn(max = 740.dp)
                    .fillMaxSize()
                    .verticalScrollbar(listState)
                    .padding(horizontal = 20.dp),
                state = listState,
            ) {
                item {
                    Row(
                        Modifier.fillMaxWidth().padding(top = 24.dp, bottom = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text(
                            stringResource(R.string.home_recent_folders),
                            style = MaterialTheme.typography.titleMedium,
                            modifier = Modifier.weight(1f),
                        )
                        Button(
                            onClick = { pickerOpen = true }, enabled = hasAccess,
                            shape = RoundedCornerShape(8.dp),
                        ) {
                            Text(stringResource(R.string.reader_open_folder))
                        }
                    }
                }
                if (displayed.lastReadFolder != null && displayed.lastReadFile != null) {
                    item {
                        HomeRow(
                            title = stringResource(R.string.home_last_read),
                            detail = displayed.lastReadFile.orEmpty(),
                            enabled = hasAccess,
                            icon = WorkspaceGlyph.FILE,
                            onClick = { viewModel.start(displayed.lastReadFolder, displayed.lastReadFile) },
                        )
                    }
                }
                items(displayed.recentFolders, key = { it }) { path ->
                    HomeRow(
                        title = File(path).name,
                        detail = path,
                        icon = WorkspaceGlyph.FOLDER,
                        enabled = hasAccess,
                        onClick = { viewModel.openVaultFromPicker(path) },
                    )
                }
                if (state.loading) {
                    item {
                        Row(
                            Modifier.padding(vertical = 16.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                            Text(
                                stringResource(R.string.reader_loading),
                                modifier = Modifier.padding(start = 10.dp),
                            )
                        }
                    }
                }
                state.error?.let { error ->
                    item {
                        Text(
                            error,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.padding(vertical = 12.dp),
                        )
                    }
                }
            }
        }
    }
    if (pickerOpen) {
        VaultPickerDialog(
            onDismiss = { pickerOpen = false },
            onPick = { chosen ->
                pickerOpen = false
                viewModel.openVaultFromPicker(chosen)
            },
        )
    }
}

@Composable
private fun HomeRow(
    title: String,
    detail: String,
    icon: WorkspaceGlyph,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        WorkspaceIcon(icon, Modifier.size(19.dp), MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                detail,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
    HorizontalDivider()
}

@Composable
internal fun VaultPickerDialog(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    var directory by remember { mutableStateOf(File("/storage/emulated/0")) }
    var children by remember { mutableStateOf<List<File>>(emptyList()) }
    LaunchedEffect(directory) {
        children = withContext(Dispatchers.IO) {
            try {
                directory.listFiles()
                    ?.filter { it.isDirectory && !it.name.startsWith(".") }
                    ?.sortedBy { it.name.lowercase() }
                    ?: emptyList()
            } catch (_: Exception) {
                emptyList()
            }
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.reader_open_folder)) },
        text = {
            Column {
                Text(
                    directory.path,
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TextButton(
                        onClick = { directory.parentFile?.let { directory = it } },
                        enabled = directory.parentFile != null,
                    ) { Text(stringResource(R.string.reader_folder_up)) }
                }
                val pickerListState = rememberLazyListState()
                LazyColumn(
                    Modifier.heightIn(max = 340.dp).verticalScrollbar(pickerListState),
                    state = pickerListState,
                ) {
                    items(children, key = { it.path }) { child ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable { directory = child }
                                .padding(vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                child.name,
                                style = MaterialTheme.typography.bodyLarge,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        },
        confirmButton = {
            val valid = IntentRouter.isValidVaultDirectory(directory.path)
            TextButton(
                onClick = { onPick(directory.path) },
                enabled = valid,
            ) {
                Text(stringResource(R.string.reader_use_folder))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.reader_cancel))
            }
        },
    )
}
