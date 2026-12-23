import AppKit
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct VaultShellTests {
    private func descendants(_ root: NSView) -> [NSView] {
        [root] + root.subviews.flatMap(descendants)
    }

    @Test func windowAndFocusBoundBeforePresentation() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let app = ApplicationWorkspace()
        await app.start(arguments: ["--vault=" + fixture.vault.path], core: fixture.core)
        let record = app.initial
        record.workspace.openNote("note.md")
        let controller = app.vaultController(for: record)
        let window = try #require(controller.window)
        defer { window.close() }
        #expect(record.window === window)
        #expect(window.delegate === controller)
        #expect(window.windowController === controller)
        #expect(window.contentViewController === controller.splitController)
        #expect(window.toolbar?.delegate === controller.splitController.toolbarController)
        #expect(record.focusGuard?.mode == .mainWindow)
        #expect(window.identifier != ToolbarFocusGuard.settingsIdentifier)
        #expect(window.styleMask.contains(.fullSizeContentView))
        #expect(window.minSize == NSSize(width: 900, height: 560))
        #expect(controller.quickOpen.isHidden && controller.edgeDropZones.isHidden)
        record.layout.visible = [.left: true, .right: true]
        TestWindowSupport.present(window)
        try await Task.sleep(for: .milliseconds(250))
        window.layoutIfNeeded()
        let content = try #require(window.contentView)
        let tree = try #require(descendants(content).compactMap { $0 as? NSOutlineView }.first)
        #expect(window.makeFirstResponder(tree))
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
        try await Task.sleep(for: .milliseconds(50))
        #expect(window.firstResponder === tree)
        let native = try #require(controller.splitController.splitView as? HortusSplitView)
        for index in 0...1 {
            let edge = index == 0 ? native.arrangedSubviews[0].frame.maxX : native.arrangedSubviews[2].frame.minX
            let point = NSPoint(x: edge, y: native.bounds.midY)
            #expect(native.dividerIndex(at: point) == index,
                    "seam \(point) panes \(native.arrangedSubviews.map(\.frame)) collapsed \(native.arrangedSubviews.map { native.isSubviewCollapsed($0) })")
        }
        #expect(native.dividerIndex(at: NSPoint(x: 120, y: 80)) == nil)
        #expect(native.dividerIndex(at: NSPoint(x: native.bounds.midX, y: native.bounds.midY)) == nil)
        #expect(native.dividerIndex(at: NSPoint(x: native.arrangedSubviews[0].frame.maxX, y: -5)) == nil)
        record.layout.sidebarHeights.removeAll()
        for region in Region.allCases {
            let height = record.layout.usableHeightForSplit(in: region)
            #expect(record.layout.canAddVerticalSplit(in: region, usableHeight: height))
            #expect(height <= native.bounds.height)
        }
        let toolbar = try #require(controller.splitController.toolbarController)
        for increased in [true, false] {
            toolbar.systemContrast = { increased }
            NSWorkspace.shared.notificationCenter.post(
                name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: NSWorkspace.shared)
            #expect(controller.splitController.appearance.increasedContrast == increased)
            #expect(toolbar.contrastOverride == increased)
        }
        record.layout.dragging = .tool(.search)
        try await Task.sleep(for: .milliseconds(40))
        #expect(!controller.edgeDropZones.isHidden)
        record.layout.dragging = nil
        record.workspace.presentQuickOpen()
        try await Task.sleep(for: .milliseconds(120))
        #expect(!controller.quickOpen.isHidden && controller.edgeDropZones.isHidden)
        #expect(controller.quickOpen.bounds.size == content.bounds.size)
        let tools = try #require(window.toolbar?.items.first { $0.itemIdentifier.rawValue == "left-tools" }?.view)
        let bridge = try #require(descendants(tools).compactMap { $0 as? ToolbarToolContextMenuView }.first)
        let location = bridge.convert(NSPoint(x: bridge.bounds.midX, y: bridge.bounds.midY), to: nil)
        let tabs = try #require(window.toolbar?.items.first { $0.itemIdentifier.rawValue == "editor-tabs" }?.view)
        let tab = try #require(descendants(tabs).compactMap { $0 as? TabDragButton.Button }.first)
        let tabPoint = tab.convert(NSPoint(x: tab.bounds.midX, y: tab.bounds.midY), to: nil)
        #expect(!tab.matchesRightClick(at: tabPoint, in: window))
        #expect(!bridge.matchesSecondaryClick(at: location, in: window))
        record.workspace.dismissQuickOpen()
        try await Task.sleep(for: .milliseconds(100))
        #expect(controller.quickOpen.isHidden)
        #expect(bridge.matchesSecondaryClick(at: location, in: window))
        #expect(tab.matchesRightClick(at: tabPoint, in: window))
        await withCheckedContinuation { done in app.beginShutdownCleanup { done.resume() } }
    }

    @Test func fileHeaderTracksScrollAndSearchKeepsItsTextMenu() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        for i in 0..<50 {
            try Data().write(to: fixture.vault.appendingPathComponent("Tree\(i).md"))
        }
        let app = ApplicationWorkspace()
        await app.start(arguments: ["--vault=" + fixture.vault.path], core: fixture.core)
        let record = app.initial
        let controller = app.vaultController(for: record)
        let window = try #require(controller.window)
        defer { window.close() }
        TestWindowSupport.present(window)
        let content = try #require(window.contentView)
        func hasHeader(for tool: ToolID) -> Bool {
            descendants(content).compactMap { $0 as? ToolbarToolContextMenuView }
                .contains { !$0.isToolbarItem && $0.tool == tool && !$0.isHiddenOrHasHiddenAncestor }
        }
        for _ in 0..<150 where record.workspace.entries.count < 50 { try await Task.sleep(for: .milliseconds(20)) }
        for show in [false, true, false] {
            app.showToolbarLabels = show
            try await Task.sleep(for: .milliseconds(250))
            window.layoutIfNeeded()
            let scroll = try #require(descendants(content).compactMap { $0 as? FileTreeScrollView }.first)
            #expect(window.minSize == NSSize(width: 900, height: 560), "showLabels \(show)")
            #expect(abs(scroll.contentView.bounds.minY + scroll.contentInsets.top) <= 1)
            #expect(hasHeader(for: .tool(.files)))
        }
        let scroll = try #require(descendants(content).compactMap { $0 as? FileTreeScrollView }.first)
        scroll.contentView.scroll(to: NSPoint(x: -scroll.contentInsets.left, y: 100 - scroll.contentInsets.top))
        scroll.reflectScrolledClipView(scroll.contentView)
        try await Task.sleep(for: .milliseconds(150))
        #expect(!hasHeader(for: .tool(.files)))
        record.workspace.showSearchPanel()
        try await Task.sleep(for: .milliseconds(180))
        #expect(descendants(content).contains { $0 is NativeSearchField && !$0.isHiddenOrHasHiddenAncestor })
        #expect(!hasHeader(for: .tool(.search)))
        await withCheckedContinuation { done in app.beginShutdownCleanup { done.resume() } }
    }

    @Test func nativeTrackingEndsExactlyOnceOnReleaseOutsideWindow() throws {
        TestWindowSupport.ensureBackgroundHost()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 500),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let split = HortusSplitView(frame: NSRect(x: 0, y: 0, width: 800, height: 500))
        split.isVertical = true
        split.dividerStyle = .thin
        split.addArrangedSubview(NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 500)))
        split.addArrangedSubview(NSView(frame: NSRect(x: 301, y: 0, width: 499, height: 500)))
        window.contentView = split
        TestWindowSupport.present(window)
        split.adjustSubviews()
        var events: [Int] = []
        split.onDividerDragStateChanged = { dragging, index in
            if !dragging { #expect(index == nil) }
            events.append(dragging ? (index ?? -2) : -1)
        }
        func mouse(_ type: NSEvent.EventType, at point: NSPoint) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 1, clickCount: 1, pressure: type == .leftMouseDown ? 1 : 0))
        }
        let seam = NSPoint(x: split.arrangedSubviews[0].frame.maxX, y: split.bounds.midY)
        let down = try mouse(.leftMouseDown, at: split.convert(seam, to: nil))
        let up = try mouse(.leftMouseUp, at: NSPoint(x: -30, y: -30))
        let contentDown = try mouse(.leftMouseDown, at: NSPoint(x: 80, y: 100))
        split.trackMouseDown(with: contentDown) { #expect(events.isEmpty) }
        split.trackMouseDown(with: down) {
            #expect(events == [0])
            split.mouseUp(with: up)
            #expect(events == [0])
        }
        #expect(events == [0, -1])
        split.mouseUp(with: up)
        #expect(events == [0, -1])
    }

    @Test func closingFirstWindowKeepsDistinctSurvivors() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let app = ApplicationWorkspace()
        let first = app.initial
        let second = WindowRecord(layout: Layout())
        app.records.append(second)
        app.presentVault(first)
        app.presentVault(second)
        let survivor = try #require(second.window)
        defer { survivor.close() }
        app.requestClose(first)
        for _ in 0..<100 where app.records.count != 1 { try await Task.sleep(for: .milliseconds(20)) }
        #expect(app.records.count == 1)
        #expect(app.vaultWindowControllers[first.id] == nil)
        #expect(first.window == nil)
        app.presentVault(second)
        #expect(second.window === survivor)
        let third = WindowRecord(layout: Layout())
        app.records.append(third)
        app.presentVault(third)
        defer { third.window?.close() }
        #expect(third.window != nil)
        #expect(third.window !== survivor)
        #expect(app.vaultWindowControllers.count == 2)
        #expect(app.vaultWindowControllers[second.id]?.record === second)
        #expect(app.vaultWindowControllers[third.id]?.record === third)
    }

    @Test func captionedToolbarBilingualWidthMatrix() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let resources = root.appendingPathComponent("build/Hortus.app/Contents/Resources")
        let previous = L10n.bundle
        defer { L10n.bundle = previous }
        var labels = Set<String>()
        for locale in ["en", "zh-Hans"] {
            L10n.bundle = try #require(Bundle(url: resources.appendingPathComponent(locale + ".lproj")))
            let app = ApplicationWorkspace()
            app.showToolbarLabels = true
            let record = app.initial
            let window = try #require(app.vaultController(for: record).window)
            TestWindowSupport.present(window)
            defer { window.close() }
            for width in [180, 200, 220, 340, 180] as [CGFloat] {
                record.layout.size[.left] = width
                try await Task.sleep(for: .milliseconds(180))
                window.layoutIfNeeded()
                let metrics = M33aInspection.measure(window, layout: record.layout)
                let measured = try #require(metrics["left_width"] as? CGFloat)
                #expect(abs(measured - width) <= 1)
                #expect(window.toolbar?.displayMode == .iconAndLabel)
                #expect(metrics["toolbar_overflow_button_visible"] as? Bool == false)
                #expect(metrics["window_constraints_reported"] as? Int == 0)
                let items = try #require(metrics["items"] as? [String: [String: Any]])
                let label = try #require(items["left-panel"]?["label"] as? String)
                #expect(!label.isEmpty)
                if width == 340 { labels.insert(label) }
                if width == 340 { #expect(items["left-tools"] != nil) }
                for (id, item) in items where id.hasPrefix("left-") {
                    for key in ["control", "container"] {
                        let frame = try #require(item[key] as? [String: CGFloat])
                        let x = try #require(frame["x"])
                        let size = try #require(frame["width"])
                        let seamMargin: CGFloat = (id == "left-panel" && key == "container") ? 4.0 : 8.0
                        #expect(x + size <= measured - seamMargin, "\(locale) \(width) \(id) \(key)")
                        if id == "left-tools" { #expect(size >= 36) }
                    }
                }
                if let leftTools = items["left-tools"]?["control"] as? [String: CGFloat],
                   let leftPanel = items["left-panel"]?["control"] as? [String: CGFloat] {
                    let toolsMaxX = (leftTools["x"] ?? 0) + (leftTools["width"] ?? 0)
                    let panelMinX = leftPanel["x"] ?? 0
                    #expect(toolsMaxX <= panelMinX, "\(locale) \(width) left-tools must stay left of left-panel")
                }
            }
        }
        #expect(labels.count == 2)
    }

    @Test func fileTreeReportsOutsideLayoutAndLowerGroupDisablesAutomaticInsets() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let host = NSHostingView(rootView: FileTree(isTopGroup: false).environment(Workspace()))
        host.frame = NSRect(x: 0, y: 0, width: 300, height: 320)
        host.layoutSubtreeIfNeeded()
        let tree = try #require(descendants(host).compactMap { $0 as? FileTreeScrollView }.first)
        #expect(!tree.automaticallyAdjustsContentInsets)
        var offsets: [CGFloat] = []
        tree.onScrollOffsetChange = { offsets.append($0) }
        tree.tile()
        tree.tile()
        #expect(offsets.isEmpty)
        try await Task.sleep(for: .milliseconds(20))
        #expect(offsets == [0])
    }

    @Test func focusMasksAndHeaderBoundaries() throws {
        let directory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Sources/Hortus")
        func source(_ file: String) throws -> String {
            try String(contentsOf: directory.appendingPathComponent(file + ".swift"), encoding: .utf8)
        }
        for file in ["EditorView", "StandaloneWindowView"] {
            let text = try source(file)
            let overlay = try #require(text.range(of: "FocusOverlay("))
            #expect(text[overlay.upperBound...].prefix(1600)
                .contains(".background(Color(nsColor: .textBackgroundColor).ignoresSafeArea(edges: .top))"))
        }
        for file in ["SearchUI", "OutlinePanel", "TagsPanel", "BacklinksPanel", "ChangesPanel", "AgentPanelView"] {
            let text = try source(file)
            #expect(text.contains(".sidebarScrollEdges(isTopGroup: isTopGroup)"))
            #expect(!text.contains(".scrollEdgeEffectStyle(.soft, for: .vertical)"))
        }
        #expect(try !source("SearchUI").contains("SidebarPanelHeaderMenu()"))
        #expect(try source("PanelContent").contains("fileTreeScrollOffset < 10"))
        #expect(try source("RegionView").contains(".clipped()"))
    }
}
