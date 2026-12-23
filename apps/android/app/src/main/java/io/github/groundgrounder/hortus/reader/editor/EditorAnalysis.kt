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
import io.github.groundgrounder.hortus.core.syntaxLanguageForPath
import io.github.groundgrounder.hortus.reader.model.ItemRenderBridge
import io.github.groundgrounder.hortus.reader.render.DiagramStateBus
import io.github.groundgrounder.hortus.reader.render.MathRenderResult
import io.github.groundgrounder.hortus.reader.render.PreparedMath
import io.github.groundgrounder.hortus.reader.render.diagramUnitScale
import io.github.groundgrounder.hortus.reader.ui.cellMathKey
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import kotlin.coroutines.coroutineContext

internal data class EditorAnalysis(
    val text: String,
    val projection: LivePreviewProjection,
    val plainRuns: List<PlainRun>,
    val math: List<MathBlock>,
    val images: List<MediaBlock>,
    val diagrams: List<DiagramBlock>,
    val revision: Long,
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
    private val markdown = !content.isMmd && !content.isPlainText
    private val plain = content.isPlainText
    private val extension = content.path.substringAfterLast('.').lowercase()
    private val language = if (plain) syntaxLanguageForPath(content.path) else null
    private var text = session.initial().text.orEmpty()
    private var styleRevision: ULong? = null
    private var runs = emptyList<StyleRun>()

    fun analyze(next: String, width: Int, bodySize: Float, preview: Boolean): EditorAnalysis {
        if (text != next) {
            val (range, replacement) = EditorCommands.difference(text, next)
            session.replace(range.start.toULong(), range.length.toULong(), replacement)
            val shift = replacement.length - range.length
            runs = buildList {
                for (run in runs) {
                    if (run.range.start < range.start) {
                        add(run.copy(range = SourceRange(run.range.start, minOf(run.range.end, range.start))))
                    }
                    if (run.range.end > range.end) {
                        add(run.copy(range = SourceRange(maxOf(run.range.start, range.end) + shift, run.range.end + shift)))
                    }
                }
            }
            text = next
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
            if (frontmatter != null && frontmatter.contentRange.length > 0) {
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
        return EditorAnalysis(
            text,
            projection,
            if (plain) PlainTextStyles.runs(text, language, extension) else emptyList(),
            if (showMedia) session.mathBlocks() else emptyList(),
            images,
            if (showMedia) diagramBlocks(text) else emptyList(),
            styleRevision?.toLong() ?: 0L,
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
    ) : EditorPreview {
        override val block = true
    }
}

private fun MathBlock.sourceRange() = SourceRange(sourceStart.toInt(), (sourceStart + sourceLength).toInt())

internal suspend fun prepareEditorPreviews(
    analysis: EditorAnalysis,
    content: NoteContent,
    renderBridge: ItemRenderBridge,
    width: Int,
    bodySize: Float,
    density: Float,
    dark: Boolean,
): List<EditorPreview> = withContext(Dispatchers.Default) {
    val formulas = renderBridge.prepareMath(analysis.math, bodySize)
    val byteOffsets = if (analysis.diagrams.isNotEmpty()) utf8Offsets(analysis.text) else emptyMap()
    val tableFontSize = bodySize * 0.94f
    buildList {
        analysis.math.zip(formulas).forEach { (block, result) ->
            add(EditorPreview.Math(block.sourceRange(), block.block, result.prepared))
        }
        for (image in analysis.images) {
            coroutineContext.ensureActive()
            val bitmap = renderBridge.loadImage(image.imagePath, width, image.imageWidth?.toInt()).bitmap
            if (bitmap != null) {
                add(EditorPreview.Image(SourceRange(image.sourceStart.toInt(), (image.sourceStart + image.sourceLength).toInt()), bitmap))
            }
        }
        for (table in analysis.tables) {
            coroutineContext.ensureActive()
            val range = TableModel.previewRange(
                analysis.text,
                table.sourceStart.toInt(),
                table.sourceLength.toInt(),
            ) ?: continue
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
            add(EditorPreview.Table(range, table, mathMap))
        }
        val unitScale = diagramUnitScale(bodySize, density)
        val layoutWidth = (width / unitScale).toDouble()
        for (diagram in analysis.diagrams) {
            coroutineContext.ensureActive()
            val start = byteOffsets[diagram.fenceStart.toInt()] ?: continue
            var end = byteOffsets[diagram.fenceEnd.toInt()] ?: continue
            while (end > start && analysis.text[end - 1] in "\r\n") end--
            if (end <= start) continue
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
            add(EditorPreview.Diagram(SourceRange(start, end), scene))
        }
    }.filter { it.range.start >= 0 && it.range.length > 0 && it.range.end <= analysis.text.length }
        .sortedBy { it.range.start }
}

private fun utf8Offsets(text: String): Map<Int, Int> = buildMap {
    var byte = 0
    var unit = 0
    while (unit < text.length) {
        put(byte, unit)
        val point = text.codePointAt(unit)
        unit += Character.charCount(point)
        byte += when {
            point < 0x80 -> 1
            point < 0x800 -> 2
            point < 0x10000 -> 3
            else -> 4
        }
    }
    put(byte, unit)
}
