import AppKit
import SwiftUI

@MainActor
final class VaultWindowController: NSWindowController, NSWindowDelegate {
    private weak var application: ApplicationWorkspace?
    let record: WindowRecord
    let splitController: VaultSplitViewController
    let quickOpen: NSHostingView<AnyView>
    let edgeDropZones: NSHostingView<AnyView>
    private var showingError = false
    private lazy var bridge = ObservationBridge(read: { [weak self] in
        guard let self else { return }
        _ = record.workspace.title
        _ = record.workspace.error
        _ = record.workspace.quickOpenVisible
        _ = record.layout.dragging
    }, sync: { [weak self] in self?.refreshWindow() })

    init(application: ApplicationWorkspace, record: WindowRecord) {
        self.application = application
        self.record = record
        splitController = VaultSplitViewController(application: application, record: record)
        quickOpen = NSHostingView(rootView: AnyView(QuickOpenOverlay().environment(record.workspace)))
        edgeDropZones = NSHostingView(rootView: AnyView(EdgeDropZones().environment(record.layout)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1320, height: 840),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        super.init(window: window)
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.titlebarAppearsTransparent = false
        window.titlebarSeparatorStyle = .none
        window.toolbarStyle = .unified
        window.titleVisibility = .hidden
        window.title = record.workspace.title
        InspectionWindowPolicy.prepareWindow(window)
        window.center()
        record.window = window
        application.restoreFrame(record)
        let frame = window.frame
        splitController.view.frame = NSRect(origin: .zero, size: frame.size)
        window.contentViewController = splitController
        splitController.toolbarController?.attach(to: window)
        window.setFrame(frame, display: false)
        updateMinimumFrameSize()
        window.delegate = self
        record.focusGuard = ToolbarFocusGuard(window: window, mode: .mainWindow)
        mount(edgeDropZones)
        mount(quickOpen)
        splitController.requestSync()
        bridge.request()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    // 浮层与内容视图同级，避免成为 NSSplitView 的额外分栏或参与窗口最小尺寸计算。
    private func mount(_ overlay: NSHostingView<AnyView>) {
        guard let content = window?.contentView, let container = content.superview else { return }
        overlay.sizingOptions = []
        overlay.isHidden = true
        overlay.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(overlay, positioned: .above, relativeTo: nil)
        NSLayoutConstraint.activate([
            overlay.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            overlay.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            overlay.topAnchor.constraint(equalTo: content.topAnchor),
            overlay.bottomAnchor.constraint(equalTo: content.bottomAnchor),
        ])
    }

    func updateMinimumFrameSize() {
        guard let window else { return }
        let target = NSSize(width: 900, height: 560)
        guard window.minSize != target else { return }
        window.minSize = target
        // 统一工具栏可能会把额外行高计入 minSize。按 AppKit 实际回读的差值校正。
        let extraHeight = window.minSize.height - target.height
        if extraHeight > 0 {
            window.minSize = NSSize(width: target.width, height: target.height - extraHeight)
        }
    }

    private func refreshWindow() {
        guard let window, record.window === window else { return }
        let workspace = record.workspace
        if window.title != workspace.title { window.title = workspace.title }
        quickOpen.isHidden = !workspace.quickOpenVisible
        edgeDropZones.isHidden = record.layout.dragging == nil || workspace.quickOpenVisible
        guard let error = workspace.error, !showingError else { return }
        showingError = true
        let alert = NSAlert()
        alert.messageText = L10n.string("Error")
        alert.informativeText = error
        alert.addButton(withTitle: L10n.string("OK"))
        alert.beginSheetModal(for: window) { [weak self] _ in
            guard let self else { return }
            showingError = false
            if workspace.error == error { workspace.error = nil }
            bridge.request()
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        application?.requestClose(record)
        return false
    }

    func windowWillClose(_ notification: Notification) {
        application?.unregister(self)
    }

    func windowDidBecomeKey(_ notification: Notification) { application?.becameActive(record) }
    func windowDidMove(_ notification: Notification) { application?.scheduleSessionSave() }
    func windowDidResize(_ notification: Notification) { application?.scheduleSessionSave() }
}
