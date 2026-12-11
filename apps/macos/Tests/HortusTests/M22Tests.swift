import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M22Tests {
    // MARK: - A2.1 顶栏动态 `+` 与工具栏几何计算测试

    @Test func toolbarGeometryIncludesRightAddAndComputesNonOverlappingTabsSpan() throws {
        // 1. trailingItemIdentifiers 必须包含右侧 `+`（right-add）与源码模式（source-mode）
        #expect(ToolbarGeometry.trailingItemIdentifiers.contains("right-add"))
        #expect(ToolbarGeometry.trailingItemIdentifiers.contains("source-mode"))
        #expect(ToolbarGeometry.trailingItemIdentifiers.contains("bottom-panel"))
        #expect(ToolbarGeometry.trailingItemIdentifiers.contains("right-panel"))

        // 1b. 冷启动默认安全边界必须非零，防止双侧栏收起启动时标签条撑满整窗导致工具栏溢出折叠
        let freshGeometry = ToolbarGeometry()
        #expect(freshGeometry.alignedOrigin > 0)
        #expect(freshGeometry.compactOrigin > 0)
        #expect(freshGeometry.trailingClearance > 0)
        let coldCollapsed = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1320,
            leftShown: false,
            leftSidebarWidth: 260,
            rightShown: false,
            rightSidebarWidth: 250,
            alignedOrigin: freshGeometry.alignedOrigin,
            compactOrigin: freshGeometry.compactOrigin,
            measuredTrailingClearance: freshGeometry.trailingClearance
        )
        #expect(coldCollapsed.availableWidth < 1320 - 200)
        #expect(coldCollapsed.leading >= freshGeometry.compactOrigin)
        #expect(coldCollapsed.trailing >= freshGeometry.trailingClearance)

        // 2. computeTrailingClearance 随 right-add / source-mode 准确更新
        let collapsedRight = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [("bottom-panel", 1228), ("right-panel", 1268)]
        ))
        let expandedRightWithAdd = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [("right-add", 1184), ("bottom-panel", 1228), ("right-panel", 1268)]
        ))
        let editingWithSourceAndAdd = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [("source-mode", 1140), ("right-add", 1184), ("bottom-panel", 1228), ("right-panel", 1268)]
        ))
        #expect(collapsedRight == 112)
        #expect(expandedRightWithAdd == 156)
        #expect(editingWithSourceAndAdd == 200)
        #expect(editingWithSourceAndAdd > expandedRightWithAdd)
        #expect(expandedRightWithAdd > collapsedRight)

        // 3. 左右侧栏展开/收起、拖拽改宽（180–480 pt）及窄窗（900 pt）下标签条可用宽度与防重叠
        let bothExpanded = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1320,
            leftShown: true,
            leftSidebarWidth: 260,
            rightShown: true,
            rightSidebarWidth: 250,
            alignedOrigin: 158,
            compactOrigin: 118,
            measuredTrailingClearance: expandedRightWithAdd
        )
        #expect(bothExpanded.leading == 260 + ChromeMetrics.topbarHorizontalInset)
        #expect(bothExpanded.alignmentWidth == bothExpanded.leading - 158)
        #expect(bothExpanded.trailing == 250 + ChromeMetrics.topbarHorizontalInset)
        #expect(bothExpanded.availableWidth == 1320 - bothExpanded.leading - bothExpanded.trailing)
        #expect(bothExpanded.leading + bothExpanded.availableWidth <= 1320 - bothExpanded.trailing)

        // 左侧栏极窄（180 pt）但系统导航组已占 196 pt：alignmentWidth 归零且 leading 退让至 alignedOrigin，防碰撞
        let tightLeft = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1200,
            leftShown: true,
            leftSidebarWidth: 180,
            rightShown: true,
            rightSidebarWidth: 180,
            alignedOrigin: 196,
            compactOrigin: 118,
            measuredTrailingClearance: editingWithSourceAndAdd
        )
        #expect(tightLeft.alignmentWidth == 0)
        #expect(tightLeft.leading == 196)
        #expect(tightLeft.trailing == editingWithSourceAndAdd)
        #expect(tightLeft.availableWidth == 1200 - 196 - editingWithSourceAndAdd)

        // 左侧栏收起、右侧栏收起：标签条左沿退回 compactOrigin，右沿让出实测按钮区
        let bothCollapsed = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1320,
            leftShown: false,
            leftSidebarWidth: 260,
            rightShown: false,
            rightSidebarWidth: 250,
            alignedOrigin: 158,
            compactOrigin: 118,
            measuredTrailingClearance: collapsedRight
        )
        #expect(bothCollapsed.alignmentWidth == 0)
        #expect(bothCollapsed.leading == 118)
        #expect(bothCollapsed.trailing == collapsedRight)
        #expect(bothCollapsed.availableWidth == 1320 - 118 - collapsedRight)

        // 窄窗 900 pt + 较宽侧栏 + 编辑态源码钮：仍不越界且保底 >= 1 pt
        let narrowWindow = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 900,
            leftShown: true,
            leftSidebarWidth: 260,
            rightShown: true,
            rightSidebarWidth: 250,
            alignedOrigin: 158,
            compactOrigin: 118,
            measuredTrailingClearance: editingWithSourceAndAdd
        )
        #expect(narrowWindow.availableWidth > 300)
        #expect(narrowWindow.leading + narrowWindow.availableWidth <= 900 - narrowWindow.trailing)

        // 极端双 480 pt 侧栏 + 900 pt 窄窗：可用宽度安全收底为 1 pt，绝不出现负宽崩溃
        let extreme = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 900,
            leftShown: true,
            leftSidebarWidth: 480,
            rightShown: true,
            rightSidebarWidth: 480,
            alignedOrigin: 158,
            compactOrigin: 118,
            measuredTrailingClearance: editingWithSourceAndAdd
        )
        #expect(extreme.availableWidth == 1)
    }

    // MARK: - A2.2 贴边布局与 `editorInsets` 契约测试

    @Test func edgeToEdgeEditorInsetsMatchPanelSizesWithoutOuterGap() {
        let layout = Layout()
        layout.size[.left] = 260
        layout.size[.right] = 250
        layout.size[.bottom] = 230

        // 默认三栏（底栏隐藏）：紧贴左右侧栏宽度，无多余 gap * 2（16 pt）裸缝，顶部为 0
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.visible[.bottom] = false
        let defaultInsets = ShellView.editorInsets(for: layout)
        #expect(defaultInsets == EdgeInsets(top: 0, leading: 260, bottom: 0, trailing: 250))

        // 全部展开（含底栏）
        layout.visible[.bottom] = true
        let allShown = ShellView.editorInsets(for: layout)
        #expect(allShown == EdgeInsets(top: 0, leading: 260, bottom: 230, trailing: 250))

        // 仅展开左侧栏与底栏（收起右侧栏）
        layout.visible[.right] = false
        let leftAndBottom = ShellView.editorInsets(for: layout)
        #expect(leftAndBottom == EdgeInsets(top: 0, leading: 260, bottom: 230, trailing: 0))

        // 全部收起：正文铺满全窗
        layout.visible[.left] = false
        layout.visible[.bottom] = false
        let allHidden = ShellView.editorInsets(for: layout)
        #expect(allHidden == EdgeInsets(top: 0, leading: 0, bottom: 0, trailing: 0))

        // 拖拽改宽/改高（180...480 / 120...520）实时紧贴
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.visible[.bottom] = true
        layout.size[.left] = 180
        layout.size[.right] = 480
        layout.size[.bottom] = 120
        #expect(ShellView.editorInsets(for: layout) == EdgeInsets(top: 0, leading: 180, bottom: 120, trailing: 480))

        // 某区域所有工具被移除后 isShown 为 false，即使 visible == true 也不残留空白边
        for tool in layout.groups(in: .right).flatMap(\.tabs) {
            layout.remove(tool)
        }
        #expect(!layout.isShown(.right))
        #expect(ShellView.editorInsets(for: layout).trailing == 0)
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

        // 多标签宽度与溢出滚动阈值
        let fitsFour = TopbarTabsLayout.multiTabWidth(tabCount: 4, availableWidth: 800)
        #expect(!fitsFour.overflows)
        #expect(fitsFour.tabWidth > 180 && fitsFour.tabWidth <= ChromeMetrics.topbarMultiTabMaxWidth)

        let fitsTwo = TopbarTabsLayout.multiTabWidth(tabCount: 2, availableWidth: 800)
        #expect(!fitsTwo.overflows)
        #expect(fitsTwo.tabWidth == ChromeMetrics.topbarMultiTabMaxWidth)

        let overflowsTwelve = TopbarTabsLayout.multiTabWidth(tabCount: 12, availableWidth: 500)
        #expect(overflowsTwelve.overflows)
        #expect(overflowsTwelve.tabWidth == ChromeMetrics.topbarMultiTabMinWidth)

        // 4. M21 右键菜单与 TabDragButton 契约零退化
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "only.md", loading: false)]
        workspace.selected = "only.md"
        let button = TabDragButton.Button()
        button.workspace = workspace
        button.path = "only.md"
        let singleMenu = button.contextMenu()
        #expect(singleMenu.items.count == 4)
        #expect(singleMenu.items[0].isEnabled)
        #expect(!singleMenu.items[1].isEnabled, "单标签时应禁用「关闭其他标签」")
        #expect(singleMenu.items[2].isSeparatorItem)
        #expect(singleMenu.items[3].isEnabled)

        workspace.tabs.append(NoteTab(path: "second.md", loading: false))
        let multiMenu = button.contextMenu()
        #expect(multiMenu.items[1].isEnabled, "多标签时应启用「关闭其他标签」")
        #expect(button.alignment == .center)
        #expect(button.lineBreakMode == .byTruncatingMiddle)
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

            let normalBottom = ChromePalette.nsBottomPanelSurface(dark: dark, increasedContrast: false)
            let hcBottom = ChromePalette.nsBottomPanelSurface(dark: dark, increasedContrast: true)
            #expect(normalBottom != hcBottom)

            let normalLine = ChromePalette.nsChromeHairline(dark: dark, increasedContrast: false)
            let hcLine = ChromePalette.nsChromeHairline(dark: dark, increasedContrast: true)
            #expect(hcLine.alphaComponent > normalLine.alphaComponent)

            let normalSel = FileTreeRowView.selectionStyle(dark: dark, increasedContrast: false, rowHeight: 26)
            let hcSel = FileTreeRowView.selectionStyle(dark: dark, increasedContrast: true, rowHeight: 26)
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
        #expect(ChromePalette.segmentedTrackFill(dark: false, increasedContrast: false)
            != ChromePalette.segmentedTrackFill(dark: true, increasedContrast: false))

        // 3. 离屏绘制 FileTreeRowView（常规 / 悬停 / 选中 × 浅 / 深 / 增强对比度）零崩溃
        let appearances: [NSAppearance.Name] = [
            .aqua,
            .darkAqua,
            .accessibilityHighContrastAqua,
            .accessibilityHighContrastDarkAqua,
        ]
        rowView.frame = NSRect(x: 0, y: 0, width: 220, height: 26)
        let cell = NSTableCellView(frame: rowView.bounds)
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
                #expect(label.textColor == (selected ? .controlAccentColor : .labelColor))
                #expect(icon.contentTintColor == (selected ? .controlAccentColor : .secondaryLabelColor))
                let rep = try #require(NSBitmapImageRep(
                    bitmapDataPlanes: nil,
                    pixelsWide: 440,
                    pixelsHigh: 52,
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

    // MARK: - 左右贴边侧栏 Finder 原生 `.sidebar` 材质封装测试

    @Test func sidebarVisualEffectViewConfiguresFinderSidebarMaterial() throws {
        _ = NSApplication.shared

        // 1. 默认声明值严格对齐 Finder 原生侧栏材质契约
        let representable = SidebarVisualEffectView()
        #expect(representable.material == .sidebar)
        #expect(representable.blendingMode == .behindWindow)
        #expect(representable.state == .followsWindowActiveState)

        // 2. configure 方法把任意初始 NSVisualEffectView 归一至 `.sidebar` + `.behindWindow` + `.followsWindowActiveState`
        let rawEffectView = NSVisualEffectView()
        rawEffectView.material = .windowBackground
        rawEffectView.blendingMode = .withinWindow
        rawEffectView.state = .inactive
        SidebarVisualEffectView.configure(rawEffectView)
        #expect(rawEffectView.material == .sidebar)
        #expect(rawEffectView.blendingMode == .behindWindow)
        #expect(rawEffectView.state == .followsWindowActiveState)

        // 3. 真实挂载到 NSHostingView 后，子树中的 NSVisualEffectView 保持相同原生属性；增强对比度模式平滑回退不挂载透底视图
        func firstVisualEffectView(in view: NSView) -> NSVisualEffectView? {
            if let effect = view as? NSVisualEffectView { return effect }
            for subview in view.subviews {
                if let found = firstVisualEffectView(in: subview) { return found }
            }
            return nil
        }

        let standardHost = NSHostingView(rootView: EdgeSidebarBackdrop(region: .left, dark: false, increasedContrast: false))
        standardHost.frame = NSRect(x: 0, y: 0, width: 260, height: 600)
        standardHost.layoutSubtreeIfNeeded()
        let hostedEffect = try #require(firstVisualEffectView(in: standardHost))
        #expect(hostedEffect.material == .sidebar)
        #expect(hostedEffect.blendingMode == .behindWindow)
        #expect(hostedEffect.state == .followsWindowActiveState)

        let hcHost = NSHostingView(rootView: EdgeSidebarBackdrop(region: .right, dark: true, increasedContrast: true))
        hcHost.frame = NSRect(x: 0, y: 0, width: 250, height: 600)
        hcHost.layoutSubtreeIfNeeded()
        #expect(firstVisualEffectView(in: hcHost) == nil, "增强对比度模式应平滑回退至高可读实底而非透底材质")
    }
}
