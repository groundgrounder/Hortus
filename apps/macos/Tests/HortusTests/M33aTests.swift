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
        #expect(ChromeMetrics.toolbarSymbolSize == 14)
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

        // 核验左侧文件树顶部库名与新建按钮行可见（未因工具栏首次挂载安全区跃变而卡死在 opacity = 0）
        func walkViews(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(walkViews) }
        if let content = window.contentView {
            let headerMenus = walkViews(content).compactMap { $0 as? ToolbarToolContextMenuView }.filter { !$0.isToolbarItem }
            let fileHeader = try #require(headerMenus.first)
            var ancestor: NSView? = fileHeader
            while let current = ancestor {
                if let layer = current.layer {
                    #expect(layer.opacity >= 0.99, "文件树顶部库名行在静止顶部不得被异常淡出：\(type(of: current)) opacity=\(layer.opacity)")
                }
                ancestor = current.superview
            }
        }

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

    // MARK: - 原生 13-14 pt 图标比例、全顶栏失焦统一变暗与单一 AppKit NSToolbar 防跳动压测

    @Test func toolbarNativeProportionsAndSingleAppKitOwnershipSourceGuard() throws {
        #expect(ChromeMetrics.toolbarSymbolSize == 14.0)

        let sourcesDir = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus", isDirectory: true)

        let shellSource = try String(contentsOf: sourcesDir.appendingPathComponent("ShellView.swift"), encoding: .utf8)
        #expect(!shellSource.contains(".toolbar {"), "ShellView 不得挂载 SwiftUI .toolbar 跨层抢权")
        #expect(!shellSource.contains("ToolbarTrackingSeparatorDelegate"), "ShellView 不得残留 ToolbarTrackingSeparatorDelegate 转发代理")
        #expect(!shellSource.contains("synchronizeSidebarTrackingSeparator"), "ShellView 不得在运行期插删 sidebarTrackingSeparator")
        #expect(shellSource.contains("final class ShellToolbarController: NSObject, NSToolbarDelegate"))
        #expect(shellSource.contains("NSTrackingSeparatorToolbarItem("))
        #expect(shellSource.contains("identifier: .sidebarTrackingSeparator"))
        #expect(shellSource.contains("identifier: .inspectorTrackingSeparator"))

        let regionSource = try String(contentsOf: sourcesDir.appendingPathComponent("RegionView.swift"), encoding: .utf8)
        let controlRange = try #require(regionSource.range(of: "struct ToolbarControlButton: View"))
        let displayRange = try #require(regionSource.range(of: "enum ToolDisplayInfo"))
        let controlSnippet = String(regionSource[controlRange.lowerBound..<displayRange.lowerBound])
        #expect(!controlSnippet.contains(".font(.system(size:"), "ToolbarControlButton 不得硬覆写 16 pt 字号")
        #expect(!controlSnippet.contains("toolbarSymbolSize"), "ToolbarControlButton 不得硬设 16 pt 图标尺寸")

        let addCaseRange = try #require(regionSource.range(of: "case .add:"))
        let overflowCaseRange = try #require(regionSource.range(of: "case .overflow:"))
        let addSnippet = String(regionSource[addCaseRange.lowerBound..<overflowCaseRange.lowerBound])
        #expect(!addSnippet.contains(".font(.system(size:"), "ToolbarSidebarMenuButton(.add) 不得硬覆写字号")
        #expect(!addSnippet.contains("toolbarSymbolSize"), "ToolbarSidebarMenuButton(.add) 不得硬设 16 pt 框")
    }

    @Test func toolbarInactiveWindowDimmingCoversAllCustomControls() async throws {
        TestWindowSupport.ensureBackgroundHost()

        // 1. 令牌契约：活跃态为 1.0，失焦态在浅/深/增强对比度下均明确变暗
        for dark in [false, true] {
            for hc in [false, true] {
                #expect(ChromePalette.toolbarIconOpacity(windowActive: true, dark: dark, increasedContrast: hc) == 1.0)
                #expect(ChromePalette.toolbarTextOpacity(windowActive: true, dark: dark, increasedContrast: hc) == 1.0)
                let iconDim = ChromePalette.toolbarIconOpacity(windowActive: false, dark: dark, increasedContrast: hc)
                let textDim = ChromePalette.toolbarTextOpacity(windowActive: false, dark: dark, increasedContrast: hc)
                #expect(iconDim > 0.20 && iconDim < (hc ? 0.65 : 0.45))
                #expect(textDim > 0.25 && textDim < (hc ? 0.70 : 0.50))
            }
            #expect(ChromePalette.toolbarActiveAccentOpacity(windowActive: true, increasedContrast: false) == 1.0)
            #expect(ChromePalette.toolbarActiveAccentOpacity(windowActive: false, increasedContrast: false) < 0.50)
            #expect(ChromePalette.toolbarDividerOpacity(windowActive: false, increasedContrast: false) < 0.50)
            #expect(ChromePalette.toolbarSelectedPillOpacity(windowActive: false, increasedContrast: false) < 0.65)
        }

        // 2. EditorTabs + TabDragButton：活跃态与失焦态文字着色与不透明度明确切换
        func renderTabsAndInspectTint(windowActive: Bool, appearance: NSAppearance.Name) async throws -> (CGFloat, CGFloat) {
            let workspace = Workspace()
            workspace.tabs = [
                NoteTab(path: "Alpha.md", loading: false),
                NoteTab(path: "Beta.md", loading: false),
            ]
            workspace.selected = "Beta.md"
            let host = NSHostingView(
                rootView: EditorTabs(maximumWidth: 360)
                    .environment(workspace)
                    .environment(\.toolbarWindowActiveOverride, windowActive)
            )
            let window = NSWindow(
                contentRect: NSRect(x: 40, y: 40, width: 380, height: 48),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            TestWindowSupport.present(window)
            defer { window.close() }
            try await Task.sleep(for: .milliseconds(80))
            host.layoutSubtreeIfNeeded()

            func allViews(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(allViews) }
            let buttons = allViews(host).compactMap { $0 as? TabDragButton.Button }
            let activeBtn = try #require(buttons.first { $0.path == "Beta.md" })
            let inactiveBtn = try #require(buttons.first { $0.path == "Alpha.md" })
            #expect(activeBtn.isToolbarWindowActive == windowActive)
            #expect(inactiveBtn.isToolbarWindowActive == windowActive)

            var activeAlpha: CGFloat = 0
            var inactiveAlpha: CGFloat = 0
            window.effectiveAppearance.performAsCurrentDrawingAppearance {
                activeAlpha = activeBtn.contentTintColor?.usingColorSpace(.sRGB)?.alphaComponent ?? 0
                inactiveAlpha = inactiveBtn.contentTintColor?.usingColorSpace(.sRGB)?.alphaComponent ?? 0
            }
            return (activeAlpha, inactiveAlpha)
        }

        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let (activeSel, activeUnsel) = try await renderTabsAndInspectTint(windowActive: true, appearance: appearance)
            let (dimSel, dimUnsel) = try await renderTabsAndInspectTint(windowActive: false, appearance: appearance)
            #expect(dimSel < activeSel * 0.65, "失焦时选中标签文字必须显著变暗：active=\(activeSel), inactive=\(dimSel)")
            #expect(dimUnsel < activeUnsel * 0.65, "失焦时非选中标签文字必须显著变暗：active=\(activeUnsel), inactive=\(dimUnsel)")
        }

        // 3. 验证 ToolbarWindowActivityObserverModifier 在真实失焦窗口中自动解析 toolbarWindowActive == false
        var observedWindowActive: Bool?
        struct ActivityCaptureView: View {
            @Environment(\.toolbarWindowActive) private var active
            let onValue: (Bool) -> Void
            var body: some View {
                let _ = onValue(active)
                Color.clear.frame(width: 24, height: 24)
            }
        }
        let observerHost = NSHostingView(
            rootView: ActivityCaptureView { observedWindowActive = $0 }
                .modifier(ToolbarWindowActivityObserverModifier())
        )
        let inactiveWindow = NSWindow(
            contentRect: NSRect(x: 40, y: 40, width: 120, height: 48),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        inactiveWindow.isReleasedWhenClosed = false
        inactiveWindow.contentView = observerHost
        TestWindowSupport.present(inactiveWindow)
        defer { inactiveWindow.close() }
        try await Task.sleep(for: .milliseconds(80))
        observerHost.layoutSubtreeIfNeeded()
        #expect(observedWindowActive == false, "后台非 key 窗口中 ToolbarWindowActivityObserverModifier 必须自动解析为失焦态")

        // 4. 离屏位图峰值对比度核验：工具图标 + 分组竖线 + 窄态 ▾ 与 StandaloneToolbarTitleView（标题 + 未保存圆点）
        func peakContrastDelta(of rootView: AnyView, size: CGSize, appearance: NSAppearance.Name) throws -> Double {
            let dark = appearance == .darkAqua
            let bgColor = dark
                ? Color(red: 0.14, green: 0.14, blue: 0.16)
                : Color(red: 0.96, green: 0.96, blue: 0.97)
            let wrapped = rootView
                .frame(width: size.width, height: size.height)
                .background(bgColor)
                .environment(\.colorScheme, dark ? .dark : .light)
            let renderer = ImageRenderer(content: wrapped)
            renderer.scale = 2.0
            let cgImage = try #require(renderer.cgImage)
            let rep = NSBitmapImageRep(cgImage: cgImage)
            var lumValues: [Double] = []
            lumValues.reserveCapacity(rep.pixelsWide * rep.pixelsHigh / 4)
            for y in stride(from: 4, to: rep.pixelsHigh - 4, by: 2) {
                for x in stride(from: 4, to: rep.pixelsWide - 4, by: 2) {
                    guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                    let lum = 0.2126 * Double(c.redComponent) + 0.7152 * Double(c.greenComponent) + 0.0722 * Double(c.blueComponent)
                    lumValues.append(lum)
                }
            }
            lumValues.sort()
            let bg = lumValues[lumValues.count / 2]
            let peak = dark ? lumValues[Int(Double(lumValues.count) * 0.995)] : lumValues[Int(Double(lumValues.count) * 0.005)]
            return abs(peak - bg)
        }

        struct ToolCapsuleVisualSample: View {
            @Environment(\.colorScheme) private var colorScheme
            @Environment(\.toolbarWindowActive) private var windowActive
            var body: some View {
                let dark = colorScheme == .dark
                HStack(spacing: 4) {
                    ToolbarToolSymbol(symbol: "folder", selected: true)
                    Rectangle()
                        .fill(.separator)
                        .opacity(ChromePalette.toolbarDividerOpacity(windowActive: windowActive, increasedContrast: false))
                        .frame(width: 1, height: 16)
                    ToolbarToolSymbol(symbol: "magnifyingglass", selected: false, terminalOrdinal: 2)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(.primary)
                        .opacity(ChromePalette.toolbarIconOpacity(windowActive: windowActive, dark: dark, increasedContrast: false))
                }
            }
        }

        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let activeToolsContrast = try peakContrastDelta(
                of: AnyView(
                    ToolCapsuleVisualSample()
                        .modifier(ToolbarWindowActivityObserverModifier())
                        .environment(\.toolbarWindowActiveOverride, true)
                ),
                size: CGSize(width: 110, height: 36),
                appearance: appearance
            )
            let inactiveToolsContrast = try peakContrastDelta(
                of: AnyView(
                    ToolCapsuleVisualSample()
                        .modifier(ToolbarWindowActivityObserverModifier())
                        .environment(\.toolbarWindowActiveOverride, false)
                ),
                size: CGSize(width: 110, height: 36),
                appearance: appearance
            )
            #expect(inactiveToolsContrast < activeToolsContrast * 0.65,
                    "ToolbarToolSwitcher 失焦态对比度必须显著低于活跃态 (\(appearance.rawValue): active=\(activeToolsContrast), inactive=\(inactiveToolsContrast))")

            let activeTitleContrast = try peakContrastDelta(
                of: AnyView(
                    StandaloneToolbarTitleView(
                        fileName: "StandaloneNote.md",
                        parentDirectory: "~/Documents/Notes",
                        dirty: true,
                        maxWidth: 260
                    )
                    .environment(\.toolbarWindowActiveOverride, true)
                    .padding(6)
                ),
                size: CGSize(width: 272, height: 44),
                appearance: appearance
            )
            let inactiveTitleContrast = try peakContrastDelta(
                of: AnyView(
                    StandaloneToolbarTitleView(
                        fileName: "StandaloneNote.md",
                        parentDirectory: "~/Documents/Notes",
                        dirty: true,
                        maxWidth: 260
                    )
                    .environment(\.toolbarWindowActiveOverride, false)
                    .padding(6)
                ),
                size: CGSize(width: 272, height: 44),
                appearance: appearance
            )
            #expect(inactiveTitleContrast < activeTitleContrast * 0.65,
                    "StandaloneToolbarTitleView 失焦态对比度必须显著低于活跃态 (\(appearance.rawValue): active=\(activeTitleContrast), inactive=\(inactiveTitleContrast))")
        }

        // 5. 激活态 source-mode 按钮：失焦时强调色柔和变暗，非激活时交回原生模板着色（nil）
        let inactiveSourceTint = try #require(ChromePalette.nsToolbarActiveAccentTint(
            active: true, windowActive: false, increasedContrast: false
        ))
        let activeSourceTint = try #require(ChromePalette.nsToolbarActiveAccentTint(
            active: true, windowActive: true, increasedContrast: false
        ))
        #expect(ChromePalette.nsToolbarActiveAccentTint(active: false, windowActive: true, increasedContrast: false) == nil)
        #expect(ChromePalette.nsToolbarActiveAccentTint(active: false, windowActive: false, increasedContrast: false) == nil)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            var activeA: CGFloat = 0
            var inactiveA: CGFloat = 0
            NSAppearance(named: appearance)?.performAsCurrentDrawingAppearance {
                activeA = activeSourceTint.usingColorSpace(.sRGB)?.alphaComponent ?? 0
                inactiveA = inactiveSourceTint.usingColorSpace(.sRGB)?.alphaComponent ?? 0
            }
            #expect(inactiveA < activeA * 0.60, "激活态 source-mode 失焦必须柔和变暗：active=\(activeA), inactive=\(inactiveA)")
        }
    }

    @Test func liveContinuousSidebarResizeNeverJumpsToolbarAcrossSeams() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let application = ApplicationWorkspace()
        application.core = fixture.core
        application.configure(application.initial)
        let record = application.initial
        let layout = record.layout
        let workspace = record.workspace
        try "# Alpha\n\n## Section\n\nBody.\n".write(
            to: fixture.vault.appendingPathComponent("Alpha.md"), atomically: true, encoding: .utf8
        )
        try "# Beta\n\nBody.\n".write(
            to: fixture.vault.appendingPathComponent("Beta.md"), atomically: true, encoding: .utf8
        )
        try "Plain text note.\n".write(
            to: fixture.vault.appendingPathComponent("Plain.txt"), atomically: true, encoding: .utf8
        )
        let context = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)
        for _ in 0..<100 where workspace.scanning {
            try await Task.sleep(for: .milliseconds(20))
        }
        workspace.openNote("Alpha.md")
        workspace.openNote("Beta.md")
        for _ in 0..<100 where workspace.tabs.contains(where: \.loading) || workspace.current?.document == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        workspace.selected = "Alpha.md"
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
        window.isReleasedWhenClosed = false
        window.setFrame(NSRect(x: 60, y: 60, width: 1320, height: 760), display: true)
        application.register(window, record: record)
        TestWindowSupport.present(window)
        defer { window.close() }

        func settle(_ ms: Int = 80) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
        }
        try await settle(320)

        func findSplitController(in view: NSView) -> NativeShellSplitView.Controller? {
            if let hit = view.nextResponder as? NativeShellSplitView.Controller { return hit }
            for child in view.subviews {
                if let hit = findSplitController(in: child) { return hit }
            }
            return nil
        }
        let contentView = try #require(window.contentView)
        let splitController = try #require(findSplitController(in: contentView))
        let splitView = splitController.splitView
        let toolbar = try #require(window.toolbar)
        #expect(toolbar.delegate is ShellToolbarController)

        let sidebarSeparator = try #require(toolbar.items.first { $0.itemIdentifier == .sidebarTrackingSeparator })
        let inspectorSeparator = try #require(toolbar.items.first { $0.itemIdentifier == .inspectorTrackingSeparator })
        let sidebarSepIdentity = ObjectIdentifier(sidebarSeparator)
        let inspectorSepIdentity = ObjectIdentifier(inspectorSeparator)

        // 验证左右侧栏开关按钮保留原生工具拖拽落点与 refusesFirstResponder = true
        for panelID in ["left-panel", "right-panel"] {
            let btn = try #require(toolbar.items.first { $0.itemIdentifier.rawValue == panelID }?.view as? NSButton)
            #expect(btn.refusesFirstResponder, "\(panelID) 必须设置 refusesFirstResponder = true")
            #expect(btn.registeredDraggedTypes.contains(.string), "\(panelID) 必须注册 .string 工具拖拽落点")
            #expect(btn.registeredDraggedTypes.contains(NSPasteboard.PasteboardType("public.utf8-plain-text")))
        }

        func assertStepInvariants(tag: String, expectedLeftWidth: CGFloat, expectedRightWidth: CGFloat, leftShown: Bool, rightShown: Bool) throws {
            // 永久追踪分隔符绝不被移除或重建
            let currentSidebarSep = try #require(toolbar.items.first { $0.itemIdentifier == .sidebarTrackingSeparator }, "\(tag): missing sidebarTrackingSeparator")
            let currentInspectorSep = try #require(toolbar.items.first { $0.itemIdentifier == .inspectorTrackingSeparator }, "\(tag): missing inspectorTrackingSeparator")
            #expect(ObjectIdentifier(currentSidebarSep) == sidebarSepIdentity, "\(tag): sidebarTrackingSeparator was reconstructed")
            #expect(ObjectIdentifier(currentInspectorSep) == inspectorSepIdentity, "\(tag): inspectorTrackingSeparator was reconstructed")

            let metrics = M33aInspection.measure(window, layout: layout)
            let items = try #require(metrics["items"] as? [String: [String: Any]])
            let windowWidth = window.frame.width

            #expect((metrics["center_spread"] as? CGFloat ?? 99) <= 1.0, "\(tag): center_spread")
            #expect(metrics["first_responder_in_toolbar"] as? Bool == false, "\(tag): first_responder_in_toolbar")
            #expect(metrics["window_constraints_reported"] as? Int == 0, "\(tag): window_constraints_reported")

            // 1. 左侧栏内所有可见 left-* 项严格留在左侧栏（maxX <= leftWidth - 8.0）
            if leftShown {
                for id in ["left-panel", "left-tools", "left-add"] {
                    if let entry = items[id], let control = entry["control"] as? [String: CGFloat],
                       let container = entry["container"] as? [String: CGFloat] {
                        let controlMaxX = (control["x"] ?? 0) + (control["width"] ?? 0)
                        let containerMaxX = (container["x"] ?? 0) + (container["width"] ?? 0)
                        #expect(controlMaxX <= expectedLeftWidth - 8.0 + 0.5,
                                "\(tag): \(id) controlMaxX=\(controlMaxX) crossed left seam \(expectedLeftWidth - 8.0)")
                        #expect(containerMaxX <= expectedLeftWidth - 8.0 + 0.5,
                                "\(tag): \(id) containerMaxX=\(containerMaxX) crossed left seam \(expectedLeftWidth - 8.0)")
                    }
                }
            } else {
                #expect(metrics["left_panel_visible"] as? Bool == true, "\(tag): left-panel must stay visible when collapsed")
            }

            // 2. 中间正文列项严格留在中间正文列内
            if leftShown {
                if let source = items["source-mode"]?["control"] as? [String: CGFloat] {
                    let minX = source["x"] ?? 0
                    #expect(minX >= expectedLeftWidth + 4.0 - 0.5,
                            "\(tag): source-mode minX=\(minX) < leftWidth+4 (\(expectedLeftWidth + 4.0))")
                }
                if let tabs = items["editor-tabs"]?["control"] as? [String: CGFloat] {
                    let minX = tabs["x"] ?? 0
                    #expect(minX >= expectedLeftWidth + 4.0 - 0.5,
                            "\(tag): editor-tabs minX=\(minX) < leftWidth+4 (\(expectedLeftWidth + 4.0))")
                }
            }
            if rightShown {
                if let readEdit = items["read-edit-toggle"]?["control"] as? [String: CGFloat] {
                    let maxX = (readEdit["x"] ?? 0) + (readEdit["width"] ?? 0)
                    #expect(maxX <= windowWidth - expectedRightWidth - 4.0 + 0.5,
                            "\(tag): read-edit-toggle maxX=\(maxX) > rightEdge-4 (\(windowWidth - expectedRightWidth - 4.0))")
                }
                if let tabs = items["editor-tabs"]?["control"] as? [String: CGFloat] {
                    let maxX = (tabs["x"] ?? 0) + (tabs["width"] ?? 0)
                    #expect(maxX <= windowWidth - expectedRightWidth - 4.0 + 0.5,
                            "\(tag): editor-tabs maxX=\(maxX) > rightEdge-4 (\(windowWidth - expectedRightWidth - 4.0))")
                }
            }

            // 3. 右侧栏内所有可见 right-* 项严格留在右侧栏（minX >= windowWidth - rightWidth + 8.0）
            if rightShown {
                for id in ["right-add", "right-tools", "right-panel"] {
                    if let entry = items[id], let control = entry["control"] as? [String: CGFloat],
                       let container = entry["container"] as? [String: CGFloat] {
                        let controlMinX = control["x"] ?? 0
                        let containerMinX = container["x"] ?? 0
                        #expect(controlMinX >= windowWidth - expectedRightWidth + 8.0 - 0.5,
                                "\(tag): \(id) controlMinX=\(controlMinX) crossed right seam \(windowWidth - expectedRightWidth + 8.0)")
                        #expect(containerMinX >= windowWidth - expectedRightWidth + 8.0 - 0.5,
                                "\(tag): \(id) containerMinX=\(containerMinX) crossed right seam \(windowWidth - expectedRightWidth + 8.0)")
                    }
                }
            } else {
                #expect(metrics["right_panel_visible"] as? Bool == true, "\(tag): right-panel must stay visible when collapsed")
            }

            // 4. 所有可见独立圆钮保持各自独立 36×36 pt 原生 NSToolbarPlatterView
            let standaloneIDs = ["left-panel", "left-add", "source-mode", "read-edit-toggle", "right-add", "right-panel"]
            var visibleStandaloneCount = 0
            for id in standaloneIDs {
                if let entry = items[id] {
                    visibleStandaloneCount += 1
                    #expect(entry["in_platter"] as? Bool == true, "\(tag): \(id) missing NSToolbarPlatterView")
                    #expect((entry["platter_center_delta"] as? CGFloat ?? 99) <= 1.0, "\(tag): \(id) platter center delta")
                    let control = try #require(entry["control"] as? [String: CGFloat])
                    #expect(abs((control["width"] ?? 0) - 36) <= 1.0, "\(tag): \(id) width=\(control["width"] ?? 0)")
                    #expect(abs((control["height"] ?? 0) - 36) <= 1.0, "\(tag): \(id) height=\(control["height"] ?? 0)")
                }
            }
            #expect(metrics["distinct_item_platter_count"] as? Int == visibleStandaloneCount,
                    "\(tag): standalone buttons must never merge platters (\(metrics["distinct_item_platter_count"] ?? -1) vs \(visibleStandaloneCount))")
        }

        // 单组 + 多组纵向分屏两轮连续改宽压测（覆盖核心宽序列 + 阈值边界密集往返）
        let primarySweep: [CGFloat] = [304, 285, 260, 220, 215, 180, 215, 260, 285, 304, 360, 420, 304]
        let boundarySweep: [CGFloat] = [290, 292, 294, 296, 298, 300, 302, 299, 297, 295, 293, 291, 304]

        for multiGroup in [false, true] {
            if multiGroup {
                layout.splitTool(in: .left, preferredTool: .tool(.search), usableHeight: 640)
                layout.splitTool(in: .right, preferredTool: .tool(.backlinks), usableHeight: 640)
                layout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 640)
                try await settle(120)
            }
            let prefix = multiGroup ? "multi" : "single"
            for (index, width) in (primarySweep + boundarySweep).enumerated() {
                // 直接驱动真实 NSSplitView 分隔条（模拟实时连续拖动）并同步模型宽度
                let divider = splitView.dividerThickness
                splitView.setPosition(width, ofDividerAt: 0)
                splitView.setPosition(splitView.bounds.width - width - divider, ofDividerAt: 1)
                layout.size = [.left: width, .right: width]
                try await settle(45)
                let liveLeft = splitView.arrangedSubviews[0].frame.width
                let liveRight = splitView.arrangedSubviews[2].frame.width
                try assertStepInvariants(
                    tag: "\(prefix)-step\(index)-w\(Int(width))",
                    expectedLeftWidth: liveLeft,
                    expectedRightWidth: liveRight,
                    leftShown: true,
                    rightShown: true
                )
            }
        }

        // 左右反复收起/展开循环
        let collapseSequence: [(String, Bool, Bool)] = [
            ("left-collapsed", false, true),
            ("both-collapsed", false, false),
            ("right-collapsed", true, false),
            ("both-reopened", true, true),
            ("left-collapsed-again", false, true),
            ("both-reopened-final", true, true),
        ]
        for (name, leftOn, rightOn) in collapseSequence {
            layout.visible[.left] = leftOn
            layout.visible[.right] = rightOn
            try await settle(140)
            let liveLeft = leftOn ? splitView.arrangedSubviews[0].frame.width : 0
            let liveRight = rightOn ? splitView.arrangedSubviews[2].frame.width : 0
            try assertStepInvariants(
                tag: "collapse-\(name)",
                expectedLeftWidth: liveLeft,
                expectedRightWidth: liveRight,
                leftShown: leftOn,
                rightShown: rightOn
            )
        }

        // 非 Markdown 文档隐藏 source-mode，读写切换更新 read-edit-toggle，空标签隐藏中间 3 项
        workspace.openNote("Plain.txt")
        for _ in 0..<100 where workspace.selected != "Plain.txt" || workspace.current?.document == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        try await settle(120)
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "source-mode" })
        #expect(toolbar.items.contains { $0.itemIdentifier.rawValue == "editor-tabs" })
        #expect(toolbar.items.contains { $0.itemIdentifier.rawValue == "read-edit-toggle" })

        let wasReading = workspace.current?.document?.reading ?? true
        workspace.toggleView()
        try await settle(120)
        let toggleItem = try #require(toolbar.items.first { $0.itemIdentifier.rawValue == "read-edit-toggle" })
        #expect(toggleItem.label == (wasReading ? L10n.string("Reading") : L10n.string("Editing")))

        // 验证 source-mode 按钮在 Markdown 文档开启源码模式时失焦态柔化变暗
        workspace.selected = "Alpha.md"
        try await settle(100)
        workspace.toggleSourceMode()
        try await settle(100)
        let sourceBtn = try #require(toolbar.items.first { $0.itemIdentifier.rawValue == "source-mode" }?.view as? NSButton)
        #expect(sourceBtn.contentTintColor != nil)
        var sourceInactiveAlpha: CGFloat = 1.0
        window.effectiveAppearance.performAsCurrentDrawingAppearance {
            sourceInactiveAlpha = sourceBtn.contentTintColor?.usingColorSpace(.sRGB)?.alphaComponent ?? 1.0
        }
        #expect(sourceInactiveAlpha < 0.60, "后台失焦窗口中激活的 source-mode 强调色必须柔和变暗，实测 alpha=\(sourceInactiveAlpha)")

        workspace.closeAllTabs()
        try await settle(140)
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "source-mode" })
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "editor-tabs" })
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "read-edit-toggle" })
        #expect(toolbar.items.contains { $0.itemIdentifier == .sidebarTrackingSeparator })
        #expect(toolbar.items.contains { $0.itemIdentifier == .inspectorTrackingSeparator })

        await workspace.releaseDocuments()
        await context.close()
    }
}
