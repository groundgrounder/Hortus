import AppKit

/// 开启“键盘导航”或窗口首次激活/点击工具栏后，SwiftUI/AppKit 可能把键盘焦点挂到工具栏按钮、
/// 标题栏控件、顶栏工具组 `+` / `···` 菜单按钮或设置窗按钮上，留下一圈突兀的蓝色焦点环。
/// 这些壳层控件只在用户真实键盘导航（`Tab` / `⇧Tab`、`⌃F2` 等控制键）时保留焦点；
/// 窗口激活、切页与普通鼠标点击后自动清除残留焦点环，交回正文或窗口。
@MainActor
final class ToolbarFocusGuard {
    enum Mode: Equatable, Sendable {
        case mainWindow
        case settings
    }

    private weak var window: NSWindow?
    static let settingsIdentifier = NSUserInterfaceItemIdentifier("hortus-settings")
    /// 设置窗单一守卫注册表：确保同一设置窗口全进程仅存在唯一 `ToolbarFocusGuard` 所有者。
    private static let settingsGuards = NSMapTable<NSWindow, ToolbarFocusGuard>.weakToStrongObjects()
    #if DEBUG
    private static var liveGuards: [ObjectIdentifier: NSHashTable<ToolbarFocusGuard>] = [:]
    static func activeGuardCount(for window: NSWindow) -> Int {
        liveGuards[ObjectIdentifier(window)]?.allObjects.count ?? 0
    }
    #endif

    let mode: Mode
    private var observation: NSKeyValueObservation?
    private nonisolated(unsafe) var keyObserver: NSObjectProtocol?
    private var pending = false
    private let currentEventProvider: () -> NSEvent?

    @discardableResult
    static func attachSettingsGuard(to window: NSWindow, sweep: Bool = true) -> ToolbarFocusGuard {
        if let existing = settingsGuards.object(forKey: window) {
            if sweep { existing.sweepIfNeeded() }
            return existing
        }
        let created = ToolbarFocusGuard(window: window, mode: .settings)
        settingsGuards.setObject(created, forKey: window)
        return created
    }

    static func sweepSettingsGuard(for window: NSWindow?) {
        guard let window else { return }
        settingsGuards.object(forKey: window)?.sweepIfNeeded()
    }

    init(
        window: NSWindow,
        mode: Mode = .mainWindow,
        currentEventProvider: @escaping () -> NSEvent? = { NSApp.currentEvent }
    ) {
        self.window = window
        self.mode = mode
        self.currentEventProvider = currentEventProvider
        #if DEBUG
        let windowKey = ObjectIdentifier(window)
        let table = Self.liveGuards[windowKey] ?? NSHashTable<ToolbarFocusGuard>.weakObjects()
        table.add(self)
        Self.liveGuards[windowKey] = table
        #endif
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

    /// 基于已注册工具栏项、标题栏附属视图控制器与非 `contentView` 窗口视图树归属判定，不使用脆弱私有类名字符串嗅探。
    func isInToolbar(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        guard let view = responder as? NSView, !Self.isTextInputView(view) else { return false }
        if window.toolbar?.items.contains(where: { item in
            item.view.map { view === $0 || view.isDescendant(of: $0) } ?? false
        }) == true {
            return true
        }
        if window.titlebarAccessoryViewControllers.contains(where: {
            view === $0.view || view.isDescendant(of: $0.view)
        }) {
            return true
        }
        if view.window === window,
           let contentView = window.contentView,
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

    private func isTabStripAddButton(_ responder: NSResponder?, of window: NSWindow) -> Bool {
        guard let view = responder as? NSView, !(view is NSTextView) else { return false }
        if view.accessibilityIdentifier() == "group-add-button" { return true }
        if view is NSControl, view.accessibilityLabel() == L10n.string("Add Tool") { return true }
        return window.toolbar?.items.contains { item in
            guard item.itemIdentifier == ShellToolbarController.ItemID.leftAdd
                || item.itemIdentifier == ShellToolbarController.ItemID.rightAdd,
                let button = item.view else { return false }
            return view === button || view.isDescendant(of: button)
        } == true
    }

    private static func editor(in window: NSWindow) -> NSView? {
        func find(_ view: NSView) -> DiagramTextView? {
            if let text = view as? DiagramTextView, !text.isHiddenOrHasHiddenAncestor { return text }
            return view.subviews.lazy.compactMap(find).first
        }
        return window.contentView.flatMap(find)
    }
}
