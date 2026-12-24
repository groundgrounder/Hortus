// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import android.graphics.Bitmap
import io.github.groundgrounder.hortus.core.DiagramBlock
import io.github.groundgrounder.hortus.core.DocumentSession
import io.github.groundgrounder.hortus.core.MathBlock
import io.github.groundgrounder.hortus.core.MediaBlock
import io.github.groundgrounder.hortus.core.SceneData
import io.github.groundgrounder.hortus.core.diagramBlocks
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.OutlineRow
import io.github.groundgrounder.hortus.core.syntaxLanguageForPath
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.model.ReaderTypographyMetrics
import io.github.groundgrounder.hortus.reader.render.DiagramStateBus
import io.github.groundgrounder.hortus.reader.render.MathRenderResult
import io.github.groundgrounder.hortus.reader.render.PreparedMath
import io.github.groundgrounder.hortus.reader.render.diagramUnitScale
import io.github.groundgrounder.hortus.reader.ui.TableLayout
import io.github.groundgrounder.hortus.reader.ui.buildTable
import io.github.groundgrounder.hortus.reader.ui.cellMathKey
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import kotlin.coroutines.coroutineContext

private const val MAX_PREVIEW_MATH = 64
private const val MAX_PREVIEW_IMAGES = 12
private const val MAX_PREVIEW_TABLES = 8
private const val MAX_PREVIEW_DIAGRAMS = 6

internal data class EditorAnalysis(
    val text: String,
    val projection: LivePreviewProjection,
    val plainRuns: List<PlainRun>,
    val math: List<MathBlock>,
    val images: List<MediaBlock>,
    val diagrams: List<DiagramBlock>,
    val revision: Long,
    val textRevision: Long = 0L,
    val isHeavy: Boolean = false,
    val hasLongLines: Boolean = false,
    val frontmatter: FrontmatterBlock? = null,
    val fencedBlocks: List<FencedCodeBlock> = emptyList(),
    val callouts: List<CalloutBlock> = emptyList(),
    val codeRuns: List<PlainRun> = emptyList(),
    val tables: List<MediaBlock> = emptyList(),
) {
    val mathRanges: List<SourceRange> = math.map { it.sourceRange() }
}

internal class EditorAnalyzer(
    private val session: DocumentSession,
    content: NoteContent,
) {
    private val sessionLock = Any()
    private val markdown = !content.isMmd && !content.isPlainText
    private val plain = content.isPlainText
    private val extension = content.path.substringAfterLast('.').lowercase()
    private val language = if (plain) syntaxLanguageForPath(content.path) else null
    private var text = session.initial().text.orEmpty()
    private var styleRevision: ULong? = null
    private var runs = emptyList<StyleRun>()
    private var closed = false

    fun close() {
        synchronized(sessionLock) {
            if (closed) return
            closed = true
            session.close()
        }
    }

    fun alignTableSlice(originalText: String, tableRange: SourceRange, serialized: String): String {
        val candidate = originalText.replaceRange(tableRange.start, tableRange.end, serialized)
        return synchronized(sessionLock) {
            if (closed) return@synchronized serialized
            val previousText = text
            var replaced = false
            try {
                if (previousText != candidate) {
                    val (diffRange, diffValue) = EditorCommands.difference(previousText, candidate)
                    session.replace(diffRange.start.toULong(), diffRange.length.toULong(), diffValue)
                    replaced = true
                }
                val patch = session.alignTable(tableRange.start.toULong()) ?: return@synchronized serialized
                val patchStart = patch.start.toInt()
                val patchEnd = (patch.start + patch.length).toInt()
                val expectedEnd = tableRange.start + serialized.length
                if (patchStart == tableRange.start && patchEnd in expectedEnd..candidate.length) {
                    val aligned = candidate.replaceRange(patchStart, patchEnd, patch.replacement)
                    aligned.substring(tableRange.start, (expectedEnd + aligned.length - candidate.length).coerceIn(tableRange.start, aligned.length))
                } else serialized
            } catch (_: Exception) {
                serialized
            } finally {
                if (replaced) runCatching {
                    val (restoreRange, restoreValue) = EditorCommands.difference(candidate, previousText)
                    session.replace(restoreRange.start.toULong(), restoreRange.length.toULong(), restoreValue)
                }
            }
        }
    }

    fun outlineRows(): List<OutlineRow> = synchronized(sessionLock) {
        if (closed) return@synchronized emptyList()
        session.outline().headings.map { OutlineRow(it.level.toInt(), it.title, it.start.toInt()) }
    }

    fun analyze(
        next: String,
        textRevision: Long,
        width: Int,
        bodySize: Float,
        preview: Boolean,
        heavyOverride: Boolean? = null,
    ): EditorAnalysis = synchronized(sessionLock) {
        if (closed) throw kotlinx.coroutines.CancellationException("analyzer closed")
        if (text != next) {
            val (range, replacement) = EditorCommands.difference(text, next)
            session.replace(range.start.toULong(), range.length.toULong(), replacement)
            val shift = replacement.length - range.length
            if (runs.isNotEmpty()) {
                runs = buildList(runs.size) {
                    for (run in runs) {
                        if (run.range.start < range.start) {
                            add(run.copy(range = SourceRange(run.range.start, minOf(run.range.end, range.start))))
                        }
                        if (run.range.end > range.end) {
                            add(run.copy(range = SourceRange(maxOf(run.range.start, range.end) + shift, run.range.end + shift)))
                        }
                    }
                }
            }
            text = next
        }
        val metrics = EditorHeavyDocPolicy.measureDocument(text)
        val isHeavy = heavyOverride ?: metrics.isHeavy
        if (isHeavy) {
            runs = emptyList()
            val projection = LivePreviewProjection(text, emptyList())
            return@synchronized EditorAnalysis(
                text = text,
                projection = projection,
                plainRuns = emptyList(),
                math = emptyList(),
                images = emptyList(),
                diagrams = emptyList(),
                revision = styleRevision?.toLong() ?: 0L,
                textRevision = textRevision,
                isHeavy = true,
                hasLongLines = metrics.hasLongLines,
            )
        }
        if (!plain) {
            val revision = styleRevision
            val styles = session.sourceStyles(revision ?: 0uL, revision == null)
            val updates = decodeSourceStyles(styles.packedRuns, text.length)
            if (updates.isNotEmpty()) {
                val affected = SourceRange(updates.first().range.start, updates.last().range.end)
                runs = buildList {
                    runs.filterTo(this) { it.range.end <= affected.start }
                    runs.firstOrNull { it.range.start < affected.start && it.range.end > affected.start }
                        ?.let { add(it.copy(range = SourceRange(it.range.start, affected.start))) }
                    addAll(updates)
                    runs.firstOrNull { it.range.start < affected.end && it.range.end > affected.end }
                        ?.let { add(it.copy(range = SourceRange(affected.end, it.range.end))) }
                    runs.filterTo(this) { it.range.start >= affected.end }
                }
            }
            styleRevision = styles.revision
        }
        val showMedia = markdown && preview
        val projection = LivePreviewProjection(text, runs)
        val frontmatter = if (markdown) parseFrontmatterBlock(text, projection) else null
        val fencedBlocks = if (markdown) parseFencedCodeBlocks(text, projection, frontmatter) else emptyList()
        val callouts = if (markdown) parseCalloutBlocks(text, projection, frontmatter, fencedBlocks) else emptyList()
        val codeRuns = if (markdown) buildList {
            if (frontmatter != null && frontmatter.contentRange.length > 0 &&
                !EditorHeavyDocPolicy.isLongLine(frontmatter.contentRange.length)
            ) {
                val offset = frontmatter.contentRange.start
                val yaml = text.substring(offset, frontmatter.contentRange.end)
                for (run in PlainTextStyles.runs(yaml, "yaml", "")) {
                    add(run.copy(range = SourceRange(run.range.start + offset, run.range.end + offset)))
                }
            }
            for (block in fencedBlocks) {
                if (block.isMermaid || block.contentRange.length <= 0) continue
                val normalized = PlainTextStyles.normalizeLanguage(block.language) ?: continue
                val offset = block.contentRange.start
                val code = text.substring(offset, block.contentRange.end)
                for (run in PlainTextStyles.runs(code, normalized, "")) {
                    add(run.copy(range = SourceRange(run.range.start + offset, run.range.end + offset)))
                }
            }
        } else emptyList()
        val mediaBlocks = if (showMedia && width > 0) {
            session.mediaBlocks(width.toDouble(), bodySize.toDouble())
        } else {
            emptyList()
        }
        val images = mediaBlocks.filter { it.imagePath.isNotEmpty() }
        val tables = mediaBlocks.filter { it.columns.isNotEmpty() && it.rows > 0uL }
        EditorAnalysis(
            text = text,
            projection = projection,
            plainRuns = if (plain) PlainTextStyles.runs(text, language, extension) else emptyList(),
            math = if (showMedia) session.mathBlocks() else emptyList(),
            images = images,
            diagrams = if (showMedia) diagramBlocks(text) else emptyList(),
            revision = styleRevision?.toLong() ?: 0L,
            textRevision = textRevision,
            isHeavy = false,
            hasLongLines = metrics.hasLongLines,
            frontmatter = frontmatter,
            fencedBlocks = fencedBlocks,
            callouts = callouts,
            codeRuns = codeRuns,
            tables = tables,
        )
    }
}

internal sealed interface EditorPreview {
    val range: SourceRange
    val block: Boolean

    data class Math(
        override val range: SourceRange,
        override val block: Boolean,
        val prepared: PreparedMath?,
    ) : EditorPreview

    data class Image(override val range: SourceRange, val bitmap: Bitmap) : EditorPreview {
        override val block = false
    }

    data class Diagram(override val range: SourceRange, val scene: SceneData) : EditorPreview {
        override val block = true
    }

    data class Table(
        override val range: SourceRange,
        val media: MediaBlock,
        val math: Map<String, MathRenderResult> = emptyMap(),
        val tableLayout: TableLayout? = null,
        val isSummary: Boolean = false,
    ) : EditorPreview {
        override val block = true
    }
}

private fun MathBlock.sourceRange() = SourceRange(sourceStart.toInt(), (sourceStart + sourceLength).toInt())

private fun intersectsWindow(
    projection: LivePreviewProjection,
    range: SourceRange,
    window: IntRange?,
): Boolean {
    if (window == null || window.isEmpty()) return true
    if (range.start < 0 || range.length <= 0) return false
    val covered = projection.coveredLines(range)
    return covered.last >= window.first && covered.first <= window.last
}

private fun distanceToLine(projection: LivePreviewProjection, range: SourceRange, targetLine: Int): Int {
    val covered = projection.coveredLines(range)
    return when {
        targetLine in covered -> 0
        targetLine < covered.first -> covered.first - targetLine
        else -> targetLine - covered.last
    }
}

internal fun resolvePreviewWindow(
    projection: LivePreviewProjection,
    visibleLines: IntRange?,
    initialAnchorOffset: Int = 0,
): IntRange? {
    if (projection.lineCount <= 0) return IntRange.EMPTY
    val base = visibleLines?.takeIf { !it.isEmpty() }
        ?: EditorHeavyDocPolicy.initialVisibleLineWindow(
            anchorOffset = initialAnchorOffset,
            lineCount = projection.lineCount,
            lineAtOffset = projection::lineAt,
            bufferLines = 0,
        )
    if (base.isEmpty()) return IntRange.EMPTY
    return EditorHeavyDocPolicy.visibleLineWindow(
        base.first,
        base.last,
        projection.lineCount,
        PREVIEW_BUFFER_LINES,
    )
}

internal fun previewCacheKey(preview: EditorPreview): PreviewCacheKey = when (preview) {
    is EditorPreview.Math -> PreviewCacheKey(kind = 0, start = preview.range.start, end = preview.range.end)
    is EditorPreview.Image -> PreviewCacheKey(kind = 1, start = preview.range.start, end = preview.range.end)
    is EditorPreview.Diagram -> PreviewCacheKey(kind = 2, start = preview.range.start, end = preview.range.end)
    is EditorPreview.Table -> PreviewCacheKey(kind = 3, start = preview.range.start, end = preview.range.end)
}

internal data class PreviewCacheKey(
    val kind: Int,
    val start: Int,
    val end: Int,
)

internal fun isPreviewReusable(preview: EditorPreview): Boolean = when (preview) {
    is EditorPreview.Image -> !preview.bitmap.isRecycled
    else -> true
}

internal fun <T> selectWindowedRanges(
    items: List<T>,
    projection: LivePreviewProjection,
    window: IntRange?,
    centerLine: Int,
    maxCount: Int,
    rangeOf: (T) -> SourceRange?,
): List<Pair<T, SourceRange>> {
    if (items.isEmpty() || maxCount <= 0) return emptyList()
    val candidates = ArrayList<Pair<T, SourceRange>>()
    for (item in items) {
        val range = rangeOf(item) ?: continue
        if (range.start < 0 || range.length <= 0 || !intersectsWindow(projection, range, window)) continue
        candidates.add(item to range)
    }
    if (candidates.size <= maxCount) return candidates
    return candidates
        .sortedWith(
            compareBy<Pair<T, SourceRange>> { distanceToLine(projection, it.second, centerLine) }
                .thenBy { it.second.start },
        )
        .take(maxCount)
}

internal suspend fun prepareEditorPreviews(
    analysis: EditorAnalysis,
    content: NoteContent,
    renderBridge: ItemRenderBridge,
    width: Int,
    bodySize: Float,
    density: Float,
    palette: ReaderPalette,
    dark: Boolean,
    visibleLines: IntRange? = null,
    initialAnchorOffset: Int = 0,
    existingPreviews: Map<PreviewCacheKey, EditorPreview> = emptyMap(),
): List<EditorPreview> = withContext(Dispatchers.Default) {
    if (analysis.isHeavy) return@withContext emptyList()
    val projection = analysis.projection
    val prepWindow = resolvePreviewWindow(projection, visibleLines, initialAnchorOffset)
    val centerLine = if (prepWindow == null || prepWindow.isEmpty()) 0 else (prepWindow.first + prepWindow.last) / 2
    val selectedMath = selectWindowedRanges(
        items = analysis.math,
        projection = projection,
        window = prepWindow,
        centerLine = centerLine,
        maxCount = MAX_PREVIEW_MATH,
        rangeOf = { block -> block.sourceRange().takeIf { it.end <= analysis.text.length } },
    )
    val mathToPrepare = ArrayList<MathBlock>()
    val mathResults = HashMap<PreviewCacheKey, EditorPreview.Math>(selectedMath.size)
    for ((block, range) in selectedMath) {
        val key = PreviewCacheKey(kind = 0, start = range.start, end = range.end)
        val cached = existingPreviews[key] as? EditorPreview.Math
        if (cached != null && cached.block == block.block && cached.prepared != null) {
            mathResults[key] = cached
        } else {
            mathToPrepare.add(block)
        }
    }
    if (mathToPrepare.isNotEmpty()) {
        val formulas = renderBridge.prepareMath(mathToPrepare, bodySize)
        mathToPrepare.zip(formulas).forEach { (block, result) ->
            val range = block.sourceRange()
            val preview = EditorPreview.Math(range, block.block, result.prepared)
            mathResults[previewCacheKey(preview)] = preview
        }
    }
    val tableFontSize = bodySize * 0.94f
    buildList {
        for ((_, range) in selectedMath) {
            mathResults[PreviewCacheKey(kind = 0, start = range.start, end = range.end)]?.let(this::add)
        }
        val selectedImages = selectWindowedRanges(
            items = analysis.images,
            projection = projection,
            window = prepWindow,
            centerLine = centerLine,
            maxCount = MAX_PREVIEW_IMAGES,
            rangeOf = { image ->
                SourceRange(image.sourceStart.toInt(), (image.sourceStart + image.sourceLength).toInt())
                    .takeIf { it.end <= analysis.text.length }
            },
        )
        for ((image, range) in selectedImages) {
            val key = PreviewCacheKey(kind = 1, start = range.start, end = range.end)
            val cached = existingPreviews[key] as? EditorPreview.Image
            if (cached != null && isPreviewReusable(cached)) {
                add(cached)
                continue
            }
            coroutineContext.ensureActive()
            val requestedWidthPx = ReaderTypographyMetrics.imageRequestedWidthPx(image.imageWidth, density)
            val bitmap = renderBridge.loadImage(image.imagePath, width, requestedWidthPx).bitmap
            if (bitmap != null) {
                add(EditorPreview.Image(range, bitmap))
            }
        }
        val selectedTables = selectWindowedRanges(
            items = analysis.tables,
            projection = projection,
            window = prepWindow,
            centerLine = centerLine,
            maxCount = MAX_PREVIEW_TABLES,
            rangeOf = { table ->
                TableModel.previewRange(
                    analysis.text,
                    table.sourceStart.toInt(),
                    table.sourceLength.toInt(),
                )
            },
        )
        for ((table, range) in selectedTables) {
            val key = PreviewCacheKey(kind = 3, start = range.start, end = range.end)
            val cached = existingPreviews[key] as? EditorPreview.Table
            if (cached != null && cached.media == table) {
                add(cached)
                continue
            }
            coroutineContext.ensureActive()
            val rows = table.rows.toInt()
            val cols = table.columns.size
            val estimatedHeight = EditorHeavyDocPolicy.estimateTableHeightPx(rows, density)
            if (EditorHeavyDocPolicy.shouldDegradeTable(rows, cols, estimatedHeight)) {
                add(EditorPreview.Table(range, table, isSummary = true))
                continue
            }
            val tableFormulas = table.cells.flatMap { it.math }
            val mathMap = if (tableFormulas.isNotEmpty()) {
                val values = renderBridge.prepareMath(tableFormulas, tableFontSize)
                buildMap {
                    tableFormulas.forEachIndexed { idx, formula ->
                        values.getOrNull(idx)?.let { put(cellMathKey(formula), it) }
                    }
                }
            } else {
                emptyMap()
            }
            val layout = buildTable(table, tableFontSize, palette, density, mathMap)
            if (EditorHeavyDocPolicy.shouldDegradeTable(rows, cols, layout.totalHeight)) {
                add(EditorPreview.Table(range, table, isSummary = true))
            } else {
                add(EditorPreview.Table(range, table, mathMap, tableLayout = layout, isSummary = false))
            }
        }
        if (analysis.diagrams.isNotEmpty()) {
            val rawTargets = IntArray(analysis.diagrams.size * 2)
            analysis.diagrams.forEachIndexed { idx, diagram ->
                rawTargets[idx * 2] = diagram.fenceStart.toInt()
                rawTargets[idx * 2 + 1] = diagram.fenceEnd.toInt()
            }
            val sortedTargets = rawTargets.clone().apply { sort() }
            val converted = EditorHeavyDocPolicy.utf8ByteOffsetsToUtf16(analysis.text, sortedTargets)
            fun lookupOffset(byteOffset: Int): Int? {
                val idx = sortedTargets.binarySearch(byteOffset)
                return if (idx >= 0) converted[idx].takeIf { it >= 0 } else null
            }
            val selectedDiagrams = selectWindowedRanges(
                items = analysis.diagrams,
                projection = projection,
                window = prepWindow,
                centerLine = centerLine,
                maxCount = MAX_PREVIEW_DIAGRAMS,
                rangeOf = { diagram ->
                    val start = lookupOffset(diagram.fenceStart.toInt()) ?: return@selectWindowedRanges null
                    var end = lookupOffset(diagram.fenceEnd.toInt()) ?: return@selectWindowedRanges null
                    while (end > start && analysis.text[end - 1] in "\r\n") end--
                    SourceRange(start, end).takeIf { end > start && it.end <= analysis.text.length }
                },
            )
            val unitScale = diagramUnitScale(bodySize, density)
            val layoutWidth = (width / unitScale).toDouble()
            for ((diagram, range) in selectedDiagrams) {
                val key = PreviewCacheKey(kind = 2, start = range.start, end = range.end)
                val cached = existingPreviews[key] as? EditorPreview.Diagram
                if (cached != null) {
                    add(cached)
                    continue
                }
                coroutineContext.ensureActive()
                val ordinal = diagram.ordinal.toInt()
                val collapsed = DiagramStateBus.nodes(content.vaultPath, content.path, ordinal)
                    ?: renderBridge.collapsedNodes(content.vaultPath, content.path, ordinal)
                val scene = renderBridge.renderDiagram(
                    vaultPath = content.vaultPath,
                    documentKey = content.path,
                    engineText = analysis.text,
                    mmd = false,
                    ordinal = ordinal,
                    width = layoutWidth,
                    dark = dark,
                    collapsed = collapsed,
                    revision = analysis.revision,
                    previewContentWidthPx = width,
                    previewUnitScale = unitScale,
                ).scene ?: continue
                add(EditorPreview.Diagram(range, scene))
            }
        }
    }.filter { it.range.start >= 0 && it.range.length > 0 && it.range.end <= analysis.text.length }
        .sortedBy { it.range.start }
}
