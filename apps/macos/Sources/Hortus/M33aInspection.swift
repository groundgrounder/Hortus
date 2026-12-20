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
                    samples.append(measure(window, layout: layout))
                }
            }
        }
        let metrics: [String: Any] = [
            "capture": capture,
            "resize_samples": samples,
            "operating_system": ProcessInfo.processInfo.operatingSystemVersionString,
        ]
        try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys]).write(to: output)
    }

    private static func settle(_ window: NSWindow) async throws {
        window.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(450))
        window.layoutIfNeeded()
    }

    static func measure(_ window: NSWindow, layout: Layout) -> [String: Any] {
        func descendants(_ view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap(descendants)
        }
        func geometry(_ view: NSView) -> NSRect {
            let frame = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return frame }
            return window.convertFromScreen(host.convertToScreen(frame))
        }
        func rect(_ view: NSView) -> [String: CGFloat] {
            let rect = geometry(view)
            return ["x": rect.minX, "y": rect.minY, "width": rect.width, "height": rect.height]
        }

        let content = window.contentView.map(descendants) ?? []
        let controls = [
            "left-panel": "toolbar-left-panel", "left-tools": "toolbar-left-tools-capsule", "left-add": "toolbar-left-add",
            "source-mode": "toolbar-source-mode", "editor-tabs": "editor-tabs-probe", "read-edit-toggle": "toolbar-read-edit-toggle",
            "right-add": "toolbar-right-add", "right-tools": "toolbar-right-tools-capsule", "right-panel": "toolbar-right-panel",
        ]
        var itemMetrics: [String: [String: Any]] = [:]
        var frames: [String: NSRect] = [:]
        for item in window.toolbar?.visibleItems ?? [] {
            let id = item.itemIdentifier.rawValue
            guard let name = controls[id], let view = item.view else { continue }
            let elements = descendants(view)
            guard let control = elements.first(where: { $0.identifier?.rawValue == name }) else { continue }
            let container = ToolbarGeometry.toolbarItemContainer(for: view)
            let frame = geometry(control)
            frames[id] = frame
            let labels = descendants(container).compactMap { $0 as? NSTextField }.filter { $0.stringValue == item.label }
            itemMetrics[id] = [
                "label": item.label, "control": rect(control), "container": rect(container),
                "label_center_delta": labels.first.map { abs(geometry($0).midX - frame.midX) as Any } ?? NSNull(),
                "control_center_delta": abs(geometry(container).midX - frame.midX),
                "chevrons": elements.filter { $0.identifier?.rawValue.hasSuffix("-chevron") == true }.count,
                "group_dividers": elements.filter { $0.identifier?.rawValue.hasPrefix("toolbar-group-divider-") == true }.count,
            ]
        }
        let leftEdge = layout.size[.left] ?? 0
        let rightEdge = window.frame.width - (layout.size[.right] ?? 0)
        let left = frames.filter { $0.key.hasPrefix("left-") }.values.map(\.maxX).max()
        let right = frames.filter { $0.key.hasPrefix("right-") }.values.map(\.minX).min()
        let centers = frames.values.map(\.midY)
        let sidebars = Dictionary(uniqueKeysWithValues: Region.allCases.map { region in
            let groups = layout.groups(in: region)
            let geometry = groups.compactMap { group in
                content.first { $0.identifier?.rawValue == "group-content-" + group.id.uuidString }.map(rect)
            }
            let dividers = content.filter { $0.identifier?.rawValue.hasPrefix("group-divider-" + region.rawValue) == true }
            return (region.rawValue, ["groups": geometry, "dividers": dividers.map(rect)])
        })
        return [
            "window_width": window.frame.width, "window_height": window.frame.height,
            "left_width": leftEdge, "right_width": window.frame.width - rightEdge,
            "left_clearance": left.map { (leftEdge - $0) as Any } ?? NSNull(),
            "right_clearance": right.map { ($0 - rightEdge) as Any } ?? NSNull(),
            "center_spread": (centers.max() ?? 0) - (centers.min() ?? 0),
            "items": itemMetrics,
            "sidebars": sidebars,
            "glass_sidebar_count": content.filter { $0 is NSGlassEffectView }.count,
            "sidebar_depths": content.filter { $0.identifier?.rawValue.hasPrefix("sidebar-depth-") == true }.map(rect),
            "first_responder_in_toolbar": ToolbarInspection.measure(window: window, layout: layout)["first_responder_in_toolbar"] ?? false,
            "background": InspectionWindowPolicy.isBackground,
            "display_mode": window.toolbar?.displayMode.rawValue ?? -1,
        ]
    }
}
