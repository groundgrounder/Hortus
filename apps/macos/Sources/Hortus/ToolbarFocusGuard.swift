import AppKit

/// 开启“键盘导航”或窗口首次激活/点击工具栏后，SwiftUI/AppKit 可能把键盘焦点挂到工具栏按钮、
/// 标题栏控件、侧栏/底栏 `TabStrip` 的 `+` 菜单按钮或设置窗按钮上，留下一圈突兀的蓝色焦点环。
/// 这些壳层控件只在用户真实键盘导航（`Tab` / `⇧Tab`、`⌃F2` 等控制键）时保留焦点；
/// 窗口激活、切页与普通鼠标点击后自动清除残留焦点环，交回正文或窗口。
@MainActor
final class ToolbarFocusGuard {
    enum Mode: Equatable, Sendable {
        case mainWindow
        case settings
    }

    private weak var window: NSWindow?
    private let mode: Mode
    private var observation: NSKeyValueObservation?
    private nonisolated(unsafe) var keyObserver: NSObjectProtocol?
    private var pending = false
    private let currentEventProvider: () -> NSEvent?

    init(
        window: NSWindow,
        mode: Mode = .mainWindow,
        currentEventProvider: @escaping () -> NSEvent? = { NSApp.currentEvent }
    ) {
        self.window = window
        self.mode = mode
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
        DispatchQueue.main.async { [weak self] in
            self?.firstResponderChanged(from: nil)
        }
    }

    deinit {
        if let keyObserver {
            NotificationCenter.default.removeObserver(keyObserver)
        }
    }

    func sweepIfNeeded() {
        firstResponderChanged(from: nil)
        DispatchQueue.main.async { [weak self] in
            self?.firstResponderChanged(from: nil)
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
            let target: NSView?
            switch self.mode {
            case .mainWindow:
                target = previous ?? Self.editor(in: window)
            case .settings:
                target = nil
            }
            if !(target.map { window.makeFirstResponder($0) } ?? false) {
                window.makeFirstResponder(nil)
            }
        }
    }

    private func userNavigated() -> Bool {
        guard let event = currentEventProvider() else { return false }
        switch event.type {
        case .keyDown:
            // 仅真实键盘焦点导航（Tab / ⇧Tab 以及 ⌃F2 / ⌃F5 等控制键）保留焦点；普通鼠标点击不滞留焦点环。
            return event.keyCode == 48 || event.modifierFlags.contains(.control)
        default:
            return false
        }
    }

    func isGuardedChromeControl(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        if isInToolbar(responder, of: window) {
            return true
        }
        switch mode {
        case .mainWindow:
            return isTabStripAddButton(responder, of: window)
        case .settings:
            return isSettingsNonTextControl(responder)
        }
    }

    func isInToolbar(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        guard let view = responder as? NSView, !Self.isTextInputView(view) else { return false }
        if window.toolbar?.items.contains(where: { item in
            item.view.map { view.isDescendant(of: $0) } ?? false
        }) == true {
            return true
        }
        // macOS 27 标题栏/工具栏控件常驻于 NSTitlebarContainerView / NSToolbarView 等系统祖先链下，
        // 不一定挂在 toolbar.items[].view 子树内。
        var ancestor: NSView? = view
        while let current = ancestor {
            let className = NSStringFromClass(type(of: current))
            if Self.isToolbarOrTitlebarClassName(className) {
                return true
            }
            ancestor = current.superview
        }
        if let contentView = window.contentView,
           view !== contentView,
           !view.isDescendant(of: contentView) {
            return true
        }
        return false
    }

    private func isSettingsNonTextControl(_ responder: NSResponder?) -> Bool {
        guard let view = responder as? NSView, !Self.isTextInputView(view) else { return false }
        if view is NSButton || view is NSSegmentedControl || view is NSPopUpButton || view is NSStepper {
            return true
        }
        if let control = view as? NSControl, !(control is NSTextField) {
            return true
        }
        let className = NSStringFromClass(type(of: view))
        if className.contains("Button") || className.contains("Segmented") || className.contains("PopUp") {
            return true
        }
        return false
    }

    private static func isTextInputView(_ view: NSView) -> Bool {
        if view is NSTextView || view is NSTextField || view is NSSearchField || view is NSComboBox {
            return true
        }
        var current: NSView? = view.superview
        while let node = current {
            if node is NSTextView || node is NSTextField || node is NSSearchField || node is NSComboBox {
                return true
            }
            current = node.superview
        }
        return false
    }

    private static func isToolbarOrTitlebarClassName(_ className: String) -> Bool {
        className.contains("NSToolbar")
            || className.contains("NSTitlebar")
            || className.contains("ToolbarItem")
            || className.contains("ToolbarButton")
            || className.contains("TitlebarAccessory")
    }

    private func isTabStripAddButton(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        guard let view = responder as? NSView, !(view is NSTextView) else { return false }
        if view.identifier?.rawValue.hasPrefix("group-add-") == true { return true }
        let axID = view.accessibilityIdentifier()
        if axID == "group-add-button" || axID.hasPrefix("group-add-") || axID == "bottom-panel-collapse" { return true }
        if view is NSControl,
           view.accessibilityLabel() == L10n.string("Add Tool")
            || view.accessibilityLabel() == L10n.string("Hide Bottom Panel") { return true }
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
