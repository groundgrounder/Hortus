import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M22Tests {
    // MARK: - A2.1 当前工具栏宽度预算与标签轨道契约

    @Test func toolbarWidthBudgetKeepsToolGroupsAndTabsInsideTheirAvailableRegions() {
        let leftTools: [ToolID] = [.tool(.files), .tool(.search), .tool(.tags)]
        let rightTools: [ToolID] = [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)]
        for sidebarWidth: CGFloat in [180, 215, 260, 360, 480] {
            for region in [Region.left, .right] {
                let tools = region == .left ? leftTools : rightTools
                let budget = ToolbarToolSwitcherLayout.availableWidth(for: region, sidebarWidth: sidebarWidth)
                let resolution = ToolbarToolSwitcherLayout.resolve(
                    availableWidth: budget, tools: tools, selected: tools.last
                )
                #expect(resolution.requiredWidth <= budget + 0.01)
                #expect(resolution.selectedTool == tools.last)
                #expect(resolution.visibleTools.contains(tools.last!))
                if resolution.mode == .overflow { #expect(!resolution.overflowTools.isEmpty) }
            }
        }

        let paths = (1...12).map { "note-\($0).md" }
        for availableWidth: CGFloat in [1, 180, 260, 520, 900] {
            let visible = TopbarTabsLayout.visibleTabs(
                paths: paths, selected: "note-9.md", availableWidth: availableWidth
            )
            #expect(visible.visiblePaths.contains("note-9.md"))
            let rail = TopbarTabsLayout.multiRailWidth(tabCount: paths.count, availableWidth: availableWidth)
            let occupied = (visible.tabWidth + 2) * CGFloat(visible.visiblePaths.count) + 4
                + (visible.showsOverflow ? 32 : 0)
            #expect(visible.tabWidth >= 56)
            #expect(occupied <= rail + 0.01)
            #expect(rail <= max(94, availableWidth))
            #expect(visible.visiblePaths.count + visible.overflowPaths.count == paths.count)
            #expect(Set(visible.visiblePaths).isDisjoint(with: Set(visible.overflowPaths)))
        }
    }

    // MARK: - A2.2 原生分栏与正文贴边布局

    @Test func editorUsesNativeSplitPanesWithoutSyntheticInsets() throws {
        let layout = Layout()
        let controller = VaultSplitViewController(
            left: AnyView(Color.clear), detail: AnyView(Color.clear), right: AnyView(Color.clear), layout: layout
        )
        #expect(controller.splitViewItems.count == 3)
        #expect(controller.hostingSizingOptions == [[], [], []])
        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus/EditorView.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        #expect(!source.contains("let insets: EdgeInsets"))
    }

    // MARK: - A2.3 顶栏全胶囊标签状态与 M21 右键/拖拽契约测试

    @Test func topbarCapsuleTabStatesCoverEmptySingleMultiAndPreserveM21ContextMenu() throws {
        // 1. 0 标签（空态）
        #expect(TopbarTabsLayout.mode(tabCount: 0) == .empty)
        #expect(TopbarTabsLayout.itemStates(paths: [], selected: nil, hovered: nil).isEmpty)

        // 2. 1 标签（单标签居中态）
        #expect(TopbarTabsLayout.mode(tabCount: 1) == .single)
        let singleIdle = TopbarTabsLayout.itemStates(paths: ["a.md"], selected: "a.md", hovered: nil)
        #expect(singleIdle.count == 1)
        #expect(singleIdle[0].isActive)
        #expect(singleIdle[0].showsCapsuleSurface)
        #expect(!singleIdle[0].showsCloseButton, "单标签未悬停时不常驻显眼关闭按钮")
        #expect(!singleIdle[0].showsLeadingSeparator)

        let singleHovered = TopbarTabsLayout.itemStates(paths: ["a.md"], selected: "a.md", hovered: "a.md")
        #expect(singleHovered[0].showsCapsuleSurface)
        #expect(singleHovered[0].showsCloseButton, "单标签悬停时柔和浮现关闭按钮")

        // 单标签宽度：常规空间落入 180...340 pt，窄空间自适应收缩
        let shortSingle = TopbarTabsLayout.singleTabWidth(availableWidth: 800, titleWidth: 64)
        let longSingle = TopbarTabsLayout.singleTabWidth(availableWidth: 800, titleWidth: 420)
        let narrowSingle = TopbarTabsLayout.singleTabWidth(availableWidth: 150, titleWidth: 100)
        #expect((ChromeMetrics.topbarSingleTabMinWidth...ChromeMetrics.topbarSingleTabMaxWidth).contains(shortSingle))
        #expect(longSingle == ChromeMetrics.topbarSingleTabMaxWidth)
        #expect(narrowSingle == 150)

        // 3. 多标签（激活胶囊 / 非激活透明 / 极淡分隔线 / 悬停隐去邻近分隔线）
        let paths = ["a.md", "b.md", "c.md", "d.md"]
        #expect(TopbarTabsLayout.mode(tabCount: paths.count) == .multi)
        let multi = TopbarTabsLayout.itemStates(paths: paths, selected: "c.md", hovered: nil)
        #expect(multi.count == 4)
        // a.md（非激活，首项无分隔线）
        #expect(!multi[0].showsCapsuleSurface && !multi[0].showsCloseButton && !multi[0].showsLeadingSeparator)
        // b.md（非激活，左侧 a.md 亦非激活 -> 显示分隔线）
        #expect(!multi[1].showsCapsuleSurface && !multi[1].showsCloseButton && multi[1].showsLeadingSeparator)
        // c.md（激活 -> 单层胶囊 + 显示关闭钮，无分隔线）
        #expect(multi[2].isActive && multi[2].showsCapsuleSurface && multi[2].showsCloseButton && !multi[2].showsLeadingSeparator)
        // d.md（非激活，但左侧 c.md 激活 -> 无分隔线）
        #expect(!multi[3].showsCapsuleSurface && !multi[3].showsCloseButton && !multi[3].showsLeadingSeparator)

        // 悬停 b.md 时，b.md 自身与邻近分隔线隐去，且 b.md 显示关闭钮
        let multiHoverB = TopbarTabsLayout.itemStates(paths: paths, selected: "c.md", hovered: "b.md")
        #expect(!multiHoverB[1].showsLeadingSeparator)
        #expect(multiHoverB[1].showsCloseButton)

        // 多标签 Safari 自动等比变窄（永不溢出横滚）
        let fitsFour = TopbarTabsLayout.visibleTabs(paths: paths, selected: paths.first, availableWidth: 800)
        #expect(!fitsFour.showsOverflow)
        #expect(fitsFour.tabWidth > 180 && fitsFour.tabWidth <= ChromeMetrics.topbarMultiTabMaxWidth)

        let fitsTwo = TopbarTabsLayout.visibleTabs(paths: Array(paths.prefix(2)), selected: paths.first, availableWidth: 800)
        #expect(!fitsTwo.showsOverflow)
        #expect(fitsTwo.tabWidth == ChromeMetrics.topbarMultiTabMaxWidth)

        let twelve = (1...12).map { "note-\($0).md" }
        let shrunkTwelve = TopbarTabsLayout.visibleTabs(paths: twelve, selected: twelve.last, availableWidth: 500)
        #expect(shrunkTwelve.showsOverflow)
        #expect(shrunkTwelve.visiblePaths == Array(twelve.suffix(8)))
        #expect(shrunkTwelve.tabWidth == 56)

        // 4. M21/M33b 右键菜单与 TabDragButton 契约零退化
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "only.md", loading: false)]
        workspace.selected = "only.md"
        let button = TabDragButton.Button()
        button.workspace = workspace
        button.path = "only.md"
        let singleMenu = button.contextMenu()
        #expect(singleMenu.items.count == 6)
        #expect(singleMenu.items[0].title == L10n.string("Split Right"))
        #expect(!singleMenu.items[0].isEnabled, "单标签时应禁用「向右分栏」")
        #expect(singleMenu.items[1].isSeparatorItem)
        #expect(singleMenu.items[2].title == L10n.string("Close Tab"))
        #expect(singleMenu.items[2].isEnabled)
        #expect(singleMenu.items[3].title == L10n.string("Close Other Tabs"))
        #expect(!singleMenu.items[3].isEnabled, "单标签时应禁用「关闭其他标签页」")
        #expect(singleMenu.items[4].isSeparatorItem)
        #expect(singleMenu.items[5].title == L10n.string("Close All Tabs"))
        #expect(singleMenu.items[5].isEnabled)

        workspace.tabs.append(NoteTab(path: "second.md", loading: false))
        let multiMenu = button.contextMenu()
        #expect(multiMenu.items[0].isEnabled, "多标签且宽足时应启用「向右分栏」")
        #expect(multiMenu.items[3].isEnabled, "多标签时应启用「关闭其他标签页」")
        #expect(button.alignment == .center)
        #expect(button.lineBreakMode == .byTruncatingTail)
    }

    // MARK: - A2.4 FileTree 自定义选中行与三态视觉令牌测试

    @Test func fileTreeCustomSelectionRowAndThreeStatePaletteTokens() throws {
        _ = NSApplication.shared

        // 1. Coordinator 必须返回自定义 FileTreeRowView，且 interiorBackgroundStyle 恒为 .normal（失焦不变灰）
        let workspace = Workspace()
        let coordinator = FileTree.Coordinator(workspace: workspace)
        let outline = DrawingOutlineView()
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.dataSource = coordinator
        outline.delegate = coordinator
        workspace.entries = [
            "README.md": TreeEntry(path: "README.md", parent: "", name: "README.md", directory: false),
        ]
        coordinator.update(outline, version: 1, selected: "README.md", root: "/test")
        let node = try #require(coordinator.nodes["README.md"])
        let rowView = try #require(coordinator.outlineView(outline, rowViewForItem: node) as? FileTreeRowView)
        #expect(rowView.interiorBackgroundStyle == .normal)

        // 2. 浅色 / 深色 / 增强对比度三态视觉令牌区分明确且与 ChromePalette 一致
        for dark in [false, true] {
            let normalSurface = ChromePalette.nsSidebarSurface(dark: dark, increasedContrast: false)
            let hcSurface = ChromePalette.nsSidebarSurface(dark: dark, increasedContrast: true)
            #expect(normalSurface != hcSurface)

            let normalLine = ChromePalette.nsChromeHairline(dark: dark, increasedContrast: false)
            let hcLine = ChromePalette.nsChromeHairline(dark: dark, increasedContrast: true)
            #expect(hcLine.alphaComponent > normalLine.alphaComponent)

            let normalSel = FileTreeRowView.selectionStyle(dark: dark, increasedContrast: false, rowHeight: 30)
            let hcSel = FileTreeRowView.selectionStyle(dark: dark, increasedContrast: true, rowHeight: 30)
            #expect(normalSel.fill == ChromePalette.nsRowSelectionFill(dark: dark, increasedContrast: false))
            #expect(hcSel.fill == ChromePalette.nsRowSelectionFill(dark: dark, increasedContrast: true))
            #expect(hcSel.fill.alphaComponent > normalSel.fill.alphaComponent)
            #expect(normalSel.borderWidth == 0.5)
            #expect(hcSel.borderWidth == 1.0)
            #expect(normalSel.border == .clear)
            #expect(hcSel.border.alphaComponent > 0.5)
            #expect(normalSel.cornerRadius == ChromeMetrics.sidebarRowRadius)
        }
        #expect(ChromePalette.nsSidebarSurface(dark: false, increasedContrast: false)
            != ChromePalette.nsSidebarSurface(dark: true, increasedContrast: false))
        #expect(ChromePalette.topbarActiveTabFill(dark: false, increasedContrast: false)
            != ChromePalette.topbarActiveTabFill(dark: true, increasedContrast: false))
        #expect(ChromePalette.nsChromeHairline(dark: false, increasedContrast: false)
            != ChromePalette.nsChromeHairline(dark: true, increasedContrast: false))

        // 3. 离屏绘制 FileTreeRowView（常规 / 悬停 / 选中 × 浅 / 深 / 增强对比度）零崩溃
        let appearances: [NSAppearance.Name] = [
            .aqua,
            .darkAqua,
            .accessibilityHighContrastAqua,
            .accessibilityHighContrastDarkAqua,
        ]
        rowView.frame = NSRect(x: 0, y: 0, width: 220, height: 30)
        let cell = FileTreeCellView(frame: rowView.bounds)
        let label = NSTextField(labelWithString: "README.md")
        let icon = NSImageView()
        cell.textField = label
        cell.imageView = icon
        cell.addSubview(label)
        cell.addSubview(icon)
        rowView.addSubview(cell)

        for name in appearances {
            rowView.appearance = NSAppearance(named: name)
            for (selected, hovered) in [(false, false), (false, true), (true, false)] {
                rowView.isSelected = selected
                rowView.isHovered = hovered
                #expect(label.textColor == .labelColor)
                #expect(icon.contentTintColor == (selected ? .labelColor : .secondaryLabelColor))
                let rep = try #require(NSBitmapImageRep(
                    bitmapDataPlanes: nil,
                    pixelsWide: 440,
                    pixelsHigh: 60,
                    bitsPerSample: 8,
                    samplesPerPixel: 4,
                    hasAlpha: true,
                    isPlanar: false,
                    colorSpaceName: .deviceRGB,
                    bytesPerRow: 0,
                    bitsPerPixel: 0
                ))
                rowView.cacheDisplay(in: rowView.bounds, to: rep)
            }
        }
    }

    @Test func shellUsesNativeSidebarAndInspectorSplitItems() throws {
        let layout = Layout()
        let controller = VaultSplitViewController(
            left: AnyView(Color.clear), detail: AnyView(Color.clear), right: AnyView(Color.clear), layout: layout
        )
        #expect(controller.splitViewItems.count == 3)
        #expect(controller.splitViewItems[0].behavior == .sidebar)
        #expect(controller.splitViewItems[2].behavior == .inspector)
        #expect(controller.splitViewItems.allSatisfy { $0.automaticallyAdjustsSafeAreaInsets })
    }

    // MARK: - 当前多标签在 resize 与溢出状态下的收敛契约

    @Test func tabRailRecomputesVisibleCapacityWithoutStaleToolbarMeasurements() {
        let paths = (1...16).map { "note-\($0).md" }
        for width: CGFloat in [260, 420, 900, 931, 932, 1320] {
            let compact = TopbarTabsLayout.visibleTabs(paths: paths, selected: "note-8.md", availableWidth: width)
            #expect(compact.visiblePaths.contains("note-8.md"))
            #expect(compact.tabWidth >= ChromeMetrics.topbarMultiTabMinReadableWidth)
            #expect(compact.showsOverflow == (width < 932))

            let expanded = TopbarTabsLayout.visibleTabs(paths: paths, selected: "note-8.md", availableWidth: max(width * 5, 1_200))
            #expect(expanded.overflowPaths.isEmpty)
            #expect(expanded.visiblePaths == paths)
            #expect(expanded.tabWidth <= ChromeMetrics.topbarMultiTabMaxWidth)
        }
    }

    @Test func toolbarRetainsSeparatorsAndContentAcrossNarrowWideRoundTrip() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let app = ApplicationWorkspace()
        await app.start(arguments: ["--vault=" + fixture.vault.path], core: fixture.core)
        let record = app.initial
        record.workspace.openNote("note.md")
        record.layout.visible = [.left: true, .right: true]
        record.layout.size = [.left: 260, .right: 260]
        let shell = app.vaultController(for: record)
        let window = try #require(shell.window)
        TestWindowSupport.present(window)
        let toolbar = try #require(window.toolbar)
        let left = try #require(toolbar.items.first { $0.itemIdentifier == .sidebarTrackingSeparator })
        let right = try #require(toolbar.items.first { $0.itemIdentifier == .inspectorTrackingSeparator })
        #expect(left is NSTrackingSeparatorToolbarItem && right is NSTrackingSeparatorToolbarItem)
        var first: NSRect?
        for width: CGFloat in [900, 1440, 1080, 900] {
            window.setFrame(NSRect(x: 0, y: 0, width: width, height: 620), display: true)
            try await Task.sleep(for: .milliseconds(220))
            window.layoutIfNeeded()
            let native = try #require(shell.splitController.splitView as? HortusSplitView)
            let tabs = try #require(toolbar.visibleItems?.first { $0.itemIdentifier.rawValue == "editor-tabs" }?.view)
            let frame = tabs.convert(tabs.bounds, to: nil)
            #expect(frame.minX >= native.arrangedSubviews[0].frame.maxX)
            #expect(frame.maxX <= native.arrangedSubviews[2].frame.minX)
            #expect(toolbar.items.first { $0.itemIdentifier == .sidebarTrackingSeparator } === left)
            #expect(toolbar.items.first { $0.itemIdentifier == .inspectorTrackingSeparator } === right)
            if width == 900 {
                if let first {
                    #expect(abs(frame.minX - first.minX) <= 1)
                    #expect(abs(frame.width - first.width) <= 1)
                }
                first = frame
            }
        }
        window.close()
        #expect(app.vaultWindowControllers[record.id] == nil)
        await withCheckedContinuation { done in app.beginShutdownCleanup { done.resume() } }
    }
}
