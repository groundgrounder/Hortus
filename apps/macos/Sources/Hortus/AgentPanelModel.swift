import AppKit
import Foundation
import HortusApple
import HortusCore

/// 原生 Agent 面板的会话阶段。
enum AgentPanelPhase: Equatable, Sendable {
    case idle
    case snapshotting
    case connecting
    case ready
    case running
    case awaitingApproval
    case cancelling
    case exited
    case failed

    var isBusy: Bool {
        switch self {
        case .snapshotting, .connecting, .running, .awaitingApproval, .cancelling:
            return true
        case .idle, .ready, .exited, .failed:
            return false
        }
    }

    /// 按需语义状态点：`idle` / `ready` 态彻底隐藏零多余灰点，仅异常或活跃阶段展示。
    var showsStatusIndicator: Bool {
        switch self {
        case .idle, .ready:
            return false
        case .snapshotting, .connecting, .running, .awaitingApproval, .cancelling, .exited, .failed:
            return true
        }
    }

    @MainActor
    var localizedLabel: String {
        switch self {
        case .idle: L10n.string("Idle")
        case .snapshotting: L10n.string("Snapshotting…")
        case .connecting: L10n.string("Connecting…")
        case .ready: L10n.string("Ready")
        case .running: L10n.string("Running")
        case .awaitingApproval: L10n.string("Awaiting Approval")
        case .cancelling: L10n.string("Stopping…")
        case .exited: L10n.string("Exited")
        case .failed: L10n.string("Failed")
        }
    }
}

enum AgentToolStatusTone: Equatable, Sendable {
    case none
    case running
    case done
    case error

    static func classify(_ rawStatus: String) -> AgentToolStatusTone {
        let trimmed = rawStatus.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .none }
        let lower = trimmed.lowercased()
        if lower == "completed" || lower == "done" || lower == "succeeded" || lower == "success" || lower == "ok" {
            return .done
        }
        if lower == "failed" || lower == "error" || lower == "denied" || lower == "cancelled" || lower == "canceled" {
            return .error
        }
        return .running
    }
}

struct AgentThoughtStep: Identifiable, Equatable {
    let id: UUID
    let turnId: UInt64
    let itemId: UInt64
    var text: String
    var expanded: Bool = false
}

struct AgentToolStep: Identifiable, Equatable {
    let id: UUID
    let turnId: UInt64
    let itemId: UInt64
    var kind: String?
    var title: String
    var rawStatus: String
    var statusTone: AgentToolStatusTone
    var output: String
    var expanded: Bool = false

    var displayStatus: String? {
        switch statusTone {
        case .none: nil
        case .running: "…"
        case .done: "✓"
        case .error: rawStatus.isEmpty ? nil : rawStatus
        }
    }
}

enum AgentTraceStep: Identifiable, Equatable {
    case thought(AgentThoughtStep)
    case tool(AgentToolStep)

    var id: UUID {
        switch self {
        case let .thought(step): step.id
        case let .tool(step): step.id
        }
    }
}

/// 连续思考与工具步骤的轻量无卡片折叠组：
/// - 单项时直接裸露单行披露项；
/// - 连续 >= 2 项在正文出现或轮次完成时自动折叠为单行小字摘要，支持手动点击展开。
struct AgentTraceGroup: Identifiable, Equatable {
    let id: UUID
    var steps: [AgentTraceStep] = []
    var latestTitle: String?
    var finalized: Bool = false
    var userToggled: Bool = false
    var isExpanded: Bool = true

    var isGrouped: Bool { steps.count >= 2 }

    @MainActor
    var summaryText: String {
        if finalized {
            return L10n.string("%d steps", steps.count)
        }
        if let title = latestTitle?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty {
            return L10n.string("Running: %@", title)
        }
        return L10n.string("Working (%d steps)", steps.count)
    }

    mutating func finalize() {
        finalized = true
        if steps.count >= 2 && !userToggled {
            isExpanded = false
        }
    }

    mutating func toggleExpanded() {
        userToggled = true
        isExpanded.toggle()
    }
}

struct AgentApprovalControl: Identifiable, Equatable, Sendable {
    enum Role: Equatable, Sendable {
        case allow
        case deny
        case alwaysAllow
    }

    let id: String
    let role: Role
    let label: String
    let decision: AgentApprovalDecisionInput
}

/// 极简无卡片权限审批项：
/// - 4 选项请求严格仅映射 3 枚可见控件（左 `✓`/`×` + 右 `Always Allow`，绝不渲染第 4 枚 `RejectAlways`）；
/// - 2 选项请求仅映射 2 枚可见控件（无 `Always Allow`）；
/// - 点击后立即禁用，收到 `ApprovalResolved` 即时隐藏动作条并坍缩为单行终态记录。
struct AgentApprovalItem: Identifiable, Equatable {
    let id: UUID
    let approvalId: UInt64
    let turnId: UInt64
    let title: String
    let allowControl: AgentApprovalControl?
    let denyControl: AgentApprovalControl?
    let alwaysAllowControl: AgentApprovalControl?
    var submittedOrResolved: Bool = false
    var userInteracted: Bool = false
    var disposition: String? = nil

    var visibleControls: [AgentApprovalControl] {
        [allowControl, denyControl, alwaysAllowControl].compactMap { $0 }
    }

    var actionsVisible: Bool { disposition == nil }
    var showsPendingGuideLine: Bool { disposition == nil }
    var buttonsDisabled: Bool { submittedOrResolved || disposition != nil }

    @MainActor
    var statusText: String? {
        guard let disposition else { return nil }
        switch disposition {
        case "allowed": return L10n.string("Allowed")
        case "denied": return L10n.string("Denied")
        case "cancelled": return L10n.string("Cancelled")
        case "expired": return L10n.string("Expired")
        default: return disposition
        }
    }

    @MainActor
    static func make(
        approvalId: UInt64,
        turnId: UInt64,
        title: String?,
        options: [AgentApprovalOptionInfo]
    ) -> AgentApprovalItem {
        struct OptionSpec {
            let kind: AgentApprovalOptionKind
            let label: String
            let decision: AgentApprovalDecisionInput
        }

        let specs: [OptionSpec]
        if options.isEmpty {
            specs = [
                OptionSpec(kind: .allowOnce, label: L10n.string("Allow Once"), decision: .allowOnce),
                OptionSpec(kind: .allowAlways, label: L10n.string("Always Allow"), decision: .allowAlways),
                OptionSpec(kind: .rejectOnce, label: L10n.string("Deny"), decision: .deny),
            ]
        } else {
            specs = options.enumerated().map { idx, opt in
                OptionSpec(kind: opt.kind, label: opt.label, decision: .select(index: UInt32(idx)))
            }
        }

        let allowIndex = specs.firstIndex(where: { $0.kind == .allowOnce })
            ?? specs.firstIndex(where: { $0.kind == .allowAlways })
        let denyIndex = specs.firstIndex(where: { $0.kind == .rejectOnce })
            ?? specs.firstIndex(where: { $0.kind == .rejectAlways })
        let alwaysIndex = specs.indices.first(where: { idx in
            specs[idx].kind == .allowAlways && idx != allowIndex
        })

        let allowControl: AgentApprovalControl? = allowIndex.map { idx in
            let trimmed = specs[idx].label.trimmingCharacters(in: .whitespacesAndNewlines)
            return AgentApprovalControl(
                id: "allow",
                role: .allow,
                label: trimmed.isEmpty ? L10n.string("Allow Once") : trimmed,
                decision: specs[idx].decision
            )
        }
        let denyControl: AgentApprovalControl? = denyIndex.map { idx in
            let trimmed = specs[idx].label.trimmingCharacters(in: .whitespacesAndNewlines)
            return AgentApprovalControl(
                id: "deny",
                role: .deny,
                label: trimmed.isEmpty ? L10n.string("Deny") : trimmed,
                decision: specs[idx].decision
            )
        }
        let alwaysAllowControl: AgentApprovalControl? = alwaysIndex.map { idx in
            let trimmed = specs[idx].label.trimmingCharacters(in: .whitespacesAndNewlines)
            return AgentApprovalControl(
                id: "alwaysAllow",
                role: .alwaysAllow,
                label: trimmed.isEmpty ? L10n.string("Always Allow") : trimmed,
                decision: specs[idx].decision
            )
        }

        let resolvedTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines)
        let displayTitle = (resolvedTitle?.isEmpty == false ? resolvedTitle! : L10n.string("Permission Request"))

        return AgentApprovalItem(
            id: UUID(),
            approvalId: approvalId,
            turnId: turnId,
            title: displayTitle,
            allowControl: allowControl,
            denyControl: denyControl,
            alwaysAllowControl: alwaysAllowControl
        )
    }
}

struct AgentUserMessage: Identifiable, Equatable {
    let id: UUID
    let text: String
    var contextBadges: [AgentContextBadge] = []
}

struct AgentAssistantSegment: Identifiable, Equatable {
    let id: UUID
    let turnId: UInt64
    let itemId: UInt64
    var text: String
    var meta: String = ""
    var isStreaming: Bool = false
}

enum AgentTimelineItem: Identifiable, Equatable {
    case user(AgentUserMessage)
    case traceGroup(AgentTraceGroup)
    case approval(AgentApprovalItem)
    case assistant(AgentAssistantSegment)

    var id: UUID {
        switch self {
        case let .user(item): item.id
        case let .traceGroup(item): item.id
        case let .approval(item): item.id
        case let .assistant(item): item.id
        }
    }
}

/// 供单测显式控制内置 `hortus` CLI 路径解析，避免受本机环境干扰。
enum HortusCLIOverride: Sendable, Equatable {
    case automatic
    case forced(String?)
}

private struct AgentItemKey: Hashable {
    let turnId: UInt64
    let itemId: UInt64
}

/// 线程安全持有活跃快照取消令牌与协议句柄，供 `TerminationGate` 嵌套事件循环零 MainActor 依赖同步回收。
private final class ActiveAgentSessionBox: @unchecked Sendable {
    struct Snapshot {
        let runtime: AgentRuntimeHandle?
        let handle: AgentSessionHandle?
        let localSessionID: String?
        let core: WorkspaceCore?
        let shouldMarkCancelled: Bool
        let shouldMarkExited: Bool
    }

    private let lock = NSLock()
    private var cancellation: ReviewCancellation?
    private var runtime: AgentRuntimeHandle?
    private var handle: AgentSessionHandle?
    private var localSessionID: String?
    private var core: WorkspaceCore?
    private var sessionStarted = false
    private var markedTerminal = false
    private var shuttingDown = false

    func beginAttempt(cancellation: ReviewCancellation) {
        lock.lock()
        shuttingDown = false
        self.cancellation = cancellation
        self.runtime = nil
        self.handle = nil
        self.localSessionID = nil
        self.core = nil
        self.sessionStarted = false
        self.markedTerminal = false
        lock.unlock()
    }

    func recordSnapshotReady(localSessionID: String, core: WorkspaceCore) {
        lock.lock()
        self.localSessionID = localSessionID
        self.core = core
        lock.unlock()
    }

    func attachLive(runtime: AgentRuntimeHandle, handle: AgentSessionHandle) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if shuttingDown { return false }
        self.runtime = runtime
        self.handle = handle
        self.sessionStarted = true
        self.cancellation = nil
        return true
    }

    func currentHandle() -> AgentSessionHandle? {
        lock.lock()
        defer { lock.unlock() }
        return handle
    }

    func isShuttingDown() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return shuttingDown
    }

    func cancelSnapshotOnly() {
        lock.lock()
        let cancel = cancellation
        cancellation = nil
        lock.unlock()
        cancel?.cancel()
    }

    func markExitedHandled() -> (localSessionID: String, core: WorkspaceCore)? {
        lock.lock()
        defer { lock.unlock() }
        guard !markedTerminal, let localSessionID, let core else { return nil }
        markedTerminal = true
        handle = nil
        runtime = nil
        return (localSessionID, core)
    }

    func takeForTeardown(shutdown: Bool) -> Snapshot {
        lock.lock()
        if shutdown {
            shuttingDown = true
        }
        let cancel = cancellation
        cancellation = nil
        let snap = Snapshot(
            runtime: runtime,
            handle: handle,
            localSessionID: localSessionID,
            core: core,
            shouldMarkCancelled: !markedTerminal && localSessionID != nil && !sessionStarted,
            shouldMarkExited: !markedTerminal && localSessionID != nil && sessionStarted
        )
        runtime = nil
        handle = nil
        localSessionID = nil
        core = nil
        markedTerminal = true
        lock.unlock()
        cancel?.cancel()
        return snap
    }
}

/// 窗口级原生 Agent 对话面板状态机。
@Observable @MainActor
final class AgentPanelModel {
    weak var workspace: Workspace?

    var phase: AgentPanelPhase = .idle
    var structuredProfiles: [StructuredAgentProfileInfo] = []
    var selectedProfileID: String?
    var permissionMode: AgentPermissionMode = .interactive
    var composerText: String = ""
    var contextChips: [AgentContextChip] = []
    var timeline: [AgentTimelineItem] = []
    var errorMessage: String?
    var recoverableSessions: [StructuredAgentSessionInfo] = []
    var loadingHistory = false
    var focusInputRequest = 0
    var scrollToBottomRequest = 0

    private(set) var currentSessionID: String?
    private(set) var currentExternalSessionID: String?
    private(set) var sessionModel: String?
    private(set) var turnModel: String?
    private(set) var capabilities: AgentCapabilitiesInfo?
    private(set) var activeTurnID: UInt64?

    /// 供单测或调试注入的依赖与观察钩子（默认均为生产行为）。
    @ObservationIgnored var runtimeFactory: any AgentRuntimeFactory = ProductionAgentRuntimeFactory()
    @ObservationIgnored var hortusCLIOverride: HortusCLIOverride = .automatic
    @ObservationIgnored var loginPathOverride: String?
    @ObservationIgnored var snapshotBeginOverride: (@Sendable (String, ReviewCancellation) throws -> AgentSessionInfo)?
    @ObservationIgnored var onChangesRefresh: (() -> Void)?
    @ObservationIgnored var onCleanDocumentsRefresh: (() -> Void)?
    @ObservationIgnored var toolRefreshThrottleInterval: Duration = .seconds(1)
    @ObservationIgnored private(set) var lastBuiltStartConfig: AgentSessionStartConfig?

    @ObservationIgnored private var sessionGeneration: UInt64 = 0
    @ObservationIgnored private let activeBox = ActiveAgentSessionBox()
    @ObservationIgnored private var sessionPermissionMode: AgentPermissionMode?
    @ObservationIgnored private var startupTask: Task<Void, Never>?
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private var throttledRefreshTask: Task<Void, Never>?
    @ObservationIgnored private var lastChangesRefreshAt: ContinuousClock.Instant?
    @ObservationIgnored private var pendingInitialPrompt: String?

    @ObservationIgnored private var activeTextSegmentID: UUID?
    @ObservationIgnored private var activeTraceGroupID: UUID?
    @ObservationIgnored private var turnLastAssistantSegmentID: UUID?
    @ObservationIgnored private var turnUsage: AgentUsageInfo?
    @ObservationIgnored private var thoughtLocations: [AgentItemKey: (groupID: UUID, stepID: UUID)] = [:]
    @ObservationIgnored private var toolLocations: [AgentItemKey: (groupID: UUID, stepID: UUID)] = [:]
    @ObservationIgnored private var approvalLocations: [UInt64: UUID] = [:]
    @ObservationIgnored private var hiddenAutoApprovals: [UInt64: AgentApprovalItem] = [:]

    var selectedProfile: StructuredAgentProfileInfo? {
        if let id = selectedProfileID,
           let matched = structuredProfiles.first(where: { $0.id == id }) {
            return matched
        }
        return structuredProfiles.first
    }

    var canSend: Bool {
        workspace?.root != nil
            && selectedProfile != nil
            && !phase.isBusy
            && !composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var isStopAction: Bool {
        phase.isBusy
    }

    /// 悬停提示展示完整状态与引擎真实确认的模型名（缺失不杜撰）。
    var statusTooltip: String {
        let base = phase.localizedLabel
        let model = (turnModel ?? sessionModel)?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let model, !model.isEmpty {
            return "\(base) · \(model)"
        }
        return base
    }

    // MARK: - Profile & Vault Synchronization

    func syncProfiles(_ allProfiles: [StructuredAgentProfileInfo], defaultProfile: String?) {
        let filtered = allProfiles.filter { AgentProtocolBridge.isStructuredProfile($0) }
        structuredProfiles = filtered
        if let currentID = selectedProfileID,
           filtered.contains(where: { $0.id == currentID }) {
            return
        }
        if let defaultProfile,
           filtered.contains(where: { $0.id == defaultProfile }) {
            selectedProfileID = defaultProfile
        } else {
            selectedProfileID = filtered.first?.id
        }
    }

    func selectProfile(_ id: String) {
        guard structuredProfiles.contains(where: { $0.id == id }) else { return }
        if selectedProfileID == id { return }
        selectedProfileID = id
        if activeBox.currentHandle() != nil && !phase.isBusy {
            Task { [weak self] in
                await self?.stopActiveSessionKeepingTimeline()
            }
        }
    }

    func setPermissionMode(_ mode: AgentPermissionMode) {
        guard permissionMode != mode else { return }
        permissionMode = mode
        if activeBox.currentHandle() != nil && !phase.isBusy {
            Task { [weak self] in
                await self?.stopActiveSessionKeepingTimeline()
            }
        }
    }

    func requestInputFocus() {
        focusInputRequest &+= 1
    }

    // MARK: - Context Chips

    @discardableResult
    func addActiveNoteChip(_ relpath: String) -> Bool {
        AgentContextChips.addActiveNote(to: &contextChips, relpath: relpath)
    }

    @discardableResult
    func addSelectionChip(
        sourcePath: String?,
        text: String,
        lineRange: ClosedRange<Int>? = nil
    ) -> Bool {
        AgentContextChips.addSelection(
            to: &contextChips,
            sourcePath: sourcePath,
            text: text,
            lineRange: lineRange
        )
    }

    func removeContextChip(id: String) {
        contextChips.removeAll { $0.id == id }
    }

    func clearContextChips() {
        contextChips.removeAll()
    }

    @discardableResult
    func attachCurrentNote() -> Bool {
        guard let workspace else { return false }
        guard let path = workspace.selected, workspace.current != nil else {
            workspace.showKnowledgeMessage(L10n.string("Open a note first"))
            return false
        }
        return addActiveNoteChip(path)
    }

    @discardableResult
    func attachCurrentSelection(window: NSWindow? = nil) -> Bool {
        guard let workspace else { return false }
        guard workspace.current?.document != nil else {
            workspace.showKnowledgeMessage(L10n.string("Open a note first"))
            return false
        }
        let targetWindow = window
            ?? workspace.application?.records.first(where: { $0.workspace === workspace })?.window
            ?? NSApp.keyWindow
        guard let selection = SendToTerminalSelection.current(in: workspace, window: targetWindow),
              !selection.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            workspace.showKnowledgeMessage(L10n.string("Select text in a note first"))
            return false
        }
        return addSelectionChip(
            sourcePath: selection.path,
            text: selection.text,
            lineRange: selection.lines
        )
    }

    // MARK: - User Actions

    func submitPrompt(_ explicitText: String? = nil) {
        let raw = explicitText ?? composerText
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        guard !phase.isBusy else {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.turn_busy")
            return
        }
        guard workspace?.root != nil else { return }
        guard let profile = selectedProfile else {
            errorMessage = L10n.string("Select a structured Agent profile first.")
            return
        }

        let attachedChips = contextChips
        let badges = attachedChips.map(\.badge)
        let wirePrompt = composePromptWithContext(chips: attachedChips, userText: trimmed)
        contextChips.removeAll()

        if explicitText == nil {
            composerText = ""
        }
        errorMessage = nil
        sealOpenTailItems()
        timeline.append(.user(AgentUserMessage(id: UUID(), text: trimmed, contextBadges: badges)))
        scrollToBottomRequest &+= 1

        if phase == .ready,
           let handle = activeBox.currentHandle(),
           !handle.isClosed(),
           sessionPermissionMode == permissionMode {
            let gen = sessionGeneration
            phase = .running
            submitTurnToHandle(handle, text: wirePrompt, generation: gen)
        } else {
            startSessionFlow(profile: profile, resumeExternalID: nil, initialPrompt: wirePrompt)
        }
    }

    func cancelActiveTurn() {
        if phase == .snapshotting {
            sessionGeneration &+= 1
            activeBox.cancelSnapshotOnly()
            startupTask?.cancel()
            startupTask = nil
            pendingInitialPrompt = nil
            phase = .idle
            return
        }
        if phase == .connecting {
            Task { [weak self] in
                await self?.stopActiveSessionKeepingTimeline()
            }
            return
        }
        guard let turnId = activeTurnID, let handle = activeBox.currentHandle() else { return }
        phase = .cancelling
        let gen = sessionGeneration
        Task.detached { [weak self] in
            do {
                try handle.cancelTurn(turnId: turnId)
            } catch {
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                }
            }
        }
    }

    func decideApproval(approvalId: UInt64, decision: AgentApprovalDecisionInput) {
        guard let itemID = approvalLocations[approvalId],
              let idx = timeline.firstIndex(where: { $0.id == itemID }),
              case var .approval(item) = timeline[idx],
              !item.submittedOrResolved else { return }
        item.submittedOrResolved = true
        item.userInteracted = true
        timeline[idx] = .approval(item)

        guard let handle = activeBox.currentHandle() else { return }
        let gen = sessionGeneration
        Task.detached { [weak self] in
            do {
                try handle.decideApproval(approvalId: approvalId, decision: decision)
            } catch {
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                }
            }
        }
    }

    func toggleTraceGroup(_ groupID: UUID) {
        guard let idx = timeline.firstIndex(where: { $0.id == groupID }),
              case var .traceGroup(group) = timeline[idx] else { return }
        group.toggleExpanded()
        timeline[idx] = .traceGroup(group)
    }

    func toggleTraceStep(groupID: UUID, stepID: UUID) {
        guard let gIdx = timeline.firstIndex(where: { $0.id == groupID }),
              case var .traceGroup(group) = timeline[gIdx],
              let sIdx = group.steps.firstIndex(where: { $0.id == stepID }) else { return }
        switch group.steps[sIdx] {
        case var .thought(step):
            step.expanded.toggle()
            group.steps[sIdx] = .thought(step)
        case var .tool(step):
            step.expanded.toggle()
            group.steps[sIdx] = .tool(step)
        }
        timeline[gIdx] = .traceGroup(group)
    }

    func newSession() {
        Task { [weak self] in
            await self?.stopAndReset()
            self?.requestInputFocus()
        }
    }

    // MARK: - History Recovery

    func loadRecoverableSessions() async {
        guard let root = workspace?.root, let core = workspace?.core else {
            recoverableSessions = []
            return
        }
        loadingHistory = true
        defer { loadingHistory = false }
        let result = await Task.detached {
            Result { try core.listAgentSessionsStructured(vault: root) }
        }.value
        guard workspace?.root == root else { return }
        switch result {
        case let .success(records):
            recoverableSessions = records.filter { record in
                AgentProtocolBridge.parseAdapter(record.adapter) != nil
                    && record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            }
        case let .failure(error):
            errorMessage = AgentProtocolBridge.localizeError(error)
        }
    }

    func resumeSession(_ record: StructuredAgentSessionInfo) {
        guard let targetAdapter = AgentProtocolBridge.normalizedAdapter(record.adapter),
              let externalID = record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !externalID.isEmpty else {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.resume_unavailable")
            return
        }
        let matchingProfile: StructuredAgentProfileInfo?
        if let current = selectedProfile,
           AgentProtocolBridge.normalizedAdapter(current.adapter) == targetAdapter {
            matchingProfile = current
        } else {
            matchingProfile = structuredProfiles.first {
                AgentProtocolBridge.normalizedAdapter($0.adapter) == targetAdapter
            }
        }
        guard let profile = matchingProfile else {
            errorMessage = L10n.string("Select a structured Agent profile first.")
            return
        }
        selectedProfileID = profile.id
        clearConversationTimeline()
        errorMessage = nil
        startSessionFlow(profile: profile, resumeExternalID: externalID, initialPrompt: nil)
    }

    // MARK: - Lifecycle & Teardown (A8)

    /// 异步停止并重置全部对话与状态（用于新建会话、切库、`releaseDocuments()`）。
    func stopAndReset() async {
        sessionGeneration &+= 1
        startupTask?.cancel()
        startupTask = nil
        pollTask?.cancel()
        pollTask = nil
        throttledRefreshTask?.cancel()
        throttledRefreshTask = nil
        pendingInitialPrompt = nil

        let snapshot = activeBox.takeForTeardown(shutdown: false)
        await Task.detached {
            Self.closeSnapshotOffMainThread(snapshot)
        }.value

        clearConversationTimeline()
        contextChips.removeAll()
        currentSessionID = nil
        currentExternalSessionID = nil
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        sessionPermissionMode = nil
        errorMessage = nil
        recoverableSessions = []
        phase = .idle
    }

    /// `TerminationGate` 嵌套退出循环专用回收入口：严禁依赖 `MainActor Task`，纯 `DispatchGroup` + 后台队列关闭进程组。
    func stopForShutdown(completion: @escaping @Sendable () -> Void) {
        sessionGeneration &+= 1
        startupTask?.cancel()
        startupTask = nil
        pollTask?.cancel()
        pollTask = nil
        throttledRefreshTask?.cancel()
        throttledRefreshTask = nil
        pendingInitialPrompt = nil

        let snapshot = activeBox.takeForTeardown(shutdown: true)
        if snapshot.handle == nil && !snapshot.shouldMarkCancelled && !snapshot.shouldMarkExited {
            completion()
            return
        }
        Self.closeForShutdown(snapshot: snapshot, completion: completion)
    }

    nonisolated private static func closeForShutdown(
        snapshot: ActiveAgentSessionBox.Snapshot,
        completion: @escaping @Sendable () -> Void
    ) {
        let group = DispatchGroup()
        group.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            Self.closeSnapshotOffMainThread(snapshot)
            group.leave()
        }
        group.notify(queue: .global(qos: .userInitiated)) {
            completion()
        }
    }

    nonisolated private static func closeSnapshotOffMainThread(_ snapshot: ActiveAgentSessionBox.Snapshot) {
        if let handle = snapshot.handle {
            try? handle.closeSession()
        }
        if let core = snapshot.core, let localID = snapshot.localSessionID {
            if snapshot.shouldMarkCancelled {
                _ = try? core.markAgentSession(id: localID, state: "cancelled", exitCode: nil)
            } else if snapshot.shouldMarkExited {
                _ = try? core.markAgentSession(id: localID, state: "exited", exitCode: nil)
            }
        }
    }

    private func stopActiveSessionKeepingTimeline() async {
        sessionGeneration &+= 1
        startupTask?.cancel()
        startupTask = nil
        pollTask?.cancel()
        pollTask = nil
        pendingInitialPrompt = nil
        let snapshot = activeBox.takeForTeardown(shutdown: false)
        await Task.detached {
            Self.closeSnapshotOffMainThread(snapshot)
        }.value
        activeTurnID = nil
        sessionPermissionMode = nil
        sealOpenTailItems()
        if phase != .failed {
            phase = .idle
        }
    }

    private func clearConversationTimeline() {
        timeline = []
        activeTextSegmentID = nil
        activeTraceGroupID = nil
        turnLastAssistantSegmentID = nil
        turnUsage = nil
        thoughtLocations = [:]
        toolLocations = [:]
        approvalLocations = [:]
        hiddenAutoApprovals = [:]
    }

    // MARK: - Snapshot Hard Gate + Session Start/Resume + Poll Loop

    private func startSessionFlow(
        profile: StructuredAgentProfileInfo,
        resumeExternalID: String?,
        initialPrompt: String?
    ) {
        guard let vaultRoot = workspace?.root, let core = workspace?.core else { return }

        sessionGeneration &+= 1
        let gen = sessionGeneration
        startupTask?.cancel()
        pollTask?.cancel()
        pollTask = nil
        pendingInitialPrompt = initialPrompt

        let previousSnapshot = activeBox.takeForTeardown(shutdown: false)
        let cancellation = ReviewCancellation()
        activeBox.beginAttempt(cancellation: cancellation)

        phase = .snapshotting
        currentExternalSessionID = nil
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil

        let chosenPermission = permissionMode
        let factory = runtimeFactory
        let cliOverride = hortusCLIOverride
        let loginOverride = loginPathOverride
        let snapshotOverride = snapshotBeginOverride

        startupTask = Task { [weak self] in
            // 先在后台关闭可能残留的旧会话。
            if previousSnapshot.handle != nil || previousSnapshot.shouldMarkCancelled || previousSnapshot.shouldMarkExited {
                await Task.detached {
                    Self.closeSnapshotOffMainThread(previousSnapshot)
                }.value
            }

            guard let self, self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

            // 阶段 1：快照硬闸门（未成功达到 ready/usable 绝不 spawn 或调用 runtimeFactory）。
            let snapshotResult: Result<AgentSessionInfo, Error> = await Task.detached {
                Result {
                    if let snapshotOverride {
                        return try snapshotOverride(vaultRoot, cancellation)
                    }
                    return try core.beginAgentSessionWithCancellation(vault: vaultRoot, cancellation: cancellation)
                }
            }.value

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                if case let .success(record) = snapshotResult {
                    await Task.detached {
                        _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                    }.value
                }
                return
            }

            let sessionRecord: AgentSessionInfo
            switch snapshotResult {
            case let .success(record):
                guard record.usable && record.state == "ready" else {
                    await Task.detached {
                        _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                    }.value
                    self.pendingInitialPrompt = nil
                    self.phase = .failed
                    self.errorMessage = L10n.string(
                        "Snapshot failed: %@. Agent was not started.",
                        L10n.string("This session has no complete snapshot and cannot be reviewed")
                    )
                    return
                }
                sessionRecord = record
            case let .failure(error):
                self.pendingInitialPrompt = nil
                let kind = AgentProtocolBridge.errorKind(of: error)
                if kind == "history.cancelled" || kind == "review.cancelled" {
                    self.phase = .idle
                } else {
                    self.phase = .failed
                    self.errorMessage = L10n.string(
                        "Snapshot failed: %@. Agent was not started.",
                        AgentProtocolBridge.localizeError(error)
                    )
                }
                return
            }

            // 快照硬闸门通过，记录本地会话 ID 并切入连接态。
            self.currentSessionID = sessionRecord.id
            self.activeBox.recordSnapshotReady(localSessionID: sessionRecord.id, core: core)
            self.phase = .connecting

            // 阶段 2：解析登录 PATH、可执行命令与内置 hortus MCP（存在性守卫）。
            let loginPath: String?
            if let loginOverride {
                loginPath = loginOverride
            } else {
                loginPath = await LoginShellEnvironment.resolvedPath()
            }
            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                await Task.detached {
                    _ = try? core.markAgentSession(id: sessionRecord.id, state: "cancelled", exitCode: nil)
                }.value
                return
            }

            let preparedConfigResult: Result<AgentSessionStartConfig, Error> = await Task.detached {
                Result {
                    let effectivePath = core.effectiveAgentPath(loginPath: loginPath)
                    let probe = core.probeAgentProfile(
                        command: profile.command,
                        args: profile.args,
                        adapter: profile.adapter,
                        loginPath: loginPath
                    )
                    let resolvedCLI: String?
                    switch cliOverride {
                    case .automatic:
                        resolvedCLI = CLIHelper.resolveExistingHortusCLI(effectivePath: effectivePath)
                    case let .forced(path):
                        resolvedCLI = path
                    }
                    return try AgentProtocolBridge.buildSessionStartConfig(
                        profile: profile,
                        resolvedExecutable: probe.executable,
                        vaultRoot: vaultRoot,
                        effectivePath: effectivePath,
                        hortusCLIPath: resolvedCLI,
                        permissionMode: chosenPermission
                    )
                }
            }.value

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

            let startConfig: AgentSessionStartConfig
            switch preparedConfigResult {
            case let .success(cfg):
                startConfig = cfg
                self.lastBuiltStartConfig = cfg
            case let .failure(error):
                await Task.detached {
                    _ = try? core.markAgentSession(id: sessionRecord.id, state: "cancelled", exitCode: nil)
                }.value
                self.pendingInitialPrompt = nil
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
                return
            }

            // 阶段 3：在后台启动或恢复协议会话。
            let connectResult: Result<(AgentRuntimeHandle, AgentSessionHandle), Error> = await Task.detached {
                Result {
                    let runtime = try factory.makeRuntime()
                    let handle: AgentSessionHandle
                    if let resumeExternalID {
                        handle = try runtime.resumeSession(config: startConfig, externalSessionId: resumeExternalID)
                    } else {
                        handle = try runtime.startSession(config: startConfig)
                    }
                    return (runtime, handle)
                }
            }.value

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                if case let .success((_, handle)) = connectResult {
                    await Task.detached {
                        try? handle.closeSession()
                        _ = try? core.markAgentSession(id: sessionRecord.id, state: "cancelled", exitCode: nil)
                    }.value
                }
                return
            }

            switch connectResult {
            case let .success((runtime, handle)):
                guard self.activeBox.attachLive(runtime: runtime, handle: handle) else {
                    await Task.detached {
                        try? handle.closeSession()
                        _ = try? core.markAgentSession(id: sessionRecord.id, state: "cancelled", exitCode: nil)
                    }.value
                    return
                }
                self.sessionPermissionMode = chosenPermission
                self.startEventPollLoop(handle: handle, generation: gen)
            case let .failure(error):
                await Task.detached {
                    _ = try? core.markAgentSession(id: sessionRecord.id, state: "cancelled", exitCode: nil)
                }.value
                self.pendingInitialPrompt = nil
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
            }
        }
    }

    private func startEventPollLoop(handle: AgentSessionHandle, generation: UInt64) {
        pollTask?.cancel()
        pollTask = Task.detached(priority: .userInitiated) { [weak self, handle] in
            while !Task.isCancelled {
                let events = handle.pollEvents(maxWaitMs: 100, batchWindowMs: 35)
                if !events.isEmpty {
                    let shouldContinue = await MainActor.run { [weak self] () -> Bool in
                        guard let self, self.sessionGeneration == generation else { return false }
                        self.handleEventBatch(events, handle: handle, generation: generation)
                        return self.sessionGeneration == generation
                    }
                    if !shouldContinue { break }
                    if events.contains(where: { if case .exited = $0 { return true }; return false }) {
                        break
                    }
                } else if handle.isClosed() {
                    await MainActor.run { [weak self] in
                        guard let self, self.sessionGeneration == generation else { return }
                        if self.phase != .exited && self.phase != .idle {
                            self.handleExited(code: nil, requested: false)
                        }
                    }
                    break
                }
                if self == nil { break }
            }
        }
    }

    private func submitTurnToHandle(_ handle: AgentSessionHandle, text: String, generation: UInt64) {
        Task.detached { [weak self] in
            do {
                let turnId = try handle.submitTurn(text: text)
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == generation else { return }
                    if self.activeTurnID == nil {
                        self.activeTurnID = turnId
                    }
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == generation else { return }
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                    if self.phase == .running {
                        self.phase = .ready
                    }
                }
            }
        }
    }

    // MARK: - Event Handling & Strict Timeline Segmentation (A6, A7)

    private func handleEventBatch(
        _ events: [AgentEventInfo],
        handle: AgentSessionHandle,
        generation: UInt64
    ) {
        for event in events {
            guard sessionGeneration == generation else { return }
            handleSingleEvent(event, handle: handle, generation: generation)
        }
        scrollToBottomRequest &+= 1
    }

    private func handleSingleEvent(
        _ event: AgentEventInfo,
        handle: AgentSessionHandle,
        generation: UInt64
    ) {
        switch event {
        case .controlsUpdated: break
        case let .ready(adapter, externalSessionId, sessionModel, turnModel, capabilities):
            self.sessionModel = sessionModel
            self.turnModel = turnModel
            self.capabilities = capabilities
            self.currentExternalSessionID = externalSessionId
            self.phase = .ready

            if let core = workspace?.core, let localID = currentSessionID {
                let adapterStr = AgentProtocolBridge.adapterName(adapter)
                Task.detached { [weak self] in
                    _ = try? core.bindAgentSessionExternalId(
                        id: localID,
                        adapter: adapterStr,
                        externalSessionId: externalSessionId
                    )
                    _ = try? core.markAgentSession(id: localID, state: "running", exitCode: nil)
                    await MainActor.run { [weak self] in
                        guard let self, self.sessionGeneration == generation else { return }
                        self.notifyChangesRefresh(immediate: true)
                    }
                }
            }

            if let initialPrompt = pendingInitialPrompt {
                pendingInitialPrompt = nil
                phase = .running
                submitTurnToHandle(handle, text: initialPrompt, generation: generation)
            }

        case let .turnStarted(turnId):
            sealOpenTailItems()
            activeTurnID = turnId
            turnUsage = nil
            turnLastAssistantSegmentID = nil
            phase = .running

        case let .textDelta(turnId, itemId, text):
            guard !text.isEmpty else { return }
            finalizeAndSealActiveTraceGroup()
            if let segID = activeTextSegmentID,
               let idx = timeline.firstIndex(where: { $0.id == segID }),
               case var .assistant(seg) = timeline[idx],
               seg.turnId == turnId {
                seg.text.append(text)
                seg.isStreaming = true
                timeline[idx] = .assistant(seg)
            } else {
                let seg = AgentAssistantSegment(
                    id: UUID(),
                    turnId: turnId,
                    itemId: itemId,
                    text: text,
                    isStreaming: true
                )
                timeline.append(.assistant(seg))
                activeTextSegmentID = seg.id
                turnLastAssistantSegmentID = seg.id
            }

        case let .thoughtDelta(turnId, itemId, text):
            guard !text.isEmpty else { return }
            // 过程事件立即封口当前正文段，保证思考过程严格位于后续最终回复上方。
            sealActiveTextSegment()
            let groupID = ensureActiveTraceGroup()
            let key = AgentItemKey(turnId: turnId, itemId: itemId)
            if let existing = thoughtLocations[key],
               existing.groupID == groupID,
               let gIdx = timeline.firstIndex(where: { $0.id == groupID }),
               case var .traceGroup(group) = timeline[gIdx],
               let sIdx = group.steps.firstIndex(where: { $0.id == existing.stepID }),
               case var .thought(step) = group.steps[sIdx] {
                step.text.append(text)
                group.steps[sIdx] = .thought(step)
                timeline[gIdx] = .traceGroup(group)
            } else if let gIdx = timeline.firstIndex(where: { $0.id == groupID }),
                      case var .traceGroup(group) = timeline[gIdx] {
                let step = AgentThoughtStep(id: UUID(), turnId: turnId, itemId: itemId, text: text)
                group.steps.append(.thought(step))
                group.latestTitle = L10n.string("Thinking")
                timeline[gIdx] = .traceGroup(group)
                thoughtLocations[key] = (groupID, step.id)
            }

        case let .toolUpdated(turnId, itemId, kind, title, status, structuredContent):
            // 工具事件立即封口当前正文段，避免 ACP 复用固定 ItemId 造成回复倒灌到工具上方。
            sealActiveTextSegment()
            let key = AgentItemKey(turnId: turnId, itemId: itemId)
            let formattedOutput = Self.formatStructuredContent(structuredContent)
            let trimmedTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedStatus = status?.trimmingCharacters(in: .whitespacesAndNewlines)

            if let existing = toolLocations[key],
               let gIdx = timeline.firstIndex(where: { $0.id == existing.groupID }),
               case var .traceGroup(group) = timeline[gIdx],
               let sIdx = group.steps.firstIndex(where: { $0.id == existing.stepID }),
               case var .tool(step) = group.steps[sIdx] {
                if let kind, !kind.isEmpty { step.kind = kind }
                if let trimmedTitle, !trimmedTitle.isEmpty {
                    step.title = trimmedTitle
                    if existing.groupID == activeTraceGroupID && !group.finalized {
                        group.latestTitle = trimmedTitle
                    }
                }
                if let trimmedStatus, !trimmedStatus.isEmpty {
                    step.rawStatus = trimmedStatus
                    step.statusTone = AgentToolStatusTone.classify(trimmedStatus)
                }
                if !formattedOutput.isEmpty {
                    step.output = formattedOutput
                }
                group.steps[sIdx] = .tool(step)
                timeline[gIdx] = .traceGroup(group)
            } else {
                let groupID = ensureActiveTraceGroup()
                if let gIdx = timeline.firstIndex(where: { $0.id == groupID }),
                   case var .traceGroup(group) = timeline[gIdx] {
                    let resolvedTitle = (trimmedTitle?.isEmpty == false ? trimmedTitle! : L10n.string("Tool Call"))
                    let resolvedStatus = trimmedStatus ?? ""
                    let step = AgentToolStep(
                        id: UUID(),
                        turnId: turnId,
                        itemId: itemId,
                        kind: kind,
                        title: resolvedTitle,
                        rawStatus: resolvedStatus,
                        statusTone: AgentToolStatusTone.classify(resolvedStatus),
                        output: formattedOutput
                    )
                    group.steps.append(.tool(step))
                    group.latestTitle = resolvedTitle
                    timeline[gIdx] = .traceGroup(group)
                    toolLocations[key] = (groupID, step.id)
                }
            }
            notifyChangesRefresh(immediate: false)

        case let .approvalRequested(approvalId, turnId, _, title, options):
            sealOpenTailItems()
            let item = AgentApprovalItem.make(
                approvalId: approvalId,
                turnId: turnId,
                title: title,
                options: options
            )
            if permissionMode == .autoApprove {
                hiddenAutoApprovals[approvalId] = item
            } else {
                timeline.append(.approval(item))
                approvalLocations[approvalId] = item.id
                phase = .awaitingApproval
            }

        case let .approvalResolved(approvalId, disposition):
            if var hidden = hiddenAutoApprovals.removeValue(forKey: approvalId) {
                if disposition != "allowed" {
                    hidden.submittedOrResolved = true
                    hidden.disposition = disposition
                    timeline.append(.approval(hidden))
                    approvalLocations[approvalId] = hidden.id
                }
            } else if let itemID = approvalLocations[approvalId],
                      let idx = timeline.firstIndex(where: { $0.id == itemID }),
                      case var .approval(item) = timeline[idx] {
                item.submittedOrResolved = true
                item.disposition = disposition
                timeline[idx] = .approval(item)
                if phase == .awaitingApproval && !hasPendingVisibleApproval() {
                    phase = activeTurnID != nil ? .running : .ready
                }
            }

        case let .usageUpdated(_, usage):
            turnUsage = usage

        case let .turnFinished(_, status, usage, resolvedModel):
            sealOpenTailItems()
            if let resolvedModel, !resolvedModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                turnModel = resolvedModel
            }
            let effectiveModel = resolvedModel ?? turnModel ?? sessionModel
            let effectiveUsage = usage ?? turnUsage
            let meta = AgentProtocolBridge.formatTurnMeta(
                model: effectiveModel,
                usage: effectiveUsage,
                status: status
            )
            if let segID = turnLastAssistantSegmentID,
               let idx = timeline.firstIndex(where: { $0.id == segID }),
               case var .assistant(seg) = timeline[idx] {
                seg.meta = meta
                timeline[idx] = .assistant(seg)
            }
            activeTurnID = nil
            turnUsage = nil
            if phase != .exited && phase != .failed {
                phase = .ready
            }
            notifyChangesRefresh(immediate: true)
            notifyCleanDocumentsRefresh()

        case let .error(code, stage, _):
            errorMessage = AgentProtocolBridge.localizeErrorKey(code)
            if stage == "connect" || activeBox.currentHandle() == nil {
                sealOpenTailItems()
                phase = .failed
            }

        case let .exited(code, _, requested, _):
            handleExited(code: code, requested: requested)
        }
    }

    private func handleExited(code: Int32?, requested: Bool) {
        sealOpenTailItems()
        collapseUnresolvedApprovalsAsCancelled()
        hiddenAutoApprovals.removeAll()
        activeTurnID = nil
        pendingInitialPrompt = nil
        phase = requested ? .idle : .exited

        if let record = activeBox.markExitedHandled() {
            let exitCode = code
            Task.detached { [weak self] in
                _ = try? record.core.markAgentSession(
                    id: record.localSessionID,
                    state: "exited",
                    exitCode: exitCode
                )
                await MainActor.run { [weak self] in
                    self?.notifyChangesRefresh(immediate: true)
                }
            }
        } else {
            notifyChangesRefresh(immediate: true)
        }
        notifyCleanDocumentsRefresh()
    }

    private func sealActiveTextSegment() {
        guard let segID = activeTextSegmentID else { return }
        if let idx = timeline.firstIndex(where: { $0.id == segID }),
           case var .assistant(seg) = timeline[idx],
           seg.isStreaming {
            seg.isStreaming = false
            timeline[idx] = .assistant(seg)
        }
        activeTextSegmentID = nil
    }

    private func sealOpenTailItems() {
        sealActiveTextSegment()
        finalizeAndSealActiveTraceGroup()
    }

    private func finalizeAndSealActiveTraceGroup() {
        guard let groupID = activeTraceGroupID else { return }
        if let idx = timeline.firstIndex(where: { $0.id == groupID }),
           case var .traceGroup(group) = timeline[idx] {
            group.finalize()
            timeline[idx] = .traceGroup(group)
        }
        activeTraceGroupID = nil
    }

    private func ensureActiveTraceGroup() -> UUID {
        if let groupID = activeTraceGroupID,
           timeline.contains(where: { $0.id == groupID }) {
            return groupID
        }
        let group = AgentTraceGroup(id: UUID())
        timeline.append(.traceGroup(group))
        activeTraceGroupID = group.id
        return group.id
    }

    private func hasPendingVisibleApproval() -> Bool {
        timeline.contains { item in
            if case let .approval(approval) = item {
                return approval.actionsVisible
            }
            return false
        }
    }

    private func collapseUnresolvedApprovalsAsCancelled() {
        for idx in timeline.indices {
            if case var .approval(item) = timeline[idx], item.disposition == nil {
                item.submittedOrResolved = true
                item.disposition = "cancelled"
                timeline[idx] = .approval(item)
            }
        }
    }

    // MARK: - Changes & Open Document Sync (A6)

    private func notifyChangesRefresh(immediate: Bool) {
        let now = ContinuousClock.now
        if immediate {
            throttledRefreshTask?.cancel()
            throttledRefreshTask = nil
            lastChangesRefreshAt = now
            performChangesRefresh()
            return
        }
        if let last = lastChangesRefreshAt {
            let elapsed = last.duration(to: now)
            if elapsed < toolRefreshThrottleInterval {
                guard throttledRefreshTask == nil else { return }
                let remaining = toolRefreshThrottleInterval - elapsed
                throttledRefreshTask = Task { [weak self] in
                    try? await Task.sleep(for: remaining)
                    guard !Task.isCancelled, let self else { return }
                    self.throttledRefreshTask = nil
                    self.lastChangesRefreshAt = .now
                    self.performChangesRefresh()
                }
                return
            }
        }
        lastChangesRefreshAt = now
        performChangesRefresh()
    }

    private func performChangesRefresh() {
        onChangesRefresh?()
        guard let workspace, workspace.root != nil else { return }
        let preferredID = currentSessionID
        Task { [weak workspace] in
            guard let workspace else { return }
            await workspace.changes.activate(preferred: preferredID)
        }
    }

    private func notifyCleanDocumentsRefresh() {
        onCleanDocumentsRefresh?()
        workspace?.refreshCleanOpenDocuments()
    }

    private static func formatStructuredContent(_ items: [String]) -> String {
        items
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .joined(separator: "\n")
    }
}
