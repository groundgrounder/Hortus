import AppKit
import SwiftUI

/// 窗口骨架：macOS 27 左右贴边贯通双侧栏与单层 36 pt 悬浮液态玻璃镜像顶栏。
/// 左右侧栏贯穿窗口全高（延伸至顶栏后方，内部内容按顶部安全区让出顶栏并支持柔边滚入顶栏背后）；
/// 主窗 `NSToolbar` 由 `NativeShellSplitView.Controller` 内的 AppKit `ShellToolbarController` 单一独占维护，
/// 彻底消除 SwiftUI `.toolbar` 与分栏追踪分隔符之间的跨层抢权与拖拽跳动。
struct ShellView: View {
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(\.sidebarContrastOverride) private var contrastOverride

    var body: some View {
        ZStack {
            NativeShellSplitView(
                application: application,
                layout: layout,
                workspace: workspace,
                contrastOverride: contrastOverride,
                toolbarSyncToken: toolbarSyncToken
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .ignoresSafeArea()
            edgeDropZones
            QuickOpenOverlay()
        }
        .windowToolbarFullScreenVisibility(.onHover)
        .navigationTitle(workspace.title)
    }

    private var toolbarSyncToken: Int {
        var hasher = Hasher()
        hasher.combine(layout.isShown(.left))
        hasher.combine(layout.isShown(.right))
        hasher.combine(Int((layout.size[.left] ?? 0).rounded()))
        hasher.combine(Int((layout.size[.right] ?? 0).rounded()))
        hasher.combine(layout.lastSelectedTool)
        for region in Region.allCases {
            for group in layout.availableGroups(in: region) {
                hasher.combine(group.id)
                hasher.combine(group.tabs)
                hasher.combine(group.selected)
            }
        }
        hasher.combine(workspace.root)
        hasher.combine(workspace.tabs.count)
        for tab in workspace.tabs {
            hasher.combine(tab.id)
            hasher.combine(tab.path)
            hasher.combine(tab.title)
        }
        hasher.combine(workspace.selected)
        hasher.combine(workspace.current?.document?.isMarkdown)
        hasher.combine(workspace.current?.document?.reading)
        hasher.combine(workspace.current?.document?.sourceMode)
        hasher.combine(application.showToolbarLabels)
        hasher.combine(contrastOverride)
        return hasher.finalize()
    }

    nonisolated static func computeEditorInsets(
        leftShown: Bool,
        leftWidth: CGFloat,
        rightShown: Bool,
        rightWidth: CGFloat
    ) -> EdgeInsets {
        EdgeInsets(
            top: 0,
            leading: leftShown ? leftWidth : 0,
            bottom: 0,
            trailing: rightShown ? rightWidth : 0
        )
    }

    static func editorInsets(for layout: Layout) -> EdgeInsets {
        computeEditorInsets(
            leftShown: layout.isShown(.left),
            leftWidth: layout.size[.left] ?? 0,
            rightShown: layout.isShown(.right),
            rightWidth: layout.size[.right] ?? 0
        )
    }

    /// 拖动时，隐藏或空着的区域在窗口边缘显示落点
    @ViewBuilder private var edgeDropZones: some View {
        if layout.dragging != nil {
            ZStack {
                ForEach(Region.allCases.filter { !layout.isShown($0) }) { edgeZone($0) }
            }
            .padding(8)
        }
    }

    private static let edgeZoneWidth: CGFloat = 220

    private func edgeZone(_ region: Region) -> some View {
        Text(L10n.string("Move to %@", region.title))
            .font(.callout.weight(.medium)).foregroundStyle(.tint)
            .frame(maxWidth: Self.edgeZoneWidth, maxHeight: .infinity)
            .modifier(DropZone(name: "edge:" + region.rawValue, enabled: true, idleVisible: true,
                               shape: .rect(cornerRadius: 16, style: .continuous)) { layout.moveToRegion($0, region) })
            .frame(maxWidth: .infinity, maxHeight: .infinity,
                   alignment: region == .left ? .leading : .trailing)
    }
}

private struct ShellSidebarPane: View {
    let region: Region
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let contrastOverride: Bool

    var body: some View {
        RegionView(region: region)
            .background {
                if region == .left {
                    ContentFrameProbe(name: "left-panel")
                }
            }
            .environment(\.sidebarContrastOverride, contrastOverride)
            .environment(application)
            .environment(layout)
            .environment(workspace)
    }
}

private struct ShellDetailPane: View {
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let contrastOverride: Bool

    var body: some View {
        EditorView(insets: .init())
            .background(Color(nsColor: .textBackgroundColor))
            .environment(\.sidebarContrastOverride, contrastOverride)
            .environment(application)
            .environment(layout)
            .environment(workspace)
    }
}

/// AppKit owns the sidebar and inspector glass, dividers, safe areas, collapse behavior,
/// and the window `NSToolbar` with permanent sidebar/inspector tracking separators.
struct NativeShellSplitView: NSViewControllerRepresentable {
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let contrastOverride: Bool
    var toolbarSyncToken: Int = 0

    func makeNSViewController(context: Context) -> Controller {
        Controller(
            left: AnyView(ShellSidebarPane(
                region: .left, application: application, layout: layout, workspace: workspace,
                contrastOverride: contrastOverride
            )),
            detail: AnyView(ShellDetailPane(
                application: application, layout: layout, workspace: workspace,
                contrastOverride: contrastOverride
            )),
            right: AnyView(ShellSidebarPane(
                region: .right, application: application, layout: layout, workspace: workspace,
                contrastOverride: contrastOverride
            )),
            layout: layout,
            application: application,
            workspace: workspace,
            contrastOverride: contrastOverride
        )
    }

    func updateNSViewController(_ controller: Controller, context: Context) {
        controller.sync(layout: layout, contrastOverride: contrastOverride)
    }

    func sizeThatFits(
        _ proposal: ProposedViewSize,
        nsViewController: Controller,
        context: Context
    ) -> CGSize? {
        let contentSize = nsViewController.view.window?.contentView?.bounds.size
        let frameSize = nsViewController.view.window?.frame.size
        let fallbackWidth = [contentSize?.width, frameSize?.width, nsViewController.view.bounds.width]
            .compactMap { $0 }
            .first { $0.isFinite && $0 > 0 } ?? 900
        let fallbackHeight = [contentSize?.height, frameSize?.height, nsViewController.view.bounds.height]
            .compactMap { $0 }
            .first { $0.isFinite && $0 > 0 } ?? 560
        let width: CGFloat
        if let proposedWidth = proposal.width, proposedWidth.isFinite {
            width = max(0, proposedWidth)
        } else {
            width = fallbackWidth
        }
        let height: CGFloat
        if let proposedHeight = proposal.height, proposedHeight.isFinite {
            height = max(0, proposedHeight)
        } else {
            height = fallbackHeight
        }
        return CGSize(width: width, height: height)
    }

    @MainActor
    final class Controller: NSSplitViewController {
        private static let minimumReadyWidth: CGFloat = 400
        private static let settledInitialWidth: CGFloat = 800
        nonisolated static let minimumDetailWidth: CGFloat = 260

        struct DividerDragEventSnapshot {
            let window: NSWindow?
            let type: NSEvent.EventType
            let leftMouseButtonPressed: Bool
        }

        private let leftHost: NSHostingController<AnyView>
        private let detailHost: NSHostingController<AnyView>
        private let rightHost: NSHostingController<AnyView>
        private weak var model: Layout?
        private var applyingState = false
        private var hasAppliedInitialLayout = false
        private var hasSettledFullWidthLayout = false
        private var userAdjustedWhileNarrow = false
        private var pendingNarrowFallback = false
        private var lastAppliedWidth: CGFloat = 0
        private(set) var isUserDraggingDivider = false
        private var activeDragDividerIndex: Int?
        private var dragStartWidths: [Region: CGFloat] = [:]
        private var dragStartRenderedWidths: [Region: CGFloat] = [:]
        private nonisolated(unsafe) var dragMouseUpMonitor: Any?
        var currentDividerDragEventProvider: (() -> DividerDragEventSnapshot?)?
        private(set) var toolbarController: ShellToolbarController?

        var hostingSizingOptions: [NSHostingSizingOptions] {
            [leftHost.sizingOptions, detailHost.sizingOptions, rightHost.sizingOptions]
        }

        nonisolated static func resolveSidebarWidths(
            totalWidth: CGFloat,
            dividerThickness: CGFloat,
            leftShown: Bool,
            rightShown: Bool,
            requestedLeft: CGFloat,
            requestedRight: CGFloat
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

        init(
            left: AnyView,
            detail: AnyView,
            right: AnyView,
            layout: Layout,
            application: ApplicationWorkspace? = nil,
            workspace: Workspace? = nil,
            contrastOverride: Bool = false
        ) {
            leftHost = NSHostingController(rootView: left)
            detailHost = NSHostingController(rootView: detail)
            rightHost = NSHostingController(rootView: right)
            leftHost.sizingOptions = []
            detailHost.sizingOptions = []
            rightHost.sizingOptions = []
            model = layout
            super.init(nibName: nil, bundle: nil)
            let sidebar = NSSplitViewItem(sidebarWithViewController: leftHost)
            sidebar.minimumThickness = SidebarResizePolicy.minWidth
            sidebar.maximumThickness = SidebarResizePolicy.maxWidth
            sidebar.canCollapse = true
            sidebar.canCollapseFromWindowResize = false
            sidebar.allowsFullHeightLayout = true
            sidebar.automaticallyAdjustsSafeAreaInsets = true
            sidebar.titlebarSeparatorStyle = .none
            sidebar.holdingPriority = .defaultLow + 10

            let detailItem = NSSplitViewItem(viewController: detailHost)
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
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        deinit {
            if let monitor = dragMouseUpMonitor {
                NSEvent.removeMonitor(monitor)
            }
        }

        var isReadyForLiveGeometry: Bool {
            hasAppliedInitialLayout && splitView.bounds.width >= Self.minimumReadyWidth && splitView.arrangedSubviews.count == 3
        }

        func sync(layout: Layout, contrastOverride: Bool = false) {
            model = layout
            toolbarController?.contrastOverride = contrastOverride
            attachToolbarIfNeeded()
            finishDragIfPointerReleased()
            if !isUserDraggingDivider {
                applyLayoutForCurrentWidth(forceIfUnsettled: true)
            }
            toolbarController?.synchronize()
        }

        override func viewWillAppear() {
            super.viewWillAppear()
            attachToolbarIfNeeded()
        }

        override func viewDidLayout() {
            super.viewDidLayout()
            attachToolbarIfNeeded()
            finishDragIfPointerReleased()
            if !isUserDraggingDivider {
                let width = splitView.bounds.width
                let widthChanged = hasAppliedInitialLayout && abs(width - lastAppliedWidth) > 0.5
                if !hasSettledFullWidthLayout || widthChanged {
                    applyLayoutForCurrentWidth(forceIfUnsettled: !hasAppliedInitialLayout)
                }
            }
            toolbarController?.synchronize()
        }

        override func viewDidAppear() {
            super.viewDidAppear()
            attachToolbarIfNeeded()
            if !isUserDraggingDivider {
                applyLayoutForCurrentWidth(forceIfUnsettled: !hasAppliedInitialLayout)
            }
            toolbarController?.synchronize()
        }

        private func attachToolbarIfNeeded() {
            guard let window = view.window else { return }
            toolbarController?.attach(to: window)
        }

        private func applyLayoutForCurrentWidth(forceIfUnsettled: Bool) {
            let width = splitView.bounds.width
            guard width >= Self.minimumReadyWidth else { return }
            if width >= Self.settledInitialWidth {
                let needsInitialSettle = !hasSettledFullWidthLayout && !userAdjustedWhileNarrow
                applyState(force: forceIfUnsettled || needsInitialSettle, markSettled: true)
            } else {
                applyState(force: forceIfUnsettled, markSettled: false)
                scheduleNarrowWindowFallbackIfNeeded()
            }
        }

        private func scheduleNarrowWindowFallbackIfNeeded() {
            guard !hasAppliedInitialLayout, !pendingNarrowFallback else { return }
            pendingNarrowFallback = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { [weak self] in
                guard let self else { return }
                self.pendingNarrowFallback = false
                let width = self.splitView.bounds.width
                guard !self.hasAppliedInitialLayout,
                      width >= Self.minimumReadyWidth else { return }
                if width >= Self.settledInitialWidth {
                    self.applyState(force: true, markSettled: true)
                    self.toolbarController?.synchronize()
                } else if (self.view.window?.minSize.width ?? 0) < Self.settledInitialWidth {
                    // 兼容显式构造的窄测试窗口，不永久卡死在未初始化态，且仍保留后续撑宽时按稳态重排。
                    self.hasAppliedInitialLayout = true
                    self.toolbarController?.synchronize()
                }
            }
        }

        private func currentDragEvent() -> DividerDragEventSnapshot? {
            if let provider = currentDividerDragEventProvider {
                return provider()
            }
            guard let event = NSApp?.currentEvent else { return nil }
            return DividerDragEventSnapshot(
                window: event.window,
                type: event.type,
                leftMouseButtonPressed: (NSEvent.pressedMouseButtons & 1) != 0
            )
        }

        private var canBeginInteractiveDividerDrag: Bool {
            guard !applyingState,
                  hasAppliedInitialLayout,
                  splitView.bounds.width >= Self.minimumReadyWidth,
                  !(view.window?.inLiveResize ?? false),
                  let hostWindow = view.window,
                  let event = currentDragEvent() else {
                return false
            }
            guard event.window === hostWindow else { return false }
            let isPressOrDrag = event.type == .leftMouseDown || event.type == .leftMouseDragged
            return isPressOrDrag && event.leftMouseButtonPressed
        }

        private func finishDragIfPointerReleased() {
            guard isUserDraggingDivider else { return }
            if let event = currentDragEvent() {
                if !event.leftMouseButtonPressed || event.type == .leftMouseUp {
                    endUserDividerDrag(commitCurrentState: true)
                }
            } else if currentDividerDragEventProvider == nil && (NSEvent.pressedMouseButtons & 1) == 0 {
                endUserDividerDrag(commitCurrentState: true)
            }
        }

        private func beginUserDividerDrag() {
            guard !isUserDraggingDivider else { return }
            isUserDraggingDivider = true
            let views = splitView.arrangedSubviews
            if let model {
                if dragStartWidths[.left] == nil, !splitViewItems[0].isCollapsed {
                    dragStartWidths[.left] = model.size[.left] ?? Layout.defaultSidebarWidth
                }
                if dragStartWidths[.right] == nil, !splitViewItems[2].isCollapsed {
                    dragStartWidths[.right] = model.size[.right] ?? Layout.defaultSidebarWidth
                }
            }
            if views.count == 3 {
                dragStartRenderedWidths[.left] = splitViewItems[0].isCollapsed ? 0 : views[0].frame.width
                dragStartRenderedWidths[.right] = splitViewItems[2].isCollapsed ? 0 : views[2].frame.width
            }
            if currentDividerDragEventProvider == nil {
                installDragEndSafetyMonitors()
            }
        }

        private func installDragEndSafetyMonitors() {
            if dragMouseUpMonitor == nil {
                dragMouseUpMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseUp]) { [weak self] event in
                    DispatchQueue.main.async { [weak self] in
                        self?.endUserDividerDrag(commitCurrentState: true)
                    }
                    return event
                }
            }
            RunLoop.main.perform(inModes: [.default]) { [weak self] in
                MainActor.assumeIsolated {
                    guard let self, self.isUserDraggingDivider else { return }
                    if (NSEvent.pressedMouseButtons & 1) == 0 {
                        self.endUserDividerDrag(commitCurrentState: true)
                    }
                }
            }
        }

        func endUserDividerDrag(commitCurrentState: Bool = false) {
            if let monitor = dragMouseUpMonitor {
                NSEvent.removeMonitor(monitor)
                dragMouseUpMonitor = nil
            }
            guard isUserDraggingDivider else { return }
            if commitCurrentState {
                commitDraggedSplitState()
            }
            isUserDraggingDivider = false
            activeDragDividerIndex = nil
            dragStartWidths.removeAll()
            dragStartRenderedWidths.removeAll()
            toolbarController?.synchronize()
        }

        private func commitDraggedSplitState() {
            guard !applyingState,
                  hasAppliedInitialLayout,
                  splitView.bounds.width >= Self.minimumReadyWidth,
                  let model else { return }
            let views = splitView.arrangedSubviews
            guard views.count == 3 else { return }
            if !hasSettledFullWidthLayout {
                userAdjustedWhileNarrow = true
            }
            let leftCollapsed = splitViewItems[0].isCollapsed
            let rightCollapsed = splitViewItems[2].isCollapsed
            let leftWidth = min(max(views[0].frame.width, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
            let rightWidth = min(max(views[2].frame.width, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
            let leftRestore = dragStartWidths[.left]
            let rightRestore = dragStartWidths[.right]
            let leftMoved = activeDragDividerIndex == 0
                || leftCollapsed
                || abs((dragStartRenderedWidths[.left] ?? leftWidth) - leftWidth) > 0.5
            let rightMoved = activeDragDividerIndex == 1
                || rightCollapsed
                || abs((dragStartRenderedWidths[.right] ?? rightWidth) - rightWidth) > 0.5

            if leftMoved {
                if leftCollapsed {
                    if model.isShown(.left) {
                        if let restore = leftRestore {
                            model.size[.left] = min(max(restore, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
                        }
                        model.visible[.left] = false
                    }
                } else {
                    if !model.isShown(.left), !model.availableGroups(in: .left).isEmpty {
                        model.visible[.left] = true
                    }
                    if abs((model.size[.left] ?? 0) - leftWidth) > 0.5 {
                        model.size[.left] = leftWidth
                    }
                }
            }
            if rightMoved {
                if rightCollapsed {
                    if model.isShown(.right) {
                        if let restore = rightRestore {
                            model.size[.right] = min(max(restore, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
                        }
                        model.visible[.right] = false
                    }
                } else {
                    if !model.isShown(.right), !model.availableGroups(in: .right).isEmpty {
                        model.visible[.right] = true
                    }
                    if abs((model.size[.right] ?? 0) - rightWidth) > 0.5 {
                        model.size[.right] = rightWidth
                    }
                }
            }
        }

        override func splitViewWillResizeSubviews(_ notification: Notification) {
            if !isUserDraggingDivider && canBeginInteractiveDividerDrag {
                beginUserDividerDrag()
            }
        }

        override func splitViewDidResizeSubviews(_ notification: Notification) {
            super.splitViewDidResizeSubviews(notification)
            if hasAppliedInitialLayout, splitView.bounds.width >= Self.minimumReadyWidth {
                toolbarController?.synchronize()
            }
            guard !applyingState, hasAppliedInitialLayout else { return }
            if !isUserDraggingDivider && canBeginInteractiveDividerDrag {
                beginUserDividerDrag()
            }
            guard isUserDraggingDivider else { return }
            commitDraggedSplitState()
            if let event = currentDragEvent(),
               event.window === view.window,
               event.type == .leftMouseUp || !event.leftMouseButtonPressed {
                endUserDividerDrag(commitCurrentState: false)
            }
        }

        override func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat,
                                ofSubviewAt dividerIndex: Int) -> CGFloat {
            let totalWidth = splitView.bounds.width
            guard totalWidth >= Self.minimumReadyWidth else { return proposedPosition }
            if !isUserDraggingDivider && canBeginInteractiveDividerDrag {
                beginUserDividerDrag()
            }
            if isUserDraggingDivider {
                activeDragDividerIndex = dividerIndex
            }
            let divider = splitView.dividerThickness
            if dividerIndex == 0 {
                if !applyingState, hasAppliedInitialLayout, isUserDraggingDivider,
                   proposedPosition < SidebarResizePolicy.collapseThreshold {
                    return 0
                }
                let rightOccupied: CGFloat = splitViewItems[2].isCollapsed
                    ? 0
                    : (splitView.arrangedSubviews.count == 3 ? max(SidebarResizePolicy.minWidth, splitView.arrangedSubviews[2].frame.width) + divider : SidebarResizePolicy.minWidth + divider)
                let upper = min(SidebarResizePolicy.maxWidth, max(SidebarResizePolicy.minWidth, totalWidth - rightOccupied - Self.minimumDetailWidth - divider))
                return min(max(proposedPosition, SidebarResizePolicy.minWidth), upper)
            } else {
                let proposedRight = totalWidth - proposedPosition - divider
                if !applyingState, hasAppliedInitialLayout, isUserDraggingDivider,
                   proposedRight < SidebarResizePolicy.collapseThreshold {
                    return totalWidth
                }
                let leftOccupied: CGFloat = splitViewItems[0].isCollapsed
                    ? 0
                    : (splitView.arrangedSubviews.count == 3 ? max(SidebarResizePolicy.minWidth, splitView.arrangedSubviews[0].frame.width) + divider : SidebarResizePolicy.minWidth + divider)
                let maxRight = min(SidebarResizePolicy.maxWidth, max(SidebarResizePolicy.minWidth, totalWidth - leftOccupied - Self.minimumDetailWidth - divider))
                let clampedRight = min(max(proposedRight, SidebarResizePolicy.minWidth), maxRight)
                return totalWidth - clampedRight - divider
            }
        }

        private func applyState(force: Bool, markSettled: Bool) {
            guard !applyingState, !isUserDraggingDivider,
                  let model, splitViewItems.count == 3,
                  splitView.bounds.width >= Self.minimumReadyWidth else { return }
            let totalWidth = splitView.bounds.width
            let divider = splitView.dividerThickness
            let wantLeftCollapsed = !model.isShown(.left)
            let wantRightCollapsed = !model.isShown(.right)
            let resolved = Self.resolveSidebarWidths(
                totalWidth: totalWidth,
                dividerThickness: divider,
                leftShown: !wantLeftCollapsed,
                rightShown: !wantRightCollapsed,
                requestedLeft: model.size[.left] ?? Layout.defaultSidebarWidth,
                requestedRight: model.size[.right] ?? Layout.defaultSidebarWidth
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

            guard force || collapseChanged || leftDelta || rightDelta else {
                lastAppliedWidth = totalWidth
                if markSettled {
                    hasAppliedInitialLayout = true
                    hasSettledFullWidthLayout = true
                }
                return
            }

            applyingState = true
            defer {
                applyingState = false
                lastAppliedWidth = totalWidth
                if markSettled {
                    hasAppliedInitialLayout = true
                    hasSettledFullWidthLayout = true
                }
            }
            if splitViewItems[0].isCollapsed != wantLeftCollapsed {
                splitViewItems[0].isCollapsed = wantLeftCollapsed
            }
            if splitViewItems[2].isCollapsed != wantRightCollapsed {
                splitViewItems[2].isCollapsed = wantRightCollapsed
            }
            let applyLeft = { [self] in
                if !wantLeftCollapsed && (force || collapseChanged || leftDelta) {
                    splitView.setPosition(leftTarget, ofDividerAt: 0)
                }
            }
            let applyRight = { [self] in
                if !wantRightCollapsed && (force || collapseChanged || rightDelta) {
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
        }
    }
}

// MARK: - 主窗 AppKit 单一归属 NSToolbar 控制器

@Observable @MainActor
private final class ToolbarToolsHostModel {
    let region: Region
    var groups: [PanelGroup] = []
    var resolution = ToolbarToolSwitcherLayout.Resolution(
        mode: .compactPicker,
        visibleTools: [],
        overflowTools: [],
        selectedTool: nil,
        capsuleWidth: 36,
        requiredWidth: 36,
        budget: 36
    )
    var contrastOverride = false

    init(region: Region) {
        self.region = region
    }
}

@Observable @MainActor
private final class ToolbarTabsHostModel {
    var maximumWidth: CGFloat = 240
    var contrastOverride = false
}

private struct HostedToolbarToolsView: View {
    let model: ToolbarToolsHostModel
    let activity: ToolbarWindowActivityState
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace

    var body: some View {
        ToolbarToolSwitcher(region: model.region, groups: model.groups, resolution: model.resolution)
            .environment(\.toolbarWindowActivityState, activity)
            .environment(\.sidebarContrastOverride, model.contrastOverride)
            .environment(application)
            .environment(layout)
            .environment(workspace)
    }
}

private struct HostedToolbarTabsView: View {
    let model: ToolbarTabsHostModel
    let activity: ToolbarWindowActivityState
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace

    var body: some View {
        EditorTabs(maximumWidth: model.maximumWidth)
            .background(ContentFrameProbe(name: "editor-tabs-probe"))
            .environment(\.toolbarWindowActivityState, activity)
            .environment(\.sidebarContrastOverride, model.contrastOverride)
            .environment(application)
            .environment(layout)
            .environment(workspace)
    }
}

/// 独立 36×36 pt 顶栏侧栏开关按钮，支持原生工具拖拽落点（拖至侧栏按钮即移入对应侧栏）。
@MainActor
private final class ToolbarDropButton: NSButton {
    let region: Region
    weak var layoutModel: Layout?
    var onDropped: (() -> Void)?

    private static let utf8PlainTextType = NSPasteboard.PasteboardType("public.utf8-plain-text")

    init(region: Region, layout: Layout?, onDropped: @escaping () -> Void) {
        self.region = region
        self.layoutModel = layout
        self.onDropped = onDropped
        super.init(frame: .zero)
        registerForDraggedTypes([.string, Self.utf8PlainTextType])
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    private func draggedTool(from sender: any NSDraggingInfo) -> ToolID? {
        let pasteboard = sender.draggingPasteboard
        let raw = pasteboard.string(forType: .string) ?? pasteboard.string(forType: Self.utf8PlainTextType)
        guard let raw, let tool = ToolID(dragPayload: raw), layoutModel?.locateTool(tool) != nil else { return nil }
        return tool
    }

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        guard draggedTool(from: sender) != nil else { return [] }
        isHighlighted = true
        return .move
    }

    override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        guard draggedTool(from: sender) != nil else { return [] }
        return .move
    }

    override func draggingExited(_ sender: (any NSDraggingInfo)?) {
        isHighlighted = false
    }

    override func draggingEnded(_ sender: any NSDraggingInfo) {
        isHighlighted = false
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        isHighlighted = false
        guard let tool = draggedTool(from: sender), let layoutModel else { return false }
        layoutModel.moveToRegion(tool, region)
        layoutModel.dragging = nil
        onDropped?()
        return true
    }
}

/// 透明零拦截探针视图：在 `+` 原生按钮上挂载 `group-add-<groupID>` 标识供既有自检定位，绝不截获事件。
@MainActor
private final class NonInterceptingProbeView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// 主窗 AppKit `NSToolbar` 单一拥有者与代理：
/// - 永久持有 `.sidebarTrackingSeparator`（dividerIndex 0）与 `.inspectorTrackingSeparator`（dividerIndex 1），
///   拖拽侧栏与跨阈值切换期间零移除重建；
/// - 6 枚独立圆钮均为原生 `NSButton(bezelStyle: .toolbar)`（36×36 pt、原生 ~13–14 pt 模板 SF Symbol、零 16 pt 硬覆写）；
/// - 3 枚复合胶囊宿主（`left-tools` / `editor-tabs` / `right-tools`）复用稳定 `NSHostingView` 与 Auto Layout 宽度约束，
///   实时响应分栏拖拽、窗口缩放、`.iconAndLabel` 切换与窗口活跃态失焦变暗。
@MainActor
final class ShellToolbarController: NSObject, NSToolbarDelegate {
    private enum ItemID {
        static let leftPanel = NSToolbarItem.Identifier("left-panel")
        static let leftTools = NSToolbarItem.Identifier("left-tools")
        static let leftAdd = NSToolbarItem.Identifier("left-add")
        static let sourceMode = NSToolbarItem.Identifier("source-mode")
        static let editorTabs = NSToolbarItem.Identifier("editor-tabs")
        static let readEditToggle = NSToolbarItem.Identifier("read-edit-toggle")
        static let rightAdd = NSToolbarItem.Identifier("right-add")
        static let rightTools = NSToolbarItem.Identifier("right-tools")
        static let rightPanel = NSToolbarItem.Identifier("right-panel")
    }

    private static let buttonSize: CGFloat = ChromeMetrics.topbarTabHeight
    private static let leftInterItemGap: CGFloat = 4
    private static let rightInterItemGap: CGFloat = 8
    private static let addItemSpacing: CGFloat = 8
    private static let leadingTrafficLightX: CGFloat = 96
    private static let trailingEdgeInset: CGFloat = 8

    private weak var splitViewController: NativeShellSplitView.Controller?
    private weak var application: ApplicationWorkspace?
    private weak var layout: Layout?
    private weak var workspace: Workspace?
    private weak var observedWindow: NSWindow?

    let toolbar: NSToolbar
    let activityState = ToolbarWindowActivityState(isActive: false)
    var contrastOverride: Bool {
        didSet {
            guard contrastOverride != oldValue else { return }
            leftToolsModel.contrastOverride = contrastOverride
            rightToolsModel.contrastOverride = contrastOverride
            editorTabsModel.contrastOverride = contrastOverride
            updateSourceModeButtonAppearance()
        }
    }

    private let leftToolsModel = ToolbarToolsHostModel(region: .left)
    private let rightToolsModel = ToolbarToolsHostModel(region: .right)
    private let editorTabsModel = ToolbarTabsHostModel()

    private var buttons: [NSToolbarItem.Identifier: NSButton] = [:]
    private var itemsByID: [NSToolbarItem.Identifier: NSToolbarItem] = [:]
    private var hostViews: [NSToolbarItem.Identifier: NSView] = [:]
    private var hostWidthConstraints: [NSToolbarItem.Identifier: NSLayoutConstraint] = [:]
    private var addGroupProbes: [Region: NonInterceptingProbeView] = [:]

    private nonisolated(unsafe) var windowObservers: [NSObjectProtocol] = []
    private var displayModeObservation: NSKeyValueObservation?
    private var observedVaultRoot: String?
    private var isSynchronizing = false
    private var deferredSyncScheduled = false

    private struct DesiredState {
        let leftShown: Bool
        let rightShown: Bool
        let leftWidth: CGFloat
        let rightWidth: CGFloat
        let leftGroups: [PanelGroup]
        let rightGroups: [PanelGroup]
        let leftResolution: ToolbarToolSwitcherLayout.Resolution?
        let rightResolution: ToolbarToolSwitcherLayout.Resolution?
        let showsSourceMode: Bool
        let showsEditorTabs: Bool
        let showsReadEditToggle: Bool
        let editorTabsWidth: CGFloat
        let isReading: Bool
        let isSourceMode: Bool
    }

    init(
        splitViewController: NativeShellSplitView.Controller,
        application: ApplicationWorkspace,
        layout: Layout,
        workspace: Workspace,
        contrastOverride: Bool
    ) {
        self.splitViewController = splitViewController
        self.application = application
        self.layout = layout
        self.workspace = workspace
        self.contrastOverride = contrastOverride
        leftToolsModel.contrastOverride = contrastOverride
        rightToolsModel.contrastOverride = contrastOverride
        editorTabsModel.contrastOverride = contrastOverride
        toolbar = NSToolbar(identifier: "app.hortus.shell.toolbar.\(UUID().uuidString)")
        super.init()
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        toolbar.displayMode = application.showToolbarLabels ? .iconAndLabel : .iconOnly
        toolbar.delegate = self
        displayModeObservation = toolbar.observe(\.displayMode, options: [.old, .new]) { [weak self] _, change in
            guard change.oldValue != change.newValue else { return }
            MainActor.assumeIsolated {
                self?.synchronize()
                self?.scheduleDeferredSynchronize()
            }
        }
    }

    deinit {
        for observer in windowObservers {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    func attach(to window: NSWindow) {
        if !window.styleMask.contains(.fullSizeContentView) {
            window.styleMask.insert(.fullSizeContentView)
        }
        if window.toolbarStyle != .unified {
            window.toolbarStyle = .unified
        }
        if window.titleVisibility != .hidden {
            window.titleVisibility = .hidden
        }
        if window.titlebarAppearsTransparent {
            window.titlebarAppearsTransparent = false
        }
        if window.titlebarSeparatorStyle != .none {
            window.titlebarSeparatorStyle = .none
        }

        if let application {
            let desiredMode: NSToolbar.DisplayMode = application.showToolbarLabels ? .iconAndLabel : .iconOnly
            if toolbar.displayMode != desiredMode {
                toolbar.displayMode = desiredMode
            }
        }

        if window.toolbar !== toolbar {
            window.toolbar = toolbar
            scheduleUnscrolledFileTreeHeaderSync()
        }

        if observedWindow !== window {
            removeWindowObservers()
            observedWindow = window
            updateWindowActiveState(window.isKeyWindow)
            let names: [Notification.Name] = [
                NSWindow.didBecomeKeyNotification,
                NSWindow.didResignKeyNotification,
                NSWindow.didResizeNotification,
                NSWindow.didEndLiveResizeNotification,
            ]
            windowObservers = names.map { name in
                NotificationCenter.default.addObserver(
                    forName: name,
                    object: window,
                    queue: .main
                ) { [weak self] note in
                    let noteName = note.name
                    MainActor.assumeIsolated {
                        guard let self else { return }
                        switch noteName {
                        case NSWindow.didBecomeKeyNotification:
                            self.updateWindowActiveState(true)
                        case NSWindow.didResignKeyNotification:
                            self.updateWindowActiveState(false)
                        case NSWindow.didResizeNotification, NSWindow.didEndLiveResizeNotification:
                            self.synchronize()
                        default:
                            break
                        }
                    }
                }
            }
        } else {
            updateWindowActiveState(window.isKeyWindow)
        }
    }

    private func removeWindowObservers() {
        for observer in windowObservers {
            NotificationCenter.default.removeObserver(observer)
        }
        windowObservers.removeAll()
        observedWindow = nil
    }

    private func updateWindowActiveState(_ isActive: Bool) {
        if activityState.isActive != isActive {
            activityState.isActive = isActive
        }
        updateSourceModeButtonAppearance()
    }

    private func scheduleDeferredSynchronize() {
        guard !deferredSyncScheduled else { return }
        deferredSyncScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.deferredSyncScheduled = false
            self.synchronize()
            self.syncUnscrolledFileTreeHeaders()
        }
    }

    private func scheduleUnscrolledFileTreeHeaderSync() {
        DispatchQueue.main.async { [weak self] in
            self?.syncUnscrolledFileTreeHeaders()
            DispatchQueue.main.async { [weak self] in
                self?.syncUnscrolledFileTreeHeaders()
            }
        }
    }

    /// 工具栏首次挂载或 `.iconOnly ↔ .iconAndLabel` 切换引起顶栏安全区跃变时，若文件树仍位于顶部静止态，
    /// 在本轮布局提交后向 `FileTreeScrollView` 补发一次 `0` 偏移，避免同帧 `inset -> -inset` 抖动卡住 `fileTreeHeader`。
    private func syncUnscrolledFileTreeHeaders() {
        guard let root = splitViewController?.splitView else { return }
        func visit(_ view: NSView) {
            if let scroll = view as? FileTreeScrollView {
                let offset = max(0, scroll.contentView.bounds.origin.y + scroll.contentInsets.top)
                if offset <= 1.0 {
                    scroll.onScrollOffsetChange?(0)
                }
            }
            for child in view.subviews {
                visit(child)
            }
        }
        visit(root)
    }

    func synchronize() {
        guard !isSynchronizing else { return }
        isSynchronizing = true
        defer { isSynchronizing = false }

        if let application {
            let desiredMode: NSToolbar.DisplayMode = application.showToolbarLabels ? .iconAndLabel : .iconOnly
            if toolbar.displayMode != desiredMode {
                toolbar.displayMode = desiredMode
            }
        }
        if let window = observedWindow {
            updateWindowActiveState(window.isKeyWindow)
        }
        let currentRoot = workspace?.root
        if observedVaultRoot != currentRoot {
            observedVaultRoot = currentRoot
            scheduleUnscrolledFileTreeHeaderSync()
        }

        let desired = computeDesiredState()
        applyHostedModels(desired)
        reconcileToolbarItems(desired)
        updateDynamicButtonStates(desired)
        updateHostWidths(desired)
        ApplicationWorkspace.syncToolbarItemLabels(in: toolbar, isReading: desired.isReading)
    }

    // MARK: - 预算与宽度计算（仅依赖永久锚点 `left-panel` / `right-panel`，零阈值正反馈）

    private func estimatedLabelWidth(_ text: String) -> CGFloat {
        guard toolbar.displayMode == .iconAndLabel, !text.isEmpty else { return 0 }
        let font = NSFont.systemFont(ofSize: 11, weight: .regular)
        return ceil((text as NSString).size(withAttributes: [.font: font]).width) + 8
    }

    private func leftFixedChromeWidth() -> CGFloat {
        let estimatedSlot = max(Self.buttonSize, estimatedLabelWidth(L10n.string("Left Sidebar")))
        let fallback = Self.leadingTrafficLightX + estimatedSlot + Self.leftInterItemGap
        guard observedWindow != nil,
              let panelButton = buttons[ItemID.leftPanel],
              panelButton.window != nil else {
            return fallback
        }
        let container = ToolbarGeometry.toolbarItemContainer(for: panelButton)
        let rect = container.convert(container.bounds, to: nil)
        guard rect.minX >= 60, rect.maxX >= 110, rect.maxX <= 240 else {
            return fallback
        }
        let measured = rect.maxX + Self.leftInterItemGap
        return toolbar.displayMode == .iconAndLabel ? max(measured, fallback - 4) : measured
    }

    private func rightFixedChromeWidth(windowWidth: CGFloat) -> CGFloat {
        let estimatedSlot = max(Self.buttonSize, estimatedLabelWidth(L10n.string("Right Sidebar")))
        let fallback = Self.trailingEdgeInset + estimatedSlot + Self.rightInterItemGap
        guard observedWindow != nil,
              let panelButton = buttons[ItemID.rightPanel],
              panelButton.window != nil else {
            return fallback
        }
        let container = ToolbarGeometry.toolbarItemContainer(for: panelButton)
        let rect = container.convert(container.bounds, to: nil)
        guard rect.maxX >= windowWidth - 28, rect.maxX <= windowWidth + 4, rect.minX > 0 else {
            return fallback
        }
        let measured = (windowWidth - rect.minX) + Self.rightInterItemGap
        return toolbar.displayMode == .iconAndLabel ? max(measured, fallback - 4) : measured
    }

    private func addButtonReservation() -> CGFloat {
        let addSlot = max(ToolbarToolSwitcherLayout.addButtonWidth, estimatedLabelWidth(L10n.string("Add")))
        return addSlot + Self.addItemSpacing
    }

    private func computeDesiredState() -> DesiredState {
        let windowWidth = observedWindow?.frame.width ?? splitViewController?.splitView.bounds.width ?? 1320
        let liveReady = splitViewController?.isReadyForLiveGeometry == true
        let splitItems = splitViewController?.splitViewItems ?? []
        let arranged = splitViewController?.splitView.arrangedSubviews ?? []

        let leftShown: Bool
        let rightShown: Bool
        let leftWidth: CGFloat
        let rightWidth: CGFloat
        if liveReady, splitItems.count == 3, arranged.count == 3 {
            let modelLeftShown = layout?.isShown(.left) ?? true
            let modelRightShown = layout?.isShown(.right) ?? true
            leftShown = !splitItems[0].isCollapsed && modelLeftShown
            rightShown = !splitItems[2].isCollapsed && modelRightShown
            leftWidth = leftShown ? arranged[0].frame.width : 0
            rightWidth = rightShown ? arranged[2].frame.width : 0
        } else {
            leftShown = layout?.isShown(.left) ?? true
            rightShown = layout?.isShown(.right) ?? true
            let resolved = NativeShellSplitView.Controller.resolveSidebarWidths(
                totalWidth: windowWidth,
                dividerThickness: splitViewController?.splitView.dividerThickness ?? 1,
                leftShown: leftShown,
                rightShown: rightShown,
                requestedLeft: layout?.size[.left] ?? Layout.defaultSidebarWidth,
                requestedRight: layout?.size[.right] ?? Layout.defaultSidebarWidth
            )
            leftWidth = resolved.left
            rightWidth = resolved.right
        }

        let leftGroups = leftShown ? (layout?.availableGroups(in: .left) ?? []) : []
        let rightGroups = rightShown ? (layout?.availableGroups(in: .right) ?? []) : []
        let addReservation = addButtonReservation()

        let leftResolution: ToolbarToolSwitcherLayout.Resolution? = leftGroups.isEmpty ? nil : {
            let budget = ToolbarToolSwitcherLayout.availableWidth(
                for: .left,
                sidebarWidth: leftWidth,
                fixedChromeWidth: leftFixedChromeWidth()
            )
            return ToolbarToolSwitcherLayout.resolve(
                availableWidth: budget,
                groupedTools: leftGroups.map(\.tabs),
                selections: leftGroups.map(\.selected),
                active: layout?.lastSelectedTool,
                addReservation: addReservation
            )
        }()

        let rightResolution: ToolbarToolSwitcherLayout.Resolution? = rightGroups.isEmpty ? nil : {
            let budget = ToolbarToolSwitcherLayout.availableWidth(
                for: .right,
                sidebarWidth: rightWidth,
                fixedChromeWidth: rightFixedChromeWidth(windowWidth: windowWidth)
            )
            return ToolbarToolSwitcherLayout.resolve(
                availableWidth: budget,
                groupedTools: rightGroups.map(\.tabs),
                selections: rightGroups.map(\.selected),
                active: layout?.lastSelectedTool,
                addReservation: addReservation
            )
        }()

        let tabs = workspace?.tabs ?? []
        let hasTabs = !tabs.isEmpty
        let document = workspace?.current?.document
        let showsSourceMode = hasTabs && document?.isMarkdown == true
        let showsReadEditToggle = hasTabs && document != nil
        let isReading = document?.reading ?? true
        let isSourceMode = document?.sourceMode ?? false

        let centerLeading = leftShown ? (leftWidth + 12) : (leftFixedChromeWidth() + 8)
        let centerTrailing = windowWidth - (rightShown ? (rightWidth + 12) : (rightFixedChromeWidth(windowWidth: windowWidth) + 8))
        let centerSpan = max(0, centerTrailing - centerLeading)
        let sourceSlot: CGFloat = showsSourceMode
            ? max(44, estimatedLabelWidth(L10n.string("Source")) + 8)
            : 0
        let readEditSlot: CGFloat = showsReadEditToggle
            ? max(44, max(estimatedLabelWidth(L10n.string("Editing")), estimatedLabelWidth(L10n.string("Reading"))) + 8)
            : 0
        let availableTabsSpace = floor(centerSpan - sourceSlot - readEditSlot - 16)
        let maxTabsBudget = max(1, availableTabsSpace)
        let editorTabsWidth = Self.computeEditorTabsWidth(tabs: tabs, maxBudget: maxTabsBudget)

        return DesiredState(
            leftShown: leftShown,
            rightShown: rightShown,
            leftWidth: leftWidth,
            rightWidth: rightWidth,
            leftGroups: leftGroups,
            rightGroups: rightGroups,
            leftResolution: leftResolution,
            rightResolution: rightResolution,
            showsSourceMode: showsSourceMode,
            showsEditorTabs: hasTabs,
            showsReadEditToggle: showsReadEditToggle,
            editorTabsWidth: editorTabsWidth,
            isReading: isReading,
            isSourceMode: isSourceMode
        )
    }

    private static func computeEditorTabsWidth(tabs: [NoteTab], maxBudget: CGFloat) -> CGFloat {
        guard !tabs.isEmpty else { return 0 }
        let horizontalInset: CGFloat = 3
        let innerBudget = max(1, maxBudget - horizontalInset * 2)
        if tabs.count == 1, let only = tabs.first {
            let font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
            let titleWidth = ceil((only.title as NSString).size(withAttributes: [.font: font]).width)
            let single = TopbarTabsLayout.singleTabWidth(availableWidth: innerBudget, titleWidth: titleWidth)
            return min(maxBudget, single + horizontalInset * 2)
        }
        let rail = TopbarTabsLayout.multiRailWidth(tabCount: tabs.count, availableWidth: innerBudget)
        return min(maxBudget, rail + horizontalInset * 2)
    }

    // MARK: - 分区差量协调（永久锁定 `.sidebarTrackingSeparator` / `.inspectorTrackingSeparator` 原位）

    private func reconcileToolbarItems(_ desired: DesiredState) {
        guard let sidebarSepIndex = toolbar.items.firstIndex(where: { $0.itemIdentifier == .sidebarTrackingSeparator }),
              let inspectorSepIndex = toolbar.items.firstIndex(where: { $0.itemIdentifier == .inspectorTrackingSeparator }),
              sidebarSepIndex < inspectorSepIndex else {
            return
        }

        let wantsLeftTools = desired.leftResolution != nil
        let wantsLeftAdd = desired.leftResolution?.mode == .full
        let wantsRightAdd = desired.rightResolution?.mode == .full
        let wantsRightTools = desired.rightResolution != nil

        // 1. 左侧栏区间 [0 ..< sidebarSepIndex]：仅增删 left-tools / left-add，绝不触碰 left-panel 与 .sidebarTrackingSeparator
        reconcilePresence(ItemID.leftAdd, want: wantsLeftAdd) { items in
            items.firstIndex { $0.itemIdentifier == .sidebarTrackingSeparator }
        }
        reconcilePresence(ItemID.leftTools, want: wantsLeftTools) { items in
            if let addIdx = items.firstIndex(where: { $0.itemIdentifier == ItemID.leftAdd }) {
                return addIdx
            }
            return items.firstIndex { $0.itemIdentifier == .sidebarTrackingSeparator }
        }

        // 2. 中间正文列区间 (sidebarSepIndex ..< inspectorSepIndex)：保持双 .flexibleSpace 稳定居中
        reconcilePresence(ItemID.sourceMode, want: desired.showsSourceMode) { items in
            items.firstIndex { $0.itemIdentifier == .sidebarTrackingSeparator }.map { $0 + 1 }
        }
        reconcilePresence(ItemID.editorTabs, want: desired.showsEditorTabs) { items in
            guard let sIdx = items.firstIndex(where: { $0.itemIdentifier == .sidebarTrackingSeparator }),
                  let iIdx = items.firstIndex(where: { $0.itemIdentifier == .inspectorTrackingSeparator }),
                  sIdx < iIdx else { return nil }
            let centerFlex = items.indices.filter {
                $0 > sIdx && $0 < iIdx && items[$0].itemIdentifier == .flexibleSpace
            }
            if let firstFlex = centerFlex.first {
                return firstFlex + 1
            }
            return iIdx
        }
        reconcilePresence(ItemID.readEditToggle, want: desired.showsReadEditToggle) { items in
            items.firstIndex { $0.itemIdentifier == .inspectorTrackingSeparator }
        }

        // 3. 右侧栏区间 (inspectorSepIndex ..< end)：仅在 .flexibleSpace 与 right-panel 间增删 right-add / right-tools
        reconcilePresence(ItemID.rightAdd, want: wantsRightAdd) { items in
            if let toolsIdx = items.firstIndex(where: { $0.itemIdentifier == ItemID.rightTools }) {
                return toolsIdx
            }
            return items.firstIndex { $0.itemIdentifier == ItemID.rightPanel }
        }
        reconcilePresence(ItemID.rightTools, want: wantsRightTools) { items in
            items.firstIndex { $0.itemIdentifier == ItemID.rightPanel }
        }
    }

    private func reconcilePresence(
        _ id: NSToolbarItem.Identifier,
        want: Bool,
        insertionIndex: ([NSToolbarItem]) -> Int?
    ) {
        let existingIndex = toolbar.items.firstIndex { $0.itemIdentifier == id }
        if want {
            if existingIndex == nil, let targetIndex = insertionIndex(toolbar.items) {
                toolbar.insertItem(withItemIdentifier: id, at: targetIndex)
            }
        } else if let existingIndex {
            toolbar.removeItem(at: existingIndex)
        }
    }

    private static func groupsMatch(_ lhs: [PanelGroup], _ rhs: [PanelGroup]) -> Bool {
        guard lhs.count == rhs.count else { return false }
        for (a, b) in zip(lhs, rhs) {
            if a.id != b.id || a.tabs != b.tabs || a.selected != b.selected {
                return false
            }
        }
        return true
    }

    private func applyHostedModels(_ desired: DesiredState) {
        if let leftRes = desired.leftResolution {
            if !Self.groupsMatch(leftToolsModel.groups, desired.leftGroups) {
                leftToolsModel.groups = desired.leftGroups
            }
            if leftToolsModel.resolution != leftRes {
                leftToolsModel.resolution = leftRes
            }
        }
        if let rightRes = desired.rightResolution {
            if !Self.groupsMatch(rightToolsModel.groups, desired.rightGroups) {
                rightToolsModel.groups = desired.rightGroups
            }
            if rightToolsModel.resolution != rightRes {
                rightToolsModel.resolution = rightRes
            }
        }
        if desired.showsEditorTabs, abs(editorTabsModel.maximumWidth - desired.editorTabsWidth) > 0.25 {
            editorTabsModel.maximumWidth = desired.editorTabsWidth
        }
    }

    private func updateHostWidths(_ desired: DesiredState) {
        if let leftRes = desired.leftResolution {
            updateHostWidth(for: ItemID.leftTools, width: max(1, leftRes.capsuleWidth))
        }
        if let rightRes = desired.rightResolution {
            updateHostWidth(for: ItemID.rightTools, width: max(1, rightRes.capsuleWidth))
        }
        if desired.showsEditorTabs {
            updateHostWidth(for: ItemID.editorTabs, width: max(1, desired.editorTabsWidth))
        }
    }

    private func updateHostWidth(for id: NSToolbarItem.Identifier, width: CGFloat) {
        guard let constraint = hostWidthConstraints[id],
              abs(constraint.constant - width) > 0.25 else { return }
        constraint.constant = width
        if let host = hostViews[id] {
            host.invalidateIntrinsicContentSize()
            host.needsUpdateConstraints = true
            host.needsLayout = true
        }
    }

    private func updateDynamicButtonStates(_ desired: DesiredState) {
        if let sourceButton = buttons[ItemID.sourceMode] {
            updateSourceModeButtonAppearance(sourceButton: sourceButton, active: desired.isSourceMode)
        }
        if let readEditButton = buttons[ItemID.readEditToggle] {
            let symbol = desired.isReading ? "pencil" : "book"
            let label = desired.isReading ? L10n.string("Editing") : L10n.string("Reading")
            let axLabel = desired.isReading ? L10n.string("Switch to Editing") : L10n.string("Switch to Reading")
            let help = desired.isReading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E")
            let image = Self.templateSymbol(symbol, description: axLabel)
            if readEditButton.image?.accessibilityDescription != image?.accessibilityDescription
                || readEditButton.toolTip != help {
                readEditButton.image = image
                readEditButton.toolTip = help
                readEditButton.setAccessibilityLabel(axLabel)
            }
            if let item = itemsByID[ItemID.readEditToggle], item.label != label {
                item.label = label
                item.paletteLabel = label
            }
        }
        syncAddGroupProbe(for: .left, groups: desired.leftGroups)
        syncAddGroupProbe(for: .right, groups: desired.rightGroups)
    }

    private func syncAddGroupProbe(for region: Region, groups: [PanelGroup]) {
        guard let probe = addGroupProbes[region] else { return }
        if let first = groups.first {
            probe.identifier = NSUserInterfaceItemIdentifier("group-add-" + first.id.uuidString)
        } else {
            probe.identifier = nil
        }
    }

    private func updateSourceModeButtonAppearance(sourceButton: NSButton? = nil, active: Bool? = nil) {
        guard let button = sourceButton ?? buttons[ItemID.sourceMode] else { return }
        let isActive = active ?? (workspace?.current?.document?.sourceMode ?? false)
        let increased = contrastOverride
            || (observedWindow?.effectiveAppearance.name == .accessibilityHighContrastAqua)
            || (observedWindow?.effectiveAppearance.name == .accessibilityHighContrastDarkAqua)
            || NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
        button.contentTintColor = ChromePalette.nsToolbarActiveAccentTint(
            active: isActive,
            windowActive: activityState.isActive,
            increasedContrast: increased
        )
        button.setAccessibilityValue(isActive ? 1 : 0)
    }

    // MARK: - NSToolbarDelegate

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        let desired = computeDesiredState()
        applyHostedModels(desired)
        var ids: [NSToolbarItem.Identifier] = [ItemID.leftPanel]
        if desired.leftResolution != nil {
            ids.append(ItemID.leftTools)
            if desired.leftResolution?.mode == .full {
                ids.append(ItemID.leftAdd)
            }
        }
        ids.append(.sidebarTrackingSeparator)
        if desired.showsSourceMode {
            ids.append(ItemID.sourceMode)
        }
        ids.append(.flexibleSpace)
        if desired.showsEditorTabs {
            ids.append(ItemID.editorTabs)
        }
        ids.append(.flexibleSpace)
        if desired.showsReadEditToggle {
            ids.append(ItemID.readEditToggle)
        }
        ids.append(.inspectorTrackingSeparator)
        ids.append(.flexibleSpace)
        if desired.rightResolution != nil {
            if desired.rightResolution?.mode == .full {
                ids.append(ItemID.rightAdd)
            }
            ids.append(ItemID.rightTools)
        }
        ids.append(ItemID.rightPanel)
        return ids
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [
            ItemID.leftPanel, ItemID.leftTools, ItemID.leftAdd,
            .sidebarTrackingSeparator,
            ItemID.sourceMode, .flexibleSpace, ItemID.editorTabs, ItemID.readEditToggle,
            .inspectorTrackingSeparator,
            ItemID.rightAdd, ItemID.rightTools, ItemID.rightPanel,
            .space,
        ]
    }

    func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        switch itemIdentifier {
        case .sidebarTrackingSeparator:
            guard let splitView = splitViewController?.splitView else { return nil }
            return NSTrackingSeparatorToolbarItem(
                identifier: .sidebarTrackingSeparator,
                splitView: splitView,
                dividerIndex: 0
            )
        case .inspectorTrackingSeparator:
            guard let splitView = splitViewController?.splitView,
                  splitView.arrangedSubviews.count >= 3 else { return nil }
            return NSTrackingSeparatorToolbarItem(
                identifier: .inspectorTrackingSeparator,
                splitView: splitView,
                dividerIndex: 1
            )
        case ItemID.leftPanel:
            return makeSidebarToggleItem(
                id: itemIdentifier,
                region: .left,
                symbol: "sidebar.left",
                label: L10n.string("Left Sidebar"),
                help: L10n.string("Left Sidebar ⌃⌘S"),
                probeID: "toolbar-left-panel",
                action: #selector(toggleLeftSidebar),
                track: flag
            )
        case ItemID.rightPanel:
            return makeSidebarToggleItem(
                id: itemIdentifier,
                region: .right,
                symbol: "sidebar.right",
                label: L10n.string("Right Sidebar"),
                help: L10n.string("Right Sidebar ⌥⌘I"),
                probeID: "toolbar-right-panel",
                action: #selector(toggleRightSidebar),
                track: flag
            )
        case ItemID.leftAdd:
            return makeAddItem(
                id: itemIdentifier,
                region: .left,
                probeID: "toolbar-left-add",
                action: #selector(openLeftAddMenu(_:)),
                track: flag
            )
        case ItemID.rightAdd:
            return makeAddItem(
                id: itemIdentifier,
                region: .right,
                probeID: "toolbar-right-add",
                action: #selector(openRightAddMenu(_:)),
                track: flag
            )
        case ItemID.sourceMode:
            let item = makeStandardButtonItem(
                id: itemIdentifier,
                symbol: "chevron.left.forwardslash.chevron.right",
                label: L10n.string("Source"),
                accessibilityLabel: L10n.string("Source Mode"),
                accessibilityID: "source-mode-toggle",
                help: L10n.string("Source Mode ⌘/"),
                probeID: "toolbar-source-mode",
                action: #selector(toggleSourceMode),
                track: flag
            )
            if flag, let button = item.view as? NSButton {
                updateSourceModeButtonAppearance(sourceButton: button)
            }
            return item
        case ItemID.readEditToggle:
            let reading = workspace?.current?.document?.reading ?? true
            let item = makeStandardButtonItem(
                id: itemIdentifier,
                symbol: reading ? "pencil" : "book",
                label: reading ? L10n.string("Editing") : L10n.string("Reading"),
                accessibilityLabel: reading ? L10n.string("Switch to Editing") : L10n.string("Switch to Reading"),
                accessibilityID: "read-edit-toggle",
                help: reading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E"),
                probeID: "toolbar-read-edit-toggle",
                action: #selector(toggleReadEditView),
                track: flag
            )
            item.possibleLabels = [L10n.string("Editing"), L10n.string("Reading")]
            return item
        case ItemID.leftTools:
            return makeToolsHostItem(id: itemIdentifier, model: leftToolsModel, track: flag)
        case ItemID.rightTools:
            return makeToolsHostItem(id: itemIdentifier, model: rightToolsModel, track: flag)
        case ItemID.editorTabs:
            return makeEditorTabsHostItem(id: itemIdentifier, track: flag)
        default:
            return nil
        }
    }

    func toolbarDidRemoveItem(_ notification: Notification) {
        guard let item = notification.userInfo?["item"] as? NSToolbarItem else { return }
        let id = item.itemIdentifier
        if itemsByID[id] === item {
            itemsByID.removeValue(forKey: id)
            buttons.removeValue(forKey: id)
            hostViews.removeValue(forKey: id)
            hostWidthConstraints.removeValue(forKey: id)
            if id == ItemID.leftAdd { addGroupProbes.removeValue(forKey: .left) }
            if id == ItemID.rightAdd { addGroupProbes.removeValue(forKey: .right) }
        }
    }

    // MARK: - 控件工厂

    private static func templateSymbol(_ name: String, description: String) -> NSImage? {
        let image = NSImage(systemSymbolName: name, accessibilityDescription: description)
        image?.isTemplate = true
        return image
    }

    private func configureToolbarButton(
        _ button: NSButton,
        symbol: String,
        accessibilityLabel: String,
        accessibilityID: String?,
        help: String,
        probeID: String,
        action: Selector
    ) {
        button.bezelStyle = .toolbar
        button.isBordered = true
        button.imagePosition = .imageOnly
        button.image = Self.templateSymbol(symbol, description: accessibilityLabel)
        button.target = self
        button.action = action
        button.toolTip = help
        button.refusesFirstResponder = true
        button.identifier = NSUserInterfaceItemIdentifier(probeID)
        button.setAccessibilityLabel(accessibilityLabel)
        if let accessibilityID {
            button.setAccessibilityIdentifier(accessibilityID)
        }
        button.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            button.widthAnchor.constraint(equalToConstant: Self.buttonSize),
            button.heightAnchor.constraint(equalToConstant: Self.buttonSize),
        ])
    }

    private func makeStandardButtonItem(
        id: NSToolbarItem.Identifier,
        symbol: String,
        label: String,
        accessibilityLabel: String,
        accessibilityID: String?,
        help: String,
        probeID: String,
        action: Selector,
        track: Bool
    ) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: id)
        let button = NSButton()
        configureToolbarButton(
            button,
            symbol: symbol,
            accessibilityLabel: accessibilityLabel,
            accessibilityID: accessibilityID,
            help: help,
            probeID: probeID,
            action: action
        )
        item.view = button
        item.isBordered = true
        item.isNavigational = false
        item.label = label
        item.paletteLabel = label
        item.toolTip = help
        if track {
            itemsByID[id] = item
            buttons[id] = button
        }
        return item
    }

    private func makeSidebarToggleItem(
        id: NSToolbarItem.Identifier,
        region: Region,
        symbol: String,
        label: String,
        help: String,
        probeID: String,
        action: Selector,
        track: Bool
    ) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: id)
        let button = ToolbarDropButton(region: region, layout: layout) { [weak self] in
            self?.synchronize()
            self?.scheduleDeferredSynchronize()
        }
        configureToolbarButton(
            button,
            symbol: symbol,
            accessibilityLabel: region.title,
            accessibilityID: nil,
            help: help,
            probeID: probeID,
            action: action
        )
        item.view = button
        item.isBordered = true
        item.isNavigational = false
        item.label = label
        item.paletteLabel = label
        item.toolTip = help
        if track {
            itemsByID[id] = item
            buttons[id] = button
        }
        return item
    }

    private func makeAddItem(
        id: NSToolbarItem.Identifier,
        region: Region,
        probeID: String,
        action: Selector,
        track: Bool
    ) -> NSToolbarItem {
        let label = L10n.string("Add")
        let item = makeStandardButtonItem(
            id: id,
            symbol: "plus",
            label: label,
            accessibilityLabel: label,
            accessibilityID: "group-add-button",
            help: label,
            probeID: probeID,
            action: action,
            track: track
        )
        if let button = item.view as? NSButton {
            let probe = NonInterceptingProbeView(frame: .zero)
            probe.translatesAutoresizingMaskIntoConstraints = false
            button.addSubview(probe)
            NSLayoutConstraint.activate([
                probe.leadingAnchor.constraint(equalTo: button.leadingAnchor),
                probe.trailingAnchor.constraint(equalTo: button.trailingAnchor),
                probe.topAnchor.constraint(equalTo: button.topAnchor),
                probe.bottomAnchor.constraint(equalTo: button.bottomAnchor),
            ])
            if let first = layout?.availableGroups(in: region).first {
                probe.identifier = NSUserInterfaceItemIdentifier("group-add-" + first.id.uuidString)
            }
            if track {
                addGroupProbes[region] = probe
            }
        }
        return item
    }

    private func makeToolsHostItem(
        id: NSToolbarItem.Identifier,
        model: ToolbarToolsHostModel,
        track: Bool
    ) -> NSToolbarItem? {
        guard let application, let layout, let workspace else { return nil }
        let item = NSToolbarItem(itemIdentifier: id)
        let host = NSHostingView(
            rootView: HostedToolbarToolsView(
                model: model,
                activity: activityState,
                application: application,
                layout: layout,
                workspace: workspace
            )
        )
        host.translatesAutoresizingMaskIntoConstraints = false
        let widthConstraint = host.widthAnchor.constraint(equalToConstant: max(1, model.resolution.capsuleWidth))
        let heightConstraint = host.heightAnchor.constraint(equalToConstant: Self.buttonSize)
        NSLayoutConstraint.activate([widthConstraint, heightConstraint])
        item.view = host
        item.isBordered = false
        item.isNavigational = false
        let label = L10n.string("Tools")
        item.label = label
        item.paletteLabel = label
        if track {
            itemsByID[id] = item
            hostViews[id] = host
            hostWidthConstraints[id] = widthConstraint
        }
        return item
    }

    private func makeEditorTabsHostItem(
        id: NSToolbarItem.Identifier,
        track: Bool
    ) -> NSToolbarItem? {
        guard let application, let layout, let workspace else { return nil }
        let item = NSToolbarItem(itemIdentifier: id)
        let host = NSHostingView(
            rootView: HostedToolbarTabsView(
                model: editorTabsModel,
                activity: activityState,
                application: application,
                layout: layout,
                workspace: workspace
            )
        )
        host.translatesAutoresizingMaskIntoConstraints = false
        let widthConstraint = host.widthAnchor.constraint(equalToConstant: max(1, editorTabsModel.maximumWidth))
        let heightConstraint = host.heightAnchor.constraint(equalToConstant: Self.buttonSize)
        NSLayoutConstraint.activate([widthConstraint, heightConstraint])
        item.view = host
        item.isBordered = false
        item.isNavigational = false
        item.label = ""
        item.paletteLabel = ""
        if track {
            itemsByID[id] = item
            hostViews[id] = host
            hostWidthConstraints[id] = widthConstraint
        }
        return item
    }

    // MARK: - 交互动作

    @objc private func toggleLeftSidebar() {
        workspace?.toggleRegion(.left)
        synchronize()
        scheduleDeferredSynchronize()
    }

    @objc private func toggleRightSidebar() {
        workspace?.toggleRegion(.right)
        synchronize()
        scheduleDeferredSynchronize()
    }

    @objc private func openLeftAddMenu(_ sender: NSButton) {
        popUpAddMenu(in: .left, from: sender)
    }

    @objc private func openRightAddMenu(_ sender: NSButton) {
        popUpAddMenu(in: .right, from: sender)
    }

    private func popUpAddMenu(in region: Region, from button: NSButton) {
        guard let layout, let workspace else { return }
        let menu = SidebarToolMenu.picker(
            in: region,
            listsTools: false,
            layout: layout,
            workspace: workspace
        ) { [weak self, weak application] in
            SidebarToolMenu.synchronize(application)
            self?.synchronize()
            self?.scheduleDeferredSynchronize()
        }
        menu.popUp(
            positioning: nil,
            at: NSPoint(x: 0, y: button.isFlipped ? button.bounds.maxY : button.bounds.minY),
            in: button
        )
    }

    @objc private func toggleSourceMode() {
        workspace?.toggleSourceMode()
        synchronize()
    }

    @objc private func toggleReadEditView() {
        workspace?.toggleView()
        synchronize()
        scheduleDeferredSynchronize()
    }
}

/// 左右侧栏与单文件大纲抽屉拖窄自动收回策略（纯函数可单测）：
/// - 拖拽结果在 `minWidth...maxWidth`（180...480 pt）内平滑夹紧；
/// - 拉过 180 pt 继续内拖进入临近收回带（120..<155 pt）时给出克制的细缝高亮反馈，松手停在 180 pt 不收回；
/// - 原始目标宽度跨过 `< 120 pt` 阈值时自动收回，并将记忆宽度恢复为本次拖拽前的原始宽度（>= 180 pt）。
enum SidebarResizePolicy {
    nonisolated static let minWidth: CGFloat = 180
    nonisolated static let maxWidth: CGFloat = 480
    nonisolated static let collapseThreshold: CGFloat = 120
    nonisolated static let warningThreshold: CGFloat = 155

    enum Step: Equatable, Sendable {
        case resize(width: CGFloat, approachingCollapse: Bool)
        case collapse(restoredWidth: CGFloat)
    }

    nonisolated static func evaluate(
        startWidth: CGFloat,
        signedDelta: CGFloat,
        minWidth: CGFloat = Self.minWidth,
        maxWidth: CGFloat = Self.maxWidth,
        collapseThreshold: CGFloat = Self.collapseThreshold,
        warningThreshold: CGFloat = Self.warningThreshold
    ) -> Step {
        let raw = startWidth + signedDelta
        if raw < collapseThreshold {
            let restored = min(max(startWidth, minWidth), maxWidth)
            return .collapse(restoredWidth: restored)
        }
        let clamped = min(max(raw, minWidth), maxWidth)
        let approaching = raw < warningThreshold
        return .resize(width: clamped, approachingCollapse: approaching)
    }

    @MainActor
    @discardableResult
    static func apply(
        to layout: Layout,
        region: Region,
        startWidth: CGFloat,
        signedDelta: CGFloat
    ) -> Step {
        let step = evaluate(startWidth: startWidth, signedDelta: signedDelta)
        switch step {
        case let .resize(width, _):
            layout.size[region] = width
        case let .collapse(restoredWidth):
            layout.size[region] = restoredWidth
            layout.visible[region] = false
        }
        return step
    }

    @MainActor
    @discardableResult
    static func apply(
        to controller: StandaloneDocumentController,
        startWidth: CGFloat,
        signedDelta: CGFloat
    ) -> Step {
        let step = evaluate(
            startWidth: startWidth,
            signedDelta: signedDelta,
            minWidth: StandaloneToolbarLayout.minOutlineWidth,
            maxWidth: StandaloneToolbarLayout.maxOutlineWidth
        )
        switch step {
        case let .resize(width, _):
            controller.outlineWidth = width
        case let .collapse(restoredWidth):
            controller.outlineWidth = restoredWidth
            controller.outlineVisible = false
        }
        return step
    }
}

/// 面板之间的缝隙兼作拖动把手（支持拖窄过 180 pt 后继续内拖 `< 120 pt` 自动收回并恢复拖前宽度）
struct ResizeHandle: View {
    @Environment(Layout.self) private var layout
    let region: Region
    let axis: Axis
    let sign: CGFloat
    @State private var start: CGFloat?
    @State private var collapsedInGesture = false

    var body: some View {
        Color.clear
            .frame(width: axis == .horizontal ? 8 : nil, height: axis == .vertical ? 8 : nil)
            .contentShape(Rectangle())
            .pointerStyle(axis == .horizontal ? .columnResize : .rowResize)
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { value in
                        guard !collapsedInGesture else { return }
                        let base = start ?? layout.size[region] ?? (region == .left ? 260 : 250)
                        start = base
                        let delta = axis == .horizontal ? value.translation.width : value.translation.height
                        let step = SidebarResizePolicy.apply(
                            to: layout,
                            region: region,
                            startWidth: base,
                            signedDelta: sign * delta
                        )
                        if case .collapse = step {
                            collapsedInGesture = true
                        }
                    }
                    .onEnded { _ in
                        start = nil
                        collapsedInGesture = false
                    }
            )
            .accessibilityHidden(true)
    }
}
