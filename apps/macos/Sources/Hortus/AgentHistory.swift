import Foundation
import HortusCore
import SwiftUI

/// Agent 历史列表状态筛选档位（单选枚举，直映 Rust `SessionSearchQuery`）。
enum AgentHistoryStateFilter: String, CaseIterable, Identifiable, Sendable {
    case all
    case recoverable
    case running
    case ended
    case failed

    var id: String { rawValue }

    var states: [String] {
        switch self {
        case .all, .recoverable:
            return []
        case .running:
            return ["running", "preparing", "ready"]
        case .ended:
            return ["exited", "interrupted"]
        case .failed:
            return ["failed", "cancelled"]
        }
    }

    var onlyRecoverable: Bool {
        self == .recoverable
    }

    @MainActor
    var localizedLabel: String {
        switch self {
        case .all: L10n.string("All States")
        case .recoverable: L10n.string("Recoverable")
        case .running: L10n.string("Running")
        case .ended: L10n.string("Ended")
        case .failed: L10n.string("Failed")
        }
    }
}

/// 单条历史会话删除前的冻结确认上下文（含是否有可用快照、真实快照体积与会话总释放体积）。
struct AgentHistoryDeleteConfirmation: Equatable, Identifiable, Sendable {
    let id: String
    let sessionID: String
    let title: String
    let hasUsableSnapshot: Bool
    let snapshotBytes: UInt64
    let diskBytes: UInt64
    let confirmTitle: String
    let message: String
    let destructiveLabel: String
}

/// 批量清理已结束会话前的冻结确认上下文（基于只读预览结果）。
struct AgentHistoryCleanupConfirmation: Equatable, Identifiable, Sendable {
    let id: String
    let preview: AgentHistoryCleanupPreviewInfo
    let confirmTitle: String
    let message: String
    let destructiveLabel: String
}

/// 历史列表体积、状态与适配器格式化辅助（严格使用十进制 KB/MB/GB，禁止 KiB/MiB）。
enum AgentHistoryFormatting {
    nonisolated static func formatBytes(_ bytes: UInt64) -> String {
        if bytes == 0 {
            return "0 KB"
        }
        if bytes < 1_000 {
            return "\(bytes) B"
        }
        let kilobytes = Double(bytes) / 1_000.0
        if bytes < 1_000_000 {
            if kilobytes < 10.0 {
                return String(format: "%.1f KB", kilobytes)
            }
            return "\(Int(kilobytes.rounded())) KB"
        }
        let megabytes = Double(bytes) / 1_000_000.0
        if bytes < 1_000_000_000 {
            if megabytes < 10.0 {
                return String(format: "%.1f MB", megabytes)
            }
            return "\(Int(megabytes.rounded())) MB"
        }
        let gigabytes = Double(bytes) / 1_000_000_000.0
        return String(format: "%.2f GB", gigabytes)
    }

    nonisolated static func adapterDisplayName(_ adapter: String) -> String {
        let trimmed = adapter.trimmingCharacters(in: .whitespacesAndNewlines)
        switch trimmed.lowercased() {
        case "codex":
            return "Codex"
        case "acp":
            return "ACP"
        case "openai":
            return "OpenAI"
        case "anthropic":
            return "Anthropic"
        default:
            return trimmed
        }
    }

    @MainActor
    static func friendlyRelativeTimestamp(
        timestampMs: Int64,
        relativeTo now: Date = Date()
    ) -> String {
        let date = Date(timeIntervalSince1970: Double(timestampMs) / 1000.0)
        let elapsed = now.timeIntervalSince(date)
        if elapsed > -60 && elapsed < 60 {
            return L10n.string("Just now")
        }
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .abbreviated
        return formatter.localizedString(for: date, relativeTo: now)
    }

    @MainActor
    static func stateLabel(_ state: String) -> String {
        switch state {
        case "preparing": L10n.string("Preparing")
        case "ready": L10n.string("Ready")
        case "running": L10n.string("Running")
        case "exited": L10n.string("Exited")
        case "interrupted": L10n.string("Interrupted")
        case "cancelled": L10n.string("Cancelled")
        case "failed": L10n.string("Failed")
        default: state
        }
    }

    static func stateColor(_ state: String) -> Color {
        switch state {
        case "running", "ready":
            return .green
        case "preparing", "interrupted":
            return .orange
        case "failed", "cancelled":
            return .red
        default:
            return .secondary
        }
    }
}

extension AgentPanelModel {
    var hasActiveHistoryFilters: Bool {
        !historyQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || historyAdapterFilter != nil
            || historyStateFilter != .all
    }

    func isSessionCurrentlyRunningInPanel(_ sessionID: String) -> Bool {
        currentSessionID == sessionID && phase.isBusy
    }

    /// 活动会话（`running` / `preparing` 或当前面板正在运行的会话）严禁删除。
    func canDeleteHistoryItem(_ item: AgentHistoryItemInfo) -> Bool {
        let state = item.detail.base.state
        if state == "running" || state == "preparing" {
            return false
        }
        if isSessionCurrentlyRunningInPanel(item.detail.base.id) {
            return false
        }
        return true
    }

    /// 判断历史项是否可原地恢复切换（可用完整快照 + 已支持的协议或内置 API 适配器 + 外部会话标识）。
    func isHistoryItemRecoverable(_ item: AgentHistoryItemInfo) -> Bool {
        item.hasUsableSnapshot
            && AgentPanelProfile.historyAdapter(item.detail.adapter) != nil
            && item.detail.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
    }

    func scheduleHistorySearch(debounceMilliseconds: Int = 140) {
        cancelInFlightHistorySearch()
        historySearchTask = Task { @MainActor [weak self] in
            if debounceMilliseconds > 0 {
                try? await Task.sleep(for: .milliseconds(debounceMilliseconds))
            }
            guard !Task.isCancelled, let self else { return }
            await self.refreshHistory()
        }
    }

    func resetHistoryFilters() {
        historyQuery = ""
        historyAdapterFilter = nil
        historyStateFilter = .all
        historyError = nil
        historyNotice = nil
        scheduleHistorySearch(debounceMilliseconds: 0)
    }

    func refreshHistory() async {
        guard let root = workspace?.root, let core = workspace?.core else {
            historyItems = []
            historyAvailableAdapters = []
            loadingHistory = false
            return
        }

        historySearchGeneration &+= 1
        let generation = historySearchGeneration
        historySearchCancellation?.cancel()
        let cancellation = ReviewCancellation()
        historySearchCancellation = cancellation
        loadingHistory = true
        historyError = nil

        let query = AgentHistorySearchQueryInfo(
            vault: root,
            query: historyQuery,
            adapter: historyAdapterFilter,
            states: historyStateFilter.states,
            onlyRecoverable: historyStateFilter.onlyRecoverable,
            limit: 200
        )

        let result = await Task.detached {
            Result { try core.searchAgentHistory(query: query, cancellation: cancellation) }
        }.value

        guard generation == historySearchGeneration, workspace?.root == root else { return }
        loadingHistory = false
        switch result {
        case let .success(items):
            historyItems = items
            mergeAvailableAdapters(from: items)
            if !hasActiveHistoryFilters {
                recoverableSessions = Self.deduplicateRecoverableSessions(
                    items.filter(\.hasUsableSnapshot).map(\.detail)
                )
            }
        case let .failure(error):
            if Self.isHistoryCancellation(error) {
                return
            }
            historyError = AgentProtocolBridge.localizeError(error)
        }
    }

    private func mergeAvailableAdapters(from items: [AgentHistoryItemInfo]) {
        var adapters = Set(historyAvailableAdapters)
        for profile in profiles {
            if let normalized = profile.adapter {
                adapters.insert(normalized)
            }
        }
        for item in items {
            if let raw = item.detail.adapter?.trimmingCharacters(in: .whitespacesAndNewlines),
               !raw.isEmpty {
                adapters.insert(raw.lowercased())
            }
        }
        historyAvailableAdapters = adapters.sorted()
    }

    /// 重命名历史会话：客户端与 Rust 内核双重校验非空，成功后同步更新列表与当前会话标题。
    @discardableResult
    func renameHistorySession(id: String, title: String) async -> Bool {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            historyError = AgentProtocolBridge.localizeErrorKey("history.invalid_title")
            return false
        }
        guard let root = workspace?.root, let core = workspace?.core else { return false }

        historyBusy = true
        historyError = nil
        historyNotice = nil
        let result = await Task.detached {
            Result { try core.renameAgentSession(id: id, title: trimmed) }
        }.value
        guard workspace?.root == root else { return false }
        historyBusy = false

        switch result {
        case let .success(updated):
            applyRenamedCurrentSessionTitleIfNeeded(id: id, title: updated.title)
            if let index = historyItems.firstIndex(where: { $0.detail.base.id == id }) {
                let existing = historyItems[index]
                historyItems[index] = AgentHistoryItemInfo(
                    detail: updated,
                    hasUsableSnapshot: existing.hasUsableSnapshot,
                    snapshotBytes: existing.snapshotBytes,
                    diskBytes: existing.diskBytes,
                    matchedInTitle: existing.matchedInTitle,
                    matchedSnippet: existing.matchedSnippet
                )
            }
            await refreshHistory()
            return true
        case let .failure(error):
            historyError = AgentProtocolBridge.localizeError(error)
            return false
        }
    }

    /// 构造单条删除二次确认数据；活动会话直接拒绝并返回 `nil`。
    func makeDeleteConfirmation(for item: AgentHistoryItemInfo) -> AgentHistoryDeleteConfirmation? {
        guard canDeleteHistoryItem(item) else {
            historyError = AgentProtocolBridge.localizeErrorKey("history.session_active")
            return nil
        }
        let title = displayTitle(for: item.detail)
        let snapshotSizeText = AgentHistoryFormatting.formatBytes(item.snapshotBytes)
        let totalSizeText = AgentHistoryFormatting.formatBytes(item.diskBytes)
        let message: String
        if item.hasUsableSnapshot {
            message = L10n.string(
                "Delete \"%@\"? This also removes its snapshot (%@, freeing %@ total). Changes from this session can no longer be restored.",
                title,
                snapshotSizeText,
                totalSizeText
            )
        } else {
            message = L10n.string(
                "Delete \"%@\"? Your note folder is not changed.",
                title
            )
        }
        return AgentHistoryDeleteConfirmation(
            id: item.detail.base.id,
            sessionID: item.detail.base.id,
            title: title,
            hasUsableSnapshot: item.hasUsableSnapshot,
            snapshotBytes: item.snapshotBytes,
            diskBytes: item.diskBytes,
            confirmTitle: L10n.string("Delete Session"),
            message: message,
            destructiveLabel: L10n.string("Delete")
        )
    }

    func requestDeleteHistoryItem(_ item: AgentHistoryItemInfo) {
        historyNotice = nil
        pendingHistoryDeleteConfirmation = makeDeleteConfirmation(for: item)
    }

    /// 确认执行单条删除，并在成功后复位已删当前会话、联动刷新改动面板与历史列表。
    @discardableResult
    func confirmDeleteHistorySession(_ confirmation: AgentHistoryDeleteConfirmation) async -> Bool {
        guard let root = workspace?.root, let core = workspace?.core else { return false }
        if isSessionCurrentlyRunningInPanel(confirmation.sessionID) {
            historyError = AgentProtocolBridge.localizeErrorKey("history.session_active")
            return false
        }
        if let current = historyItems.first(where: { $0.detail.base.id == confirmation.sessionID }),
           !canDeleteHistoryItem(current) {
            historyError = AgentProtocolBridge.localizeErrorKey("history.session_active")
            return false
        }

        historyBusy = true
        historyError = nil
        historyNotice = nil
        let sessionID = confirmation.sessionID
        let result = await Task.detached {
            Result { try core.deleteAgentSessionChecked(id: sessionID) }
        }.value
        guard workspace?.root == root else { return false }
        historyBusy = false

        switch result {
        case .success:
            pendingHistoryDeleteConfirmation = nil
            resetDisplayedSessionAfterDeletion(deletedIDs: [sessionID])
            historyNotice = L10n.string("Session deleted")
            await synchronizeAfterHistoryDeletion()
            return true
        case let .failure(error):
            historyError = AgentProtocolBridge.localizeError(error)
            return false
        }
    }

    /// 只读预览待清理的已结束会话，并生成带快照警告文案的二次确认上下文。
    func prepareEndedSessionsCleanup() async -> AgentHistoryCleanupConfirmation? {
        guard let root = workspace?.root, let core = workspace?.core else { return nil }
        let excludeIDs = activeCleanupExcludeIDs()

        historyBusy = true
        historyError = nil
        historyNotice = nil
        let result = await Task.detached {
            Result { try core.previewCleanupEndedAgentSessions(vault: root, excludeIds: excludeIDs) }
        }.value
        guard workspace?.root == root else { return nil }
        historyBusy = false

        switch result {
        case let .success(preview):
            guard preview.sessionCount > 0 else {
                historyNotice = L10n.string("No ended sessions to clean up")
                return nil
            }
            let sizeText = AgentHistoryFormatting.formatBytes(preview.estimatedReclaimBytes)
            let message: String
            if preview.snapshotSessionCount > 0 {
                message = L10n.string(
                    "Delete %llu ended sessions and free about %@? %llu include snapshots that will be removed and can no longer be restored. Running sessions are kept.",
                    preview.sessionCount,
                    sizeText,
                    preview.snapshotSessionCount
                )
            } else {
                message = L10n.string(
                    "Delete %llu ended sessions and free about %@? Running sessions are kept.",
                    preview.sessionCount,
                    sizeText
                )
            }
            return AgentHistoryCleanupConfirmation(
                id: "cleanup-\(preview.sessionCount)-\(preview.estimatedReclaimBytes)",
                preview: preview,
                confirmTitle: L10n.string("Clean Up Sessions"),
                message: message,
                destructiveLabel: L10n.string("Clean Up")
            )
        case let .failure(error):
            historyError = AgentProtocolBridge.localizeError(error)
            return nil
        }
    }

    func requestEndedSessionsCleanup() async {
        pendingHistoryCleanupConfirmation = await prepareEndedSessionsCleanup()
    }

    /// 确认执行批量清理：仅清理预览冻结的已结束会话集合，强制跳过运行中会话，并联动刷新。
    @discardableResult
    func executeEndedSessionsCleanup(
        _ confirmation: AgentHistoryCleanupConfirmation
    ) async -> AgentHistoryCleanupReportInfo? {
        guard let root = workspace?.root, let core = workspace?.core else { return nil }
        let sessionIDs = confirmation.preview.sessionIds
        let excludeIDs = activeCleanupExcludeIDs()

        historyBusy = true
        historyError = nil
        historyNotice = nil
        let result = await Task.detached {
            Result {
                try core.cleanupEndedAgentSessions(
                    vault: root,
                    sessionIds: sessionIDs,
                    excludeIds: excludeIDs
                )
            }
        }.value
        guard workspace?.root == root else { return nil }
        historyBusy = false

        switch result {
        case let .success(report):
            pendingHistoryCleanupConfirmation = nil
            resetDisplayedSessionAfterDeletion(deletedIDs: Set(report.deletedIds))
            let sizeText = AgentHistoryFormatting.formatBytes(report.reclaimedBytes)
            if report.skippedActiveIds.isEmpty {
                historyNotice = L10n.string(
                    "Deleted %llu sessions, freed %@",
                    UInt64(report.deletedIds.count),
                    sizeText
                )
            } else {
                historyNotice = L10n.string(
                    "Deleted %llu sessions, freed %@ (%llu running kept)",
                    UInt64(report.deletedIds.count),
                    sizeText,
                    UInt64(report.skippedActiveIds.count)
                )
            }
            if let firstFailure = report.failed.first {
                historyError = AgentProtocolBridge.localizeErrorKey(firstFailure.reason)
            }
            await synchronizeAfterHistoryDeletion()
            return report
        case let .failure(error):
            historyError = AgentProtocolBridge.localizeError(error)
            return nil
        }
    }

    private func activeCleanupExcludeIDs() -> [String] {
        if let currentSessionID, phase.isBusy {
            return [currentSessionID]
        }
        return []
    }

    private func synchronizeAfterHistoryDeletion() async {
        onChangesRefresh?()
        if let changes = workspace?.changes {
            await changes.refreshSessions()
        }
        await refreshHistory()
    }

    private static func isHistoryCancellation(_ error: Error) -> Bool {
        String(describing: error).contains("history.cancelled")
    }
}
