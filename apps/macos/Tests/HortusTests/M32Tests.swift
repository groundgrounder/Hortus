import AppKit
import Foundation
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M32Tests {
    // MARK: - Helpers

    private func walkAll(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap { walkAll($0) }
    }

    private func findProbe(_ id: String, in root: NSView) -> NSView? {
        if root.identifier?.rawValue == id { return root }
        for child in root.subviews {
            if let hit = findProbe(id, in: child) { return hit }
        }
        return nil
    }

    private func makeRightClickEvent(
        at locationInWindow: NSPoint,
        window: NSWindow,
        type: NSEvent.EventType = .rightMouseDown,
        modifiers: NSEvent.ModifierFlags = []
    ) throws -> NSEvent {
        try #require(NSEvent.mouseEvent(
            with: type,
            location: locationInWindow,
            modifierFlags: modifiers,
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 1,
            pressure: 1
        ))
    }

    private func frameInWindow(_ view: NSView, targetWindow: NSWindow) -> CGRect {
        let local = view.convert(view.bounds, to: nil)
        guard let host = view.window else { return local }
        if host === targetWindow { return local }
        return targetWindow.convertFromScreen(host.convertToScreen(local))
    }

    // MARK: - A1: 右键串扰边界加固、顶栏工具菜单隔离与 ⌘W 关闭隔离

    @Test func a1RightClickTargetingIsolatesNoteTabsToolbarToolsSidebarsAndEditorBody() async throws {
        _ = NSApplication.shared
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m32-a1-hit-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try "# Alpha\n\nBody A.\n".write(to: vaultDir.appendingPathComponent("Alpha.md"), atomically: true, encoding: .utf8)
        try "# Beta\n\nBody B.\n".write(to: vaultDir.appendingPathComponent("Beta.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        application.core = core
        let record = application.initial
        application.configure(record)
        let workspace = record.workspace
        let layout = record.layout
        let context = VaultContext(handle: try core.openVault(path: vaultDir.path))
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)

        workspace.openNote("Alpha.md")
        workspace.openNote("Beta.md")
        for _ in 0..<200 where workspace.tabs.contains(where: \.loading) {
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.selected = "Beta.md"
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 290
        layout.size[.right] = 315

        let rootView = ShellView()
            .environment(application)
            .environment(layout)
            .environment(workspace)
            .frame(minWidth: 960, minHeight: 600)
        let controller = NSHostingController(rootView: rootView)
        let window = NSWindow(contentViewController: controller)
        window.isReleasedWhenClosed = false
        window.setFrame(NSRect(x: 60, y: 60, width: 1320, height: 840), display: true)
        application.register(window, record: record)
        TestWindowSupport.present(window)

        let otherWindow = NSWindow(
            contentRect: NSRect(x: 60, y: 60, width: 1320, height: 840),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        otherWindow.isReleasedWhenClosed = false
        TestWindowSupport.present(otherWindow)

        defer {
            otherWindow.close()
            window.close()
        }

        func settle(_ ms: Int = 280) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
        }
        try await settle(320)

        let themeFrame = try #require(window.contentView?.superview)
        let allViews = walkAll(themeFrame)
        let tabButtons = allViews.compactMap { $0 as? TabDragButton.Button }
        let toolViews = allViews.compactMap { $0 as? ToolbarToolContextMenuView }.filter(\.isToolbarItem)

        let alphaButton = try #require(tabButtons.first { $0.path == "Alpha.md" })
        let betaButton = try #require(tabButtons.first { $0.path == "Beta.md" })
        #expect(toolViews.count >= 5)

        // 1. 顶栏笔记标签区域内右键 → 精确命中对应 TabDragButton（绝不误命其它标签或工具栏按钮）
        let alphaRect = frameInWindow(alphaButton, targetWindow: window)
        let betaRect = frameInWindow(betaButton, targetWindow: window)
        let alphaEvent = try makeRightClickEvent(at: NSPoint(x: alphaRect.midX, y: alphaRect.midY), window: window)
        let betaEvent = try makeRightClickEvent(at: NSPoint(x: betaRect.midX, y: betaRect.midY), window: window)

        #expect(TabDragButton.Button.targetButton(for: alphaEvent) === alphaButton)
        #expect(ToolbarToolContextMenuView.targetView(for: alphaEvent) == nil)
        #expect(TabDragButton.Button.targetButton(for: betaEvent) === betaButton)
        #expect(ToolbarToolContextMenuView.targetView(for: betaEvent) == nil)

        // 不同窗口相同坐标绝不跨窗拦截
        let otherWindowTabEvent = try makeRightClickEvent(at: NSPoint(x: alphaRect.midX, y: alphaRect.midY), window: otherWindow)
        #expect(TabDragButton.Button.targetButton(for: otherWindowTabEvent) == nil)
        #expect(ToolbarToolContextMenuView.targetView(for: otherWindowTabEvent) == nil)

        // 2. 左侧栏、右侧栏（上/中/下半区）与正文区右键 → 绝不被 TabDragButton 或 ToolbarToolContextMenuView 拦截
        let leftPanelProbe = try #require(findProbe("left-panel", in: themeFrame))
        let rightPanelProbe = try #require(findProbe("right-panel", in: themeFrame) ?? findProbe("group-content-\(layout.availableGroups(in: .right)[0].id.uuidString)", in: themeFrame))
        let editorProbe = try #require(findProbe("editor-column", in: themeFrame))

        let leftRect = frameInWindow(leftPanelProbe, targetWindow: window)
        let rightRect = frameInWindow(rightPanelProbe, targetWindow: window)
        let editorRect = frameInWindow(editorProbe, targetWindow: window)

        let nonToolbarPoints: [(String, NSPoint)] = [
            ("left-top", NSPoint(x: leftRect.midX, y: leftRect.minY + leftRect.height * 0.80)),
            ("left-mid", NSPoint(x: leftRect.midX, y: leftRect.midY)),
            ("left-bottom", NSPoint(x: leftRect.midX, y: leftRect.minY + leftRect.height * 0.18)),
            ("right-top", NSPoint(x: rightRect.midX, y: rightRect.minY + rightRect.height * 0.80)),
            ("right-mid", NSPoint(x: rightRect.midX, y: rightRect.midY)),
            ("right-bottom", NSPoint(x: rightRect.midX, y: rightRect.minY + rightRect.height * 0.18)),
            ("editor-top", NSPoint(x: editorRect.midX, y: editorRect.minY + editorRect.height * 0.78)),
            ("editor-mid", NSPoint(x: editorRect.midX, y: editorRect.midY)),
            ("editor-bottom", NSPoint(x: editorRect.midX, y: editorRect.minY + editorRect.height * 0.20)),
        ]
        for (label, point) in nonToolbarPoints {
            let event = try makeRightClickEvent(at: point, window: window)
            #expect(
                TabDragButton.Button.targetButton(for: event) == nil,
                "\(label) 坐标 \(point) 绝不能被 TabDragButton.rightClickMonitor 拦截"
            )
            #expect(
                ToolbarToolContextMenuView.targetView(for: event) == nil,
                "\(label) 坐标 \(point) 绝不能被 ToolbarToolContextMenuView.rightClickMonitor 拦截"
            )
        }

        // 3. 每个顶栏工具图标右键精确命中自身（绝不串到相邻工具或笔记标签）；Control+左键生效、普通左键不拦截
        for toolView in toolViews {
            let rect = frameInWindow(toolView, targetWindow: window)
            let center = NSPoint(x: rect.midX, y: rect.midY)
            let rightEvent = try makeRightClickEvent(at: center, window: window)
            #expect(
                ToolbarToolContextMenuView.targetView(for: rightEvent) === toolView,
                "顶栏工具 \(toolView.tool.id) 右键必须精确命中自身"
            )
            #expect(
                TabDragButton.Button.targetButton(for: rightEvent) == nil,
                "顶栏工具 \(toolView.tool.id) 右键绝不能被笔记标签按钮拦截"
            )
            let ctrlLeft = try makeRightClickEvent(at: center, window: window, type: .leftMouseDown, modifiers: [.control])
            #expect(ToolbarToolContextMenuView.targetView(for: ctrlLeft) === toolView)
            let plainLeft = try makeRightClickEvent(at: center, window: window, type: .leftMouseDown, modifiers: [])
            #expect(ToolbarToolContextMenuView.targetView(for: plainLeft) == nil)
        }

        // 4. 极窄左侧栏（180 pt 紧凑下拉胶囊）右键同样精确命中且绝不误触笔记标签
        layout.size[.left] = 180
        try await settle(260)
        let narrowToolViews = walkAll(themeFrame).compactMap { $0 as? ToolbarToolContextMenuView }.filter(\.isToolbarItem)
        let leftCompactTool = try #require(narrowToolViews.first { layout.region(containing: $0.tool) == .left })
        let compactRect = frameInWindow(leftCompactTool, targetWindow: window)
        let compactRight = try makeRightClickEvent(at: NSPoint(x: compactRect.midX, y: compactRect.midY), window: window)
        #expect(ToolbarToolContextMenuView.targetView(for: compactRight) === leftCompactTool)
        #expect(TabDragButton.Button.targetButton(for: compactRight) == nil)

        // 5. 触发笔记标签右键「关闭标签页」只关被点笔记，不动任何侧栏工具
        let toolsBeforeNoteClose = Set(layout.staticTools)
        let betaMenu = betaButton.contextMenu()
        #expect(betaMenu.items[0].title == L10n.string("Close Tab"))
        betaMenu.performActionForItem(at: 0)
        for _ in 0..<200 where workspace.tabs.count > 1 {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(workspace.tabs.map(\.path) == ["Alpha.md"])
        #expect(workspace.selected == "Alpha.md")
        #expect(Set(layout.staticTools) == toolsBeforeNoteClose)

        // 6. 单标签模式下精确命中新挂接的 Alpha.md 按钮；隐藏或脱离窗口后立即注销，不再响应命中
        try await settle(180)
        let singleAlphaButton = try #require(
            walkAll(themeFrame).compactMap { $0 as? TabDragButton.Button }.first { $0.path == "Alpha.md" }
        )
        let singleAlphaRect = frameInWindow(singleAlphaButton, targetWindow: window)
        let singleAlphaEvent = try makeRightClickEvent(at: NSPoint(x: singleAlphaRect.midX, y: singleAlphaRect.midY), window: window)
        #expect(TabDragButton.Button.targetButton(for: singleAlphaEvent) === singleAlphaButton)

        singleAlphaButton.isHidden = true
        #expect(TabDragButton.Button.targetButton(for: singleAlphaEvent) == nil)
        singleAlphaButton.isHidden = false
        singleAlphaButton.removeFromSuperview()
        #expect(TabDragButton.Button.targetButton(for: singleAlphaEvent) == nil)

        await workspace.releaseDocuments()
        await context.close()
    }

    @Test func a1ToolbarToolContextMenuAndCloseCommandRouterStayStrictlyIsolated() async throws {
        _ = NSApplication.shared
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m32-a1-isolation-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try "# First\n".write(to: vaultDir.appendingPathComponent("First.md"), atomically: true, encoding: .utf8)
        try "# Second\n".write(to: vaultDir.appendingPathComponent("Second.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        application.core = core
        let record = application.initial
        application.configure(record)
        let workspace = record.workspace
        let layout = record.layout
        let context = VaultContext(handle: try core.openVault(path: vaultDir.path))
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)

        workspace.openNote("First.md")
        workspace.openNote("Second.md")
        for _ in 0..<200 where workspace.tabs.contains(where: \.loading) {
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.selected = "Second.md"

        let window = NonIntrusiveTestWindow(
            contentRect: NSRect(x: 40, y: 40, width: 900, height: 600),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        TestWindowSupport.present(window)
        defer { window.close() }
        record.window = window

        let toolView = ToolbarToolContextMenuView(
            tool: .tool(.tags),
            title: StaticTool.tags.title,
            layout: layout,
            workspace: workspace,
            application: application
        )
        let menu = toolView.buildContextMenu()
        #expect(menu.items.first?.isSectionHeader == true)
        #expect(menu.items.allSatisfy { $0.submenu == nil })
        #expect(menu.items.contains { $0.title == L10n.string("Move to Right Sidebar") })
        #expect(menu.items.contains { $0.title == L10n.string("Split") })
        #expect(!menu.items.map(\.title).contains(L10n.string("Close Tab")))
        let closeIndex = try #require(menu.items.firstIndex { $0.title == L10n.string("Close %@", StaticTool.tags.title) })
        menu.performActionForItem(at: closeIndex)
        #expect(layout.locateTool(.tool(.tags)) == nil)
        #expect(workspace.tabs.map(\.path) == ["First.md", "Second.md"])
        #expect(workspace.selected == "Second.md")

        // 2. ⌘W / 文件 → 关闭标签页（CloseCommandRouter）仅关闭当前笔记标签，绝不误关侧栏工具
        let terminalID = UUID()
        layout.add(.terminal(terminalID), in: .right)
        let staticToolsBefore = Set(layout.staticTools)
        let terminalsBefore = layout.terminalIDs

        CloseCommandRouter.perform(window: window, in: application)
        for _ in 0..<200 where workspace.tabs.count > 1 {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(workspace.tabs.map(\.path) == ["First.md"])
        #expect(workspace.selected == "First.md")
        #expect(Set(layout.staticTools) == staticToolsBefore)
        #expect(layout.terminalIDs == terminalsBefore)

        await workspace.releaseDocuments()
        await workspace.terminals.trim(to: [])
        await context.close()
    }

    // MARK: - A2: 单组不变量、旧多组配置自动无损平铺与侧栏零 TabStrip

    @Test func a2SingleGroupInvariantHoldsAcrossEveryLayoutMutation() throws {
        let layout = Layout()
        func assertSingleGroupInvariant() {
            for region in Region.allCases {
                #expect(layout.groups(in: region).count <= 1, "\(region.rawValue) groups 不得超过 1 组")
                #expect(layout.availableGroups(in: region).count <= 1, "\(region.rawValue) availableGroups 不得超过 1 组")
                for group in layout.availableGroups(in: region) {
                    #expect(!layout.canSplit(.tool(.files), after: group))
                    #expect(!layout.canSplit(.tool(.outline), after: group))
                }
            }
        }

        assertSingleGroupInvariant()

        // add(_:in:) 并入已有首组，绝不新建第 2 组
        let term1 = UUID()
        let term2 = UUID()
        #expect(layout.add(.terminal(term1), in: .left))
        assertSingleGroupInvariant()
        #expect(layout.add(.terminal(term2), in: .right))
        assertSingleGroupInvariant()
        // 静态工具重复 add(_:in:) 不重复、不拆组
        #expect(!layout.add(.tool(.files), in: .right))
        assertSingleGroupInvariant()
        #expect(layout.staticTools.filter { $0 == .files }.count == 1)

        // 兼容入口 split(_:to:after:) 同样绝不创建第 2 组
        let leftGroup = try #require(layout.availableGroups(in: .left).first)
        let rightGroup = try #require(layout.availableGroups(in: .right).first)
        layout.split(.tool(.files), to: .left, after: leftGroup.id)
        assertSingleGroupInvariant()
        layout.split(.tool(.files), to: .right, after: rightGroup.id)
        assertSingleGroupInvariant()
        layout.split(.tool(.search), to: .right)
        assertSingleGroupInvariant()

        // moveToRegion / move 跨侧搬移与清空一侧再移回
        for tool in layout.availableGroups(in: .left).flatMap(\.tabs) {
            layout.moveToRegion(tool, .right)
            assertSingleGroupInvariant()
        }
        #expect(layout.availableGroups(in: .left).isEmpty)
        #expect(layout.availableGroups(in: .right).count == 1)

        // 空侧栏 ensureGroup / moveToRegion / add(_:in:) 创建唯一组
        layout.moveToRegion(.tool(.files), .left)
        assertSingleGroupInvariant()
        #expect(layout.availableGroups(in: .left).count == 1)
        layout.remove(.tool(.files))
        #expect(layout.availableGroups(in: .left).isEmpty)
        _ = layout.ensureGroup(in: .left)
        assertSingleGroupInvariant()
        #expect(layout.availableGroups(in: .left).count == 1)

        // 再次通过 move(_:into:) 并入
        let targetLeft = try #require(layout.availableGroups(in: .left).first)
        layout.move(.tool(.tags), into: targetLeft.id)
        assertSingleGroupInvariant()
        #expect(Set(layout.staticTools) == Set(StaticTool.allCases))

        // Workspace.showStaticTool(_:in:) 同样严守单组不变量
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m32-a2-ws-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        application.core = core
        let record = application.initial
        application.configure(record)
        let wsLayout = record.layout
        wsLayout.remove(.tool(.tags))
        record.workspace.showStaticTool(.tags, in: .left)
        #expect(wsLayout.availableGroups(in: .left).count == 1)
        #expect(wsLayout.availableGroups(in: .right).count == 1)
        #expect(wsLayout.region(containing: .tool(.tags)) == .left)
    }

    @Test func a2LegacyMultiGroupConfigsPreserveSelectionsAndRoundTripWithWorkspaceCore() throws {
        // 1. 两侧各 2 组（模拟 M32 修复前用户已拆分落盘的真实本地配置）
        let leftPrimaryID = UUID()
        let rightPrimaryID = UUID()
        let twoGroupState = LayoutState(regions: [
            "left": .init(groups: [
                .init(id: leftPrimaryID, tabs: ["files", "search"], selected: "search"),
                .init(id: UUID(), tabs: ["tags"], selected: "tags"),
            ], visible: true, size: 280),
            "right": .init(groups: [
                .init(id: rightPrimaryID, tabs: ["outline", "backlinks"], selected: "backlinks"),
                .init(id: UUID(), tabs: ["changes", "agent"], selected: "agent"),
            ], visible: true, size: 300),
            "bottom": .init(groups: [], visible: false, size: 230),
        ])
        let restoredTwo = Layout()
        restoredTwo.restore(twoGroupState)
        #expect(restoredTwo.availableGroups(in: .left).count == 2)
        #expect(restoredTwo.availableGroups(in: .right).count == 2)
        #expect(restoredTwo.availableGroups(in: .left)[0].id == leftPrimaryID)
        #expect(restoredTwo.availableGroups(in: .left)[0].tabs == [.tool(.files), .tool(.search)])
        #expect(restoredTwo.availableGroups(in: .left)[0].selected == .tool(.search))
        #expect(restoredTwo.availableGroups(in: .right)[0].id == rightPrimaryID)
        #expect(restoredTwo.availableGroups(in: .right)[0].tabs == [.tool(.outline), .tool(.backlinks)])
        #expect(restoredTwo.availableGroups(in: .right)[0].selected == .tool(.backlinks))

        // 2. 两侧各 3 组 + 历史 bottom（含 terminal 与重复静态工具）+ 未来未知工具与无效选中项回退
        let firstValidLeftID = UUID()
        let firstValidRightID = UUID()
        let threeGroupAndBottom = LayoutState(regions: [
            "left": .init(groups: [
                .init(id: UUID(), tabs: ["future_canvas"], selected: "future_canvas"),
                .init(id: firstValidLeftID, tabs: ["files"], selected: "not_present"),
                .init(id: UUID(), tabs: ["search", "tags"], selected: "tags"),
            ], visible: true, size: 265),
            "right": .init(groups: [
                .init(id: firstValidRightID, tabs: ["outline"], selected: "outline"),
                .init(id: UUID(), tabs: ["changes", "files"], selected: "changes"),
                .init(id: UUID(), tabs: ["agent", "terminal"], selected: "agent"),
            ], visible: true, size: 295),
            "bottom": .init(groups: [
                .init(id: UUID(), tabs: ["terminal", "backlinks", "agent"], selected: "terminal"),
            ], visible: true, size: 220),
        ])
        let restoredLegacy = Layout()
        restoredLegacy.restore(threeGroupAndBottom)
        #expect(restoredLegacy.availableGroups(in: .left).count == 2)
        #expect(restoredLegacy.availableGroups(in: .right).count == 3)
        #expect(restoredLegacy.availableGroups(in: .left)[0].id == firstValidLeftID)
        #expect(restoredLegacy.availableGroups(in: .left)[0].tabs == [.tool(.files)])
        #expect(restoredLegacy.availableGroups(in: .left)[0].selected == .tool(.files))
        #expect(restoredLegacy.availableGroups(in: .right)[0].id == firstValidRightID)
        #expect(restoredLegacy.terminalIDs.count == 1)
        let terminalID = try #require(restoredLegacy.terminalIDs.first)
        #expect(restoredLegacy.availableGroups(in: .right)[0].tabs == [
            .tool(.outline), .tool(.backlinks),
        ])
        #expect(restoredLegacy.availableGroups(in: .right).map(\.selected) == [.tool(.outline), .tool(.changes), .tool(.agent)])
        #expect(restoredLegacy.availableGroups(in: .right)[2].tabs == [.tool(.agent), .terminal(terminalID)])
        #expect(Set(restoredLegacy.staticTools) == Set(StaticTool.allCases))
        #expect(restoredLegacy.staticTools.count == StaticTool.allCases.count)

        // 3. 真实 WorkspaceCore.saveLayout / layoutJson 落盘与二次加载往返一致，且保持空 bottom 契约
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m32-a2-core-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)

        let multiGroupToml = """
        [regions.left]
        size = 276.0
        [[regions.left.groups]]
        id = "\(leftPrimaryID.uuidString)"
        tabs = ["files", "search"]
        selected = "search"
        [[regions.left.groups]]
        id = "\(UUID().uuidString)"
        tabs = ["tags"]
        selected = "tags"

        [regions.right]
        size = 312.0
        [[regions.right.groups]]
        id = "\(rightPrimaryID.uuidString)"
        tabs = ["outline", "backlinks"]
        selected = "backlinks"
        [[regions.right.groups]]
        id = "\(UUID().uuidString)"
        tabs = ["changes", "agent"]
        selected = "agent"

        [regions.bottom]
        size = 230.0
        groups = []
        """
        try multiGroupToml.write(to: configDir.appendingPathComponent("layout.toml"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let loadedJson = try #require(try core.layoutJson())
        let loadedState = try JSONDecoder().decode(LayoutState.self, from: Data(loadedJson.utf8))
        let fromDisk = Layout()
        fromDisk.restore(loadedState)
        #expect(fromDisk.availableGroups(in: .left).count == 2)
        #expect(fromDisk.availableGroups(in: .right).count == 2)
        #expect(fromDisk.availableGroups(in: .left)[0].tabs == [.tool(.files), .tool(.search)])
        #expect(fromDisk.availableGroups(in: .left)[0].selected == .tool(.search))
        #expect(fromDisk.availableGroups(in: .right)[0].tabs == [.tool(.outline), .tool(.backlinks)])
        #expect(fromDisk.availableGroups(in: .right)[0].selected == .tool(.backlinks))

        let savedPersisted = fromDisk.persistedState
        #expect(savedPersisted.regions["left"]?.groups.count == 2)
        #expect(savedPersisted.regions["right"]?.groups.count == 2)
        #expect(savedPersisted.regions["bottom"]?.groups.isEmpty == true)
        #expect(savedPersisted.regions["bottom"]?.size == 230)

        let encoded = String(decoding: try JSONEncoder().encode(savedPersisted), as: UTF8.self)
        try core.saveLayout(json: encoded)
        let reloadedJson = try #require(try core.layoutJson())
        let reloadedState = try JSONDecoder().decode(LayoutState.self, from: Data(reloadedJson.utf8))
        #expect(reloadedState.regions["left"]?.groups.count == 2)
        #expect(reloadedState.regions["right"]?.groups.count == 2)
        #expect(reloadedState.regions["bottom"]?.groups.isEmpty == true)
        let finalLayout = Layout()
        finalLayout.restore(reloadedState)
        #expect(finalLayout.persistedState == savedPersisted)

        // 4. session.toml 中旧窗口记录携带多组 layout 时，启动恢复保留各分组
        let multiWindowSession = SessionState(
            last_vault: nil,
            recent: [],
            windows: [
                WindowState(
                    id: "m32-legacy-win",
                    path: temp.path,
                    tabs: [],
                    selected: nil,
                    views: [:],
                    frame: nil,
                    visible: ["left": true, "right": true],
                    layout: twoGroupState
                ),
            ]
        )
        try core.saveWindowSession(json: String(decoding: try JSONEncoder().encode(multiWindowSession), as: UTF8.self))
        let sessionJson = try core.sessionJson()
        let decodedSession = try JSONDecoder().decode(SessionState.self, from: Data(sessionJson.utf8))
        let savedWindowLayout = try #require(decodedSession.windows?.first?.layout)
        let sessionRestored = Layout()
        sessionRestored.restore(savedWindowLayout)
        #expect(sessionRestored.availableGroups(in: .left).count == 2)
        #expect(sessionRestored.availableGroups(in: .right).count == 2)
        #expect(sessionRestored.availableGroups(in: .left)[0].tabs == [.tool(.files), .tool(.search)])
        #expect(sessionRestored.availableGroups(in: .right)[0].tabs == [.tool(.outline), .tool(.backlinks)])
        #expect(sessionRestored.availableGroups(in: .left).map(\.selected) == [.tool(.search), .tool(.tags)])
        #expect(sessionRestored.availableGroups(in: .right).map(\.selected) == [.tool(.backlinks), .tool(.agent)])
    }

    @Test func a2SidebarsRenderZeroInSidebarTabStripWithMultiGroupState() async throws {
        _ = NSApplication.shared
        #expect(!GroupView.showsHeaderTabStrip(region: .left, isPrimaryGroup: true))
        #expect(!GroupView.showsHeaderTabStrip(region: .left, isPrimaryGroup: false))
        #expect(!GroupView.showsHeaderTabStrip(region: .right, isPrimaryGroup: true))
        #expect(!GroupView.showsHeaderTabStrip(region: .right, isPrimaryGroup: false))

        let application = ApplicationWorkspace()
        let record = application.initial
        let layout = record.layout
        let workspace = record.workspace
        layout.restore(LayoutState(regions: [
            "left": .init(groups: [
                .init(id: UUID(), tabs: ["files"], selected: "files"),
                .init(id: UUID(), tabs: ["search", "tags"], selected: "search"),
            ], visible: true, size: 280),
            "right": .init(groups: [
                .init(id: UUID(), tabs: ["outline", "backlinks"], selected: "outline"),
                .init(id: UUID(), tabs: ["changes", "agent"], selected: "agent"),
            ], visible: true, size: 290),
            "bottom": .init(groups: [], visible: false, size: 230),
        ]))

        let rootView = ShellView()
            .environment(application)
            .environment(layout)
            .environment(workspace)
            .frame(minWidth: 960, minHeight: 600)
        let controller = NSHostingController(rootView: rootView)
        let window = NSWindow(contentViewController: controller)
        window.isReleasedWhenClosed = false
        window.setFrame(NSRect(x: 60, y: 60, width: 1280, height: 760), display: true)
        application.register(window, record: record)
        TestWindowSupport.present(window)
        defer { window.close() }

        window.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(250))
        window.layoutIfNeeded()

        let contentView = try #require(window.contentView)
        let contentIDs = walkAll(contentView).compactMap { $0.identifier?.rawValue }
        // 侧栏 contentView 内不得出现任何组内标签条（group-tabs-*）或组内加号按钮（group-add-*）
        #expect(contentIDs.filter { $0.hasPrefix("group-tabs-") }.isEmpty, "侧栏内容区不得渲染组内 TabStrip")
        #expect(contentIDs.filter { $0.hasPrefix("group-add-") }.isEmpty, "侧栏内容区不得渲染组内 + 按钮")
        #expect(contentIDs.filter { $0.hasPrefix("group-content-") }.count == 4)
        let views = walkAll(contentView)
        for region in Region.allCases {
            let lower = try #require(layout.groups(in: region).last)
            let pane = try #require(views.first { $0.identifier?.rawValue == "group-content-" + lower.id.uuidString })
            let divider = try #require(views.first { $0.identifier?.rawValue == "group-divider-" + region.rawValue + "-0" })
            let gap = frameInWindow(divider, targetWindow: window).minY - frameInWindow(pane, targetWindow: window).maxY
            #expect(abs(gap) <= 0.5)
        }
    }
}
