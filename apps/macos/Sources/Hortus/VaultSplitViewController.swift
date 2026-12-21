import AppKit
import SwiftUI

@Observable @MainActor
final class ShellAppearance {
    var increasedContrast = false
}

private struct ShellSidebarPane: View {
    let region: Region
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let appearance: ShellAppearance

    var body: some View {
        RegionView(region: region)
            .inspectionFrameProbe(region == .left ? "left-panel" : nil)
            .environment(\.sidebarContrastOverride, appearance.increasedContrast)
            .environment(application)
            .environment(layout)
            .environment(workspace)
    }
}

@MainActor
final class VaultSplitViewController: NSSplitViewController {
    nonisolated static let minimumDetailWidth: CGFloat = 260
    let appearance: ShellAppearance
    private let leftHost: NSHostingController<AnyView>
    private let legacyDetailHost: NSHostingController<AnyView>?
    private(set) var noteSplitController: NoteSplitViewController?
    private let rightHost: NSHostingController<AnyView>
    private let model: Layout
    private var applyingState = false
    private var activeDragDividerIndex: Int?
    var isUserDraggingDivider: Bool { activeDragDividerIndex != nil }
    private struct Placement: Equatable {
        let width, left, right: CGFloat
        let paneCount: Int
    }
    private var placement: Placement?
    var isReadyForLiveGeometry: Bool {
        placement != nil && splitView.arrangedSubviews.count == 3 && splitView.bounds.width >= requiredMinWidth
    }
    var requiredMinWidth: CGFloat {
        let side = SidebarResizePolicy.minWidth + splitView.dividerThickness
        return (model.isShown(.left) ? side : 0) + Self.minimumDetailWidth + (model.isShown(.right) ? side : 0)
    }
    var preferredMinimumDetailWidth: CGFloat {
        let count = max(1, noteSplitController?.paneCount ?? 1)
        return NoteSplitPolicy.requiredWidth(paneCount: count, dividerThickness: splitView.dividerThickness)
    }
    private lazy var bridge = ObservationBridge(read: { [weak self] in
        guard let self else { return }
        _ = model.visible
        _ = model.size
        _ = model.groups
        _ = model.lastSelectedTool
        for region in Region.allCases { _ = model.availableGroups(in: region) }
        toolbarController?.observeContent()
    }, sync: { [weak self] in
        guard let self, isViewLoaded, view.window != nil else { return }
        applyState()
        toolbarController?.synchronize()
    })

    convenience init(application: ApplicationWorkspace, record: WindowRecord) {
        let layout = record.layout, workspace = record.workspace
        let appearance = ShellAppearance()
        #if DEBUG
        let contrast = M33aInspection.requestsIncreasedContrast || M33bInspection.requestsIncreasedContrast
        #else
        let contrast = false
        #endif
        func sidebar(_ region: Region) -> AnyView {
            AnyView(ShellSidebarPane(region: region, application: application, layout: layout,
                                     workspace: workspace, appearance: appearance))
        }
        let noteSplit = NoteSplitViewController(
            application: application,
            layout: layout,
            workspace: workspace,
            appearance: appearance
        )
        self.init(
            left: sidebar(.left),
            noteSplit: noteSplit,
            right: sidebar(.right),
            layout: layout,
            application: application,
            workspace: workspace,
            contrastOverride: contrast,
            appearance: appearance
        )
    }

    private(set) var toolbarController: ShellToolbarController?

    var hostingSizingOptions: [NSHostingSizingOptions] {
        let detailOptions = noteSplitController?.hostingSizingOptions
            ?? (legacyDetailHost.map { [$0.sizingOptions] } ?? [])
        return [leftHost.sizingOptions] + detailOptions + [rightHost.sizingOptions]
    }

    nonisolated static func resolveSidebarWidths(
        totalWidth: CGFloat,
        dividerThickness: CGFloat,
        leftShown: Bool,
        rightShown: Bool,
        requestedLeft: CGFloat,
        requestedRight: CGFloat,
        minimumDetailWidth: CGFloat = minimumDetailWidth
    ) -> (left: CGFloat, right: CGFloat) {
        let minW = SidebarResizePolicy.minWidth
        let maxW = SidebarResizePolicy.maxWidth
        let minDetail = minimumDetailWidth
        guard leftShown || rightShown else { return (0, 0) }
        if leftShown && !rightShown {
            let maxLeft = min(maxW, max(minW, floor(totalWidth - minDetail - dividerThickness)))
            return (min(max(requestedLeft, minW), maxLeft), 0)
        }
        if !leftShown && rightShown {
            let maxRight = min(maxW, max(minW, floor(totalWidth - minDetail - dividerThickness)))
            return (0, min(max(requestedRight, minW), maxRight))
        }
        var left = min(max(requestedLeft, minW), maxW)
        var right = min(max(requestedRight, minW), maxW)
        let budget = max(minW * 2, floor(totalWidth - minDetail - dividerThickness * 2))
        let totalRequested = left + right
        if totalRequested > budget {
            let excess = totalRequested - budget
            let leftSlack = max(0, left - minW)
            let rightSlack = max(0, right - minW)
            let totalSlack = leftSlack + rightSlack
            if totalSlack > 0 {
                let initialLeftReduce = min(leftSlack, floor(excess * (leftSlack / totalSlack)))
                let initialRightReduce = min(rightSlack, excess - initialLeftReduce)
                let leftover = excess - initialLeftReduce - initialRightReduce
                let finalLeftReduce = min(leftSlack, initialLeftReduce + leftover)
                let finalRightReduce = min(rightSlack, excess - finalLeftReduce)
                left -= finalLeftReduce
                right -= finalRightReduce
            }
        }
        return (left, right)
    }

    convenience init(
        left: AnyView,
        detail: AnyView,
        right: AnyView,
        layout: Layout,
        application: ApplicationWorkspace? = nil,
        workspace: Workspace? = nil,
        contrastOverride: Bool = false,
        appearance: ShellAppearance = ShellAppearance()
    ) {
        let detailHost = NSHostingController(rootView: detail)
        detailHost.sizingOptions = []
        self.init(
            left: left,
            detailController: detailHost,
            legacyDetailHost: detailHost,
            noteSplit: nil,
            right: right,
            layout: layout,
            application: application,
            workspace: workspace,
            contrastOverride: contrastOverride,
            appearance: appearance
        )
    }

    private convenience init(
        left: AnyView,
        noteSplit: NoteSplitViewController,
        right: AnyView,
        layout: Layout,
        application: ApplicationWorkspace,
        workspace: Workspace,
        contrastOverride: Bool,
        appearance: ShellAppearance
    ) {
        let container = NoteSplitContainerViewController(noteSplitController: noteSplit)
        self.init(
            left: left,
            detailController: container,
            legacyDetailHost: nil,
            noteSplit: noteSplit,
            right: right,
            layout: layout,
            application: application,
            workspace: workspace,
            contrastOverride: contrastOverride,
            appearance: appearance
        )
    }

    private init(
        left: AnyView,
        detailController: NSViewController,
        legacyDetailHost: NSHostingController<AnyView>?,
        noteSplit: NoteSplitViewController?,
        right: AnyView,
        layout: Layout,
        application: ApplicationWorkspace?,
        workspace: Workspace?,
        contrastOverride: Bool,
        appearance: ShellAppearance
    ) {
        leftHost = NSHostingController(rootView: left)
        self.legacyDetailHost = legacyDetailHost
        noteSplitController = noteSplit
        rightHost = NSHostingController(rootView: right)
        leftHost.sizingOptions = []
        rightHost.sizingOptions = []
        self.appearance = appearance
        model = layout
        super.init(nibName: nil, bundle: nil)
        let nativeSplit = HortusSplitView()
        splitView = nativeSplit
        nativeSplit.onDividerDragStateChanged = { [weak self] dragging, index in
            self?.dividerChanged(dragging: dragging, index: index)
        }
        layout.liveSidebarHeight = { [weak self] region in
            guard let self, isViewLoaded, splitView.arrangedSubviews.count == 3 else { return 0 }
            let pane = splitView.arrangedSubviews[region == .left ? 0 : 2]
            return max(0, pane.bounds.height - pane.safeAreaInsets.top)
        }
        let sidebar = NSSplitViewItem(sidebarWithViewController: leftHost)
        sidebar.minimumThickness = SidebarResizePolicy.minWidth
        sidebar.maximumThickness = SidebarResizePolicy.maxWidth
        sidebar.canCollapse = true
        sidebar.canCollapseFromWindowResize = false
        sidebar.allowsFullHeightLayout = true
        sidebar.automaticallyAdjustsSafeAreaInsets = true
        sidebar.titlebarSeparatorStyle = .none
        sidebar.holdingPriority = .defaultLow + 10

        let detailItem = NSSplitViewItem(viewController: detailController)
        detailItem.minimumThickness = Self.minimumDetailWidth
        detailItem.automaticallyAdjustsSafeAreaInsets = true
        detailItem.titlebarSeparatorStyle = .none
        detailItem.holdingPriority = .defaultLow

        let inspector = NSSplitViewItem(inspectorWithViewController: rightHost)
        inspector.minimumThickness = SidebarResizePolicy.minWidth
        inspector.maximumThickness = SidebarResizePolicy.maxWidth
        inspector.canCollapse = true
        inspector.canCollapseFromWindowResize = false
        inspector.allowsFullHeightLayout = true
        inspector.automaticallyAdjustsSafeAreaInsets = true
        inspector.titlebarSeparatorStyle = .none
        inspector.holdingPriority = .defaultLow + 10

        addSplitViewItem(sidebar)
        addSplitViewItem(detailItem)
        addSplitViewItem(inspector)
        splitView.isVertical = true
        splitView.dividerStyle = .thin

        if let application, let workspace {
            toolbarController = ShellToolbarController(
                splitViewController: self,
                application: application,
                layout: layout,
                workspace: workspace,
                contrastOverride: contrastOverride
            )
        }
        noteSplitController?.onPaneFramesChanged = { [weak self] in
            self?.toolbarController?.scheduleGeometrySynchronize()
        }
        noteSplitController?.onPaneCountChanged = { [weak self] in
            self?.placement = nil
            self?.requestSync()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    func requestSync() { bridge.request() }

    override func viewDidAppear() {
        super.viewDidAppear()
        requestSync()
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        if placement?.width != splitView.bounds.width { requestSync() }
    }

    override func splitViewDidResizeSubviews(_ notification: Notification) {
        super.splitViewDidResizeSubviews(notification)
        if !applyingState { requestSync() }
    }

    private func dividerChanged(dragging: Bool, index: Int?) {
        if dragging {
            guard !applyingState, isViewLoaded, view.window != nil, splitView.arrangedSubviews.count == 3,
                  splitView.bounds.width >= requiredMinWidth else { return }
            activeDragDividerIndex = index
            return
        }
        guard let active = activeDragDividerIndex else { return }
        activeDragDividerIndex = nil
        defer { placement = nil; requestSync() }
        guard splitView.arrangedSubviews.count == 3 else { return }
        let pane = active == 0 ? 0 : 2
        let region: Region = active == 0 ? .left : .right
        if splitViewItems[pane].isCollapsed {
            model.visible[region] = false
        } else {
            let width = splitView.arrangedSubviews[pane].frame.width
            model.size[region] = min(SidebarResizePolicy.maxWidth, max(SidebarResizePolicy.minWidth, width))
        }
    }

    override func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat,
                            ofSubviewAt dividerIndex: Int) -> CGFloat {
        let totalWidth = splitView.bounds.width
        guard totalWidth >= requiredMinWidth else { return proposedPosition }
        let divider = splitView.dividerThickness
        let preferredDetail = preferredMinimumDetailWidth
        if dividerIndex == 0 {
            if !applyingState, isUserDraggingDivider,
               proposedPosition < SidebarResizePolicy.collapseThreshold {
                return 0
            }
            let rightOccupied: CGFloat = splitViewItems[2].isCollapsed
                ? 0
                : (splitView.arrangedSubviews.count == 3 ? max(SidebarResizePolicy.minWidth, splitView.arrangedSubviews[2].frame.width) + divider : SidebarResizePolicy.minWidth + divider)
            // 总宽允许时优先保护多栏 260 pt 最小宽；极端窄窗平滑让步至单栏下限，避免锁死或约束冲突。
            let maxWithPreferred = totalWidth - rightOccupied - preferredDetail - divider
            let detailFloor = maxWithPreferred >= SidebarResizePolicy.minWidth
                ? preferredDetail
                : max(Self.minimumDetailWidth, totalWidth - rightOccupied - SidebarResizePolicy.minWidth - divider)
            let upper = min(SidebarResizePolicy.maxWidth, max(SidebarResizePolicy.minWidth, totalWidth - rightOccupied - detailFloor - divider))
            return min(max(proposedPosition, SidebarResizePolicy.minWidth), upper)
        } else {
            let proposedRight = totalWidth - proposedPosition - divider
            if !applyingState, isUserDraggingDivider,
               proposedRight < SidebarResizePolicy.collapseThreshold {
                return totalWidth
            }
            let leftOccupied: CGFloat = splitViewItems[0].isCollapsed
                ? 0
                : (splitView.arrangedSubviews.count == 3 ? max(SidebarResizePolicy.minWidth, splitView.arrangedSubviews[0].frame.width) + divider : SidebarResizePolicy.minWidth + divider)
            let maxWithPreferred = totalWidth - leftOccupied - preferredDetail - divider
            let detailFloor = maxWithPreferred >= SidebarResizePolicy.minWidth
                ? preferredDetail
                : max(Self.minimumDetailWidth, totalWidth - leftOccupied - SidebarResizePolicy.minWidth - divider)
            let maxRight = min(SidebarResizePolicy.maxWidth, max(SidebarResizePolicy.minWidth, totalWidth - leftOccupied - detailFloor - divider))
            let clampedRight = min(max(proposedRight, SidebarResizePolicy.minWidth), maxRight)
            return totalWidth - clampedRight - divider
        }
    }

    private func applyState() {
        guard !applyingState, !isUserDraggingDivider, splitViewItems.count == 3 else { return }
        guard splitView.bounds.width >= requiredMinWidth else { placement = nil; return }
        let totalWidth = splitView.bounds.width
        let divider = splitView.dividerThickness
        let wantLeftCollapsed = !model.isShown(.left)
        let wantRightCollapsed = !model.isShown(.right)
        let paneCount = max(1, noteSplitController?.paneCount ?? 1)
        let resolved = Self.resolveSidebarWidths(
            totalWidth: totalWidth,
            dividerThickness: divider,
            leftShown: !wantLeftCollapsed,
            rightShown: !wantRightCollapsed,
            requestedLeft: model.size[.left] ?? Layout.defaultSidebarWidth,
            requestedRight: model.size[.right] ?? Layout.defaultSidebarWidth,
            minimumDetailWidth: preferredMinimumDetailWidth
        )
        let leftTarget = resolved.left
        let rightTarget = resolved.right

        let collapseChanged = splitViewItems[0].isCollapsed != wantLeftCollapsed
            || splitViewItems[2].isCollapsed != wantRightCollapsed
        let views = splitView.arrangedSubviews
        let currentLeft = views.count == 3 ? views[0].frame.width : 0
        let currentRight = views.count == 3 ? views[2].frame.width : 0
        let leftDelta = !wantLeftCollapsed && abs(currentLeft - leftTarget) > 0.5
        let rightDelta = !wantRightCollapsed && abs(currentRight - rightTarget) > 0.5

        let next = Placement(width: totalWidth, left: leftTarget, right: rightTarget, paneCount: paneCount)
        guard placement != next || collapseChanged else { return }
        placement = next
        guard collapseChanged || leftDelta || rightDelta else { return }
        applyingState = true
        defer { applyingState = false }
        if splitViewItems[0].isCollapsed != wantLeftCollapsed {
            splitViewItems[0].isCollapsed = wantLeftCollapsed
        }
        if splitViewItems[2].isCollapsed != wantRightCollapsed {
            splitViewItems[2].isCollapsed = wantRightCollapsed
        }
        let applyLeft = { [self] in
            if !wantLeftCollapsed && (collapseChanged || leftDelta) {
                splitView.setPosition(leftTarget, ofDividerAt: 0)
            }
        }
        let applyRight = { [self] in
            if !wantRightCollapsed && (collapseChanged || rightDelta) {
                splitView.setPosition(totalWidth - rightTarget - divider, ofDividerAt: 1)
            }
        }
        // 先缩再扩，保证任意中间帧正文列宽均 >= minimumDetailWidth（260 pt），不被另一侧旧宽误夹。
        if leftTarget < currentLeft {
            applyLeft()
            applyRight()
        } else {
            applyRight()
            applyLeft()
        }
        noteSplitController?.requestSync()
    }
}
