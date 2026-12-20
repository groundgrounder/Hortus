import AppKit

@MainActor
final class HortusSplitView: NSSplitView {
    var onDividerDragStateChanged: ((Bool, Int?) -> Void)?

    func dividerIndex(at point: NSPoint) -> Int? {
        guard bounds.contains(point), arrangedSubviews.count > 1 else { return nil }
        for index in 0..<(arrangedSubviews.count - 1) {
            let before = arrangedSubviews[index], after = arrangedSubviews[index + 1]
            guard !isSubviewCollapsed(before), !isSubviewCollapsed(after) else { continue }
            // 全高侧栏可覆盖铺满窗口的正文视图，右缝以检查器自身的前缘为准。
            let items = (delegate as? NSSplitViewController)?.splitViewItems
            let inspector = items?.indices.contains(index + 1) == true && items?[index + 1].behavior == .inspector
            let edge = inspector ? after.frame.minX : before.frame.maxX
            let seam = NSRect(x: edge, y: bounds.minY, width: dividerThickness, height: bounds.height)
            let proposed = seam.insetBy(dx: -3, dy: 0)
            let hit = delegate?.splitView?(self, effectiveRect: proposed, forDrawnRect: seam,
                                            ofDividerAt: index) ?? proposed
            if hit.contains(point) { return index }
        }
        return nil
    }

    override func mouseDown(with event: NSEvent) {
        trackMouseDown(with: event) { super.mouseDown(with: event) }
    }

    func trackMouseDown(with event: NSEvent, tracking: () -> Void) {
        guard event.type == .leftMouseDown, event.window === window,
              let index = dividerIndex(at: convert(event.locationInWindow, from: nil)) else {
            tracking()
            return
        }
        onDividerDragStateChanged?(true, index)
        defer { onDividerDragStateChanged?(false, nil) }
        tracking()
    }
}
