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
        #expect(layout.size[.left] == 304)
        #expect(layout.size[.right] == 304)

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

    @Test(arguments: [0, 8, 12, 16])
    func sideToolbarBudgetsKeepSeamSafetyAndSelectedToolsVisible(viewerPadding: Int) {
        let toolsByRegion: [(Region, [ToolID])] = [
            (.left, [.tool(.files), .tool(.search), .tool(.tags)]),
            (.right, [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]),
        ]
        for (region, tools) in toolsByRegion {
            for width: CGFloat in [180, 215, 225, 290, 310, 315, 360, 480] {
                let fixed = (region == .left ? ToolbarToolSwitcherLayout.defaultLeftFixedChromeWidth
                    : ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth) + CGFloat(viewerPadding)
                let budget = ToolbarToolSwitcherLayout.availableWidth(for: region, sidebarWidth: width, fixedChromeWidth: fixed)
                let result = ToolbarToolSwitcherLayout.resolve(availableWidth: budget, tools: tools, selected: tools.last)
                #expect(result.requiredWidth <= budget + 0.01)
                #expect(result.visibleTools.contains(tools.last!))
                if result.mode == .overflow { #expect(result.requiredWidth <= budget) }
                #expect(width - fixed - result.requiredWidth >= 8)
            }
        }
    }

    @Test(arguments: [0, 8])
    func toolbarViewerPaddingBudgetAcrossLocalesAndVersions(viewerPadding: Int) {
        let padding = CGFloat(viewerPadding)
        let widths: [CGFloat] = [180, 188, 196, 215, 220, 290, 291, 292, 293, 302, 304, 306, 340, 360]
        let singleLeft: [[ToolID]] = [[.tool(.files), .tool(.search), .tool(.tags)]]
        let multiLeft: [[ToolID]] = [[.tool(.files), .tool(.tags)], [.tool(.search)]]
        let locales: [(name: String, leftPanel: String, rightPanel: String, tools: String, add: String)] = [
            ("en", "Left Sidebar", "Right Sidebar", "Tools", "Add"),
            ("zh-Hans", "左侧栏", "右侧栏", "工具", "添加"),
        ]

        // 采样守卫：标签模式下短胶囊（如 44 pt）不得把文字标签宽度误计为容器内边距。
        #expect(ShellToolbarController.measuredViewerPadding(
            containerWidth: 52, hostWidth: 44, displayMode: .iconAndLabel, label: "Tools"
        ) == nil)
        #expect(ShellToolbarController.measuredViewerPadding(
            containerWidth: 118, hostWidth: 110, displayMode: .iconAndLabel, label: "Tools"
        ) == 8)
        #expect(ShellToolbarController.measuredViewerPadding(
            containerWidth: 110, hostWidth: 110, displayMode: .iconAndLabel, label: "Tools"
        ) == 0)
        #expect(ShellToolbarController.measuredViewerPadding(
            containerWidth: 52, hostWidth: 44, displayMode: .iconOnly, label: "Tools"
        ) == 8)
        #expect(ShellToolbarController.estimatedLabelWidth("Left Sidebar", displayMode: .iconAndLabel) == 82)

        for locale in locales {
            for mode: NSToolbar.DisplayMode in [.iconOnly, .iconAndLabel] {
                let anchor: CGFloat = mode == .iconOnly ? 136
                    : (locale.name == "en" ? 174 : 96 + ShellToolbarController.estimatedLabelWidth(locale.leftPanel, displayMode: mode))
                let addReservation = ShellToolbarController.addButtonReservation(displayMode: mode, addLabelText: locale.add)
                let toolsLabelWidth = ShellToolbarController.estimatedLabelWidth(locale.tools, displayMode: mode)
                let minToolsSlot = max(ChromeMetrics.topbarTabHeight, toolsLabelWidth)
                for (grouped, groups) in [(false, singleLeft), (true, multiLeft)] {
                    let selections = groups.compactMap(\.first)
                    for width in widths {
                        let compactLeft = mode == .iconAndLabel && width < 200
                        let panelLabel = compactLeft ? (locale.name == "en" ? "Sidebar" : "左侧栏") : locale.leftPanel
                        let fixed = ShellToolbarController.fixedChromeWidth(
                            region: .left,
                            displayMode: mode,
                            measuredPanelAnchorExtent: anchor,
                            viewerPadding: padding,
                            compactLeft: compactLeft,
                            panelLabelText: panelLabel
                        )
                        let budget = ToolbarToolSwitcherLayout.availableWidth(
                            for: .left, sidebarWidth: width, fixedChromeWidth: fixed
                        )
                        guard budget >= minToolsSlot else {
                            continue
                        }
                        let resolution = ToolbarToolSwitcherLayout.resolve(
                            availableWidth: budget,
                            groupedTools: groups,
                            selections: selections,
                            active: selections.first,
                            addReservation: addReservation
                        )
                        #expect(resolution.capsuleWidth >= ChromeMetrics.topbarTabHeight,
                                "\(locale.name) pad=\(viewerPadding) grouped=\(grouped) w=\(width): capsuleWidth < 36")
                        let actualToolsContainer = max(resolution.capsuleWidth + padding, toolsLabelWidth)
                        let actualAddWidth: CGFloat = resolution.mode == .full ? addReservation : 0
                        let containerMaxX = anchor + actualToolsContainer + actualAddWidth
                        #expect(containerMaxX <= width - ToolbarToolSwitcherLayout.seamSafetyMargin + 0.001,
                                "\(locale.name) mode=\(mode.rawValue) pad=\(viewerPadding) grouped=\(grouped) w=\(width): containerMaxX=\(containerMaxX) > \(width - 8)")
                        if !grouped && mode == .iconOnly && width == 196 {
                            #expect(resolution.mode == .compactPicker,
                                    "w=196 pad=\(viewerPadding) 必须稳定命中 .compactPicker，实测 \(resolution.mode)")
                        }
                        if !grouped && mode == .iconAndLabel && locale.name == "en" && width == 360 {
                            #expect(resolution.mode == .full,
                                    "英文 .iconAndLabel w=360 pad=\(viewerPadding) 必须稳定命中 .full，实测 \(resolution.mode)")
                        }
                    }
                }
            }
        }

        // 右侧栏跨版本（viewerPadding 0 / 8）与跨语言预算矩阵：3 分组复现 macOS 27.0.1 下 w=215/216 的越缝场景。
        let rightWidths: [CGFloat] = [180, 215, 216, 220, 260, 304, 320, 360]
        let singleRight: [[ToolID]] = [[.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]]
        let multiRight: [[ToolID]] = [
            [.tool(.outline)], [.tool(.backlinks)], [.tool(.changes), .tool(.agent)],
        ]
        let rightMinimumItemGap: CGFloat = 8
        for locale in locales {
            for mode: NSToolbar.DisplayMode in [.iconOnly, .iconAndLabel] {
                let anchor: CGFloat
                if mode == .iconOnly {
                    // iconOnly 下 right-panel 容器自右缘向内约 48 pt（尾缘 8 + 36 圆钮 + 4 间距）。
                    anchor = 48
                } else {
                    // 标签模式下 right-panel 胶囊由文字撑宽，锚点 = 尾缘 8 + 4 间距 + 标签槽宽。
                    anchor = 12 + ShellToolbarController.estimatedLabelWidth(locale.rightPanel, displayMode: mode)
                }
                let addReservation = ShellToolbarController.addButtonReservation(displayMode: mode, addLabelText: locale.add)
                let toolsLabelWidth = ShellToolbarController.estimatedLabelWidth(locale.tools, displayMode: mode)
                let minToolsSlot = max(ChromeMetrics.topbarTabHeight, toolsLabelWidth)
                for (grouped, groups) in [(false, singleRight), (true, multiRight)] {
                    let selections = groups.compactMap(\.first)
                    for width in rightWidths {
                        let fixed = ShellToolbarController.fixedChromeWidth(
                            region: .right,
                            displayMode: mode,
                            measuredPanelAnchorExtent: anchor,
                            viewerPadding: padding,
                            panelLabelText: locale.rightPanel
                        )
                        let budget = ToolbarToolSwitcherLayout.availableWidth(
                            for: .right, sidebarWidth: width, fixedChromeWidth: fixed
                        )
                        guard budget >= minToolsSlot else {
                            continue
                        }
                        let resolution = ToolbarToolSwitcherLayout.resolve(
                            availableWidth: budget,
                            groupedTools: groups,
                            selections: selections,
                            active: selections.first,
                            addReservation: addReservation
                        )
                        #expect(resolution.capsuleWidth >= ChromeMetrics.topbarTabHeight,
                                "right \(locale.name) pad=\(viewerPadding) grouped=\(grouped) w=\(width): capsuleWidth < 36")
                        let actualToolsContainer = max(resolution.capsuleWidth + padding, toolsLabelWidth)
                        let actualAddWidth: CGFloat = resolution.mode == .full ? addReservation : 0
                        let occupied = anchor + rightMinimumItemGap + actualToolsContainer + actualAddWidth
                        #expect(occupied <= width - ToolbarToolSwitcherLayout.seamSafetyMargin + 0.001,
                                "right \(locale.name) mode=\(mode.rawValue) pad=\(viewerPadding) grouped=\(grouped) w=\(width): occupied=\(occupied) > \(width - 8)")
                        if grouped && mode == .iconOnly && viewerPadding == 8 && (width == 215 || width == 216) {
                            #expect(resolution.mode == .overflow,
                                    "right \(locale.name) pad=8 w=\(width) 必须主动降为溢出态，实测 \(resolution.mode)")
                            #expect(resolution.visibleTools.count == 2 && resolution.capsuleWidth == 106,
                                    "right \(locale.name) pad=8 w=\(width) 3 分组必须降为 2 组（106 pt），实测 \(resolution.visibleTools.count) 组 \(resolution.capsuleWidth) pt")
                        }
                        if mode == .iconOnly && (width == 304 || width == 320) {
                            #expect(resolution.mode == .full,
                                    "right \(locale.name) pad=\(viewerPadding) grouped=\(grouped) w=\(width) 必须维持 .full，实测 \(resolution.mode)")
                        }
                        if mode == .iconAndLabel && width == 360 {
                            #expect(resolution.mode == .full,
                                    "right \(locale.name) pad=\(viewerPadding) grouped=\(grouped) w=360 必须维持 .full，实测 \(resolution.mode)")
                        }
                        if mode == .iconOnly && width == 180 {
                            #expect(budget >= 36,
                                    "right \(locale.name) pad=\(viewerPadding) w=180 预算不得消失，实测 \(budget)")
                        }
                    }
                }
            }
        }
    }

    @Test func a2RightToolbarSwitcherMirrorsLeftAndPreservesSeamMarginAcrossWidths() async throws {
        _ = NSApplication.shared

        // 1. 两栏均挂载生产切换器，检查溢出箭头在工具之后，极窄时只保留选中工具。
        let application = ApplicationWorkspace()
        let record = application.initial
        for region in Region.allCases {
            let groups = record.layout.availableGroups(in: region)
            let tools = groups.flatMap(\.tabs)
            let selected = try #require(tools.last)
            let full = ToolbarToolSwitcherLayout.resolve(availableWidth: 240, tools: tools, selected: selected)
            #expect(full.mode == .full)
            #expect(full.visibleTools == tools)
            let overflow = ToolbarToolSwitcherLayout.resolve(availableWidth: 110, tools: tools, selected: selected)
            #expect(overflow.mode == .overflow)
            #expect(overflow.visibleTools.last == selected)
            let host = NSHostingView(rootView:
                ToolbarToolSwitcher(region: region, groups: groups, resolution: overflow)
                    .environment(application).environment(record.layout).environment(record.workspace)
            )
            host.frame = NSRect(x: 0, y: 0, width: overflow.capsuleWidth, height: 36)
            host.layoutSubtreeIfNeeded()
            func descendants(_ view: NSView) -> [NSView] {
                [view] + view.subviews.flatMap(descendants)
            }
            let views = descendants(host)
            let chevron = try #require(views.first { $0.identifier?.rawValue == "toolbar-\(region.rawValue)-chevron" })
            let tool = try #require(views.first { $0.identifier?.rawValue == selected.probeName })
            #expect(chevron.convert(chevron.bounds, to: host).minX >= tool.convert(tool.bounds, to: host).maxX)
            let compact = ToolbarToolSwitcherLayout.resolve(availableWidth: 44, tools: tools, selected: selected)
            #expect(compact.mode == .compactPicker)
            #expect(compact.visibleTools == [selected])
        }

        // 2. 右侧仅剩单 right-panel 按钮后的固定占位与 180–480 pt 竖缝安全余量
        #expect(ToolbarToolSwitcherLayout.seamSafetyMargin == 8)
        #expect(ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth == 60)

        let widths: [CGFloat] = [180, 200, 215, 225, 245, 260, 295, 360, 480]
        let rightTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]
        for width in widths {
            let budget = ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: width)
            let resolved = ToolbarToolSwitcherLayout.resolve(availableWidth: budget, tools: rightTools, selected: .tool(.agent))
            #expect(ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth + resolved.requiredWidth <= width - 8 + 0.001)
        }

        // 3. 正文列变窄时保留激活标签，并让剩余标签进入溢出菜单
        let narrowTabs = TopbarTabsLayout.visibleTabs(
            paths: (1...10).map { "note-\($0).md" }, selected: "note-6.md", availableWidth: 260
        )
        #expect(narrowTabs.visiblePaths.contains("note-6.md"))
        #expect(narrowTabs.showsOverflow)

    }

    // MARK: - A3: 自动变窄玻璃标签轨道、阅读态只读源码与独立窗对称

    @Test func a3AutoShrinkingGlassTabRailNeverOverflowsAndReclaimsInactiveCloseWidth() async throws {
        _ = NSApplication.shared

        // 1. 纯算法契约：任意标签数量与宽度下永不溢出横滚，单枚上限 240 pt
        for available: CGFloat in [240, 420, 640, 960] {
            for count in [2, 3, 6, 10, 16] {
                let paths = (1...count).map { "note-\($0)" }
                let layout = TopbarTabsLayout.visibleTabs(paths: paths, selected: paths.last, availableWidth: available)
                #expect(layout.showsOverflow == (CGFloat(count * 58 + 4) > available))
                #expect(layout.visiblePaths.last == paths.last)
                #expect(layout.tabWidth >= 56 && layout.tabWidth <= ChromeMetrics.topbarMultiTabMaxWidth)
                let n = CGFloat(layout.visiblePaths.count)
                let total = n * layout.tabWidth + 6 + (n - 1) * 2 + (layout.showsOverflow ? 32 : 0)
                #expect(total <= available + 0.01)
                #expect(abs(TopbarTabsLayout.multiRailWidth(tabCount: count, availableWidth: available) - total) < 0.01)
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
        TestWindowSupport.present(window)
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

        // 1. EditorSurfacePolicy 文件类别 × 四态真值表
        #expect(EditorSurfacePolicy.usesRenderedReadingView(isReading: true, fileKind: .markdown, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: .markdown, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesRenderedReadingView(isReading: true, fileKind: .markdown, sourceMode: true))
        #expect(EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: .markdown, sourceMode: true))
        #expect(!EditorSurfacePolicy.usesRenderedReadingView(isReading: false, fileKind: .markdown, sourceMode: true))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: false, fileKind: .markdown, sourceMode: true))
        #expect(!EditorSurfacePolicy.usesRenderedReadingView(isReading: true, fileKind: .plainText, sourceMode: false))
        #expect(EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: .plainText, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: false, fileKind: .plainText, sourceMode: false))
        #expect(EditorSurfacePolicy.usesRenderedReadingView(isReading: true, fileKind: .mermaid, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: .mermaid, sourceMode: true))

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
        #expect(EditorSurfacePolicy.usesReadOnlySource(isReading: doc.reading, fileKind: doc.fileKind, sourceMode: doc.sourceMode))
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
        TestWindowSupport.present(window)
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
            TestWindowSupport.present(window)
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

    // MARK: - M30 v2 R1: 阅读态只读源码双击原位切入编辑态（主窗 + 单文件窗对称）

    @Test func r1ReadOnlySourceDoubleClickEntersEditingInFolderAndStandaloneWindows() async throws {
        _ = NSApplication.shared

        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m30-v2-r1-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let sampleMarkdown = """
        # Read-Only Source Double Click

        Alpha 🚀 target word on line three.

        - [ ] Task item to guard
        **Bold** and *italic* lines for scroll stability.
        """
        let noteURL = vaultDir.appendingPathComponent("doubleclick.md")
        try sampleMarkdown.write(to: noteURL, atomically: true, encoding: .utf8)

        let targetOffset = (sampleMarkdown as NSString).range(of: "target").location
        let emojiRange = (sampleMarkdown as NSString).range(of: "🚀")
        #expect(targetOffset != NSNotFound && emojiRange.length == 2)

        func makeClickEvent(
            window: NSWindow,
            pointInWindow: NSPoint,
            clickCount: Int,
            modifiers: NSEvent.ModifierFlags = []
        ) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(
                with: .leftMouseDown,
                location: pointInWindow,
                modifierFlags: modifiers,
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber,
                context: nil,
                eventNumber: 1,
                clickCount: clickCount,
                pressure: 1.0
            ))
        }

        func windowPointForCharacter(_ offset: Int, in textView: DiagramTextView, window: NSWindow) throws -> NSPoint {
            let screenRect = textView.firstRect(forCharacterRange: NSRange(location: offset, length: 1), actualRange: nil)
            if !screenRect.isEmpty {
                let winRect = window.convertFromScreen(screenRect)
                return NSPoint(x: winRect.minX + min(2, winRect.width * 0.25), y: winRect.midY)
            }
            let localRect = try #require(textView.characterLineRect(at: offset, ensureLayout: true))
            return textView.convert(NSPoint(x: localRect.minX + 4, y: localRect.midY), to: nil)
        }

        // 1. 文件夹主窗（EditorView）
        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        application.core = core
        application.applyShowFormatToolbar(true)
        let layout = Layout()
        let workspace = Workspace()
        workspace.configure(application: application, core: core, layout: layout)
        let handle = try core.openVault(path: vaultDir.path)
        let context = VaultContext(handle: handle)
        await workspace.attach(context, state: nil)
        workspace.openNote("doubleclick.md")
        for _ in 0..<200 {
            if workspace.current?.document != nil { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let doc = try #require(workspace.current?.document)
        doc.reading = true
        doc.sourceMode = false
        await workspace.toggleCurrentSourceMode()
        #expect(doc.reading == true && doc.sourceMode == true)

        let editorHost = NSHostingController(
            rootView: EditorView()
                .environment(workspace)
                .frame(width: 760, height: 520)
        )
        let folderWindow = NSWindow(contentViewController: editorHost)
        folderWindow.isReleasedWhenClosed = false
        folderWindow.setFrame(NSRect(x: 100, y: 100, width: 760, height: 520), display: true)
        TestWindowSupport.present(folderWindow)
        defer { folderWindow.close() }

        for _ in 0..<200 {
            if let tv = doc.mountedTextView, !tv.isEditable, tv.sourceMode, tv.sourceUTF16Length > 0 { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let folderTV = try #require(doc.mountedTextView)
        folderWindow.layoutIfNeeded()
        _ = folderTV.characterLineRect(at: targetOffset, ensureLayout: true)
        #expect(!folderTV.isEditable)
        #expect(folderTV.isSelectable)
        #expect(folderTV.sourceMode)
        #expect(folderTV.editingCoordinator?.isReadOnlySource == true)
        #expect(!FormatToolbarPolicy.isVisible(
            hasDocument: true,
            isReading: doc.reading,
            isMarkdown: doc.isMarkdown,
            inFocusMode: false,
            isUserEnabled: application.showFormatToolbar
        ))

        // 1a. 双击前边界：单击、选字、防改写与 ⌘+双击均保持只读源码不变
        let targetWinPt = try windowPointForCharacter(targetOffset, in: folderTV, window: folderWindow)
        folderTV.suppressSuperMouseDownForTesting = true
        let singleClick = try makeClickEvent(window: folderWindow, pointInWindow: targetWinPt, clickCount: 1)
        folderTV.mouseDown(with: singleClick)
        #expect(folderTV.suppressedSuperMouseDownCountForTesting == 1)
        #expect(doc.reading == true && doc.sourceMode == true && !folderTV.isEditable)

        let cmdDoubleClick = try makeClickEvent(window: folderWindow, pointInWindow: targetWinPt, clickCount: 2, modifiers: .command)
        folderTV.mouseDown(with: cmdDoubleClick)
        #expect(doc.reading == true && doc.sourceMode == true && !folderTV.isEditable)

        folderTV.setSelectedRange(NSRange(location: 0, length: 5))
        #expect(folderTV.selectedRange() == NSRange(location: 0, length: 5))
        folderTV.insertText("BLOCKED", replacementRange: NSRange(location: 0, length: 0))
        folderTV.applyFormatAction(.bold)
        let actions = EditorActions()
        _ = actions.toggleTask(in: folderTV)
        _ = actions.indent(in: folderTV, backwards: false)
        #expect(folderTV.string == sampleMarkdown)
        #expect(!doc.dirty)

        // 1b. UTF-16 低代理项避让测试（双击 emoji 附近不落入低代理项）
        var capturedEmojiAnchor: Int?
        let emojiPoint = try windowPointForCharacter(emojiRange.location, in: folderTV, window: folderWindow)
        let emojiEvent = try makeClickEvent(window: folderWindow, pointInWindow: emojiPoint, clickCount: 2)
        // 验证直接通过真实 double-click 切入编辑态后不会停在低代理项
        let scrollBefore = folderTV.enclosingScrollView?.contentView.bounds.origin.y ?? 0
        let countBeforeDoubleClick = folderTV.suppressedSuperMouseDownCountForTesting
        let dblClick = try makeClickEvent(window: folderWindow, pointInWindow: targetWinPt, clickCount: 2)
        folderTV.mouseDown(with: dblClick)
        #expect(folderTV.suppressedSuperMouseDownCountForTesting == countBeforeDoubleClick, "只读源码双击必须消费事件而不触发普通选词")

        for _ in 0..<200 {
            if !doc.reading && folderTV.isEditable { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        try await Task.sleep(for: .milliseconds(50))
        #expect(doc.reading == false)
        #expect(doc.sourceMode == true)
        #expect(folderTV.isEditable == true)
        #expect(doc.mountedTextView === folderTV, "应原位解锁同一 DiagramTextView 实例")
        #expect(folderTV.selectedRange().length == 0, "双击切入编辑态后应落单光标而非选中整词")
        #expect(abs(folderTV.selectedRange().location - targetOffset) <= 2, "光标应精确落于双击偏移附近，实测 \(folderTV.selectedRange().location) vs \(targetOffset)")
        #expect(doc.sourceAnchorViewportOffset == nil)
        #expect(doc.pendingEditingEntryTarget == nil)
        let scrollAfter = folderTV.enclosingScrollView?.contentView.bounds.origin.y ?? 0
        #expect(abs(scrollAfter - scrollBefore) <= 1.0, "原位切入编辑态滚动位置不得跳动")
        #expect(FormatToolbarPolicy.isVisible(
            hasDocument: true,
            isReading: doc.reading,
            isMarkdown: doc.isMarkdown,
            inFocusMode: false,
            isUserEnabled: application.showFormatToolbar
        ))

        // 切入后立即可键入编辑
        let caretBeforeType = folderTV.selectedRange().location
        folderTV.insertText("Z", replacementRange: NSRange(location: caretBeforeType, length: 0))
        #expect(folderTV.string.contains("Z"))

        // 1c. 可编辑源码态下双击走原生选词，绝不误切回阅读态
        let countBeforeEditDbl = folderTV.suppressedSuperMouseDownCountForTesting
        folderTV.mouseDown(with: dblClick)
        #expect(folderTV.suppressedSuperMouseDownCountForTesting == countBeforeEditDbl + 1, "可编辑源码态双击必须走原生选词")
        #expect(doc.reading == false && doc.sourceMode == true && folderTV.isEditable)

        // 回到只读态验证低代理项防护（再切回阅读只读源码双击 emoji）
        doc.reading = true
        for _ in 0..<100 {
            if !folderTV.isEditable { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        folderTV.mouseDown(with: emojiEvent)
        for _ in 0..<100 {
            if !doc.reading && folderTV.isEditable { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        capturedEmojiAnchor = folderTV.selectedRange().location
        if let loc = capturedEmojiAnchor, loc > 0, loc < (folderTV.string as NSString).length {
            let unit = (folderTV.string as NSString).character(at: loc)
            #expect(!(unit >= 0xDC00 && unit <= 0xDFFF), "双击光标不得落入 UTF-16 低代理项")
        }

        await workspace.releaseDocuments()
        await context.close()

        // 2. 单文件轻量窗（StandaloneWindowController）100% 对称验证
        let standaloneURL = temp.appendingPathComponent("standalone-doubleclick.md")
        try sampleMarkdown.write(to: standaloneURL, atomically: true, encoding: .utf8)
        let standaloneApp = ApplicationWorkspace()
        standaloneApp.core = core
        standaloneApp.applyShowFormatToolbar(true)
        _ = await standaloneApp.openExternalURLs([standaloneURL], presentAlerts: false)
        let controller = try #require(standaloneApp.standaloneRecords.first)
        controller.document.reading = true
        controller.document.sourceMode = false
        await controller.toggleCurrentSourceMode()
        #expect(controller.document.reading == true && controller.document.sourceMode == true)

        let standaloneWindowController = try #require(standaloneApp.standaloneWindowControllers[controller.id])
        let standaloneWindow = try #require(standaloneWindowController.window)
        standaloneWindow.setFrame(NSRect(x: 140, y: 140, width: 760, height: 520), display: true)
        standaloneWindowController.show()
        defer { standaloneWindowController.close() }

        for _ in 0..<200 {
            if let tv = controller.document.mountedTextView, !tv.isEditable, tv.sourceMode, tv.sourceUTF16Length > 0 { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let standaloneTV = try #require(controller.document.mountedTextView)
        standaloneWindow.layoutIfNeeded()
        _ = standaloneTV.characterLineRect(at: targetOffset, ensureLayout: true)
        #expect(!standaloneTV.isEditable && standaloneTV.sourceMode)

        let standalonePt = try windowPointForCharacter(targetOffset, in: standaloneTV, window: standaloneWindow)
        standaloneTV.suppressSuperMouseDownForTesting = true
        let standaloneScrollBefore = standaloneTV.enclosingScrollView?.contentView.bounds.origin.y ?? 0
        let standaloneDbl = try makeClickEvent(window: standaloneWindow, pointInWindow: standalonePt, clickCount: 2)
        standaloneTV.mouseDown(with: standaloneDbl)
        #expect(standaloneTV.suppressedSuperMouseDownCountForTesting == 0)

        for _ in 0..<200 {
            if !controller.document.reading && standaloneTV.isEditable { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        try await Task.sleep(for: .milliseconds(50))
        #expect(controller.document.reading == false)
        #expect(controller.document.sourceMode == true)
        #expect(standaloneTV.isEditable == true)
        #expect(standaloneTV.selectedRange().length == 0)
        #expect(abs(standaloneTV.selectedRange().location - targetOffset) <= 2)
        #expect(controller.document.sourceAnchorViewportOffset == nil)
        #expect(controller.document.pendingEditingEntryTarget == nil)
        let standaloneScrollAfter = standaloneTV.enclosingScrollView?.contentView.bounds.origin.y ?? 0
        #expect(abs(standaloneScrollAfter - standaloneScrollBefore) <= 1.0)
        #expect(FormatToolbarPolicy.isVisible(
            hasDocument: true,
            isReading: controller.document.reading,
            isMarkdown: controller.document.isMarkdown,
            inFocusMode: false,
            isUserEnabled: standaloneApp.showFormatToolbar
        ))

        let standaloneCaret = standaloneTV.selectedRange().location
        standaloneTV.insertText("Q", replacementRange: NSRange(location: standaloneCaret, length: 0))
        #expect(standaloneTV.string.contains("Q"))

        // 单文件窗可编辑源码态双击走原生选词不切回阅读态
        standaloneTV.mouseDown(with: standaloneDbl)
        #expect(standaloneTV.suppressedSuperMouseDownCountForTesting == 1)
        #expect(controller.document.reading == false && controller.document.sourceMode == true)

        await standaloneApp.closeStandaloneAfterPromotion(controller)
    }

    // MARK: - M30 v2 R2: 顶栏全控件 36 pt 等高、全部 6 枚 36×36 正圆按钮、中线对齐与窄栏/文字标签零回归

    @Test func r2TopbarControlsUniform36PtAndMidYAlignedWithLabelModeAndStandaloneParity() async throws {
        _ = NSApplication.shared

        // 1. 统一 36 pt 光学高度与胶囊内边距令牌校验 + 默认右栏 304 pt（4 工具）走 .full
        #expect(ChromeMetrics.topbarTabHeight == 36.0)
        #expect(ChromeMetrics.topbarRailTabHeight == 30.0)
        #expect(ChromeMetrics.toolbarSwitcherItemWidth == 34.0)
        #expect(ChromeMetrics.toolbarSwitcherItemHeight == 30.0)
        #expect(ToolbarToolSwitcherLayout.capsuleHorizontalPadding == 3.0)
        #expect(ToolbarToolSwitcherLayout.addButtonWidth == 36.0)

        let defaultRight4: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]
        let right304 = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: 304),
            tools: defaultRight4,
            selected: .tool(.outline)
        )
        #expect(right304.mode == .full, "默认右栏 304 pt（4 工具）必须完整展示 .full")
        #expect(ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth + right304.requiredWidth <= 304 - 8 + 0.001)

        // 2. 真实挂载主窗 ShellView + 3 篇 Markdown 笔记，测量全部 9 项顶栏控件实际渲染外框
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m30-v2-r2-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        for name in ["Alpha.md", "Beta.md", "Gamma.md"] {
            try "# \(name)\n\nSample body.\n".write(to: vaultDir.appendingPathComponent(name), atomically: true, encoding: .utf8)
        }

        let suiteName = "app.hortus.tests.m30v2.r2.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace(userDefaults: defaults)
        application.core = core
        application.configure(application.initial)
        let record = application.initial
        let layout = record.layout
        let workspace = record.workspace
        let handle = try core.openVault(path: vaultDir.path)
        let context = VaultContext(handle: handle)
        await workspace.attach(context, state: nil)
        for name in ["Alpha.md", "Beta.md", "Gamma.md"] {
            workspace.openNote(name)
        }
        for _ in 0..<200 {
            if workspace.tabs.count == 3 && !workspace.tabs.contains(where: \.loading) && workspace.current?.document != nil {
                break
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.selected = "Beta.md"
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 310
        layout.size[.right] = 315

        let window = try #require(application.vaultController(for: record).window)
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1340, height: 760))
        defer { window.close() }

        func settle(_ ms: Int = 280) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(80))
        }

        func frameInWindow(_ view: NSView) -> CGRect {
            let local = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return local }
            if host === window { return local }
            return window.convertFromScreen(host.convertToScreen(local))
        }

        func findProbe(_ id: String, in root: NSView) -> NSView? {
            if root.identifier?.rawValue == id { return root }
            for child in root.subviews {
                if let hit = findProbe(id, in: child) { return hit }
            }
            return nil
        }

        func measureControl(_ itemID: String, probeID: String) throws -> CGRect {
            let toolbar = try #require(window.toolbar)
            let visible = toolbar.visibleItems ?? []
            let itemView = try #require(visible.first(where: { $0.itemIdentifier.rawValue == itemID })?.view)
            let probe = try #require(findProbe(probeID, in: itemView))
            return frameInWindow(probe)
        }

        func measureContainer(_ itemID: String) throws -> CGRect {
            let toolbar = try #require(window.toolbar)
            let visible = toolbar.visibleItems ?? []
            let itemView = try #require(visible.first(where: { $0.itemIdentifier.rawValue == itemID })?.view)
            return frameInWindow(itemView.superview ?? itemView)
        }

        try await settle(350)

        func checkFullToolbar() throws {
            let leftPanel = try measureControl("left-panel", probeID: "toolbar-left-panel")
            let leftTools = try measureControl("left-tools", probeID: "toolbar-left-tools-capsule")
            let leftAdd = try measureControl("left-add", probeID: "toolbar-left-add")
            let sourceMode = try measureControl("source-mode", probeID: "toolbar-source-mode")
            let editorTabs = try measureControl("editor-tabs", probeID: "editor-tabs-capsule")
            let readEdit = try measureControl("read-edit-toggle", probeID: "toolbar-read-edit-toggle")
            let rightAdd = try measureControl("right-add", probeID: "toolbar-right-add")
            let rightTools = try measureControl("right-tools", probeID: "toolbar-right-tools-capsule")
            let rightPanel = try measureControl("right-panel", probeID: "toolbar-right-panel")
            #expect(leftTools.maxX <= leftAdd.minX)
            #expect(leftAdd.maxX <= leftPanel.minX)
            #expect(rightPanel.maxX <= rightAdd.minX)
            #expect(rightAdd.maxX <= rightTools.minX)

            let circles: [(String, CGRect)] = [
                ("left-panel", leftPanel),
                ("left-add", leftAdd),
                ("source-mode", sourceMode),
                ("read-edit-toggle", readEdit),
                ("right-add", rightAdd),
                ("right-panel", rightPanel),
            ]
            for (name, rect) in circles {
                #expect(abs(rect.width - 36) <= 1.0, "\(name) width 必须为 36 ± 1 pt，实测 \(rect.width)")
                #expect(abs(rect.height - 36) <= 1.0, "\(name) height 必须为 36 ± 1 pt，实测 \(rect.height)")
                #expect(abs(rect.width - rect.height) <= 1.0, "\(name) 必须为正圆，实测 \(rect.width)×\(rect.height)")
            }

            let capsules: [(String, CGRect)] = [
                ("left-tools", leftTools),
                ("editor-tabs", editorTabs),
                ("right-tools", rightTools),
            ]
            for (name, rect) in capsules {
                #expect(abs(rect.height - 36) <= 1.0, "\(name) 胶囊高度必须为 36 ± 1 pt，实测 \(rect.height)")
            }

            let allMidYs = (circles + capsules).map(\.1.midY)
            let maxMidY = try #require(allMidYs.max())
            let minMidY = try #require(allMidYs.min())
            let midYSpread = maxMidY - minMidY
            #expect(midYSpread <= 1.0, "同排 9 项顶栏控件垂直中线偏差必须 <= 1 pt，实测 \(midYSpread)")
            print("顶栏全量模式圆钮尺寸=\(circles.map { $0.1.size }) 胶囊高度=\(capsules.map { $0.1.height }) 中线偏差=\(midYSpread)")
        }

        func checkSeamMargins(leftWidth: CGFloat, rightWidth: CGFloat) throws {
            let metrics = M33aInspection.measure(window, layout: layout)
            let liveLeftWidth = try #require(metrics["left_width"] as? CGFloat)
            let liveRightWidth = try #require(metrics["right_width"] as? CGFloat)
            #expect(abs(liveLeftWidth - leftWidth) <= 1.0, "实测左栏宽 \(liveLeftWidth) 应贴合请求目标 \(leftWidth) ± 1 pt")
            #expect(abs(liveRightWidth - rightWidth) <= 1.0, "实测右栏宽 \(liveRightWidth) 应贴合请求目标 \(rightWidth) ± 1 pt")
            let visible = Set(window.toolbar?.visibleItems?.map(\.itemIdentifier.rawValue) ?? [])
            let leftPanelControl = try measureControl("left-panel", probeID: "toolbar-left-panel")
            let rightPanelControl = try measureControl("right-panel", probeID: "toolbar-right-panel")
            let leftPanelContainer = try measureContainer("left-panel")
            let rightPanelContainer = try measureContainer("right-panel")
            let leftMargin = liveLeftWidth - leftPanelControl.maxX
            let rightMargin = rightPanelControl.minX - (window.frame.width - liveRightWidth)
            let leftContainerMargin = liveLeftWidth - leftPanelContainer.maxX
            let rightContainerMargin = rightPanelContainer.minX - (window.frame.width - liveRightWidth)
            #expect(leftMargin >= 8.0, "左栏 \(leftWidth) pt 竖缝余量必须 >= 8 pt，实测 \(leftMargin)")
            #expect(rightMargin >= 8.0, "右栏 \(rightWidth) pt 竖缝余量必须 >= 8 pt，实测 \(rightMargin)")
            #expect(leftContainerMargin >= 4.0, "左栏 \(leftWidth) pt 贴缝容器透明留白必须 >= 4 pt，实测 \(leftContainerMargin)")
            #expect(rightContainerMargin >= 4.0, "右栏 \(rightWidth) pt 贴缝容器透明留白必须 >= 4 pt，实测 \(rightContainerMargin)")
            if visible.contains("left-tools") {
                let leftOuterContainer = try measureContainer(visible.contains("left-add") ? "left-add" : "left-tools")
                #expect(leftOuterContainer.maxX <= leftPanelContainer.minX,
                        "左栏 \(leftWidth) pt 工具区必须位于 left-panel 左侧：\(leftOuterContainer.maxX) > \(leftPanelContainer.minX)")
            }
            if visible.contains("right-tools") {
                let rightInnerContainer = try measureContainer(visible.contains("right-add") ? "right-add" : "right-tools")
                let rightToolsContainer = try measureContainer("right-tools")
                #expect(rightPanelContainer.maxX <= rightInnerContainer.minX,
                        "右栏 \(rightWidth) pt right-panel 必须位于工具区左侧：\(rightPanelContainer.maxX) > \(rightInnerContainer.minX)")
                #expect(rightToolsContainer.maxX <= window.frame.width,
                        "右栏 \(rightWidth) pt right-tools 不得越出窗口右缘：\(rightToolsContainer.maxX) > \(window.frame.width)")
            }
            print("顶栏实际竖缝 left_width=\(liveLeftWidth) left_target=\(leftWidth) left_margin=\(leftMargin) right_width=\(liveRightWidth) right_target=\(rightWidth) right_margin=\(rightMargin)")
        }

        try checkFullToolbar()
        try checkSeamMargins(leftWidth: 310, rightWidth: 315)

        let toolbar = try #require(window.toolbar)
        let focusInToolbar = (window.firstResponder as? NSView).map { view in
            toolbar.items.contains { item in item.view.map { view.isDescendant(of: $0) } ?? false }
        } ?? false
        #expect(!focusInToolbar, "ToolbarFocusGuard 必须确保无焦点滞留工具栏")

        // 2b. 激活只读源码后 [</>] 直径严格保持 36 × 36
        await workspace.toggleCurrentSourceMode()
        try await settle(200)
        let activeSourceMode = try measureControl("source-mode", probeID: "toolbar-source-mode")
        #expect(abs(activeSourceMode.width - 36) <= 1.0 && abs(activeSourceMode.height - 36) <= 1.0)
        await workspace.toggleCurrentSourceMode()

        // 2c. 分别测量中宽左栏和双窄栏的真实容器，避开 .full 圆钮断言的档位假设。
        layout.size[.left] = 290
        try await settle(260)
        try checkSeamMargins(leftWidth: 290, rightWidth: 315)

        layout.size[.left] = 215
        layout.size[.right] = 225
        try await settle(260)
        try checkSeamMargins(leftWidth: 215, rightWidth: 225)
        let narrowLeftCap = try measureControl("left-tools", probeID: "toolbar-left-tools-capsule")
        let narrowRightCap = try measureControl("right-tools", probeID: "toolbar-right-tools-capsule")
        #expect(abs(narrowLeftCap.height - 36) <= 1.0 && abs(narrowRightCap.height - 36) <= 1.0)

        // 2d. 开启「显示工具栏文字标签（.iconAndLabel）」：全部文字标签齐全且 6 圆钮保持 36 × 36 pt
        layout.size[.left] = 360
        layout.size[.right] = 360
        application.applyShowToolbarLabels(true)
        try await settle(280)
        #expect(toolbar.displayMode == .iconAndLabel)
        let expectedLabels: [String: String] = [
            "left-panel": L10n.string("Left Sidebar"),
            "left-tools": L10n.string("Tools"),
            "left-add": L10n.string("Add"),
            "source-mode": L10n.string("Source"),
            "read-edit-toggle": L10n.string("Editing"),
            "right-add": L10n.string("Add"),
            "right-tools": L10n.string("Tools"),
            "right-panel": L10n.string("Right Sidebar"),
        ]
        for (itemID, expectedLabel) in expectedLabels {
            let item = try #require(toolbar.items.first { $0.itemIdentifier.rawValue == itemID })
            #expect(item.label == expectedLabel, "\(itemID) 文字标签应为 \(expectedLabel)，实测 \(item.label)")
            let probe = switch itemID {
            case "left-tools": "toolbar-left-tools-capsule"
            case "right-tools": "toolbar-right-tools-capsule"
            default: "toolbar-" + itemID
            }
            let control = try measureControl(itemID, probeID: probe)
            let container = try measureContainer(itemID)
            if let itemView = item.view, let platter = M33aInspection.enclosingPlatter(for: itemView) {
                let platterRect = frameInWindow(platter)
                #expect(abs(platterRect.midX - control.midX) <= 1.0, "\(itemID) 按钮必须相对原生 NSToolbarPlatterView 居中")
                // 与 ToolbarSpacer 相邻的 NSToolbarItemViewer 会按系统规则裁剪单侧 4 pt 间距（中线偏移 2 pt），其余对称 <= 1 pt。
                #expect(abs(container.midX - control.midX) <= 2.5, "\(itemID) 容器偏移超出系统间距范围：\(abs(container.midX - control.midX))")
            } else {
                #expect(abs(container.midX - control.midX) <= 1.0)
            }
        }
        try checkFullToolbar()
        try checkSeamMargins(leftWidth: 360, rightWidth: 360)
        application.applyShowToolbarLabels(false)

        await workspace.releaseDocuments()
        await context.close()

        // 3. 单文件窗原生 toolbar 按钮高度同为 36 pt、无高度错位
        let standaloneURL = temp.appendingPathComponent("standalone-topbar.md")
        try "# Standalone\n\n## Section\n\nBody.\n".write(to: standaloneURL, atomically: true, encoding: .utf8)
        let standaloneApp = ApplicationWorkspace()
        standaloneApp.core = core
        _ = await standaloneApp.openExternalURLs([standaloneURL], presentAlerts: false)
        let standaloneController = try #require(standaloneApp.standaloneRecords.first)
        let standaloneWindowController = try #require(standaloneApp.standaloneWindowControllers[standaloneController.id])
        let standaloneWindow = try #require(standaloneWindowController.window)
        standaloneWindow.setFrame(NSRect(x: 100, y: 100, width: 960, height: 640), display: true)
        standaloneWindowController.show()
        defer { standaloneWindowController.close() }
        try await Task.sleep(for: .milliseconds(260))
        standaloneWindow.layoutIfNeeded()

        let standaloneToolbar = try #require(standaloneWindow.toolbar)
        let standaloneVisible = standaloneToolbar.visibleItems ?? []
        var standaloneMidYs: [CGFloat] = []
        for id in ["standalone-open-folder", "standalone-source-mode", "standalone-toggle-view", "standalone-toggle-outline"] {
            if let view = standaloneVisible.first(where: { $0.itemIdentifier.rawValue == id })?.view {
                let rect = view.convert(view.bounds, to: nil)
                #expect(abs(rect.height - 36) <= 1.0, "单文件窗 \(id) 高度应对齐 36 pt，实测 \(rect.height)")
                standaloneMidYs.append(rect.midY)
            }
        }
        #expect(standaloneMidYs.count == 4)
        if let maxY = standaloneMidYs.max(), let minY = standaloneMidYs.min() {
            #expect(maxY - minY <= 1.0, "单文件窗左右顶栏控件垂直中线必须对齐，实测偏差 \(maxY - minY)")
        }
        await standaloneApp.closeStandaloneAfterPromotion(standaloneController)
    }
}
