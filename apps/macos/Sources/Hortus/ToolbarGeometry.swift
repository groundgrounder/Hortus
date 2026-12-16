import AppKit
import SwiftUI

@Observable @MainActor
final class ToolbarGeometry {
    nonisolated static let trailingItemIdentifiers: Set<String> = ["source-mode", "right-tools", "right-add", "bottom-panel", "right-panel"]
    nonisolated static let leadingAnchorIdentifiers: Set<String> = ["left-panel", "left-tools", "left-add"]
    nonisolated static let resizableItemIdentifiers: [String] = ["editor-alignment", "editor-tabs"]
    /// AppKit `NSToolbarItemViewer` 的最小容器宽度（macOS 27 实测 36 pt）；
    /// 让 `editor-alignment` 始终不低于该非零宽度，既消除零宽约束告警，也让极窄左侧栏下的右边界精确对齐。
    nonisolated static let minimumAlignmentSpacerWidth: CGFloat = 36
    /// AppKit `NSToolbarItemViewer` 在不同 macOS 版本上可能包裹对称水平系统内边距
    /// （macOS 27 实测 0 pt，macOS 26 实测左右各 4 pt / 合计 8 pt）。
    nonisolated static let maxContainerHorizontalPadding: CGFloat = 16
    /// 首次实测提交前的保守安全起点，避免冷启动时双侧栏收起或左右工具切换胶囊尚未完成测量导致工具栏溢出折叠。
    static let defaultAlignedOrigin: CGFloat = 296
    static let defaultCompactOrigin: CGFloat = 152
    static let defaultTrailingClearance: CGFloat = 264
    var alignedOrigin: CGFloat = defaultAlignedOrigin
    var compactOrigin: CGFloat = defaultCompactOrigin
    var trailingClearance: CGFloat = defaultTrailingClearance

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

    /// 校验右侧工具栏按钮是否已提交到当前窗口右沿；若窗口瞬时改宽/改窄后工具栏尚未收敛，返回 `nil` 防止污染 `trailingClearance`。
    nonisolated static func computeValidatedTrailingClearance(
        windowWidth: CGFloat,
        items: [TrailingItemFrame],
        maxRightEdgeGap: CGFloat = 48
    ) -> CGFloat? {
        guard windowWidth > 0 else { return nil }
        let trailing = items.filter { trailingItemIdentifiers.contains($0.id) }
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
    /// 兼容 macOS 26 的 4+4 pt 与 macOS 27 的 0 pt 系统水平内边距，同时拦截容器冻结导致的负偏移溢出或超额留白。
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

    /// 基于真实 `NSToolbarItemViewer` 容器与内容坐标校验并计算对齐起点；当宿主视图相对容器溢出或尚未收敛时返回 `nil` 拒绝写入。
    nonisolated static func computeValidatedOrigin(
        leftShown: Bool,
        tabsContainerFrame: CGRect,
        tabsContentFrame: CGRect,
        alignmentContainerFrame: CGRect?,
        alignmentContentFrame: CGRect?,
        leadingAnchorMaxX: CGFloat?,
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
            guard let alignmentContainer = alignmentContainerFrame,
                  let alignmentContent = alignmentContentFrame,
                  alignmentContainer.width > 0,
                  alignmentContent.width > 0,
                  alignmentContent.width <= alignmentContainer.width + tolerance,
                  alignmentContent.minX >= alignmentContainer.minX - tolerance,
                  alignmentContent.maxX <= alignmentContainer.maxX + tolerance else {
                return nil
            }
            let origin = tabsContentFrame.minX - alignmentContent.width
            guard origin > 0 else { return nil }
            if let anchorMaxX = leadingAnchorMaxX, origin < anchorMaxX - tolerance {
                return nil
            }
            return ValidatedOrigin(aligned: origin, compact: nil)
        } else {
            guard alignmentContainerFrame == nil else { return nil }
            let origin = tabsContentFrame.minX
            guard origin > 0 else { return nil }
            if let anchorMaxX = leadingAnchorMaxX, origin < anchorMaxX - tolerance {
                return nil
            }
            return ValidatedOrigin(aligned: nil, compact: origin)
        }
    }

    /// 计算 `editor-alignment` 实际提交给 AppKit 的非零占位宽度。
    nonisolated static func effectiveAlignmentSpacerWidth(alignmentWidth: CGFloat) -> CGFloat {
        max(minimumAlignmentSpacerWidth, alignmentWidth)
    }

    /// 扣除 `editor-alignment` 最小非零保底引入的微偏移，使标签条右边界在 `alignmentWidth == 0` 时仍严格守住安全线。
    nonisolated static func effectiveTabsWidth(for span: TabsSpan, leftShown: Bool) -> CGFloat {
        guard leftShown else { return span.availableWidth }
        let extra = effectiveAlignmentSpacerWidth(alignmentWidth: span.alignmentWidth) - span.alignmentWidth
        return max(1, span.availableWidth - extra)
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

    /// 当窗口放大/缩小或侧栏改宽未触发工具栏项增删时，SwiftUI `ToolbarItemHostingView` 的 `intrinsicContentSize`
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
    /// 拖拽改宽（180–480 pt）、窄窗（900 pt）及编辑态显示 `source-mode` 时绝不与两侧按钮重叠裁切。
    nonisolated static func computeTabsSpan(
        toolbarWidth: CGFloat,
        leftShown: Bool,
        leftSidebarWidth: CGFloat,
        rightShown: Bool,
        rightSidebarWidth: CGFloat,
        alignedOrigin: CGFloat,
        compactOrigin: CGFloat,
        measuredTrailingClearance: CGFloat,
        edgeInset: CGFloat = ChromeMetrics.topbarHorizontalInset
    ) -> TabsSpan {
        let desiredLeft = leftShown ? leftSidebarWidth + edgeInset : compactOrigin
        let alignmentWidth = leftShown ? max(0, desiredLeft - alignedOrigin) : 0
        let leading = leftShown ? max(desiredLeft, alignedOrigin) : compactOrigin
        let desiredRight = rightShown ? rightSidebarWidth + edgeInset : 0
        let trailing = max(desiredRight, measuredTrailingClearance)
        let availableWidth = max(1, toolbarWidth - leading - trailing)
        return TabsSpan(
            alignmentWidth: alignmentWidth,
            leading: leading,
            trailing: trailing,
            availableWidth: availableWidth
        )
    }
}

/// 从工具栏的实际布局求水平留白，不假定红绿灯、按钮或系统间距的宽度。
/// 只响应视图布局与窗口缩放通知；全屏显示、拖动和双击完全交给系统标题栏。
struct ToolbarProbe: NSViewRepresentable {
    let geometry: ToolbarGeometry
    var leftShown: Bool = true
    var expectedTabsWidth: CGFloat = 0
    var expectedAlignmentWidth: CGFloat = 0
    var trigger: Int = 0
    var showToolbarLabels: Bool? = nil

    func makeNSView(context: Context) -> Probe {
        Probe(
            geometry: geometry,
            leftShown: leftShown,
            expectedTabsWidth: expectedTabsWidth,
            expectedAlignmentWidth: expectedAlignmentWidth,
            showToolbarLabels: showToolbarLabels
        )
    }

    func updateNSView(_ nsView: Probe, context: Context) {
        nsView.updateExpectedLayout(
            leftShown: leftShown,
            expectedTabsWidth: expectedTabsWidth,
            expectedAlignmentWidth: expectedAlignmentWidth,
            trigger: trigger,
            showToolbarLabels: showToolbarLabels
        )
    }

    @MainActor final class Probe: NSView {
        private static let maxConvergenceRetries = 4

        let geometry: ToolbarGeometry
        private var leftShown: Bool
        private var expectedTabsWidth: CGFloat
        private var expectedAlignmentWidth: CGFloat
        private var showToolbarLabels: Bool?
        private var lastTrigger: Int?
        private var pending = false
        private var remainingRetries = 0
        private weak var observedWindow: NSWindow?
        /// 当窗口瞬时缩窄导致工具栏项被 AppKit 临时折入溢出区时，`self.window` 会短暂变为 `nil`；
        /// 弱引用最近宿主窗口，便于在 SwiftUI 算出新宽度后立即触发工具栏重测并将其恢复可见。
        private weak var lastKnownWindow: NSWindow?
        private nonisolated(unsafe) var resizeObservers: [NSObjectProtocol] = []

        var activeResizeObserverCount: Int { resizeObservers.count }

        init(
            geometry: ToolbarGeometry,
            leftShown: Bool = true,
            expectedTabsWidth: CGFloat = 0,
            expectedAlignmentWidth: CGFloat = 0,
            showToolbarLabels: Bool? = nil
        ) {
            self.geometry = geometry
            self.leftShown = leftShown
            self.expectedTabsWidth = expectedTabsWidth
            self.expectedAlignmentWidth = expectedAlignmentWidth
            self.showToolbarLabels = showToolbarLabels
            super.init(frame: .zero)
            identifier = NSUserInterfaceItemIdentifier("editor-tabs-probe")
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
            expectedTabsWidth: CGFloat,
            expectedAlignmentWidth: CGFloat,
            trigger: Int,
            showToolbarLabels: Bool? = nil
        ) {
            let changed = self.leftShown != leftShown
                || abs(self.expectedTabsWidth - expectedTabsWidth) > 0.25
                || abs(self.expectedAlignmentWidth - expectedAlignmentWidth) > 0.25
                || self.showToolbarLabels != showToolbarLabels
                || lastTrigger != trigger
            self.leftShown = leftShown
            self.expectedTabsWidth = expectedTabsWidth
            self.expectedAlignmentWidth = expectedAlignmentWidth
            self.showToolbarLabels = showToolbarLabels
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
            if let showToolbarLabels {
                let desired: NSToolbar.DisplayMode = showToolbarLabels ? .iconAndLabel : .iconOnly
                if toolbar.displayMode != desired {
                    toolbar.displayMode = desired
                }
                ApplicationWorkspace.syncToolbarItemLabels(in: toolbar)
            }
            guard let tabsItem = toolbar.items.first(where: { $0.itemIdentifier.rawValue == "editor-tabs" }),
                  let tabsItemView = tabsItem.view else { return }

            var expectedWidths: [String: CGFloat] = [:]
            if expectedTabsWidth > 0 { expectedWidths["editor-tabs"] = expectedTabsWidth }
            if leftShown, expectedAlignmentWidth > 0 { expectedWidths["editor-alignment"] = expectedAlignmentWidth }
            ToolbarGeometry.synchronizeToolbarItemContainers(in: activeWindow, expectedWidths: expectedWidths)

            guard let window = self.window ?? tabsItemView.window else {
                if remainingRetries > 0 {
                    let retryIndex = Self.maxConvergenceRetries - remainingRetries
                    remainingRetries -= 1
                    scheduleMeasurement(resetRetries: false, delay: retryIndex == 0 ? 0 : 0.016)
                }
                return
            }

            let tabsContainer = ToolbarGeometry.toolbarItemContainer(for: tabsItemView)
            guard let tabsContainerFrame = Self.rectInWindow(tabsContainer, targetWindow: window),
                  let tabsContentFrame = Self.rectInWindow(tabsItemView, targetWindow: window) else { return }

            var needsFollowUp = false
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
            if leftShown, expectedAlignmentWidth > 0,
               let actualAlignmentWidth = alignmentContentFrame?.width,
               abs(actualAlignmentWidth - expectedAlignmentWidth) > 1.0 {
                needsFollowUp = true
            }

            let leadingAnchorMaxX: CGFloat? = (toolbar.visibleItems ?? []).compactMap { item -> CGFloat? in
                guard ToolbarGeometry.leadingAnchorIdentifiers.contains(item.itemIdentifier.rawValue),
                      let view = item.view else { return nil }
                let container = ToolbarGeometry.toolbarItemContainer(for: view)
                guard let rect = Self.rectInWindow(container, targetWindow: window), rect.width > 0 else { return nil }
                return rect.maxX
            }.max()

            if let origin = ToolbarGeometry.computeValidatedOrigin(
                leftShown: leftShown,
                tabsContainerFrame: tabsContainerFrame,
                tabsContentFrame: tabsContentFrame,
                alignmentContainerFrame: alignmentContainerFrame,
                alignmentContentFrame: alignmentContentFrame,
                leadingAnchorMaxX: leadingAnchorMaxX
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

            let trailingItems: [ToolbarGeometry.TrailingItemFrame] = (toolbar.visibleItems ?? []).compactMap { item in
                guard ToolbarGeometry.trailingItemIdentifiers.contains(item.itemIdentifier.rawValue),
                      let view = item.view else { return nil }
                let container = ToolbarGeometry.toolbarItemContainer(for: view)
                guard let rect = Self.rectInWindow(container, targetWindow: window),
                      rect.minX > 0, rect.width > 0 else { return nil }
                return ToolbarGeometry.TrailingItemFrame(
                    id: item.itemIdentifier.rawValue,
                    minX: rect.minX,
                    maxX: rect.maxX
                )
            }
            if let clearance = ToolbarGeometry.computeValidatedTrailingClearance(
                windowWidth: window.frame.width,
                items: trailingItems
            ) {
                if abs(geometry.trailingClearance - clearance) > 0.25 {
                    geometry.trailingClearance = clearance
                }
            } else if !trailingItems.isEmpty {
                needsFollowUp = true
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
