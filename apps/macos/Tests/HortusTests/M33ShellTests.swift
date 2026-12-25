import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M33ShellTests {
    private func descendants(_ root: NSView) -> [NSView] {
        [root] + root.subviews.flatMap(descendants)
    }

    private func settle(_ window: NSWindow) async throws {
        try await Task.sleep(for: .milliseconds(240))
        window.layoutIfNeeded()
        window.displayIfNeeded()
    }

    @Test func shutdownWaitsForWatchStartupAndClosesReturnedHandle() throws {
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let started = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let done = DispatchSemaphore(value: 0)
        let handle = try fixture.core.watchStandaloneFile(path: fixture.url.path)
        let controller = StandaloneDocumentController(
            core: fixture.core, displayPath: fixture.url.path, canonicalPath: fixture.url.path,
            parentDir: fixture.vault.path, document: fixture.document,
            openWatcher: {
                started.signal()
                _ = release.wait(timeout: .now() + 5)
                return handle
            }
        )
        #expect(started.wait(timeout: .now() + 2) == .success)
        controller.stopWatchingOnBackground { done.signal() }
        #expect(done.wait(timeout: .now() + 0.05) == .timedOut)
        release.signal()
        // 同步等待期间主线程不运行，关闭必须能独立完成。
        #expect(done.wait(timeout: .now() + 2) == .success)
        #expect(!controller.hasActiveWatcher)
        let closed = DispatchSemaphore(value: 0)
        DispatchQueue.global().async {
            if !handle.waitForChange() { closed.signal() }
        }
        #expect(closed.wait(timeout: .now() + 1) == .success)
        handle.close()
    }

    @Test func standaloneKeepsTrackingSeparatorAndDimsActiveButtons() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let app = ApplicationWorkspace()
        app.core = fixture.core
        await app.openExternalURLs([fixture.url], presentAlerts: false)
        let document = try #require(app.standaloneRecords.first)
        let shell = try #require(app.standaloneWindowControllers[document.id])
        let window = try #require(shell.window)
        let toolbar = try #require(window.toolbar)
        let split = try #require(shell.splitController.splitView as? HortusSplitView)
        let separator = try #require(toolbar.items.first { $0.itemIdentifier == .inspectorTrackingSeparator }
                                    as? NSTrackingSeparatorToolbarItem)
        let defaultIDs = shell.toolbarController.toolbarDefaultItemIdentifiers(toolbar)
        let sepIndex = try #require(defaultIDs.firstIndex(of: .inspectorTrackingSeparator))
        #expect(defaultIDs.count > sepIndex + 2)
        #expect(defaultIDs[sepIndex + 1] == .flexibleSpace)
        #expect(defaultIDs[sepIndex + 2].rawValue == "standalone-toggle-outline")
        #expect(window.delegate === shell && window.contentViewController === shell.splitController)
        #expect(window.minSize == NSSize(width: 620, height: 440))
        #expect(StandaloneToolbarLayout.defaultWindowWidth == 920)
        #expect(StandaloneToolbarLayout.defaultWindowHeight == 760)
        let expectedFrame = window.constrainFrameRect(
            NSRect(origin: window.frame.origin, size: NSSize(width: 920, height: 760)),
            to: window.screen
        )
        #expect(abs(window.frame.width - expectedFrame.width) <= 0.5)
        #expect(abs(window.frame.height - expectedFrame.height) <= 0.5)
        #expect(window.styleMask.contains(.fullSizeContentView))
        #expect(window.toolbarStyle == .unified && window.titleVisibility == .visible)
        #expect(window.title == document.displayFileName)
        #expect(window.subtitle == document.shortenedParentDirectory)
        #expect(!window.titlebarAppearsTransparent && window.titlebarSeparatorStyle == .none)
        #expect(shell.splitController.hostingSizingOptions.allSatisfy { $0.isEmpty })
        #expect(document.focusGuard?.mode == .mainWindow)
        try await settle(window)
        let outlineButton = try #require(toolbar.visibleItems?.first {
            $0.itemIdentifier.rawValue == "standalone-toggle-outline"
        }?.view as? NSButton)
        let collapsedOutlineMaxX = outlineButton.convert(outlineButton.bounds, to: nil).maxX
        #expect(window.frame.width - collapsedOutlineMaxX <= 16)
        document.document.sourceMode = true
        document.document.dirty = true
        document.toggleOutline()
        try await settle(window)
        #expect(!shell.splitController.splitViewItems[1].isCollapsed)
        #expect(window.isDocumentEdited)
        let expandedOutlineMaxX = outlineButton.convert(outlineButton.bounds, to: nil).maxX
        #expect(abs(expandedOutlineMaxX - collapsedOutlineMaxX) <= 1)
        #expect(toolbar.items.first { $0.itemIdentifier.rawValue == "standalone-title" } == nil)
        let edge = split.arrangedSubviews[1].frame.minX
        #expect(split.dividerIndex(at: NSPoint(x: edge, y: split.bounds.midY)) == 0)
        let event = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: split.convert(NSPoint(x: edge, y: split.bounds.midY), to: nil),
            modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
            eventNumber: 1, clickCount: 1, pressure: 1
        ))
        split.trackMouseDown(with: event) {
            #expect(shell.splitController.isUserDraggingDivider)
            split.setPosition(split.bounds.width - 290 - split.dividerThickness, ofDividerAt: 0)
        }
        try await settle(window)
        #expect(abs(document.outlineWidth - 290) <= 1)
        let draggedOutlineMaxX = outlineButton.convert(outlineButton.bounds, to: nil).maxX
        #expect(abs(draggedOutlineMaxX - collapsedOutlineMaxX) <= 1)
        for active in [true, false] {
            NotificationCenter.default.post(name: active ? NSWindow.didBecomeKeyNotification
                : NSWindow.didResignKeyNotification, object: window)
            try await settle(window)
            #expect(shell.toolbarController.activityState.isActive == active)
            for id in ["standalone-open-folder", "standalone-source-mode", "standalone-toggle-view", "standalone-toggle-outline"] {
                let button = try #require(toolbar.visibleItems?.first { $0.itemIdentifier.rawValue == id }?.view as? NSButton)
                #expect(button.refusesFirstResponder && button.bezelStyle == .toolbar)
                #expect(button.bounds.size == NSSize(width: 36, height: 36))
                #expect(button.image?.isTemplate == true)
                #expect(button.alphaValue == 1.0)
                if id == "standalone-source-mode" || id == "standalone-toggle-outline" {
                    let tint = try #require(button.contentTintColor?.usingColorSpace(.sRGB))
                    #expect(active ? tint.alphaComponent > 0.95 : tint.alphaComponent < 0.95)
                } else {
                    #expect(button.contentTintColor == nil)
                }
            }
        }
        app.applyShowToolbarLabels(true)
        try await settle(window)
        #expect(toolbar.displayMode == .iconAndLabel)
        #expect(window.minSize == NSSize(width: 620, height: 440))
        app.applyShowToolbarLabels(false)
        try await settle(window)
        #expect(toolbar.displayMode == .iconOnly)
        #expect(window.minSize == NSSize(width: 620, height: 440))
        document.toggleOutline()
        try await settle(window)
        #expect(shell.splitController.splitViewItems[1].isCollapsed)
        let recollapsedOutlineMaxX = outlineButton.convert(outlineButton.bounds, to: nil).maxX
        #expect(abs(recollapsedOutlineMaxX - collapsedOutlineMaxX) <= 1)
        #expect(toolbar.items.first { $0.itemIdentifier == .inspectorTrackingSeparator } === separator)
        #expect(toolbar.items.first { $0.itemIdentifier.rawValue == "standalone-title" } == nil)
        document.document.dirty = false
        await app.closeStandaloneAfterPromotion(document)
        #expect(app.standaloneWindowControllers.isEmpty)
    }

    @Test func inspectionPreservesLayoutDuringDebounceAndShutdown() async throws {
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let app = ApplicationWorkspace()
        let initial = try JSONEncoder().encode(app.initial.layout.persistedState)
        try fixture.core.saveLayout(json: String(decoding: initial, as: UTF8.self))
        let layoutFile = fixture.directory.appendingPathComponent("config/layout.toml")
        let baseline = try Data(contentsOf: layoutFile)
        await app.start(arguments: ["Hortus", "--sidebar-inspection=metrics.json", "--vault=" + fixture.vault.path],
                        core: fixture.core)
        let template = app.layoutTemplate
        app.initial.layout.size[.left] = 355
        app.initial.layout.visible[.right] = false
        app.layoutChanged(app.initial.workspace)
        app.scheduleLayoutSave()
        try await Task.sleep(for: .milliseconds(350))
        #expect(try Data(contentsOf: layoutFile) == baseline)
        #expect(app.layoutTemplate == template)
        app.initial.layout.visible[.left] = false
        app.layoutChanged(app.initial.workspace)
        await withCheckedContinuation { done in app.beginShutdownCleanup { done.resume() } }
        #expect(try Data(contentsOf: layoutFile) == baseline)
    }

    @Test func interactiveViewsOmitProbesAndInspectionUsesCurrentPanelIdentifiers() throws {
        TestWindowSupport.ensureBackgroundHost()
        let original = InspectionWindowPolicy.modeOverrideForTesting
        defer { InspectionWindowPolicy.modeOverrideForTesting = original }
        for mode in [InspectionWindowMode.interactive, .background] {
            InspectionWindowPolicy.modeOverrideForTesting = mode
            let host = NSHostingView(rootView: Color.clear.frame(width: 80, height: 30).inspectionFrameProbe("test-frame"))
            host.frame = NSRect(x: 0, y: 0, width: 80, height: 30)
            host.layoutSubtreeIfNeeded()
            let probes = descendants(host).compactMap { $0 as? NonInterceptingInspectionFrameView }
            #expect(probes.count == (mode == .interactive ? 0 : 1))
            #expect(probes.allSatisfy { $0.hitTest(.zero) == nil })
        }
        InspectionWindowPolicy.modeOverrideForTesting = original
        for flag in ["--diagram-focus-inspection=", "--knowledge-ui-inspection=", "--sidebar-inspection="] {
            #expect(OpenTargetParser.hasExplicitFolderOrInspectionLaunch(arguments: ["Hortus", flag + "result"]))
        }
        let app = ApplicationWorkspace()
        let shell = app.vaultController(for: app.initial)
        defer { shell.close() }
        let delegate = try #require(shell.splitController.toolbarController)
        let allowed = delegate.toolbarAllowedItemIdentifiers(delegate.toolbar)
        #expect(ShellToolbarController.ItemID.panels.map(\.rawValue) == ["left-panel", "right-panel"])
        #expect(ShellToolbarController.ItemID.panels.allSatisfy { allowed.contains($0) })
        let sources = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Sources/Hortus/Inspection")
        for file in ["MultiWindowInspection", "WorkspaceInspection"] {
            let code = try String(contentsOf: sources.appendingPathComponent(file + ".swift"), encoding: .utf8)
            #expect(!code.contains("bottom-panel"))
            #expect(code.contains("ShellToolbarController.ItemID."))
        }
    }

    @Test func narrowWindowKeepsActiveTabAndNativePickerSwitchesToHiddenTabs() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let paths = (1...12).map { "Section \($0).md" }
        for path in paths {
            try Data("# Section\n".utf8).write(to: fixture.vault.appendingPathComponent(path))
        }
        let app = ApplicationWorkspace()
        await app.start(arguments: ["--vault=" + fixture.vault.path], core: fixture.core)
        let record = app.initial
        let workspace = record.workspace
        let shell = app.vaultController(for: record)
        let window = try #require(shell.window)
        defer { window.close() }
        window.setFrame(NSRect(x: 50, y: 50, width: 900, height: 620), display: true)
        record.layout.visible = [.left: true, .right: true]
        record.layout.size = [.left: 319, .right: 319]
        TestWindowSupport.present(window)
        for count in [1, 3, 8, 12] {
            for path in paths.prefix(count) { workspace.openNote(path) }
            for _ in 0..<150 where workspace.tabs.contains(where: \.loading) {
                try await Task.sleep(for: .milliseconds(10))
            }
            try await settle(window)
            let toolbar = try #require(window.toolbar)
            let host = try #require(toolbar.visibleItems?.first { $0.itemIdentifier.rawValue == "editor-tabs" }?.view)
            let views = descendants(host)
            let buttons = views.compactMap { $0 as? TabDragButton.Button }
            #expect(workspace.tabs.count == count)
            #expect(buttons.contains { $0.path == paths[count - 1] })
            let slots = views.filter { $0.identifier?.rawValue.hasPrefix("editor-tab-slot-") == true }
            let picker = views.compactMap { $0 as? EditorTabPickerButton }.first
            if count == 1 {
                #expect(picker == nil)
                #expect(host.bounds.width >= 56)
                continue
            }
            #expect(slots.count == buttons.count && !slots.isEmpty)
            for slot in slots {
                let frame = slot.convert(slot.bounds, to: host)
                #expect(frame.width >= 56 && frame.minX >= 0 && frame.maxX <= host.bounds.width)
            }
            let button = try #require(picker)
            let menu = button.tabMenu()
            #expect(menu.items.map(\.title) == workspace.tabs.map(\.title))
            #expect(menu.items.map(\.toolTip) == workspace.tabs.map { Optional($0.path) })
            #expect(menu.items.filter { $0.state == .on }.map(\.title) == [paths[count - 1]])
            let firstHidden = try #require(menu.items.firstIndex { item in
                !buttons.contains { $0.path == item.title }
            })
            menu.performActionForItem(at: firstHidden)
            try await settle(window)
            #expect(workspace.selected == paths[firstHidden])
            #expect(descendants(host).compactMap { $0 as? TabDragButton.Button }.contains { $0.path == paths[firstHidden] })
            NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
            try await settle(window)
            let active = button.alphaValue
            NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
            try await settle(window)
            #expect(button.alphaValue < active)
        }
        await withCheckedContinuation { done in app.beginShutdownCleanup { done.resume() } }
    }
}
