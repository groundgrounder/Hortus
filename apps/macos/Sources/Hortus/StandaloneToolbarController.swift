import AppKit
import SwiftUI

@MainActor
@Observable
private final class StandaloneTitleLayout {
    var width: CGFloat = 420
    var highContrast = false
}

@MainActor
private struct StandaloneToolbarTitle: View {
    let controller: StandaloneDocumentController
    let activity: ToolbarWindowActivityState
    let layout: StandaloneTitleLayout

    var body: some View {
        StandaloneToolbarTitleView(
            fileName: controller.displayFileName,
            parentDirectory: controller.shortenedParentDirectory,
            dirty: controller.document.dirty,
            maxWidth: layout.width
        )
        .environment(\.toolbarWindowActivityState, activity)
        .environment(\.sidebarContrastOverride, layout.highContrast)
        .frame(width: layout.width, height: StandaloneToolbarLayout.titleHeight)
        .inspectionFrameProbe("standalone-title")
        .help(controller.displayPath)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("standalone-title")
    }
}

@MainActor
final class StandaloneToolbarController: NSObject, NSToolbarDelegate {
    private enum ID {
        static let openFolder = NSToolbarItem.Identifier("standalone-open-folder")
        static let source = NSToolbarItem.Identifier("standalone-source-mode")
        static let title = NSToolbarItem.Identifier("standalone-title")
        static let view = NSToolbarItem.Identifier("standalone-toggle-view")
        static let outline = NSToolbarItem.Identifier("standalone-toggle-outline")
    }

    private weak var controller: StandaloneDocumentController?
    private weak var splitController: StandaloneSplitViewController?
    private weak var observedWindow: NSWindow?
    let toolbar: NSToolbar
    let activityState = ToolbarWindowActivityState()
    private let titleHost: NSHostingView<StandaloneToolbarTitle>
    private let titleLayout = StandaloneTitleLayout()
    private var buttons: [NSToolbarItem.Identifier: NSButton] = [:]
    private var items: [NSToolbarItem.Identifier: NSToolbarItem] = [:]
    private nonisolated(unsafe) var windowObservers: [NSObjectProtocol] = []
    private nonisolated(unsafe) var contrastObserver: NSObjectProtocol?
    private var contrastObservation: NSKeyValueObservation?
    private var displayModeObservation: NSKeyValueObservation?
    private var lastDisplayMode: NSToolbar.DisplayMode?
    private var deferredSyncScheduled = false
    private var titleWidthConstraint: NSLayoutConstraint?

    init(controller: StandaloneDocumentController, splitController: StandaloneSplitViewController) {
        self.controller = controller
        self.splitController = splitController
        toolbar = NSToolbar(identifier: "app.hortus.standalone.toolbar.\(controller.id)")
        titleHost = NSHostingView(rootView: StandaloneToolbarTitle(
            controller: controller, activity: activityState, layout: titleLayout
        ))
        titleHost.sizingOptions = []
        titleHost.translatesAutoresizingMaskIntoConstraints = false
        super.init()
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        toolbar.displayMode = controller.application?.showToolbarLabels == true ? .iconAndLabel : .iconOnly
        toolbar.delegate = self
        contrastObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in MainActor.assumeIsolated { self?.refreshContrast() } }
        refreshContrast()
        displayModeObservation = toolbar.observe(\.displayMode, options: [.old, .new]) { [weak self] _, change in
            guard change.oldValue != change.newValue else { return }
            MainActor.assumeIsolated { self?.scheduleDeferredSynchronize() }
        }
    }

    deinit {
        if let contrastObserver { NSWorkspace.shared.notificationCenter.removeObserver(contrastObserver) }
        for observer in windowObservers { NotificationCenter.default.removeObserver(observer) }
    }

    func attach(to window: NSWindow) {
        guard observedWindow !== window else { synchronize(); return }
        for observer in windowObservers { NotificationCenter.default.removeObserver(observer) }
        windowObservers.removeAll()
        observedWindow = window
        window.toolbar = toolbar
        lastDisplayMode = toolbar.displayMode
        updateWindowActiveState(window.isKeyWindow)
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            windowObservers.append(NotificationCenter.default.addObserver(
                forName: name, object: window, queue: .main
            ) { [weak self] _ in
                let isKeyNotification = name == NSWindow.didBecomeKeyNotification
                MainActor.assumeIsolated { self?.updateWindowActiveState(isKeyNotification) }
            })
        }
        contrastObservation = window.observe(\.effectiveAppearance, options: [.new]) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.refreshContrast() }
        }
        synchronize()
    }

    func updateWindowActiveState(_ active: Bool) {
        activityState.isActive = active
        for id in [ID.openFolder, ID.source, ID.view, ID.outline] {
            if let button = buttons[id] { update(button, identifier: id) }
        }
    }

    private func scheduleDeferredSynchronize() {
        guard !deferredSyncScheduled else { return }
        deferredSyncScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.deferredSyncScheduled = false
            self.synchronize()
            (self.observedWindow?.windowController as? StandaloneWindowController)?.updateMinimumFrameSize()
        }
    }

    func synchronize() {
        guard let controller, let window = observedWindow else { return }
        let mode: NSToolbar.DisplayMode = controller.application?.showToolbarLabels == true ? .iconAndLabel : .iconOnly
        if toolbar.displayMode != mode { toolbar.displayMode = mode }
        if lastDisplayMode != toolbar.displayMode {
            lastDisplayMode = toolbar.displayMode
            (window.windowController as? StandaloneWindowController)?.updateMinimumFrameSize()
        }
        let reading = controller.document.reading
        ApplicationWorkspace.syncToolbarItemLabels(in: toolbar, isReading: reading)
        let help = reading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E")
        if let button = buttons[ID.view], button.toolTip != help {
            button.image = NSImage(systemSymbolName: reading ? "pencil" : "book", accessibilityDescription: help)
            button.image?.isTemplate = true
            button.toolTip = help
            button.setAccessibilityLabel(help)
            items[ID.view]?.toolTip = help
        }
        for (id, button) in buttons { update(button, identifier: id) }
        let available = (observedWindow?.frame.width ?? StandaloneToolbarLayout.defaultWindowWidth)
            - (controller.outlineVisible ? controller.outlineWidth : 0)
        let width = StandaloneToolbarLayout.maxTitleWidth(for: available)
        if titleLayout.width != width {
            titleLayout.width = width
            titleWidthConstraint?.constant = width
        }
    }

    private func refreshContrast() {
        titleLayout.highContrast = NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
            || observedWindow?.effectiveAppearance.name == .accessibilityHighContrastAqua
            || observedWindow?.effectiveAppearance.name == .accessibilityHighContrastDarkAqua
        for (id, button) in buttons { update(button, identifier: id) }
    }

    private func update(_ button: NSButton, identifier: NSToolbarItem.Identifier) {
        guard let controller else { return }
        let source = identifier == ID.source
        let outline = identifier == ID.outline
        let active = (source && controller.document.sourceMode) || (outline && controller.outlineVisible)
        button.contentTintColor = ChromePalette.nsToolbarActiveAccentTint(
            active: active, windowActive: activityState.isActive, increasedContrast: titleLayout.highContrast
        )
        button.isEnabled = !controller.preparingClose && !controller.closing
            && (!source || controller.canToggleSourceMode)
            && (!outline || controller.canToggleOutline)
            && (identifier != ID.openFolder || controller.canOpenContainingFolder)
        button.setAccessibilityValue(active ? 1 : 0)
    }

    private func makeButton(_ id: NSToolbarItem.Identifier, symbol: String, title: String,
                            action: Selector) -> NSToolbarItem {
        let button = NSButton(image: NSImage(systemSymbolName: symbol, accessibilityDescription: title)!,
                              target: self, action: action)
        button.bezelStyle = .toolbar
        button.isBordered = true
        button.image?.isTemplate = true
        button.refusesFirstResponder = true
        button.setButtonType(.momentaryChange)
        button.setAccessibilityLabel(id == ID.source ? L10n.string("Source Mode") : title)
        switch id {
        case ID.source: button.toolTip = L10n.string("Source Mode ⌘/")
        case ID.outline: button.toolTip = L10n.string("Outline ⌥⌘I")
        default: button.toolTip = title
        }
        button.setAccessibilityIdentifier(id.rawValue)
        button.imagePosition = .imageOnly
        button.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            button.widthAnchor.constraint(equalToConstant: 36),
            button.heightAnchor.constraint(equalToConstant: 36),
        ])
        buttons[id] = button
        let item = NSToolbarItem(itemIdentifier: id)
        item.label = title
        item.paletteLabel = title
        item.toolTip = button.toolTip
        item.isBordered = true
        item.view = button
        items[id] = item
        update(button, identifier: id)
        return item
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        var ids = [ID.openFolder]
        if controller?.canToggleSourceMode == true { ids += [.space, ID.source] }
        ids += [.flexibleSpace, ID.title, .flexibleSpace, ID.view, .inspectorTrackingSeparator]
        if controller?.canToggleOutline == true { ids += [.flexibleSpace, ID.outline] }
        return ids
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.space, .flexibleSpace, ID.openFolder, ID.source, ID.title, ID.view, ID.outline, .inspectorTrackingSeparator]
    }

    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        guard let controller else { return nil }
        switch id {
        case .inspectorTrackingSeparator:
            guard let split = splitController?.splitView else { return nil }
            return NSTrackingSeparatorToolbarItem(identifier: .inspectorTrackingSeparator,
                                                  splitView: split, dividerIndex: 0)
        case ID.openFolder:
            return makeButton(id, symbol: "folder", title: L10n.string("Open Containing Folder"),
                              action: #selector(openFolder))
        case ID.source:
            return makeButton(id, symbol: "chevron.left.forwardslash.chevron.right", title: L10n.string("Source"),
                              action: #selector(toggleSource))
        case ID.view:
            let reading = controller.document.reading
            return makeButton(id, symbol: reading ? "pencil" : "book",
                              title: L10n.string(reading ? "Switch to Editing" : "Switch to Reading"),
                              action: #selector(toggleView))
        case ID.outline:
            return makeButton(id, symbol: "sidebar.right", title: L10n.string("Outline"),
                              action: #selector(toggleOutline))
        case ID.title:
            let item = NSToolbarItem(itemIdentifier: id)
            item.label = ""
            item.view = titleHost
            item.isBordered = false
            let width = titleHost.widthAnchor.constraint(equalToConstant: titleLayout.width)
            let height = titleHost.heightAnchor.constraint(equalToConstant: StandaloneToolbarLayout.titleHeight)
            NSLayoutConstraint.activate([width, height])
            titleWidthConstraint = width
            items[id] = item
            return item
        default:
            return nil
        }
    }

    @objc private func openFolder() {
        guard let controller, !controller.preparingClose, !controller.closing else { return }
        Task { await controller.openContainingFolder() }
    }

    @objc private func toggleSource() { controller?.toggleSourceMode() }
    @objc private func toggleView() { controller?.toggleView() }
    @objc private func toggleOutline() { controller?.toggleOutline() }
}
