import AppKit
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M18bTests {
    // MARK: - 夹具与几何辅助

    @MainActor
    private final class Harness {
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
        let knowledgeHandle: VaultHandle

        init(
            _ source: String,
            path: String = "note.md",
            windowSize: NSSize = NSSize(width: 900, height: 700)
        ) throws {
            _ = NSApplication.shared
            rootDir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m18b-\(UUID().uuidString)")
            vault = rootDir.appendingPathComponent("vault")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            let fileURL = vault.appendingPathComponent(path)
            try source.write(to: fileURL, atomically: true, encoding: .utf8)

            self.path = path
            core = try WorkspaceCore.inDirectories(
                config: rootDir.appendingPathComponent("config").path,
                cache: rootDir.appendingPathComponent("cache").path
            )
            knowledgeHandle = try core.openVault(path: vault.path)
            knowledgeHandle.updateSearchIndex(upserted: [path], removed: [])
            let session = try core.openDocument(vault: vault.path, path: path)
            let io = DocumentIO(session: session, url: fileURL)
            let initial = try session.initial()
            document = NoteDocument(io: io, initial: initial)
            document.reading = true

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
                knowledgeHandle: knowledgeHandle
            )
            readingCoordinator.update(input)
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

        func layoutReading() {
            window.layoutIfNeeded()
            scroll.layoutSubtreeIfNeeded()
            readingView.layoutSubtreeIfNeeded()
            readingView.displayIfNeeded()
        }

        func fragment(at offset: Int) throws -> NoteLayoutFragment {
            let manager = try #require(readingView.textLayoutManager)
            let content = try #require(manager.textContentManager)
            manager.ensureLayout(for: content.documentRange)
            let location = try #require(content.location(content.documentRange.location, offsetBy: offset))
            let frag = try #require(manager.textLayoutFragment(for: location) as? NoteLayoutFragment)
            readingView.configure(frag, at: offset)
            return frag
        }

        func cardRect(for fragment: NoteLayoutFragment) -> CGRect {
            let bounds = fragment.codeBlockCardHorizontalBounds()
            let topGap = fragment.codeBlockHead ? fragment.codeBlockTopGap : 0
            return CGRect(
                x: readingView.textContainerInset.width + bounds.minX,
                y: readingView.textContainerInset.height + fragment.layoutFragmentFrame.minY + topGap,
                width: max(0, bounds.maxX - bounds.minX),
                height: max(0, fragment.layoutFragmentFrame.height - topGap)
            )
        }

        func doubleClick(at viewPoint: CGPoint) throws -> Bool {
            let winPoint = readingView.convert(viewPoint, to: nil)
            let event = try #require(NSEvent.mouseEvent(
                with: .leftMouseDown,
                location: winPoint,
                modifierFlags: [],
                timestamp: 0,
                windowNumber: window.windowNumber,
                context: nil,
                eventNumber: 0,
                clickCount: 2,
                pressure: 1
            ))
            return readingCoordinator.handleDoubleClick(event)
        }

        @discardableResult
        func mountEditingAndWaitSettled() async throws -> DiagramTextView {
            for _ in 0..<500 where document.reading {
                try await Task.sleep(for: .milliseconds(10))
            }
            try #require(!document.reading)
            let size = window.contentView?.bounds.size ?? NSSize(width: 900, height: 700)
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
                knowledgeHandle: knowledgeHandle
            )
            coordinator.update(input)

            for _ in 0..<600 {
                window.layoutIfNeeded()
                editScroll.layoutSubtreeIfNeeded()
                editView.layoutSubtreeIfNeeded()
                editView.displayIfNeeded()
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
            Issue.record("等待编辑态就绪超时")
            return editView
        }

        func close() {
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

    private func location(of needle: String, in text: String) throws -> Int {
        let range = (text as NSString).range(of: needle)
        try #require(range.location != NSNotFound, "缺少片段: \(needle)")
        return range.location
    }

    // MARK: - A3.1 列表内围栏代码块（松散/紧贴/嵌套）

    @Test func listFencedCodeBlocksRenderUniformCardsAndCopyCleanBody() async throws {
        let source = """
        - Loose parent

          ```python
          def foo():
              return 1
          ```

        - Tight parent
          ```rust
          let a = 1;
          let b = 2;
          ```

        - Outer
          - Nested child
            ```ts
            const n = 42;
            const m = n + 1;
            ```
        """
        let h = try Harness(source)
        defer { h.close() }
        try await h.startReading()

        let displayed = h.readingView.string
        #expect(!displayed.contains("```"))

        let cases: [(firstLine: String, secondLine: String, language: String, expectedCopy: String)] = [
            ("def foo():", "return 1", "python", "  def foo():\n      return 1"),
            ("let a = 1;", "let b = 2;", "rust", "  let a = 1;\n  let b = 2;"),
            ("const n = 42;", "const m = n + 1;", "ts", "    const n = 42;\n    const m = n + 1;"),
        ]

        let maxRight = h.readingView.textContainerInset.width + h.readingView.layoutContentWidth + 10.5
        for item in cases {
            let firstLoc = try location(of: item.firstLine, in: displayed)
            let secondLoc = try location(of: item.secondLine, in: displayed)
            let firstLineStart = (displayed as NSString).lineRange(for: NSRange(location: firstLoc, length: 0)).location
            let secondLineStart = (displayed as NSString).lineRange(for: NSRange(location: secondLoc, length: 0)).location

            let headFrag = try h.fragment(at: firstLineStart)
            let tailFrag = try h.fragment(at: secondLineStart)

            #expect(headFrag.codeBlockCardStyle, "\(item.language) 首行应启用卡片样式")
            #expect(headFrag.codeBlockHead, "\(item.language) 首行应为 codeBlockHead")
            #expect(headFrag.codeBlockLanguage == item.language)
            #expect(tailFrag.codeBlockCardStyle, "\(item.language) 末行应启用卡片样式")
            #expect(tailFrag.codeBlockTail, "\(item.language) 末行应为 codeBlockTail")

            let headCard = h.cardRect(for: headFrag)
            let tailCard = h.cardRect(for: tailFrag)
            #expect(abs(headCard.minX - tailCard.minX) <= 0.5, "\(item.language) 首末行左沿不得错位")
            #expect(abs(headCard.maxX - tailCard.maxX) <= 0.5, "\(item.language) 首末行右沿不得错位")
            #expect(headCard.maxX <= maxRight)

            let descriptor = try #require(h.readingCoordinator.styling.codeBlock(containing: firstLineStart))
            let button = try #require(h.readingView.codeCopyButtons[descriptor.bodyRange.location])
            #expect(!button.isHidden)
            #expect(button.frame.minX >= headCard.minX && button.frame.maxX <= headCard.maxX,
                    "\(item.language) 复制按钮必须在卡片右上角内侧: btn=\(button.frame) card=\(headCard)")
            #expect(button.frame.minY >= headCard.minY && button.frame.maxY <= headCard.minY + headFrag.codeBlockHeaderHeight + 1)

            button.onCopy?()
            let copied = NSPasteboard.general.string(forType: .string)
            #expect(copied == item.expectedCopy)
        }
    }

    // MARK: - A3.2 引用与 Callout 内围栏代码块

    @Test func quoteAndCalloutFencedCodeBlocksKeepBarsAndHideClosingFence() async throws {
        let source = """
        > Quote intro
        >
        > ```json
        > {"a": 1}
        > ```

        > [!note] Shell Example
        > ```sh
        > echo "hello"
        >
        > echo "world"
        > ```
        """
        let h = try Harness(source)
        defer { h.close() }
        try await h.startReading()

        let displayed = h.readingView.string
        #expect(!displayed.contains("```"), "阅读显示文本不得包含闭围栏: \(displayed)")

        let columnRight = h.readingView.textContainerInset.width + h.readingView.layoutContentWidth

        // 1. 引用内 JSON 代码块
        let jsonLoc = try location(of: "{\"a\": 1}", in: displayed)
        let jsonFrag = try h.fragment(at: jsonLoc)
        let jsonMask = SourceStyleMask(rawValue: jsonFrag.sourceMask)
        #expect(jsonMask.contains(.quote))
        #expect(jsonMask.contains(.codeBlock))
        #expect(jsonFrag.codeBlockCardStyle && jsonFrag.codeBlockHead && jsonFrag.codeBlockTail)
        #expect(jsonFrag.codeBlockLanguage == "json")
        let jsonCard = h.cardRect(for: jsonFrag)
        #expect(jsonCard.minX > h.readingView.textContainerInset.width + NoteLayoutFragment.quoteBarWidth,
                "引用内代码卡片左沿必须避开 3 pt 竖条")
        #expect(jsonCard.maxX <= columnRight + 0.5, "引用内代码卡片右沿不得溢出正文列")
        let jsonDesc = try #require(h.readingCoordinator.styling.codeBlock(containing: jsonLoc))
        let jsonBtn = try #require(h.readingView.codeCopyButtons[jsonDesc.bodyRange.location])
        #expect(!jsonBtn.isHidden)
        #expect(jsonBtn.frame.maxX <= jsonCard.maxX && jsonBtn.frame.minX >= jsonCard.minX)
        jsonBtn.onCopy?()
        let jsonCopied = NSPasteboard.general.string(forType: .string) ?? ""
        #expect(jsonCopied == "{\"a\": 1}")
        #expect(!jsonCopied.contains("```"))

        // 2. Callout 内 Shell 代码块（含内部空引用行）
        let sh1Loc = try location(of: "echo \"hello\"", in: displayed)
        let sh2Loc = try location(of: "echo \"world\"", in: displayed)
        let sh1Frag = try h.fragment(at: sh1Loc)
        let sh2Frag = try h.fragment(at: sh2Loc)
        #expect(SourceStyleMask(rawValue: sh1Frag.sourceMask).contains(.callout))
        #expect(SourceStyleMask(rawValue: sh2Frag.sourceMask).contains(.callout))
        #expect(sh1Frag.codeBlockCardStyle && sh1Frag.codeBlockHead)
        #expect(sh2Frag.codeBlockCardStyle && sh2Frag.codeBlockTail)
        #expect(sh1Frag.codeBlockLanguage == "sh")
        let shCard = h.cardRect(for: sh1Frag)
        #expect(shCard.minX > h.readingView.textContainerInset.width + NoteLayoutFragment.quoteBarWidth)
        #expect(shCard.maxX <= columnRight + 0.5)
        let shDesc = try #require(h.readingCoordinator.styling.codeBlock(containing: sh1Loc))
        let shBtn = try #require(h.readingView.codeCopyButtons[shDesc.bodyRange.location])
        #expect(!shBtn.isHidden && shBtn.frame.maxX <= shCard.maxX)
        shBtn.onCopy?()
        let shCopied = NSPasteboard.general.string(forType: .string) ?? ""
        #expect(shCopied == "echo \"hello\"\n\necho \"world\"")
        #expect(!shCopied.contains("```"))
    }

    // MARK: - A3.3 空围栏代码块（有语言与无语言）

    @Test func emptyFencedCodeBlocksRenderCardsCopyEmptyAndDoubleClickToBody() async throws {
        let source = """
        Intro line

        ```rust
        ```

        ```
        ```

        Outro line
        """
        let h = try Harness(source)
        defer { h.close() }
        try await h.startReading()

        let descriptors = h.readingCoordinator.styling.codeBlocks
        try #require(descriptors.count == 2, "应生成 2 个空围栏代码块描述符，实际 \(descriptors.count)")

        let rustDesc = descriptors[0]
        let plainDesc = descriptors[1]
        #expect(rustDesc.isFenced && rustDesc.isEmptyPlaceholder && rustDesc.language == "rust")
        #expect(plainDesc.isFenced && plainDesc.isEmptyPlaceholder && plainDesc.language == nil)

        for (desc, expectedLang) in [(rustDesc, Optional("rust")), (plainDesc, Optional<String>.none)] {
            let frag = try h.fragment(at: desc.bodyRange.location)
            #expect(frag.codeBlockCardStyle && frag.codeBlockHead && frag.codeBlockTail)
            #expect(frag.codeBlockLanguage == expectedLang)
            let card = h.cardRect(for: frag)
            let button = try #require(h.readingView.codeCopyButtons[desc.bodyRange.location])
            #expect(!button.isHidden)
            #expect(button.frame.minX >= card.minX && button.frame.maxX <= card.maxX)

            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString("sentinel", forType: .string)
            button.onCopy?()
            #expect(NSPasteboard.general.string(forType: .string) == "")
        }

        // 双击有语言的空围栏代码块卡片：零跳动切入编辑态，精准落在开围栏后正文起点。
        let rustFrag = try h.fragment(at: rustDesc.bodyRange.location)
        let rustCard = h.cardRect(for: rustFrag)
        let clickPoint = CGPoint(x: rustCard.minX + 24, y: rustCard.midY)
        let handled = try h.doubleClick(at: clickPoint)
        #expect(handled)
        let entry = try #require(h.lastEntry)
        let expectedBodyStart = try location(of: "```rust\n", in: source) + "```rust\n".utf16.count
        #expect(entry.start == expectedBodyStart)
        #expect(entry.viewportOffset != nil)

        let editView = try await h.mountEditingAndWaitSettled()
        #expect(editView.selectedRange().location == expectedBodyStart)
    }

    // MARK: - A3.4 无空行紧邻的两个围栏代码块

    @Test func adjacentFencedCodeBlocksHaveBreathingGapWithoutBorderCollision() async throws {
        let source = """
        Regular intro

        ```js
        const standalone = 0;
        ```

        ```js
        const a = 1;
        ```
        ```js
        const b = 2;
        ```
        """
        let h = try Harness(source)
        defer { h.close() }
        try await h.startReading()

        let displayed = h.readingView.string
        let standaloneLoc = try location(of: "const standalone = 0;", in: displayed)
        let aLoc = try location(of: "const a = 1;", in: displayed)
        let bLoc = try location(of: "const b = 2;", in: displayed)

        let standaloneFrag = try h.fragment(at: standaloneLoc)
        let aFrag = try h.fragment(at: aLoc)
        let bFrag = try h.fragment(at: bLoc)

        #expect(standaloneFrag.codeBlockTopGap == 0)
        #expect(aFrag.codeBlockTopGap == 0)
        #expect(bFrag.codeBlockTopGap >= 6, "紧邻后块必须带有呼吸间距")
        #expect(bFrag.topMargin > standaloneFrag.topMargin)

        let aCard = h.cardRect(for: aFrag)
        let bCard = h.cardRect(for: bFrag)
        #expect(bCard.minY - aCard.maxY >= bFrag.codeBlockTopGap - 0.5,
                "前后卡片外框不得零间距粘连: a=\(aCard) b=\(bCard)")
    }

    // MARK: - A3.5 4 空格缩进代码块首行与后续行等宽对齐

    @Test func indentedCodeBlockFirstLineLeadingSpacesUseMonospaceFont() async throws {
        let source = """
        Paragraph

            indented line 1
            indented line 2
        """
        let h = try Harness(source)
        defer { h.close() }
        try await h.startReading()

        let displayed = h.readingView.string
        let line1Start = try location(of: "    indented line 1", in: displayed)
        let line2Start = try location(of: "    indented line 2", in: displayed)
        let storage = try #require(h.readingView.diagramStorage)

        for (label, lineStart) in [("line1", line1Start), ("line2", line2Start)] {
            let lineRange = (displayed as NSString).lineRange(for: NSRange(location: lineStart, length: 0))
            let para = try #require(storage.textContentStorage(storage, textParagraphWith: lineRange)).attributedString
            for i in 0..<4 {
                let font = try #require(para.attribute(.font, at: i, effectiveRange: nil) as? NSFont)
                #expect(font.isFixedPitch, "\(label) 第 \(i) 个前导空格必须使用等宽字体，实际 \(font.fontName)")
                let mask = SourceStyleMask(rawValue: h.readingCoordinator.styling.mask(at: lineStart + i))
                #expect(mask.contains(.codeBlock), "\(label) 第 \(i) 个前导空格缺少 .codeBlock 掩码")
            }
        }
    }

    // MARK: - A3.6 同列表内多个代码块双击路由不串界

    @Test func multipleFencedCodeBlocksInSameListRouteDoubleClicksIndependently() async throws {
        let source = """
        - First item
          ```swift
          let alpha = 100
          ```
        - Second item
          ```swift
          let beta = 200
          ```
        """
        let alphaSourceStart = try location(of: "  let alpha = 100", in: source)
        let alphaSourceEnd = alphaSourceStart + "  let alpha = 100\n".utf16.count
        let betaSourceStart = try location(of: "  let beta = 200", in: source)
        let betaSourceEnd = betaSourceStart + "  let beta = 200\n".utf16.count

        // 1. 双击第 1 个代码块
        do {
            let h = try Harness(source)
            defer { h.close() }
            try await h.startReading()

            let displayed = h.readingView.string
            let alphaDisp = try location(of: "let alpha = 100", in: displayed)
            let alphaRect = h.readingCoordinator.rect(at: alphaDisp)
            let headerHeight = MacTypography.codeBlockHeaderHeight(fontSize: h.readingView.bodyFontSize)
            let bodyClick = CGPoint(x: alphaRect.minX + 32, y: alphaRect.minY + headerHeight + 12)
            #expect(try h.doubleClick(at: bodyClick))
            let entry = try #require(h.lastEntry)
            #expect(entry.start >= alphaSourceStart && entry.start < alphaSourceEnd,
                    "第 1 个代码块落点串界: actual=\(entry.start) expected=\(alphaSourceStart)..<\(alphaSourceEnd)")
            #expect(entry.viewportOffset != nil)
        }

        // 2. 双击第 2 个代码块
        do {
            let h = try Harness(source)
            defer { h.close() }
            try await h.startReading()

            let displayed = h.readingView.string
            let betaDisp = try location(of: "let beta = 200", in: displayed)
            let betaRect = h.readingCoordinator.rect(at: betaDisp)
            let headerHeight = MacTypography.codeBlockHeaderHeight(fontSize: h.readingView.bodyFontSize)
            let bodyClick = CGPoint(x: betaRect.minX + 32, y: betaRect.minY + headerHeight + 12)
            #expect(try h.doubleClick(at: bodyClick))
            let entry = try #require(h.lastEntry)
            #expect(entry.start >= betaSourceStart && entry.start < betaSourceEnd,
                    "第 2 个代码块落点串界: actual=\(entry.start) expected=\(betaSourceStart)..<\(betaSourceEnd)")
            #expect(entry.viewportOffset != nil)

            let editView = try await h.mountEditingAndWaitSettled()
            #expect(editView.selectedRange().location == entry.start)
        }
    }

    // MARK: - 补充：容器内空围栏代码块与编辑态紧邻块双态一致

    @Test func emptyCodeBlocksInsideContainersAndEditingAdjacentGapParity() async throws {
        let containerSource = """
        - Item with empty fence
          ```python
          ```

        > [!tip] Empty in Callout
        > ```sh
        > ```
        """
        let h = try Harness(containerSource)
        defer { h.close() }
        try await h.startReading()

        let descriptors = h.readingCoordinator.styling.codeBlocks
        try #require(descriptors.count == 2)
        #expect(descriptors[0].isEmptyPlaceholder && descriptors[0].language == "python")
        #expect(descriptors[1].isEmptyPlaceholder && descriptors[1].language == "sh")

        let calloutFrag = try h.fragment(at: descriptors[1].bodyRange.location)
        #expect(SourceStyleMask(rawValue: calloutFrag.sourceMask).contains(.callout))
        #expect(calloutFrag.codeBlockCardStyle && calloutFrag.codeBlockHead && calloutFrag.codeBlockTail)
        let columnRight = h.readingView.textContainerInset.width + h.readingView.layoutContentWidth
        let calloutCard = h.cardRect(for: calloutFrag)
        #expect(calloutCard.maxX <= columnRight + 0.5)

        // 验证编辑态 Live Preview 下无空行紧邻两个顶层围栏代码块同样带有呼吸间距且双态一致。
        let adjacentSource = """
        ```js
        const a = 1;
        ```
        ```js
        const b = 2;
        ```

        Parking
        """
        let editing = try EditingTests.Fixture(adjacentSource)
        try await editing.ready()
        for _ in 0..<500 {
            if !editing.coordinator.styling.pending {
                editing.layoutHost()
                break
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        let parking = try location(of: "Parking", in: adjacentSource)
        editing.view.setSelectedRange(NSRange(location: parking, length: 0))
        editing.layoutHost()
        let bEditLoc = try location(of: "const b = 2;", in: adjacentSource)
        let manager = try #require(editing.view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        manager.ensureLayout(for: content.documentRange)
        let loc = try #require(content.location(content.documentRange.location, offsetBy: bEditLoc))
        let bEditFrag = try #require(manager.textLayoutFragment(for: loc) as? NoteLayoutFragment)
        editing.view.configure(bEditFrag, at: bEditLoc)
        #expect(bEditFrag.codeBlockCardStyle && bEditFrag.codeBlockHead)
        #expect(bEditFrag.codeBlockTopGap == MacTypography.codeBlockAdjacentGap(fontSize: 15))
        await editing.close()
    }
}
