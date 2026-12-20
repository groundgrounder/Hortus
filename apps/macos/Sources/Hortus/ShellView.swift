import AppKit
import SwiftUI

@MainActor
enum ShellView {
    nonisolated static func computeEditorInsets(
        leftShown: Bool,
        leftWidth: CGFloat,
        rightShown: Bool,
        rightWidth: CGFloat
    ) -> EdgeInsets {
        EdgeInsets(
            top: 0,
            leading: leftShown ? leftWidth : 0,
            bottom: 0,
            trailing: rightShown ? rightWidth : 0
        )
    }

    static func editorInsets(for layout: Layout) -> EdgeInsets {
        computeEditorInsets(
            leftShown: layout.isShown(.left),
            leftWidth: layout.size[.left] ?? 0,
            rightShown: layout.isShown(.right),
            rightWidth: layout.size[.right] ?? 0
        )
    }

}

struct EdgeDropZones: View {
    @Environment(Layout.self) private var layout

    /// 拖动时，隐藏或空着的区域在窗口边缘显示落点
    var body: some View {
        if layout.dragging != nil {
            ZStack {
                ForEach(Region.allCases.filter { !layout.isShown($0) }) { edgeZone($0) }
            }
            .padding(8)
        }
    }

    private static let edgeZoneWidth: CGFloat = 220

    private func edgeZone(_ region: Region) -> some View {
        Text(L10n.string("Move to %@", region.title))
            .font(.callout.weight(.medium)).foregroundStyle(.tint)
            .frame(maxWidth: Self.edgeZoneWidth, maxHeight: .infinity)
            .modifier(DropZone(name: "edge:" + region.rawValue, enabled: true, idleVisible: true,
                               shape: .rect(cornerRadius: 16, style: .continuous)) { layout.moveToRegion($0, region) })
            .frame(maxWidth: .infinity, maxHeight: .infinity,
                   alignment: region == .left ? .leading : .trailing)
    }
}

/// 左右侧栏与单文件大纲抽屉拖窄自动收回策略（纯函数可单测）：
/// - 拖拽结果在 `minWidth...maxWidth`（180...480 pt）内平滑夹紧；
/// - 拉过 180 pt 继续内拖进入临近收回带（120..<155 pt）时给出克制的细缝高亮反馈，松手停在 180 pt 不收回；
/// - 原始目标宽度跨过 `< 120 pt` 阈值时自动收回，并将记忆宽度恢复为本次拖拽前的原始宽度（>= 180 pt）。
enum SidebarResizePolicy {
    nonisolated static let minWidth: CGFloat = 180
    nonisolated static let maxWidth: CGFloat = 480
    nonisolated static let collapseThreshold: CGFloat = 120
    nonisolated static let warningThreshold: CGFloat = 155

    enum Step: Equatable, Sendable {
        case resize(width: CGFloat, approachingCollapse: Bool)
        case collapse(restoredWidth: CGFloat)
    }

    nonisolated static func evaluate(
        startWidth: CGFloat,
        signedDelta: CGFloat,
        minWidth: CGFloat = Self.minWidth,
        maxWidth: CGFloat = Self.maxWidth,
        collapseThreshold: CGFloat = Self.collapseThreshold,
        warningThreshold: CGFloat = Self.warningThreshold
    ) -> Step {
        let raw = startWidth + signedDelta
        if raw < collapseThreshold {
            let restored = min(max(startWidth, minWidth), maxWidth)
            return .collapse(restoredWidth: restored)
        }
        let clamped = min(max(raw, minWidth), maxWidth)
        let approaching = raw < warningThreshold
        return .resize(width: clamped, approachingCollapse: approaching)
    }

    @MainActor
    @discardableResult
    static func apply(
        to layout: Layout,
        region: Region,
        startWidth: CGFloat,
        signedDelta: CGFloat
    ) -> Step {
        let step = evaluate(startWidth: startWidth, signedDelta: signedDelta)
        switch step {
        case let .resize(width, _):
            layout.size[region] = width
        case let .collapse(restoredWidth):
            layout.size[region] = restoredWidth
            layout.visible[region] = false
        }
        return step
    }

    @MainActor
    @discardableResult
    static func apply(
        to controller: StandaloneDocumentController,
        startWidth: CGFloat,
        signedDelta: CGFloat
    ) -> Step {
        let step = evaluate(
            startWidth: startWidth,
            signedDelta: signedDelta,
            minWidth: StandaloneToolbarLayout.minOutlineWidth,
            maxWidth: StandaloneToolbarLayout.maxOutlineWidth
        )
        switch step {
        case let .resize(width, _):
            controller.outlineWidth = width
        case let .collapse(restoredWidth):
            controller.outlineWidth = restoredWidth
            controller.outlineVisible = false
        }
        return step
    }
}

/// 面板之间的缝隙兼作拖动把手（支持拖窄过 180 pt 后继续内拖 `< 120 pt` 自动收回并恢复拖前宽度）
struct ResizeHandle: View {
    @Environment(Layout.self) private var layout
    let region: Region
    let axis: Axis
    let sign: CGFloat
    @State private var start: CGFloat?
    @State private var collapsedInGesture = false

    var body: some View {
        Color.clear
            .frame(width: axis == .horizontal ? 8 : nil, height: axis == .vertical ? 8 : nil)
            .contentShape(Rectangle())
            .pointerStyle(axis == .horizontal ? .columnResize : .rowResize)
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { value in
                        guard !collapsedInGesture else { return }
                        let base = start ?? layout.size[region] ?? (region == .left ? 260 : 250)
                        start = base
                        let delta = axis == .horizontal ? value.translation.width : value.translation.height
                        let step = SidebarResizePolicy.apply(
                            to: layout,
                            region: region,
                            startWidth: base,
                            signedDelta: sign * delta
                        )
                        if case .collapse = step {
                            collapsedInGesture = true
                        }
                    }
                    .onEnded { _ in
                        start = nil
                        collapsedInGesture = false
                    }
            )
            .accessibilityHidden(true)
    }
}
