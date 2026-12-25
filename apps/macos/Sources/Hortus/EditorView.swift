import AppKit
import HortusCore
import SwiftUI

/// 正文视图渲染模式单一真源（文件夹窗与单文件轻量窗共用）：
/// - 7 种伴随纯文本（`FileKind.plainText`）在阅读态与编辑态统一路由至单一 `NoteText` 宿主（阅读态为只读模式）；
/// - Markdown 在阅读态且开启源码模式时走只读 `NoteText`，其余阅读态走 `ReadingText`；
/// - 独立 Mermaid（`.mmd`）阅读态继续走 `ReadingText` 渲染图表。
enum EditorSurfacePolicy {
    nonisolated static func usesReadOnlySource(isReading: Bool, fileKind: FileKind, sourceMode: Bool) -> Bool {
        guard isReading else { return false }
        switch fileKind {
        case .plainText:
            return true
        case .markdown:
            return sourceMode
        case .mermaid:
            return false
        }
    }

    nonisolated static func usesRenderedReadingView(isReading: Bool, fileKind: FileKind, sourceMode: Bool) -> Bool {
        isReading && !usesReadOnlySource(isReading: isReading, fileKind: fileKind, sourceMode: sourceMode)
    }
}

enum TopbarTabsMode: Equatable, Sendable {
    case empty
    case single
    case multi
}

struct TopbarTabItemState: Equatable, Sendable {
    let path: String
    let isActive: Bool
    let isHovered: Bool
    let showsCapsuleSurface: Bool
    let showsCloseButton: Bool
    let showsLeadingSeparator: Bool
}

struct TopbarVisibleTabs: Equatable, Sendable {
    let visiblePaths: [String]
    let overflowPaths: [String]
    let tabWidth: CGFloat
    var showsOverflow: Bool { !overflowPaths.isEmpty }
}

enum TopbarTabsLayout {
    nonisolated static func mode(tabCount: Int) -> TopbarTabsMode {
        switch tabCount {
        case ...0: .empty
        case 1: .single
        default: .multi
        }
    }

    nonisolated static func itemStates(
        paths: [String],
        selected: String?,
        hovered: String?
    ) -> [TopbarTabItemState] {
        let single = paths.count == 1
        return paths.enumerated().map { index, path in
            let isActive = single || path == selected
            let isHovered = path == hovered
            let showsClose = single ? isHovered : (isActive || isHovered)
            let showsSeparator: Bool
            if single || index == 0 {
                showsSeparator = false
            } else {
                let prev = paths[index - 1]
                let prevActive = prev == selected
                let prevHovered = prev == hovered
                showsSeparator = !isActive && !isHovered && !prevActive && !prevHovered
            }
            return TopbarTabItemState(
                path: path,
                isActive: isActive,
                isHovered: isHovered,
                showsCapsuleSurface: isActive,
                showsCloseButton: showsClose,
                showsLeadingSeparator: showsSeparator
            )
        }
    }

    /// 单标签居中胶囊宽度：优先 180...340 pt 舒展显示，并随可用宽度自适应收缩。
    nonisolated static func singleTabWidth(availableWidth: CGFloat, titleWidth: CGFloat) -> CGFloat {
        let usable = max(1, availableWidth)
        let preferred = max(
            max(ChromeMetrics.topbarSingleTabMinWidth, 236),
            min(ChromeMetrics.topbarSingleTabMaxWidth, ceil(titleWidth) + 92)
        )
        return min(usable, preferred)
    }

    nonisolated static let outerInset: CGFloat = 3
    nonisolated static let pickerWidth: CGFloat = 30
    nonisolated static var minimumRailWidth: CGFloat {
        ChromeMetrics.topbarRailHorizontalPadding * 2 + ChromeMetrics.topbarMultiTabMinReadableWidth
            + ChromeMetrics.topbarRailTabSpacing + pickerWidth
    }

    /// 外轨与托管视图使用同一宽度预算。空间不足时保留当前标签及相邻项。
    nonisolated static func multiRailWidth(tabCount: Int, availableWidth: CGFloat) -> CGFloat {
        guard tabCount > 0 else { return 0 }
        let maximum = ChromeMetrics.topbarRailHorizontalPadding * 2
            + CGFloat(tabCount) * ChromeMetrics.topbarMultiTabMaxWidth
            + CGFloat(tabCount - 1) * ChromeMetrics.topbarRailTabSpacing
        return min(maximum, max(minimumRailWidth, availableWidth))
    }

    nonisolated static func visibleTabs(
        paths: [String], selected: String?, availableWidth: CGFloat
    ) -> TopbarVisibleTabs {
        guard !paths.isEmpty else { return TopbarVisibleTabs(visiblePaths: [], overflowPaths: [], tabWidth: 0) }
        let gap = ChromeMetrics.topbarRailTabSpacing
        let minimum = ChromeMetrics.topbarMultiTabMinReadableWidth
        let inner = multiRailWidth(tabCount: paths.count, availableWidth: availableWidth)
            - 2 * ChromeMetrics.topbarRailHorizontalPadding
        let equal = (inner - CGFloat(paths.count - 1) * gap) / CGFloat(paths.count)
        if equal >= minimum {
            return TopbarVisibleTabs(visiblePaths: paths, overflowPaths: [], tabWidth: equal)
        }
        let count = max(1, Int((inner - pickerWidth) / (minimum + gap)))
        let current = selected.flatMap { paths.firstIndex(of: $0) } ?? 0
        let start = min(max(0, current - count / 2), paths.count - count)
        let end = start + count
        return TopbarVisibleTabs(
            visiblePaths: Array(paths[start..<end]),
            overflowPaths: Array(paths[..<start] + paths[end...]),
            tabWidth: (inner - pickerWidth) / CGFloat(count) - gap
        )
    }

    /// 多栏受限轨道可见标签计算：严格遵守 `availableWidth` 上限不跨正文竖缝，空间足时保持 `>= 56 pt` + `▾`。
    nonisolated static func boundedVisibleTabs(
        paths: [String],
        selected: String?,
        availableWidth: CGFloat
    ) -> (visible: TopbarVisibleTabs, railWidth: CGFloat) {
        guard !paths.isEmpty else {
            return (TopbarVisibleTabs(visiblePaths: [], overflowPaths: [], tabWidth: 0), 0)
        }
        let budget = max(1, availableWidth)
        if budget >= minimumRailWidth {
            let visible = visibleTabs(paths: paths, selected: selected, availableWidth: budget)
            let railWidth = min(budget, multiRailWidth(tabCount: paths.count, availableWidth: budget))
            return (visible, railWidth)
        }
        let gap = ChromeMetrics.topbarRailTabSpacing
        let inner = max(1, budget - 2 * ChromeMetrics.topbarRailHorizontalPadding)
        let current = selected.flatMap { paths.firstIndex(of: $0) } ?? 0
        let activePath = paths[current]
        let overflow = paths.filter { $0 != activePath }
        let tabWidth = max(16, inner - pickerWidth - gap)
        return (
            TopbarVisibleTabs(visiblePaths: [activePath], overflowPaths: overflow, tabWidth: tabWidth),
            budget
        )
    }

    /// 窄多标签回收非激活项 `×` 关闭按钮宽度以留给文件名；仅单标签或激活态在行内保留 `×` 占位，非激活悬停以叠层显现。
    nonisolated static func reservesInlineCloseSlot(
        tabWidth: CGFloat,
        isSingle: Bool,
        isActive: Bool
    ) -> Bool {
        if isSingle { return true }
        return isActive && tabWidth >= 42
    }
}

struct EditorTabs: View {
    var maximumWidth: CGFloat
    var paneSlots: [ToolbarPaneSlot] = []

    var body: some View {
        EditorTabsContent(maximumWidth: maximumWidth, paneSlots: paneSlots)
            .modifier(ToolbarWindowActivityObserverModifier())
    }
}

private struct EditorTabsContent: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    @Environment(\.toolbarWindowActive) private var windowActive

    var maximumWidth: CGFloat
    var paneSlots: [ToolbarPaneSlot]
    @State private var hoveredPath: String?

    var body: some View {
        let tabs = workspace.tabs
        let dark = colorScheme == .dark
        let increased = contrast == .increased || contrastOverride
        if workspace.isMultiPane, !tabs.isEmpty {
            let slots = resolvedPaneSlots()
            GlassEffectContainer(spacing: 8) {
                ZStack(alignment: .leading) {
                    ForEach(slots) { slot in
                        if let pane = workspace.pane(id: slot.paneID) {
                            let paneTabs = workspace.tabs(in: pane.id)
                            if !paneTabs.isEmpty, slot.localWidth > 1 {
                                PaneEditorTabsRail(
                                    pane: pane,
                                    tabs: paneTabs,
                                    isFocused: pane.id == workspace.focusedPaneID,
                                    isDropTargeted: workspace.activeTabDropTarget == .mergeIntoPane(paneID: pane.id),
                                    slotWidth: slot.localWidth,
                                    dark: dark,
                                    increasedContrast: increased,
                                    windowActive: windowActive
                                )
                                .frame(width: slot.localWidth, height: ChromeMetrics.topbarTabHeight, alignment: .center)
                                .offset(x: slot.localMinX)
                            }
                        }
                    }
                }
            }
            .frame(width: maximumWidth, height: ChromeMetrics.topbarTabHeight, alignment: .leading)
        } else {
            let mode = TopbarTabsLayout.mode(tabCount: tabs.count)
            if mode != .empty {
                let paths = tabs.map(\.path)
                let horizontalInset = TopbarTabsLayout.outerInset
                let innerWidth = max(1, maximumWidth - horizontalInset * 2)
                let singlePaneID = workspace.panes.first?.id
                Group {
                    if mode == .single, let only = tabs.first,
                       let onlyState = TopbarTabsLayout.itemStates(
                           paths: paths, selected: workspace.selected, hovered: hoveredPath
                       ).first {
                        let singleWidth = TopbarTabsLayout.singleTabWidth(
                            availableWidth: innerWidth,
                            titleWidth: measureTitleWidth(only.title)
                        )
                        EditorSingleTabCapsule(
                            tab: only,
                            paneID: singlePaneID,
                            state: onlyState,
                            width: singleWidth,
                            dark: dark,
                            increasedContrast: increased,
                            windowActive: windowActive,
                            isMultiPane: false,
                            isFocusedPane: true,
                            isDropTargeted: false,
                            railProbeID: "editor-tabs-capsule",
                            onHoverChanged: { updateHover(path: only.path, isHovered: $0) }
                        )
                    } else {
                        let visible = TopbarTabsLayout.visibleTabs(
                            paths: paths, selected: workspace.selected, availableWidth: innerWidth
                        )
                        let visibleStates = TopbarTabsLayout.itemStates(
                            paths: visible.visiblePaths, selected: workspace.selected, hovered: hoveredPath
                        )
                        HStack(spacing: ChromeMetrics.topbarRailTabSpacing) {
                            ForEach(tabs.filter { visible.visiblePaths.contains($0.path) }, id: \.id) { tab in
                                let state = visibleStates.first { $0.path == tab.path } ?? TopbarTabItemState(
                                    path: tab.path, isActive: false, isHovered: false, showsCapsuleSurface: false,
                                    showsCloseButton: false, showsLeadingSeparator: false
                                )
                                EditorRailTabItem(
                                    tab: tab,
                                    paneID: singlePaneID,
                                    state: state,
                                    width: visible.tabWidth,
                                    dark: dark,
                                    increasedContrast: increased,
                                    windowActive: windowActive,
                                    isMultiPane: false,
                                    isFocusedPane: true,
                                    onHoverChanged: { updateHover(path: tab.path, isHovered: $0) }
                                )
                            }
                            if visible.showsOverflow {
                                EditorTabPicker(
                                    workspace: workspace,
                                    paneID: nil,
                                    opacity: ChromePalette.toolbarIconOpacity(
                                        windowActive: windowActive, dark: dark, increasedContrast: increased
                                    )
                                )
                                .frame(width: TopbarTabsLayout.pickerWidth, height: ChromeMetrics.topbarRailTabHeight)
                            }
                        }
                        .padding(.horizontal, ChromeMetrics.topbarRailHorizontalPadding)
                        .frame(height: ChromeMetrics.topbarTabHeight)
                        .modifier(ToolbarGlassCapsuleModifier(dark: dark, increasedContrast: increased))
                        .inspectionFrameProbe("editor-tabs-capsule")
                        .accessibilityIdentifier("editor-tabs-rail")
                    }
                }
                .padding(.horizontal, horizontalInset)
                .frame(width: maximumWidth, height: ChromeMetrics.topbarTabHeight, alignment: .center)
            }
        }
    }

    private func resolvedPaneSlots() -> [ToolbarPaneSlot] {
        let paneIDs = workspace.panes.map(\.id)
        if paneSlots.map(\.paneID) == paneIDs {
            return paneSlots
        }
        let widths = NoteSplitPolicy.paneWidths(
            ratios: workspace.panes.map(\.ratio),
            totalWidth: maximumWidth,
            dividerThickness: NoteSplitPolicy.dividerThickness
        )
        var cursor: CGFloat = 0
        let frames = zip(workspace.panes, widths).map { pane, width in
            let entry = (pane.id, cursor, cursor + width)
            cursor += width + NoteSplitPolicy.dividerThickness
            return entry
        }
        return NoteSplitToolbarLayout.mapPaneSlots(
            paneFramesInWindow: frames,
            hostMinX: 0,
            hostWidth: maximumWidth
        )
    }

    private func updateHover(path: String, isHovered: Bool) {
        if isHovered {
            hoveredPath = path
        } else if hoveredPath == path {
            hoveredPath = nil
        }
    }

    private func measureTitleWidth(_ title: String) -> CGFloat {
        let font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
        return ceil((title as NSString).size(withAttributes: [.font: font]).width)
    }

}

/// 多栏模式下单个正文分栏的独立液态玻璃标签轨（自带悬停态、独立 `▾` 溢出菜单、焦点圆点与弱化态）。
private struct PaneEditorTabsRail: View {
    @Environment(Workspace.self) private var workspace
    let pane: NotePane
    let tabs: [NoteTab]
    let isFocused: Bool
    let isDropTargeted: Bool
    let slotWidth: CGFloat
    let dark: Bool
    let increasedContrast: Bool
    let windowActive: Bool
    @State private var hoveredPath: String?

    var body: some View {
        let paths = tabs.map(\.path)
        let activePath = pane.selected ?? paths.first
        let horizontalInset = TopbarTabsLayout.outerInset
        let innerWidth = max(1, slotWidth - horizontalInset * 2)
        let railProbeID = "editor-pane-rail-" + pane.id.uuidString
        let railOpacity: Double = (isFocused || isDropTargeted)
            ? 1.0
            : ChromePalette.topbarUnfocusedPaneOpacity(increasedContrast: increasedContrast)

        Group {
            if tabs.count == 1, let only = tabs.first,
               let onlyState = TopbarTabsLayout.itemStates(
                   paths: paths, selected: activePath, hovered: hoveredPath
               ).first {
                let singleWidth = TopbarTabsLayout.singleTabWidth(
                    availableWidth: innerWidth,
                    titleWidth: measureTitleWidth(only.title)
                )
                EditorSingleTabCapsule(
                    tab: only,
                    paneID: pane.id,
                    state: onlyState,
                    width: singleWidth,
                    dark: dark,
                    increasedContrast: increasedContrast,
                    windowActive: windowActive,
                    isMultiPane: true,
                    isFocusedPane: isFocused,
                    isDropTargeted: isDropTargeted,
                    railProbeID: railProbeID,
                    onHoverChanged: { updateHover(path: only.path, isHovered: $0) }
                )
            } else {
                let layout = TopbarTabsLayout.boundedVisibleTabs(
                    paths: paths, selected: activePath, availableWidth: innerWidth
                )
                let visible = layout.visible
                let visibleStates = TopbarTabsLayout.itemStates(
                    paths: visible.visiblePaths, selected: activePath, hovered: hoveredPath
                )
                HStack(spacing: ChromeMetrics.topbarRailTabSpacing) {
                    ForEach(tabs.filter { visible.visiblePaths.contains($0.path) }, id: \.id) { tab in
                        let state = visibleStates.first { $0.path == tab.path } ?? TopbarTabItemState(
                            path: tab.path, isActive: false, isHovered: false, showsCapsuleSurface: false,
                            showsCloseButton: false, showsLeadingSeparator: false
                        )
                        EditorRailTabItem(
                            tab: tab,
                            paneID: pane.id,
                            state: state,
                            width: visible.tabWidth,
                            dark: dark,
                            increasedContrast: increasedContrast,
                            windowActive: windowActive,
                            isMultiPane: true,
                            isFocusedPane: isFocused,
                            onHoverChanged: { updateHover(path: tab.path, isHovered: $0) }
                        )
                    }
                    if visible.showsOverflow {
                        EditorTabPicker(
                            workspace: workspace,
                            paneID: pane.id,
                            opacity: ChromePalette.toolbarIconOpacity(
                                windowActive: windowActive, dark: dark, increasedContrast: increasedContrast
                            )
                        )
                        .frame(width: TopbarTabsLayout.pickerWidth, height: ChromeMetrics.topbarRailTabHeight)
                    }
                }
                .padding(.horizontal, ChromeMetrics.topbarRailHorizontalPadding)
                .frame(width: layout.railWidth, height: ChromeMetrics.topbarTabHeight)
                .modifier(ToolbarGlassCapsuleModifier(dark: dark, increasedContrast: increasedContrast))
                .overlay {
                    if isDropTargeted {
                        Capsule()
                            .strokeBorder(Color.accentColor, lineWidth: 2)
                            .allowsHitTesting(false)
                    } else if isFocused {
                        Capsule()
                            .strokeBorder(
                                ChromePalette.topbarFocusedPaneBorder(
                                    dark: dark,
                                    increasedContrast: increasedContrast,
                                    windowActive: windowActive
                                ),
                                lineWidth: increasedContrast ? 1.0 : 0.75
                            )
                            .allowsHitTesting(false)
                    }
                }
                .opacity(railOpacity)
                .inspectionFrameProbe(railProbeID)
                .accessibilityIdentifier("editor-tabs-rail")
            }
        }
        .padding(.horizontal, horizontalInset)
        .frame(width: slotWidth, height: ChromeMetrics.topbarTabHeight, alignment: .center)
    }

    private func updateHover(path: String, isHovered: Bool) {
        if isHovered {
            hoveredPath = path
        } else if hoveredPath == path {
            hoveredPath = nil
        }
    }

    private func measureTitleWidth(_ title: String) -> CGFloat {
        let font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
        return ceil((title as NSString).size(withAttributes: [.font: font]).width)
    }
}

private struct EditorTabPicker: NSViewRepresentable {
    let workspace: Workspace
    let paneID: UUID?
    let opacity: Double

    func makeNSView(context: Context) -> EditorTabPickerButton {
        let button = EditorTabPickerButton()
        let label = L10n.string("Open Note List")
        button.image = NSImage(systemSymbolName: "chevron.down", accessibilityDescription: label)
        button.imagePosition = .imageOnly
        button.isBordered = false
        button.refusesFirstResponder = true
        button.identifier = NSUserInterfaceItemIdentifier(
            paneID.map { "editor-tab-overflow-" + $0.uuidString } ?? "editor-tab-overflow"
        )
        button.setAccessibilityIdentifier("editor-tab-overflow")
        button.setAccessibilityLabel(label)
        button.toolTip = label
        button.target = button
        button.action = #selector(EditorTabPickerButton.showTabs)
        return button
    }

    func updateNSView(_ button: EditorTabPickerButton, context: Context) {
        button.workspace = workspace
        button.paneID = paneID
        button.identifier = NSUserInterfaceItemIdentifier(
            paneID.map { "editor-tab-overflow-" + $0.uuidString } ?? "editor-tab-overflow"
        )
        button.alphaValue = opacity
    }
}

@MainActor
final class EditorTabPickerButton: NSButton {
    weak var workspace: Workspace?
    var paneID: UUID?

    func tabMenu() -> NSMenu {
        let menu = NSMenu()
        guard let workspace else { return menu }
        let tabs = paneID.map { workspace.tabs(in: $0) } ?? workspace.tabs
        let activePath = paneID.flatMap { workspace.pane(id: $0)?.selected } ?? workspace.selected
        for tab in tabs {
            let item = NSMenuItem(title: tab.title, action: #selector(selectTab(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = tab.path
            item.toolTip = tab.path
            item.state = tab.path == activePath ? .on : .off
            menu.addItem(item)
        }
        return menu
    }

    @objc func showTabs() {
        present(tabMenu())
    }

    func present(_ menu: NSMenu) {
        let y = isFlipped ? bounds.maxY + 4 : bounds.minY - 4
        menu.popUp(positioning: nil, at: NSPoint(x: bounds.minX, y: y), in: self)
    }

    @objc private func selectTab(_ sender: NSMenuItem) {
        guard let workspace, let path = sender.representedObject as? String,
              workspace.tabs.contains(where: { $0.path == path }) else { return }
        if let paneID {
            workspace.focusPane(paneID, selecting: path)
        } else {
            workspace.openNote(path)
        }
    }
}

private struct EditorSingleTabCapsule: View {
    @Environment(Workspace.self) private var workspace
    let tab: NoteTab
    let paneID: UUID?
    let state: TopbarTabItemState
    let width: CGFloat
    let dark: Bool
    let increasedContrast: Bool
    let windowActive: Bool
    let isMultiPane: Bool
    let isFocusedPane: Bool
    let isDropTargeted: Bool
    let railProbeID: String
    let onHoverChanged: (Bool) -> Void
    @State private var closeHovered = false

    var body: some View {
        let showBalance = width >= 216
        let showsFocusDot = isMultiPane && isFocusedPane
        let railOpacity: Double = (!isMultiPane || isFocusedPane || isDropTargeted)
            ? 1.0
            : ChromePalette.topbarUnfocusedPaneOpacity(increasedContrast: increasedContrast)
        let textOpacity = ChromePalette.toolbarTextOpacity(
            windowActive: windowActive,
            dark: dark,
            increasedContrast: increasedContrast
        )
        HStack(spacing: 4) {
            if showBalance {
                Color.clear
                    .frame(width: 14, height: 1)
                    .allowsHitTesting(false)
            }
            TabDragButton(
                workspace: workspace,
                paneID: paneID,
                path: tab.path,
                title: tab.title,
                selected: isFocusedPane,
                hovered: state.isHovered,
                windowActive: windowActive,
                increasedContrast: increasedContrast,
                showsFocusDot: showsFocusDot
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityLabel(L10n.string("Open note %@", tab.title))
            .accessibilityAddTraits(.isSelected)
            Button {
                workspace.closeTab(tab.path)
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(closeHovered ? .primary : .secondary)
                    .opacity(textOpacity)
                    .frame(width: 18, height: 18)
                    .background(
                        closeHovered ? ChromePalette.controlHoverFill(increasedContrast: increasedContrast) : .clear,
                        in: .circle
                    )
                    .contentShape(.circle)
            }
            .buttonStyle(.plain)
            .opacity(state.showsCloseButton ? 1 : 0)
            .allowsHitTesting(state.showsCloseButton)
            .onHover { closeHovered = $0 }
            .inspectionFrameProbe("editor-tab-close-" + tab.path)
            .accessibilityLabel(L10n.string("Close %@", tab.title))
        }
        .padding(.leading, showBalance ? 8 : 10)
        .padding(.trailing, 5)
        .frame(width: width, height: ChromeMetrics.topbarTabHeight)
        .modifier(ToolbarGlassCapsuleModifier(dark: dark, increasedContrast: increasedContrast))
        .overlay {
            if isDropTargeted {
                Capsule()
                    .strokeBorder(Color.accentColor, lineWidth: 2)
                    .allowsHitTesting(false)
            } else if isMultiPane && isFocusedPane {
                Capsule()
                    .strokeBorder(
                        ChromePalette.topbarFocusedPaneBorder(
                            dark: dark,
                            increasedContrast: increasedContrast,
                            windowActive: windowActive
                        ),
                        lineWidth: increasedContrast ? 1.0 : 0.75
                    )
                    .allowsHitTesting(false)
            }
        }
        .opacity(railOpacity)
        .inspectionFrameProbe(railProbeID)
        .contentShape(.capsule)
        .onHover(perform: onHoverChanged)
        .contextMenu { TabContextMenu(path: tab.path) }
        .help(tab.path)
        .animation(.easeOut(duration: 0.12), value: state.isHovered)
    }
}

/// 多标签统一液态玻璃外轨内的单个自动等比变窄标签：
/// 激活项呈现柔和内浮胶囊并内联显示 `×`；非激活窄标签回收 `×` 占位留给文件名，悬停时以叠层 `×` 呈现零跳动。
private struct EditorRailTabItem: View {
    @Environment(Workspace.self) private var workspace
    let tab: NoteTab
    let paneID: UUID?
    let state: TopbarTabItemState
    let width: CGFloat
    let dark: Bool
    let increasedContrast: Bool
    let windowActive: Bool
    let isMultiPane: Bool
    let isFocusedPane: Bool
    let onHoverChanged: (Bool) -> Void
    @State private var closeHovered = false

    var body: some View {
        let reservesInlineClose = TopbarTabsLayout.reservesInlineCloseSlot(
            tabWidth: width,
            isSingle: false,
            isActive: state.isActive
        )
        let compact = width < 84
        let tight = width <= ChromeMetrics.topbarMultiTabMinReadableWidth
        let closeSize: CGFloat = tight ? 14 : 16
        let leadingPad: CGFloat = tight ? 4 : (compact ? 6 : 10)
        let trailingPad: CGFloat = reservesInlineClose ? (tight ? 3 : 5) : leadingPad
        let showBalance = state.isActive && width >= 170
        let showsFocusDot = isMultiPane && isFocusedPane && state.isActive
        let dividerOpacity = ChromePalette.toolbarDividerOpacity(
            windowActive: windowActive,
            increasedContrast: increasedContrast
        )

        HStack(spacing: tight ? 2 : 4) {
            if showBalance {
                Color.clear
                    .frame(width: closeSize, height: 1)
                    .allowsHitTesting(false)
            }
            TabDragButton(
                workspace: workspace,
                paneID: paneID,
                path: tab.path,
                title: tab.title,
                selected: state.isActive && (!isMultiPane || isFocusedPane),
                hovered: state.isHovered,
                windowActive: windowActive,
                increasedContrast: increasedContrast,
                showsFocusDot: showsFocusDot
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityLabel(L10n.string("Open note %@", tab.title))
            .accessibilityAddTraits(state.isActive ? .isSelected : [])
            if reservesInlineClose {
                closeButton(size: closeSize, overlayBacking: false)
            }
        }
        .padding(.leading, leadingPad)
        .padding(.trailing, trailingPad)
        .frame(width: width, height: ChromeMetrics.topbarRailTabHeight)
        .inspectionFrameProbe("editor-tab-slot-" + tab.path)
        .background { tabSurface }
        .overlay(alignment: .trailing) {
            if !reservesInlineClose && state.showsCloseButton {
                closeButton(size: closeSize, overlayBacking: true)
                    .padding(.trailing, tight ? 2 : 4)
            }
        }
        .overlay(alignment: .leading) {
            if state.showsLeadingSeparator {
                Rectangle()
                    .fill(ChromePalette.topbarTabSeparator(dark: dark, increasedContrast: increasedContrast))
                    .opacity(dividerOpacity)
                    .frame(width: ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast), height: 14)
                    .offset(x: -(ChromeMetrics.topbarRailTabSpacing / 2))
                    .inspectionFrameProbe("editor-tab-separator-" + tab.path)
                    .allowsHitTesting(false)
            }
        }
        .contentShape(.capsule)
        .onHover(perform: onHoverChanged)
        .contextMenu { TabContextMenu(path: tab.path) }
        .help(tab.path)
        .animation(.easeOut(duration: 0.12), value: state.isHovered)
        .animation(.easeOut(duration: 0.12), value: state.isActive)
    }

    private func closeButton(size: CGFloat, overlayBacking: Bool) -> some View {
        let textOpacity = ChromePalette.toolbarTextOpacity(
            windowActive: windowActive,
            dark: dark,
            increasedContrast: increasedContrast
        )
        return Button {
            workspace.closeTab(tab.path)
        } label: {
            Image(systemName: "xmark")
                .font(.system(size: size <= 14 ? 8 : 8.5, weight: .semibold))
                .foregroundStyle(closeHovered ? .primary : .secondary)
                .opacity(textOpacity)
                .frame(width: size, height: size)
                .background {
                    if closeHovered {
                        Circle().fill(ChromePalette.controlHoverFill(increasedContrast: increasedContrast))
                    } else if overlayBacking {
                        Circle().fill(ChromePalette.topbarRailActiveTabFill(dark: dark, increasedContrast: increasedContrast))
                    }
                }
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .onHover { closeHovered = $0 }
        .inspectionFrameProbe("editor-tab-close-" + tab.path)
        .accessibilityLabel(L10n.string("Close %@", tab.title))
    }

    @ViewBuilder private var tabSurface: some View {
        let pillOpacity = ChromePalette.toolbarSelectedPillOpacity(
            windowActive: windowActive,
            increasedContrast: increasedContrast
        )
        if state.showsCapsuleSurface {
            if isMultiPane && !isFocusedPane {
                Capsule()
                    .fill(ChromePalette.topbarUnfocusedActiveTabFill(dark: dark, increasedContrast: increasedContrast))
                    .opacity(pillOpacity)
            } else {
                Capsule()
                    .fill(ChromePalette.topbarRailActiveTabFill(dark: dark, increasedContrast: increasedContrast))
                    .overlay {
                        Capsule()
                            .strokeBorder(
                                ChromePalette.topbarRailActiveTabBorder(dark: dark, increasedContrast: increasedContrast),
                                lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast)
                            )
                    }
                    .opacity(pillOpacity)
            }
        } else if state.isHovered {
            Capsule()
                .fill(ChromePalette.topbarTabHoverFill(dark: dark, increasedContrast: increasedContrast))
                .opacity(pillOpacity)
        }
    }
}

/// 顶部标签胶囊的右键菜单；与 TabDragButton.contextMenu() 共享单一 TabContextMenuModel 定义。
private struct TabContextMenu: View {
    @Environment(Workspace.self) private var workspace
    let path: String

    var body: some View {
        let model = TabContextMenuModel.build(for: path, in: workspace)
        Button(L10n.string("Split Right")) {
            workspace.splitTabRight(path)
        }
        .disabled(!model.canSplitRight)
        ForEach(model.moveTargets, id: \.paneID) { target in
            Button(L10n.string("Move to Split %lld", Int64(target.displayIndex))) {
                workspace.moveTab(path, toPane: target.paneID)
            }
        }
        Divider()
        Button(L10n.string("Close Tab")) { workspace.closeTab(path) }
        Button(L10n.string("Close Other Tabs")) { workspace.closeOtherTabs(keeping: path) }
            .disabled(!model.canCloseOthers)
        Divider()
        Button(L10n.string("Close All Tabs")) { workspace.closeAllTabs() }
    }
}

struct EditorView: View {
    @Environment(Workspace.self) private var workspace
    var paneID: UUID? = nil

    var body: some View {
        let effectivePaneID = paneID ?? workspace.focusedPaneID
        let isFocusedPane = effectivePaneID == workspace.focusedPaneID
        let note = workspace.current(for: effectivePaneID)
        let readable = note?.loading == false && note?.error == nil ? note : nil
        let path = readable?.path ?? ""
        let hasNotice = readable?.document.map { $0.issue != .none || $0.readOnlyReason != nil } ?? false
        let paneFocusSession: DiagramFocusSession? = {
            guard isFocusedPane, let session = workspace.focusSession, session.note == readable?.path else { return nil }
            return session
        }()
        let showsRightEdgeSplitDrop = workspace.activeTabDropTarget == .splitRight(paneID: effectivePaneID)
        let activatePane: () -> Void = { workspace.focusPane(effectivePaneID) }

        VStack(spacing: 0) {
            if let document = readable?.document, hasNotice {
                DocumentNotice(
                    document: document,
                    closeLabel: L10n.string("Close Tab"),
                    onCloseMissing: { workspace.closeTab(path) }
                )
                .simultaneousGesture(TapGesture().onEnded(activatePane))
            }
            ZStack {
                if let document = readable?.document,
                   EditorSurfacePolicy.usesRenderedReadingView(
                       isReading: document.reading,
                       fileKind: document.fileKind,
                       sourceMode: document.sourceMode
                   ) {
                    ReadingText(document: document, path: readable?.path ?? "", vault: workspace.root ?? "",
                                fontSize: workspace.fontSize, service: workspace.diagrams, core: workspace.diagramCore,
                                openSource: { start, length in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.switchToEditing(document: document, anchor: start, selectionLength: length)
                                },
                                openSourceEntry: { start, length, viewportOffset, entryTarget in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.switchToEditing(
                                        document: document,
                                        anchor: start,
                                        selectionLength: length,
                                        viewportOffset: viewportOffset,
                                        entryTarget: entryTarget
                                    )
                                },
                                remember: { ordinal, nodes in
                                    if let path = readable?.path { workspace.rememberDiagram(note: path, block: ordinal, collapsed: nodes) }
                                },
                                onFocus: { ordinal in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.enterFocus(block: ordinal)
                                },
                                onActivate: activatePane,
                                refreshToken: workspace.diagramRefreshToken,
                                knowledgeHandle: workspace.context?.handle,
                                knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                                openLink: { target, heading in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.openLink(source: path, target: target, heading: heading)
                                },
                                openResolvedLink: { targetPath, heading in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.openResolvedLink(path: targetPath, heading: heading)
                                },
                                openSourceLink: { rawLink in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.openSourceLink(source: path, rawLink: rawLink)
                                },
                                showTag: { tag in
                                    workspace.focusPane(effectivePaneID, selecting: path)
                                    workspace.showTag(tag)
                                },
                                bodyFont: workspace.bodyFont,
                                codeFont: workspace.codeFont)
                    .ignoresSafeArea(edges: hasNotice ? [] : .top)
                } else {
                NoteText(text: readable?.text ?? "", path: readable?.path ?? "", vault: workspace.root ?? "", fontSize: workspace.fontSize,
                         service: workspace.diagrams, core: workspace.diagramCore, document: readable?.document,
                         sourceMode: readable?.document?.sourceMode ?? false,
                         readOnlySource: readable?.document.map {
                             EditorSurfacePolicy.usesReadOnlySource(
                                 isReading: $0.reading,
                                 fileKind: $0.fileKind,
                                 sourceMode: $0.sourceMode
                             )
                         } ?? false,
                         remember: { ordinal, nodes in
                             if let path = readable?.path { workspace.rememberDiagram(note: path, block: ordinal, collapsed: nodes) }
                         },
                         onFocus: { ordinal in
                             workspace.focusPane(effectivePaneID, selecting: path)
                             workspace.enterFocus(block: ordinal)
                         },
                         onActivate: activatePane,
                         refreshToken: workspace.diagramRefreshToken,
                         knowledgeHandle: workspace.context?.handle,
                         knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                         knowledgeLocked: workspace.context?.knowledgeRewritePaths.contains(path) == true,
                         openLink: { target, heading in
                             workspace.focusPane(effectivePaneID, selecting: path)
                             workspace.openLink(source: path, target: target, heading: heading)
                         },
                         openResolvedLink: { targetPath, heading in
                             workspace.focusPane(effectivePaneID, selecting: path)
                             workspace.openResolvedLink(path: targetPath, heading: heading)
                         },
                         openSourceLink: { rawLink in
                             workspace.focusPane(effectivePaneID, selecting: path)
                             workspace.openSourceLink(source: path, rawLink: rawLink)
                         },
                         openSourceEntry: readable?.document.map { document in
                             { start, length, viewportOffset, entryTarget in
                                 workspace.focusPane(effectivePaneID, selecting: path)
                                 workspace.switchToEditing(
                                     document: document,
                                     anchor: start,
                                     selectionLength: length,
                                     viewportOffset: viewportOffset,
                                     entryTarget: entryTarget
                                 )
                             }
                         },
                         showTag: { tag in
                             workspace.focusPane(effectivePaneID, selecting: path)
                             workspace.showTag(tag)
                         },
                         bodyFont: workspace.bodyFont,
                         codeFont: workspace.codeFont)
                .ignoresSafeArea(edges: hasNotice ? [] : .top)
                .opacity(readable == nil ? 0 : 1)
                .allowsHitTesting(readable != nil)
                .accessibilityHidden(readable == nil)
                }
                if workspace.root == nil && note == nil {
                    EmptyWorkspace()
                } else if let note {
                    if note.loading { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity) }
                    else if let error = note.error {
                        ContentUnavailableView("Unable to Read Note", systemImage: "doc.badge.ellipsis", description: Text(error))
                            .simultaneousGesture(TapGesture().onEnded(activatePane))
                    }
                } else {
                    ContentUnavailableView("Select a note", systemImage: "doc.text", description: Text("Open a Markdown or Mermaid note from the file tree"))
                        .simultaneousGesture(TapGesture().onEnded(activatePane))
                }
                if let session = paneFocusSession {
                    FocusOverlay(session: session, core: workspace.diagramCore, service: workspace.diagrams, fontSize: workspace.fontSize,
                                 revision: session.document.revision,
                                 refreshToken: workspace.diagramRefreshToken,
                                 onExit: { workspace.exitFocus() },
                                 onJump: { workspace.jumpFromFocus(range: $0) },
                                 onCollapse: { nodes in
                                     workspace.rememberDiagramNow(note: session.note, block: session.ordinal, collapsed: nodes)
                                     workspace.refreshDiagramBodies()
                                 },
                                 onPersist: { scale, x, y in
                                     workspace.rememberDiagramFocus(note: session.note, block: session.ordinal,
                                                                    scale: scale, x: x, y: y)
                                 },
                                 onOpenLink: { target, heading in
                                     workspace.openLinkFromFocus(session: session, target: target, heading: heading)
                                 })
                        .id(session.id)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(Color(nsColor: .textBackgroundColor).ignoresSafeArea(edges: .top))
                }
                if showsRightEdgeSplitDrop {
                    PaneRightEdgeSplitDropOverlay()
                }
            }
            if isFocusedPane,
               let document = readable?.document,
               FormatToolbarPolicy.isVisible(
                   hasDocument: true,
                   isReading: document.reading,
                   isMarkdown: document.isMarkdown,
                   inFocusMode: paneFocusSession != nil,
                   isUserEnabled: workspace.application?.showFormatToolbar ?? true
               ) {
                FormatToolbarView(
                    state: document.formatToolbarState,
                    isExternalLocked: workspace.context?.knowledgeRewritePaths.contains(path) == true
                ) { action in
                    _ = document.mountedTextView?.applyFormatAction(action)
                }
                .inspectionFrameProbe("format-toolbar-pane-" + effectivePaneID.uuidString)
            }
            if isFocusedPane, let message = workspace.knowledgeMessage {
                Text(message).font(.callout).foregroundStyle(.secondary)
                    .padding(.horizontal, 12).padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.bar)
                    .accessibilityIdentifier("knowledge-message")
            }
        }
        .inspectionFrameProbe("editor-pane-body-" + effectivePaneID.uuidString)
        .background {
            if isFocusedPane {
                Color.clear
                    .allowsHitTesting(false)
                    .inspectionFrameProbe("editor-column")
            }
        }
    }
}

/// 拖拽笔记标签至任意分栏右缘热区（38%）时的虚线落点提示浮层。
private struct PaneRightEdgeSplitDropOverlay: View {
    var body: some View {
        GeometryReader { proxy in
            let overlayWidth = max(120, proxy.size.width * TabDragGeometry.rightEdgeZoneRatio)
            let shape = RoundedRectangle(cornerRadius: ChromeMetrics.floatingPillRadius, style: .continuous)
            ZStack {
                shape
                    .fill(Color.accentColor.opacity(0.14))
                shape
                    .strokeBorder(
                        Color.accentColor,
                        style: StrokeStyle(lineWidth: 1.5, dash: [6, 4])
                    )
                Text(L10n.string("Drop to Split"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tint)
                    .padding(.horizontal, 13)
                    .padding(.vertical, 6)
                    .chromeGlassSurface(in: Capsule(), interactive: false, drawsBorder: true)
            }
            .frame(width: overlayWidth)
            .padding(.top, 56)
            .padding(.trailing, 10)
            .padding(.bottom, 10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
        }
        .allowsHitTesting(false)
        .inspectionFrameProbe("editor-drop-to-split-overlay")
    }
}

struct DocumentNotice: View {
    let document: NoteDocument
    var closeLabel: String?
    var onCloseMissing: (() -> Void)?

    var body: some View {
        if document.issue != .none || document.readOnlyReason != nil {
            VStack(alignment: .leading, spacing: 6) {
                Text(L10n.documentMessage(issue: document.issue, readOnlyReason: document.readOnlyReason, raw: document.message))
                    .foregroundStyle(.secondary).textSelection(.enabled)
                HStack(spacing: 16) {
                    switch document.issue {
                    case .conflict:
                        Button("Use Disk Version") { Task { await document.useDisk() } }
                        Button("Keep Mine") { Task { await document.saveNow(.keepMine) } }
                        Button("Save Conflict Copy") { Task { await document.saveNow(.conflictCopy) } }
                    case .missing:
                        Button("Save to Original Path") { Task { await document.saveNow(.recreate) } }
                        if let onCloseMissing {
                            Button(closeLabel ?? L10n.string("Close Window")) { onCloseMissing() }
                        } else {
                            CloseMissingNote()
                        }
                    case .recovery:
                        Button("Restore") { Task { await document.recover(true) } }.disabled(document.readOnlyReason != nil)
                        Button("Discard") { Task { await document.recover(false) } }
                    case .saveFailed:
                        Button("Retry Save") { Task { await document.saveNow() } }
                    case .none: EmptyView()
                    }
                }.buttonStyle(.link).disabled(document.marked)
            }
            .font(.callout).frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 30).padding(.vertical, 10)
        }
    }
}

private struct CloseMissingNote: View {
    @Environment(Workspace.self) private var workspace
    var body: some View { Button("Close Tab") { workspace.closeTab() } }
}

enum WelcomeRecentFoldersPolicy {
    nonisolated static let displayLimit = 6

    nonisolated static func displayed<T>(_ recent: [T]) -> [T] {
        Array(recent.prefix(displayLimit))
    }
}

private struct EmptyWorkspace: View {
    @Environment(Workspace.self) private var workspace
    var body: some View {
        let visibleRecent = WelcomeRecentFoldersPolicy.displayed(workspace.recent)
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Hortus").font(.largeTitle.weight(.semibold))
                Text("Open a folder to start reading.").foregroundStyle(.secondary)
            }
            Button("Open Folder…") { workspace.chooseFolder() }
                .buttonStyle(.borderedProminent).controlSize(.large)
                .disabled(workspace.opening)
            if !visibleRecent.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Recent").font(.callout.weight(.medium)).foregroundStyle(.secondary)
                    ForEach(visibleRecent) { recent in
                        Button { Task { await workspace.openFolder(recent.path) } } label: {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(URL(fileURLWithPath: recent.path).lastPathComponent)
                                Text(recent.path).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                            }.contentShape(Rectangle())
                        }.buttonStyle(.plain)
                    }
                }
            }
        }
        .frame(maxWidth: 460, alignment: .leading)
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
