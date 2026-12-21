import AppKit
import Foundation

/// 单个正文水平分栏的单一真源状态。
struct NotePane: Identifiable, Equatable, Sendable {
    var id: UUID
    var tabPaths: [String]
    var selected: String?
    var ratio: CGFloat

    init(
        id: UUID = UUID(),
        tabPaths: [String] = [],
        selected: String? = nil,
        ratio: CGFloat = 1
    ) {
        self.id = id
        self.tabPaths = tabPaths
        self.selected = selected
        self.ratio = ratio
    }
}

/// 笔记水平分栏物理宽度与拖拽约束策略（按单栏最小宽 260 pt 动态约束，不设 3 栏硬上限）。
enum NoteSplitPolicy {
    nonisolated static let minPaneWidth: CGFloat = 260
    nonisolated static let dividerThickness: CGFloat = 1

    /// 指定栏数所需的最小正文总宽（含分栏分隔线厚度）。
    nonisolated static func requiredWidth(
        paneCount: Int,
        dividerThickness: CGFloat = Self.dividerThickness
    ) -> CGFloat {
        let count = max(1, paneCount)
        return CGFloat(count) * minPaneWidth + CGFloat(count - 1) * dividerThickness
    }

    /// 给定可用总宽允许的最大水平分栏数（至少 1 栏，无硬上限）。
    nonisolated static func maxPanes(
        availableWidth: CGFloat,
        dividerThickness: CGFloat = Self.dividerThickness
    ) -> Int {
        guard availableWidth.isFinite else { return Int.max }
        guard availableWidth > 0 else { return 1 }
        let step = minPaneWidth + dividerThickness
        guard step > 0 else { return 1 }
        return max(1, Int(floor((availableWidth + dividerThickness) / step)))
    }

    /// 当前是否满足再拆出一栏的物理最小栏宽条件。
    nonisolated static func canAddSplit(
        currentPaneCount: Int,
        availableWidth: CGFloat,
        dividerThickness: CGFloat = Self.dividerThickness
    ) -> Bool {
        let nextCount = max(1, currentPaneCount) + 1
        return requiredWidth(paneCount: nextCount, dividerThickness: dividerThickness) <= availableWidth
    }

    /// 按各栏权重比例分配宽度：宽足时严格保护每栏 `>= 260 pt`，极端缩窗时按比例平滑让步不冲突。
    nonisolated static func paneWidths(
        ratios: [CGFloat],
        totalWidth: CGFloat,
        dividerThickness: CGFloat = Self.dividerThickness
    ) -> [CGFloat] {
        guard !ratios.isEmpty else { return [] }
        let safeRatios = ratios.map { ($0.isFinite && $0 > 0) ? $0 : 1 }
        let contentWidth = max(0, totalWidth - CGFloat(max(0, safeRatios.count - 1)) * dividerThickness)
        let minimum = min(minPaneWidth, contentWidth / CGFloat(safeRatios.count))
        var widths = Array(repeating: minimum, count: safeRatios.count)
        var remaining = Array(safeRatios.indices)
        var space = contentWidth
        var weight = safeRatios.reduce(0, +)
        while !remaining.isEmpty {
            guard weight > 0 else {
                let share = space / CGFloat(remaining.count)
                for idx in remaining { widths[idx] = share }
                break
            }
            let scale = space / weight
            let next = remaining.filter { safeRatios[$0] * scale >= minimum }
            if next == remaining {
                for idx in remaining { widths[idx] = safeRatios[idx] * scale }
                break
            }
            space -= CGFloat(remaining.count - next.count) * minimum
            remaining = next
            weight = next.reduce(0) { $0 + safeRatios[$1] }
        }
        return widths
    }

    /// 由各栏宽度计算每条分隔线的位置。
    nonisolated static func dividerPositions(
        widths: [CGFloat],
        dividerThickness: CGFloat = Self.dividerThickness
    ) -> [CGFloat] {
        guard widths.count > 1 else { return [] }
        var positions: [CGFloat] = []
        positions.reserveCapacity(widths.count - 1)
        var cursor: CGFloat = 0
        for index in 0..<(widths.count - 1) {
            cursor += widths[index]
            positions.append(cursor)
            cursor += dividerThickness
        }
        return positions
    }

    /// 拖拽相邻分栏分隔线时的位置钳位：宽足时保护相邻两栏各 `>= 260 pt`，极端窄窗按对半平滑让步。
    nonisolated static func clampedSplitPosition(
        proposed: CGFloat,
        dividerIndex: Int,
        currentWidths: [CGFloat],
        dividerThickness: CGFloat = Self.dividerThickness
    ) -> CGFloat {
        guard dividerIndex >= 0, dividerIndex + 1 < currentWidths.count else { return proposed }
        let leadingPrefix = currentWidths.prefix(dividerIndex).reduce(0, +)
            + CGFloat(dividerIndex) * dividerThickness
        let pairContent = max(0, currentWidths[dividerIndex] + currentWidths[dividerIndex + 1])
        let floorSide = min(minPaneWidth, pairContent / 2)
        let minPos = leadingPrefix + floorSide
        let maxPos = leadingPrefix + pairContent - floorSide
        return min(max(proposed, minPos), maxPos)
    }
}

/// 顶栏多栏标签轨在 `editor-tabs` 宿主坐标系内的水平区间。
struct ToolbarPaneSlot: Equatable, Sendable, Identifiable {
    let paneID: UUID
    let localMinX: CGFloat
    let localWidth: CGFloat
    var id: UUID { paneID }
}

/// 顶栏多栏标签轨坐标映射纯函数：将各正文分栏窗口水平区间映射至 `editor-tabs` 局部坐标，严格守缝且零重叠。
enum NoteSplitToolbarLayout {
    nonisolated static let dividerClearance: CGFloat = 6

    nonisolated static func mapPaneSlots(
        paneFramesInWindow: [(paneID: UUID, minX: CGFloat, maxX: CGFloat)],
        hostMinX: CGFloat,
        hostWidth: CGFloat
    ) -> [ToolbarPaneSlot] {
        guard !paneFramesInWindow.isEmpty, hostWidth > 0 else { return [] }
        let hostMaxX = hostMinX + hostWidth
        let count = paneFramesInWindow.count
        return paneFramesInWindow.enumerated().map { index, pane in
            let insetLeft: CGFloat = index == 0 ? 0 : dividerClearance
            let insetRight: CGFloat = index == count - 1 ? 0 : dividerClearance
            let left = max(hostMinX, pane.minX + insetLeft)
            let right = min(hostMaxX, pane.maxX - insetRight)
            let width = max(0, right - left)
            return ToolbarPaneSlot(
                paneID: pane.paneID,
                localMinX: left - hostMinX,
                localWidth: width
            )
        }
    }
}

/// 同窗标签拖拽过程中的实时落点反馈状态。
enum TabDropTarget: Equatable, Sendable {
    /// 悬停在同窗另一分栏标签轨上方：松手并入目标分栏。
    case mergeIntoPane(paneID: UUID)
    /// 悬停在同窗任意分栏右缘热区（35%–38%）：松手在目标分栏右侧拆出新分栏。
    case splitRight(paneID: UUID)
}

/// 同窗标签拖拽热区命中纯函数，供真实事件追踪与单元测试共用。
enum TabDragGeometry {
    /// 正文右侧拆栏热区宽度占比（38%）。
    nonisolated static let rightEdgeZoneRatio: CGFloat = 0.38
    /// 顶栏下方起始偏移，避免与顶栏标签轨重叠。
    nonisolated static let bodyTopInset: CGFloat = 48

    struct PaneRect: Equatable, Sendable {
        let paneID: UUID
        let rect: CGRect
    }

    nonisolated static func resolveTarget(
        windowPoint: CGPoint,
        sourcePaneID: UUID,
        canSplitRight: Bool,
        toolbarBand: CGRect?,
        paneRects: [PaneRect]
    ) -> TabDropTarget? {
        guard !paneRects.isEmpty else { return nil }
        // 1. 优先命中同窗另一分栏的顶栏标签轨区间 -> 合并入该栏
        if let toolbarBand, toolbarBand.insetBy(dx: 0, dy: -8).contains(windowPoint) {
            if let target = paneRects.first(where: {
                $0.paneID != sourcePaneID && windowPoint.x >= $0.rect.minX && windowPoint.x <= $0.rect.maxX
            }) {
                return .mergeIntoPane(paneID: target.paneID)
            }
            return nil
        }
        // 2. 命中任意分栏正文右缘 38% 热区且满足拆栏条件 -> 在目标分栏右侧新建分栏
        guard canSplitRight else { return nil }
        for pane in paneRects {
            let rect = pane.rect
            let bodyMaxY = max(rect.minY, rect.maxY - bodyTopInset)
            guard windowPoint.y >= rect.minY, windowPoint.y <= bodyMaxY else { continue }
            let splitMinX = rect.minX + rect.width * (1 - rightEdgeZoneRatio)
            if windowPoint.x >= splitMinX && windowPoint.x <= rect.maxX {
                return .splitRight(paneID: pane.paneID)
            }
        }
        return nil
    }
}

/// 顶栏标签右键菜单单一真源定义（SwiftUI `.contextMenu` 与 AppKit `TabDragButton.contextMenu()` 共用）。
struct TabContextMenuModel: Equatable, Sendable {
    struct MoveTarget: Equatable, Sendable {
        let paneID: UUID
        let displayIndex: Int
    }

    let path: String
    let canSplitRight: Bool
    let moveTargets: [MoveTarget]
    let canCloseOthers: Bool

    @MainActor
    static func build(
        for path: String,
        in workspace: Workspace,
        availableWidth: CGFloat? = nil
    ) -> TabContextMenuModel {
        let width = availableWidth ?? workspace.currentSplitAvailableWidth
        let sourcePane = workspace.pane(containing: path)
        let canSplit = workspace.canSplitTabRight(path, availableWidth: width)
        let moveTargets: [MoveTarget]
        if workspace.panes.count > 1, let sourcePane {
            moveTargets = workspace.panes.enumerated().compactMap { index, pane in
                pane.id == sourcePane.id ? nil : MoveTarget(paneID: pane.id, displayIndex: index + 1)
            }
        } else {
            moveTargets = []
        }
        let canCloseOthers = (sourcePane?.tabPaths.count ?? 0) > 1
        return TabContextMenuModel(
            path: path,
            canSplitRight: canSplit,
            moveTargets: moveTargets,
            canCloseOthers: canCloseOthers
        )
    }
}

/// 存入注入式 `UserDefaults` 的单窗口多栏持久化结构（不触碰共享 `session.toml` / `crates/hortus-config`）。
struct PersistedNotePanesState: Codable, Equatable, Sendable {
    struct Pane: Codable, Equatable, Sendable {
        var id: UUID
        var tabs: [String]
        var selected: String?
        var ratio: Double
    }

    var panes: [Pane]
    var focusedPaneID: UUID?
}

enum NotePanesStore {
    nonisolated static let defaultsKey = "HortusNotePanesV1"

    nonisolated static func load(windowID: String, userDefaults: UserDefaults) -> PersistedNotePanesState? {
        guard !windowID.isEmpty,
              let map = userDefaults.dictionary(forKey: defaultsKey) as? [String: Data],
              let data = map[windowID] else { return nil }
        return try? JSONDecoder().decode(PersistedNotePanesState.self, from: data)
    }

    nonisolated static func save(
        _ state: PersistedNotePanesState?,
        windowID: String,
        userDefaults: UserDefaults
    ) {
        guard !windowID.isEmpty else { return }
        var map = userDefaults.dictionary(forKey: defaultsKey) as? [String: Data] ?? [:]
        if let state, !state.panes.isEmpty {
            guard let data = try? JSONEncoder().encode(state) else { return }
            if map[windowID] == data { return }
            map[windowID] = data
        } else {
            guard map.removeValue(forKey: windowID) != nil else { return }
        }
        userDefaults.set(map, forKey: defaultsKey)
    }
}
