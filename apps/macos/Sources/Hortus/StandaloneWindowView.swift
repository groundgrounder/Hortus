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
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var windowWidth: CGFloat = StandaloneToolbarLayout.defaultWindowWidth

    private var showsOutlineDrawer: Bool {
        controller.outlineVisible && controller.canToggleOutline
    }

    private var trailingInset: CGFloat {
        showsOutlineDrawer ? controller.outlineWidth : 0
    }

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        ZStack {
            editorBackdrop
            editorColumn
                .padding(.trailing, trailingInset)
            HStack(alignment: .top, spacing: 0) {
                Spacer(minLength: 0)
                if showsOutlineDrawer {
                    standaloneOutlineDrawer(dark: dark, increasedContrast: increased)
                        .frame(width: controller.outlineWidth)
                        .background {
                            EdgeSidebarBackdrop(region: .right, dark: dark, increasedContrast: increased)
                                .ignoresSafeArea(edges: .top)
                        }
                        .overlay(alignment: .leading) {
                            StandaloneOutlineResizeHandle(controller: controller)
                                .offset(x: -4)
                        }
                        .zIndex(2)
                }
            }
        }
        .toolbar { toolbarItems }
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .windowToolbarFullScreenVisibility(.onHover)
        .navigationTitle(controller.displayFileName)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowWidth = $0 }
        .onChange(of: controller.document.reading) { _, _ in
            controller.application?.syncAllWindowToolbars()
        }
    }

    /// 仅覆盖正文列（含顶栏后方）的不透明正文底色，保留右侧贴边大纲的 `.behindWindow` 透底材质。
    private var editorBackdrop: some View {
        Color(nsColor: .textBackgroundColor)
            .padding(.trailing, trailingInset)
            .ignoresSafeArea(edges: .top)
            .allowsHitTesting(false)
    }

    private var editorColumn: some View {
        let document = controller.document
        let path = controller.displayPath
        let imageRoot = controller.parentDir
        let hasNotice = document.issue != .none || document.readOnlyReason != nil
        return VStack(spacing: 0) {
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
                if !hasNotice && controller.focusSession == nil {
                    VStack(spacing: 0) {
                        SoftScrollEdgeTopOverlay(surfaceColor: Color(nsColor: .textBackgroundColor))
                        Spacer(minLength: 0)
                    }
                    .allowsHitTesting(false)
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
    }

    private func standaloneOutlineDrawer(dark: Bool, increasedContrast: Bool) -> some View {
        let _ = (dark, increasedContrast)
        return OutlineHeadingList(document: controller.document) { heading in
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

    @ToolbarContentBuilder private var toolbarItems: some ToolbarContent {
        ToolbarItem(id: "standalone-open-folder", placement: .navigation) {
            Button {
                Task { await controller.openContainingFolder() }
            } label: {
                Label(L10n.string("Open Containing Folder"), systemImage: "folder")
            }
            .help(L10n.string("Open Containing Folder"))
            .accessibilityIdentifier("standalone-open-folder")
            .disabled(controller.preparingClose || controller.closing)
        }

        if controller.document.isMarkdown {
            ToolbarItem(id: "standalone-source-mode", placement: .navigation) {
                Toggle(isOn: Binding(
                    get: { controller.document.sourceMode },
                    set: { next in
                        if next != controller.document.sourceMode {
                            controller.toggleSourceMode()
                        }
                    }
                )) {
                    Label(L10n.string("Source"), systemImage: "chevron.left.forwardslash.chevron.right")
                }
                .toggleStyle(.button)
                .tint(controller.document.sourceMode ? .accentColor : nil)
                .help(L10n.string("Source Mode ⌘/"))
                .accessibilityLabel(L10n.string("Source Mode"))
                .accessibilityIdentifier("standalone-source-mode")
            }
        }

        ToolbarItem(id: "standalone-title", placement: .principal) {
            VStack(spacing: 1) {
                HStack(spacing: 5) {
                    Text(verbatim: controller.displayFileName)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if controller.document.dirty {
                        Circle()
                            .fill(Color.secondary.opacity(0.65))
                            .frame(width: 6, height: 6)
                            .accessibilityHidden(true)
                    }
                }
                Text(verbatim: controller.shortenedParentDirectory)
                    .font(.system(size: 11, weight: .regular))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .frame(maxWidth: StandaloneToolbarLayout.maxTitleWidth(for: windowWidth))
            .help(controller.displayPath)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("standalone-title")
        }
        .sharedBackgroundVisibility(.hidden)

        ToolbarItem(id: "standalone-toggle-view", placement: .primaryAction) {
            let reading = controller.document.reading
            Button {
                controller.toggleView()
            } label: {
                Label(
                    reading ? L10n.string("Editing") : L10n.string("Reading"),
                    systemImage: reading ? "pencil" : "book"
                )
            }
            .help(reading ? L10n.string("Switch to Editing ⌘E") : L10n.string("Switch to Reading ⌘E"))
            .accessibilityLabel(reading ? L10n.string("Switch to Editing") : L10n.string("Switch to Reading"))
            .accessibilityIdentifier("standalone-toggle-view")
        }

        if controller.canToggleOutline {
            ToolbarItem(id: "standalone-toggle-outline", placement: .primaryAction) {
                Button {
                    withAnimation(.snappy) { controller.toggleOutline() }
                } label: {
                    Label(L10n.string("Outline"), systemImage: "sidebar.right")
                }
                .help(L10n.string("Outline ⌥⌘I"))
                .accessibilityIdentifier("standalone-toggle-outline")
            }
        }
    }
}

private struct StandaloneOutlineResizeHandle: View {
    let controller: StandaloneDocumentController
    @State private var start: CGFloat?
    @State private var hovering = false
    @State private var approachingCollapse = false
    @State private var collapsedInGesture = false

    var body: some View {
        ZStack {
            Rectangle().fill(.clear)
            if approachingCollapse || hovering || start != nil {
                Rectangle()
                    .fill(approachingCollapse ? Color.orange.opacity(0.82) : Color.accentColor.opacity(0.65))
                    .frame(width: 2)
                    .allowsHitTesting(false)
            }
        }
        .frame(width: 8)
        .contentShape(Rectangle())
        .pointerStyle(.columnResize)
        .onHover { hovering = $0 }
        .gesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { value in
                    guard !collapsedInGesture else { return }
                    let base = start ?? controller.outlineWidth
                    start = base
                    let step = SidebarResizePolicy.apply(
                        to: controller,
                        startWidth: base,
                        signedDelta: -value.translation.width
                    )
                    switch step {
                    case let .resize(_, approaching):
                        approachingCollapse = approaching
                    case .collapse:
                        collapsedInGesture = true
                        approachingCollapse = false
                    }
                }
                .onEnded { _ in
                    start = nil
                    approachingCollapse = false
                    collapsedInGesture = false
                }
        )
        .accessibilityHidden(true)
    }
}
