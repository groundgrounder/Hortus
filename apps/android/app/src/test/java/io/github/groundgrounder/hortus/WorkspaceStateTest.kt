// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.app.ReadableFile
import io.github.groundgrounder.hortus.core.settings.AppSettings
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.core.settings.ReaderSpacing
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.state.DocumentPanes
import io.github.groundgrounder.hortus.reader.state.SidebarSide.LEFT
import io.github.groundgrounder.hortus.reader.state.SidebarSide.RIGHT
import io.github.groundgrounder.hortus.reader.state.SourceLines
import io.github.groundgrounder.hortus.reader.state.WorkspaceLayout
import io.github.groundgrounder.hortus.reader.state.WorkspaceLayoutRepository
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool.*
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class WorkspaceStateTest {
    @get:Rule val temporary = TemporaryFolder()

    @Test
    fun sidebarsSplitMoveAndMerge() {
        val split = WorkspaceLayout().move(SEARCH, LEFT, 1)
        assertEquals(listOf(FILES, TAGS), split.left.groups[0].tools)
        assertEquals(listOf(SEARCH), split.left.groups[1].tools)
        val moved = split.move(SEARCH, RIGHT, 1)
        assertEquals(1, moved.left.groups.size)
        assertEquals(SEARCH, moved.right.groups.last().active)
        val merged = moved.update(RIGHT, moved.right.merge())
        assertEquals(listOf(OUTLINE, BACKLINKS, CHANGES, AGENT, SEARCH), merged.right.groups.single().tools)
    }

    @Test
    fun lastToolCannotLeaveItsSidebarOrSplitOnItsOwn() {
        val layout = WorkspaceLayout().move(SEARCH, RIGHT, 0).move(TAGS, RIGHT, 0)
        assertEquals(listOf(FILES), layout.left.groups.single().tools)
        assertEquals(layout, layout.move(FILES, RIGHT, 0))
        assertEquals(layout, layout.move(FILES, LEFT, 1))
    }

    @Test
    fun layoutRoundTripAndInvalidFallback() {
        val repository = WorkspaceLayoutRepository(temporary.root)
        val layout = WorkspaceLayout().move(FILES, LEFT, 1).let {
            it.update(RIGHT, it.right.copy(visible = false, upperFraction = 0.72f))
        }
        repository.write(layout)
        assertEquals(layout, repository.read())
        val file = temporary.root.resolve("android-layout.json")
        file.writeText(file.readText().replace("\"SEARCH\"", "\"TAGS\""))
        assertEquals(WorkspaceLayout(), repository.read())
        file.writeText("{\"left\":")
        assertEquals(WorkspaceLayout(), repository.read())
    }

    @Test
    fun tabsRemainUniqueAcrossFocusSplitMoveCloseAndReset() {
        val a = "one.md"
        val b = "two.md"
        val c = "config.yaml"
        val base = DocumentPanes().open(a).open(b).open(a)
        assertEquals(listOf(a, b), base.focused.tabs)
        val split = base.split(b).open(c)
        val left = split.panes.first().id
        val right = split.panes.last().id
        assertEquals(a, split.panes.first().active)
        assertEquals(c, split.focused.active)
        assertEquals(left, split.open(a, right).focusedId)
        val moved = split.move(c, left)
        assertEquals(listOf(a, c), moved.focused.tabs)
        assertEquals(right, moved.panes.last().id)
        assertEquals(listOf(a, c), moved.close(b).panes.single().tabs)
        assertEquals(listOf(a, c, b), moved.reset().panes.single().tabs)
        assertEquals(c, moved.reset().focused.active)
        assertNull(DocumentPanes().open(a).close(a).focused.active)
    }

    @Test
    fun allThirteenExtensionsAreCaseInsensitive() {
        val extensions = mapOf(
            ReadableFile.MARKDOWN to listOf("MD", "markdown", "mKd", "mdown", "mkdn"),
            ReadableFile.MERMAID to listOf("MmD"),
            ReadableFile.PLAIN_TEXT to listOf("txt", "Yaml", "YML", "toml", "JSON", "csv", "tsv"),
        )
        extensions.forEach { (kind, suffixes) ->
            suffixes.forEach { assertEquals(kind, ReadableFile.fromPath("dir/file.$it")) }
        }
        assertNull(ReadableFile.fromPath("dir.md/file"))
        assertNull(ReadableFile.fromPath("file.pdf"))
        assertNull(ReadableFile.fromPath(".md"))
    }

    @Test
    fun sourceAnchorsMapToUtf16AcrossLineEndings() {
        assertEquals(SourceLines(42, 42), SourceLines.fromTarget("note.md#L42"))
        assertEquals(SourceLines(42, 60), SourceLines.fromTarget("data.csv#L42-L60"))
        assertEquals(SourceLines(42, 42), SourceLines.fromTarget("note:42"))
        assertNull(SourceLines.fromTarget("note#L0"))
        assertNull(SourceLines.fromTarget("note#heading"))
        assertEquals(4 until 9, SourceLines(2, 3).offsets("😀\r\nab\rc\nlast"))
    }

    @Test
    fun typographyRoundTripsAndOldSettingsKeepDefaults() {
        val legacy = AppSettings.fromJson("""{"themeMode":"dark","fontSizeSp":21}""")
        assertEquals(ThemeMode.DARK, legacy.themeMode)
        assertEquals(21f, legacy.fontSizeSp, 0.001f)
        assertEquals(ReaderFont.SANS, legacy.readerFont)
        assertEquals(ReaderSpacing.COMFORTABLE, legacy.readerSpacing)
        for (font in ReaderFont.entries) for (spacing in ReaderSpacing.entries) {
            val settings = legacy.copy(readerFont = font, readerSpacing = spacing)
            assertEquals(settings, AppSettings.fromJson(settings.toJson()))
        }
        assertEquals(AppSettings(), AppSettings.fromJson("{"))
    }
}
