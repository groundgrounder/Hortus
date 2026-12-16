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

    @Test func primarySidebarGroupsFlattenTabStripWhileSecondaryAndBottomRetainIt() {
        #expect(!GroupView.showsHeaderTabStrip(region: .left, isPrimaryGroup: true))
        #expect(!GroupView.showsHeaderTabStrip(region: .right, isPrimaryGroup: true))
        #expect(GroupView.showsHeaderTabStrip(region: .left, isPrimaryGroup: false))
        #expect(GroupView.showsHeaderTabStrip(region: .right, isPrimaryGroup: false))
        #expect(GroupView.showsHeaderTabStrip(region: .bottom, isPrimaryGroup: true))
        #expect(GroupView.showsHeaderTabStrip(region: .bottom, isPrimaryGroup: false))
    }

    @Test func toolbarGeometryHandlesLeftRightToolSwitchersAndLabelModeWithoutOverlap() throws {
        let withRightSwitcher = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [
                ("right-tools", 1044),
                ("right-add", 1180),
                ("bottom-panel", 1228),
                ("right-panel", 1268),
            ]
        ))
        let withSourceAndSwitcher = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [
                ("source-mode", 996),
                ("right-tools", 1044),
                ("right-add", 1180),
                ("bottom-panel", 1228),
                ("right-panel", 1268),
            ]
        ))
        #expect(withRightSwitcher == CGFloat(1320 - 1044 + 20))
        #expect(withSourceAndSwitcher > withRightSwitcher)

        // 覆盖 900–1440 pt 窗宽与 180–480 pt 侧栏宽度，含开启文字标签后工具按钮加宽的工况
        for windowWidth: CGFloat in [900, 1080, 1280, 1440] {
            for leftWidth: CGFloat in [180, 260, 360] {
                for rightWidth: CGFloat in [180, 250, 360] {
                    let span = ToolbarGeometry.computeTabsSpan(
                        toolbarWidth: windowWidth,
                        leftShown: true,
                        leftSidebarWidth: leftWidth,
                        rightShown: true,
                        rightSidebarWidth: rightWidth,
                        alignedOrigin: 288,
                        compactOrigin: 152,
                        measuredTrailingClearance: withSourceAndSwitcher
                    )
                    let effectiveTabs = ToolbarGeometry.effectiveTabsWidth(for: span, leftShown: true)
                    let alignment = ToolbarGeometry.effectiveAlignmentSpacerWidth(alignmentWidth: span.alignmentWidth)
                    #expect(span.leading >= 288)
                    #expect(span.trailing >= withSourceAndSwitcher)
                    #expect(effectiveTabs >= 1)
                    if windowWidth >= leftWidth + rightWidth + 120 {
                        #expect(span.leading + effectiveTabs <= windowWidth - span.trailing + alignment)
                    }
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
                "left-panel", "left-tools", "left-add", "source-mode",
                "right-tools", "right-add", "bottom-panel", "right-panel",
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
        application.register(window1, record: application.initial)
        application.register(window2, record: secondRecord)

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
        let leftAddItem = try #require(
            window1.toolbar?.items.first { $0.itemIdentifier.rawValue == "left-add" }
        )
        #expect(leftAddItem.label == L10n.string("Add"))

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
        #expect(fileCell.imageView?.contentTintColor == .controlAccentColor)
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
