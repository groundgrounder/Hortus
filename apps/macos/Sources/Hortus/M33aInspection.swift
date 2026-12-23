#if DEBUG
import AppKit
import SwiftUI

@MainActor
enum M33aInspection {
    nonisolated static let argument = "--sidebar-inspection="

    static var requestsIncreasedContrast: Bool {
        let arguments = ProcessInfo.processInfo.arguments
        return arguments.contains { $0.hasPrefix(argument) } && arguments.contains("--sidebar-style=contrast")
    }

    static func run(record: WindowRecord, output: URL, arguments: [String]) async throws {
        guard InspectionWindowPolicy.isBackground, let window = record.window else {
            throw CocoaError(.featureUnsupported)
        }
        let layout = record.layout
        let application = record.workspace.application
        let contrast = arguments.contains("--sidebar-style=contrast")
        let dark = arguments.contains("--sidebar-style=dark") || contrast
        let appearance = NSAppearance(named: contrast ? .accessibilityHighContrastDarkAqua : (dark ? .darkAqua : .aqua))
        NSApp.appearance = appearance
        window.appearance = appearance
        let labels = arguments.contains("--sidebar-labels")
        application?.showToolbarLabels = labels
        application?.syncAllWindowToolbars()
        let split = arguments.contains("--sidebar-splits")
        let tabPicker = arguments.contains("--sidebar-tab-picker")
        let narrow = arguments.contains("--sidebar-narrow") || tabPicker
        let scrollOffset: CGFloat? = {
            if let arg = arguments.first(where: { $0.hasPrefix("--sidebar-scroll=") }),
               let value = Double(arg.dropFirst("--sidebar-scroll=".count)),
               value > 0 {
                return CGFloat(value)
            }
            if arguments.contains("--sidebar-scroll") {
                return 160
            }
            return nil
        }()
        let frame = window.frame
        let width: CGFloat = narrow ? 900 : 1320
        window.setFrame(NSRect(x: frame.minX, y: frame.maxY - 740, width: width, height: 740), display: true)
        InspectionWindowPolicy.present(window)
        let regularSidebarWidth: CGFloat = labels ? 340 : 304
        layout.size = [.left: narrow ? 215 : regularSidebarWidth, .right: narrow ? 180 : regularSidebarWidth]
        if tabPicker {
            layout.visible[.left] = true
            layout.visible[.right] = true
            layout.size = [.left: 319, .right: 319]
        }
        if split {
            layout.splitTool(in: .left, preferredTool: .tool(.search), usableHeight: 640)
            layout.splitTool(in: .right, preferredTool: .tool(.backlinks), usableHeight: 640)
            layout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 640)
        }
        if arguments.contains("--sidebar-collapsed") {
            layout.visible[.left] = false
            layout.visible[.right] = false
        }
        try await settle(window)
        var scrolledCount = 0
        if let scrollOffset {
            scrolledCount = scrollScrollViewsDown(in: window, delta: scrollOffset)
            try await settle(window)
        }
        if arguments.contains("--sidebar-active") {
            // 后台核对自绘控件的激活态，不改变 WindowServer 焦点。
            NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
            try await Task.sleep(for: .milliseconds(120))
        }
        let photo = output.deletingPathExtension().appendingPathExtension("png")
        try await AppDelegate.snapshot(to: photo.path, window: window)
        var capture = measure(window, layout: layout)
        capture["toolbar_active"] = (window.toolbar?.delegate as? ShellToolbarController)?.activityState.isActive
        if tabPicker {
            guard let host = window.toolbar?.visibleItems?.first(where: {
                $0.itemIdentifier == ShellToolbarController.ItemID.editorTabs
            })?.view else { throw CocoaError(.fileReadUnknown) }
            func descendants(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(descendants) }
            let views = descendants(host)
            guard let picker = views.compactMap({ $0 as? EditorTabPickerButton }).first else {
                throw CocoaError(.fileReadUnknown)
            }
            let menu = picker.tabMenu()
            capture["tab_widths"] = views.filter {
                $0.identifier?.rawValue.hasPrefix("editor-tab-slot-") == true
            }.map { $0.bounds.width }
            capture["menu_titles"] = menu.items.map(\.title)
            capture["selected_titles"] = menu.items.filter { $0.state == .on }.map(\.title)
            let menuPhoto = output.deletingPathExtension().appendingPathExtension("menu.png")
            try await snapshotTabMenu(menu, button: picker, window: window, path: menuPhoto.path)
        }
        if arguments.contains("--sidebar-menu"), let menu = NSApp.mainMenu {
            func describe(_ menu: NSMenu) -> [[String: Any]] {
                menu.delegate?.menuNeedsUpdate?(menu)
                return menu.items.filter { !$0.isSeparatorItem && !$0.isHidden }.map { item in
                    var result: [String: Any] = [
                        "title": item.title, "key": item.keyEquivalent,
                        "modifiers": item.keyEquivalentModifierMask.rawValue,
                        "enabled": item.isEnabled, "action": item.action.map(NSStringFromSelector) ?? "",
                    ]
                    if let child = item.submenu { result["items"] = describe(child) }
                    return result
                }
            }
            capture["menu"] = describe(menu)
            if let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command,
                                            timestamp: ProcessInfo.processInfo.systemUptime,
                                            windowNumber: window.windowNumber, context: nil,
                                            characters: ",", charactersIgnoringModifiers: ",",
                                            isARepeat: false, keyCode: 43) {
                capture["settings_key_handled"] = menu.performKeyEquivalent(with: event)
                try await Task.sleep(for: .milliseconds(500))
                let settings = NSApp.windows.first { $0.identifier == ToolbarFocusGuard.settingsIdentifier }
                capture["settings_visible"] = settings?.isVisible == true
                settings?.close()
            }
        }
        if let scrollOffset {
            capture["scroll_requested_delta"] = scrollOffset
            capture["scrolled_views_count"] = scrolledCount
        }
        var samples: [[String: Any]] = []
        var collapseSamples: [[String: Any]] = []
        if arguments.contains("--sidebar-matrix") {
            for grouped in [true, false] {
                if grouped {
                    layout.mergeGroups(in: .left)
                    layout.mergeGroups(in: .right)
                    layout.splitTool(in: .left, preferredTool: .tool(.search), usableHeight: 640)
                    layout.splitTool(in: .right, preferredTool: .tool(.backlinks), usableHeight: 640)
                    layout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 640)
                } else {
                    layout.mergeGroups(in: .left)
                    layout.mergeGroups(in: .right)
                }
                let widths: [CGFloat] = labels ? [180, 200, 220, 340] : [180, 215, 260, 304, 420]
                for width in widths {
                    let newFrame = NSRect(x: frame.minX, y: frame.maxY - 740,
                                          width: width <= 260 ? 900 : 1320, height: 740)
                    window.setFrame(newFrame, display: true)
                    layout.size = [.left: width, .right: width]
                    try await settle(window)
                    var sample = measure(window, layout: layout)
                    sample["grouped"] = grouped
                    samples.append(sample)
                }
            }
            window.setFrame(NSRect(x: frame.minX, y: frame.maxY - 740, width: 1320, height: 740), display: true)
            layout.size = [.left: 304, .right: 304]
            let states: [(String, Bool, Bool)] = [
                ("left_collapsed", false, true),
                ("right_collapsed", true, false),
                ("both_collapsed", false, false),
                ("reopened", true, true),
            ]
            for (name, leftOn, rightOn) in states {
                layout.visible[.left] = leftOn
                layout.visible[.right] = rightOn
                try await settle(window)
                var sample = measure(window, layout: layout)
                sample["state"] = name
                collapseSamples.append(sample)
            }
        }
        let metrics: [String: Any] = [
            "capture": capture,
            "resize_samples": samples,
            "collapse_samples": collapseSamples,
            "operating_system": ProcessInfo.processInfo.operatingSystemVersionString,
        ]
        try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys]).write(to: output)
    }

    /// 只捕获本进程的实际菜单，在菜单跟踪循环内收起，不发送全局键鼠事件。
    private static func snapshotTabMenu(_ menu: NSMenu, button: EditorTabPickerButton,
                                        window: NSWindow, path: String) async throws {
        // 在独立的 run loop 回调里进入 AppKit 菜单跟踪，避免阻塞当前主队列任务。
        let show: @MainActor @Sendable () -> Void = {
            button.present(menu)
        }
        let timeout = Timer(timeInterval: 4, target: menu, selector: #selector(NSMenu.cancelTracking),
                            userInfo: nil, repeats: false)
        RunLoop.main.add(timeout, forMode: .eventTracking)
        defer { timeout.invalidate(); menu.cancelTracking() }
        RunLoop.main.perform(inModes: [.default]) { MainActor.assumeIsolated { show() } }
        try await Task.sleep(for: .milliseconds(350))
        guard NSApp.windows.contains(where: {
            $0.isVisible && String(describing: type(of: $0)).localizedCaseInsensitiveContains("menu")
        }) else { throw CocoaError(.fileReadUnknown) }
        try await AppDelegate.snapshotDisplay(to: path, around: window)
    }

    private static func scrollScrollViewsDown(in window: NSWindow, delta: CGFloat) -> Int {
        guard let contentView = window.contentView else { return 0 }
        var scrolled = 0
        func visit(_ view: NSView) {
            if let scroll = view as? NSScrollView, let document = scroll.documentView {
                let clip = scroll.contentView
                let topInset = scroll.contentInsets.top
                let bottomInset = scroll.contentInsets.bottom
                let visibleHeight = clip.bounds.height
                let docHeight = document.frame.height
                let maxTravel = max(0, docHeight + topInset + bottomInset - visibleHeight)
                if maxTravel > 1 {
                    let travel = min(delta, maxTravel)
                    let originX = -scroll.contentInsets.left
                    let targetY: CGFloat
                    if document.isFlipped {
                        targetY = -topInset + travel
                    } else {
                        targetY = max(0, docHeight - visibleHeight + topInset - travel)
                    }
                    clip.scroll(to: NSPoint(x: originX, y: targetY))
                    scroll.reflectScrolledClipView(clip)
                    scrolled += 1
                }
            }
            for child in view.subviews {
                visit(child)
            }
        }
        visit(contentView)
        return scrolled
    }

    private static func settle(_ window: NSWindow) async throws {
        window.layoutIfNeeded()
        window.displayIfNeeded()
        try await Task.sleep(for: .milliseconds(450))
        window.layoutIfNeeded()
        window.displayIfNeeded()
    }

    static func enclosingPlatter(for view: NSView) -> NSView? {
        var current: NSView? = view
        while let candidate = current {
            if String(describing: type(of: candidate)).contains("NSToolbarPlatterView") {
                return candidate
            }
            current = candidate.superview
        }
        return nil
    }

    private static func splitViewControllers(in window: NSWindow) -> [NSSplitViewController] {
        var found: [NSSplitViewController] = []
        var seen = Set<ObjectIdentifier>()
        func visitController(_ controller: NSViewController) {
            if let split = controller as? NSSplitViewController, seen.insert(ObjectIdentifier(split)).inserted {
                found.append(split)
            }
            for child in controller.children {
                visitController(child)
            }
        }
        if let root = window.contentViewController {
            visitController(root)
        }
        func visitViews(_ view: NSView) {
            if let split = view.nextResponder as? NSSplitViewController,
               seen.insert(ObjectIdentifier(split)).inserted {
                found.append(split)
            }
            for child in view.subviews {
                visitViews(child)
            }
        }
        if let content = window.contentView {
            visitViews(content)
        }
        return found
    }

    private static func behaviorName(_ behavior: NSSplitViewItem.Behavior) -> String {
        switch behavior {
        case .sidebar: "sidebar"
        case .inspector: "inspector"
        case .contentList: "contentList"
        case .default: "default"
        @unknown default: "unknown"
        }
    }

    private static func hasAncestor(_ view: NSView, matching token: String) -> Bool {
        var current = view.superview
        while let candidate = current {
            if String(describing: type(of: candidate)).contains(token) {
                return true
            }
            current = candidate.superview
        }
        return false
    }

    static func measure(_ window: NSWindow, layout: Layout) -> [String: Any] {
        measureWindow(window, layout: layout, standalone: nil)
    }

    static func measureStandalone(_ window: NSWindow, controller: StandaloneDocumentController) -> [String: Any] {
        measureWindow(window, layout: nil, standalone: controller)
    }

    private static func measureWindow(
        _ window: NSWindow,
        layout: Layout?,
        standalone: StandaloneDocumentController?
    ) -> [String: Any] {
        func descendants(_ view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap(descendants)
        }
        func geometry(_ view: NSView) -> NSRect {
            let frame = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return frame }
            return host === window ? frame : window.convertFromScreen(host.convertToScreen(frame))
        }
        func toRectDict(_ rect: NSRect) -> [String: CGFloat] {
            ["x": rect.minX, "y": rect.minY, "width": rect.width, "height": rect.height]
        }
        func rect(_ view: NSView) -> [String: CGFloat] {
            toRectDict(geometry(view))
        }
        func labelText(for view: NSView) -> String? {
            if let field = view as? NSTextField, !field.stringValue.isEmpty {
                return field.stringValue
            }
            if let control = view as? NSControl, let title = control.cell?.title, !title.isEmpty {
                return title
            }
            return nil
        }

        let content = window.contentView.map(descendants) ?? []
        let themeViews = (window.contentView?.superview ?? window.contentView).map(descendants) ?? []
        let toolbarView = themeViews.first { String(describing: type(of: $0)).contains("NSToolbarView") }
        let toolbarViews = toolbarView.map(descendants) ?? []
        let visibleToolbarItems = window.toolbar?.visibleItems ?? []
        let itemContentViews = visibleToolbarItems.compactMap(\.view)
        let labelCandidates: [(id: ObjectIdentifier, text: String, rect: NSRect)] = toolbarViews.compactMap { view in
            guard !view.isHiddenOrHasHiddenAncestor,
                  !itemContentViews.contains(where: { view.isDescendant(of: $0) }),
                  let text = labelText(for: view)
            else { return nil }
            let frame = geometry(view)
            guard frame.width > 0, frame.height > 0 else { return nil }
            return (ObjectIdentifier(view), text, frame)
        }
        let splits = splitViewControllers(in: window)
        let outerSplit = splits.first
        let splitBehaviors = outerSplit?.splitViewItems.map { behaviorName($0.behavior) } ?? []
        let noteSplit = splits.compactMap { $0 as? NoteSplitViewController }.first
        let noteSplitBehaviors = noteSplit?.splitViewItems.map { behaviorName($0.behavior) } ?? []
        let shadowCount = themeViews.filter { String(describing: type(of: $0)).contains("_NSSplitViewShadowView") }.count
        let dividerCount = themeViews.filter { String(describing: type(of: $0)).contains("NSSplitDividerView") }.count
        let sidebarGlassCount = content.filter {
            $0 is NSGlassEffectView && hasAncestor($0, matching: "_NSSplitViewItemViewWrapper")
        }.count
        let totalGlassCount = content.filter { $0 is NSGlassEffectView }.count
        let allPlatters = themeViews.filter { String(describing: type(of: $0)).contains("NSToolbarPlatterView") }
        let visibleTitlebarBackgroundCount = themeViews.filter {
            String(describing: type(of: $0)).contains("NSTitlebarBackgroundView") && !$0.isHidden
        }.count
        let toolbarOverflowVisible = toolbarViews.contains { view in
            let typeName = String(describing: type(of: view))
            guard typeName.contains("ClippedItemsIndicator") || (typeName.contains("Toolbar") && typeName.contains("Overflow")) else { return false }
            guard !view.isHiddenOrHasHiddenAncestor, view.alphaValue > 0.01 else { return false }
            let rect = geometry(view)
            return rect.width > 1 && rect.height > 1
        }

        let controls: [String: String?]
        if layout != nil {
            controls = [
                "left-panel": "toolbar-left-panel", "left-tools": "toolbar-left-tools-capsule", "left-add": "toolbar-left-add",
                "source-mode": "toolbar-source-mode", "editor-tabs": "editor-tabs-probe", "read-edit-toggle": "toolbar-read-edit-toggle",
                "right-add": "toolbar-right-add", "right-tools": "toolbar-right-tools-capsule", "right-panel": "toolbar-right-panel",
            ]
        } else {
            controls = [
                "standalone-open-folder": nil,
                "standalone-source-mode": nil,
                "standalone-toggle-view": nil,
                "standalone-toggle-outline": nil,
            ]
        }

        var itemMetrics: [String: [String: Any]] = [:]
        var frames: [String: NSRect] = [:]
        var itemPlatterIDs = Set<ObjectIdentifier>()
        var measuredItems: [(id: String, item: NSToolbarItem, control: NSView, container: NSView, platter: NSView?, elements: [NSView], frame: NSRect, containerRect: NSRect)] = []
        for item in visibleToolbarItems {
            let id = item.itemIdentifier.rawValue
            guard let probeEntry = controls[id], let view = item.view, view.window != nil else { continue }
            let elements = descendants(view)
            let control: NSView
            if let probeName = probeEntry {
                guard let hit = elements.first(where: { $0.identifier?.rawValue == probeName }) else { continue }
                control = hit
            } else {
                control = view
            }
            let container = view.superview ?? view
            let platter = enclosingPlatter(for: view)
            if let platter {
                itemPlatterIDs.insert(ObjectIdentifier(platter))
            }
            let frame = geometry(control)
            let containerRect = geometry(container)
            frames[id] = frame
            measuredItems.append((id, item, control, container, platter, elements, frame, containerRect))
        }

        // 在 NSToolbarView 子树中按标签文案与控件中心横坐标最近邻唯一匹配每个可见工具栏项的文字标签视图。
        var matchedLabels: [String: NSRect] = [:]
        if window.toolbar?.displayMode == .iconAndLabel {
            var pairs: [(itemID: String, candidateID: ObjectIdentifier, rect: NSRect, delta: CGFloat)] = []
            for entry in measuredItems {
                let text = entry.item.label
                guard !text.isEmpty else { continue }
                let maxDistance = max(entry.containerRect.width, entry.frame.width) + 24
                for candidate in labelCandidates where candidate.text == text && candidate.rect.midY < entry.frame.midY {
                    let delta = abs(candidate.rect.midX - entry.frame.midX)
                    if delta <= maxDistance {
                        pairs.append((entry.id, candidate.id, candidate.rect, delta))
                    }
                }
            }
            pairs.sort { $0.delta < $1.delta }
            var usedCandidates = Set<ObjectIdentifier>()
            for pair in pairs where matchedLabels[pair.itemID] == nil && usedCandidates.insert(pair.candidateID).inserted {
                matchedLabels[pair.itemID] = pair.rect
            }
        }

        for entry in measuredItems {
            let labelRect = matchedLabels[entry.id]
            itemMetrics[entry.id] = [
                "label": entry.item.label,
                "control": toRectDict(entry.frame),
                "container": toRectDict(entry.containerRect),
                "in_platter": entry.platter != nil,
                "platter": entry.platter.map(rect) ?? NSNull(),
                "platter_center_delta": entry.platter.map { abs(geometry($0).midX - entry.frame.midX) as Any } ?? NSNull(),
                "label_frame": labelRect.map(toRectDict) ?? NSNull(),
                "label_center_delta": labelRect.map { abs($0.midX - entry.frame.midX) as Any } ?? NSNull(),
                "label_container_center_delta": labelRect.map { abs($0.midX - entry.containerRect.midX) as Any } ?? NSNull(),
                "control_center_delta": abs(entry.containerRect.midX - entry.frame.midX),
                "chevrons": entry.elements.filter { $0.identifier?.rawValue.hasSuffix("-chevron") == true }.count,
                "group_dividers": entry.elements.filter { $0.identifier?.rawValue.hasPrefix("toolbar-group-divider-") == true }.count,
            ]
        }

        let centers = frames.values.map(\.midY)
        let ambiguousCount = themeViews.filter { view in
            guard view.hasAmbiguousLayout, !view.isHiddenOrHasHiddenAncestor else { return false }
            let typeName = String(describing: type(of: view))
            return !typeName.hasPrefix("_NSText")
        }.count
        let firstResponderInToolbar: Bool = (window.firstResponder as? NSView).map { view in
            window.toolbar?.items.contains { item in item.view.map { view.isDescendant(of: $0) } ?? false } ?? false
        } ?? false

        var result: [String: Any] = [
            "window_width": window.frame.width,
            "window_height": window.frame.height,
            "center_spread": (centers.max() ?? 0) - (centers.min() ?? 0),
            "items": itemMetrics,
            "split_view_controllers": splits.count,
            "split_item_behaviors": splitBehaviors,
            "note_split_controller_count": noteSplit == nil ? 0 : 1,
            "note_split_pane_behaviors": noteSplitBehaviors,
            "split_view_shadow_count": shadowCount,
            "split_divider_count": dividerCount,
            "sidebar_glass_effect_count": sidebarGlassCount,
            "glass_sidebar_count": sidebarGlassCount,
            "glass_effect_view_count": totalGlassCount,
            "toolbar_platter_count": allPlatters.count,
            "distinct_item_platter_count": itemPlatterIDs.count,
            "sidebar_depths": content.filter { $0.identifier?.rawValue.hasPrefix("sidebar-depth-") == true }.map(rect),
            "first_responder_in_toolbar": firstResponderInToolbar,
            "window_constraints_reported": ambiguousCount,
            "window_is_key": window.isKeyWindow,
            "titlebar_appears_transparent": window.titlebarAppearsTransparent,
            "visible_titlebar_background_count": visibleTitlebarBackgroundCount,
            "toolbar_overflow_button_visible": toolbarOverflowVisible,
            "background": InspectionWindowPolicy.isBackground,
            "display_mode": window.toolbar?.displayMode.rawValue ?? -1,
        ]

        if let layout {
            let liveSplit = splits.first { $0.splitView.arrangedSubviews.count == 3 }
            let leftShown = liveSplit.map { !$0.splitViewItems[0].isCollapsed } ?? layout.isShown(.left)
            let rightShown = liveSplit.map { !$0.splitViewItems[2].isCollapsed } ?? layout.isShown(.right)
            let leftEdge = leftShown
                ? (liveSplit?.splitView.arrangedSubviews[0].frame.width ?? (layout.size[.left] ?? 0))
                : 0
            let rightWidth = rightShown
                ? (liveSplit?.splitView.arrangedSubviews[2].frame.width ?? (layout.size[.right] ?? 0))
                : 0
            let detailWidth = max(0, window.frame.width - leftEdge - rightWidth)
            let rightEdge = window.frame.width - rightWidth
            let left = frames.filter { $0.key.hasPrefix("left-") }.values.map(\.maxX).max()
            let right = frames.filter { $0.key.hasPrefix("right-") }.values.map(\.minX).min()
            let sourceMinX = frames["source-mode"]?.minX
            let readEditMaxX = frames["read-edit-toggle"]?.maxX
            let visibleIDs = Set(visibleToolbarItems.filter { $0.view?.window != nil }.map(\.itemIdentifier.rawValue))
            var joinGaps: [CGFloat] = []
            let sidebars = Dictionary(uniqueKeysWithValues: Region.allCases.map { region -> (String, [String: Any]) in
                let groups = layout.groups(in: region)
                let groupRects = groups.compactMap { group in
                    content.first { $0.identifier?.rawValue == "group-content-" + group.id.uuidString }.map(geometry)
                }
                let dividers = content
                    .filter { $0.identifier?.rawValue.hasPrefix("group-divider-" + region.rawValue) == true }
                    .map(geometry)
                    .sorted { $0.maxY > $1.maxY }
                var regionGaps: [CGFloat] = []
                if groupRects.count > 1, dividers.count >= groupRects.count - 1 {
                    for index in 0..<(groupRects.count - 1) {
                        let gap = abs(dividers[index].minY - groupRects[index + 1].maxY)
                        regionGaps.append(gap)
                        joinGaps.append(gap)
                    }
                }
                func toDict(_ r: NSRect) -> [String: CGFloat] {
                    ["x": r.minX, "y": r.minY, "width": r.width, "height": r.height]
                }
                return (region.rawValue, [
                    "groups": groupRects.map(toDict),
                    "dividers": dividers.map(toDict),
                    "join_gaps": regionGaps,
                ])
            })
            result["left_shown"] = leftShown
            result["right_shown"] = rightShown
            result["left_width"] = leftEdge
            result["detail_width"] = detailWidth
            result["right_width"] = rightWidth
            result["left_clearance"] = (leftShown ? left.map { leftEdge - $0 } : nil) as Any? ?? NSNull()
            result["right_clearance"] = (rightShown ? right.map { $0 - rightEdge } : nil) as Any? ?? NSNull()
            result["source_mode_left_clearance"] = (leftShown ? sourceMinX.map { $0 - leftEdge } : nil) as Any? ?? NSNull()
            result["read_edit_right_clearance"] = (rightShown ? readEditMaxX.map { rightEdge - $0 } : nil) as Any? ?? NSNull()
            result["left_panel_visible"] = visibleIDs.contains("left-panel")
            result["right_panel_visible"] = visibleIDs.contains("right-panel")
            result["sidebars"] = sidebars
            result["join_gaps"] = joinGaps
            result["max_join_gap"] = joinGaps.max() ?? 0
        } else if let standalone {
            result["toolbar_active"] = (window.toolbar?.delegate as? StandaloneToolbarController)?.activityState.isActive
            result["inspector_separator"] = window.toolbar?.items.contains {
                $0.itemIdentifier == .inspectorTrackingSeparator && $0 is NSTrackingSeparatorToolbarItem
            }
            result["outline_visible"] = standalone.outlineVisible
            result["outline_width"] = standalone.outlineWidth
        }

        return result
    }
}

#endif
