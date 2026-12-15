import AppKit
import HortusApple
import HortusCore
import SwiftUI

/// 原生 macOS Agent 对话面板（对齐 L27b v4 + L28 v2 极简视觉交互语言与 `ChromeAesthetics`）：
/// - 单行紧凑顶栏（扁平配置档下拉 + 按需语义状态点 + 3 枚操作图标）；
/// - 透明融入侧栏材质的对话消息流（无卡片细线过程折叠组、无卡片细线审批行、独立可替换 `AgentMessageBodyView` 槽位）；
/// - 底部统一连续圆角输入容器（IME 安全 `AgentComposerTextView` + 预留 `M27b` 上下文槽 + 权限模式 + 发送/停止按钮）。
struct AgentPanelView: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Bindable var model: AgentPanelModel

    @State private var historyPresented = false
    @State private var composerFocused = false
    @State private var composerHasMarkedText = false
    @State private var composerHeight: CGFloat = 42
    @State private var stickToBottom = true

    private var dark: Bool { colorScheme == .dark }
    private var increasedContrast: Bool { contrast == .increased }

    var body: some View {
        VStack(spacing: 0) {
            headerBar
            Rectangle()
                .fill(ChromePalette.subtleDivider(increasedContrast: increasedContrast))
                .frame(height: ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast))
                .padding(.horizontal, 10)

            if let error = model.errorMessage {
                errorBanner(error)
            }

            conversationArea
                .frame(maxWidth: .infinity, maxHeight: .infinity)

            if workspace.root != nil && !model.structuredProfiles.isEmpty {
                composerContainer
                    .padding(.horizontal, 10)
                    .padding(.top, 4)
                    .padding(.bottom, 10)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: - Single-Row Compact Top Bar (38–40 pt)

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
                    historyPresented.toggle()
                }
                .disabled(workspace.root == nil)
                .popover(isPresented: $historyPresented, arrowEdge: .bottom) {
                    historyPopover
                }

                moreActionsMenu
            }
            .layoutPriority(1)
        }
        .padding(.leading, 12)
        .padding(.trailing, 8)
        .frame(height: 38)
    }

    @ViewBuilder
    private var profilePicker: some View {
        if model.structuredProfiles.isEmpty {
            Text(L10n.string("Agent"))
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .lineLimit(1)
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
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.system(size: 8.5, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
                .contentShape(.rect)
            }
            .menuStyle(.borderlessButton)
            .frame(minWidth: 44, alignment: .leading)
            .accessibilityLabel(L10n.string("Select Agent profile"))
        }
    }

    private var statusIndicator: some View {
        HStack(spacing: 4) {
            Circle()
                .fill(statusDotColor)
                .frame(width: 7, height: 7)
            Text(model.phase.localizedLabel)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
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

            Button(L10n.string("Open in Terminal")) {
                workspace.openAgentTerminalFallback()
            }
            .disabled(workspace.root == nil)

            Divider()

            Button(L10n.string("Agent Settings")) {
                workspace.application?.openSettings(tab: .agent)
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(.secondary)
                .frame(width: 24, height: 24)
                .contentShape(.rect)
        }
        .menuStyle(.borderlessButton)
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
                                historyPresented = false
                                model.resumeSession(record)
                            } label: {
                                HStack(spacing: 8) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(record.base.id)
                                            .font(.system(.caption, design: .monospaced))
                                            .foregroundStyle(.primary)
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                        if let extID = record.externalSessionId {
                                            Text(extID)
                                                .font(.caption2)
                                                .foregroundStyle(.secondary)
                                                .lineLimit(1)
                                                .truncationMode(.middle)
                                        }
                                    }
                                    Spacer(minLength: 6)
                                    if let adapter = record.adapter {
                                        Text(adapter.uppercased())
                                            .font(.caption2.weight(.medium))
                                            .foregroundStyle(.secondary)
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

    // MARK: - Error Banner

    private func errorBanner(_ message: String) -> some View {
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
                title: L10n.string("No Structured Agent Configured"),
                hint: L10n.string("Add an ACP or Codex profile in Settings, or open a terminal Agent.")
            ) {
                HStack(spacing: 8) {
                    Button(L10n.string("Open Settings")) {
                        workspace.application?.openSettings(tab: .agent)
                    }
                    .controlSize(.small)
                    Button(L10n.string("Open in Terminal")) {
                        workspace.openAgentTerminalFallback()
                    }
                    .controlSize(.small)
                    .buttonStyle(.borderless)
                }
                .padding(.top, 4)
            }
        } else if model.timeline.isEmpty {
            VStack(spacing: 8) {
                Image(systemName: "sparkles")
                    .font(.title2)
                    .foregroundStyle(.quaternary)
                Text(L10n.string("Send a message to start a conversation."))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            .padding(.horizontal, 20)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollViewReader { proxy in
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        ForEach(model.timeline) { item in
                            timelineRow(item)
                        }
                        Color.clear
                            .frame(height: 1)
                            .id("agent-timeline-bottom")
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                }
                .clipped()
                .onScrollGeometryChange(for: Bool.self) { geometry in
                    let bottomEdge = geometry.contentOffset.y + geometry.containerSize.height
                    return geometry.contentSize.height <= geometry.containerSize.height + 8
                        || bottomEdge >= geometry.contentSize.height - 28
                } action: { _, nearBottom in
                    stickToBottom = nearBottom
                }
                .onChange(of: model.scrollToBottomRequest) { _, _ in
                    guard stickToBottom else { return }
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

    // MARK: - Unified Continuous Rounded Composer Container

    private var composerContainer: some View {
        VStack(spacing: 4) {
            if !model.contextChips.isEmpty {
                contextChipStrip
                    .padding(.horizontal, 8)
                    .padding(.top, 8)
            }

            ZStack(alignment: .topLeading) {
                if model.composerText.isEmpty && !composerHasMarkedText {
                    Text(L10n.string("Ask about your notes…"))
                        .font(.callout)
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
                    }
                )
                .frame(height: min(max(composerHeight, 40), 128))
            }
            .padding(.horizontal, 6)
            .padding(.top, model.contextChips.isEmpty ? 4 : 0)

            HStack(spacing: 6) {
                AgentComposerLeadingSlot(
                    increasedContrast: increasedContrast,
                    onAttachNote: { model.attachCurrentNote() },
                    onAttachSelection: { model.attachCurrentSelection(window: NSApp.keyWindow) }
                )
                Spacer(minLength: 4)
                HStack(spacing: 4) {
                    permissionModeMenu
                    actionCircleButton
                }
                .layoutPriority(1)
            }
            .padding(.horizontal, 8)
            .padding(.bottom, 6)
        }
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(ChromePalette.inputFieldFill(dark: dark, increasedContrast: increasedContrast))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(
                    ChromePalette.inputFieldBorder(focused: composerFocused, increasedContrast: increasedContrast),
                    lineWidth: composerFocused ? 1.0 : ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast)
                )
        )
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
        Menu {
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
            HStack(spacing: 3) {
                Text(permissionLabel(model.permissionMode))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Image(systemName: "chevron.up.chevron.down")
                    .font(.system(size: 8, weight: .semibold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 4)
            .contentShape(.rect)
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help(L10n.string("Permission mode for Agent actions"))
        .accessibilityLabel(L10n.string("Permission mode for Agent actions"))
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
                .font(.system(size: model.isStopAction ? 10 : 12, weight: .semibold))
                .foregroundStyle(actionButtonForeground)
                .frame(width: 28, height: 28)
                .background(Circle().fill(actionButtonBackground))
        }
        .buttonStyle(.plain)
        .disabled(!model.isStopAction && !model.canSend)
        .help(model.isStopAction ? L10n.string("Stop") : L10n.string("Send"))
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

/// 底部输入区左侧上下文入口：常规宽展示紧凑图标 + 短标签，极窄宽自动折叠为纯图标钮不挤压权限菜单与发送钮。
struct AgentComposerLeadingSlot: View {
    let increasedContrast: Bool
    let onAttachNote: () -> Void
    let onAttachSelection: () -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 4) {
                AgentComposerContextButton(
                    symbolName: "doc.badge.plus",
                    title: L10n.string("Note"),
                    tooltip: L10n.string("Attach active note path"),
                    increasedContrast: increasedContrast,
                    action: onAttachNote
                )
                AgentComposerContextButton(
                    symbolName: "text.quote",
                    title: L10n.string("Selection"),
                    tooltip: L10n.string("Attach selected text"),
                    increasedContrast: increasedContrast,
                    action: onAttachSelection
                )
            }
            HStack(spacing: 2) {
                AgentComposerContextButton(
                    symbolName: "doc.badge.plus",
                    title: nil,
                    tooltip: L10n.string("Attach active note path"),
                    increasedContrast: increasedContrast,
                    action: onAttachNote
                )
                AgentComposerContextButton(
                    symbolName: "text.quote",
                    title: nil,
                    tooltip: L10n.string("Attach selected text"),
                    increasedContrast: increasedContrast,
                    action: onAttachSelection
                )
            }
        }
    }
}

private struct AgentComposerContextButton: View {
    let symbolName: String
    let title: String?
    let tooltip: String
    let increasedContrast: Bool
    let action: () -> Void

    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 3) {
                Image(systemName: symbolName)
                    .font(.system(size: 11, weight: .medium))
                if let title {
                    Text(title)
                        .font(.caption)
                        .lineLimit(1)
                }
            }
            .foregroundStyle(hovered ? .primary : .secondary)
            .padding(.horizontal, title == nil ? 5 : 6)
            .frame(height: 24)
            .background(
                RoundedRectangle(cornerRadius: ChromeMetrics.controlRadius, style: .continuous)
                    .fill(hovered ? ChromePalette.controlHoverFill(increasedContrast: increasedContrast) : .clear)
            )
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { hovering in hovered = hovering }
        .help(tooltip)
        .accessibilityLabel(tooltip)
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

private struct AgentUserMessageView: View {
    let message: AgentUserMessage
    let dark: Bool
    let increasedContrast: Bool
    let fontSize: Double
    let bodyFont: String?

    var body: some View {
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
                .foregroundStyle(.primary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(dark ? Color.white.opacity(0.075) : Color.black.opacity(0.048))
        )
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
                        .foregroundStyle(.tertiary)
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
                        .foregroundStyle(canInsert ? .tertiary : .quaternary)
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
                        .foregroundStyle(.tertiary)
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
