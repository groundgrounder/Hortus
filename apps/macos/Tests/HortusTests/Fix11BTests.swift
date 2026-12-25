import AppKit
import CoreGraphics
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct Fix11BTests {
    // MARK: - 通用辅助

    private static func makeScrollEvent(
        dx: CGFloat,
        dy: CGFloat,
        continuous: Bool = true,
        shift: Bool = false,
        phase: CGScrollPhase? = nil,
        momentumPhase: CGMomentumScrollPhase? = nil,
        timestamp: TimeInterval? = nil
    ) throws -> NSEvent {
        let cgEvent = try #require(CGEvent(
            scrollWheelEvent2Source: nil,
            units: continuous ? .pixel : .line,
            wheelCount: 2,
            wheel1: Int32(dy.rounded()),
            wheel2: Int32(dx.rounded()),
            wheel3: 0
        ))
        cgEvent.setDoubleValueField(.scrollWheelEventPointDeltaAxis1, value: Double(dy))
        cgEvent.setDoubleValueField(.scrollWheelEventPointDeltaAxis2, value: Double(dx))
        cgEvent.setIntegerValueField(.scrollWheelEventIsContinuous, value: continuous ? 1 : 0)
        if shift { cgEvent.flags = .maskShift }
        if let phase {
            cgEvent.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(phase.rawValue))
        }
        if let momentumPhase {
            cgEvent.setIntegerValueField(.scrollWheelEventMomentumPhase, value: Int64(momentumPhase.rawValue))
        }
        if let timestamp {
            cgEvent.timestamp = UInt64(max(0, timestamp) * 1_000_000_000)
        }
        return try #require(NSEvent(cgEvent: cgEvent))
    }

    private static func waitUntil(_ predicate: () -> Bool) async throws {
        for _ in 0..<500 {
            if predicate() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("等待异步状态超时")
    }

    // MARK: - F01：表格未提交草稿在 ⌘W / ⌘Q / ⌘E / 外部热刷新下零丢失

    @Test func f01TableDraftPersistsOnCloseTabShutdownToggleAndProtectsExternalRefresh() async throws {
        // 1) ⌘W 关标签前自动提交格内草稿并写盘。
        do {
            let source = "# 标题\n\n| 列A | 列B |\n| --- | --- |\n| 旧值 | 2 |\n"
            let f = try M15Tests.TableFixture(source)
            try await f.ready()
            let media = try f.firstTableMedia()
            let workspace = Workspace()
            workspace.tabs = [NoteTab(path: f.path, document: f.document, loading: false)]
            workspace.selected = f.path
            f.document.reading = false

            try f.clickCell(media: media, row: 1, column: 0)
            f.view.tableEditor.cellEditor.string = "关闭前新值"
            #expect(f.view.tableEditor.hasUncommittedDraft)
            #expect(f.document.hasUncommittedTableDraft)

            workspace.closeTab(f.path)
            try await Self.waitUntil { workspace.tabs.isEmpty }
            let saved = try String(contentsOf: f.vault.appendingPathComponent(f.path), encoding: .utf8)
            #expect(saved.contains("关闭前新值"))
            await f.close()
        }

        // 2) ⌘Q 退出 prepareShutdown 前自动提交格内草稿并落盘。
        do {
            let source = "# 退出\n\n| 列A | 列B |\n| --- | --- |\n| 旧值 | 2 |\n"
            let f = try M15Tests.TableFixture(source)
            try await f.ready()
            let media = try f.firstTableMedia()
            let workspace = Workspace()
            workspace.tabs = [NoteTab(path: f.path, document: f.document, loading: false)]
            workspace.selected = f.path
            f.document.reading = false

            try f.clickCell(media: media, row: 1, column: 0)
            f.view.tableEditor.cellEditor.string = "退出前新值"
            #expect(f.view.tableEditor.hasUncommittedDraft)

            let unsaved: [String] = await withCheckedContinuation { continuation in
                workspace.prepareShutdown { paths in
                    continuation.resume(returning: paths)
                }
            }
            #expect(unsaved.isEmpty)
            let saved = try String(contentsOf: f.vault.appendingPathComponent(f.path), encoding: .utf8)
            #expect(saved.contains("退出前新值"))
            await f.close()
        }

        // 3) ⌘E 编辑→阅读先提交格内草稿并保存，同时以表格位置为 sourceAnchor。
        do {
            let source = "前文段落一\n\n前文段落二\n\n| 列A | 列B |\n| --- | --- |\n| 旧值 | 2 |\n"
            let f = try M15Tests.TableFixture(source)
            try await f.ready()
            let media = try f.firstTableMedia()
            let workspace = Workspace()
            workspace.tabs = [NoteTab(path: f.path, document: f.document, loading: false)]
            workspace.selected = f.path
            f.document.reading = false
            f.view.setSelectedRange(NSRange(location: 0, length: 0))

            try f.clickCell(media: media, row: 1, column: 0)
            let expectedTableStart = try #require(f.view.tableEditor.activeProjectedRange?.location)
            #expect(expectedTableStart > 0)
            f.view.tableEditor.cellEditor.string = "切态前新值"
            #expect(f.view.tableEditor.hasUncommittedDraft)

            await workspace.toggleCurrentView()
            #expect(f.document.reading)
            #expect(!f.document.dirty)
            #expect(f.document.sourceAnchor == expectedTableStart)
            let saved = try String(contentsOf: f.vault.appendingPathComponent(f.path), encoding: .utf8)
            #expect(saved.contains("切态前新值"))
            await f.close()
        }

        // 4) 格内存在未提交草稿时，外部热刷新不得静默 tearDown 丢弃草稿，须转入冲突保护。
        do {
            let source = "# 外部刷新\n\n| 列A | 列B |\n| --- | --- |\n| 原值 | 2 |\n"
            let f = try M15Tests.TableFixture(source)
            try await f.ready()
            let media = try f.firstTableMedia()
            let url = f.vault.appendingPathComponent(f.path)

            try f.clickCell(media: media, row: 1, column: 0)
            f.view.tableEditor.cellEditor.string = "本地格内草稿"
            #expect(f.view.tableEditor.hasUncommittedDraft)
            #expect(!f.document.dirty)

            try Data("# 外部刷新\n\n| 列A | 列B |\n| --- | --- |\n| 外部覆盖 | 9 |\n".utf8).write(to: url)
            f.document.refresh()
            try await Self.waitUntil { f.document.issue == .conflict }
            #expect(f.document.dirty)
            #expect(f.view.string.contains("本地格内草稿"))
            #expect(!f.view.string.contains("外部覆盖"))
            await f.close()
        }
    }

    // MARK: - F02：installMedia 删表 A 不误绑并破坏表 B

    @Test func f02InstallMediaDoesNotRebindActiveTableToUnrelatedTableB() async throws {
        let source = """
        # 双表

        | 表A1 | 表A2 |
        | --- | --- |
        | A值 | 1 |

        中段分隔文本。

        | 表B1 | 表B2 |
        | --- | --- |
        | B值 | 2 |
        """
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        let tables = f.view.mediaViews.filter { $0.tableCanvas != nil }
        #expect(tables.count == 2)
        let tableA = tables[0]
        let tableBBlock = f.view.mediaBlocks.filter { !$0.prepared.block.columns.isEmpty }[1]

        try f.clickCell(media: tableA, row: 1, column: 0)
        f.view.tableEditor.cellEditor.string = "A的新内容"
        #expect(f.view.tableEditor.isActive)

        // 模拟表 A 已从后台媒体列表中消失，仅剩与活动范围互不相交的表 B。
        f.view.installMedia(
            [tableBBlock],
            width: f.view.layoutContentWidth,
            size: 15,
            vault: f.vault.path,
            refresh: {}
        )
        #expect(!f.view.tableEditor.isActive)
        #expect(f.view.string.contains("| B值 | 2 |"))
        #expect(!f.view.string.contains("A的新内容"))
        await f.close()
    }

    // MARK: - F03：alignTable 跨 await 切换文档 B 不得把 A 补丁写入 B

    @Test func f03AlignTableAcrossAwaitDoesNotMutateSwitchedDocumentB() async throws {
        let sourceA = "| A | LongColumn |\n| --- | --- |\n| 1 | 2 |\n"
        let sourceB = "文档B第一行正文内容保持不变\n文档B第二行正文内容保持不变\n文档B第三行\n"
        let f = try EditingTests.Fixture(sourceA, path: "a.md")
        try await f.ready()

        let urlB = f.vault.appendingPathComponent("b.md")
        try Data(sourceB.utf8).write(to: urlB)
        let sessionB = try f.core.openDocument(vault: f.vault.path, path: "b.md")
        let docB = NoteDocument(io: DocumentIO(session: sessionB, url: urlB), initial: try sessionB.initial(), prepareSourceStyles: true)

        // 阻塞文档 A 串行队列，制造 alignTable 跨 await 窗口。
        let gate = DispatchSemaphore(value: 0)
        f.document.io.queue.async { gate.wait() }

        let sharedSelection = NSRange(location: 4, length: 0)
        f.view.setSelectedRange(sharedSelection)
        f.coordinator.alignTable()

        // 在 A 的 alignTable 返回前，复用同一视图/协调器切换到文档 B，并设置相同选区。
        f.coordinator.update(NoteText(
            text: sourceB,
            path: "b.md",
            vault: f.vault.path,
            fontSize: 15,
            service: f.service,
            core: f.core,
            document: docB,
            remember: { _, _ in }
        ))
        try await f.ready()
        f.view.setSelectedRange(sharedSelection)
        #expect(f.view.string == sourceB)

        // 放行 A 的后台任务并等待足够时间，验证 B 与 A 均未被误改。
        gate.signal()
        try await Task.sleep(for: .milliseconds(120))
        #expect(f.view.string == sourceB)
        let textB = try await docB.io.perform { try $0.snapshot().text }
        let textA = try await f.document.io.perform { try $0.snapshot().text }
        #expect(textB == sourceB)
        #expect(textA == sourceA)

        docB.stopForShutdown()
        await f.close()
    }

    // MARK: - F04 Swift：TableModel 保留超额尾部源单元格

    @Test func f04TableModelPreservesTrailingExcessSourceCells() throws {
        let source = """
        | 名称 | 数值 |
        | :--- | ---: |
        | Alpha | 10 | 尾部中文与\\|管道符 | 第二尾格 |
        | Beta | 20 |
        """
        let model = try #require(TableModel.parse(source))
        #expect(model.columnCount == 2)
        #expect(model.rowCount == 3)
        #expect(model.trailingCells[1] == ["尾部中文与\\|管道符", "第二尾格"])
        #expect(model.trailingCells[2].isEmpty)

        // 编辑另一行的可见格，尾部超额源单元格必须原样保留。
        let edited = model.updatingCell(at: TableCellCoord(row: 2, column: 0), rawValue: "Gamma")
        #expect(edited.changed)
        let serialized = edited.model.serialize()
        #expect(serialized.contains("| 尾部中文与\\|管道符 | 第二尾格 |"))
        #expect(serialized.contains("| Gamma |"))

        // 删除可见列、插入可见列均不误删无关尾部。
        let afterDeleteCol = try #require(edited.model.deletingColumn(at: TableCellCoord(row: 1, column: 0)))
        #expect(afterDeleteCol.model.columnCount == 1)
        #expect(afterDeleteCol.model.trailingCells[1] == ["尾部中文与\\|管道符", "第二尾格"])
        #expect(afterDeleteCol.model.serialize().contains("| 尾部中文与\\|管道符 | 第二尾格 |"))

        let afterInsertCol = try #require(afterDeleteCol.model.insertingColumnRight(at: TableCellCoord(row: 1, column: 0)))
        #expect(afterInsertCol.model.columnCount == 2)
        #expect(afterInsertCol.model.trailingCells[1] == ["尾部中文与\\|管道符", "第二尾格"])
        #expect(afterInsertCol.model.serialize().contains("| 尾部中文与\\|管道符 | 第二尾格 |"))
    }

    // MARK: - F06：阅读态部分选中空公式复制不闪退

    @Test func f06ReadingPartialSelectionOfEmptyFormulaCopiesSafely() async throws {
        let f = try ReadingTests.Fixture("前文 $$ $$ 中间 $x+1$ 后文\n")
        try await f.start(mathService: MathTests.service())
        let text = f.view.string as NSString
        let emptyRange = text.range(of: "$$ $$")
        #expect(emptyRange.location != NSNotFound)
        #expect(emptyRange.length == 5)

        // 部分拖选空公式内部（"$ $"）与跨左/右边界选区，均不得抛出 NSRangeException。
        let partialInner = NSRange(location: emptyRange.location + 1, length: 3)
        f.view.setSelectedRange(partialInner)
        #expect(f.view.selectionPlainText() == "$ $")

        let partialLeft = NSRange(location: max(0, emptyRange.location - 1), length: 3)
        f.view.setSelectedRange(partialLeft)
        #expect(f.view.selectionPlainText() == text.substring(with: partialLeft))

        let partialRight = NSRange(location: emptyRange.location + 2, length: 4)
        f.view.setSelectedRange(partialRight)
        #expect(f.view.selectionPlainText() == text.substring(with: partialRight))

        // 完整选中包含正常公式的区域，正常公式仍还原源码、空公式原样保留。
        f.view.setSelectedRange(NSRange(location: 0, length: text.length))
        let copiedAll = try #require(f.view.selectionPlainText())
        #expect(copiedAll.contains("$$ $$"))
        #expect(copiedAll.contains("$x+1$"))
        await f.close()
    }

    // MARK: - F10：格内 IME 组合期间点悬浮条/切格/editSource 不写脏拼音且 marked 归零

    @Test func f10TableIMEFinishClearsMarkedAndPreventsDirtyPinyinWrite() async throws {
        let source = "前文\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n后文\n"
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        // 1) 同表切格
        try f.clickCell(media: media, row: 1, column: 0)
        let editor = f.view.tableEditor.cellEditor
        editor.setMarkedText("nihao", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        #expect(f.document.marked)
        try f.clickCell(media: media, row: 1, column: 1)
        #expect(!editor.hasMarkedText())
        #expect(!f.document.marked)
        #expect(!f.view.string.contains("nihao"))

        // 2) 点悬浮条新增行
        editor.setMarkedText("pinyin", selectedRange: NSRange(location: 6, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        #expect(f.document.marked)
        f.view.tableEditor.performAction(.insertRowBelow)
        #expect(!editor.hasMarkedText())
        #expect(!f.document.marked)
        #expect(!f.view.string.contains("pinyin"))

        // 3) 格内 IME 组合期间触发源码切换（⌘/）：必须保留会话与未确认拼音，不强行丢弃输入法组合态
        editor.setMarkedText("zang", selectedRange: NSRange(location: 4, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        #expect(f.document.marked)
        f.view.setSourceMode(true)
        #expect(!f.view.sourceMode)
        #expect(f.view.tableEditor.isActive)
        #expect(editor.hasMarkedText())
        #expect(f.document.marked)
        #expect(!f.view.string.contains("zang"))
        editor.unmarkText()

        await f.close()
    }

    // MARK: - F11：表格增高后 NoteLayoutFragment 高度同步 & 重入不破坏 suppressResignNotification

    @Test func f11TableHeightGrowthUpdatesLayoutFragmentAndPreservesSuppressFlag() async throws {
        let source = "前文\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n后文段落\n"
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()
        let initialHeight = media.preferredSize.height

        try f.clickCell(media: media, row: 1, column: 0)
        let editor = f.view.tableEditor.cellEditor
        editor.string = "第一行<br>第二行<br>第三行<br>第四行"
        // 直接按 Esc 退出（经 commitCurrentCell remountEditor == false 路径）。
        editor.cancelOperation(nil)
        f.layoutHost()

        let updatedHeight = media.preferredSize.height
        #expect(updatedHeight > initialHeight + 20)

        let tableRange = try #require(f.view.mediaBlocks.first { !$0.prepared.block.columns.isEmpty }?.range)
        let manager = try #require(f.view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        let loc = try #require(content.location(content.documentRange.location, offsetBy: tableRange.location))
        let fragment = try #require(manager.textLayoutFragment(for: loc) as? NoteLayoutFragment)
        let replacementHeight = try #require(fragment.replacement?.height)
        #expect(abs(replacementHeight - updatedHeight) < 1.0)
        #expect(abs(fragment.layoutFragmentFrame.height - updatedHeight) < 1.0)

        // 重入检查：syncSizeFromTableCanvas 在外部已设 suppressResignNotification == true 时不得清零。
        try f.clickCell(media: media, row: 1, column: 0)
        editor.suppressResignNotification = true
        media.syncSizeFromTableCanvas(notifySizeChange: false)
        #expect(editor.suppressResignNotification == true)
        editor.suppressResignNotification = false

        await f.close()
    }

    // MARK: - F12 & F31：SourceStyling 嵌套布局抑制不泄漏 + 含脚注热路径复用缓存

    @Test func f12AndF31SourceStylingSuppressionDepthAndFootnoteHotPath() async throws {
        let source = """
        # 脚注与代码

        前文普通段落内容。

        带脚注正文[^1] 与代码：

        ```swift
        let x = 1
        ```

        [^1]: 脚注说明。
        """
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        try await Self.waitUntil { f.coordinator.styling.appliedRevision == f.document.revision }
        #expect(f.coordinator.inspectionLayoutSuppressionDepth == 0)
        let requestsAfterInitial = f.coordinator.styling.readingModelRequestsForFootnotes
        #expect(requestsAfterInitial >= 1)

        // 在非脚注段落键入字符，脚注区间文本/顺序未变化：不应重新请求 readingModelSince。
        let targetLoc = (f.view.string as NSString).range(of: "前文普通段落内容").location
        f.view.setSelectedRange(NSRange(location: targetLoc, length: 0))
        f.view.insertText("新增", replacementRange: NSRange(location: targetLoc, length: 0))
        try await Self.waitUntil { f.coordinator.styling.appliedRevision == f.document.revision }
        #expect(f.coordinator.inspectionLayoutSuppressionDepth == 0)
        #expect(f.coordinator.styling.readingModelRequestsForFootnotes == requestsAfterInitial)

        // 并发重置/取消样式任务不应泄漏 layoutSuppressionDepth。
        f.coordinator.styling.reset()
        f.coordinator.styling.schedule(view: f.view, document: f.document, size: 15, force: true)
        f.coordinator.styling.reset()
        f.coordinator.styling.schedule(view: f.view, document: f.document, size: 15, force: true)
        try await Self.waitUntil { f.coordinator.styling.appliedRevision == f.document.revision }
        #expect(f.coordinator.inspectionLayoutSuppressionDepth == 0)
        await f.close()
    }

    // MARK: - F13：快按 ⌘E 保留偏移 & 编辑态内嵌增高 deltaY 保锚

    @Test func f13FastTogglePreservesOffsetAndEditingEmbedGrowthKeepsAnchor() async throws {
        // 1) 快按 ⌘E：前一次切态锚点尚未落地时再次切换，沿用原 sourceAnchorViewportOffset。
        do {
            let source = (1...30).map { "第 \($0) 段正文用于测试快速切态偏移保留。" }.joined(separator: "\n\n")
            let f = try M15Tests.TableFixture(source)
            try await f.ready()
            let workspace = Workspace()
            workspace.tabs = [NoteTab(path: f.path, document: f.document, loading: false)]
            workspace.selected = f.path
            f.document.reading = false
            f.document.sourceAnchor = 120
            f.document.sourceAnchorViewportOffset = 148.0

            // 模拟切入编辑态后尚未完成挂载（viewOwner 暂为 nil），立刻再按 ⌘E。
            f.document.viewOwner = nil
            await workspace.toggleCurrentView()
            #expect(f.document.reading)
            #expect(f.document.sourceAnchor == 120)
            #expect(f.document.sourceAnchorViewportOffset == 148.0)
            await f.close()
        }

        // 2) 编辑态前方内嵌卡片延迟增高，当前可视区稳定正文行相对视口顶保持不动。
        do {
            let embeddedContent = "# 嵌入子笔记\n\n第一段\n\n第二段\n"
            let tailParagraphs = (1...35).map { idx in
                "后文稳定段落 \(idx)：用于验证前方内嵌卡片异步增高时编辑态视口保持稳定不跳动。"
            }.joined(separator: "\n\n")
            let mainSource = "开头\n\n![[child]]\n\n\(tailParagraphs)\n"

            let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: dir) }
            let vault = dir.appendingPathComponent("vault")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try Data(embeddedContent.utf8).write(to: vault.appendingPathComponent("child.md"))
            let mainURL = vault.appendingPathComponent("main.md")
            try Data(mainSource.utf8).write(to: mainURL)

            let core = try WorkspaceCore.inDirectories(
                config: dir.appendingPathComponent("config").path,
                cache: dir.appendingPathComponent("cache").path
            )
            let handle = try core.openVault(path: vault.path)
            defer { handle.close() }
            handle.updateSearchIndex(upserted: ["child.md", "main.md"], removed: [])

            let session = try core.openDocument(vault: vault.path, path: "main.md")
            let document = NoteDocument(io: DocumentIO(session: session, url: mainURL), initial: try session.initial(), prepareSourceStyles: true)
            let scroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 760, height: 420))
            scroll.hasVerticalScroller = true
            let view = DiagramTextView(diagramLayout: true)
            view.frame = scroll.bounds
            view.allowsUndo = true
            view.isRichText = false
            view.isVerticallyResizable = true
            view.textContainer?.widthTracksTextView = true
            view.autoresizingMask = [.width]
            view.textContainerInset = NSSize(width: 30, height: 24)
            let window = NSWindow(contentRect: scroll.frame, styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = scroll
            scroll.documentView = view
            TestWindowSupport.present(window)
            let coordinator = NoteText.EditorCoordinator()
            coordinator.view = view
            view.editingCoordinator = coordinator
            coordinator.update(NoteText(
                text: mainSource,
                path: "main.md",
                vault: vault.path,
                fontSize: 15,
                service: DiagramService(),
                core: core,
                document: document,
                remember: { _, _ in },
                knowledgeHandle: handle,
                knowledgeVersion: 1,
                mathService: MathTests.service()
            ))

            try await Self.waitUntil {
                window.contentView?.layoutSubtreeIfNeeded()
                return !view.diagramPending && view.mediaViews.contains(where: { $0.inspectionEmbeddedCard != nil })
            }
            let embedMedia = try #require(view.mediaViews.first { $0.inspectionEmbeddedCard != nil })

            // 向下滚动到后文第 12 段。
            let probeLoc = (view.string as NSString).range(of: "后文稳定段落 12").location
            let rectBeforeScroll = try #require(view.characterLineRect(at: probeLoc, ensureLayout: true))
            scroll.contentView.scroll(to: CGPoint(x: 0, y: max(120, rectBeforeScroll.minY - 120)))
            scroll.reflectScrolledClipView(scroll.contentView)
            view.layoutSubtreeIfNeeded()
            let offsetBefore = try #require(view.viewportOffsetForCharacter(at: probeLoc))
            let scrollYBefore = scroll.contentView.bounds.origin.y

            // 触发前方内嵌卡片异步大幅增高 +280 pt。
            embedMedia.simulateEmbedHeightGrowthForTesting(embedMedia.preferredSize.height + 280)
            view.layoutSubtreeIfNeeded()
            let offsetAfter = try #require(view.viewportOffsetForCharacter(at: probeLoc))
            #expect(scroll.contentView.bounds.origin.y > scrollYBefore + 200)
            #expect(abs(offsetAfter - offsetBefore) <= 1.5)

            coordinator.detach()
            document.stopForShutdown()
            window.close()
        }
    }

    // MARK: - F14：编辑态切文档清理旧媒体投影

    @Test func f14SwitchingDocumentClearsStaleMediaViewsAndProjection() async throws {
        let sourceA = "# A\n\n| 列1 | 列2 |\n| --- | --- |\n| 1 | 2 |\n"
        let sourceB = "# 纯文本 B\n\n没有表格和媒体。\n"
        let f = try EditingTests.Fixture(sourceA, path: "a.md")
        try await f.ready()
        #expect(!f.view.mediaViews.isEmpty)
        #expect(!f.view.mediaBlocks.isEmpty)
        #expect(!f.view.mediaProjection.isEmpty)

        let urlB = f.vault.appendingPathComponent("b.md")
        try Data(sourceB.utf8).write(to: urlB)
        let sessionB = try f.core.openDocument(vault: f.vault.path, path: "b.md")
        let docB = NoteDocument(io: DocumentIO(session: sessionB, url: urlB), initial: try sessionB.initial(), prepareSourceStyles: true)

        f.coordinator.update(NoteText(
            text: sourceB,
            path: "b.md",
            vault: f.vault.path,
            fontSize: 15,
            service: f.service,
            core: f.core,
            document: docB,
            remember: { _, _ in }
        ))
        // 切换瞬间即须清零旧媒体与投影，不得残留到新文档异步加载完成前。
        #expect(f.view.mediaViews.isEmpty)
        #expect(f.view.mediaBlocks.isEmpty)
        #expect(f.view.mediaProjection.isEmpty)

        docB.stopForShutdown()
        await f.close()
    }

    // MARK: - F15 + F28：AxisLockedScrollView 孤立惯性透传 + 中途丧失滚动能力仍配对交付 .ended

    @Test func f15AndF28AxisLockedScrollViewHandlesOrphanMomentumAndMidGestureCapacityFlip() throws {
        final class OuterProbe: NSScrollView {
            var phases: [NSEvent.Phase] = []
            var momentumPhases: [NSEvent.Phase] = []
            override func scrollWheel(with event: NSEvent) {
                if !event.phase.isEmpty { phases.append(event.phase) }
                if !event.momentumPhase.isEmpty { momentumPhases.append(event.momentumPhase) }
            }
        }

        // 1) FormulaScrollView（横向）：无接触上下文、略带横向分量的孤立惯性必须全部透传 .outer，绝不吞掉 .ended。
        let outer = OuterProbe(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let formulaScroll = FormulaScrollView(frame: NSRect(x: 0, y: 0, width: 300, height: 80))
        let doc = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 80))
        formulaScroll.documentView = doc
        outer.addSubview(formulaScroll)
        formulaScroll.contentView.scroll(to: CGPoint(x: 120, y: 0))

        let t0: TimeInterval = 500.0
        let orphanDiagonalMomentum = [
            try Self.makeScrollEvent(dx: -8, dy: -2, momentumPhase: .begin, timestamp: t0),
            try Self.makeScrollEvent(dx: -6, dy: -2, momentumPhase: .continuous, timestamp: t0 + 0.01),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t0 + 0.02),
        ]
        for event in orphanDiagonalMomentum { formulaScroll.scrollWheel(with: event) }
        #expect(outer.momentumPhases == [.began, .changed, .ended])

        // 2) .inner 手势中途滚动能力翻转为 false：后续 .changed 与 .ended 仍交付内层，不提前泄漏给外层。
        outer.phases.removeAll()
        outer.momentumPhases.removeAll()
        let t1: TimeInterval = 600.0
        formulaScroll.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t1))
        formulaScroll.scrollWheel(with: try Self.makeScrollEvent(dx: -12, dy: 0, phase: .began, timestamp: t1 + 0.01))
        // 缩小文档令 canScrollAlongAxis 翻转为 false。
        doc.frame.size.width = 200
        formulaScroll.scrollWheel(with: try Self.makeScrollEvent(dx: -10, dy: 0, phase: .changed, timestamp: t1 + 0.02))
        formulaScroll.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t1 + 0.03))
        #expect(outer.phases.isEmpty)

        // 手势正常配对结束后，新的事件才应正常透传给外层。
        formulaScroll.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -12, continuous: true, timestamp: t1 + 0.5))
        #expect(outer.phases.isEmpty) // 无相位事件不记入 phases，确认不崩且无状态残留。

        // 3) EmbeddedFallbackScrollView（竖向）：同样遵守 .inner 中途翻转能力配对交付 .ended。
        let outerV = OuterProbe(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let fallback = EmbeddedFallbackScrollView(frame: NSRect(x: 0, y: 0, width: 300, height: 100))
        let docV = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 400))
        fallback.documentView = docV
        outerV.addSubview(fallback)
        fallback.contentView.scroll(to: CGPoint(x: 0, y: 60))

        let t2: TimeInterval = 700.0
        fallback.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t2))
        fallback.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -12, phase: .began, timestamp: t2 + 0.01))
        docV.frame.size.height = 80
        fallback.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -8, phase: .changed, timestamp: t2 + 0.02))
        fallback.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t2 + 0.03))
        #expect(outerV.phases.isEmpty)
    }

    // MARK: - F16：DiagramFocus 窄宽零重叠、手动隐藏不弹回、离窗取消任务

    @Test func f16FocusModeNarrowLayoutZeroOverlapAndManualHideSuppressesHotZone() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: dir) }
        let vault = dir.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        let url = vault.appendingPathComponent("diagram.md")
        let source = "```mermaid\nflowchart TD\n  A[Start] --> B[End]\n```\n"
        try Data(source.utf8).write(to: url)
        let core = try WorkspaceCore.inDirectories(
            config: dir.appendingPathComponent("config").path,
            cache: dir.appendingPathComponent("cache").path
        )
        let session = try core.openDocument(vault: vault.path, path: "diagram.md")
        let document = NoteDocument(io: DocumentIO(session: session, url: url), initial: try session.initial())
        let focusSession = DiagramFocusSession(
            note: "diagram.md", vault: vault.path, ordinal: 1, document: document,
            reading: true, selection: NSRange(location: 0, length: 0), scroll: .zero, initial: nil
        )

        var persistCount = 0
        let modeView = FocusModeView(
            session: focusSession, core: core, fontSize: 15,
            onExit: {}, onJump: { _ in }, onCollapse: { _ in },
            onPersist: { _, _, _ in persistCount += 1 }
        )
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 420, height: 360), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let container = NSView(frame: NSRect(x: 0, y: 0, width: 420, height: 360))
        window.contentView = container
        container.addSubview(modeView)
        modeView.frame = container.bounds
        modeView.autoresizingMask = [.width, .height]

        // 1) 在多种窄宽（含打开搜索框）下校验所有可见控件均无负宽、无越界、两两零重叠。
        for width in [CGFloat(220), 260, 320, 420, 640] {
            for openSearch in [false, true] {
                window.setContentSize(NSSize(width: width, height: 360))
                modeView.frame = NSRect(x: 0, y: 0, width: width, height: 360)
                if openSearch {
                    modeView.inspectionOpenSearch()
                } else {
                    modeView.inspectionCloseSearch()
                }
                modeView.needsLayout = true
                modeView.layoutSubtreeIfNeeded()

                let barFrame = modeView.inspectionBarFrame
                #expect(barFrame.minX >= 0)
                #expect(barFrame.maxX <= width + 0.5)
                let frames = modeView.inspectionVisibleBarControlFrames
                for frame in frames {
                    #expect(frame.width >= 0 && frame.height >= 0)
                    #expect(frame.minX >= -0.5 && frame.maxX <= barFrame.width + 0.5)
                }
                for i in 0..<frames.count {
                    for j in (i + 1)..<frames.count {
                        let inter = frames[i].intersection(frames[j])
                        #expect(inter.isNull || inter.width <= 0.5 || inter.height <= 0.5,
                                "width=\(width) search=\(openSearch) 控件 \(i) 与 \(j) 重叠: \(frames[i]) vs \(frames[j])")
                    }
                }
            }
        }

        // 2) 手动点隐藏后指针仍在热区内微移，顶栏不得弹回；指针离开热区后再进入热区，顶栏重新唤出。
        window.setContentSize(NSSize(width: 640, height: 360))
        modeView.frame = NSRect(x: 0, y: 0, width: 640, height: 360)
        modeView.layoutSubtreeIfNeeded()
        modeView.inspectionSetBarVisible(true)
        #expect(modeView.inspectionBarVisible)

        let inHotZone = CGPoint(x: 320, y: modeView.inspectionTopInset + 16)
        modeView.inspectionHideManually()
        #expect(!modeView.barVisible)

        // 仍在热区内移动 1 px：保持隐藏。
        modeView.inspectionMovePointer(to: CGPoint(x: inHotZone.x + 1, y: inHotZone.y + 1))
        #expect(!modeView.barVisible)

        // 移出热区：解除热区抑制（顶栏仍隐藏）。
        modeView.inspectionMovePointer(to: CGPoint(x: 320, y: 260))
        #expect(!modeView.barVisible)

        // 再次进入热区：重新唤出顶栏。
        modeView.inspectionMovePointer(to: inHotZone)
        #expect(modeView.barVisible)

        // 3) 离窗后取消所有后台任务，不得再产生过期回写。
        window.contentView = nil
        let persistsAfterExit = persistCount
        try await Task.sleep(for: .milliseconds(400))
        #expect(persistCount == persistsAfterExit)

        document.stopForShutdown()
        window.close()
    }

    // MARK: - F17：EmbeddedNoteView 重载零子视图堆积 & 失败回退合理高度

    @Test func f17EmbeddedNoteViewReloadHasZeroSubviewLeakAndFallbackHasReasonableHeight() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: dir) }
        let vault = dir.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        try Data("# 子笔记\n\n第一行正文。\n\n第二行正文。\n".utf8).write(to: vault.appendingPathComponent("child.md"))
        let brokenMmd = (1...12).map { "invalid_mermaid_line_\($0) --> ???" }.joined(separator: "\n")
        try Data(brokenMmd.utf8).write(to: vault.appendingPathComponent("broken.mmd"))
        try Data("![[child]]\n\n![[broken.mmd]]\n".utf8).write(to: vault.appendingPathComponent("host.md"))

        let core = try WorkspaceCore.inDirectories(
            config: dir.appendingPathComponent("config").path,
            cache: dir.appendingPathComponent("cache").path
        )
        let handle = try core.openVault(path: vault.path)
        defer { handle.close() }
        handle.updateSearchIndex(upserted: ["child.md", "broken.mmd", "host.md"], removed: [])

        // 1) 普通笔记嵌入连续 reload 多次，subviews 数量恒定为 titleButton + message + 单一 body（共 3 个）。
        let noteReq = EmbedRequest(
            source: "host.md", target: "child", heading: nil, alias: nil,
            ancestors: ["host.md"], depth: 0, handle: handle, vault: vault.path,
            width: 560, size: 15, dark: false, service: DiagramService(),
            mathService: MathTests.service(), knowledgeVersion: 1
        )
        let noteCard = EmbeddedNoteView(noteReq)
        try await Self.waitUntil { noteCard.subviews.count == 3 && noteCard.preferredSize.height > 48 }
        for _ in 0..<3 {
            noteCard.reload()
            try await Task.sleep(for: .milliseconds(80))
            try await Self.waitUntil { noteCard.subviews.count == 3 }
        }
        #expect(noteCard.subviews.count == 3)
        noteCard.cancel()

        // 2) 失败 .mmd 嵌入回退高度按内容布局计算，不再塌缩为固定 44 pt。
        let mmdReq = EmbedRequest(
            source: "host.md", target: "broken.mmd", heading: nil, alias: nil,
            ancestors: ["host.md"], depth: 0, handle: handle, vault: vault.path,
            width: 560, size: 15, dark: false, service: DiagramService(),
            mathService: MathTests.service(), knowledgeVersion: 1
        )
        let mmdCard = EmbeddedNoteView(mmdReq)
        try await Self.waitUntil { mmdCard.subviews.contains(where: { $0 is EmbeddedFallbackScrollView }) }
        let fallbackScroll = try #require(mmdCard.subviews.first(where: { $0 is EmbeddedFallbackScrollView }))
        // 12 行源码 + 错误说明应明显高于 44 pt 塌缩值，且不超过 420 pt 上限。
        #expect(fallbackScroll.frame.height > 80)
        #expect(fallbackScroll.frame.height <= 420)
        #expect(mmdCard.preferredSize.height > 120)
        mmdCard.cancel()
    }

    // MARK: - F18：exitFocus 文件缩短后安全夹紧选区不崩溃

    @Test func f18ExitFocusClampsSelectionWhenDocumentShortened() async throws {
        let longSource = "# 标题\n\n" + String(repeating: "这是一段较长正文内容用于测试选区夹紧。\n", count: 8)
            + "\n```mermaid\nflowchart TD\n  A --> B\n```\n"
        let f = try M15Tests.TableFixture(longSource)
        try await f.ready()
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: f.path, document: f.document, loading: false)]
        workspace.selected = f.path
        f.document.reading = false

        let oldLength = f.view.sourceUTF16Length
        let deepSelection = NSRange(location: max(0, oldLength - 10), length: 8)
        f.view.setSelectedRange(deepSelection)
        workspace.focusSession = DiagramFocusSession(
            note: f.path,
            vault: f.vault.path,
            ordinal: 1,
            document: f.document,
            reading: false,
            selection: deepSelection,
            scroll: .zero,
            initial: nil
        )
        #expect(workspace.focusSession != nil)

        // 模拟专注期间文件被外部大幅缩短为 10 字符。
        f.view.string = "短正文\n"
        f.view.sourceUTF16Length = (f.view.string as NSString).length
        #expect(f.view.sourceUTF16Length < deepSelection.location)

        workspace.exitFocus(restore: true)
        try await Task.sleep(for: .milliseconds(60))
        let restored = f.view.selectedRange()
        #expect(restored.location >= 0)
        #expect(NSMaxRange(restored) <= f.view.sourceUTF16Length)
        await f.close()
    }

    // MARK: - F29 & F30：SourceStyleMask / MacTextUtilities 与单次行内公式投影

    @Test func f29AndF30StyleMaskUtilitiesAndSinglePassInlineMathProjection() async throws {
        // SourceStyleMask 位值与 Rust Kind::mask 严格一致。
        #expect(SourceStyleMask.marker.rawValue == 1)
        #expect(SourceStyleMask.strong.rawValue == 2)
        #expect(SourceStyleMask.emphasis.rawValue == 4)
        #expect(SourceStyleMask.strike.rawValue == 8)
        #expect(SourceStyleMask.inlineCode.rawValue == 16)
        #expect(SourceStyleMask.codeBlock.rawValue == 32)
        #expect(SourceStyleMask.quote.rawValue == 64)
        #expect(SourceStyleMask.link.rawValue == 128)
        #expect(SourceStyleMask.image.rawValue == 256)
        #expect(SourceStyleMask.tag.rawValue == 512)
        #expect(SourceStyleMask.highlight.rawValue == 1024)
        #expect(SourceStyleMask.comment.rawValue == 2048)
        #expect(SourceStyleMask.callout.rawValue == 4096)
        #expect(SourceStyleMask.footnote.rawValue == 8192)
        #expect(SourceStyleMask.frontmatter.rawValue == 16384)
        #expect(SourceStyleMask.rule.rawValue == 32768)
        #expect(SourceStyleMask.fencedCode.rawValue == 65536)
        #expect(SourceStyleMask.wiki.rawValue == (1 << 18))
        #expect(SourceStyleMask.unresolved.rawValue == (1 << 19))
        #expect(SourceStyleMask.calloutTitle.rawValue == (1 << 20))
        #expect(SourceStyleMask(rawValue: 3 << 24).headingLevel == 3)
        #expect(SourceStyleMask(rawValue: 3 << 24).hasHeading)
        #expect(!SourceStyleMask.strong.hasHeading)

        // MacTextUtilities 小工具口径一致。
        #expect(MacTextUtilities.isEmptyQuoteLine(">  \n"))
        #expect(MacTextUtilities.isEmptyQuoteLine("> > "))
        #expect(!MacTextUtilities.isEmptyQuoteLine("> text"))
        #expect(!MacTextUtilities.isEmptyQuoteLine("   "))
        #expect(MacTextUtilities.formatCalloutTitle("NOTE") == "Note")
        #expect(MacTextUtilities.formatCalloutTitle("  wArNiNg ") == "Warning")
        let sample = "中文😀abc"
        #expect(MacTextUtilities.utf16Offset(byte: "中文😀".utf8.count, in: sample) == ("中文😀" as NSString).length)

        // F30：同段多行内公式 + CJK/emoji 走单次查询投影且严格等长。
        let mathSource = "光标行\n\n中文😀 $a^2+b^2=c^2$ 与 **粗体** 和 $E=mc^2$ 结尾。\n"
        let f = try M15Tests.TableFixture(mathSource)
        try await f.ready()
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.view.updateActiveEditingLineRanges(invalidate: true)
        let ns = f.view.string as NSString
        let paraLoc = ns.range(of: "中文😀").location
        let paraRange = ns.paragraphRange(for: NSRange(location: paraLoc, length: 0))
        let attachments = f.view.editingInlineMathAttachments(in: paraRange)
        #expect(attachments.count == 2)
        let styled = f.coordinator.styling.paragraph(
            try #require(f.view.textStorage?.attributedSubstring(from: paraRange)),
            range: paraRange,
            in: f.view
        )
        let projected = f.view.projectEditingInlineMath(into: styled, range: paraRange, attachments: attachments)
        #expect(projected.length == paraRange.length)
        await f.close()
    }
}
