// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

// 克制的自然绿灰纸墨配色：以 surfaceContainerLowest 承载正文/分组卡片，surfaceContainerLow 承载侧栏与底面。
private val LightColors = lightColorScheme(
    primary = Color(0xFF2B5B4A),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFDFECE5),
    onPrimaryContainer = Color(0xFF133529),
    secondary = Color(0xFF43504A),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFDDE9E3),
    onSecondaryContainer = Color(0xFF233830),
    tertiary = Color(0xFF8A5306),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFFDF5E8),
    onTertiaryContainer = Color(0xFF5A3503),
    background = Color(0xFFF3F5F3),
    onBackground = Color(0xFF171C19),
    surface = Color(0xFFFFFFFF),
    onSurface = Color(0xFF171C19),
    surfaceVariant = Color(0xFFECF1EE),
    onSurfaceVariant = Color(0xFF43504A),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF3F5F3),
    surfaceContainer = Color(0xFFEAEFEA),
    surfaceContainerHigh = Color(0xFFDFE6E1),
    surfaceContainerHighest = Color(0xFFD6DFD9),
    outline = Color(0xFFD1D7D3),
    outlineVariant = Color(0xFFE6EAE7),
    error = Color(0xFFB42B23),
    onError = Color(0xFFFFFFFF),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFF84C4AC),
    onPrimary = Color(0xFF0C291F),
    primaryContainer = Color(0xFF1D382F),
    onPrimaryContainer = Color(0xFFD2EBE1),
    secondary = Color(0xFFA2B0A9),
    onSecondary = Color(0xFF1B2B24),
    secondaryContainer = Color(0xFF263830),
    onSecondaryContainer = Color(0xFFCFE3DA),
    tertiary = Color(0xFFE6B86E),
    onTertiary = Color(0xFF3A2404),
    tertiaryContainer = Color(0xFF302719),
    onTertiaryContainer = Color(0xFFF5D8A8),
    background = Color(0xFF181C1A),
    onBackground = Color(0xFFE6ECE9),
    surface = Color(0xFF121514),
    onSurface = Color(0xFFE6ECE9),
    surfaceVariant = Color(0xFF202624),
    onSurfaceVariant = Color(0xFFA2B0A9),
    surfaceContainerLowest = Color(0xFF121514),
    surfaceContainerLow = Color(0xFF181C1A),
    surfaceContainer = Color(0xFF1E2321),
    surfaceContainerHigh = Color(0xFF262D2A),
    surfaceContainerHighest = Color(0xFF2F3834),
    outline = Color(0xFF3A413E),
    outlineVariant = Color(0xFF282E2B),
    error = Color(0xFFF2B4B0),
    onError = Color(0xFF5D1310),
)

internal object HortusPaletteTokens {
    val lightPaper = Color(0xFFFFFFFF)
    val lightChrome = Color(0xFFF3F5F3)
    val lightSurfaceContainer = Color(0xFFEAEFEA)
    val lightSurfaceHigh = Color(0xFFDFE6E1)
    val lightInk = Color(0xFF171C19)
    val lightInkSecondary = Color(0xFF43504A)
    val lightInkMuted = Color(0xFF526059)
    val lightPrimary = Color(0xFF2B5B4A)
    val lightPrimaryContainer = Color(0xFFDFECE5)

    val darkPaper = Color(0xFF121514)
    val darkChrome = Color(0xFF181C1A)
    val darkSurfaceContainer = Color(0xFF1E2321)
    val darkSurfaceHigh = Color(0xFF262D2A)
    val darkInk = Color(0xFFE6ECE9)
    val darkInkSecondary = Color(0xFFA2B0A9)
    val darkInkMuted = Color(0xFF93A29A)
    val darkPrimary = Color(0xFF84C4AC)
    val darkPrimaryContainer = Color(0xFF1D382F)

    val lightTreeFolder = Color(0xFF547E9E)
    val darkTreeFolder = Color(0xFF7CA8C9)
    val lightTreeMd = Color(0xFF596660)
    val darkTreeMd = Color(0xFF9AA8A1)
    val lightTreeMmd = Color(0xFF19776E)
    val darkTreeMmd = Color(0xFF4CC9B8)
    val lightTreeConfig = Color(0xFF7B6A4D)
    val darkTreeConfig = Color(0xFFC4B18D)

    val lightSuccess = Color(0xFF1D6842)
    val lightSuccessSoft = Color(0xFFEBF5EF)
    val lightSuccessBorder = Color(0x381D6842)
    val darkSuccess = Color(0xFF7BD0A5)
    val darkSuccessSoft = Color(0x1C7BD0A5)
    val darkSuccessBorder = Color(0x3D7BD0A5)

    val lightAmber = Color(0xFF8A5306)
    val lightAmberSoft = Color(0xFFFDF5E8)
    val lightAmberBorder = Color(0x388A5306)
    val darkAmber = Color(0xFFE6B86E)
    val darkAmberSoft = Color(0x1CE6B86E)
    val darkAmberBorder = Color(0x3DE6B86E)

    val lightDanger = Color(0xFFB42B23)
    val lightDangerSoft = Color(0x17B42B23)
    val darkDanger = Color(0xFFF2B4B0)
    val darkDangerSoft = Color(0x24F2B4B0)

    val lightInfo = Color(0xFF245282)
    val lightInfoSoft = Color(0xFFEEF4FA)
    val lightInfoBorder = Color(0x33245282)
    val darkInfo = Color(0xFF8BBCE8)
    val darkInfoSoft = Color(0x1C8BBCE8)
    val darkInfoBorder = Color(0x388BBCE8)
}

@Composable
fun HortusTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    MaterialTheme(
        colorScheme = if (darkTheme) DarkColors else LightColors,
        content = content,
    )
}
