import AppKit
@testable import Hortus

/// 单元测试专用非抢焦窗口基座：
/// - 将测试宿主进程的 `NSApplication` 激活策略收敛至非前台策略，严禁激活应用或弹跳 Dock；
/// - 统一以低层级 + `orderBack(nil)` 呈现测试窗口，使所有测试窗始终位于用户当前前台应用之后；
/// - 提供父子窗相对排序辅助，避免 `orderFront` / `makeKeyAndOrderFront` / `orderFrontRegardless` 抢屏。
@MainActor
enum TestWindowSupport {
    /// 优先采用 `.prohibited`（彻底禁止进程激活、Dock 图标与菜单栏接管）；
    /// 经全量 52+ 套件实测验证 WindowServer backing store、TextKit 2 与 NSToolbar 均正常工作。
    static let preferredActivationPolicy: NSApplication.ActivationPolicy = .prohibited

    /// 置于普通窗口层级（0）之下且在桌面壁纸之上，确保测试窗绝不越过用户前台窗口。
    static let backgroundWindowLevel = InspectionWindowPolicy.backgroundWindowLevel

    private static var hostConfigured = false

    static func ensureBackgroundHost() {
        let app = NSApplication.shared
        if !hostConfigured || app.activationPolicy() != preferredActivationPolicy {
            _ = app.setActivationPolicy(preferredActivationPolicy)
            hostConfigured = true
        }
    }

    static func configure(_ window: NSWindow) {
        ensureBackgroundHost()
        window.isReleasedWhenClosed = false
        if window.level != backgroundWindowLevel {
            window.level = backgroundWindowLevel
        }
        window.ignoresMouseEvents = true
        window.hidesOnDeactivate = false
        var behavior = window.collectionBehavior
        behavior.insert(.ignoresCycle)
        behavior.remove(.moveToActiveSpace)
        if window.collectionBehavior != behavior {
            window.collectionBehavior = behavior
        }
    }

    /// 以后台压底方式呈现测试窗口，绝不抢占输入焦点或激活测试宿主进程。
    static func present(_ window: NSWindow, firstResponder: NSResponder? = nil) {
        configure(window)
        window.orderBack(nil)
        if let firstResponder {
            _ = window.makeFirstResponder(firstResponder)
        }
    }

    /// 在窗口上屏后设置目标窗框：保留目标宽度，高度钳位至当前屏幕可用高度，兼容 1024×768 虚拟屏与常规屏。
    @discardableResult
    static func setFrameFittingScreenHeight(
        _ window: NSWindow,
        origin: NSPoint,
        size: NSSize,
        display: Bool = true
    ) -> NSSize {
        guard let visible = (window.screen ?? NSScreen.main)?.visibleFrame else {
            window.setFrame(NSRect(origin: origin, size: size), display: display)
            return window.frame.size
        }
        let fittedHeight = min(size.height, visible.height)
        let clampedY = max(visible.minY, min(origin.y, visible.maxY - fittedHeight))
        let fitted = NSSize(width: size.width, height: fittedHeight)
        window.setFrame(NSRect(origin: NSPoint(x: origin.x, y: clampedY), size: fitted), display: display)
        return window.frame.size
    }

    /// 以相对父窗层级挂载并显示子窗口，不越过用户前台应用。
    static func presentChild(_ child: NSWindow, of parent: NSWindow) {
        configure(child)
        child.level = parent.level
        if child.parent !== parent {
            parent.addChildWindow(child, ordered: .above)
        }
        child.order(.above, relativeTo: parent.windowNumber)
    }
}

/// 可选非抢焦测试窗子类：拦截任何意外前抬并可按需提供确定性 `isKeyWindow` 语义。
@MainActor
class NonIntrusiveTestWindow: NSWindow {
    var simulatesKeyWindow = false

    override var canBecomeKey: Bool { true }
    override var isKeyWindow: Bool { simulatesKeyWindow || super.isKeyWindow }

    override func makeKeyAndOrderFront(_ sender: Any?) {
        TestWindowSupport.present(self)
    }

    override func orderFront(_ sender: Any?) {
        TestWindowSupport.present(self)
    }

    override func orderFrontRegardless() {
        TestWindowSupport.present(self)
    }

    override func makeKey() {
        TestWindowSupport.present(self)
    }
}
