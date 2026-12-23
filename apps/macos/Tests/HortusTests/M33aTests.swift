import AppKit
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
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
        // macOS 27.0.1 容器内边距 +8 pt 下左侧栏 3 工具 + left-add 完整态需 >= 306 pt（见 M28Tests.swift:576），
        // 初始基准取 320 pt 以双版本稳定展示全部 6 枚独立圆钮；下方守缝矩阵仍实测 304 pt。
        layout.size[.left] = 320
        layout.size[.right] = 304

        let window = try #require(application.vaultController(for: record).window)
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 760))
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
            let splitController = try #require(
                walkViews(content).compactMap { $0.nextResponder as? VaultSplitViewController }.first
            )
            let sideHosts = [splitController.splitViewItems[0], splitController.splitViewItems[2]]
                .compactMap { $0.viewController as? NSHostingController<AnyView> }
            let noteSplit = try #require(splitController.noteSplitController)
            let paneHosts = noteSplit.splitViewItems.compactMap { $0.viewController as? NSHostingController<AnyView> }
            #expect(sideHosts.count == 2)
            #expect(paneHosts.count == 1)
            #expect(sideHosts.allSatisfy { $0.sizingOptions == [] })
            #expect(paneHosts.allSatisfy { $0.sizingOptions == [] })
            #expect(splitController.hostingSizingOptions == [[], [], []])
        }

        let baseline = M33aInspection.measure(window, layout: layout)
        #expect(window.titlebarAppearsTransparent == false, "主窗必须保持原生顶栏非透明以启用 NSTitlebarBackgroundView 与 NSScrollPocket 柔边模糊")
        #expect(baseline["titlebar_appears_transparent"] as? Bool == false)
        #expect((baseline["visible_titlebar_background_count"] as? Int ?? 0) >= 1)
        #expect(baseline["split_view_controllers"] as? Int == 2)
        #expect(baseline["note_split_controller_count"] as? Int == 1)
        #expect(baseline["split_item_behaviors"] as? [String] == ["sidebar", "default", "inspector"])
        #expect(baseline["note_split_pane_behaviors"] as? [String] == ["default"])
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
            let platter = try #require(entry["platter"] as? [String: CGFloat])
            #expect(abs((platter["width"] ?? 0) - 36) <= 1.0, "\(standaloneID) platter width=\(platter["width"] ?? 0)")
            #expect(abs((platter["height"] ?? 0) - 36) <= 1.0, "\(standaloneID) platter height=\(platter["height"] ?? 0)")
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
            TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: winW, height: 760))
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
        let standaloneWindowController = try #require(standaloneApp.standaloneWindowControllers[standaloneController.id])
        let standaloneWindow = try #require(standaloneWindowController.window)
        standaloneWindow.setFrame(NSRect(x: 80, y: 80, width: 960, height: 640), display: true)
        standaloneWindowController.show()
        TestWindowSupport.present(standaloneWindow)
        defer { standaloneWindow.close() }

        standaloneWindow.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(320))
        standaloneWindow.layoutIfNeeded()

        if let content = standaloneWindow.contentView {
            let standaloneSplit = try #require(
                walkViews(content).compactMap { $0.nextResponder as? StandaloneSplitViewController }.first
            )
            let detailHost = try #require(standaloneSplit.splitViewItems[0].viewController as? NSHostingController<StandaloneEditorPane>)
            let outlineHost = try #require(standaloneSplit.splitViewItems[1].viewController as? NSHostingController<StandaloneOutlinePane>)
            #expect(detailHost.sizingOptions == [])
            #expect(outlineHost.sizingOptions == [])
            #expect(standaloneSplit.hostingSizingOptions == [[], []])
            #expect(standaloneSplit.splitViewItems[0].titlebarSeparatorStyle == .none)
            #expect(standaloneSplit.splitViewItems[1].titlebarSeparatorStyle == .none)
        }

        let standaloneMetrics = M33aInspection.measureStandalone(standaloneWindow, controller: standaloneController)
        #expect(standaloneWindow.titlebarAppearsTransparent == false, "单文件窗必须保持原生顶栏非透明以启用柔边模糊")
        #expect(standaloneMetrics["titlebar_appears_transparent"] as? Bool == false)
        #expect((standaloneMetrics["visible_titlebar_background_count"] as? Int ?? 0) >= 1)
        #expect(standaloneMetrics["split_view_controllers"] as? Int == 1)
        #expect(standaloneMetrics["split_item_behaviors"] as? [String] == ["default", "inspector"])
        #expect((standaloneMetrics["split_divider_count"] as? Int ?? 0) >= 1)
        #expect((standaloneMetrics["sidebar_glass_effect_count"] as? Int ?? 0) >= 1)
        #expect(standaloneMetrics["distinct_item_platter_count"] as? Int == 4)
        #expect((standaloneMetrics["center_spread"] as? CGFloat ?? 99) <= 1.0)
        #expect(standaloneMetrics["window_constraints_reported"] as? Int == 0)
        let standaloneItems = try #require(standaloneMetrics["items"] as? [String: [String: Any]])
        for standaloneID in ["standalone-open-folder", "standalone-source-mode", "standalone-toggle-view", "standalone-toggle-outline"] {
            let entry = try #require(standaloneItems[standaloneID])
            let platter = try #require(entry["platter"] as? [String: CGFloat])
            let platterWidth = platter["width"] ?? 0
            #expect(platterWidth >= 35 && platterWidth <= 42, "\(standaloneID) platter width=\(platterWidth)")
            #expect(abs((platter["height"] ?? 0) - 36) <= 1.0, "\(standaloneID) platter height=\(platter["height"] ?? 0)")
        }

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
        layout.size[.left] = 360
        layout.size[.right] = 360

        let window = try #require(application.vaultController(for: record).window)
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 760))
        application.applyShowToolbarLabels(true)
        defer {
            application.applyShowToolbarLabels(false)
            window.close()
        }

        window.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(450))
        window.layoutIfNeeded()

        let metrics = M33aInspection.measure(window, layout: layout)
        #expect(metrics["titlebar_appears_transparent"] as? Bool == false)
        #expect((metrics["visible_titlebar_background_count"] as? Int ?? 0) >= 1)
        #expect(metrics["display_mode"] as? UInt == NSToolbar.DisplayMode.iconAndLabel.rawValue)
        #expect((metrics["center_spread"] as? CGFloat ?? 99) <= 1.0)
        #expect((metrics["left_clearance"] as? CGFloat ?? -1) >= 8.0)
        #expect((metrics["right_clearance"] as? CGFloat ?? -1) >= 8.0)
        #expect(metrics["first_responder_in_toolbar"] as? Bool == false)
        #expect(metrics["window_constraints_reported"] as? Int == 0)

        let items = try #require(metrics["items"] as? [String: [String: Any]])
        let expectedLabeledIDs = [
            "left-tools", "left-add", "left-panel",
            "source-mode", "read-edit-toggle",
            "right-panel", "right-add", "right-tools",
        ]
        let standalonePlatterIDs = Set(["left-panel", "left-add", "source-mode", "read-edit-toggle", "right-add", "right-panel"])
        let flexAdjacentIDs = Set(["left-add", "left-panel", "source-mode", "read-edit-toggle", "right-panel", "right-add"])
        var recordedDeltas: [String: CGFloat] = [:]
        for id in expectedLabeledIDs {
            let entry = try #require(items[id], "开启文字标签且左右侧栏 360 pt 时必须可见 \(id)")
            let labelFrame = try #require(entry["label_frame"] as? [String: CGFloat], "\(id) 必须采集到非空 label_frame")
            #expect((labelFrame["width"] ?? 0) > 0 && (labelFrame["height"] ?? 0) > 0)
            let delta = try #require(entry["label_center_delta"] as? CGFloat, "\(id) 必须采集到非空数值 label_center_delta")
            recordedDeltas[id] = delta
            if flexAdjacentIDs.contains(id) {
                let containerDelta = try #require(
                    entry["label_container_center_delta"] as? CGFloat,
                    "\(id) 必须采集到非空数值 label_container_center_delta"
                )
                #expect(
                    min(delta, containerDelta) <= 1.5 && delta <= 2.5,
                    "\(id) 紧邻 flexibleSpace 的文字标签居中偏差超出系统间距范围：control=\(delta), container=\(containerDelta)"
                )
            } else {
                #expect(delta <= 1.0, "\(id) 文字标签相对控件居中偏差超出阈值：\(delta)")
            }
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

        let shellSource = try ["ShellView", "VaultWindowController", "VaultSplitViewController", "NoteSplitViewController", "ShellToolbarController"]
            .map { try String(contentsOf: sourcesDir.appendingPathComponent($0 + ".swift"), encoding: .utf8) }
            .joined(separator: "\n")
        #expect(!shellSource.contains(".toolbar {"), "ShellView 不得挂载 SwiftUI .toolbar 跨层抢权")
        #expect(!shellSource.contains("ToolbarTrackingSeparatorDelegate"), "ShellView 不得残留 ToolbarTrackingSeparatorDelegate 转发代理")
        #expect(!shellSource.contains("synchronizeSidebarTrackingSeparator"), "ShellView 不得在运行期插删 sidebarTrackingSeparator")
        #expect(!shellSource.contains("titlebarAppearsTransparent = true"), "ShellView 不得将 titlebarAppearsTransparent 设为 true 压灭原生顶栏模糊")
        #expect(shellSource.contains("window.titlebarAppearsTransparent = false"))
        #expect(shellSource.contains("leftHost.sizingOptions = []"))
        #expect(shellSource.contains("detailHost.sizingOptions = []"))
        #expect(shellSource.contains("rightHost.sizingOptions = []"))
        #expect(shellSource.contains("final class NoteSplitViewController: NSSplitViewController"))
        #expect(VaultSplitViewController.minimumDetailWidth == 260)
        #expect(shellSource.contains("final class ShellToolbarController: NSObject, NSToolbarDelegate"))
        #expect(shellSource.contains("NSTrackingSeparatorToolbarItem("))
        #expect(shellSource.contains("identifier: .sidebarTrackingSeparator"))
        #expect(shellSource.contains("identifier: .inspectorTrackingSeparator"))
        #expect(!shellSource.contains("NSViewControllerRepresentable"))
        #expect(shellSource.contains("window.contentViewController = splitController"))
        #expect(shellSource.contains("splitView = nativeSplit"))

        let standaloneSource = try String(contentsOf: sourcesDir.appendingPathComponent("StandaloneWindowView.swift"), encoding: .utf8)
        let standaloneControllerSource = try String(contentsOf: sourcesDir.appendingPathComponent("StandaloneWindowController.swift"), encoding: .utf8)
        let standaloneToolbarSource = try String(contentsOf: sourcesDir.appendingPathComponent("StandaloneToolbarController.swift"), encoding: .utf8)
        #expect(!standaloneSource.contains(".toolbar {"))
        #expect(standaloneControllerSource.contains("detailHost.sizingOptions = []"))
        #expect(standaloneControllerSource.contains("outlineHost.sizingOptions = []"))
        #expect(standaloneToolbarSource.contains(".inspectorTrackingSeparator"))

        let regionSource = try String(contentsOf: sourcesDir.appendingPathComponent("RegionView.swift"), encoding: .utf8)
        #expect(!regionSource.contains("ToolbarControlButton"))
        #expect(standaloneToolbarSource.contains("button.bezelStyle = .toolbar"))
        #expect(standaloneToolbarSource.contains("button.refusesFirstResponder = true"))

        let toolbarSource = try String(contentsOf: sourcesDir.appendingPathComponent("ShellToolbarController.swift"), encoding: .utf8)
        let addFactory = try #require(toolbarSource.range(of: "private func makeAddItem("))
        #expect(toolbarSource[addFactory.upperBound...].contains("symbol: \"plus\""))
        for source in [toolbarSource, standaloneToolbarSource] {
            #expect(source.contains("button.bezelStyle = .toolbar"))
            #expect(source.contains("isTemplate = true"))
            #expect(!source.contains("symbolConfiguration"))
            #expect(!source.contains("toolbarSymbolSize"))
        }
    }

    @Test func toolbarInactiveWindowDimmingCoversAllCustomControls() async throws {
        TestWindowSupport.ensureBackgroundHost()

        final class SimulatedKeyWindow: NSWindow {
            var simulatedIsKey = false
            override var isKeyWindow: Bool { simulatedIsKey }

            func setSimulatedKey(_ key: Bool) {
                simulatedIsKey = key
                NotificationCenter.default.post(
                    name: key ? NSWindow.didBecomeKeyNotification : NSWindow.didResignKeyNotification,
                    object: self
                )
            }
        }

        func allViews(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(allViews) }

        /// 渲染真实挂载于 `NSHostingView` 的生产组件，并可按子视图探针框精准采样单个子元素（图标、`|`、`▾`、关闭 `×`、主/副标题与未保存圆点）的局部对比度。
        func renderHostedRegions(
            _ rootView: AnyView,
            size: CGSize,
            appearance: NSAppearance.Name,
            probeIDs: [String],
            useCanvasBackground: Bool = false
        ) async throws -> (overall: Double, byProbe: [String: Double]) {
            let dark = appearance == .darkAqua
            let bgColor = dark
                ? Color(red: 0.14, green: 0.14, blue: 0.16)
                : Color(red: 0.96, green: 0.96, blue: 0.97)
            let wrapped = rootView
                .frame(width: size.width, height: size.height)
                .background(bgColor)
                .environment(\.colorScheme, dark ? .dark : .light)
            let host = NSHostingView(rootView: wrapped)
            host.frame = NSRect(origin: .zero, size: size)
            let window = NSWindow(
                contentRect: NSRect(x: 40, y: 40, width: size.width, height: size.height),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            TestWindowSupport.present(window)
            defer { window.close() }
            try await Task.sleep(for: .milliseconds(90))
            host.layoutSubtreeIfNeeded()
            host.displayIfNeeded()

            let scale: CGFloat = 2.0
            let pixelW = max(1, Int((host.bounds.width * scale).rounded()))
            let pixelH = max(1, Int((host.bounds.height * scale).rounded()))
            let rep = try #require(NSBitmapImageRep(
                bitmapDataPlanes: nil,
                pixelsWide: pixelW,
                pixelsHigh: pixelH,
                bitsPerSample: 8,
                samplesPerPixel: 4,
                hasAlpha: true,
                isPlanar: false,
                colorSpaceName: .deviceRGB,
                bytesPerRow: 0,
                bitsPerPixel: 0
            ))
            rep.size = host.bounds.size
            host.cacheDisplay(in: host.bounds, to: rep)

            func pixelLuminance(x: Int, y: Int) -> Double? {
                guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { return nil }
                return 0.2126 * Double(c.redComponent)
                    + 0.7152 * Double(c.greenComponent)
                    + 0.0722 * Double(c.blueComponent)
            }

            let cornerSamples = [
                (1, 1),
                (max(0, rep.pixelsWide - 2), 1),
                (1, max(0, rep.pixelsHigh - 2)),
                (max(0, rep.pixelsWide - 2), max(0, rep.pixelsHigh - 2)),
            ].compactMap { pixelLuminance(x: $0.0, y: $0.1) }.sorted()
            let canvasBg = try #require(cornerSamples.isEmpty ? nil : cornerSamples[cornerSamples.count / 2])

            func contrastInRect(_ rect: NSRect) -> Double {
                let minX = max(0, Int(floor(rect.minX * scale)))
                let maxX = min(rep.pixelsWide - 1, Int(ceil(rect.maxX * scale)))
                // NSBitmapImageRep 像素坐标系 y=0 在顶部，需相对 host.bounds.height 翻转（当 host 非 flipped 时）。
                let topY: CGFloat
                let bottomY: CGFloat
                if host.isFlipped {
                    topY = rect.minY
                    bottomY = rect.maxY
                } else {
                    topY = host.bounds.height - rect.maxY
                    bottomY = host.bounds.height - rect.minY
                }
                let minY = max(0, Int(floor(topY * scale)))
                let maxY = min(rep.pixelsHigh - 1, Int(ceil(bottomY * scale)))
                guard maxX > minX, maxY > minY else { return 0 }
                var lumValues: [Double] = []
                lumValues.reserveCapacity((maxX - minX + 1) * (maxY - minY + 1))
                for y in minY...maxY {
                    for x in minX...maxX {
                        guard let lum = pixelLuminance(x: x, y: y) else { continue }
                        lumValues.append(lum)
                    }
                }
                guard !lumValues.isEmpty else { return 0 }
                lumValues.sort()
                let bg = useCanvasBackground ? canvasBg : lumValues[lumValues.count / 2]
                let peak = dark ? lumValues[lumValues.count - 1] : lumValues[0]
                return abs(peak - bg)
            }

            let descendants = allViews(host)
            var byProbe: [String: Double] = [:]
            for id in probeIDs {
                let probe = try #require(descendants.first { $0.identifier?.rawValue == id }, "未找到生产子视图探针 \(id)")
                let rectInHost = probe.convert(probe.bounds, to: host)
                byProbe[id] = contrastInRect(rectInHost)
            }
            let overall = contrastInRect(host.bounds.insetBy(dx: 2, dy: 2))
            return (overall, byProbe)
        }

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

        // 2. 生产 ToolbarToolSwitcher（多组真 `|` 分隔线 + `.overflow` 真 `▾` 箭头 + 选中/未选中工具图标）逐项独立活跃 vs 失焦像素断言
        let appForSwitcher = ApplicationWorkspace()
        let switcherLayout = appForSwitcher.initial.layout
        let switcherWorkspace = appForSwitcher.initial.workspace
        #expect(switcherLayout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 640))
        let switcherGroups = switcherLayout.availableGroups(in: .right)
        #expect(switcherGroups.count == 2)
        let secondGroupID = switcherGroups[1].id
        // 右侧两组共 4 枚工具：分配 3 枚可见（含选中与未选中）+ 真 `|` 分隔线 + `.overflow` 真 `▾` 箭头
        let overflowBudget = ToolbarToolSwitcherLayout.overflowWidth(visibleCount: 3, groupCount: 2)
        let overflowResolution = ToolbarToolSwitcherLayout.resolve(
            availableWidth: overflowBudget,
            groupedTools: switcherGroups.map(\.tabs),
            selections: switcherGroups.map(\.selected),
            active: switcherGroups[0].selected
        )
        #expect(overflowResolution.mode == .overflow)
        #expect(overflowResolution.visibleTools.count == 3)
        let selectedToolSet = Set(switcherGroups.map(\.selected))
        let selectedTool = try #require(overflowResolution.visibleTools.first { selectedToolSet.contains($0) })
        let unselectedTool = try #require(overflowResolution.visibleTools.first { !selectedToolSet.contains($0) })
        let dividerProbe = "toolbar-group-divider-" + secondGroupID.uuidString
        let chevronProbe = "toolbar-right-chevron"
        let switcherProbes = [selectedTool.probeName, unselectedTool.probeName, dividerProbe, chevronProbe]

        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let switcherSize = CGSize(width: overflowResolution.capsuleWidth + 12, height: 44)
            let activeResult = try await renderHostedRegions(
                AnyView(
                    ToolbarToolSwitcher(region: .right, groups: switcherGroups, resolution: overflowResolution)
                        .environment(\.toolbarWindowActiveOverride, true)
                        .environment(appForSwitcher)
                        .environment(switcherLayout)
                        .environment(switcherWorkspace)
                ),
                size: switcherSize,
                appearance: appearance,
                probeIDs: switcherProbes
            )
            let inactiveResult = try await renderHostedRegions(
                AnyView(
                    ToolbarToolSwitcher(region: .right, groups: switcherGroups, resolution: overflowResolution)
                        .environment(\.toolbarWindowActiveOverride, false)
                        .environment(appForSwitcher)
                        .environment(switcherLayout)
                        .environment(switcherWorkspace)
                ),
                size: switcherSize,
                appearance: appearance,
                probeIDs: switcherProbes
            )
            for probe in switcherProbes {
                let activeC = try #require(activeResult.byProbe[probe])
                let inactiveC = try #require(inactiveResult.byProbe[probe])
                #expect(activeC > 0.03, "生产 ToolbarToolSwitcher 子元素 \(probe) 在活跃态必须可辨识 (\(appearance.rawValue)): \(activeC)")
                #expect(inactiveC < activeC * 0.72,
                        "生产 ToolbarToolSwitcher 子元素 \(probe) 在失焦态必须独立变暗 (\(appearance.rawValue): active=\(activeC), inactive=\(inactiveC))")
            }
        }

        // 3. 生产 EditorTabs（TabDragButton 文字色 + 真实关闭 `×` 按钮局部像素）独立活跃 vs 失焦断言
        func inspectProductionEditorTabs(windowActive: Bool, appearance: NSAppearance.Name) async throws -> (selAlpha: CGFloat, unselAlpha: CGFloat, closeContrast: Double) {
            let dark = appearance == .darkAqua
            let bgColor = dark
                ? Color(red: 0.14, green: 0.14, blue: 0.16)
                : Color(red: 0.96, green: 0.96, blue: 0.97)
            let workspace = Workspace()
            workspace.tabs = [
                NoteTab(path: "Alpha.md", loading: false),
                NoteTab(path: "Beta.md", loading: false),
            ]
            workspace.selected = "Beta.md"
            let size = CGSize(width: 380, height: 48)
            let host = NSHostingView(
                rootView: EditorTabs(maximumWidth: 360)
                    .environment(workspace)
                    .environment(\.toolbarWindowActiveOverride, windowActive)
                    .environment(\.colorScheme, dark ? .dark : .light)
                    .frame(width: size.width, height: size.height)
                    .background(bgColor)
            )
            host.frame = NSRect(origin: .zero, size: size)
            let window = NSWindow(
                contentRect: NSRect(x: 40, y: 40, width: size.width, height: size.height),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            TestWindowSupport.present(window)
            defer { window.close() }
            try await Task.sleep(for: .milliseconds(90))
            host.layoutSubtreeIfNeeded()
            host.displayIfNeeded()

            let descendants = allViews(host)
            let buttons = descendants.compactMap { $0 as? TabDragButton.Button }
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

            let closeProbe = try #require(descendants.first { $0.identifier?.rawValue == "editor-tab-close-Beta.md" })
            let closeRect = closeProbe.convert(closeProbe.bounds, to: host)
            let scale: CGFloat = 2.0
            let rep = try #require(NSBitmapImageRep(
                bitmapDataPlanes: nil,
                pixelsWide: Int(size.width * scale),
                pixelsHigh: Int(size.height * scale),
                bitsPerSample: 8,
                samplesPerPixel: 4,
                hasAlpha: true,
                isPlanar: false,
                colorSpaceName: .deviceRGB,
                bytesPerRow: 0,
                bitsPerPixel: 0
            ))
            rep.size = host.bounds.size
            host.cacheDisplay(in: host.bounds, to: rep)

            let minX = max(0, Int(floor(closeRect.minX * scale)))
            let maxX = min(rep.pixelsWide - 1, Int(ceil(closeRect.maxX * scale)))
            let topY = host.isFlipped ? closeRect.minY : (host.bounds.height - closeRect.maxY)
            let bottomY = host.isFlipped ? closeRect.maxY : (host.bounds.height - closeRect.minY)
            let minY = max(0, Int(floor(topY * scale)))
            let maxY = min(rep.pixelsHigh - 1, Int(ceil(bottomY * scale)))
            var lumValues: [Double] = []
            for y in minY...maxY {
                for x in minX...maxX {
                    guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                    lumValues.append(0.2126 * Double(c.redComponent) + 0.7152 * Double(c.greenComponent) + 0.0722 * Double(c.blueComponent))
                }
            }
            lumValues.sort()
            let bg = lumValues[lumValues.count / 2]
            let peak = dark ? lumValues[lumValues.count - 1] : lumValues[0]
            return (activeAlpha, inactiveAlpha, abs(peak - bg))
        }

        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let activeTab = try await inspectProductionEditorTabs(windowActive: true, appearance: appearance)
            let inactiveTab = try await inspectProductionEditorTabs(windowActive: false, appearance: appearance)
            #expect(inactiveTab.selAlpha < activeTab.selAlpha * 0.65,
                    "失焦时选中标签文字必须显著变暗：active=\(activeTab.selAlpha), inactive=\(inactiveTab.selAlpha)")
            #expect(inactiveTab.unselAlpha < activeTab.unselAlpha * 0.65,
                    "失焦时非选中标签文字必须显著变暗：active=\(activeTab.unselAlpha), inactive=\(inactiveTab.unselAlpha)")
            #expect(activeTab.closeContrast > 0.04, "生产标签关闭 × 在活跃态必须清晰可见：\(activeTab.closeContrast)")
            #expect(inactiveTab.closeContrast < activeTab.closeContrast * 0.72,
                    "生产标签关闭 × 在失焦态必须独立变暗 (\(appearance.rawValue): active=\(activeTab.closeContrast), inactive=\(inactiveTab.closeContrast))")
        }

        // 4. 生产 StandaloneToolbarTitleView（主标题 + 未保存圆点 + 副标题路径）分区域独立活跃 vs 失焦像素断言
        let standaloneTitleProbes: [(id: String, minActiveContrast: Double, label: String)] = [
            ("standalone-title-main", 0.15, "主标题"),
            ("standalone-title-dirty-dot", 0.04, "未保存圆点"),
            ("standalone-title-subtitle", 0.08, "副标题路径"),
        ]
        let standaloneTitleProbeIDs = standaloneTitleProbes.map(\.id)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let titleSize = CGSize(width: 272, height: 44)
            let activeTitle = try await renderHostedRegions(
                AnyView(
                    StandaloneToolbarTitleView(
                        fileName: "StandaloneNote.md",
                        parentDirectory: "~/Documents/Notes",
                        dirty: true,
                        maxWidth: 260
                    )
                    .environment(\.toolbarWindowActiveOverride, true)
                    .padding(6)
                ),
                size: titleSize,
                appearance: appearance,
                probeIDs: standaloneTitleProbeIDs,
                useCanvasBackground: true
            )
            let inactiveTitle = try await renderHostedRegions(
                AnyView(
                    StandaloneToolbarTitleView(
                        fileName: "StandaloneNote.md",
                        parentDirectory: "~/Documents/Notes",
                        dirty: true,
                        maxWidth: 260
                    )
                    .environment(\.toolbarWindowActiveOverride, false)
                    .padding(6)
                ),
                size: titleSize,
                appearance: appearance,
                probeIDs: standaloneTitleProbeIDs,
                useCanvasBackground: true
            )
            #expect(activeTitle.overall > 0.15)
            #expect(inactiveTitle.overall < activeTitle.overall * 0.65,
                    "StandaloneToolbarTitleView 整体失焦态对比度必须显著低于活跃态 (\(appearance.rawValue): active=\(activeTitle.overall), inactive=\(inactiveTitle.overall))")
            for probe in standaloneTitleProbes {
                let activeC = try #require(activeTitle.byProbe[probe.id])
                let inactiveC = try #require(inactiveTitle.byProbe[probe.id])
                #expect(activeC > probe.minActiveContrast,
                        "StandaloneToolbarTitleView \(probe.label) (\(probe.id)) 在活跃态必须清晰可见 (\(appearance.rawValue): active=\(activeC))")
                #expect(inactiveC < activeC * 0.65,
                        "StandaloneToolbarTitleView \(probe.label) (\(probe.id)) 在失焦态必须显著变暗 (\(appearance.rawValue): active=\(activeC), inactive=\(inactiveC))")
            }
        }

        // 5. 真实窗口观测器（ToolbarWindowActivityObserverModifier）验证非 key -> key -> 非 key 双态切换
        var observedWindowActive: Bool?
        struct ActivityCaptureView: View {
            @Environment(\.toolbarWindowActive) private var active
            let onValue: (Bool) -> Void
            var body: some View {
                let _ = onValue(active)
                Color.clear.frame(width: 24, height: 24)
            }
        }
        let keyApp = ApplicationWorkspace()
        let keySplit = VaultSplitViewController(application: keyApp, record: keyApp.initial)
        let keyToggleWindow = SimulatedKeyWindow(contentViewController: keySplit)
        keyToggleWindow.isReleasedWhenClosed = false
        let keyToolbar = try #require(keySplit.toolbarController)
        keyToolbar.attach(to: keyToggleWindow)
        let observerHost = NSHostingView(
            rootView: ActivityCaptureView { observedWindowActive = $0 }
                .modifier(ToolbarWindowActivityObserverModifier())
                .environment(\.toolbarWindowActivityState, keyToolbar.activityState)
        )
        observerHost.frame = NSRect(x: 0, y: 0, width: 24, height: 24)
        keyToggleWindow.contentView?.superview?.addSubview(observerHost)
        TestWindowSupport.present(keyToggleWindow)
        defer { keyToggleWindow.close() }
        try await Task.sleep(for: .milliseconds(80))
        observerHost.layoutSubtreeIfNeeded()
        #expect(observedWindowActive == false, "后台非 key 窗口初始必须解析为失焦态")

        keyToggleWindow.setSimulatedKey(true)
        try await Task.sleep(for: .milliseconds(60))
        observerHost.layoutSubtreeIfNeeded()
        #expect(observedWindowActive == true, "窗口收到 didBecomeKeyNotification 后必须切换为活跃态")

        keyToggleWindow.setSimulatedKey(false)
        try await Task.sleep(for: .milliseconds(60))
        observerHost.layoutSubtreeIfNeeded()
        #expect(observedWindowActive == false, "窗口收到 didResignKeyNotification 后必须切回失焦态")

        // 6. 真实挂载主窗下 ShellToolbarController.activityState 与实挂载 source-mode NSButton.contentTintColor 活跃 ↔ 失焦双态切换
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let liveApp = ApplicationWorkspace()
        liveApp.core = fixture.core
        liveApp.configure(liveApp.initial)
        let liveRecord = liveApp.initial
        let liveWorkspace = liveRecord.workspace
        try "# Live Dimming\n\nBody.\n".write(
            to: fixture.vault.appendingPathComponent("Live.md"), atomically: true, encoding: .utf8
        )
        let liveContext = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        liveApp.contexts[liveContext.root] = liveContext
        await liveWorkspace.attach(liveContext, state: nil)
        for _ in 0..<100 where liveWorkspace.scanning {
            try await Task.sleep(for: .milliseconds(20))
        }
        liveWorkspace.openNote("Live.md")
        for _ in 0..<100 where liveWorkspace.current?.document == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        liveWorkspace.toggleSourceMode()
        for _ in 0..<50 where liveWorkspace.current?.document?.sourceMode != true {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(liveWorkspace.current?.document?.sourceMode == true)

        let liveSplit = VaultSplitViewController(application: liveApp, record: liveRecord)
        let liveWindow = SimulatedKeyWindow(contentViewController: liveSplit)
        liveWindow.styleMask.insert(.fullSizeContentView)
        liveWindow.toolbarStyle = .unified
        liveWindow.titleVisibility = .hidden
        liveSplit.toolbarController?.attach(to: liveWindow)
        liveSplit.requestSync()
        liveWindow.isReleasedWhenClosed = false
        liveRecord.window = liveWindow
        TestWindowSupport.present(liveWindow)
        TestWindowSupport.setFrameFittingScreenHeight(liveWindow, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 760))
        defer { liveWindow.close() }
        try await Task.sleep(for: .milliseconds(300))
        liveWindow.layoutIfNeeded()

        let toolbarController = try #require(liveWindow.toolbar?.delegate as? ShellToolbarController)
        let sourceBtn = try #require(liveWindow.toolbar?.items.first { $0.itemIdentifier.rawValue == "source-mode" }?.view as? NSButton)
        let tabsHostView = try #require(liveWindow.toolbar?.items.first { $0.itemIdentifier.rawValue == "editor-tabs" }?.view)
        let liveTabBtn = try #require(allViews(tabsHostView).compactMap { $0 as? TabDragButton.Button }.first)

        func resolvedAlpha(of button: NSButton, in window: NSWindow) -> CGFloat {
            var alpha: CGFloat = 0
            window.effectiveAppearance.performAsCurrentDrawingAppearance {
                alpha = button.contentTintColor?.usingColorSpace(.sRGB)?.alphaComponent ?? 0
            }
            return alpha
        }

        // 失焦初始态
        #expect(toolbarController.activityState.isActive == false)
        #expect(liveTabBtn.isToolbarWindowActive == false)
        let inactiveSourceAlpha = resolvedAlpha(of: sourceBtn, in: liveWindow)
        #expect(inactiveSourceAlpha > 0.20 && inactiveSourceAlpha < 0.60, "实挂载 source-mode 失焦态应柔和变暗：\(inactiveSourceAlpha)")

        // 切换至活跃态
        liveWindow.setSimulatedKey(true)
        try await Task.sleep(for: .milliseconds(80))
        liveWindow.layoutIfNeeded()
        #expect(toolbarController.activityState.isActive == true)
        #expect(liveTabBtn.isToolbarWindowActive == true)
        let activeSourceAlpha = resolvedAlpha(of: sourceBtn, in: liveWindow)
        #expect(activeSourceAlpha >= 0.99, "实挂载 source-mode 活跃态应恢复完整强调色：\(activeSourceAlpha)")
        #expect(inactiveSourceAlpha < activeSourceAlpha * 0.60)

        // 再次切回失焦态
        liveWindow.setSimulatedKey(false)
        try await Task.sleep(for: .milliseconds(80))
        liveWindow.layoutIfNeeded()
        #expect(toolbarController.activityState.isActive == false)
        #expect(liveTabBtn.isToolbarWindowActive == false)
        let reInactiveSourceAlpha = resolvedAlpha(of: sourceBtn, in: liveWindow)
        #expect(reInactiveSourceAlpha < activeSourceAlpha * 0.60, "实挂载 source-mode 再次失焦必须回落变暗：\(reInactiveSourceAlpha)")

        // 关闭源码模式时交回原生模板着色（nil）
        liveWorkspace.toggleSourceMode()
        try await Task.sleep(for: .milliseconds(80))
        #expect(sourceBtn.contentTintColor == nil)

        await liveWorkspace.releaseDocuments()
        await liveContext.close()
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

        let window = try #require(application.vaultController(for: record).window)
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 760))
        defer { window.close() }

        func settle(_ ms: Int = 80) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
        }
        try await settle(320)

        func findSplitController(in view: NSView) -> VaultSplitViewController? {
            if let hit = view.nextResponder as? VaultSplitViewController { return hit }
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

            // 1. 左侧栏内所有可见 left-* 项严格留在左侧栏（maxX <= leftWidth - 8.0，零放宽）且满足方案 A 顺序
            if leftShown {
                for id in ["left-tools", "left-add", "left-panel"] {
                    if let entry = items[id], let control = entry["control"] as? [String: CGFloat],
                       let container = entry["container"] as? [String: CGFloat] {
                        let controlMaxX = (control["x"] ?? 0) + (control["width"] ?? 0)
                        let containerMaxX = (container["x"] ?? 0) + (container["width"] ?? 0)
                        // 紧贴 .sidebarTrackingSeparator 的 left-panel 其可见控件严守 >= 8 pt，
                        // 系统 NSToolbarItemViewer 外框在分隔符侧保留 4 pt 透明留白（与 source-mode 一致）。
                        let containerMargin: CGFloat = id == "left-panel" ? 4.0 : 8.0
                        #expect(controlMaxX <= expectedLeftWidth - 8.0,
                                "\(tag): \(id) controlMaxX=\(controlMaxX) crossed left seam \(expectedLeftWidth - 8.0)")
                        #expect(containerMaxX <= expectedLeftWidth - containerMargin,
                                "\(tag): \(id) containerMaxX=\(containerMaxX) crossed left seam \(expectedLeftWidth - containerMargin)")
                    }
                }
                if let leftToolsCtrl = items["left-tools"]?["control"] as? [String: CGFloat],
                   let leftAddCtrl = items["left-add"]?["control"] as? [String: CGFloat] {
                    #expect((leftToolsCtrl["x"] ?? 0) + (leftToolsCtrl["width"] ?? 0) <= (leftAddCtrl["x"] ?? 0),
                            "\(tag): left-tools must stay left of left-add")
                }
                if let leftPanelCtrl = items["left-panel"]?["control"] as? [String: CGFloat] {
                    let outerID = items["left-add"] != nil ? "left-add" : "left-tools"
                    if let outerCtrl = items[outerID]?["control"] as? [String: CGFloat] {
                        #expect((outerCtrl["x"] ?? 0) + (outerCtrl["width"] ?? 0) <= (leftPanelCtrl["x"] ?? 0),
                                "\(tag): \(outerID) must stay left of left-panel")
                    }
                }
            } else {
                #expect(metrics["left_panel_visible"] as? Bool == true, "\(tag): left-panel must stay visible when collapsed")
                let sepIdx = toolbar.items.firstIndex { $0.itemIdentifier == .sidebarTrackingSeparator } ?? -1
                let leftIDs = sepIdx >= 0 ? toolbar.items[0..<sepIdx].map(\.itemIdentifier) : []
                #expect(leftIDs == [ShellToolbarController.ItemID.leftPanel],
                        "\(tag): collapsed left section must contain only left-panel, got \(leftIDs)")
                if let leftPanelCtrl = items["left-panel"]?["control"] as? [String: CGFloat] {
                    #expect((leftPanelCtrl["x"] ?? -1) >= 0 && (leftPanelCtrl["x"] ?? 0) + (leftPanelCtrl["width"] ?? 0) <= windowWidth,
                            "\(tag): collapsed left-panel out of window bounds")
                }
            }

            // 2. 中间正文列项严格留在中间正文列内（零放宽）
            if leftShown {
                if let source = items["source-mode"]?["control"] as? [String: CGFloat] {
                    let minX = source["x"] ?? 0
                    #expect(minX >= expectedLeftWidth + 4.0,
                            "\(tag): source-mode minX=\(minX) < leftWidth+4 (\(expectedLeftWidth + 4.0))")
                }
                if let tabs = items["editor-tabs"]?["control"] as? [String: CGFloat] {
                    let minX = tabs["x"] ?? 0
                    #expect(minX >= expectedLeftWidth + 4.0,
                            "\(tag): editor-tabs minX=\(minX) < leftWidth+4 (\(expectedLeftWidth + 4.0))")
                }
            }
            if rightShown {
                if let readEdit = items["read-edit-toggle"]?["control"] as? [String: CGFloat] {
                    let maxX = (readEdit["x"] ?? 0) + (readEdit["width"] ?? 0)
                    #expect(maxX <= windowWidth - expectedRightWidth - 4.0,
                            "\(tag): read-edit-toggle maxX=\(maxX) > rightEdge-4 (\(windowWidth - expectedRightWidth - 4.0))")
                }
                if let tabs = items["editor-tabs"]?["control"] as? [String: CGFloat] {
                    let maxX = (tabs["x"] ?? 0) + (tabs["width"] ?? 0)
                    #expect(maxX <= windowWidth - expectedRightWidth - 4.0,
                            "\(tag): editor-tabs maxX=\(maxX) > rightEdge-4 (\(windowWidth - expectedRightWidth - 4.0))")
                }
            }

            // 3. 右侧栏内所有可见 right-* 项严格留在右侧栏（minX >= windowWidth - rightWidth + 8.0，零放宽）且满足方案 A 顺序
            if rightShown {
                for id in ["right-panel", "right-add", "right-tools"] {
                    if let entry = items[id], let control = entry["control"] as? [String: CGFloat],
                       let container = entry["container"] as? [String: CGFloat] {
                        let controlMinX = control["x"] ?? 0
                        let containerMinX = container["x"] ?? 0
                        let controlMaxX = controlMinX + (control["width"] ?? 0)
                        // 紧贴 .inspectorTrackingSeparator 的 right-panel 其可见控件严守 >= 8 pt，
                        // 系统 NSToolbarItemViewer 外框在分隔符侧保留 4 pt 透明留白（与 read-edit-toggle 一致）。
                        let containerMargin: CGFloat = id == "right-panel" ? 4.0 : 8.0
                        #expect(controlMinX >= windowWidth - expectedRightWidth + 8.0,
                                "\(tag): \(id) controlMinX=\(controlMinX) crossed right seam \(windowWidth - expectedRightWidth + 8.0)")
                        #expect(containerMinX >= windowWidth - expectedRightWidth + containerMargin,
                                "\(tag): \(id) containerMinX=\(containerMinX) crossed right seam \(windowWidth - expectedRightWidth + containerMargin)")
                        #expect(controlMaxX <= windowWidth,
                                "\(tag): \(id) controlMaxX=\(controlMaxX) crossed window right edge \(windowWidth)")
                    }
                }
                if let rightPanelCtrl = items["right-panel"]?["control"] as? [String: CGFloat] {
                    let nextID = items["right-add"] != nil ? "right-add" : "right-tools"
                    if let nextCtrl = items[nextID]?["control"] as? [String: CGFloat] {
                        #expect((rightPanelCtrl["x"] ?? 0) + (rightPanelCtrl["width"] ?? 0) <= (nextCtrl["x"] ?? 0),
                                "\(tag): right-panel must stay left of \(nextID)")
                    }
                }
                if let rightAddCtrl = items["right-add"]?["control"] as? [String: CGFloat],
                   let rightToolsCtrl = items["right-tools"]?["control"] as? [String: CGFloat] {
                    #expect((rightAddCtrl["x"] ?? 0) + (rightAddCtrl["width"] ?? 0) <= (rightToolsCtrl["x"] ?? 0),
                            "\(tag): right-add must stay left of right-tools")
                }
            } else {
                #expect(metrics["right_panel_visible"] as? Bool == true, "\(tag): right-panel must stay visible when collapsed")
                let inspIdx = toolbar.items.firstIndex { $0.itemIdentifier == .inspectorTrackingSeparator } ?? -1
                let rightIDs = inspIdx >= 0 ? toolbar.items[(inspIdx + 1)...].map(\.itemIdentifier) : []
                #expect(rightIDs == [ShellToolbarController.ItemID.rightPanel],
                        "\(tag): collapsed right section must contain only right-panel, got \(rightIDs)")
                if let rightPanelCtrl = items["right-panel"]?["control"] as? [String: CGFloat] {
                    let minX = rightPanelCtrl["x"] ?? -1
                    let maxX = minX + (rightPanelCtrl["width"] ?? 0)
                    #expect(minX >= 0 && maxX <= windowWidth,
                            "\(tag): collapsed right-panel out of window bounds: \(minX)...\(maxX) vs \(windowWidth)")
                    if let readEditCtrl = items["read-edit-toggle"]?["control"] as? [String: CGFloat] {
                        #expect((readEditCtrl["x"] ?? 0) + (readEditCtrl["width"] ?? 0) <= minX,
                                "\(tag): collapsed right-panel must stay right of read-edit-toggle")
                    }
                }
            }

            // 4. 所有可见独立圆钮保持各自独立 36×36 pt 原生 NSToolbarPlatterView（同时直检 platter 自身宽高）
            let standaloneIDs = ["left-panel", "left-add", "source-mode", "read-edit-toggle", "right-add", "right-panel"]
            var visibleStandaloneCount = 0
            for id in standaloneIDs {
                if let entry = items[id] {
                    visibleStandaloneCount += 1
                    #expect(entry["in_platter"] as? Bool == true, "\(tag): \(id) missing NSToolbarPlatterView")
                    #expect((entry["platter_center_delta"] as? CGFloat ?? 99) <= 1.0, "\(tag): \(id) platter center delta")
                    let platter = try #require(entry["platter"] as? [String: CGFloat], "\(tag): \(id) missing platter rect")
                    #expect(abs((platter["width"] ?? 0) - 36) <= 1.0, "\(tag): \(id) platter width=\(platter["width"] ?? 0)")
                    #expect(abs((platter["height"] ?? 0) - 36) <= 1.0, "\(tag): \(id) platter height=\(platter["height"] ?? 0)")
                    let control = try #require(entry["control"] as? [String: CGFloat])
                    #expect(abs((control["width"] ?? 0) - 36) <= 1.0, "\(tag): \(id) width=\(control["width"] ?? 0)")
                    #expect(abs((control["height"] ?? 0) - 36) <= 1.0, "\(tag): \(id) height=\(control["height"] ?? 0)")
                }
            }
            #expect(metrics["distinct_item_platter_count"] as? Int == visibleStandaloneCount,
                    "\(tag): standalone buttons must never merge platters (\(metrics["distinct_item_platter_count"] ?? -1) vs \(visibleStandaloneCount))")
        }

        // 0. 900 pt 窄窗 + 双侧请求 390 / 390 + 2 份 Markdown：正文列须保持 >= 260 pt，零系统 » 溢出
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 900, height: 740))
        layout.size = [.left: 390, .right: 390]
        try await settle(220)
        let narrowLeftWidth = splitView.arrangedSubviews[0].frame.width
        let narrowRightWidth = splitView.arrangedSubviews[2].frame.width
        let narrowDetailWidth = window.frame.width - narrowLeftWidth - narrowRightWidth
        #expect(narrowDetailWidth >= 260.0, "900 pt 窗请求 390/390 侧栏时正文列必须保持 >= 260 pt，实测 \(narrowDetailWidth)")
        let narrowMetrics = M33aInspection.measure(window, layout: layout)
        #expect((narrowMetrics["detail_width"] as? CGFloat ?? 0) >= 260.0)
        #expect(narrowMetrics["toolbar_overflow_button_visible"] as? Bool == false, "900 pt 窗请求 390/390 侧栏时不得出现系统 » 溢出")
        let narrowItems = try #require(narrowMetrics["items"] as? [String: [String: Any]])
        for requiredCenterID in ["source-mode", "editor-tabs", "read-edit-toggle"] {
            #expect(narrowItems[requiredCenterID] != nil, "900 pt 窄窗下 \(requiredCenterID) 必须直接可见，不得退入溢出菜单")
            let visibleItem = toolbar.visibleItems?.first { $0.itemIdentifier.rawValue == requiredCenterID }
            #expect(visibleItem?.view?.window === window, "900 pt 窄窗下 \(requiredCenterID) 视图必须挂载在当前窗口")
        }
        try assertStepInvariants(
            tag: "narrow-900-req390",
            expectedLeftWidth: narrowLeftWidth,
            expectedRightWidth: narrowRightWidth,
            leftShown: true,
            rightShown: true
        )
        #expect(layout.size == [.left: 390, .right: 390], "窄窗受限夹紧不得破坏用户已设偏好的 390/390 宽度")

        // 恢复 1320 pt 窗宽后，左右侧栏自动回展至 390 / 390，随后切回 304 进入连续改宽压测
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 760))
        try await settle(180)
        #expect(abs(splitView.arrangedSubviews[0].frame.width - 390) <= 1.0)
        #expect(abs(splitView.arrangedSubviews[2].frame.width - 390) <= 1.0)
        layout.size = [.left: 304, .right: 304]
        try await settle(140)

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

    @Test func multiWindowSplitLifecyclePreservesWidthAllowsDraggingAndRestartsCleanly() async throws {
        TestWindowSupport.ensureBackgroundHost()

        // 1. 纯函数三栏宽度约束核验：900 pt 窗 + 390/390 须对称收紧且严格保持 detail >= 260 pt
        let clamped900 = VaultSplitViewController.resolveSidebarWidths(
            totalWidth: 900, dividerThickness: 1, leftShown: true, rightShown: true,
            requestedLeft: 390, requestedRight: 390
        )
        #expect(clamped900.left == 319 && clamped900.right == 319)
        #expect(900 - clamped900.left - clamped900.right - 2 >= 260)

        let asym900 = VaultSplitViewController.resolveSidebarWidths(
            totalWidth: 900, dividerThickness: 1, leftShown: true, rightShown: true,
            requestedLeft: 480, requestedRight: 200
        )
        #expect(asym900.left >= 180 && asym900.right >= 180)
        #expect(900 - asym900.left - asym900.right - 2 >= 260)

        let wide1320 = VaultSplitViewController.resolveSidebarWidths(
            totalWidth: 1320, dividerThickness: 1, leftShown: true, rightShown: true,
            requestedLeft: 390, requestedRight: 390
        )
        #expect(wide1320.left == 390 && wide1320.right == 390)

        // 2. 模拟「文件 → 打开文件夹…」在已有窗口 1 时打开第二窗口（初始窄过渡帧 + 残留 .leftMouseUp 事件）
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let vaultA = fixture.vault
        let vaultB = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m33a-vaultb-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: vaultB) }
        try FileManager.default.createDirectory(at: vaultB, withIntermediateDirectories: true)
        try "# Vault A\n\nBody A.\n".write(to: vaultA.appendingPathComponent("A.md"), atomically: true, encoding: .utf8)
        try "# Vault B\n\nBody B.\n".write(to: vaultB.appendingPathComponent("B.md"), atomically: true, encoding: .utf8)

        let suite = "hortus.tests.m33a.multiwindow.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let app = ApplicationWorkspace(userDefaults: defaults)
        await app.start(arguments: [], core: fixture.core)
        let record1 = try #require(await app.openFolderReturningRecord(vaultA.path))
        let window1 = try #require(app.vaultController(for: record1).window)
        TestWindowSupport.present(window1)
        TestWindowSupport.setFrameFittingScreenHeight(window1, origin: NSPoint(x: 40, y: 40), size: NSSize(width: 1320, height: 760))
        defer { window1.close() }

        func findSplit(in view: NSView) -> VaultSplitViewController? {
            if let hit = view.nextResponder as? VaultSplitViewController { return hit }
            for child in view.subviews {
                if let hit = findSplit(in: child) { return hit }
            }
            return nil
        }

        try await Task.sleep(for: .milliseconds(250))
        window1.layoutIfNeeded()
        let split1 = try #require(window1.contentView.flatMap(findSplit))
        #expect(split1.hostingSizingOptions == [[], [], []])
        #expect(abs(split1.splitView.arrangedSubviews[0].frame.width - 304) <= 1.0)
        #expect(abs(split1.splitView.arrangedSubviews[2].frame.width - 304) <= 1.0)

        // 打开第二个文件夹窗口
        let record2 = try #require(await app.openFolderReturningRecord(vaultB.path))
        #expect(record2 !== record1)
        #expect(record2.layout.size == [.left: 304, .right: 304])

        // 主窗通常有 900 pt 下限，这里显式模拟过渡窄帧。
        let window2 = try #require(app.vaultController(for: record2).window)
        window2.minSize = .zero
        window2.setFrame(NSRect(x: 80, y: 80, width: 480, height: 560), display: true)
        TestWindowSupport.present(window2)
        defer { window2.close() }

        try await Task.sleep(for: .milliseconds(80))
        window2.layoutIfNeeded()
        let split2 = try #require(window2.contentView.flatMap(findSplit))
        #expect(split2.hostingSizingOptions == [[], [], []])

        let native = try #require(split2.splitView as? HortusSplitView)
        #expect(split2.requiredMinWidth == 620 + 2 * native.dividerThickness)
        #expect(!split2.isReadyForLiveGeometry)
        // 真实同窗与跨窗残留抬起事件不应开启拖动，也不能写回过渡帧的宽度。
        for source in [window1, window2] {
            let event = try #require(NSEvent.mouseEvent(with: .leftMouseUp, location: .zero, modifierFlags: [],
                timestamp: 1, windowNumber: source.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 0))
            native.mouseUp(with: event)
            #expect(!split2.isUserDraggingDivider)
        }
        split2.splitView.adjustSubviews()
        try await Task.sleep(for: .milliseconds(60))
        #expect(record2.layout.size == [.left: 304, .right: 304], "残留 .leftMouseUp 绝不得污染第二窗口 layout.size")
        #expect(app.latestSize == [.left: 304, .right: 304], "残留 .leftMouseUp 绝不得污染 application.latestSize")

        // 注册窗口并将窗口 2 从窄过渡帧撑开至标准 1320 pt
        window2.minSize = NSSize(width: 900, height: 560)
        TestWindowSupport.setFrameFittingScreenHeight(window2, origin: NSPoint(x: 80, y: 80), size: NSSize(width: 1320, height: 760))
        try await Task.sleep(for: .milliseconds(260))
        window2.layoutIfNeeded()

        #expect(abs(split2.splitView.arrangedSubviews[0].frame.width - 304) <= 1.0,
                "窗口 2 撑开至 1320 后左侧栏必须按模板宽 304 舒展，实测 \(split2.splitView.arrangedSubviews[0].frame.width)")
        #expect(abs(split2.splitView.arrangedSubviews[2].frame.width - 304) <= 1.0,
                "窗口 2 撑开至 1320 后右侧栏必须按模板宽 304 舒展，实测 \(split2.splitView.arrangedSubviews[2].frame.width)")
        #expect(record2.layout.size == [.left: 304, .right: 304])
        #expect(app.latestSize == [.left: 304, .right: 304])

        // 3. 验证真实交互拖拽双向顺滑改宽且拖拽中 sync 绝不反拉回弹
        let divider2 = split2.splitView.dividerThickness
        native.onDividerDragStateChanged?(true, 0)
        split2.splitView.setPosition(370, ofDividerAt: 0)
        #expect(split2.isUserDraggingDivider == true)
        #expect(abs(split2.splitView.arrangedSubviews[0].frame.width - 370) <= 1.0)
        #expect(record2.layout.size[.left] == 304)
        // 拖动中合批同步不得将分栏拉回模板宽度。
        split2.requestSync()
        try await Task.sleep(for: .milliseconds(25))
        #expect(abs(split2.splitView.arrangedSubviews[0].frame.width - 370) <= 1.0)
        // 反向拖窄至 240 pt
        split2.splitView.setPosition(240, ofDividerAt: 0)
        #expect(abs(split2.splitView.arrangedSubviews[0].frame.width - 240) <= 1.0)
        native.onDividerDragStateChanged?(false, nil)
        #expect(split2.isUserDraggingDivider == false)
        #expect(abs((record2.layout.size[.left] ?? 0) - 240) <= 1.0)

        // 右侧分栏缝双向拖动（304 -> 230 -> 350）
        native.onDividerDragStateChanged?(true, 1)
        split2.splitView.setPosition(split2.splitView.bounds.width - 230 - divider2, ofDividerAt: 1)
        #expect(split2.isUserDraggingDivider == true)
        #expect(abs(split2.splitView.arrangedSubviews[2].frame.width - 230) <= 1.0)
        split2.requestSync()
        try await Task.sleep(for: .milliseconds(25))
        #expect(abs(split2.splitView.arrangedSubviews[2].frame.width - 230) <= 1.0)
        split2.splitView.setPosition(split2.splitView.bounds.width - 350 - divider2, ofDividerAt: 1)
        #expect(abs(split2.splitView.arrangedSubviews[2].frame.width - 350) <= 1.0)
        native.onDividerDragStateChanged?(false, nil)
        #expect(split2.isUserDraggingDivider == false)

        try await Task.sleep(for: .milliseconds(80))
        #expect(abs((record2.layout.size[.left] ?? 0) - 240) <= 1.0)
        #expect(abs((record2.layout.size[.right] ?? 0) - 350) <= 1.0)
        #expect(abs((app.latestSize[.left] ?? 0) - 240) <= 1.0)
        #expect(abs((app.latestSize[.right] ?? 0) - 350) <= 1.0)

        // 4. 退出并重启后，第二窗口侧栏宽度与模板宽度完整保留（零 180 pt 污损）
        let record2ID = record2.id
        await withCheckedContinuation { continuation in
            app.beginShutdownCleanup { continuation.resume() }
        }

        let restarted = ApplicationWorkspace(userDefaults: try #require(UserDefaults(suiteName: suite)))
        await restarted.start(arguments: [], core: fixture.core)
        let restoredRecord2 = try #require(restarted.records.first { $0.id == record2ID })
        #expect(abs((restoredRecord2.layout.size[.left] ?? 0) - 240) <= 1.0,
                "重启后第二窗口左侧栏宽应保留 240 pt，实测 \(restoredRecord2.layout.size[.left] ?? -1)")
        #expect(abs((restoredRecord2.layout.size[.right] ?? 0) - 350) <= 1.0,
                "重启后第二窗口右侧栏宽应保留 350 pt，实测 \(restoredRecord2.layout.size[.right] ?? -1)")
        #expect(abs((restarted.latestSize[.left] ?? 0) - 240) <= 1.0)
        #expect(abs((restarted.latestSize[.right] ?? 0) - 350) <= 1.0)

        await withCheckedContinuation { continuation in
            restarted.beginShutdownCleanup { continuation.resume() }
        }

        // 5. 单文件轻量窗 StandaloneNativeSplitView.Host 同步验证 sizingOptions == []、窄帧过滤与交互拖拽
        let standaloneFile = vaultA.appendingPathComponent("StandaloneDrag.md")
        try "# Standalone\n\n## Heading\n\nBody.\n".write(to: standaloneFile, atomically: true, encoding: .utf8)
        let standaloneApp = ApplicationWorkspace()
        standaloneApp.core = fixture.core
        _ = await standaloneApp.openExternalURLs([standaloneFile], presentAlerts: false)
        let standaloneController = try #require(standaloneApp.standaloneRecords.first)
        standaloneController.outlineVisible = true
        standaloneController.outlineWidth = 280
        let standaloneWindowController = try #require(standaloneApp.standaloneWindowControllers[standaloneController.id])
        let standaloneWindow = try #require(standaloneWindowController.window)
        standaloneWindow.setFrame(NSRect(x: 90, y: 90, width: 620, height: 520), display: true)
        standaloneWindowController.show()
        defer { standaloneWindowController.close() }

        func findStandaloneSplit(in view: NSView) -> StandaloneSplitViewController? {
            if let hit = view.nextResponder as? StandaloneSplitViewController { return hit }
            for child in view.subviews {
                if let hit = findStandaloneSplit(in: child) { return hit }
            }
            return nil
        }

        try await Task.sleep(for: .milliseconds(80))
        standaloneWindow.layoutIfNeeded()
        let standaloneSplit = try #require(standaloneWindow.contentView.flatMap(findStandaloneSplit))
        #expect(standaloneSplit.hostingSizingOptions == [[], []])

        let outlineSplit = try #require(standaloneSplit.splitView as? HortusSplitView)
        #expect(standaloneSplit.requiredMinWidth == 420 + outlineSplit.dividerThickness)
        let release = try #require(NSEvent.mouseEvent(with: .leftMouseUp, location: .zero, modifierFlags: [],
            timestamp: 1, windowNumber: standaloneWindow.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 0))
        outlineSplit.mouseUp(with: release)
        standaloneSplit.splitView.adjustSubviews()
        #expect(abs(standaloneController.outlineWidth - 280) <= 1.0)

        standaloneWindow.setFrame(NSRect(x: 90, y: 90, width: 920, height: 640), display: true)
        try await Task.sleep(for: .milliseconds(220))
        standaloneWindow.layoutIfNeeded()
        #expect(abs(standaloneSplit.splitView.arrangedSubviews[1].frame.width - 280) <= 1.0)

        outlineSplit.onDividerDragStateChanged?(true, 0)
        let sDiv = standaloneSplit.splitView.dividerThickness
        standaloneSplit.splitView.setPosition(standaloneSplit.splitView.bounds.width - 220 - sDiv, ofDividerAt: 0)
        #expect(standaloneSplit.isUserDraggingDivider == true)
        standaloneSplit.requestSync()
        #expect(abs(standaloneSplit.splitView.arrangedSubviews[1].frame.width - 220) <= 1.0)
        standaloneSplit.splitView.setPosition(standaloneSplit.splitView.bounds.width - 320 - sDiv, ofDividerAt: 0)
        #expect(standaloneController.outlineWidth == 280)
        outlineSplit.onDividerDragStateChanged?(false, nil)
        #expect(standaloneSplit.isUserDraggingDivider == false)
        #expect(abs(standaloneController.outlineWidth - 320) <= 1.0)

        await standaloneApp.closeStandaloneAfterPromotion(standaloneController)
    }

    @Test func dividerDragConstraintsNeverShrinkOrCenterSplitViewInMainAndStandaloneWindows() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }

        func findViewController<T: NSViewController>(_ type: T.Type, in view: NSView) -> T? {
            if let hit = view.nextResponder as? T { return hit }
            for child in view.subviews {
                if let hit = findViewController(type, in: child) { return hit }
            }
            return nil
        }

        func assertSplitFillsWindow(
            _ splitView: NSSplitView,
            in window: NSWindow,
            expectedWindowSize: CGSize,
            tag: String
        ) {
            let rectInWindow = splitView.convert(splitView.bounds, to: nil)
            let windowWidth = window.frame.width
            let windowHeight = window.frame.height
            let rightGap = windowWidth - rectInWindow.maxX
            #expect(
                abs(windowWidth - expectedWindowSize.width) <= 0.5,
                "\(tag): window width=\(windowWidth) expected \(expectedWindowSize.width)"
            )
            #expect(
                abs(windowHeight - expectedWindowSize.height) <= 0.5,
                "\(tag): window height=\(windowHeight) expected \(expectedWindowSize.height)"
            )
            #expect(
                abs(rectInWindow.minX) <= 0.5,
                "\(tag): splitView minX=\(rectInWindow.minX) expected 0 (rect=\(rectInWindow), window=\(window.frame.size))"
            )
            #expect(
                abs(rectInWindow.width - windowWidth) <= 0.5,
                "\(tag): splitView width=\(rectInWindow.width) expected \(windowWidth) (rect=\(rectInWindow), window=\(window.frame.size))"
            )
            #expect(
                abs(rectInWindow.height - windowHeight) <= 0.5,
                "\(tag): splitView height=\(rectInWindow.height) expected \(windowHeight) (rect=\(rectInWindow), window=\(window.frame.size))"
            )
            #expect(
                abs(rightGap) <= 0.5,
                "\(tag): splitView rightGap=\(rightGap) expected 0 (rect=\(rectInWindow), window=\(window.frame.size))"
            )
        }

        func makeDragWidthConstraints(_ subviews: [NSView], widths: [CGFloat]) -> [NSLayoutConstraint] {
            zip(subviews, widths).map { subview, width in
                let constraint = subview.widthAnchor.constraint(equalToConstant: width)
                constraint.priority = .dragThatCannotResizeWindow
                return constraint
            }
        }

        // 1. 原生主窗：在 1320×740（及 960×640）窗口上激活临时 .dragThatCannotResizeWindow 窄宽约束，
        // 触发 layout.size 刷新导致 ZStack 重排与窗口连续改宽（1320 → 960 → 1480 → 1320），严禁收缩居中出现双侧空边。
        let application = ApplicationWorkspace()
        application.core = fixture.core
        application.configure(application.initial)
        let record = application.initial
        let layout = record.layout
        let workspace = record.workspace
        try "# Main Split Drag\n\n## Section\n\nBody.\n".write(
            to: fixture.vault.appendingPathComponent("SplitDrag.md"), atomically: true, encoding: .utf8
        )
        let context = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)
        for _ in 0..<100 where workspace.scanning {
            try await Task.sleep(for: .milliseconds(20))
        }
        workspace.openNote("SplitDrag.md")
        for _ in 0..<100 where workspace.current?.document == nil {
            try await Task.sleep(for: .milliseconds(20))
        }
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 304
        layout.size[.right] = 304

        let mainWindow = try #require(application.vaultController(for: record).window)
        TestWindowSupport.present(mainWindow)
        let mainBaselineSize = TestWindowSupport.setFrameFittingScreenHeight(
            mainWindow, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 740)
        )
        defer { mainWindow.close() }

        func settle(_ window: NSWindow, ms: Int = 120) async throws {
            window.contentView?.needsLayout = true
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.contentView?.needsLayout = true
            window.layoutIfNeeded()
        }

        try await settle(mainWindow, ms: 320)
        let mainContent = try #require(mainWindow.contentView)
        let mainSplitController = try #require(findViewController(VaultSplitViewController.self, in: mainContent))
        let mainSplitView = mainSplitController.splitView
        #expect(mainSplitView.arrangedSubviews.count == 3)
        assertSplitFillsWindow(
            mainSplitView,
            in: mainWindow,
            expectedWindowSize: mainBaselineSize,
            tag: "main-baseline-1320x740"
        )

        // 复现真机探针场景：左 202 + 中 637 + 右 192 = 1031 < 1320 的临时拖拽约束
        let mainDragConstraints1320 = makeDragWidthConstraints(
            mainSplitView.arrangedSubviews,
            widths: [202, 637, 192]
        )
        NSLayoutConstraint.activate(mainDragConstraints1320)
        defer { NSLayoutConstraint.deactivate(mainDragConstraints1320) }
        #expect(
            mainSplitController.view.fittingSize.width < 1200,
            "临时拖拽宽度约束必须实际压低 splitViewController.view.fittingSize.width，实测 \(mainSplitController.view.fittingSize.width)"
        )

        let nativeMain = try #require(mainSplitView as? HortusSplitView)
        nativeMain.onDividerDragStateChanged?(true, 1)
        mainSplitView.setPosition(mainSplitView.bounds.width - 192 - mainSplitView.dividerThickness, ofDividerAt: 1)
        #expect(mainSplitController.isUserDraggingDivider == true)

        for (step, sizes) in [(202, 192), (202, 236), (240, 210), (260, 280)].enumerated() {
            layout.size = [.left: CGFloat(sizes.0), .right: CGFloat(sizes.1)]
            try await settle(mainWindow, ms: 100)
            assertSplitFillsWindow(
                mainSplitView,
                in: mainWindow,
                expectedWindowSize: mainBaselineSize,
                tag: "main-drag1031-redraw-\(step)"
            )
        }

        nativeMain.onDividerDragStateChanged?(false, nil)

        let mainResizeSequence: [(CGFloat, CGFloat, CGFloat, CGFloat)] = [
            (1320, 740, 202, 192),
            (960, 640, 202, 192),
            (1480, 740, 240, 220),
            (1320, 740, 260, 250),
        ]
        for (width, height, leftW, rightW) in mainResizeSequence {
            let expectedSize = TestWindowSupport.setFrameFittingScreenHeight(
                mainWindow, origin: NSPoint(x: 60, y: 60), size: NSSize(width: width, height: height)
            )
            layout.size = [.left: leftW, .right: rightW]
            try await settle(mainWindow, ms: 140)
            assertSplitFillsWindow(
                mainSplitView,
                in: mainWindow,
                expectedWindowSize: expectedSize,
                tag: "main-drag1031-resize-\(Int(width))x\(Int(height))"
            )
        }

        NSLayoutConstraint.deactivate(mainDragConstraints1320)

        // 960×640 窗口下激活总宽小于 960 的临时拖拽约束（190 + 360 + 190 = 740 < 960）
        let main960Size = TestWindowSupport.setFrameFittingScreenHeight(
            mainWindow, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 960, height: 640)
        )
        try await settle(mainWindow, ms: 140)
        let mainDragConstraints960 = makeDragWidthConstraints(
            mainSplitView.arrangedSubviews,
            widths: [190, 360, 190]
        )
        NSLayoutConstraint.activate(mainDragConstraints960)
        defer { NSLayoutConstraint.deactivate(mainDragConstraints960) }

        layout.size = [.left: 190, .right: 190]
        try await settle(mainWindow, ms: 120)
        assertSplitFillsWindow(
            mainSplitView,
            in: mainWindow,
            expectedWindowSize: main960Size,
            tag: "main-drag740-on-960x640"
        )

        let mainExpandedSize = TestWindowSupport.setFrameFittingScreenHeight(
            mainWindow, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1320, height: 740)
        )
        layout.size = [.left: 280, .right: 280]
        try await settle(mainWindow, ms: 140)
        assertSplitFillsWindow(
            mainSplitView,
            in: mainWindow,
            expectedWindowSize: mainExpandedSize,
            tag: "main-drag740-expand-1320x740"
        )

        NSLayoutConstraint.deactivate(mainDragConstraints960)
        try await settle(mainWindow, ms: 120)
        assertSplitFillsWindow(
            mainSplitView,
            in: mainWindow,
            expectedWindowSize: mainExpandedSize,
            tag: "main-post-drag-1320x740"
        )
        let mainPostMetrics = M33aInspection.measure(mainWindow, layout: layout)
        #expect(mainPostMetrics["window_constraints_reported"] as? Int == 0)

        await workspace.releaseDocuments()
        await context.close()

        // 2. 单文件窗 StandaloneNativeSplitView：在 960×640 与 1320×740 窗口上激活临时 .dragThatCannotResizeWindow 窄宽约束，
        // 触发 SwiftUI 重绘与窗口改宽（960 → 1320 → 960 → 1480 → 1320），严禁收缩居中。
        let standaloneFile = fixture.vault.appendingPathComponent("StandaloneSplitDrag.md")
        try "# Standalone Split Drag\n\n## Outline Section\n\nBody.\n".write(
            to: standaloneFile, atomically: true, encoding: .utf8
        )
        let standaloneApp = ApplicationWorkspace()
        standaloneApp.core = fixture.core
        _ = await standaloneApp.openExternalURLs([standaloneFile], presentAlerts: false)
        let standaloneController = try #require(standaloneApp.standaloneRecords.first)
        standaloneController.outlineVisible = true
        standaloneController.outlineWidth = 260

        let standaloneWindowController = try #require(standaloneApp.standaloneWindowControllers[standaloneController.id])
        let standaloneWindow = try #require(standaloneWindowController.window)
        standaloneWindowController.show()
        TestWindowSupport.present(standaloneWindow)
        let standaloneBaselineSize = TestWindowSupport.setFrameFittingScreenHeight(
            standaloneWindow, origin: NSPoint(x: 80, y: 80), size: NSSize(width: 960, height: 640)
        )
        defer { standaloneWindow.close() }

        try await settle(standaloneWindow, ms: 320)
        let standaloneContent = try #require(standaloneWindow.contentView)
        let standaloneSplitHost = try #require(findViewController(StandaloneSplitViewController.self, in: standaloneContent))
        let standaloneSplitView = standaloneSplitHost.splitView
        #expect(standaloneSplitView.arrangedSubviews.count == 2)
        assertSplitFillsWindow(
            standaloneSplitView,
            in: standaloneWindow,
            expectedWindowSize: standaloneBaselineSize,
            tag: "standalone-baseline-960x640"
        )

        // 510 + 192 = 702 < 960 的临时拖拽约束
        let standaloneDragConstraints = makeDragWidthConstraints(
            standaloneSplitView.arrangedSubviews,
            widths: [510, 192]
        )
        NSLayoutConstraint.activate(standaloneDragConstraints)
        defer { NSLayoutConstraint.deactivate(standaloneDragConstraints) }
        #expect(
            standaloneSplitHost.view.fittingSize.width < 860,
            "单文件窗临时拖拽宽度约束必须实际压低 fittingSize.width，实测 \(standaloneSplitHost.view.fittingSize.width)"
        )

        let nativeStandalone = try #require(standaloneSplitView as? HortusSplitView)
        nativeStandalone.onDividerDragStateChanged?(true, 0)
        standaloneSplitView.setPosition(
            standaloneSplitView.bounds.width - 192 - standaloneSplitView.dividerThickness,
            ofDividerAt: 0
        )
        #expect(standaloneSplitHost.isUserDraggingDivider == true)

        for (step, outlineW) in [192, 224, 260].enumerated() {
            standaloneController.outlineWidth = CGFloat(outlineW)
            standaloneController.toggleSourceMode()
            try await settle(standaloneWindow, ms: 100)
            assertSplitFillsWindow(
                standaloneSplitView,
                in: standaloneWindow,
                expectedWindowSize: standaloneBaselineSize,
                tag: "standalone-drag702-redraw-\(step)"
            )
        }

        nativeStandalone.onDividerDragStateChanged?(false, nil)

        let standaloneResizeSequence: [(CGFloat, CGFloat, CGFloat)] = [
            (1320, 740, 192),
            (960, 640, 210),
            (1480, 740, 260),
            (1320, 740, 240),
        ]
        var lastStandaloneExpectedSize = standaloneBaselineSize
        for (width, height, outlineW) in standaloneResizeSequence {
            let expectedSize = TestWindowSupport.setFrameFittingScreenHeight(
                standaloneWindow, origin: NSPoint(x: 80, y: 80), size: NSSize(width: width, height: height)
            )
            lastStandaloneExpectedSize = expectedSize
            standaloneController.outlineWidth = outlineW
            standaloneController.toggleSourceMode()
            try await settle(standaloneWindow, ms: 140)
            assertSplitFillsWindow(
                standaloneSplitView,
                in: standaloneWindow,
                expectedWindowSize: expectedSize,
                tag: "standalone-drag702-resize-\(Int(width))x\(Int(height))"
            )
        }

        NSLayoutConstraint.deactivate(standaloneDragConstraints)
        try await settle(standaloneWindow, ms: 120)
        assertSplitFillsWindow(
            standaloneSplitView,
            in: standaloneWindow,
            expectedWindowSize: lastStandaloneExpectedSize,
            tag: "standalone-post-drag-1320x740"
        )
        let standalonePostMetrics = M33aInspection.measureStandalone(standaloneWindow, controller: standaloneController)
        #expect(standalonePostMetrics["window_constraints_reported"] as? Int == 0)

        await standaloneApp.closeStandaloneAfterPromotion(standaloneController)
    }
}
