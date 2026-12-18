import AppKit
import ObjectiveC
import SwiftUI

/// 一个侧栏停靠区域：左右每侧仅承载单一工具组，工具切换统一收进顶栏悬浮玻璃胶囊。
struct RegionView: View {
    @Environment(Layout.self) private var layout
    let region: Region

    var body: some View {
        if let group = layout.availableGroups(in: region).first {
            GroupView(region: region, group: group)
        }
    }
}

struct GroupView: View {
    @Environment(Layout.self) private var layout
    let region: Region
    let group: PanelGroup
    var isPrimaryGroup: Bool = true
    var isTrailingGroup: Bool = true

    /// 左右侧栏均收敛为单组工具并由顶栏悬浮胶囊切换，侧栏内部不再渲染组内标签栏。
    nonisolated static func showsHeaderTabStrip(region: Region, isPrimaryGroup: Bool) -> Bool {
        _ = (region, isPrimaryGroup)
        return false
    }

    /// macOS 27 统一轻量化设计：侧栏顶部不画全宽硬横线。
    nonisolated static let showsHeaderDivider = false

    var body: some View {
        PanelContent(tool: group.selected, isInPrimarySidebar: true)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(ContentFrameProbe(name: "group-content-" + group.id.uuidString))
            // 拖到内容区：并入目标侧栏唯一工具组。
            .modifier(DropZone(name: "merge-body:" + group.id.uuidString,
                               enabled: layout.canMerge(layout.dragging, into: group),
                               shape: .rect(cornerRadius: 10)) {
                layout.move($0, into: group.id)
            })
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

    func body(content: Content) -> some View {
        content.background {
            if increasedContrast {
                Capsule()
                    .fill(ChromePalette.topbarActiveTabFill(dark: dark, increasedContrast: true))
                    .overlay {
                        Capsule()
                            .strokeBorder(
                                ChromePalette.topbarActiveTabBorder(dark: dark, increasedContrast: true),
                                lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                            )
                    }
            } else {
                Color.clear
                    .glassEffect(.regular, in: .capsule)
            }
        }
    }
}

struct ToolbarGlassCircleModifier: ViewModifier {
    let dark: Bool
    let increasedContrast: Bool
    var active: Bool = false
    var hovered: Bool = false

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
                if increasedContrast {
                    Circle()
                        .fill(ChromePalette.topbarActiveTabFill(dark: dark, increasedContrast: true))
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
                        .glassEffect(.regular, in: .circle)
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
    let systemImage: String
    let accessibilityLabel: String
    let help: String
    var accessibilityID: String? = nil
    var probeName: String? = nil
    var active: Bool = false
    var iconSize: CGFloat = 13.5
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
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

/// 顶栏管理/添加菜单共用的工具添加菜单项。
struct AddToolMenuItems: View {
    @Environment(Workspace.self) private var workspace
    let groupID: UUID

    var body: some View {
        ForEach(StaticTool.allCases) { tool in
            Button(tool.title) { workspace.addStaticTool(tool, to: groupID) }
        }
        Divider()
        Button(L10n.string("New Shell")) { workspace.addShell(to: groupID) }
            .disabled(workspace.root == nil)
    }
}

/// 顶栏 `···`、`[当前图标 ▾]` 与宽态 `+` 菜单共用的「管理当前工具 + 添加工具」双通道显式菜单内容，
/// 确保不依赖右键也能移动或关闭当前工具。
struct ToolbarToolManageAndAddMenuContent: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(ApplicationWorkspace.self) private var application
    let group: PanelGroup
    let overflowTools: [ToolID]
    let allTools: [ToolID]?

    var body: some View {
        if let allTools, !allTools.isEmpty {
            Section(L10n.string("Tools")) {
                Picker("", selection: Binding(
                    get: { group.selected },
                    set: { layout.select($0, in: group.id) }
                )) {
                    ForEach(allTools) { tool in
                        Label(
                            ToolDisplayInfo.title(for: tool, workspace: workspace),
                            systemImage: ToolDisplayInfo.symbol(for: tool)
                        )
                        .tag(tool)
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
            }
            Divider()
        } else if !overflowTools.isEmpty {
            Section(L10n.string("More Tools")) {
                ForEach(overflowTools) { tool in
                    Button {
                        layout.select(tool, in: group.id)
                    } label: {
                        Label(
                            ToolDisplayInfo.title(for: tool, workspace: workspace),
                            systemImage: ToolDisplayInfo.symbol(for: tool)
                        )
                    }
                }
            }
            Divider()
        }

        let currentTool = group.selected
        let currentTitle = ToolDisplayInfo.title(for: currentTool, workspace: workspace)
        Section(L10n.string("Manage Current Tool")) {
            Menu(L10n.string("Move to")) {
                ForEach(Region.allCases) { targetRegion in
                    Button(targetRegion.title) {
                        layout.moveToRegion(currentTool, targetRegion)
                        scheduleToolbarSync()
                    }
                }
            }
            Button(L10n.string("Close %@", currentTitle)) {
                workspace.closeTool(currentTool)
                scheduleToolbarSync()
            }
        }
        Divider()
        Section(L10n.string("Add Tool")) {
            AddToolMenuItems(groupID: group.id)
        }
    }

    private func scheduleToolbarSync() {
        application.syncAllWindowToolbars()
        DispatchQueue.main.async {
            application.syncAllWindowToolbars()
        }
    }
}

/// AppKit 原生右键拦截桥接：
/// 解决 macOS `NSToolbarView` 在工具栏区域抢先拦截右键弹出系统「自定工具栏」菜单、吞掉 SwiftUI `.contextMenu` 的问题。
/// 左键、悬停、提示与拖拽完全透传给下层 SwiftUI 按钮；右键与 Control+左键直接弹出原生「移动到 / 关闭」`NSMenu`。
struct ToolbarToolContextMenuBridge: NSViewRepresentable {
    let tool: ToolID
    let title: String
    let layout: Layout
    let workspace: Workspace
    let application: ApplicationWorkspace?

    func makeNSView(context: Context) -> ToolbarToolContextMenuView {
        ToolbarToolContextMenuView(
            tool: tool,
            title: title,
            layout: layout,
            workspace: workspace,
            application: application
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
    private static var menuTargetAssociationKey: UInt8 = 0
    private static let registeredViews = NSHashTable<ToolbarToolContextMenuView>.weakObjects()
    private static let rightClickMonitor: Any? = NSEvent.addLocalMonitorForEvents(
        matching: [.rightMouseDown, .leftMouseDown]
    ) { event in
        guard let matched = targetView(for: event) else { return event }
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
            $0.matchesSecondaryClick(at: event.locationInWindow, in: eventWindow)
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
    weak var layoutModel: Layout?
    weak var workspace: Workspace?
    weak var application: ApplicationWorkspace?

    init(
        tool: ToolID,
        title: String,
        layout: Layout,
        workspace: Workspace,
        application: ApplicationWorkspace? = nil
    ) {
        self.tool = tool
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

    @MainActor
    private final class MenuActionTarget: NSObject {
        let tool: ToolID
        weak var layoutModel: Layout?
        weak var workspace: Workspace?
        weak var application: ApplicationWorkspace?

        init(tool: ToolID, layout: Layout?, workspace: Workspace?, application: ApplicationWorkspace?) {
            self.tool = tool
            self.layoutModel = layout
            self.workspace = workspace
            self.application = application
        }

        @objc func moveToRegion(_ sender: NSMenuItem) {
            guard let raw = sender.representedObject as? String,
                  let region = Region(rawValue: raw) else { return }
            layoutModel?.moveToRegion(tool, region)
            syncToolbars()
        }

        @objc func closeTool(_ sender: NSMenuItem) {
            workspace?.closeTool(tool)
            syncToolbars()
        }

        private func syncToolbars() {
            application?.syncAllWindowToolbars()
            DispatchQueue.main.async { [weak application] in
                application?.syncAllWindowToolbars()
            }
        }
    }

    func buildContextMenu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let target = MenuActionTarget(
            tool: tool,
            layout: layoutModel,
            workspace: workspace,
            application: application
        )
        objc_setAssociatedObject(
            menu,
            &Self.menuTargetAssociationKey,
            target,
            .OBJC_ASSOCIATION_RETAIN_NONATOMIC
        )

        let moveParent = NSMenuItem(title: L10n.string("Move to"), action: nil, keyEquivalent: "")
        let moveSubmenu = NSMenu()
        moveSubmenu.autoenablesItems = false
        for targetRegion in Region.allCases {
            let item = NSMenuItem(
                title: targetRegion.title,
                action: #selector(MenuActionTarget.moveToRegion(_:)),
                keyEquivalent: ""
            )
            item.target = target
            item.representedObject = targetRegion.rawValue
            moveSubmenu.addItem(item)
        }
        moveParent.submenu = moveSubmenu
        menu.addItem(moveParent)

        menu.addItem(.separator())

        let closeItem = NSMenuItem(
            title: L10n.string("Close %@", toolTitle),
            action: #selector(MenuActionTarget.closeTool(_:)),
            keyEquivalent: ""
        )
        closeItem.target = target
        menu.addItem(closeItem)
        return menu
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        buildContextMenu()
    }

    override func rightMouseDown(with event: NSEvent) {
        NSMenu.popUpContextMenu(buildContextMenu(), with: event, for: self)
    }
}

/// 方案 A 单一宽度受控顶栏工具切换项（合单 `left-tools` / `right-tools`）：
/// 依据 `ToolbarToolSwitcherLayout.Resolution` 在宽栏完整平铺（胶囊 + 独立 `+`）、
/// 中窄栏动态溢出（可见图标必含当前项 + `···`）与极窄栏紧凑下拉胶囊（`[当前图标 ▾]`）三档间平滑切换，
/// 零 `NSToolbarItem` 增删，且严格停留在各自侧栏竖缝内侧。
struct ToolbarToolSwitcher: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let region: Region
    let group: PanelGroup
    let resolution: ToolbarToolSwitcherLayout.Resolution

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        Group {
            switch resolution.mode {
            case .full:
                fullLayout(dark: dark, increasedContrast: increased)
            case .overflow:
                overflowLayout(dark: dark, increasedContrast: increased)
            case .compactPicker:
                compactPickerLayout(dark: dark, increasedContrast: increased)
            }
        }
        .frame(width: resolution.requiredWidth, height: ChromeMetrics.topbarTabHeight)
        .background(ContentFrameProbe(name: "group-tabs-" + group.id.uuidString))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L10n.string("Tools"))
    }

    private func fullLayout(dark: Bool, increasedContrast: Bool) -> some View {
        let mirrored = ToolbarToolSwitcherLayout.isAddButtonLeading(for: region)
        let toolsCapsule = HStack(spacing: ToolbarToolSwitcherLayout.segmentSpacing) {
            ForEach(resolution.visibleTools) { tool in
                ToolbarToolSegmentButton(
                    tool: tool,
                    title: ToolDisplayInfo.title(for: tool, workspace: workspace),
                    symbol: ToolDisplayInfo.symbol(for: tool),
                    selected: tool == group.selected,
                    groupID: group.id
                )
            }
        }
        .padding(.horizontal, ToolbarToolSwitcherLayout.capsuleHorizontalPadding)
        .frame(height: ChromeMetrics.topbarTabHeight)
        .modifier(ToolbarGlassCapsuleModifier(dark: dark, increasedContrast: increasedContrast))
        .background(ContentFrameProbe(name: "toolbar-\(region.rawValue)-tools-capsule"))
        .modifier(DropZone(name: "merge:" + group.id.uuidString,
                           enabled: layout.canMerge(layout.dragging, into: group),
                           shape: .capsule) {
            layout.move($0, into: group.id)
        })

        let addButton = ToolbarToolAddButton(
            group: group,
            dark: dark,
            increasedContrast: increasedContrast
        )

        return HStack(spacing: ToolbarToolSwitcherLayout.capsuleToAddSpacing) {
            if mirrored {
                addButton
                toolsCapsule
            } else {
                toolsCapsule
                addButton
            }
        }
    }

    private func overflowLayout(dark: Bool, increasedContrast: Bool) -> some View {
        let mirrored = ToolbarToolSwitcherLayout.isOverflowButtonLeading(for: region)
        let moreButton = Menu {
            ToolbarToolManageAndAddMenuContent(
                group: group,
                overflowTools: resolution.overflowTools,
                allTools: nil
            )
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(.secondary)
                .frame(
                    width: ToolbarToolSwitcherLayout.segmentWidth,
                    height: ChromeMetrics.toolbarSwitcherItemHeight
                )
                .contentShape(.capsule)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .help(L10n.string("More Tools"))
        .accessibilityLabel(L10n.string("More Tools"))
        .accessibilityIdentifier("group-add-button")
        .background(ContentFrameProbe(name: "group-add-" + group.id.uuidString))

        return HStack(spacing: ToolbarToolSwitcherLayout.segmentSpacing) {
            if mirrored {
                moreButton
            }
            ForEach(resolution.visibleTools) { tool in
                ToolbarToolSegmentButton(
                    tool: tool,
                    title: ToolDisplayInfo.title(for: tool, workspace: workspace),
                    symbol: ToolDisplayInfo.symbol(for: tool),
                    selected: tool == group.selected,
                    groupID: group.id
                )
            }
            if !mirrored {
                moreButton
            }
        }
        .padding(.horizontal, ToolbarToolSwitcherLayout.capsuleHorizontalPadding)
        .frame(height: ChromeMetrics.topbarTabHeight)
        .modifier(ToolbarGlassCapsuleModifier(dark: dark, increasedContrast: increasedContrast))
        .background(ContentFrameProbe(name: "toolbar-\(region.rawValue)-tools-capsule"))
        .modifier(DropZone(name: "merge:" + group.id.uuidString,
                           enabled: layout.canMerge(layout.dragging, into: group),
                           shape: .capsule) {
            layout.move($0, into: group.id)
        })
    }

    private func compactPickerLayout(dark: Bool, increasedContrast: Bool) -> some View {
        let activeTool = resolution.selectedTool ?? group.selected
        let activeTitle = ToolDisplayInfo.title(for: activeTool, workspace: workspace)
        let tight = resolution.requiredWidth < 38
        return Menu {
            ToolbarToolManageAndAddMenuContent(
                group: group,
                overflowTools: [],
                allTools: group.tabs
            )
        } label: {
            HStack(spacing: tight ? 1.5 : 3) {
                Image(systemName: ToolDisplayInfo.symbol(for: activeTool))
                    .font(.system(size: tight ? 12.5 : 13.5, weight: .medium))
                    .foregroundStyle(.primary)
                Image(systemName: "chevron.down")
                    .font(.system(size: 8, weight: .semibold))
                    .foregroundStyle(.secondary)
            }
            .frame(width: resolution.requiredWidth, height: ChromeMetrics.topbarTabHeight)
            .modifier(ToolbarGlassCapsuleModifier(dark: dark, increasedContrast: increasedContrast))
            .background(ContentFrameProbe(name: "toolbar-\(region.rawValue)-tools-capsule"))
            .contentShape(.capsule)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .overlay {
            ToolbarToolContextMenuBridge(
                tool: activeTool,
                title: activeTitle,
                layout: layout,
                workspace: workspace,
                application: application
            )
        }
        .help(activeTitle)
        .accessibilityLabel(activeTitle)
        .accessibilityIdentifier("group-add-button")
        .background(ContentFrameProbe(name: "group-add-" + group.id.uuidString))
        .modifier(DropZone(name: "merge:" + group.id.uuidString,
                           enabled: layout.canMerge(layout.dragging, into: group),
                           shape: .capsule) {
            layout.move($0, into: group.id)
        })
    }
}

private struct ToolbarToolAddButton: View {
    let group: PanelGroup
    let dark: Bool
    let increasedContrast: Bool
    @State private var hovered = false

    var body: some View {
        Menu {
            ToolbarToolManageAndAddMenuContent(
                group: group,
                overflowTools: [],
                allTools: nil
            )
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 13.5, weight: .medium))
                .foregroundStyle(.primary)
                .frame(width: ToolbarToolSwitcherLayout.addButtonWidth, height: ChromeMetrics.topbarTabHeight)
                .modifier(ToolbarGlassCircleModifier(
                    dark: dark,
                    increasedContrast: increasedContrast,
                    hovered: hovered
                ))
                .background(ContentFrameProbe(name: "group-add-" + group.id.uuidString))
                .contentShape(.circle)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .frame(width: ToolbarToolSwitcherLayout.addButtonWidth, height: ChromeMetrics.topbarTabHeight)
        .onHover { hovered = $0 }
        .help(L10n.string("Add Tool"))
        .accessibilityLabel(L10n.string("Add Tool"))
        .accessibilityIdentifier("group-add-button")
        .animation(.easeOut(duration: 0.12), value: hovered)
    }
}

private struct ToolbarToolSegmentButton: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(ApplicationWorkspace.self) private var application
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let tool: ToolID
    let title: String
    let symbol: String
    let selected: Bool
    let groupID: UUID
    @State private var hovered = false

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        Button {
            layout.select(tool, in: groupID)
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 13.5, weight: selected ? .medium : .regular))
                .foregroundStyle(selected || hovered ? .primary : .secondary)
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
            DragInspection.recordDrag(session, tool: tool, groupID: groupID,
                                      before: before, after: layout.dragging)
            #endif
        }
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
