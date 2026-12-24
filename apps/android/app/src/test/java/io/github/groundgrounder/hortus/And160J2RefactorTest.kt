// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus

import io.github.groundgrounder.hortus.agent.AgentConversation
import io.github.groundgrounder.hortus.agent.AgentMarkdownStreamCache
import io.github.groundgrounder.hortus.agent.AgentMessage
import io.github.groundgrounder.hortus.agent.AgentStep
import io.github.groundgrounder.hortus.agent.agentMarkdownBlocks
import io.github.groundgrounder.hortus.agent.decodeAgentTranscript
import io.github.groundgrounder.hortus.agent.drainAgentTurnEvents
import io.github.groundgrounder.hortus.core.KnowledgeMarkupInfo
import io.github.groundgrounder.hortus.core.ApiAgentEventInfo
import io.github.groundgrounder.hortus.core.model.DecodedReadingModel
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.DocumentOutline
import io.github.groundgrounder.hortus.core.model.QuickRow
import io.github.groundgrounder.hortus.core.model.SearchRow
import io.github.groundgrounder.hortus.core.model.SearchSnippet
import io.github.groundgrounder.hortus.core.settings.AppSettings
import io.github.groundgrounder.hortus.core.settings.ConfigJson
import io.github.groundgrounder.hortus.core.settings.ReaderFont
import io.github.groundgrounder.hortus.core.settings.ReaderSpacing
import io.github.groundgrounder.hortus.core.settings.ThemeMode
import io.github.groundgrounder.hortus.reader.editor.LivePreviewProjection
import io.github.groundgrounder.hortus.reader.editor.parseFrontmatterBlock
import io.github.groundgrounder.hortus.reader.state.ChangesDetailCache
import io.github.groundgrounder.hortus.reader.state.SearchBackend
import io.github.groundgrounder.hortus.reader.state.SearchKnowledgeController
import io.github.groundgrounder.hortus.reader.deriveDebugSideMode
import io.github.groundgrounder.hortus.reader.model.SearchTab
import io.github.groundgrounder.hortus.reader.state.SidebarLayout
import io.github.groundgrounder.hortus.reader.state.SidebarSide
import io.github.groundgrounder.hortus.reader.state.ToolGroup
import io.github.groundgrounder.hortus.reader.state.WorkspaceLayout
import io.github.groundgrounder.hortus.reader.state.WorkspaceLayoutRepository
import io.github.groundgrounder.hortus.reader.state.WorkspaceTool
import io.github.groundgrounder.hortus.reader.state.evictHiddenPaneContents
import io.github.groundgrounder.hortus.reader.ui.isTopLevelYamlKeyLine
import io.github.groundgrounder.hortus.reader.ui.parseFrontmatterProperties
import io.github.groundgrounder.hortus.reader.ui.scanYamlFrontmatter
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class And160J2RefactorTest {
    @Test
    fun agentStreamingBatchesDeltasFlushesBeforeBarrierAndStopsOnExitedOrClosingTimeout() = runBlocking {
        var now = 0L
        val log = mutableListOf<String>()
        val events = ArrayDeque<Pair<Long, ApiAgentEventInfo?>>(
            listOf(
                0L to ApiAgentEventInfo.TextDelta(1u, "He"),
                10L to ApiAgentEventInfo.TextDelta(1u, "llo "),
                20L to ApiAgentEventInfo.ThoughtDelta(1u, "Think"),
                30L to ApiAgentEventInfo.ToolUpdated(1u, 7u, "read_note", "read_note", "in_progress", listOf("a.md")),
                35L to ApiAgentEventInfo.TextDelta(1u, "wor"),
                45L to ApiAgentEventInfo.TextDelta(1u, "ld"),
                80L to ApiAgentEventInfo.ApprovalRequested(9u, 1u, 7u, "Approve", emptyList()),
                82L to ApiAgentEventInfo.ApprovalResolved(9u, "allowed"),
                84L to ApiAgentEventInfo.Error(1u, "agent.rate_limited"),
                86L to ApiAgentEventInfo.TurnFinished(1u, "completed"),
            ),
        )
        var conversation = AgentConversation().send("Hi", notePath = "a.md")
        drainAgentTurnEvents(
            pollEvent = {
                val (t, e) = events.removeFirst()
                now = t
                e
            },
            queryState = { "running" },
            nowMs = { now },
            isEnding = { false },
            onDeltaBatch = { batch ->
                log += "batch:${batch.size}"
                conversation = conversation.applyDeltas(batch)
            },
            onImmediateEvent = { event ->
                log += "imm:${event::class.simpleName}"
                conversation = conversation.update(event)
                event is ApiAgentEventInfo.TurnFinished
            },
            onAbnormalExit = { error("unexpected abnormal exit") },
            batchWindowMs = 40L,
        )
        assertEquals(
            listOf(
                "batch:3",
                "imm:ToolUpdated",
                "batch:2",
                "imm:ApprovalRequested",
                "imm:ApprovalResolved",
                "imm:Error",
                "imm:TurnFinished",
            ),
            log,
        )
        val assistant = conversation.items.last() as AgentMessage.Assistant
        assertEquals("Hello world", assistant.text)
        assertEquals(AgentStep.Thought("Think"), assistant.steps[0])
        assertEquals("read_note", (assistant.steps[1] as AgentStep.Tool).kind)
        assertEquals("allowed", assistant.approvals.single().disposition)

        // Exited state terminates empty polling cleanly.
        var exitedCalled = false
        drainAgentTurnEvents(
            pollEvent = { now += 150L; null },
            queryState = { "exited" },
            nowMs = { now },
            isEnding = { false },
            onDeltaBatch = {},
            onImmediateEvent = { false },
            onAbnormalExit = { exitedCalled = true },
        )
        assertTrue(exitedCalled)

        // Closing state stops after bounded drain window.
        var closingNow = 100L
        var closingPolls = 0
        var timedOut = false
        drainAgentTurnEvents(
            pollEvent = { closingNow += 600L; closingPolls++; null },
            queryState = { "closing" },
            nowMs = { closingNow },
            isEnding = { true },
            onDeltaBatch = {},
            onImmediateEvent = { false },
            onAbnormalExit = { timedOut = true },
            closingDrainMs = 1_500L,
        )
        assertTrue(timedOut)
        assertTrue("expected bounded closing polls, got $closingPolls", closingPolls in 3..5)
    }

    @Test
    fun agentUserAttachmentPinsPerMessageAndLegacyTranscriptRemainsCompatible() {
        val conversation = AgentConversation()
            .send("First", notePath = "Folder/First.md")
            .update(ApiAgentEventInfo.ToolUpdated(1u, 1u, "edit_note", "edit_note", "pending", listOf("diff input")))
            .update(ApiAgentEventInfo.ToolUpdated(1u, 1u, null, null, "completed", listOf("edited")))
            .update(ApiAgentEventInfo.TextDelta(1u, "Done 1"))
            .update(ApiAgentEventInfo.TurnFinished(1u, "completed"))
            .send("Second", notePath = "Second.md")
            .update(ApiAgentEventInfo.TextDelta(2u, "Done 2"))
            .update(ApiAgentEventInfo.TurnFinished(2u, "completed"))

        assertEquals("Folder/First.md", (conversation.items[0] as AgentMessage.User).notePath)
        assertEquals("Second.md", (conversation.items[2] as AgentMessage.User).notePath)

        val decoded = decodeAgentTranscript(conversation.transcript())
        assertEquals("Folder/First.md", (decoded.conversation.items[0] as AgentMessage.User).notePath)
        assertEquals("Second.md", (decoded.conversation.items[2] as AgentMessage.User).notePath)
        val tool = (decoded.conversation.items[1] as AgentMessage.Assistant).steps.single() as AgentStep.Tool
        assertEquals("edit_note", tool.kind)
        assertEquals("diff input", tool.inputSummary)

        // Legacy transcript JSON without kind/input_summary/note_path decodes cleanly.
        val legacyJson = """
            {"version":1,"items":[
              {"kind":"user","text":"Old question"},
              {"kind":"trace_group","steps":[{"step_kind":"tool","title":"read_note","status":"completed","output":"ok"}]},
              {"kind":"assistant","text":"Old answer"}
            ]}
        """.trimIndent()
        val legacy = decodeAgentTranscript(legacyJson)
        assertFalse(legacy.corrupt)
        assertNull((legacy.conversation.items[0] as AgentMessage.User).notePath)
        val legacyTool = (legacy.conversation.items[1] as AgentMessage.Assistant).steps.single() as AgentStep.Tool
        assertEquals("", legacyTool.kind)
        assertEquals("", legacyTool.inputSummary)
        assertEquals("read_note", legacyTool.title)
    }

    @Test
    fun agentMarkdownStreamCacheMatchesFullParseAcrossTokenAppends() {
        val full = "# Title\n\nParagraph with **bold**.\n\n```kt\nval x = 1\n```\n\n| A | B |\n| :--- | ---: |\n| 1 | 2 |\n\nTail text"
        val cache = AgentMarkdownStreamCache()
        val step = 5
        var end = step
        while (end < full.length) {
            val slice = full.substring(0, end)
            assertEquals(agentMarkdownBlocks(slice), cache.update(slice).map { it.block })
            end += step
        }
        assertEquals(agentMarkdownBlocks(full), cache.update(full).map { it.block })
        // Resetting with a different message clears frozen prefix cleanly.
        val other = "New **reply**"
        assertEquals(agentMarkdownBlocks(other), cache.update(other).map { it.block })
    }

    @Test
    fun changesDetailCacheHitsRetainsPrunesAndRejectsStalePutsAfterClear() {
        val cache = ChangesDetailCache<String>()
        val gen1 = cache.currentGeneration()
        cache.put("s1|a.md|d1", "detail-a", gen1)
        cache.put("s1|b.md|d2", "detail-b", gen1)
        assertEquals("detail-a", cache.get("s1|a.md|d1"))
        cache.retainKeys(setOf("s1|a.md|d1"))
        assertNull(cache.get("s1|b.md|d2"))
        assertEquals("detail-a", cache.get("s1|a.md|d1"))

        // Clear increments generation so stale in-flight result is discarded.
        cache.clear()
        assertNull(cache.get("s1|a.md|d1"))
        cache.put("s1|a.md|d1", "stale-detail", gen1)
        assertNull(cache.get("s1|a.md|d1"))
        cache.put("s1|c.md|d3", "fresh-detail", cache.currentGeneration())
        assertEquals("fresh-detail", cache.get("s1|c.md|d3"))
    }

    @Test
    fun overlayAndSidebarSearchStayIsolated() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        var cancelledCount = 0
        val backend = object : SearchBackend {
            override fun newCancel(): () -> Unit = { cancelledCount++ }
            override suspend fun quickOpen(query: String, limit: Int): List<QuickRow> =
                listOf(QuickRow("Quick/$query.md", query, emptyList(), emptyList()))
            override suspend fun search(query: String, cancel: () -> Unit): List<SearchRow> =
                listOf(SearchRow("Note/$query.md", query, 1, listOf(SearchSnippet(0, query.length, query, 0))))
        }
        val controller = SearchKnowledgeController(
            scope = scope,
            vaultRepository = null,
            documentRepository = null,
            currentContent = { null },
            searchBackend = backend,
            nowMs = { 1_000L },
        )
        try {
            controller.showSidebarSearch()
            controller.setSidebarSearchQuery("alpha")
            controller.awaitSearchIdle()
            assertEquals("alpha", controller.sidebarSearchState.value.query)
            assertEquals(listOf("Note/alpha.md"), controller.sidebarSearchState.value.full.map { it.path })

            controller.openSearch(isEditing = false)
            controller.setSearchQuery("beta")
            controller.awaitSearchIdle()
            controller.closeSearch()

            assertEquals("alpha", controller.sidebarSearchState.value.query)
            assertEquals(listOf("Note/alpha.md"), controller.sidebarSearchState.value.full.map { it.path })
            assertEquals(SearchTab.QUICK, controller.searchState.value.tab)
            assertFalse(controller.searchState.value.open)
            assertEquals("beta", controller.searchState.value.query)
            assertTrue(cancelledCount >= 1)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun unifiedFrontmatterScanHandlesEllipsisUnclosedCommentsAndIndentation() {
        val doc = "---\ntitle: \"Hello\"\n# comment\ntags:\n  - one\n  - two\nnested:\n  child: ignored\n...\nBody"
        val projection = LivePreviewProjection(doc, emptyList())
        val block = parseFrontmatterBlock(doc, projection)
        assertNotNull(block)
        assertEquals(8, block!!.closingLine)
        assertEquals(3, block.propertyCount)

        val props = parseFrontmatterProperties(doc)
        assertEquals(listOf("title", "tags", "nested"), props.map { it.key })
        assertEquals(listOf("one", "two"), props[1].values)

        val unclosed = "---\ntitle: Unclosed\nbody: line\n"
        assertNull(parseFrontmatterBlock(unclosed, LivePreviewProjection(unclosed, emptyList())))
        assertNotNull(scanYamlFrontmatter(unclosed.lines().size, unclosed.lines()::get, requireOpeningFence = false, requireClosingFence = false))

        assertTrue(isTopLevelYamlKeyLine("status: active"))
        assertFalse(isTopLevelYamlKeyLine("  child: value"))
        assertFalse(isTopLevelYamlKeyLine("# key: comment"))
        assertFalse(isTopLevelYamlKeyLine("- item: value"))
    }

    @Test
    fun settingsAndWorkspaceLayoutEncodeWithConfigJsonRoundTrip() {
        val settings = AppSettings(
            themeMode = ThemeMode.DARK,
            fontSizeSp = 22.5f,
            readerFont = ReaderFont.SERIF,
            readerSpacing = ReaderSpacing.RELAXED,
        )
        val encodedSettings = settings.toJson()
        ConfigJson.read(encodedSettings)
        assertEquals(settings, AppSettings.fromJson(encodedSettings))

        val layout = WorkspaceLayout()
            .move(WorkspaceTool.AGENT, SidebarSide.LEFT, 1)
            .let { it.update(SidebarSide.LEFT, it.left.copy(upperFraction = 0.65f)) }
            .let { it.update(SidebarSide.RIGHT, it.right.copy(visible = false)) }
        val encodedLayout = WorkspaceLayoutRepository.encode(layout)
        ConfigJson.read(encodedLayout)
        assertEquals(layout, WorkspaceLayoutRepository.decode(encodedLayout))
    }

    @Test
    fun evictHiddenPaneContentsDropsHiddenTabsButProtectsVisibleAndDirtyEditor() {
        fun note(path: String) = NoteContent(
            vaultPath = "/v",
            path = path,
            revision = 1L,
            model = DecodedReadingModel(1L, 1L, "", emptyList(), 0),
            items = emptyList(),
            media = emptyList(),
            math = emptyList(),
            knowledge = KnowledgeMarkupInfo(emptyList(), emptyList()),
            sourceText = "body-$path",
            outline = DocumentOutline(0uL, emptyList()),
            readOnlyReason = null,
            diagramBlocks = emptyList(),
            width = 600,
            bodySize = 17f,
            isMmd = false,
            isPlainText = false,
        )
        val initial = mapOf(
            "a.md" to note("a.md"),
            "b.md" to note("b.md"),
            "dirty.md" to note("dirty.md"),
            "hidden.md" to note("hidden.md"),
        )
        val evicted = evictHiddenPaneContents(
            contents = initial,
            visiblePaths = setOf("a.md", "b.md"),
            dirtyEditorPath = "dirty.md",
        )
        assertEquals(setOf("a.md", "b.md", "dirty.md"), evicted.keys)
        assertFalse("hidden.md" in evicted)

        val cleanEvicted = evictHiddenPaneContents(
            contents = initial,
            visiblePaths = setOf("a.md"),
            dirtyEditorPath = null,
        )
        assertEquals(setOf("a.md"), cleanEvicted.keys)
    }

    @Test
    fun deriveDebugSideModeFollowsRealLayoutAndRejectsStalePreference() {
        val defaultLayout = WorkspaceLayout()
        assertEquals("files", deriveDebugSideMode(defaultLayout))
        assertEquals("files", deriveDebugSideMode(defaultLayout, WorkspaceTool.FILES))
        assertEquals("outline", deriveDebugSideMode(defaultLayout, WorkspaceTool.OUTLINE))
        assertEquals(
            "backlinks",
            deriveDebugSideMode(
                defaultLayout.update(SidebarSide.RIGHT, defaultLayout.right.activate(WorkspaceTool.BACKLINKS)),
                WorkspaceTool.BACKLINKS,
            ),
        )
        val tagsLayout = defaultLayout.update(
            SidebarSide.LEFT,
            defaultLayout.left.activate(WorkspaceTool.TAGS),
        )
        assertEquals("tags", deriveDebugSideMode(tagsLayout, WorkspaceTool.TAGS))
        assertEquals("tags", deriveDebugSideMode(tagsLayout))

        // 右侧隐藏时，过期的右侧偏好被忽略并回退到真实左栏。
        val hiddenRight = defaultLayout.update(
            SidebarSide.RIGHT,
            defaultLayout.right.copy(visible = false),
        )
        assertEquals("tags", deriveDebugSideMode(
            hiddenRight.update(SidebarSide.LEFT, hiddenRight.left.activate(WorkspaceTool.TAGS)),
            WorkspaceTool.OUTLINE,
        ))
        // 左栏隐藏且偏好位于隐藏侧时同样回退。
        val hiddenLeftOutline = defaultLayout.update(
            SidebarSide.LEFT,
            defaultLayout.left.copy(visible = false),
        ).update(
            SidebarSide.RIGHT,
            SidebarLayout(
                listOf(ToolGroup(listOf(WorkspaceTool.OUTLINE, WorkspaceTool.AGENT), WorkspaceTool.AGENT)),
                visible = false,
            ),
        )
        assertEquals("files", deriveDebugSideMode(hiddenLeftOutline, WorkspaceTool.OUTLINE))

        // 分组已切到其他工具时，旧偏好不再生效。
        val switchedRight = defaultLayout.update(
            SidebarSide.RIGHT,
            SidebarLayout(
                listOf(
                    ToolGroup(listOf(WorkspaceTool.OUTLINE, WorkspaceTool.AGENT), WorkspaceTool.AGENT),
                ),
            ),
        )
        assertEquals("files", deriveDebugSideMode(switchedRight, WorkspaceTool.OUTLINE))
        val switchedLeft = defaultLayout.update(
            SidebarSide.LEFT,
            SidebarLayout(
                listOf(
                    ToolGroup(listOf(WorkspaceTool.FILES, WorkspaceTool.SEARCH), WorkspaceTool.SEARCH),
                ),
            ),
        )
        assertEquals("files", deriveDebugSideMode(switchedLeft, WorkspaceTool.FILES))
        assertEquals("files", deriveDebugSideMode(switchedLeft))

        // 可追踪工具不属于默认左右两侧时，偏好与左栏回退均被过滤。
        val customOnly = WorkspaceLayout(
            left = SidebarLayout(listOf(ToolGroup(listOf(WorkspaceTool.SEARCH), WorkspaceTool.SEARCH))),
            right = SidebarLayout(listOf(ToolGroup(listOf(WorkspaceTool.CHANGES), WorkspaceTool.CHANGES))),
        )
        assertEquals("files", deriveDebugSideMode(customOnly, WorkspaceTool.OUTLINE))

        // 工具跨侧移动后按移动后的真实布局派生。
        val movedOutline = defaultLayout.move(WorkspaceTool.OUTLINE, SidebarSide.LEFT, 1)
        assertEquals("outline", deriveDebugSideMode(movedOutline, WorkspaceTool.OUTLINE))
        val movedTags = defaultLayout.move(WorkspaceTool.TAGS, SidebarSide.RIGHT, 1)
        assertEquals("tags", deriveDebugSideMode(movedTags, WorkspaceTool.TAGS))
    }
}
