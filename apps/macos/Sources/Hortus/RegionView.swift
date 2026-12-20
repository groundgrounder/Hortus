import AppKit
import SwiftUI

struct RegionView: View {
    @Environment(Layout.self) private var layout
    @GestureState private var adjustment: Adjustment?
    let region: Region

    private struct Adjustment {
        let upperIndex: Int
        let deltaY: CGFloat
    }

    var body: some View {
        GeometryReader { proxy in
            let groups = layout.availableGroups(in: region)
            let totalHeight = SidebarSplitPolicy.contentHeight(proxy.size.height, groupCount: groups.count)
            let minimum = CGFloat(groups.count) * SidebarSplitPolicy.minGroupHeight
            if totalHeight < minimum {
                ScrollView {
                    groupStack(groups, totalHeight: minimum)
                }
                .scrollEdgeEffectStyle(.soft, for: .vertical)
            } else {
                groupStack(groups, totalHeight: totalHeight)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
            layout.sidebarHeights[region] = height
        }
    }

    private func groupStack(_ groups: [PanelGroup], totalHeight: CGFloat) -> some View {
        let groupHeights = heights(for: groups, totalHeight: totalHeight)
        return VStack(spacing: 0) {
            ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                GroupView(region: region, group: group, isTopGroup: index == 0, groupCount: groups.count)
                    .frame(height: groupHeights[index])
                if index < groups.count - 1 {
                    divider(after: index, totalHeight: totalHeight)
                }
            }
        }
    }

    private func heights(for groups: [PanelGroup], totalHeight: CGFloat) -> [CGFloat] {
        var result = SidebarSplitPolicy.heights(ratios: groups.map(\.ratio), totalHeight: totalHeight)
        if let adjustment {
            SidebarSplitPolicy.resize(heights: &result, upperIndex: adjustment.upperIndex, deltaY: adjustment.deltaY)
        }
        return result
    }

    private func divider(after index: Int, totalHeight: CGFloat) -> some View {
        Rectangle()
            .fill(.separator)
            .frame(height: 1)
            .frame(height: SidebarSplitPolicy.dividerHeight)
            .contentShape(.rect)
            .background(ContentFrameProbe(name: "group-divider-\(region.rawValue)-\(index)"))
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .global)
                    .updating($adjustment) { value, state, _ in
                        state = Adjustment(upperIndex: index, deltaY: value.translation.height)
                    }
                    .onEnded { value in
                        layout.resizeAdjacentGroups(in: region, upperIndex: index,
                                                    deltaY: value.translation.height, totalHeight: totalHeight)
                    }
            )
            .pointerStyle(.rowResize)
            .accessibilityHidden(true)
    }
}

struct GroupView: View {
    @Environment(Layout.self) private var layout
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    let region: Region
    let group: PanelGroup
    var isTopGroup = true
    var groupCount = 1

    nonisolated static func showsHeaderTabStrip(region: Region, isPrimaryGroup: Bool) -> Bool {
        false
    }

    nonisolated static let showsHeaderDivider = false

    var body: some View {
        VStack(spacing: 0) {
            if groupCount > 1 && usesCompactTitle {
                Text(group.selected.staticTool?.title ?? L10n.string("Terminal"))
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .frame(height: 24)
                    .accessibilityAddTraits(.isHeader)
                    .modifier(SidebarPanelHeaderMenu())
            }
            PanelContent(tool: group.selected, isInPrimarySidebar: isTopGroup)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .environment(\.sidebarHeaderTool, group.selected)
        .overlay(alignment: .top) {
            if isTopGroup && group.selected != .tool(.files) {
                SoftScrollEdgeTopOverlay(
                    surfaceColor: ChromePalette.sidebarSurface(
                        dark: colorScheme == .dark, increasedContrast: (contrast == .increased || contrastOverride)
                    )
                )
            }
        }
        .background(ContentFrameProbe(name: "group-content-" + group.id.uuidString))
        .modifier(DropZone(name: "merge-body:" + group.id.uuidString,
                           enabled: layout.canMerge(layout.dragging, into: group),
                           shape: .rect(cornerRadius: 10)) {
            layout.move($0, into: group.id)
        })
    }

    private var usesCompactTitle: Bool {
        switch group.selected {
        case .tool(.outline), .tool(.tags), .terminal: true
        default: false
        }
    }
}

extension EnvironmentValues {
    @Entry var sidebarHeaderTool: ToolID?
}

struct SidebarPanelHeaderMenu: ViewModifier {
    @Environment(\.sidebarHeaderTool) private var tool
    @Environment(Layout.self) private var layout: Layout?
    @Environment(Workspace.self) private var workspace

    func body(content: Content) -> some View {
        content.background {
            if let tool, let layout {
                ToolbarToolContextMenuBridge(
                    tool: tool, title: ToolDisplayInfo.title(for: tool, workspace: workspace),
                    layout: layout, workspace: workspace, application: workspace.application, isToolbarItem: false
                )
            }
        }
    }
}

/// 放置目标：只有指针所在的位置高亮；窗口边缘的落点（idleVisible）拖动时一直淡淡显示，否则找不到
struct DropZone<S: Shape>: ViewModifier {
    @Environment(Layout.self) private var layout
    let name: String
    let enabled: Bool
    let idleVisible: Bool
    let shape: S
    var preview: Edge?
    let action: (ToolID) -> Void
    @State private var targeted = false

    init(name: String, enabled: Bool, idleVisible: Bool = false, shape: S, preview: Edge? = nil,
         action: @escaping (ToolID) -> Void) {
        self.name = name
        self.enabled = enabled
        self.idleVisible = idleVisible
        self.shape = shape
        self.preview = preview
        self.action = action
    }

    func body(content: Content) -> some View {
        content
            .overlay {
                if enabled && (targeted || idleVisible) {
                    GeometryReader { geo in
                        let half = preview.map { $0 == .trailing ? CGSize(width: geo.size.width / 2, height: geo.size.height)
                                                                 : CGSize(width: geo.size.width, height: geo.size.height / 2) } ?? geo.size
                        shape
                            .fill(.tint.opacity(targeted ? 0.22 : 0.07))
                            .stroke(.tint.opacity(targeted ? 0.9 : 0.35), lineWidth: targeted ? 2 : 1)
                            .frame(width: targeted ? half.width : geo.size.width, height: targeted ? half.height : geo.size.height)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: targeted && preview != nil ? (preview == .trailing ? .trailing : .bottom) : .center)
                    }
                    .padding(3)
                    .allowsHitTesting(false)
                    .animation(.snappy(duration: 0.18), value: targeted)
                    .transition(.opacity)
                }
            }
            .dropDestination(for: String.self, isEnabled: enabled) { items, _ in
                guard let raw = items.first, let tool = ToolID(dragPayload: raw), layout.locateTool(tool) != nil else {
                    #if DEBUG
                    DragInspection.recordDropRejected(zone: name)
                    #endif
                    return
                }
                #if DEBUG
                DragInspection.recordDropAccepted(zone: name, tool: tool)
                #endif
                action(tool)
                layout.dragging = nil
            }
            .onDropSessionUpdated { session in
                switch session.phase {
                case .entering, .active: targeted = true
                default: targeted = false
                }
                #if DEBUG
                DragInspection.recordDrop(zone: name, session: session, enabled: enabled, targeted: targeted,
                                          dragging: layout.dragging)
                #endif
            }
            .animation(.snappy(duration: 0.18), value: enabled)
    }
}

/// 顶栏工具胶囊与笔记标签轨道共用的 macOS 27 原生液态玻璃表面（增强对比度平滑回退清晰描边实底）。
struct ToolbarGlassCapsuleModifier: ViewModifier {
    let dark: Bool
    let increasedContrast: Bool
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        content.background {
            if increasedContrast || reduceTransparency {
                Capsule()
                    .fill(ChromePalette.sidebarSurface(dark: dark, increasedContrast: true))
                    .overlay {
                        Capsule()
                            .strokeBorder(
                                ChromePalette.topbarActiveTabBorder(dark: dark, increasedContrast: true),
                                lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                            )
                    }
            } else {
                Color.clear
                    .glassEffect(.regular.tint(dark ? .black.opacity(0.32) : nil).interactive(), in: .capsule)
            }
        }
    }
}

struct ToolbarGlassCircleModifier: ViewModifier {
    let dark: Bool
    let increasedContrast: Bool
    var active: Bool = false
    var hovered: Bool = false
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        content
            .background {
                if active {
                    Circle()
                        .fill(Color.accentColor.opacity(dark ? 0.24 : 0.14))
                        .padding(3)
                } else if hovered {
                    Circle()
                        .fill(ChromePalette.toolbarSegmentHoverFill(dark: dark, increasedContrast: increasedContrast))
                        .padding(3)
                }
            }
            .background {
                if increasedContrast || reduceTransparency {
                    Circle()
                        .fill(ChromePalette.sidebarSurface(dark: dark, increasedContrast: true))
                        .overlay {
                            Circle()
                                .strokeBorder(
                                    active
                                        ? Color.accentColor.opacity(0.85)
                                        : ChromePalette.topbarActiveTabBorder(dark: dark, increasedContrast: true),
                                    lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                                )
                        }
                } else {
                    Color.clear
                        .glassEffect(.regular.tint(dark ? .black.opacity(0.32) : nil).interactive(), in: .circle)
                }
            }
    }
}

private struct OptionalAccessibilityIdentifier: ViewModifier {
    let id: String?

    func body(content: Content) -> some View {
        if let id {
            content.accessibilityIdentifier(id)
        } else {
            content
        }
    }
}

private struct OptionalContentFrameProbe: ViewModifier {
    let name: String?

    func body(content: Content) -> some View {
        if let name {
            content.background(ContentFrameProbe(name: name))
        } else {
            content
        }
    }
}

/// 主窗顶栏统一 36 × 36 pt 液态玻璃单图标圆形按钮（与 `left-add` / `right-add` 同源材质与光学字号）。
struct ToolbarGlassCircleButton: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    let systemImage: String
    let accessibilityLabel: String
    let help: String
    var accessibilityID: String? = nil
    var probeName: String? = nil
    var active: Bool = false
    var iconSize: CGFloat = ChromeMetrics.toolbarSymbolSize
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        let dark = colorScheme == .dark
        let increased = (contrast == .increased || contrastOverride)
        let diameter = ChromeMetrics.topbarTabHeight
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.system(size: iconSize, weight: .medium))
                .foregroundStyle(active ? Color.accentColor : Color.primary)
                .frame(width: diameter, height: diameter)
                .modifier(ToolbarGlassCircleModifier(
                    dark: dark,
                    increasedContrast: increased,
                    active: active,
                    hovered: hovered
                ))
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .frame(width: diameter, height: diameter)
        .onHover { hovered = $0 }
        .help(help)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
        .modifier(OptionalAccessibilityIdentifier(id: accessibilityID))
        .modifier(OptionalContentFrameProbe(name: probeName))
        .animation(.easeOut(duration: 0.12), value: active)
        .animation(.easeOut(duration: 0.12), value: hovered)
    }
}

/// 工具标题与图标解析单一真源，供顶栏切换器与原生右键菜单共用。
@MainActor
enum ToolDisplayInfo {
    static func title(for tool: ToolID, workspace: Workspace) -> String {
        if let staticTool = tool.staticTool { return staticTool.title }
        if let id = tool.terminalID {
            return workspace.terminals.tab(id)?.title ?? L10n.string("Terminal")
        }
        return ""
    }

    static func symbol(for tool: ToolID) -> String {
        if let staticTool = tool.staticTool { return staticTool.symbol }
        if tool.terminalID != nil { return "terminal" }
        return "questionmark"
    }
}

@MainActor
enum SidebarToolMenu {
    static func context(
        tool: ToolID, title: String, layout: Layout, workspace: Workspace, synchronize: @escaping () -> Void
    ) -> NSMenu {
        let menu = makeMenu()
        guard let (region, index) = layout.locateTool(tool) else { return menu }
        let groups = layout.availableGroups(in: region)
        let other: Region = region == .left ? .right : .left
        let otherGroups = layout.availableGroups(in: other)

        menu.addItem(.sectionHeader(title: L10n.string("%@ · %@", title, region.title)))
        addSplit(to: menu, in: region, groupIndex: index, tool: tool, layout: layout,
                 workspace: workspace, synchronize: synchronize)

        if groups.count > 1 {
            menu.addItem(.separator())
            for (groupIndex, group) in groups.enumerated() {
                addGroup(group, index: groupIndex, current: groupIndex == index, tool: tool,
                         to: menu, layout: layout, workspace: workspace, synchronize: synchronize)
            }
        }

        menu.addItem(.separator())
        let moveTitle = other == .left ? L10n.string("Move to Left Sidebar") : L10n.string("Move to Right Sidebar")
        if otherGroups.count > 1 {
            menu.addItem(.sectionHeader(title: moveTitle))
            for (groupIndex, group) in otherGroups.enumerated() {
                addGroup(group, index: groupIndex, current: false, tool: tool,
                         to: menu, layout: layout, workspace: workspace, synchronize: synchronize)
            }
        } else {
            menu.addItem(ActionItem(moveTitle, symbol: other == .left ? "sidebar.left" : "sidebar.right",
                                    subtitle: otherGroups.first.map { members(of: $0, workspace: workspace) }) {
                layout.moveToRegion(tool, other)
                synchronize()
            })
        }

        menu.addItem(.separator())
        addMerge(to: menu, in: region, layout: layout, synchronize: synchronize)
        menu.addItem(ActionItem(L10n.string("Close %@", title), symbol: "xmark") {
            workspace.closeTool(tool)
            synchronize()
        })
        return menu
    }

    static func picker(
        in region: Region, listsTools: Bool, layout: Layout, workspace: Workspace, synchronize: @escaping () -> Void
    ) -> NSMenu {
        let menu = makeMenu()
        let groups = layout.availableGroups(in: region)
        if listsTools {
            for (index, group) in groups.enumerated() {
                if groups.count > 1 { menu.addItem(.sectionHeader(title: groupTitle(index))) }
                for tool in group.tabs {
                    let item = ActionItem(ToolDisplayInfo.title(for: tool, workspace: workspace),
                                          symbol: ToolDisplayInfo.symbol(for: tool)) {
                        layout.select(tool, in: group.id)
                        synchronize()
                    }
                    item.state = tool == group.selected ? .on : .off
                    menu.addItem(item)
                }
            }
            if !groups.isEmpty { menu.addItem(.separator()) }
        }
        addSplit(to: menu, in: region, layout: layout, workspace: workspace, synchronize: synchronize)
        addMerge(to: menu, in: region, layout: layout, synchronize: synchronize)
        menu.addItem(.separator())
        menu.addItem(.sectionHeader(title: L10n.string("Add Tool")))
        for tool in StaticTool.allCases {
            menu.addItem(ActionItem(tool.title, symbol: tool.symbol) {
                if let previous = layout.region(containing: .tool(tool)), previous != region {
                    layout.moveToRegion(.tool(tool), region)
                } else {
                    workspace.showStaticTool(tool, in: region)
                }
                synchronize()
            })
        }
        menu.addItem(.separator())
        menu.addItem(ActionItem(L10n.string("New Terminal"), symbol: "terminal", enabled: workspace.root != nil) {
            if let group = groups.last {
                workspace.addShell(to: group.id)
            } else {
                workspace.addShell(in: region)
            }
            synchronize()
        })
        return menu
    }

    static func synchronize(_ application: ApplicationWorkspace?) {
        application?.syncAllWindowToolbars()
        DispatchQueue.main.async { [weak application] in application?.syncAllWindowToolbars() }
    }

    private static func makeMenu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        return menu
    }

    private static func addSplit(
        to menu: NSMenu, in region: Region, groupIndex: Int? = nil, tool: ToolID? = nil,
        layout: Layout, workspace: Workspace, synchronize: @escaping () -> Void
    ) {
        let height = layout.usableHeightForSplit(in: region)
        let candidate = layout.resolveSplitCandidate(in: region, preferredGroupIndex: groupIndex, preferredTool: tool)
        let fits = layout.canAddVerticalSplit(in: region, usableHeight: height)
        let subtitle: String
        if let candidate, fits {
            subtitle = L10n.string("Split “%@”", ToolDisplayInfo.title(for: candidate.tool, workspace: workspace))
        } else {
            subtitle = candidate == nil ? L10n.string("This group has only one tool")
                : L10n.string("Not enough height to split")
        }
        menu.addItem(ActionItem(L10n.string("Split"), symbol: "rectangle.split.1x2",
                                subtitle: subtitle, enabled: fits && candidate != nil) {
            layout.splitTool(in: region, preferredGroupIndex: groupIndex, preferredTool: tool,
                             usableHeight: layout.usableHeightForSplit(in: region))
            synchronize()
        })
    }

    private static func addMerge(
        to menu: NSMenu, in region: Region, layout: Layout, synchronize: @escaping () -> Void
    ) {
        guard layout.groups(in: region).count > 1 else { return }
        menu.addItem(ActionItem(L10n.string("Merge Groups"), symbol: "rectangle.compress.vertical",
                                subtitle: L10n.string("Combine all groups in this sidebar")) {
            layout.mergeGroups(in: region)
            synchronize()
        })
    }

    private static func addGroup(
        _ group: PanelGroup, index: Int, current: Bool, tool: ToolID, to menu: NSMenu,
        layout: Layout, workspace: Workspace, synchronize: @escaping () -> Void
    ) {
        let item = ActionItem(groupTitle(index), symbol: "rectangle", subtitle: members(of: group, workspace: workspace),
                              enabled: !current) {
            layout.move(tool, into: group.id)
            synchronize()
        }
        item.state = current ? .on : .off
        menu.addItem(item)
    }

    private static func groupTitle(_ index: Int) -> String {
        L10n.string("Group %lld", Int64(index + 1))
    }

    private static func members(of group: PanelGroup, workspace: Workspace) -> String {
        group.tabs.map { ToolDisplayInfo.title(for: $0, workspace: workspace) }.joined(separator: " · ")
    }

    private final class ActionItem: NSMenuItem {
        let perform: () -> Void

        init(_ title: String, symbol: String, subtitle: String? = nil, enabled: Bool = true, perform: @escaping () -> Void) {
            self.perform = perform
            super.init(title: title, action: #selector(invoke), keyEquivalent: "")
            target = self
            image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
            self.subtitle = subtitle
            isEnabled = enabled
        }

        required init(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        @objc private func invoke() { perform() }
    }
}

/// AppKit 原生右键拦截桥接：
/// 解决 macOS `NSToolbarView` 在工具栏区域抢先拦截右键弹出系统「自定工具栏」菜单、吞掉 SwiftUI `.contextMenu` 的问题。
/// 左键、悬停与拖拽透传；右键与 Control+左键打开原生菜单。
struct ToolbarToolContextMenuBridge: NSViewRepresentable {
    let tool: ToolID
    let title: String
    let layout: Layout
    let workspace: Workspace
    let application: ApplicationWorkspace?
    var isToolbarItem = true

    func makeNSView(context: Context) -> ToolbarToolContextMenuView {
        ToolbarToolContextMenuView(
            tool: tool,
            title: title,
            layout: layout,
            workspace: workspace,
            application: application,
            isToolbarItem: isToolbarItem
        )
    }

    func updateNSView(_ nsView: ToolbarToolContextMenuView, context: Context) {
        nsView.tool = tool
        nsView.toolTitle = title
        nsView.layoutModel = layout
        nsView.workspace = workspace
        nsView.application = application
    }
}

@MainActor
final class ToolbarToolContextMenuView: NSView {
    private static let registeredViews = NSHashTable<ToolbarToolContextMenuView>.weakObjects()
    private static let rightClickMonitor: Any? = NSEvent.addLocalMonitorForEvents(
        matching: [.rightMouseDown, .leftMouseDown]
    ) { event in
        guard let eventWindow = event.window, isSecondaryClickEvent(event),
              let matched = targetView(for: event) ?? registeredViews.allObjects.first(where: {
                  !$0.isToolbarItem && $0.matchesSecondaryClick(at: event.locationInWindow, in: eventWindow)
              }) else { return event }
        matched.rightMouseDown(with: event)
        return nil
    }

    static func isSecondaryClickEvent(_ event: NSEvent) -> Bool {
        event.type == .rightMouseDown
            || (event.type == .leftMouseDown && event.modifierFlags.contains(.control))
    }

    /// 查找真正被右键或 Control+左键命中的顶栏工具按钮：严格限定同窗口、可见、落在 `bounds ∩ visibleRect` 内，
    /// 并核验窗口根视图 `hitTest` 属于当前工具栏项而非侧栏/正文区或其它窗口。
    static func targetView(for event: NSEvent) -> ToolbarToolContextMenuView? {
        guard isSecondaryClickEvent(event), let eventWindow = event.window else { return nil }
        return registeredViews.allObjects.first {
            $0.isToolbarItem && $0.matchesSecondaryClick(at: event.locationInWindow, in: eventWindow)
        }
    }

    func matchesSecondaryClick(at locationInWindow: NSPoint, in eventWindow: NSWindow) -> Bool {
        guard let viewWindow = window,
              viewWindow === eventWindow,
              !isHiddenOrHasHiddenAncestor,
              alphaValue > 0.001,
              !bounds.isEmpty else { return false }
        let visible = visibleRect
        guard !visible.isEmpty else { return false }
        let hitRect = bounds.intersection(visible)
        guard !hitRect.isEmpty else { return false }
        let localPoint = convert(locationInWindow, from: nil)
        guard hitRect.contains(localPoint) else { return false }
        var rootView: NSView = self
        while let parent = rootView.superview { rootView = parent }
        guard let hit = rootView.hitTest(locationInWindow) else { return false }
        if hit === self || hit.isDescendant(of: self) {
            return true
        }
        if let host = enclosingToolbarHostView() {
            return hit === host || hit.isDescendant(of: host)
        }
        return self.isDescendant(of: hit) && hit !== rootView
    }

    private func enclosingToolbarHostView() -> NSView? {
        var current = superview
        while let view = current {
            let name = NSStringFromClass(type(of: view))
            if name.contains("ToolbarItemHostingView") || name.contains("NSToolbarItemViewer") {
                return view
            }
            current = view.superview
        }
        return nil
    }

    var tool: ToolID
    var toolTitle: String
    let isToolbarItem: Bool
    weak var layoutModel: Layout?
    weak var workspace: Workspace?
    weak var application: ApplicationWorkspace?

    init(
        tool: ToolID,
        title: String,
        layout: Layout,
        workspace: Workspace,
        application: ApplicationWorkspace? = nil,
        isToolbarItem: Bool = true
    ) {
        self.tool = tool
        self.isToolbarItem = isToolbarItem
        self.toolTitle = title
        self.layoutModel = layout
        self.workspace = workspace
        self.application = application
        super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if newWindow == nil {
            Self.registeredViews.remove(self)
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil {
            Self.registeredViews.add(self)
            _ = Self.rightClickMonitor
        } else {
            Self.registeredViews.remove(self)
        }
    }

    /// 仅在右键或 Control+左键命中本视图，普通左键点击、悬停提示与 SwiftUI 拖拽全部透传给底层按钮。
    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let event = NSApp?.currentEvent,
              Self.isSecondaryClickEvent(event) else { return nil }
        let local = convert(point, from: superview)
        let hitRect = bounds.intersection(visibleRect)
        return (!hitRect.isEmpty && hitRect.contains(local)) ? self : nil
    }

    func buildContextMenu() -> NSMenu {
        guard let layoutModel, let workspace else { return NSMenu() }
        return SidebarToolMenu.context(tool: tool, title: toolTitle, layout: layoutModel, workspace: workspace) {
            [weak application] in SidebarToolMenu.synchronize(application)
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        buildContextMenu()
    }

    override func rightMouseDown(with event: NSEvent) {
        NSMenu.popUpContextMenu(buildContextMenu(), with: event, for: self)
    }
}

struct ToolbarToolSwitcher: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    let region: Region
    let groups: [PanelGroup]
    let resolution: ToolbarToolSwitcherLayout.Resolution

    private var visibleGroups: [PanelGroup] {
        groups.filter { group in group.tabs.contains(where: resolution.visibleTools.contains) }
    }

    private var terminalOrdinals: [ToolID: Int] {
        let terminals = groups.flatMap(\.tabs).filter { $0.terminalID != nil }
        guard terminals.count > 1 else { return [:] }
        return Dictionary(uniqueKeysWithValues: terminals.enumerated().map { ($1, $0 + 1) })
    }

    var body: some View {
        let visible = visibleGroups
        let ordinals = terminalOrdinals
        HStack(spacing: ToolbarToolSwitcherLayout.segmentSpacing) {
            ForEach(visible) { group in
                if group.id != visible.first?.id {
                    Rectangle()
                        .fill(.separator)
                        .frame(width: 1, height: ToolbarToolSwitcherLayout.separatorHeight)
                        .frame(width: ToolbarToolSwitcherLayout.separatorWidth)
                        .background(ContentFrameProbe(name: "toolbar-group-divider-" + group.id.uuidString))
                        .accessibilityHidden(true)
                }
                HStack(spacing: ToolbarToolSwitcherLayout.segmentSpacing) {
                    ForEach(group.tabs.filter(resolution.visibleTools.contains)) { tool in
                        if resolution.mode == .compactPicker {
                            ToolbarSidebarMenuButton(region: region, kind: .compact(tool, ordinal: ordinals[tool]),
                                                     compactWidth: resolution.capsuleWidth)
                        } else {
                            ToolbarToolSegmentButton(
                                tool: tool, title: ToolDisplayInfo.title(for: tool, workspace: workspace),
                                symbol: ToolDisplayInfo.symbol(for: tool), selected: tool == group.selected,
                                groupID: group.id, terminalOrdinal: ordinals[tool]
                            )
                        }
                    }
                }
                .background(ContentFrameProbe(name: "group-tabs-" + group.id.uuidString))
                .modifier(DropZone(name: "merge:" + group.id.uuidString,
                                   enabled: layout.canMerge(layout.dragging, into: group), shape: .capsule) {
                    layout.move($0, into: group.id)
                })
            }
            if resolution.mode == .overflow {
                ToolbarSidebarMenuButton(region: region, kind: .overflow)
            }
        }
        .padding(.horizontal, resolution.mode == .compactPicker ? 0 : ToolbarToolSwitcherLayout.capsuleHorizontalPadding)
        .frame(width: max(1, resolution.capsuleWidth), height: ChromeMetrics.topbarTabHeight)
        .modifier(ToolbarGlassCapsuleModifier(dark: colorScheme == .dark, increasedContrast: (contrast == .increased || contrastOverride)))
        .background(ContentFrameProbe(name: "toolbar-\(region.rawValue)-tools-capsule"))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L10n.string("Tools"))
    }
}

@MainActor
private final class ToolbarMenuAnchor {
    weak var view: NSView?
}

private struct ToolbarMenuAnchorView: NSViewRepresentable {
    let anchor: ToolbarMenuAnchor
    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        anchor.view = view
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) { anchor.view = nsView }
}

struct ToolbarSidebarMenuButton: View {
    enum Kind {
        case add, overflow, compact(ToolID, ordinal: Int?)
    }

    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    @State private var anchor = ToolbarMenuAnchor()
    @State private var hovered = false
    let region: Region
    let kind: Kind
    var compactWidth: CGFloat = ToolbarToolSwitcherLayout.compactPickerPreferredWidth

    private var label: String {
        switch kind {
        case .add: L10n.string("Add")
        case .overflow: L10n.string("More Tools")
        case let .compact(tool, _): ToolDisplayInfo.title(for: tool, workspace: workspace)
        }
    }

    private var isAdd: Bool {
        if case .add = kind { return true }
        return false
    }

    var body: some View {
        Button { [weak application] in
            guard let view = anchor.view else { return }
            let menu = SidebarToolMenu.picker(in: region, listsTools: !isAdd, layout: layout, workspace: workspace) {
                SidebarToolMenu.synchronize(application)
            }
            menu.popUp(positioning: nil, at: NSPoint(x: 0, y: view.isFlipped ? view.bounds.maxY : view.bounds.minY), in: view)
        } label: {
            icon
                .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .help(label)
        .accessibilityLabel(label)
        .accessibilityIdentifier(isAdd ? "group-add-button" : "toolbar-\(region.rawValue)-more-tools")
        .background(ToolbarMenuAnchorView(anchor: anchor))
        .background(ContentFrameProbe(name: isAdd ? "toolbar-\(region.rawValue)-add" : "toolbar-\(region.rawValue)-chevron"))
        .background {
            if let group = layout.availableGroups(in: region).first {
                ContentFrameProbe(name: "group-add-" + group.id.uuidString)
            }
        }
        .overlay {
            if case let .compact(tool, _) = kind {
                ToolbarToolContextMenuBridge(
                    tool: tool, title: label, layout: layout, workspace: workspace, application: application
                )
            }
        }
    }

    @ViewBuilder private var icon: some View {
        switch kind {
        case .add:
            Image(systemName: "plus")
                .font(.system(size: ChromeMetrics.toolbarSymbolSize, weight: .medium))
                .foregroundStyle(.primary)
                .frame(width: ToolbarToolSwitcherLayout.addButtonWidth, height: ChromeMetrics.topbarTabHeight)
                .modifier(ToolbarGlassCircleModifier(dark: colorScheme == .dark,
                                                     increasedContrast: (contrast == .increased || contrastOverride), hovered: hovered))
        case .overflow:
            chevron.frame(width: ToolbarToolSwitcherLayout.chevronWidth, height: ChromeMetrics.toolbarSwitcherItemHeight)
        case .compact(let tool, let ordinal):
            HStack(spacing: 2) {
                ToolbarToolSymbol(symbol: ToolDisplayInfo.symbol(for: tool), selected: true, terminalOrdinal: ordinal)
                    .modifier(ToolbarToolDrag(tool: tool))
                chevron
            }
            .fixedSize()
            .frame(width: max(1, compactWidth), height: ChromeMetrics.toolbarSwitcherItemHeight)
        }
    }

    private var chevron: some View {
        Image(systemName: "chevron.down")
            .font(.system(size: 9, weight: .semibold))
            .foregroundStyle(.primary)
    }
}

private struct ToolbarToolDrag: ViewModifier {
    @Environment(Layout.self) private var layout
    let tool: ToolID

    func body(content: Content) -> some View {
        content
            .draggable(tool.token)
            .onDragSessionUpdated { session in
                #if DEBUG
                let before = layout.dragging
                #endif
                switch session.phase {
                case .initial, .active: layout.dragging = tool
                default: layout.dragging = nil
                }
                #if DEBUG
                if let group = layout.group(containing: tool) {
                    DragInspection.recordDrag(session, tool: tool, groupID: group.id, before: before, after: layout.dragging)
                }
                #endif
            }
    }
}

private struct ToolbarToolSymbol: View {
    let symbol: String
    let selected: Bool
    var terminalOrdinal: Int?

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: ChromeMetrics.toolbarSymbolSize, weight: selected ? .medium : .regular))
            .foregroundStyle(.primary)
            .overlay(alignment: .bottomTrailing) {
                if let terminalOrdinal {
                    Text(verbatim: "\(terminalOrdinal)")
                        .font(.system(size: 7, weight: .semibold, design: .monospaced))
                        .padding(.horizontal, 1)
                        .background(.background, in: .capsule)
                        .offset(x: 4, y: 3)
                        .accessibilityHidden(true)
                }
            }
    }
}

private struct ToolbarToolSegmentButton: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    let tool: ToolID
    let title: String
    let symbol: String
    let selected: Bool
    let groupID: UUID
    var terminalOrdinal: Int?
    @State private var hovered = false

    var body: some View {
        let dark = colorScheme == .dark
        let increased = (contrast == .increased || contrastOverride)
        Button {
            layout.select(tool, in: groupID)
        } label: {
            ToolbarToolSymbol(symbol: symbol, selected: selected, terminalOrdinal: terminalOrdinal)
                .frame(width: ChromeMetrics.toolbarSwitcherItemWidth, height: ChromeMetrics.toolbarSwitcherItemHeight)
                .background {
                    if selected {
                        Capsule()
                            .fill(ChromePalette.toolbarSegmentActiveFill(dark: dark, increasedContrast: increased))
                            .overlay {
                                if increased {
                                    Capsule()
                                        .strokeBorder(
                                            ChromePalette.topbarActiveTabBorder(dark: dark, increasedContrast: true),
                                            lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                                        )
                                }
                            }
                    } else if hovered {
                        Capsule()
                            .fill(ChromePalette.toolbarSegmentHoverFill(dark: dark, increasedContrast: increased))
                    }
                }
                .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .modifier(ToolbarToolDrag(tool: tool))
        .overlay {
            ToolbarToolContextMenuBridge(
                tool: tool,
                title: title,
                layout: layout,
                workspace: workspace,
                application: application
            )
        }
        .help(title)
        .accessibilityLabel(title)
        .accessibilityIdentifier(tool.probeName)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(named: L10n.string("Close %@", title)) { workspace.closeTool(tool) }
        .background(ContentFrameProbe(name: tool.probeName))
        .animation(.easeOut(duration: 0.12), value: selected)
        .animation(.easeOut(duration: 0.12), value: hovered)
    }
}
