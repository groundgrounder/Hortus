import AppKit
import SwiftUI

/// 一次拖动只有一个令牌；释放时再次核对源窗口与文档所有权。
struct TabDragPayload: Codable, Equatable {
    let token: UUID
    let window: String
    let path: String
}

extension ApplicationWorkspace {
    func beginTabDrag(workspace: Workspace, path: String) -> TabDragPayload? {
        guard let record = records.first(where: { $0.workspace === workspace }), !record.closing,
              let tab = workspace.tabs.first(where: { $0.path == path }), !tab.loading,
              let document = tab.document, !document.marked, !workspace.closingTabs.contains(path), !workspace.preparingClose,
              !draggingDocuments.contains(ObjectIdentifier(document)) else { return nil }
        let payload = TabDragPayload(token: UUID(), window: record.id, path: path)
        tabDrags[payload.token] = (payload, document)
        #if DEBUG
        tabDragTrace.append("begin \(payload.window) \(path) \(payload.token)")
        #endif
        return payload
    }

    var draggingDocuments: Set<ObjectIdentifier> { Set(tabDrags.values.map { ObjectIdentifier($0.1) }) }

    func cancelTabDrag(_ payload: TabDragPayload) {
        if let record = records.first(where: { $0.id == payload.window }) {
            record.workspace.activeTabDropTarget = nil
        }
        if tabDrags.removeValue(forKey: payload.token) != nil {
            #if DEBUG
            tabDragTrace.append("cancel \(payload.token)")
            #endif
        }
    }

    func cancelTabDrags(in workspace: Workspace, path: String? = nil) {
        workspace.activeTabDropTarget = nil
        guard let record = records.first(where: { $0.workspace === workspace }) else { return }
        for (payload, _) in tabDrags.values where payload.window == record.id && (path == nil || payload.path == path) {
            cancelTabDrag(payload)
        }
    }

    /// 计算同窗拖拽实时落点（另一分栏标签轨合并 / 任意分栏右缘 38% 热区新建分栏）。
    func resolveTabDropTarget(for payload: TabDragPayload, at screenPoint: NSPoint) -> TabDropTarget? {
        guard let source = records.first(where: { $0.id == payload.window }), !source.closing,
              let window = source.window, window.isVisible, !window.isMiniaturized,
              window.frame.contains(screenPoint),
              let sourcePane = source.workspace.pane(containing: payload.path),
              let splitController = (window.windowController as? VaultWindowController)?.splitController
                  ?? (window.contentViewController as? VaultSplitViewController),
              let noteSplit = splitController.noteSplitController else { return nil }
        let geometries = noteSplit.paneGeometriesInWindow()
        guard !geometries.isEmpty else { return nil }
        let paneRects = geometries.map { TabDragGeometry.PaneRect(paneID: $0.paneID, rect: $0.frameInWindow) }
        let toolbarBand = splitController.toolbarController?.editorTabsHostFrameInWindow
            ?? NSRect(
                x: paneRects.map(\.rect.minX).min() ?? 0,
                y: window.contentLayoutRect.maxY - 44,
                width: (paneRects.map(\.rect.maxX).max() ?? window.frame.width) - (paneRects.map(\.rect.minX).min() ?? 0),
                height: 44
            )
        let windowPoint = window.convertPoint(fromScreen: screenPoint)
        return TabDragGeometry.resolveTarget(
            windowPoint: windowPoint,
            sourcePaneID: sourcePane.id,
            canSplitRight: source.workspace.canSplitTabRight(payload.path),
            toolbarBand: toolbarBand,
            paneRects: paneRects
        )
    }

    func updateTabDrag(_ payload: TabDragPayload, at screenPoint: NSPoint) {
        guard let pending = tabDrags[payload.token], pending.0 == payload,
              let source = records.first(where: { $0.id == payload.window }), !source.closing else { return }
        let next = resolveTabDropTarget(for: payload, at: screenPoint)
        if source.workspace.activeTabDropTarget != next {
            source.workspace.activeTabDropTarget = next
        }
    }

    @discardableResult func finishTabDrag(_ payload: TabDragPayload, at point: NSPoint) -> WindowRecord? {
        #if DEBUG
        tabDragTrace.append("release \(payload.token) at \(NSStringFromPoint(point))")
        #endif
        let sameWindowTarget = resolveTabDropTarget(for: payload, at: point)
        if let source = records.first(where: { $0.id == payload.window }) {
            source.workspace.activeTabDropTarget = nil
        }
        guard let pending = tabDrags.removeValue(forKey: payload.token), pending.0 == payload,
              let source = records.first(where: { $0.id == payload.window }), !source.closing,
              source.workspace.tabs.contains(where: { $0.path == payload.path && $0.document === pending.1 }) else { return nil }

        if let sameWindowTarget {
            switch sameWindowTarget {
            case let .mergeIntoPane(targetPaneID):
                _ = source.workspace.moveTab(payload.path, toPane: targetPaneID)
                #if DEBUG
                tabDragTrace.append("merge \(payload.token) to pane \(targetPaneID.uuidString)")
                #endif
                return nil
            case let .splitRight(afterPaneID):
                _ = source.workspace.splitTabRight(payload.path, after: afterPaneID)
                #if DEBUG
                tabDragTrace.append("split \(payload.token) after pane \(afterPaneID.uuidString)")
                #endif
                return nil
            }
        }

        guard let context = source.workspace.context,
              !NSApp.windows.contains(where: { $0.isVisible && !$0.isMiniaturized && $0.frame.contains(point) }),
              let tab = source.workspace.takeTab(payload.path) else { return nil }
        let target = WindowRecord(layout: makeLayout(), userDefaults: userDefaults)
        configure(target)
        if let visible = recent.first(where: { $0.path == context.root })?.visible {
            for region in Region.allCases {
                target.layout.visible[region] = visible[region.rawValue] ?? true
            }
        }
        target.lastVisible = Dictionary(uniqueKeysWithValues: target.layout.visible.map { ($0.key.rawValue, $0.value) })
        // 附着、转移与注册同步完成；异步 shell 初始化前已经只有一个所有者。
        target.workspace.context = context
        context.attach(target.workspace)
        target.workspace.adoptTransferredTab(tab)
        records.append(target)
        #if DEBUG
        tabDragTrace.append("commit \(payload.token) to \(target.id)")
        #endif
        target.workspace.terminals.setInitialRoot(context.root)
        Task { await target.workspace.ensureTerminalTools() }
        becameActive(target)
        if presentsVaultWindows { presentVault(target) }
        scheduleSessionSave()
        return target
    }
}

struct TabDragButton: NSViewRepresentable {
    let workspace: Workspace
    var paneID: UUID? = nil
    let path: String
    let title: String
    let selected: Bool
    var hovered: Bool = false
    var windowActive: Bool = true
    var increasedContrast: Bool = false
    var showsFocusDot: Bool = false

    func makeNSView(context: Context) -> Button { Button() }
    func updateNSView(_ button: Button, context: Context) {
        button.workspace = workspace
        button.paneID = paneID
        button.path = path
        button.title = title
        button.alignment = .center
        button.lineBreakMode = .byTruncatingTail
        button.font = .systemFont(ofSize: 12.5, weight: selected ? .medium : .regular)
        button.updateVisualState(
            selected: selected,
            hovered: hovered,
            windowActive: windowActive,
            increasedContrast: increasedContrast,
            showsFocusDot: showsFocusDot
        )
        button.setAccessibilityLabel(L10n.string("Open note %@", title))
        button.setAccessibilityValue(selected ? 1 : 0)
        button.invalidateIntrinsicContentSize()
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: Button, context: Context) -> CGSize? {
        let intrinsic = nsView.intrinsicContentSize
        let height = max(22, intrinsic.height)
        if let proposedWidth = proposal.width, proposedWidth.isFinite {
            return CGSize(width: max(6, proposedWidth), height: height)
        }
        return CGSize(width: max(6, intrinsic.width), height: height)
    }

    /// AppKit 跟踪循环显式区别 mouse-up 与 Escape/失活；取消没有提交落点。
    final class Button: NSButton {
        private static let windowButtons = NSHashTable<Button>.weakObjects()
        private static let rightClickMonitor = NSEvent.addLocalMonitorForEvents(matching: .rightMouseDown) { event in
            guard let button = targetButton(for: event) else { return event }
            button.rightMouseDown(with: event)
            return nil
        }

        /// 查找真正被右键命中的顶栏笔记标签按钮：严格限定同窗口、可见、落在 `bounds ∩ visibleRect` 内，
        /// 并通过根视图 `hitTest` 核验事件点未被其它区域或浮层遮挡。
        static func targetButton(for event: NSEvent) -> Button? {
            guard event.type == .rightMouseDown, let eventWindow = event.window else { return nil }
            return windowButtons.allObjects.first {
                $0.matchesRightClick(at: event.locationInWindow, in: eventWindow)
            }
        }

        /// macOS 14+ 默认 `clipsToBounds == false`，`NSToolbar` 子视图的 `visibleRect` 会放大至整个 `NSThemeFrame`；
        /// 必须与 `bounds` 求交并配合根视图 `hitTest`，绝不跨区吞并侧栏或正文区的右键。
        func matchesRightClick(at locationInWindow: NSPoint, in eventWindow: NSWindow) -> Bool {
            guard workspace?.quickOpenVisible != true, let viewWindow = window,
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
            return hit === self || hit.isDescendant(of: self)
        }

        weak var workspace: Workspace?
        var paneID: UUID?
        var path = ""
        private(set) var isTabSelected = false
        private(set) var isTabHovered = false
        private(set) var isToolbarWindowActive = true
        private(set) var usesIncreasedContrast = false
        private(set) var isShowingFocusDot = false

        func updateVisualState(
            selected: Bool,
            hovered: Bool,
            windowActive: Bool,
            increasedContrast: Bool,
            showsFocusDot: Bool = false
        ) {
            isTabSelected = selected
            isTabHovered = hovered
            isToolbarWindowActive = windowActive
            usesIncreasedContrast = increasedContrast
            isShowingFocusDot = showsFocusDot
            contentTintColor = ChromePalette.dynamicTabTitleColor(
                selected: selected,
                hovered: hovered,
                windowActive: windowActive,
                increasedContrastOverride: increasedContrast
            )
            if showsFocusDot {
                image = ChromePalette.focusDotImage(
                    windowActive: windowActive,
                    increasedContrast: increasedContrast
                )
                imagePosition = .imageLeading
                imageHugsTitle = true
            } else {
                image = nil
                imagePosition = .noImage
            }
        }
        override init(frame: NSRect) {
            super.init(frame: frame)
            isBordered = false; bezelStyle = .inline
            alignment = .center
            lineBreakMode = .byTruncatingTail
            imageHugsTitle = true
            setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            target = self; action = #selector(open)
        }
        required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        override func viewWillMove(toWindow newWindow: NSWindow?) {
            super.viewWillMove(toWindow: newWindow)
            if newWindow == nil {
                Self.windowButtons.remove(self)
            }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window != nil {
                // 工具栏会在按钮接收事件前弹出自己的菜单。
                Self.windowButtons.add(self)
                _ = Self.rightClickMonitor
            } else {
                Self.windowButtons.remove(self)
            }
        }

        @objc private func open() {
            if let paneID {
                workspace?.focusPane(paneID, selecting: path)
            } else {
                workspace?.openNote(path)
            }
        }

        /// 右键菜单固定作用于被点击的标签；与 SwiftUI `TabContextMenu` 共享单一 `TabContextMenuModel` 定义。
        func contextMenu() -> NSMenu {
            let menu = NSMenu()
            menu.autoenablesItems = false
            let model = workspace.map { TabContextMenuModel.build(for: path, in: $0) }
                ?? TabContextMenuModel(path: path, canSplitRight: false, moveTargets: [], canCloseOthers: false)

            let splitRight = NSMenuItem(
                title: L10n.string("Split Right"),
                action: #selector(splitRightFromMenu),
                keyEquivalent: ""
            )
            splitRight.target = self
            splitRight.isEnabled = model.canSplitRight
            menu.addItem(splitRight)

            for target in model.moveTargets {
                let move = NSMenuItem(
                    title: L10n.string("Move to Split %lld", Int64(target.displayIndex)),
                    action: #selector(moveToPaneFromMenu(_:)),
                    keyEquivalent: ""
                )
                move.target = self
                move.representedObject = target.paneID
                move.isEnabled = true
                menu.addItem(move)
            }

            menu.addItem(.separator())

            let close = NSMenuItem(title: L10n.string("Close Tab"), action: #selector(closeTabFromMenu), keyEquivalent: "")
            close.target = self
            menu.addItem(close)

            let others = NSMenuItem(title: L10n.string("Close Other Tabs"), action: #selector(closeOtherTabsFromMenu), keyEquivalent: "")
            others.target = self
            others.isEnabled = model.canCloseOthers
            menu.addItem(others)

            menu.addItem(.separator())

            let all = NSMenuItem(title: L10n.string("Close All Tabs"), action: #selector(closeAllTabsFromMenu), keyEquivalent: "")
            all.target = self
            menu.addItem(all)
            return menu
        }

        @objc private func splitRightFromMenu() { workspace?.splitTabRight(path) }
        @objc private func moveToPaneFromMenu(_ sender: NSMenuItem) {
            guard let targetID = sender.representedObject as? UUID else { return }
            workspace?.moveTab(path, toPane: targetID)
        }
        @objc private func closeTabFromMenu() { workspace?.closeTab(path) }
        @objc private func closeOtherTabsFromMenu() { workspace?.closeOtherTabs(keeping: path) }
        @objc private func closeAllTabsFromMenu() { workspace?.closeAllTabs() }

        override func menu(for event: NSEvent) -> NSMenu? { workspace?.quickOpenVisible == true ? nil : contextMenu() }

        /// 右键只弹出菜单，绝不进入左键跟踪循环。
        override func rightMouseDown(with event: NSEvent) {
            guard workspace?.quickOpenVisible != true else { return }
            NSMenu.popUpContextMenu(contextMenu(), with: event, for: self)
        }

        override func mouseDown(with event: NSEvent) {
            guard let workspace, let application = workspace.application, let sourceWindow = window else { return }
            #if DEBUG
            application.tabDragTrace.append("mouse-down \(path)")
            #endif
            let origin = event.locationInWindow
            var payload: TabDragPayload?
            var moved = false
            defer {
                if let payload { application.cancelTabDrag(payload) }
                NSCursor.arrow.set()
            }
            while sourceWindow.isVisible, NSApp.isActive,
                  application.records.contains(where: { $0.workspace === workspace && !$0.closing }) {
                guard let next = NSApp.nextEvent(matching: [.leftMouseDragged, .leftMouseUp, .keyDown, .appKitDefined],
                                                 until: Date(timeIntervalSinceNow: 0.05), inMode: .eventTracking, dequeue: true) else { continue }
                switch next.type {
                case .keyDown:
                    if next.keyCode == 53 { return }
                    NSApp.sendEvent(next)
                case .leftMouseDragged:
                    if !moved, hypot(next.locationInWindow.x - origin.x, next.locationInWindow.y - origin.y) >= 6 {
                        moved = true
                        payload = application.beginTabDrag(workspace: workspace, path: path)
                        NSCursor.closedHand.set()
                    }
                    if let payload {
                        application.updateTabDrag(payload, at: NSEvent.mouseLocation)
                    }
                case .leftMouseUp:
                    if let payload { application.finishTabDrag(payload, at: NSEvent.mouseLocation) }
                    else if !moved, bounds.contains(convert(next.locationInWindow, from: nil)) { performClick(nil) }
                    return
                case .appKitDefined:
                    #if DEBUG
                    application.tabDragTrace.append("system-event \(next.subtype.rawValue)")
                    #endif
                    if next.subtype == .applicationDeactivated { return }
                    NSApp.sendEvent(next)
                default: break
                }
            }
        }
    }
}
