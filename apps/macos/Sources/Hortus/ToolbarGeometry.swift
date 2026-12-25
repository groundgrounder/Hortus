import AppKit
import SwiftUI

/// Width budget shared by the toolbar and its AppKit measurements.
enum ToolbarToolSwitcherLayout {
    enum Mode: Equatable, Sendable {
        case full, overflow, compactPicker
    }

    struct Resolution: Equatable, Sendable {
        let mode: Mode
        let visibleTools: [ToolID]
        let overflowTools: [ToolID]
        let selectedTool: ToolID?
        let capsuleWidth: CGFloat
        let requiredWidth: CGFloat
        let budget: CGFloat
    }

    nonisolated static let defaultLeftFixedChromeWidth: CGFloat = 140
    nonisolated static let defaultRightFixedChromeWidth: CGFloat = 60
    nonisolated static let seamSafetyMargin: CGFloat = 8
    nonisolated static let segmentWidth = ChromeMetrics.toolbarSwitcherItemWidth
    nonisolated static let segmentSpacing: CGFloat = 1
    nonisolated static let capsuleHorizontalPadding: CGFloat = 3
    nonisolated static let addButtonWidth = ChromeMetrics.topbarTabHeight
    nonisolated static let capsuleToAddSpacing: CGFloat = 4
    nonisolated static let separatorWidth: CGFloat = 7
    nonisolated static let separatorHeight: CGFloat = 16
    nonisolated static let chevronWidth: CGFloat = 22
    nonisolated static let compactPickerPreferredWidth: CGFloat = 44

    nonisolated static func capsuleWidth(segmentCount: Int, groupCount: Int = 1) -> CGFloat {
        guard segmentCount > 0 else { return 0 }
        return capsuleHorizontalPadding * 2 + CGFloat(segmentCount) * segmentWidth
            + CGFloat(segmentCount - 1) * segmentSpacing
            + CGFloat(max(0, groupCount - 1)) * (separatorWidth + segmentSpacing)
    }

    nonisolated static func overflowWidth(visibleCount: Int, groupCount: Int = 1) -> CGFloat {
        capsuleWidth(segmentCount: visibleCount, groupCount: groupCount) + segmentSpacing + chevronWidth
    }

    nonisolated static func availableWidth(
        for region: Region, sidebarWidth: CGFloat, fixedChromeWidth: CGFloat? = nil,
        safetyMargin: CGFloat = seamSafetyMargin
    ) -> CGFloat {
        let fixed = fixedChromeWidth ?? (region == .left ? defaultLeftFixedChromeWidth : defaultRightFixedChromeWidth)
        return max(0, sidebarWidth - fixed - max(0, safetyMargin))
    }

    nonisolated static func resolve(availableWidth: CGFloat, tools: [ToolID], selected: ToolID?) -> Resolution {
        let selections = selected.flatMap { tools.contains($0) ? $0 : nil } ?? tools.first
        return resolve(availableWidth: availableWidth, groupedTools: [tools],
                       selections: [selections].compactMap { $0 }, active: selections)
    }

    nonisolated static func resolve(
        availableWidth: CGFloat, groupedTools: [[ToolID]], selections: [ToolID], active: ToolID?,
        addReservation: CGFloat = addButtonWidth + capsuleToAddSpacing,
        previousMode: Mode? = nil,
        hysteresis: CGFloat = 0
    ) -> Resolution {
        let budget = max(0, availableWidth)
        let tools = groupedTools.flatMap { $0 }
        let active = active.flatMap { selections.contains($0) ? $0 : nil } ?? selections.first ?? tools.first
        let expandMargin = max(0, hysteresis)
        let fullMargin: CGFloat = (previousMode == .overflow || previousMode == .compactPicker) ? expandMargin : 0
        let overflowMargin: CGFloat = (previousMode == .compactPicker) ? expandMargin : 0
        let allCapsule = capsuleWidth(segmentCount: tools.count, groupCount: groupedTools.count)
        if !tools.isEmpty, allCapsule + addReservation + fullMargin <= budget {
            return Resolution(mode: .full, visibleTools: tools, overflowTools: [], selectedTool: active,
                              capsuleWidth: allCapsule, requiredWidth: allCapsule + addReservation, budget: budget)
        }

        let groupByTool = Dictionary(groupedTools.enumerated().flatMap { index, group in
            group.map { ($0, index) }
        }, uniquingKeysWith: { first, _ in first })
        let selected = Set(selections)
        let priorities = [active].compactMap { $0 } + tools.filter { $0 != active && selected.contains($0) }
            + tools.filter { $0 != active && !selected.contains($0) }
        var visible = Set<ToolID>()
        var visibleGroups = Set<Int>()
        var width: CGFloat = 0
        let overflowBudget = max(0, budget - overflowMargin)
        for tool in priorities {
            guard let group = groupByTool[tool] else { continue }
            let groupCount = visibleGroups.count + (visibleGroups.contains(group) ? 0 : 1)
            let nextWidth = overflowWidth(visibleCount: visible.count + 1, groupCount: groupCount)
            if nextWidth <= overflowBudget {
                visible.insert(tool)
                visibleGroups.insert(group)
                width = nextWidth
            }
        }
        if !visible.isEmpty {
            return Resolution(mode: .overflow, visibleTools: tools.filter(visible.contains),
                              overflowTools: tools.filter { !visible.contains($0) }, selectedTool: active,
                              capsuleWidth: width, requiredWidth: width, budget: budget)
        }

        width = min(compactPickerPreferredWidth, floor(budget))
        return Resolution(mode: .compactPicker, visibleTools: [active].compactMap { $0 },
                          overflowTools: tools.filter { $0 != active }, selectedTool: active,
                          capsuleWidth: width, requiredWidth: width, budget: budget)
    }
}

extension View {
    /// Release 透传原视图，连标识符字符串也无需生成。
    @ViewBuilder
    func inspectionFrameProbe(_ name: @autoclosure () -> String?) -> some View {
        #if DEBUG
        if InspectionWindowPolicy.mountsFrameProbes, let name = name() {
            background(ContentFrameProbeView(name: name))
        } else {
            self
        }
        #else
        self
        #endif
    }
}

#if DEBUG
private struct ContentFrameProbeView: NSViewRepresentable {
    let name: String
    func makeNSView(context: Context) -> NSView {
        let view = NonInterceptingInspectionFrameView()
        view.identifier = NSUserInterfaceItemIdentifier(name)
        return view
    }
    func updateNSView(_ nsView: NSView, context: Context) {
        nsView.identifier = NSUserInterfaceItemIdentifier(name)
    }
}

@MainActor
final class NonInterceptingInspectionFrameView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
#endif
