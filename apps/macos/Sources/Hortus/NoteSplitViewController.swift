import AppKit
import SwiftUI

/// 单正文分栏的 SwiftUI 叶子内容：完整注入 `application`、`layout`、`workspace` 与高对比度环境。
private struct NotePaneLeafView: View {
    let paneID: UUID
    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let appearance: ShellAppearance

    var body: some View {
        EditorView(paneID: paneID)
            .background(Color(nsColor: .textBackgroundColor))
            .environment(\.sidebarContrastOverride, appearance.increasedContrast)
            .environment(application)
            .environment(layout)
            .environment(workspace)
    }
}

/// 单个正文分栏的 AppKit 宿主控制器：`sizingOptions = []`，并捕捕获空白区点击切焦。
@MainActor
final class NotePaneHostingController: NSHostingController<AnyView> {
    let paneID: UUID
    var onActivate: (() -> Void)?

    init(paneID: UUID, rootView: AnyView) {
        self.paneID = paneID
        super.init(rootView: rootView)
        sizingOptions = []
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    override func mouseDown(with event: NSEvent) {
        onActivate?()
        super.mouseDown(with: event)
    }
}

/// `VaultSplitViewController` 中间 `detailItem` 的纯 AppKit 宿主容器：
/// macOS 27 全高玻璃侧栏会覆盖 `detailItem` 左右边缘并以 `safeAreaInsets` 表达可见正文区间；
/// 本容器将 `NoteSplitViewController` 水平贴齐 `safeAreaLayoutGuide.leading/trailing`、纵向贯通顶底，
/// 使每栏水平宽度与可见正文精确对齐且原生保留顶部 `NSScrollPocket` 柔边模糊。
@MainActor
final class NoteSplitContainerViewController: NSViewController {
    let noteSplitController: NoteSplitViewController

    init(noteSplitController: NoteSplitViewController) {
        self.noteSplitController = noteSplitController
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    override func loadView() {
        let container = ContainerView()
        container.translatesAutoresizingMaskIntoConstraints = false
        view = container
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        addChild(noteSplitController)
        let split = noteSplitController.view
        split.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(split)
        NSLayoutConstraint.activate([
            split.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            split.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            split.topAnchor.constraint(equalTo: view.topAnchor),
            split.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    private final class ContainerView: NSView {
        override init(frame frameRect: NSRect) {
            super.init(frame: frameRect)
            wantsLayer = true
            updateBackground()
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        override func viewDidChangeEffectiveAppearance() {
            super.viewDidChangeEffectiveAppearance()
            updateBackground()
        }

        private func updateBackground() {
            effectiveAppearance.performAsCurrentDrawingAppearance {
                layer?.backgroundColor = NSColor.textBackgroundColor.cgColor
            }
        }
    }
}

/// 原生 AppKit 水平正文分栏控制器：
/// - 直接挂载于 `VaultSplitViewController` 的中间 `detailItem`，保持纯 AppKit 单一所有权；
/// - 使用 `HortusSplitView` 显式追踪分栏缝拖拽并缓存 `activeDragDividerIndex` 写回栏宽比例；
/// - 严守零布局重入：绝不在 `viewDidLayout()` / `splitViewDidResizeSubviews(_:)` 内同步调用 `setPosition`。
@MainActor
final class NoteSplitViewController: NSSplitViewController {
    struct PaneGeometry: Equatable, Sendable {
        let paneID: UUID
        let frameInWindow: NSRect
    }

    private struct PaneEntry {
        let paneID: UUID
        let host: NotePaneHostingController
        let item: NSSplitViewItem
    }

    private struct PlacementSignature: Equatable {
        let width: CGFloat
        let paneIDs: [UUID]
        let ratios: [CGFloat]
    }

    let application: ApplicationWorkspace
    let layout: Layout
    let workspace: Workspace
    let appearance: ShellAppearance

    var onPaneFramesChanged: (() -> Void)?
    var onPaneCountChanged: (() -> Void)?

    private var entries: [PaneEntry] = []
    private var applyingState = false
    private var activeDragDividerIndex: Int?
    private var lastAppliedPlacement: PlacementSignature?
    private var framesNotifyScheduled = false

    var isUserDraggingDivider: Bool { activeDragDividerIndex != nil }
    var paneCount: Int { max(1, entries.count) }
    var hostingSizingOptions: [NSHostingSizingOptions] { entries.map(\.host.sizingOptions) }
    var liveAvailableWidth: CGFloat {
        guard isViewLoaded, splitView.bounds.width > 0 else { return 0 }
        return splitView.bounds.width
    }

    private lazy var bridge = ObservationBridge(read: { [weak self] in
        guard let self else { return }
        _ = workspace.panes
        _ = workspace.focusedPaneID
    }, sync: { [weak self] in
        guard let self, isViewLoaded else { return }
        applyPaneState()
    })

    init(
        application: ApplicationWorkspace,
        layout: Layout,
        workspace: Workspace,
        appearance: ShellAppearance
    ) {
        self.application = application
        self.layout = layout
        self.workspace = workspace
        self.appearance = appearance
        super.init(nibName: nil, bundle: nil)

        let nativeSplit = HortusSplitView()
        splitView = nativeSplit
        splitView.isVertical = true
        splitView.dividerStyle = .thin
        nativeSplit.onDividerDragStateChanged = { [weak self] dragging, index in
            self?.dividerChanged(dragging: dragging, index: index)
        }
        workspace.liveAvailableSplitWidth = { [weak self] in
            self?.liveAvailableWidth ?? 0
        }

        for pane in workspace.panes {
            let entry = makeEntry(for: pane.id)
            entries.append(entry)
            addSplitViewItem(entry.item)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    func requestSync() { bridge.request() }

    func paneGeometriesInWindow() -> [PaneGeometry] {
        guard isViewLoaded, view.window != nil,
              splitView.arrangedSubviews.count == entries.count else { return [] }
        return zip(entries, splitView.arrangedSubviews).map { entry, subview in
            let rect = subview.convert(subview.bounds, to: nil)
            return PaneGeometry(paneID: entry.paneID, frameInWindow: rect)
        }
    }

    private func makeEntry(for paneID: UUID) -> PaneEntry {
        let leaf = NotePaneLeafView(
            paneID: paneID,
            application: application,
            layout: layout,
            workspace: workspace,
            appearance: appearance
        )
        let host = NotePaneHostingController(paneID: paneID, rootView: AnyView(leaf))
        host.onActivate = { [weak workspace] in
            workspace?.focusPane(paneID)
        }
        let item = NSSplitViewItem(viewController: host)
        // 不设死 260 pt Auto Layout 硬下限以免极端缩窗强行弹大窗口；260 pt 边界由拖拽约束与异步比例分配守护。
        item.minimumThickness = 0
        item.canCollapse = false
        item.canCollapseFromWindowResize = false
        item.allowsFullHeightLayout = true
        item.automaticallyAdjustsSafeAreaInsets = true
        item.titlebarSeparatorStyle = .none
        item.holdingPriority = .defaultLow
        return PaneEntry(paneID: paneID, host: host, item: item)
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        requestSync()
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        if let last = lastAppliedPlacement {
            if abs(last.width - splitView.bounds.width) > 0.5 {
                requestSync()
            }
        } else if splitView.bounds.width > 1 {
            requestSync()
        }
        scheduleNotifyPaneFramesChanged()
    }

    override func splitViewDidResizeSubviews(_ notification: Notification) {
        super.splitViewDidResizeSubviews(notification)
        scheduleNotifyPaneFramesChanged()
    }

    override func splitView(
        _ splitView: NSSplitView,
        constrainSplitPosition proposedPosition: CGFloat,
        ofSubviewAt dividerIndex: Int
    ) -> CGFloat {
        // 程序化重排期间（含新插入分栏尚未首轮布局时）直接放行目标位置，避免零宽子视图把位置误夹为 0。
        guard !applyingState else { return proposedPosition }
        let widths = splitView.arrangedSubviews.map(\.frame.width)
        return NoteSplitPolicy.clampedSplitPosition(
            proposed: proposedPosition,
            dividerIndex: dividerIndex,
            currentWidths: widths,
            dividerThickness: splitView.dividerThickness
        )
    }

    private func dividerChanged(dragging: Bool, index: Int?) {
        if dragging {
            guard !applyingState, isViewLoaded, view.window != nil,
                  entries.count > 1,
                  splitView.arrangedSubviews.count == entries.count else { return }
            activeDragDividerIndex = index
            return
        }
        guard activeDragDividerIndex != nil else { return }
        activeDragDividerIndex = nil
        captureRatiosFromSplitView()
        lastAppliedPlacement = nil
        scheduleNotifyPaneFramesChanged()
        requestSync()
    }

    private func captureRatiosFromSplitView() {
        guard entries.count > 1, splitView.arrangedSubviews.count == entries.count else { return }
        let widths = splitView.arrangedSubviews.map { max(1, $0.frame.width) }
        let total = widths.reduce(0, +)
        guard total > 0 else { return }
        let ratios = widths.map { $0 / total }
        workspace.updatePaneRatios(ratios)
    }

    private func scheduleNotifyPaneFramesChanged() {
        guard !framesNotifyScheduled else { return }
        framesNotifyScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.framesNotifyScheduled = false
            self.onPaneFramesChanged?()
        }
    }

    private func applyPaneState() {
        guard !applyingState, !isUserDraggingDivider, isViewLoaded else { return }

        let desiredPanes = workspace.panes
        let desiredIDs = desiredPanes.map(\.id)
        let oldCount = entries.count
        var membershipChanged = false

        if entries.map(\.paneID) != desiredIDs {
            membershipChanged = true
            applyingState = true
            let existingByID = Dictionary(uniqueKeysWithValues: entries.map { ($0.paneID, $0) })
            let desiredSet = Set(desiredIDs)
            for entry in entries where !desiredSet.contains(entry.paneID) {
                removeSplitViewItem(entry.item)
            }
            var rebuilt: [PaneEntry] = []
            rebuilt.reserveCapacity(desiredIDs.count)
            for paneID in desiredIDs {
                if let existing = existingByID[paneID] {
                    rebuilt.append(existing)
                } else {
                    rebuilt.append(makeEntry(for: paneID))
                }
            }
            for (index, entry) in rebuilt.enumerated() {
                if let currentIdx = splitViewItems.firstIndex(where: { $0 === entry.item }) {
                    if currentIdx != index {
                        removeSplitViewItem(entry.item)
                        insertSplitViewItem(entry.item, at: index)
                    }
                } else {
                    insertSplitViewItem(entry.item, at: index)
                }
            }
            entries = rebuilt
            lastAppliedPlacement = nil
            applyingState = false
        }

        if entries.count != oldCount {
            onPaneCountChanged?()
        }

        let totalWidth = splitView.bounds.width
        guard totalWidth > 1,
              splitView.arrangedSubviews.count == entries.count else {
            if membershipChanged { scheduleNotifyPaneFramesChanged() }
            return
        }

        let ratios = desiredPanes.map(\.ratio)
        let signature = PlacementSignature(width: totalWidth, paneIDs: desiredIDs, ratios: ratios)
        if entries.count <= 1 {
            lastAppliedPlacement = signature
            scheduleNotifyPaneFramesChanged()
            return
        }

        let divider = splitView.dividerThickness
        let targetWidths = NoteSplitPolicy.paneWidths(
            ratios: ratios,
            totalWidth: totalWidth,
            dividerThickness: divider
        )
        let targetPositions = NoteSplitPolicy.dividerPositions(
            widths: targetWidths,
            dividerThickness: divider
        )
        let currentWidths = splitView.arrangedSubviews.map(\.frame.width)
        let needsPositioning = membershipChanged
            || lastAppliedPlacement != signature
            || zip(currentWidths, targetWidths).contains { abs($0 - $1) > 1.0 }

        guard needsPositioning else { return }

        lastAppliedPlacement = signature
        applyingState = true
        defer { applyingState = false }

        if membershipChanged {
            splitView.adjustSubviews()
        }

        let currentPositions = NoteSplitPolicy.dividerPositions(
            widths: splitView.arrangedSubviews.map(\.frame.width),
            dividerThickness: divider
        )
        // 先向左收窄的分隔线按从左到右推，再向右扩宽的分隔线按从右到左推，防止相邻中间帧互相挤压。
        let movingLeft = targetPositions.indices.filter {
            $0 < currentPositions.count ? targetPositions[$0] < currentPositions[$0] : false
        }
        let movingRight = targetPositions.indices.filter {
            $0 < currentPositions.count ? targetPositions[$0] >= currentPositions[$0] : true
        }
        for idx in movingLeft {
            splitView.setPosition(targetPositions[idx], ofDividerAt: idx)
        }
        for idx in movingRight.reversed() {
            splitView.setPosition(targetPositions[idx], ofDividerAt: idx)
        }
        scheduleNotifyPaneFramesChanged()
    }
}
