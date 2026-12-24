// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.model

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import io.github.groundgrounder.hortus.core.settings.DEFAULT_READER_BODY_SP
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens

internal const val READER_BODY_SP = DEFAULT_READER_BODY_SP

@Immutable
internal data class ReaderPalette(
    val text: Color,
    val muted: Color,
    val accent: Color,
    val codeBackground: Color,
    val codeHeaderBackground: Color,
    val highlight: Color,
    val tagBackground: Color,
    val quoteBackground: Color,
    val calloutBackground: Color,
    val rule: Color,
    val error: Color,
    val surface: Color,
    val chrome: Color,
    val dark: Boolean = false,
) {
    val textArgb: Int get() = text.toArgb()
    val mutedArgb: Int get() = muted.toArgb()
    val accentArgb: Int get() = accent.toArgb()
    val errorArgb: Int get() = error.toArgb()
    val codeBackgroundArgb: Int get() = codeBackground.toArgb()
    val codeHeaderBackgroundArgb: Int get() = codeHeaderBackground.toArgb()
    val ruleArgb: Int get() = rule.toArgb()
}

@Composable
internal fun readerPalette(): ReaderPalette {
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    return ReaderPalette(
        text = scheme.onSurface,
        muted = scheme.onSurfaceVariant,
        accent = scheme.primary,
        codeBackground = if (dark) HortusPaletteTokens.darkCodeBackground else HortusPaletteTokens.lightCodeBackground,
        codeHeaderBackground = if (dark) HortusPaletteTokens.darkCodeHeaderBackground else HortusPaletteTokens.lightCodeHeaderBackground,
        highlight = if (dark) HortusPaletteTokens.darkHighlight else HortusPaletteTokens.lightHighlight,
        tagBackground = scheme.primaryContainer,
        quoteBackground = scheme.surfaceContainerLow,
        calloutBackground = if (dark) HortusPaletteTokens.darkSuccessSoft else HortusPaletteTokens.lightSuccessSoft,
        rule = scheme.outlineVariant,
        error = scheme.error,
        surface = scheme.surfaceContainerLowest,
        chrome = scheme.surfaceContainerLow,
        dark = dark,
    )
}

internal fun calloutAccent(kind: String, palette: ReaderPalette): Color = when (kind) {
    "warning", "caution", "attention" -> if (palette.dark) HortusPaletteTokens.darkAmber else HortusPaletteTokens.lightAmber
    "danger", "error", "bug", "failure" -> palette.error
    "success", "check", "done", "tip", "hint" -> if (palette.dark) HortusPaletteTokens.darkSuccess else HortusPaletteTokens.lightSuccess
    "important", "info", "note" -> if (palette.dark) HortusPaletteTokens.darkInfo else HortusPaletteTokens.lightInfo
    "question", "help", "faq" -> if (palette.dark) HortusPaletteTokens.darkCalloutQuestion else HortusPaletteTokens.lightCalloutQuestion
    "example" -> if (palette.dark) HortusPaletteTokens.darkCalloutExample else HortusPaletteTokens.lightCalloutExample
    else -> palette.accent
}

internal fun calloutBackground(kind: String, palette: ReaderPalette): Color = when (kind) {
    "warning", "caution", "attention" -> if (palette.dark) HortusPaletteTokens.darkAmberSoft else HortusPaletteTokens.lightAmberSoft
    "danger", "error", "bug", "failure" -> if (palette.dark) HortusPaletteTokens.darkDangerSoft else HortusPaletteTokens.lightDangerSoft
    "success", "check", "done", "tip", "hint" -> if (palette.dark) HortusPaletteTokens.darkSuccessSoft else HortusPaletteTokens.lightSuccessSoft
    "important", "info", "note" -> if (palette.dark) HortusPaletteTokens.darkInfoSoft else HortusPaletteTokens.lightInfoSoft
    else -> calloutAccent(kind, palette).copy(alpha = if (palette.dark) 0.12f else 0.08f)
}

internal fun calloutBorder(kind: String, palette: ReaderPalette): Color = when (kind) {
    "warning", "caution", "attention" -> if (palette.dark) HortusPaletteTokens.darkAmberBorder else HortusPaletteTokens.lightAmberBorder
    "danger", "error", "bug", "failure" -> palette.error.copy(alpha = 0.24f)
    "success", "check", "done", "tip", "hint" -> if (palette.dark) HortusPaletteTokens.darkSuccessBorder else HortusPaletteTokens.lightSuccessBorder
    "important", "info", "note" -> if (palette.dark) HortusPaletteTokens.darkInfoBorder else HortusPaletteTokens.lightInfoBorder
    else -> calloutAccent(kind, palette).copy(alpha = 0.22f)
}

internal fun Color.toArgbCompat(): Int = android.graphics.Color.argb(
    (alpha * 255).toInt().coerceIn(0, 255),
    (red * 255).toInt().coerceIn(0, 255),
    (green * 255).toInt().coerceIn(0, 255),
    (blue * 255).toInt().coerceIn(0, 255),
)
