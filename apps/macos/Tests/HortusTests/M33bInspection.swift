#if DEBUG
import AppKit
@testable import Hortus
import SwiftUI

@MainActor
enum M33bInspection {
    nonisolated static let argument = "--split-inspection="

    static var requestsIncreasedContrast: Bool {
        let arguments = ProcessInfo.processInfo.arguments
        return arguments.contains { $0.hasPrefix(argument) } && arguments.contains("--split-style=contrast")
    }

    static func measureMultiPane(
        window: NSWindow,
        workspace: Workspace,
        layout: Hortus.Layout,
        noteSplit: NoteSplitViewController
    ) -> [String: Any] {
        func descendants(_ view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap(descendants)
        }
        func geometry(_ view: NSView) -> NSRect {
            let frame = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return frame }
            return host === window ? frame : window.convertFromScreen(host.convertToScreen(frame))
        }
        func rectDict(_ r: NSRect) -> [String: CGFloat] {
            ["x": r.minX, "y": r.minY, "width": r.width, "height": r.height]
        }

        var metrics = M33aInspection.measure(window, layout: layout)
        let themeViews = (window.contentView?.superview ?? window.contentView).map(descendants) ?? []
        let contentViews = window.contentView.map(descendants) ?? []
        let toolbarViews = (window.toolbar?.visibleItems ?? []).compactMap(\.view).flatMap(descendants)

        let paneGeoms = noteSplit.paneGeometriesInWindow()
        let paneDicts: [[String: Any]] = paneGeoms.map { geom in
            let pane = workspace.pane(id: geom.paneID)
            return [
                "pane_id": geom.paneID.uuidString,
                "focused": geom.paneID == workspace.focusedPaneID,
                "selected": pane?.selected ?? "",
                "tab_count": pane?.tabPaths.count ?? 0,
                "frame": rectDict(geom.frameInWindow),
            ]
        }

        let sourceRect = (metrics["items"] as? [String: [String: Any]])?["source-mode"]?["container"] as? [String: CGFloat]
        let readEditRect = (metrics["items"] as? [String: [String: Any]])?["read-edit-toggle"]?["container"] as? [String: CGFloat]
        let sourceMaxX = sourceRect.map { ($0["x"] ?? 0) + ($0["width"] ?? 0) }
        let readEditMinX = readEditRect?["x"]

        var railEntries: [[String: Any]] = []
        var crossesSeam = false
        var overlapsSource = false
        var overlapsReadEdit = false

        for geom in paneGeoms {
            let probeID = "editor-pane-rail-" + geom.paneID.uuidString
            if let railView = toolbarViews.first(where: { $0.identifier?.rawValue == probeID }) {
                let r = geometry(railView)
                let insidePane = r.minX >= geom.frameInWindow.minX - 0.5 && r.maxX <= geom.frameInWindow.maxX + 0.5
                if !insidePane { crossesSeam = true }
                if let sourceMaxX, r.minX < sourceMaxX - 0.5 { overlapsSource = true }
                if let readEditMinX, r.maxX > readEditMinX + 0.5 { overlapsReadEdit = true }
                railEntries.append([
                    "pane_id": geom.paneID.uuidString,
                    "frame": rectDict(r),
                    "inside_pane": insidePane,
                ])
            }
        }

        let tabButtons = toolbarViews.compactMap { $0 as? TabDragButton.Button }
        let focusDotCount = tabButtons.filter(\.isShowingFocusDot).count
        let tabSlotWidths = toolbarViews
            .filter { $0.identifier?.rawValue.hasPrefix("editor-tab-slot-") == true }
            .map { geometry($0).width }
        let formatToolbars = contentViews.filter {
            $0.identifier?.rawValue.hasPrefix("format-toolbar-pane-") == true && !$0.isHiddenOrHasHiddenAncestor
        }

        metrics["pane_count"] = workspace.panes.count
        metrics["focused_pane_id"] = workspace.focusedPaneID.uuidString
        metrics["panes"] = paneDicts
        metrics["pane_rails"] = railEntries
        metrics["crosses_seam"] = crossesSeam
        metrics["overlaps_source_mode"] = overlapsSource
        metrics["overlaps_read_edit"] = overlapsReadEdit
        metrics["focus_dot_count"] = focusDotCount
        metrics["min_tab_slot_width"] = tabSlotWidths.min() ?? 0
        metrics["format_toolbar_count"] = formatToolbars.count
        metrics["toolbar_active"] = (window.toolbar?.delegate as? ShellToolbarController)?.activityState.isActive
        metrics["hosting_sizing_all_empty"] = noteSplit.hostingSizingOptions.allSatisfy { $0.isEmpty }
        metrics["tab_picker_count"] = toolbarViews.compactMap { $0 as? EditorTabPickerButton }.count
        _ = themeViews
        return metrics
    }
}

#endif
