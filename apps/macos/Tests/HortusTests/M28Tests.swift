import AppKit
import Foundation
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M28Tests {
    // MARK: - A1: 暗色纯黑 1 pt 栏间细缝与贴边贯通侧栏

    @Test func darkChromeHairlineIsCalmNearBlackSeamAndLightRemainsDelicate() throws {
        let darkSeam = try #require(
            ChromePalette.nsChromeHairline(dark: true, increasedContrast: false)
                .usingColorSpace(.sRGB)
        )
        #expect(darkSeam.redComponent < 0.08)
        #expect(darkSeam.greenComponent < 0.08)
        #expect(darkSeam.blueComponent < 0.08)
        #expect(darkSeam.alphaComponent >= 0.85)
        #expect(ChromeMetrics.paneSeamWidth(dark: true, increasedContrast: false) == 1.0)
        #expect(ChromeMetrics.paneSeamWidth(dark: false, increasedContrast: false) == 0.5)
        #expect(ChromeMetrics.paneSeamWidth(dark: false, increasedContrast: true) == 1.0)

        let darkHC = try #require(
            ChromePalette.nsChromeHairline(dark: true, increasedContrast: true)
                .usingColorSpace(.sRGB)
        )
        #expect(darkHC.alphaComponent > darkSeam.alphaComponent)
        #expect(darkHC.redComponent > darkSeam.redComponent)

        let lightSeam = try #require(
            ChromePalette.nsChromeHairline(dark: false, increasedContrast: false)
                .usingColorSpace(.sRGB)
        )
        let lightHC = try #require(
            ChromePalette.nsChromeHairline(dark: false, increasedContrast: true)
                .usingColorSpace(.sRGB)
        )
        #expect(lightSeam.alphaComponent <= 0.14)
        #expect(lightHC.alphaComponent > lightSeam.alphaComponent)
    }

    // MARK: - A2: 主组顶栏压平 + 左右纯图标切换胶囊几何防重叠

    @Test func sidebarGroupsLeaveSwitchingToTheToolbar() throws {
        let source = try String(contentsOf: URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus/RegionView.swift"), encoding: .utf8)
        #expect(source.contains("struct GroupView: View"))
        #expect(!source.contains("showsHeaderTabStrip"))
        #expect(!source.contains("showsHeaderDivider"))
    }

    @Test func currentToolbarBudgetsKeepSideToolsAndTabsInsideTheirRegions() {
        let leftTools: [ToolID] = [.tool(.files), .tool(.search), .tool(.tags)]
        let rightTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]
        for windowWidth: CGFloat in [900, 1080, 1280, 1440] {
            for leftWidth: CGFloat in [180, 215, 260, 360] {
                for rightWidth: CGFloat in [180, 245, 250, 360] {
                    let leftBudget = ToolbarToolSwitcherLayout.availableWidth(for: .left, sidebarWidth: leftWidth)
                    let rightBudget = ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: rightWidth)
                    let left = ToolbarToolSwitcherLayout.resolve(availableWidth: leftBudget, tools: leftTools, selected: .tool(.files))
                    let right = ToolbarToolSwitcherLayout.resolve(availableWidth: rightBudget, tools: rightTools, selected: .tool(.agent))
                    #expect(left.requiredWidth <= leftBudget + 0.01)
                    #expect(right.requiredWidth <= rightBudget + 0.01)
                    #expect(left.visibleTools.contains(.tool(.files)))
                    #expect(right.visibleTools.contains(.tool(.agent)))

                    // NSSplitView 限制两侧最大宽度，正文至少保留 260 pt。
                    let centerBudget = max(VaultSplitViewController.minimumDetailWidth, windowWidth - leftWidth - rightWidth) - 140
                    let tabs = TopbarTabsLayout.visibleTabs(
                        paths: (1...12).map { "note-\($0).md" },
                        selected: "note-7.md",
                        availableWidth: centerBudget
                    )
                    #expect(tabs.visiblePaths.contains("note-7.md"))
                    #expect(tabs.tabWidth >= 56)
                    let occupied = (tabs.tabWidth + 2) * CGFloat(tabs.visiblePaths.count) + 4
                        + (tabs.showsOverflow ? 32 : 0)
                    #expect(occupied <= centerBudget + 0.01)
                    #expect(tabs.visiblePaths.count + tabs.overflowPaths.count == 12)
                }
            }
        }
    }

    // MARK: - A3: Finder 同款下方文字标签设置项、取消不生效、保存持久化与多窗热同步

    @Test func toolbarLabelsSettingDefaultsOffAppliesOnlyOnSaveAndSyncsAllWindows() async throws {
        _ = NSApplication.shared
        let suiteName = "app.hortus.tests.m28.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m28-settings-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace(userDefaults: defaults)
        await application.bootstrapCoreIfNeeded(core: core)

        // 1. 默认关闭（false，纯图标态）
        #expect(!application.showToolbarLabels)
        #expect(!defaults.bool(forKey: ApplicationWorkspace.showToolbarLabelsDefaultsKey))

        // 挂载两个带 NSToolbar 的窗口，验证初始 .iconOnly 与多窗热同步
        func makeToolbarWindow() -> NSWindow {
            let window = NSWindow(
                contentRect: NSRect(x: 80, y: 80, width: 1000, height: 640),
                styleMask: [.titled, .closable, .resizable],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            let toolbar = NSToolbar(identifier: "m28-test-\(UUID().uuidString)")
            toolbar.displayMode = .iconOnly
            let delegate = StaticToolbarDelegate(ids: [
                "left-panel", "left-tools", "source-mode",
                "read-edit-toggle", "right-tools", "right-panel",
            ])
            objc_setAssociatedObject(toolbar, "delegate", delegate, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            toolbar.delegate = delegate
            window.toolbar = toolbar
            return window
        }

        let secondRecord = WindowRecord(layout: Layout())
        application.records.append(secondRecord)
        let window1 = makeToolbarWindow()
        let window2 = makeToolbarWindow()
        defer {
            window1.close()
            window2.close()
        }
        application.initial.window = window1
        secondRecord.window = window2
        application.syncAllWindowToolbars()

        #expect(window1.toolbar?.displayMode == .iconOnly)
        #expect(window2.toolbar?.displayMode == .iconOnly)

        // 2. 设置模型读取默认值；勾选但点「取消」（不调 save）绝不生效也不写 UserDefaults
        let model = SettingsModel(application: application)
        await model.load()
        #expect(!model.showToolbarLabels)
        model.showToolbarLabels = true
        #expect(!application.showToolbarLabels)
        #expect(!defaults.bool(forKey: ApplicationWorkspace.showToolbarLabelsDefaultsKey))
        #expect(window1.toolbar?.displayMode == .iconOnly)
        #expect(window2.toolbar?.displayMode == .iconOnly)

        // 3. 保存成功后立即持久化并同步全部打开窗口为 .iconAndLabel，且自定义项具备本地化标签
        let saved = await model.save()
        #expect(saved)
        #expect(application.showToolbarLabels)
        #expect(defaults.bool(forKey: ApplicationWorkspace.showToolbarLabelsDefaultsKey))
        #expect(window1.toolbar?.displayMode == .iconAndLabel)
        #expect(window2.toolbar?.displayMode == .iconAndLabel)
        let leftToolsItem = try #require(
            window1.toolbar?.items.first { $0.itemIdentifier.rawValue == "left-tools" }
        )
        #expect(leftToolsItem.label == L10n.string("Tools"))
        let rightToolsItem = try #require(
            window1.toolbar?.items.first { $0.itemIdentifier.rawValue == "right-tools" }
        )
        #expect(rightToolsItem.label == L10n.string("Tools"))
        let sourceModeItem = try #require(
            window1.toolbar?.items.first { $0.itemIdentifier.rawValue == "source-mode" }
        )
        #expect(sourceModeItem.label == L10n.string("Source"))

        // 4. 新建 ApplicationWorkspace 实例从同一 UserDefaults 恢复为 true，再关闭保存后回退 .iconOnly
        let relaunched = ApplicationWorkspace(userDefaults: defaults)
        #expect(relaunched.showToolbarLabels)

        model.showToolbarLabels = false
        #expect(await model.save())
        #expect(!application.showToolbarLabels)
        #expect(window1.toolbar?.displayMode == .iconOnly)
        #expect(window2.toolbar?.displayMode == .iconOnly)
    }

    // MARK: - A4: 顶栏安全区自动内边距与柔边穿透滚动坐标一致性

    @Test func diagramScrollViewAndTextViewRespectTopContentInsetForRestingAndScrolledStates() {
        _ = NSApplication.shared
        let scroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 640, height: 500))
        scroll.hasVerticalScroller = true
        let view = DiagramTextView(diagramLayout: true)
        view.frame = NSRect(x: 0, y: 0, width: 640, height: 1800)
        view.textContainerInset = NSSize(width: 30, height: 24)
        scroll.documentView = view
        scroll.tile()

        // 模拟顶栏高度从 0 -> 52 pt（图标态）-> 68 pt（文字标签态）
        scroll.automaticallyAdjustsContentInsets = false
        scroll.contentInsets = NSEdgeInsets(top: 52, left: 0, bottom: 0, right: 0)
        scroll.tile()
        #expect(view.scrollTopInset == 52)
        #expect(view.minScrollY == -52)
        #expect(abs(scroll.contentView.bounds.origin.y - (-52)) <= 0.5, "静止位于文首时自动对齐 -topInset，首行不被顶栏遮挡")
        #expect(abs(view.effectiveVisibleRect.minY) <= 0.5)
        #expect(abs(view.effectiveVisibleRect.height - (500 - 52)) <= 0.5)

        // 切换到文字标签态（68 pt）且仍位于文首：自动下移保护首行
        scroll.contentInsets = NSEdgeInsets(top: 68, left: 0, bottom: 0, right: 0)
        scroll.tile()
        #expect(abs(scroll.contentView.bounds.origin.y - (-68)) <= 0.5)

        // 向下滚动 240 pt 后正文滚入顶栏背后；此时切换顶栏高度不破坏用户滚动位置
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 172))
        scroll.reflectScrolledClipView(scroll.contentView)
        #expect(abs(view.effectiveVisibleRect.minY - 240) <= 0.5)
        let offset = view.viewportOffsetForRect(CGRect(x: 30, y: 340, width: 200, height: 22))
        #expect(offset == 100)

        scroll.contentInsets = NSEdgeInsets(top: 52, left: 0, bottom: 0, right: 0)
        scroll.tile()
        #expect(abs(view.effectiveVisibleRect.minY - 240) <= 0.5, "非文首滚动位置在顶栏高度变化时应保持可见内容起点不变")
        #expect(scroll.contentView.bounds.origin.y > 0, "非文首滚动位置不应在顶栏高度变化时被重置到顶部")
    }

    // MARK: - A5: 左侧文件树 Apple 邮件同款视觉语法（中性半透选中、强调蓝图标、尾部省略与右侧安全留白）

    @Test func fileTreeUsesAppleMailNeutralSelectionAccentIconsAndTrailingTruncation() throws {
        _ = NSApplication.shared

        // 1. 浅/深色选中胶囊为中性半透灰（低饱和度非亮蓝块），增强对比度加深并配清晰描边
        for dark in [false, true] {
            let fill = try #require(
                ChromePalette.nsRowSelectionFill(dark: dark, increasedContrast: false)
                    .usingColorSpace(.sRGB)
            )
            let spread = max(fill.redComponent, fill.greenComponent, fill.blueComponent)
                - min(fill.redComponent, fill.greenComponent, fill.blueComponent)
            #expect(spread <= 0.12, "文件树选中胶囊应为中性半透灰而非高饱和蓝块 (dark=\(dark))")
            if dark {
                #expect(abs(fill.alphaComponent - 0.125) < 0.02)
            } else {
                #expect(abs(fill.alphaComponent - 0.085) < 0.02)
            }
        }

        // 2. 单元格配置：尾部省略截断、右侧安全留白 >= 10 pt、系统强调蓝图标、高可读主色文字
        let workspace = Workspace()
        let coordinator = FileTree.Coordinator(workspace: workspace)
        let outline = DrawingOutlineView()
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.dataSource = coordinator
        outline.delegate = coordinator
        let longName = "Very-Long-Note-Title-That-Must-Truncate-Gracefully-Without-Clipping-Edge.md"
        workspace.entries = [
            "guides": TreeEntry(path: "guides", parent: "", name: "guides", directory: true),
            longName: TreeEntry(path: longName, parent: "", name: longName, directory: false),
        ]
        coordinator.update(outline, version: 1, selected: longName, root: "/demo")
        let folderNode = try #require(coordinator.nodes["guides"])
        let fileNode = try #require(coordinator.nodes[longName])

        let folderCell = try #require(coordinator.outlineView(outline, viewFor: column, item: folderNode) as? NSTableCellView)
        let fileCell = try #require(coordinator.outlineView(outline, viewFor: column, item: fileNode) as? NSTableCellView)

        let textField = try #require(fileCell.textField)
        #expect(textField.lineBreakMode == .byTruncatingTail)
        #expect(textField.textColor == .labelColor)
        #expect(textField.contentCompressionResistancePriority(for: .horizontal) == .defaultLow)
        #expect(fileCell.imageView?.contentTintColor == (outline.selectedRow == outline.row(forItem: fileNode) && outline.selectedRow >= 0 ? .labelColor : .secondaryLabelColor))
        #expect(folderCell.imageView?.contentTintColor == .controlAccentColor)

        let trailingConstraint = fileCell.constraints.first { constraint in
            (constraint.firstItem === textField && constraint.firstAttribute == .trailing)
                || (constraint.secondItem === textField && constraint.secondAttribute == .trailing)
        }
        let trailingMargin = try #require(trailingConstraint.map { abs($0.constant) })
        #expect(trailingMargin >= 10, "长文件名右侧安全留白必须 >= 10 pt，实测 \(trailingMargin)")
    }

    // MARK: - A6: 损坏 layout.toml / session.toml 与未来面板布局的启动非致命降级

    @Test func corruptLayoutTomlFallsBackWithoutBlockingBootstrapOpeningOrOverwritingDisk() async throws {
        _ = NSApplication.shared
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m28-corrupt-layout-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try "# Welcome\n".write(to: vaultDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)

        let corruptLayout = "[[[ broken layout toml === !!!\n"
        let layoutFile = configDir.appendingPathComponent("layout.toml")
        try corruptLayout.write(to: layoutFile, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.start(arguments: ["--empty"], core: core)

        #expect(application.coreBootstrapped)
        #expect(application.ready)
        #expect(application.layoutLoadDegraded)
        #expect(application.initial.workspace.error == nil)
        #expect(Set(application.initial.layout.staticTools) == Set(StaticTool.allCases))
        #expect(try String(contentsOf: layoutFile, encoding: .utf8) == corruptLayout)

        // 用户仍可正常打开任意文件夹，且未改布局前磁盘原 layout.toml 保持不动
        let opened = await application.openFolderReturningRecord(vaultDir.path, source: application.initial.workspace)
        #expect(opened != nil)
        #expect(opened?.workspace.root != nil)
        try await Task.sleep(for: .milliseconds(350))
        #expect(try String(contentsOf: layoutFile, encoding: .utf8) == corruptLayout)

        await withCheckedContinuation { continuation in
            application.beginShutdownCleanup { continuation.resume() }
        }
        #expect(try String(contentsOf: layoutFile, encoding: .utf8) == corruptLayout)
    }

    @Test func corruptSessionTomlFallsBackWithoutBlockingBootstrapOpeningOrOverwritingDisk() async throws {
        _ = NSApplication.shared
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m28-corrupt-session-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = temp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try "# Demo\n".write(to: vaultDir.appendingPathComponent("Note.md"), atomically: true, encoding: .utf8)

        let corruptSession = "last_vault = [unterminated\n[[windows]]\nbad = ???\n"
        let sessionFile = cacheDir.appendingPathComponent("session.toml")
        try corruptSession.write(to: sessionFile, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.start(arguments: [], core: core)

        #expect(application.coreBootstrapped)
        #expect(application.ready)
        #expect(application.sessionLoadDegraded)
        #expect(application.initial.workspace.error == nil)

        // 等待超过防抖窗口，确认启动降级不会自动覆写损坏的 session.toml
        try await Task.sleep(for: .milliseconds(350))
        #expect(try String(contentsOf: sessionFile, encoding: .utf8) == corruptSession)

        // 无用户改动直接退出也不覆写
        await withCheckedContinuation { continuation in
            application.beginShutdownCleanup { continuation.resume() }
        }
        #expect(try String(contentsOf: sessionFile, encoding: .utf8) == corruptSession)

        // 另一实例启动后用户主动打开文件夹，功能完全畅通
        let secondApp = ApplicationWorkspace()
        await secondApp.start(arguments: [], core: core)
        #expect(secondApp.coreBootstrapped)
        let opened = await secondApp.openFolderReturningRecord(vaultDir.path, source: secondApp.initial.workspace)
        #expect(opened?.workspace.root != nil)
        await withCheckedContinuation { continuation in
            secondApp.beginShutdownCleanup { continuation.resume() }
        }
    }

    @Test func futurePanelLayoutLoadsCleanlyIntoMacOSWithoutRewritingDisk() async throws {
        _ = NSApplication.shared
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m28-future-layout-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)

        let futureLayout = """
        [regions.left]
        size = 720.0
        [[regions.left.groups]]
        id = "legacy-non-uuid"
        tabs = ["future_canvas", "files", "search", "tags"]
        selected = "future_canvas"

        [regions.right]
        size = 290.0
        [[regions.right.groups]]
        id = ""
        tabs = ["outline", "agent", "future_graph"]
        selected = "agent"
        """
        let layoutFile = configDir.appendingPathComponent("layout.toml")
        try futureLayout.write(to: layoutFile, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.bootstrapCoreIfNeeded(core: core)

        #expect(application.coreBootstrapped)
        #expect(!application.layoutLoadDegraded)
        #expect(application.initial.layout.size[.left] == 480)
        #expect(application.initial.layout.size[.right] == 290)
        #expect(application.initial.layout.availableGroups(in: .left).first?.selected == .tool(.files))
        #expect(application.initial.layout.availableGroups(in: .right).first?.selected == .tool(.agent))
        #expect(try String(contentsOf: layoutFile, encoding: .utf8) == futureLayout)
    }

    // MARK: - M28 v2 A1: 方案 A 三档宽度预算引擎严守左右竖缝（180–480 pt × 3–5 工具）

    @Test func planAToolbarSwitcherThreeTierBudgetStaysStrictlyInsideSeamsAcrossAllWidths() {
        let leftTools: [ToolID] = [.tool(.files), .tool(.search), .tool(.tags)]
        let terminalID = UUID()
        let rightThreeTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.agent)]
        let rightFourTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]
        let rightFiveTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent), .terminal(terminalID)]

        let widths: [CGFloat] = [180, 195, 208, 215, 230, 245, 260, 290, 310, 350, 480]

        // 1. 左侧栏：任意合法宽度（180–480 pt）均至少留 8 pt 安全余量不碰左竖缝
        for width in widths {
            let budget = ToolbarToolSwitcherLayout.availableWidth(for: .left, sidebarWidth: width)
            for selected in leftTools {
                let resolved = ToolbarToolSwitcherLayout.resolve(availableWidth: budget, tools: leftTools, selected: selected)
                #expect(
                    ToolbarToolSwitcherLayout.defaultLeftFixedChromeWidth + resolved.requiredWidth
                        <= width - ToolbarToolSwitcherLayout.seamSafetyMargin + 0.001,
                    "左栏 width=\(width) 必须严守左竖缝并留 >= 8 pt 安全余量，实测 required=\(resolved.requiredWidth), budget=\(budget)"
                )
                #expect(resolved.selectedTool == selected)
                #expect(resolved.visibleTools.contains(selected), "左栏 width=\(width) 当前选中工具必须始终可见")
                #expect(Set(resolved.visibleTools + resolved.overflowTools) == Set(leftTools))
                #expect(resolved.visibleTools.count + resolved.overflowTools.count == leftTools.count)
            }
        }

        // 左栏三档具体代表宽度断言
        let left180 = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .left, sidebarWidth: 180),
            tools: leftTools,
            selected: .tool(.files)
        )
        #expect(left180.mode == .compactPicker)

        let left215 = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .left, sidebarWidth: 215),
            tools: leftTools,
            selected: .tool(.tags)
        )
        #expect(left215.mode == .overflow)
        #expect(left215.visibleTools.contains(.tool(.tags)))
        #expect(!left215.overflowTools.isEmpty)

        let left310 = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .left, sidebarWidth: 310),
            tools: leftTools,
            selected: .tool(.files)
        )
        #expect(left310.mode == .full)
        #expect(left310.visibleTools == leftTools)
        #expect(left310.overflowTools.isEmpty)

        // 2. 右侧栏：3 / 4 / 5 工具组合在所有合法宽度下均严守右竖缝 >= 8 pt
        for toolSet in [rightThreeTools, rightFourTools, rightFiveTools] {
            for width in widths {
                let budget = ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: width)
                for selected in toolSet {
                    let resolved = ToolbarToolSwitcherLayout.resolve(availableWidth: budget, tools: toolSet, selected: selected)
                    #expect(
                        ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth + resolved.requiredWidth
                            <= width - ToolbarToolSwitcherLayout.seamSafetyMargin + 0.001,
                        "右栏 width=\(width) tools=\(toolSet.count) 必须严守右竖缝并留 >= 8 pt 安全余量"
                    )
                    #expect(resolved.visibleTools.contains(selected), "右栏溢出时当前选中工具必须永不被藏进省略号")
                    #expect(Set(resolved.visibleTools + resolved.overflowTools) == Set(toolSet))
                    #expect(resolved.visibleTools.count + resolved.overflowTools.count == toolSet.count)
                }
            }
        }

        // 右栏 5 工具典型窄栏 215 pt（移除底栏钮释放 36 pt 空间后，215 pt 触发中窄溢出态且必含 Agent）与宽栏 350 pt -> 完整平铺 + '+'
        let right215 = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: 215),
            tools: rightFiveTools,
            selected: .tool(.agent)
        )
        #expect(right215.mode == .overflow)
        #expect(right215.visibleTools.contains(.tool(.agent)))
        #expect(right215.visibleTools.count >= 1)
        #expect(!right215.overflowTools.isEmpty)

        let right350 = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: 350),
            tools: rightFiveTools,
            selected: .tool(.agent)
        )
        #expect(right350.mode == .full)
        #expect(right350.visibleTools == rightFiveTools)
        #expect(right350.overflowTools.isEmpty)

        // 极窄右栏预算（如开启文字标签后剩余预算 < 59 pt）同样安全退为紧凑下拉胶囊
        let rightUltraNarrow = ToolbarToolSwitcherLayout.resolve(
            availableWidth: 46,
            tools: rightFiveTools,
            selected: .terminal(terminalID)
        )
        #expect(rightUltraNarrow.mode == .compactPicker)
        #expect(rightUltraNarrow.visibleTools == [.terminal(terminalID)])
        #expect(rightUltraNarrow.requiredWidth <= 46)
    }

    // MARK: - M28 v2 A2: 侧栏收放零滞后、窄左栏零假占位与空标签页可用

    @Test func toolbarAndTabBudgetsRecomputeAfterSidebarCollapseAndSupportEmptyWindows() async throws {
        _ = NSApplication.shared

        // 1. 侧栏收窄或收起后重新计算宽度预算，当前工具保持可见
        let wide = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: 360),
            tools: [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)], selected: .tool(.agent)
        )
        let collapsed = ToolbarToolSwitcherLayout.resolve(
            availableWidth: ToolbarToolSwitcherLayout.availableWidth(for: .right, sidebarWidth: 180),
            tools: [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)], selected: .tool(.agent)
        )
        #expect(wide.mode == .full)
        #expect(collapsed.requiredWidth <= collapsed.budget)
        #expect(collapsed.visibleTools.contains(.tool(.agent)))

        let paths = (1...12).map { "note-\($0).md" }
        let narrowTabs = TopbarTabsLayout.visibleTabs(paths: paths, selected: "note-6.md", availableWidth: 260)
        let wideTabs = TopbarTabsLayout.visibleTabs(paths: paths, selected: "note-6.md", availableWidth: 1200)
        #expect(narrowTabs.showsOverflow)
        #expect(narrowTabs.visiblePaths.contains("note-6.md"))
        #expect(!wideTabs.showsOverflow)
        #expect(wideTabs.visiblePaths == paths)

        // 3. 空标签页（欢迎页）仍能创建真实 ShellView 窗口
        let suiteName = "app.hortus.tests.m28v2.empty.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let application = ApplicationWorkspace(userDefaults: defaults)
        let record = application.initial
        #expect(record.workspace.tabs.isEmpty)

        let window = try #require(application.vaultController(for: record).window)
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(
            window, origin: NSPoint(x: 100, y: 100), size: NSSize(width: 1280, height: 720)
        )
        defer { window.close() }

        func settle(_ ms: Int = 220) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
        }

        try await settle(260)
        let toolbar = try #require(window.toolbar)
        #expect(toolbar.displayMode == .iconOnly)
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "editor-tabs" })

        // 默认 304 pt 侧栏：左右工具区均可见且全部可见项严守 >= 8 pt 竖缝余量
        // （macOS 27.0.1 容器内边距 +8 pt 下 left-add 需 306 pt，304 pt 时主动收起不越缝）。
        #expect(record.layout.size[.left] == Layout.defaultSidebarWidth)
        let defaultMetrics = M33aInspection.measure(window, layout: record.layout)
        let defaultItems = try #require(defaultMetrics["items"] as? [String: [String: Any]])
        #expect(defaultItems["left-tools"] != nil)
        #expect(defaultItems["right-tools"] != nil)
        let defaultLeftWidth = try #require(defaultMetrics["left_width"] as? CGFloat)
        let defaultRightWidth = try #require(defaultMetrics["right_width"] as? CGFloat)
        for (id, entry) in defaultItems {
            let control = try #require(entry["control"] as? [String: CGFloat])
            let container = try #require(entry["container"] as? [String: CGFloat])
            let ctrlMinX = try #require(control["x"])
            let ctrlWidth = try #require(control["width"])
            let contMinX = try #require(container["x"])
            let contWidth = try #require(container["width"])
            if id.hasPrefix("left-") {
                let containerMargin: CGFloat = id == "left-panel" ? 4.0 : 8.0
                #expect(ctrlMinX + ctrlWidth <= defaultLeftWidth - 8.0, "默认 304 pt 左栏 \(id) 控件越界：\(ctrlMinX + ctrlWidth) > \(defaultLeftWidth - 8.0)")
                #expect(contMinX + contWidth <= defaultLeftWidth - containerMargin, "默认 304 pt 左栏 \(id) 容器越界：\(contMinX + contWidth) > \(defaultLeftWidth - containerMargin)")
            } else if id.hasPrefix("right-") {
                let containerMargin: CGFloat = id == "right-panel" ? 4.0 : 8.0
                #expect(ctrlMinX >= window.frame.width - defaultRightWidth + 8.0, "默认 304 pt 右栏 \(id) 控件越界：\(ctrlMinX) < \(window.frame.width - defaultRightWidth + 8.0)")
                #expect(contMinX >= window.frame.width - defaultRightWidth + containerMargin, "默认 304 pt 右栏 \(id) 容器越界：\(contMinX) < \(window.frame.width - defaultRightWidth + containerMargin)")
            }
        }

        // 左栏调至 310 pt（macOS 27.0.1 +8 pt 容器内边距下 298 <= 310 - 8 = 302 可完整容纳 left-add）
        record.layout.size[.left] = 310
        try await settle(220)
        let expandedIDs = toolbar.items.map(\.itemIdentifier)
        #expect(expandedIDs == [
            ShellToolbarController.ItemID.leftTools,
            ShellToolbarController.ItemID.leftAdd,
            .flexibleSpace,
            ShellToolbarController.ItemID.leftPanel,
            .sidebarTrackingSeparator,
            .flexibleSpace,
            .flexibleSpace,
            .inspectorTrackingSeparator,
            ShellToolbarController.ItemID.rightPanel,
            .flexibleSpace,
            ShellToolbarController.ItemID.rightAdd,
            ShellToolbarController.ItemID.rightTools,
        ])
        let switcherIDs = toolbar.items.map(\.itemIdentifier.rawValue).filter {
            $0.hasSuffix("-tools") || $0.hasSuffix("-add")
        }
        #expect(switcherIDs == ["left-tools", "left-add", "right-add", "right-tools"])

        // 空标签页开启下方文字标签 -> 立即切换 .iconAndLabel
        application.applyShowToolbarLabels(true)
        try await settle(200)
        #expect(toolbar.displayMode == .iconAndLabel)

        // 空标签页收起并重新展开左右侧栏 -> 收起态无多余弹性占位，展开后文字标签与顺序 100% 恢复，且工具栏无残留焦点蓝框
        record.layout.visible[.left] = false
        record.layout.visible[.right] = false
        try await settle(180)
        let collapsedIDs = toolbar.items.map(\.itemIdentifier)
        #expect(collapsedIDs == [
            ShellToolbarController.ItemID.leftPanel,
            .sidebarTrackingSeparator,
            .flexibleSpace,
            .flexibleSpace,
            .inspectorTrackingSeparator,
            ShellToolbarController.ItemID.rightPanel,
        ])
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "left-tools" })
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "right-tools" })

        record.layout.visible[.left] = true
        record.layout.visible[.right] = true
        try await settle(220)
        let restoredLeft = try #require(toolbar.items.first { $0.itemIdentifier.rawValue == "left-tools" })
        let restoredRight = try #require(toolbar.items.first { $0.itemIdentifier.rawValue == "right-tools" })
        let restoredLeftSep = try #require(toolbar.items.firstIndex { $0.itemIdentifier == .sidebarTrackingSeparator })
        let restoredLeftPanel = try #require(toolbar.items.firstIndex { $0.itemIdentifier == ShellToolbarController.ItemID.leftPanel })
        let restoredRightSep = try #require(toolbar.items.firstIndex { $0.itemIdentifier == .inspectorTrackingSeparator })
        let restoredRightPanel = try #require(toolbar.items.firstIndex { $0.itemIdentifier == ShellToolbarController.ItemID.rightPanel })
        #expect(restoredLeftPanel == restoredLeftSep - 1)
        #expect(restoredRightPanel == restoredRightSep + 1)
        #expect(toolbar.displayMode == .iconAndLabel)
        #expect(restoredLeft.label == L10n.string("Tools"))
        #expect(restoredRight.label == L10n.string("Tools"))
        let focusInToolbar = (window.firstResponder as? NSView).map { view in
            toolbar.items.contains { item in item.view.map { view.isDescendant(of: $0) } ?? false }
        } ?? false
        #expect(!focusInToolbar, "空标签页收放侧栏后左上角不得残留焦点蓝框")
    }

    // MARK: - M28 v2 A3: 顶栏工具原生右键菜单（不被系统工具栏劫持）与关闭最后一个工具自动收起侧栏

    @Test func toolbarToolNativeRightClickMenuMovesSplitsAndClosesIncludingLastTool() throws {
        _ = NSApplication.shared
        let application = ApplicationWorkspace()
        let layout = application.initial.layout
        let workspace = application.initial.workspace
        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m28v2-core-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let config = temp.appendingPathComponent("config", isDirectory: true)
        let cache = temp.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: config, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        let core = try WorkspaceCore.inDirectories(config: config.path, cache: cache.path)
        workspace.configure(application: application, core: core, layout: layout)

        let targetTool: ToolID = .tool(.tags)
        #expect(layout.region(containing: targetTool) == .left)

        let bridgeView = ToolbarToolContextMenuView(
            tool: targetTool,
            title: StaticTool.tags.title,
            layout: layout,
            workspace: workspace,
            application: application
        )
        bridgeView.frame = NSRect(x: 0, y: 0, width: 26, height: 26)
        // 普通非右键状态下 hitTest 透传给 SwiftUI 按钮
        #expect(bridgeView.hitTest(NSPoint(x: 13, y: 13)) == nil)

        let menu = bridgeView.buildContextMenu()
        #expect(menu.items.first?.isSectionHeader == true)
        #expect(menu.items.allSatisfy { $0.submenu == nil })
        #expect(menu.items.contains { $0.title == L10n.string("Split") })
        #expect(menu.items.last?.title == L10n.string("Close %@", StaticTool.tags.title))

        func invoke(_ title: String, in menu: NSMenu) throws {
            let index = try #require(menu.items.firstIndex { $0.title == title })
            menu.performActionForItem(at: index)
        }

        try invoke(L10n.string("Move to Right Sidebar"), in: menu)
        #expect(layout.region(containing: targetTool) == .right)
        #expect(layout.availableGroups(in: .right).count == 1)
        try invoke(L10n.string("Move to Left Sidebar"), in: bridgeView.buildContextMenu())
        #expect(layout.region(containing: targetTool) == .left)
        #expect(layout.availableGroups(in: .left).count == 1)

        try invoke(L10n.string("Close %@", StaticTool.tags.title), in: bridgeView.buildContextMenu())
        #expect(layout.locateTool(targetTool) == nil)

        for remaining in layout.availableGroups(in: .left).flatMap(\.tabs) {
            let title = ToolDisplayInfo.title(for: remaining, workspace: workspace)
            let itemView = ToolbarToolContextMenuView(
                tool: remaining, title: title, layout: layout, workspace: workspace, application: application
            )
            try invoke(L10n.string("Close %@", title), in: itemView.buildContextMenu())
        }
        #expect(!layout.isShown(.left))
        #expect(layout.availableGroups(in: .left).isEmpty)

        workspace.toggleRegion(.left)
        #expect(layout.isShown(.left))
        #expect(!layout.availableGroups(in: .left).isEmpty)
    }

    // MARK: - M28 v2 A4: 原生分栏、无硬横线与轻量终端内边距

    @Test func sidebarUsesUnifiedMaterialNoTabDividerAndLightTerminalPadding() throws {
        _ = NSApplication.shared

        let layout = Layout()
        let controller = VaultSplitViewController(
            left: AnyView(Color.clear), detail: AnyView(Color.clear), right: AnyView(Color.clear), layout: layout
        )
        #expect(controller.splitViewItems.count == 3)
        #expect(controller.splitViewItems[0].behavior == .sidebar)
        #expect(controller.splitViewItems[2].behavior == .inspector)

        // 3. GroupView 去硬横线 + TerminalPanel 收敛极轻内边距
        let groupSource = try String(contentsOf: URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus/RegionView.swift"), encoding: .utf8)
        let bodyStart = try #require(groupSource.range(of: "private var groupBody: some View"))
        let bodyEnd = try #require(groupSource.range(of: "private var usesCompactTitle: Bool"))
        let body = groupSource[bodyStart.upperBound..<bodyEnd.lowerBound]
        #expect(body.contains("PanelContent(tool: group.selected"))
        #expect(!body.contains("Divider()"))
        #expect(TerminalPanel.horizontalPadding == 10)
        #expect(TerminalPanel.bottomPadding == 6)
        #expect(TerminalPanel.topPaddingBelowTabBar <= 4)
    }
}

private final class StaticToolbarDelegate: NSObject, NSToolbarDelegate {
    let identifiers: [NSToolbarItem.Identifier]

    init(ids: [String]) {
        identifiers = ids.map { NSToolbarItem.Identifier($0) }
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        identifiers
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        identifiers
    }

    func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: itemIdentifier)
        item.view = NSButton(title: "", target: nil, action: nil)
        return item
    }
}
