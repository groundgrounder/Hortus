import AppKit
import HortusApple
import HortusCore
import SwiftUI

/// 透明零布局影响探针：挂接 `AgentPanelEscapeRouter` 并同步弹出状态，不接管子视图层也不截断顶栏安全区。
private final class AgentPanelEscapeAnchorView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

struct AgentPanelEscapeAnchor: NSViewRepresentable {
    let router: AgentPanelEscapeRouter
    let workspace: Workspace
    let popupPresented: Bool

    @MainActor
    final class Coordinator {
        weak var router: AgentPanelEscapeRouter?
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSView {
        let anchor = AgentPanelEscapeAnchorView(frame: .zero)
        anchor.setAccessibilityElement(false)
        context.coordinator.router = router
        router.configure(workspace: workspace, popupPresented: popupPresented)
        router.install(in: anchor)
        return anchor
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        context.coordinator.router = router
        router.configure(workspace: workspace, popupPresented: popupPresented)
        router.install(in: nsView)
    }

    static func dismantleNSView(_ nsView: NSView, coordinator: Coordinator) {
        coordinator.router?.uninstall(from: nsView)
    }
}

@MainActor
final class AgentPanelEscapeRouter: NSObject {
    private weak var workspace: Workspace?
    private weak var anchor: NSView?
    private var popupPresentedProvider: (() -> Bool)?
    private var popupPresentedFlag = false
    private var eventMonitor: Any?
    private var trackingMenus: Set<ObjectIdentifier> = []

    override init() {
        super.init()
    }

    init(workspace: Workspace, popupPresented: @escaping () -> Bool) {
        self.workspace = workspace
        self.popupPresentedProvider = popupPresented
        super.init()
    }

    func configure(workspace: Workspace, popupPresented: Bool) {
        self.workspace = workspace
        self.popupPresentedProvider = nil
        self.popupPresentedFlag = popupPresented
    }

    private var isPopupPresented: Bool {
        popupPresentedProvider?() ?? popupPresentedFlag
    }

    func install(in anchor: NSView) {
        if let current = self.anchor, current !== anchor,
           current.window != nil, anchor.window == nil {
            return
        }
        if self.anchor === anchor, eventMonitor != nil { return }
        if eventMonitor != nil { uninstall() }
        self.anchor = anchor
        eventMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            self?.route(event) == true ? nil : event
        }
        let notifications = NotificationCenter.default
        notifications.addObserver(self, selector: #selector(menuDidBeginTracking(_:)),
                                  name: NSMenu.didBeginTrackingNotification, object: nil)
        notifications.addObserver(self, selector: #selector(menuDidEndTracking(_:)),
                                  name: NSMenu.didEndTrackingNotification, object: nil)
    }

    func uninstall() {
        if let eventMonitor { NSEvent.removeMonitor(eventMonitor) }
        eventMonitor = nil
        anchor = nil
        NotificationCenter.default.removeObserver(self)
        trackingMenus.removeAll()
    }

    func uninstall(from anchor: NSView) {
        guard self.anchor === anchor else { return }
        uninstall()
    }

    @objc private func menuDidBeginTracking(_ notification: Notification) {
        if let menu = notification.object as? NSMenu { trackingMenus.insert(ObjectIdentifier(menu)) }
    }

    @objc private func menuDidEndTracking(_ notification: Notification) {
        if let menu = notification.object as? NSMenu { trackingMenus.remove(ObjectIdentifier(menu)) }
    }

    static func isEscape(_ event: NSEvent) -> Bool {
        event.keyCode == 53
            && event.modifierFlags.intersection([.shift, .control, .option, .command]).isEmpty
    }

    static func isBlockingChildWindow(_ child: NSWindow) -> Bool {
        guard child.isVisible else { return false }
        let className = NSStringFromClass(type(of: child))
        if className.contains("ToolbarFullScreen")
            || className.contains("ToolTip")
            || className.contains("TUINSWindow")
            || className.contains("TextInsertionIndicator") {
            return false
        }
        return true
    }

    private static func isExternalControl(_ view: NSView) -> Bool {
        if view is HortusTerminalView
            || view is NSSearchField
            || view is NativeSearchField
            || view is NSTextField {
            return true
        }
        if let diagramText = view as? DiagramTextView,
           !(diagramText.isEmbedded && diagramText.superview is AgentMarkdownContentView) {
            return true
        }
        if let textView = view as? NSTextView,
           textView.isFieldEditor || textView.delegate is NSTextField {
            return true
        }
        return false
    }

    private static func visibleBoundsInWindow(for view: NSView) -> CGRect? {
        // macOS 14+ views default to clipsToBounds = false, so visibleRect can extend to the
        // whole window unless intersected with the view's own bounds.
        let clipped = view.bounds.intersection(view.visibleRect)
        guard !clipped.isNull, !clipped.isEmpty else { return nil }
        let rect = view.convert(clipped, to: nil).standardized
        guard rect.width > 0, rect.height > 0 else { return nil }
        return rect
    }

    private func belongsToPanel(_ view: NSView, anchor: NSView) -> Bool {
        if view.isDescendant(of: anchor) { return true }
        guard view.window === anchor.window,
              !view.isHiddenOrHasHiddenAncestor,
              !anchor.isDescendant(of: view),
              let anchorInWindow = Self.visibleBoundsInWindow(for: anchor),
              let viewInWindow = Self.visibleBoundsInWindow(for: view) else { return false }
        return anchorInWindow.insetBy(dx: -2, dy: -2).contains(viewInWindow)
    }

    func route(_ event: NSEvent) -> Bool {
        guard Self.isEscape(event), let anchor, let window = anchor.window, event.window === window,
              let responder = window.firstResponder else { return false }
        if responder === window { return cancelIfAvailable(in: window) }
        guard let view = responder as? NSView,
              !(view is ComposerNSTextView),
              (view as? NSTextView)?.hasMarkedText() != true,
              !Self.isExternalControl(view),
              belongsToPanel(view, anchor: anchor) else { return false }
        return cancelIfAvailable(in: window)
    }

    func cancelIfAvailable(in window: NSWindow) -> Bool {
        guard let workspace, let anchor, anchor.window === window, !anchor.isHiddenOrHasHiddenAncestor,
              window.isKeyWindow, window.attachedSheet == nil, NSApp.modalWindow == nil,
              window.childWindows?.contains(where: Self.isBlockingChildWindow) != true,
              trackingMenus.isEmpty, RunLoop.current.currentMode != .eventTracking,
              !isPopupPresented, !workspace.quickOpenVisible, workspace.focusSession == nil,
              workspace.agentPanel.isPanelVisible, workspace.agentPanel.canCancelWithEscape else { return false }
        workspace.agentPanel.cancelActiveTurn()
        return true
    }
}

/// Agent 面板底部无框输入区与用户消息全细线布局策略（纯函数可单测）。
enum AgentComposerLayout {
    nonisolated static let compactPermissionThreshold: CGFloat = 300
    nonisolated static let mergedModelThoughtThreshold: CGFloat = 260
    nonisolated static let ultraNarrowThreshold: CGFloat = 210
    nonisolated static let hairlineHorizontalInset: CGFloat = 12

    nonisolated static func usesMergedModelThoughtMenu(panelWidth: CGFloat, hasThoughtLevels: Bool) -> Bool {
        hasThoughtLevels && panelWidth <= mergedModelThoughtThreshold
    }

    nonisolated static func hidesEffortInMergedTrigger(panelWidth: CGFloat) -> Bool {
        panelWidth <= ultraNarrowThreshold
    }

    nonisolated static func usesIconOnlyPermission(panelWidth: CGFloat) -> Bool {
        panelWidth <= compactPermissionThreshold
    }
}

/// 原生 macOS 27 Agent 对话面板（Apple 邮件全细线无卡片语言）：
/// - 轻量单行子顶栏（扁平配置档下拉 + 按需状态胶囊 + 3 枚图标钮 + M28 原生磨砂柔边穿透）；
/// - 对话流内已发送用户消息改用上下两条左右内缩 12 pt 的 0.5 pt 细分隔线（零气泡卡片与阴影），助手元信息与操作钮提亮至 `.secondary`；
/// - 底部贴底无框输入区与对话流上下衔接（绝不穿透输入区背面透字漏边），顶部单条左右内缩 12 pt 细线分隔，零液态玻璃与外框，`≤ 260 pt` 有思考档位时合并模型与思考为单枚紧凑菜单。
struct AgentPanelView: View {
    private struct ScrollAnchorMetrics: Equatable {
        let nearBottom: Bool
        let contentHeight: CGFloat
        let contentOffsetY: CGFloat
    }

    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Bindable var model: AgentPanelModel

    private let externalHistoryPresented: Binding<Bool>?
    private let isTopGroup: Bool
    @State private var localHistoryPresented = false
    @State private var escapeRouter = AgentPanelEscapeRouter()
    @State private var composerFocused = false
    @State private var composerHasMarkedText = false
    @State private var composerHeight: CGFloat = 38
    @State private var stickToBottom = true
    @State private var lastHandledForceScrollRequest = 0
    @State private var leftBottomDuringForceScroll = false
    @State private var panelWidth: CGFloat = 368
    @State private var modelButtonHovered = false
    @State private var thoughtButtonHovered = false
    @State private var mergedModelThoughtHovered = false
    @State private var attachButtonHovered = false
    @State private var permissionButtonHovered = false

    init(model: AgentPanelModel, historyPresented: Binding<Bool>? = nil, isTopGroup: Bool = true) {
        self.model = model
        self.externalHistoryPresented = historyPresented
        self.isTopGroup = isTopGroup
    }

    private var historyPresented: Bool {
        externalHistoryPresented?.wrappedValue ?? localHistoryPresented
    }

    private var historyPresentedBinding: Binding<Bool> {
        externalHistoryPresented ?? $localHistoryPresented
    }

    private var dark: Bool { colorScheme == .dark }
    private var increasedContrast: Bool { contrast == .increased }
    private var isCompactWidth: Bool { AgentComposerLayout.usesIconOnlyPermission(panelWidth: panelWidth) }
    private var isNarrowWidth: Bool { panelWidth <= AgentComposerLayout.mergedModelThoughtThreshold }
    private var showsComposer: Bool { workspace.root != nil && !model.structuredProfiles.isEmpty }

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                conversationArea
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(spacing: 0) {
                    headerBar
                    if model.transcriptTruncated {
                        truncationBanner
                    }
                    if let error = model.errorMessage {
                        errorBanner(error)
                    }
                }
                .background {
                    if isTopGroup {
                        // 完整保留 M28 顶栏柔边穿透：原生磨砂材质配底部柔边渐隐遮罩，
                        // 无硬分隔线、与 .sidebar 材质自然融合，且在子顶栏高度内保持充分遮挡、仅在下方 16 pt 柔边渐隐，避免滚入文字与配置档标题重叠。
                        Rectangle()
                            .fill(increasedContrast ? AnyShapeStyle(Color(nsColor: .windowBackgroundColor)) : AnyShapeStyle(.thickMaterial))
                            .padding(.bottom, -16)
                            .ignoresSafeArea(edges: .top)
                            .mask(
                                LinearGradient(
                                    stops: [
                                        .init(color: .black, location: 0.0),
                                        .init(color: .black, location: 0.84),
                                        .init(color: .clear, location: 1.0),
                                    ],
                                    startPoint: .top,
                                    endPoint: .bottom
                                )
                                .padding(.bottom, -16)
                                .ignoresSafeArea(edges: .top)
                            )
                            .allowsHitTesting(false)
                    } else {
                        ChromePalette.sidebarSurface(dark: dark, increasedContrast: increasedContrast)
                    }
                }
            }

            if showsComposer {
                composerContainer
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background {
            AgentPanelEscapeAnchor(
                router: escapeRouter,
                workspace: workspace,
                popupPresented: historyPresented
            )
            .ignoresSafeArea(edges: isTopGroup ? .top : [])
        }
        .onAppear {
            model.setPanelVisible(true)
        }
        .onDisappear {
            model.setPanelVisible(false)
        }
        .onChange(of: workspace.root) { _, _ in
            model.preConnectIfNeeded()
        }
        .onChange(of: model.selectedProfileID) { _, _ in
            model.preConnectIfNeeded()
        }
        .onChange(of: model.structuredProfiles.map(\.id)) { _, _ in
            model.preConnectIfNeeded()
        }
        .onGeometryChange(for: CGFloat.self) { proxy in
            proxy.size.width
        } action: { newWidth in
            if abs(panelWidth - newWidth) > 0.5 {
                panelWidth = newWidth
            }
        }
    }

    // MARK: - Single-Row Compact Sub-Header (No Second Hard Divider)

    private var headerBar: some View {
        HStack(spacing: 6) {
            profilePicker
            if model.phase.showsStatusIndicator {
                statusIndicator
            }
            Spacer(minLength: 4)
            HStack(spacing: 2) {
                ChromeIconButton(
                    systemImage: "square.and.pencil",
                    help: L10n.string("New Session")
                ) {
                    model.newSession()
                }
                .disabled(workspace.root == nil)

                ChromeIconButton(
                    systemImage: "clock.arrow.circlepath",
                    help: L10n.string("Session History")
                ) {
                    historyPresentedBinding.wrappedValue.toggle()
                }
                .disabled(workspace.root == nil)
                .popover(isPresented: historyPresentedBinding, arrowEdge: .bottom) {
                    historyPopover
                }

                moreActionsMenu
            }
            .layoutPriority(1)
        }
        .padding(.leading, 10)
        .padding(.trailing, 8)
        .frame(height: 38)
        .modifier(SidebarPanelHeaderMenu())
    }

    @ViewBuilder
    private var profilePicker: some View {
        if model.structuredProfiles.isEmpty {
            Text(L10n.string("Agent"))
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .padding(.leading, 4)
        } else {
            Menu {
                ForEach(model.structuredProfiles, id: \.id) { profile in
                    Button {
                        model.selectProfile(profile.id)
                    } label: {
                        HStack {
                            Text(profile.name)
                            if profile.id == model.selectedProfile?.id {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
            } label: {
                HStack(spacing: 4) {
                    Text(model.selectedProfile?.name ?? L10n.string("Agent"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.system(size: 8.5, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 8)
                .frame(height: 26)
                .contentShape(.capsule)
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .frame(minWidth: 44, alignment: .leading)
            .accessibilityLabel(L10n.string("Select Agent profile"))
        }
    }

    private var statusIndicator: some View {
        HStack(spacing: 5) {
            Circle()
                .fill(statusDotColor)
                .frame(width: 6.5, height: 6.5)
            Text(model.phase.localizedLabel)
                .font(.system(size: 11))
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 2.5)
        .background(
            Capsule()
                .fill(ChromePalette.agentCompoundPillFill(dark: dark, increasedContrast: increasedContrast))
        )
        .help(model.statusTooltip)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(model.statusTooltip)
    }

    private var statusDotColor: Color {
        switch model.phase {
        case .snapshotting, .connecting, .running:
            return Color.accentColor
        case .awaitingApproval, .cancelling:
            return Color.orange
        case .failed:
            return Color.red
        case .exited, .idle, .ready:
            return Color.secondary
        }
    }

    private var moreActionsMenu: some View {
        Menu {
            Button(L10n.string("Open Changes")) {
                workspace.showStaticTool(.changes, in: .right)
            }
            .disabled(workspace.root == nil)

            Divider()

            Button(L10n.string("Agent Settings")) {
                workspace.application?.openSettings(tab: .agent)
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: ChromeMetrics.panelSymbolSize, weight: .regular))
                .foregroundStyle(.secondary)
                .frame(width: ChromeMetrics.panelButtonSize, height: ChromeMetrics.panelButtonSize)
                .contentShape(.rect)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(L10n.string("More Actions"))
        .accessibilityLabel(L10n.string("More Actions"))
    }

    private var historyPopover: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(L10n.string("Recoverable Sessions"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                if model.loadingHistory {
                    ProgressView().controlSize(.mini)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)

            Divider()

            if model.loadingHistory && model.recoverableSessions.isEmpty {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(L10n.string("Loading…"))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 80)
            } else if model.recoverableSessions.isEmpty {
                Text(L10n.string("No recoverable sessions"))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 80)
                    .padding(.horizontal, 12)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        ForEach(model.recoverableSessions, id: \.base.id) { record in
                            Button {
                                historyPresentedBinding.wrappedValue = false
                                model.resumeSession(record)
                            } label: {
                                HStack(spacing: 8) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(model.displayTitle(for: record))
                                            .font(.caption.weight(.medium))
                                            .foregroundStyle(.primary)
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                        Text(model.friendlyTimestamp(for: record))
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                    }
                                    Spacer(minLength: 6)
                                    if let tag = model.profileDisplayName(for: record) {
                                        Text(tag)
                                            .font(.caption2.weight(.medium))
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                            .padding(.horizontal, 5)
                                            .padding(.vertical, 2)
                                            .background(
                                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                                    .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
                                            )
                                    }
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 6)
                                .contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, 4)
                }
                .frame(maxHeight: 240)
            }
        }
        .frame(width: 280)
        .task {
            await model.loadRecoverableSessions()
        }
    }

    // MARK: - Error & Truncation Banners

    private var truncationBanner: some View {
        HStack(alignment: .center, spacing: 6) {
            Image(systemName: "info.circle")
                .font(.caption2)
                .foregroundStyle(.secondary)
            Text(L10n.string("Older process details were trimmed to keep recent messages."))
                .font(.caption2)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button {
                model.transcriptTruncated = false
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 9.5, weight: .semibold))
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .help(L10n.string("Dismiss"))
            .accessibilityLabel(L10n.string("Dismiss"))
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(
            RoundedRectangle(cornerRadius: ChromeMetrics.rowRadius, style: .continuous)
                .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
        )
        .padding(.horizontal, 10)
        .padding(.top, 6)
    }

    private func errorBanner(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(.top, 1)
                Text(message)
                    .font(.caption)
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button {
                    model.errorMessage = nil
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help(L10n.string("Dismiss"))
                .accessibilityLabel(L10n.string("Dismiss"))
            }
            if model.needsNewSessionAction || model.canRetryConnection {
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    if model.needsNewSessionAction {
                        Button(L10n.string("New Session")) {
                            model.newSession()
                        }
                        .controlSize(.small)
                        .accessibilityLabel(L10n.string("New Session"))
                    }
                    if model.canRetryConnection {
                        Button(L10n.string("Retry Connection")) {
                            model.retryConnection()
                        }
                        .controlSize(.small)
                        .accessibilityLabel(L10n.string("Retry Connection"))
                    }
                }
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(
            RoundedRectangle(cornerRadius: ChromeMetrics.rowRadius, style: .continuous)
                .fill(Color.red.opacity(dark ? 0.16 : 0.08))
        )
        .padding(.horizontal, 10)
        .padding(.top, 8)
    }

    // MARK: - Conversation Flow & Empty States

    @ViewBuilder
    private var conversationArea: some View {
        if workspace.root == nil {
            emptyState(
                symbol: "folder",
                title: L10n.string("No Folder Open"),
                hint: L10n.string("Open a folder to start an Agent conversation.")
            ) {
                EmptyView()
            }
        } else if model.structuredProfiles.isEmpty {
            emptyState(
                symbol: "sparkles",
                title: L10n.string("No Agent Configured"),
                hint: L10n.string("Add an Agent in Settings to start a conversation.")
            ) {
                Button(L10n.string("Open Settings")) {
                    workspace.application?.openSettings(tab: .agent)
                }
                .controlSize(.small)
                .padding(.top, 4)
            }
        } else if model.timeline.isEmpty {
            VStack(spacing: 8) {
                Image(systemName: "sparkles")
                    .font(.system(size: 18, weight: .medium))
                    .foregroundStyle(Color.accentColor)
                    .frame(width: 34, height: 34)
                    .background(
                        Circle()
                            .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
                    )
                    .padding(.bottom, 2)

                Text(L10n.string("Start an Agent Conversation"))
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(.primary)
                    .multilineTextAlignment(.center)

                Text(L10n.string("Ask questions, summarize notes, or draft edits in this folder."))
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            .padding(.horizontal, 22)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollViewReader { proxy in
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        ForEach(model.timeline) { item in
                            timelineRow(item)
                        }
                        Color.clear
                            .frame(height: 1)
                            .id("agent-timeline-bottom")
                    }
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
                    .padding(.bottom, 12)
                }
                .defaultScrollAnchor(.bottom, for: .initialOffset)
                .scrollEdgeEffectStyle(.soft, for: .vertical)
                .onScrollGeometryChange(for: ScrollAnchorMetrics.self) { geometry in
                    let visibleBottom = geometry.visibleRect.maxY
                    let viewportHeight = max(geometry.visibleRect.height, geometry.containerSize.height)
                    let nearBottom = geometry.contentSize.height <= viewportHeight + 8
                        || visibleBottom >= geometry.contentSize.height - 28
                    return ScrollAnchorMetrics(
                        nearBottom: nearBottom,
                        contentHeight: geometry.contentSize.height.rounded(),
                        contentOffsetY: geometry.contentOffset.y.rounded()
                    )
                } action: { old, new in
                    if new.nearBottom {
                        stickToBottom = true
                    } else if new.contentOffsetY < old.contentOffsetY - 1 {
                        if old.nearBottom { leftBottomDuringForceScroll = true }
                        stickToBottom = false
                    } else if stickToBottom, new.contentHeight > old.contentHeight + 1 {
                        // 内容增长时，向下移动的视口也可能暂时落后于新底部。
                        proxy.scrollTo("agent-timeline-bottom", anchor: .bottom)
                    }
                }
                .task(id: model.forceScrollToBottomRequest) {
                    let request = model.forceScrollToBottomRequest
                    guard request > 0 else { return }
                    lastHandledForceScrollRequest = request
                    leftBottomDuringForceScroll = false
                    stickToBottom = true
                    proxy.scrollTo("agent-timeline-bottom", anchor: .bottom)
                    await Task.yield()
                    // 视口尚未落底时也会短暂失去跟随，只有实际向上离开底部才取消补滚。
                    guard !Task.isCancelled, !leftBottomDuringForceScroll else { return }
                    stickToBottom = true
                    proxy.scrollTo("agent-timeline-bottom", anchor: .bottom)
                }
                .onChange(of: model.scrollToBottomRequest) { _, _ in
                    guard stickToBottom, lastHandledForceScrollRequest == model.forceScrollToBottomRequest else { return }
                    withAnimation(.easeOut(duration: 0.12)) {
                        proxy.scrollTo("agent-timeline-bottom", anchor: .bottom)
                    }
                }
            }
        }
    }

    private func emptyState<Actions: View>(
        symbol: String,
        title: String,
        hint: String,
        @ViewBuilder actions: () -> Actions
    ) -> some View {
        VStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.title2)
                .foregroundStyle(.tertiary)
            Text(title)
                .font(.callout.weight(.medium))
                .foregroundStyle(.primary)
                .multilineTextAlignment(.center)
            Text(hint)
                .font(.caption)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            actions()
        }
        .padding(.horizontal, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private func timelineRow(_ item: AgentTimelineItem) -> some View {
        switch item {
        case let .user(message):
            AgentUserMessageView(
                message: message,
                dark: dark,
                increasedContrast: increasedContrast,
                fontSize: AgentMarkdownTypography.sidebarFontSize(workspaceFontSize: workspace.fontSize),
                bodyFont: workspace.bodyFont
            )
        case let .traceGroup(group):
            AgentTraceGroupView(
                group: group,
                onToggleGroup: { model.toggleTraceGroup(group.id) },
                onToggleStep: { stepID in model.toggleTraceStep(groupID: group.id, stepID: stepID) }
            )
        case let .approval(approval):
            AgentApprovalRowView(
                item: approval,
                onDecide: { decision in
                    model.decideApproval(approvalId: approval.approvalId, decision: decision)
                }
            )
        case let .assistant(segment):
            AgentAssistantSegmentView(
                segment: segment,
                vault: workspace.context?.handle,
                vaultRoot: workspace.root,
                knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                onInsert: {
                    await workspace.insertAgentReplyAtCursor(segment.text)
                }
            )
        }
    }

    // MARK: - Docked Hairline-Separated Frameless Composer (Apple Mail Language)

    private var composerContainer: some View {
        let hairlineWidth = ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast)
        return VStack(spacing: 4) {
            Rectangle()
                .fill(ChromePalette.agentHairline(dark: dark, increasedContrast: increasedContrast))
                .frame(height: hairlineWidth)
                .padding(.horizontal, AgentComposerLayout.hairlineHorizontalInset)
                .allowsHitTesting(false)

            if !model.contextChips.isEmpty {
                contextChipStrip
                    .padding(.horizontal, AgentComposerLayout.hairlineHorizontalInset)
                    .padding(.top, 6)
            }

            ZStack(alignment: .topLeading) {
                if model.composerText.isEmpty && !composerHasMarkedText {
                    Text(L10n.string("Ask about your notes…"))
                        .font(.system(size: 13))
                        .foregroundStyle(.tertiary)
                        .padding(.top, 6)
                        .padding(.leading, 8)
                        .allowsHitTesting(false)
                }
                AgentComposerTextView(
                    text: $model.composerText,
                    isFocused: $composerFocused,
                    hasMarkedText: $composerHasMarkedText,
                    contentHeight: $composerHeight,
                    focusRequest: model.focusInputRequest,
                    onSubmit: {
                        stickToBottom = true
                        model.submitPrompt()
                    },
                    onCancelAttempt: { [escapeRouter] window in
                        escapeRouter.cancelIfAvailable(in: window)
                    }
                )
                .frame(height: min(max(composerHeight, 38), 116))
            }
            .padding(.horizontal, 8)
            .padding(.top, model.contextChips.isEmpty ? 4 : 0)

            HStack(spacing: 4) {
                modelThoughtControls
                    .layoutPriority(0)
                Spacer(minLength: 4)
                HStack(spacing: 3) {
                    attachContextMenu
                    permissionModeMenu
                    actionCircleButton
                }
                .layoutPriority(1)
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 9)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("agent-frameless-composer")
    }

    /// 无框模型与原始思考档位控件：
    /// 宽栏保持并列两枚无框悬停胶囊；`panelWidth <= 260 pt` 且存在思考档位时自动合并为单枚紧凑无框菜单（`模型 · 思考 ⌄`，内分「模型」与「思考强度」两区）。
    @ViewBuilder
    private var modelThoughtControls: some View {
        let effortLabel = model.currentThoughtLevelDisplayName
        let hoverFill = ChromePalette.agentControlHoverFill(dark: dark, increasedContrast: increasedContrast)
        if let effortLabel,
           AgentComposerLayout.usesMergedModelThoughtMenu(panelWidth: panelWidth, hasThoughtLevels: true) {
            let hideEffort = AgentComposerLayout.hidesEffortInMergedTrigger(panelWidth: panelWidth)
            let mergedMaxWidth: CGFloat = max(68, panelWidth - 102)
            let horizontalPad: CGFloat = hideEffort ? 5 : 6
            let tooltip = "\(model.currentModelDisplayName) · \(effortLabel)"
            AgentCappedWidthLayout(maxWidth: mergedMaxWidth) {
                Menu {
                    Section(L10n.string("Model")) {
                        if model.availableModels.isEmpty {
                            Text(L10n.string("Models appear after connecting"))
                        } else {
                            ForEach(model.availableModels, id: \.id) { option in
                                Button {
                                    model.selectModel(option.id)
                                } label: {
                                    HStack {
                                        Text(option.name.isEmpty ? option.id : option.name)
                                        if option.id == model.sessionControls.currentModelId {
                                            Image(systemName: "checkmark")
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Divider()
                    Section(L10n.string("Thought Level")) {
                        ForEach(model.availableThoughtLevels, id: \.id) { level in
                            Button {
                                model.selectThoughtLevel(level.id)
                            } label: {
                                HStack {
                                    Text(AgentProtocolBridge.rawThoughtLevelDisplayName(id: level.id, name: level.name))
                                    if level.id == model.sessionControls.currentThoughtLevelId {
                                        Image(systemName: "checkmark")
                                    }
                                }
                            }
                        }
                    }
                } label: {
                    HStack(spacing: 3) {
                        Text(model.currentModelDisplayName)
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(.primary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        if !hideEffort {
                            Text("·")
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(.tertiary)
                                .fixedSize()
                            Text(effortLabel)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .fixedSize()
                        }
                        Image(systemName: "chevron.down")
                            .font(.system(size: 8, weight: .semibold))
                            .foregroundStyle(.secondary.opacity(0.75))
                            .fixedSize()
                    }
                    .padding(.horizontal, horizontalPad)
                    .frame(height: 24)
                    .background(mergedModelThoughtHovered ? hoverFill : .clear, in: Capsule())
                    .contentShape(.capsule)
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .onHover { mergedModelThoughtHovered = $0 }
                .disabled(model.switchingModel || model.switchingThoughtLevel)
                .help(tooltip)
                .accessibilityLabel(tooltip)
                .accessibilityIdentifier("agent-merged-model-thought-menu")
                .background(ContentFrameProbe(name: "agent-merged-model-thought-menu"))
            }
            .frame(height: 24)
        } else {
            let modelMaxWidth: CGFloat = isNarrowWidth ? 92 : (isCompactWidth ? 112 : 148)
            let horizontalPad: CGFloat = isNarrowWidth ? 6 : 7
            HStack(spacing: 2) {
                AgentCappedWidthLayout(maxWidth: modelMaxWidth) {
                    Menu {
                        if model.availableModels.isEmpty {
                            Text(L10n.string("Models appear after connecting"))
                        } else {
                            ForEach(model.availableModels, id: \.id) { option in
                                Button {
                                    model.selectModel(option.id)
                                } label: {
                                    HStack {
                                        Text(option.name.isEmpty ? option.id : option.name)
                                        if option.id == model.sessionControls.currentModelId {
                                            Image(systemName: "checkmark")
                                        }
                                    }
                                }
                            }
                        }
                    } label: {
                        HStack(spacing: 3) {
                            Text(model.currentModelDisplayName)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                                .truncationMode(.tail)
                            Image(systemName: "chevron.down")
                                .font(.system(size: 8, weight: .semibold))
                                .foregroundStyle(.secondary.opacity(0.75))
                        }
                        .padding(.horizontal, horizontalPad)
                        .frame(height: 24)
                        .background(modelButtonHovered ? hoverFill : .clear, in: Capsule())
                        .contentShape(.capsule)
                    }
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .menuIndicator(.hidden)
                    .onHover { modelButtonHovered = $0 }
                    .disabled(model.switchingModel || model.switchingThoughtLevel)
                    .help(L10n.string("Model"))
                    .accessibilityLabel(L10n.string("Model"))
                }

                if let effortLabel {
                    Menu {
                        ForEach(model.availableThoughtLevels, id: \.id) { level in
                            Button {
                                model.selectThoughtLevel(level.id)
                            } label: {
                                HStack {
                                    Text(AgentProtocolBridge.rawThoughtLevelDisplayName(id: level.id, name: level.name))
                                    if level.id == model.sessionControls.currentThoughtLevelId {
                                        Image(systemName: "checkmark")
                                    }
                                }
                            }
                        }
                    } label: {
                        HStack(spacing: 3) {
                            Text(effortLabel)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(thoughtButtonHovered ? .primary : .secondary)
                                .lineLimit(1)
                            Image(systemName: "chevron.down")
                                .font(.system(size: 8, weight: .semibold))
                                .foregroundStyle(.secondary.opacity(0.75))
                        }
                        .padding(.horizontal, horizontalPad)
                        .frame(height: 24)
                        .background(thoughtButtonHovered ? hoverFill : .clear, in: Capsule())
                        .contentShape(.capsule)
                    }
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    .onHover { thoughtButtonHovered = $0 }
                    .disabled(model.switchingModel || model.switchingThoughtLevel)
                    .help(L10n.string("Thought Level"))
                    .accessibilityLabel(L10n.string("Thought Level"))
                }
            }
            .frame(height: 24)
        }
    }

    private var attachContextMenu: some View {
        let activeNoteName = workspace.selected.map { URL(fileURLWithPath: $0).lastPathComponent }
        let hoverFill = ChromePalette.agentControlHoverFill(dark: dark, increasedContrast: increasedContrast)
        return Menu {
            Button {
                model.attachCurrentNote()
            } label: {
                if let activeNoteName {
                    Label(
                        L10n.string("Current Note (%@)", activeNoteName),
                        systemImage: "doc.text"
                    )
                } else {
                    Label(L10n.string("Current Note"), systemImage: "doc.text")
                }
            }
            .disabled(workspace.current == nil)

            Button {
                model.attachCurrentSelection(window: NSApp.keyWindow)
            } label: {
                Label(L10n.string("Current Selection"), systemImage: "text.quote")
            }
            .disabled(workspace.current?.document == nil)
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(attachButtonHovered ? .primary : .secondary)
                .frame(width: 24, height: 24)
                .background(attachButtonHovered ? hoverFill : .clear, in: Circle())
                .contentShape(.circle)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .onHover { attachButtonHovered = $0 }
        .help(L10n.string("Attach Context"))
        .accessibilityLabel(L10n.string("Attach Context"))
    }

    private var contextChipStrip: some View {
        AgentChipFlowLayout(horizontalSpacing: 5, verticalSpacing: 4) {
            ForEach(model.contextChips) { chip in
                AgentContextChipView(
                    chip: chip,
                    increasedContrast: increasedContrast,
                    onRemove: { model.removeContextChip(id: chip.id) }
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var permissionModeMenu: some View {
        let hoverFill = ChromePalette.agentControlHoverFill(dark: dark, increasedContrast: increasedContrast)
        return Menu {
            Button {
                model.setPermissionMode(.interactive)
            } label: {
                permissionMenuItem(title: L10n.string("Ask"), selected: model.permissionMode == .interactive)
            }
            Button {
                model.setPermissionMode(.autoApprove)
            } label: {
                permissionMenuItem(title: L10n.string("Auto"), selected: model.permissionMode == .autoApprove)
            }
            Button {
                model.setPermissionMode(.readOnly)
            } label: {
                permissionMenuItem(title: L10n.string("Read-Only"), selected: model.permissionMode == .readOnly)
            }
        } label: {
            HStack(spacing: isCompactWidth ? 0 : 3.5) {
                Image(systemName: permissionSymbol(model.permissionMode))
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(permissionTintColor(model.permissionMode))
                if !isCompactWidth {
                    Text(permissionLabel(model.permissionMode))
                        .font(.system(size: 11.5))
                        .foregroundStyle(permissionTintColor(model.permissionMode))
                        .lineLimit(1)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 8, weight: .semibold))
                        .foregroundStyle(permissionTintColor(model.permissionMode).opacity(0.65))
                }
            }
            .padding(.horizontal, isCompactWidth ? 0 : 7)
            .frame(minWidth: 24, minHeight: 24)
            .background(permissionButtonHovered ? hoverFill : .clear, in: Capsule())
            .contentShape(.capsule)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .onHover { permissionButtonHovered = $0 }
        .help(L10n.string("Permission mode: %@", permissionLabel(model.permissionMode)))
        .accessibilityLabel(L10n.string("Permission mode: %@", permissionLabel(model.permissionMode)))
    }

    @ViewBuilder
    private func permissionMenuItem(title: String, selected: Bool) -> some View {
        HStack {
            Text(title)
            if selected {
                Image(systemName: "checkmark")
            }
        }
    }

    private func permissionLabel(_ mode: AgentPermissionMode) -> String {
        switch mode {
        case .interactive: L10n.string("Ask")
        case .autoApprove: L10n.string("Auto")
        case .readOnly: L10n.string("Read-Only")
        }
    }

    private func permissionSymbol(_ mode: AgentPermissionMode) -> String {
        switch mode {
        case .interactive: "shield"
        case .autoApprove: "bolt.shield"
        case .readOnly: "lock.shield"
        }
    }

    private func permissionTintColor(_ mode: AgentPermissionMode) -> Color {
        switch mode {
        case .interactive: .secondary
        case .autoApprove: Color.orange
        case .readOnly: Color.accentColor
        }
    }

    private var actionCircleButton: some View {
        Button {
            if model.isStopAction {
                model.cancelActiveTurn()
            } else {
                stickToBottom = true
                model.submitPrompt()
            }
        } label: {
            Image(systemName: model.isStopAction ? "stop.fill" : "arrow.up")
                .font(.system(size: model.isStopAction ? 9.5 : 11.5, weight: .semibold))
                .foregroundStyle(actionButtonForeground)
                .frame(width: 26, height: 26)
                .background(Circle().fill(actionButtonBackground))
        }
        .buttonStyle(.plain)
        .disabled(!model.isStopAction && !model.canSend)
        .help(model.isStopAction ? L10n.string("Stop ⎋") : L10n.string("Send"))
        .accessibilityLabel(model.isStopAction ? L10n.string("Stop") : L10n.string("Send"))
    }

    private var actionButtonBackground: Color {
        if model.isStopAction {
            return Color.primary.opacity(dark ? 0.22 : 0.14)
        }
        return model.canSend ? Color.accentColor : Color.primary.opacity(dark ? 0.12 : 0.08)
    }

    private var actionButtonForeground: Color {
        if model.isStopAction {
            return .primary
        }
        return model.canSend ? .white : .secondary
    }
}

/// 紧贴内容宽度并封顶最大宽度的单子视图布局：短文本绝不撑宽，超长文本按上限尾部省略。
private struct AgentCappedWidthLayout: SwiftUI.Layout {
    let maxWidth: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let subview = subviews.first else { return .zero }
        let limit = proposal.width.map { min($0, maxWidth) } ?? maxWidth
        let measured = subview.sizeThatFits(ProposedViewSize(width: limit, height: proposal.height))
        return CGSize(width: min(measured.width, limit), height: measured.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let subview = subviews.first else { return }
        subview.place(
            at: bounds.origin,
            anchor: .topLeading,
            proposal: ProposedViewSize(width: bounds.width, height: bounds.height)
        )
    }
}

private struct AgentContextChipView: View {
    let chip: AgentContextChip
    let increasedContrast: Bool
    let onRemove: () -> Void

    var body: some View {
        HStack(spacing: 4) {
            Image(systemName: chip.symbolName)
                .font(.system(size: 9.5, weight: .medium))
                .foregroundStyle(.secondary)
            Text(chip.compactLabel)
                .font(.caption2)
                .foregroundStyle(.primary)
                .lineLimit(1)
                .truncationMode(.middle)
            Button(action: onRemove) {
                Image(systemName: "xmark")
                    .font(.system(size: 8.5, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 14, height: 14)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .help(L10n.string("Remove context"))
            .accessibilityLabel(L10n.string("Remove context"))
        }
        .padding(.leading, 7)
        .padding(.trailing, 4)
        .padding(.vertical, 3)
        .background(
            Capsule()
                .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
        )
        .overlay(
            Capsule()
                .strokeBorder(
                    increasedContrast ? ChromePalette.subtleDivider(increasedContrast: true) : .clear,
                    lineWidth: 0.75
                )
        )
        .help(chip.tooltip)
    }
}

// MARK: - Timeline Item Views

/// Apple 邮件全细线无卡片用户消息：透明底 + 上下两条 0.5 pt（增强对比度 1.0 pt）细分隔线，
/// 与消息流外层 12 pt 水平内边距及底部输入区单细线同宽对齐，保留上下文芯片与选中文本能力。
private struct AgentUserMessageView: View {
    let message: AgentUserMessage
    let dark: Bool
    let increasedContrast: Bool
    let fontSize: Double
    let bodyFont: String?

    var body: some View {
        let hairlineWidth = ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast)
        let hairlineColor = ChromePalette.agentHairline(dark: dark, increasedContrast: increasedContrast)
        VStack(alignment: .leading, spacing: 6) {
            if !message.contextBadges.isEmpty {
                AgentChipFlowLayout(horizontalSpacing: 5, verticalSpacing: 4) {
                    ForEach(message.contextBadges) { badge in
                        HStack(spacing: 3.5) {
                            Image(systemName: badge.symbolName)
                                .font(.system(size: 9, weight: .medium))
                                .foregroundStyle(.secondary)
                            Text(badge.label)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            Capsule()
                                .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
                        )
                        .help(badge.tooltip)
                    }
                }
            }

            Text(message.text)
                .font(Font(AppFonts.bodyFont(family: bodyFont, size: fontSize)))
                .fontWeight(.medium)
                .foregroundStyle(.primary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 1)
        .padding(.vertical, 9)
        .overlay(alignment: .top) {
            Rectangle()
                .fill(hairlineColor)
                .frame(height: hairlineWidth)
                .allowsHitTesting(false)
        }
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(hairlineColor)
                .frame(height: hairlineWidth)
                .allowsHitTesting(false)
        }
    }
}

private struct AgentAssistantSegmentView: View {
    let segment: AgentAssistantSegment
    let vault: VaultHandle?
    let vaultRoot: String?
    let knowledgeVersion: Int
    let onInsert: () async -> Bool

    @State private var inserted = false
    @State private var copied = false

    private var canInsert: Bool {
        !segment.isStreaming && !segment.text.isEmpty
    }

    var body: some View {
        if segment.text.isEmpty && !segment.meta.isEmpty {
            HStack(spacing: 4) {
                Text(segment.meta)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            VStack(alignment: .leading, spacing: 4) {
                AgentMessageBodyView(
                    segment: segment,
                    vault: vault,
                    vaultRoot: vaultRoot,
                    knowledgeVersion: knowledgeVersion
                )

                HStack(spacing: 4) {
                    if !segment.meta.isEmpty {
                        Text(segment.meta)
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    Spacer(minLength: 4)
                    Button {
                        Task {
                            let ok = await onInsert()
                            guard ok else { return }
                            inserted = true
                            try? await Task.sleep(for: .milliseconds(1200))
                            inserted = false
                        }
                    } label: {
                        Image(systemName: inserted ? "checkmark" : "text.insert")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(canInsert ? .secondary : .quaternary)
                            .frame(width: 22, height: 22)
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .disabled(!canInsert)
                    .help(L10n.string("Insert at Cursor"))
                    .accessibilityLabel(L10n.string("Insert at Cursor"))

                    Button {
                        let pasteboard = NSPasteboard.general
                        pasteboard.clearContents()
                        pasteboard.setString(segment.text, forType: .string)
                        copied = true
                        Task {
                            try? await Task.sleep(for: .milliseconds(1200))
                            copied = false
                        }
                    } label: {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(segment.text.isEmpty ? .quaternary : .secondary)
                            .frame(width: 22, height: 22)
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .disabled(segment.text.isEmpty)
                    .help(L10n.string("Copy Reply"))
                    .accessibilityLabel(L10n.string("Copy Reply"))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// 无卡片细线小字思考/工具过程组。
private struct AgentTraceGroupView: View {
    let group: AgentTraceGroup
    let onToggleGroup: () -> Void
    let onToggleStep: (UUID) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if group.isGrouped {
                Button(action: onToggleGroup) {
                    HStack(spacing: 5) {
                        Image(systemName: group.isExpanded ? "chevron.down" : "chevron.right")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(.tertiary)
                            .frame(width: 10)
                        Text(group.summaryText)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Spacer(minLength: 0)
                    }
                    .padding(.vertical, 2)
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)

                if group.isExpanded {
                    HStack(alignment: .top, spacing: 8) {
                        Rectangle()
                            .fill(Color.primary.opacity(0.14))
                            .frame(width: 1.5)
                            .padding(.leading, 4)
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(group.steps) { step in
                                stepView(step)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.top, 2)
                }
            } else if let first = group.steps.first {
                stepView(first)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func stepView(_ step: AgentTraceStep) -> some View {
        switch step {
        case let .thought(thought):
            VStack(alignment: .leading, spacing: 2) {
                Button { onToggleStep(thought.id) } label: {
                    HStack(spacing: 5) {
                        Image(systemName: thought.expanded ? "chevron.down" : "chevron.right")
                            .font(.system(size: 8.5, weight: .semibold))
                            .foregroundStyle(.tertiary)
                            .frame(width: 10)
                        Text(L10n.string("Thinking"))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                    }
                    .padding(.vertical, 2)
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)

                if thought.expanded && !thought.text.isEmpty {
                    traceDetailBlock(text: thought.text, monospaced: false)
                }
            }

        case let .tool(tool):
            VStack(alignment: .leading, spacing: 2) {
                Button { onToggleStep(tool.id) } label: {
                    HStack(spacing: 5) {
                        Image(systemName: tool.expanded ? "chevron.down" : "chevron.right")
                            .font(.system(size: 8.5, weight: .semibold))
                            .foregroundStyle(.tertiary)
                            .frame(width: 10)
                        Text(tool.title)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Spacer(minLength: 6)
                        if let status = tool.displayStatus {
                            Text(status)
                                .font(.caption2)
                                .foregroundStyle(tool.statusTone == .error ? Color.red.opacity(0.85) : Color.secondary.opacity(0.75))
                                .lineLimit(1)
                                .help(tool.statusTone == .error && !tool.rawStatus.isEmpty ? tool.rawStatus : status)
                        }
                    }
                    .padding(.vertical, 2)
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .help(tool.title)

                if tool.expanded && !tool.output.isEmpty {
                    traceDetailBlock(text: tool.output, monospaced: true)
                }
            }
        }
    }

    private func traceDetailBlock(text: String, monospaced: Bool) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Rectangle()
                .fill(Color.primary.opacity(0.14))
                .frame(width: 1.5)
                .padding(.leading, 4)
            ScrollView(.vertical) {
                Text(text)
                    .font(monospaced ? .system(.caption2, design: .monospaced) : .caption)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 200)
        }
        .padding(.vertical, 2)
    }
}

/// 极简无卡片权限审批行（对齐 L28 v2 定型形态）：
/// - 待确认态零卡片底色、零四边边框、零 Pending 标签，仅左侧 1.5 pt 主题细线 + 等宽命令小字 + 左 `✓`/`×` 26×26 + 右按需 `Always Allow`；
/// - 决断后隐藏动作条、去除左细线并坍缩为单行小字终态。
private struct AgentApprovalRowView: View {
    let item: AgentApprovalItem
    let onDecide: (AgentApprovalDecisionInput) -> Void

    var body: some View {
        if item.actionsVisible {
            HStack(alignment: .top, spacing: 8) {
                Rectangle()
                    .fill(Color.accentColor.opacity(0.75))
                    .frame(width: 1.5)
                    .padding(.leading, 4)

                VStack(alignment: .leading, spacing: 4) {
                    Text(item.title)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.primary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)

                    HStack(spacing: 4) {
                        if let allow = item.allowControl {
                            Button {
                                onDecide(allow.decision)
                            } label: {
                                Image(systemName: "checkmark")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(.primary)
                                    .frame(width: 26, height: 26)
                                    .contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .disabled(item.buttonsDisabled)
                            .help(allow.label)
                            .accessibilityLabel(allow.label)
                        }
                        if let deny = item.denyControl {
                            Button {
                                onDecide(deny.decision)
                            } label: {
                                Image(systemName: "xmark")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(.secondary)
                                    .frame(width: 26, height: 26)
                                    .contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .disabled(item.buttonsDisabled)
                            .help(deny.label)
                            .accessibilityLabel(deny.label)
                        }
                        Spacer(minLength: 8)
                        if let always = item.alwaysAllowControl {
                            Button {
                                onDecide(always.decision)
                            } label: {
                                Text(always.label)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .padding(.horizontal, 4)
                                    .padding(.vertical, 3)
                                    .contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .disabled(item.buttonsDisabled)
                            .help(always.label)
                            .accessibilityLabel(always.label)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, 2)
        } else {
            HStack(spacing: 8) {
                Text(item.title)
                    .font(.system(.caption2, design: .monospaced))
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 4)
                if let status = item.statusText {
                    Text(status)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            .padding(.leading, 4)
            .padding(.vertical, 1)
        }
    }
}

// MARK: - AppKit IME-Safe Multi-line Composer

/// 原生 AppKit 多行输入框封装：透明底、自然 2–6 行自适应高度，
/// IME 组合输入安全（仅在 `!hasMarkedText()` 时以 `Return` 提交，`Shift+Return` 换行）。
struct AgentComposerTextView: NSViewRepresentable {
    @Binding var text: String
    @Binding var isFocused: Bool
    @Binding var hasMarkedText: Bool
    @Binding var contentHeight: CGFloat
    let focusRequest: Int
    let onSubmit: () -> Void
    var onCancelAttempt: ((NSWindow) -> Bool)? = nil

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder
        scrollView.drawsBackground = false
        scrollView.contentView.drawsBackground = false

        let textView = ComposerNSTextView()
        textView.delegate = context.coordinator
        textView.drawsBackground = false
        textView.isRichText = false
        textView.importsGraphics = false
        textView.allowsUndo = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.font = NSFont.systemFont(ofSize: NSFont.systemFontSize)
        textView.textColor = NSColor.labelColor
        textView.insertionPointColor = NSColor.labelColor
        textView.textContainerInset = NSSize(width: 4, height: 6)
        textView.isHorizontallyResizable = false
        textView.isVerticallyResizable = true
        textView.autoresizingMask = [.width]
        textView.textContainer?.lineFragmentPadding = 4
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude)
        textView.string = text
        textView.onFocusChanged = { [weak coordinator = context.coordinator] focused in
            coordinator?.updateFocus(focused)
        }
        textView.onSubmitAttempt = { [weak coordinator = context.coordinator] in
            coordinator?.submit()
        }
        textView.onCancelAttempt = { [weak coordinator = context.coordinator] window in
            coordinator?.parent.onCancelAttempt?(window) == true
        }

        scrollView.documentView = textView
        context.coordinator.textView = textView
        context.coordinator.recalculateHeight()
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let textView = context.coordinator.textView else { return }
        if !textView.hasMarkedText() && textView.string != text {
            textView.string = text
            context.coordinator.recalculateHeight()
        }
        if context.coordinator.lastFocusRequest != focusRequest {
            context.coordinator.lastFocusRequest = focusRequest
            DispatchQueue.main.async { [weak textView] in
                guard let textView, let window = textView.window else { return }
                window.makeFirstResponder(textView)
            }
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: AgentComposerTextView
        weak var textView: ComposerNSTextView?
        var lastFocusRequest: Int = 0

        init(parent: AgentComposerTextView) {
            self.parent = parent
            self.lastFocusRequest = parent.focusRequest
        }

        func textDidChange(_ notification: Notification) {
            guard let textView else { return }
            let marked = textView.hasMarkedText()
            if parent.hasMarkedText != marked {
                parent.hasMarkedText = marked
            }
            if !marked {
                parent.text = textView.string
            }
            recalculateHeight()
        }

        func updateFocus(_ focused: Bool) {
            if parent.isFocused != focused {
                parent.isFocused = focused
            }
        }

        func submit() {
            guard let textView, !textView.hasMarkedText() else { return }
            parent.text = textView.string
            parent.onSubmit()
        }

        func recalculateHeight() {
            guard let textView, let layoutManager = textView.layoutManager, let container = textView.textContainer else {
                return
            }
            layoutManager.ensureLayout(for: container)
            let used = layoutManager.usedRect(for: container).height
            let inset = textView.textContainerInset.height * 2
            let target = min(max(ceil(used + inset), 40), 128)
            if abs(parent.contentHeight - target) > 0.5 {
                DispatchQueue.main.async { [weak self] in
                    self?.parent.contentHeight = target
                }
            }
        }
    }
}

final class ComposerNSTextView: NSTextView {
    var onFocusChanged: ((Bool) -> Void)?
    var onSubmitAttempt: (() -> Void)?
    var onCancelAttempt: ((NSWindow) -> Bool)?

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { onFocusChanged?(true) }
        return accepted
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned { onFocusChanged?(false) }
        return resigned
    }

    override func keyDown(with event: NSEvent) {
        if AgentPanelEscapeRouter.isEscape(event), !hasMarkedText(),
           let window, onCancelAttempt?(window) == true { return }
        let isReturn = event.keyCode == 36 || event.keyCode == 76
        if isReturn && !hasMarkedText() {
            let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            if flags.contains(.shift) {
                insertNewline(nil)
                return
            }
            if flags.isEmpty {
                onSubmitAttempt?()
                return
            }
        }
        super.keyDown(with: event)
    }
}
