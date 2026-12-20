import AppKit
import SwiftUI

extension EnvironmentValues {
    @Entry var sidebarContrastOverride = false
}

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
        application?.showToolbarLabels = arguments.contains("--sidebar-labels")
        application?.syncAllWindowToolbars()
        let split = arguments.contains("--sidebar-splits")
        let narrow = arguments.contains("--sidebar-narrow")
        let frame = window.frame
        let width: CGFloat = narrow ? 900 : 1320
        window.setFrame(NSRect(x: frame.minX, y: frame.maxY - 740, width: width, height: 740), display: true)
        InspectionWindowPolicy.present(window)
        layout.size = [.left: narrow ? 215 : 304, .right: narrow ? 180 : 304]
        if split {
            layout.splitTool(in: .left, preferredTool: .tool(.search), usableHeight: 640)
            layout.splitTool(in: .right, preferredTool: .tool(.backlinks), usableHeight: 640)
            layout.splitTool(in: .right, preferredTool: .tool(.changes), usableHeight: 640)
        }
        try await settle(window)
        let photo = output.deletingPathExtension().appendingPathExtension("png")
        try await AppDelegate.snapshot(to: photo.path, window: window)
        let capture = measure(window, layout: layout)
        var samples: [[String: Any]] = []
        var collapseSamples: [[String: Any]] = []
        if arguments.contains("--sidebar-matrix") {
            for grouped in [true, false] {
                if !grouped {
                    layout.mergeGroups(in: .left)
                    layout.mergeGroups(in: .right)
                }
                for width in [180, 215, 260, 304, 420] as [CGFloat] {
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
        func rect(_ view: NSView) -> [String: CGFloat] {
            let rect = geometry(view)
            return ["x": rect.minX, "y": rect.minY, "width": rect.width, "height": rect.height]
        }

        let content = window.contentView.map(descendants) ?? []
        let themeViews = (window.contentView?.superview ?? window.contentView).map(descendants) ?? []
        let splits = splitViewControllers(in: window)
        let splitBehaviors = splits.flatMap { $0.splitViewItems.map { behaviorName($0.behavior) } }
        let shadowCount = themeViews.filter { String(describing: type(of: $0)).contains("_NSSplitViewShadowView") }.count
        let dividerCount = themeViews.filter { String(describing: type(of: $0)).contains("NSSplitDividerView") }.count
        let sidebarGlassCount = content.filter {
            $0 is NSGlassEffectView && hasAncestor($0, matching: "_NSSplitViewItemViewWrapper")
        }.count
        let totalGlassCount = content.filter { $0 is NSGlassEffectView }.count
        let allPlatters = themeViews.filter { String(describing: type(of: $0)).contains("NSToolbarPlatterView") }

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
        for item in window.toolbar?.visibleItems ?? [] {
            let id = item.itemIdentifier.rawValue
            guard let probeEntry = controls[id], let view = item.view else { continue }
            let elements = descendants(view)
            let control: NSView
            if let probeName = probeEntry {
                guard let hit = elements.first(where: { $0.identifier?.rawValue == probeName }) else { continue }
                control = hit
            } else {
                control = view
            }
            let container = ToolbarGeometry.toolbarItemContainer(for: view)
            let platter = enclosingPlatter(for: view)
            if let platter {
                itemPlatterIDs.insert(ObjectIdentifier(platter))
            }
            let frame = geometry(control)
            frames[id] = frame
            let labels = descendants(container).compactMap { $0 as? NSTextField }.filter { $0.stringValue == item.label }
            itemMetrics[id] = [
                "label": item.label,
                "control": rect(control),
                "container": rect(container),
                "in_platter": platter != nil,
                "platter": platter.map(rect) ?? NSNull(),
                "platter_center_delta": platter.map { abs(geometry($0).midX - frame.midX) as Any } ?? NSNull(),
                "label_center_delta": labels.first.map { abs(geometry($0).midX - frame.midX) as Any } ?? NSNull(),
                "control_center_delta": abs(geometry(container).midX - frame.midX),
                "chevrons": elements.filter { $0.identifier?.rawValue.hasSuffix("-chevron") == true }.count,
                "group_dividers": elements.filter { $0.identifier?.rawValue.hasPrefix("toolbar-group-divider-") == true }.count,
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
            "background": InspectionWindowPolicy.isBackground,
            "display_mode": window.toolbar?.displayMode.rawValue ?? -1,
        ]

        if let layout {
            let leftShown = layout.isShown(.left)
            let rightShown = layout.isShown(.right)
            let leftEdge = leftShown ? (layout.size[.left] ?? 0) : 0
            let rightEdge = window.frame.width - (rightShown ? (layout.size[.right] ?? 0) : 0)
            let left = frames.filter { $0.key.hasPrefix("left-") }.values.map(\.maxX).max()
            let right = frames.filter { $0.key.hasPrefix("right-") }.values.map(\.minX).min()
            let visibleIDs = Set((window.toolbar?.visibleItems ?? []).map(\.itemIdentifier.rawValue))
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
            result["right_width"] = window.frame.width - rightEdge
            result["left_clearance"] = (leftShown ? left.map { leftEdge - $0 } : nil) as Any? ?? NSNull()
            result["right_clearance"] = (rightShown ? right.map { $0 - rightEdge } : nil) as Any? ?? NSNull()
            result["left_panel_visible"] = visibleIDs.contains("left-panel")
            result["right_panel_visible"] = visibleIDs.contains("right-panel")
            result["sidebars"] = sidebars
            result["join_gaps"] = joinGaps
            result["max_join_gap"] = joinGaps.max() ?? 0
        } else if let standalone {
            result["outline_visible"] = standalone.outlineVisible
            result["outline_width"] = standalone.outlineWidth
        }

        return result
    }
}
