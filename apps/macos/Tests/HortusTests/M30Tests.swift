import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M30Tests {
    // MARK: - A1: 底部面板移除、终端按需右栏承载、旧配置迁移与格式栏显隐开关

    @Test func a1BottomPanelRemovedLegacyMigrationAndCoreSaveRoundTrip() async throws {
        _ = NSApplication.shared
        // 1. 仅保留左右两区，默认布局不含终端，不提前拉起 Shell
        #expect(Region.allCases == [.left, .right])
        let layout = Layout()
        #expect(layout.availableGroups(in: .left).map(\.tabs) == [[.tool(.files), .tool(.search), .tool(.tags)]])
        #expect(layout.availableGroups(in: .right).map(\.tabs) == [[.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]])
        #expect(layout.availableGroups(in: .right).first?.selected == .tool(.outline))
        #expect(layout.terminalIDs.isEmpty)
        #expect(layout.size[.left] == 260)
        #expect(layout.size[.right] == 250)

        // 2. 序列化写出合法空 "bottom" 占位并通过真实 WorkspaceCore.saveLayout / loadLayout 往返
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m30-a1-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try "# Welcome\n".write(to: vaultDir.appendingPathComponent("welcome.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let persisted = layout.persistedState
        #expect(persisted.regions["bottom"]?.groups.isEmpty == true)
        #expect(persisted.regions["bottom"]?.size == 230)
        let savedJSON = String(decoding: try JSONEncoder().encode(persisted), as: UTF8.self)
        try core.saveLayout(json: savedJSON)
        let reloadedJSON = try #require(try core.layoutJson())
        let reloadedState = try JSONDecoder().decode(LayoutState.self, from: Data(reloadedJSON.utf8))
        let reloadedLayout = Layout()
        reloadedLayout.restore(reloadedState)
        #expect(reloadedLayout.terminalIDs.isEmpty)
        #expect(Set(reloadedLayout.staticTools) == Set(StaticTool.allCases))

        // 3. 旧配置含非空 "bottom"：去重迁入右侧栏主组并保留右侧栏原选中工具
        let legacyWithBottom = LayoutState(regions: [
            "left": .init(groups: [.init(id: UUID(), tabs: ["files", "search"], selected: "files")], visible: true, size: 240),
            "right": .init(groups: [.init(id: UUID(), tabs: ["outline", "backlinks", "changes", "agent"], selected: "agent")], visible: true, size: 280),
            "bottom": .init(groups: [.init(id: UUID(), tabs: ["terminal", "changes", "tags"], selected: "terminal")], visible: true, size: 220),
        ])
        let migrated = Layout()
        migrated.restore(legacyWithBottom)
        #expect(migrated.availableGroups(in: .right).first?.selected == .tool(.agent))
        #expect(migrated.region(containing: .tool(.tags)) == .right)
        #expect(migrated.staticTools.filter { $0 == .changes }.count == 1)
        #expect(migrated.terminalIDs.count == 1)
        let migratedTerminal = try #require(migrated.terminalIDs.first)
        #expect(migrated.region(containing: .terminal(migratedTerminal)) == .right)

        // 4. 工作区按需创建终端落在右侧栏且不创建底部区
        let application = ApplicationWorkspace()
        application.core = core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        let handle = try core.openVault(path: vaultDir.path)
        let context = VaultContext(handle: handle)
        await workspace.attach(context, state: nil)
        #expect(workspace.terminals.allTabs.isEmpty)
        #expect(workspace.layout?.terminalIDs.isEmpty == true)

        workspace.showTerminal(focus: false)
        let createdTerminalID = try #require(workspace.layout?.terminalIDs.first)
        #expect(workspace.layout?.region(containing: .terminal(createdTerminalID)) == .right)
        #expect(workspace.layout?.isShown(.right) == true)
        #expect(workspace.terminals.tab(createdTerminalID) != nil)

        await workspace.releaseDocuments()
        await workspace.terminals.trim(to: [])
        await context.close()
    }

    @Test func a1FormatToolbarToggleDefaultsOnPersistsAndHidesInReadingOrReadOnlySource() throws {
        let suiteName = "app.hortus.tests.m30.formatbar.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }

        // 1. 全新 UserDefaults 默认开启
        let app1 = ApplicationWorkspace(userDefaults: defaults)
        #expect(app1.showFormatToolbar == true)

        // 2. 关闭后立即持久化，新实例读取保持 false；再次开启恢复 true
        app1.applyShowFormatToolbar(false)
        #expect(app1.showFormatToolbar == false)
        #expect(defaults.object(forKey: ApplicationWorkspace.showFormatToolbarDefaultsKey) as? Bool == false)

        let app2 = ApplicationWorkspace(userDefaults: defaults)
        #expect(app2.showFormatToolbar == false)
        app2.applyShowFormatToolbar(true)
        #expect(app2.showFormatToolbar == true)
        #expect(defaults.object(forKey: ApplicationWorkspace.showFormatToolbarDefaultsKey) as? Bool == true)

        // 3. FormatToolbarPolicy 完整矩阵：用户关闭时编辑态隐藏；阅读态（含只读源码）/非 Markdown/无文档/专注态恒隐藏
        #expect(FormatToolbarPolicy.isVisible(hasDocument: true, isReading: false, isMarkdown: true, inFocusMode: false, isUserEnabled: true))
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: false, isMarkdown: true, inFocusMode: false, isUserEnabled: false))
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: true, isMarkdown: true, inFocusMode: false, isUserEnabled: true))
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: false, isMarkdown: false, inFocusMode: false, isUserEnabled: true))
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: false, isReading: false, isMarkdown: true, inFocusMode: false, isUserEnabled: true))
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: false, isMarkdown: true, inFocusMode: true, isUserEnabled: true))
    }

    // MARK: - A2: 左右顶栏镜像对称与单按钮右侧固定占位

    @Test func a2RightToolbarSwitcherMirrorsLeftAndPreservesSeamMarginAcrossWidths() async throws {
        _ = NSApplication.shared

        // 1. 逻辑镜像契约：左栏 [Tools][+] / [Tools|···]，右栏 [+][Tools] / [···|Tools]
        #expect(!ToolbarToolSwitcherLayout.isAddButtonLeading(for: .left))
        #expect(ToolbarToolSwitcherLayout.isAddButtonLeading(for: .right))
        #expect(!ToolbarToolSwitcherLayout.isOverflowButtonLeading(for: .left))
        #expect(ToolbarToolSwitcherLayout.isOverflowButtonLeading(for: .right))

        let leftTools: [ToolID] = [.tool(.files), .tool(.search), .tool(.tags)]
        let leftFull = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 200,
            tools: leftTools,
            selected: .tool(.files)
        )
        #expect(leftFull.mode == .full)
        #expect(ToolbarToolSwitcherLayout.orderedElements(for: .left, resolution: leftFull)
            == [.tool(.tool(.files)), .tool(.tool(.search)), .tool(.tool(.tags)), .addButton])
        #expect(ToolbarToolSwitcherLayout.orderedElements(for: .right, resolution: leftFull)
            == [.addButton, .tool(.tool(.files)), .tool(.tool(.search)), .tool(.tool(.tags))])

        let rightOverflow = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 110,
            tools: [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)],
            selected: .tool(.agent)
        )
        #expect(rightOverflow.mode == .overflow)
        let leftOverflowOrder = ToolbarToolSwitcherLayout.orderedElements(for: .left, resolution: rightOverflow)
        let rightOverflowOrder = ToolbarToolSwitcherLayout.orderedElements(for: .right, resolution: rightOverflow)
        #expect(leftOverflowOrder.last == .moreButton)
        #expect(rightOverflowOrder.first == .moreButton)

        let compact = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 44,
            tools: [.tool(.outline), .tool(.agent)],
            selected: .tool(.agent)
        )
        #expect(compact.mode == .compactPicker)
        #expect(ToolbarToolSwitcherLayout.orderedElements(for: .left, resolution: compact) == [.compactPicker(.tool(.agent))])
        #expect(ToolbarToolSwitcherLayout.orderedElements(for: .right, resolution: compact) == [.compactPicker(.tool(.agent))])

        // 2. 右侧仅剩单 right-panel 按钮后的固定占位与 180–480 pt 竖缝安全余量
        #expect(ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth == 60)
        #expect(ToolbarGeometry.defaultCollapsedTrailingClearance == 72)
        #expect(ToolbarGeometry.rightAnchoredTrailingIdentifiers == ["right-tools", "right-panel"])

        let widths: [CGFloat] = [180, 200, 215, 225, 245, 260, 295, 360, 480]
        let rightTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]
        for width in widths {
            let budget = ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: width)
            let resolved = ToolbarToolSwitcherLayout.resolve(availableWidth: budget, tools: rightTools, selected: .tool(.agent))
            #expect(ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth + resolved.requiredWidth <= width - 8 + 0.001)
        }

        // 3. forceLeadingClearance 防止 [</>] 源码钮在 0 < alignmentWidth < 36 时向左跨入左竖缝
        let tightSpan = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1200,
            leftShown: true,
            leftSidebarWidth: 260,
            rightShown: true,
            rightSidebarWidth: 260,
            alignedOrigin: 256,
            compactOrigin: 136,
            measuredTrailingClearance: 220,
            sourceModeReservation: ToolbarGeometry.defaultSourceModeReservation,
            readEditToggleReservation: ToolbarGeometry.defaultReadEditToggleReservation
        )
        #expect(tightSpan.alignmentWidth > 0 && tightSpan.alignmentWidth < 36)
        #expect(!ToolbarGeometry.shouldMountAlignmentSpacer(leftShown: true, alignmentWidth: tightSpan.alignmentWidth, forceLeadingClearance: false))
        #expect(ToolbarGeometry.shouldMountAlignmentSpacer(leftShown: true, alignmentWidth: tightSpan.alignmentWidth, forceLeadingClearance: true))
        let forcedTabsWidth = ToolbarGeometry.effectiveTabsWidth(for: tightSpan, leftShown: true, forceLeadingClearance: true)
        let extraSpacer = ToolbarGeometry.effectiveAlignmentSpacerWidth(
            alignmentWidth: tightSpan.alignmentWidth,
            forceLeadingClearance: true
        ) - tightSpan.alignmentWidth
        #expect(abs(forcedTabsWidth - max(1, tightSpan.availableWidth - extraSpacer)) < 0.01)

        // 4. 真实挂载左右 ToolbarToolSwitcher 视图，验证右栏 '+' 按钮 X 坐标严格在工具胶囊左侧
        let layout = Layout()
        layout.size[.left] = 320
        layout.size[.right] = 320
        let app = ApplicationWorkspace()
        let workspace = Workspace()

        func measureAddButtonMidX(region: Region) async throws -> (addMidX: CGFloat, hostWidth: CGFloat) {
            let group = try #require(layout.availableGroups(in: region).first)
            let tabs = layout.availableTabs(group)
            let resolution = ToolbarToolSwitcherLayout.resolve(
                availableWidth: 200,
                tools: tabs,
                selected: group.selected
            )
            let host = NSHostingView(
                rootView: ToolbarToolSwitcher(region: region, group: group, resolution: resolution)
                    .environment(app)
                    .environment(layout)
                    .environment(workspace)
            )
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 220, height: 36),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.contentView = host
            window.orderFront(nil)
            defer { window.close() }
            try await Task.sleep(for: .milliseconds(80))
            host.layoutSubtreeIfNeeded()
            let probeID = "group-add-" + group.id.uuidString
            func findProbe(in view: NSView) -> NSView? {
                if view.identifier?.rawValue == probeID { return view }
                for child in view.subviews {
                    if let hit = findProbe(in: child) { return hit }
                }
                return nil
            }
            let addView = try #require(findProbe(in: host))
            let localRect = addView.convert(addView.bounds, to: host)
            return (localRect.midX, host.bounds.width)
        }

        let leftMetrics = try await measureAddButtonMidX(region: .left)
        let rightMetrics = try await measureAddButtonMidX(region: .right)
        #expect(leftMetrics.addMidX > leftMetrics.hostWidth * 0.5, "左栏 '+' 应位于工具胶囊右侧")
        #expect(rightMetrics.addMidX < rightMetrics.hostWidth * 0.5, "右栏 '+' 应镜像位于工具胶囊左侧")
    }

    // MARK: - A3: 自动变窄玻璃标签轨道、阅读态只读源码与独立窗对称

    @Test func a3AutoShrinkingGlassTabRailNeverOverflowsAndReclaimsInactiveCloseWidth() async throws {
        _ = NSApplication.shared

        // 1. 纯算法契约：任意标签数量与宽度下永不溢出横滚，单枚上限 240 pt
        for available: CGFloat in [240, 420, 640, 960] {
            for count in [2, 3, 6, 10, 16] {
                let layout = TopbarTabsLayout.multiTabWidth(tabCount: count, availableWidth: available)
                #expect(!layout.overflows)
                #expect(layout.tabWidth <= ChromeMetrics.topbarMultiTabMaxWidth)
                #expect(layout.tabWidth * CGFloat(count) <= available + 0.01)
            }
        }

        // 2. 窄多标签非激活项回收 '×' 宽度，激活项保留内联关闭槽
        #expect(TopbarTabsLayout.reservesInlineCloseSlot(tabWidth: 70, isSingle: false, isActive: true))
        #expect(!TopbarTabsLayout.reservesInlineCloseSlot(tabWidth: 70, isSingle: false, isActive: false))
        #expect(TopbarTabsLayout.reservesInlineCloseSlot(tabWidth: 200, isSingle: true, isActive: true))

        // 3. 真实挂载 6 标签 EditorTabs：零 NSScrollView，6 枚标签全部等比收入 420 pt 内
        let workspace = Workspace()
        workspace.tabs = (1...6).map { NoteTab(path: "chapter-\($0)-long-title.md", loading: false) }
        workspace.selected = "chapter-2-long-title.md"
        let host = NSHostingView(rootView: EditorTabs(maximumWidth: 420).environment(workspace))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 420, height: 40),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.orderFront(nil)
        defer { window.close() }
        try await Task.sleep(for: .milliseconds(90))
        host.layoutSubtreeIfNeeded()

        func allSubviews(in view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap { allSubviews(in: $0) }
        }
        let views = allSubviews(in: host)
        #expect(views.compactMap { $0 as? NSScrollView }.isEmpty, "统一玻璃标签轨道不得包含横向滚动容器")
        let buttons = views.compactMap { $0 as? TabDragButton.Button }
        #expect(buttons.count == 6)
        for button in buttons {
            let rect = button.convert(button.bounds, to: host)
            #expect(rect.minX >= -0.5 && rect.maxX <= 420.5)
        }
    }

    @Test func a3ReadingModeSourceToggleEntersReadOnlySourceAndBlocksMutations() async throws {
        _ = NSApplication.shared

        // 1. EditorSurfacePolicy 四态真值表
        #expect(EditorSurfacePolicy.usesRenderedReadingView(isReading: true, isMarkdown: true, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: true, isMarkdown: true, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesRenderedReadingView(isReading: true, isMarkdown: true, sourceMode: true))
        #expect(EditorSurfacePolicy.usesReadOnlySource(isReading: true, isMarkdown: true, sourceMode: true))
        #expect(!EditorSurfacePolicy.usesRenderedReadingView(isReading: false, isMarkdown: true, sourceMode: true))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: false, isMarkdown: true, sourceMode: true))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: true, isMarkdown: false, sourceMode: true))

        // 2. 文件夹窗阅读态切只读源码 + 真实 DiagramTextView 拦截所有编辑与格式化修改
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m30-a3-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let originalMarkdown = "# Read Only Source\n\n- [ ] Task item\n\n**Bold** text\n"
        let noteURL = vaultDir.appendingPathComponent("spec.md")
        try originalMarkdown.write(to: noteURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        application.core = core
        let layout = Layout()
        let workspace = Workspace()
        workspace.configure(application: application, core: core, layout: layout)
        let handle = try core.openVault(path: vaultDir.path)
        let context = VaultContext(handle: handle)
        await workspace.attach(context, state: nil)

        workspace.openNote("spec.md")
        for _ in 0..<200 {
            if workspace.current?.document != nil { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let doc = try #require(workspace.current?.document)
        doc.reading = true
        doc.sourceMode = false

        #expect(workspace.canToggleSourceMode)
        await workspace.toggleCurrentSourceMode()
        #expect(doc.reading == true)
        #expect(doc.sourceMode == true)
        #expect(EditorSurfacePolicy.usesReadOnlySource(isReading: doc.reading, isMarkdown: doc.isMarkdown, sourceMode: doc.sourceMode))
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: doc.reading, isMarkdown: doc.isMarkdown, inFocusMode: false, isUserEnabled: true))

        // 挂载只读源码 NoteText 视图
        let host = NSHostingView(
            rootView: NoteText(
                text: doc.text,
                path: "spec.md",
                vault: vaultDir.path,
                fontSize: 15,
                service: workspace.diagrams,
                core: workspace.diagramCore,
                document: doc,
                sourceMode: true,
                readOnlySource: true,
                remember: { _, _ in }
            )
            .environment(workspace)
        )
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 720, height: 500),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.orderFront(nil)
        defer { window.close() }
        try await Task.sleep(for: .milliseconds(100))
        host.layoutSubtreeIfNeeded()

        func findDiagramTextView(in view: NSView) -> DiagramTextView? {
            if let tv = view as? DiagramTextView { return tv }
            for child in view.subviews {
                if let hit = findDiagramTextView(in: child) { return hit }
            }
            return nil
        }
        let textView = try #require(findDiagramTextView(in: host))
        #expect(!textView.isEditable)
        #expect(textView.isSelectable)
        #expect(textView.sourceMode)
        #expect(textView.accessibilityLabel() == L10n.string("Note, read-only"))

        // 尝试编辑、格式化、任务勾选与缩进：全文必须零变动
        textView.setSelectedRange(NSRange(location: 0, length: 0))
        textView.insertText("SHOULD NOT INSERT", replacementRange: NSRange(location: 0, length: 0))
        textView.applyFormatAction(.bold)
        let actions = EditorActions()
        _ = actions.toggleTask(in: textView)
        _ = actions.indent(in: textView, backwards: false)
        #expect(textView.string == originalMarkdown)
        #expect(!doc.dirty)

        // 四态流转：阅读只读源码 -> 编辑源码 -> 编辑实时预览 -> 阅读渲染
        await workspace.toggleCurrentView()
        #expect(doc.reading == false && doc.sourceMode == true)
        await workspace.toggleCurrentSourceMode()
        #expect(doc.reading == false && doc.sourceMode == false)
        await workspace.toggleCurrentView()
        #expect(doc.reading == true && doc.sourceMode == false)

        await workspace.releaseDocuments()
        await context.close()

        // 3. 轻量独立窗口 100% 对称：阅读态按 ⌘/ 进入只读源码
        let standaloneURL = temp.appendingPathComponent("standalone.md")
        try "# Standalone\n\nBody.\n".write(to: standaloneURL, atomically: true, encoding: .utf8)
        let standaloneApp = ApplicationWorkspace()
        standaloneApp.core = core
        _ = await standaloneApp.openExternalURLs([standaloneURL])
        let controller = try #require(standaloneApp.standaloneRecords.first)
        controller.document.reading = true
        controller.document.sourceMode = false
        #expect(controller.canToggleSourceMode)
        await controller.toggleCurrentSourceMode()
        #expect(controller.document.reading == true)
        #expect(controller.document.sourceMode == true)
        await controller.toggleCurrentView()
        #expect(controller.document.reading == false)
        #expect(controller.document.sourceMode == true)
        await standaloneApp.closeStandaloneAfterPromotion(controller)
    }

    // MARK: - A4: Agent 全细线无卡片、底部停靠与窄栏合并模型/思考菜单

    @Test func a4AgentComposerLayoutMergesInNarrowWidthAndUsesFramelessHairline() async throws {
        _ = NSApplication.shared

        // 1. 窄栏合并阈值与极窄隐藏思考文案阈值
        #expect(AgentComposerLayout.mergedModelThoughtThreshold == 260)
        #expect(AgentComposerLayout.ultraNarrowThreshold == 210)
        #expect(AgentComposerLayout.hairlineHorizontalInset == 12)
        #expect(AgentComposerLayout.usesMergedModelThoughtMenu(panelWidth: 260, hasThoughtLevels: true))
        #expect(AgentComposerLayout.usesMergedModelThoughtMenu(panelWidth: 215, hasThoughtLevels: true))
        #expect(!AgentComposerLayout.usesMergedModelThoughtMenu(panelWidth: 261, hasThoughtLevels: true))
        #expect(!AgentComposerLayout.usesMergedModelThoughtMenu(panelWidth: 220, hasThoughtLevels: false))
        #expect(AgentComposerLayout.hidesEffortInMergedTrigger(panelWidth: 210))
        #expect(!AgentComposerLayout.hidesEffortInMergedTrigger(panelWidth: 211))
        #expect(ChromeMetrics.hairlineBorderWidth(increasedContrast: false) == 0.5)
        #expect(ChromeMetrics.hairlineBorderWidth(increasedContrast: true) == 1.0)

        // 2. 真实挂载 AgentPanelView：验证窄栏 245 pt 展示合并菜单且输入区严格停靠于消息流下方无重叠
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m30-a4-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let app = ApplicationWorkspace()
        app.core = core
        let layout = Layout()
        let workspace = Workspace()
        workspace.configure(application: app, core: core, layout: layout)
        let handle = try core.openVault(path: vaultDir.path)
        let context = VaultContext(handle: handle)
        await workspace.attach(context, state: nil)
        let model = AgentPanelModel()
        model.autoPreConnectEnabled = false
        model.structuredProfiles = [
            StructuredAgentProfileInfo(
                id: "codex-demo",
                name: "Codex",
                command: "/usr/local/bin/hortus-demo-codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        model.selectedProfileID = "codex-demo"
        model.applySessionControls(AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.4",
                    name: "GPT-5.4",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                        AgentThoughtLevelOptionInfo(id: "high", name: "High", description: nil),
                    ],
                    defaultThoughtLevelId: "high"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                AgentThoughtLevelOptionInfo(id: "high", name: "High", description: nil),
            ],
            currentModelId: "gpt-5.4",
            currentThoughtLevelId: "high",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        model.timeline = [
            .user(AgentUserMessage(id: UUID(), text: "Summarize the design decisions.", contextBadges: [])),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 1,
                text: "Topbar mirrors left and right cleanly.",
                meta: "Codex · GPT-5.4",
                isStreaming: false
            )),
        ]

        func mountAndInspect(width: CGFloat) async throws -> (hasMergedMenu: Bool, mergedFrame: CGRect?, composerFrame: CGRect?, scrollFrame: CGRect?) {
            let host = NSHostingView(
                rootView: AgentPanelView(model: model)
                    .environment(workspace)
                    .frame(width: width, height: 520)
            )
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: width, height: 520),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.contentView = host
            window.orderFront(nil)
            defer { window.close() }
            try await Task.sleep(for: .milliseconds(120))
            host.layoutSubtreeIfNeeded()

            func allViews(in view: NSView) -> [NSView] {
                [view] + view.subviews.flatMap { allViews(in: $0) }
            }
            let views = allViews(in: host)
            let composerTV = views.compactMap { $0 as? ComposerNSTextView }.first
            let scrollView = views.compactMap { $0 as? NSScrollView }.first { $0.frame.height > 150 }
            let mergedProbe = views.first { $0.identifier?.rawValue == "agent-merged-model-thought-menu" }
            let composerFrame = composerTV.map { $0.convert($0.bounds, to: host) }
            let scrollFrame = scrollView.map { $0.convert($0.bounds, to: host) }
            let mergedFrame = mergedProbe.map { $0.convert($0.bounds, to: host) }
            return (mergedProbe != nil, mergedFrame, composerFrame, scrollFrame)
        }

        let narrow = try await mountAndInspect(width: 245)
        #expect(narrow.hasMergedMenu, "245 pt 窄栏含思考档位必须合并为单枚紧凑菜单")
        let narrowMerged = try #require(narrow.mergedFrame)
        let narrowComposer = try #require(narrow.composerFrame)
        let narrowScroll = try #require(narrow.scrollFrame)
        // NSHostingView 翻转坐标：上方对话滚动区 maxY <= 底部停靠输入区与合并菜单 minY（允许 1 pt 舍入），绝不重叠穿透
        #expect(narrowScroll.maxY <= narrowComposer.minY + 1.0, "底部输入区必须独立停靠于对话流下方，不得叠加覆盖")
        #expect(narrowScroll.maxY <= narrowMerged.minY + 1.0)
        #expect(narrowMerged.maxX <= 245.5)

        let wide = try await mountAndInspect(width: 310)
        #expect(!wide.hasMergedMenu, "310 pt 宽栏保持并列模型与思考档位两枚控件")
        await workspace.releaseDocuments()
        await context.close()
    }

    // MARK: - A5: 侧栏与独立大纲抽屉拖窄自动收回与原宽恢复

    @Test func a5SidebarResizePolicyThresholdApproachingAndRestoreWidth() async throws {
        _ = NSApplication.shared
        // 1. 纯策略分段边界验证
        #expect(SidebarResizePolicy.evaluate(startWidth: 260, signedDelta: 50) == .resize(width: 310, approachingCollapse: false))
        #expect(SidebarResizePolicy.evaluate(startWidth: 260, signedDelta: 280) == .resize(width: 480, approachingCollapse: false))
        #expect(SidebarResizePolicy.evaluate(startWidth: 260, signedDelta: -95) == .resize(width: 180, approachingCollapse: false))
        #expect(SidebarResizePolicy.evaluate(startWidth: 260, signedDelta: -120) == .resize(width: 180, approachingCollapse: true))
        #expect(SidebarResizePolicy.evaluate(startWidth: 260, signedDelta: -140) == .resize(width: 180, approachingCollapse: true))
        #expect(SidebarResizePolicy.evaluate(startWidth: 260, signedDelta: -141) == .collapse(restoredWidth: 260))

        // 2. 应用到 Layout 左/右侧栏：越阈收回后自动恢复拖拽前原宽，再次展开回到原宽
        let layout = Layout()
        layout.size[.left] = 275
        layout.visible[.left] = true
        let leftApproach = SidebarResizePolicy.apply(to: layout, region: .left, startWidth: 275, signedDelta: -140)
        #expect(leftApproach == .resize(width: 180, approachingCollapse: true))
        #expect(layout.visible[.left] == true && layout.size[.left] == 180)

        let leftCollapse = SidebarResizePolicy.apply(to: layout, region: .left, startWidth: 275, signedDelta: -170)
        #expect(leftCollapse == .collapse(restoredWidth: 275))
        #expect(layout.visible[.left] == false)
        #expect(layout.size[.left] == 275, "收起后应恢复拖拽前宽度，便于下次展开回到原宽")

        layout.size[.right] = 305
        layout.visible[.right] = true
        let rightCollapse = SidebarResizePolicy.apply(to: layout, region: .right, startWidth: 305, signedDelta: -209)
        #expect(rightCollapse == .collapse(restoredWidth: 305))
        #expect(layout.visible[.right] == false)
        #expect(layout.size[.right] == 305)

        // 3. 应用到轻量独立窗口大纲抽屉：同样支持接近提示、越阈自动收回与原宽恢复
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m30-a5-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        try FileManager.default.createDirectory(at: temp, withIntermediateDirectories: true)
        let mdURL = temp.appendingPathComponent("outline.md")
        try "# H1\n\n## H2\n\nBody.\n".write(to: mdURL, atomically: true, encoding: .utf8)

        let app = ApplicationWorkspace()
        _ = await app.openExternalURLs([mdURL])
        let controller = try #require(app.standaloneRecords.first)
        controller.outlineVisible = true
        controller.outlineWidth = 288

        let outlineApproach = SidebarResizePolicy.apply(to: controller, startWidth: 288, signedDelta: -148)
        #expect(outlineApproach == .resize(width: 180, approachingCollapse: true))
        #expect(controller.outlineVisible == true && controller.outlineWidth == 180)

        let outlineCollapse = SidebarResizePolicy.apply(to: controller, startWidth: 288, signedDelta: -178)
        #expect(outlineCollapse == .collapse(restoredWidth: 288))
        #expect(controller.outlineVisible == false)
        #expect(controller.outlineWidth == 288)
        await app.closeStandaloneAfterPromotion(controller)
    }
}
