// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.reader.ui.WorkspaceButton
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon

internal enum class HortusBannerTone {
    Neutral,
    Info,
    Warning,
    Danger,
    Success,
}

@Composable
internal fun HortusCompactTextField(
    value: String,
    onValueChange: (String) -> Unit,
    contentDescription: String,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    leadingGlyph: WorkspaceGlyph? = null,
    enabled: Boolean = true,
    isError: Boolean = false,
    height: Dp = 34.dp,
    horizontalPadding: Dp = 10.dp,
    containerColor: Color? = null,
    focusedContainerColor: Color? = null,
    showBorder: Boolean = true,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    focusRequester: FocusRequester? = null,
    onClear: (() -> Unit)? = null,
    clearButtonLabel: Int = R.string.search_clear,
    trailingContent: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    var focused by remember { mutableStateOf(false) }
    val baseModifier = modifier
        .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
        .onFocusChanged { focused = it.isFocused }
        .semantics { this.contentDescription = contentDescription }
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        enabled = enabled,
        singleLine = true,
        textStyle = MaterialTheme.typography.bodySmall.copy(
            color = if (enabled) scheme.onSurface else scheme.onSurfaceVariant,
        ),
        cursorBrush = SolidColor(if (isError) scheme.error else scheme.primary),
        keyboardOptions = keyboardOptions,
        keyboardActions = keyboardActions,
        visualTransformation = visualTransformation,
        modifier = baseModifier,
        decorationBox = { inner ->
            CompactTextFieldFrame(
                isEmpty = value.isEmpty(),
                focused = focused,
                isError = isError,
                placeholder = placeholder,
                leadingGlyph = leadingGlyph,
                height = height,
                horizontalPadding = horizontalPadding,
                containerColor = containerColor,
                focusedContainerColor = focusedContainerColor,
                showBorder = showBorder,
                onClear = onClear,
                clearButtonLabel = clearButtonLabel,
                trailingContent = trailingContent,
                inner = inner,
            )
        },
    )
}

@Composable
internal fun HortusCompactTextField(
    value: TextFieldValue,
    onValueChange: (TextFieldValue) -> Unit,
    contentDescription: String,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    leadingGlyph: WorkspaceGlyph? = null,
    enabled: Boolean = true,
    isError: Boolean = false,
    height: Dp = 34.dp,
    horizontalPadding: Dp = 10.dp,
    containerColor: Color? = null,
    focusedContainerColor: Color? = null,
    showBorder: Boolean = true,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    focusRequester: FocusRequester? = null,
    onClear: (() -> Unit)? = null,
    clearButtonLabel: Int = R.string.search_clear,
    trailingContent: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    var focused by remember { mutableStateOf(false) }
    val baseModifier = modifier
        .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
        .onFocusChanged { focused = it.isFocused }
        .semantics { this.contentDescription = contentDescription }
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        enabled = enabled,
        singleLine = true,
        textStyle = MaterialTheme.typography.bodySmall.copy(
            color = if (enabled) scheme.onSurface else scheme.onSurfaceVariant,
        ),
        cursorBrush = SolidColor(if (isError) scheme.error else scheme.primary),
        keyboardOptions = keyboardOptions,
        keyboardActions = keyboardActions,
        visualTransformation = visualTransformation,
        modifier = baseModifier,
        decorationBox = { inner ->
            CompactTextFieldFrame(
                isEmpty = value.text.isEmpty(),
                focused = focused,
                isError = isError,
                placeholder = placeholder,
                leadingGlyph = leadingGlyph,
                height = height,
                horizontalPadding = horizontalPadding,
                containerColor = containerColor,
                focusedContainerColor = focusedContainerColor,
                showBorder = showBorder,
                onClear = onClear,
                clearButtonLabel = clearButtonLabel,
                trailingContent = trailingContent,
                inner = inner,
            )
        },
    )
}

@Composable
private fun CompactTextFieldFrame(
    isEmpty: Boolean,
    focused: Boolean,
    isError: Boolean,
    placeholder: String?,
    leadingGlyph: WorkspaceGlyph?,
    height: Dp,
    horizontalPadding: Dp,
    containerColor: Color?,
    focusedContainerColor: Color?,
    showBorder: Boolean,
    onClear: (() -> Unit)?,
    clearButtonLabel: Int,
    trailingContent: (@Composable () -> Unit)?,
    inner: @Composable () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val shape = MaterialTheme.shapes.small
    val bg = when {
        focused && focusedContainerColor != null -> focusedContainerColor
        containerColor != null -> containerColor
        else -> scheme.surfaceContainerLowest
    }
    val borderColor = when {
        isError -> scheme.error
        focused -> scheme.primary
        else -> scheme.outlineVariant
    }
    val endPadding = if ((!isEmpty && onClear != null) || trailingContent != null) 4.dp else horizontalPadding
    Row(
        Modifier
            .fillMaxWidth()
            .height(height)
            .clip(shape)
            .background(bg, shape)
            .then(if (showBorder || isError || focused) Modifier.border(1.dp, borderColor, shape) else Modifier)
            .padding(start = horizontalPadding, end = endPadding),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leadingGlyph != null) {
            WorkspaceIcon(
                leadingGlyph,
                Modifier.size(15.dp),
                scheme.onSurfaceVariant,
            )
            Spacer(Modifier.width(7.dp))
        }
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            if (isEmpty && !placeholder.isNullOrEmpty()) {
                Text(
                    placeholder,
                    style = MaterialTheme.typography.bodySmall,
                    color = scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            inner()
        }
        if (!isEmpty && onClear != null) {
            WorkspaceButton(
                glyph = WorkspaceGlyph.CLOSE,
                label = clearButtonLabel,
                size = 24.dp,
                iconSize = 14.dp,
                onClick = onClear,
            )
        }
        trailingContent?.invoke()
    }
}

@Composable
internal fun HortusBanner(
    message: String,
    tone: HortusBannerTone,
    modifier: Modifier = Modifier,
    icon: WorkspaceGlyph? = null,
    rounded: Boolean = false,
    showBottomDivider: Boolean = false,
    horizontalPadding: Dp = 14.dp,
    verticalPadding: Dp = 9.dp,
    maxLines: Int = Int.MAX_VALUE,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
    onDismiss: (() -> Unit)? = null,
    dismissLabel: Int = R.string.agent_history_dismiss,
) {
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    val (bg, fg, borderColor) = when (tone) {
        HortusBannerTone.Neutral -> Triple(scheme.surfaceVariant, scheme.onSurfaceVariant, scheme.outlineVariant)
        HortusBannerTone.Info -> if (dark) {
            Triple(HortusPaletteTokens.darkInfoSoft, HortusPaletteTokens.darkInfo, HortusPaletteTokens.darkInfoBorder)
        } else {
            Triple(HortusPaletteTokens.lightInfoSoft, HortusPaletteTokens.lightInfo, HortusPaletteTokens.lightInfoBorder)
        }
        HortusBannerTone.Warning -> if (dark) {
            Triple(HortusPaletteTokens.darkAmberSoft, HortusPaletteTokens.darkAmber, HortusPaletteTokens.darkAmberBorder)
        } else {
            Triple(HortusPaletteTokens.lightAmberSoft, HortusPaletteTokens.lightAmber, HortusPaletteTokens.lightAmberBorder)
        }
        HortusBannerTone.Danger -> if (dark) {
            Triple(HortusPaletteTokens.darkDangerSoft, HortusPaletteTokens.darkDanger, scheme.error.copy(alpha = 0.28f))
        } else {
            Triple(HortusPaletteTokens.lightDangerSoft, HortusPaletteTokens.lightDanger, scheme.error.copy(alpha = 0.24f))
        }
        HortusBannerTone.Success -> if (dark) {
            Triple(HortusPaletteTokens.darkSuccessSoft, HortusPaletteTokens.darkSuccess, HortusPaletteTokens.darkSuccessBorder)
        } else {
            Triple(HortusPaletteTokens.lightSuccessSoft, HortusPaletteTokens.lightSuccess, HortusPaletteTokens.lightSuccessBorder)
        }
    }
    val shape = MaterialTheme.shapes.small
    val containerMod = if (rounded) {
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(bg, shape)
            .border(1.dp, borderColor, shape)
    } else {
        Modifier
            .fillMaxWidth()
            .background(bg)
    }
    Column(modifier) {
        Row(
            containerMod.padding(
                start = horizontalPadding,
                end = if (onDismiss != null) 4.dp else horizontalPadding,
                top = verticalPadding,
                bottom = verticalPadding,
            ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (icon != null) {
                WorkspaceIcon(icon, Modifier.size(16.dp), fg)
            }
            Text(
                message,
                modifier = Modifier.weight(1f),
                style = if (rounded) MaterialTheme.typography.labelMedium else MaterialTheme.typography.bodySmall,
                color = fg,
                maxLines = maxLines,
                overflow = if (maxLines < Int.MAX_VALUE) TextOverflow.Ellipsis else TextOverflow.Clip,
            )
            if (actionLabel != null && onAction != null) {
                Box(
                    Modifier
                        .height(28.dp)
                        .clip(shape)
                        .background(scheme.primaryContainer)
                        .clickable(role = Role.Button, onClick = onAction)
                        .padding(horizontal = 11.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        actionLabel,
                        style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                        color = scheme.onPrimaryContainer,
                        maxLines = 1,
                    )
                }
            }
            if (onDismiss != null) {
                WorkspaceButton(
                    glyph = WorkspaceGlyph.CLOSE,
                    label = dismissLabel,
                    size = 26.dp,
                    iconSize = 15.dp,
                    onClick = onDismiss,
                )
            }
        }
        if (showBottomDivider) {
            HorizontalDivider(color = borderColor)
        }
    }
}

@Composable
internal fun HortusEmptyState(
    message: String,
    modifier: Modifier = Modifier,
    centered: Boolean = false,
    icon: WorkspaceGlyph? = null,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        modifier = if (centered) modifier.fillMaxSize().padding(32.dp) else modifier.fillMaxWidth().padding(16.dp),
        horizontalAlignment = if (centered) Alignment.CenterHorizontally else Alignment.Start,
        verticalArrangement = if (centered) Arrangement.Center else Arrangement.spacedBy(6.dp),
    ) {
        if (icon != null) {
            WorkspaceIcon(icon, Modifier.size(20.dp), scheme.onSurfaceVariant.copy(alpha = 0.72f))
            Spacer(Modifier.height(4.dp))
        }
        Text(
            message,
            style = if (centered) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.bodySmall,
            color = scheme.onSurfaceVariant,
        )
        if (actionLabel != null && onAction != null) {
            TextButton(onClick = onAction) {
                Text(actionLabel)
            }
        }
    }
}
