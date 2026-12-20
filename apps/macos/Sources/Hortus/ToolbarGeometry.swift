import AppKit
import SwiftUI

/// Width budget shared by the toolbar and its AppKit measurements.
enum ToolbarToolSwitcherLayout {
    enum Mode: Equatable, Sendable {
        case full, overflow, compactPicker
    }

    struct Resolution: Equatable, Sendable {
        let mode: Mode
        let visibleTools: [ToolID]
        let overflowTools: [ToolID]
        let selectedTool: ToolID?
        let capsuleWidth: CGFloat
        let requiredWidth: CGFloat
        let budget: CGFloat
    }

    enum SlotElement: Equatable, Sendable {
        case tool(ToolID)
        case addButton
        case moreButton
        case compactPicker(ToolID)
    }

    nonisolated static func isAddButtonLeading(for region: Region) -> Bool { region == .right }

    nonisolated static func isOverflowButtonLeading(for region: Region) -> Bool { false }

    nonisolated static func orderedElements(for region: Region, resolution: Resolution) -> [SlotElement] {
        let tools = resolution.visibleTools.map(SlotElement.tool)
        switch resolution.mode {
        case .full: return isAddButtonLeading(for: region) ? [.addButton] + tools : tools + [.addButton]
        case .overflow: return tools + [.moreButton]
        case .compactPicker: return resolution.selectedTool.map { [.compactPicker($0)] } ?? []
        }
    }

    nonisolated static let defaultLeftFixedChromeWidth: CGFloat = 140
    nonisolated static let defaultRightFixedChromeWidth: CGFloat = 60
    nonisolated static let seamSafetyMargin: CGFloat = 8
    nonisolated static let segmentWidth = ChromeMetrics.toolbarSwitcherItemWidth
    nonisolated static let segmentSpacing: CGFloat = 1
    nonisolated static let capsuleHorizontalPadding: CGFloat = 3
    nonisolated static let addButtonWidth = ChromeMetrics.topbarTabHeight
    nonisolated static let capsuleToAddSpacing: CGFloat = 4
    nonisolated static let separatorWidth: CGFloat = 7
    nonisolated static let separatorHeight: CGFloat = 16
    nonisolated static let chevronWidth: CGFloat = 22
    nonisolated static let compactPickerPreferredWidth: CGFloat = 44

    nonisolated static func capsuleWidth(segmentCount: Int, groupCount: Int = 1) -> CGFloat {
        guard segmentCount > 0 else { return 0 }
        return capsuleHorizontalPadding * 2 + CGFloat(segmentCount) * segmentWidth
            + CGFloat(segmentCount - 1) * segmentSpacing
            + CGFloat(max(0, groupCount - 1)) * (separatorWidth + segmentSpacing)
    }

    nonisolated static func fullWidth(toolCount: Int) -> CGFloat {
        capsuleWidth(segmentCount: max(1, toolCount)) + capsuleToAddSpacing + addButtonWidth
    }

    nonisolated static func overflowWidth(visibleCount: Int, groupCount: Int = 1) -> CGFloat {
        capsuleWidth(segmentCount: visibleCount, groupCount: groupCount) + segmentSpacing + chevronWidth
    }

    nonisolated static func availableWidth(
        for region: Region, sidebarWidth: CGFloat, fixedChromeWidth: CGFloat? = nil,
        safetyMargin: CGFloat = seamSafetyMargin
    ) -> CGFloat {
        let fixed = fixedChromeWidth ?? (region == .left ? defaultLeftFixedChromeWidth : defaultRightFixedChromeWidth)
        return max(0, sidebarWidth - fixed - max(0, safetyMargin))
    }

    nonisolated static func resolve(availableWidth: CGFloat, tools: [ToolID], selected: ToolID?) -> Resolution {
        let selections = selected.flatMap { tools.contains($0) ? $0 : nil } ?? tools.first
        return resolve(availableWidth: availableWidth, groupedTools: [tools],
                       selections: [selections].compactMap { $0 }, active: selections)
    }

    nonisolated static func resolve(
        availableWidth: CGFloat, groupedTools: [[ToolID]], selections: [ToolID], active: ToolID?,
        addReservation: CGFloat = addButtonWidth + capsuleToAddSpacing
    ) -> Resolution {
        let budget = max(0, availableWidth)
        let tools = groupedTools.flatMap { $0 }
        let active = active.flatMap { selections.contains($0) ? $0 : nil } ?? selections.first ?? tools.first
        let allCapsule = capsuleWidth(segmentCount: tools.count, groupCount: groupedTools.count)
        if !tools.isEmpty, allCapsule + addReservation <= budget {
            return Resolution(mode: .full, visibleTools: tools, overflowTools: [], selectedTool: active,
                              capsuleWidth: allCapsule, requiredWidth: allCapsule + addReservation, budget: budget)
        }

        let groupByTool = Dictionary(groupedTools.enumerated().flatMap { index, group in
            group.map { ($0, index) }
        }, uniquingKeysWith: { first, _ in first })
        let selected = Set(selections)
        let priorities = [active].compactMap { $0 } + tools.filter { $0 != active && selected.contains($0) }
            + tools.filter { $0 != active && !selected.contains($0) }
        var visible = Set<ToolID>()
        var visibleGroups = Set<Int>()
        var width: CGFloat = 0
        for tool in priorities {
            guard let group = groupByTool[tool] else { continue }
            let groupCount = visibleGroups.count + (visibleGroups.contains(group) ? 0 : 1)
            let nextWidth = overflowWidth(visibleCount: visible.count + 1, groupCount: groupCount)
            if nextWidth <= budget {
                visible.insert(tool)
                visibleGroups.insert(group)
                width = nextWidth
            }
        }
        if !visible.isEmpty {
            return Resolution(mode: .overflow, visibleTools: tools.filter(visible.contains),
                              overflowTools: tools.filter { !visible.contains($0) }, selectedTool: active,
                              capsuleWidth: width, requiredWidth: width, budget: budget)
        }

        width = min(compactPickerPreferredWidth, floor(budget))
        return Resolution(mode: .compactPicker, visibleTools: [active].compactMap { $0 },
                          overflowTools: tools.filter { $0 != active }, selectedTool: active,
                          capsuleWidth: width, requiredWidth: width, budget: budget)
    }
}

@Observable @MainActor
final class ToolbarGeometry {
    /// 停靠在窗口右侧边缘的工具栏项（用于右侧实时安全边界测算；`source-mode` 与 `read-edit-toggle` 属于中间正文列）。
    nonisolated static let rightAnchoredTrailingIdentifiers: Set<String> = ["right-add", "right-tools", "right-panel"]
    /// 右侧与正文右缘交互项全集（供 `computeTrailingClearance` 兼容既有契约测试）。
    nonisolated static let trailingItemIdentifiers: Set<String> = ["source-mode", "read-edit-toggle", "right-add", "right-tools", "right-panel"]
    nonisolated static let leadingAnchorIdentifiers: Set<String> = ["left-panel", "left-tools", "left-add"]
    nonisolated static let resizableItemIdentifiers: [String] = ["left-tools", "left-add", "editor-alignment", "editor-tabs", "right-add", "right-tools"]
    /// AppKit `NSToolbarItemViewer` 的最小容器宽度（macOS 27 实测 36 pt）；
    /// 仅当所需对齐偏移 >= 36 pt 时才挂载 `editor-alignment`，彻底消除窄左栏强塞 36 pt 假空洞的问题。
    nonisolated static let minimumAlignmentSpacerWidth: CGFloat = 36
    /// AppKit `NSToolbarItemViewer` 在不同 macOS 版本上可能包裹对称水平系统内边距
    /// （macOS 27.3 实测 0 pt，macOS 27.0.1 / 26 实测合计 8 pt）。
    nonisolated static let maxContainerHorizontalPadding: CGFloat = 16
    /// 首次实测提交前的保守安全起点，避免冷启动时双侧栏收起或左右工具切换胶囊尚未完成测量导致工具栏溢出折叠。
    nonisolated static let defaultAlignedOrigin: CGFloat = 240
    nonisolated static let defaultCompactOrigin: CGFloat = 152
    nonisolated static let defaultTrailingClearance: CGFloat = 220
    nonisolated static let defaultCollapsedTrailingClearance: CGFloat = 72
    nonisolated static let defaultInterItemGap: CGFloat = 8
    /// 中间正文列左缘 `[</>]` 源码模式按钮默认保留宽度（36 pt 圆钮 + 间隙）。
    nonisolated static let defaultSourceModeReservation: CGFloat = 44
    /// 中间正文列右缘 `[✏️/📖]` 阅读↔编辑单切换按钮默认保留宽度（36 pt 圆钮 + 间隙）。
    nonisolated static let defaultReadEditToggleReservation: CGFloat = 44

    var alignedOrigin: CGFloat = defaultAlignedOrigin
    var compactOrigin: CGFloat = defaultCompactOrigin
    var trailingClearance: CGFloat = defaultTrailingClearance
    var collapsedTrailingClearance: CGFloat = defaultCollapsedTrailingClearance
    var leftFixedChromeWidth: CGFloat = ToolbarToolSwitcherLayout.defaultLeftFixedChromeWidth
    var rightFixedChromeWidth: CGFloat = ToolbarToolSwitcherLayout.defaultRightFixedChromeWidth
    var leftAddReservation: CGFloat = ToolbarToolSwitcherLayout.addButtonWidth + ToolbarToolSwitcherLayout.capsuleToAddSpacing
    var rightAddReservation: CGFloat = ToolbarToolSwitcherLayout.addButtonWidth + ToolbarToolSwitcherLayout.capsuleToAddSpacing
    var alignmentItemGap: CGFloat = 0
    var sourceModeReservation: CGFloat = defaultSourceModeReservation
    var readEditToggleReservation: CGFloat = defaultReadEditToggleReservation
    var usesNativeSidebarTrackingSeparator: Bool = false

    struct TabsSpan: Equatable, Sendable {
        let alignmentWidth: CGFloat
        let leading: CGFloat
        let trailing: CGFloat
        let availableWidth: CGFloat
    }

    struct TrailingItemFrame: Equatable, Sendable {
        let id: String
        let minX: CGFloat
        let maxX: CGFloat
    }

    struct ItemFrames {
        let container: CGRect
        let content: CGRect
    }

    struct ValidatedOrigin: Equatable, Sendable {
        let aligned: CGFloat?
        let compact: CGFloat?
    }

    static func computeTrailingClearance(windowWidth: CGFloat, itemMinX: [(id: String, minX: CGFloat)]) -> CGFloat? {
        guard let trailing = itemMinX.filter({ trailingItemIdentifiers.contains($0.id) }).map(\.minX).min() else {
            return nil
        }
        return windowWidth - trailing + 20
    }

    /// 校验右侧锚定工具栏按钮是否已提交到当前窗口右沿；若窗口瞬时改宽/改窄后工具栏尚未收敛，返回 `nil` 防止污染 `trailingClearance`。
    nonisolated static func computeValidatedTrailingClearance(
        windowWidth: CGFloat,
        items: [TrailingItemFrame],
        identifiers: Set<String> = rightAnchoredTrailingIdentifiers,
        maxRightEdgeGap: CGFloat = 48
    ) -> CGFloat? {
        guard windowWidth > 0 else { return nil }
        let trailing = items.filter { identifiers.contains($0.id) }
        guard let minX = trailing.map(\.minX).min(),
              let maxX = trailing.map(\.maxX).max(),
              minX > 0, maxX > minX else {
            return nil
        }
        let rightEdgeGap = windowWidth - maxX
        guard rightEdgeGap >= -2, rightEdgeGap <= maxRightEdgeGap else {
            return nil
        }
        let clearance = windowWidth - minX + 20
        guard clearance > 0, clearance < windowWidth else { return nil }
        return clearance
    }

    /// 校验宿主视图是否对称落在 `NSToolbarItemViewer` 容器内部且未溢出：
    /// 兼容 0 pt 和非零系统水平内边距，同时拦截容器冻结导致的负偏移溢出或超额留白。
    nonisolated static func isContentConvergedInContainer(
        containerFrame: CGRect,
        contentFrame: CGRect,
        tolerance: CGFloat = 1.0
    ) -> Bool {
        guard containerFrame.width > 0, contentFrame.width > 0 else { return false }
        let leadingInset = contentFrame.minX - containerFrame.minX
        let trailingInset = containerFrame.maxX - contentFrame.maxX
        let totalPadding = containerFrame.width - contentFrame.width
        return leadingInset >= -tolerance
            && trailingInset >= -tolerance
            && totalPadding >= -tolerance
            && totalPadding <= maxContainerHorizontalPadding + tolerance
            && abs(leadingInset - trailingInset) <= tolerance
    }

    nonisolated static func measuredContainerHorizontalPadding(_ frames: ItemFrames?) -> CGFloat? {
        guard let frames, isContentConvergedInContainer(
            containerFrame: frames.container,
            contentFrame: frames.content
        ) else { return nil }
        return min(maxContainerHorizontalPadding, max(0, frames.container.width - frames.content.width))
    }

    nonisolated static func computeFixedChromeWidth(
        panelClearance: CGFloat,
        gap: CGFloat,
        tools: ItemFrames?,
        panel: ItemFrames
    ) -> CGFloat {
        let viewerPadding = measuredContainerHorizontalPadding(tools)
            ?? measuredContainerHorizontalPadding(panel)
            ?? 0
        return panelClearance + gap + viewerPadding
    }

    /// 基于真实 `NSToolbarItemViewer` 容器与内容坐标校验并计算对齐起点；当宿主视图相对容器溢出或尚未收敛时返回 `nil` 拒绝写入。
    /// 若中央左缘 `[</>]` 按钮位于 `editor-tabs` 之前且未挂载 `editor-alignment`，则以 `leadingCenterMinX`（即 `[</>]` 左沿）作为起点，避免重复计入源码按钮宽。
    nonisolated static func computeValidatedOrigin(
        leftShown: Bool,
        expectsAlignmentSpacer: Bool = true,
        tabsContainerFrame: CGRect,
        tabsContentFrame: CGRect,
        alignmentContainerFrame: CGRect?,
        alignmentContentFrame: CGRect?,
        leadingAnchorMaxX: CGFloat?,
        leadingCenterMinX: CGFloat? = nil,
        tolerance: CGFloat = 1.0
    ) -> ValidatedOrigin? {
        guard tabsContainerFrame.minX > 0,
              isContentConvergedInContainer(
                  containerFrame: tabsContainerFrame,
                  contentFrame: tabsContentFrame,
                  tolerance: tolerance
              ) else {
            return nil
        }
        if leftShown {
            if expectsAlignmentSpacer {
                guard let alignmentContainer = alignmentContainerFrame,
                      let alignmentContent = alignmentContentFrame,
                      alignmentContainer.width > 0,
                      alignmentContent.width > 0,
                      alignmentContent.width <= alignmentContainer.width + tolerance,
                      alignmentContent.minX >= alignmentContainer.minX - tolerance,
                      alignmentContent.maxX <= alignmentContainer.maxX + tolerance else {
                    return nil
                }
                let origin = alignmentContent.minX
                guard origin > 0 else { return nil }
                if let anchorMaxX = leadingAnchorMaxX, origin < anchorMaxX - tolerance {
                    return nil
                }
                return ValidatedOrigin(aligned: origin, compact: nil)
            } else {
                guard alignmentContainerFrame == nil else { return nil }
                let origin = leadingCenterMinX ?? tabsContentFrame.minX
                guard origin > 0 else { return nil }
                if let anchorMaxX = leadingAnchorMaxX, origin < anchorMaxX - tolerance {
                    return nil
                }
                return ValidatedOrigin(aligned: origin, compact: nil)
            }
        } else {
            guard alignmentContainerFrame == nil else { return nil }
            let origin = leadingCenterMinX ?? tabsContentFrame.minX
            guard origin > 0 else { return nil }
            if let anchorMaxX = leadingAnchorMaxX, origin < anchorMaxX - tolerance {
                return nil
            }
            return ValidatedOrigin(aligned: nil, compact: origin)
        }
    }

    /// 仅当左侧栏展开且需要 `>= 36 pt` 对齐偏移（或在中央左缘挂载 `[</>]` 且需要防越缝前导偏移）时才挂载 `editor-alignment`。
    nonisolated static func shouldMountAlignmentSpacer(
        leftShown: Bool,
        alignmentWidth: CGFloat,
        alignmentItemGap: CGFloat = 0,
        forceLeadingClearance: Bool = false
    ) -> Bool {
        guard leftShown else { return false }
        if alignmentWidth >= minimumAlignmentSpacerWidth + max(0, alignmentItemGap) {
            return true
        }
        return forceLeadingClearance && alignmentWidth > 0
    }

    /// 计算 `editor-alignment` 实际提交给 AppKit 的宽度：无需挂载时返回 `0`，挂载时保证 `>= 36 pt`（零 AppKit 零宽约束警告）。
    nonisolated static func effectiveAlignmentSpacerWidth(
        alignmentWidth: CGFloat,
        alignmentItemGap: CGFloat = 0,
        forceLeadingClearance: Bool = false
    ) -> CGFloat {
        let gap = max(0, alignmentItemGap)
        if alignmentWidth >= minimumAlignmentSpacerWidth + gap {
            return max(minimumAlignmentSpacerWidth, alignmentWidth - gap)
        }
        if forceLeadingClearance && alignmentWidth > 0 {
            return minimumAlignmentSpacerWidth
        }
        return 0
    }

    /// 当 `0 < alignmentWidth < minimumAlignmentSpacerWidth + gap` 未挂载 `editor-alignment` 时，
    /// 由 `editor-tabs` 内部前导内边距补齐剩余少量偏移，避免多标签条左沿探入左栏竖缝。
    nonisolated static func residualTabsLeadingInset(
        for span: TabsSpan,
        leftShown: Bool,
        alignmentItemGap: CGFloat = 0,
        forceLeadingClearance: Bool = false
    ) -> CGFloat {
        guard leftShown, !shouldMountAlignmentSpacer(
            leftShown: true,
            alignmentWidth: span.alignmentWidth,
            alignmentItemGap: alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        ) else {
            return 0
        }
        return max(0, span.alignmentWidth)
    }

    /// 标签条可用宽度：当为防 `[</>]` 骑缝强制挂载 36 pt `editor-alignment` 时，自动扣除超出原始 `alignmentWidth` 的额外宽度以防右侧越界。
    nonisolated static func effectiveTabsWidth(
        for span: TabsSpan,
        leftShown: Bool,
        alignmentItemGap: CGFloat = 0,
        forceLeadingClearance: Bool = false
    ) -> CGFloat {
        let mounted = shouldMountAlignmentSpacer(
            leftShown: leftShown,
            alignmentWidth: span.alignmentWidth,
            alignmentItemGap: alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        )
        guard mounted else { return max(1, span.availableWidth) }
        let spacer = effectiveAlignmentSpacerWidth(
            alignmentWidth: span.alignmentWidth,
            alignmentItemGap: alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        )
        let extra = max(0, (spacer + max(0, alignmentItemGap)) - span.alignmentWidth)
        return max(1, span.availableWidth - extra)
    }

    /// 按当前左侧展开态与工具控件宽返回即时起点，防止左栏变窄或工具关闭后沿用旧宽缓存。
    func effectiveAlignedOrigin(leftShown: Bool, leftToolsWidth: CGFloat, leftSidebarWidth: CGFloat = 0) -> CGFloat {
        guard leftShown else { return compactOrigin }
        if usesNativeSidebarTrackingSeparator, leftSidebarWidth > 0 {
            return max(alignedOrigin, leftSidebarWidth + ChromeMetrics.topbarHorizontalInset)
        }
        let estimated = leftFixedChromeWidth + max(0, leftToolsWidth)
            + Self.defaultInterItemGap
        return max(estimated - 4, min(alignedOrigin, estimated + 16))
    }

    /// 按当前右侧展开态与工具控件宽返回即时右侧安全余量：
    /// 收起右栏时立刻回落到 `collapsedTrailingClearance`，绝不沿用收起前的旧 `trailingClearance` 卡住标签条。
    func effectiveTrailingClearance(rightShown: Bool, rightToolsWidth: CGFloat) -> CGFloat {
        guard rightShown else { return collapsedTrailingClearance }
        let estimated = collapsedTrailingClearance + rightToolsWidth + Self.defaultInterItemGap
        return max(estimated - 4, min(trailingClearance, estimated + 16))
    }

    /// 侧栏收放或工具数变更时立即重置/重算 `leading` / `trailing` 边界，消除多帧几何滞后。
    func reconcileForSidebarState(
        leftShown: Bool,
        leftToolsWidth: CGFloat,
        rightShown: Bool,
        rightToolsWidth: CGFloat
    ) {
        if leftShown {
            alignedOrigin = leftFixedChromeWidth + max(0, leftToolsWidth)
                + Self.defaultInterItemGap
        }
        if rightShown {
            trailingClearance = collapsedTrailingClearance + rightToolsWidth + Self.defaultInterItemGap
        } else {
            trailingClearance = collapsedTrailingClearance
        }
    }

    /// 返回 `NSToolbarItem.view` 对应的 AppKit 容器视图（`NSToolbarItemViewer`），若不在工具栏容器中则退回视图自身。
    static func toolbarItemContainer(for itemView: NSView) -> NSView {
        if let superview = itemView.superview,
           String(describing: type(of: superview)).contains("NSToolbarItemViewer") {
            return superview
        }
        return itemView
    }

    /// 查找包含工具栏项的标题栏 / 工具栏布局根视图，仅重排工具栏子树而不打扰正文内容区。
    static func enclosingToolbarLayoutRoot(for view: NSView) -> NSView? {
        var matched: NSView?
        var current = view.superview
        while let candidate = current {
            let typeName = String(describing: type(of: candidate))
            if typeName.contains("NSToolbarView") || typeName.contains("NSTitlebarView") {
                matched = candidate
            }
            current = candidate.superview
        }
        return matched
    }

    /// 在包含原生 `NSSplitViewController` 侧栏的窗口中同步系统 `.sidebarTrackingSeparator`：
    /// - 左侧栏展开时紧贴最后一个 `left-*` 项之后插入，使 `left-panel`/`left-tools`/`left-add` 归属左侧栏区域；
    /// - 左侧栏收起时移除，确保 `left-panel` 始终停留在红绿灯右侧可见且可重新展开。
    @discardableResult
    static func synchronizeSidebarTrackingSeparator(in window: NSWindow, leftShown: Bool) -> Bool {
        guard let toolbar = window.toolbar,
              window.styleMask.contains(.fullSizeContentView) else { return false }
        var changed = false
        for item in toolbar.items where leadingAnchorIdentifiers.contains(item.itemIdentifier.rawValue) {
            if item.isNavigational {
                item.isNavigational = false
                changed = true
            }
        }
        let existingIndex = toolbar.items.firstIndex {
            $0.itemIdentifier == .sidebarTrackingSeparator
        }
        guard leftShown else {
            if let existingIndex {
                toolbar.removeItem(at: existingIndex)
                return true
            }
            return changed
        }
        let lastLeadingIndex = toolbar.items.lastIndex {
            leadingAnchorIdentifiers.contains($0.itemIdentifier.rawValue)
        }
        guard let lastLeadingIndex else { return changed }
        if let existingIndex {
            if existingIndex == lastLeadingIndex + 1 {
                return changed
            }
            toolbar.removeItem(at: existingIndex)
            let updatedLastLeading = toolbar.items.lastIndex {
                leadingAnchorIdentifiers.contains($0.itemIdentifier.rawValue)
            } ?? lastLeadingIndex
            toolbar.insertItem(withItemIdentifier: .sidebarTrackingSeparator, at: updatedLastLeading + 1)
            return true
        }
        toolbar.insertItem(withItemIdentifier: .sidebarTrackingSeparator, at: lastLeadingIndex + 1)
        return true
    }

    static func hasSidebarTrackingSeparator(in window: NSWindow) -> Bool {
        window.toolbar?.items.contains { $0.itemIdentifier == .sidebarTrackingSeparator } ?? false
    }

    /// 当窗口放大/缩小、侧栏改宽或工具数变更未触发工具栏项增删时，SwiftUI `ToolbarItemHostingView` 的 `intrinsicContentSize`
    /// 更新后，`NSToolbarItemViewer` 容器可能停留在旧宽度；这里通过公开 AppKit 约束与布局失效路径同步容器尺寸。
    @discardableResult
    static func synchronizeToolbarItemContainers(
        in window: NSWindow,
        itemIdentifiers: [String] = resizableItemIdentifiers,
        expectedWidths: [String: CGFloat] = [:]
    ) -> Bool {
        guard let toolbar = window.toolbar else { return false }
        var synchronized = false
        var needsThemeToolbarPass = false
        for identifier in itemIdentifiers {
            guard let item = toolbar.items.first(where: { $0.itemIdentifier.rawValue == identifier }),
                  let itemView = item.view else { continue }
            let container = toolbarItemContainer(for: itemView)
            let intrinsicWidth = itemView.intrinsicContentSize.width
            let expectedWidth = expectedWidths[identifier] ?? 0
            let targetWidth = intrinsicWidth > 0 ? intrinsicWidth : expectedWidth
            guard targetWidth > 0 else { continue }
            let clippedToOverflow = itemView.window == nil
            let isAlignment = identifier == "editor-alignment"
            let contentWidthMismatch = abs(itemView.frame.width - targetWidth) > 0.5
                || (expectedWidth > 0 && abs(itemView.frame.width - expectedWidth) > 0.5)
            let containerMismatch: Bool
            if container === itemView {
                containerMismatch = false
            } else if isAlignment && targetWidth < minimumAlignmentSpacerWidth {
                containerMismatch = container.bounds.width < itemView.frame.width - 0.5
                    || itemView.frame.minX < -0.5
                    || itemView.frame.maxX > container.bounds.maxX + 0.5
            } else {
                containerMismatch = !isContentConvergedInContainer(
                    containerFrame: container.bounds,
                    contentFrame: itemView.frame,
                    tolerance: 0.5
                )
            }
            guard clippedToOverflow || contentWidthMismatch || containerMismatch else { continue }

            synchronized = true
            if clippedToOverflow { needsThemeToolbarPass = true }
            itemView.invalidateIntrinsicContentSize()
            itemView.needsUpdateConstraints = true
            itemView.updateConstraintsForSubtreeIfNeeded()

            var current: NSView? = itemView
            while let view = current {
                view.needsUpdateConstraints = true
                view.needsLayout = true
                current = view.superview
            }
        }
        guard synchronized else { return false }
        if needsThemeToolbarPass, let themeFrame = window.contentView?.superview {
            markToolbarHierarchyNeedsLayout(in: themeFrame)
            themeFrame.needsUpdateConstraints = true
            themeFrame.needsLayout = true
        }
        window.updateConstraintsIfNeeded()
        window.layoutIfNeeded()
        return true
    }

    private static func markToolbarHierarchyNeedsLayout(in view: NSView) {
        let typeName = String(describing: type(of: view))
        if typeName.contains("NSTitlebar") || typeName.contains("NSToolbar") {
            view.needsUpdateConstraints = true
            view.needsLayout = true
        }
        for subview in view.subviews {
            markToolbarHierarchyNeedsLayout(in: subview)
        }
    }

    /// 计算顶栏标签条的对齐占位、左右安全边界与最大可用宽度，确保在左右侧栏展开/收起、
    /// 拖拽改宽（180–480 pt）、窄窗（900 pt）及中央左 `[</>]` 与右 `[✏️/📖]` 按钮可见时绝不与两侧或自身边界碰撞。
    nonisolated static func computeTabsSpan(
        toolbarWidth: CGFloat,
        leftShown: Bool,
        leftSidebarWidth: CGFloat,
        rightShown: Bool,
        rightSidebarWidth: CGFloat,
        alignedOrigin: CGFloat,
        compactOrigin: CGFloat,
        measuredTrailingClearance: CGFloat,
        sourceModeReservation: CGFloat = 0,
        readEditToggleReservation: CGFloat = 0,
        edgeInset: CGFloat = ChromeMetrics.topbarHorizontalInset
    ) -> TabsSpan {
        let desiredLeft = leftShown ? leftSidebarWidth + edgeInset : compactOrigin
        let alignmentWidth = leftShown ? max(0, desiredLeft - alignedOrigin) : 0
        let leading = leftShown ? max(desiredLeft, alignedOrigin) : compactOrigin
        let desiredRight = rightShown ? rightSidebarWidth + edgeInset : 0
        let trailing = max(desiredRight, measuredTrailingClearance)
        let reservedCenter = max(0, sourceModeReservation) + max(0, readEditToggleReservation)
        let availableWidth = max(1, toolbarWidth - leading - trailing - reservedCenter)
        return TabsSpan(
            alignmentWidth: alignmentWidth,
            leading: leading,
            trailing: trailing,
            availableWidth: availableWidth
        )
    }
}

/// 挂载于窗口层的工具栏测量探针：不依赖 `editor-tabs` 显隐，空标签欢迎页下
/// 也能持续同步 `left-tools` / `right-tools` 容器宽、文字标签显示模式与左右固定顶栏边界。
struct ToolbarProbe: NSViewRepresentable {
    let geometry: ToolbarGeometry
    var leftShown: Bool = true
    var rightShown: Bool = true
    var expectsAlignmentSpacer: Bool = true
    var expectedTabsWidth: CGFloat = 0
    var expectedAlignmentWidth: CGFloat = 0
    var expectedLeftToolsWidth: CGFloat = 0
    var expectedRightToolsWidth: CGFloat = 0
    var trigger: Int = 0
    var showToolbarLabels: Bool? = nil
    var isReading: Bool? = nil

    func makeNSView(context: Context) -> Probe {
        Probe(
            geometry: geometry,
            leftShown: leftShown,
            rightShown: rightShown,
            expectsAlignmentSpacer: expectsAlignmentSpacer,
            expectedTabsWidth: expectedTabsWidth,
            expectedAlignmentWidth: expectedAlignmentWidth,
            expectedLeftToolsWidth: expectedLeftToolsWidth,
            expectedRightToolsWidth: expectedRightToolsWidth,
            showToolbarLabels: showToolbarLabels,
            isReading: isReading
        )
    }

    func updateNSView(_ nsView: Probe, context: Context) {
        nsView.updateExpectedLayout(
            leftShown: leftShown,
            rightShown: rightShown,
            expectsAlignmentSpacer: expectsAlignmentSpacer,
            expectedTabsWidth: expectedTabsWidth,
            expectedAlignmentWidth: expectedAlignmentWidth,
            expectedLeftToolsWidth: expectedLeftToolsWidth,
            expectedRightToolsWidth: expectedRightToolsWidth,
            trigger: trigger,
            showToolbarLabels: showToolbarLabels,
            isReading: isReading
        )
    }

    @MainActor final class Probe: NSView {
        private static let maxConvergenceRetries = 4

        let geometry: ToolbarGeometry
        private var leftShown: Bool
        private var rightShown: Bool
        private var expectsAlignmentSpacer: Bool
        private var expectedTabsWidth: CGFloat
        private var expectedAlignmentWidth: CGFloat
        private var expectedLeftToolsWidth: CGFloat
        private var expectedRightToolsWidth: CGFloat
        private var showToolbarLabels: Bool?
        private var isReading: Bool?
        private var lastTrigger: Int?
        private var pending = false
        private var remainingRetries = 0
        private weak var observedWindow: NSWindow?
        /// 当窗口瞬时缩窄导致工具栏项被 AppKit 临时折入溢出区时，`self.window` 可能短暂变为 `nil`；
        /// 弱引用最近宿主窗口，便于在 SwiftUI 算出新宽度后立即触发工具栏重测并将其恢复可见。
        private weak var lastKnownWindow: NSWindow?
        private nonisolated(unsafe) var resizeObservers: [NSObjectProtocol] = []

        var activeResizeObserverCount: Int { resizeObservers.count }

        init(
            geometry: ToolbarGeometry,
            leftShown: Bool = true,
            rightShown: Bool = true,
            expectsAlignmentSpacer: Bool = true,
            expectedTabsWidth: CGFloat = 0,
            expectedAlignmentWidth: CGFloat = 0,
            expectedLeftToolsWidth: CGFloat = 0,
            expectedRightToolsWidth: CGFloat = 0,
            showToolbarLabels: Bool? = nil,
            isReading: Bool? = nil
        ) {
            self.geometry = geometry
            self.leftShown = leftShown
            self.rightShown = rightShown
            self.expectsAlignmentSpacer = expectsAlignmentSpacer
            self.expectedTabsWidth = expectedTabsWidth
            self.expectedAlignmentWidth = expectedAlignmentWidth
            self.expectedLeftToolsWidth = expectedLeftToolsWidth
            self.expectedRightToolsWidth = expectedRightToolsWidth
            self.showToolbarLabels = showToolbarLabels
            self.isReading = isReading
            super.init(frame: .zero)
            identifier = NSUserInterfaceItemIdentifier("toolbar-geometry-probe")
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        deinit {
            for observer in resizeObservers {
                NotificationCenter.default.removeObserver(observer)
            }
        }

        override func viewWillMove(toWindow newWindow: NSWindow?) {
            super.viewWillMove(toWindow: newWindow)
            if newWindow !== observedWindow {
                removeResizeObservers()
            }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window {
                lastKnownWindow = window
            }
            installResizeObservers(for: window)
            scheduleMeasurement(resetRetries: true)
        }

        override func layout() { super.layout(); scheduleMeasurement(resetRetries: false) }
        override func setFrameOrigin(_ point: NSPoint) { super.setFrameOrigin(point); scheduleMeasurement(resetRetries: false) }
        override func setFrameSize(_ size: NSSize) { super.setFrameSize(size); scheduleMeasurement(resetRetries: false) }

        func updateExpectedLayout(
            leftShown: Bool,
            rightShown: Bool = true,
            expectsAlignmentSpacer: Bool = true,
            expectedTabsWidth: CGFloat,
            expectedAlignmentWidth: CGFloat,
            expectedLeftToolsWidth: CGFloat = 0,
            expectedRightToolsWidth: CGFloat = 0,
            trigger: Int,
            showToolbarLabels: Bool? = nil,
            isReading: Bool? = nil
        ) {
            let changed = self.leftShown != leftShown
                || self.rightShown != rightShown
                || self.expectsAlignmentSpacer != expectsAlignmentSpacer
                || abs(self.expectedTabsWidth - expectedTabsWidth) > 0.25
                || abs(self.expectedAlignmentWidth - expectedAlignmentWidth) > 0.25
                || abs(self.expectedLeftToolsWidth - expectedLeftToolsWidth) > 0.25
                || abs(self.expectedRightToolsWidth - expectedRightToolsWidth) > 0.25
                || self.showToolbarLabels != showToolbarLabels
                || self.isReading != isReading
                || lastTrigger != trigger
            self.leftShown = leftShown
            self.rightShown = rightShown
            self.expectsAlignmentSpacer = expectsAlignmentSpacer
            self.expectedTabsWidth = expectedTabsWidth
            self.expectedAlignmentWidth = expectedAlignmentWidth
            self.expectedLeftToolsWidth = expectedLeftToolsWidth
            self.expectedRightToolsWidth = expectedRightToolsWidth
            self.showToolbarLabels = showToolbarLabels
            self.isReading = isReading
            self.lastTrigger = trigger
            scheduleMeasurement(resetRetries: changed)
        }

        private func removeResizeObservers() {
            for observer in resizeObservers {
                NotificationCenter.default.removeObserver(observer)
            }
            resizeObservers.removeAll()
            observedWindow = nil
        }

        private func installResizeObservers(for targetWindow: NSWindow?) {
            guard targetWindow !== observedWindow else { return }
            removeResizeObservers()
            guard let targetWindow else { return }
            observedWindow = targetWindow
            let names: [Notification.Name] = [
                NSWindow.didResizeNotification,
                NSWindow.didEndLiveResizeNotification,
            ]
            resizeObservers = names.map { name in
                NotificationCenter.default.addObserver(
                    forName: name,
                    object: targetWindow,
                    queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated {
                        self?.scheduleMeasurement(resetRetries: true)
                    }
                }
            }
        }

        func scheduleMeasurement(resetRetries: Bool = true, delay: TimeInterval = 0) {
            if resetRetries {
                remainingRetries = Self.maxConvergenceRetries
            }
            guard !pending else { return }
            pending = true
            // 系统提交本轮工具栏布局后再同步容器与更新 SwiftUI，避免在布局过程中修改状态。
            if delay > 0 {
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                    guard let self else { return }
                    self.pending = false
                    self.measureAndSynchronize()
                }
            } else {
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    self.pending = false
                    self.measureAndSynchronize()
                }
            }
        }

        private static func rectInWindow(_ view: NSView, targetWindow: NSWindow) -> CGRect? {
            guard let hostWindow = view.window else { return nil }
            let local = view.convert(view.bounds, to: nil)
            if hostWindow === targetWindow { return local }
            return targetWindow.convertFromScreen(hostWindow.convertToScreen(local))
        }

        private func measureAndSynchronize() {
            guard let activeWindow = window ?? lastKnownWindow,
                  let toolbar = activeWindow.toolbar else { return }
            let separatorChanged = ToolbarGeometry.synchronizeSidebarTrackingSeparator(
                in: activeWindow, leftShown: leftShown
            )
            let hasNativeSeparator = ToolbarGeometry.hasSidebarTrackingSeparator(in: activeWindow)
            if geometry.usesNativeSidebarTrackingSeparator != hasNativeSeparator {
                geometry.usesNativeSidebarTrackingSeparator = hasNativeSeparator
            }
            if separatorChanged {
                activeWindow.layoutIfNeeded()
            }
            if let showToolbarLabels {
                let desired: NSToolbar.DisplayMode = showToolbarLabels ? .iconAndLabel : .iconOnly
                if toolbar.displayMode != desired {
                    toolbar.displayMode = desired
                }
                ApplicationWorkspace.syncToolbarItemLabels(in: toolbar, isReading: isReading)
            }

            var expectedWidths: [String: CGFloat] = [:]
            if leftShown, expectedLeftToolsWidth > 0 { expectedWidths["left-tools"] = expectedLeftToolsWidth }
            if rightShown, expectedRightToolsWidth > 0 { expectedWidths["right-tools"] = expectedRightToolsWidth }
            if expectedTabsWidth > 0 { expectedWidths["editor-tabs"] = expectedTabsWidth }
            if leftShown, expectsAlignmentSpacer, expectedAlignmentWidth > 0 {
                expectedWidths["editor-alignment"] = expectedAlignmentWidth
            }
            ToolbarGeometry.synchronizeToolbarItemContainers(in: activeWindow, expectedWidths: expectedWidths)

            var needsFollowUp = false
            let visibleItems = toolbar.visibleItems ?? []

            func itemFrames(_ identifier: String) -> ToolbarGeometry.ItemFrames? {
                guard let view = visibleItems.first(where: { $0.itemIdentifier.rawValue == identifier })?.view,
                      let content = Self.rectInWindow(view, targetWindow: activeWindow),
                      let container = Self.rectInWindow(
                          ToolbarGeometry.toolbarItemContainer(for: view), targetWindow: activeWindow
                      ) else { return nil }
                return ToolbarGeometry.ItemFrames(container: container, content: content)
            }

            // 1. 始终从常驻按钮（left-panel / right-panel）测量真实左右固定顶栏占用，空标签页下同样有效。
            let leftPanel = itemFrames("left-panel")
            let leftTools = itemFrames("left-tools")
            if let leftPanel, leftPanel.container.maxX > 0 {
                let leftPanelMaxX = leftPanel.container.maxX
                let leftGap: CGFloat
                if let leftTools, leftTools.container.minX >= leftPanelMaxX {
                    leftGap = min(16, leftTools.container.minX - leftPanelMaxX)
                } else {
                    leftGap = ToolbarGeometry.defaultInterItemGap
                }
                let measuredLeftFixed = ToolbarGeometry.computeFixedChromeWidth(
                    panelClearance: leftPanelMaxX, gap: leftGap, tools: leftTools, panel: leftPanel
                )
                if (90...220).contains(measuredLeftFixed),
                   abs(geometry.leftFixedChromeWidth - measuredLeftFixed) > 0.5 {
                    geometry.leftFixedChromeWidth = measuredLeftFixed
                    needsFollowUp = true
                }
            }
            if leftShown, expectedLeftToolsWidth > 0, let leftTools,
               abs(leftTools.content.width - expectedLeftToolsWidth) > 0.5
                    || ToolbarGeometry.measuredContainerHorizontalPadding(leftTools) == nil {
                needsFollowUp = true
            }

            if let leftTools, let leftAdd = itemFrames("left-add") {
                let width = leftAdd.container.maxX - leftTools.container.maxX
                if width >= ToolbarToolSwitcherLayout.addButtonWidth,
                   abs(geometry.leftAddReservation - width) > 0.5 {
                    geometry.leftAddReservation = width
                    needsFollowUp = true
                }
            }

            let rightTools = itemFrames("right-tools")
            if let rightTools, let rightAdd = itemFrames("right-add") {
                let width = rightTools.container.minX - rightAdd.container.minX
                if width >= ToolbarToolSwitcherLayout.addButtonWidth,
                   abs(geometry.rightAddReservation - width) > 0.5 {
                    geometry.rightAddReservation = width
                    needsFollowUp = true
                }
            }
            if let rightPanel = itemFrames("right-panel"),
               let collapsedClearance = ToolbarGeometry.computeValidatedTrailingClearance(
                   windowWidth: activeWindow.frame.width,
                   items: [.init(id: "right-panel", minX: rightPanel.container.minX, maxX: rightPanel.container.maxX)],
                   identifiers: ["right-panel"]
               ) {
                if abs(geometry.collapsedTrailingClearance - collapsedClearance) > 0.25 {
                    geometry.collapsedTrailingClearance = collapsedClearance
                }
                let rightPanelMinX = rightPanel.container.minX
                let rightGap: CGFloat
                if let rightTools, rightPanelMinX >= rightTools.container.maxX {
                    rightGap = min(16, rightPanelMinX - rightTools.container.maxX)
                } else {
                    rightGap = ToolbarGeometry.defaultInterItemGap
                }
                let measuredRightFixed = ToolbarGeometry.computeFixedChromeWidth(
                    panelClearance: activeWindow.frame.width - rightPanelMinX,
                    gap: rightGap, tools: rightTools, panel: rightPanel
                )
                if (36...160).contains(measuredRightFixed),
                   abs(geometry.rightFixedChromeWidth - measuredRightFixed) > 0.5 {
                    geometry.rightFixedChromeWidth = measuredRightFixed
                    needsFollowUp = true
                }
            }
            if rightShown, expectedRightToolsWidth > 0, let rightTools,
               abs(rightTools.content.width - expectedRightToolsWidth) > 0.5
                    || ToolbarGeometry.measuredContainerHorizontalPadding(rightTools) == nil {
                needsFollowUp = true
            }

            // 2. 更新右侧安全余量：右栏收起时直接使用 collapsedTrailingClearance，右栏展开时测算 rightAnchoredTrailingIdentifiers。
            let trailingItems: [ToolbarGeometry.TrailingItemFrame] = visibleItems.compactMap { item in
                let id = item.itemIdentifier.rawValue
                guard ToolbarGeometry.rightAnchoredTrailingIdentifiers.contains(id),
                      let view = item.view else { return nil }
                let container = ToolbarGeometry.toolbarItemContainer(for: view)
                guard let rect = Self.rectInWindow(container, targetWindow: activeWindow),
                      rect.minX > 0, rect.width > 0 else { return nil }
                return ToolbarGeometry.TrailingItemFrame(id: id, minX: rect.minX, maxX: rect.maxX)
            }
            if !rightShown {
                if abs(geometry.trailingClearance - geometry.collapsedTrailingClearance) > 0.25 {
                    geometry.trailingClearance = geometry.collapsedTrailingClearance
                }
            } else if let clearance = ToolbarGeometry.computeValidatedTrailingClearance(
                windowWidth: activeWindow.frame.width,
                items: trailingItems,
                identifiers: ToolbarGeometry.rightAnchoredTrailingIdentifiers
            ) {
                if abs(geometry.trailingClearance - clearance) > 0.25 {
                    geometry.trailingClearance = clearance
                }
            } else if !trailingItems.isEmpty {
                needsFollowUp = true
            }

            // 3. 测算正文列左缘 `[</>]` 源码模式按钮与右缘 `[✏️/📖]` 读写切换按钮宽度。
            let sourceModeRect: CGRect? = visibleItems
                .first(where: { $0.itemIdentifier.rawValue == "source-mode" })?
                .view
                .flatMap { Self.rectInWindow(ToolbarGeometry.toolbarItemContainer(for: $0), targetWindow: activeWindow) }
            if let sourceModeRect, sourceModeRect.width > 0 {
                let reservation = min(72, max(44, ceil(sourceModeRect.width) + 8))
                if abs(geometry.sourceModeReservation - reservation) > 0.5 {
                    geometry.sourceModeReservation = reservation
                }
            }
            if let readEditView = visibleItems.first(where: { $0.itemIdentifier.rawValue == "read-edit-toggle" })?.view,
               let readEditRect = Self.rectInWindow(ToolbarGeometry.toolbarItemContainer(for: readEditView), targetWindow: activeWindow),
               readEditRect.width > 0 {
                let reservation = min(72, max(44, ceil(readEditRect.width) + 8))
                if abs(geometry.readEditToggleReservation - reservation) > 0.5 {
                    geometry.readEditToggleReservation = reservation
                }
            }

            // 4. 若存在标签条，校验并更新对齐起点与项间距（空标签页安全跳过，不影响欢迎页收放与文字标签同步）。
            if let tabsItem = toolbar.items.first(where: { $0.itemIdentifier.rawValue == "editor-tabs" }),
               let tabsItemView = tabsItem.view {
                guard let window = self.window ?? tabsItemView.window else {
                    if remainingRetries > 0 {
                        let retryIndex = Self.maxConvergenceRetries - remainingRetries
                        remainingRetries -= 1
                        scheduleMeasurement(resetRetries: false, delay: retryIndex == 0 ? 0 : 0.016)
                    }
                    return
                }

                let tabsContainer = ToolbarGeometry.toolbarItemContainer(for: tabsItemView)
                if let tabsContainerFrame = Self.rectInWindow(tabsContainer, targetWindow: window),
                   let tabsContentFrame = Self.rectInWindow(tabsItemView, targetWindow: window) {
                    if let toolbarRoot = ToolbarGeometry.enclosingToolbarLayoutRoot(for: tabsItemView),
                       abs(toolbarRoot.frame.width - window.frame.width) > 1.0 {
                        needsFollowUp = true
                    }
                    if expectedTabsWidth > 0,
                       abs(tabsContentFrame.width - expectedTabsWidth) > 1.0
                           || !ToolbarGeometry.isContentConvergedInContainer(
                               containerFrame: tabsContainerFrame,
                               contentFrame: tabsContentFrame
                           ) {
                        needsFollowUp = true
                    }

                    let alignmentView = toolbar.items.first(where: { $0.itemIdentifier.rawValue == "editor-alignment" })?.view
                    let alignmentContainer = alignmentView.map(ToolbarGeometry.toolbarItemContainer(for:))
                    let alignmentContainerFrame = alignmentContainer.flatMap { Self.rectInWindow($0, targetWindow: window) }
                    let alignmentContentFrame = alignmentView.flatMap { Self.rectInWindow($0, targetWindow: window) }
                    if leftShown, expectsAlignmentSpacer, expectedAlignmentWidth > 0,
                       let actualAlignmentWidth = alignmentContentFrame?.width,
                       abs(actualAlignmentWidth - expectedAlignmentWidth) > 1.0 {
                        needsFollowUp = true
                    }
                    let leadingCenterMinX: CGFloat? = {
                        if let sourceModeRect, sourceModeRect.minX < tabsContentFrame.minX {
                            return sourceModeRect.minX
                        }
                        return nil
                    }()
                    let firstCenterMinX = leadingCenterMinX ?? tabsContentFrame.minX
                    if let alignmentContentFrame, firstCenterMinX >= alignmentContentFrame.maxX {
                        let gap = min(16, max(0, firstCenterMinX - alignmentContentFrame.maxX))
                        if abs(geometry.alignmentItemGap - gap) > 0.5 {
                            geometry.alignmentItemGap = gap
                        }
                    }

                    let leadingAnchorMaxX: CGFloat? = visibleItems.compactMap { item -> CGFloat? in
                        guard ToolbarGeometry.leadingAnchorIdentifiers.contains(item.itemIdentifier.rawValue),
                              let view = item.view else { return nil }
                        let container = ToolbarGeometry.toolbarItemContainer(for: view)
                        guard let rect = Self.rectInWindow(container, targetWindow: window), rect.width > 0 else { return nil }
                        return rect.maxX
                    }.max()

                    if let origin = ToolbarGeometry.computeValidatedOrigin(
                        leftShown: leftShown,
                        expectsAlignmentSpacer: expectsAlignmentSpacer,
                        tabsContainerFrame: tabsContainerFrame,
                        tabsContentFrame: tabsContentFrame,
                        alignmentContainerFrame: alignmentContainerFrame,
                        alignmentContentFrame: alignmentContentFrame,
                        leadingAnchorMaxX: leadingAnchorMaxX,
                        leadingCenterMinX: leadingCenterMinX
                    ) {
                        if let aligned = origin.aligned, abs(geometry.alignedOrigin - aligned) > 0.25 {
                            geometry.alignedOrigin = aligned
                        }
                        if let compact = origin.compact, abs(geometry.compactOrigin - compact) > 0.25 {
                            geometry.compactOrigin = compact
                        }
                    } else {
                        needsFollowUp = true
                    }
                } else {
                    needsFollowUp = true
                }
            }

            if needsFollowUp, remainingRetries > 0 {
                let retryIndex = Self.maxConvergenceRetries - remainingRetries
                remainingRetries -= 1
                scheduleMeasurement(resetRetries: false, delay: retryIndex == 0 ? 0 : 0.016)
            }
        }
    }
}

/// 自检读取实际正文与面板坐标；不拦截输入。
struct ContentFrameProbe: NSViewRepresentable {
    let name: String
    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        view.identifier = NSUserInterfaceItemIdentifier(name)
        return view
    }
    func updateNSView(_ nsView: NSView, context: Context) {}
}
