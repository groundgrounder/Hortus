import AppKit
import SwiftUI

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
    var paneSlots: [ToolbarPaneSlot] = []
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
        EditorTabs(maximumWidth: model.maximumWidth, paneSlots: model.paneSlots)
            .inspectionFrameProbe("editor-tabs-probe")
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

/// 主窗 AppKit `NSToolbar` 单一拥有者与代理：
/// - 永久持有 `.sidebarTrackingSeparator`（dividerIndex 0）与 `.inspectorTrackingSeparator`（dividerIndex 1），
///   拖拽侧栏与跨阈值切换期间零移除重建；
/// - 6 枚独立圆钮均为原生 `NSButton(bezelStyle: .toolbar)`（36×36 pt、原生 ~13–14 pt 模板 SF Symbol、零 16 pt 硬覆写）；
/// - 3 枚复合胶囊宿主（`left-tools` / `editor-tabs` / `right-tools`）复用稳定 `NSHostingView` 与 Auto Layout 宽度约束，
///   实时响应分栏拖拽、窗口缩放、`.iconAndLabel` 切换与窗口活跃态失焦变暗。
@MainActor
final class ShellToolbarController: NSObject, NSToolbarDelegate {
    enum ItemID {
        static let leftPanel = NSToolbarItem.Identifier("left-panel")
        static let leftTools = NSToolbarItem.Identifier("left-tools")
        static let leftAdd = NSToolbarItem.Identifier("left-add")
        static let sourceMode = NSToolbarItem.Identifier("source-mode")
        static let editorTabs = NSToolbarItem.Identifier("editor-tabs")
        static let readEditToggle = NSToolbarItem.Identifier("read-edit-toggle")
        static let rightAdd = NSToolbarItem.Identifier("right-add")
        static let rightTools = NSToolbarItem.Identifier("right-tools")
        static let rightPanel = NSToolbarItem.Identifier("right-panel")
        static let panels = [leftPanel, rightPanel]
    }

    private static let buttonSize: CGFloat = ChromeMetrics.topbarTabHeight
    private static let leftInterItemGap: CGFloat = 4
    private static let rightInterItemGap: CGFloat = 8
    private static let addItemSpacing: CGFloat = 8
    private static let leadingTrafficLightX: CGFloat = 96
    private static let trailingEdgeInset: CGFloat = 8

    private weak var splitViewController: VaultSplitViewController?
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
    #if DEBUG
    private var addGroupProbes: [Region: NonInterceptingInspectionFrameView] = [:]
    #endif

    private nonisolated(unsafe) var windowObservers: [NSObjectProtocol] = []
    private var displayModeObservation: NSKeyValueObservation?
    private var lastDisplayMode: NSToolbar.DisplayMode?
    private nonisolated(unsafe) var contrastObserver: NSObjectProtocol?
    private let forcedContrast: Bool
    var systemContrast: () -> Bool = { NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast }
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
        let paneSlots: [ToolbarPaneSlot]
        let needsPostLayoutSlotSync: Bool
        let isReading: Bool
        let isSourceMode: Bool
    }

    init(
        splitViewController: VaultSplitViewController,
        application: ApplicationWorkspace,
        layout: Layout,
        workspace: Workspace,
        contrastOverride: Bool
    ) {
        self.splitViewController = splitViewController
        self.application = application
        self.layout = layout
        self.workspace = workspace
        forcedContrast = contrastOverride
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
        contrastObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshContrast() }
        }
        refreshContrast()
        displayModeObservation = toolbar.observe(\.displayMode, options: [.old, .new]) { [weak self] _, change in
            guard change.oldValue != change.newValue else { return }
            MainActor.assumeIsolated {
                self?.scheduleDeferredSynchronize()
            }
        }
    }

    func refreshContrast() {
        contrastOverride = forcedContrast || systemContrast()
        splitViewController?.appearance.increasedContrast = contrastOverride
        updateSourceModeButtonAppearance()
    }

    deinit {
        if let contrastObserver { NSWorkspace.shared.notificationCenter.removeObserver(contrastObserver) }
        for observer in windowObservers {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    func attach(to window: NSWindow) {
        if let application {
            let desiredMode: NSToolbar.DisplayMode = application.showToolbarLabels ? .iconAndLabel : .iconOnly
            if toolbar.displayMode != desiredMode {
                toolbar.displayMode = desiredMode
            }
        }

        if window.toolbar !== toolbar {
            window.toolbar = toolbar
        }

        if observedWindow !== window {
            removeWindowObservers()
            observedWindow = window
            lastDisplayMode = toolbar.displayMode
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
                            self.scheduleDeferredSynchronize()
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

    func scheduleGeometrySynchronize() {
        scheduleDeferredSynchronize()
    }

    private func windowRect(of view: NSView) -> NSRect? {
        guard let observedWindow, let hostWindow = view.window, !view.bounds.isEmpty else { return nil }
        let frame = view.convert(view.bounds, to: nil)
        return hostWindow === observedWindow
            ? frame
            : observedWindow.convertFromScreen(hostWindow.convertToScreen(frame))
    }

    var editorTabsHostFrameInWindow: NSRect? {
        guard let host = hostViews[ItemID.editorTabs] else { return nil }
        return windowRect(of: host)
    }

    private func scheduleDeferredSynchronize() {
        guard !deferredSyncScheduled else { return }
        deferredSyncScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.deferredSyncScheduled = false
            self.synchronize()
        }
    }

    func observeContent() {
        _ = workspace?.root
        _ = workspace?.tabs
        _ = workspace?.selected
        _ = workspace?.panes
        _ = workspace?.focusedPaneID
        _ = workspace?.current?.document?.fileKind
        _ = workspace?.current?.document?.reading
        _ = workspace?.current?.document?.sourceMode
        _ = application?.showToolbarLabels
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
        var displayModeChanged = false
        if let window = observedWindow {
            if lastDisplayMode != toolbar.displayMode {
                lastDisplayMode = toolbar.displayMode
                displayModeChanged = true
                (window.windowController as? VaultWindowController)?.updateMinimumFrameSize()
            }
            updateWindowActiveState(window.isKeyWindow)
        }
        let desired = computeDesiredState()
        applyHostedModels(desired)
        reconcileToolbarItems(desired)
        updateDynamicButtonStates(desired)
        let editorTabsWidthChanged = updateHostWidths(desired)
        ApplicationWorkspace.syncToolbarItemLabels(
            in: toolbar, isReading: desired.isReading,
            compactLeft: desired.leftShown && desired.leftWidth < 200 && toolbar.displayMode == .iconAndLabel
        )
        if desired.needsPostLayoutSlotSync || displayModeChanged || (editorTabsWidthChanged && !desired.paneSlots.isEmpty) {
            scheduleDeferredSynchronize()
        }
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
        let container = panelButton.superview ?? panelButton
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
        let container = panelButton.superview ?? panelButton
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
            let resolved = VaultSplitViewController.resolveSidebarWidths(
                totalWidth: windowWidth,
                dividerThickness: splitViewController?.splitView.dividerThickness ?? 1,
                leftShown: leftShown,
                rightShown: rightShown,
                requestedLeft: layout?.size[.left] ?? Layout.defaultSidebarWidth,
                requestedRight: layout?.size[.right] ?? Layout.defaultSidebarWidth,
                minimumDetailWidth: splitViewController?.preferredMinimumDetailWidth ?? VaultSplitViewController.minimumDetailWidth
            )
            leftWidth = resolved.left
            rightWidth = resolved.right
        }

        let leftGroups = leftShown ? (layout?.availableGroups(in: .left) ?? []) : []
        let rightGroups = rightShown ? (layout?.availableGroups(in: .right) ?? []) : []
        let addReservation = addButtonReservation()

        let leftResolution: ToolbarToolSwitcherLayout.Resolution? = leftGroups.isEmpty ? nil : {
            var budget = ToolbarToolSwitcherLayout.availableWidth(
                for: .left,
                sidebarWidth: leftWidth,
                fixedChromeWidth: leftFixedChromeWidth()
            )
            // 图标模式下原生容器已包含按钮的右侧间距，窄栏可收回重复预留的间距。
            if toolbar.displayMode == .iconOnly && budget < Self.buttonSize {
                budget = min(Self.buttonSize, budget + Self.leftInterItemGap)
            }
            guard budget >= Self.buttonSize else { return nil }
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
            guard budget >= Self.buttonSize else { return nil }
            return ToolbarToolSwitcherLayout.resolve(
                availableWidth: budget,
                groupedTools: rightGroups.map(\.tabs),
                selections: rightGroups.map(\.selected),
                active: layout?.lastSelectedTool,
                addReservation: addReservation
            )
        }()

        let tabs = workspace?.tabs ?? []
        let panes = workspace?.panes ?? []
        let isMultiPane = panes.count > 1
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

        let editorTabsWidth: CGFloat
        let paneSlots: [ToolbarPaneSlot]
        var needsPostLayoutSlotSync = false

        if isMultiPane && hasTabs {
            let sourceTrailingEdge: CGFloat = {
                guard showsSourceMode else { return centerLeading }
                if let button = buttons[ItemID.sourceMode],
                   let rect = windowRect(of: button.superview ?? button),
                   rect.width > 1, rect.maxX >= centerLeading - 12, rect.maxX < centerTrailing {
                    return rect.maxX + 6
                }
                return centerLeading + sourceSlot + 4
            }()
            let readEditLeadingEdge: CGFloat = {
                guard showsReadEditToggle else { return centerTrailing }
                if let button = buttons[ItemID.readEditToggle],
                   let rect = windowRect(of: button.superview ?? button),
                   rect.width > 1, rect.minX > sourceTrailingEdge, rect.minX <= centerTrailing + 12 {
                    return rect.minX - 6
                }
                return centerTrailing - readEditSlot - 4
            }()
            let liveSpan = floor(readEditLeadingEdge - sourceTrailingEdge - 4)
            editorTabsWidth = max(1, min(maxTabsBudget, liveSpan > 1 ? liveSpan : maxTabsBudget))

            let liveGeometries = splitViewController?.noteSplitController?.paneGeometriesInWindow() ?? []
            let paneFramesInWindow: [(paneID: UUID, minX: CGFloat, maxX: CGFloat)]
            if liveGeometries.count == panes.count,
               liveGeometries.allSatisfy({ $0.frameInWindow.width > 1 }) {
                paneFramesInWindow = liveGeometries.map { ($0.paneID, $0.frameInWindow.minX, $0.frameInWindow.maxX) }
            } else {
                let divider = splitViewController?.splitView.dividerThickness ?? 1
                let detailLeft = leftShown ? (leftWidth + divider) : 0
                let detailRight = windowWidth - (rightShown ? (rightWidth + divider) : 0)
                let detailWidth = max(1, detailRight - detailLeft)
                let widths = NoteSplitPolicy.paneWidths(
                    ratios: panes.map(\.ratio),
                    totalWidth: detailWidth,
                    dividerThickness: divider
                )
                var cursor = detailLeft
                paneFramesInWindow = zip(panes, widths).map { pane, width in
                    let entry = (pane.id, cursor, cursor + width)
                    cursor += width + divider
                    return entry
                }
                if observedWindow != nil {
                    needsPostLayoutSlotSync = true
                }
            }

            let hostMinX: CGFloat
            let hostWidth: CGFloat
            if let actualHost = editorTabsHostFrameInWindow,
               abs(actualHost.width - editorTabsWidth) <= 2.0 {
                hostMinX = actualHost.minX
                hostWidth = actualHost.width
            } else {
                let centeredOffset = max(0, (readEditLeadingEdge - sourceTrailingEdge - editorTabsWidth) / 2)
                hostMinX = sourceTrailingEdge + centeredOffset
                hostWidth = editorTabsWidth
                if observedWindow != nil {
                    needsPostLayoutSlotSync = true
                }
            }
            paneSlots = NoteSplitToolbarLayout.mapPaneSlots(
                paneFramesInWindow: paneFramesInWindow,
                hostMinX: hostMinX,
                hostWidth: hostWidth
            )
        } else {
            editorTabsWidth = Self.computeEditorTabsWidth(tabs: tabs, maxBudget: maxTabsBudget)
            paneSlots = []
        }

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
            paneSlots: paneSlots,
            needsPostLayoutSlotSync: needsPostLayoutSlotSync,
            isReading: isReading,
            isSourceMode: isSourceMode
        )
    }

    private static func computeEditorTabsWidth(tabs: [NoteTab], maxBudget: CGFloat) -> CGFloat {
        guard !tabs.isEmpty else { return 0 }
        let horizontalInset = TopbarTabsLayout.outerInset
        let innerBudget = max(1, maxBudget - horizontalInset * 2)
        if tabs.count == 1, let only = tabs.first {
            let font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
            let titleWidth = ceil((only.title as NSString).size(withAttributes: [.font: font]).width)
            let single = TopbarTabsLayout.singleTabWidth(availableWidth: innerBudget, titleWidth: titleWidth)
            return min(maxBudget, single + horizontalInset * 2)
        }
        let rail = TopbarTabsLayout.multiRailWidth(tabCount: tabs.count, availableWidth: innerBudget)
        return rail + horizontalInset * 2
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
        if desired.showsEditorTabs {
            if abs(editorTabsModel.maximumWidth - desired.editorTabsWidth) > 0.25 {
                editorTabsModel.maximumWidth = desired.editorTabsWidth
            }
            if editorTabsModel.paneSlots != desired.paneSlots {
                editorTabsModel.paneSlots = desired.paneSlots
            }
        } else if !editorTabsModel.paneSlots.isEmpty {
            editorTabsModel.paneSlots = []
        }
    }

    @discardableResult
    private func updateHostWidths(_ desired: DesiredState) -> Bool {
        if let leftRes = desired.leftResolution {
            _ = updateHostWidth(for: ItemID.leftTools, width: max(Self.buttonSize, leftRes.capsuleWidth))
        }
        if let rightRes = desired.rightResolution {
            _ = updateHostWidth(for: ItemID.rightTools, width: max(Self.buttonSize, rightRes.capsuleWidth))
        }
        if desired.showsEditorTabs {
            return updateHostWidth(for: ItemID.editorTabs, width: max(1, desired.editorTabsWidth))
        }
        return false
    }

    @discardableResult
    private func updateHostWidth(for id: NSToolbarItem.Identifier, width: CGFloat) -> Bool {
        guard let constraint = hostWidthConstraints[id],
              abs(constraint.constant - width) > 0.25 else { return false }
        constraint.constant = width
        if let host = hostViews[id] {
            host.invalidateIntrinsicContentSize()
            host.needsUpdateConstraints = true
            host.needsLayout = true
        }
        return true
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
        #if DEBUG
        syncAddGroupProbe(for: .left, groups: desired.leftGroups)
        syncAddGroupProbe(for: .right, groups: desired.rightGroups)
        #endif
    }

    #if DEBUG
    private func syncAddGroupProbe(for region: Region, groups: [PanelGroup]) {
        guard let probe = addGroupProbes[region] else { return }
        if let first = groups.first {
            probe.identifier = NSUserInterfaceItemIdentifier("group-add-" + first.id.uuidString)
        } else {
            probe.identifier = nil
        }
    }
    #endif

    private func updateSourceModeButtonAppearance(sourceButton: NSButton? = nil, active: Bool? = nil) {
        guard let button = sourceButton ?? buttons[ItemID.sourceMode] else { return }
        let isActive = active ?? (workspace?.current?.document?.sourceMode ?? false)
        let increased = contrastOverride
            || (observedWindow?.effectiveAppearance.name == .accessibilityHighContrastAqua)
            || (observedWindow?.effectiveAppearance.name == .accessibilityHighContrastDarkAqua)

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
            #if DEBUG
            if id == ItemID.leftAdd { addGroupProbes.removeValue(forKey: .left) }
            if id == ItemID.rightAdd { addGroupProbes.removeValue(forKey: .right) }
            #endif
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
        #if DEBUG
        if InspectionWindowPolicy.mountsFrameProbes, let button = item.view as? NSButton {
            let probe = NonInterceptingInspectionFrameView(frame: .zero)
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
        #endif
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
        host.sizingOptions = []
        host.translatesAutoresizingMaskIntoConstraints = false
        let widthConstraint = host.widthAnchor.constraint(equalToConstant: max(Self.buttonSize, model.resolution.capsuleWidth))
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
        host.sizingOptions = []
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
