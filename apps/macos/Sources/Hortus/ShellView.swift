import AppKit
import SwiftUI

/// 窗口骨架：macOS 27 左右贴边贯通双侧栏与单层 36 pt 悬浮液态玻璃镜像顶栏。
/// 左右侧栏贯穿窗口全高（延伸至顶栏后方，内部内容按顶部安全区让出顶栏并支持柔边滚入顶栏背后）。
struct ShellView: View {
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    @State private var toolbarWidth: CGFloat = 1320
    @State private var geometry = ToolbarGeometry()

    var body: some View {
        let span = tabsSpan
        let forceLeadingClearance = showsSourceModeButton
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
            editorBackdrop
            EditorView(insets: editorInsets)
            panels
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

    /// 正文列紧贴已展开的左右侧栏，无多余外边距裸缝。
    private var editorInsets: EdgeInsets {
        Self.editorInsets(for: layout)
    }

    /// 仅覆盖中间正文列（含其顶栏后方区域）的不透明正文背景，避免遮挡左右侧栏的 `.behindWindow` 采样；
    /// 当左右侧栏收起时，`editorInsets.leading` / `.trailing` 归零，窗口仍被完整铺满且无透明漏底。
    private var editorBackdrop: some View {
        Color(nsColor: .textBackgroundColor)
            .padding(.leading, editorInsets.leading)
            .padding(.trailing, editorInsets.trailing)
            .ignoresSafeArea(edges: .top)
            .allowsHitTesting(false)
    }

    private var panels: some View {
        let dark = colorScheme == .dark
        let increased = (contrast == .increased || contrastOverride)
        return HStack(alignment: .top, spacing: 0) {
            if layout.isShown(.left) {
                RegionView(region: .left)
                    .frame(width: layout.size[.left])
                    .background {
                        EdgeSidebarBackdrop(region: .left, dark: dark, increasedContrast: increased)
                            .ignoresSafeArea(edges: .top)
                    }
                    .background(ContentFrameProbe(name: "left-panel"))
                    .overlay(alignment: .trailing) {
                        ResizeHandle(region: .left, axis: .horizontal, sign: 1)
                            .offset(x: 4)
                    }
                    .zIndex(2)
            }
            Spacer(minLength: 0)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .allowsHitTesting(false)
            if layout.isShown(.right) {
                RegionView(region: .right)
                    .frame(width: layout.size[.right])
                    .background {
                        EdgeSidebarBackdrop(region: .right, dark: dark, increasedContrast: increased)
                            .ignoresSafeArea(edges: .top)
                    }
                    .overlay(alignment: .leading) {
                        ResizeHandle(region: .right, axis: .horizontal, sign: -1)
                            .offset(x: -4)
                    }
                    .zIndex(2)
            }
        }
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
                leftToolsWidth: leftToolsWidth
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
        ToolbarItem(id: "left-panel", placement: .navigation) {
            toggle(.left, symbol: "sidebar.left", help: "Left Sidebar ⌃⌘S")
                .padding(.horizontal, 3)
        }
        .sharedBackgroundVisibility(.hidden)
        if let resolution = leftToolsResolution {
            ToolbarItem(id: "left-tools", placement: .navigation) {
                ToolbarToolSwitcher(region: .left, groups: layout.availableGroups(in: .left), resolution: resolution)
            }
            .sharedBackgroundVisibility(.hidden)
            if resolution.mode == .full {
                ToolbarItem(id: "left-add", placement: .navigation) {
                    ToolbarSidebarMenuButton(region: .left, kind: .add)
                }
                .sharedBackgroundVisibility(.hidden)
            }
        }
        if !workspace.tabs.isEmpty {
            let span = tabsSpan
            let forceLeadingClearance = showsSourceModeButton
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
            }
            if let document = workspace.current?.document, document.isMarkdown {
                ToolbarItem(id: "source-mode") {
                    ToolbarGlassCircleButton(
                        systemImage: "chevron.left.forwardslash.chevron.right",
                        accessibilityLabel: L10n.string("Source Mode"),
                        help: L10n.string("Source Mode ⌘/"),
                        accessibilityID: "source-mode-toggle",
                        probeName: "toolbar-source-mode",
                        active: document.sourceMode
                    ) {
                        workspace.toggleSourceMode()
                    }
                    .padding(.horizontal, 3)
                }
                .sharedBackgroundVisibility(.hidden)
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
                    ToolbarGlassCircleButton(
                        systemImage: reading ? "pencil" : "book",
                        accessibilityLabel: reading ? L10n.string("Switch to Editing") : L10n.string("Switch to Reading"),
                        help: reading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E"),
                        accessibilityID: "read-edit-toggle",
                        probeName: "toolbar-read-edit-toggle"
                    ) {
                        workspace.toggleView()
                        scheduleToolbarSync()
                    }
                    .padding(.horizontal, 3)
                }
                .sharedBackgroundVisibility(.hidden)
            }
        }
        // 去掉标题后中间没有弹性空间了，要显式撑开，面板按钮才会回到右上角
        ToolbarSpacer(.flexible)
        if let resolution = rightToolsResolution {
            if resolution.mode == .full {
                ToolbarItem(id: "right-add", placement: .primaryAction) {
                    ToolbarSidebarMenuButton(region: .right, kind: .add)
                }
                .sharedBackgroundVisibility(.hidden)
            }
            ToolbarItem(id: "right-tools", placement: .primaryAction) {
                ToolbarToolSwitcher(region: .right, groups: layout.availableGroups(in: .right), resolution: resolution)
            }
            .sharedBackgroundVisibility(.hidden)
        }
        ToolbarItem(id: "right-panel", placement: .primaryAction) {
            toggle(.right, symbol: "sidebar.right", help: "Right Sidebar ⌥⌘I")
                .padding(.horizontal, 3)
        }
        .sharedBackgroundVisibility(.hidden)
    }

    private func toggle(_ region: Region, symbol: String, help: String) -> some View {
        ToolbarGlassCircleButton(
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

struct SidebarGlassEffectView: NSViewRepresentable {
    let dark: Bool

    func makeNSView(context: Context) -> NSGlassEffectView {
        let view = NSGlassEffectView()
        view.style = .regular
        view.cornerRadius = 0
        let highlight = NSView()
        highlight.layer = CAGradientLayer()
        highlight.wantsLayer = true
        view.contentView = highlight
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: NSGlassEffectView, context: Context) {
        view.tintColor = dark ? ChromePalette.nsSidebarSurface(dark: true, increasedContrast: false) : nil
        guard let layer = view.contentView?.layer as? CAGradientLayer else { return }
        layer.colors = [
            NSColor.white.withAlphaComponent(dark ? 0.04 : 0.16).cgColor,
            NSColor.clear.cgColor,
        ]
        layer.locations = [0, 0.25]
        layer.startPoint = CGPoint(x: 0.5, y: 1)
        layer.endPoint = CGPoint(x: 0.5, y: 0)
    }
}

struct EdgeSidebarBackdrop: View {
    static let depth: CGFloat = 12

    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    let region: Region
    let dark: Bool
    let increasedContrast: Bool

    var body: some View {
        let solid = increasedContrast || (contrast == .increased || contrastOverride) || reduceTransparency
        Group {
            if solid {
                ChromePalette.sidebarSurface(dark: dark, increasedContrast: true)
            } else {
                SidebarGlassEffectView(dark: dark)
            }
        }
        .overlay(alignment: region == .left ? .trailing : .leading) {
            if !solid {
                LinearGradient(
                    colors: [.black.opacity(dark ? 0.19 : 0.09), .clear],
                    startPoint: region == .left ? .leading : .trailing,
                    endPoint: region == .left ? .trailing : .leading
                )
                .frame(width: Self.depth)
                .background(ContentFrameProbe(name: "sidebar-depth-" + region.rawValue))
                .offset(x: region == .left ? Self.depth : -Self.depth)
            }
            Rectangle()
                .fill(ChromePalette.chromeHairline(dark: dark, increasedContrast: solid))
                .frame(width: solid ? 1 : ChromeMetrics.paneSeamWidth(dark: dark, increasedContrast: false))
        }
        .allowsHitTesting(false)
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
