import AppKit
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct CloseTests {
    init() { TestWindowSupport.ensureBackgroundHost() }

    @Test func closeTabKeepsTabAndDocumentEditableWhenNothingPersists() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let document = fixture.document
        document.edited(range: NSRange(location: 0, length: 0), replacement: "未存")
        fixture.makeUnwritable()

        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "note.md", document: document, loading: false)]
        workspace.selected = "note.md"
        var prompts = 0
        workspace.promptUnsaved = { notes, quitting in
            prompts += 1
            #expect(notes == ["note.md"])
            #expect(!quitting)
            return .cancel
        }

        #expect(await document.prepareToClose() == .unsaved)
        workspace.closeTab("note.md")
        #expect(document.isClosingTab)
        for _ in 0..<500 where prompts == 0 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(prompts == 1)
        #expect(!document.isClosingTab)
        #expect(workspace.tabs.map(\.path) == ["note.md"])
        #expect(workspace.selected == "note.md")

        // 取消后文档没有被置为 closed：修好权限还能正常保存和关闭。
        fixture.makeWritable()
        #expect(await document.prepareToClose() == .persisted)
        workspace.closeTab("note.md")
        for _ in 0..<500 where !workspace.tabs.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        #expect(workspace.tabs.isEmpty)
    }

    @Test func closingTabWaitsForLastEditAfterDelayedSave() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let document = fixture.document
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "note.md", document: document, loading: false)]
        workspace.selected = "note.md"
        let host = NoteText.Host()
        let container = NSView(frame: NSRect(x: 0, y: 0, width: 700, height: 500))
        host.container = container
        defer { host.destroy() }
        host.update(NoteText(text: document.text, path: "note.md", vault: fixture.vault.path,
                                       fontSize: 15, service: workspace.diagrams, core: fixture.core,
                                       document: document, remember: { _, _ in }))
        let editor = try #require(host.surface?.editor.view)
        for _ in 0..<100 where !editor.isEditable { try await Task.sleep(for: .milliseconds(10)) }
        #expect(editor.isEditable)
        document.edited(range: NSRange(location: 0, length: 0), replacement: "A")
        var barrier: CheckedContinuation<Void, Never>?
        var saves = 0
        document.afterCloseIO = {
            saves += 1
            if saves == 1 { await withCheckedContinuation { barrier = $0 } }
        }
        workspace.closeTab()
        #expect(!editor.isEditable)
        #expect(document.isClosingTab)
        #expect(workspace.closingTabs.contains("note.md"))
        for _ in 0..<200 where barrier == nil { try await Task.sleep(for: .milliseconds(10)) }
        let pending = try #require(barrier)
        #expect(workspace.tabs.count == 1)
        // 第一轮 I/O 确实已落盘，但主线程还未消费结果。模拟冻结前已排队的最后一笔编辑。
        let first = try? String(contentsOf: fixture.url, encoding: .utf8)
        #expect(first == "A原文\n")
        document.edited(range: NSRange(location: 1, length: 0), replacement: "B")
        pending.resume()
        for _ in 0..<200 where !workspace.tabs.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        #expect(workspace.tabs.isEmpty)
        #expect(saves == 2)
        #expect(try String(contentsOf: fixture.url, encoding: .utf8) == "AB原文\n")
    }

    @Test func batchClosePersistsTabThatFinishedLoadingDuringAnotherSave() async throws {
        let slow = try Fixture()
        let loading = try Fixture()
        defer { slow.cleanup(); loading.cleanup() }
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "loading.md", document: nil, loading: true),
                          NoteTab(path: "slow.md", document: slow.document, loading: false)]
        workspace.selected = "slow.md"
        slow.document.afterCloseIO = { [weak workspace] in
            guard let workspace else { return }
            workspace.tabs[0].document = loading.document
            workspace.tabs[0].loading = false
            loading.document.edited(range: NSRange(location: 0, length: 0), replacement: "B")
        }
        workspace.closeAllTabs()
        #expect(slow.document.isClosingTab)
        for _ in 0..<200 where !workspace.tabs.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        #expect(workspace.tabs.isEmpty)
        #expect(try String(contentsOf: loading.url, encoding: .utf8) == "B原文\n")
    }

    @Test func closeTabClosesWhenRecoveryDraftWasPersisted() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let document = fixture.document
        document.edited(range: NSRange(location: 0, length: 0), replacement: "恢复稿")
        // 笔记只读、恢复稿可写：最新正文已经安全落盘，不需要打扰用户。
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: fixture.url.path)

        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "note.md", document: document, loading: false)]
        workspace.selected = "note.md"
        var prompts = 0
        workspace.promptUnsaved = { _, _ in
            prompts += 1
            return .cancel
        }

        #expect(await document.prepareToClose() == .recoveryDraft)
        workspace.closeTab("note.md")
        for _ in 0..<500 where !workspace.tabs.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        #expect(prompts == 0)
        #expect(workspace.tabs.isEmpty)
    }

    @MainActor
    final class Fixture {
        let directory: URL
        let vault: URL
        let url: URL
        let cache: URL
        let core: WorkspaceCore
        let document: NoteDocument
        private let recovery: URL

        init() throws {
            directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            vault = directory.appendingPathComponent("vault")
            cache = directory.appendingPathComponent("cache")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            url = vault.appendingPathComponent("note.md")
            try Data("原文\n".utf8).write(to: url)
            core = try WorkspaceCore.inDirectories(config: directory.appendingPathComponent("config").path,
                                                   cache: cache.path)
            recovery = cache.appendingPathComponent("recovery")
            try FileManager.default.createDirectory(at: recovery, withIntermediateDirectories: true)
            let session = try core.openDocument(vault: vault.path, path: "note.md")
            document = NoteDocument(io: DocumentIO(session: session, url: url), initial: try session.initial())
        }

        func makeUnwritable() {
            try? FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: recovery.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: vault.path)
        }

        func makeWritable() {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: vault.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: recovery.path)
        }

        func cleanup() {
            makeWritable()
            try? FileManager.default.removeItem(at: directory)
        }
    }
}
