import AppKit
import HortusCore
import SwiftUI

/// 轻量窗窄宽居中标题宽度计算纯函数（620 pt 最小窗宽下与左右顶栏按钮零重叠裁切）。
enum StandaloneToolbarLayout {
    nonisolated static let minimumWindowWidth: CGFloat = 620
    nonisolated static let minimumWindowHeight: CGFloat = 440
    nonisolated static let defaultWindowWidth: CGFloat = 920
    nonisolated static let defaultWindowHeight: CGFloat = 760
    nonisolated static let minOutlineWidth: CGFloat = 180
    nonisolated static let maxOutlineWidth: CGFloat = 380

    /// 预留左侧交通灯 + 文件夹按钮与右侧最多 3 枚工具按钮的对称安全区。
    nonisolated static func maxTitleWidth(for windowWidth: CGFloat) -> CGFloat {
        max(120, min(420, windowWidth - 360))
    }
}

/// 独立轻量单文件窗口根视图。
struct StandaloneWindowRoot: View {
    let application: ApplicationWorkspace
    let controller: StandaloneDocumentController

    var body: some View {
        StandaloneWindowView(controller: controller)
            .frame(
                minWidth: StandaloneToolbarLayout.minimumWindowWidth,
                minHeight: StandaloneToolbarLayout.minimumWindowHeight
            )
            .background(StandaloneWindowRegistration(application: application, controller: controller))
            .onChange(of: controller.document.dirty) { _, _ in
                controller.syncWindowProperties()
            }
            .onChange(of: controller.canonicalPath) { _, _ in
                controller.syncWindowProperties()
            }
    }
}

/// macOS 27 极简单行顶栏 + 可选贴边半透明单文大纲抽屉的轻量单文件编辑界面。
struct StandaloneWindowView: View {
    @Bindable var controller: StandaloneDocumentController
    @State private var windowWidth: CGFloat = StandaloneToolbarLayout.defaultWindowWidth

    var body: some View {
        StandaloneNativeSplitView(controller: controller)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .ignoresSafeArea()
            .toolbar { toolbarItems }
            .toolbar(removing: .title)
            .windowToolbarFullScreenVisibility(.onHover)
            .navigationTitle(controller.displayFileName)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowWidth = $0 }
            .onChange(of: controller.document.reading) { _, _ in
                controller.application?.syncAllWindowToolbars()
            }
    }

    @ToolbarContentBuilder private var toolbarItems: some ToolbarContent {
        ToolbarItem(id: "standalone-open-folder") {
            ToolbarControlButton(
                systemImage: "folder",
                accessibilityLabel: L10n.string("Open Containing Folder"),
                help: L10n.string("Open Containing Folder"),
                accessibilityID: "standalone-open-folder"
            ) {
                Task { await controller.openContainingFolder() }
            }
            .disabled(controller.preparingClose || controller.closing)
        }

        if controller.document.isMarkdown {
            ToolbarSpacer(.fixed)
            ToolbarItem(id: "standalone-source-mode") {
                ToolbarControlButton(
                    systemImage: "chevron.left.forwardslash.chevron.right",
                    accessibilityLabel: L10n.string("Source Mode"),
                    toolbarLabel: L10n.string("Source"),
                    help: L10n.string("Source Mode ⌘/"),
                    accessibilityID: "standalone-source-mode",
                    active: controller.document.sourceMode
                ) {
                    controller.toggleSourceMode()
                }
            }
        }

        ToolbarSpacer(.flexible)

        ToolbarItem(id: "standalone-title") {
            StandaloneToolbarTitleView(
                fileName: controller.displayFileName,
                parentDirectory: controller.shortenedParentDirectory,
                dirty: controller.document.dirty,
                maxWidth: StandaloneToolbarLayout.maxTitleWidth(for: windowWidth)
            )
            .help(controller.displayPath)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("standalone-title")
        }
        .sharedBackgroundVisibility(.hidden)

        ToolbarSpacer(.flexible)

        ToolbarItem(id: "standalone-toggle-view") {
            let reading = controller.document.reading
            ToolbarControlButton(
                systemImage: reading ? "pencil" : "book",
                accessibilityLabel: reading ? L10n.string("Switch to Editing") : L10n.string("Switch to Reading"),
                toolbarLabel: reading ? L10n.string("Editing") : L10n.string("Reading"),
                help: reading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E"),
                accessibilityID: "standalone-toggle-view"
            ) {
                controller.toggleView()
            }
        }

        if controller.canToggleOutline {
            ToolbarSpacer(.fixed)
            ToolbarItem(id: "standalone-toggle-outline") {
                ToolbarControlButton(
                    systemImage: "sidebar.right",
                    accessibilityLabel: L10n.string("Outline"),
                    help: L10n.string("Outline ⌥⌘I"),
                    accessibilityID: "standalone-toggle-outline",
                    active: controller.outlineVisible
                ) {
                    withAnimation(.snappy) { controller.toggleOutline() }
                }
            }
        }
    }
}

/// 单文件轻量窗居中标题：随窗口活跃/失焦状态与相邻原生按钮同步柔和变暗。
struct StandaloneToolbarTitleView: View {
    let fileName: String
    let parentDirectory: String
    let dirty: Bool
    let maxWidth: CGFloat

    var body: some View {
        StandaloneToolbarTitleContent(
            fileName: fileName,
            parentDirectory: parentDirectory,
            dirty: dirty,
            maxWidth: maxWidth
        )
        .modifier(ToolbarWindowActivityObserverModifier())
    }
}

private struct StandaloneToolbarTitleContent: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.sidebarContrastOverride) private var contrastOverride
    @Environment(\.toolbarWindowActive) private var windowActive
    let fileName: String
    let parentDirectory: String
    let dirty: Bool
    let maxWidth: CGFloat

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased || contrastOverride
        let opacity = ChromePalette.toolbarTextOpacity(
            windowActive: windowActive,
            dark: dark,
            increasedContrast: increased
        )
        VStack(spacing: 1) {
            HStack(spacing: 5) {
                Text(verbatim: fileName)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(.primary)
                    .opacity(opacity)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .background(ContentFrameProbe(name: "standalone-title-main"))
                if dirty {
                    Circle()
                        .fill(Color.secondary.opacity(0.65 * opacity))
                        .frame(width: 6, height: 6)
                        .background(ContentFrameProbe(name: "standalone-title-dirty-dot"))
                        .accessibilityHidden(true)
                }
            }
            Text(verbatim: parentDirectory)
                .font(.system(size: 11, weight: .regular))
                .foregroundStyle(.secondary)
                .opacity(opacity)
                .lineLimit(1)
                .truncationMode(.middle)
                .background(ContentFrameProbe(name: "standalone-title-subtitle"))
        }
        .frame(maxWidth: maxWidth)
    }
}

@MainActor
struct StandaloneEditorPane: View {
    @Bindable var controller: StandaloneDocumentController

    var body: some View {
        let document = controller.document
        let path = controller.displayPath
        let imageRoot = controller.parentDir
        let hasNotice = document.issue != .none || document.readOnlyReason != nil
        VStack(spacing: 0) {
            if hasNotice {
                DocumentNotice(
                    document: document,
                    closeLabel: L10n.string("Close Window"),
                    onCloseMissing: { controller.requestClose() }
                )
            }
            ZStack {
                if EditorSurfacePolicy.usesRenderedReadingView(
                    isReading: document.reading,
                    isMarkdown: document.isMarkdown,
                    sourceMode: document.sourceMode
                ) {
                    ReadingText(
                        document: document,
                        path: path,
                        vault: imageRoot,
                        fontSize: controller.fontSize,
                        service: controller.diagrams,
                        core: nil,
                        openSource: { start, length in
                            controller.switchToEditing(anchor: start, selectionLength: length)
                        },
                        openSourceEntry: { start, length, viewportOffset, entryTarget in
                            controller.switchToEditing(
                                anchor: start,
                                selectionLength: length,
                                viewportOffset: viewportOffset,
                                entryTarget: entryTarget
                            )
                        },
                        remember: { _, _ in },
                        onFocus: { controller.enterFocus(block: $0) },
                        refreshToken: controller.diagramRefreshToken,
                        knowledgeHandle: nil,
                        knowledgeVersion: 0,
                        openLink: { _, _ in },
                        openResolvedLink: { _, _ in },
                        showTag: { _ in },
                        bodyFont: controller.bodyFont,
                        codeFont: controller.codeFont
                    )
                    .ignoresSafeArea(edges: hasNotice ? [] : .top)
                } else {
                    NoteText(
                        text: document.text,
                        path: path,
                        vault: imageRoot,
                        fontSize: controller.fontSize,
                        service: controller.diagrams,
                        core: nil,
                        document: document,
                        sourceMode: document.sourceMode,
                        readOnlySource: EditorSurfacePolicy.usesReadOnlySource(
                            isReading: document.reading,
                            isMarkdown: document.isMarkdown,
                            sourceMode: document.sourceMode
                        ),
                        remember: { _, _ in },
                        onFocus: { controller.enterFocus(block: $0) },
                        refreshToken: controller.diagramRefreshToken,
                        knowledgeHandle: nil,
                        knowledgeVersion: 0,
                        knowledgeLocked: controller.preparingClose || controller.closing,
                        openLink: { _, _ in },
                        openResolvedLink: { _, _ in },
                        openSourceEntry: { start, length, viewportOffset, entryTarget in
                            controller.switchToEditing(
                                anchor: start,
                                selectionLength: length,
                                viewportOffset: viewportOffset,
                                entryTarget: entryTarget
                            )
                        },
                        showTag: { _ in },
                        bodyFont: controller.bodyFont,
                        codeFont: controller.codeFont
                    )
                    .ignoresSafeArea(edges: hasNotice ? [] : .top)
                }
                if let session = controller.focusSession {
                    FocusOverlay(
                        session: session,
                        core: nil,
                        fontSize: controller.fontSize,
                        revision: document.revision,
                        refreshToken: controller.diagramRefreshToken,
                        onExit: { controller.exitFocus() },
                        onJump: { controller.jumpFromFocus(range: $0) },
                        onCollapse: { _ in controller.refreshDiagramBodies() },
                        onPersist: { _, _, _ in },
                        onOpenLink: { _, _ in }
                    )
                    .id(session.id)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Color(nsColor: .textBackgroundColor).ignoresSafeArea(edges: .top))
                }
            }
            if FormatToolbarPolicy.isVisible(
                hasDocument: true,
                isReading: document.reading,
                isMarkdown: document.isMarkdown,
                inFocusMode: controller.focusSession != nil,
                isUserEnabled: controller.application?.showFormatToolbar ?? true
            ) {
                FormatToolbarView(
                    state: document.formatToolbarState,
                    isExternalLocked: controller.preparingClose || controller.closing
                ) { action in
                    _ = document.mountedTextView?.applyFormatAction(action)
                }
            }
            if let message = controller.noticeMessage {
                Text(message)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.bar)
                    .accessibilityIdentifier("standalone-notice")
            }
        }
        .background(Color(nsColor: .textBackgroundColor))
    }
}

@MainActor
struct StandaloneOutlinePane: View {
    @Bindable var controller: StandaloneDocumentController

    var body: some View {
        OutlineHeadingList(document: controller.document) { heading in
            controller.revealHeading(heading)
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            HStack {
                Text(L10n.string("Outline"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.top, 4)
            .padding(.bottom, 4)
        }
        .accessibilityIdentifier("standalone-outline-drawer")
    }
}

@MainActor
struct StandaloneNativeSplitView: NSViewControllerRepresentable {
    let controller: StandaloneDocumentController

    func makeNSViewController(context: Context) -> Host {
        Host(controller: controller)
    }

    func updateNSViewController(_ nsViewController: Host, context: Context) {
        nsViewController.sync(controller: controller)
    }

    func sizeThatFits(
        _ proposal: ProposedViewSize,
        nsViewController: Host,
        context: Context
    ) -> CGSize? {
        guard let width = proposal.width, width.isFinite,
              let height = proposal.height, height.isFinite else { return nil }
        return CGSize(width: max(0, width), height: max(0, height))
    }

    @MainActor
    final class Host: NSSplitViewController {
        private static let minimumDetailWidth: CGFloat = 240

        private let detailHost: NSHostingController<StandaloneEditorPane>
        private let outlineHost: NSHostingController<StandaloneOutlinePane>
        private weak var controller: StandaloneDocumentController?
        private(set) var isUserDraggingDivider = false
        private struct Placement: Equatable {
            let totalWidth, outline: CGFloat
        }
        private var placement: Placement?
        var requiredMinWidth: CGFloat {
            Self.minimumDetailWidth + (controller?.outlineVisible == true && controller?.canToggleOutline == true
                ? StandaloneToolbarLayout.minOutlineWidth + splitView.dividerThickness : 0)
        }
        private lazy var bridge = ObservationBridge(read: { [weak self] in
            _ = self?.controller?.outlineVisible
            _ = self?.controller?.outlineWidth
            _ = self?.controller?.canToggleOutline
        }, sync: { [weak self] in
            guard let self, isViewLoaded, view.window != nil else { return }
            configureWindowIfNeeded()
            applyState()
        })

        var hostingSizingOptions: [NSHostingSizingOptions] {
            [detailHost.sizingOptions, outlineHost.sizingOptions]
        }

        init(controller: StandaloneDocumentController) {
            detailHost = NSHostingController(rootView: StandaloneEditorPane(controller: controller))
            outlineHost = NSHostingController(rootView: StandaloneOutlinePane(controller: controller))
            detailHost.sizingOptions = []
            outlineHost.sizingOptions = []
            self.controller = controller
            super.init(nibName: nil, bundle: nil)
            let nativeSplit = HortusSplitView()
            splitView = nativeSplit
            nativeSplit.onDividerDragStateChanged = { [weak self] dragging, _ in
                self?.dividerChanged(dragging)
            }
            let detailItem = NSSplitViewItem(viewController: detailHost)
            detailItem.minimumThickness = Self.minimumDetailWidth
            detailItem.automaticallyAdjustsSafeAreaInsets = true
            detailItem.titlebarSeparatorStyle = .none
            detailItem.holdingPriority = .defaultLow

            let inspector = NSSplitViewItem(inspectorWithViewController: outlineHost)
            inspector.minimumThickness = StandaloneToolbarLayout.minOutlineWidth
            inspector.maximumThickness = StandaloneToolbarLayout.maxOutlineWidth
            inspector.canCollapse = true
            inspector.canCollapseFromWindowResize = false
            inspector.allowsFullHeightLayout = true
            inspector.automaticallyAdjustsSafeAreaInsets = true
            inspector.titlebarSeparatorStyle = .none
            inspector.holdingPriority = .defaultLow + 10

            addSplitViewItem(detailItem)
            addSplitViewItem(inspector)
            splitView.isVertical = true
            splitView.dividerStyle = .thin
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

        func sync(controller: StandaloneDocumentController) {
            self.controller = controller
            bridge.request()
        }

        override func viewDidLayout() {
            super.viewDidLayout()
            if placement?.totalWidth != splitView.bounds.width { bridge.request() }
        }

        override func viewDidAppear() {
            super.viewDidAppear()
            bridge.request()
        }

        private func dividerChanged(_ dragging: Bool) {
            if dragging {
                isUserDraggingDivider = splitView.bounds.width >= requiredMinWidth && view.window != nil
                return
            }
            guard isUserDraggingDivider, let controller else { return }
            isUserDraggingDivider = false
            placement = nil
            if splitViewItems[1].isCollapsed {
                controller.outlineVisible = false
            } else if splitView.arrangedSubviews.count == 2 {
                controller.outlineWidth = min(StandaloneToolbarLayout.maxOutlineWidth,
                                              max(StandaloneToolbarLayout.minOutlineWidth,
                                                  splitView.arrangedSubviews[1].frame.width))
            }
            bridge.request()
        }

        private func configureWindowIfNeeded() {
            guard let window = view.window else { return }
            if window.titlebarAppearsTransparent {
                window.titlebarAppearsTransparent = false
            }
            if window.titlebarSeparatorStyle != .none {
                window.titlebarSeparatorStyle = .none
            }
        }

        override func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat,
                                ofSubviewAt dividerIndex: Int) -> CGFloat {
            let totalWidth = splitView.bounds.width
            guard totalWidth >= requiredMinWidth else { return proposedPosition }
            let divider = splitView.dividerThickness
            let proposedOutline = totalWidth - proposedPosition - divider
            if isUserDraggingDivider,
               proposedOutline < SidebarResizePolicy.collapseThreshold {
                return totalWidth
            }
            let maxOutline = min(
                StandaloneToolbarLayout.maxOutlineWidth,
                max(StandaloneToolbarLayout.minOutlineWidth, totalWidth - Self.minimumDetailWidth - divider)
            )
            let clamped = min(max(proposedOutline, StandaloneToolbarLayout.minOutlineWidth), maxOutline)
            return totalWidth - clamped - divider
        }

        private func applyState() {
            guard !isUserDraggingDivider, let controller, splitViewItems.count == 2 else { return }
            guard splitView.bounds.width >= requiredMinWidth else { placement = nil; return }
            let totalWidth = splitView.bounds.width
            let divider = splitView.dividerThickness
            let wantCollapsed = !controller.outlineVisible || !controller.canToggleOutline
            let maxOutline = min(
                StandaloneToolbarLayout.maxOutlineWidth,
                max(StandaloneToolbarLayout.minOutlineWidth, floor(totalWidth - Self.minimumDetailWidth - divider))
            )
            let targetWidth = min(
                max(controller.outlineWidth, StandaloneToolbarLayout.minOutlineWidth),
                maxOutline
            )
            let collapseChanged = splitViewItems[1].isCollapsed != wantCollapsed
            let views = splitView.arrangedSubviews
            let currentWidth = views.count == 2 ? views[1].frame.width : 0
            let widthDelta = !wantCollapsed && abs(currentWidth - targetWidth) > 0.5
            let next = Placement(totalWidth: totalWidth, outline: wantCollapsed ? 0 : targetWidth)
            guard next != placement || collapseChanged else { return }
            placement = next
            if splitViewItems[1].isCollapsed != wantCollapsed {
                splitViewItems[1].isCollapsed = wantCollapsed
            }
            if !wantCollapsed && (collapseChanged || widthDelta) {
                splitView.setPosition(
                    totalWidth - targetWidth - divider,
                    ofDividerAt: 0
                )
            }
        }
    }
}
