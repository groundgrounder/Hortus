import AppKit
import SwiftUI

/// 窗口骨架：macOS 27 左右贴边贯通双侧栏与单层 36 pt 悬浮液态玻璃镜像顶栏。
/// 左右侧栏贯穿窗口全高（延伸至顶栏后方，内部内容按顶部安全区让出顶栏并支持柔边滚入顶栏背后）。
struct ShellView: View {
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    @State private var toolbarWidth: CGFloat = 1320
    @State private var geometry = ToolbarGeometry()

    var body: some View {
        let span = tabsSpan
        let forceLeadingClearance = showsSourceModeButton && !geometry.usesNativeSidebarTrackingSeparator
        let mountsAlignmentSpacer = ToolbarGeometry.shouldMountAlignmentSpacer(
            leftShown: layout.isShown(.left),
            alignmentWidth: span.alignmentWidth,
            alignmentItemGap: geometry.alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        )
        let alignmentSpacerWidth = ToolbarGeometry.effectiveAlignmentSpacerWidth(
            alignmentWidth: span.alignmentWidth,
            alignmentItemGap: geometry.alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        )
        let residualLeadingInset = ToolbarGeometry.residualTabsLeadingInset(
            for: span,
            leftShown: layout.isShown(.left),
            alignmentItemGap: geometry.alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        )
        let effectiveTabsWidth = ToolbarGeometry.effectiveTabsWidth(
            for: span,
            leftShown: layout.isShown(.left),
            alignmentItemGap: geometry.alignmentItemGap,
            forceLeadingClearance: forceLeadingClearance
        )
        let totalTabsItemWidth = residualLeadingInset + effectiveTabsWidth
        ZStack {
            NativeShellSplitView(
                application: application,
                layout: layout,
                workspace: workspace,
                contrastOverride: contrastOverride
            )
            .ignoresSafeArea()
            edgeDropZones
            QuickOpenOverlay()
        }
        // 窗口级工具栏探针脱离 `if !workspace.tabs.isEmpty` 限制，确保空标签欢迎页下收放侧栏与文字标签同步同样生效。
        .background(
            ToolbarProbe(
                geometry: geometry,
                leftShown: layout.isShown(.left),
                rightShown: layout.isShown(.right),
                expectsAlignmentSpacer: mountsAlignmentSpacer,
                expectedTabsWidth: workspace.tabs.isEmpty ? 0 : totalTabsItemWidth,
                expectedAlignmentWidth: mountsAlignmentSpacer ? alignmentSpacerWidth : 0,
                expectedLeftToolsWidth: leftToolsResolution.map { $0.capsuleWidth } ?? 0,
                expectedRightToolsWidth: rightToolsResolution.map { $0.capsuleWidth } ?? 0,
                trigger: toolbarLayoutTrigger,
                showToolbarLabels: application.showToolbarLabels,
                isReading: workspace.current?.document?.reading
            )
        )
        .toolbar { toolbarItems }
        // 去掉标题与工具栏实体底栏，保持紧凑单行原生顶栏；全屏时整行隐藏，指针移到顶部再出现
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .windowToolbarFullScreenVisibility(.onHover)
        .navigationTitle(workspace.title)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { toolbarWidth = $0 }
        .onChange(of: sidebarTopologyTrigger) { _, _ in
            geometry.reconcileForSidebarState(
                leftShown: layout.isShown(.left),
                leftToolsWidth: leftToolsResolution.map { $0.requiredWidth } ?? 0,
                rightShown: layout.isShown(.right),
                rightToolsWidth: rightToolsResolution.map { $0.requiredWidth } ?? 0
            )
            scheduleToolbarSync()
        }
        .onChange(of: toolbarLayoutTrigger) { _, _ in
            scheduleToolbarSync()
        }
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

    /// Markdown 文档在阅读态与编辑态均显示左置 `[</>]` 源码模式按钮；非 Markdown 隐藏。
    private var showsSourceModeButton: Bool {
        workspace.current?.document?.isMarkdown == true
    }

    private var showsReadEditToggleButton: Bool {
        workspace.current?.document != nil
    }

    private var leftToolsResolution: ToolbarToolSwitcherLayout.Resolution? { toolsResolution(in: .left) }
    private var rightToolsResolution: ToolbarToolSwitcherLayout.Resolution? { toolsResolution(in: .right) }

    private func toolsResolution(in region: Region) -> ToolbarToolSwitcherLayout.Resolution? {
        guard layout.isShown(region) else { return nil }
        let groups = layout.availableGroups(in: region)
        let budget = ToolbarToolSwitcherLayout.availableWidth(
            for: region, sidebarWidth: layout.size[region] ?? Layout.defaultSidebarWidth,
            fixedChromeWidth: region == .left ? geometry.leftFixedChromeWidth : geometry.rightFixedChromeWidth
        )
        return ToolbarToolSwitcherLayout.resolve(
            availableWidth: budget, groupedTools: groups.map(\.tabs), selections: groups.map(\.selected),
            active: layout.lastSelectedTool, addReservation: region == .left ? geometry.leftAddReservation : geometry.rightAddReservation
        )
    }

    private var sidebarTopologyTrigger: Int {
        var hasher = Hasher()
        hasher.combine(layout.isShown(.left))
        hasher.combine(layout.isShown(.right))
        hasher.combine(Int((leftToolsResolution?.requiredWidth ?? 0).rounded()))
        hasher.combine(Int((rightToolsResolution?.requiredWidth ?? 0).rounded()))
        for region in Region.allCases {
            for group in layout.availableGroups(in: region) {
                hasher.combine(group.id)
                hasher.combine(group.tabs)
            }
        }
        return hasher.finalize()
    }

    private var toolbarLayoutTrigger: Int {
        let span = tabsSpan
        var hasher = Hasher()
        hasher.combine(sidebarTopologyTrigger)
        hasher.combine(Int((layout.size[.left] ?? 0).rounded()))
        hasher.combine(Int((layout.size[.right] ?? 0).rounded()))
        hasher.combine(layout.availableGroups(in: .left).map(\.selected))
        hasher.combine(layout.availableGroups(in: .right).map(\.selected))
        hasher.combine(workspace.tabs.isEmpty)
        hasher.combine(Int(toolbarWidth.rounded()))
        hasher.combine(Int(span.availableWidth.rounded()))
        hasher.combine(Int(span.alignmentWidth.rounded()))
        hasher.combine(showsSourceModeButton)
        hasher.combine(showsReadEditToggleButton)
        hasher.combine(workspace.current?.document?.reading)
        hasher.combine(workspace.current?.document?.sourceMode)
        hasher.combine(application.showToolbarLabels)
        return hasher.finalize()
    }

    private var tabsSpan: ToolbarGeometry.TabsSpan {
        let leftToolsWidth = leftToolsResolution.map { $0.requiredWidth } ?? 0
        let rightToolsWidth = rightToolsResolution.map { $0.requiredWidth } ?? 0
        return ToolbarGeometry.computeTabsSpan(
            toolbarWidth: toolbarWidth,
            leftShown: layout.isShown(.left),
            leftSidebarWidth: layout.size[.left] ?? 0,
            rightShown: layout.isShown(.right),
            rightSidebarWidth: layout.size[.right] ?? 0,
            alignedOrigin: geometry.effectiveAlignedOrigin(
                leftShown: layout.isShown(.left),
                leftToolsWidth: leftToolsWidth,
                leftSidebarWidth: layout.size[.left] ?? 0
            ),
            compactOrigin: geometry.compactOrigin,
            measuredTrailingClearance: geometry.effectiveTrailingClearance(
                rightShown: layout.isShown(.right),
                rightToolsWidth: rightToolsWidth
            ),
            sourceModeReservation: showsSourceModeButton ? geometry.sourceModeReservation : 0,
            readEditToggleReservation: showsReadEditToggleButton ? geometry.readEditToggleReservation : 0
        )
    }

    private func scheduleToolbarSync() {
        application.syncAllWindowToolbars()
        DispatchQueue.main.async {
            application.syncAllWindowToolbars()
        }
    }

    @ToolbarContentBuilder private var toolbarItems: some ToolbarContent {
        ToolbarItem(id: "left-panel") {
            toggle(.left, symbol: "sidebar.left", help: "Left Sidebar ⌃⌘S")
        }
        if let resolution = leftToolsResolution {
            ToolbarItem(id: "left-tools") {
                ToolbarToolSwitcher(region: .left, groups: layout.availableGroups(in: .left), resolution: resolution)
            }
            .sharedBackgroundVisibility(.hidden)
            if resolution.mode == .full {
                ToolbarItem(id: "left-add") {
                    ToolbarSidebarMenuButton(region: .left, kind: .add)
                }
            }
        }
        if !workspace.tabs.isEmpty {
            let span = tabsSpan
            let forceLeadingClearance = showsSourceModeButton && !geometry.usesNativeSidebarTrackingSeparator
            let mountsAlignmentSpacer = ToolbarGeometry.shouldMountAlignmentSpacer(
                leftShown: layout.isShown(.left),
                alignmentWidth: span.alignmentWidth,
                alignmentItemGap: geometry.alignmentItemGap,
                forceLeadingClearance: forceLeadingClearance
            )
            let alignmentSpacerWidth = ToolbarGeometry.effectiveAlignmentSpacerWidth(
                alignmentWidth: span.alignmentWidth,
                alignmentItemGap: geometry.alignmentItemGap,
                forceLeadingClearance: forceLeadingClearance
            )
            let residualLeadingInset = ToolbarGeometry.residualTabsLeadingInset(
                for: span,
                leftShown: layout.isShown(.left),
                alignmentItemGap: geometry.alignmentItemGap,
                forceLeadingClearance: forceLeadingClearance
            )
            let effectiveTabsWidth = ToolbarGeometry.effectiveTabsWidth(
                for: span,
                leftShown: layout.isShown(.left),
                alignmentItemGap: geometry.alignmentItemGap,
                forceLeadingClearance: forceLeadingClearance
            )
            if mountsAlignmentSpacer {
                ToolbarItem(id: "editor-alignment") {
                    Color.clear.frame(width: alignmentSpacerWidth, height: 1)
                }
                .sharedBackgroundVisibility(.hidden)
            } else if showsSourceModeButton {
                ToolbarSpacer(.fixed)
            }
            if let document = workspace.current?.document, document.isMarkdown {
                ToolbarItem(id: "source-mode") {
                    ToolbarControlButton(
                        systemImage: "chevron.left.forwardslash.chevron.right",
                        accessibilityLabel: L10n.string("Source Mode"),
                        toolbarLabel: L10n.string("Source"),
                        help: L10n.string("Source Mode ⌘/"),
                        accessibilityID: "source-mode-toggle",
                        probeName: "toolbar-source-mode",
                        active: document.sourceMode
                    ) {
                        workspace.toggleSourceMode()
                    }
                }
            }
            ToolbarItem(id: "editor-tabs") {
                EditorTabs(maximumWidth: effectiveTabsWidth)
                    .background(ContentFrameProbe(name: "editor-tabs-probe"))
                    .padding(.leading, residualLeadingInset)
            }
            .sharedBackgroundVisibility(.hidden)
            if let document = workspace.current?.document {
                ToolbarItem(id: "read-edit-toggle") {
                    let reading = document.reading
                    ToolbarControlButton(
                        systemImage: reading ? "pencil" : "book",
                        accessibilityLabel: reading ? L10n.string("Switch to Editing") : L10n.string("Switch to Reading"),
                        toolbarLabel: reading ? L10n.string("Editing") : L10n.string("Reading"),
                        help: reading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E"),
                        accessibilityID: "read-edit-toggle",
                        probeName: "toolbar-read-edit-toggle"
                    ) {
                        workspace.toggleView()
                        scheduleToolbarSync()
                    }
                }
            }
        }
        // 去掉标题后中间没有弹性空间了，要显式撑开，面板按钮才会回到右上角
        ToolbarSpacer(.flexible)
        if let resolution = rightToolsResolution {
            if resolution.mode == .full {
                ToolbarItem(id: "right-add", placement: .primaryAction) {
                    ToolbarSidebarMenuButton(region: .right, kind: .add)
                }
            }
            ToolbarItem(id: "right-tools", placement: .primaryAction) {
                ToolbarToolSwitcher(region: .right, groups: layout.availableGroups(in: .right), resolution: resolution)
            }
            .sharedBackgroundVisibility(.hidden)
        }
        ToolbarItem(id: "right-panel", placement: .primaryAction) {
            toggle(.right, symbol: "sidebar.right", help: "Right Sidebar ⌥⌘I")
        }
    }

    private func toggle(_ region: Region, symbol: String, help: String) -> some View {
        ToolbarControlButton(
            systemImage: symbol,
            accessibilityLabel: region.title,
            help: L10n.string(help),
            probeName: "toolbar-\(region.rawValue)-panel"
        ) {
            workspace.toggleRegion(region)
            scheduleToolbarSync()
        }
        // 也是放置目标：把标签拖到按钮上，就移到这个区域
        .dropDestination(for: String.self) { items, _ in
            guard let raw = items.first, let tool = ToolID(dragPayload: raw), layout.locateTool(tool) != nil else { return }
            layout.moveToRegion(tool, region)
            layout.dragging = nil
            scheduleToolbarSync()
        }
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

/// AppKit owns the sidebar and inspector glass, dividers, safe areas and collapse behavior.
struct NativeShellSplitView: NSViewControllerRepresentable {
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let contrastOverride: Bool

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
            layout: layout
        )
    }

    func updateNSViewController(_ controller: Controller, context: Context) {
        controller.sync(layout: layout)
    }

    @MainActor
    final class Controller: NSSplitViewController {
        private static let minimumReadyWidth: CGFloat = 400
        private static let minimumDetailWidth: CGFloat = 120

        private let leftHost: NSHostingController<AnyView>
        private let detailHost: NSHostingController<AnyView>
        private let rightHost: NSHostingController<AnyView>
        private weak var model: Layout?
        private var applyingState = false
        private var hasAppliedInitialLayout = false
        private var dragStartWidths: [Region: CGFloat] = [:]
        private var toolbarDelegateProxy: ToolbarTrackingSeparatorDelegate?
        private weak var observedToolbar: NSToolbar?

        init(left: AnyView, detail: AnyView, right: AnyView, layout: Layout) {
            leftHost = NSHostingController(rootView: left)
            detailHost = NSHostingController(rootView: detail)
            rightHost = NSHostingController(rootView: right)
            model = layout
            super.init(nibName: nil, bundle: nil)
            let sidebar = NSSplitViewItem(sidebarWithViewController: leftHost)
            sidebar.minimumThickness = SidebarResizePolicy.minWidth
            sidebar.maximumThickness = SidebarResizePolicy.maxWidth
            sidebar.canCollapse = true
            sidebar.canCollapseFromWindowResize = false
            sidebar.allowsFullHeightLayout = true
            sidebar.automaticallyAdjustsSafeAreaInsets = true
            sidebar.holdingPriority = .defaultLow + 10

            let detailItem = NSSplitViewItem(viewController: detailHost)
            detailItem.minimumThickness = Self.minimumDetailWidth
            detailItem.automaticallyAdjustsSafeAreaInsets = true
            detailItem.holdingPriority = .defaultLow

            let inspector = NSSplitViewItem(inspectorWithViewController: rightHost)
            inspector.minimumThickness = SidebarResizePolicy.minWidth
            inspector.maximumThickness = SidebarResizePolicy.maxWidth
            inspector.canCollapse = true
            inspector.canCollapseFromWindowResize = false
            inspector.allowsFullHeightLayout = true
            inspector.automaticallyAdjustsSafeAreaInsets = true
            inspector.holdingPriority = .defaultLow + 10

            addSplitViewItem(sidebar)
            addSplitViewItem(detailItem)
            addSplitViewItem(inspector)
            splitView.isVertical = true
            splitView.dividerStyle = .thin
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        func sync(layout: Layout) {
            model = layout
            guard splitView.bounds.width >= Self.minimumReadyWidth else { return }
            applyState(force: !hasAppliedInitialLayout)
        }

        override func viewDidLayout() {
            super.viewDidLayout()
            installToolbarTrackingDelegateIfNeeded()
            guard !hasAppliedInitialLayout, splitView.bounds.width >= Self.minimumReadyWidth else { return }
            applyState(force: true)
        }

        override func viewDidAppear() {
            super.viewDidAppear()
            installToolbarTrackingDelegateIfNeeded()
        }

        private func installToolbarTrackingDelegateIfNeeded() {
            guard let window = view.window,
                  window.styleMask.contains(.fullSizeContentView),
                  let toolbar = window.toolbar else { return }
            if observedToolbar === toolbar, toolbar.delegate === toolbarDelegateProxy {
                return
            }
            if toolbar.delegate is ToolbarTrackingSeparatorDelegate {
                return
            }
            let proxy = ToolbarTrackingSeparatorDelegate(splitView: splitView, forwarding: toolbar.delegate)
            toolbarDelegateProxy = proxy
            observedToolbar = toolbar
            toolbar.delegate = proxy
            if let model {
                _ = ToolbarGeometry.synchronizeSidebarTrackingSeparator(in: window, leftShown: model.isShown(.left))
            }
        }

        private var isInteractiveDividerEvent: Bool {
            guard let event = NSApp?.currentEvent else { return false }
            let isPointer = event.type == .leftMouseDragged
                || event.type == .leftMouseDown
                || event.type == .leftMouseUp
            return isPointer && !(view.window?.inLiveResize ?? false)
        }

        override func splitViewWillResizeSubviews(_ notification: Notification) {
            guard !applyingState, hasAppliedInitialLayout, isInteractiveDividerEvent, let model else { return }
            if dragStartWidths[.left] == nil, !splitViewItems[0].isCollapsed {
                dragStartWidths[.left] = model.size[.left] ?? Layout.defaultSidebarWidth
            }
            if dragStartWidths[.right] == nil, !splitViewItems[2].isCollapsed {
                dragStartWidths[.right] = model.size[.right] ?? Layout.defaultSidebarWidth
            }
        }

        override func splitViewDidResizeSubviews(_ notification: Notification) {
            super.splitViewDidResizeSubviews(notification)
            guard !applyingState,
                  hasAppliedInitialLayout,
                  splitView.bounds.width >= Self.minimumReadyWidth,
                  isInteractiveDividerEvent,
                  let model else { return }
            let views = splitView.arrangedSubviews
            guard views.count == 3 else { return }
            let eventType = NSApp?.currentEvent?.type
            let leftCollapsed = splitViewItems[0].isCollapsed
            let rightCollapsed = splitViewItems[2].isCollapsed
            let leftWidth = min(max(views[0].frame.width, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
            let rightWidth = min(max(views[2].frame.width, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
            let leftRestore = dragStartWidths[.left]
            let rightRestore = dragStartWidths[.right]
            if eventType == .leftMouseUp {
                dragStartWidths.removeAll()
            }
            Task { @MainActor [weak self, weak model] in
                guard let self, let model, !self.applyingState else { return }
                if leftCollapsed {
                    if model.isShown(.left) {
                        if let restore = leftRestore {
                            model.size[.left] = min(max(restore, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
                        }
                        model.visible[.left] = false
                    }
                } else if abs((model.size[.left] ?? 0) - leftWidth) > 0.5 {
                    model.size[.left] = leftWidth
                }
                if rightCollapsed {
                    if model.isShown(.right) {
                        if let restore = rightRestore {
                            model.size[.right] = min(max(restore, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
                        }
                        model.visible[.right] = false
                    }
                } else if abs((model.size[.right] ?? 0) - rightWidth) > 0.5 {
                    model.size[.right] = rightWidth
                }
            }
        }

        override func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat,
                                ofSubviewAt dividerIndex: Int) -> CGFloat {
            let totalWidth = splitView.bounds.width
            guard totalWidth >= Self.minimumReadyWidth else { return proposedPosition }
            let divider = splitView.dividerThickness
            if dividerIndex == 0 {
                if !applyingState, hasAppliedInitialLayout, isInteractiveDividerEvent,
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
                if !applyingState, hasAppliedInitialLayout, isInteractiveDividerEvent,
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

        private func applyState(force: Bool) {
            guard let model, splitViewItems.count == 3, splitView.bounds.width >= Self.minimumReadyWidth else { return }
            let wantLeftCollapsed = !model.isShown(.left)
            let wantRightCollapsed = !model.isShown(.right)
            let leftTarget = min(max(model.size[.left] ?? Layout.defaultSidebarWidth, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)
            let rightTarget = min(max(model.size[.right] ?? Layout.defaultSidebarWidth, SidebarResizePolicy.minWidth), SidebarResizePolicy.maxWidth)

            let collapseChanged = splitViewItems[0].isCollapsed != wantLeftCollapsed
                || splitViewItems[2].isCollapsed != wantRightCollapsed
            let views = splitView.arrangedSubviews
            let currentLeft = views.count == 3 ? views[0].frame.width : 0
            let currentRight = views.count == 3 ? views[2].frame.width : 0
            let leftDelta = !wantLeftCollapsed && abs(currentLeft - leftTarget) > 0.5
            let rightDelta = !wantRightCollapsed && abs(currentRight - rightTarget) > 0.5

            guard force || collapseChanged || leftDelta || rightDelta else {
                hasAppliedInitialLayout = true
                return
            }

            applyingState = true
            defer {
                applyingState = false
                hasAppliedInitialLayout = true
            }
            if splitViewItems[0].isCollapsed != wantLeftCollapsed {
                splitViewItems[0].isCollapsed = wantLeftCollapsed
            }
            if splitViewItems[2].isCollapsed != wantRightCollapsed {
                splitViewItems[2].isCollapsed = wantRightCollapsed
            }
            let totalWidth = splitView.bounds.width
            let divider = splitView.dividerThickness
            if !wantLeftCollapsed && (force || collapseChanged || leftDelta) {
                splitView.setPosition(leftTarget, ofDividerAt: 0)
            }
            if !wantRightCollapsed && (force || collapseChanged || rightDelta) {
                splitView.setPosition(totalWidth - rightTarget - divider, ofDividerAt: 1)
            }
        }
    }
}

/// 轻量 `NSToolbarDelegate` 转发代理：仅向系统工具栏补齐 `.sidebarTrackingSeparator` /
/// `.inspectorTrackingSeparator` 两个公开分栏追踪分隔项，其余全部原样转发给 SwiftUI 工具栏代理。
@MainActor
private final class ToolbarTrackingSeparatorDelegate: NSObject, NSToolbarDelegate {
    weak var splitView: NSSplitView?
    nonisolated(unsafe) weak var forwarding: (any NSToolbarDelegate)?

    init(splitView: NSSplitView, forwarding: (any NSToolbarDelegate)?) {
        self.splitView = splitView
        self.forwarding = forwarding
        super.init()
    }

    override func responds(to selector: Selector!) -> Bool {
        if super.responds(to: selector) { return true }
        return MainActor.assumeIsolated { forwarding?.responds(to: selector) ?? false }
    }

    override func forwardingTarget(for selector: Selector!) -> Any? {
        forwarding
    }

    func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        if itemIdentifier == .sidebarTrackingSeparator, let splitView {
            return NSTrackingSeparatorToolbarItem(
                identifier: .sidebarTrackingSeparator,
                splitView: splitView,
                dividerIndex: 0
            )
        }
        if itemIdentifier == .inspectorTrackingSeparator, let splitView, splitView.arrangedSubviews.count >= 3 {
            return NSTrackingSeparatorToolbarItem(
                identifier: .inspectorTrackingSeparator,
                splitView: splitView,
                dividerIndex: 1
            )
        }
        return forwarding?.toolbar?(toolbar, itemForItemIdentifier: itemIdentifier, willBeInsertedIntoToolbar: flag)
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        var ids = forwarding?.toolbarAllowedItemIdentifiers?(toolbar) ?? []
        if !ids.contains(.sidebarTrackingSeparator) { ids.append(.sidebarTrackingSeparator) }
        if !ids.contains(.inspectorTrackingSeparator) { ids.append(.inspectorTrackingSeparator) }
        return ids
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        forwarding?.toolbarDefaultItemIdentifiers?(toolbar) ?? []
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
