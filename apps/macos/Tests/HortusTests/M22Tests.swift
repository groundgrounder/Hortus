import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M22Tests {
    // MARK: - A2.1 顶栏动态 `+` 与工具栏几何计算测试

    @Test func toolbarGeometryIncludesRightAddAndComputesNonOverlappingTabsSpan() throws {
        // 1. leadingAnchorIdentifiers / rightAnchoredTrailingIdentifiers / resizableItemIdentifiers 契约（方案 A 合单 left-tools / right-tools）
        #expect(ToolbarGeometry.leadingAnchorIdentifiers.contains("left-panel"))
        #expect(ToolbarGeometry.leadingAnchorIdentifiers.contains("left-tools"))
        #expect(!ToolbarGeometry.leadingAnchorIdentifiers.contains("left-add"))
        #expect(ToolbarGeometry.rightAnchoredTrailingIdentifiers.contains("right-tools"))
        #expect(!ToolbarGeometry.rightAnchoredTrailingIdentifiers.contains("right-add"))
        #expect(!ToolbarGeometry.rightAnchoredTrailingIdentifiers.contains("source-mode"))
        #expect(ToolbarGeometry.rightAnchoredTrailingIdentifiers.contains("bottom-panel"))
        #expect(ToolbarGeometry.rightAnchoredTrailingIdentifiers.contains("right-panel"))
        #expect(ToolbarGeometry.trailingItemIdentifiers.contains("source-mode"))
        #expect(ToolbarGeometry.resizableItemIdentifiers.contains("left-tools"))
        #expect(ToolbarGeometry.resizableItemIdentifiers.contains("right-tools"))
        #expect(ToolbarGeometry.resizableItemIdentifiers.contains("editor-alignment"))
        #expect(ToolbarGeometry.resizableItemIdentifiers.contains("editor-tabs"))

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

        // 2. computeTrailingClearance 随 right-tools / source-mode 准确更新
        let collapsedRight = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [("bottom-panel", 1228), ("right-panel", 1268)]
        ))
        let expandedRightWithTools = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [("right-tools", 1184), ("bottom-panel", 1228), ("right-panel", 1268)]
        ))
        let editingWithSourceAndTools = try #require(ToolbarGeometry.computeTrailingClearance(
            windowWidth: 1320,
            itemMinX: [("source-mode", 1140), ("right-tools", 1184), ("bottom-panel", 1228), ("right-panel", 1268)]
        ))
        #expect(collapsedRight == 112)
        #expect(expandedRightWithTools == 156)
        #expect(editingWithSourceAndTools == 200)
        #expect(editingWithSourceAndTools > expandedRightWithTools)
        #expect(expandedRightWithTools > collapsedRight)

        // 3. 左右侧栏展开/收起、拖拽改宽（180–480 pt）及窄窗（900 pt）下标签条可用宽度与防重叠
        let bothExpanded = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1320,
            leftShown: true,
            leftSidebarWidth: 260,
            rightShown: true,
            rightSidebarWidth: 250,
            alignedOrigin: 158,
            compactOrigin: 118,
            measuredTrailingClearance: expandedRightWithTools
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
            measuredTrailingClearance: editingWithSourceAndTools
        )
        #expect(tightLeft.alignmentWidth == 0)
        #expect(tightLeft.leading == 196)
        #expect(tightLeft.trailing == editingWithSourceAndTools)
        #expect(tightLeft.availableWidth == 1200 - 196 - editingWithSourceAndTools)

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
            measuredTrailingClearance: editingWithSourceAndTools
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
            measuredTrailingClearance: editingWithSourceAndTools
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
                #expect(label.textColor == .labelColor)
                #expect(icon.contentTintColor == .controlAccentColor)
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

    // MARK: - 顶栏容器尺寸同步与窗口缩放回归测试

    @Test func toolbarGeometryGuardsAgainstResizePollutionAndZeroWidthAlignment() throws {
        // 1. 窄左栏下 alignmentWidth < 36 时不再强塞 36 pt 不可见假占位 `editor-alignment`，也不扣减标签条可用宽度
        let tightSpan = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1320,
            leftShown: true,
            leftSidebarWidth: 180,
            rightShown: true,
            rightSidebarWidth: 250,
            alignedOrigin: 212,
            compactOrigin: 152,
            measuredTrailingClearance: 156
        )
        #expect(tightSpan.alignmentWidth == 0)
        #expect(!ToolbarGeometry.shouldMountAlignmentSpacer(leftShown: true, alignmentWidth: tightSpan.alignmentWidth))
        #expect(ToolbarGeometry.effectiveAlignmentSpacerWidth(alignmentWidth: tightSpan.alignmentWidth) == 0)
        #expect(ToolbarGeometry.effectiveTabsWidth(for: tightSpan, leftShown: true) == tightSpan.availableWidth)

        let normalSpan = ToolbarGeometry.computeTabsSpan(
            toolbarWidth: 1320,
            leftShown: true,
            leftSidebarWidth: 260,
            rightShown: true,
            rightSidebarWidth: 250,
            alignedOrigin: 212,
            compactOrigin: 152,
            measuredTrailingClearance: 156
        )
        #expect(normalSpan.alignmentWidth == 60)
        #expect(ToolbarGeometry.shouldMountAlignmentSpacer(leftShown: true, alignmentWidth: normalSpan.alignmentWidth))
        #expect(ToolbarGeometry.effectiveAlignmentSpacerWidth(alignmentWidth: normalSpan.alignmentWidth) == 60)
        #expect(ToolbarGeometry.effectiveTabsWidth(for: normalSpan, leftShown: true) == normalSpan.availableWidth)
        #expect(ToolbarGeometry.effectiveTabsWidth(for: tightSpan, leftShown: false) == tightSpan.availableWidth)

        // 2. computeValidatedTrailingClearance：已收敛时返回精确余量，瞬时改尺寸未提交时拒绝污染
        let converged1320 = try #require(ToolbarGeometry.computeValidatedTrailingClearance(
            windowWidth: 1320,
            items: [
                .init(id: "right-tools", minX: 1184, maxX: 1224),
                .init(id: "bottom-panel", minX: 1231, maxX: 1271),
                .init(id: "right-panel", minX: 1271, maxX: 1316),
            ]
        ))
        #expect(converged1320 == 156)

        // 窗口已瞬时放大到 1710，但右侧按钮仍停在旧 1320 坐标 -> 必须返回 nil 拒绝把 clearance 算成 546
        let staleGrow = ToolbarGeometry.computeValidatedTrailingClearance(
            windowWidth: 1710,
            items: [
                .init(id: "right-tools", minX: 1184, maxX: 1224),
                .init(id: "bottom-panel", minX: 1231, maxX: 1271),
                .init(id: "right-panel", minX: 1271, maxX: 1316),
            ]
        )
        #expect(staleGrow == nil)

        // 窗口已瞬时缩窄到 900，但右侧按钮仍停在旧 1710 坐标 -> 必须返回 nil
        let staleShrink = ToolbarGeometry.computeValidatedTrailingClearance(
            windowWidth: 900,
            items: [
                .init(id: "bottom-panel", minX: 1621, maxX: 1661),
                .init(id: "right-panel", minX: 1661, maxX: 1706),
            ]
        )
        #expect(staleShrink == nil)

        // 3. computeValidatedOrigin：容器冻结导致内部宿主视图溢出时必须拒绝更新，避免永久右偏
        let convergedAligned = try #require(ToolbarGeometry.computeValidatedOrigin(
            leftShown: true,
            tabsContainerFrame: CGRect(x: 272, y: 0, width: 1176, height: 52),
            tabsContentFrame: CGRect(x: 272, y: 10, width: 1176, height: 33),
            alignmentContainerFrame: CGRect(x: 212, y: 0, width: 60, height: 52),
            alignmentContentFrame: CGRect(x: 212, y: 25, width: 60, height: 1),
            leadingAnchorMaxX: 184
        ))
        #expect(convergedAligned.aligned == 212)
        #expect(convergedAligned.compact == nil)

        // 冻结场景：viewer 锁死 786，内部 itemView 宽 1176 居中溢出至 x = 77 -> 必须返回 nil
        let frozenOverflow = ToolbarGeometry.computeValidatedOrigin(
            leftShown: true,
            tabsContainerFrame: CGRect(x: 272, y: 0, width: 786, height: 52),
            tabsContentFrame: CGRect(x: 77, y: 10, width: 1176, height: 33),
            alignmentContainerFrame: CGRect(x: 212, y: 0, width: 60, height: 52),
            alignmentContentFrame: CGRect(x: 212, y: 25, width: 60, height: 1),
            leadingAnchorMaxX: 184
        )
        #expect(frozenOverflow == nil)

        // 左侧栏收起时的紧凑起点必须拒绝残留 editor-alignment 的过渡态，防止跨态污染
        let staleCompactWhileAlignmentPresent = ToolbarGeometry.computeValidatedOrigin(
            leftShown: false,
            tabsContainerFrame: CGRect(x: 272, y: 0, width: 786, height: 52),
            tabsContentFrame: CGRect(x: 272, y: 10, width: 786, height: 33),
            alignmentContainerFrame: CGRect(x: 212, y: 0, width: 60, height: 52),
            alignmentContentFrame: CGRect(x: 212, y: 25, width: 60, height: 1),
            leadingAnchorMaxX: 136
        )
        #expect(staleCompactWhileAlignmentPresent == nil)

        let convergedCompact = try #require(ToolbarGeometry.computeValidatedOrigin(
            leftShown: false,
            tabsContainerFrame: CGRect(x: 152, y: 0, width: 1440, height: 52),
            tabsContentFrame: CGRect(x: 152, y: 10, width: 1440, height: 33),
            alignmentContainerFrame: nil,
            alignmentContentFrame: nil,
            leadingAnchorMaxX: 136
        ))
        #expect(convergedCompact.aligned == nil)
        #expect(convergedCompact.compact == 152)

        // 4. macOS 26 的 NSToolbarItemViewer 左右各包 4 pt 对称系统内边距（容器比内容宽 8 pt）时必须正常收敛，
        // 而容器冻结宽留白或非对称偏斜仍被严格拦截
        let macos26Aligned = try #require(ToolbarGeometry.computeValidatedOrigin(
            leftShown: true,
            tabsContainerFrame: CGRect(x: 268, y: 0, width: 1184, height: 52),
            tabsContentFrame: CGRect(x: 272, y: 10, width: 1176, height: 33),
            alignmentContainerFrame: CGRect(x: 208, y: 0, width: 68, height: 52),
            alignmentContentFrame: CGRect(x: 212, y: 25, width: 60, height: 1),
            leadingAnchorMaxX: 184
        ))
        #expect(macos26Aligned.aligned == 212)
        #expect(macos26Aligned.compact == nil)

        let macos26Compact = try #require(ToolbarGeometry.computeValidatedOrigin(
            leftShown: false,
            tabsContainerFrame: CGRect(x: 148, y: 0, width: 1448, height: 52),
            tabsContentFrame: CGRect(x: 152, y: 10, width: 1440, height: 33),
            alignmentContainerFrame: nil,
            alignmentContentFrame: nil,
            leadingAnchorMaxX: 136
        ))
        #expect(macos26Compact.aligned == nil)
        #expect(macos26Compact.compact == 152)

        // 容器停留在旧宽（1176）而内容已缩窄（786）-> 超出系统内边距上限，必须拒绝
        let frozenWideContainer = ToolbarGeometry.computeValidatedOrigin(
            leftShown: true,
            tabsContainerFrame: CGRect(x: 272, y: 0, width: 1176, height: 52),
            tabsContentFrame: CGRect(x: 467, y: 10, width: 786, height: 33),
            alignmentContainerFrame: CGRect(x: 212, y: 0, width: 60, height: 52),
            alignmentContentFrame: CGRect(x: 212, y: 25, width: 60, height: 1),
            leadingAnchorMaxX: 184
        )
        #expect(frozenWideContainer == nil)

        // 非对称偏斜（左 0 pt、右 8 pt）-> 必须拒绝
        let asymmetricContainer = ToolbarGeometry.computeValidatedOrigin(
            leftShown: true,
            tabsContainerFrame: CGRect(x: 272, y: 0, width: 794, height: 52),
            tabsContentFrame: CGRect(x: 272, y: 10, width: 786, height: 33),
            alignmentContainerFrame: CGRect(x: 212, y: 0, width: 60, height: 52),
            alignmentContentFrame: CGRect(x: 212, y: 25, width: 60, height: 1),
            leadingAnchorMaxX: 184
        )
        #expect(asymmetricContainer == nil)
    }

    @Test func toolbarProbeResizeObserverLifecycleCleansUpWithoutLeak() throws {
        _ = NSApplication.shared
        let geometry = ToolbarGeometry()
        let window1 = NSWindow(
            contentRect: NSRect(x: 100, y: 100, width: 1000, height: 600),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window1.isReleasedWhenClosed = false
        let window2 = NSWindow(
            contentRect: NSRect(x: 120, y: 120, width: 1100, height: 600),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window2.isReleasedWhenClosed = false
        defer {
            window1.close()
            window2.close()
        }

        weak var weakProbe: ToolbarProbe.Probe?
        autoreleasepool {
            let probe = ToolbarProbe.Probe(geometry: geometry)
            weakProbe = probe
            #expect(probe.activeResizeObserverCount == 0)

            window1.contentView?.addSubview(probe)
            #expect(probe.activeResizeObserverCount == 2)

            // 同一窗口重复回调不重复注册观察者
            probe.viewDidMoveToWindow()
            #expect(probe.activeResizeObserverCount == 2)

            // 切换到另一窗口时旧观察者被清理并仅持有新窗口 2 个观察者
            window2.contentView?.addSubview(probe)
            #expect(probe.activeResizeObserverCount == 2)

            // 移出视图树后观察者全部清理
            probe.removeFromSuperview()
            #expect(probe.activeResizeObserverCount == 0)
        }
        #expect(weakProbe == nil, "ToolbarProbe.Probe 移出窗口后不应因通知观察者产生循环引用泄漏")
    }

    @Test func realWindowToolbarContainerSyncsWidthAndOriginAcrossNarrowToMaximizeRoundTrip() async throws {
        _ = NSApplication.shared

        let state = M22bToolbarHarnessState()
        let geometry = ToolbarGeometry()
        let controller = NSHostingController(rootView: M22bToolbarHarnessView(state: state, geometry: geometry))
        let window = NSWindow(contentViewController: controller)
        window.isReleasedWhenClosed = false
        window.setFrame(NSRect(x: 80, y: 80, width: 1320, height: 640), display: true)
        window.orderFront(nil)
        defer { window.close() }

        func settle() async throws {
            try await Task.sleep(for: .milliseconds(180))
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(80))
        }

        func tabsMetrics() throws -> (viewerFrame: CGRect, itemFrame: CGRect, itemLocalMinX: CGFloat, expectedWidth: CGFloat) {
            let toolbar = try #require(window.toolbar)
            let item = try #require(toolbar.items.first(where: { $0.itemIdentifier.rawValue == "editor-tabs" }))
            let itemView = try #require(item.view)
            let viewer = ToolbarGeometry.toolbarItemContainer(for: itemView)
            let viewerFrame = viewer.convert(viewer.bounds, to: nil)
            let itemFrame = itemView.convert(itemView.bounds, to: nil)
            let span = ToolbarGeometry.computeTabsSpan(
                toolbarWidth: window.frame.width,
                leftShown: state.leftShown,
                leftSidebarWidth: state.leftWidth,
                rightShown: state.rightShown,
                rightSidebarWidth: state.rightWidth,
                alignedOrigin: geometry.alignedOrigin,
                compactOrigin: geometry.compactOrigin,
                measuredTrailingClearance: geometry.trailingClearance
            )
            let residual = ToolbarGeometry.residualTabsLeadingInset(
                for: span,
                leftShown: state.leftShown,
                alignmentItemGap: geometry.alignmentItemGap
            )
            let expected = residual + ToolbarGeometry.effectiveTabsWidth(for: span, leftShown: state.leftShown)
            return (viewerFrame, itemFrame, itemView.frame.minX, expected)
        }

        try await settle()
        let initial = try tabsMetrics()
        let baselineOrigin = geometry.alignedOrigin
        let baselineClearance = geometry.trailingClearance
        #expect(ToolbarGeometry.isContentConvergedInContainer(containerFrame: initial.viewerFrame, contentFrame: initial.itemFrame))
        #expect(abs(initial.itemFrame.width - initial.expectedWidth) <= 1.0)
        #expect(initial.itemLocalMinX >= -1.0)
        #expect(abs(initial.itemFrame.minX - 272) <= 1.0)

        // 循环往返：1320 -> 1710 -> 1200 -> 1320 -> 900 -> 1710（全过程不增删任何工具栏项）
        for width: CGFloat in [1710, 1200, 1320, 900, 1710] {
            var frame = window.frame
            frame.size.width = width
            window.setFrame(frame, display: true)
            try await settle()
            let sample = try tabsMetrics()
            #expect(
                ToolbarGeometry.isContentConvergedInContainer(containerFrame: sample.viewerFrame, contentFrame: sample.itemFrame),
                "width=\(width) 容器与宿主必须对称收敛且无冻结/溢出"
            )
            #expect(abs(sample.itemFrame.width - sample.expectedWidth) <= 1.0, "width=\(width) 宿主宽必须同步到最新可用宽")
            #expect(sample.itemLocalMinX >= -1.0, "width=\(width) 宿主视图不得相对容器左溢出")
            #expect(abs(sample.itemFrame.minX - 272) <= 1.0, "width=\(width) 标签条左沿不得漂移")
            #expect(abs(geometry.alignedOrigin - baselineOrigin) <= 1.0, "width=\(width) alignedOrigin 零漂移")
            #expect(abs(geometry.trailingClearance - baselineClearance) <= 1.0, "width=\(width) trailingClearance 零漂移")
        }

        // 左侧栏极窄（180 pt）使 alignmentWidth 低于 36 pt 时，不再挂载假占位 editor-alignment，且标签条无 36 pt 假空洞、右边界绝不越界
        state.leftWidth = 180
        try await settle()
        let alignmentItem = window.toolbar?.items.first(where: { $0.itemIdentifier.rawValue == "editor-alignment" })
        #expect(alignmentItem == nil, "窄左栏无需对齐偏移时不应挂载 36 pt 不可见假占位项")
        let narrowLeftSample = try tabsMetrics()
        #expect(ToolbarGeometry.isContentConvergedInContainer(containerFrame: narrowLeftSample.viewerFrame, contentFrame: narrowLeftSample.itemFrame))
        #expect(abs(narrowLeftSample.itemFrame.width - narrowLeftSample.expectedWidth) <= 1.0)
        #expect(narrowLeftSample.itemFrame.maxX <= window.frame.width - state.rightWidth - ChromeMetrics.topbarHorizontalInset + 1.0)
        #expect(abs(geometry.alignedOrigin - baselineOrigin) <= 2.0)
    }
}

@Observable @MainActor
private final class M22bToolbarHarnessState {
    var leftShown = true
    var rightShown = true
    var leftWidth: CGFloat = 260
    var rightWidth: CGFloat = 250
}

private struct M22bToolbarHarnessView: View {
    let state: M22bToolbarHarnessState
    let geometry: ToolbarGeometry
    @State private var toolbarWidth: CGFloat = 1320

    private var span: ToolbarGeometry.TabsSpan {
        ToolbarGeometry.computeTabsSpan(
            toolbarWidth: toolbarWidth,
            leftShown: state.leftShown,
            leftSidebarWidth: state.leftWidth,
            rightShown: state.rightShown,
            rightSidebarWidth: state.rightWidth,
            alignedOrigin: geometry.alignedOrigin,
            compactOrigin: geometry.compactOrigin,
            measuredTrailingClearance: geometry.trailingClearance
        )
    }

    private var trigger: Int {
        var hasher = Hasher()
        hasher.combine(state.leftShown)
        hasher.combine(state.rightShown)
        hasher.combine(Int(state.leftWidth.rounded()))
        hasher.combine(Int(state.rightWidth.rounded()))
        hasher.combine(Int(toolbarWidth.rounded()))
        hasher.combine(Int(span.availableWidth.rounded()))
        hasher.combine(Int(span.alignmentWidth.rounded()))
        return hasher.finalize()
    }

    var body: some View {
        let currentSpan = span
        let mountsAlignment = ToolbarGeometry.shouldMountAlignmentSpacer(
            leftShown: state.leftShown,
            alignmentWidth: currentSpan.alignmentWidth,
            alignmentItemGap: geometry.alignmentItemGap
        )
        let alignmentSpacerWidth = ToolbarGeometry.effectiveAlignmentSpacerWidth(
            alignmentWidth: currentSpan.alignmentWidth,
            alignmentItemGap: geometry.alignmentItemGap
        )
        let residualLeadingInset = ToolbarGeometry.residualTabsLeadingInset(
            for: currentSpan,
            leftShown: state.leftShown,
            alignmentItemGap: geometry.alignmentItemGap
        )
        let effectiveTabsWidth = ToolbarGeometry.effectiveTabsWidth(for: currentSpan, leftShown: state.leftShown)
        let totalTabsWidth = residualLeadingInset + effectiveTabsWidth
        Color.clear
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { toolbarWidth = $0 }
            .toolbar {
                ToolbarItem(id: "left-panel", placement: .navigation) {
                    Button("Left") {}
                }
                if state.leftShown {
                    ToolbarItem(id: "left-tools", placement: .navigation) {
                        Button("+") {}
                    }
                    if mountsAlignment {
                        ToolbarItem(id: "editor-alignment", placement: .navigation) {
                            Color.clear.frame(width: alignmentSpacerWidth, height: 1)
                        }
                        .sharedBackgroundVisibility(.hidden)
                    }
                }
                ToolbarItem(id: "editor-tabs", placement: .navigation) {
                    ScrollView(.horizontal) {
                        HStack(spacing: ChromeMetrics.topbarTabSpacing) {
                            ForEach(0..<4, id: \.self) { index in
                                Text("Tab \(index)")
                                    .frame(width: min(240, max(104, (effectiveTabsWidth - 16) / 4)), height: ChromeMetrics.topbarTabHeight)
                            }
                        }
                        .padding(.horizontal, 2)
                        .padding(.vertical, 2)
                        .frame(minWidth: effectiveTabsWidth, alignment: .center)
                    }
                    .scrollIndicators(.hidden)
                    .frame(width: effectiveTabsWidth, height: ChromeMetrics.topbarTabHeight + 4)
                    .padding(.leading, residualLeadingInset)
                    .background(
                        ToolbarProbe(
                            geometry: geometry,
                            leftShown: state.leftShown,
                            rightShown: state.rightShown,
                            expectsAlignmentSpacer: mountsAlignment,
                            expectedTabsWidth: totalTabsWidth,
                            expectedAlignmentWidth: mountsAlignment ? alignmentSpacerWidth : 0,
                            trigger: trigger
                        )
                    )
                }
                .sharedBackgroundVisibility(.hidden)
                ToolbarSpacer(.flexible)
                if state.rightShown {
                    ToolbarItem(id: "right-tools", placement: .primaryAction) {
                        Button("+") {}
                    }
                }
                ToolbarItem(id: "bottom-panel", placement: .primaryAction) {
                    Button("Bottom") {}
                }
                ToolbarItem(id: "right-panel", placement: .primaryAction) {
                    Button("Right") {}
                }
            }
            .toolbar(removing: .title)
    }
}
