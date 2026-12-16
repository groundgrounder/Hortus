import SwiftUI

/// 一个停靠区域：若干组工具，侧栏里上下排，底部面板里左右排，组间以 0.5 pt 细分隔线衔接。
struct RegionView: View {
    @Environment(Layout.self) private var layout
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let region: Region

    var body: some View {
        let groups = layout.availableGroups(in: region)
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let hairline = ChromeMetrics.hairlineBorderWidth(increasedContrast: increased)
        let dividerColor = ChromePalette.chromeHairline(dark: dark, increasedContrast: increased)
        if region == .bottom {
            HStack(spacing: 0) {
                ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                    if index > 0 {
                        Rectangle()
                            .fill(dividerColor)
                            .frame(width: hairline)
                    }
                    GroupView(region: region, group: group, isPrimaryGroup: index == 0)
                }
            }
        } else {
            VStack(spacing: 0) {
                ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                    if index > 0 {
                        Rectangle()
                            .fill(dividerColor)
                            .frame(height: hairline)
                    }
                    GroupView(region: region, group: group, isPrimaryGroup: index == 0)
                }
            }
        }
    }
}

struct GroupView: View {
    @Environment(Layout.self) private var layout
    @Environment(\.colorSchemeContrast) private var contrast
    let region: Region
    let group: PanelGroup
    let isPrimaryGroup: Bool

    /// 左右侧栏主组工具切换已收进唯一悬浮玻璃顶栏，仅底栏与次级拆分组保留组内 `TabStrip`。
    nonisolated static func showsHeaderTabStrip(region: Region, isPrimaryGroup: Bool) -> Bool {
        region == .bottom || !isPrimaryGroup
    }

    var body: some View {
        let increased = contrast == .increased
        let showsTabStrip = Self.showsHeaderTabStrip(region: region, isPrimaryGroup: isPrimaryGroup)
        let isPrimarySidebar = region != .bottom && isPrimaryGroup
        VStack(spacing: 0) {
            if showsTabStrip {
                TabStrip(region: region, group: group, showsInlineAddButton: true)
                    .padding(.horizontal, 10)
                    .padding(.top, region == .bottom ? 5 : 8)
                    .padding(.bottom, region == .bottom ? 5 : 8)
                    // 拖到标签栏：并入这一组
                    .modifier(DropZone(name: "merge:" + group.id.uuidString,
                                       enabled: layout.canMerge(layout.dragging, into: group), shape: .capsule) {
                        layout.move($0, into: group.id)
                    })
                Rectangle()
                    .fill(ChromePalette.subtleDivider(increasedContrast: increased))
                    .frame(height: ChromeMetrics.hairlineBorderWidth(increasedContrast: increased))
            }
            PanelContent(tool: group.selected, isInPrimarySidebar: isPrimarySidebar)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .background(ContentFrameProbe(name: "group-content-" + group.id.uuidString))
                // 拖到内容区：在这一组后面新开一组。高亮只盖住新组会出现的那一半
                .modifier(DropZone(name: "split:" + group.id.uuidString,
                                   enabled: layout.canSplit(layout.dragging, after: group), shape: .rect(cornerRadius: 10),
                                   preview: region == .bottom ? .trailing : .bottom) {
                    layout.split($0, to: region, after: group.id)
                })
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
                withAnimation(.snappy) { action(tool) }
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

struct TabStrip: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let region: Region
    let group: PanelGroup
    let showsInlineAddButton: Bool

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let fillsWidth = region != .bottom
        HStack(spacing: 6) {
            HStack(spacing: 2) {
                ForEach(group.tabs) { tool in
                    tab(tool, selected: tool == group.selected, fillsWidth: fillsWidth)
                }
            }
            .padding(ChromeMetrics.sidebarSegmentedPadding)
            .frame(maxWidth: fillsWidth ? .infinity : nil)
            .background(
                ChromePalette.segmentedTrackFill(dark: dark, increasedContrast: increased),
                in: .capsule
            )
            if region == .bottom {
                Spacer(minLength: 4)
            }
            if showsInlineAddButton {
                TabStripAddMenuButton(group: group)
            }
        }
        .lineLimit(1)
        .background(ContentFrameProbe(name: "group-tabs-" + group.id.uuidString))
    }

    private func tab(_ tool: ToolID, selected: Bool, fillsWidth: Bool) -> some View {
        TabStripItemView(
            tool: tool,
            title: title(tool),
            symbol: symbol(tool),
            selected: selected,
            fillsWidth: fillsWidth,
            groupID: group.id,
            contextMenu: { menu(for: tool) }
        )
    }

    private func title(_ tool: ToolID) -> String {
        if let staticTool = tool.staticTool { return staticTool.title }
        if let id = tool.terminalID {
            return workspace.terminals.tab(id)?.title ?? L10n.string("Terminal")
        }
        return ""
    }

    private func symbol(_ tool: ToolID) -> String {
        if let staticTool = tool.staticTool { return staticTool.symbol }
        if tool.terminalID != nil {
            return "terminal"
        }
        return "questionmark"
    }

    /// 不拖动也能移动或关闭工具
    @ViewBuilder private func menu(for tool: ToolID) -> some View {
        Menu(L10n.string("Move to")) {
            ForEach(Region.allCases) { region in
                Button(region.title) { withAnimation(.snappy) { layout.moveToRegion(tool, region) } }
            }
        }
        Menu(L10n.string("Split into a new group")) {
            ForEach(Region.allCases) { region in
                Button(region.title) { withAnimation(.snappy) { layout.split(tool, to: region) } }
            }
        }
        Divider()
        Button(L10n.string("Close %@", title(tool))) { workspace.closeTool(tool) }
    }
}

private struct TabStripItemView<MenuContent: View>: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let tool: ToolID
    let title: String
    let symbol: String
    let selected: Bool
    let fillsWidth: Bool
    let groupID: UUID
    @ViewBuilder let contextMenu: () -> MenuContent
    @State private var hovered = false

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        // 文本放得下完整标题时显示纯文字（macOS 27 全胶囊分段器），极窄时整段退回图标，绝不截断省略。
        ViewThatFits(in: .horizontal) {
            Text(title)
                .background(ContentFrameProbe(name: tool.probeName + "-title"))
                .fixedSize(horizontal: true, vertical: false)
            Image(systemName: symbol)
        }
        .font(.callout.weight(selected ? .semibold : .regular))
        .foregroundStyle(selected || hovered ? .primary : .secondary)
        .padding(.horizontal, fillsWidth ? 6 : 11)
        .frame(maxWidth: fillsWidth ? .infinity : nil, minHeight: ChromeMetrics.tabItemHeight)
        .background {
            if selected {
                Capsule()
                    .fill(ChromePalette.segmentedActiveFill(dark: dark, increasedContrast: increased))
                    .overlay {
                        Capsule()
                            .strokeBorder(
                                ChromePalette.segmentedActiveBorder(dark: dark, increasedContrast: increased),
                                lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: increased)
                            )
                    }
                    .shadow(
                        color: .black.opacity(dark ? 0.28 : 0.08),
                        radius: 2,
                        y: 1
                    )
            } else if hovered {
                Capsule()
                    .fill(ChromePalette.controlHoverFill(increasedContrast: increased))
            }
        }
        .contentShape(.capsule)
        .onHover { hovered = $0 }
        .onTapGesture { layout.select(tool, in: groupID) }
        .draggable(tool.token)
        // 拖动开始时亮出所有落点，结束（放下或取消）时收起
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
        .contextMenu { contextMenu() }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(title)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction { layout.select(tool, in: groupID) }
        .accessibilityAction(named: L10n.string("Close %@", title)) { workspace.closeTool(tool) }
        .help(title)
        .background(ContentFrameProbe(name: tool.probeName))
        .animation(.easeOut(duration: 0.12), value: selected)
        .animation(.easeOut(duration: 0.12), value: hovered)
    }
}

/// 顶栏 `+` 菜单与底栏/次级拆分组 `+` 按钮共用的工具添加菜单项。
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

/// 顶栏左右侧栏主组的纯图标液态玻璃工具切换胶囊（仿 Finder 视图切换组）：
/// 支持点击切换、悬停提示、右键「移到/拆分/关闭」菜单与拖拽合并/拆分。
struct ToolbarToolSwitcher: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
    let region: Region
    let group: PanelGroup

    var body: some View {
        HStack(spacing: 1) {
            ForEach(group.tabs) { tool in
                ToolbarToolSegmentButton(
                    tool: tool,
                    title: title(for: tool),
                    symbol: symbol(for: tool),
                    selected: tool == group.selected,
                    groupID: group.id
                )
            }
        }
        .padding(.horizontal, 2)
        .frame(height: ChromeMetrics.toolbarSwitcherItemHeight + 2)
        .modifier(DropZone(name: "merge:" + group.id.uuidString,
                           enabled: layout.canMerge(layout.dragging, into: group),
                           shape: .capsule) {
            layout.move($0, into: group.id)
        })
        .background(ContentFrameProbe(name: "group-tabs-" + group.id.uuidString))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L10n.string("Tools"))
    }

    private func title(for tool: ToolID) -> String {
        if let staticTool = tool.staticTool { return staticTool.title }
        if let id = tool.terminalID {
            return workspace.terminals.tab(id)?.title ?? L10n.string("Terminal")
        }
        return ""
    }

    private func symbol(for tool: ToolID) -> String {
        if let staticTool = tool.staticTool { return staticTool.symbol }
        if tool.terminalID != nil { return "terminal" }
        return "questionmark"
    }
}

private struct ToolbarToolSegmentButton: View {
    @Environment(Layout.self) private var layout
    @Environment(Workspace.self) private var workspace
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
                .font(.system(size: 13, weight: selected ? .medium : .regular))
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
        .contextMenu {
            Menu(L10n.string("Move to")) {
                ForEach(Region.allCases) { targetRegion in
                    Button(targetRegion.title) { withAnimation(.snappy) { layout.moveToRegion(tool, targetRegion) } }
                }
            }
            Menu(L10n.string("Split into a new group")) {
                ForEach(Region.allCases) { targetRegion in
                    Button(targetRegion.title) { withAnimation(.snappy) { layout.split(tool, to: targetRegion) } }
                }
            }
            Divider()
            Button(L10n.string("Close %@", title)) { workspace.closeTool(tool) }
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

/// 顶栏左右动态 `+` 圆形玻璃菜单按钮（随对应侧栏展开/收起显隐）。
struct ToolbarAddToolMenu: View {
    let group: PanelGroup

    var body: some View {
        Menu {
            AddToolMenuItems(groupID: group.id)
        } label: {
            Label(L10n.string("Add"), systemImage: "plus")
        }
        .menuIndicator(.hidden)
        .help(L10n.string("Add Tool"))
        .accessibilityLabel(L10n.string("Add Tool"))
        .accessibilityIdentifier("group-add-button")
        .background(ContentFrameProbe(name: "group-add-" + group.id.uuidString))
    }
}

private struct TabStripAddMenuButton: View {
    @Environment(\.colorSchemeContrast) private var contrast
    let group: PanelGroup
    @State private var hovered = false

    var body: some View {
        let increased = contrast == .increased
        Menu {
            AddToolMenuItems(groupID: group.id)
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(hovered ? .primary : .secondary)
                .frame(width: ChromeMetrics.tabItemHeight, height: ChromeMetrics.tabItemHeight)
                .background(
                    hovered ? ChromePalette.controlHoverFill(increasedContrast: increased) : .clear,
                    in: .circle
                )
                .contentShape(.circle)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .onHover { hovered = $0 }
        .help(L10n.string("Add Tool"))
        .accessibilityLabel(L10n.string("Add Tool"))
        .accessibilityIdentifier("group-add-button")
        .background(ContentFrameProbe(name: "group-add-" + group.id.uuidString))
    }
}
