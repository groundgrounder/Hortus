import AppKit

/// 开启“键盘导航”或窗口首次激活/布局时，SwiftUI/AppKit 可能把键盘焦点自动放到工具栏按钮
/// 或侧栏/底栏 `TabStrip` 的 `+` 菜单按钮上，挂出一圈突兀的焦点环。
/// 这些壳层控件只在用户主动导航（Tab / ⇧Tab、⌃ 功能键或鼠标点击）时获得焦点；其余情况交回正文或窗口。
@MainActor
final class ToolbarFocusGuard {
    private weak var window: NSWindow?
    private var observation: NSKeyValueObservation?
    private nonisolated(unsafe) var keyObserver: NSObjectProtocol?
    private var pending = false
    private let currentEventProvider: () -> NSEvent?

    init(window: NSWindow, currentEventProvider: @escaping () -> NSEvent? = { NSApp.currentEvent }) {
        self.window = window
        self.currentEventProvider = currentEventProvider
        observation = window.observe(\.firstResponder, options: [.old, .new]) { [weak self] _, change in
            // 焦点只在主线程变化。
            let old = change.oldValue ?? nil
            MainActor.assumeIsolated { self?.firstResponderChanged(from: old) }
        }
        keyObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didBecomeKeyNotification,
            object: window,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.firstResponderChanged(from: nil) }
        }
        firstResponderChanged(from: nil)
    }

    deinit {
        if let keyObserver {
            NotificationCenter.default.removeObserver(keyObserver)
        }
    }

    func firstResponderChanged(from old: NSResponder?) {
        guard let window, isGuardedChromeControl(window.firstResponder, of: window),
              !userNavigated(), !pending else { return }
        let previous = (old as? NSView).flatMap { view in
            view.window === window && !isGuardedChromeControl(view, of: window) ? view : nil
        }
        // 不在 KVO 回调里改变响应者链，避免重入。
        pending = true
        DispatchQueue.main.async { [weak self] in
            guard let self, let window = self.window else { return }
            self.pending = false
            guard self.isGuardedChromeControl(window.firstResponder, of: window),
                  !self.userNavigated() else { return }
            let target = previous ?? Self.editor(in: window)
            if !(target.map { window.makeFirstResponder($0) } ?? false) { window.makeFirstResponder(nil) }
        }
    }

    private func userNavigated() -> Bool {
        guard let event = currentEventProvider() else { return false }
        switch event.type {
        case .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp:
            return true
        case .keyDown:
            // Tab / ⇧Tab，以及 ⌃F2、⌃F5 等系统的焦点移动快捷键。
            return event.keyCode == 48 || event.modifierFlags.contains(.control)
        default:
            return false
        }
    }

    func isGuardedChromeControl(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        isInToolbar(responder, of: window) || isTabStripAddButton(responder, of: window)
    }

    private func isInToolbar(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        guard let view = responder as? NSView else { return false }
        return window.toolbar?.items.contains { item in item.view.map { view.isDescendant(of: $0) } ?? false } ?? false
    }

    private func isTabStripAddButton(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        guard let view = responder as? NSView, !(view is NSTextView) else { return false }
        if view.identifier?.rawValue.hasPrefix("group-add-") == true { return true }
        let axID = view.accessibilityIdentifier()
        if axID == "group-add-button" || axID.hasPrefix("group-add-") { return true }
        if view is NSControl, view.accessibilityLabel() == L10n.string("Add Tool") { return true }
        guard let contentView = window.contentView else { return false }
        let viewFrame = view.convert(view.bounds, to: nil)
        guard viewFrame.width > 0, viewFrame.height > 0,
              viewFrame.width <= 48, viewFrame.height <= 48 else { return false }
        return Self.matchesAddProbe(frameInWindow: viewFrame, in: contentView)
    }

    private static func matchesAddProbe(frameInWindow: CGRect, in root: NSView) -> Bool {
        if let raw = root.identifier?.rawValue, raw.hasPrefix("group-add-"), !root.isHiddenOrHasHiddenAncestor {
            let probeFrame = root.convert(root.bounds, to: nil)
            if !probeFrame.isEmpty, probeFrame.insetBy(dx: -4, dy: -4).intersects(frameInWindow) {
                return true
            }
        }
        for child in root.subviews {
            if matchesAddProbe(frameInWindow: frameInWindow, in: child) { return true }
        }
        return false
    }

    private static func editor(in window: NSWindow) -> NSView? {
        func find(_ view: NSView) -> DiagramTextView? {
            if let text = view as? DiagramTextView, !text.isHiddenOrHasHiddenAncestor { return text }
            return view.subviews.lazy.compactMap(find).first
        }
        return window.contentView.flatMap(find)
    }
}
