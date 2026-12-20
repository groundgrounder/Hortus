import AppKit
import SwiftUI
import Testing
@testable import Hortus

@Suite @MainActor
struct M33aTests {
    @Test func splitAvailabilityUsesHeightAndPreservesCurrentSelections() throws {
        let layout = Layout()
        #expect(layout.size == [.left: 304, .right: 304])
        #expect(layout.resolveSplitCandidate(in: .right, preferredTool: .tool(.outline))?.tool == .tool(.backlinks))
        #expect(layout.resolveSplitCandidate(in: .right, preferredTool: .tool(.changes))?.tool == .tool(.changes))
        #expect(!layout.splitTool(in: .right, usableHeight: 191))
        #expect(layout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 192))
        #expect(layout.splitTool(in: .right, usableHeight: 288))
        #expect(!layout.splitTool(in: .right, usableHeight: 383))
        #expect(layout.splitTool(in: .right, usableHeight: 384))
        let groups = layout.groups(in: .right)
        #expect(groups.count == 4)
        #expect(groups.first?.selected == .tool(.outline))
        #expect(Set(groups.flatMap(\.tabs)) == Set([.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]))

        let target = try #require(layout.groups(in: .left).first)
        layout.move(.tool(.changes), into: target.id)
        #expect(layout.groups(in: .right).count == 3)
        #expect(layout.groups(in: .left).first?.selected == .tool(.changes))
        let sameSide = try #require(layout.groups(in: .right).first)
        layout.move(.tool(.agent), into: sameSide.id)
        #expect(layout.groups(in: .right).count == 2)
        let tools = Set(layout.staticTools)
        layout.mergeGroups(in: .right)
        #expect(layout.groups(in: .right).count == 1)
        #expect(Set(layout.staticTools) == tools)
    }

    @Test func ratiosClampBothDirectionsAndRoundTripInLocalPreferences() throws {
        let name = "hortus.tests.sidebar.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let layout = Layout(userDefaults: defaults)
        #expect(layout.splitTool(in: .left, usableHeight: 640))
        layout.resizeAdjacentGroups(in: .left, upperIndex: 0, deltaY: 1000, totalHeight: 400)
        func heights(_ layout: Hortus.Layout) -> [CGFloat] {
            SidebarSplitPolicy.heights(ratios: layout.groups(in: .left).map(\.ratio), totalHeight: 400)
        }
        #expect(heights(layout) == [304, 96])
        layout.resizeAdjacentGroups(in: .left, upperIndex: 0, deltaY: -1000, totalHeight: 400)
        #expect(heights(layout) == [96, 304])
        let restored = Layout(userDefaults: try #require(UserDefaults(suiteName: name)))
        restored.restore(try JSONDecoder().decode(LayoutState.self, from: JSONEncoder().encode(layout.state)))
        #expect(restored.state == layout.state)
        #expect(heights(restored) == [96, 304])
        layout.mergeGroups(in: .left)
        #expect(defaults.dictionary(forKey: "sidebarGroupRatios")?.isEmpty == true)
    }

    @Test func newApplicationRestoresGroupsSelectionsAndRatiosAfterShutdown() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let suite = "hortus.tests.sidebar-restart.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let window = WindowState(id: UUID().uuidString, path: fixture.vault.path, tabs: [],
                                 selected: nil, views: [:], frame: nil)
        let session = SessionState(recent: [], windows: [window])
        try fixture.core.saveWindowSession(json: String(decoding: JSONEncoder().encode(session), as: UTF8.self))

        let original = ApplicationWorkspace(userDefaults: defaults)
        await original.start(arguments: [], core: fixture.core)
        let layout = original.initial.layout
        #expect(layout.splitTool(in: .left, preferredTool: .tool(.tags), usableHeight: 600))
        #expect(layout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 600))
        layout.resizeAdjacentGroups(in: .right, upperIndex: 0, deltaY: 88, totalHeight: 400)
        let expected = layout.state
        let expectedRatios = layout.groups(in: .right).map(\.ratio)
        await withCheckedContinuation { continuation in
            original.beginShutdownCleanup { continuation.resume() }
        }

        let template = try #require(try fixture.core.layoutJson())
        let decoded = try JSONDecoder().decode(LayoutState.self, from: Data(template.utf8))
        #expect(decoded.regions["left"]?.groups == expected.regions["left"]?.groups)
        #expect(decoded.regions["right"]?.groups == expected.regions["right"]?.groups)

        let restarted = ApplicationWorkspace(userDefaults: try #require(UserDefaults(suiteName: suite)))
        await restarted.start(arguments: [], core: fixture.core)
        #expect(restarted.initial.id == window.id)
        #expect(restarted.initial.layout.state == expected)
        #expect(restarted.initial.layout.groups(in: .right).map(\.ratio) == expectedRatios)
        await withCheckedContinuation { continuation in
            restarted.beginShutdownCleanup { continuation.resume() }
        }
    }

    @Test func overflowMaintainsGroupOrderAndPrioritizesEachSelection() {
        let grouped: [[ToolID]] = [[.tool(.search), .tool(.files)], [.tool(.tags), .tool(.outline)]]
        let selection: [ToolID] = [.tool(.files), .tool(.outline)]
        let resolved = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 112, groupedTools: grouped, selections: selection, active: .tool(.outline)
        )
        #expect(resolved.mode == .overflow)
        #expect(resolved.visibleTools == selection)
        #expect(resolved.capsuleWidth == ToolbarToolSwitcherLayout.overflowWidth(visibleCount: 2, groupCount: 2))
        for region in Region.allCases {
            #expect(ToolbarToolSwitcherLayout.orderedElements(for: region, resolution: resolved).last == .moreButton)
        }
        #expect(ChromeMetrics.toolbarSymbolSize == 16)
        #expect(ChromeMetrics.toolbarSwitcherItemWidth == 34)
        #expect(ChromeMetrics.panelButtonSize == 26)
        #expect(ChromeMetrics.panelSymbolSize == 14)
    }

    @Test func fileTreeKeepsSemanticTintWhenSelectionChanges() throws {
        TestWindowSupport.ensureBackgroundHost()
        let host = NSHostingView(rootView: FileTree().environment(Workspace()))
        host.frame = NSRect(x: 0, y: 0, width: 304, height: 512)
        host.layoutSubtreeIfNeeded()
        func findOutline(_ view: NSView) -> NSOutlineView? {
            (view as? NSOutlineView) ?? view.subviews.lazy.compactMap(findOutline).first
        }
        #expect(try #require(findOutline(host)).rowHeight == 30)

        for kind in [FileTreeCellView.IconKind.folder, .diagram, .document] {
            let row = FileTreeRowView()
            let cell = FileTreeCellView()
            let image = NSImageView()
            cell.addSubview(image)
            cell.imageView = image
            cell.iconKind = kind
            cell.syncAppearance(selected: false)
            let initial = try #require(image.contentTintColor)
            row.addSubview(cell)
            row.isSelected = true
            let selected = try #require(image.contentTintColor)
            switch kind {
            case .folder: #expect(initial == .controlAccentColor && selected == .controlAccentColor)
            case .diagram: #expect(initial == selected && initial != .controlAccentColor)
            case .document: #expect(initial == .secondaryLabelColor && selected == .labelColor)
            }
            row.isSelected = false
            #expect(image.contentTintColor == initial)
        }
    }

    @Test func groupMenusAreNativeDirectActionsWithToolMembership() throws {
        let application = ApplicationWorkspace()
        let layout = application.initial.layout
        let workspace = application.initial.workspace
        layout.sidebarHeights = [.left: 640, .right: 640]
        layout.splitTool(in: .left, usableHeight: 630)
        layout.splitTool(in: .right, usableHeight: 630)
        let context = SidebarToolMenu.context(tool: .tool(.files), title: StaticTool.files.title, layout: layout,
                                              workspace: workspace, synchronize: {})
        #expect(context.items.first?.isSectionHeader == true)
        #expect(context.items.allSatisfy { $0.submenu == nil })
        let split = try #require(context.items.first { $0.title == L10n.string("Split") })
        #expect(split.subtitle == L10n.string("Split “%@”", StaticTool.tags.title))
        #expect(split.isEnabled)
        let currentGroup = try #require(context.items.first { $0.state == .on })
        #expect(currentGroup.title == L10n.string("Group %lld", Int64(1)))
        #expect(currentGroup.subtitle?.contains(StaticTool.files.title) == true)
        #expect(!currentGroup.isEnabled)
        #expect(context.items.contains { $0.title == L10n.string("Move to Right Sidebar") && $0.isSectionHeader })
        #expect(context.items.contains { $0.title == L10n.string("Merge Groups") && $0.subtitle != nil })
        #expect(context.items.last?.title == L10n.string("Close %@", StaticTool.files.title))

        let picker = SidebarToolMenu.picker(in: .right, listsTools: true, layout: layout, workspace: workspace,
                                           synchronize: {})
        #expect(picker.items.filter { $0.state == .on }.count == 2)
        #expect(picker.items.contains { $0.title == L10n.string("Add Tool") && $0.isSectionHeader })
        #expect(picker.items.last?.title == L10n.string("New Terminal"))
        let add = SidebarToolMenu.picker(in: .right, listsTools: false, layout: layout, workspace: workspace,
                                        synchronize: {})
        #expect(add.items.first?.title == L10n.string("Split"))
        #expect(!add.items.contains { $0.state == .on })
    }

    @Test func nativeSplitViewAndToolbarPlatterTree() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let application = ApplicationWorkspace()
        application.core = fixture.core
        application.configure(application.initial)
        let record = application.initial
        let layout = record.layout
        let workspace = record.workspace
        try "# Note\n\n## Section\n\nBody.\n".write(
            to: fixture.vault.appendingPathComponent("Alpha.md"), atomically: true, encoding: .utf8
        )
        let context = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)
        for _ in 0..<100 where workspace.scanning {
            try await Task.sleep(for: .milliseconds(20))
        }
        workspace.openNote("Alpha.md")
        for _ in 0..<100 where workspace.current?.document == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 304
        layout.size[.right] = 304

        let rootView = ShellView()
            .environment(application)
            .environment(layout)
            .environment(workspace)
            .frame(minWidth: 900, minHeight: 560)
        let host = NSHostingController(rootView: rootView)
        let window = NSWindow(contentViewController: host)
        window.styleMask.insert(.fullSizeContentView)
        window.toolbarStyle = .unified
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.setFrame(NSRect(x: 60, y: 60, width: 1320, height: 760), display: true)
        application.register(window, record: record)
        TestWindowSupport.present(window)
        defer { window.close() }

        func settle(_ ms: Int = 300) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
        }
        try await settle(400)

        let baseline = M33aInspection.measure(window, layout: layout)
        #expect(baseline["split_view_controllers"] as? Int == 1)
        #expect(baseline["split_item_behaviors"] as? [String] == ["sidebar", "default", "inspector"])
        #expect((baseline["split_view_shadow_count"] as? Int ?? 0) >= 2)
        #expect((baseline["split_divider_count"] as? Int ?? 0) >= 2)
        #expect((baseline["sidebar_glass_effect_count"] as? Int ?? 0) >= 2)
        #expect(baseline["distinct_item_platter_count"] as? Int == 6)
        #expect((baseline["center_spread"] as? CGFloat ?? 99) <= 1.0)
        #expect(baseline["first_responder_in_toolbar"] as? Bool == false)
        #expect(baseline["window_constraints_reported"] as? Int == 0)
        #expect((baseline["sidebar_depths"] as? [[String: CGFloat]])?.isEmpty == true)

        let items = try #require(baseline["items"] as? [String: [String: Any]])
        for standaloneID in ["left-panel", "left-add", "source-mode", "read-edit-toggle", "right-add", "right-panel"] {
            let entry = try #require(items[standaloneID])
            #expect(entry["in_platter"] as? Bool == true, "\(standaloneID) 必须挂载于原生 NSToolbarPlatterView")
            #expect((entry["platter_center_delta"] as? CGFloat ?? 99) <= 1.0)
            let control = try #require(entry["control"] as? [String: CGFloat])
            #expect(abs((control["height"] ?? 0) - 36) <= 1.0)
            #expect(abs((control["width"] ?? 0) - 36) <= 1.0)
        }

        // 左右收起后对应开关按钮始终保持可见且可重新展开
        layout.visible[.left] = false
        try await settle(260)
        let leftCollapsed = M33aInspection.measure(window, layout: layout)
        #expect(leftCollapsed["left_panel_visible"] as? Bool == true)

        layout.visible[.left] = true
        layout.visible[.right] = false
        try await settle(260)
        let rightCollapsed = M33aInspection.measure(window, layout: layout)
        #expect(rightCollapsed["right_panel_visible"] as? Bool == true)

        // 全宽矩阵（180 / 215 / 260 / 304 / 420 pt）严格守缝 >= 8 pt
        layout.visible[.right] = true
        for width in [180, 215, 260, 304, 420] as [CGFloat] {
            let winW: CGFloat = width <= 260 ? 900 : 1320
            window.setFrame(NSRect(x: 60, y: 60, width: winW, height: 760), display: true)
            layout.size = [.left: width, .right: width]
            try await settle(280)
            let sample = M33aInspection.measure(window, layout: layout)
            let leftClearance = try #require(sample["left_clearance"] as? CGFloat)
            let rightClearance = try #require(sample["right_clearance"] as? CGFloat)
            #expect(leftClearance >= 8.0, "w=\(width) left_clearance=\(leftClearance)")
            #expect(rightClearance >= 8.0, "w=\(width) right_clearance=\(rightClearance)")
            #expect(sample["window_constraints_reported"] as? Int == 0)
        }

        await workspace.releaseDocuments()
        await context.close()

        // 单文件轻量窗 2 栏原生 NSSplitViewController 与 4 枚独立原生 NSToolbarPlatterView
        let standaloneFile = fixture.vault.appendingPathComponent("StandaloneNative.md")
        try "# Standalone\n\n## Outline Heading\n\nBody.\n".write(to: standaloneFile, atomically: true, encoding: .utf8)
        let standaloneApp = ApplicationWorkspace()
        standaloneApp.core = fixture.core
        _ = await standaloneApp.openExternalURLs([standaloneFile], presentAlerts: false)
        let standaloneController = try #require(standaloneApp.standaloneRecords.first)
        standaloneController.outlineVisible = true
        let standaloneHost = NSHostingController(
            rootView: StandaloneWindowView(controller: standaloneController)
                .frame(width: 960, height: 640)
        )
        let standaloneWindow = NSWindow(contentViewController: standaloneHost)
        standaloneWindow.styleMask.insert(.fullSizeContentView)
        standaloneWindow.toolbarStyle = .unified
        standaloneWindow.titleVisibility = .hidden
        standaloneWindow.titlebarAppearsTransparent = true
        standaloneWindow.isReleasedWhenClosed = false
        standaloneWindow.setFrame(NSRect(x: 80, y: 80, width: 960, height: 640), display: true)
        standaloneApp.registerStandalone(standaloneWindow, controller: standaloneController)
        TestWindowSupport.present(standaloneWindow)
        defer { standaloneWindow.close() }

        standaloneWindow.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(320))
        standaloneWindow.layoutIfNeeded()

        let standaloneMetrics = M33aInspection.measureStandalone(standaloneWindow, controller: standaloneController)
        #expect(standaloneMetrics["split_view_controllers"] as? Int == 1)
        #expect(standaloneMetrics["split_item_behaviors"] as? [String] == ["default", "inspector"])
        #expect((standaloneMetrics["split_divider_count"] as? Int ?? 0) >= 1)
        #expect((standaloneMetrics["sidebar_glass_effect_count"] as? Int ?? 0) >= 1)
        #expect(standaloneMetrics["distinct_item_platter_count"] as? Int == 4)
        #expect((standaloneMetrics["center_spread"] as? CGFloat ?? 99) <= 1.0)
        #expect(standaloneMetrics["window_constraints_reported"] as? Int == 0)

        await standaloneApp.closeStandaloneAfterPromotion(standaloneController)
    }

    @Test func singleOpticalLayerSourceGuardHasNoLegacyHandPaintedSidebarsOrMaterials() throws {
        let sourcesDir = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus", isDirectory: true)
        let urls = try FileManager.default.contentsOfDirectory(at: sourcesDir, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "swift" }
        let forbidden = ["SidebarGlassEffectView", "EdgeSidebarBackdrop", "SoftScrollEdgeTopOverlay"]
        for url in urls {
            let text = try String(contentsOf: url, encoding: .utf8)
            for token in forbidden {
                #expect(!text.contains(token), "\(url.lastPathComponent) 不应残留 \(token)")
            }
        }
        let regionSource = try String(contentsOf: sourcesDir.appendingPathComponent("RegionView.swift"), encoding: .utf8)
        #expect(!regionSource.contains(".tint(.black"), "ToolbarGlassCapsuleModifier 不得硬编码深色黑罩")
    }

    @Test func toolbarIconAndLabelReportsCenteredLabelDeltasForAllEightItems() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let application = ApplicationWorkspace()
        application.core = fixture.core
        application.configure(application.initial)
        let record = application.initial
        let layout = record.layout
        let workspace = record.workspace
        try "# Note\n\n## Section\n\nBody.\n".write(
            to: fixture.vault.appendingPathComponent("Alpha.md"), atomically: true, encoding: .utf8
        )
        let context = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)
        for _ in 0..<100 where workspace.scanning {
            try await Task.sleep(for: .milliseconds(20))
        }
        workspace.openNote("Alpha.md")
        for _ in 0..<100 where workspace.current?.document == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 340
        layout.size[.right] = 340

        let rootView = ShellView()
            .environment(application)
            .environment(layout)
            .environment(workspace)
            .frame(minWidth: 900, minHeight: 560)
        let host = NSHostingController(rootView: rootView)
        let window = NSWindow(contentViewController: host)
        window.styleMask.insert(.fullSizeContentView)
        window.toolbarStyle = .unified
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.setFrame(NSRect(x: 60, y: 60, width: 1320, height: 760), display: true)
        application.register(window, record: record)
        application.applyShowToolbarLabels(true)
        TestWindowSupport.present(window)
        defer {
            application.applyShowToolbarLabels(false)
            window.close()
        }

        window.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(450))
        window.layoutIfNeeded()

        let metrics = M33aInspection.measure(window, layout: layout)
        #expect(metrics["display_mode"] as? UInt == NSToolbar.DisplayMode.iconAndLabel.rawValue)
        #expect((metrics["center_spread"] as? CGFloat ?? 99) <= 1.0)
        #expect((metrics["left_clearance"] as? CGFloat ?? -1) >= 8.0)
        #expect((metrics["right_clearance"] as? CGFloat ?? -1) >= 8.0)
        #expect(metrics["first_responder_in_toolbar"] as? Bool == false)
        #expect(metrics["window_constraints_reported"] as? Int == 0)

        let items = try #require(metrics["items"] as? [String: [String: Any]])
        let expectedLabeledIDs = [
            "left-panel", "left-tools", "left-add",
            "source-mode", "read-edit-toggle",
            "right-add", "right-tools", "right-panel",
        ]
        let standalonePlatterIDs = Set(["left-panel", "left-add", "source-mode", "read-edit-toggle", "right-add", "right-panel"])
        var recordedDeltas: [String: CGFloat] = [:]
        for id in expectedLabeledIDs {
            let entry = try #require(items[id], "开启文字标签且左右侧栏 340 pt 时必须可见 \(id)")
            let labelFrame = try #require(entry["label_frame"] as? [String: CGFloat], "\(id) 必须采集到非空 label_frame")
            #expect((labelFrame["width"] ?? 0) > 0 && (labelFrame["height"] ?? 0) > 0)
            let delta = try #require(entry["label_center_delta"] as? CGFloat, "\(id) 必须采集到非空数值 label_center_delta")
            recordedDeltas[id] = delta
            #expect(delta <= 1.0, "\(id) 文字标签相对控件居中偏差超出阈值：\(delta)")
            if standalonePlatterIDs.contains(id) {
                #expect(entry["in_platter"] as? Bool == true)
                #expect((entry["platter_center_delta"] as? CGFloat ?? 99) <= 1.0)
            }
        }
        let summary = expectedLabeledIDs.map { "\($0)=\(recordedDeltas[$0] ?? -1)" }.joined(separator: " ")
        print("M33a iconAndLabel 8-item label_center_delta: \(summary)")

        application.applyShowToolbarLabels(false)
        window.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(250))
        window.layoutIfNeeded()
        let iconOnly = M33aInspection.measure(window, layout: layout)
        #expect(iconOnly["display_mode"] as? UInt == NSToolbar.DisplayMode.iconOnly.rawValue)
        let iconOnlyItems = try #require(iconOnly["items"] as? [String: [String: Any]])
        for id in expectedLabeledIDs {
            let entry = try #require(iconOnlyItems[id])
            #expect(entry["label_center_delta"] is NSNull)
            #expect(entry["label_frame"] is NSNull)
        }

        await workspace.releaseDocuments()
        await context.close()
    }
}
