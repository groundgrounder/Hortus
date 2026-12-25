import AppKit
import SwiftUI

@MainActor
final class StandaloneWindowController: NSWindowController, NSWindowDelegate {
    weak var application: ApplicationWorkspace?
    let documentController: StandaloneDocumentController
    let splitController: StandaloneSplitViewController
    let toolbarController: StandaloneToolbarController
    private lazy var bridge = ObservationBridge(read: { [weak self] in
        guard let self else { return }
        _ = documentController.displayFileName
        _ = documentController.shortenedParentDirectory
        _ = documentController.document.dirty
        _ = documentController.document.reading
        _ = documentController.document.sourceMode
        _ = documentController.document.isMarkdown
        _ = documentController.outlineVisible
        _ = documentController.canToggleOutline
        _ = documentController.outlineWidth
        _ = documentController.preparingClose
        _ = documentController.closing
        _ = application?.showToolbarLabels
    }, sync: { [weak self] in self?.synchronize() })

    init(application: ApplicationWorkspace, documentController: StandaloneDocumentController) {
        self.application = application
        self.documentController = documentController
        splitController = StandaloneSplitViewController(controller: documentController)
        toolbarController = StandaloneToolbarController(controller: documentController, splitController: splitController)
        let frame = NSRect(origin: .zero, size: NSSize(
            width: StandaloneToolbarLayout.defaultWindowWidth,
            height: StandaloneToolbarLayout.defaultWindowHeight
        ))
        let window = NSWindow(contentRect: frame,
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        super.init(window: window)
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.titlebarAppearsTransparent = false
        window.titlebarSeparatorStyle = .none
        window.toolbarStyle = .unified
        window.titleVisibility = .visible
        window.title = documentController.displayFileName
        window.subtitle = documentController.shortenedParentDirectory
        InspectionWindowPolicy.prepareWindow(window)
        window.center()
        let initialFrame = window.frame
        splitController.view.frame = NSRect(origin: .zero, size: frame.size)
        window.contentViewController = splitController
        toolbarController.attach(to: window)
        window.setFrame(initialFrame, display: false)
        updateMinimumFrameSize()
        window.delegate = self
        documentController.bindWindow(window)
        documentController.syncWindowProperties()
        splitController.requestSync()
        bridge.request()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    func updateMinimumFrameSize() {
        guard let window else { return }
        let target = NSSize(width: StandaloneToolbarLayout.minimumWindowWidth,
                            height: StandaloneToolbarLayout.minimumWindowHeight)
        guard window.minSize != target else { return }
        window.minSize = target
        // 统一工具栏可能会把额外行高计入 minSize。按 AppKit 实际回读的差值校正。
        let extraHeight = window.minSize.height - target.height
        if extraHeight > 0 {
            window.minSize = NSSize(width: target.width, height: target.height - extraHeight)
        }
    }

    func show() {
        guard let window else { return }
        if let application, let index = application.standaloneRecords.firstIndex(where: { $0 === documentController }), index > 0 {
            let offset = index * 24
            window.cascadeTopLeft(from: NSPoint(x: 72 + offset,
                                                y: Int(NSScreen.main?.visibleFrame.maxY ?? 900) - 40 - offset))
        }
        InspectionWindowPolicy.present(window)
        documentController.focusEditor()
    }

    func synchronize() {
        guard let window, documentController.window === window else { return }
        documentController.syncWindowProperties()
        toolbarController.synchronize()
        splitController.requestSync()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        application?.requestCloseStandalone(documentController)
        return false
    }

    func windowWillClose(_ notification: Notification) {
        application?.unregisterStandaloneWindowController(self)
    }

    func windowDidBecomeKey(_ notification: Notification) {
        application?.becameActiveStandalone(documentController)
    }

    func windowDidResize(_ notification: Notification) {
        toolbarController.synchronize()
    }
}

@MainActor
final class StandaloneSplitViewController: NSSplitViewController {
    private static let minimumDetailWidth: CGFloat = 240
    let controller: StandaloneDocumentController
    private let detailHost: NSHostingController<StandaloneEditorPane>
    private let outlineHost: NSHostingController<StandaloneOutlinePane>
    private var applyingState = false
    private var activeDragDividerIndex: Int?
    private struct Placement: Equatable { let width, outline: CGFloat }
    private var placement: Placement?
    var hostingSizingOptions: [NSHostingSizingOptions] { [detailHost.sizingOptions, outlineHost.sizingOptions] }
    var isUserDraggingDivider: Bool { activeDragDividerIndex != nil }
    var requiredMinWidth: CGFloat {
        Self.minimumDetailWidth + (controller.outlineVisible && controller.canToggleOutline
            ? StandaloneToolbarLayout.minOutlineWidth + splitView.dividerThickness : 0)
    }
    private lazy var bridge = ObservationBridge(read: { [weak self] in
        guard let self else { return }
        _ = controller.outlineVisible
        _ = controller.outlineWidth
        _ = controller.canToggleOutline
    }, sync: { [weak self] in self?.applyState() })

    init(controller: StandaloneDocumentController) {
        self.controller = controller
        detailHost = NSHostingController(rootView: StandaloneEditorPane(controller: controller))
        outlineHost = NSHostingController(rootView: StandaloneOutlinePane(controller: controller))
        detailHost.sizingOptions = []
        outlineHost.sizingOptions = []
        super.init(nibName: nil, bundle: nil)
        let nativeSplit = HortusSplitView()
        splitView = nativeSplit
        nativeSplit.onDividerDragStateChanged = { [weak self] dragging, index in
            self?.dividerChanged(dragging, index: index)
        }
        let detail = NSSplitViewItem(viewController: detailHost)
        detail.minimumThickness = Self.minimumDetailWidth
        detail.automaticallyAdjustsSafeAreaInsets = true
        detail.titlebarSeparatorStyle = .none
        detail.holdingPriority = .defaultLow
        let outline = NSSplitViewItem(inspectorWithViewController: outlineHost)
        outline.minimumThickness = StandaloneToolbarLayout.minOutlineWidth
        outline.maximumThickness = StandaloneToolbarLayout.maxOutlineWidth
        outline.canCollapse = true
        outline.canCollapseFromWindowResize = false
        outline.allowsFullHeightLayout = true
        outline.automaticallyAdjustsSafeAreaInsets = true
        outline.titlebarSeparatorStyle = .none
        outline.holdingPriority = .defaultLow + 10
        addSplitViewItem(detail)
        addSplitViewItem(outline)
        splitView.isVertical = true
        splitView.dividerStyle = .thin
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    func requestSync() { bridge.request() }

    override func viewDidLayout() {
        super.viewDidLayout()
        if placement?.width != splitView.bounds.width { bridge.request() }
    }

    override func splitViewDidResizeSubviews(_ notification: Notification) {
        super.splitViewDidResizeSubviews(notification)
        if !isUserDraggingDivider { bridge.request() }
    }

    override func viewDidAppear() { super.viewDidAppear(); bridge.request() }

    private func dividerChanged(_ dragging: Bool, index: Int?) {
        if dragging {
            guard !applyingState, isViewLoaded, view.window != nil, splitView.bounds.width >= requiredMinWidth else { return }
            activeDragDividerIndex = index
            return
        }
        guard activeDragDividerIndex != nil else { return }
        activeDragDividerIndex = nil
        defer { placement = nil; bridge.request() }
        if splitViewItems[1].isCollapsed {
            controller.outlineVisible = false
        } else if splitView.arrangedSubviews.count == 2 {
            controller.outlineWidth = min(StandaloneToolbarLayout.maxOutlineWidth,
                max(StandaloneToolbarLayout.minOutlineWidth, splitView.arrangedSubviews[1].frame.width))
        }
    }

    override func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat,
                            ofSubviewAt dividerIndex: Int) -> CGFloat {
        let width = splitView.bounds.width
        guard width >= requiredMinWidth else { return proposedPosition }
        let divider = splitView.dividerThickness
        let proposedOutline = width - proposedPosition - divider
        if isUserDraggingDivider, proposedOutline < SidebarResizePolicy.collapseThreshold { return width }
        let maximum = min(StandaloneToolbarLayout.maxOutlineWidth,
                          max(StandaloneToolbarLayout.minOutlineWidth, width - Self.minimumDetailWidth - divider))
        return width - min(max(proposedOutline, StandaloneToolbarLayout.minOutlineWidth), maximum) - divider
    }

    private func applyState() {
        guard !applyingState, !isUserDraggingDivider, isViewLoaded, view.window != nil, splitViewItems.count == 2 else { return }
        guard splitView.bounds.width >= requiredMinWidth else { placement = nil; return }
        let width = splitView.bounds.width
        let divider = splitView.dividerThickness
        let collapsed = !controller.outlineVisible || !controller.canToggleOutline
        let maximum = min(StandaloneToolbarLayout.maxOutlineWidth,
                          max(StandaloneToolbarLayout.minOutlineWidth, floor(width - Self.minimumDetailWidth - divider)))
        let target = min(max(controller.outlineWidth, StandaloneToolbarLayout.minOutlineWidth), maximum)
        let changed = splitViewItems[1].isCollapsed != collapsed
        let current = splitView.arrangedSubviews.count == 2 ? splitView.arrangedSubviews[1].frame.width : 0
        guard placement != Placement(width: width, outline: collapsed ? 0 : target) || changed else { return }
        applyingState = true
        defer { applyingState = false }
        placement = Placement(width: width, outline: collapsed ? 0 : target)
        if changed { splitViewItems[1].isCollapsed = collapsed }
        if !collapsed && (changed || abs(current - target) > 0.5) {
            splitView.setPosition(width - target - divider, ofDividerAt: 0)
        }
    }
}
