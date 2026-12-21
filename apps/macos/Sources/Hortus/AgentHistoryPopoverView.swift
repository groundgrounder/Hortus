import AppKit
import HortusCore
import SwiftUI

/// 原生 macOS 27 Agent 会话历史弹出面板：
/// - 顶部轻量标题与「清理…」入口；
/// - 防抖异步搜索框（复用 IME 安全的 `SearchInput`）与适配器/状态筛选条；
/// - 列表行展示标题、相对时间、配置档/适配器标签、状态点与 `KB`/`MB` 占用体积、正文命中摘要；
/// - 原位行内重命名、悬停/右键菜单动作、运行中会话禁删与非可恢复会话只读详情展开。
struct AgentHistoryPopoverView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Bindable var model: AgentPanelModel
    @Binding var isPresented: Bool

    @State private var searchFocused = false
    @State private var renamingSessionID: String?
    @State private var renameDraft: String = ""
    @State private var renameValidationError: String?
    @State private var expandedSessionID: String?
    @State private var listContentHeight: CGFloat = 220

    private var dark: Bool { colorScheme == .dark }
    private var increasedContrast: Bool { contrast == .increased }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerSection
            searchAndFilterSection
            if let error = model.historyError {
                feedbackBanner(error, isError: true) {
                    model.historyError = nil
                }
            } else if let notice = model.historyNotice {
                feedbackBanner(notice, isError: false) {
                    model.historyNotice = nil
                }
            }
            Divider()
                .opacity(increasedContrast ? 0.45 : 0.25)
            listSection
        }
        .frame(width: 344)
        .presentationBackground(Color(nsColor: .windowBackgroundColor))
        .task {
            await model.refreshHistory()
        }
        .onDisappear {
            renamingSessionID = nil
            renameValidationError = nil
            model.cancelInFlightHistorySearch()
        }
        .onChange(of: model.pendingHistoryDeleteConfirmation != nil) { _, presenting in
            if presenting {
                isPresented = false
            }
        }
        .onChange(of: model.pendingHistoryCleanupConfirmation != nil) { _, presenting in
            if presenting {
                isPresented = false
            }
        }
    }

    private var headerSection: some View {
        HStack(spacing: 8) {
            Text(L10n.string("Session History"))
                .font(.callout.weight(.semibold))
                .foregroundStyle(.primary)
                .lineLimit(1)
            if model.loadingHistory || model.historyBusy {
                ProgressView()
                    .controlSize(.mini)
            }
            Spacer(minLength: 8)
            Button {
                Task { await model.requestEndedSessionsCleanup() }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "trash")
                        .font(.system(size: 11, weight: .regular))
                    Text(L10n.string("Clean Up…"))
                        .font(.caption.weight(.medium))
                }
                .foregroundStyle(.secondary)
                .padding(.horizontal, 7)
                .padding(.vertical, 3)
                .background(
                    RoundedRectangle(cornerRadius: ChromeMetrics.compactRowRadius, style: .continuous)
                        .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
                )
            }
            .buttonStyle(.plain)
            .disabled(model.historyBusy)
            .help(L10n.string("Clean Up…"))
            .accessibilityLabel(L10n.string("Clean Up…"))
        }
        .padding(.horizontal, 12)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    private var searchAndFilterSection: some View {
        VStack(alignment: .leading, spacing: 7) {
            ChromeInputSlot(focused: searchFocused) {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(.secondary)
                    SearchInput(
                        placeholder: "Search history",
                        text: model.historyQuery,
                        fontSize: 12.5,
                        focusOnAppear: false,
                        onFocusChange: { searchFocused = $0 },
                        onChange: { newValue, marked in
                            model.historyQuery = newValue
                            if !marked {
                                model.scheduleHistorySearch()
                            }
                        },
                        onMove: { _ in },
                        onSubmit: {
                            model.scheduleHistorySearch(debounceMilliseconds: 0)
                        },
                        onDismiss: {
                            if !model.historyQuery.isEmpty {
                                model.historyQuery = ""
                                model.scheduleHistorySearch(debounceMilliseconds: 0)
                            } else {
                                isPresented = false
                            }
                        }
                    )
                    .frame(height: 18)
                    if !model.historyQuery.isEmpty {
                        Button {
                            model.historyQuery = ""
                            model.scheduleHistorySearch(debounceMilliseconds: 0)
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.tertiary)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(L10n.string("Clear Filters"))
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
            }

            HStack(spacing: 6) {
                adapterFilterMenu
                stateFilterMenu
                Spacer(minLength: 4)
                Text(L10n.string("%d sessions", model.historyItems.count))
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 12)
        .padding(.bottom, 9)
    }

    private var adapterFilterMenu: some View {
        Menu {
            Button {
                model.historyAdapterFilter = nil
                model.scheduleHistorySearch(debounceMilliseconds: 0)
            } label: {
                filterMenuLabel(L10n.string("All Adapters"), selected: model.historyAdapterFilter == nil)
            }
            if !model.historyAvailableAdapters.isEmpty {
                Divider()
                ForEach(model.historyAvailableAdapters, id: \.self) { adapter in
                    Button {
                        model.historyAdapterFilter = adapter
                        model.scheduleHistorySearch(debounceMilliseconds: 0)
                    } label: {
                        filterMenuLabel(
                            AgentHistoryFormatting.adapterDisplayName(adapter),
                            selected: model.historyAdapterFilter == adapter
                        )
                    }
                }
            }
        } label: {
            filterPillLabel(
                title: model.historyAdapterFilter.map(AgentHistoryFormatting.adapterDisplayName)
                    ?? L10n.string("All Adapters"),
                active: model.historyAdapterFilter != nil
            )
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .accessibilityLabel(L10n.string("Adapter"))
    }

    private var stateFilterMenu: some View {
        Menu {
            ForEach(AgentHistoryStateFilter.allCases) { stateFilter in
                Button {
                    model.historyStateFilter = stateFilter
                    model.scheduleHistorySearch(debounceMilliseconds: 0)
                } label: {
                    filterMenuLabel(stateFilter.localizedLabel, selected: model.historyStateFilter == stateFilter)
                }
            }
        } label: {
            filterPillLabel(
                title: model.historyStateFilter.localizedLabel,
                active: model.historyStateFilter != .all
            )
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .accessibilityLabel(L10n.string("Status"))
    }

    private func filterMenuLabel(_ text: String, selected: Bool) -> some View {
        HStack {
            Text(text)
            if selected {
                Image(systemName: "checkmark")
            }
        }
    }

    private func filterPillLabel(title: String, active: Bool) -> some View {
        HStack(spacing: 4) {
            Text(title)
                .font(.caption2.weight(active ? .semibold : .medium))
                .foregroundStyle(active ? Color.accentColor : .secondary)
                .lineLimit(1)
            Image(systemName: "chevron.down")
                .font(.system(size: 8, weight: .semibold))
                .foregroundStyle(active ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.tertiary))
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 3)
        .background(
            RoundedRectangle(cornerRadius: ChromeMetrics.compactRowRadius, style: .continuous)
                .fill(
                    active
                        ? ChromePalette.rowSelectionFill(increasedContrast: increasedContrast)
                        : ChromePalette.badgeFill(increasedContrast: increasedContrast)
                )
        )
    }

    private func feedbackBanner(
        _ message: String,
        isError: Bool,
        onDismiss: @escaping () -> Void
    ) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if isError {
                Image(systemName: "exclamationmark.triangle")
                    .font(.caption2)
                    .foregroundStyle(.red)
            }
            Text(message)
                .font(.caption2)
                .foregroundStyle(isError ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L10n.string("Dismiss"))
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(
            RoundedRectangle(cornerRadius: ChromeMetrics.compactRowRadius, style: .continuous)
                .fill(
                    isError
                        ? Color.red.opacity(dark ? 0.16 : 0.08)
                        : ChromePalette.badgeFill(increasedContrast: increasedContrast)
                )
        )
        .padding(.horizontal, 12)
        .padding(.bottom, 8)
    }

    @ViewBuilder
    private var listSection: some View {
        if model.loadingHistory && model.historyItems.isEmpty {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(L10n.string("Loading…"))
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, minHeight: 110)
        } else if model.historyItems.isEmpty {
            VStack(spacing: 8) {
                Text(
                    model.hasActiveHistoryFilters
                        ? L10n.string("No matching sessions")
                        : L10n.string("No session history")
                )
                .font(.callout)
                .foregroundStyle(.secondary)
                if model.hasActiveHistoryFilters {
                    Button(L10n.string("Clear Filters")) {
                        model.resetHistoryFilters()
                    }
                    .controlSize(.small)
                }
            }
            .frame(maxWidth: .infinity, minHeight: 110)
            .padding(.horizontal, 16)
        } else {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 3) {
                    ForEach(model.historyItems, id: \.detail.base.id) { item in
                        AgentHistoryRowView(
                            model: model,
                            item: item,
                            isCurrent: model.currentSessionID == item.detail.base.id,
                            isRenaming: renamingSessionID == item.detail.base.id,
                            isExpanded: expandedSessionID == item.detail.base.id,
                            renameDraft: $renameDraft,
                            renameValidationError: $renameValidationError,
                            onPrimaryTap: { handlePrimaryTap(item) },
                            onBeginRename: { beginRename(item) },
                            onCommitRename: { commitRename(item.detail.base.id) },
                            onCancelRename: { cancelRename() },
                            onDelete: { model.requestDeleteHistoryItem(item) }
                        )
                    }
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 6)
                .onGeometryChange(for: CGFloat.self) { proxy in
                    proxy.size.height
                } action: { newHeight in
                    if newHeight > 1, abs(listContentHeight - newHeight) > 0.5 {
                        listContentHeight = newHeight
                    }
                }
            }
            .frame(height: min(max(listContentHeight, 72), 340))
        }
    }

    private func handlePrimaryTap(_ item: AgentHistoryItemInfo) {
        if renamingSessionID == item.detail.base.id {
            return
        }
        if model.isHistoryItemRecoverable(item) {
            isPresented = false
            model.resumeSession(item.detail)
        } else {
            expandedSessionID = expandedSessionID == item.detail.base.id ? nil : item.detail.base.id
        }
    }

    private func beginRename(_ item: AgentHistoryItemInfo) {
        renamingSessionID = item.detail.base.id
        renameDraft = item.detail.title?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        renameValidationError = nil
    }

    private func cancelRename() {
        renamingSessionID = nil
        renameValidationError = nil
    }

    private func commitRename(_ id: String) {
        let trimmed = renameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            renameValidationError = AgentProtocolBridge.localizeErrorKey("history.invalid_title")
            return
        }
        renameValidationError = nil
        Task {
            let ok = await model.renameHistorySession(id: id, title: trimmed)
            if ok {
                renamingSessionID = nil
            }
        }
    }
}

private struct AgentHistoryRowView: View {
    @Environment(\.colorSchemeContrast) private var contrast
    let model: AgentPanelModel
    let item: AgentHistoryItemInfo
    let isCurrent: Bool
    let isRenaming: Bool
    let isExpanded: Bool
    @Binding var renameDraft: String
    @Binding var renameValidationError: String?
    let onPrimaryTap: () -> Void
    let onBeginRename: () -> Void
    let onCommitRename: () -> Void
    let onCancelRename: () -> Void
    let onDelete: () -> Void

    @State private var hovered = false

    private var increasedContrast: Bool { contrast == .increased }
    private var canDelete: Bool { model.canDeleteHistoryItem(item) }
    private var recoverable: Bool { model.isHistoryItemRecoverable(item) }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if isRenaming {
                renameEditor
            } else {
                topRow
                metaRow
                if let snippet = item.matchedSnippet, !snippet.isEmpty {
                    snippetView(snippet)
                }
                if isExpanded && !recoverable {
                    nonRecoverableDetails
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: ChromeMetrics.rowRadius, style: .continuous)
                .fill(ChromePalette.rowBackground(selected: isCurrent, hovered: hovered, increasedContrast: increasedContrast))
        )
        .overlay(
            RoundedRectangle(cornerRadius: ChromeMetrics.rowRadius, style: .continuous)
                .strokeBorder(
                    isCurrent ? ChromePalette.rowSelectionBorder(increasedContrast: increasedContrast) : .clear,
                    lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast)
                )
        )
        .contentShape(.rect)
        .onHover { hovered = $0 }
        .onTapGesture {
            onPrimaryTap()
        }
        .contextMenu {
            if recoverable {
                Button(L10n.string("Resume Session")) {
                    onPrimaryTap()
                }
            }
            Button(L10n.string("Rename…")) {
                onBeginRename()
            }
            Divider()
            Button(L10n.string("Delete…"), role: .destructive) {
                onDelete()
            }
            .disabled(!canDelete || model.historyBusy)
        }
    }

    private var topRow: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(AgentHistoryFormatting.stateColor(item.detail.base.state))
                .frame(width: 6, height: 6)
                .accessibilityHidden(true)

            Text(model.displayTitle(for: item.detail))
                .font(.caption.weight(.semibold))
                .foregroundStyle(.primary)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)

            if hovered && !model.historyBusy {
                HStack(spacing: 2) {
                    rowActionButton(
                        symbol: "pencil",
                        help: L10n.string("Rename…"),
                        destructive: false,
                        disabled: false,
                        action: onBeginRename
                    )
                    rowActionButton(
                        symbol: "trash",
                        help: canDelete
                            ? L10n.string("Delete…")
                            : L10n.string("Running sessions cannot be deleted."),
                        destructive: true,
                        disabled: !canDelete,
                        action: onDelete
                    )
                }
            }

            Text(AgentHistoryFormatting.formatBytes(item.diskBytes))
                .font(.system(size: 10, weight: .medium).monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .padding(.horizontal, 5)
                .padding(.vertical, 1.5)
                .background(
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .fill(ChromePalette.badgeFill(increasedContrast: increasedContrast))
                )
        }
    }

    private var metaRow: some View {
        HStack(spacing: 5) {
            Text(model.friendlyTimestamp(for: item.detail))
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(1)

            if let tag = model.profileDisplayName(for: item.detail) {
                Text("·")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                Text(tag)
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }

            Text("·")
                .font(.caption2)
                .foregroundStyle(.tertiary)

            Text(AgentHistoryFormatting.stateLabel(item.detail.base.state))
                .font(.caption2)
                .foregroundStyle(
                    item.detail.base.state == "failed" || item.detail.base.state == "cancelled"
                        ? AnyShapeStyle(.red)
                        : AnyShapeStyle(.secondary)
                )
                .lineLimit(1)

            Spacer(minLength: 2)

            if item.hasUsableSnapshot {
                Image(systemName: "clock.arrow.circlepath")
                    .font(.system(size: 9.5))
                    .foregroundStyle(.tertiary)
                    .help(L10n.string("Snapshot available"))
                    .accessibilityLabel(L10n.string("Snapshot available"))
            }
        }
        .padding(.leading, 12)
    }

    private func snippetView(_ snippet: String) -> some View {
        HStack(alignment: .top, spacing: 6) {
            RoundedRectangle(cornerRadius: 1)
                .fill(Color.accentColor.opacity(0.45))
                .frame(width: 2)
                .padding(.vertical, 1)
            Text(snippet)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(2)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.leading, 12)
        .padding(.top, 1)
    }

    private var nonRecoverableDetails: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(L10n.string("Cannot be resumed"))
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(.secondary)
                Text("·")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                Text(
                    item.hasUsableSnapshot
                        ? L10n.string("Snapshot available")
                        : L10n.string("No snapshot")
                )
                .font(.caption2)
                .foregroundStyle(.secondary)
            }
            if let errorText = item.detail.base.error?.trimmingCharacters(in: .whitespacesAndNewlines),
               !errorText.isEmpty {
                Text(AgentProtocolBridge.localizeErrorKey(errorText))
                    .font(.caption2)
                    .foregroundStyle(.red)
                    .lineLimit(2)
            }
            HStack(spacing: 8) {
                Button(L10n.string("Rename…")) {
                    onBeginRename()
                }
                .buttonStyle(.link)
                .font(.caption2)

                Button(L10n.string("Delete…")) {
                    onDelete()
                }
                .buttonStyle(.link)
                .font(.caption2)
                .foregroundStyle(canDelete ? .red : .secondary)
                .disabled(!canDelete || model.historyBusy)
            }
        }
        .padding(.leading, 12)
        .padding(.top, 3)
    }

    private var renameEditor: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                TextField(L10n.string("Session title"), text: $renameDraft)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)
                    .onSubmit {
                        onCommitRename()
                    }
                    .onExitCommand {
                        onCancelRename()
                    }
                Button(L10n.string("Save")) {
                    onCommitRename()
                }
                .controlSize(.small)
                .disabled(model.historyBusy)
                Button(L10n.string("Cancel")) {
                    onCancelRename()
                }
                .controlSize(.small)
            }
            if let renameValidationError {
                Text(renameValidationError)
                    .font(.caption2)
                    .foregroundStyle(.red)
            }
        }
    }

    private func rowActionButton(
        symbol: String,
        help: String,
        destructive: Bool,
        disabled: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 10.5, weight: .medium))
                .foregroundStyle(disabled ? AnyShapeStyle(.quaternary) : (destructive ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary)))
                .frame(width: 20, height: 20)
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .help(help)
        .accessibilityLabel(help)
    }
}
