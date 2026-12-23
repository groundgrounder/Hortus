// SPDX-License-Identifier: AGPL-3.0-only
@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
package io.github.groundgrounder.hortus.reader.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.pm.PackageInfoCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.agent.AgentSettings
import io.github.groundgrounder.hortus.core.settings.AppSettings
import io.github.groundgrounder.hortus.core.settings.MAX_READER_BODY_SP
import io.github.groundgrounder.hortus.core.settings.MIN_READER_BODY_SP
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.core.settings.ReaderSpacing
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.verticalScrollbar
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/**
 * 统一 Material 3 分组卡片设置界面：外观、排版预览、缓存、关于与 Agent 配置档，适配手机单栏与平板双栏。
 */
@Composable
internal fun SettingsScreen(viewModel: ReaderViewModel) {
    BackHandler { viewModel.closeSettings() }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbarHost = remember { SnackbarHostState() }
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val cacheClearedCount by viewModel.cacheClearedCount.collectAsStateWithLifecycle()
    val baselineClearedCount = remember { cacheClearedCount }
    val tablet = LocalConfiguration.current.screenWidthDp >= 600
    val agentFirst = viewModel.agentSettingsFirst
    val clearedMessage = stringResource(R.string.settings_cache_cleared)
    val linkCopiedMessage = stringResource(R.string.settings_link_copied)
    val scheme = MaterialTheme.colorScheme

    LaunchedEffect(cacheClearedCount) {
        if (cacheClearedCount > baselineClearedCount) {
            snackbarHost.showSnackbar(clearedMessage)
        }
    }

    val versionLabel = remember(context) { appVersionLabel(context) }

    Surface(Modifier.fillMaxSize(), color = scheme.surfaceContainerLow) {
        Scaffold(
            containerColor = scheme.surfaceContainerLow,
            topBar = {
                Column {
                    TopAppBar(
                        colors = TopAppBarDefaults.topAppBarColors(
                            containerColor = scheme.surfaceContainerLow,
                            titleContentColor = scheme.onSurface,
                        ),
                        title = {
                            Text(
                                stringResource(R.string.settings_title),
                                style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                            )
                        },
                        navigationIcon = {
                            WorkspaceButton(
                                glyph = WorkspaceGlyph.BACK,
                                label = R.string.reader_back,
                                modifier = Modifier.padding(start = 6.dp),
                                onClick = viewModel::closeSettings,
                            )
                        },
                    )
                    HorizontalDivider(color = scheme.outlineVariant)
                }
            },
            snackbarHost = { SnackbarHost(snackbarHost) },
            contentWindowInsets = ScaffoldDefaults.contentWindowInsets.union(WindowInsets.ime),
        ) { insets ->
            val scrollState = rememberScrollState()
            Box(
                Modifier
                    .fillMaxSize()
                    .padding(insets)
                    .verticalScrollbar(scrollState)
                    .verticalScroll(scrollState),
                contentAlignment = Alignment.TopCenter,
            ) {
                if (tablet) {
                    Row(
                        Modifier
                            .widthIn(max = 1020.dp)
                            .fillMaxWidth()
                            .padding(horizontal = 24.dp, vertical = 20.dp),
                        horizontalArrangement = Arrangement.spacedBy(20.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Column(
                            Modifier.widthIn(min = 300.dp).weight(0.44f),
                            verticalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            AppearanceCard(settings, viewModel)
                            CacheCard(onClear = viewModel::clearCaches)
                            AboutCard(context, versionLabel) {
                                scope.launch { snackbarHost.showSnackbar(linkCopiedMessage) }
                            }
                        }
                        Column(
                            Modifier.weight(0.56f),
                            verticalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            AgentSettings(viewModel.agentProfiles)
                        }
                    }
                } else {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 14.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        if (agentFirst) {
                            AgentSettings(viewModel.agentProfiles)
                        }
                        AppearanceCard(settings, viewModel)
                        CacheCard(onClear = viewModel::clearCaches)
                        AboutCard(context, versionLabel) {
                            scope.launch { snackbarHost.showSnackbar(linkCopiedMessage) }
                        }
                        if (!agentFirst) {
                            AgentSettings(viewModel.agentProfiles)
                        }
                        Spacer(Modifier.height(14.dp))
                    }
                }
            }
        }
    }
}

@Composable
internal fun SettingsCard(
    title: String,
    trailing: (@Composable () -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(scheme.surfaceContainerLowest, shape)
            .border(1.dp, scheme.outlineVariant, shape)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                title,
                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                color = scheme.onSurface,
            )
            trailing?.invoke()
        }
        content()
    }
}

@Composable
internal fun <T> RecessedSegmentedRow(
    options: List<Pair<T, String>>,
    selectedValue: T,
    enabled: Boolean = true,
    onSelect: (T) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    val trackShape = RoundedCornerShape(10.dp)
    val thumbShape = RoundedCornerShape(8.dp)
    Row(
        Modifier
            .fillMaxWidth()
            .clip(trackShape)
            .background(scheme.surfaceContainerLow, trackShape)
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        options.forEach { (value, label) ->
            val isSelected = selectedValue == value
            val thumbBg = when {
                !isSelected -> Color.Transparent
                dark -> scheme.surfaceContainerHigh
                else -> scheme.surfaceContainerLowest
            }
            val borderMod = if (isSelected && !dark) {
                Modifier.border(1.dp, scheme.outlineVariant, thumbShape)
            } else Modifier
            Box(
                Modifier
                    .weight(1f)
                    .height(32.dp)
                    .clip(thumbShape)
                    .background(thumbBg)
                    .then(borderMod)
                    .semantics { selected = isSelected }
                    .clickable(enabled = enabled, role = Role.Tab) { onSelect(value) }
                    .padding(horizontal = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label,
                    style = MaterialTheme.typography.labelMedium.copy(
                        fontWeight = FontWeight.Medium,
                    ),
                    color = when {
                        !enabled -> scheme.onSurfaceVariant.copy(alpha = 0.38f)
                        isSelected -> scheme.onSurface
                        else -> scheme.onSurfaceVariant
                    },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun AppearanceCard(settings: AppSettings, viewModel: ReaderViewModel) {
    val scheme = MaterialTheme.colorScheme
    val themeOptions = listOf(
        ThemeMode.SYSTEM to stringResource(R.string.settings_theme_system),
        ThemeMode.LIGHT to stringResource(R.string.settings_theme_light),
        ThemeMode.DARK to stringResource(R.string.settings_theme_dark),
    )
    val fontOptions = listOf(
        ReaderFont.SANS to stringResource(R.string.settings_font_sans),
        ReaderFont.SERIF to stringResource(R.string.settings_font_serif),
        ReaderFont.MONO to stringResource(R.string.settings_font_mono),
    )
    val spacingOptions = listOf(
        ReaderSpacing.COMPACT to stringResource(R.string.settings_spacing_compact),
        ReaderSpacing.COMFORTABLE to stringResource(R.string.settings_spacing_comfortable),
        ReaderSpacing.RELAXED to stringResource(R.string.settings_spacing_relaxed),
    )
    SettingsCard(title = stringResource(R.string.settings_appearance)) {
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            RecessedSegmentedRow(themeOptions, settings.themeMode, onSelect = viewModel::setThemeMode)
        }
        FontSizeSection(
            currentSp = settings.fontSizeSp.roundToInt(),
            font = settings.readerFont,
            spacing = settings.readerSpacing,
            onChangeSp = { viewModel.setFontSizeSp(it.toFloat()) },
        )
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(
                stringResource(R.string.settings_body_font),
                style = MaterialTheme.typography.labelMedium,
                color = scheme.onSurfaceVariant,
            )
            RecessedSegmentedRow(fontOptions, settings.readerFont, onSelect = viewModel::setReaderFont)
        }
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(
                stringResource(R.string.settings_line_spacing),
                style = MaterialTheme.typography.labelMedium,
                color = scheme.onSurfaceVariant,
            )
            RecessedSegmentedRow(spacingOptions, settings.readerSpacing, onSelect = viewModel::setReaderSpacing)
        }
    }
}

@Composable
private fun FontSizeSection(
    currentSp: Int,
    font: ReaderFont,
    spacing: ReaderSpacing,
    onChangeSp: (Int) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val minSp = MIN_READER_BODY_SP.roundToInt()
    val maxSp = MAX_READER_BODY_SP.roundToInt()
    var pendingSp by remember(currentSp) { mutableIntStateOf(currentSp.coerceIn(minSp, maxSp)) }
    val decreaseDesc = stringResource(R.string.settings_font_decrease)
    val increaseDesc = stringResource(R.string.settings_font_increase)
    LaunchedEffect(pendingSp) {
        if (pendingSp != currentSp) {
            delay(180)
            onChangeSp(pendingSp)
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                stringResource(R.string.settings_font_size),
                style = MaterialTheme.typography.labelMedium,
                color = scheme.onSurfaceVariant,
            )
            Text(
                stringResource(R.string.settings_font_size_value, pendingSp),
                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                color = scheme.primary,
            )
        }
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            StepperSquareButton("−", decreaseDesc, enabled = pendingSp > minSp) {
                val next = (pendingSp - 1).coerceIn(minSp, maxSp)
                if (next != pendingSp) {
                    pendingSp = next
                    onChangeSp(next)
                }
            }
            Slider(
                value = pendingSp.toFloat(),
                onValueChange = { raw ->
                    val rounded = raw.roundToInt().coerceIn(minSp, maxSp)
                    if (rounded != pendingSp) pendingSp = rounded
                },
                onValueChangeFinished = {
                    if (pendingSp != currentSp) onChangeSp(pendingSp)
                },
                valueRange = minSp.toFloat()..maxSp.toFloat(),
                thumb = {
                    Box(
                        Modifier
                            .size(16.dp)
                            .clip(CircleShape)
                            .background(scheme.primary),
                    )
                },
                track = { sliderState ->
                    val fraction = ((sliderState.value - sliderState.valueRange.start) /
                        (sliderState.valueRange.endInclusive - sliderState.valueRange.start).coerceAtLeast(0.001f))
                        .coerceIn(0f, 1f)
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .height(4.dp)
                            .clip(CircleShape)
                            .background(scheme.surfaceContainerHigh),
                    ) {
                        Box(
                            Modifier
                                .fillMaxWidth(fraction)
                                .height(4.dp)
                                .clip(CircleShape)
                                .background(scheme.primary),
                        )
                    }
                },
                modifier = Modifier.weight(1f),
            )
            StepperSquareButton("+", increaseDesc, enabled = pendingSp < maxSp) {
                val next = (pendingSp + 1).coerceIn(minSp, maxSp)
                if (next != pendingSp) {
                    pendingSp = next
                    onChangeSp(next)
                }
            }
        }
        HorizontalDivider(color = scheme.outlineVariant, modifier = Modifier.padding(top = 2.dp))
        val previewFamily = when (font) {
            ReaderFont.SERIF -> FontFamily.Serif
            ReaderFont.MONO -> FontFamily.Monospace
            ReaderFont.SANS -> FontFamily.SansSerif
        }
        Text(
            stringResource(R.string.settings_font_preview_sample),
            color = scheme.onSurface,
            fontFamily = previewFamily,
            fontSize = (pendingSp - 1).coerceAtLeast(12).sp,
            lineHeight = ((pendingSp - 1).coerceAtLeast(12) * spacing.multiplier).sp,
            modifier = Modifier.padding(top = 2.dp),
        )
    }
}

@Composable
private fun StepperSquareButton(
    symbol: String,
    description: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(9.dp)
    Box(
        Modifier
            .size(32.dp)
            .clip(shape)
            .background(scheme.surfaceContainerLow, shape)
            .border(1.dp, scheme.outlineVariant, shape)
            .semantics { contentDescription = description }
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            symbol,
            style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
            color = if (enabled) scheme.onSurface else scheme.onSurfaceVariant.copy(alpha = 0.38f),
        )
    }
}

@Composable
private fun CacheCard(onClear: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    SettingsCard(title = stringResource(R.string.settings_cache)) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                stringResource(R.string.settings_cache_desc),
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodySmall,
                color = scheme.onSurfaceVariant,
            )
            OutlinedButton(
                onClick = onClear,
                shape = RoundedCornerShape(9.dp),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
                modifier = Modifier.height(34.dp),
            ) {
                Text(
                    stringResource(R.string.settings_clear_cache),
                    style = MaterialTheme.typography.labelMedium,
                )
            }
        }
    }
}

@Composable
private fun AboutCard(
    context: Context,
    versionLabel: String,
    onCopied: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val repoUrl = stringResource(R.string.settings_repository_url)
    SettingsCard(title = stringResource(R.string.settings_about)) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                stringResource(R.string.app_name),
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                color = scheme.onSurface,
            )
            if (versionLabel.isNotBlank()) {
                Text(
                    "${stringResource(R.string.settings_version)} · $versionLabel",
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                )
            }
            Text(
                "${stringResource(R.string.settings_license)} · ${stringResource(R.string.settings_license_value)}",
                style = MaterialTheme.typography.bodySmall,
                color = scheme.onSurfaceVariant,
            )
        }
        HorizontalDivider(color = scheme.outlineVariant)
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(
                Modifier
                    .weight(1f)
                    .clickable { openOrCopyUrl(context, repoUrl, onCopied) },
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    stringResource(R.string.settings_repository),
                    style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                    color = scheme.onSurface,
                )
                Text(
                    repoUrl.removePrefix("https://"),
                    style = MaterialTheme.typography.labelSmall,
                    color = scheme.primary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            TextButton(onClick = {
                copyUrl(context, repoUrl)
                onCopied()
            }) {
                Text(
                    stringResource(R.string.settings_copy_link),
                    style = MaterialTheme.typography.labelMedium,
                )
            }
        }
    }
}

private fun appVersionLabel(context: Context): String = try {
    val info = context.packageManager.getPackageInfo(context.packageName, 0)
    val versionName = info.versionName ?: ""
    val versionCode = PackageInfoCompat.getLongVersionCode(info)
    if (versionName.isNotBlank()) "$versionName ($versionCode)" else "$versionCode"
} catch (_: Exception) {
    ""
}

private fun copyUrl(context: Context, url: String) {
    val clipboard = context.getSystemService(ClipboardManager::class.java)
    clipboard?.setPrimaryClip(ClipData.newPlainText("Hortus", url))
}

private fun openOrCopyUrl(context: Context, url: String, onCopiedFallback: () -> Unit) {
    val launched = runCatching {
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(intent)
    }.isSuccess
    if (!launched) {
        copyUrl(context, url)
        onCopiedFallback()
    }
}
