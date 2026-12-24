// SPDX-License-Identifier: AGPL-3.0-only
@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.app.IntentRouter
import io.github.groundgrounder.hortus.reader.model.ReaderUiState
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens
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
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    val internalLabel = stringResource(R.string.home_internal_storage)
    Scaffold(
        containerColor = scheme.surfaceContainerLow,
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            Column(Modifier.background(scheme.surfaceContainerLow)) {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = scheme.surfaceContainerLow,
                        titleContentColor = scheme.onSurface,
                    ),
                    title = {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Box(
                                Modifier
                                    .size(28.dp)
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(scheme.primary),
                                contentAlignment = Alignment.Center,
                            ) {
                                WorkspaceIcon(WorkspaceGlyph.BRAND_MARK, Modifier.size(16.dp), scheme.onPrimary)
                            }
                            Text(
                                stringResource(R.string.app_name),
                                style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                            )
                        }
                    },
                    actions = {
                        WorkspaceButton(
                            glyph = WorkspaceGlyph.SETTINGS,
                            label = R.string.settings_title,
                            modifier = Modifier.padding(end = 6.dp),
                            onClick = viewModel::openSettings,
                        )
                    },
                )
                HorizontalDivider(color = scheme.outlineVariant)
                if (!hasAccess) {
                    val amber = if (dark) HortusPaletteTokens.darkAmber else HortusPaletteTokens.lightAmber
                    val amberSoft = if (dark) HortusPaletteTokens.darkAmberSoft else HortusPaletteTokens.lightAmberSoft
                    val amberBorder = if (dark) HortusPaletteTokens.darkAmberBorder else HortusPaletteTokens.lightAmberBorder
                    Column {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(amberSoft)
                                .padding(horizontal = 16.dp, vertical = 9.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                stringResource(R.string.permission_body),
                                modifier = Modifier.weight(1f),
                                style = MaterialTheme.typography.bodySmall,
                                color = amber,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Box(
                                Modifier
                                    .height(28.dp)
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(scheme.primaryContainer)
                                    .clickable(role = Role.Button, onClick = onRequestPermission)
                                    .padding(horizontal = 11.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    stringResource(R.string.permission_grant_action),
                                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                                    color = scheme.onPrimaryContainer,
                                )
                            }
                        }
                        HorizontalDivider(color = amberBorder)
                    }
                }
            }
        },
    ) { insets ->
        Box(Modifier.fillMaxSize().padding(insets), contentAlignment = Alignment.TopCenter) {
            val listState = rememberLazyListState()
            LazyColumn(
                Modifier
                    .widthIn(max = 660.dp)
                    .fillMaxSize()
                    .verticalScrollbar(listState),
                state = listState,
                contentPadding = PaddingValues(horizontal = 20.dp, vertical = 22.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                val lastFolder = displayed.lastReadFolder
                val lastFile = displayed.lastReadFile
                if (lastFolder != null && lastFile != null) {
                    item(key = "continue-reading") {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Text(
                                stringResource(R.string.home_continue_reading),
                                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                                color = scheme.onSurfaceVariant,
                            )
                            val cardShape = RoundedCornerShape(16.dp)
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .clip(cardShape)
                                    .background(scheme.surfaceContainerLowest, cardShape)
                                    .border(1.dp, scheme.outlineVariant, cardShape)
                                    .clickable(enabled = hasAccess) { viewModel.start(lastFolder, lastFile) }
                                    .padding(horizontal = 16.dp, vertical = 14.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(14.dp),
                            ) {
                                Box(
                                    Modifier
                                        .size(40.dp)
                                        .clip(RoundedCornerShape(11.dp))
                                        .background(scheme.primaryContainer),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    WorkspaceIcon(WorkspaceGlyph.FILE, Modifier.size(19.dp), scheme.onPrimaryContainer)
                                }
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text(
                                        lastFile.substringAfterLast('/'),
                                        style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                                        color = scheme.onSurface,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    val parentFolder = lastFile.substringBeforeLast('/', "").replace('/', '·')
                                    val subtitle = listOfNotNull(
                                        File(lastFolder).name.takeIf { it.isNotBlank() },
                                        parentFolder.takeIf { it.isNotBlank() },
                                    ).joinToString(" · ")
                                    Text(
                                        subtitle,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = scheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                WorkspaceIcon(WorkspaceGlyph.CHEVRON_RIGHT, Modifier.size(16.dp), scheme.onSurfaceVariant)
                            }
                        }
                    }
                }
                item(key = "recent-folders") {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Row(
                            Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Text(
                                stringResource(R.string.home_recent_folders),
                                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                                color = scheme.onSurfaceVariant,
                                modifier = Modifier.weight(1f),
                            )
                            Button(
                                onClick = { pickerOpen = true },
                                enabled = hasAccess,
                                shape = RoundedCornerShape(10.dp),
                                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = scheme.primary,
                                    contentColor = scheme.onPrimary,
                                ),
                                modifier = Modifier.height(34.dp),
                            ) {
                                WorkspaceIcon(WorkspaceGlyph.ADD_FOLDER, Modifier.size(16.dp), scheme.onPrimary)
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    stringResource(R.string.reader_open_folder),
                                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                                )
                            }
                        }
                        if (displayed.recentFolders.isNotEmpty()) {
                            val cardShape = RoundedCornerShape(16.dp)
                            val folderTint = if (dark) HortusPaletteTokens.darkTreeFolder else HortusPaletteTokens.lightTreeFolder
                            Column(
                                Modifier
                                    .fillMaxWidth()
                                    .clip(cardShape)
                                    .background(scheme.surfaceContainerLowest, cardShape)
                                    .border(1.dp, scheme.outlineVariant, cardShape),
                            ) {
                                displayed.recentFolders.forEachIndexed { index, path ->
                                    if (index > 0) HorizontalDivider(color = scheme.outlineVariant)
                                    Row(
                                        Modifier
                                            .fillMaxWidth()
                                            .clickable(enabled = hasAccess) { viewModel.openVaultFromPicker(path) }
                                            .padding(horizontal = 16.dp, vertical = 13.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(13.dp),
                                    ) {
                                        Box(
                                            Modifier
                                                .size(36.dp)
                                                .clip(RoundedCornerShape(10.dp))
                                                .background(scheme.surfaceContainerLow),
                                            contentAlignment = Alignment.Center,
                                        ) {
                                            WorkspaceIcon(WorkspaceGlyph.FOLDER, Modifier.size(18.dp), folderTint)
                                        }
                                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                            Text(
                                                File(path).name,
                                                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                                                color = scheme.onSurface,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                formatFriendlyFolderPath(path, internalLabel),
                                                style = MaterialTheme.typography.bodySmall,
                                                color = scheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        WorkspaceIcon(WorkspaceGlyph.CHEVRON_RIGHT, Modifier.size(16.dp), scheme.onSurfaceVariant)
                                    }
                                }
                            }
                        }
                    }
                }
                if (state.loading) {
                    item {
                        Row(
                            Modifier.padding(vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                            Text(
                                stringResource(R.string.reader_loading),
                                modifier = Modifier.padding(start = 10.dp),
                                color = scheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                state.error?.let { error ->
                    item {
                        Text(
                            error,
                            color = scheme.error,
                            modifier = Modifier.padding(vertical = 8.dp),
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
internal fun VaultPickerDialog(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    var directory by remember { mutableStateOf(File("/storage/emulated/0")) }
    var children by remember { mutableStateOf<List<File>>(emptyList()) }
    var isValidVault by remember { mutableStateOf(false) }
    val internalLabel = stringResource(R.string.home_internal_storage)
    LaunchedEffect(directory) {
        isValidVault = false
        val current = directory
        val (listed, valid) = withContext(Dispatchers.IO) {
            val dirs = try {
                current.listFiles()
                    ?.filter { it.isDirectory && !it.name.startsWith(".") }
                    ?.sortedBy { it.name.lowercase() }
                    ?: emptyList()
            } catch (_: Exception) {
                emptyList()
            }
            dirs to IntentRouter.isValidVaultDirectory(current.path)
        }
        children = listed
        isValidVault = valid
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.reader_open_folder)) },
        text = {
            Column {
                Text(
                    formatFriendlyFolderPath(directory.path, internalLabel),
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
            TextButton(
                onClick = { onPick(directory.path) },
                enabled = isValidVault,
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
