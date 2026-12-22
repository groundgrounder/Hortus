// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.agent.AgentComposerAction
import io.github.groundgrounder.hortus.agent.AgentKey
import io.github.groundgrounder.hortus.agent.AgentPanelAction
import io.github.groundgrounder.hortus.agent.classifyAgentComposerKey
import io.github.groundgrounder.hortus.agent.classifyAgentPanelKey
import io.github.groundgrounder.hortus.agent.insertNewlineAtRange
import io.github.groundgrounder.hortus.core.DiagramIdentity
import io.github.groundgrounder.hortus.core.SceneData
import io.github.groundgrounder.hortus.reader.editor.BlockLineMode
import io.github.groundgrounder.hortus.reader.editor.EditorPreview
import io.github.groundgrounder.hortus.reader.editor.LivePreviewProjection
import io.github.groundgrounder.hortus.reader.editor.SourceRange
import io.github.groundgrounder.hortus.reader.editor.classifyBlockLineMode
import io.github.groundgrounder.hortus.reader.editor.computeLineSpacingExtraPx
import io.github.groundgrounder.hortus.reader.editor.isValidParagraphBoundary
import io.github.groundgrounder.hortus.reader.editor.mediaDrawScale
import io.github.groundgrounder.hortus.reader.render.DIAGRAM_LOGICAL_FONT_SIZE
import io.github.groundgrounder.hortus.reader.render.DiagramBitmapCacheStore
import io.github.groundgrounder.hortus.reader.render.diagramUnitScale
import io.github.groundgrounder.hortus.reader.render.previewDrawZoom
import io.github.groundgrounder.hortus.reader.state.ViewModeState
import io.github.groundgrounder.hortus.reader.ui.EscapeTarget
import io.github.groundgrounder.hortus.reader.ui.GlobalShortcut
import io.github.groundgrounder.hortus.reader.ui.ShortcutKey
import io.github.groundgrounder.hortus.reader.ui.classifyGlobalShortcut
import io.github.groundgrounder.hortus.reader.ui.resolveEscapeTarget
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class And160ERegressionTest {
    @Test
    fun diagramBitmapCacheReusesEntriesRejectsOversizeAndResetsSafely() {
        val store = DiagramBitmapCacheStore<String>(
            maxEntries = 2,
            maxDimensionPx = 4096,
            maxEntryPixels = 1_000_000L,
            maxTotalPixels = 1_500_000L,
        )
        var created = 0
        val first = store.getOrCreate("a", 800, 600) { w, h -> "bmp-${++created}-${w}x$h" }
        assertEquals("bmp-1-800x600", first)
        assertEquals(first, store.getOrCreate("a", 800, 600) { _, _ -> error("must reuse cached entry") })
        assertEquals(1, store.size())
        assertEquals(480_000L, store.pixelCount())

        // Oversized side and pixel budget return null without mutating cache.
        assertFalse(store.isCacheable(4097, 100))
        assertFalse(store.isCacheable(2000, 600))
        assertFalse(store.isCacheable(0, 100))
        assertNull(store.getOrCreate("too-wide", 5000, 200) { _, _ -> error("must not create oversized bitmap") })
        assertEquals(1, store.size())

        // Pixel budget eviction removes oldest entry while keeping live reference usable.
        val second = store.getOrCreate("b", 1000, 800) { w, h -> "bmp-${++created}-${w}x$h" }
        assertEquals("bmp-2-1000x800", second)
        assertEquals(2, store.size())
        assertEquals(1_280_000L, store.pixelCount())

        // Touch "a" then insert "c" -> "b" is evicted due to LRU & pixel budget.
        assertEquals(first, store.get("a"))
        val third = store.getOrCreate("c", 900, 700) { w, h -> "bmp-${++created}-${w}x$h" }
        assertEquals("bmp-3-900x700", third)
        assertEquals(first, store.get("a"))
        assertNull(store.get("b"))
        assertEquals(2, store.size())
        assertEquals(480_000L + 630_000L, store.pixelCount())

        // Unusable cached entry is transparently replaced.
        val replaced = store.getOrCreate("a", 800, 600, isUsable = { false }) { w, h -> "bmp-${++created}-${w}x$h" }
        assertEquals("bmp-4-800x600", replaced)

        store.clear()
        assertEquals(0, store.size())
        assertEquals(0L, store.pixelCount())
    }

    @Test
    fun editorDiagramScaleLineSpacingAndMultiLineFenceCollapseMatchReader() {
        val bodySizePx = 34f
        val density = 2f
        val unitScale = diagramUnitScale(bodySizePx, density)
        assertEquals(bodySizePx / DIAGRAM_LOGICAL_FONT_SIZE, unitScale, 0.0001f)

        val sceneWidth = 200.0
        val availableWidth = 1000
        val expectedZoom = previewDrawZoom(sceneWidth, availableWidth, unitScale)
        val identity = DiagramIdentity("test.md", 0u, 1uL, false, 0uL, 1uL)
        val preview = EditorPreview.Diagram(
            SourceRange(0, 10),
            SceneData(1u, identity, null, null, sceneWidth, 100.0, emptyList(), emptyList(), 0uL, 0.0, null, "flowchart"),
        )
        // Must not clamp to 2f when unitScale is larger.
        assertTrue(unitScale > 2f)
        assertEquals(expectedZoom, mediaDrawScale(preview, sceneWidth.toFloat(), availableWidth, unitScale), 0.0001f)

        // Wide diagram shrinks to fit availableWidth.
        val wideScene = SceneData(1u, identity, null, null, 1000.0, 100.0, emptyList(), emptyList(), 0uL, 0.0, null, "flowchart")
        val widePreview = EditorPreview.Diagram(SourceRange(0, 10), wideScene)
        assertEquals(1.0f, mediaDrawScale(widePreview, 1000f, 1000, unitScale), 0.0001f)

        // Non-media line spacing calculation matches multiplier delta and respects cap.
        assertEquals(0, computeLineSpacingExtraPx(20, 1.0f))
        assertEquals(14, computeLineSpacingExtraPx(20, 1.72f))
        assertEquals(43, computeLineSpacingExtraPx(400, 1.72f, maxReferenceHeight = 60))

        // Multi-line mermaid fence including blank inner line and closing fence collapses cleanly.
        val doc = "Intro\n```mermaid\nflowchart LR\n\nA --> B\n```\nAfter"
        val projection = LivePreviewProjection(doc, emptyList())
        val fenceStart = doc.indexOf("```mermaid")
        val fenceEnd = doc.indexOf("```\nAfter") + 3
        val blockRange = SourceRange(fenceStart, fenceEnd)
        val blocks = listOf(blockRange to true)

        assertEquals(BlockLineMode.TEXT_LINE, classifyBlockLineMode(0, projection.lineContent(0), emptyList(), projection))
        assertEquals(BlockLineMode.BLOCK_MEDIA_LINE, classifyBlockLineMode(1, projection.lineContent(1), blocks, projection))
        assertEquals(BlockLineMode.COLLAPSED_LINE, classifyBlockLineMode(2, projection.lineContent(2), blocks, projection))
        // Blank line inside fence (line 3) must collapse too.
        assertEquals(0, projection.lineContent(3).length)
        assertEquals(BlockLineMode.COLLAPSED_LINE, classifyBlockLineMode(3, projection.lineContent(3), blocks, projection))
        assertEquals(BlockLineMode.COLLAPSED_LINE, classifyBlockLineMode(4, projection.lineContent(4), blocks, projection))
        assertEquals(BlockLineMode.COLLAPSED_LINE, classifyBlockLineMode(5, projection.lineContent(5), blocks, projection))
        assertEquals(BlockLineMode.TEXT_LINE, classifyBlockLineMode(6, projection.lineContent(6), emptyList(), projection))

        for (line in 0 until projection.lineCount) {
            val full = projection.lineRange(line)
            assertTrue("Line $line should satisfy SPAN_PARAGRAPH", isValidParagraphBoundary(doc, full.start, full.end))
        }
        assertFalse(isValidParagraphBoundary("a\rb", 2, 3))
        assertFalse(isValidParagraphBoundary(doc, 1, 5))
    }

    @Test
    fun viewModeStateMaintainsOrthogonalMatrixAndPerPathIsolation() {
        val a = "Notes/A.md"
        val b = "Notes/B.md"
        val yaml = "config.yaml"
        val mmd = "chart.mmd"

        var state = ViewModeState()
        assertFalse(state.editing)
        assertFalse(state.isSourceMode(a, isMarkdown = true))
        assertFalse(state.usesReadOnlySource(a, isMarkdown = true))

        // Reading + rendered -> Reading + source (does NOT start editing).
        state = state.toggleSourceMode(a, isMarkdown = true)
        assertFalse(state.editing)
        assertTrue(state.isSourceMode(a, isMarkdown = true))
        assertTrue(state.usesReadOnlySource(a, isMarkdown = true))
        assertFalse(state.isSourceMode(b, isMarkdown = true))

        // Reading + source -> Editing + source (preserves sourceMode).
        state = state.toggleEditing()
        assertTrue(state.editing)
        assertTrue(state.isSourceMode(a, isMarkdown = true))
        assertFalse(state.usesReadOnlySource(a, isMarkdown = true))
        assertFalse(state.isSourceMode(b, isMarkdown = true))

        // Editing + source -> Editing + preview (does NOT exit editing).
        state = state.toggleSourceMode(a, isMarkdown = true)
        assertTrue(state.editing)
        assertFalse(state.isSourceMode(a, isMarkdown = true))

        // Editing + preview -> Editing + source -> Reading + source -> Reading + rendered.
        state = state.toggleSourceMode(a, isMarkdown = true).toggleEditing()
        assertFalse(state.editing)
        assertTrue(state.usesReadOnlySource(a, isMarkdown = true))
        state = state.toggleSourceMode(a, isMarkdown = true)
        assertFalse(state.editing)
        assertFalse(state.usesReadOnlySource(a, isMarkdown = true))

        // Companion plain-text and .mmd are always source mode and non-toggleable.
        assertTrue(state.isSourceMode(yaml, isMarkdown = false))
        assertTrue(state.isSourceMode(mmd, isMarkdown = false))
        assertFalse(state.usesReadOnlySource(yaml, isMarkdown = false))
        val unchanged = state.toggleSourceMode(yaml, isMarkdown = false).toggleSourceMode(mmd, isMarkdown = false)
        assertEquals(state, unchanged)

        // Rename and remove keep per-path isolation clean.
        val isolated = ViewModeState().toggleSourceMode(a, isMarkdown = true)
            .renamePaths { path -> if (path == a) "Notes/Renamed.md" else path }
        assertFalse(isolated.isSourceMode(a, isMarkdown = true))
        assertTrue(isolated.isSourceMode("Notes/Renamed.md", isMarkdown = true))
        assertFalse(isolated.removePaths(setOf("Notes/Renamed.md")).isSourceMode("Notes/Renamed.md", isMarkdown = true))
    }

    @Test
    fun agentKeyboardAndGlobalShortcutsFollowPriorityAndImeGuards() {
        // Composer Enter sends when non-empty, idle, and not composing.
        assertEquals(
            AgentComposerAction.SEND,
            classifyAgentComposerKey(AgentKey.ENTER, true, false, false, false, false, false, false, true).action,
        )
        assertEquals(
            AgentComposerAction.SEND,
            classifyAgentComposerKey(AgentKey.NUMPAD_ENTER, true, false, false, false, false, false, false, true).action,
        )
        assertTrue(
            classifyAgentComposerKey(AgentKey.ENTER, true, false, false, false, false, false, false, true).consume,
        )
        // Busy or blank draft consumes plain Enter without sending.
        val busyDecision = classifyAgentComposerKey(AgentKey.ENTER, true, false, false, false, false, false, true, true)
        assertEquals(AgentComposerAction.NONE, busyDecision.action)
        assertTrue(busyDecision.consume)
        val blankDecision = classifyAgentComposerKey(AgentKey.ENTER, true, false, false, false, false, false, false, false)
        assertEquals(AgentComposerAction.NONE, blankDecision.action)
        assertTrue(blankDecision.consume)

        // Shift+Enter and Ctrl/Meta+Enter insert newline explicitly.
        val shiftEnter = classifyAgentComposerKey(AgentKey.ENTER, true, false, true, false, false, false, false, true)
        assertEquals(AgentComposerAction.INSERT_NEWLINE, shiftEnter.action)
        assertTrue(shiftEnter.consume)
        val ctrlEnter = classifyAgentComposerKey(AgentKey.ENTER, true, false, false, true, false, false, false, true)
        assertEquals(AgentComposerAction.INSERT_NEWLINE, ctrlEnter.action)
        assertTrue(ctrlEnter.consume)
        assertEquals("ab\ncd" to 3, insertNewlineAtRange("abcd", 2, 2))
        assertEquals("a\nd" to 2, insertNewlineAtRange("abcd", 1, 3))

        // IME composing lets Enter and Esc pass straight to the IME.
        assertFalse(
            classifyAgentComposerKey(AgentKey.ENTER, true, true, false, false, false, false, false, true).consume,
        )
        assertFalse(
            classifyAgentPanelKey(AgentKey.ESCAPE, true, true, false, false, false, false, true, true, true, true).consume,
        )

        // Panel Esc priority: history > stop > back to note > none.
        assertEquals(
            AgentPanelAction.CLOSE_HISTORY,
            classifyAgentPanelKey(AgentKey.ESCAPE, true, false, false, false, false, false, true, true, true, true).action,
        )
        assertEquals(
            AgentPanelAction.STOP_ACTIVE,
            classifyAgentPanelKey(AgentKey.ESCAPE, true, false, false, false, false, false, false, true, true, true).action,
        )
        assertEquals(
            AgentPanelAction.BACK_TO_NOTE,
            classifyAgentPanelKey(AgentKey.ESCAPE, true, false, false, false, false, false, false, false, true, true).action,
        )
        assertEquals(
            AgentPanelAction.NONE,
            classifyAgentPanelKey(AgentKey.ESCAPE, true, false, false, false, false, false, false, false, false, true).action,
        )
        assertEquals(
            AgentPanelAction.NEW_SESSION,
            classifyAgentPanelKey(AgentKey.N, true, false, false, true, false, false, true, false, false, true).action,
        )
        assertEquals(
            AgentPanelAction.NEW_SESSION,
            classifyAgentPanelKey(AgentKey.N, true, false, false, false, true, false, false, false, false, true).action,
        )
        assertEquals(
            AgentPanelAction.NONE,
            classifyAgentPanelKey(AgentKey.N, true, false, false, true, false, false, false, false, false, false).action,
        )

        // Global shortcuts support both Ctrl and Meta, ignore repeats/Alt/Shift.
        assertEquals(GlobalShortcut.TOGGLE_EDIT, classifyGlobalShortcut(ShortcutKey.E, true, 0, true, false, false, false, false))
        assertEquals(GlobalShortcut.TOGGLE_EDIT, classifyGlobalShortcut(ShortcutKey.E, true, 0, false, true, false, false, false))
        assertEquals(GlobalShortcut.TOGGLE_SOURCE_MODE, classifyGlobalShortcut(ShortcutKey.SLASH, true, 0, true, false, false, false, false))
        assertEquals(GlobalShortcut.OPEN_SEARCH, classifyGlobalShortcut(ShortcutKey.K, true, 0, true, false, false, false, false))
        assertEquals(GlobalShortcut.OPEN_SEARCH, classifyGlobalShortcut(ShortcutKey.P, true, 0, false, true, false, false, false))
        assertEquals(GlobalShortcut.FIND_OR_SEARCH, classifyGlobalShortcut(ShortcutKey.F, true, 0, true, false, false, false, false))
        assertEquals(GlobalShortcut.SAVE, classifyGlobalShortcut(ShortcutKey.S, true, 0, false, true, false, false, false))
        assertNull(classifyGlobalShortcut(ShortcutKey.E, true, 1, true, false, false, false, false))
        assertNull(classifyGlobalShortcut(ShortcutKey.E, true, 0, true, false, true, false, false))
        assertNull(classifyGlobalShortcut(ShortcutKey.E, true, 0, true, false, false, true, false))
        assertNull(classifyGlobalShortcut(ShortcutKey.ESCAPE, true, 0, false, false, false, false, true))

        // Global Esc overlay precedence.
        assertEquals(EscapeTarget.SETTINGS, resolveEscapeTarget(true, true, true, true, true, true, false))
        assertEquals(EscapeTarget.SEARCH, resolveEscapeTarget(false, true, true, true, true, true, false))
        assertEquals(EscapeTarget.EDITOR_FIND, resolveEscapeTarget(false, false, true, true, true, true, false))
        assertEquals(EscapeTarget.KNOWLEDGE, resolveEscapeTarget(false, false, true, false, true, true, false))
        assertEquals(EscapeTarget.PHONE_AGENT, resolveEscapeTarget(false, false, false, false, false, true, false))
        assertEquals(EscapeTarget.NONE, resolveEscapeTarget(false, false, false, false, false, true, true))
        assertEquals(EscapeTarget.NONE, resolveEscapeTarget(false, false, true, false, false, false, false))
    }
}
