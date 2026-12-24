// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import androidx.compose.ui.graphics.Color
import io.github.groundgrounder.hortus.agent.AgentToolAction
import io.github.groundgrounder.hortus.agent.parseAgentApprovalDisplay
import io.github.groundgrounder.hortus.agent.parseAgentToolDisplay
import io.github.groundgrounder.hortus.reader.ui.extractFencedCodeMeta
import io.github.groundgrounder.hortus.reader.ui.formatFriendlyFolderPath
import io.github.groundgrounder.hortus.reader.ui.isConfigDataFile
import io.github.groundgrounder.hortus.reader.ui.parseFrontmatterProperties
import io.github.groundgrounder.hortus.ui.DarkColors
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens
import io.github.groundgrounder.hortus.ui.LightColors
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

class And160HUiPolishTest {
    @Test
    fun friendlyFolderPathFormatsInternalStorageAndSafelyFallsBack() {
        assertEquals(
            "内部存储 / Documents / demo-vault",
            formatFriendlyFolderPath("/storage/emulated/0/Documents/demo-vault", "内部存储"),
        )
        assertEquals(
            "Internal storage / Syncthing / Notes",
            formatFriendlyFolderPath("/storage/emulated/0/Syncthing/Notes/", "Internal storage"),
        )
        assertEquals(
            "内部存储",
            formatFriendlyFolderPath("/storage/emulated/0", "内部存储"),
        )
        assertEquals(
            "内部存储",
            formatFriendlyFolderPath("/storage/emulated/0/", "内部存储"),
        )
        // External SD card or custom mount paths remain untouched as safe fallback.
        assertEquals(
            "/storage/1234-ABCD/Notes",
            formatFriendlyFolderPath("/storage/1234-ABCD/Notes", "内部存储"),
        )
        assertEquals(
            "/data/user/0/example/vault",
            formatFriendlyFolderPath("/data/user/0/example/vault", "Internal storage"),
        )
    }

    @Test
    fun configDataFileDetectionCoversYamlTomlAndJson() {
        assertTrue(isConfigDataFile("roadmap.yaml"))
        assertTrue(isConfigDataFile("config.YML"))
        assertTrue(isConfigDataFile("Cargo.toml"))
        assertTrue(isConfigDataFile("settings.json"))
        assertTrue(isConfigDataFile("tsconfig.jsonc"))
        assertFalse(isConfigDataFile("guide.md"))
        assertFalse(isConfigDataFile("diagram.mmd"))
        assertFalse(isConfigDataFile("README.txt"))
    }

    @Test
    fun agentToolDisplayMapsAllThirteenToolsAndHidesRawJson() {
        val allWireNames = listOf(
            "list_files" to AgentToolAction.LIST_FILES,
            "read_note" to AgentToolAction.READ_NOTE,
            "search_notes" to AgentToolAction.SEARCH_NOTES,
            "backlinks" to AgentToolAction.BACKLINKS,
            "outline" to AgentToolAction.OUTLINE,
            "tags" to AgentToolAction.TAGS,
            "broken_links" to AgentToolAction.BROKEN_LINKS,
            "mermaid_check" to AgentToolAction.MERMAID_CHECK,
            "create_note" to AgentToolAction.CREATE_NOTE,
            "edit_note" to AgentToolAction.EDIT_NOTE,
            "write_note" to AgentToolAction.WRITE_NOTE,
            "move_note" to AgentToolAction.MOVE_NOTE,
            "delete_note" to AgentToolAction.DELETE_NOTE,
        )
        assertEquals(13, allWireNames.size)
        for ((wire, expected) in allWireNames) {
            assertEquals("mapping for $wire", expected, AgentToolAction.fromName(wire))
            val summary = parseAgentToolDisplay(wire, wire, """{"path":"notes/a.md"}""", "")
            assertEquals(expected, summary.action)
            assertFalse("raw JSON leaked for $wire", summary.target.contains("{"))
        }

        val editSummary = parseAgentToolDisplay(
            kind = "edit_note",
            title = "edit_note",
            inputSummary = """{"path":"学习记录/项目流程.md","old_text":"old","new_text":"new"}""",
            output = """{"edited":"学习记录/项目流程.md","start_line":12,"end_line":13}""",
        )
        assertEquals(AgentToolAction.EDIT_NOTE, editSummary.action)
        assertEquals("学习记录/项目流程.md", editSummary.target)
        assertTrue(editSummary.hasExpandableDetails)

        val moveSummary = parseAgentToolDisplay(
            kind = "move_note",
            title = "move_note",
            inputSummary = """{"path":"a.md","new_path":"b/c.md"}""",
            output = "",
        )
        assertEquals("a.md → b/c.md", moveSummary.target)

        val searchSummary = parseAgentToolDisplay(
            kind = "search_notes",
            title = "search_notes",
            inputSummary = """{"query":"实时预览"}""",
            output = "",
        )
        assertEquals("实时预览", searchSummary.target)

        val tagSummary = parseAgentToolDisplay(
            kind = "tags",
            title = "tags",
            inputSummary = """{"tag":"reading"}""",
            output = "",
        )
        assertEquals("#reading", tagSummary.target)

        val approval = parseAgentApprovalDisplay("""create_note {"path":"todo.md","content":"# Hello\nworld"}""")
        assertEquals(AgentToolAction.CREATE_NOTE, approval.action)
        assertEquals("todo.md", approval.targetPath)
        assertFalse(approval.targetPath.orEmpty().contains("{"))
    }

    @Test
    fun frontmatterParserExtractsPropertiesAndCompactCount() {
        val yaml = """
            ---
            title: "Markdown 指南"
            tags: [阅读, 语法]
            aliases:
              - 排版示例
              - Guide
            # comment ignored
            status: draft
            ---
        """.trimIndent()
        val props = parseFrontmatterProperties(yaml)
        assertEquals(4, props.size)
        assertEquals("title", props[0].key)
        assertEquals(listOf("Markdown 指南"), props[0].values)
        assertFalse(props[0].isList)

        assertEquals("tags", props[1].key)
        assertTrue(props[1].isList)
        assertEquals(listOf("阅读", "语法"), props[1].values)

        assertEquals("aliases", props[2].key)
        assertTrue(props[2].isList)
        assertEquals(listOf("排版示例", "Guide"), props[2].values)

        assertEquals("status", props[3].key)
        assertEquals(listOf("draft"), props[3].values)

        assertTrue(parseFrontmatterProperties("---\n---\n").isEmpty())
    }

    @Test
    fun fencedCodeMetaStripsTrailingNewlineAndClosingFence() {
        val doc = "```kotlin\nfun ok() = 1\n```\n\nNext"
        val end = doc.indexOf("```\n\n") + 4 // includes trailing newline like Rust block source range
        val item = io.github.groundgrounder.hortus.core.model.TextItem(
            key = "k",
            blockId = 1L,
            sourceStart = 0,
            sourceLength = end,
            text = "fun ok() = 1",
            displayStart = 0,
            runs = emptyList(),
            headingLevel = 0,
            quote = false,
            code = true,
            fenced = true,
            rule = false,
            callout = null,
            links = emptyList(),
            tags = emptyList(),
            inlineMath = emptyList(),
            inlineImages = emptyList(),
            taskLine = false,
        )
        val (lang, body) = extractFencedCodeMeta(doc, item)
        assertEquals("kotlin", lang)
        assertEquals("fun ok() = 1", body)
    }

    @Test
    fun semanticPaletteMeetsWcagAaContrastThreshold() {
        val lightSurfaces = listOf(
            "surface" to LightColors.surface,
            "surfaceContainerLow" to LightColors.surfaceContainerLow,
            "surfaceContainer" to LightColors.surfaceContainer,
            "surfaceContainerHigh" to LightColors.surfaceContainerHigh,
        )
        for ((name, bg) in lightSurfaces) {
            assertContrast("light onBackground on $name", LightColors.onBackground, bg, 4.5)
            assertContrast("light onSurface on $name", LightColors.onSurface, bg, 4.5)
            assertContrast("light onSurfaceVariant on $name", LightColors.onSurfaceVariant, bg, 4.5)
            assertContrast("light primary on $name", LightColors.primary, bg, 4.5)
        }
        assertContrast("onPrimary on light primary", LightColors.onPrimary, LightColors.primary, 4.5)
        assertContrast("lightDanger on surface", HortusPaletteTokens.lightDanger, LightColors.surface, 4.5)
        assertContrast("lightSuccess on surface", HortusPaletteTokens.lightSuccess, LightColors.surface, 4.5)
        assertContrast("lightAmber on surface", HortusPaletteTokens.lightAmber, LightColors.surface, 4.5)
        assertContrast("lightInfo on surface", HortusPaletteTokens.lightInfo, LightColors.surface, 4.5)

        val darkSurfaces = listOf(
            "surface" to DarkColors.surface,
            "surfaceContainerLow" to DarkColors.surfaceContainerLow,
            "surfaceContainer" to DarkColors.surfaceContainer,
            "surfaceContainerHigh" to DarkColors.surfaceContainerHigh,
        )
        for ((name, bg) in darkSurfaces) {
            assertContrast("dark onBackground on $name", DarkColors.onBackground, bg, 4.5)
            assertContrast("dark onSurface on $name", DarkColors.onSurface, bg, 4.5)
            assertContrast("dark onSurfaceVariant on $name", DarkColors.onSurfaceVariant, bg, 4.5)
            assertContrast("dark primary on $name", DarkColors.primary, bg, 4.5)
        }
        assertContrast("darkDanger on surface", HortusPaletteTokens.darkDanger, DarkColors.surface, 4.5)
        assertContrast("darkSuccess on surface", HortusPaletteTokens.darkSuccess, DarkColors.surface, 4.5)
        assertContrast("darkAmber on surface", HortusPaletteTokens.darkAmber, DarkColors.surface, 4.5)
        assertContrast("darkInfo on surface", HortusPaletteTokens.darkInfo, DarkColors.surface, 4.5)
    }

    private fun assertContrast(label: String, fg: Color, bg: Color, minRatio: Double) {
        val ratio = contrastRatio(fg, bg)
        assertTrue("$label contrast %.2f < %.2f".format(ratio, minRatio), ratio >= minRatio)
    }

    private fun contrastRatio(a: Color, b: Color): Double {
        val la = relativeLuminance(a)
        val lb = relativeLuminance(b)
        val lighter = max(la, lb)
        val darker = min(la, lb)
        return (lighter + 0.05) / (darker + 0.05)
    }

    private fun relativeLuminance(color: Color): Double {
        fun channel(c: Float): Double {
            val v = c.toDouble()
            return if (v <= 0.03928) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * channel(color.red) + 0.7152 * channel(color.green) + 0.0722 * channel(color.blue)
    }
}
