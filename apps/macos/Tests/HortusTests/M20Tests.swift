import AppKit
import HortusApple
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M20Tests {
    // MARK: - 真实双态夹具（复用 ReadingText + NoteText 完整管线）

    @MainActor
    private final class PlainTextHarness {
        let rootDir: URL
        let vault: URL
        let path: String
        let core: WorkspaceCore
        let context: VaultContext
        let application: ApplicationWorkspace
        let workspace: Workspace
        let document: NoteDocument
        let service = DiagramService()
        let window: NSWindow
        let readingScroll: DiagramScrollView
        let readingView: DiagramTextView
        let readingCoordinator = ReadingText.Coordinator()
        var editingScroll: DiagramScrollView?
        var editingView: DiagramTextView?
        var editingCoordinator: NoteText.EditorCoordinator?

        init(
            _ source: String,
            path: String,
            extraFiles: [String: String] = [:],
            windowSize: NSSize = NSSize(width: 960, height: 640)
        ) async throws {
            _ = NSApplication.shared
            rootDir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m20-\(UUID().uuidString)")
            vault = rootDir.appendingPathComponent("vault")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            for (rel, body) in extraFiles {
                let target = vault.appendingPathComponent(rel)
                try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
                try body.write(to: target, atomically: true, encoding: .utf8)
            }
            let fileURL = vault.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try source.write(to: fileURL, atomically: true, encoding: .utf8)

            self.path = path
            core = try WorkspaceCore.inDirectories(
                config: rootDir.appendingPathComponent("config").path,
                cache: rootDir.appendingPathComponent("cache").path
            )
            application = ApplicationWorkspace()
            application.core = core
            let record = application.initial
            application.configure(record)
            context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            workspace = record.workspace
            await workspace.attach(context, state: nil)

            let deadline = ContinuousClock.now + .seconds(5)
            while context.searchIndexReadyMilliseconds == nil, ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(10))
            }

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
            readingScroll = DiagramScrollView(frame: NSRect(origin: .zero, size: windowSize))
            readingScroll.drawsBackground = false
            readingScroll.hasVerticalScroller = true
            readingScroll.autohidesScrollers = true
            readingScroll.contentView.postsBoundsChangedNotifications = true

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
            readingScroll.documentView = readingView
            readingCoordinator.view = readingView
            readingView.readingCoordinator = readingCoordinator
            window.contentView = readingScroll
            window.layoutIfNeeded()
        }

        func startReading() async throws {
            let input = ReadingText(
                document: document,
                path: path,
                vault: vault.path,
                fontSize: 15,
                service: service,
                core: core,
                openSource: { [weak self] start, length in
                    guard let self else { return }
                    self.workspace.switchToEditing(document: self.document, anchor: start, selectionLength: length)
                },
                openSourceEntry: { [weak self] start, length, viewportOffset, entryTarget in
                    guard let self else { return }
                    self.workspace.switchToEditing(
                        document: self.document,
                        anchor: start,
                        selectionLength: length,
                        viewportOffset: viewportOffset,
                        entryTarget: entryTarget
                    )
                },
                remember: { _, _ in },
                knowledgeHandle: context.handle
            )
            readingCoordinator.update(input)
            for _ in 0..<400 {
                window.layoutIfNeeded()
                readingScroll.layoutSubtreeIfNeeded()
                readingView.layoutSubtreeIfNeeded()
                readingView.displayIfNeeded()
                if !readingCoordinator.pending
                    && readingCoordinator.model?.revision == document.revision
                    && readingView.hasSettledContentWidth
                    && !readingView.diagramPending {
                    return
                }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待阅读态就绪超时")
        }

        @discardableResult
        func mountEditing() async throws -> DiagramTextView {
            for _ in 0..<300 {
                if !document.reading { break }
                try await Task.sleep(for: .milliseconds(10))
            }
            let size = window.contentView?.bounds.size ?? NSSize(width: 960, height: 640)
            readingCoordinator.detach()

            let scroll = DiagramScrollView(frame: NSRect(origin: .zero, size: size))
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.contentView.postsBoundsChangedNotifications = true

            let view = DiagramTextView(diagramLayout: true)
            view.isReading = false
            view.isSelectable = true
            view.isRichText = false
            view.usesFindBar = true
            view.allowsUndo = true
            view.drawsBackground = false
            view.isVerticallyResizable = true
            view.isHorizontallyResizable = false
            view.textContainerInset = NSSize(width: 30, height: 24)
            view.textContainer?.lineFragmentPadding = 0
            view.textContainer?.widthTracksTextView = true
            view.autoresizingMask = [.width]
            view.frame = NSRect(origin: .zero, size: size)
            scroll.documentView = view

            let coordinator = NoteText.EditorCoordinator()
            coordinator.view = view
            view.editingCoordinator = coordinator

            editingScroll = scroll
            editingView = view
            editingCoordinator = coordinator
            window.contentView = scroll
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
                knowledgeHandle: context.handle
            )
            coordinator.update(input)

            for _ in 0..<400 {
                window.layoutIfNeeded()
                scroll.layoutSubtreeIfNeeded()
                view.layoutSubtreeIfNeeded()
                view.displayIfNeeded()
                if coordinator.styling.appliedRevision == document.revision
                    && !coordinator.hasPendingInitialAnchor
                    && !view.diagramPending {
                    return view
                }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待编辑态就绪超时")
            return view
        }

        func close() {
            editingCoordinator?.detach()
            readingCoordinator.detach()
            document.stopForShutdown()
            context.handle.close()
            window.orderOut(nil)
            try? FileManager.default.removeItem(at: rootDir)
        }
    }

    // MARK: - A3.1 文件树、FileKind 图标/无障碍与 ChangesModel.canOpenSelectedNote

    @Test func fileTreeScansSevenCompanionExtensionsExcludesCodeAndUpdatesChangesModel() async throws {
        _ = NSApplication.shared
        let temp = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m20-tree-\(UUID().uuidString)")
        let vault = temp.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: temp) }

        let supported = [
            "guide.md",
            "diagram.mmd",
            "notes.txt",
            "roadmap.yaml",
            "config.yml",
            "settings.toml",
            "data.json",
            "table.csv",
            "grid.tsv",
        ]
        let rejected = ["script.py", "main.rs", "app.log", ".env", ".DS_Store"]
        for name in supported + rejected {
            try "sample\n".write(to: vault.appendingPathComponent(name), atomically: true, encoding: .utf8)
        }

        let core = try WorkspaceCore.inDirectories(
            config: temp.appendingPathComponent("config").path,
            cache: temp.appendingPathComponent("cache").path
        )
        let application = ApplicationWorkspace()
        application.core = core
        let record = application.initial
        application.configure(record)
        let context = VaultContext(handle: try core.openVault(path: vault.path))
        application.contexts[context.root] = context
        await record.workspace.attach(context, state: nil)
        defer { context.handle.close() }

        let deadline = ContinuousClock.now + .seconds(5)
        while context.searchIndexReadyMilliseconds == nil, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }

        let workspace = record.workspace
        for name in supported {
            #expect(workspace.entries[name] != nil, "文件树应展示 \(name)")
        }
        for name in rejected {
            #expect(workspace.entries[name] == nil, "文件树应排除 \(name)")
        }

        // 图标与无障碍语义区分
        #expect(HortusFile.symbolName(forPath: "guide.md", isDirectory: false) == "doc.text")
        #expect(HortusFile.symbolName(forPath: "roadmap.yaml", isDirectory: false) == "curlybraces")
        #expect(HortusFile.symbolName(forPath: "settings.toml", isDirectory: false) == "curlybraces")
        #expect(HortusFile.symbolName(forPath: "data.json", isDirectory: false) == "curlybraces")
        #expect(HortusFile.symbolName(forPath: "notes.txt", isDirectory: false) == "doc.plaintext")
        #expect(HortusFile.symbolName(forPath: "table.csv", isDirectory: false) == "doc.plaintext")
        #expect(HortusFile.symbolName(forPath: "grid.tsv", isDirectory: false) == "doc.plaintext")
        #expect(HortusFile.symbolName(forPath: "docs", isDirectory: true) == "folder")

        // FileTree cell 实测图标与无障碍播报
        let coordinator = FileTree.Coordinator(workspace: workspace)
        let outline = DrawingOutlineView()
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.delegate = coordinator
        outline.dataSource = coordinator
        coordinator.update(outline, version: workspace.treeVersion, selected: nil, root: workspace.root)

        let yamlNode = try #require(coordinator.nodes["roadmap.yaml"])
        let yamlCell = try #require(coordinator.outlineView(outline, viewFor: column, item: yamlNode) as? NSTableCellView)
        #expect(yamlCell.textField?.stringValue == "roadmap.yaml")
        #expect(yamlCell.accessibilityLabel()?.contains(L10n.string("Text file")) == true)

        let mdNode = try #require(coordinator.nodes["guide.md"])
        let mdCell = try #require(coordinator.outlineView(outline, viewFor: column, item: mdNode) as? NSTableCellView)
        #expect(mdCell.accessibilityLabel()?.contains(L10n.string("Note")) == true)

        // ChangesModel.canOpenSelectedNote：支持 .yaml/.json/.txt，拒绝 .png/.py（即使 detail.text == true）
        let changes = workspace.changes
        func makeEntry(_ path: String, text: Bool) -> ReviewEntryInfo {
            let meta = ReviewMetadata(kind: "file", size: 12, mode: 0o644, modifiedMs: 1, link: nil)
            return ReviewEntryInfo(
                id: path, oldPath: path, newPath: path, change: "modified",
                before: meta, after: meta, text: text, contentIdentical: false,
                beforeDigest: "a", afterDigest: "b"
            )
        }
        let entries = [
            makeEntry("roadmap.yaml", text: true),
            makeEntry("data.json", text: true),
            makeEntry("notes.txt", text: true),
            makeEntry("image.png", text: false),
            makeEntry("script.py", text: true),
        ]
        changes.summary = SessionReviewSummary(
            sessionId: "s1", vault: vault.path, state: "ended", snapshotAtMs: 1,
            counts: ReviewCounts(added: 0, modified: 5, deleted: 0, renamed: 0, typeChanged: 0),
            elapsedMs: 1, entries: entries
        )

        for allowed in ["roadmap.yaml", "data.json", "notes.txt"] {
            changes.selectedEntryID = allowed
            changes.detail = nil
            #expect(changes.canOpenSelectedNote, "ChangesModel 应允许打开 \(allowed)")
        }
        for denied in ["image.png", "script.py"] {
            let entry = try #require(entries.first { $0.id == denied })
            changes.selectedEntryID = denied
            changes.detail = ReviewEntryDetail(
                entry: entry, text: entry.text, binary: !entry.text, large: false,
                contentIdentical: false, oldNoFinalNewline: false, newNoFinalNewline: false,
                lineEndingsChanged: false, hunks: []
            )
            #expect(!changes.canOpenSelectedNote, "ChangesModel 应拒绝打开 \(denied)")
        }

        // 错误提示本地化覆盖 vault.file_too_large
        let tooLargeMsg = L10n.macError(CoreError.Failure(kind: "vault.file_too_large"))
        #expect(tooLargeMsg != L10n.string("Operation failed"))
        #expect(tooLargeMsg.contains("4 MB"))
    }

    // MARK: - A3.2 双态等宽渲染、词法高亮与零 Markdown 误渲染

    @Test func dualModeMonospaceSyntaxHighlightingAndPlainTextPurity() async throws {
        let yamlSample = """
        # YAML comment must stay literal
        title: "**not bold** $x^2$ [[not-a-link]]"
        enabled: true
        retries: 3
        """
        let harness = try await PlainTextHarness(yamlSample, path: "roadmap.yaml")
        defer { harness.close() }
        try await harness.startReading()

        // 1. 阅读态：全文 1:1 保留（# / ** / $ / [[ 均未隐藏），等宽字体，存在词法高亮
        #expect(harness.readingView.string == yamlSample)
        #expect(!harness.readingCoordinator.styling.plainTextSpans.isEmpty)
        #expect(!harness.readingCoordinator.styling.plainTextDegraded)

        let readingStorage = try #require(harness.readingView.diagramStorage)
        let commentLineRange = (yamlSample as NSString).lineRange(for: NSRange(location: 0, length: 0))
        let readingCommentPara = try #require(readingStorage.textContentStorage(readingStorage, textParagraphWith: commentLineRange))
        let readingFont = try #require(readingCommentPara.attributedString.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect(readingFont.isFixedPitch)
        let readingCommentColor = readingCommentPara.attributedString.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        #expect(readingCommentColor == CodeSyntaxPalette.dynamicColor(for: .comment))

        // 验证 "**not bold**" 保持常规等宽字重，不被渲染为 Markdown 粗体
        let boldLoc = (yamlSample as NSString).range(of: "**not bold**").location
        let secondLineRange = (yamlSample as NSString).lineRange(for: NSRange(location: boldLoc, length: 0))
        let readingSecondPara = try #require(readingStorage.textContentStorage(readingStorage, textParagraphWith: secondLineRange))
        let boldFont = try #require(readingSecondPara.attributedString.attribute(.font, at: boldLoc - secondLineRange.location, effectiveRange: nil) as? NSFont)
        #expect(!NSFontManager.shared.traits(of: boldFont).contains(.boldFontMask))
        #expect(boldFont.isFixedPitch)

        // 记录阅读态首行与末行高度，供与编辑态对比
        let readingFirstRect = try #require(harness.readingView.characterLineRect(at: 0, ensureLayout: true))
        let readingSecondRect = try #require(harness.readingView.characterLineRect(at: secondLineRange.location, ensureLayout: true))

        // 2. 切入编辑态：同样等宽词法高亮且双态行高/行距零漂移
        harness.document.reading = false
        let editView = try await harness.mountEditing()
        let editCoordinator = try #require(harness.editingCoordinator)
        #expect(editView.string == yamlSample)
        #expect(!editCoordinator.styling.plainTextSpans.isEmpty)
        #expect(!editCoordinator.styling.plainTextDegraded)

        let editStorage = try #require(editView.diagramStorage)
        let editCommentPara = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: commentLineRange))
        let editFont = try #require(editCommentPara.attributedString.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect(editFont.isFixedPitch)
        #expect(editFont.pointSize == readingFont.pointSize)
        let editCommentColor = editCommentPara.attributedString.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        #expect(editCommentColor == CodeSyntaxPalette.dynamicColor(for: .comment))

        let editFirstRect = try #require(editView.characterLineRect(at: 0, ensureLayout: true))
        let editSecondRect = try #require(editView.characterLineRect(at: secondLineRange.location, ensureLayout: true))
        #expect(abs(editFirstRect.height - readingFirstRect.height) <= 1.0)
        #expect(abs((editSecondRect.minY - editFirstRect.minY) - (readingSecondRect.minY - readingFirstRect.minY)) <= 1.0)

        // 3. TOML / JSON 产出有效词法高亮，TXT / CSV / TSV 保持纯净等宽正文色
        let tomlResult = PlainTextStyling.highlight(text: "[agent]\nname = \"hortus\"\nport = 8080\n", path: "config.toml")
        #expect(!tomlResult.spans.isEmpty && !tomlResult.degraded)
        let jsonResult = PlainTextStyling.highlight(text: "{\"name\": \"hortus\", \"count\": 42, \"ok\": true}\n", path: "data.json")
        #expect(!jsonResult.spans.isEmpty && !jsonResult.degraded)

        for plainName in ["notes.txt", "table.csv", "grid.tsv"] {
            let plainResult = PlainTextStyling.highlight(text: "# Heading\nname,value\n**bold**,[[link]]\n", path: plainName)
            #expect(plainResult.spans.isEmpty, "\(plainName) 不应猜测词法高亮")
            #expect(!plainResult.degraded)
        }
    }

    // MARK: - A3.3 性能降级护栏（> 128 KiB 与单行 > 16 KiB 压缩 JSON）

    @Test func highlightGuardrailDegradesGracefullyForLargeAndLongSingleLinePlainText() async throws {
        // 1. 超过 128 KiB 的 YAML 文件自动降级纯色等宽
        let bigYaml = String(repeating: "key: \"value\"\n", count: 11_000) // ~143 KiB
        #expect(bigYaml.utf8.count > PlainTextStyling.maxHighlightLength)
        let bigStart = ContinuousClock.now
        let bigRes = PlainTextStyling.highlight(text: bigYaml, path: "big.yaml")
        let bigElapsed = ContinuousClock.now - bigStart
        #expect(bigRes.degraded)
        #expect(bigRes.spans.isEmpty)
        #expect(bigElapsed < .milliseconds(50))

        // 2. 含单行 > 16 KiB 的压缩单行 JSON 自动降级纯色等宽，在真实双态视图中渲染零卡顿
        let minifiedJson = "{\"items\":[" + Array(repeating: "{\"k\":1}", count: 2500).joined(separator: ",") + "]}"
        #expect(minifiedJson.utf8.count > PlainTextStyling.maxHighlightLineLength)
        #expect(minifiedJson.utf8.count < PlainTextStyling.maxHighlightLength)
        let lineRes = PlainTextStyling.highlight(text: minifiedJson, path: "minified.json")
        #expect(lineRes.degraded)
        #expect(lineRes.spans.isEmpty)

        let harness = try await PlainTextHarness(minifiedJson, path: "minified.json")
        defer { harness.close() }
        try await harness.startReading()
        #expect(harness.readingCoordinator.styling.plainTextDegraded)
        #expect(harness.readingCoordinator.styling.plainTextSpans.isEmpty)
        let readingStorage = try #require(harness.readingView.diagramStorage)
        let firstPara = try #require(readingStorage.textContentStorage(readingStorage, textParagraphWith: NSRange(location: 0, length: min(64, minifiedJson.utf16.count))))
        let color = firstPara.attributedString.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        #expect(color == CodeSyntaxPalette.dynamicBaseTextColor)
    }

    // MARK: - A3.4 交互与 Markdown 豁免（⌘E/双击零跳动、编辑/保存/Undo/重载、源码模式/大纲/补全/列表/新建/重命名）

    @Test func plainTextInteractionsExemptionsCreateAndRenameWorkEndToEnd() async throws {
        var lines: [String] = ["# Top comment", "version: 1"]
        for i in 1...80 {
            lines.append("item_\(i): \"value_\(i)\"")
        }
        lines.append("- plain dash line")
        lines.append("- [ ] not a markdown task")
        let yamlBody = lines.joined(separator: "\n") + "\n"

        let harness = try await PlainTextHarness(
            yamlBody,
            path: "roadmap.yaml",
            extraFiles: ["target.md": "# Target\n\nBody\n"]
        )
        defer { harness.close() }
        try await harness.startReading()

        // 1. 大纲为空、源码模式与对齐表格源码均豁免
        try await Task.sleep(for: .milliseconds(60))
        #expect(harness.document.headings.isEmpty)
        #expect(!harness.workspace.canToggleSourceMode)
        #expect(!harness.workspace.canAlignTableSource)
        await harness.workspace.toggleCurrentSourceMode()
        #expect(harness.document.reading)
        #expect(!harness.document.sourceMode)

        // 2. 双击中段正文带视口偏移零跳动切入编辑态
        let targetNeedle = "item_45: \"value_45\""
        let targetOffset = (yamlBody as NSString).range(of: targetNeedle).location
        let targetRectBefore = try #require(harness.readingView.characterLineRect(at: targetOffset, ensureLayout: true))
        let clip = harness.readingScroll.contentView
        let desiredScrollY = max(0, targetRectBefore.minY - 180)
        clip.scroll(to: CGPoint(x: 0, y: desiredScrollY))
        harness.readingScroll.reflectScrolledClipView(clip)
        harness.readingView.layoutSubtreeIfNeeded()

        let visibleBefore = try #require(harness.readingView.viewportOffsetForCharacter(at: targetOffset))
        let viewPoint = CGPoint(x: targetRectBefore.minX + 12, y: targetRectBefore.midY)
        let windowPoint = harness.readingView.convert(viewPoint, to: nil)
        let dblClick = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: windowPoint,
            modifierFlags: [],
            timestamp: 1.0,
            windowNumber: harness.window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 2,
            pressure: 1.0
        ))
        #expect(harness.readingCoordinator.handleDoubleClick(dblClick))

        let editView = try await harness.mountEditing()
        let editCoordinator = try #require(harness.editingCoordinator)
        #expect(!harness.document.reading)
        #expect(!harness.workspace.canToggleSourceMode)
        #expect(!harness.workspace.canAlignTableSource)
        editView.setSourceMode(true)
        #expect(!editView.sourceMode)

        let visibleAfter = try #require(editView.viewportOffsetForCharacter(at: targetOffset))
        #expect(abs(visibleAfter - visibleBefore) <= 2.0, "双击切编辑视口跳动超限：before=\(visibleBefore), after=\(visibleAfter)")

        // 3. 列表不自动续写、任务复选框不切换、`[[` 不弹双链补全
        harness.window.makeKeyAndOrderFront(nil)
        harness.window.makeFirstResponder(editView)

        let dashRange = (editView.string as NSString).range(of: "- plain dash line")
        let dashEnd = NSMaxRange(dashRange)
        editView.setSelectedRange(NSRange(location: dashEnd, length: 0))
        #expect(!editView.editorActions.newline(in: editView))

        let taskRange = (editView.string as NSString).range(of: "- [ ] not a markdown task")
        #expect(!editView.editorActions.toggleTask(in: editView, at: taskRange.location))

        editView.insertText("[[tar", replacementRange: NSRange(location: editView.string.utf16.count, length: 0))
        editView.linkCompletion.update(view: editView, handle: harness.context.handle, edited: true)
        try await Task.sleep(for: .milliseconds(80))
        #expect(!editView.linkCompletion.onScreen)
        #expect(editView.linkCompletion.results.isEmpty)

        // 4. 编辑、原生 Undo、保存与外部修改热重载均正常，且编辑态实时刷新词法高亮
        editView.undoManager?.undo()
        try await Task.sleep(for: .milliseconds(50))
        #expect(!editView.string.hasSuffix("[[tar"))

        editView.insertText("extra_key: 99\n", replacementRange: NSRange(location: editView.string.utf16.count, length: 0))
        let waitStyleDeadline = ContinuousClock.now + .seconds(3)
        while editCoordinator.styling.appliedRevision != harness.document.revision, ContinuousClock.now < waitStyleDeadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!editCoordinator.styling.plainTextSpans.isEmpty)
        await harness.document.saveNow()
        let savedOnDisk = try String(contentsOf: harness.vault.appendingPathComponent("roadmap.yaml"), encoding: .utf8)
        #expect(savedOnDisk.contains("extra_key: 99"))

        // 外部修改磁盘文件后 refresh 自动重载
        let externalYaml = "# Reloaded\nstatus: ok\n"
        try externalYaml.write(to: harness.vault.appendingPathComponent("roadmap.yaml"), atomically: true, encoding: .utf8)
        harness.document.refresh()
        let reloadDeadline = ContinuousClock.now + .seconds(3)
        while editView.string != externalYaml, ContinuousClock.now < reloadDeadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(editView.string == externalYaml)

        // 5. 新建 config.yaml 保留原名不强加 .md；无后缀新建默认补 .md
        let createdYaml = try await harness.workspace.createNote(parent: "", name: "config.yaml")
        #expect(createdYaml.path == "config.yaml")
        #expect(FileManager.default.fileExists(atPath: harness.vault.appendingPathComponent("config.yaml").path))
        let createdDefault = try await harness.workspace.createNote(parent: "", name: "plain_note")
        #expect(createdDefault.path == "plain_note.md")

        // 6. 重命名 roadmap.yaml 不触发改链弹窗
        var renamePromptCalled = false
        harness.workspace.inspectRenameLinks = { _ in
            renamePromptCalled = true
            return .cancel
        }
        let renamed = try await harness.workspace.renameNoteWithPreview(
            path: "roadmap.yaml",
            newName: "plan-renamed.yaml",
            window: harness.window
        )
        #expect(!renamePromptCalled)
        #expect(renamed?.path == "plan-renamed.yaml")
    }
}
