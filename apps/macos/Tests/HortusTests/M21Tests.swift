import AppKit
import HortusApple
import HortusCore
import Observation
import Synchronization
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M21Tests {
    // MARK: - ⌘W 路由

    /// 只记录调用次数，不真的关闭窗口。
    final class CloseSpyWindow: NSWindow {
        var performCloseCount = 0
        override func performClose(_ sender: Any?) { performCloseCount += 1 }
    }

    private func makeWindow() -> CloseSpyWindow {
        let window = CloseSpyWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 200),
                                    styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        return window
    }

    @Test func shortcutClosesSelectedTabWithoutClosingWindow() throws {
        let application = ApplicationWorkspace()
        let record = application.initial
        let window = makeWindow()
        record.window = window
        record.workspace.tabs = [NoteTab(path: "a.md", loading: false)]
        record.workspace.selected = "a.md"

        switch CloseCommandRouter.target(for: window, in: application) {
        case let .tab(workspace, path):
            #expect(workspace === record.workspace)
            #expect(path == "a.md")
        case .window, .none:
            Issue.record("⌘W 在有选中标签时必须路由到标签")
        }

        CloseCommandRouter.perform(window: window, in: application)
        #expect(record.workspace.tabs.isEmpty)
        #expect(window.performCloseCount == 0)
    }

    @Test func shortcutClosesWorkspaceWindowWhenNoTabsAreOpen() throws {
        let application = ApplicationWorkspace()
        let record = application.initial
        let window = makeWindow()
        record.window = window

        switch CloseCommandRouter.target(for: window, in: application) {
        case .window: break
        case .tab, .none:
            Issue.record("无标签的主工作区窗口必须路由到关窗")
        }

        CloseCommandRouter.perform(window: window, in: application)
        #expect(window.performCloseCount == 1)
    }

    @Test func shortcutOnAuxiliaryWindowNeverTouchesWorkspaceTabs() throws {
        let application = ApplicationWorkspace()
        let record = application.initial
        let mainWindow = makeWindow()
        record.window = mainWindow
        record.workspace.tabs = [NoteTab(path: "a.md", loading: false)]
        record.workspace.selected = "a.md"
        // 设置、关于等辅助窗口不注册为窗口记录。
        let settingsWindow = makeWindow()

        switch CloseCommandRouter.target(for: settingsWindow, in: application) {
        case .window: break
        case .tab, .none:
            Issue.record("辅助窗口必须路由到关闭自身")
        }

        CloseCommandRouter.perform(window: settingsWindow, in: application)
        #expect(settingsWindow.performCloseCount == 1)
        #expect(mainWindow.performCloseCount == 0)
        #expect(record.workspace.tabs.map(\.path) == ["a.md"])
        #expect(record.workspace.selected == "a.md")
    }

    @Test func noKeyWindowIsANoOp() {
        let application = ApplicationWorkspace()
        switch CloseCommandRouter.target(for: nil, in: application) {
        case .none: break
        case .tab, .window:
            Issue.record("没有目标窗口时不能关闭任何东西")
        }
        CloseCommandRouter.perform(window: nil, in: application)
    }

    // MARK: - 菜单快捷键契约

    @Test func closeAndReplaceMenuShortcutsAreConsistent() {
        #expect(MenuShortcutSpec.findAndReplace.key == "h")
        #expect(MenuShortcutSpec.findAndReplace.modifiers == [.shift, .command])
        #expect(MenuShortcutSpec.closeTab.key == "w")
        #expect(MenuShortcutSpec.closeTab.modifiers == .command)
        #expect(MenuShortcutSpec.closeWindow.key == "w")
        #expect(MenuShortcutSpec.closeWindow.modifiers == [.shift, .command])
        #expect(MenuShortcutSpec.closeTab != MenuShortcutSpec.closeWindow)

        let titles = CloseMenuCommand.allCases.map(\.titleKey)
        #expect(titles == ["Close Tab", "Close All Tabs", "Close Window"])
        #expect(CloseMenuCommand.tab.shortcut != nil)
        #expect(CloseMenuCommand.window.shortcut != nil)
        #expect(CloseMenuCommand.allTabs.shortcut == nil)
    }

    @Test func commandWStaysEnabledWithoutTabsAndCloseAllFollowsTabs() {
        let application = ApplicationWorkspace()
        let window = makeWindow()
        #expect(application.initial.workspace.selected == nil)
        // 有可关闭窗口时 ⌘W 绝不被选中标签为空阻断：没有标签就关窗。
        #expect(CloseMenuCommand.tab.isEnabled(application: application, keyWindow: window))
        #expect(CloseMenuCommand.window.isEnabled(application: application, keyWindow: window))
        #expect(!CloseMenuCommand.tab.isEnabled(application: application, keyWindow: nil))
        #expect(!CloseMenuCommand.window.isEnabled(application: application, keyWindow: nil))
        #expect(!CloseMenuCommand.allTabs.isEnabled(application: application))

        application.initial.workspace.tabs = [NoteTab(path: "a.md", loading: false)]
        #expect(CloseMenuCommand.allTabs.isEnabled(application: application))
    }

    @Test func closeShortcutsObserveKeyWindowAvailability() {
        let application = ApplicationWorkspace()
        #expect(application.initial.workspace.tabs.isEmpty)

        for command in [CloseMenuCommand.tab, .window] {
            let changed = Mutex(false)
            let initiallyEnabled = withObservationTracking {
                command.isEnabled(application: application)
            } onChange: {
                changed.withLock { $0 = true }
            }
            #expect(!initiallyEnabled)

            application.hasKeyWindow = true
            #expect(changed.withLock { $0 })
            #expect(command.isEnabled(application: application))
            #expect(!command.isEnabled(application: application, keyWindow: nil))

            application.hasKeyWindow = false
            #expect(!command.isEnabled(application: application))
        }
    }

    // MARK: - 批量关闭

    @Test func closeAllTabsPersistsAndClearsSelection() async throws {
        let fixture = try BatchFixture(names: ["a.md", "b.md", "c.md"])
        defer { fixture.cleanup() }
        fixture.edit("a.md", "A 未存\n")
        fixture.edit("b.md", "B 未存\n")

        fixture.workspace.closeAllTabs()
        try await fixture.settle { fixture.workspace.tabs.isEmpty && !fixture.workspace.preparingClose }

        #expect(fixture.workspace.tabs.isEmpty)
        #expect(fixture.workspace.selected == nil)
        #expect(fixture.workspace.closingTabs.isEmpty)
        let a = try fixture.disk("a.md")
        let b = try fixture.disk("b.md")
        #expect(a.contains("A 未存"))
        #expect(b.contains("B 未存"))
    }

    @Test func closeOtherTabsKeepsTargetTabSelectedAndUntouched() async throws {
        let fixture = try BatchFixture(names: ["keep.md"])
        defer { fixture.cleanup() }
        fixture.workspace.tabs += [NoteTab(path: "a.md", loading: false), NoteTab(path: "b.md", loading: false)]
        fixture.edit("keep.md", "保留未存\n")
        let keepDocument = try #require(fixture.documents["keep.md"])
        try fixture.makeUnwritable()
        fixture.workspace.selected = "a.md"

        fixture.workspace.closeOtherTabs(keeping: "keep.md")
        try await fixture.settle { fixture.workspace.tabs.map(\.path) == ["keep.md"] && !fixture.workspace.preparingClose }

        #expect(fixture.workspace.tabs.map(\.path) == ["keep.md"])
        #expect(fixture.workspace.selected == "keep.md")
        #expect(fixture.workspace.tabs.first?.document === keepDocument)
        #expect(keepDocument.dirty)
        let untouched = try fixture.disk("keep.md")
        #expect(untouched == "原文\n")
        #expect(fixture.workspace.closingTabs.isEmpty)
    }

    @Test func closeOtherTabsIsNoOpForSingleOrMissingTab() throws {
        let single = try BatchFixture(names: ["only.md"])
        defer { single.cleanup() }
        single.workspace.closeOtherTabs(keeping: "only.md")
        #expect(single.workspace.tabs.map(\.path) == ["only.md"])
        #expect(!single.workspace.preparingClose)

        let multiple = try BatchFixture(names: ["a.md", "b.md"])
        defer { multiple.cleanup() }
        multiple.workspace.closeOtherTabs(keeping: "missing.md")
        #expect(multiple.workspace.tabs.map(\.path) == ["a.md", "b.md"])
        #expect(!multiple.workspace.preparingClose)
    }

    @Test func closeAllTabsLocksLoadingTabsForSafeAutoClose() async throws {
        let fixture = try BatchFixture(names: ["loaded.md"])
        defer { fixture.cleanup() }
        fixture.workspace.tabs.insert(NoteTab(path: "loading.md", loading: true), at: 0)
        fixture.workspace.selected = "loaded.md"

        fixture.workspace.closeAllTabs()
        try await fixture.settle { fixture.workspace.tabs.map(\.path) == ["loading.md"] && !fixture.workspace.preparingClose }

        #expect(fixture.workspace.tabs.map(\.path) == ["loading.md"])
        #expect(fixture.workspace.closingTabs == ["loading.md"])
        #expect(fixture.workspace.selected == "loading.md")
    }

    @Test func cancelKeepsTabsUnlockedAndEditable() async throws {
        let fixture = try BatchFixture(names: ["keep.md", "b.md", "a.md"])
        defer { fixture.cleanup() }
        fixture.edit("a.md", "A 未存\n")
        fixture.edit("b.md", "B 未存\n")
        try fixture.makeUnwritable()

        var prompts: [[String]] = []
        fixture.workspace.promptUnsaved = { notes, quitting in
            prompts.append(notes)
            #expect(!quitting)
            return .cancel
        }
        fixture.workspace.selected = "a.md"
        fixture.workspace.closeOtherTabs(keeping: "keep.md")
        try await fixture.settle { !fixture.workspace.preparingClose }

        #expect(prompts == [["b.md", "a.md"]])
        #expect(fixture.workspace.tabs.map(\.path) == ["keep.md", "b.md", "a.md"])
        #expect(fixture.workspace.selected == "a.md")
        #expect(fixture.workspace.closingTabs.isEmpty)
        let document = try #require(fixture.documents["a.md"])
        #expect(document.dirty)
        let stillOnDisk = try fixture.disk("a.md")
        #expect(stillOnDisk == "原文\n")

        // 解除锁定后仍可正常关闭并落盘。
        fixture.makeWritable()
        fixture.workspace.closeTab("a.md")
        try await fixture.settle { !fixture.workspace.tabs.contains { $0.path == "a.md" } }
        let saved = try fixture.disk("a.md")
        #expect(saved.contains("A 未存"))
    }

    @Test func retryPersistsOnlyTheUnsavedTargets() async throws {
        let fixture = try BatchFixture(names: ["a.md", "b.md"])
        defer { fixture.cleanup() }
        fixture.edit("a.md", "A 未存\n")
        fixture.edit("b.md", "B 未存\n")
        try fixture.makeUnwritable()

        var attempts = 0
        fixture.workspace.promptUnsaved = { _, _ in
            attempts += 1
            fixture.makeWritable()
            fixture.documents["a.md"]?.refresh()
            fixture.documents["b.md"]?.refresh()
            return .retry
        }
        fixture.workspace.closeAllTabs()
        try await fixture.settle { fixture.workspace.tabs.isEmpty && !fixture.workspace.preparingClose }

        #expect(attempts == 1)
        #expect(fixture.workspace.tabs.isEmpty)
        let a = try fixture.disk("a.md")
        let b = try fixture.disk("b.md")
        #expect(a.contains("A 未存"))
        #expect(b.contains("B 未存"))
    }

    @Test func discardOnlyAbandonsFailedTargetsAndSparesKeepTab() async throws {
        let fixture = try BatchFixture(names: ["keep.md", "a.md"])
        defer { fixture.cleanup() }
        fixture.edit("keep.md", "保留未存\n")
        fixture.edit("a.md", "A 未存\n")
        let keepDocument = try #require(fixture.documents["keep.md"])
        try fixture.makeUnwritable()

        var prompts: [[String]] = []
        fixture.workspace.promptUnsaved = { notes, _ in
            prompts.append(notes)
            return .discard
        }
        fixture.workspace.selected = "a.md"
        fixture.workspace.closeOtherTabs(keeping: "keep.md")
        try await fixture.settle { fixture.workspace.tabs.map(\.path) == ["keep.md"] && !fixture.workspace.preparingClose }

        #expect(prompts == [["a.md"]])
        #expect(fixture.workspace.tabs.map(\.path) == ["keep.md"])
        #expect(fixture.workspace.selected == "keep.md")
        // 保留标签的文档实例、未保存内容与可编辑状态全部原样。
        #expect(fixture.workspace.tabs.first?.document === keepDocument)
        #expect(keepDocument.dirty)
        let discarded = try fixture.disk("a.md")
        #expect(discarded == "原文\n")
    }

    // MARK: - 标签右键菜单

    private func tabButton(_ workspace: Workspace, path: String) -> TabDragButton.Button {
        let button = TabDragButton.Button()
        button.workspace = workspace
        button.path = path
        return button
    }

    private func rightClickEvent() -> NSEvent {
        NSEvent.mouseEvent(with: .rightMouseDown, location: .zero, modifierFlags: [],
                           timestamp: 0, windowNumber: 0, context: nil,
                           eventNumber: 0, clickCount: 1, pressure: 0)!
    }

    @Test func tabMenuTargetsTheClickedTabAndNeverStartsDrag() async throws {
        let application = ApplicationWorkspace()
        let workspace = application.initial.workspace
        workspace.application = application
        workspace.tabs = ["a.md", "b.md", "c.md"].map { NoteTab(path: $0, loading: false) }
        workspace.selected = "a.md"
        let button = tabButton(workspace, path: "c.md")

        let menu = try #require(button.menu(for: rightClickEvent()))
        let titles = menu.items.filter { !$0.isSeparatorItem }.map(\.title)
        #expect(titles == [
            L10n.string("Split Right"),
            L10n.string("Close Tab"),
            L10n.string("Close Other Tabs"),
            L10n.string("Close All Tabs"),
        ])
        let closeIndex = try #require(menu.items.firstIndex { $0.title == L10n.string("Close Tab") })
        let closeOthersIndex = try #require(menu.items.firstIndex { $0.title == L10n.string("Close Other Tabs") })
        #expect(menu.items[closeOthersIndex].isEnabled)
        // 右键本身不选中、不拖拽标签。
        #expect(workspace.selected == "a.md")
        #expect(application.tabDrags.isEmpty)

        menu.performActionForItem(at: closeIndex)
        try await settle { workspace.tabs.map(\.path) == ["a.md", "b.md"] && !workspace.preparingClose }
        #expect(workspace.tabs.map(\.path) == ["a.md", "b.md"])
        #expect(workspace.selected == "a.md")
        #expect(application.tabDrags.isEmpty)
    }

    @Test func tabMenuClosesOtherTabsAroundTheClickedTab() async throws {
        let workspace = Workspace()
        workspace.tabs = ["a.md", "b.md", "c.md"].map { NoteTab(path: $0, loading: false) }
        workspace.selected = "a.md"
        let button = tabButton(workspace, path: "c.md")
        let menu = try #require(button.menu(for: rightClickEvent()))
        let closeOthersIndex = try #require(menu.items.firstIndex { $0.title == L10n.string("Close Other Tabs") })

        menu.performActionForItem(at: closeOthersIndex)
        try await settle { workspace.tabs.map(\.path) == ["c.md"] && !workspace.preparingClose }
        #expect(workspace.tabs.map(\.path) == ["c.md"])
        #expect(workspace.selected == "c.md")
    }

    @Test func tabMenuDisablesCloseOthersForASingleTab() throws {
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "only.md", loading: false)]
        workspace.selected = "only.md"
        let button = tabButton(workspace, path: "only.md")
        let menu = try #require(button.menu(for: rightClickEvent()))
        menu.update()
        let splitItem = try #require(menu.items.first { $0.title == L10n.string("Split Right") })
        let closeItem = try #require(menu.items.first { $0.title == L10n.string("Close Tab") })
        let closeOthersItem = try #require(menu.items.first { $0.title == L10n.string("Close Other Tabs") })
        let closeAllItem = try #require(menu.items.first { $0.title == L10n.string("Close All Tabs") })
        #expect(!splitItem.isEnabled)
        #expect(!closeOthersItem.isEnabled)
        #expect(closeItem.isEnabled)
        #expect(closeAllItem.isEnabled)

        workspace.tabs.append(NoteTab(path: "another.md", loading: false))
        let multiTabMenu = try #require(button.menu(for: rightClickEvent()))
        multiTabMenu.update()
        let multiSplit = try #require(multiTabMenu.items.first { $0.title == L10n.string("Split Right") })
        let multiCloseOthers = try #require(multiTabMenu.items.first { $0.title == L10n.string("Close Other Tabs") })
        #expect(multiSplit.isEnabled)
        #expect(multiCloseOthers.isEnabled)
    }

    // MARK: - 未保存保护夹具

    @MainActor
    private final class BatchFixture {
        let directory: URL
        let vault: URL
        let cache: URL
        let recovery: URL
        let core: WorkspaceCore
        let workspace = Workspace()
        var documents: [String: NoteDocument] = [:]

        init(names: [String]) throws {
            directory = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m21-\(UUID().uuidString)")
            vault = directory.appendingPathComponent("vault")
            cache = directory.appendingPathComponent("cache")
            recovery = cache.appendingPathComponent("recovery")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: recovery, withIntermediateDirectories: true)
            core = try WorkspaceCore.inDirectories(config: directory.appendingPathComponent("config").path,
                                                   cache: cache.path)
            var tabs: [NoteTab] = []
            for name in names {
                let url = vault.appendingPathComponent(name)
                try Data("原文\n".utf8).write(to: url)
                let session = try core.openDocument(vault: vault.path, path: name)
                let document = NoteDocument(io: DocumentIO(session: session, url: url), initial: try session.initial())
                documents[name] = document
                tabs.append(NoteTab(path: name, document: document, loading: false))
            }
            workspace.tabs = tabs
            workspace.selected = names.first
        }

        func edit(_ name: String, _ text: String) {
            documents[name]?.edited(range: NSRange(location: 0, length: 0), replacement: text)
        }

        func disk(_ name: String) throws -> String {
            try String(contentsOf: vault.appendingPathComponent(name), encoding: .utf8)
        }

        func makeUnwritable() throws {
            for name in documents.keys {
                try FileManager.default.setAttributes([.posixPermissions: 0o444],
                                                      ofItemAtPath: vault.appendingPathComponent(name).path)
            }
            try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: vault.path)
            try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: recovery.path)
        }

        func makeWritable() {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: vault.path)
            for name in documents.keys {
                try? FileManager.default.setAttributes([.posixPermissions: 0o644],
                                                       ofItemAtPath: vault.appendingPathComponent(name).path)
            }
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: recovery.path)
        }

        func cleanup() {
            makeWritable()
            try? FileManager.default.removeItem(at: directory)
        }

        func settle(_ predicate: () -> Bool) async throws {
            for _ in 0..<500 where !predicate() { try await Task.sleep(for: .milliseconds(10)) }
        }
    }

    private func settle(_ predicate: () -> Bool) async throws {
        for _ in 0..<500 where !predicate() { try await Task.sleep(for: .milliseconds(10)) }
    }
}
