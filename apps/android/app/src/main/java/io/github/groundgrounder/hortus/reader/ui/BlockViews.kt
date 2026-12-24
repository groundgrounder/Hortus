// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.graphics.Paint
import android.graphics.Typeface
import android.text.Layout
import android.text.SpannableString
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.style.BackgroundColorSpan
import android.text.style.ForegroundColorSpan
import android.text.style.RelativeSizeSpan
import android.text.style.ReplacementSpan
import android.text.style.StrikethroughSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import android.text.style.UnderlineSpan
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.core.MathBlock
import io.github.groundgrounder.hortus.core.MediaBlock
import io.github.groundgrounder.hortus.core.MediaRun
import io.github.groundgrounder.hortus.core.model.LoadedImage
import io.github.groundgrounder.hortus.core.model.MASK_EMPHASIS
import io.github.groundgrounder.hortus.core.model.MASK_HIGHLIGHT
import io.github.groundgrounder.hortus.core.model.MASK_INLINE_CODE
import io.github.groundgrounder.hortus.core.model.MASK_LINK
import io.github.groundgrounder.hortus.core.model.MASK_QUOTE
import io.github.groundgrounder.hortus.core.model.MASK_STRIKE
import io.github.groundgrounder.hortus.core.model.MASK_STRONG
import io.github.groundgrounder.hortus.core.model.TextLink
import io.github.groundgrounder.hortus.reader.editor.EditorHeavyDocPolicy
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.model.toArgbCompat
import io.github.groundgrounder.hortus.reader.render.MathRenderResult
import io.github.groundgrounder.hortus.reader.render.PreparedMath
import io.github.groundgrounder.hortus.reader.render.mathInlinePadding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min

private class CellMathSpan(
    private val prepared: PreparedMath?,
    private val fallback: String,
    private val errorColor: Int,
) : ReplacementSpan() {
    private val padding = prepared?.let { mathInlinePadding(it.em) } ?: 0f
    private var fallbackPaint: Paint? = null

    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
        val content = prepared?.width ?: paint.measureText(fallback)
        if (prepared != null && fm != null) {
            val ascent = ceil(prepared.ascent).toInt()
            val descent = ceil(prepared.descent).toInt()
            if (fm.ascent > -ascent) fm.ascent = -ascent
            if (fm.top > -ascent) fm.top = -ascent
            if (fm.descent < descent) fm.descent = descent
            if (fm.bottom < descent) fm.bottom = descent
        }
        return ceil(content + padding * 2f).toInt()
    }

    override fun draw(
        canvas: android.graphics.Canvas,
        text: CharSequence,
        start: Int,
        end: Int,
        x: Float,
        top: Int,
        baseline: Int,
        bottom: Int,
        paint: Paint,
    ) {
        if (prepared != null) {
            prepared.draw(canvas, x + padding, baseline - prepared.ascent, paint.color)
        } else {
            val drawPaint = fallbackPaint ?: Paint(paint).also { fallbackPaint = it }
            drawPaint.set(paint)
            drawPaint.color = errorColor
            canvas.drawText(fallback, x, baseline.toFloat(), drawPaint)
        }
    }
}

internal data class TableLayout(
    val layouts: List<StaticLayout>,
    val rowHeights: List<Float>,
    val totalHeight: Float,
    val totalWidth: Float,
)

@Composable
internal fun TableBlockView(
    media: MediaBlock,
    contentWidth: Int,
    bodySizePx: Float,
    palette: ReaderPalette,
    renderBridge: ItemRenderBridge,
    notePath: String,
    onLink: (TextLink) -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val composeDensity = LocalDensity.current
    val density = composeDensity.density
    val tableFontSize = bodySizePx * 0.94f
    val mathResults = remember(media.blockId, media.displayStart, tableFontSize) {
        mutableStateMapOf<String, MathRenderResult>()
    }
    var cellLinks by remember(media.blockId, media.displayStart, media.cells) {
        mutableStateOf<List<List<TextLink>>>(emptyList())
    }
    LaunchedEffect(media.blockId, media.columns, media.cells, tableFontSize) {
        val formulas = media.cells.flatMap { it.math }
        val pending = formulas.filter { cellMathKey(it) !in mathResults }
        if (pending.isNotEmpty()) {
            val values = renderBridge.prepareMath(pending, tableFontSize)
            pending.forEachIndexed { index, formula ->
                values.getOrNull(index)?.let { mathResults[cellMathKey(formula)] = it }
            }
        }
        val hasLinkRuns = media.cells.any { cell -> cell.runs.any { it.mask.toInt() and MASK_LINK != 0 } }
        cellLinks = if (hasLinkRuns) {
            withContext(Dispatchers.Default) {
                TableCellLinks.extractAll(media)
            }
        } else {
            emptyList()
        }
    }
    val prepared = remember(media, contentWidth, palette, tableFontSize, mathResults.size, cellLinks, density) {
        buildTable(media, tableFontSize, palette, density, mathResults, cellLinks)
    }
    val failures = media.cells.flatMap { cell ->
        cell.math.mapNotNull { formula ->
            val result = mathResults[cellMathKey(formula)]
            if (result != null && result.prepared == null && result.reason != null) formula to result.reason else null
        }
    }
    if (DebugProbes.enabled) {
        LaunchedEffect(prepared, media, notePath, density) {
            DebugProbes.recordTableLayout(
                media = media,
                notePath = notePath,
                density = density,
                layouts = prepared.layouts,
                rowHeights = prepared.rowHeights,
                mathResults = mathResults,
            )
        }
    }
    val totalTableWidthPx = prepared.totalWidth
    val needsHorizontalScroll = totalTableWidthPx > contentWidth.toFloat()
    val tableWidthDp = with(composeDensity) { max(contentWidth.toFloat(), totalTableWidthPx).toDp() }
    val tableHeightDp = with(composeDensity) { prepared.totalHeight.toDp() }
    val accessibilityLinks = remember(media.cells, cellLinks) {
        buildList {
            cellLinks.forEachIndexed { cellIndex, links ->
                val text = media.cells.getOrNull(cellIndex)?.text.orEmpty()
                for (link in links) {
                    val label = text.substring(
                        link.start.coerceIn(0, text.length),
                        link.end.coerceIn(0, text.length),
                    ).ifBlank { link.alias ?: link.target }
                    if (label.isNotBlank()) {
                        add(
                            CustomAccessibilityAction(label) {
                                onLink(link)
                                true
                            },
                        )
                    }
                }
            }
        }
    }
    val tableAccessibilityText = remember(media.cells, media.columns, media.rows) {
        val cols = media.columns.size.coerceAtLeast(1)
        val rows = media.rows.toInt().coerceAtLeast(0)
        buildString {
            for (r in 0 until rows) {
                val rowText = (0 until cols)
                    .mapNotNull { c -> media.cells.getOrNull(r * cols + c)?.text?.trim()?.takeIf { it.isNotEmpty() } }
                    .joinToString(" | ")
                if (rowText.isNotEmpty()) {
                    if (isNotEmpty()) append('\n')
                    append(rowText)
                }
            }
        }
    }
    val scrollContainerModifier = if (needsHorizontalScroll) {
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())
    } else {
        Modifier.fillMaxWidth()
    }
    val columnsFloat = remember(media.columns) { media.columns.map { it.toFloat() } }
    val alignmentsInt = remember(media.alignments) { media.alignments.map { it.toInt() } }
    val tableShape = MaterialTheme.shapes.medium
    val verticalPaddingDp = with(composeDensity) {
        ReaderTypographyMetrics.compute(bodySizePx, density, 1f).blockMediaPaddingPx.toDp()
    }
    Column(modifier.fillMaxWidth().padding(vertical = verticalPaddingDp)) {
        Box(
            scrollContainerModifier
                .background(palette.surface, tableShape)
                .border(1.dp, palette.rule, tableShape)
                .clip(tableShape),
        ) {
            Canvas(
                (if (needsHorizontalScroll) {
                    Modifier.requiredWidth(tableWidthDp).height(tableHeightDp)
                } else {
                    Modifier.fillMaxWidth().height(tableHeightDp)
                })
                    .semantics {
                        if (tableAccessibilityText.isNotEmpty()) {
                            contentDescription = tableAccessibilityText
                        }
                        if (accessibilityLinks.isNotEmpty()) {
                            customActions = accessibilityLinks
                        }
                    }
                    .pointerInput(prepared, media, cellLinks, density) {
                        if (cellLinks.isEmpty()) return@pointerInput
                        detectTapGestures { pos ->
                            val colCount = columnsFloat.size
                            if (colCount <= 0) return@detectTapGestures
                            val cellHit = TableCellLinks.hitTestCell(
                                x = pos.x,
                                y = pos.y,
                                columns = columnsFloat,
                                rowHeights = prepared.rowHeights,
                                alignments = alignmentsInt,
                                layoutWidthAt = { row, col ->
                                    prepared.layouts.getOrNull(row * colCount + col)?.width?.toFloat()
                                },
                                paddingX = 10f * density,
                                paddingY = 8f * density,
                            ) ?: return@detectTapGestures
                            val cellIndex = cellHit.row * colCount + cellHit.column
                            val links = cellLinks.getOrNull(cellIndex)?.takeIf { it.isNotEmpty() }
                                ?: return@detectTapGestures
                            val layout = prepared.layouts.getOrNull(cellIndex) ?: return@detectTapGestures
                            val line = layout.getLineForVertical(cellHit.localY.toInt().coerceIn(0, (layout.height - 1).coerceAtLeast(0)))
                            if (cellHit.localX < layout.getLineLeft(line) - 2f ||
                                cellHit.localX > layout.getLineRight(line) + 2f
                            ) {
                                return@detectTapGestures
                            }
                            val offset = layout.getOffsetForHorizontal(line, cellHit.localX)
                            val hitLink = links.firstOrNull { offset >= it.start && offset < it.end } ?: return@detectTapGestures
                            onLink(hitLink)
                        }
                    },
            ) {
                drawIntoCanvas { canvas ->
                    drawTable(
                        canvas = canvas.nativeCanvas,
                        media = media,
                        tableLayout = prepared,
                        palette = palette,
                        density = density,
                        drawWidth = this.size.width,
                    )
                }
            }
        }
        for ((formula, reason) in failures) {
            Text(
                "${formula.displaySource}: ${localizedRenderError(context, reason)}",
                style = MaterialTheme.typography.labelSmall,
                color = palette.error,
            )
        }
    }
}

internal fun cellMathKey(formula: MathBlock): String = "${formula.displayStart}:${formula.latex}:${formula.style}"

internal fun drawTable(
    canvas: android.graphics.Canvas,
    media: MediaBlock,
    tableLayout: TableLayout,
    palette: ReaderPalette,
    density: Float,
    drawWidth: Float,
) {
    val columns = media.columns.map { it.toFloat() }
    val headerPaint = Paint().apply {
        color = palette.codeBackground.copy(alpha = 0.55f).toArgbCompat()
        style = Paint.Style.FILL
    }
    val rulePaint = Paint().apply {
        color = palette.ruleArgb
        style = Paint.Style.FILL
    }
    val ruleThickness = max(0.5f, density / 2f)
    var y = 0f
    val headerRows = 1
    var row = 0
    for (heightPx in tableLayout.rowHeights) {
        if (row < headerRows) {
            canvas.drawRect(0f, y, drawWidth, y + heightPx, headerPaint)
        }
        var x = 0f
        for (column in columns.indices) {
            val index = row * columns.size + column
            val layout = tableLayout.layouts.getOrNull(index) ?: continue
            canvas.save()
            val alignment = media.alignments.getOrNull(column)?.toInt() ?: 0
            val available = max(0f, columns[column] - 20f * density)
            val offset = when (alignment) {
                1 -> (available - layout.width) / 2f
                2 -> available - layout.width
                else -> 0f
            }
            canvas.translate(x + 10f * density + offset, y + 8f * density)
            layout.draw(canvas)
            canvas.restore()
            x += columns[column]
        }
        y += heightPx
        canvas.drawRect(0f, y - ruleThickness, drawWidth, y, rulePaint)
        row += 1
    }
}

internal fun buildTable(
    media: MediaBlock,
    size: Float,
    palette: ReaderPalette,
    density: Float,
    math: Map<String, MathRenderResult>,
    cellLinks: List<List<TextLink>> = emptyList(),
): TableLayout {
    val columns = media.columns.map { it.toFloat() }
    val rows = max(1, media.rows.toInt())
    val layouts = ArrayList<StaticLayout>(columns.size * rows)
    val rowHeights = FloatArray(rows)
    for (row in 0 until rows) {
        for (column in columns.indices) {
            val cellIndex = row * columns.size + column
            val cell = media.cells.getOrNull(cellIndex)
            val paint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = size
                color = palette.textArgb
                typeface = if (row == 0) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            }
            val text = cell?.text ?: ""
            val spannable = SpannableString(text)
            if (row == 0) {
                spannable.setSpan(StyleSpan(Typeface.BOLD), 0, text.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            for (run in cell?.runs.orEmpty()) {
                applyCellRun(spannable, run, text.length, palette)
            }
            for (link in cellLinks.getOrNull(cellIndex).orEmpty()) {
                val start = link.start.coerceIn(0, text.length)
                val end = link.end.coerceIn(start, text.length)
                if (end > start) {
                    spannable.setSpan(UnderlineSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                }
            }
            for (formula in cell?.math.orEmpty()) {
                val local = formula.displayStart.toInt()
                if (local !in 0 until text.length) continue
                val result = math[cellMathKey(formula)]
                val fallback = formula.displaySource.ifBlank { formula.latex }
                spannable.setSpan(
                    CellMathSpan(result?.prepared, fallback, palette.errorArgb),
                    local,
                    min(local + 1, text.length),
                    Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
                )
            }
            val width = max(1, (columns[column] - 20f * density).toInt())
            val layout = StaticLayout.Builder
                .obtain(spannable, 0, spannable.length, paint, width)
                .setAlignment(Layout.Alignment.ALIGN_NORMAL)
                .setIncludePad(true)
                .setBreakStrategy(
                    if (EditorHeavyDocPolicy.isLongLine(text.length)) {
                        android.graphics.text.LineBreaker.BREAK_STRATEGY_SIMPLE
                    } else {
                        android.graphics.text.LineBreaker.BREAK_STRATEGY_HIGH_QUALITY
                    },
                )
                .setTextDirection(TextDirectionHeuristics.FIRSTSTRONG_LTR)
                .setLineSpacing(0f, 1.22f)
                .build()
            layouts += layout
            rowHeights[row] = max(rowHeights[row], layout.height.toFloat() + 16f * density)
        }
    }
    return TableLayout(layouts, rowHeights.toList(), rowHeights.sum(), columns.sum())
}

private fun applyCellRun(
    spannable: SpannableString,
    run: MediaRun,
    length: Int,
    palette: ReaderPalette,
) {
    val start = run.start.toInt().coerceIn(0, length)
    val end = (run.start + run.length).toInt().coerceIn(0, length)
    if (end <= start) return
    val mask = run.mask.toInt()
    if (mask and MASK_STRONG != 0) {
        spannable.setSpan(StyleSpan(Typeface.BOLD), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    }
    if (mask and MASK_EMPHASIS != 0) {
        spannable.setSpan(StyleSpan(Typeface.ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    }
    if (mask and MASK_STRIKE != 0) {
        spannable.setSpan(StrikethroughSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    }
    if (mask and MASK_INLINE_CODE != 0) {
        spannable.setSpan(TypefaceSpan("monospace"), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        spannable.setSpan(
            RelativeSizeSpan(ReaderTypographyMetrics.INLINE_CODE_SCALE),
            start,
            end,
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
        )
        spannable.setSpan(
            BackgroundColorSpan(palette.codeBackground.toArgbCompat()),
            start,
            end,
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
        )
    }
    if (mask and MASK_LINK != 0) {
        spannable.setSpan(
            ForegroundColorSpan(palette.accentArgb),
            start,
            end,
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
        )
    }
    if (mask and MASK_HIGHLIGHT != 0) {
        spannable.setSpan(
            BackgroundColorSpan(palette.highlight.toArgbCompat()),
            start,
            end,
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
        )
    }
    if (mask and MASK_QUOTE != 0) {
        spannable.setSpan(
            ForegroundColorSpan(palette.mutedArgb),
            start,
            end,
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
        )
    }
}

@Composable
internal fun ImageBlockView(
    media: MediaBlock,
    contentWidth: Int,
    palette: ReaderPalette,
    renderBridge: ItemRenderBridge,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val density = LocalDensity.current
    val metrics = remember(density.density) {
        ReaderTypographyMetrics.compute(bodySizePx = 1f, density = density.density, lineSpacing = 1f)
    }
    val requestedWidthPx = metrics.imageRequestedWidthPx(media.imageWidth)
    val verticalPaddingDp = with(density) { metrics.blockMediaPaddingPx.toDp() }
    var image by remember(media.blockId, media.imagePath, contentWidth, requestedWidthPx) {
        mutableStateOf<LoadedImage?>(null)
    }
    LaunchedEffect(media.blockId, media.imagePath, contentWidth, requestedWidthPx) {
        image = renderBridge.loadImage(
            media.imagePath,
            contentWidth,
            requestedWidthPx,
        )
    }
    val loaded = image
    val maximum = min(contentWidth.toFloat(), requestedWidthPx?.toFloat() ?: contentWidth.toFloat())
    if (loaded?.bitmap != null) {
        val width = min(maximum, loaded.widthPx.toFloat()).toInt().coerceAtLeast(1)
        val height = (loaded.heightPx.toFloat() * width / loaded.widthPx).toInt().coerceAtLeast(1)
        Image(
            bitmap = loaded.bitmap.asImageBitmap(),
            contentDescription = media.imageAlt.ifBlank { null },
            contentScale = ContentScale.FillWidth,
            modifier = modifier
                .width(with(density) { width.toDp() })
                .height(with(density) { height.toDp() })
                .padding(vertical = verticalPaddingDp),
        )
    } else {
        val reason = if (loaded == null) "" else loaded.reason.ifBlank { media.imageReason }
        Column(
            modifier
                .fillMaxWidth()
                .padding(vertical = verticalPaddingDp)
                .background(palette.codeBackground, MaterialTheme.shapes.small)
                .padding(12.dp),
        ) {
            Text(
                media.imageAlt.ifBlank { media.imageTarget }.ifBlank { "image" },
                style = MaterialTheme.typography.bodyMedium,
                color = palette.muted,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            if (reason.isNotEmpty()) {
                Text(
                    localizedRenderError(context, reason),
                    style = MaterialTheme.typography.labelSmall,
                    color = palette.error,
                )
            }
        }
    }
}

@Composable
internal fun MathBlockView(
    formulas: List<MathBlock>,
    itemKey: String,
    blockId: Long,
    notePath: String,
    contentWidth: Int,
    bodySizePx: Float,
    palette: ReaderPalette,
    renderBridge: ItemRenderBridge,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val density = LocalDensity.current
    val verticalPadding = remember(bodySizePx, density.density) {
        ReaderTypographyMetrics.compute(bodySizePx, density.density, 1f).blockMediaPaddingPx.toFloat()
    }
    val results = remember(formulas, bodySizePx) { mutableStateMapOf<MathBlock, MathRenderResult>() }
    LaunchedEffect(formulas, bodySizePx, results.size, notePath, itemKey) {
        if (results.size < formulas.size) {
            val values = renderBridge.prepareMath(formulas, bodySizePx)
            formulas.forEachIndexed { index, formula ->
                values.getOrNull(index)?.let { results[formula] = it }
            }
        }
        if (DebugProbes.enabled) {
            DebugProbes.recordBlockMath(
                itemKey = itemKey,
                notePath = notePath,
                blockId = blockId,
                bodySizePx = bodySizePx,
                verticalPadding = verticalPadding,
                formulas = formulas,
                results = results,
            )
        }
    }
    val availableWidth = contentWidth.toFloat().coerceAtLeast(1f)
    Column(modifier.fillMaxWidth()) {
        for (formula in formulas) {
            val result = results[formula]
            val prepared = result?.prepared
            if (prepared != null) {
                val blockHeight = verticalPadding * 2f + prepared.height
                val heightDp = with(density) { blockHeight.toDp() }
                if (prepared.width > availableWidth) {
                    val widthDp = with(density) { prepared.width.toDp() }
                    Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
                        Canvas(
                            Modifier
                                .requiredWidth(widthDp)
                                .height(heightDp),
                        ) {
                            prepared.draw(
                                drawContext.canvas.nativeCanvas,
                                0f,
                                verticalPadding,
                                palette.textArgb,
                            )
                        }
                    }
                } else {
                    Canvas(
                        Modifier
                            .fillMaxWidth()
                            .height(heightDp),
                    ) {
                        val x = max(0f, (size.width - prepared.width) / 2f)
                        prepared.draw(
                            drawContext.canvas.nativeCanvas,
                            x,
                            verticalPadding,
                            palette.textArgb,
                        )
                    }
                }
            } else if (result != null && result.reason != null) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .padding(vertical = with(density) { verticalPadding.toDp() })
                        .background(palette.codeBackground, MaterialTheme.shapes.small)
                        .padding(10.dp),
                ) {
                    Text(
                        formula.displaySource.ifBlank { formula.latex },
                        style = MaterialTheme.typography.bodyMedium,
                        color = palette.error,
                    )
                    Text(
                        localizedRenderError(context, result.reason),
                        style = MaterialTheme.typography.labelSmall,
                        color = palette.error,
                    )
                }
            } else {
                Text(
                    formula.displaySource.ifBlank { formula.latex },
                    style = MaterialTheme.typography.bodyMedium,
                    color = palette.muted,
                    modifier = Modifier.padding(vertical = with(density) { verticalPadding.toDp() }),
                )
            }
        }
    }
}
