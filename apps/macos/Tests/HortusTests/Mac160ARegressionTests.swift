import AppKit
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized)
@MainActor
struct Mac160ARegressionTests {
    private static func waitUntil(
        timeoutSeconds: TimeInterval = 5.0,
        _ predicate: @escaping @MainActor () -> Bool
    ) async -> Bool {
        let deadline = ContinuousClock.now + .milliseconds(Int(timeoutSeconds * 1000))
        while ContinuousClock.now < deadline {
            if predicate() { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return predicate()
    }

    private static func makeTempDir() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-mac160a-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private static func walkViews(_ root: NSView) -> [NSView] {
        [root] + root.subviews.flatMap(walkViews)
    }

    private final class SimulatedKeyWindow: NSWindow {
        private var simulatedKey = false
        func setSimulatedKey(_ key: Bool) {
            simulatedKey = key
            NotificationCenter.default.post(
                name: key ? NSWindow.didBecomeKeyNotification : NSWindow.didResignKeyNotification,
                object: self
            )
        }
        override var isKeyWindow: Bool { simulatedKey }
        override var canBecomeKey: Bool { true }
        override var canBecomeMain: Bool { true }
    }

    private final class RejectingTextViewDelegate: NSObject, NSTextViewDelegate {
        var rejectChanges = false
        var rejectedCount = 0
        func textView(_ textView: NSTextView, shouldChangeTextIn affectedCharRange: NSRange,
                      replacementString: String?) -> Bool {
            if rejectChanges {
                rejectedCount += 1
                return false
            }
            return true
        }
    }

    private final class CountingApiRuntime: ApiAgentRuntimeHandle, @unchecked Sendable {
        private let handle: ApiAgentRuntimeHandle
        private let listLock = NSLock()
        private var _listModelsCount = 0
        private var _startCount = 0

        var listModelsCount: Int {
            listLock.lock(); defer { listLock.unlock() }
            return _listModelsCount
        }
        var startCount: Int {
            listLock.lock(); defer { listLock.unlock() }
            return _startCount
        }

        init(mock: Bool = true) {
            let sse = "data: {\"model\":\"confirmed\",\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n"
            let scriptData = try! JSONSerialization.data(withJSONObject: [["body": sse]])
            handle = try! ApiAgentRuntimeHandle.newMock(scriptJson: String(decoding: scriptData, as: UTF8.self))
            super.init(noHandle: .init())
        }

        required init(unsafeFromHandle handle: UInt64) {
            self.handle = ApiAgentRuntimeHandle(unsafeFromHandle: handle)
            super.init(noHandle: .init())
        }

        override func start(config: ApiSessionStartConfig) throws -> ApiAgentSessionHandle {
            listLock.lock(); _startCount += 1; listLock.unlock()
            return try handle.start(config: config)
        }

        override func probeApi(config: ApiConnectionConfigInfo, model: String,
                               cancellation: ApiRequestCancellation) throws -> ApiProbeResultInfo {
            try handle.probeApi(config: config, model: model, cancellation: cancellation)
        }

        override func listApiModels(config: ApiConnectionConfigInfo,
                                    cancellation: ApiRequestCancellation) throws -> ApiModelListResultInfo {
            listLock.lock(); _listModelsCount += 1; listLock.unlock()
            return try handle.listApiModels(config: config, cancellation: cancellation)
        }
    }

    private struct CountingApiRuntimeFactory: AgentApiRuntimeFactory {
        let runtime: CountingApiRuntime
        func makeRuntime() throws -> ApiAgentRuntimeHandle { runtime }
    }

    @MainActor
    private final class TwoDocumentFixture {
        let directory: URL
        let vault: URL
        let cache: URL
        let recovery: URL
        let core: WorkspaceCore
        let workspace: Workspace
        let docA: NoteDocument
        let docB: NoteDocument
        let urlA: URL
        let urlB: URL

        init() throws {
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-mac160a-close-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            cache = directory.appendingPathComponent("cache", isDirectory: true)
            recovery = cache.appendingPathComponent("recovery", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: recovery, withIntermediateDirectories: true)
            urlA = vault.appendingPathComponent("a.md")
            urlB = vault.appendingPathComponent("b.md")
            try Data("原文A\n".utf8).write(to: urlA)
            try Data("原文B\n".utf8).write(to: urlB)
            core = try WorkspaceCore.inDirectories(
                config: directory.appendingPathComponent("config").path,
                cache: cache.path
            )
            let sessionA = try core.openDocument(vault: vault.path, path: "a.md")
            let sessionB = try core.openDocument(vault: vault.path, path: "b.md")
            docA = NoteDocument(io: DocumentIO(session: sessionA, url: urlA), initial: try sessionA.initial())
            docB = NoteDocument(io: DocumentIO(session: sessionB, url: urlB), initial: try sessionB.initial())
            workspace = Workspace()
            workspace.tabs = [
                NoteTab(path: "a.md", document: docA, loading: false),
                NoteTab(path: "b.md", document: docB, loading: false),
            ]
            workspace.selected = "a.md"
        }

        func makeUnwritable() {
            try? FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: recovery.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: urlA.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: urlB.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: vault.path)
        }

        func makeWritable() {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: vault.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: cache.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: recovery.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: urlA.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: urlB.path)
        }

        func cleanup() {
            makeWritable()
            try? FileManager.default.removeItem(at: directory)
        }
    }

    // MARK: - A1(1): 150 ms zero-jitter, local ensureLayout, live-scroll guard

    @Test func a1EditorIdlePauseLocalEnsureLayoutAndLiveScrollGuard() async throws {
        // 1. 局部 ensureLayout 窗口函数：大文档中段绝不从字符 0 起始。
        let window = DiagramTextView.layoutWindowRange(for: 40_000, length: 80_000)
        #expect(window.location > 0)
        #expect(window.location == 37_952)
        #expect(window.length == 4_096)
        #expect(NSMaxRange(window) < 80_000)

        let paragraph = String(repeating: "Alpha beta gamma delta epsilon zeta eta theta.\n", count: 1)
        let body = String(repeating: paragraph, count: 1_600) // ~75,200 UTF-16 chars
        let source = "```mermaid\nflowchart LR\n  A --> B\n```\n\n" + body
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        defer { Task { await f.close() } }

        let midOffset = source.utf16.count / 2
        let midRect = f.view.characterLineRect(at: midOffset, ensureLayout: true)
        #expect(midRect != nil)
        let ensured = try #require(f.view.lastEnsureLayoutRange)
        #expect(ensured.location > 0, "大文档中段 ensureLayout 不得从字符 0 触发全前缀同步排版")
        #expect(NSMaxRange(ensured) < source.utf16.count)

        // 2. 长文档中段纯正文编辑停顿 > 180 ms 且零图表/媒体几何变化时，滚动位置零抖动。
        // 第 1 段刚验证局部 ensureLayout；长文档（>= 65,536 UTF-16）下 layoutHost() 不强制全文排版，
        // 这里先显式完成全文排版并将 targetY 落在真实可滚区间内，避免首次 layoutHost() 夹紧 origin.y。
        if let manager = f.view.textLayoutManager,
           let content = manager.textContentManager {
            manager.ensureLayout(for: content.documentRange)
            manager.textViewportLayoutController.layoutViewport()
        } else if let layoutManager = f.view.layoutManager,
                  let textContainer = f.view.textContainer {
            layoutManager.ensureLayout(for: textContainer)
        }
        f.layoutHost()
        let minScroll = f.view.minScrollY + 200
        let maxScroll = max(minScroll, f.view.frame.height - f.scroll.contentView.bounds.height - 200)
        let midY = f.view.characterLineRect(at: midOffset, ensureLayout: true)?.minY ?? (midRect?.minY ?? 1_200)
        let targetY = min(max(minScroll, midY), maxScroll)
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: targetY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.layoutHost()
        let stableYBefore = f.scroll.contentView.bounds.origin.y
        #expect(stableYBefore > 1_000, "长文档中段滚动位置应处于真实中段而非被夹紧回顶部")

        let editRange = NSRange(location: midOffset, length: 0)
        if f.view.shouldChangeText(in: editRange, replacementString: "x") {
            f.view.textStorage?.replaceCharacters(in: editRange, with: "x")
            f.view.didChangeText()
        }
        try await Task.sleep(for: .milliseconds(260))
        f.layoutHost()
        #expect(abs(f.scroll.contentView.bounds.origin.y - stableYBefore) <= 0.5,
                "零几何变化纯正文编辑停顿后视口不得抖动")

        // 3. userLiveScrolling == true 期间 150 ms 管线返回不得抢写视口。
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: f.scroll)
        let liveTargetY = stableYBefore + 140
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: liveTargetY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        let editRange2 = NSRange(location: midOffset + 1, length: 0)
        if f.view.shouldChangeText(in: editRange2, replacementString: "y") {
            f.view.textStorage?.replaceCharacters(in: editRange2, with: "y")
            f.view.didChangeText()
        }
        try await Task.sleep(for: .milliseconds(260))
        #expect(abs(f.scroll.contentView.bounds.origin.y - liveTargetY) <= 0.5,
                "live scroll 期间 150 ms 返回不得抢写视口")
        NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: f.scroll)
    }

    // MARK: - A1(2): Top inset clamp, off-screen caret mode switch, IME guard, atomic table reject

    @Test func a1TopInsetClampOffscreenCaretIMEGuardAndAtomicTableReject() async throws {
        // 1. 文首带顶部安全内边距（minScrollY = -52）时，表格提交退出与图表折叠恢复均保持 minScrollY。
        let topSource = "Header\n| H1 | H2 |\n| --- | --- |\n| r1c1 | r1c2 |\n\n```mermaid\nflowchart TD\n  subgraph G\n    A --> B\n  end\n```\n\n"
            + String(repeating: "Line of trailing prose content for scroll range.\n", count: 80)
        let f = try M15Tests.TableFixture(topSource)
        try await f.ready()
        f.scroll.automaticallyAdjustsContentInsets = false
        f.scroll.contentInsets = NSEdgeInsets(top: 52, left: 0, bottom: 0, right: 0)
        f.layoutHost()
        #expect(abs(f.view.minScrollY - (-52)) <= 0.5)
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: f.view.minScrollY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)

        f.window.makeFirstResponder(f.view)
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.view.moveDown(nil)
        if f.view.tableEditor.isActive {
            f.view.tableEditor.cellEditor.string = "Updated"
            f.view.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: true)
            f.layoutHost()
        }
        #expect(abs(f.scroll.contentView.bounds.origin.y - f.view.minScrollY) <= 0.5,
                "文首表格提交退出后不得下跳至 0")

        // 触发文首 Mermaid 折叠并恢复，验证保持 minScrollY。
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: f.view.minScrollY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        if let diagramView = f.view.diagramViews.values.first {
            diagramView.onToggle?("G")
            try await Task.sleep(for: .milliseconds(250))
            f.layoutHost()
            #expect(abs(f.scroll.contentView.bounds.origin.y - f.view.minScrollY) <= 0.5,
                    "文首 Mermaid 折叠恢复后不得下跳至 0")
        }

        // 2. 光标滚出视口外时切换源码/实时预览必须保持当前可见行，不拉回旧光标。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        let farY: CGFloat = 620
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: farY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.view.setSourceMode(true)
        f.layoutHost()
        #expect(f.view.sourceMode == true)
        #expect(f.scroll.contentView.bounds.origin.y > 200, "离屏光标切入源码态不得强拉回字符 0")
        f.view.setSourceMode(false)
        try await Task.sleep(for: .milliseconds(220))
        f.layoutHost()
        #expect(f.view.sourceMode == false)
        #expect(f.scroll.contentView.bounds.origin.y > 200, "离屏光标切回实时预览不得强拉回字符 0")

        // 3. IME hasMarkedText() == true（正文与表格单元格）时阻止切源码且不丢未确认组合文本。
        f.view.setSelectedRange(NSRange(location: f.view.sourceUTF16Length, length: 0))
        f.view.setMarkedText("pinyin", selectedRange: NSRange(location: 6, length: 0),
                              replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(f.view.hasMarkedText())
        f.view.setSourceMode(true)
        #expect(!f.view.sourceMode)
        #expect(f.view.hasMarkedText())
        f.view.unmarkText()

        // 表格单元格 IME 组合态与 shouldChangeText 拒绝原子性。
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: f.view.minScrollY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.view.moveDown(nil)
        try #require(f.view.tableEditor.isActive)
        let cellEditor = f.view.tableEditor.cellEditor
        cellEditor.setMarkedText("hanzi", selectedRange: NSRange(location: 5, length: 0),
                                 replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(cellEditor.hasMarkedText())
        f.view.setSourceMode(true)
        #expect(!f.view.sourceMode)
        #expect(cellEditor.hasMarkedText())
        #expect(f.view.tableEditor.commitDraftForTransition(finishComposition: false) == .rejected)
        #expect(f.view.tableEditor.isActive)
        cellEditor.unmarkText()

        let rejectDelegate = RejectingTextViewDelegate()
        let prevDelegate = f.view.delegate
        f.view.delegate = rejectDelegate
        rejectDelegate.rejectChanges = true
        let originalModelText = f.view.tableEditor.session?.model.rows.first?.first ?? ""
        cellEditor.string = "BlockedDraft"
        #expect(f.view.tableEditor.commitCurrentCellResult() == .rejected)
        #expect(rejectDelegate.rejectedCount >= 1)
        #expect(f.view.tableEditor.session?.model.rows.first?.first == originalModelText)
        #expect(cellEditor.string == "BlockedDraft")
        f.view.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
        #expect(f.view.tableEditor.isActive, "shouldChangeText 拒绝时 endSession(commit: true) 不得拆毁表格会话")
        f.view.delegate = prevDelegate
        f.view.tableEditor.endSession(commit: false, moveCaretTo: nil, restoreFocus: false)

        // 4. 顶层命令入口（workspace.toggleSourceMode / standaloneCtrl.toggleSourceMode）在正文与表格单元格 IME 组合态同样阻止切换并保留未确认拼音。
        f.document.reading = false
        f.document.sourceMode = false
        f.view.setSourceMode(false)
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "note.md", document: f.document, loading: false)]
        workspace.selected = "note.md"
        #expect(workspace.canToggleSourceMode)

        f.view.setSelectedRange(NSRange(location: f.view.sourceUTF16Length, length: 0))
        f.view.setMarkedText("pinyin", selectedRange: NSRange(location: 6, length: 0),
                              replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(f.view.hasMarkedText())
        workspace.toggleSourceMode()
        try await Task.sleep(for: .milliseconds(80))
        #expect(!f.view.sourceMode)
        #expect(!f.document.sourceMode)
        #expect(f.view.hasMarkedText())
        f.view.unmarkText()
        workspace.toggleSourceMode()
        #expect(await Self.waitUntil { f.view.sourceMode && f.document.sourceMode })
        workspace.toggleSourceMode()
        #expect(await Self.waitUntil { !f.view.sourceMode && !f.document.sourceMode })
        try await Task.sleep(for: .milliseconds(80))
        f.layoutHost()

        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: f.view.minScrollY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.view.moveDown(nil)
        try #require(f.view.tableEditor.isActive)
        let workspaceCell = f.view.tableEditor.cellEditor
        workspaceCell.setMarkedText("hanzi", selectedRange: NSRange(location: 5, length: 0),
                                    replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(workspaceCell.hasMarkedText())
        workspace.toggleSourceMode()
        try await Task.sleep(for: .milliseconds(80))
        #expect(!f.view.sourceMode)
        #expect(!f.document.sourceMode)
        #expect(workspaceCell.hasMarkedText())
        workspaceCell.unmarkText()
        f.view.tableEditor.endSession(commit: false, moveCaretTo: nil, restoreFocus: false)

        let standaloneTemp = try Self.makeTempDir()
        let standaloneFile = standaloneTemp.appendingPathComponent("standalone.md")
        try topSource.write(to: standaloneFile, atomically: true, encoding: .utf8)
        let standaloneSession = try f.core.openStandaloneDocument(path: standaloneFile.path)
        let standaloneDoc = NoteDocument(
            io: DocumentIO(session: standaloneSession, url: standaloneFile),
            initial: try standaloneSession.initial(),
            prepareSourceStyles: true,
            standaloneDisplayPath: standaloneFile.path
        )
        standaloneDoc.reading = false
        let standaloneCtrl = StandaloneDocumentController(
            application: nil, core: f.core,
            displayPath: standaloneFile.path, canonicalPath: standaloneFile.path,
            parentDir: standaloneTemp.path, document: standaloneDoc,
            fontSize: 15, bodyFont: nil, codeFont: nil
        )
        let standaloneHostWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 780, height: 560),
            styleMask: [.titled], backing: .buffered, defer: false
        )
        standaloneHostWindow.isReleasedWhenClosed = false
        let standaloneContainer = NSView(frame: NSRect(x: 0, y: 0, width: 780, height: 560))
        standaloneHostWindow.contentView?.addSubview(standaloneContainer)
        let standaloneHost = NoteText.Host()
        standaloneHost.container = standaloneContainer
        standaloneHost.update(NoteText(
            text: standaloneDoc.text, path: standaloneFile.path, vault: standaloneTemp.path,
            fontSize: 15, service: f.service, core: f.core,
            document: standaloneDoc, remember: { _, _ in }
        ))
        let standaloneEditor = try #require(standaloneHost.surface?.editor.view)
        TestWindowSupport.present(standaloneHostWindow, firstResponder: standaloneEditor)
        #expect(await Self.waitUntil { standaloneEditor.isEditable })
        standaloneHostWindow.contentView?.layoutSubtreeIfNeeded()
        standaloneContainer.layoutSubtreeIfNeeded()

        standaloneEditor.setSelectedRange(NSRange(location: standaloneEditor.sourceUTF16Length, length: 0))
        standaloneEditor.setMarkedText("pinyin", selectedRange: NSRange(location: 6, length: 0),
                                       replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(standaloneEditor.hasMarkedText())
        standaloneCtrl.toggleSourceMode()
        try await Task.sleep(for: .milliseconds(80))
        #expect(!standaloneEditor.sourceMode)
        #expect(!standaloneDoc.sourceMode)
        #expect(standaloneEditor.hasMarkedText())
        standaloneEditor.unmarkText()
        standaloneCtrl.toggleSourceMode()
        #expect(await Self.waitUntil { standaloneEditor.sourceMode && standaloneDoc.sourceMode })
        standaloneCtrl.toggleSourceMode()
        #expect(await Self.waitUntil { !standaloneEditor.sourceMode && !standaloneDoc.sourceMode })
        try await Task.sleep(for: .milliseconds(80))
        standaloneHostWindow.contentView?.layoutSubtreeIfNeeded()

        standaloneEditor.setSelectedRange(NSRange(location: 0, length: 0))
        standaloneEditor.moveDown(nil)
        try #require(standaloneEditor.tableEditor.isActive)
        let standaloneCell = standaloneEditor.tableEditor.cellEditor
        standaloneCell.setMarkedText("hanzi", selectedRange: NSRange(location: 5, length: 0),
                                     replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(standaloneCell.hasMarkedText())
        standaloneCtrl.toggleSourceMode()
        try await Task.sleep(for: .milliseconds(80))
        #expect(!standaloneEditor.sourceMode)
        #expect(!standaloneDoc.sourceMode)
        #expect(standaloneCell.hasMarkedText())
        standaloneCell.unmarkText()
        standaloneEditor.tableEditor.endSession(commit: false, moveCaretTo: nil, restoreFocus: false)
        standaloneHost.destroy()
        standaloneHostWindow.close()
        await standaloneCtrl.stopWatchingAndWait()
        try? FileManager.default.removeItem(at: standaloneTemp)
        await f.close()
    }

    // MARK: - A1(3): Focus search crash, 500x6 table zero math & dirtyRect cull, embedded links

    @Test func a1FocusSearchReloadTablePerfAndEmbeddedLinks() async throws {
        // 1. FocusCanvasView 折叠态激活搜索后缩短源码触发 reload() 零崩溃。
        let focusSource = "```mermaid\nflowchart TD\n  subgraph G[Group]\n    A[AlphaNode] --> B[BetaNode]\n    B --> C[GammaVeryLongNodeLabel]\n  end\n```\n"
        let focusFix = try M15Tests.TableFixture(focusSource)
        try await focusFix.ready()
        let focusSession = DiagramFocusSession(
            note: focusFix.path,
            vault: focusFix.vault.path,
            ordinal: 1,
            document: focusFix.document,
            reading: false,
            selection: NSRange(location: 0, length: 0),
            scroll: .zero,
            initial: nil
        )
        let focusWin = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 480),
                                styleMask: [.titled], backing: .buffered, defer: false)
        focusWin.isReleasedWhenClosed = false
        let canvas = FocusCanvasView(session: focusSession, core: focusFix.core, fontSize: 15)
        canvas.frame = NSRect(x: 0, y: 0, width: 640, height: 480)
        focusWin.contentView?.addSubview(canvas)
        TestWindowSupport.present(focusWin)
        canvas.reload()
        try await Task.sleep(for: .milliseconds(250))
        canvas.search("Gamma")
        try await Task.sleep(for: .milliseconds(150))

        let shortened = "```mermaid\nflowchart TD\n  A[End]\n```\n"
        focusFix.document.edited(range: NSRange(location: 0, length: focusSource.utf16.count), replacement: shortened)
        try await Task.sleep(for: .milliseconds(80))
        canvas.reload()
        try await Task.sleep(for: .milliseconds(250))
        focusWin.close()
        await focusFix.close()

        // 2. 500x6 无公式大表准备期间 MathService 调用增量为 0，且 TableCanvas.draw 小 dirtyRect 仅绘制相交行。
        var tableLines = ["| C1 | C2 | C3 | C4 | C5 | C6 |", "| --- | --- | --- | --- | --- | --- |"]
        tableLines.reserveCapacity(502)
        for row in 1...500 {
            tableLines.append("| r\(row)c1 | r\(row)c2 | r\(row)c3 | r\(row)c4 | r\(row)c5 | r\(row)c6 |")
        }
        let tableSource = tableLines.joined(separator: "\n") + "\n"
        let tableFix = try M15Tests.TableFixture(tableSource)
        try await tableFix.ready()
        let mediaBlock = try #require(tableFix.view.mediaBlocks.first?.prepared.block)
        let mathBefore = await MathService.shared.prepareCallCount
        _ = await LocalImageCache.shared.prepare(
            [mediaBlock],
            vault: tableFix.vault.path,
            size: 15,
            mathService: .shared
        )
        let mathAfter = await MathService.shared.prepareCallCount
        #expect(mathAfter == mathBefore, "500×6 无公式大表不得调用 MathService.prepare")

        let canvasView = TableCanvas(mediaBlock, size: 15, math: [], increasedContrast: false)
        let totalHeight = canvasView.heights.reduce(0, +)
        canvasView.frame = NSRect(x: 0, y: 0, width: 720, height: max(400, totalHeight))
        let bitmap = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 720, pixelsHigh: 400,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        let gfx = try #require(NSGraphicsContext(bitmapImageRep: bitmap))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = gfx
        canvasView.draw(NSRect(x: 0, y: 1200, width: 120, height: 36))
        NSGraphicsContext.restoreGraphicsState()
        #expect(canvasView.lastDrawnRowRange.count > 0 && canvasView.lastDrawnRowRange.count <= 4,
                "小 dirtyRect 应只绘制相交可见行，实际=\(canvasView.lastDrawnRowRange)")
        #expect(canvasView.lastDrawnCellCount <= 24,
                "小 dirtyRect 不得绘制全表 3000 单元格，实际=\(canvasView.lastDrawnCellCount)")
        await tableFix.close()

        // 3. EmbeddedReadingView 中文/Emoji 后嵌套 ![[child]] 解析、reload() 保留 onDoubleClickCard 与 .link 外链激活。
        let temp = try Self.makeTempDir()
        let vault = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        let childText = "# Child\n\nNested content.\n"
        let outerText = "中文段落🎉😀带Emoji和双字节字符\n\nVisit [Example](https://example.com/docs)\n\n![[child]]\n"
        try childText.write(to: vault.appendingPathComponent("child.md"), atomically: true, encoding: .utf8)
        try outerText.write(to: vault.appendingPathComponent("outer.md"), atomically: true, encoding: .utf8)
        let core = try WorkspaceCore.inDirectories(
            config: temp.appendingPathComponent("config").path,
            cache: temp.appendingPathComponent("cache").path
        )
        let handle = try core.openVault(path: vault.path)
        handle.updateSearchIndex(upserted: ["child.md", "outer.md"], removed: [])
        defer {
            handle.close()
            try? FileManager.default.removeItem(at: temp)
        }
        let req = EmbedRequest(
            source: "host.md", target: "outer", heading: nil, alias: nil,
            ancestors: ["host.md"], depth: 1, handle: handle,
            vault: vault.path, width: 460, size: 15, dark: false,
            service: DiagramService(), mathService: .shared
        )
        let embedWin = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: 600),
                                styleMask: [.titled], backing: .buffered, defer: false)
        embedWin.isReleasedWhenClosed = false
        let card = EmbeddedNoteView(req)
        var doubleClicks = 0
        card.onDoubleClickCard = { doubleClicks += 1 }
        embedWin.contentView?.addSubview(card)
        TestWindowSupport.present(embedWin)
        defer { card.tearDown(); embedWin.close() }
        #expect(await Self.waitUntil { card.inspectionEmbeddedCards.count == 1 })
        card.reload()
        #expect(await Self.waitUntil { card.inspectionEmbeddedCards.count == 1 })
        #expect(card.onDoubleClickCard != nil)
        let reading = try #require(card.inspectionReadingView)
        var openedURL: URL?
        reading.onOpenExternalURL = { openedURL = $0 }
        let displayed = reading.inspectionText as NSString
        let linkRange = displayed.range(of: "Example")
        #expect(linkRange.location != NSNotFound)
        reading.inspectionActivate(at: linkRange.location)
        #expect(openedURL?.absoluteString == "https://example.com/docs")
    }

    // MARK: - A1(4): Close freeze, quit discard scope, --vault prompt, history, no pre-spawn, no silent models, streaming hash, secrets

    @Test func a1CloseQuitLaunchHistoryAgentAndSecretContracts() async throws {
        // 1. 普通 --vault= 启动绝不免除活跃任务确认，显式 HORTUS_TEST_BACKGROUND=1 才视为自动化后台启动。
        #expect(!ApplicationWorkspace.isAutomatedInspectionLaunch(arguments: ["Hortus", "--vault=/tmp/v"], environment: [:]))
        #expect(ApplicationWorkspace.isAutomatedInspectionLaunch(arguments: ["Hortus"], environment: ["HORTUS_TEST_BACKGROUND": "1"]))

        // 2. isHistoryItemRecoverable 对有效 openai / anthropic 返回 true。
        let temp = try Self.makeTempDir()
        defer { try? FileManager.default.removeItem(at: temp) }
        let vault = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        try "alpha\n".write(to: vault.appendingPathComponent("a.md"), atomically: true, encoding: .utf8)
        try "beta\n".write(to: vault.appendingPathComponent("b.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: temp.appendingPathComponent("config").path,
            cache: temp.appendingPathComponent("cache").path
        )
        let app = ApplicationWorkspace()
        app.core = core
        await app.bootstrapCoreIfNeeded(core: core)
        let record = try #require(await app.openFolderReturningRecord(vault.path))
        let workspace = record.workspace
        workspace.openNote("a.md")
        workspace.openNote("b.md")
        #expect(await Self.waitUntil { workspace.tabs.count == 2 && workspace.tabs.allSatisfy { !$0.loading && $0.document != nil } })

        let docA = try #require(workspace.tabs.first { $0.path == "a.md" }?.document)
        let docB = try #require(workspace.tabs.first { $0.path == "b.md" }?.document)
        let panel = workspace.agentPanel
        for adapter in ["openai", "anthropic"] {
            let detail = AgentSessionDetailInfo(
                base: AgentSessionInfo(
                    id: "hist-\(adapter)", vault: vault.path, state: "exited", snapshotPath: "",
                    createdAtMs: 1, startedAtMs: 1, endedAtMs: 2, entries: 1, bytes: 1,
                    method: "copy", error: nil, usable: true, snapshotAtMs: 1, exitCode: 0
                ),
                adapter: adapter, externalSessionId: "ext-\(adapter)", profileId: "p-\(adapter)",
                title: adapter, updatedAtMs: 2, hasTranscript: true
            )
            let item = AgentHistoryItemInfo(
                detail: detail, hasUsableSnapshot: true, snapshotBytes: 100,
                diskBytes: 200, matchedInTitle: false, matchedSnippet: nil
            )
            #expect(panel.isHistoryItemRecoverable(item), "\(adapter) 历史会话必须可恢复")
        }

        // 3. 退出放弃仅豁免指定 (docID, revision)，不跳过其他脏文档或新修订。
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let urlA = vault.appendingPathComponent("a.md")
        let urlB = vault.appendingPathComponent("b.md")
        docA.edited(range: NSRange(location: 0, length: 0), replacement: "dirtyA ")
        docB.edited(range: NSRange(location: 0, length: 0), replacement: "dirtyB ")
        #expect(await Self.waitUntil { docA.dirty && docB.dirty })
        chmod(cacheDir.path, 0o555)
        chmod(urlA.path, 0o444)
        chmod(urlB.path, 0o444)
        chmod(vault.path, 0o555)
        defer {
            chmod(vault.path, 0o755)
            chmod(urlA.path, 0o644)
            chmod(urlB.path, 0o644)
            chmod(cacheDir.path, 0o755)
        }
        let revA = docA.revision
        let unsavedWithAExempt = await withCheckedContinuation { cont in
            app.prepareShutdown(exemptedRevisions: [ObjectIdentifier(docA): revA]) { cont.resume(returning: $0) }
        }
        #expect(unsavedWithAExempt.contains { $0.hasSuffix("/b.md") })
        #expect(!unsavedWithAExempt.contains { $0.hasSuffix("/a.md") })

        docA.edited(range: NSRange(location: 0, length: 0), replacement: "newer ")
        #expect(await Self.waitUntil { docA.revision > revA && docA.dirty })
        let unsavedAfterEdit = await withCheckedContinuation { cont in
            app.prepareShutdown(exemptedRevisions: [ObjectIdentifier(docA): revA]) { cont.resume(returning: $0) }
        }
        #expect(unsavedAfterEdit.contains { $0.hasSuffix("/a.md") }, "旧修订豁免不得跳过后续新变脏修订")

        // 4. 恢复可写后关闭多标签：顺序落盘保存完成并释放冻结标记（无永久锁死）。
        chmod(vault.path, 0o755)
        chmod(urlA.path, 0o644)
        chmod(urlB.path, 0o644)
        chmod(cacheDir.path, 0o755)
        let closeResult = await workspace.prepareDocumentsForClose()
        #expect(closeResult == .ready)
        #expect(!workspace.preparingClose)
        #expect(!docA.isClosingTab && !docB.isClosingTab)
        await app.detach(workspace)

        // 5. CLI 面板可见不预启动子进程；API 回合结束零静默 listApiModels 调用。
        let suiteName = "app.hortus.mac160a.\(UUID().uuidString)"
        let isolatedDefaults = try #require(UserDefaults(suiteName: suiteName))
        defer { isolatedDefaults.removePersistentDomain(forName: suiteName) }
        let secretStore = FileAgentApiSecretStore(fileURL: temp.appendingPathComponent("panel-keys.json"))
        let apiProfile = ApiAgentProfileInfo(
            id: "api-zero-silent",
            name: "OpenAI Test",
            format: .openAi,
            baseUrl: "https://example.invalid/v1",
            model: "test-model",
            proxyMode: nil, proxyUrl: nil, proxyProfile: nil,
            reasoningEffort: nil, temperature: nil, maxTokens: nil, maxSteps: nil
        )
        try secretStore.saveKey("test-key", profileID: apiProfile.id)
        let apiApp = ApplicationWorkspace(userDefaults: isolatedDefaults, agentApiSecrets: secretStore)
        apiApp.core = core
        await apiApp.bootstrapCoreIfNeeded(core: core)
        let apiRecord = try #require(await apiApp.openFolderReturningRecord(vault.path))
        let apiRuntime = CountingApiRuntime()
        let apiPanel = apiRecord.workspace.agentPanel
        apiPanel.apiRuntimeFactory = CountingApiRuntimeFactory(runtime: apiRuntime)
        apiPanel.syncProfiles([], apiProfiles: [apiProfile], defaultProfile: apiProfile.id)
        apiPanel.setPanelVisible(true)
        apiPanel.preConnectIfNeeded()
        #expect(apiPanel.phase == .idle)
        #expect(apiRuntime.startCount == 0)
        apiPanel.submitPrompt("ping")
        #expect(await Self.waitUntil { apiPanel.phase == .ready })
        try await Task.sleep(for: .milliseconds(200))
        #expect(apiRuntime.startCount == 1)
        #expect(apiRuntime.listModelsCount == 0)
        await withCheckedContinuation { cont in
            apiPanel.stopForShutdown { cont.resume() }
        }
        await apiApp.detach(apiRecord.workspace)

        // 6. 流式 isStreaming == true 跳过 fnv1a64。
        let seg = AgentAssistantSegment(id: UUID(), turnId: 1, itemId: 1,
                                        text: String(repeating: "stream ", count: 200), isStreaming: true)
        let hashBefore = AgentMarkdownTypography.fnv1a64CallCount
        let trigger = AgentMessageBodyView.makePrepareTrigger(segment: seg) {
            Issue.record("流式状态不应求值 requestProvider()")
            fatalError("unreachable")
        }
        let hashAfter = AgentMarkdownTypography.fnv1a64CallCount
        #expect(trigger.cacheKey == nil)
        #expect(hashAfter == hashBefore)

        // 7. FileAgentApiSecretStore 拒绝 >1 MiB 写入并设置 isExcludedFromBackup == true。
        let secretURL = temp.appendingPathComponent("api-keys.json", isDirectory: false)
        let store = FileAgentApiSecretStore(fileURL: secretURL)
        let oversized = String(repeating: "k", count: 1024 * 1024 + 16)
        #expect(throws: Error.self) {
            try store.saveKey(oversized, profileID: "too-big")
        }
        #expect(!FileManager.default.fileExists(atPath: secretURL.path))
        try store.saveKey("valid-secret-key", profileID: "ok")
        let values = try secretURL.resourceValues(forKeys: [.isExcludedFromBackupKey])
        #expect(values.isExcludedFromBackup == true)
    }

    @Test func a1CloseRecoveryDraftSinglePassAndDiscardBranches() async throws {
        // 1. 只读笔记 + 可写恢复稿：dirty 合法保持 true，多标签关闭一轮保存内返回 .ready，零弹窗零死循环。
        let recoveryFixture = try TwoDocumentFixture()
        defer { recoveryFixture.cleanup() }
        recoveryFixture.docA.edited(range: NSRange(location: 0, length: 0), replacement: "A")
        recoveryFixture.docB.edited(range: NSRange(location: 0, length: 0), replacement: "B")
        #expect(await Self.waitUntil { recoveryFixture.docA.dirty && recoveryFixture.docB.dirty })
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: recoveryFixture.urlA.path)
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: recoveryFixture.urlB.path)
        var savesA = 0
        var savesB = 0
        recoveryFixture.docA.afterCloseIO = { savesA += 1 }
        recoveryFixture.docB.afterCloseIO = { savesB += 1 }
        var prompts = 0
        recoveryFixture.workspace.promptUnsaved = { _, _ in
            prompts += 1
            return .cancel
        }
        var recoveryResult: Workspace.DocumentsCloseResult?
        let recoveryTask = Task { @MainActor in
            recoveryResult = await recoveryFixture.workspace.prepareDocumentsForClose()
        }
        #expect(await Self.waitUntil(timeoutSeconds: 3) { recoveryResult != nil },
                "只读原文件 + 可写恢复稿下多标签关闭不得死循环")
        recoveryTask.cancel()
        #expect(recoveryResult == .ready)
        #expect(prompts == 0)
        #expect(savesA == 1 && savesB == 1, "一轮保存应各调用一次 afterCloseIO，实际 A=\(savesA) B=\(savesB)")
        #expect(recoveryFixture.docA.persistence == .recoveryDraft)
        #expect(recoveryFixture.docB.persistence == .recoveryDraft)
        #expect(recoveryFixture.docA.dirty && recoveryFixture.docB.dirty)
        #expect(!recoveryFixture.workspace.preparingClose)
        #expect(!recoveryFixture.docA.isClosingTab && !recoveryFixture.docB.isClosingTab)

        // 2. 原文件与缓存均不可写触发 .unsaved；注入 .discard 后关闭返回 .ready。
        let discardFixture = try TwoDocumentFixture()
        defer { discardFixture.cleanup() }
        discardFixture.docA.edited(range: NSRange(location: 0, length: 0), replacement: "A")
        discardFixture.docB.edited(range: NSRange(location: 0, length: 0), replacement: "B")
        #expect(await Self.waitUntil { discardFixture.docA.dirty && discardFixture.docB.dirty })
        discardFixture.makeUnwritable()
        var discardPrompts = 0
        discardFixture.workspace.promptUnsaved = { notes, quitting in
            discardPrompts += 1
            #expect(notes.count == 2)
            #expect(!quitting)
            return .discard
        }
        var discardResult: Workspace.DocumentsCloseResult?
        let discardTask = Task { @MainActor in
            discardResult = await discardFixture.workspace.prepareDocumentsForClose()
        }
        #expect(await Self.waitUntil(timeoutSeconds: 3) { discardResult != nil })
        discardTask.cancel()
        #expect(discardResult == .ready)
        #expect(discardPrompts >= 1)
    }

    @Test func a1CloseSlowDiskFreezesCheckedTabAndRerunsNewRevision() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try TwoDocumentFixture()
        defer { fixture.cleanup() }
        let host = NoteText.Host()
        let container = NSView(frame: NSRect(x: 0, y: 0, width: 700, height: 500))
        host.container = container
        defer { host.destroy() }
        host.update(NoteText(text: fixture.docA.text, path: "a.md", vault: fixture.vault.path,
                             fontSize: 15, service: fixture.workspace.diagrams, core: fixture.core,
                             document: fixture.docA, remember: { _, _ in }))
        let editor = try #require(host.surface?.editor.view)
        #expect(await Self.waitUntil { editor.isEditable })
        fixture.docA.edited(range: NSRange(location: 0, length: 0), replacement: "A")
        fixture.docB.edited(range: NSRange(location: 0, length: 0), replacement: "B")
        #expect(await Self.waitUntil { fixture.docA.dirty && fixture.docB.dirty })

        var savesA = 0
        var savesB = 0
        var barrier: CheckedContinuation<Void, Never>?
        fixture.docA.afterCloseIO = { savesA += 1 }
        fixture.docB.afterCloseIO = {
            savesB += 1
            if savesB == 1 {
                // 慢盘挂起前已通过首轮检查的 docA 收到排队编辑，推进 revision 要求第二轮落盘。
                fixture.docA.edited(range: NSRange(location: 1, length: 0), replacement: "B")
                await withCheckedContinuation { barrier = $0 }
            }
        }
        var closeResult: Workspace.DocumentsCloseResult?
        let closeTask = Task { @MainActor in
            closeResult = await fixture.workspace.prepareDocumentsForClose()
        }
        #expect(await Self.waitUntil(timeoutSeconds: 3) { barrier != nil })
        let pending = try #require(barrier)
        #expect(fixture.docA.isClosingTab, "首轮已检查标签在慢盘等待期间必须保持关闭冻结")
        #expect(fixture.docB.isClosingTab)
        #expect(fixture.docA.mountedTextView === editor)
        #expect(!editor.isEditable, "冻结标签的挂载编辑器必须不可编辑以防漏存")
        #expect(savesA == 1 && savesB == 1)
        #expect(closeResult == nil)
        pending.resume()
        #expect(await Self.waitUntil(timeoutSeconds: 3) { closeResult != nil })
        closeTask.cancel()
        #expect(closeResult == .ready)
        #expect(savesA == 2 && savesB == 2, "修订推进后应自动补跑第二轮落盘，实际 A=\(savesA) B=\(savesB)")
        #expect(try String(contentsOf: fixture.urlA, encoding: .utf8) == "AB原文A\n")
        #expect(try String(contentsOf: fixture.urlB, encoding: .utf8) == "B原文B\n")
        #expect(!fixture.docA.isClosingTab && !fixture.docB.isClosingTab)
        #expect(!fixture.workspace.preparingClose)
    }

    // MARK: - A1(5): Native titleVisibility = .visible, ScrollPocket blur, 180 pt left sidebar + hysteresis

    @Test func a1NativeTitleVisibilityAndNarrowLeftSidebar180() async throws {
        let temp = try Self.makeTempDir()
        defer { try? FileManager.default.removeItem(at: temp) }
        let vault = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        let longNote = "# Top\n\n" + String(repeating: "Scrollable body line for pocket check.\n", count: 120)
        try longNote.write(to: vault.appendingPathComponent("long.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: temp.appendingPathComponent("config").path,
            cache: temp.appendingPathComponent("cache").path
        )
        let app = ApplicationWorkspace()
        app.core = core
        await app.bootstrapCoreIfNeeded(core: core)
        let record = try #require(await app.openFolderReturningRecord(vault.path))
        let layout = record.layout
        layout.visible[.left] = true
        layout.visible[.right] = false
        layout.size[.left] = 180

        let mainWin = try #require(app.vaultController(for: record).window)
        TestWindowSupport.present(mainWin)
        TestWindowSupport.setFrameFittingScreenHeight(mainWin, origin: NSPoint(x: 40, y: 40), size: NSSize(width: 1120, height: 700))
        defer { mainWin.close() }
        record.workspace.openNote("long.md")
        try await Task.sleep(for: .milliseconds(350))
        mainWin.layoutIfNeeded()

        #expect(mainWin.titleVisibility == .hidden)
        #expect(mainWin.title == record.workspace.title)
        #expect(!mainWin.title.isEmpty)

        // 180 pt 左栏保留 left-tools 且与中缝保持 >= 8 pt 净空。
        let metrics180 = M33aInspection.measure(mainWin, layout: layout)
        let items180 = try #require(metrics180["items"] as? [String: [String: Any]])
        #expect(items180["left-tools"] != nil, "180 pt 窄左栏下 left-tools 不得消失")
        if let leftToolsFrame = items180["left-tools"]?["frame"] as? [String: CGFloat],
           let leftMaxX = leftToolsFrame["maxX"],
           let seamX = metrics180["left_seam_x"] as? CGFloat {
            #expect(seamX - leftMaxX >= 8.0, "left-tools 与中缝净空不足 8 pt: seam=\(seamX), maxX=\(leftMaxX)")
        }

        // 扩大方向滞回：临界阈值 ±3 pt 内不震荡切换档位。
        let tools: [ToolID] = [.tool(.files), .tool(.search), .tool(.tags)]
        let overflow = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 112, groupedTools: [tools], selections: [.tool(.files)], active: .tool(.files),
            addReservation: 36, previousMode: .overflow, hysteresis: 7
        )
        let staysOverflow = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 115, groupedTools: [tools], selections: [.tool(.files)], active: .tool(.files),
            addReservation: 36, previousMode: overflow.mode, hysteresis: 7
        )
        #expect(staysOverflow.mode == overflow.mode)

        // 独立单文件窗：原生 titleVisibility == .visible，无 standalone-title 自定义项，同步 title/subtitle/isDocumentEdited，
        // 且活跃态滚动后若 AppKit 挂载 NSScrollPocket，非悬停态须保持非零柔化模糊不透明度。
        let standaloneFile = temp.appendingPathComponent("note.md")
        try longNote.write(to: standaloneFile, atomically: true, encoding: .utf8)
        let standaloneSession = try core.openStandaloneDocument(path: standaloneFile.path)
        let standaloneDoc = NoteDocument(
            io: DocumentIO(session: standaloneSession, url: standaloneFile),
            initial: try standaloneSession.initial(),
            prepareSourceStyles: true,
            standaloneDisplayPath: standaloneFile.path
        )
        let standaloneCtrl = StandaloneDocumentController(
            application: app, core: core,
            displayPath: standaloneFile.path, canonicalPath: standaloneFile.path,
            parentDir: temp.path, document: standaloneDoc,
            fontSize: app.fontSize, bodyFont: app.bodyFont, codeFont: app.codeFont
        )
        app.registerStandaloneController(standaloneCtrl)
        let standaloneWinCtrl = try #require(app.standaloneWindowControllers[standaloneCtrl.id])
        let standaloneWin = try #require(standaloneWinCtrl.window)
        TestWindowSupport.present(standaloneWin)
        defer { standaloneWin.close() }
        #expect(standaloneWin.titleVisibility == .visible)
        #expect(standaloneWin.titlebarAppearsTransparent == false)
        #expect(standaloneWin.title == standaloneCtrl.displayFileName)
        #expect(standaloneWin.subtitle == standaloneCtrl.shortenedParentDirectory)
        let toolbarIDs = standaloneWin.toolbar?.items.map(\.itemIdentifier.rawValue) ?? []
        #expect(!toolbarIDs.contains("standalone-title"))
        try await Task.sleep(for: .milliseconds(250))
        standaloneWin.layoutIfNeeded()
        let standaloneEditor = try #require(standaloneDoc.mountedTextView)
        let standaloneScroll = try #require(standaloneEditor.enclosingScrollView)
        if let manager = standaloneEditor.textLayoutManager,
           let content = manager.textContentManager {
            manager.ensureLayout(for: content.documentRange)
            manager.textViewportLayoutController.layoutViewport()
        } else if let layoutManager = standaloneEditor.layoutManager,
                  let textContainer = standaloneEditor.textContainer {
            layoutManager.ensureLayout(for: textContainer)
        }
        standaloneEditor.needsLayout = true
        standaloneScroll.layoutSubtreeIfNeeded()
        standaloneWin.layoutIfNeeded()
        standaloneScroll.contentView.scroll(to: NSPoint(x: 0, y: 260))
        standaloneScroll.reflectScrolledClipView(standaloneScroll.contentView)
        try await Task.sleep(for: .milliseconds(120))
        standaloneWin.layoutIfNeeded()
        #expect(standaloneScroll.contentView.bounds.origin.y > 100, "独立窗正文滚动应真实生效")
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: standaloneWin)
        try await Task.sleep(for: .milliseconds(120))
        standaloneWin.layoutIfNeeded()
        let themeRoot = standaloneWin.contentView?.superview ?? standaloneWin.contentView
        let themeViews = themeRoot.map(Self.walkViews) ?? []
        let pockets = themeViews.filter {
            String(describing: type(of: $0)).contains("ScrollPocket") && !$0.isHiddenOrHasHiddenAncestor
        }
        let titlebarBackgrounds = themeViews.filter {
            String(describing: type(of: $0)).contains("NSTitlebarBackgroundView") && !$0.isHiddenOrHasHiddenAncestor
        }
        #expect(!pockets.isEmpty || !titlebarBackgrounds.isEmpty,
                "独立窗真实窗口层级滚动后应命中 ScrollPocket 或可见标题栏背景")
        for pocket in pockets {
            #expect((pocket.layer?.opacity ?? Float(pocket.alphaValue)) > 0.01)
        }
        for background in titlebarBackgrounds {
            #expect((background.layer?.opacity ?? Float(background.alphaValue)) > 0.01)
        }
        standaloneDoc.edited(range: NSRange(location: 0, length: 0), replacement: "Edit ")
        #expect(await Self.waitUntil { standaloneDoc.dirty })
        standaloneCtrl.syncWindowProperties()
        #expect(standaloneWin.isDocumentEdited == standaloneDoc.dirty)
    }
}
