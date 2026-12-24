// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.DebugProbes.debugDiagramRect
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.SceneData
import io.github.groundgrounder.hortus.core.model.DiagramItem
import io.github.groundgrounder.hortus.core.model.DiagramRenderResult
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.render.DiagramPreviewCache
import io.github.groundgrounder.hortus.reader.render.DiagramStateBus
import io.github.groundgrounder.hortus.reader.render.SceneRenderer
import io.github.groundgrounder.hortus.reader.render.diagramUnitScale
import io.github.groundgrounder.hortus.reader.render.previewDrawZoom
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.ceil
import kotlin.math.max

@Composable
internal fun DiagramBlock(
    item: DiagramItem,
    engineText: String,
    contentWidth: Int,
    bodySizePx: Float,
    dark: Boolean,
    palette: ReaderPalette,
    renderBridge: ItemRenderBridge,
    vaultPath: String,
    notePath: String,
    revision: Long,
    onFocus: (DiagramItem, SceneData, List<String>) -> Unit,
    modifier: Modifier = Modifier,
) {
    var collapsed by remember(vaultPath, item.documentKey, item.ordinal) {
        mutableStateOf<List<String>?>(null)
    }
    var result by remember(vaultPath, item.documentKey, item.ordinal) {
        mutableStateOf<DiagramRenderResult?>(null)
    }
    LaunchedEffect(vaultPath, item.documentKey, item.ordinal, DiagramStateBus.version) {
        collapsed = DiagramStateBus.nodes(vaultPath, notePath, item.ordinal)
            ?: renderBridge.collapsedNodes(vaultPath, notePath, item.ordinal)
    }
    val density = LocalDensity.current.density
    val unitScale = diagramUnitScale(bodySizePx, density)
    val layoutWidth = (contentWidth / unitScale).toDouble()
    LaunchedEffect(
        vaultPath,
        item.documentKey,
        item.ordinal,
        revision,
        engineText.hashCode(),
        contentWidth,
        bodySizePx,
        dark,
        collapsed,
        item.source,
    ) {
        val current = collapsed ?: return@LaunchedEffect
        result = renderBridge.renderDiagram(
            vaultPath = vaultPath,
            documentKey = item.documentKey,
            engineText = engineText,
            mmd = item.mmd,
            ordinal = item.ordinal,
            width = layoutWidth,
            dark = dark,
            collapsed = current,
            revision = revision,
            previewContentWidthPx = contentWidth,
            previewUnitScale = unitScale,
        )
    }
    val scene = result?.scene
    val drawZoom = if (scene != null) {
        previewDrawZoom(scene.width, contentWidth, unitScale)
    } else {
        unitScale
    }
    if (DebugProbes.enabled) {
        LaunchedEffect(result) {
            result?.failure?.takeIf { it.isNotBlank() }?.let { reason ->
                DebugProbes.recordDiagramFailure("${item.documentKey}#${item.ordinal}", item.ordinal, reason)
            }
        }
        DisposableEffect(item.documentKey, item.ordinal) {
            DebugProbes.onDiagramComposed(1)
            onDispose {
                DebugProbes.onDiagramComposed(-1)
            }
        }
    }
    val canvasHeight = if (scene != null) {
        max(1, ceil(scene.height.toFloat() * drawZoom).toInt())
    } else {
        (120 * density).toInt()
    }
    val composeDensity = LocalDensity.current
    val verticalPaddingDp = remember(bodySizePx, composeDensity.density) {
        with(composeDensity) {
            ReaderTypographyMetrics.compute(bodySizePx, composeDensity.density, 1f).blockMediaPaddingPx.toDp()
        }
    }
    Box(modifier.fillMaxWidth().padding(vertical = verticalPaddingDp)) {
        if (scene != null) {
            val key = buildString {
                append(vaultPath).append('|')
                append(item.documentKey).append('#').append(item.ordinal)
                append('@').append(contentWidth).append('/').append(dark)
                append('/').append(palette.textArgb)
                append('/').append(unitScale).append('/').append(drawZoom)
                append('/').append(collapsed.orEmpty().joinToString(","))
                append('/').append(revision).append(':').append(engineText.hashCode())
            }
            var cachedPreview by remember(key) { mutableStateOf<Pair<String, Bitmap>?>(null) }
            LaunchedEffect(scene, key, contentWidth, canvasHeight, drawZoom, palette.textArgb) {
                val rendered = withContext(Dispatchers.Default) {
                    DiagramPreviewCache.bitmap(
                        key,
                        scene,
                        contentWidth,
                        canvasHeight,
                        drawZoom,
                        palette.textArgb,
                    )
                }
                if (rendered != null) {
                    cachedPreview = key to rendered
                }
            }
            val previewBitmap = cachedPreview?.takeIf { it.first == key }?.second
            if (DebugProbes.enabled) {
                LaunchedEffect(scene, key) {
                    DebugProbes.recordInlinePreview(
                        "diagram:${item.documentKey}:${item.ordinal}",
                        scene,
                        collapsed.orEmpty(),
                        key,
                        canvasHeight.toFloat(),
                        layoutWidth,
                        unitScale,
                        drawZoom,
                    )
                }
            }
            Canvas(
                Modifier
                    .fillMaxWidth()
                    .height(with(LocalDensity.current) { canvasHeight.toDp() })
                    .debugDiagramRect("diagram:${item.documentKey}:${item.ordinal}")
                    .pointerInput(scene, collapsed) {
                        detectTapGestures {
                            onFocus(item, scene, collapsed.orEmpty())
                        }
                    },
            ) {
                drawIntoCanvas { canvas ->
                    if (previewBitmap != null && !previewBitmap.isRecycled) {
                        canvas.nativeCanvas.drawBitmap(previewBitmap, 0f, 0f, null)
                        DebugProbes.onDiagramPreviewReplayed()
                    } else {
                        SceneRenderer.draw(
                            canvas.nativeCanvas,
                            scene,
                            palette.textArgb,
                            zoom = drawZoom,
                        )
                    }
                }
            }
        } else {
            val failure = result?.failure
            Column(
                Modifier
                    .fillMaxWidth()
                    .background(palette.codeBackground, RoundedCornerShape(8.dp))
                    .padding(12.dp),
            ) {
                Text(
                    stringResource(R.string.diagram_source),
                    style = MaterialTheme.typography.labelMedium,
                    color = palette.muted,
                )
                Text(
                    engineText.substring(
                        item.sourceStart.coerceIn(0, engineText.length),
                        (item.sourceStart + item.sourceLength).coerceIn(0, engineText.length),
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = palette.text,
                )
                if (failure != null) {
                    Text(
                        localizedRenderError(LocalContext.current, failure),
                        style = MaterialTheme.typography.labelSmall,
                        color = palette.error,
                    )
                }
            }
        }
    }
}
