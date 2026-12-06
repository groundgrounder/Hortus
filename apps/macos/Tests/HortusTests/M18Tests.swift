import AppKit
import HortusCore
import ImageIO
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M18Tests {
    // MARK: - 真实双态切换与事件合成夹具

    @MainActor
    private final class TransitionHarness {
        let rootDir: URL
        let vault: URL
        let path: String
        let core: WorkspaceCore
        let document: NoteDocument
        let workspace = Workspace()
        let service = DiagramService()
        let window: NSWindow
        let scroll: DiagramScrollView
        let readingView: DiagramTextView
        let readingCoordinator = ReadingText.Coordinator()
        var editingScroll: DiagramScrollView?
        var editingView: DiagramTextView?
        var editingCoordinator: NoteText.EditorCoordinator?
        var lastEntry: (start: Int, length: Int, viewportOffset: CGFloat?, entryTarget: EditingEntryTarget)?
        var openLinkCalls: [(String, String?)] = []
        var openResolvedLinkCalls: [(String, String?)] = []
        var showTagCalls: [String] = []
        let knowledgeHandle: VaultHandle

        init(
            _ source: String,
            path: String = "note.md",
            extraFiles: [String: String] = [:],
            images: [String] = [],
            windowSize: NSSize = NSSize(width: 900, height: 640),
            sourceMode: Bool = false
        ) throws {
            _ = NSApplication.shared
            rootDir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m18-\(UUID().uuidString)")
            vault = rootDir.appendingPathComponent("vault")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            for (rel, body) in extraFiles {
                let target = vault.appendingPathComponent(rel)
                try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
                try body.write(to: target, atomically: true, encoding: .utf8)
            }
            for rel in images {
                let target = vault.appendingPathComponent(rel)
                try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
                try MediaTests.writeImage(target, width: 320, height: 140)
            }
            let fileURL = vault.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try source.write(to: fileURL, atomically: true, encoding: .utf8)

            self.path = path
            core = try WorkspaceCore.inDirectories(
                config: rootDir.appendingPathComponent("config").path,
                cache: rootDir.appendingPathComponent("cache").path
            )
            knowledgeHandle = try core.openVault(path: vault.path)
            knowledgeHandle.updateSearchIndex(upserted: [path] + Array(extraFiles.keys), removed: [])
            let session = try core.openDocument(vault: vault.path, path: path)
            let io = DocumentIO(session: session, url: fileURL)
            let initial = try session.initial()
            document = NoteDocument(io: io, initial: initial)
            document.reading = true
            document.sourceMode = sourceMode

            workspace.tabs = [NoteTab(path: path, document: document, loading: false)]
            workspace.selected = path

            window = NSWindow(
                contentRect: NSRect(origin: .zero, size: windowSize),
                styleMask: [.titled, .resizable],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            scroll = DiagramScrollView(frame: NSRect(origin: .zero, size: windowSize))
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.contentView.postsBoundsChangedNotifications = true

            readingView = DiagramTextView(diagramLayout: true)
            readingView.isReading = true
            readingView.suppressSuperMouseDownForTesting = true
            readingView.isEditable = false
            readingView.isSelectable = true
            readingView.isRichText = true
            readingView.drawsBackground = false
            readingView.usesFindBar = true
            readingView.allowsUndo = false
            readingView.isVerticallyResizable = true
            readingView.isHorizontallyResizable = false
            readingView.textContainerInset = NSSize(width: 30, height: 24)
            readingView.textContainer?.lineFragmentPadding = 0
            readingView.textContainer?.widthTracksTextView = true
            readingView.autoresizingMask = [.width]
            readingView.frame = NSRect(origin: .zero, size: windowSize)
            scroll.documentView = readingView
            readingCoordinator.view = readingView
            readingView.readingCoordinator = readingCoordinator
            window.contentView = scroll
            window.layoutIfNeeded()
        }

        func startReading(autoSwitchWorkspace: Bool = true) async throws {
            let input = ReadingText(
                document: document,
                path: path,
                vault: vault.path,
                fontSize: 15,
                service: service,
                core: core,
                openSource: { [weak self] start, length in
                    guard let self else { return }
                    self.lastEntry = (start, length, nil, .prose)
                    if autoSwitchWorkspace {
                        self.workspace.switchToEditing(document: self.document, anchor: start, selectionLength: length)
                    }
                },
                openSourceEntry: { [weak self] start, length, viewportOffset, entryTarget in
                    guard let self else { return }
                    self.lastEntry = (start, length, viewportOffset, entryTarget)
                    if autoSwitchWorkspace {
                        self.workspace.switchToEditing(
                            document: self.document,
                            anchor: start,
                            selectionLength: length,
                            viewportOffset: viewportOffset,
                            entryTarget: entryTarget
                        )
                    }
                },
                remember: { _, _ in },
                knowledgeHandle: knowledgeHandle,
                openLink: { [weak self] target, heading in
                    self?.openLinkCalls.append((target, heading))
                },
                openResolvedLink: { [weak self] target, heading in
                    self?.openResolvedLinkCalls.append((target, heading))
                },
                showTag: { [weak self] tag in
                    self?.showTagCalls.append(tag)
                }
            )
            readingCoordinator.update(input)
            try await waitReadingReady()
        }

        func layoutReading() {
            window.layoutIfNeeded()
            scroll.layoutSubtreeIfNeeded()
            readingView.layoutSubtreeIfNeeded()
            readingView.displayIfNeeded()
        }

        func waitReadingReady() async throws {
            for _ in 0..<500 {
                layoutReading()
                if !readingCoordinator.pending
                    && readingCoordinator.model?.revision == document.revision
                    && readingView.hasSettledContentWidth
                    && !readingView.diagramPending {
                    layoutReading()
                    return
                }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待阅读态就绪超时")
        }

        func scrollReading(to y: CGFloat) {
            let clip = scroll.contentView
            let maxY = max(0, readingView.frame.height - clip.bounds.height)
            let clamped = min(maxY, max(0, y))
            clip.scroll(to: CGPoint(x: 0, y: clamped))
            scroll.reflectScrolledClipView(clip)
            layoutReading()
        }

        func waitForReadingToExit() async throws {
            for _ in 0..<500 {
                if !document.reading { return }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待阅读态切入编辑态超时")
        }

        /// 模拟 EditorView 将 ReadingText 卸载并挂载同尺寸 NoteText 编辑表面，等待首轮样式/媒体与保锚落稳。
        @discardableResult
        func mountEditingAndWaitSettled() async throws -> DiagramTextView {
            try await waitForReadingToExit()
            let size = window.contentView?.bounds.size ?? NSSize(width: 900, height: 640)
            readingCoordinator.detach()
            readingView.tearDownForRemoval()

            let editScroll = DiagramScrollView(frame: NSRect(origin: .zero, size: size))
            editScroll.drawsBackground = false
            editScroll.hasVerticalScroller = true
            editScroll.hasHorizontalScroller = false
            editScroll.autohidesScrollers = true
            editScroll.contentView.postsBoundsChangedNotifications = true

            let editView = DiagramTextView(diagramLayout: true)
            editView.isSelectable = true
            editView.isRichText = false
            editView.usesFindBar = true
            editView.allowsUndo = true
            editView.drawsBackground = false
            editView.isVerticallyResizable = true
            editView.isHorizontallyResizable = false
            editView.textContainerInset = NSSize(width: 30, height: 24)
            editView.textContainer?.lineFragmentPadding = 0
            editView.textContainer?.widthTracksTextView = true
            editView.autoresizingMask = [.width]
            editView.frame = NSRect(origin: .zero, size: size)
            editScroll.documentView = editView

            let coordinator = NoteText.EditorCoordinator()
            coordinator.view = editView
            editView.editingCoordinator = coordinator

            editingScroll = editScroll
            editingView = editView
            editingCoordinator = coordinator
            window.contentView = editScroll
            window.layoutIfNeeded()

            let input = NoteText(
                text: document.text,
                path: path,
                vault: vault.path,
                fontSize: 15,
                service: service,
                core: core,
                document: document,
                sourceMode: document.sourceMode,
                remember: { _, _ in },
                knowledgeHandle: knowledgeHandle,
                openLink: { [weak self] target, heading in
                    self?.openLinkCalls.append((target, heading))
                },
                openResolvedLink: { [weak self] target, heading in
                    self?.openResolvedLinkCalls.append((target, heading))
                },
                showTag: { [weak self] tag in
                    self?.showTagCalls.append(tag)
                }
            )
            coordinator.update(input)

            for _ in 0..<600 {
                window.layoutIfNeeded()
                editScroll.layoutSubtreeIfNeeded()
                editView.layoutSubtreeIfNeeded()
                if !editView.diagramPending
                    && !coordinator.styling.pending
                    && !coordinator.hasPendingInitialAnchor
                    && editView.sourceUTF16Length == (document.text as NSString).length {
                    editView.layoutSubtreeIfNeeded()
                    editView.displayIfNeeded()
                    return editView
                }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待编辑态保锚与样式/媒体落稳超时 (pendingAnchor=\(coordinator.hasPendingInitialAnchor), diagramPending=\(editView.diagramPending), stylingPending=\(coordinator.styling.pending))")
            return editView
        }

        func mouseEvent(
            in targetView: NSView,
            localPoint: CGPoint,
            clickCount: Int = 2,
            modifiers: NSEvent.ModifierFlags = []
        ) throws -> NSEvent {
            let windowPoint = targetView.convert(localPoint, to: nil)
            return try #require(NSEvent.mouseEvent(
                with: .leftMouseDown,
                location: windowPoint,
                modifierFlags: modifiers,
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber,
                context: nil,
                eventNumber: 1,
                clickCount: clickCount,
                pressure: 1
            ))
        }

        func centerPointInReadingView(forDisplaySubstring needle: String) throws -> (point: CGPoint, displayOffset: Int) {
            layoutReading()
            let displayed = readingView.string as NSString
            let range = displayed.range(of: needle)
            try #require(range.location != NSNotFound, "阅读态未找到片段 \(needle)")
            let composed = displayed.rangeOfComposedCharacterSequence(at: range.location)
            let screenRect = readingView.firstRect(forCharacterRange: composed, actualRange: nil)
            let windowRect = window.convertFromScreen(screenRect)
            let localRect = readingView.convert(windowRect, from: nil)
            try #require(!localRect.isEmpty, "字符矩形为空: \(needle)")
            return (CGPoint(x: localRect.midX, y: localRect.midY), range.location)
        }

        func close() async {
            readingCoordinator.detach()
            readingView.tearDownForRemoval()
            scroll.documentView = nil
            editingCoordinator?.detach()
            editingView?.tearDownForRemoval()
            editingScroll?.documentView = nil
            document.stopForShutdown()
            window.makeFirstResponder(nil)
            window.contentView = nil
            window.orderOut(nil)
            try? FileManager.default.removeItem(at: rootDir)
        }
    }

    private func sourceOffset(_ needle: String, in text: String) throws -> Int {
        let loc = (text as NSString).range(of: needle).location
        try #require(loc != NSNotFound, "源文本缺少 \(needle)")
        return loc
    }

    // MARK: - A2.1：正文 / 标题 / 列表 / 引用 / Callout（中文、粗体/高亮剥离与 emoji）

    @Test func readingDoubleClickRoutesProseHeadingsListsQuotesCalloutsAndEmojiAccurately() async throws {
        let source = """
        # 中文标题测试

        普通段落包含 **粗体字** 与 ==高亮词== 以及 🚀😀 表情。

        - 列表第一项内容
          - 嵌套列表子项

        > 引用块里的关键句

        > [!note] 自定义提示
        > 提示正文内容
        """

        let samples: [(displayNeedle: String, sourceNeedle: String)] = [
            ("标题", "标题"),
            ("粗体字", "粗体字"),
            ("高亮词", "高亮词"),
            ("🚀", "🚀"),
            ("列表第一项", "列表第一项"),
            ("嵌套列表", "嵌套列表"),
            ("关键句", "关键句"),
            ("提示正文", "提示正文"),
        ]

        for sample in samples {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let hit = try h.centerPointInReadingView(forDisplaySubstring: sample.displayNeedle)
            let event = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let expected = try sourceOffset(sample.sourceNeedle, in: source)
            let caret = editView.selectedRange().location
            #expect(!h.document.reading)
            #expect(h.lastEntry?.entryTarget == .prose)
            #expect(h.lastEntry?.viewportOffset != nil)
            // 落点需精准命中目标词所在位置（允许字形中点落在当前字符或下一字符）
            let targetLen = (sample.sourceNeedle as NSString).length
            #expect(caret >= expected && caret <= expected + targetLen,
                    "双击 '\(sample.displayNeedle)' 期望落在 \(expected)...\(expected + targetLen)，实际 \(caret)")
            // 确保没有切裂 emoji 代理对
            let ns = editView.string as NSString
            if caret < ns.length {
                let unit = ns.character(at: caret)
                #expect(!(unit >= 0xDC00 && unit <= 0xDFFF), "光标不得落入 UTF-16 低代理项")
            }
            await h.close()
        }
    }

    // MARK: - A2.2：Frontmatter 紧凑条与水平分隔线

    @Test func readingDoubleClickExpandsFrontmatterAndHorizontalRule() async throws {
        let source = """
        ---
        title: Frontmatter Demo
        author: Hortus
        ---

        前文段落

        ---

        后文段落
        """

        // 1. Frontmatter 紧凑属性条
        do {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let propRect = h.readingCoordinator.rect(at: 0)
            #expect(!propRect.isEmpty)
            let clickPoint = CGPoint(x: h.readingView.textContainerInset.width + 120, y: propRect.midY)
            let event = try h.mouseEvent(in: h.readingView, localPoint: clickPoint, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(!h.document.reading)
            #expect(h.lastEntry?.entryTarget == .sourceBlock)
            #expect(editView.selectedRange().location == 0)
            #expect(!editView.collapsedTypography.contains(where: { $0.properties != nil }),
                    "双击 Frontmatter 切入编辑态后应立即展开原始 --- 源码")
            await h.close()
        }

        // 2. 水平分隔线
        do {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let manager = try #require(h.readingView.textLayoutManager)
            let content = try #require(manager.textContentManager)
            manager.ensureLayout(for: content.documentRange)
            var ruleRect: CGRect?
            manager.enumerateTextLayoutFragments(from: content.documentRange.location, options: [.ensuresLayout]) { fragment in
                if let noteFrag = fragment as? NoteLayoutFragment,
                   SourceStyleMask(rawValue: noteFrag.sourceMask).contains(.rule) {
                    ruleRect = noteFrag.layoutFragmentFrame.offsetBy(
                        dx: h.readingView.textContainerInset.width,
                        dy: h.readingView.textContainerInset.height
                    )
                    return false
                }
                return true
            }
            let targetRect = try #require(ruleRect, "阅读态应存在水平分隔线片段")
            let event = try h.mouseEvent(
                in: h.readingView,
                localPoint: CGPoint(x: h.readingView.textContainerInset.width + 180, y: targetRect.midY),
                clickCount: 2
            )
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let ruleSource = try sourceOffset("\n\n---\n\n", in: source) + 2
            let caretLine = (source as NSString).lineRange(for: NSRange(location: editView.selectedRange().location, length: 0))
            let expectedLine = (source as NSString).lineRange(for: NSRange(location: ruleSource, length: 0))
            #expect(caretLine == expectedLine)
            #expect(!editView.shouldUseLivePreview(for: expectedLine), "分隔线所在行应立即展开源码")
            await h.close()
        }
    }

    // MARK: - A2.3：行内公式 $...$（常规非宽公式 + 宽横向滚动公式）

    @Test func readingDoubleClickRoutesNormalAndWideInlineMath() async throws {
        let wideLatex = "\\sum_{k=1}^{100} \\frac{a_k + b_k + c_k + d_k + e_k + f_k + g_k + h_k + i_k + j_k}{x_k^2 + y_k^2 + z_k^2 + w_k^2 + u_k^2 + v_k^2} + \\int_0^{\\infty} e^{-t^2}\\,dt"
        let source = "普通行内公式 $a^2 + b^2 = c^2$ 在这里。\n\n宽公式 $\(wideLatex)$ 结束。\n"

        // 1. 普通非宽行内公式
        do {
            let h = try TransitionHarness(source, windowSize: NSSize(width: 520, height: 500))
            try await h.startReading()
            let normalView = try #require(h.readingView.inlineMathViews.first(where: { !$0.attachment.wide }))
            let event = try h.mouseEvent(
                in: h.readingView,
                localPoint: CGPoint(x: normalView.frame.midX, y: normalView.frame.midY),
                clickCount: 2
            )
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let formulaStart = try sourceOffset("$a^2 + b^2 = c^2$", in: source)
            let formulaEnd = formulaStart + ("$a^2 + b^2 = c^2$" as NSString).length
            let caret = editView.selectedRange().location
            #expect(caret >= formulaStart && caret <= formulaEnd)
            let line = (source as NSString).lineRange(for: NSRange(location: formulaStart, length: 0))
            #expect(!editView.shouldUseLivePreview(for: line), "切入后行内公式所在行应展开")
            await h.close()
        }

        // 2. 宽横向滚动行内公式（InlineMathCanvas 接收 mouseDown）
        do {
            let h = try TransitionHarness(source, windowSize: NSSize(width: 520, height: 500))
            try await h.startReading()
            let wideView = try #require(h.readingView.inlineMathViews.first(where: { $0.attachment.wide }))
            let canvas = try #require(wideView.scroll.documentView)
            let event = try h.mouseEvent(
                in: canvas,
                localPoint: CGPoint(x: 24, y: canvas.bounds.midY),
                clickCount: 2
            )
            canvas.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let wideToken = "$\(wideLatex)$"
            let wideStart = try sourceOffset(wideToken, in: source)
            let wideEnd = wideStart + (wideToken as NSString).length
            let caret = editView.selectedRange().location
            #expect(caret >= wideStart && caret <= wideEnd)
            #expect(h.lastEntry?.viewportOffset != nil)
            await h.close()
        }
    }

    // MARK: - A2.4：代码块（正文精准落点保围栏折叠 + 顶栏落首行 + 复制按钮防误切 + 缩进代码块）

    @Test func readingDoubleClickCodeBlockPreservesCollapsedFencesAndCopyButtonSafety() async throws {
        let source = """
        说明段落

        ```rust
        fn compute() -> i32 {
            let answer = 42;
            answer
        }
        ```

        缩进代码前文

            let indented = 7;
        """

        // 1. 单击复制按钮：仅复制纯代码正文，绝不切编辑
        do {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let copyButton = try #require(h.readingView.codeCopyButtons.values.first(where: { !$0.isHidden }))
            NSPasteboard.general.clearContents()
            copyButton.performClick(nil)
            #expect(h.document.reading)
            #expect(h.lastEntry == nil)
            let copied = NSPasteboard.general.string(forType: .string) ?? ""
            #expect(copied.contains("let answer = 42;"))
            #expect(!copied.contains("```"))
            await h.close()
        }

        // 2. 双击代码块正文字符：精准落点、围栏保持折叠、绝不退回裸露围栏源码
        do {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let hit = try h.centerPointInReadingView(forDisplaySubstring: "answer = 42")
            let event = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let codeBlock = try #require(editView.collapsedTypography.first(where: { $0.isFencedCode })?.codeBlock,
                                         "切入编辑态后代码块围栏必须保持折叠")
            let expected = try sourceOffset("answer = 42", in: source)
            let caret = editView.selectedRange().location
            #expect(caret >= codeBlock.bodyRange.location && caret < codeBlock.closingLine.location)
            #expect(caret >= expected && caret <= expected + ("answer = 42" as NSString).length)
            await h.close()
        }

        // 3. 双击代码块顶栏非按钮区：映射到正文首行并保持围栏折叠
        do {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let firstCodeLine = try sourceOffset("fn compute()", in: source)
            let displayBodyStart = h.readingCoordinator.displayPosition(source: firstCodeLine)
            let headRect = h.readingCoordinator.rect(at: displayBodyStart)
            let headerPoint = CGPoint(x: h.readingView.textContainerInset.width + 24, y: headRect.minY + 10)
            let event = try h.mouseEvent(in: h.readingView, localPoint: headerPoint, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let codeBlock = try #require(editView.collapsedTypography.first(where: { $0.isFencedCode })?.codeBlock)
            #expect(editView.selectedRange().location == codeBlock.bodyRange.location)
            #expect(editView.selectedRange().location == firstCodeLine)
            await h.close()
        }

        // 4. 4 空格缩进代码块：精准定位源码偏移
        do {
            let h = try TransitionHarness(source)
            try await h.startReading()
            let hit = try h.centerPointInReadingView(forDisplaySubstring: "indented")
            let event = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let expected = try sourceOffset("indented", in: source)
            let caret = editView.selectedRange().location
            #expect(caret >= expected && caret <= expected + ("indented" as NSString).length)
            await h.close()
        }
    }

    // MARK: - A2.5：表格双击直达原位格内编辑（不退管道符源码）

    @Test func readingDoubleClickTableCellEntersVisualInPlaceCellEditorDirectly() async throws {
        let source = """
        表前说明

        | 列一 | 列二 | 列三 |
        | :--- | :---: | ---: |
        | 甲 | 乙内容 | 丙 |
        | 丁 | 戊内容 | 己 |

        表后说明
        """
        let h = try TransitionHarness(source)
        try await h.startReading()
        let tableMedia = try #require(h.readingView.mediaViews.first(where: { $0.tableCanvas != nil }))
        let canvas = try #require(tableMedia.tableCanvas)
        let targetCell = TableCellCoord(row: 2, column: 1)
        let cellRect = canvas.cellFrame(row: targetCell.row, column: targetCell.column)
        let event = try h.mouseEvent(
            in: canvas,
            localPoint: CGPoint(x: cellRect.midX, y: cellRect.midY),
            clickCount: 2
        )
        canvas.mouseDown(with: event)

        #expect(h.lastEntry?.entryTarget == .tableCell(row: 2, column: 1))
        #expect(h.lastEntry?.viewportOffset != nil)

        let editView = try await h.mountEditingAndWaitSettled()
        #expect(!h.document.reading)
        #expect(editView.tableEditor.isActive, "切入编辑态后应直接激活 TableEditorController")
        #expect(editView.tableEditor.session?.activeCell == targetCell)
        #expect(editView.tableEditor.cellEditor.string == "戊内容")
        // 表格保持折叠，绝不退回管道符源码
        let editTableBlock = try #require(editView.mediaBlocks.first(where: { !$0.prepared.block.columns.isEmpty }))
        #expect(editView.mediaProjection.contains(editTableBlock.range))
        await h.close()
    }

    // MARK: - A2.6：本地图片（Decision 2A）

    @Test func readingLocalImageFollowsDecision2AQuickLookAndDoubleClickEdit() async throws {
        let source = """
        图前说明

        ![示例图](pic.png)

        ![缺失图](missing.png)
        """
        let h = try TransitionHarness(source, images: ["pic.png"])
        try await h.startReading()
        for _ in 0..<200 {
            if h.readingView.mediaViews.first?.hasDecodedImage == true { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let localImage = try #require(h.readingView.mediaViews.first(where: { $0.isPreviewableLocalImage }))
        localImage.suppressPreviewPanelForTesting = true

        // 1. 普通无修饰键单击：不触发 QuickLook，不切编辑
        let plainClick = try h.mouseEvent(in: localImage, localPoint: CGPoint(x: 40, y: 40), clickCount: 1)
        localImage.mouseDown(with: plainClick)
        #expect(localImage.inspectionPreviewCount == 0)
        #expect(h.document.reading)
        #expect(h.lastEntry == nil)

        // 2. ⌘+单击：触发 QuickLook 预览路径，停留在阅读态
        let cmdClick = try h.mouseEvent(in: localImage, localPoint: CGPoint(x: 40, y: 40), clickCount: 1, modifiers: [.command])
        localImage.mouseDown(with: cmdClick)
        #expect(localImage.inspectionPreviewCount == 1)
        #expect(h.document.reading)
        #expect(h.lastEntry == nil)

        // 3. 右键菜单：包含 Quick Look / 快速查看
        let menuEvent = try h.mouseEvent(in: localImage, localPoint: CGPoint(x: 40, y: 40), clickCount: 1)
        let menu = try #require(localImage.menu(for: menuEvent))
        let quickLookItem = try #require(menu.items.first(where: { $0.title == L10n.string("Quick Look") }))
        #expect(quickLookItem.target === localImage)

        // 4. 无修饰键双击：切入编辑态并定位展开图片 Markdown 源码行
        let dblClick = try h.mouseEvent(in: localImage, localPoint: CGPoint(x: 40, y: 40), clickCount: 2)
        localImage.mouseDown(with: dblClick)
        let editView = try await h.mountEditingAndWaitSettled()
        let imgStart = try sourceOffset("![示例图](pic.png)", in: source)
        #expect(editView.selectedRange().location == imgStart)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)
        #expect(!editView.mediaProjection.contains(where: { $0.location == imgStart }),
                "双击本地图片进入编辑后对应源码行应展开")
        await h.close()

        // 5. 缺失占位图片双击也同样切入编辑态展开源码
        let hMissing = try TransitionHarness(source, images: ["pic.png"])
        try await hMissing.startReading()
        let missingImage = try #require(hMissing.readingView.mediaViews.first(where: { $0.prepared.reason == "image.missing" }))
        let missingDbl = try hMissing.mouseEvent(in: missingImage, localPoint: CGPoint(x: 30, y: 20), clickCount: 2)
        missingImage.mouseDown(with: missingDbl)
        let editMissing = try await hMissing.mountEditingAndWaitSettled()
        let missingStart = try sourceOffset("![缺失图](missing.png)", in: source)
        #expect(editMissing.selectedRange().location == missingStart)
        await hMissing.close()

        // 6. 远端图片非链接区双击也可按规则切入编辑态（不触发浏览器跳转）
        let remoteSource = "图前说明\n\n![远端图](https://example.invalid/remote.png)\n"
        let hRemote = try TransitionHarness(remoteSource)
        try await hRemote.startReading()
        let remoteMedia = try #require(hRemote.readingView.mediaViews.first(where: { $0.prepared.reason == "image.remote" }))
        let remoteDbl = try hRemote.mouseEvent(in: remoteMedia, localPoint: CGPoint(x: 20, y: 10), clickCount: 2)
        remoteMedia.mouseDown(with: remoteDbl)
        let editRemote = try await hRemote.mountEditingAndWaitSettled()
        let remoteStart = try sourceOffset("![远端图](https://example.invalid/remote.png)", in: remoteSource)
        #expect(editRemote.selectedRange().location == remoteStart)
        await hRemote.close()
    }

    // MARK: - A2.7：块级公式 $$...$$

    @Test func readingBlockMathSingleSelectsAndDoubleClickExpandsSource() async throws {
        let source = """
        公式前文

        $$
        \\int_0^1 x^2\\,dx = \\frac{1}{3}
        $$

        公式后文
        """
        let h = try TransitionHarness(source)
        try await h.startReading()
        let mathView = try #require(h.readingView.mathViews.first(where: { !$0.isHidden }))
        let canvas = try #require(mathView.scroll.documentView)

        // 单击保留原选中行为，不切编辑
        let single = try h.mouseEvent(in: canvas, localPoint: CGPoint(x: 30, y: 20), clickCount: 1)
        canvas.mouseDown(with: single)
        #expect(h.document.reading)
        #expect(h.readingView.selectedRange() == mathView.item.range)

        // 双击切入编辑态并展开该 $$...$$ 源码块
        let double = try h.mouseEvent(in: canvas, localPoint: CGPoint(x: 30, y: 20), clickCount: 2)
        canvas.mouseDown(with: double)
        let editView = try await h.mountEditingAndWaitSettled()
        let mathStart = try sourceOffset("$$", in: source)
        #expect(editView.selectedRange().location == mathStart)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)
        #expect(!editView.expandedMath.isEmpty, "双击块级公式切入编辑态后应展开公式源码")
        await h.close()
    }

    // MARK: - A2.8：Mermaid（空白双击展开、可折叠/双链限单击、⌘+单击与右键 Jump to Source 零回归）

    @Test func readingMermaidDoubleClickExpandsAndSingleClickGuardsHold() async throws {
        // 1. 空白区双击切编辑并展开源码 + ⌘+单击与右键菜单 Jump to Source 零回归
        let flowchart = """
        图前正文

        ```mermaid
        flowchart LR
            A[起点] --> B[终点]
        ```

        图后正文
        """
        do {
            let h = try TransitionHarness(flowchart)
            try await h.startReading()
            let diagram = try #require(h.readingView.diagramViews.values.first(where: { !$0.isHidden }))
            // 找到空白点（不命中任何节点/边）
            var blankPoint = CGPoint(x: 4, y: 4)
            outer: for y in stride(from: CGFloat(4), to: diagram.bounds.height - 4, by: 8) {
                for x in stride(from: CGFloat(4), to: diagram.bounds.width - 4, by: 8) {
                    let pt = CGPoint(x: x, y: y)
                    if diagram.prepared.topHit(at: pt) == nil && diagram.sourceRange(at: pt) == nil {
                        blankPoint = pt
                        break outer
                    }
                }
            }
            let dbl = try h.mouseEvent(in: diagram, localPoint: blankPoint, clickCount: 2)
            diagram.mouseDown(with: dbl)

            let editView = try await h.mountEditingAndWaitSettled()
            let fenceStart = try sourceOffset("```mermaid", in: flowchart)
            #expect(editView.selectedRange().location == fenceStart)
            #expect(h.lastEntry?.entryTarget == .sourceBlock)
            #expect(h.lastEntry?.viewportOffset != nil)
            let editBlock = try #require(editView.blocks.first)
            #expect(editView.expanded.contains(editBlock.ordinal), "双击 Mermaid 空白区进入编辑态后应展开该图块源码")
            await h.close()
        }

        // 2. ⌘+单击节点与右键 Jump to Source 携带实测 viewportOffset
        do {
            let h = try TransitionHarness(flowchart)
            try await h.startReading(autoSwitchWorkspace: false)
            let diagram = try #require(h.readingView.diagramViews.values.first(where: { !$0.isHidden }))
            let hit = try #require(diagram.prepared.scene.hitRegions.first)
            let nodePt = CGPoint(x: hit.rect.cgRect.midX, y: hit.rect.cgRect.midY)

            let menuEv = try h.mouseEvent(in: diagram, localPoint: nodePt, clickCount: 1)
            let menu = try #require(diagram.menu(for: menuEv))
            #expect(menu.items.contains(where: { $0.title == L10n.string("Jump to Source") && $0.isEnabled }))

            let cmdEv = try h.mouseEvent(in: diagram, localPoint: nodePt, clickCount: 1, modifiers: [.command])
            diagram.mouseDown(with: cmdEv)
            let expectedRange = try #require(diagram.prepared.sourceRanges[hit.nodeId])
            #expect(h.lastEntry?.start == expectedRange.location)
            #expect(h.lastEntry?.length == expectedRange.length)
            #expect(h.lastEntry?.viewportOffset != nil)
            await h.close()
        }

        // 3. 可折叠节点（mindmap）与双链节点严格限定 clickCount == 1
        let mindmap = """
        ```mermaid
        mindmap
          root((中心))
            branchA[[TargetNote]]
              leaf1
              leaf2
        ```
        """
        do {
            let h = try TransitionHarness(mindmap, extraFiles: ["TargetNote.md": "# Target\n"])
            try await h.startReading(autoSwitchWorkspace: false)
            let diagram = try #require(h.readingView.diagramViews.values.first(where: { !$0.isHidden }))
            let collapsible = try #require(diagram.prepared.scene.hitRegions.first(where: { $0.canCollapse }))
            let pt = CGPoint(x: collapsible.rect.cgRect.midX, y: collapsible.rect.cgRect.midY)

            var toggleCount = 0
            diagram.onToggle = { _ in toggleCount += 1 }
            let click1 = try h.mouseEvent(in: diagram, localPoint: pt, clickCount: 1)
            let click2 = try h.mouseEvent(in: diagram, localPoint: pt, clickCount: 2)
            diagram.mouseDown(with: click1)
            diagram.mouseDown(with: click2)
            #expect(toggleCount == 1, "双击可折叠节点绝不能连折两次")
            #expect(h.lastEntry == nil, "双击可折叠节点不误切编辑态")
            await h.close()
        }

        let linkedFlow = """
        ```mermaid
        flowchart LR
            A["[[TargetNote]]"] --> B[普通]
        ```
        """
        do {
            let h = try TransitionHarness(linkedFlow, extraFiles: ["TargetNote.md": "# Target\n"])
            try await h.startReading(autoSwitchWorkspace: false)
            let diagram = try #require(h.readingView.diagramViews.values.first(where: { !$0.isHidden }))
            let linkHit = try #require(diagram.prepared.scene.hitRegions.first(where: { $0.linkTarget != nil && !$0.canCollapse }))
            let pt = CGPoint(x: linkHit.rect.cgRect.midX, y: linkHit.rect.cgRect.midY)

            let click1 = try h.mouseEvent(in: diagram, localPoint: pt, clickCount: 1)
            let click2 = try h.mouseEvent(in: diagram, localPoint: pt, clickCount: 2)
            diagram.mouseDown(with: click1)
            diagram.mouseDown(with: click2)
            #expect(h.openLinkCalls.count == 1, "双击双链节点绝不能重复打开两次")
            #expect(h.lastEntry == nil, "双击双链节点不误切编辑态")
            await h.close()
        }
    }

    // MARK: - A2.9：嵌入笔记（严格使用父笔记 ![[...]] 源偏移，顶栏与内链指向子笔记）

    @Test func readingDoubleClickEmbeddedNoteAlwaysRoutesToParentEmbedSourceOffset() async throws {
        let childNote = """
        子笔记第一段说明文字。

        | 子列一 | 子列二 |
        | --- | --- |
        | 子甲 | 子乙 |

        ```swift
        let childValue = 99
        ```

        ```mermaid
        flowchart LR
            X --> Y
        ```

        指向 [[TargetNote]] 的内链。
        """
        let parentNote = """
        父笔记很长的前言段落用来拉开偏移量，确保父嵌入偏移与子笔记自身偏移完全不同。

        ![[child]]

        父笔记结尾。
        """
        let parentEmbedOffset = try sourceOffset("![[child]]", in: parentNote)
        #expect(parentEmbedOffset > 20)

        let h = try TransitionHarness(
            parentNote,
            extraFiles: [
                "child.md": childNote,
                "TargetNote.md": "# Target\n",
            ]
        )
        try await h.startReading(autoSwitchWorkspace: false)

        // 等待嵌入卡片异步渲染完正文、表格、图块
        var embedCard: EmbeddedNoteView?
        for _ in 0..<500 {
            h.layoutReading()
            if let card = h.readingView.inspectionEmbeddedCards.first,
               card.inspectionKind == "note",
               let reading = card.inspectionReadingView,
               reading.inspectionHasTable,
               reading.inspectionDiagramCount > 0 {
                embedCard = card
                break
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        let card = try #require(embedCard, "嵌入卡片应完成渲染")
        let innerReading = try #require(card.inspectionReadingView)
        let innerTextView = innerReading.inspectionTextView
        innerTextView.suppressSuperMouseDownForTesting = true

        // 1. 顶栏打开按钮指向被嵌入笔记
        card.inspectionOpen()
        #expect(h.openResolvedLinkCalls.last?.0 == "child.md")

        // 2. 双击嵌入卡片内部正文 -> 路由到父笔记 ![[child]] 偏移
        h.lastEntry = nil
        let innerText = innerTextView.string as NSString
        let proseRange = innerText.range(of: "说明文字")
        try #require(proseRange.location != NSNotFound)
        let proseScreen = innerTextView.firstRect(forCharacterRange: NSRange(location: proseRange.location, length: 1), actualRange: nil)
        let proseLocal = innerTextView.convert(h.window.convertFromScreen(proseScreen), from: nil)
        let proseDbl = try h.mouseEvent(in: innerTextView, localPoint: CGPoint(x: proseLocal.midX, y: proseLocal.midY), clickCount: 2)
        innerTextView.mouseDown(with: proseDbl)
        #expect(h.lastEntry?.start == parentEmbedOffset)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)

        // 3. 双击嵌入卡片内部表格 -> 路由到父笔记 ![[child]] 偏移（绝不是 .tableCell）
        h.lastEntry = nil
        let innerTable = try #require(innerTextView.mediaViews.first(where: { $0.tableCanvas != nil })?.tableCanvas)
        let cellRect = innerTable.cellFrame(row: 1, column: 1)
        let tableDbl = try h.mouseEvent(in: innerTable, localPoint: CGPoint(x: cellRect.midX, y: cellRect.midY), clickCount: 2)
        innerTable.mouseDown(with: tableDbl)
        #expect(h.lastEntry?.start == parentEmbedOffset)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)

        // 4. 双击嵌入卡片内部代码块 -> 路由到父笔记 ![[child]] 偏移
        h.lastEntry = nil
        let codeRange = innerText.range(of: "childValue")
        try #require(codeRange.location != NSNotFound)
        let codeScreen = innerTextView.firstRect(forCharacterRange: NSRange(location: codeRange.location, length: 1), actualRange: nil)
        let codeLocal = innerTextView.convert(h.window.convertFromScreen(codeScreen), from: nil)
        let codeDbl = try h.mouseEvent(in: innerTextView, localPoint: CGPoint(x: codeLocal.midX, y: codeLocal.midY), clickCount: 2)
        innerTextView.mouseDown(with: codeDbl)
        #expect(h.lastEntry?.start == parentEmbedOffset)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)

        // 5. 双击嵌入卡片内部 Mermaid -> 路由到父笔记 ![[child]] 偏移
        h.lastEntry = nil
        let innerDiagram = try #require(innerTextView.diagramViews.values.first)
        let diagramDbl = try h.mouseEvent(in: innerDiagram, localPoint: CGPoint(x: 4, y: 4), clickCount: 2)
        innerDiagram.mouseDown(with: diagramDbl)
        #expect(h.lastEntry?.start == parentEmbedOffset)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)

        // 6. 双击嵌入卡片空白区 -> 路由到父笔记 ![[child]] 偏移
        h.lastEntry = nil
        let cardBlank = try h.mouseEvent(in: card, localPoint: CGPoint(x: card.bounds.width - 4, y: card.bounds.height - 4), clickCount: 2)
        card.mouseDown(with: cardBlank)
        #expect(h.lastEntry?.start == parentEmbedOffset)
        #expect(h.lastEntry?.entryTarget == .sourceBlock)

        // 7. 嵌入卡片内双链：双击不误切父笔记编辑态，单击指向被嵌入笔记解析目标
        h.lastEntry = nil
        let innerLinkRange = innerText.range(of: "TargetNote")
        try #require(innerLinkRange.location != NSNotFound)
        let linkScreen = innerTextView.firstRect(forCharacterRange: NSRange(location: innerLinkRange.location, length: 1), actualRange: nil)
        let linkLocal = innerTextView.convert(h.window.convertFromScreen(linkScreen), from: nil)
        let innerLinkDbl = try h.mouseEvent(in: innerTextView, localPoint: CGPoint(x: linkLocal.midX, y: linkLocal.midY), clickCount: 2)
        innerTextView.mouseDown(with: innerLinkDbl)
        #expect(h.lastEntry == nil, "双击嵌入卡片内部双链不应误切父笔记编辑态")
        innerReading.inspectionActivate(at: innerLinkRange.location)
        #expect(h.openResolvedLinkCalls.last?.0 == "TargetNote.md")

        await h.close()
    }

    // MARK: - A3.1：长文档中段实测 viewportOffset 零跳动（<= 2.0 pt，覆盖 >= 4 类元素）

    @Test func longDocumentMidpointDoubleClickZeroJumpWithin2ptAcrossAllMajorElementTypes() async throws {
        let prefix = (1...35).map { "第 \($0) 段前文用于撑开足够长的滚动距离，验证长文档中段零跳动保锚。" }.joined(separator: "\n\n")
        let suffix = (1...35).map { "第 \($0) 段后文保证目标元素远离文档底边，避免触底钳制掩盖跳动。" }.joined(separator: "\n\n")
        let source = """
        # 长文档零跳动测试

        \(prefix)

        中段目标正文段落包含 **粗体锚点** 与普通文字。

        ```rust
        fn mid_anchor() -> usize {
            let target_code = 2026;
            target_code
        }
        ```

        | 指标 | 数值 | 说明 |
        | :--- | :---: | ---: |
        | 第一行 | 100 | 正常 |
        | 目标行 | 200 | 锚定格 |
        | 第三行 | 300 | 收尾 |

        ![中段图片](mid.png)

        $$
        E = mc^2 + p^2 c^2
        $$

        ```mermaid
        flowchart LR
            M1[节点一] --> M2[节点二]
        ```

        \(suffix)
        """

        // 1. 正文
        do {
            let h = try TransitionHarness(source, images: ["mid.png"])
            try await h.startReading()
            let displayPos = h.readingCoordinator.displayPosition(source: try sourceOffset("粗体锚点", in: source))
            let targetRect = try #require(h.readingView.characterLineRect(at: displayPos, ensureLayout: true))
            h.scrollReading(to: max(0, targetRect.minY - 180))
            let beforeOffset = try #require(h.readingView.viewportOffsetForCharacter(at: displayPos))
            #expect(h.readingView.visibleRect.minY > 300)

            let hit = try h.centerPointInReadingView(forDisplaySubstring: "粗体锚点")
            let event = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: editView.selectedRange().location))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "正文切换漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 2. 代码块
        do {
            let h = try TransitionHarness(source, images: ["mid.png"])
            try await h.startReading()
            let displayPos = h.readingCoordinator.displayPosition(source: try sourceOffset("target_code = 2026", in: source))
            let targetRect = try #require(h.readingView.characterLineRect(at: displayPos, ensureLayout: true))
            h.scrollReading(to: max(0, targetRect.minY - 210))
            let beforeOffset = try #require(h.readingView.viewportOffsetForCharacter(at: displayPos))

            let hit = try h.centerPointInReadingView(forDisplaySubstring: "target_code")
            let event = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: editView.selectedRange().location))
            #expect(editView.collapsedTypography.contains(where: { $0.isFencedCode }))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "代码块切换漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 3. 表格单元格（直达格内编辑）
        do {
            let h = try TransitionHarness(source, images: ["mid.png"])
            try await h.startReading()
            let tableSrc = try sourceOffset("| 指标 |", in: source)
            let tableDisp = h.readingCoordinator.displayPosition(source: tableSrc)
            let roughRect = h.readingCoordinator.rect(at: tableDisp)
            h.scrollReading(to: max(0, roughRect.minY - 140))

            let tableMedia = try #require(h.readingView.mediaViews.first(where: { !$0.isHidden && $0.tableCanvas != nil }))
            let canvas = try #require(tableMedia.tableCanvas)
            let cellRectInCanvas = canvas.cellFrame(row: 2, column: 2)
            let cellRectInReading = canvas.convert(cellRectInCanvas, to: h.readingView)
            let beforeOffset = cellRectInReading.minY - h.readingView.visibleRect.minY

            let event = try h.mouseEvent(
                in: canvas,
                localPoint: CGPoint(x: cellRectInCanvas.midX, y: cellRectInCanvas.midY),
                clickCount: 2
            )
            canvas.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(editView.tableEditor.isActive)
            #expect(editView.tableEditor.session?.activeCell == TableCellCoord(row: 2, column: 2))
            let editTableCanvas = try #require(editView.tableEditor.activeMediaView?.tableCanvas)
            let editCellRect = editTableCanvas.convert(editTableCanvas.cellFrame(row: 2, column: 2), to: editView)
            let afterOffset = editCellRect.minY - editView.visibleRect.minY
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "表格单元格切换漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 4. 本地图片
        do {
            let h = try TransitionHarness(source, images: ["mid.png"])
            try await h.startReading()
            let imgSrc = try sourceOffset("![中段图片](mid.png)", in: source)
            let imgDisp = h.readingCoordinator.displayPosition(source: imgSrc)
            let roughRect = h.readingCoordinator.rect(at: imgDisp)
            h.scrollReading(to: max(0, roughRect.minY - 160))

            let imageMedia = try #require(h.readingView.mediaViews.first(where: { !$0.isHidden && $0.isPreviewableLocalImage }))
            let beforeOffset = imageMedia.frame.minY - h.readingView.visibleRect.minY
            let event = try h.mouseEvent(in: imageMedia, localPoint: CGPoint(x: 40, y: 40), clickCount: 2)
            imageMedia.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: imgSrc))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "本地图片切换漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 5. 块级公式
        do {
            let h = try TransitionHarness(source, images: ["mid.png"])
            try await h.startReading()
            let mathSrc = try sourceOffset("$$\nE = mc^2", in: source)
            let mathDisp = h.readingCoordinator.displayPosition(source: mathSrc)
            let roughRect = h.readingCoordinator.rect(at: mathDisp)
            h.scrollReading(to: max(0, roughRect.minY - 190))

            let mathView = try #require(h.readingView.mathViews.first(where: { !$0.isHidden }))
            let canvas = try #require(mathView.scroll.documentView)
            let beforeOffset = mathView.frame.minY - h.readingView.visibleRect.minY
            let event = try h.mouseEvent(in: canvas, localPoint: CGPoint(x: 24, y: 20), clickCount: 2)
            canvas.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: mathSrc))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "块级公式切换漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 6. Mermaid 图块
        do {
            let h = try TransitionHarness(source, images: ["mid.png"])
            try await h.startReading()
            let diagSrc = try sourceOffset("```mermaid", in: source)
            let diagDisp = h.readingCoordinator.displayPosition(source: diagSrc)
            let roughRect = h.readingCoordinator.rect(at: diagDisp)
            h.scrollReading(to: max(0, roughRect.minY - 150))

            let diagram = try #require(h.readingView.diagramViews.values.first(where: { !$0.isHidden }))
            let beforeOffset = diagram.frame.minY - h.readingView.visibleRect.minY
            var blankPoint = CGPoint(x: 4, y: 4)
            outer: for y in stride(from: CGFloat(4), to: diagram.bounds.height - 4, by: 8) {
                for x in stride(from: CGFloat(4), to: diagram.bounds.width - 4, by: 8) {
                    let pt = CGPoint(x: x, y: y)
                    if diagram.prepared.topHit(at: pt) == nil && diagram.sourceRange(at: pt) == nil {
                        blankPoint = pt
                        break outer
                    }
                }
            }
            let event = try h.mouseEvent(in: diagram, localPoint: blankPoint, clickCount: 2)
            diagram.mouseDown(with: event)

            let editView = try await h.mountEditingAndWaitSettled()
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: diagSrc))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "Mermaid 切换漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }
    }

    // MARK: - A3.2：链接 / 标签 / 任务复选框 / 表格单元格内双链防冲突

    @Test func readingDoubleClickOnLinksTagsTasksAndTableLinksDoesNotEnterEditing() async throws {
        let source = """
        这里有 [[TargetNote]] 双链，还有 [外链文本](https://example.com) 以及 #标签名 标记。

        - [ ] 未完成任务条目

        | 名称 | 链接列 |
        | --- | --- |
        | 项一 | [[TargetNote]] |
        | 项二 | #表格标签 |
        """
        let h = try TransitionHarness(source, extraFiles: ["TargetNote.md": "# Target\n"])
        try await h.startReading(autoSwitchWorkspace: false)

        // 1. 双链双击：不切编辑、不重复触发 openLink
        let wikiHit = try h.centerPointInReadingView(forDisplaySubstring: "TargetNote")
        let wikiDbl = try h.mouseEvent(in: h.readingView, localPoint: wikiHit.point, clickCount: 2)
        h.readingView.mouseDown(with: wikiDbl)
        #expect(h.lastEntry == nil)
        #expect(h.openLinkCalls.isEmpty)

        // 2. 外链双击：不切编辑
        let extHit = try h.centerPointInReadingView(forDisplaySubstring: "外链文本")
        let extDbl = try h.mouseEvent(in: h.readingView, localPoint: extHit.point, clickCount: 2)
        h.readingView.mouseDown(with: extDbl)
        #expect(h.lastEntry == nil)

        // 3. 标签双击：不切编辑、不触发 showTag
        let tagHit = try h.centerPointInReadingView(forDisplaySubstring: "标签名")
        let tagDbl = try h.mouseEvent(in: h.readingView, localPoint: tagHit.point, clickCount: 2)
        h.readingView.mouseDown(with: tagDbl)
        #expect(h.lastEntry == nil)
        #expect(h.showTagCalls.isEmpty)

        // 4. 任务复选框双击：不切编辑、不修改任务状态
        let taskPos = (h.readingView.string as NSString).range(of: "☐").location
        try #require(taskPos != NSNotFound)
        let taskScreen = h.readingView.firstRect(forCharacterRange: NSRange(location: taskPos, length: 1), actualRange: nil)
        let taskLocal = h.readingView.convert(h.window.convertFromScreen(taskScreen), from: nil)
        let taskDbl = try h.mouseEvent(in: h.readingView, localPoint: CGPoint(x: taskLocal.midX, y: taskLocal.midY), clickCount: 2)
        h.readingView.mouseDown(with: taskDbl)
        #expect(h.lastEntry == nil)
        #expect(!h.document.dirty)

        // 5. 表格单元格内双链与标签双击：不切编辑、不重复触发
        let tableCanvas = try #require(h.readingView.mediaViews.first(where: { $0.tableCanvas != nil })?.tableCanvas)
        let linkCellRect = tableCanvas.cellFrame(row: 1, column: 1)
        let tableLinkClick1 = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: linkCellRect.minX + 20, y: linkCellRect.midY), clickCount: 1)
        let tableLinkClick2 = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: linkCellRect.minX + 20, y: linkCellRect.midY), clickCount: 2)
        tableCanvas.mouseDown(with: tableLinkClick1)
        tableCanvas.mouseDown(with: tableLinkClick2)
        #expect(h.openLinkCalls.count == 1)
        #expect(h.lastEntry == nil)

        let tagCellRect = tableCanvas.cellFrame(row: 2, column: 1)
        let tableTagClick1 = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: tagCellRect.minX + 20, y: tagCellRect.midY), clickCount: 1)
        let tableTagClick2 = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: tagCellRect.minX + 20, y: tagCellRect.midY), clickCount: 2)
        tableCanvas.mouseDown(with: tableTagClick1)
        tableCanvas.mouseDown(with: tableTagClick2)
        #expect(h.showTagCalls.count == 1)
        #expect(h.lastEntry == nil)

        await h.close()
    }

    // MARK: - A3.3：源码模式（document.sourceMode == true）兼容

    @Test func readingDoubleClickRespectsSourceModeForTableCodeBlockAndProseWithZeroJump() async throws {
        let prefix = (1...25).map { "源码模式前文第 \($0) 段内容。" }.joined(separator: "\n\n")
        let suffix = (1...25).map { "源码模式后文第 \($0) 段内容。" }.joined(separator: "\n\n")
        let source = """
        \(prefix)

        ```python
        def greet():
            return "hello"
        ```

        | 键 | 值 |
        | --- | --- |
        | alpha | 1 |
        | beta | 2 |

        \(suffix)
        """

        // 1. 源码模式下双击表格单元格：不激活格内编辑器，精准落到对应表格源行且零跳动
        do {
            let h = try TransitionHarness(source, sourceMode: true)
            try await h.startReading()
            let tableSrc = try sourceOffset("| 键 |", in: source)
            let tableDisp = h.readingCoordinator.displayPosition(source: tableSrc)
            h.scrollReading(to: max(0, h.readingCoordinator.rect(at: tableDisp).minY - 140))

            let tableCanvas = try #require(h.readingView.mediaViews.first(where: { !$0.isHidden && $0.tableCanvas != nil })?.tableCanvas)
            let cellRect = tableCanvas.cellFrame(row: 2, column: 1)
            let beforeOffset = tableCanvas.convert(cellRect, to: h.readingView).minY - h.readingView.visibleRect.minY
            let dbl = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: cellRect.midX, y: cellRect.midY), clickCount: 2)
            tableCanvas.mouseDown(with: dbl)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(editView.sourceMode)
            #expect(!editView.tableEditor.isActive, "源码模式下绝不激活表格原位编辑器")
            let expectedBetaRow = try sourceOffset("| beta | 2 |", in: source)
            #expect(editView.selectedRange().location == expectedBetaRow)
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: expectedBetaRow))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "源码模式表格漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 2. 源码模式下双击代码块：不折叠围栏，精准落点且零跳动
        do {
            let h = try TransitionHarness(source, sourceMode: true)
            try await h.startReading()
            let codeSrc = try sourceOffset("return \"hello\"", in: source)
            let codeDisp = h.readingCoordinator.displayPosition(source: codeSrc)
            let lineRect = try #require(h.readingView.characterLineRect(at: codeDisp, ensureLayout: true))
            h.scrollReading(to: max(0, lineRect.minY - 160))
            let beforeOffset = try #require(h.readingView.viewportOffsetForCharacter(at: codeDisp))

            let hit = try h.centerPointInReadingView(forDisplaySubstring: "hello")
            let dbl = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: dbl)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(editView.sourceMode)
            #expect(editView.collapsedTypography.isEmpty)
            let caret = editView.selectedRange().location
            let expectedHello = try sourceOffset("hello", in: source)
            #expect(caret >= expectedHello && caret <= expectedHello + 5)
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: caret))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "源码模式代码块漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }

        // 3. 源码模式下双击正文：精准落点且零跳动
        do {
            let h = try TransitionHarness(source, sourceMode: true)
            try await h.startReading()
            let proseNeedle = "源码模式前文第 20 段内容"
            let proseSrc = try sourceOffset(proseNeedle, in: source)
            let proseDisp = h.readingCoordinator.displayPosition(source: proseSrc)
            let lineRect = try #require(h.readingView.characterLineRect(at: proseDisp, ensureLayout: true))
            h.scrollReading(to: max(0, lineRect.minY - 170))
            let beforeOffset = try #require(h.readingView.viewportOffsetForCharacter(at: proseDisp))

            let hit = try h.centerPointInReadingView(forDisplaySubstring: "第 20 段")
            let dbl = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            h.readingView.mouseDown(with: dbl)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(editView.sourceMode)
            let caret = editView.selectedRange().location
            let expected = try sourceOffset("第 20 段", in: source)
            #expect(caret >= expected && caret <= expected + ("第 20 段" as NSString).length)
            let afterOffset = try #require(editView.viewportOffsetForCharacter(at: caret))
            #expect(abs(afterOffset - beforeOffset) <= 2.0, "源码模式正文漂移过大: before=\(beforeOffset) after=\(afterOffset)")
            await h.close()
        }
    }

    // MARK: - A3.4：边界安全（过时修订、快速连点、只读表格降级、teardown 零循环引用）

    @Test func boundarySafetyStaleRevisionRapidDoubleClickReadOnlyTableAndTeardown() async throws {
        let source = """
        第一段文字

        | A | B |
        | --- | --- |
        | 1 | 2 |
        """

        // 1. 过时阅读模型（model.revision != document.revision）与 pending 保护
        do {
            let h = try TransitionHarness(source)
            try await h.startReading(autoSwitchWorkspace: false)
            h.document.revision += 1
            let hit = try h.centerPointInReadingView(forDisplaySubstring: "第一段")
            let dbl = try h.mouseEvent(in: h.readingView, localPoint: hit.point, clickCount: 2)
            #expect(!h.readingCoordinator.handleDoubleClick(dbl))
            #expect(h.lastEntry == nil, "异步过时阅读模型不得触发切编辑")
            #expect(h.document.reading)
            await h.close()
        }

        // 2. 快速双击连点与只读文档表格降级
        do {
            let h = try TransitionHarness(source)
            h.document.readOnlyReason = "read_only"
            try await h.startReading()
            let tableCanvas = try #require(h.readingView.mediaViews.first(where: { $0.tableCanvas != nil })?.tableCanvas)
            let cellRect = tableCanvas.cellFrame(row: 1, column: 1)
            let dbl1 = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: cellRect.midX, y: cellRect.midY), clickCount: 2)
            let dbl2 = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: cellRect.midX, y: cellRect.midY), clickCount: 2)
            tableCanvas.mouseDown(with: dbl1)
            tableCanvas.mouseDown(with: dbl2)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(!editView.isEditable)
            #expect(!editView.tableEditor.isActive, "只读文档下表格双击应安全降级，不激活格内编辑器")
            let expectedRow = try sourceOffset("| 1 | 2 |", in: source)
            #expect(editView.selectedRange().location == expectedRow)
            await h.close()
        }

        // 3. 窗口 teardown 零循环引用验证（Coordinator、MediaView、TableCanvas、DiagramView、MathBlockView、EmbeddedNoteView 全量释放）
        let teardownSource = """
        第一段文字

        | A | B |
        | --- | --- |
        | 1 | 2 |

        $$
        x + y = z
        $$

        ```mermaid
        flowchart LR
            P --> Q
        ```

        ![[sub]]
        """
        weak var weakReadingCoordinator: ReadingText.Coordinator?
        weak var weakEditingCoordinator: NoteText.EditorCoordinator?
        weak var weakTableMedia: MediaView?
        weak var weakTableCanvas: TableCanvas?
        weak var weakDiagramView: DiagramView?
        weak var weakMathView: MathBlockView?
        weak var weakEmbedCard: EmbeddedNoteView?
        var tornReadingView: DiagramTextView?
        var tornEditingView: DiagramTextView?
        do {
            let h = try TransitionHarness(teardownSource, extraFiles: ["sub.md": "子文档正文\n"])
            try await h.startReading()
            for _ in 0..<200 {
                h.layoutReading()
                if h.readingView.inspectionEmbeddedCards.first?.inspectionKind == "note" { break }
                try await Task.sleep(for: .milliseconds(10))
            }
            weakReadingCoordinator = h.readingCoordinator
            weakTableMedia = h.readingView.mediaViews.first(where: { $0.tableCanvas != nil })
            weakTableCanvas = weakTableMedia?.tableCanvas
            weakDiagramView = h.readingView.diagramViews.values.first
            weakMathView = h.readingView.mathViews.first
            weakEmbedCard = h.readingView.inspectionEmbeddedCards.first
            #expect(weakTableMedia != nil)
            #expect(weakTableCanvas != nil)
            #expect(weakDiagramView != nil)
            #expect(weakMathView != nil)
            #expect(weakEmbedCard != nil)

            let tableCanvas = try #require(weakTableCanvas)
            let cellRect = tableCanvas.cellFrame(row: 1, column: 0)
            let dbl = try h.mouseEvent(in: tableCanvas, localPoint: CGPoint(x: cellRect.midX, y: cellRect.midY), clickCount: 2)
            tableCanvas.mouseDown(with: dbl)
            let editView = try await h.mountEditingAndWaitSettled()
            weakEditingCoordinator = h.editingCoordinator
            tornReadingView = h.readingView
            tornEditingView = editView
            await h.close()
        }
        // 验证 DiagramTextView 拆卸后清空全部 M18 回调与协调器引用，无循环强引用
        #expect(tornReadingView?.onReadingDiagramDoubleClick == nil)
        #expect(tornReadingView?.onEmbeddedDoubleClick == nil)
        #expect(tornReadingView?.embeddedHitsInteractiveElement == nil)
        #expect(tornReadingView?.readingCoordinator == nil)
        #expect(tornEditingView?.editingCoordinator == nil)
        tornReadingView = nil
        tornEditingView = nil
        for _ in 0..<5 {
            await withCheckedContinuation { continuation in
                DispatchQueue.main.async { continuation.resume() }
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(weakReadingCoordinator == nil)
        #expect(weakEditingCoordinator == nil)
        #expect(weakTableMedia == nil)
        #expect(weakTableCanvas == nil)
        #expect(weakDiagramView == nil)
        #expect(weakMathView == nil)
        #expect(weakEmbedCard == nil)
    }
}
