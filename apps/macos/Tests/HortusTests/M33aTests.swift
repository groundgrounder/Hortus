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
}
