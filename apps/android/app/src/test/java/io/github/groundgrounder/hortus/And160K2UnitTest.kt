// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.core.DiagramBlock
import io.github.groundgrounder.hortus.core.KnowledgeMarkupInfo
import io.github.groundgrounder.hortus.core.MathBlock
import io.github.groundgrounder.hortus.core.MathStyle
import io.github.groundgrounder.hortus.core.MediaBlock
import io.github.groundgrounder.hortus.core.ReadingModel
import io.github.groundgrounder.hortus.core.model.DecodedReadingModel
import io.github.groundgrounder.hortus.core.model.DiagramItem
import io.github.groundgrounder.hortus.core.model.MASK_CODE_BLOCK
import io.github.groundgrounder.hortus.core.model.MASK_FENCED
import io.github.groundgrounder.hortus.core.model.MASK_QUOTE
import io.github.groundgrounder.hortus.core.model.MathItem
import io.github.groundgrounder.hortus.core.model.ReadingBlock
import io.github.groundgrounder.hortus.core.model.ReadingModelDecoder
import io.github.groundgrounder.hortus.core.model.ReadingRun
import io.github.groundgrounder.hortus.core.model.TableItem
import io.github.groundgrounder.hortus.core.model.TextItem
import io.github.groundgrounder.hortus.core.model.buildReaderItems
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class And160K2UnitTest {
    @Test
    fun readingModelDecoderHandlesFlagsV1V2AndDeltaShifts() {
        val fullWire = makeV2Wire(
            text = "Hello\nWorld",
            blocks = listOf(
                RawBlock(id = 1L, sourceStart = 0, sourceLength = 7, displayStart = 0, displayLength = 5, runOffset = 0, runCount = 1, diagram = false),
                RawBlock(id = 2L, sourceStart = 8, sourceLength = 5, displayStart = 6, displayLength = 5, runOffset = 1, runCount = 1, diagram = false),
            ),
            runs = listOf(
                RawRun(displayStart = 0, displayLength = 5, sourceStart = 0, sourceLength = 5, mask = 1 shl 24),
                RawRun(displayStart = 0, displayLength = 5, sourceStart = 0, sourceLength = 5, mask = 2),
            ),
            deltaIndex = ULong.MAX_VALUE,
        )
        assertTrue(ReadingModelDecoder.isFull(fullWire))
        assertFalse(ReadingModelDecoder.isEmptyDelta(fullWire))
        val decoded = ReadingModelDecoder.decodeFull(fullWire)
        assertEquals(2, decoded.formatVersion)
        assertEquals(2, decoded.blockCount)
        assertEquals(2, decoded.runCount)
        assertEquals("Hello", decoded.blockText(decoded.blocks[0]))
        assertEquals("World", decoded.blockText(decoded.blocks[1]))
        assertEquals(1 shl 24, decoded.blocks[0].runs.single().mask)

        // v1 compact decode compatibility (64/40 byte strides).
        val v1Wire = makeV1Wire(
            text = "Alpha",
            blocks = listOf(
                RawBlock(id = 9L, sourceStart = 2, sourceLength = 5, displayStart = 0, displayLength = 5, runOffset = 0, runCount = 1, diagram = true),
            ),
            runs = listOf(
                RawRun(displayStart = 0, displayLength = 5, sourceStart = 0, sourceLength = 5, mask = 16),
            ),
        )
        val decodedV1 = ReadingModelDecoder.decodeFull(v1Wire)
        assertEquals(1, decodedV1.formatVersion)
        assertTrue(decodedV1.blocks.single().diagram)
        assertEquals("Alpha", decodedV1.blockText(decodedV1.blocks.single()))

        val emptyDelta = fullWire.copy(deltaIndex = ULong.MAX_VALUE - 1uL)
        assertTrue(ReadingModelDecoder.isEmptyDelta(emptyDelta))
        assertFalse(ReadingModelDecoder.isFull(emptyDelta))

        // Expanding replacement (insertion inside block 0) shifts block 1 offsets forward.
        val expandDelta = ReadingModel(
            revision = 2uL,
            rebuilt = 1uL,
            text = "Hello!!!!!",
            packedBlocks = ByteArray(0),
            packedRuns = encodeV2Runs(listOf(RawRun(0, 10, 0, 10, 1 shl 24))),
            deltaIndex = 0uL,
            blockId = 1uL,
            sourceStart = 0uL,
            sourceLength = 12uL,
            displayStart = 0uL,
            displayLength = 10uL,
            diagram = false,
        )
        val expanded = ReadingModelDecoder.applyDelta(decoded, expandDelta)
        assertEquals("Hello!!!!!\nWorld", expanded.text)
        assertEquals(11, expanded.blocks[1].displayStart)
        assertEquals(13, expanded.blocks[1].sourceStart)
        assertEquals("World", expanded.blockText(expanded.blocks[1]))

        // Shrinking replacement (deletion down to empty block) shifts block 1 offsets backward.
        val shrinkDelta = expandDelta.copy(
            revision = 3uL,
            sourceLength = 2uL,
            displayLength = 0uL,
            text = "",
            packedRuns = encodeV2Runs(emptyList()),
        )
        val shrunk = ReadingModelDecoder.applyDelta(expanded, shrinkDelta)
        assertEquals("\nWorld", shrunk.text)
        assertEquals(1, shrunk.blocks[1].displayStart)
        assertEquals(3, shrunk.blocks[1].sourceStart)
        assertEquals("World", shrunk.blockText(shrunk.blocks[1]))
    }

    @Test
    fun readingModelDecoderRejectsMalformedAndTruncatedBuffers() {
        val valid = makeV2Wire(
            text = "Body",
            blocks = listOf(RawBlock(1L, 0, 4, 0, 4, 0, 0, false)),
            runs = emptyList(),
        )
        val decoded = ReadingModelDecoder.decodeFull(valid)

        // Unsupported version.
        val badVersion = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putInt(99).putInt(0).array()
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.decodeFull(valid.copy(packedBlocks = badVersion))
        }

        // Block/run version mismatch.
        val v1Runs = encodeV1Runs(emptyList())
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.decodeFull(valid.copy(packedRuns = v1Runs))
        }

        // Truncated block payload.
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.decodeFull(valid.copy(packedBlocks = valid.packedBlocks.copyOf(valid.packedBlocks.size - 4)))
        }

        // Trailing bytes in runs buffer.
        val trailingRuns = valid.packedRuns + byteArrayOf(1, 2, 3, 4)
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.decodeFull(valid.copy(packedRuns = trailingRuns))
        }

        // Text shorter than block display span.
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.decodeFull(valid.copy(text = "Bo"))
        }

        // Out-of-range delta index.
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.applyDelta(
                decoded,
                ReadingModel(
                    revision = 2uL,
                    rebuilt = 1uL,
                    text = "Body",
                    packedBlocks = ByteArray(0),
                    packedRuns = encodeV2Runs(emptyList()),
                    deltaIndex = 5uL,
                    blockId = 1uL,
                    sourceStart = 0uL,
                    sourceLength = 4uL,
                    displayStart = 0uL,
                    displayLength = 4uL,
                    diagram = false,
                ),
            )
        }

        // Non-contiguous run offset.
        val badOffset = makeV2Wire(
            text = "Body",
            blocks = listOf(RawBlock(1L, 0, 4, 0, 4, 1, 0, false)),
            runs = emptyList(),
        )
        assertThrows(IllegalArgumentException::class.java) {
            ReadingModelDecoder.decodeFull(badOffset)
        }
    }

    @Test
    fun buildReaderItemsMapsCoreBlocksAndSourceOffsets() {
        val h1 = "# Title"
        val codeSrc = "```kt\nval x = 1\n```"
        val tableSrc = "| A | B |\n|---|---|\n| 1 | 2 |"
        val mathSrc = "\$\$\nx^2\n\$\$"
        val calloutSrc = "> [!tip] Note\n> Body"
        val taskSrc = "- [x] Done"
        val diagramSrc = "```mermaid\nflowchart LR\nA-->B\n```"
        val parts = listOf(h1, codeSrc, tableSrc, mathSrc, calloutSrc, taskSrc, diagramSrc)
        val sourceText = parts.joinToString("\n\n")

        val displayParts = listOf(
            "Title",
            "val x = 1",
            "\uFFFC",
            "\uFFFC",
            "Note\nBody",
            "☑ Done",
            "\uFFFC",
        )
        val displayText = displayParts.joinToString("\n")

        val blocks = ArrayList<ReadingBlock>()
        val sourceStarts = ArrayList<Int>()
        val displayStarts = ArrayList<Int>()
        var sCursor = 0
        var dCursor = 0
        for (i in parts.indices) {
            sourceStarts += sCursor
            displayStarts += dCursor
            val dLen = displayParts[i].length
            val sLen = parts[i].length
            val runs = when (i) {
                0 -> listOf(ReadingRun(0, dLen, 0, sLen, 1 shl 24))
                1 -> listOf(ReadingRun(0, dLen, 0, sLen, MASK_CODE_BLOCK or MASK_FENCED))
                4 -> listOf(ReadingRun(0, dLen, 0, sLen, MASK_QUOTE))
                else -> emptyList()
            }
            blocks += ReadingBlock(
                id = (i + 1).toLong(),
                sourceStart = sCursor,
                sourceLength = sLen,
                displayStart = dCursor,
                displayLength = dLen,
                runs = runs,
                diagram = i == 6,
            )
            sCursor += sLen + 2
            dCursor += dLen + 1
        }

        val model = DecodedReadingModel(1L, 1L, displayText, blocks, formatVersion = 2)
        val tableMedia = MediaBlock(
            blockId = 3uL,
            sourceStart = sourceStarts[2].toULong(),
            sourceLength = parts[2].length.toULong(),
            displayStart = displayStarts[2].toULong(),
            displayLength = 1uL,
            columns = listOf(120.0, 120.0),
            minimumColumn = 64.0,
            alignments = byteArrayOf(0, 0),
            rows = 2uL,
            cells = emptyList(),
            imageTarget = "",
            imagePath = "",
            imageAlt = "",
            imageWiki = false,
            imageReason = "",
            imageWidth = null,
        )
        val blockMath = MathBlock(
            mask = 0u,
            blockId = 4uL,
            sourceStart = sourceStarts[3].toULong(),
            sourceLength = parts[3].length.toULong(),
            displayStart = displayStarts[3].toULong(),
            displayLength = 1uL,
            latex = "x^2",
            displaySource = mathSrc,
            block = true,
            style = MathStyle.DISPLAY,
        )
        val items = buildReaderItems(
            model = model,
            sourceText = sourceText,
            media = listOf(tableMedia),
            math = listOf(blockMath),
            knowledge = KnowledgeMarkupInfo(emptyList(), emptyList()),
            diagramBlocks = listOf(
                DiagramBlock(1u, 0u, 0u, sourceStarts[6].toULong(), (sourceStarts[6] + parts[6].length).toULong(), "flowchart"),
            ),
            documentKey = "Demo.md",
            documentIsMmd = false,
        )

        assertEquals(7, items.size)

        val heading = items[0] as TextItem
        assertEquals(1, heading.headingLevel)
        assertEquals("Title", heading.text)
        assertEquals(sourceStarts[0], heading.sourceStart)

        val code = items[1] as TextItem
        assertTrue(code.code)
        assertTrue(code.fenced)
        assertEquals(sourceStarts[1], code.sourceStart)

        val table = items[2] as TableItem
        assertEquals(sourceStarts[2], table.sourceStart)
        assertEquals(2uL, table.media.rows)

        val math = items[3] as MathItem
        assertEquals(sourceStarts[3], math.sourceStart)
        assertEquals("x^2", math.formulas.single().latex)

        val callout = items[4] as TextItem
        assertNotNull(callout.callout)
        assertEquals("tip", callout.callout?.kind)
        assertEquals(sourceStarts[4], callout.sourceStart)

        val task = items[5] as TextItem
        assertTrue(task.taskLine)
        assertEquals(sourceStarts[5], task.sourceStart)

        val diagram = items[6] as DiagramItem
        assertEquals(1, diagram.ordinal)
        assertEquals("flowchart", diagram.diagramType)
        assertEquals(sourceStarts[6], diagram.sourceStart)
    }

    @Test
    fun sourceTreeEnforcesSingleDesignLanguageAndThemeTokens() {
        val androidRoot = locateAndroidRoot()
        val mainRoot = File(androidRoot, "app/src/main")
        val themeFile = File(mainRoot, "java/io/github/groundgrounder/hortus/ui/HortusTheme.kt")
        val iconFile = File(mainRoot, "java/io/github/groundgrounder/hortus/reader/ui/WorkspaceIcon.kt")

        val forbiddenGlobal = listOf(
            "material" + "-icons-core",
            "androidx.compose.material." + "icons",
            "Icons." + "Default",
            "BRAND_" + "MARK",
            "EXPAND_" + "FOCUS",
            "AgentTable" + "Block",
            "private fun Tool" + "Button",
        )
        val hexColorRegex = Regex("""Color\(0x[0-9A-Fa-f]+""")
        val rawArgbIntRegex = Regex("""0x[0-9A-Fa-f]{8}\.toInt\(\)""")
        val shapeLiteralRegex = Regex("""RoundedCornerShape\(\s*\d+""")

        val violations = mutableListOf<String>()
        androidRoot.walkTopDown()
            .onEnter { dir -> dir.name != "build" && dir.name != ".gradle" }
            .filter { it.isFile && it.extension in setOf("kt", "kts", "toml", "xml") }
            .forEach { file ->
                val text = file.readText()
                val rel = file.relativeTo(androidRoot).invariantSeparatorsPath
                for (token in forbiddenGlobal) {
                    if (text.contains(token)) {
                        violations += "$rel contains retired symbol '$token'"
                    }
                }
                if (file.canonicalPath.startsWith(mainRoot.canonicalPath) && file.canonicalPath != themeFile.canonicalPath) {
                    hexColorRegex.find(text)?.let {
                        violations += "$rel contains hardcoded color literal '${it.value}'"
                    }
                    rawArgbIntRegex.find(text)?.let {
                        violations += "$rel contains hardcoded ARGB int '${it.value}'"
                    }
                    shapeLiteralRegex.find(text)?.let {
                        violations += "$rel contains hardcoded RoundedCornerShape '${it.value}'"
                    }
                }
            }

        val iconSource = iconFile.readText()
        val drawFnStart = iconSource.indexOf("internal fun WorkspaceIcon(")
        assertTrue("WorkspaceIcon function missing", drawFnStart >= 0)
        val drawFnBody = iconSource.substring(drawFnStart)
        assertFalse("WorkspaceIcon draw path must not allocate Path()", drawFnBody.contains("Path()"))

        assertTrue("Design-language violations:\n${violations.joinToString("\n")}", violations.isEmpty())
    }

    private data class RawBlock(
        val id: Long,
        val sourceStart: Int,
        val sourceLength: Int,
        val displayStart: Int,
        val displayLength: Int,
        val runOffset: Int,
        val runCount: Int,
        val diagram: Boolean,
    )

    private data class RawRun(
        val displayStart: Int,
        val displayLength: Int,
        val sourceStart: Int,
        val sourceLength: Int,
        val mask: Int,
    )

    private fun makeV2Wire(
        text: String,
        blocks: List<RawBlock>,
        runs: List<RawRun>,
        deltaIndex: ULong = ULong.MAX_VALUE,
    ): ReadingModel {
        val blockBuf = ByteBuffer.allocate(8 + blocks.size * 36).order(ByteOrder.LITTLE_ENDIAN)
        blockBuf.putInt(2).putInt(blocks.size)
        for (b in blocks) {
            blockBuf.putLong(b.id)
                .putInt(b.sourceStart)
                .putInt(b.sourceLength)
                .putInt(b.displayStart)
                .putInt(b.displayLength)
                .putInt(b.runOffset)
                .putInt(b.runCount)
                .putInt(if (b.diagram) 1 else 0)
        }
        return ReadingModel(
            revision = 1uL,
            rebuilt = 1uL,
            text = text,
            packedBlocks = blockBuf.array(),
            packedRuns = encodeV2Runs(runs),
            deltaIndex = deltaIndex,
            blockId = 0uL,
            sourceStart = 0uL,
            sourceLength = 0uL,
            displayStart = 0uL,
            displayLength = 0uL,
            diagram = false,
        )
    }

    private fun makeV1Wire(
        text: String,
        blocks: List<RawBlock>,
        runs: List<RawRun>,
    ): ReadingModel {
        val blockBuf = ByteBuffer.allocate(8 + blocks.size * 64).order(ByteOrder.LITTLE_ENDIAN)
        blockBuf.putInt(1).putInt(blocks.size)
        for (b in blocks) {
            blockBuf.putLong(b.id)
                .putLong(b.sourceStart.toLong())
                .putLong(b.sourceLength.toLong())
                .putLong(b.displayStart.toLong())
                .putLong(b.displayLength.toLong())
                .putLong(b.runOffset.toLong())
                .putLong(b.runCount.toLong())
                .putLong(if (b.diagram) 1L else 0L)
        }
        return ReadingModel(
            revision = 1uL,
            rebuilt = 1uL,
            text = text,
            packedBlocks = blockBuf.array(),
            packedRuns = encodeV1Runs(runs),
            deltaIndex = ULong.MAX_VALUE,
            blockId = 0uL,
            sourceStart = 0uL,
            sourceLength = 0uL,
            displayStart = 0uL,
            displayLength = 0uL,
            diagram = false,
        )
    }

    private fun encodeV2Runs(runs: List<RawRun>): ByteArray {
        val buf = ByteBuffer.allocate(8 + runs.size * 20).order(ByteOrder.LITTLE_ENDIAN)
        buf.putInt(2).putInt(runs.size)
        for (r in runs) {
            buf.putInt(r.displayStart).putInt(r.displayLength).putInt(r.sourceStart).putInt(r.sourceLength).putInt(r.mask)
        }
        return buf.array()
    }

    private fun encodeV1Runs(runs: List<RawRun>): ByteArray {
        val buf = ByteBuffer.allocate(8 + runs.size * 40).order(ByteOrder.LITTLE_ENDIAN)
        buf.putInt(1).putInt(runs.size)
        for (r in runs) {
            buf.putLong(r.displayStart.toLong())
                .putLong(r.displayLength.toLong())
                .putLong(r.sourceStart.toLong())
                .putLong(r.sourceLength.toLong())
                .putLong(r.mask.toLong())
        }
        return buf.array()
    }

    private fun locateAndroidRoot(): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").absoluteFile
        while (dir != null) {
            val direct = File(dir, "app/src/main")
            if (direct.isDirectory && File(dir, "gradle/libs.versions.toml").isFile) return dir
            val nested = File(dir, "apps/android")
            if (File(nested, "app/src/main").isDirectory) return nested
            dir = dir.parentFile
        }
        throw IllegalStateException("Unable to locate apps/android from cwd=${System.getProperty("user.dir")}")
    }
}
