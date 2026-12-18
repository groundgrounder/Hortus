import AppKit
import HortusApple
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M32dTests {
    @Test func dockItemsKeepOrderAndRouteActionsWithoutActivation() throws {
        TestWindowSupport.ensureBackgroundHost()
        let coreTitles = ["New Note…", "Open Folder…", "Open File…"].map { L10n.string($0) }
        var calls: [String] = []
        let openFolder = { calls.append("folder") }
        let openFile = { calls.append("file") }
        let openRecent = { (path: String) in calls.append(path) }
        let empty = DockMenuBuilder.buildMenu(
            recent: [], newNote: nil, openFolder: openFolder, openFile: openFile, openRecent: openRecent
        )
        #expect(empty.items.map(\.title) == coreTitles)
        #expect(empty.items.map(\.isEnabled) == [false, true, true])

        let home = FileManager.default.homeDirectoryForCurrentUser
        let folders = ["work/notes", "personal/notes", "books", "projects", "tasks", "ideas", "archive"]
        let recent = folders.map { VaultState(path: home.appendingPathComponent($0).path, tabs: []) }
        let menu = DockMenuBuilder.buildMenu(
            recent: recent, newNote: { calls.append("note") },
            openFolder: openFolder, openFile: openFile, openRecent: openRecent
        )
        #expect(menu.items.count == 11)
        #expect(menu.items.prefix(3).map(\.title) == coreTitles)
        #expect(menu.items[3].isSeparatorItem)
        #expect(menu.items[4].isSectionHeader)
        #expect(menu.items[4].title == L10n.string("Recent Folders"))
        #expect(menu.items.dropFirst(5).map(\.title) == ["notes — ~/work", "notes — ~/personal", "books", "projects", "tasks", "ideas"])
        #expect(menu.items.dropFirst(5).map(\.toolTip) == folders.prefix(6).map { "~/\($0)" })
        #expect(RecentFolderMenuFormatting.displayItems(for: recent).count == 7)

        let wasActive = NSApp.isActive
        for index in [0, 1, 2, 6] {
            let item = menu.items[index]
            let action = try #require(item.action)
            #expect(NSApp.sendAction(action, to: item.target, from: item))
        }
        #expect(calls == ["note", "folder", "file", recent[1].path])
        #expect(NSApp.isActive == wasActive)
        #expect(InspectionWindowPolicy.isBackground)
    }

    @Test func dockAvailabilityAndRecentActionUseLiveApplicationRecords() async throws {
        let fixture = try Fixture()
        let app = await fixture.application()
        let delegate = AppDelegate()
        delegate.application = app
        #expect(delegate.applicationDockMenu(NSApp)?.items[0].isEnabled == false)
        let looseFile = try fixture.write("loose/note.md", "# Loose")
        await app.openExternalURLs([looseFile])
        #expect(app.activeStandalone != nil)
        #expect(delegate.applicationDockMenu(NSApp)?.items[0].isEnabled == false)

        let folder = try fixture.directory("folder")
        let record = try #require(await app.openFolderReturningRecord(folder.path))
        let standalone = try #require(app.standaloneRecords.first)
        app.becameActiveStandalone(standalone)
        let menu = try #require(delegate.applicationDockMenu(NSApp))
        #expect(menu.items[0].isEnabled)
        let item = try #require(menu.items.last)
        #expect(item.title == "folder")
        #expect(NSApp.sendAction(try #require(item.action), to: item.target, from: item))
        try await settle { app.activeStandalone == nil }
        #expect(app.active === record)
        record.closing = true
        #expect(delegate.applicationDockMenu(NSApp)?.items[0].isEnabled == false)
        record.closing = false
        await fixture.shutdown(app)
    }

    @Test func clearedHistoryStaysEmptyAcrossLayoutSavesDetachAndShutdownUntilExplicitOpen() async throws {
        let fixture = try Fixture()
        let app = await fixture.application()
        let firstFolder = try fixture.directory("first")
        let secondFolder = try fixture.directory("second")
        let newFolder = try fixture.directory("new")
        let first = try #require(await app.openFolderReturningRecord(firstFolder.path))
        let second = try #require(await app.openFolderReturningRecord(secondFolder.path))
        await app.persistSession()
        #expect(try fixture.session().recent.count == 2)

        app.clearRecent()
        #expect(app.recent.isEmpty)
        app.becameActive(first)
        app.layoutChanged(first.workspace)
        #expect(app.snapshot().recent.isEmpty)
        #expect(app.snapshot().windows?.count == 2)
        await app.persistSession()
        #expect(try fixture.session().recent.isEmpty)
        #expect(try fixture.session().windows?.count == 2)

        await app.detach(first.workspace)
        await app.persistSession()
        #expect(try fixture.session().recent.isEmpty)
        #expect(try fixture.session().windows?.count == 1)
        await fixture.shutdown(app)
        #expect(try fixture.session().recent.isEmpty)
        #expect(try fixture.session().windows?.map(\.path) == [second.workspace.root].compactMap { $0 })
        #expect(FileManager.default.fileExists(atPath: fixture.cache.appendingPathComponent("session.toml").path))

        let restarted = await fixture.application()
        await restarted.start(arguments: ["Hortus"], core: fixture.core)
        #expect(restarted.initial.workspace.root == second.workspace.root)
        #expect(restarted.snapshot().recent.isEmpty)
        let opened = try #require(await restarted.openFolderReturningRecord(newFolder.path))
        #expect(restarted.snapshot().recent.map(\.path) == [opened.workspace.root].compactMap { $0 })
        let reopened = try #require(await restarted.openFolderReturningRecord(secondFolder.path))
        await restarted.persistSession()
        #expect(try fixture.session().recent.map(\.path) == [reopened.workspace.root, opened.workspace.root].compactMap { $0 })
        await fixture.shutdown(restarted)
    }

    @Test func sevenWindowAndEditorStatesAndFinderRouting() async throws {
        let fixture = try Fixture()
        let app = await fixture.application()
        #expect(!HortusCommandAvailability(application: app).canRevealInFinder)
        let markdown = try fixture.write("folder/note.md", "# Note\n\nBody")
        _ = try fixture.write("folder/note.txt", "Body")
        let loneMarkdown = try fixture.write("loose/note.md", "# Loose")
        let loneTOML = try fixture.write("loose/config.toml", "name = 'test'")
        let record = try #require(await app.openFolderReturningRecord(markdown.deletingLastPathComponent().path))
        let workspace = record.workspace

        func check(
            standalone: Bool = false, note: Bool, markdown: Bool, reading: Bool = false,
            formatCount: Int, sourceLocation: SourceLocation = #_sourceLocation
        ) {
            let availability = HortusCommandAvailability(application: app)
            let target = MarkdownMenuTarget(application: app)
            #expect(availability.isStandalone == standalone, sourceLocation: sourceLocation)
            #expect(availability.canRevealInFinder, sourceLocation: sourceLocation)
            #expect(availability.canOpenContainingFolder == standalone, sourceLocation: sourceLocation)
            #expect(availability.canNewNote == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canNewFolder == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canCloseAllTabs == (!standalone && note), sourceLocation: sourceLocation)
            #expect(availability.canSave == note, sourceLocation: sourceLocation)
            #expect(availability.canQuickOpen == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canSearchNotes == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canToggleView == note, sourceLocation: sourceLocation)
            #expect(availability.isReading == reading, sourceLocation: sourceLocation)
            #expect(availability.canToggleSourceMode == markdown, sourceLocation: sourceLocation)
            #expect(!availability.isSourceMode, sourceLocation: sourceLocation)
            #expect(!availability.canFocusDiagram, sourceLocation: sourceLocation)
            #expect(availability.canCopyMarkdownSource == (markdown && reading), sourceLocation: sourceLocation)
            #expect(availability.canFormat == (formatCount > 0), sourceLocation: sourceLocation)
            #expect(availability.canAlignTableSource == (formatCount == 25), sourceLocation: sourceLocation)
            #expect(MarkdownFormatAction.allActions.filter { target.canFormat($0) }.count == formatCount,
                    sourceLocation: sourceLocation)
            #expect(availability.canToggleLeftSidebar == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canToggleRightSidebar == (!standalone || markdown), sourceLocation: sourceLocation)
            #expect(availability.canResetLayout == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canShowPanels == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canShowAgent == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canNewAgentSession == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canAttachCurrentNoteToAgent == (!standalone && note), sourceLocation: sourceLocation)
            #expect(!availability.canAttachSelectionToAgent, sourceLocation: sourceLocation)
            #expect(availability.canShowTerminal == !standalone, sourceLocation: sourceLocation)
            #expect(!availability.canClearTerminal, sourceLocation: sourceLocation)
            #expect(availability.canNewShell == !standalone, sourceLocation: sourceLocation)
            #expect(availability.canSendNotePathToTerminal == (!standalone && note), sourceLocation: sourceLocation)
            #expect(!availability.canSendSelectionToTerminal, sourceLocation: sourceLocation)
        }

        var revealed: [URL] = []
        app.revealInFinderHandler = { revealed.append($0) }
        check(note: false, markdown: false, formatCount: 0)
        app.revealInFinder()
        workspace.openNote("note.md")
        try await settle { workspace.current?.document != nil }
        let document = try #require(workspace.current?.document)
        document.reading = true
        check(note: true, markdown: true, reading: true, formatCount: 0)
        app.revealInFinder()
        document.reading = false
        check(note: true, markdown: true, formatCount: 25)
        document.formatToolbarState.update(isEditingTableCell: true)
        check(note: true, markdown: true, formatCount: 8)
        document.formatToolbarState.update(isEditingTableCell: false)
        workspace.openNote("note.txt")
        try await settle { workspace.current?.document?.isPlainText == true }
        workspace.current?.document?.reading = false
        check(note: true, markdown: false, formatCount: 0)

        await app.openExternalURLs([loneMarkdown])
        let standalone = try #require(app.activeStandalone)
        standalone.document.reading = false
        check(standalone: true, note: true, markdown: true, formatCount: 25)
        app.revealInFinder()
        await app.openExternalURLs([loneTOML])
        let toml = try #require(app.activeStandalone)
        toml.document.reading = false
        check(standalone: true, note: true, markdown: false, formatCount: 0)
        app.revealInFinder()
        #expect(revealed.map(\.path) == [
            markdown.deletingLastPathComponent(), markdown, loneMarkdown, loneTOML,
        ].compactMap { StandalonePathFormatting.realPath(for: $0.path) })

        app.becameActiveStandalone(standalone)
        #expect(await standalone.openContainingFolder())
        #expect(!app.standaloneRecords.contains { $0 === standalone })
        #expect(app.records.contains { $0.workspace.root == standalone.parentDir })
        await fixture.shutdown(app)
    }

    @Test func markdownActionsRouteToMountedTextAndYieldShortcutsOutsideIt() async throws {
        let fixture = try Fixture()
        let app = await fixture.application()
        let unalignedTable = "| A | BB |\n| --- | --- |\n| x | y |"
        let source = "# Heading\n\n- [ ] Task\n\n" + unalignedTable + "\n"
        let path = try fixture.write("loose/note.md", source)
        await app.openExternalURLs([path])
        let controller = try #require(app.activeStandalone)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 760, height: 540),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: StandaloneWindowRoot(application: app, controller: controller))
        TestWindowSupport.present(window)
        defer { window.close() }

        controller.document.reading = true
        try await settle { controller.textView?.isReading == true && !(controller.textView?.string.isEmpty ?? true) }
        let reader = try #require(controller.textView)
        reader.selectAll(nil)
        let clipboard = NSPasteboard.general
        let savedItems = clipboard.pasteboardItems?.map { item in
            item.types.compactMap { type in item.data(forType: type).map { (type, $0) } }
        } ?? []
        MarkdownMenuTarget(application: app).copyMarkdownSource()
        let copied = clipboard.string(forType: .string)
        clipboard.clearContents()
        clipboard.writeObjects(savedItems.map { types in
            let item = NSPasteboardItem()
            for (type, data) in types { item.setData(data, forType: type) }
            return item
        })
        #expect(copied?.contains("# Heading") == true)

        controller.document.reading = false
        try await settle { controller.textView?.isEditable == true && controller.textView?.isReading == false }
        let editor = try #require(controller.textView)
        let target = MarkdownMenuTarget(application: app)
        let otherField = ShortcutResponder(frame: .zero)
        window.contentView?.addSubview(otherField)
        let cell = TableCellEditorTextView()
        cell.hostTextView = editor
        #expect(target.editorForMenuAction(eventType: .keyDown, firstResponder: otherField) == nil)
        #expect(target.editorForMenuAction(eventType: .keyDown, firstResponder: editor) === editor)
        #expect(target.editorForMenuAction(eventType: .keyDown, firstResponder: cell) === editor)
        #expect(target.editorForMenuAction(eventType: .leftMouseUp, firstResponder: otherField) === editor)

        let menu = NSMenu()
        let format = NSMenu(title: "Format")
        let heading = NSMenuItem()
        heading.submenu = format
        menu.addItem(heading)
        format.addItem(NSMenuItem(title: L10n.string("Toggle Task"), action: nil, keyEquivalent: "\r"))
        let bold = NSMenuItem(title: MarkdownFormatAction.bold.localizedTitle, action: nil, keyEquivalent: "b")
        format.addItem(bold)
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: "b",
            charactersIgnoringModifiers: "b", isARepeat: false, keyCode: 11
        ))
        #expect(!FormatMenuShortcuts.route(event, in: menu, target: target, firstResponder: editor))
        #expect(bold.keyEquivalent == "b")
        #expect(!FormatMenuShortcuts.route(event, in: menu, target: target, firstResponder: otherField))
        #expect(bold.keyEquivalent.isEmpty)
        #expect(!menu.performKeyEquivalent(with: event))
        try await settle { bold.keyEquivalent == "b" }

        try #require(window.makeFirstResponder(otherField))
        let commands: [(String, NSEvent.ModifierFlags)] = [("\r", .command), ("t", [.command, .option, .shift])]
        for (key, modifiers) in commands {
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: key,
                charactersIgnoringModifiers: key, isARepeat: false, keyCode: 0
            ))
            #expect(FormatMenuShortcuts.route(event, in: menu, target: target, firstResponder: otherField))
        }
        #expect(otherField.keys == commands.map(\.0))

        editor.setSelectedRange(NSRange(location: 2, length: 7))
        target.perform(.bold)
        #expect(editor.string.contains("**Heading**"))
        let task = (editor.string as NSString).range(of: "Task")
        try #require(task.location != NSNotFound)
        editor.setSelectedRange(NSRange(location: task.location, length: 0))
        target.toggleTask()
        #expect(editor.string.contains("- [x] Task"))

        let tableStart = (editor.string as NSString).range(of: "| A |").location
        try #require(tableStart != NSNotFound)
        editor.setSelectedRange(NSRange(location: tableStart + 2, length: 0))
        target.alignTableSource()
        try await settle { !editor.string.contains(unalignedTable) }
        #expect(editor.string.contains("| A   | BB  |"))

        editor.setSelectedRange(NSRange(location: editor.sourceUTF16Length, length: 0))
        editor.editingCoordinator?.mediaSelectionChanged()
        try await settle { editor.mediaViews.contains { $0.tableCanvas != nil } }
        let table = try #require(editor.mediaViews.first { $0.tableCanvas != nil })
        editor.tableEditor.beginEditing(mediaView: table, row: 1, column: 0)
        try #require(editor.tableEditor.isActive)
        try await settle { controller.document.formatToolbarState.isEditingTableCell && target.canFormat(.bold) }
        let cellEditor = editor.tableEditor.cellEditor
        cellEditor.setSelectedRange(NSRange(location: 0, length: (cellEditor.string as NSString).length))
        target.perform(.bold)
        #expect(cellEditor.string.contains("**x**"))
        #expect(!target.canFormat(.heading1))
        #expect(!target.canFormatBlocks)
        cellEditor.setMarkedText("pin", selectedRange: NSRange(location: 3, length: 0),
                                 replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(cellEditor.isComposing)
        #expect(target.editorForMenuAction(eventType: .keyDown, firstResponder: cellEditor) == nil)
        cellEditor.unmarkText()
        editor.tableEditor.endSession(commit: false, moveCaretTo: nil, restoreFocus: false)
        controller.focusSession = DiagramFocusSession(
            note: "note.md", vault: controller.parentDir, ordinal: 0, document: controller.document,
            reading: false, selection: editor.selectedRange(), scroll: .zero, initial: nil
        )
        #expect(!MarkdownMenuTarget(application: app).canFormat)
        controller.focusSession = nil
        await fixture.shutdown(app)
    }

    @Test func showPanelsToolbarLabelsAgentAndHelpUseTheirNativeRoutes() async throws {
        let fixture = try Fixture()
        let app = await fixture.application()
        let note = try fixture.write("folder/note.md", "# Note")
        let record = try #require(await app.openFolderReturningRecord(note.deletingLastPathComponent().path))
        let workspace = record.workspace
        #expect(Workspace.menuPanels == [.files, .search, .tags, .outline, .backlinks, .changes])
        for panel in Workspace.menuPanels {
            workspace.showMenuPanel(panel)
            let (region, index) = try #require(record.layout.locateTool(.tool(panel)))
            #expect(record.layout.isShown(region))
            #expect(record.layout.groups(in: region)[index].selected == .tool(panel))
        }

        app.applyShowToolbarLabels(true)
        #expect(app.showToolbarLabels)
        #expect(app.userDefaults.bool(forKey: ApplicationWorkspace.showToolbarLabelsDefaultsKey))
        app.applyShowToolbarLabels(false)
        #expect(!app.showToolbarLabels)

        workspace.openNote("note.md")
        try await settle { workspace.current?.document != nil }
        let document = try #require(workspace.current?.document)
        document.reading = false
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 760, height: 540),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: NoteText(
            text: document.text, path: "note.md", vault: try #require(workspace.root), fontSize: 15,
            service: DiagramService(), core: fixture.core, document: document, remember: { _, _ in }
        ))
        TestWindowSupport.present(window)
        defer { window.close() }
        try await settle { document.mountedTextView?.sourceUTF16Length == (document.text as NSString).length }
        let editor = try #require(document.mountedTextView)
        try #require(window.makeFirstResponder(editor))
        editor.setSelectedRange(NSRange(location: 0, length: 0))
        #expect(!HortusCommandAvailability(application: app).canAttachSelectionToAgent)
        workspace.attachCurrentNoteToAgentFromMenu()
        #expect(workspace.agentPanel.contextChips.count == 1)
        editor.setSelectedRange(NSRange(location: 2, length: 4))
        #expect(HortusCommandAvailability(application: app).canAttachSelectionToAgent)
        workspace.attachSelectionToAgentFromMenu(window: window)
        #expect(workspace.agentPanel.contextChips.count == 2)
        workspace.newAgentSessionFromMenu()
        try await settle { workspace.agentPanel.contextChips.isEmpty }
        let (region, index) = try #require(record.layout.locateTool(.tool(.agent)))
        #expect(record.layout.isShown(region))
        #expect(record.layout.groups(in: region)[index].selected == .tool(.agent))

        var opened: [URL] = []
        let resourceRoot = try fixture.directory("Help.bundle/Contents/Resources")
        try """
        <?xml version="1.0" encoding="UTF-8"?>
        <plist version="1.0"><dict><key>CFBundleIdentifier</key><string>test.hortus.help</string></dict></plist>
        """.write(to: resourceRoot.deletingLastPathComponent().appendingPathComponent("Info.plist"),
                  atomically: true, encoding: .utf8)
        let bundle = try #require(Bundle(url: resourceRoot.deletingLastPathComponent().deletingLastPathComponent()))
        let actions = HelpMenuActions(bundle: bundle, openURLHandler: { opened.append($0) })
        #expect(actions.url(for: .license) == nil)
        #expect(actions.url(for: .thirdPartyLicenses) == nil)
        actions.open(.license)
        actions.open(.thirdPartyLicenses)
        #expect(opened.isEmpty)
        actions.open(.repository)
        actions.open(.issues)
        #expect(opened.map(\.absoluteString) == [
            "https://github.com/groundgrounder/Hortus", "https://github.com/groundgrounder/Hortus/issues",
        ])

        let builtResources = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../build/Hortus.app").standardizedFileURL
        let builtBundle = try #require(Bundle(url: builtResources))
        let packagedActions = HelpMenuActions(bundle: builtBundle, openURLHandler: { opened.append($0) })
        packagedActions.open(.license)
        packagedActions.open(.thirdPartyLicenses)
        #expect(opened.suffix(2).map(\.lastPathComponent) == ["LICENSE.txt", "ThirdPartyNotices.txt"])
        await fixture.shutdown(app)
    }

    private func settle(_ predicate: () -> Bool) async throws {
        for _ in 0..<500 {
            if predicate() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(predicate(), "Timed out waiting for native menu or editor state")
    }

    private final class ShortcutResponder: NSView {
        override var acceptsFirstResponder: Bool { true }
        var keys: [String] = []
        override func keyDown(with event: NSEvent) {
            if let key = event.charactersIgnoringModifiers { keys.append(key) }
        }
    }

    private final class Fixture {
        let root: URL
        let cache: URL
        let core: WorkspaceCore
        let defaultsName = "hortus.m32d.\(UUID().uuidString)"

        @MainActor
        init() throws {
            root = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m32d-\(UUID().uuidString)")
            cache = root.appendingPathComponent("cache")
            let previousDataDir = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", root.appendingPathComponent("data").path, 1)
            defer {
                if let previousDataDir {
                    setenv("HORTUS_DATA_DIR", previousDataDir, 1)
                } else {
                    unsetenv("HORTUS_DATA_DIR")
                }
            }
            core = try WorkspaceCore.inDirectories(config: root.appendingPathComponent("config").path, cache: cache.path)
        }

        deinit {
            UserDefaults.standard.removePersistentDomain(forName: defaultsName)
            try? FileManager.default.removeItem(at: root)
        }

        func directory(_ path: String) throws -> URL {
            let url = root.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            return url
        }

        func write(_ path: String, _ contents: String) throws -> URL {
            let url = root.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try contents.write(to: url, atomically: true, encoding: .utf8)
            return url
        }

        func session() throws -> SessionState {
            try JSONDecoder().decode(SessionState.self, from: Data(core.sessionJson().utf8))
        }

        @MainActor
        func application() async -> ApplicationWorkspace {
            TestWindowSupport.ensureBackgroundHost()
            let app = ApplicationWorkspace(userDefaults: UserDefaults(suiteName: defaultsName)!)
            await app.bootstrapCoreIfNeeded(core: core)
            return app
        }

        @MainActor
        func shutdown(_ app: ApplicationWorkspace) async {
            await withCheckedContinuation { continuation in
                app.beginShutdownCleanup { continuation.resume() }
            }
        }
    }
}
