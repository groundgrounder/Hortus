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
        if lower == "failed" || lower == "error" || lower == "denied" || lower == "declined" || lower == "rejected"
            || lower == "cancelled" || lower == "canceled" || lower == "aborted"
            || lower == "timeout" || lower == "timed_out" || lower == "expired" {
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

    @MainActor
    var displayStatus: String? {
        switch statusTone {
        case .none:
            return nil
        case .running:
            return "…"
        case .done:
            return "✓"
        case .error:
            let trimmed = rawStatus.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return nil }
            switch trimmed.lowercased() {
            case "failed", "error":
                return L10n.string("Failed")
            case "denied", "declined", "rejected":
                return L10n.string("Denied")
            case "cancelled", "canceled", "aborted":
                return L10n.string("Cancelled")
            case "timeout", "timed_out":
                return L10n.string("Timed Out")
            case "expired":
                return L10n.string("Expired")
            default:
                return trimmed
            }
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
        let denyIndex = specs.firstIndex(where: { $0.kind == .rejectOnce })
            ?? specs.firstIndex(where: { $0.kind == .rejectAlways })
        let alwaysIndex = specs.firstIndex(where: { $0.kind == .allowAlways })

        let allowControl: AgentApprovalControl? = allowIndex.map { idx in
            let trimmed = specs[idx].label.trimmingCharacters(in: .whitespacesAndNewlines)
            return AgentApprovalControl(
                id: "allow",
                role: .allow,
                label: trimmed.isEmpty ? L10n.string("Allow Once") : trimmed,
                decision: specs[idx].decision
            )
        }
        let denyControl: AgentApprovalControl = {
            if let idx = denyIndex {
                let trimmed = specs[idx].label.trimmingCharacters(in: .whitespacesAndNewlines)
                return AgentApprovalControl(
                    id: "deny",
                    role: .deny,
                    label: trimmed.isEmpty ? L10n.string("Deny") : trimmed,
                    decision: specs[idx].decision
                )
            }
            return AgentApprovalControl(
                id: "deny",
                role: .deny,
                label: L10n.string("Deny"),
                decision: .deny
            )
        }()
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

/// 线程安全持有活跃快照/建链取消令牌与协议句柄，供 `TerminationGate` 嵌套事件循环零 MainActor 依赖同步回收。
private final class ActiveAgentSessionBox: @unchecked Sendable {
    struct Snapshot {
        let handle: AgentPanelSession?
        let openInFlightGroup: DispatchGroup?
        let localSessionID: String?
        let core: WorkspaceCore?
        let shouldMarkCancelled: Bool
        let shouldMarkExited: Bool
    }

    private let lock = NSLock()
    private var cancellation: ReviewCancellation?
    private var openCancellation: AgentOpenCancellation?
    private var openInFlightGroup: DispatchGroup?
    private var handle: AgentPanelSession?
    private var localSessionID: String?
    private var core: WorkspaceCore?
    private var sessionStarted = false
    private var reusedExistingSession = false
    private var markedTerminal = false
    private var shuttingDown = false

    func beginAttempt(
        cancellation: ReviewCancellation,
        openCancellation: AgentOpenCancellation,
        reusedExistingSession: Bool = false
    ) {
        lock.lock()
        shuttingDown = false
        self.cancellation = cancellation
        self.openCancellation = openCancellation
        self.openInFlightGroup = nil
        self.handle = nil
        self.localSessionID = nil
        self.core = nil
        self.sessionStarted = false
        self.reusedExistingSession = reusedExistingSession
        self.markedTerminal = false
        lock.unlock()
    }

    func beginOpenInFlight(matching openCancellation: AgentOpenCancellation) -> DispatchGroup? {
        lock.lock()
        defer { lock.unlock() }
        guard !shuttingDown, self.openCancellation === openCancellation, !openCancellation.isCancelled() else {
            return nil
        }
        let group = DispatchGroup()
        group.enter()
        self.openInFlightGroup = group
        return group
    }

    func finishOpenInFlight(_ group: DispatchGroup) {
        lock.lock()
        if self.openInFlightGroup === group {
            self.openInFlightGroup = nil
        }
        lock.unlock()
        group.leave()
    }

    @discardableResult
    func recordSnapshotReady(
        localSessionID: String,
        core: WorkspaceCore,
        reusedExistingSession: Bool = false,
        matchingCancellation: ReviewCancellation? = nil
    ) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if let matchingCancellation, cancellation !== matchingCancellation { return false }
        self.localSessionID = localSessionID
        self.core = core
        self.reusedExistingSession = reusedExistingSession
        self.cancellation = nil
        return true
    }

    func setSnapshotCancellation(_ cancellation: ReviewCancellation) {
        lock.lock()
        self.cancellation = cancellation
        lock.unlock()
    }

    func attachLive(handle: AgentPanelSession) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if shuttingDown { return false }
        self.handle = handle
        self.sessionStarted = true
        self.cancellation = nil
        self.openCancellation = nil
        return true
    }

    func currentHandle() -> AgentPanelSession? {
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
        guard !markedTerminal else { return nil }
        markedTerminal = true
        handle = nil
        cancellation = nil
        openCancellation = nil
        guard let localSessionID, let core else { return nil }
        return (localSessionID, core)
    }

    func markTerminalHandled() {
        lock.lock()
        markedTerminal = true
        handle = nil
        localSessionID = nil
        core = nil
        cancellation = nil
        openCancellation = nil
        lock.unlock()
    }

    func takeForTeardown(shutdown: Bool) -> Snapshot {
        lock.lock()
        if shutdown {
            shuttingDown = true
        }
        let cancel = cancellation
        cancellation = nil
        let openCancel = openCancellation
        openCancellation = nil
        let inFlight = openInFlightGroup
        let snap = Snapshot(
            handle: handle,
            openInFlightGroup: inFlight,
            localSessionID: localSessionID,
            core: core,
            shouldMarkCancelled: !markedTerminal && localSessionID != nil && !sessionStarted && !reusedExistingSession,
            shouldMarkExited: !markedTerminal && localSessionID != nil && (sessionStarted || reusedExistingSession)
        )
        handle = nil
        localSessionID = nil
        core = nil
        markedTerminal = true
        lock.unlock()
        cancel?.cancel()
        openCancel?.cancel()
        return snap
    }
}

private final class AgentSessionPersistence: @unchecked Sendable {
    struct Transcript: Sendable {
        let core: WorkspaceCore
        let sessionID: String
        let json: String
        let version: UInt64
    }

    private let queue = DispatchQueue(label: "hortus.agent.persistence", qos: .userInitiated)
    @MainActor private var issuedVersions: [String: UInt64] = [:]
    // Only accessed on queue.
    private var savedVersions: [String: UInt64] = [:]

    @MainActor
    func transcript(core: WorkspaceCore, sessionID: String, json: String) -> Transcript {
        let version = issuedVersions[sessionID, default: 0] + 1
        issuedVersions[sessionID] = version
        return Transcript(core: core, sessionID: sessionID, json: json, version: version)
    }

    func enqueue(_ operation: @escaping @Sendable () -> Void) {
        queue.async(execute: operation)
    }

    @MainActor
    func perform<T: Sendable>(_ operation: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            enqueue { continuation.resume(returning: operation()) }
        }
    }

    @MainActor
    func flush() async {
        await perform {}
    }

    func save(_ transcript: Transcript?, onTruncated: (@Sendable (String) -> Void)? = nil) {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let transcript, transcript.version > savedVersions[transcript.sessionID, default: 0] else { return }
        if let truncated = try? transcript.core.saveAgentTranscriptBounded(
            id: transcript.sessionID,
            json: transcript.json
        ) {
            savedVersions[transcript.sessionID] = transcript.version
            if truncated {
                onTruncated?(transcript.sessionID)
            }
        }
    }
}

/// 脱敏本地对话记录结构：仅保存展示层消息流，严禁包含环境变量、代理凭据或原始协议帧。
private struct PersistedAgentTranscript: Codable, Equatable {
    static let currentVersion = 1
    static let maxToolOutputCharacters = 32_768

    struct Badge: Codable, Equatable {
        let kind: String
        let label: String
        let tooltip: String
    }

    struct UserItem: Codable, Equatable {
        let text: String
        let badges: [Badge]
    }

    struct ThoughtItem: Codable, Equatable {
        let text: String
    }

    struct ToolItem: Codable, Equatable {
        let kind: String?
        let title: String
        let status: String
        let output: String
    }

    enum TraceEntry: Codable, Equatable {
        case thought(ThoughtItem)
        case tool(ToolItem)
    }

    struct TraceGroupItem: Codable, Equatable {
        let steps: [TraceEntry]
        let latestTitle: String?
    }

    struct ApprovalItem: Codable, Equatable {
        let title: String
        let disposition: String
    }

    struct AssistantItem: Codable, Equatable {
        let text: String
        let meta: String
    }

    enum Entry: Codable, Equatable {
        case user(UserItem)
        case traceGroup(TraceGroupItem)
        case approval(ApprovalItem)
        case assistant(AssistantItem)
    }

    let version: Int
    let items: [Entry]
    let truncated: Bool?

    init(version: Int, items: [Entry], truncated: Bool? = nil) {
        self.version = version
        self.items = items
        self.truncated = truncated
    }
}

struct PersistedAgentProfileControls: Codable, Equatable, Sendable {
    var modelId: String?
    var thoughtLevelId: String?
    var displayName: String?
}

private struct AgentResumeTarget: Sendable {
    let localSessionID: String
    let externalSessionID: String
    let existingTitle: String?
    let preserveCurrentTimeline: Bool

    init(
        localSessionID: String,
        externalSessionID: String,
        existingTitle: String?,
        preserveCurrentTimeline: Bool = false
    ) {
        self.localSessionID = localSessionID
        self.externalSessionID = externalSessionID
        self.existingTitle = existingTitle
        self.preserveCurrentTimeline = preserveCurrentTimeline
    }
}

private struct PendingPromptSubmission {
    let timelineItemID: UUID
    let rawText: String
    let chips: [AgentContextChip]
    let previousTitle: String?
    let restoreDraftOnFailure: Bool
}

/// 窗口级原生 Agent 对话面板状态机。
@Observable @MainActor
final class AgentPanelModel {
    nonisolated static let profileControlsDefaultsKey = "HortusAgentProfileControls"
    @ObservationIgnored private let persistence = AgentSessionPersistence()

    private static let emptyControls = AgentSessionControlsInfo(
        models: [],
        thoughtLevels: [],
        currentModelId: nil,
        currentThoughtLevelId: nil,
        modelConfigId: nil,
        thoughtLevelConfigId: nil
    )

    weak var workspace: Workspace?

    var phase: AgentPanelPhase = .idle
    var structuredProfiles: [StructuredAgentProfileInfo] = []
    private(set) var apiProfiles: [ApiAgentProfileInfo] = []
    var profiles: [AgentPanelProfile] { structuredProfiles.map(AgentPanelProfile.cli) + apiProfiles.map(AgentPanelProfile.api) }
    var selectedProfileID: String?
    var permissionMode: AgentPermissionMode = .interactive
    var composerText: String = ""
    var contextChips: [AgentContextChip] = []
    var timeline: [AgentTimelineItem] = []
    var errorMessage: String?
    var transcriptTruncated = false
    var sessionResumeBlocked = false
    var recoverableSessions: [AgentSessionDetailInfo] = []
    var loadingHistory = false
    var historyItems: [AgentHistoryItemInfo] = []
    var historyQuery: String = ""
    var historyAdapterFilter: String? = nil
    var historyStateFilter: AgentHistoryStateFilter = .all
    var historyError: String? = nil
    var historyNotice: String? = nil
    var historyBusy = false
    var historyAvailableAdapters: [String] = []
    var historyPopoverPresented = false
    var pendingHistoryDeleteConfirmation: AgentHistoryDeleteConfirmation? = nil
    var pendingHistoryCleanupConfirmation: AgentHistoryCleanupConfirmation? = nil
    var focusInputRequest = 0
    var scrollToBottomRequest = 0
    var forceScrollToBottomRequest = 0

    var sessionControls: AgentSessionControlsInfo = AgentPanelModel.emptyControls
    var switchingModel = false
    var switchingThoughtLevel = false
    var refreshingApiModels = false

    private(set) var currentSessionID: String?
    private(set) var currentExternalSessionID: String?
    private(set) var currentSessionTitle: String?
    private(set) var currentSessionProfileID: String?
    private(set) var sessionModel: String?
    private(set) var turnModel: String?
    private(set) var capabilities: AgentCapabilitiesInfo?
    private(set) var activeTurnID: UInt64?
    private(set) var isPanelVisible = false

    /// 供单测或调试注入的依赖与观察钩子（默认均为生产行为）。
    @ObservationIgnored var autoPreConnectEnabled = true
    @ObservationIgnored var silentApiModelsRefreshEnabled = true
    @ObservationIgnored var runtimeFactory: any AgentRuntimeFactory = ProductionAgentRuntimeFactory()
    @ObservationIgnored var apiRuntimeFactory: any AgentApiRuntimeFactory = ProductionAgentApiRuntimeFactory()
    @ObservationIgnored var apiSecrets: any AgentApiSecretStore = FileAgentApiSecretStore.shared
    @ObservationIgnored var hortusCLIOverride: HortusCLIOverride = .automatic
    @ObservationIgnored var loginPathOverride: String?
    @ObservationIgnored var loginProxyEnvironmentOverride: [String: String]?
    @ObservationIgnored var systemProxyOverride: (@Sendable () -> ResolvedSystemProxy)?
    @ObservationIgnored var processEnvironmentOverride: [String: String]?
    @ObservationIgnored var snapshotBeginOverride: (@Sendable (String, ReviewCancellation) throws -> AgentSessionInfo)?
    @ObservationIgnored var onChangesRefresh: (() -> Void)?
    @ObservationIgnored var onCleanDocumentsRefresh: (() -> Void)?
    @ObservationIgnored var onPreConnectApprovalDenied: ((UInt64) -> Void)?
    @ObservationIgnored var toolRefreshThrottleInterval: Duration = .seconds(1)
    @ObservationIgnored private(set) var lastBuiltStartConfig: AgentSessionStartConfig?

    @ObservationIgnored private var sessionGeneration: UInt64 = 0
    @ObservationIgnored private var controlsRevision: UInt64 = 0
    @ObservationIgnored private var controlSelectionSerial: UInt64 = 0
    @ObservationIgnored private var submitTokenSerial: UInt64 = 0
    @ObservationIgnored private var pendingSubmitToken: UInt64?
    @ObservationIgnored private var pendingPromptSubmission: PendingPromptSubmission?
    @ObservationIgnored private let activeBox = ActiveAgentSessionBox()
    @ObservationIgnored private var currentSessionAdapter: String?
    @ObservationIgnored private var sessionPermissionMode: AgentPermissionMode?
    @ObservationIgnored private var connectedProfileSnapshot: AgentPanelProfile?
    @ObservationIgnored private var connectingProfileID: String?
    @ObservationIgnored private var connectingPermissionMode: AgentPermissionMode?
    @ObservationIgnored private var startupTask: Task<Void, Never>?
    @ObservationIgnored private var snapshotTask: Task<Void, Never>?
    @ObservationIgnored private var snapshotSerial: UInt64 = 0
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private var permissionSwitchTask: Task<Void, Never>?
    @ObservationIgnored private var permissionSwitchSerial: UInt64 = 0
    @ObservationIgnored private var throttledRefreshTask: Task<Void, Never>?
    @ObservationIgnored private var lastChangesRefreshAt: ContinuousClock.Instant?
    @ObservationIgnored private var pendingInitialPrompt: String?
    @ObservationIgnored private var lastKnownModelByProfile: [String: String] = [:]
    @ObservationIgnored private var apiModelsByProfile: [String: [String]] = [:]
    @ObservationIgnored private var apiModelsRefreshTask: Task<Void, Never>?
    @ObservationIgnored private var apiModelsRefreshCancellation: ApiRequestCancellation?
    @ObservationIgnored private var apiModelsRefreshSerial: UInt64 = 0
    @ObservationIgnored private var silentApiModelsTask: Task<Void, Never>?
    @ObservationIgnored private var silentApiModelsCancellation: ApiRequestCancellation?
    @ObservationIgnored private var pendingSilentApiRefresh: (profileID: String, connection: ApiConnectionConfigInfo, factory: any AgentApiRuntimeFactory, bridge: AgentApiSessionBridge, thoughtLevels: [AgentThoughtLevelOptionInfo], generation: UInt64)?
    @ObservationIgnored private var userDefaults: UserDefaults
    private var persistedControlsByProfile: [String: PersistedAgentProfileControls] = [:]
    @ObservationIgnored private var userSelectedControlsInSession = false
    @ObservationIgnored private var pendingDeferredControlRestore = false
    @ObservationIgnored private var appliedDeferredControlRestore = false
    @ObservationIgnored private var restoringControlsInFlight = false
    @ObservationIgnored private var loadedLocalTranscript = false
    @ObservationIgnored private var isResumingExistingSession = false
    @ObservationIgnored private var sessionResumeUnavailable = false
    @ObservationIgnored var historySearchGeneration: UInt64 = 0
    @ObservationIgnored var historySearchTask: Task<Void, Never>?
    @ObservationIgnored var historySearchCancellation: ReviewCancellation?

    init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
        self.persistedControlsByProfile = Self.loadPersistedControls(from: userDefaults)
    }

    func setUserDefaults(_ defaults: UserDefaults) {
        userDefaults = defaults
        persistedControlsByProfile = Self.loadPersistedControls(from: defaults)
        syncApiControlsIfIdle()
    }

    func syncApiModelsCache(_ cache: [String: [String]]) {
        var cleaned: [String: [String]] = [:]
        for (id, models) in cache {
            let normalized = AgentApiSessionBridge.normalizedModels(models)
            if !normalized.isEmpty {
                cleaned[id] = normalized
            }
        }
        apiModelsByProfile = cleaned
        if case let .api(bridge)? = activeBox.currentHandle(),
           bridge.handle.state() != "exited",
           let profileID = currentSessionProfileID,
           let models = cleaned[profileID] {
            let thoughtLevels = AgentApiSessionBridge.thoughtLevels()
            bridge.updateAvailableModels(models, thoughtLevels: thoughtLevels)
            sessionControls = bridge.controlsSnapshot()
            return
        }
        syncApiControlsIfIdle()
    }

    func applyApiModels(_ models: [String], for profileID: String) {
        let normalized = AgentApiSessionBridge.normalizedModels(models)
        guard !normalized.isEmpty else { return }
        apiModelsByProfile[profileID] = normalized
        if case let .api(bridge)? = activeBox.currentHandle(),
           bridge.handle.state() != "exited",
           currentSessionProfileID == profileID {
            let thoughtLevels = AgentApiSessionBridge.thoughtLevels()
            bridge.updateAvailableModels(normalized, thoughtLevels: thoughtLevels)
            sessionControls = bridge.controlsSnapshot()
            return
        }
        if activeBox.currentHandle() == nil || activeBox.currentHandle()?.isClosed() == true {
            if selectedProfile?.id == profileID {
                syncApiControlsIfIdle()
            }
        }
    }

    private func buildApiControls(
        for profile: ApiAgentProfileInfo,
        overrideModelId: String? = nil,
        overrideThoughtLevelId: String? = nil
    ) -> (controls: AgentSessionControlsInfo, modelId: String, availableModels: [String], effort: String?) {
        let thoughtLevels = AgentApiSessionBridge.thoughtLevels()
        let persisted = persistedControls(for: profile.id)

        let rawModel = overrideModelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let persistedModel = persisted?.modelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedModel: String
        if let rawModel, !rawModel.isEmpty {
            resolvedModel = rawModel
        } else if let persistedModel, !persistedModel.isEmpty {
            resolvedModel = persistedModel
        } else {
            resolvedModel = profile.model.trimmingCharacters(in: .whitespacesAndNewlines)
        }

        let availableIDs = AgentApiSessionBridge.resolvedModelIDs(
            for: profile,
            cachedModels: apiModelsByProfile[profile.id],
            selectedModel: resolvedModel
        )
        let options = AgentApiSessionBridge.buildModelOptions(
            availableModels: availableIDs,
            currentModel: resolvedModel,
            thoughtLevels: thoughtLevels
        )

        let rawEffort = overrideThoughtLevelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let persistedEffort = persisted?.thoughtLevelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let profileEffort = profile.reasoningEffort?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedThoughtLevelID: String
        if let rawEffort, !rawEffort.isEmpty {
            resolvedThoughtLevelID = rawEffort
        } else if let persistedEffort, !persistedEffort.isEmpty {
            resolvedThoughtLevelID = persistedEffort
        } else if let profileEffort, !profileEffort.isEmpty {
            resolvedThoughtLevelID = profileEffort
        } else {
            resolvedThoughtLevelID = "default"
        }

        let controls = AgentSessionControlsInfo(
            models: options,
            thoughtLevels: thoughtLevels,
            currentModelId: resolvedModel.isEmpty ? nil : resolvedModel,
            currentThoughtLevelId: resolvedThoughtLevelID,
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        )
        let wireEffort = resolvedThoughtLevelID == "default" ? nil : resolvedThoughtLevelID
        return (controls, resolvedModel, availableIDs, wireEffort)
    }

    private func syncApiControlsIfIdle() {
        if let handle = activeBox.currentHandle(), !handle.isClosed() {
            return
        }
        guard let api = selectedProfile?.apiProfile else {
            if !sessionControls.models.isEmpty || !sessionControls.thoughtLevels.isEmpty {
                sessionControls = Self.emptyControls
            }
            return
        }
        let built = buildApiControls(for: api)
        controlsRevision &+= 1
        sessionControls = built.controls
    }

    private func updateIdleApiControls(
        profile: ApiAgentProfileInfo,
        modelId: String?,
        thoughtLevelId: String?
    ) {
        let currentModel = modelId ?? sessionControls.currentModelId
        let currentThought = thoughtLevelId ?? sessionControls.currentThoughtLevelId
        let built = buildApiControls(
            for: profile,
            overrideModelId: currentModel,
            overrideThoughtLevelId: currentThought
        )
        controlsRevision &+= 1
        sessionControls = built.controls
        errorMessage = nil
        recordUserConfirmedControls(
            profileID: profile.id,
            controls: built.controls,
            fallbackModelId: modelId,
            fallbackThoughtLevelId: thoughtLevelId
        )
        if let model = built.controls.currentModelId, !model.isEmpty {
            lastKnownModelByProfile[profile.id] = model
        }
    }

    private func cancelApiModelsRefresh() {
        apiModelsRefreshSerial &+= 1
        apiModelsRefreshCancellation?.cancel()
        apiModelsRefreshTask?.cancel()
        apiModelsRefreshCancellation = nil
        apiModelsRefreshTask = nil
        refreshingApiModels = false
    }

    private func cancelSilentApiModelsRefresh() {
        pendingSilentApiRefresh = nil
        silentApiModelsCancellation?.cancel()
        silentApiModelsTask?.cancel()
        silentApiModelsCancellation = nil
        silentApiModelsTask = nil
    }

    func refreshApiModels() {
        guard let api = selectedProfile?.apiProfile else { return }
        cancelApiModelsRefresh()
        apiModelsRefreshSerial &+= 1
        let serial = apiModelsRefreshSerial
        let cancellation = ApiRequestCancellation()
        apiModelsRefreshCancellation = cancellation
        refreshingApiModels = true
        errorMessage = nil
        let profileID = api.id
        let secrets = apiSecrets
        let factory = apiRuntimeFactory
        apiModelsRefreshTask = Task { [weak self] in
            let result = await Task.detached {
                Result {
                    let key = try secrets.readKey(profileID: profileID)
                    let connection = try AgentApiConfiguration.connection(for: api, key: key)
                    let runtime = try factory.makeRuntime()
                    return try runtime.listApiModels(config: connection, cancellation: cancellation).models
                }
            }.value
            guard let self,
                  !Task.isCancelled,
                  self.apiModelsRefreshSerial == serial,
                  self.apiModelsRefreshCancellation === cancellation else { return }
            self.apiModelsRefreshCancellation = nil
            self.apiModelsRefreshTask = nil
            self.refreshingApiModels = false
            switch result {
            case let .success(rawModels):
                let normalized = AgentApiSessionBridge.normalizedModels(rawModels)
                guard !normalized.isEmpty else { return }
                self.applyApiModels(normalized, for: profileID)
                self.workspace?.application?.applyApiModels(normalized, for: profileID)
            case let .failure(error):
                self.errorMessage = AgentApiConfiguration.errorMessage(error)
            }
        }
    }

    private func triggerPendingSilentApiModelsRefreshIfNeeded(generation: UInt64) {
        guard silentApiModelsRefreshEnabled,
              let pending = pendingSilentApiRefresh,
              pending.generation == generation else {
            return
        }
        pendingSilentApiRefresh = nil
        startSilentApiModelsRefresh(
            profileID: pending.profileID,
            connection: pending.connection,
            factory: pending.factory,
            bridge: pending.bridge,
            thoughtLevels: pending.thoughtLevels,
            generation: pending.generation
        )
    }

    private func startSilentApiModelsRefresh(
        profileID: String,
        connection: ApiConnectionConfigInfo,
        factory: any AgentApiRuntimeFactory,
        bridge: AgentApiSessionBridge,
        thoughtLevels: [AgentThoughtLevelOptionInfo],
        generation: UInt64
    ) {
        cancelSilentApiModelsRefresh()
        let cancellation = ApiRequestCancellation()
        silentApiModelsCancellation = cancellation
        silentApiModelsTask = Task { [weak self, bridge] in
            let result = await Task.detached {
                Result {
                    let runtime = try factory.makeRuntime()
                    return try runtime.listApiModels(config: connection, cancellation: cancellation).models
                }
            }.value
            guard let self,
                  !Task.isCancelled,
                  self.sessionGeneration == generation,
                  self.silentApiModelsCancellation === cancellation else { return }
            self.silentApiModelsCancellation = nil
            self.silentApiModelsTask = nil
            guard case let .success(rawModels) = result else { return }
            let normalized = AgentApiSessionBridge.normalizedModels(rawModels)
            guard !normalized.isEmpty else { return }
            self.apiModelsByProfile[profileID] = normalized
            bridge.updateAvailableModels(normalized, thoughtLevels: thoughtLevels)
            if self.currentSessionProfileID == profileID {
                self.sessionControls = bridge.controlsSnapshot()
            }
            self.workspace?.application?.applyApiModels(normalized, for: profileID)
        }
    }

    func persistedControls(for profileID: String?) -> PersistedAgentProfileControls? {
        guard let profileID = profileID?.trimmingCharacters(in: .whitespacesAndNewlines),
              !profileID.isEmpty else { return nil }
        return persistedControlsByProfile[profileID]
    }

    private static func loadPersistedControls(from defaults: UserDefaults) -> [String: PersistedAgentProfileControls] {
        guard let data = defaults.data(forKey: profileControlsDefaultsKey),
              let decoded = try? JSONDecoder().decode([String: PersistedAgentProfileControls].self, from: data) else {
            return [:]
        }
        return decoded
    }

    private func savePersistedControls() {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        if let data = try? encoder.encode(persistedControlsByProfile) {
            userDefaults.set(data, forKey: Self.profileControlsDefaultsKey)
        }
    }

    private static func resolvedModelDisplayName(
        modelId: String,
        in controls: AgentSessionControlsInfo
    ) -> String {
        if let option = controls.models.first(where: { $0.id == modelId }) {
            let trimmed = option.name.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? modelId : trimmed
        }
        return modelId
    }

    private func recordUserConfirmedControls(
        profileID: String?,
        controls: AgentSessionControlsInfo,
        fallbackModelId: String? = nil,
        fallbackThoughtLevelId: String? = nil
    ) {
        guard let profileID = profileID?.trimmingCharacters(in: .whitespacesAndNewlines),
              !profileID.isEmpty else { return }
        var store = Self.loadPersistedControls(from: userDefaults)
        var entry = store[profileID] ?? PersistedAgentProfileControls()

        let confirmedModelID = controls.currentModelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedModelID = (confirmedModelID?.isEmpty == false ? confirmedModelID : nil)
            ?? fallbackModelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let modelID = resolvedModelID, !modelID.isEmpty {
            entry.modelId = modelID
            entry.displayName = Self.resolvedModelDisplayName(modelId: modelID, in: controls)
        }

        let confirmedLevelID = controls.currentThoughtLevelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let levelID = confirmedLevelID, !levelID.isEmpty {
            entry.thoughtLevelId = levelID
        } else if let fallbackThoughtLevelId = fallbackThoughtLevelId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !fallbackThoughtLevelId.isEmpty {
            entry.thoughtLevelId = fallbackThoughtLevelId
        } else if controls.thoughtLevels.isEmpty && fallbackThoughtLevelId == nil && fallbackModelId != nil {
            entry.thoughtLevelId = nil
        }

        store[profileID] = entry
        persistedControlsByProfile = store
        savePersistedControls()
    }

    nonisolated private static func restorePreferredControlsOnBackground(
        handle: AgentSessionHandle,
        preference: PersistedAgentProfileControls?
    ) -> (controls: AgentSessionControlsInfo, evaluatedCatalog: Bool, hitTurnBusy: Bool) {
        var controls = handle.controls()
        guard !controls.models.isEmpty || !controls.thoughtLevels.isEmpty else {
            return (controls, false, false)
        }
        guard let preference else {
            return (controls, true, false)
        }

        var hitTurnBusy = false

        if let savedModelID = preference.modelId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !savedModelID.isEmpty,
           controls.models.contains(where: { $0.id == savedModelID }),
           controls.currentModelId != savedModelID {
            do {
                try handle.setModel(modelId: savedModelID)
                controls = handle.controls()
            } catch {
                if AgentProtocolBridge.errorKind(of: error) == "agent.turn_busy" {
                    hitTurnBusy = true
                }
                controls = handle.controls()
            }
        }

        if !hitTurnBusy,
           let savedThoughtID = preference.thoughtLevelId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !savedThoughtID.isEmpty,
           controls.thoughtLevels.contains(where: { $0.id == savedThoughtID }),
           controls.currentThoughtLevelId != savedThoughtID {
            do {
                try handle.setThoughtLevel(levelId: savedThoughtID)
                controls = handle.controls()
            } catch {
                if AgentProtocolBridge.errorKind(of: error) == "agent.turn_busy" {
                    hitTurnBusy = true
                }
                controls = handle.controls()
            }
        }

        return (controls, true, hitTurnBusy)
    }

    private func maybeRestoreDeferredControls(handle: AgentPanelSession, generation: UInt64) {
        guard case let .cli(_, handle) = handle else { return }
        guard !isResumingExistingSession,
              !userSelectedControlsInSession,
              !appliedDeferredControlRestore,
              !restoringControlsInFlight else { return }
        guard !sessionControls.models.isEmpty || !sessionControls.thoughtLevels.isEmpty else { return }

        let profileID = currentSessionProfileID ?? selectedProfile?.id
        guard let preference = persistedControls(for: profileID) else {
            appliedDeferredControlRestore = true
            pendingDeferredControlRestore = false
            return
        }

        let savedThoughtID = preference.thoughtLevelId?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let hasSavedThought = savedThoughtID.map { !$0.isEmpty } ?? false
        let waitingForThoughtCatalog = hasSavedThought && sessionControls.thoughtLevels.isEmpty

        let needsModelSwitch = preference.modelId
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap { savedID -> Bool? in
                guard !savedID.isEmpty else { return nil }
                return sessionControls.models.contains(where: { $0.id == savedID })
                    && sessionControls.currentModelId != savedID
            } ?? false
        let needsThoughtSwitch = savedThoughtID
            .flatMap { savedID -> Bool? in
                guard !savedID.isEmpty else { return nil }
                return sessionControls.thoughtLevels.contains(where: { $0.id == savedID })
                    && sessionControls.currentThoughtLevelId != savedID
            } ?? false

        guard needsModelSwitch || needsThoughtSwitch else {
            if waitingForThoughtCatalog {
                pendingDeferredControlRestore = true
            } else {
                appliedDeferredControlRestore = true
                pendingDeferredControlRestore = false
            }
            return
        }

        guard phase == .ready && !phase.isBusy && !switchingModel && !switchingThoughtLevel else {
            pendingDeferredControlRestore = true
            return
        }

        pendingDeferredControlRestore = false
        restoringControlsInFlight = true
        let expectedSelectionSerial = controlSelectionSerial
        Task.detached { [weak self, handle] in
            let restored = Self.restorePreferredControlsOnBackground(handle: handle, preference: preference)
            await MainActor.run { [weak self] in
                guard let self, self.sessionGeneration == generation else { return }
                self.restoringControlsInFlight = false
                if restored.hitTurnBusy {
                    if !self.userSelectedControlsInSession && self.controlSelectionSerial == expectedSelectionSerial {
                        self.pendingDeferredControlRestore = true
                    }
                    return
                }
                if waitingForThoughtCatalog {
                    self.pendingDeferredControlRestore = true
                } else {
                    self.appliedDeferredControlRestore = true
                    self.pendingDeferredControlRestore = false
                }
                if !self.userSelectedControlsInSession && self.controlSelectionSerial == expectedSelectionSerial {
                    self.applySessionControls(restored.controls)
                }
            }
        }
    }

    private static func supportsHotPermissionSwitch(
        from current: AgentPermissionMode?,
        to target: AgentPermissionMode
    ) -> Bool {
        guard let current else { return false }
        return (current == .interactive || current == .autoApprove)
            && (target == .interactive || target == .autoApprove)
    }

    @ObservationIgnored private var activeTextSegmentID: UUID?
    @ObservationIgnored private var activeTraceGroupID: UUID?
    @ObservationIgnored private var turnLastAssistantSegmentID: UUID?
    @ObservationIgnored private var turnUsage: AgentUsageInfo?
    @ObservationIgnored private var sessionUsage: AgentUsageInfo?
    @ObservationIgnored private var thoughtLocations: [AgentItemKey: (groupID: UUID, stepID: UUID)] = [:]
    @ObservationIgnored private var toolLocations: [AgentItemKey: (groupID: UUID, stepID: UUID)] = [:]
    @ObservationIgnored private var approvalLocations: [UInt64: UUID] = [:]
    @ObservationIgnored private var hiddenAutoApprovals: [UInt64: AgentApprovalItem] = [:]

    var hasBoundSession: Bool {
        currentSessionID != nil && currentExternalSessionID != nil
    }

    var needsNewSessionAction: Bool {
        sessionResumeBlocked
    }

    var selectedProfile: AgentPanelProfile? {
        if let selectedProfileID, let selected = profiles.first(where: { $0.id == selectedProfileID }) {
            return selected
        }
        return profiles.first
    }

    var availableModels: [AgentModelOptionInfo] {
        sessionControls.models
    }

    var availableThoughtLevels: [AgentThoughtLevelOptionInfo] {
        sessionControls.thoughtLevels
    }

    var hasActiveSessionHandle: Bool {
        activeBox.currentHandle() != nil
    }

    var canSwitchControls: Bool {
        activeBox.currentHandle() != nil
            && phase == .ready
            && !phase.isBusy
            && !switchingModel
            && !switchingThoughtLevel
    }

    var currentModelDisplayName: String {
        if let modelID = sessionControls.currentModelId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !modelID.isEmpty {
            return Self.resolvedModelDisplayName(modelId: modelID, in: sessionControls)
        }
        if let confirmed = (turnModel ?? sessionModel)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !confirmed.isEmpty {
            return confirmed
        }
        if let api = selectedProfile?.apiProfile { return api.model }
        if let profileID = selectedProfile?.id {
            if let persisted = persistedControlsByProfile[profileID] {
                if let displayName = persisted.displayName?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !displayName.isEmpty {
                    return displayName
                }
                if let modelID = persisted.modelId?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !modelID.isEmpty {
                    return modelID
                }
            }
            if let remembered = lastKnownModelByProfile[profileID],
               !remembered.isEmpty {
                return remembered
            }
        }
        return L10n.string("Default")
    }

    var currentThoughtLevelDisplayName: String? {
        guard !sessionControls.thoughtLevels.isEmpty else { return nil }
        if let levelID = sessionControls.currentThoughtLevelId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !levelID.isEmpty {
            if let option = sessionControls.thoughtLevels.first(where: { $0.id == levelID }) {
                return AgentProtocolBridge.rawThoughtLevelDisplayName(id: option.id, name: option.name)
            }
            return AgentProtocolBridge.rawThoughtLevelDisplayName(id: levelID, name: levelID)
        }
        return L10n.string("Default")
    }

    /// 后台预连接中且尚未排队首条消息：允许用户直接输入并提前发送，按钮保持发送态而非停止态。
    var isPreConnectingWithoutPendingPrompt: Bool {
        phase == .connecting
            && currentSessionID == nil
            && pendingInitialPrompt == nil
            && !isResumingExistingSession
    }

    var canSend: Bool {
        workspace?.root != nil
            && selectedProfile != nil
            && (!phase.isBusy || isPreConnectingWithoutPendingPrompt)
            && !composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var isStopAction: Bool {
        phase.isBusy && !isPreConnectingWithoutPendingPrompt
    }

    var hasActiveTurn: Bool { isStopAction }
    var canCancelWithEscape: Bool { hasActiveTurn && phase != .cancelling }

    var canRetryConnection: Bool {
        workspace?.root != nil
            && selectedProfile != nil
            && !hasActiveSessionHandle
            && startupTask == nil
            && !sessionResumeUnavailable
            && (phase == .failed || phase == .exited)
    }

    /// 悬停提示展示完整状态与引擎真实确认的模型名（缺失不杜撰）。
    var statusTooltip: String {
        let base = phase.localizedLabel
        let model = (turnModel ?? sessionModel ?? sessionControls.currentModelId)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if let model, !model.isEmpty {
            return "\(base) · \(model)"
        }
        return base
    }

    // MARK: - Live Controls (Model & Thought Level)

    func applySessionControls(_ controls: AgentSessionControlsInfo) {
        let previousModelID = sessionControls.currentModelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        controlsRevision &+= 1
        sessionControls = controls
        let nextModelID = controls.currentModelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        if previousModelID != nextModelID {
            turnModel = nil
        }
        if let modelID = nextModelID, !modelID.isEmpty {
            sessionModel = modelID
            let displayName = Self.resolvedModelDisplayName(modelId: modelID, in: controls)
            if let profileID = currentSessionProfileID ?? selectedProfile?.id {
                lastKnownModelByProfile[profileID] = displayName
            }
        }
    }

    func selectModel(_ modelId: String) {
        let trimmed = modelId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if phase.isBusy {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.turn_busy")
            return
        }
        guard let handle = activeBox.currentHandle(), !handle.isClosed() else {
            guard let api = selectedProfile?.apiProfile else { return }
            if sessionControls.currentModelId == trimmed { return }
            updateIdleApiControls(profile: api, modelId: trimmed, thoughtLevelId: nil)
            return
        }
        guard !switchingModel && !switchingThoughtLevel && !restoringControlsInFlight else { return }
        if sessionControls.currentModelId == trimmed { return }

        switchingModel = true
        userSelectedControlsInSession = true
        pendingDeferredControlRestore = false
        controlSelectionSerial &+= 1
        errorMessage = nil
        let gen = sessionGeneration
        let profileID = currentSessionProfileID ?? selectedProfile?.id
        Task.detached { [weak self, handle] in
            do {
                try handle.setModel(modelId: trimmed)
                let confirmed = handle.controls()
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    self.switchingModel = false
                    self.applySessionControls(confirmed)
                    self.recordUserConfirmedControls(
                        profileID: profileID,
                        controls: confirmed,
                        fallbackModelId: trimmed
                    )
                }
            } catch {
                let confirmed = handle.controls()
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    self.switchingModel = false
                    self.applySessionControls(confirmed)
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                }
            }
        }
    }

    func selectThoughtLevel(_ levelId: String) {
        let trimmed = levelId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if phase.isBusy {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.turn_busy")
            return
        }
        guard let handle = activeBox.currentHandle(), !handle.isClosed() else {
            guard let api = selectedProfile?.apiProfile else { return }
            if sessionControls.currentThoughtLevelId == trimmed { return }
            updateIdleApiControls(profile: api, modelId: nil, thoughtLevelId: trimmed)
            return
        }
        guard !switchingModel && !switchingThoughtLevel && !restoringControlsInFlight else { return }
        if sessionControls.currentThoughtLevelId == trimmed { return }

        switchingThoughtLevel = true
        userSelectedControlsInSession = true
        pendingDeferredControlRestore = false
        controlSelectionSerial &+= 1
        errorMessage = nil
        let gen = sessionGeneration
        let profileID = currentSessionProfileID ?? selectedProfile?.id
        Task.detached { [weak self, handle] in
            do {
                try handle.setThoughtLevel(levelId: trimmed)
                let confirmed = handle.controls()
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    self.switchingThoughtLevel = false
                    self.applySessionControls(confirmed)
                    self.recordUserConfirmedControls(
                        profileID: profileID,
                        controls: confirmed,
                        fallbackThoughtLevelId: trimmed
                    )
                }
            } catch {
                let confirmed = handle.controls()
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    self.switchingThoughtLevel = false
                    self.applySessionControls(confirmed)
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                }
            }
        }
    }

    // MARK: - Profile & Vault Synchronization + Visibility Auto Pre-Connect

    func setPanelVisible(_ visible: Bool) {
        isPanelVisible = visible
        if visible {
            preConnectIfNeeded()
        }
    }

    /// 仅当面板可见、已有打开文件夹和可用配置档、无活跃句柄且不在运行/失败阻断态时，
    /// 后台预连接 CLI 完成握手并拉取模型与思考档位，绝不创建快照或历史记录。
    func preConnectIfNeeded() {
        guard autoPreConnectEnabled, isPanelVisible else { return }
        guard workspace?.root != nil, workspace?.core != nil else { return }
        guard case let .cli(profile)? = selectedProfile else { return }
        guard activeBox.currentHandle() == nil, startupTask == nil else { return }
        guard phase == .idle else { return }
        startPreConnectFlow(profile: profile)
    }

    /// 连接失败或意外退出后的显式重试入口（绝不自动死循环重试；已绑定会话必须原位恢复）。
    func retryConnection() {
        guard workspace?.root != nil, workspace?.core != nil else { return }
        guard let profile = selectedProfile else { return }
        guard activeBox.currentHandle() == nil, startupTask == nil else { return }
        guard phase == .failed || phase == .exited || phase == .idle else { return }
        if hasBoundSession {
            guard canResumeBoundSession(with: profile) else {
                blockResumeWithNewSessionGuidance()
                return
            }
            guard let localID = currentSessionID, let externalID = currentExternalSessionID else { return }
            errorMessage = nil
            sessionResumeBlocked = false
            startSessionFlow(
                profile: profile,
                resumeTarget: AgentResumeTarget(
                    localSessionID: localID,
                    externalSessionID: externalID,
                    existingTitle: currentSessionTitle,
                    preserveCurrentTimeline: true
                ),
                initialPrompt: nil,
                previousTranscript: nil
            )
            return
        }
        errorMessage = nil
        sessionResumeBlocked = false
        phase = .idle
        switch profile {
        case let .cli(cli): startPreConnectFlow(profile: cli)
        case .api: startSessionFlow(profile: profile, resumeTarget: nil, initialPrompt: nil)
        }
    }

    private static func profileRuntimeConfigChanged(
        _ old: AgentPanelProfile?,
        _ new: AgentPanelProfile?
    ) -> Bool {
        guard case let .cli(lhs)? = old, case let .cli(rhs)? = new else {
            return old?.id != new?.id || old?.adapter != new?.adapter || old?.apiProfile != new?.apiProfile
        }
        return lhs.command != rhs.command
            || lhs.args != rhs.args
            || AgentProtocolBridge.normalizedAdapter(lhs.adapter) != AgentProtocolBridge.normalizedAdapter(rhs.adapter)
            || lhs.homeMode != rhs.homeMode
            || lhs.env != rhs.env
            || lhs.envUnset != rhs.envUnset
            || lhs.proxyMode != rhs.proxyMode
            || lhs.proxyUrl != rhs.proxyUrl
            || lhs.proxyProfile != rhs.proxyProfile
    }

    func syncProfiles(_ allProfiles: [StructuredAgentProfileInfo], apiProfiles: [ApiAgentProfileInfo]? = nil,
                      defaultProfile: String?) {
        let previousSelected = selectedProfile
        let previousID = selectedProfileID
        let previousApiByID = Dictionary(uniqueKeysWithValues: self.apiProfiles.map { ($0.id, $0) })
        structuredProfiles = allProfiles.filter { AgentProtocolBridge.isStructuredProfile($0) }
        if let apiProfiles {
            self.apiProfiles = apiProfiles
            var persistedChanged = false
            var selectedConnectionChanged = false
            for next in apiProfiles {
                guard let prev = previousApiByID[next.id] else { continue }
                let endpointChanged = prev.format != next.format || prev.baseUrl != next.baseUrl
                let connectionChanged = endpointChanged
                    || prev.proxyMode != next.proxyMode
                    || prev.proxyUrl != next.proxyUrl
                if connectionChanged && next.id == previousID {
                    selectedConnectionChanged = true
                }
                if endpointChanged {
                    apiModelsByProfile.removeValue(forKey: next.id)
                }
                guard var entry = persistedControlsByProfile[next.id] else { continue }
                if endpointChanged || prev.model != next.model {
                    entry.modelId = nil
                    entry.displayName = nil
                    persistedChanged = true
                }
                if endpointChanged || prev.reasoningEffort != next.reasoningEffort {
                    entry.thoughtLevelId = nil
                    persistedChanged = true
                }
                if entry.modelId == nil && entry.thoughtLevelId == nil {
                    persistedControlsByProfile.removeValue(forKey: next.id)
                } else {
                    persistedControlsByProfile[next.id] = entry
                }
            }
            if selectedConnectionChanged {
                cancelApiModelsRefresh()
                cancelSilentApiModelsRefresh()
            }
            if persistedChanged {
                savePersistedControls()
            }
        }
        let filtered = profiles
        let matchedCurrent = previousID.flatMap { id in filtered.first(where: { $0.id == id }) }
        if let matchedCurrent {
            selectedProfileID = matchedCurrent.id
        } else if let defaultProfile,
                  filtered.contains(where: { $0.id == defaultProfile }) {
            selectedProfileID = defaultProfile
        } else {
            selectedProfileID = filtered.first?.id
        }

        let updatedSelected = selectedProfile
        let profileDeleted = previousID != nil && matchedCurrent == nil
        let runtimeChanged = profileDeleted
            || Self.profileRuntimeConfigChanged(connectedProfileSnapshot ?? previousSelected, updatedSelected)
        let isIdlePreConnect = currentSessionID == nil
            && !hasBoundSession
            && (isPreConnectingWithoutPendingPrompt || (activeBox.currentHandle() != nil && !phase.isBusy))

        if runtimeChanged && isIdlePreConnect {
            Task { [weak self] in
                guard let self else { return }
                let teardownGen = await self.stopActiveSessionKeepingTimeline(resetFailed: true)
                guard self.sessionGeneration == teardownGen else { return }
                self.preConnectIfNeeded()
            }
            return
        }

        if phase == .failed && !hasBoundSession && runtimeChanged {
            errorMessage = nil
            sessionResumeBlocked = false
            phase = .idle
        }
        syncApiControlsIfIdle()
        preConnectIfNeeded()
    }

    func selectProfile(_ id: String) {
        guard profiles.contains(where: { $0.id == id }) else { return }
        if selectedProfileID == id { return }
        cancelApiModelsRefresh()
        selectedProfileID = id
        if hasBoundSession {
            if id == currentSessionProfileID && !sessionResumeUnavailable {
                sessionResumeBlocked = false
            }
            return
        }
        if activeBox.currentHandle() == nil || activeBox.currentHandle()?.isClosed() == true {
            syncApiControlsIfIdle()
        }
        let shouldRecycle = (activeBox.currentHandle() != nil && !phase.isBusy)
            || isPreConnectingWithoutPendingPrompt
            || phase == .failed
            || phase == .exited
        if shouldRecycle {
            Task { [weak self] in
                guard let self else { return }
                let teardownGen = await self.stopActiveSessionKeepingTimeline(resetFailed: true)
                guard self.sessionGeneration == teardownGen else { return }
                self.preConnectIfNeeded()
            }
        } else {
            preConnectIfNeeded()
        }
    }

    private func canResumeBoundSession(with profile: AgentPanelProfile) -> Bool {
        if sessionResumeUnavailable { return false }
        if let boundProfileID = currentSessionProfileID, profile.id != boundProfileID {
            return false
        }
        if let boundAdapter = currentSessionAdapter,
           profile.adapter != boundAdapter {
            return false
        }
        if let caps = capabilities, !caps.loadSession && !caps.resumeSession {
            return false
        }
        return true
    }

    private func blockResumeWithNewSessionGuidance(message: String? = nil) {
        sessionResumeBlocked = true
        errorMessage = message ?? L10n.string("The previous session ended and cannot be resumed. Start a new session to continue.")
    }

    private func revealHiddenAutoApprovals() {
        guard !hiddenAutoApprovals.isEmpty else { return }
        sealOpenTailItems()
        let ordered = hiddenAutoApprovals.values.sorted { $0.approvalId < $1.approvalId }
        hiddenAutoApprovals.removeAll()
        for item in ordered {
            timeline.append(.approval(item))
            approvalLocations[item.approvalId] = item.id
        }
        if phase != .cancelling && phase != .exited && phase != .failed {
            phase = .awaitingApproval
        }
    }

    func setPermissionMode(_ mode: AgentPermissionMode) {
        guard permissionMode != mode else { return }

        if let handle = activeBox.currentHandle(), !handle.isClosed() {
            if handle.isAPI || Self.supportsHotPermissionSwitch(from: sessionPermissionMode, to: mode) {
                let previousDesired = permissionMode
                permissionMode = mode
                permissionSwitchSerial &+= 1
                let switchSerial = permissionSwitchSerial
                let gen = sessionGeneration
                let previousTask = permissionSwitchTask
                permissionSwitchTask = Task { [weak self, handle] in
                    await previousTask?.value
                    guard !Task.isCancelled else { return }
                    let result: Result<Void, Error> = await Task.detached {
                        Result { try handle.setPermissionMode(mode: mode) }
                    }.value
                    guard let self, self.sessionGeneration == gen else { return }
                    switch result {
                    case .success:
                        self.sessionPermissionMode = mode
                        if mode == .interactive {
                            self.revealHiddenAutoApprovals()
                        }
                    case let .failure(error):
                        let kind = AgentProtocolBridge.errorKind(of: error)
                        if self.permissionSwitchSerial == switchSerial {
                            self.permissionMode = self.sessionPermissionMode ?? previousDesired
                        }
                        self.revealHiddenAutoApprovals()
                        if kind != "agent.transport_closed" && !handle.isClosed() {
                            self.errorMessage = AgentProtocolBridge.localizeError(error)
                        }
                    }
                }
                return
            }
            if phase == .snapshotting || phase == .connecting {
                permissionMode = mode
                return
            }
            if phase.isBusy {
                errorMessage = L10n.string("Stop the current turn before changing Read-Only mode.")
                return
            }
            permissionMode = mode
            if hasBoundSession,
               let profile = selectedProfile,
               let localID = currentSessionID,
               let externalID = currentExternalSessionID {
                guard canResumeBoundSession(with: profile) else {
                    blockResumeWithNewSessionGuidance()
                    return
                }
                startSessionFlow(
                    profile: profile,
                    resumeTarget: AgentResumeTarget(
                        localSessionID: localID,
                        externalSessionID: externalID,
                        existingTitle: currentSessionTitle,
                        preserveCurrentTimeline: true
                    ),
                    initialPrompt: nil,
                    previousTranscript: nil
                )
                return
            }
            Task { [weak self] in
                guard let self else { return }
                let teardownGen = await self.stopActiveSessionKeepingTimeline(resetFailed: true)
                guard self.sessionGeneration == teardownGen else { return }
                self.preConnectIfNeeded()
            }
            return
        }

        if phase.isBusy && !isPreConnectingWithoutPendingPrompt && (mode == .readOnly || permissionMode == .readOnly) {
            if phase == .snapshotting || phase == .connecting {
                permissionMode = mode
                return
            }
            errorMessage = L10n.string("Stop the current turn before changing Read-Only mode.")
            return
        }

        permissionMode = mode

        if isPreConnectingWithoutPendingPrompt {
            if Self.supportsHotPermissionSwitch(from: connectingPermissionMode, to: mode) {
                connectingPermissionMode = mode
                return
            }
            Task { [weak self] in
                guard let self else { return }
                let teardownGen = await self.stopActiveSessionKeepingTimeline(resetFailed: true)
                guard self.sessionGeneration == teardownGen else { return }
                self.preConnectIfNeeded()
            }
            return
        }

        if (phase == .failed || phase == .exited) && !hasBoundSession {
            Task { [weak self] in
                guard let self else { return }
                let teardownGen = await self.stopActiveSessionKeepingTimeline(resetFailed: true)
                guard self.sessionGeneration == teardownGen else { return }
                self.preConnectIfNeeded()
            }
            return
        }

        preConnectIfNeeded()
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
        let preConnectingIdle = isPreConnectingWithoutPendingPrompt
        guard !phase.isBusy || preConnectingIdle else {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.turn_busy")
            return
        }
        guard workspace?.root != nil else { return }
        guard let profile = selectedProfile else {
            errorMessage = L10n.string("Select an Agent in Settings first.")
            return
        }

        let liveHandle = activeBox.currentHandle().flatMap { $0.isClosed() ? nil : $0 }
        let hotSwitchingNow = liveHandle != nil
            && permissionSwitchTask != nil
            && (liveHandle?.isAPI == true || Self.supportsHotPermissionSwitch(from: sessionPermissionMode, to: permissionMode))
        let reuseLiveHandle = phase == .ready
            && liveHandle != nil
            && (sessionPermissionMode == permissionMode || hotSwitchingNow)
            && currentSessionProfileID == profile.id

        // 已绑定会话在断开/退出/失败/换档/切换只读时，必须优先原位恢复或明确阻断，严禁静默新建空白会话。
        if hasBoundSession && !reuseLiveHandle {
            guard canResumeBoundSession(with: profile) else {
                blockResumeWithNewSessionGuidance()
                return
            }
        }

        let attachedChips = contextChips
        let badges = attachedChips.map(\.badge)
        let wirePrompt = composePromptWithContext(chips: attachedChips, userText: trimmed)
        contextChips.removeAll()

        if explicitText == nil {
            composerText = ""
        }
        errorMessage = nil
        sessionResumeBlocked = false
        sealOpenTailItems()
        let userItemID = UUID()
        let previousTitle = currentSessionTitle
        timeline.append(.user(AgentUserMessage(id: userItemID, text: trimmed, contextBadges: badges)))
        pendingPromptSubmission = PendingPromptSubmission(
            timelineItemID: userItemID,
            rawText: raw,
            chips: attachedChips,
            previousTitle: previousTitle,
            restoreDraftOnFailure: explicitText == nil
        )
        scrollToBottomRequest &+= 1
        forceScrollToBottomRequest &+= 1

        if currentSessionTitle == nil, let derived = Self.deriveSessionTitle(from: trimmed) {
            currentSessionTitle = derived
            if let core = workspace?.core, let localID = currentSessionID {
                persistence.enqueue {
                    _ = try? core.updateAgentSessionTitle(id: localID, title: derived)
                }
            }
        }

        if reuseLiveHandle, let handle = liveHandle {
            let gen = sessionGeneration
            if currentSessionID != nil {
                phase = .running
                submitTurnToHandle(handle, text: wirePrompt, generation: gen)
            } else {
                beginSnapshotAndSubmitOnLiveHandle(handle: handle, text: wirePrompt, generation: gen)
            }
        } else if preConnectingIdle,
                  connectingProfileID == profile.id,
                  (connectingPermissionMode == permissionMode
                      || Self.supportsHotPermissionSwitch(from: connectingPermissionMode, to: permissionMode)) {
            pendingInitialPrompt = wirePrompt
        } else if hasBoundSession,
                  let localID = currentSessionID,
                  let externalID = currentExternalSessionID {
            startSessionFlow(
                profile: profile,
                resumeTarget: AgentResumeTarget(
                    localSessionID: localID,
                    externalSessionID: externalID,
                    existingTitle: previousTitle,
                    preserveCurrentTimeline: true
                ),
                initialPrompt: wirePrompt,
                previousTranscript: nil
            )
        } else {
            currentSessionProfileID = profile.id
            startSessionFlow(profile: profile, resumeTarget: nil, initialPrompt: wirePrompt)
        }
    }

    private func revertPendingPromptSubmission(restoreDraft: Bool = true) {
        guard let pending = pendingPromptSubmission else { return }
        pendingPromptSubmission = nil
        timeline.removeAll { $0.id == pending.timelineItemID }
        if currentSessionTitle != pending.previousTitle {
            currentSessionTitle = pending.previousTitle
        }
        if restoreDraft && pending.restoreDraftOnFailure {
            if composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                composerText = pending.rawText
            }
            if contextChips.isEmpty && !pending.chips.isEmpty {
                contextChips = pending.chips
            }
        }
    }

    func cancelActiveTurn() {
        guard canCancelWithEscape else { return }
        if phase == .snapshotting {
            snapshotSerial &+= 1
            snapshotTask?.cancel()
            snapshotTask = nil
            activeBox.cancelSnapshotOnly()
            pendingInitialPrompt = nil
            revertPendingPromptSubmission()
            if let handle = activeBox.currentHandle(), !handle.isClosed() {
                phase = .ready
            } else {
                sessionGeneration &+= 1
                startupTask?.cancel()
                startupTask = nil
                connectingProfileID = nil
                connectingPermissionMode = nil
                phase = .idle
            }
            return
        }
        if phase == .connecting {
            phase = .cancelling
            pendingInitialPrompt = nil
            revertPendingPromptSubmission()
            // Ignore a ready event already on its way to the main actor.
            sessionGeneration &+= 1
            let generation = sessionGeneration
            Task { [weak self] in
                guard let self, self.sessionGeneration == generation else { return }
                _ = await self.stopActiveSessionKeepingTimeline()
            }
            return
        }
        guard let handle = activeBox.currentHandle() else { return }
        phase = .cancelling
        // A running phase can be visible before the runtime has returned a turn ID.
        if let turnId = activeTurnID { sendTurnCancellation(to: handle, turnId: turnId) }
    }

    private func sendTurnCancellation(to handle: AgentPanelSession, turnId: UInt64) {
        let gen = sessionGeneration
        Task.detached { [weak self] in
            do {
                try handle.cancelTurn(turnId: turnId)
            } catch {
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == gen else { return }
                    let kind = AgentProtocolBridge.errorKind(of: error)
                    if self.phase == .cancelling {
                        if handle.isClosed() || kind == "agent.transport_closed" {
                            self.handleExited(code: nil, requested: false)
                        } else if self.activeTurnID == nil || kind == "agent.invalid_input" {
                            self.activeTurnID = nil
                            self.phase = self.hasPendingVisibleApproval() ? .awaitingApproval : .ready
                        } else {
                            self.phase = self.hasPendingVisibleApproval() ? .awaitingApproval : .running
                        }
                    }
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
                    let kind = AgentProtocolBridge.errorKind(of: error)
                    if kind != "agent.approval_expired" && kind != "agent.transport_closed",
                       let currentItemID = self.approvalLocations[approvalId],
                       let currentIdx = self.timeline.firstIndex(where: { $0.id == currentItemID }),
                       case var .approval(currentItem) = self.timeline[currentIdx],
                       currentItem.disposition == nil {
                        currentItem.submittedOrResolved = false
                        self.timeline[currentIdx] = .approval(currentItem)
                    }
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
            guard let self else { return }
            let resetGen = await self.stopAndResetReturningGeneration()
            guard self.sessionGeneration == resetGen else { return }
            self.requestInputFocus()
            self.preConnectIfNeeded()
        }
    }

    // MARK: - History Recovery & In-Place Resume (A3)

    nonisolated static func deriveSessionTitle(from raw: String) -> String? {
        let collapsed = raw
            .components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
        guard !collapsed.isEmpty else { return nil }
        if collapsed.count <= 120 {
            return collapsed
        }
        return String(collapsed.prefix(119)) + "…"
    }

    nonisolated static func deduplicateRecoverableSessions(_ records: [AgentSessionDetailInfo]) -> [AgentSessionDetailInfo] {
        let candidates = records.filter { record in
            record.base.usable
                && AgentPanelProfile.historyAdapter(record.adapter) != nil
                && record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        }
        let sorted = candidates.sorted { lhs, rhs in
            let lTime = lhs.updatedAtMs ?? lhs.base.createdAtMs
            let rTime = rhs.updatedAtMs ?? rhs.base.createdAtMs
            if lTime != rTime { return lTime > rTime }
            if lhs.base.createdAtMs != rhs.base.createdAtMs {
                return lhs.base.createdAtMs > rhs.base.createdAtMs
            }
            return lhs.base.id > rhs.base.id
        }
        var seen: Set<String> = []
        var unique: [AgentSessionDetailInfo] = []
        for record in sorted {
            guard let adapter = AgentPanelProfile.historyAdapter(record.adapter),
                  let externalID = record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !externalID.isEmpty else { continue }
            let profileID = record.profileId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let key = "\(adapter)::\(profileID)::\(externalID)"
            if seen.insert(key).inserted {
                unique.append(record)
            }
        }
        return unique
    }

    func profileDisplayName(for record: AgentSessionDetailInfo) -> String? {
        if let profileID = record.profileId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !profileID.isEmpty,
           let matched = profiles.first(where: { $0.id == profileID }) {
            return matched.name
        }
        if let adapter = AgentPanelProfile.historyAdapter(record.adapter) {
            return AgentHistoryFormatting.adapterDisplayName(adapter)
        }
        return nil
    }

    func displayTitle(for record: AgentSessionDetailInfo) -> String {
        if let title = record.title?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty {
            return title
        }
        let shortID = String(record.base.id.prefix(8))
        return L10n.string("Session %@", shortID)
    }

    func friendlyTimestamp(for record: AgentSessionDetailInfo) -> String {
        let ms = record.updatedAtMs ?? record.base.createdAtMs
        return AgentHistoryFormatting.friendlyRelativeTimestamp(timestampMs: ms)
    }

    func loadRecoverableSessions() async {
        guard let root = workspace?.root, let core = workspace?.core else {
            recoverableSessions = []
            return
        }
        loadingHistory = true
        defer { loadingHistory = false }
        let result = await Task.detached {
            Result { try core.listAgentSessionsDetail(vault: root) }
        }.value
        guard workspace?.root == root else { return }
        switch result {
        case let .success(records):
            recoverableSessions = Self.deduplicateRecoverableSessions(records)
        case let .failure(error):
            errorMessage = AgentProtocolBridge.localizeError(error)
        }
    }

    func resumeSession(_ record: AgentSessionDetailInfo) {
        guard let targetAdapter = AgentPanelProfile.historyAdapter(record.adapter),
              let externalID = record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !externalID.isEmpty else {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.resume_unavailable")
            return
        }
        let matchingProfile: AgentPanelProfile?
        if let recordProfileID = record.profileId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !recordProfileID.isEmpty {
            guard let exact = profiles.first(where: { $0.id == recordProfileID && $0.adapter == targetAdapter }) else {
                sessionResumeUnavailable = true
                blockResumeWithNewSessionGuidance(
                    message: L10n.string("The Agent profile used by this session has been deleted.")
                )
                return
            }
            matchingProfile = exact
        } else if let current = selectedProfile,
                  current.adapter == targetAdapter {
            matchingProfile = current
        } else {
            matchingProfile = profiles.first { $0.adapter == targetAdapter }
        }
        guard let profile = matchingProfile else {
            sessionResumeUnavailable = true
            blockResumeWithNewSessionGuidance(
                message: L10n.string("The Agent profile used by this session has been deleted.")
            )
            return
        }

        let previousTranscript = encodedTranscriptSnapshotForCurrentSession()
        selectedProfileID = profile.id
        currentSessionProfileID = profile.id
        currentSessionAdapter = targetAdapter
        let trimmedTitle = record.title?.trimmingCharacters(in: .whitespacesAndNewlines)
        currentSessionTitle = trimmedTitle?.isEmpty == false ? trimmedTitle : nil
        clearConversationTimeline()
        transcriptTruncated = false
        sessionResumeUnavailable = false
        sessionResumeBlocked = false
        errorMessage = nil
        startSessionFlow(
            profile: profile,
            resumeTarget: AgentResumeTarget(
                localSessionID: record.base.id,
                externalSessionID: externalID,
                existingTitle: currentSessionTitle,
                preserveCurrentTimeline: false
            ),
            initialPrompt: nil,
            previousTranscript: previousTranscript
        )
    }

    // MARK: - Lifecycle & Teardown (A8)

    /// 异步停止并重置全部对话与状态（用于新建会话、切库、`releaseDocuments()`）。
    func stopAndReset() async {
        _ = await stopAndResetReturningGeneration()
    }

    @discardableResult
    private func stopAndResetReturningGeneration() async -> UInt64 {
        let pendingTranscript = encodedTranscriptSnapshotForCurrentSession()
        sessionGeneration &+= 1
        let gen = sessionGeneration
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        startupTask?.cancel()
        startupTask = nil
        pollTask?.cancel()
        pollTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        throttledRefreshTask?.cancel()
        throttledRefreshTask = nil
        cancelApiModelsRefresh()
        cancelSilentApiModelsRefresh()
        pendingInitialPrompt = nil
        pendingPromptSubmission = nil
        pendingSubmitToken = nil
        connectingProfileID = nil
        connectingPermissionMode = nil
        connectedProfileSnapshot = nil

        let snapshot = activeBox.takeForTeardown(shutdown: false)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: pendingTranscript, persistence: persistence)
        await persistence.flush()

        guard sessionGeneration == gen else { return gen }

        clearConversationTimeline()
        contextChips.removeAll()
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        currentSessionTitle = nil
        currentSessionProfileID = nil
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        sessionPermissionMode = nil
        switchingModel = false
        switchingThoughtLevel = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false
        loadedLocalTranscript = false
        isResumingExistingSession = false
        sessionResumeUnavailable = false
        sessionResumeBlocked = false
        transcriptTruncated = false
        errorMessage = nil
        recoverableSessions = []
        historyItems = []
        historyError = nil
        historyNotice = nil
        historyPopoverPresented = false
        pendingHistoryDeleteConfirmation = nil
        pendingHistoryCleanupConfirmation = nil
        cancelInFlightHistorySearch()
        phase = .idle
        syncApiControlsIfIdle()
        return gen
    }

    func cancelInFlightHistorySearch() {
        historySearchGeneration &+= 1
        historySearchTask?.cancel()
        historySearchTask = nil
        historySearchCancellation?.cancel()
        historySearchCancellation = nil
    }

    func applyRenamedCurrentSessionTitleIfNeeded(id: String, title: String?) {
        guard currentSessionID == id else { return }
        let trimmed = title?.trimmingCharacters(in: .whitespacesAndNewlines)
        currentSessionTitle = trimmed?.isEmpty == false ? trimmed : nil
    }

    /// 当用户在历史列表中删除了当前面板正在展示的已结束会话时，干净复位至空闲态防止悬空引用。
    func resetDisplayedSessionAfterDeletion(deletedIDs: Set<String>) {
        guard let currentID = currentSessionID, deletedIDs.contains(currentID), !phase.isBusy else {
            return
        }
        sessionGeneration &+= 1
        let snapshot = activeBox.takeForTeardown(shutdown: false)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: nil, persistence: persistence)
        clearConversationTimeline()
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        currentSessionTitle = nil
        currentSessionProfileID = nil
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        sessionPermissionMode = nil
        switchingModel = false
        switchingThoughtLevel = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false
        loadedLocalTranscript = false
        isResumingExistingSession = false
        sessionResumeUnavailable = false
        sessionResumeBlocked = false
        transcriptTruncated = false
        errorMessage = nil
        phase = .idle
        syncApiControlsIfIdle()
    }

    /// `TerminationGate` 嵌套退出循环专用回收入口，完成回调直接从持久化队列发出。
    func stopForShutdown(completion: @escaping @Sendable () -> Void) {
        let pendingTranscript = encodedTranscriptSnapshotForCurrentSession()
        sessionGeneration &+= 1
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        startupTask?.cancel()
        startupTask = nil
        pollTask?.cancel()
        pollTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        throttledRefreshTask?.cancel()
        throttledRefreshTask = nil
        cancelApiModelsRefresh()
        cancelSilentApiModelsRefresh()
        pendingInitialPrompt = nil
        pendingPromptSubmission = nil
        pendingSubmitToken = nil
        connectingProfileID = nil
        connectingPermissionMode = nil
        connectedProfileSnapshot = nil

        let snapshot = activeBox.takeForTeardown(shutdown: true)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: pendingTranscript, persistence: persistence, completion: completion)
    }

    nonisolated private static func enqueueTeardown(
        _ snapshot: ActiveAgentSessionBox.Snapshot,
        transcript: AgentSessionPersistence.Transcript?,
        persistence: AgentSessionPersistence,
        onTruncated: (@Sendable (String) -> Void)? = nil,
        completion: @escaping @Sendable () -> Void = {}
    ) {
        persistence.enqueue {
            if let inFlight = snapshot.openInFlightGroup {
                _ = inFlight.wait(timeout: .now() + .seconds(2))
            }
            if let handle = snapshot.handle {
                try? handle.closeSession()
            }
            persistence.save(transcript, onTruncated: onTruncated)
            if let core = snapshot.core, let localID = snapshot.localSessionID {
                if snapshot.shouldMarkCancelled {
                    _ = try? core.markAgentSession(id: localID, state: "cancelled", exitCode: nil)
                } else if snapshot.shouldMarkExited {
                    _ = try? core.markAgentSession(id: localID, state: "exited", exitCode: nil)
                }
            }
            completion()
        }
    }

    @discardableResult
    private func stopActiveSessionKeepingTimeline(resetFailed: Bool = false) async -> UInt64 {
        let pendingTranscript = encodedTranscriptSnapshotForCurrentSession()
        sessionGeneration &+= 1
        let gen = sessionGeneration
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        startupTask?.cancel()
        startupTask = nil
        pollTask?.cancel()
        pollTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        cancelSilentApiModelsRefresh()
        pendingInitialPrompt = nil
        pendingPromptSubmission = nil
        pendingSubmitToken = nil
        connectingProfileID = nil
        connectingPermissionMode = nil
        connectedProfileSnapshot = nil
        let snapshot = activeBox.takeForTeardown(shutdown: false)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: pendingTranscript, persistence: persistence)
        await persistence.flush()
        guard sessionGeneration == gen else { return gen }
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        currentSessionProfileID = nil
        if timeline.isEmpty {
            currentSessionTitle = nil
        }
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        sessionPermissionMode = nil
        switchingModel = false
        switchingThoughtLevel = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false
        sessionResumeUnavailable = false
        sessionResumeBlocked = false
        sealOpenTailItems()
        resetActiveTimelineIndices()
        if resetFailed {
            errorMessage = nil
            phase = .idle
        } else if phase != .failed {
            phase = .idle
        }
        syncApiControlsIfIdle()
        return gen
    }

    private func resetActiveTimelineIndices() {
        activeTextSegmentID = nil
        activeTraceGroupID = nil
        turnLastAssistantSegmentID = nil
        turnUsage = nil
        sessionUsage = nil
        thoughtLocations = [:]
        toolLocations = [:]
        approvalLocations = [:]
        hiddenAutoApprovals = [:]
    }

    private func clearConversationTimeline() {
        timeline = []
        resetActiveTimelineIndices()
    }

    // MARK: - Auto Pre-Connect (Zero Snapshot) + Snapshot Hard Gate + In-Place Resume + Poll Loop

    private static func resolveLoginSnapshot(
        loginPathOverride: String?,
        loginProxyOverride: [String: String]?
    ) async -> LoginShellEnvironment.Snapshot {
        if let loginPathOverride {
            return LoginShellEnvironment.Snapshot(
                path: loginPathOverride,
                proxyEnvironment: loginProxyOverride ?? [:]
            )
        }
        let probed = await LoginShellEnvironment.resolvedEnvironment()
        if let loginProxyOverride {
            return LoginShellEnvironment.Snapshot(
                path: probed.path,
                proxyEnvironment: loginProxyOverride
            )
        }
        return probed
    }

    private func startPreConnectFlow(profile: StructuredAgentProfileInfo) {
        guard let vaultRoot = workspace?.root, let core = workspace?.core else { return }

        sessionGeneration &+= 1
        let gen = sessionGeneration
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        startupTask?.cancel()
        pollTask?.cancel()
        pollTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        pendingInitialPrompt = nil
        pendingSubmitToken = nil

        isResumingExistingSession = false
        loadedLocalTranscript = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false
        sessionResumeUnavailable = false
        sessionResumeBlocked = false
        resetActiveTimelineIndices()

        let previousSnapshot = activeBox.takeForTeardown(shutdown: false)
        Self.enqueueTeardown(previousSnapshot, transcript: encodedTranscriptSnapshotForCurrentSession(), persistence: persistence)
        let cancellation = ReviewCancellation()
        let openCancellation = AgentOpenCancellation()
        activeBox.beginAttempt(
            cancellation: cancellation,
            openCancellation: openCancellation,
            reusedExistingSession: false
        )

        let chosenPermission = permissionMode
        let savedPreference = persistedControls(for: profile.id)
        phase = .connecting
        connectingProfileID = profile.id
        connectingPermissionMode = chosenPermission
        connectedProfileSnapshot = .cli(profile)
        currentSessionID = nil
        currentSessionProfileID = profile.id
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        if timeline.isEmpty {
            currentSessionTitle = nil
        }
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        sessionControls = Self.emptyControls
        switchingModel = false
        switchingThoughtLevel = false
        errorMessage = nil

        let factory = runtimeFactory
        let cliOverride = hortusCLIOverride
        let loginOverride = loginPathOverride
        let loginProxyOverride = loginProxyEnvironmentOverride
        let sysProxyOverride = systemProxyOverride
        let procEnvOverride = processEnvironmentOverride
        let activeBox = self.activeBox
        let persistence = self.persistence

        startupTask = Task { [weak self] in
            defer {
                if let self, self.sessionGeneration == gen {
                    self.startupTask = nil
                    self.connectingProfileID = nil
                    self.connectingPermissionMode = nil
                }
            }

            await persistence.flush()

            guard let self, self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

            let loginSnapshot = await Self.resolveLoginSnapshot(
                loginPathOverride: loginOverride,
                loginProxyOverride: loginProxyOverride
            )
            guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

            let preparedConfigResult: Result<AgentSessionStartConfig, Error> = await Task.detached {
                Result {
                    let effectivePath = core.effectiveAgentPath(loginPath: loginSnapshot.path)
                    let probe = core.probeAgentProfile(
                        command: profile.command,
                        args: profile.args,
                        adapter: profile.adapter,
                        loginPath: loginSnapshot.path
                    )
                    let resolvedCLI: String?
                    switch cliOverride {
                    case .automatic:
                        resolvedCLI = CLIHelper.resolveExistingHortusCLI(effectivePath: effectivePath)
                    case let .forced(path):
                        resolvedCLI = path
                    }
                    let systemProxy = sysProxyOverride?() ?? AgentProtocolBridge.readSystemProxySettings()
                    let processEnv = procEnvOverride ?? ProcessInfo.processInfo.environment
                    return try AgentProtocolBridge.buildSessionStartConfig(
                        profile: profile,
                        resolvedExecutable: probe.executable,
                        vaultRoot: vaultRoot,
                        effectivePath: effectivePath,
                        hortusCLIPath: resolvedCLI,
                        permissionMode: chosenPermission,
                        systemProxy: systemProxy,
                        processEnvironment: processEnv,
                        loginProxyEnvironment: loginSnapshot.proxyEnvironment
                    )
                }
            }.value

            guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

            let startConfig: AgentSessionStartConfig
            switch preparedConfigResult {
            case let .success(cfg):
                startConfig = cfg
                self.lastBuiltStartConfig = cfg
            case let .failure(error):
                activeBox.markTerminalHandled()
                self.pendingInitialPrompt = nil
                self.revertPendingPromptSubmission()
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
                return
            }

            let connectResult: Result<(AgentPanelSession, AgentSessionControlsInfo, Bool, Bool), Error> = await Task.detached {
                guard let inFlight = activeBox.beginOpenInFlight(matching: openCancellation) else {
                    return .failure(CoreError.Failure(kind: "agent.transport_closed"))
                }
                defer { activeBox.finishOpenInFlight(inFlight) }
                return Result {
                    let runtime = try factory.makeRuntime()
                    let handle = try runtime.startSessionCancellable(
                        config: startConfig,
                        cancellation: openCancellation
                    )
                    if openCancellation.isCancelled() || activeBox.isShuttingDown() {
                        try? handle.closeSession()
                        throw CoreError.Failure(kind: "agent.transport_closed")
                    }
                    let restored = Self.restorePreferredControlsOnBackground(
                        handle: handle,
                        preference: savedPreference
                    )
                    return (.cli(runtime: runtime, handle: handle), restored.controls, restored.evaluatedCatalog, restored.hitTurnBusy)
                }
            }.value

            guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else {
                if case let .success((handle, _, _, _)) = connectResult {
                    await Task.detached {
                        try? handle.closeSession()
                    }.value
                }
                return
            }

            switch connectResult {
            case let .success((handle, initialControls, evaluatedCatalog, hitTurnBusy)):
                var effectivePermission = chosenPermission
                if self.permissionMode != chosenPermission {
                    let desiredPermission = self.permissionMode
                    if Self.supportsHotPermissionSwitch(from: chosenPermission, to: desiredPermission) {
                        let switched = await Task.detached {
                            (try? handle.setPermissionMode(mode: desiredPermission)) != nil
                        }.value
                        guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else {
                            await Task.detached {
                                try? handle.closeSession()
                            }.value
                            return
                        }
                        if switched {
                            effectivePermission = desiredPermission
                        } else {
                            self.permissionMode = chosenPermission
                        }
                    } else {
                        let queuedPrompt = self.pendingInitialPrompt
                        let savedPendingSubmission = self.pendingPromptSubmission
                        self.pendingInitialPrompt = nil
                        activeBox.markTerminalHandled()
                        await Task.detached {
                            try? handle.closeSession()
                        }.value
                        guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }
                        self.startupTask = nil
                        self.connectingProfileID = nil
                        self.connectingPermissionMode = nil
                        self.phase = .idle
                        if let queuedPrompt {
                            self.pendingPromptSubmission = savedPendingSubmission
                            self.startSessionFlow(profile: .cli(profile), resumeTarget: nil, initialPrompt: queuedPrompt)
                        } else {
                            self.preConnectIfNeeded()
                        }
                        return
                    }
                }
                guard activeBox.attachLive(handle: handle) else {
                    activeBox.markTerminalHandled()
                    await Task.detached {
                        try? handle.closeSession()
                    }.value
                    return
                }
                self.resetActiveTimelineIndices()
                self.sessionPermissionMode = effectivePermission
                self.appliedDeferredControlRestore = evaluatedCatalog && !hitTurnBusy
                self.pendingDeferredControlRestore = hitTurnBusy
                self.applySessionControls(initialControls)
                self.startEventPollLoop(handle: handle, generation: gen)
            case let .failure(error):
                activeBox.markTerminalHandled()
                self.pendingInitialPrompt = nil
                self.revertPendingPromptSubmission()
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
            }
        }
    }

    private func beginSnapshotAndSubmitOnLiveHandle(
        handle: AgentPanelSession,
        text: String,
        generation: UInt64
    ) {
        guard let vaultRoot = workspace?.root, let core = workspace?.core else { return }
        snapshotSerial &+= 1
        let snapSeq = snapshotSerial
        snapshotTask?.cancel()

        let cancellation = ReviewCancellation()
        activeBox.setSnapshotCancellation(cancellation)
        phase = .snapshotting

        let snapshotOverride = snapshotBeginOverride
        let adapterStr: String
        adapterStr = currentSessionAdapter ?? selectedProfile?.adapter ?? "acp"
        let externalSessionID = currentExternalSessionID
        let profileID = currentSessionProfileID ?? selectedProfile?.id
        let activeBox = self.activeBox
        let persistence = self.persistence

        snapshotTask = Task { [weak self, handle] in
            defer {
                if let self, self.snapshotSerial == snapSeq {
                    self.snapshotTask = nil
                }
            }

            let snapshotResult: Result<AgentSessionInfo, Error> = await Task.detached {
                Result {
                    if let snapshotOverride {
                        return try snapshotOverride(vaultRoot, cancellation)
                    }
                    return try core.beginAgentSessionWithCancellation(vault: vaultRoot, cancellation: cancellation)
                }
            }.value

            guard let self,
                  self.sessionGeneration == generation,
                  self.snapshotSerial == snapSeq,
                  !activeBox.isShuttingDown(),
                  !handle.isClosed() else {
                if case let .success(record) = snapshotResult {
                    persistence.enqueue {
                        _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                    }
                }
                return
            }

            switch snapshotResult {
            case let .success(record):
                guard record.usable && record.state == "ready" else {
                    self.failLivePreConnectAfterSnapshotError(
                        message: L10n.string(
                            "Snapshot failed: %@. Agent was not started.",
                            L10n.string("This session has no complete snapshot and cannot be reviewed")
                        ),
                        localIDToCancel: record.id,
                        core: core
                    )
                    return
                }

                // 若快照期间权限模式变化为跨只读模式，必须立即关闭旧句柄并复用同一快照重建，绝不向旧句柄提交。
                if let liveMode = self.sessionPermissionMode, self.permissionMode != liveMode {
                    if Self.supportsHotPermissionSwitch(from: liveMode, to: self.permissionMode) {
                        let desiredMode = self.permissionMode
                        if let previousSwitch = self.permissionSwitchTask {
                            await previousSwitch.value
                        }
                        if self.sessionPermissionMode != desiredMode {
                            let switchResult: Result<Void, Error> = await Task.detached {
                                Result { try handle.setPermissionMode(mode: desiredMode) }
                            }.value
                            guard self.sessionGeneration == generation,
                                  self.snapshotSerial == snapSeq,
                                  !activeBox.isShuttingDown(),
                                  !handle.isClosed() else {
                                persistence.enqueue {
                                    _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                                }
                                return
                            }
                            switch switchResult {
                            case .success:
                                self.sessionPermissionMode = desiredMode
                            case let .failure(error):
                                self.failLivePreConnectAfterSnapshotError(
                                    message: AgentProtocolBridge.localizeError(error),
                                    localIDToCancel: record.id,
                                    core: core
                                )
                                return
                            }
                        }
                    } else if let profile = self.selectedProfile {
                        let savedSubmission = self.pendingPromptSubmission
                        self.sessionGeneration &+= 1
                        let rebuildGen = self.sessionGeneration
                        let teardown = activeBox.takeForTeardown(shutdown: false)
                        Self.enqueueTeardown(teardown, transcript: nil, persistence: persistence)
                        await persistence.flush()
                        guard self.sessionGeneration == rebuildGen,
                              self.snapshotSerial == snapSeq,
                              !activeBox.isShuttingDown() else {
                            persistence.enqueue {
                                _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                            }
                            return
                        }
                        self.pendingPromptSubmission = savedSubmission
                        self.startSessionFlow(
                            profile: profile,
                            resumeTarget: nil,
                            initialPrompt: text,
                            previousTranscript: nil,
                            reusedLocalSessionID: record.id
                        )
                        return
                    }
                }

                await persistence.flush()

                guard self.sessionGeneration == generation,
                      self.snapshotSerial == snapSeq,
                      !activeBox.isShuttingDown(),
                      !handle.isClosed() else {
                    persistence.enqueue {
                        _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                    }
                    return
                }

                // 再次校验快照后刷盘期间是否切换了只读模式。
                if let liveMode = self.sessionPermissionMode,
                   self.permissionMode != liveMode,
                   !Self.supportsHotPermissionSwitch(from: liveMode, to: self.permissionMode),
                   let profile = self.selectedProfile {
                    let savedSubmission = self.pendingPromptSubmission
                    self.sessionGeneration &+= 1
                    let rebuildGen = self.sessionGeneration
                    let teardown = activeBox.takeForTeardown(shutdown: false)
                    Self.enqueueTeardown(teardown, transcript: nil, persistence: persistence)
                    await persistence.flush()
                    guard self.sessionGeneration == rebuildGen,
                          self.snapshotSerial == snapSeq,
                          !activeBox.isShuttingDown() else {
                        persistence.enqueue {
                            _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                        }
                        return
                    }
                    self.pendingPromptSubmission = savedSubmission
                    self.startSessionFlow(
                        profile: profile,
                        resumeTarget: nil,
                        initialPrompt: text,
                        previousTranscript: nil,
                        reusedLocalSessionID: record.id
                    )
                    return
                }

                let transcript = self.encodedTranscriptSnapshotForCurrentSession(overrideSessionID: record.id)
                let bindResult = await self.bindAndMarkRunning(
                    core: core,
                    localID: record.id,
                    adapter: adapterStr,
                    externalID: externalSessionID,
                    profileID: profileID,
                    transcript: transcript
                )

                guard self.sessionGeneration == generation,
                      self.snapshotSerial == snapSeq,
                      !activeBox.isShuttingDown(),
                      !handle.isClosed() else {
                    if case .success = bindResult {
                        persistence.enqueue {
                            _ = try? core.markAgentSession(id: record.id, state: "exited", exitCode: nil)
                        }
                    }
                    return
                }

                if case let .failure(error) = bindResult {
                    self.failLivePreConnectAfterSnapshotError(
                        message: AgentProtocolBridge.localizeError(error),
                        localIDToCancel: record.id,
                        core: core
                    )
                    return
                }

                self.currentSessionID = record.id
                activeBox.recordSnapshotReady(
                    localSessionID: record.id,
                    core: core,
                    reusedExistingSession: false
                )

                self.phase = .running
                self.notifyChangesRefresh(immediate: true)
                self.submitTurnToHandle(handle, text: text, generation: generation)

            case let .failure(error):
                let kind = AgentProtocolBridge.errorKind(of: error)
                if kind == "history.cancelled" || kind == "review.cancelled" {
                    self.revertPendingPromptSubmission()
                    self.phase = (activeBox.currentHandle() != nil && !handle.isClosed()) ? .ready : .idle
                } else {
                    self.failLivePreConnectAfterSnapshotError(
                        message: L10n.string(
                            "Snapshot failed: %@. Agent was not started.",
                            AgentProtocolBridge.localizeError(error)
                        ),
                        localIDToCancel: nil,
                        core: core
                    )
                }
            }
        }
    }

    private func failLivePreConnectAfterSnapshotError(
        message: String,
        localIDToCancel: String?,
        core: WorkspaceCore
    ) {
        sessionGeneration &+= 1
        let teardown = activeBox.takeForTeardown(shutdown: false)
        Self.enqueueTeardown(teardown, transcript: nil, persistence: persistence)
        if let localIDToCancel {
            persistence.enqueue {
                _ = try? core.markAgentSession(id: localIDToCancel, state: "cancelled", exitCode: nil)
            }
        }
        pollTask?.cancel()
        pollTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        connectedProfileSnapshot = nil
        currentSessionID = nil
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        sessionPermissionMode = nil
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        switchingModel = false
        switchingThoughtLevel = false
        resetActiveTimelineIndices()
        revertPendingPromptSubmission()
        phase = .failed
        errorMessage = message
        syncApiControlsIfIdle()
    }

    private func startSessionFlow(
        profile: AgentPanelProfile,
        resumeTarget: AgentResumeTarget?,
        initialPrompt: String?,
        previousTranscript: AgentSessionPersistence.Transcript? = nil,
        reusedLocalSessionID: String? = nil
    ) {
        guard let vaultRoot = workspace?.root, let core = workspace?.core else { return }

        let savedPreviousTranscript = previousTranscript ?? (resumeTarget?.preserveCurrentTimeline == true ? nil : encodedTranscriptSnapshotForCurrentSession())
        let savedPendingSubmission = initialPrompt != nil ? pendingPromptSubmission : nil
        sessionGeneration &+= 1
        let gen = sessionGeneration
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        startupTask?.cancel()
        pollTask?.cancel()
        pollTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        pendingInitialPrompt = initialPrompt
        pendingPromptSubmission = savedPendingSubmission
        pendingSubmitToken = nil
        connectingProfileID = nil
        connectingPermissionMode = nil

        let isResuming = resumeTarget != nil
        let preservingBoundSession = resumeTarget?.preserveCurrentTimeline == true
        let reusingReadySnapshot = reusedLocalSessionID != nil
        isResumingExistingSession = isResuming
        loadedLocalTranscript = preservingBoundSession
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = isResuming
        restoringControlsInFlight = false
        if !preservingBoundSession {
            sessionResumeUnavailable = false
            sessionResumeBlocked = false
        }
        resetActiveTimelineIndices()
        let savedPreference = isResuming ? nil : persistedControls(for: profile.id)

        let previousSnapshot = activeBox.takeForTeardown(shutdown: false)
        Self.enqueueTeardown(previousSnapshot, transcript: savedPreviousTranscript, persistence: persistence)
        let cancellation = ReviewCancellation()
        let openCancellation = AgentOpenCancellation()
        activeBox.beginAttempt(
            cancellation: cancellation,
            openCancellation: openCancellation,
            reusedExistingSession: isResuming || reusingReadySnapshot
        )

        phase = (isResuming || reusingReadySnapshot) ? .connecting : .snapshotting
        if !preservingBoundSession {
            currentSessionID = nil
            currentExternalSessionID = nil
            currentSessionAdapter = nil
        }
        currentSessionProfileID = profile.id
        connectedProfileSnapshot = profile
        sessionModel = nil
        turnModel = nil
        if !preservingBoundSession {
            capabilities = nil
        }
        activeTurnID = nil
        let apiLaunchControls: (controls: AgentSessionControlsInfo, modelId: String, availableModels: [String], effort: String?)?
        if let api = profile.apiProfile {
            apiLaunchControls = buildApiControls(for: api)
            sessionControls = apiLaunchControls!.controls
        } else {
            apiLaunchControls = nil
            sessionControls = Self.emptyControls
        }
        switchingModel = false
        switchingThoughtLevel = false

        let chosenPermission = permissionMode
        let factory = runtimeFactory
        let apiFactory = apiRuntimeFactory
        let secrets = apiSecrets
        let thoughtLevels = AgentApiSessionBridge.thoughtLevels()
        let cliOverride = hortusCLIOverride
        let loginOverride = loginPathOverride
        let loginProxyOverride = loginProxyEnvironmentOverride
        let sysProxyOverride = systemProxyOverride
        let procEnvOverride = processEnvironmentOverride
        let snapshotOverride = snapshotBeginOverride
        let abortState = isResuming ? "exited" : "cancelled"
        let activeBox = self.activeBox
        let persistence = self.persistence

        startupTask = Task { [weak self] in
            defer {
                if let self, self.sessionGeneration == gen {
                    self.startupTask = nil
                }
            }

            // 等旧句柄关闭并刷盘后，才开始新会话或原位恢复。
            await persistence.flush()

            guard let self, self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

            let apiConnection: ApiConnectionConfigInfo?
            if let api = profile.apiProfile {
                let result = await Task.detached {
                    Result { try AgentApiConfiguration.connection(for: api, key: secrets.readKey(profileID: api.id)) }
                }.value
                guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }
                switch result {
                case let .success(connection): apiConnection = connection
                case let .failure(error):
                    activeBox.markTerminalHandled()
                    self.pendingInitialPrompt = nil
                    self.revertPendingPromptSubmission()
                    self.phase = .failed
                    self.errorMessage = AgentApiConfiguration.errorMessage(error)
                    return
                }
            } else {
                apiConnection = nil
            }

            let resolvedLocalSessionID: String
            var initialMessages: [ApiHistoryMessageInfo] = []

            if let reusedLocalSessionID {
                resolvedLocalSessionID = reusedLocalSessionID
                self.currentSessionID = reusedLocalSessionID
                activeBox.recordSnapshotReady(
                    localSessionID: reusedLocalSessionID,
                    core: core,
                    reusedExistingSession: false
                )
                self.phase = .connecting
            } else if let resumeTarget {
                // 恢复模式：调用 resumeLocalAgentSession 原位复用原会话与基线快照，绝不新建快照目录。
                let resumeResult: Result<(AgentSessionDetailInfo, String?), Error> = await persistence.perform {
                    Result {
                        let apiTranscript = apiConnection != nil
                            ? try core.loadAgentTranscript(id: resumeTarget.localSessionID) : nil
                        let detail = try core.resumeLocalAgentSession(id: resumeTarget.localSessionID)
                        // 登记成功后由 teardown 负责关闭。若切换已取走本次尝试，则在队列上就地收尾。
                        guard activeBox.recordSnapshotReady(
                            localSessionID: detail.base.id,
                            core: core,
                            reusedExistingSession: true,
                            matchingCancellation: cancellation
                        ) else {
                            _ = try? core.markAgentSession(id: detail.base.id, state: "exited", exitCode: nil)
                            throw CancellationError()
                        }
                        if apiConnection != nil { return (detail, apiTranscript) }
                        if resumeTarget.preserveCurrentTimeline { return (detail, nil) }
                        return (detail, try? core.loadAgentTranscript(id: detail.base.id))
                    }
                }

                guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

                switch resumeResult {
                case let .success((detail, localTranscriptJSON)):
                    resolvedLocalSessionID = detail.base.id
                    self.currentSessionID = detail.base.id
                    if self.currentSessionTitle == nil,
                       let storedTitle = detail.title?.trimmingCharacters(in: .whitespacesAndNewlines),
                       !storedTitle.isEmpty {
                        self.currentSessionTitle = storedTitle
                    }
                    if apiConnection != nil, let localTranscriptJSON,
                       let decoded = Self.decodeTranscriptResult(from: localTranscriptJSON) {
                        initialMessages = AgentApiSessionBridge.initialMessages(from: decoded.items)
                    }
                    // 第一层回放：优先加载脱敏本地对话记录 transcript.json；缺失或损坏时回退至第二层引擎回放。
                    if !resumeTarget.preserveCurrentTimeline,
                       let localTranscriptJSON,
                       let decoded = Self.decodeTranscriptResult(from: localTranscriptJSON),
                       !decoded.items.isEmpty {
                        self.timeline = decoded.items
                        self.transcriptTruncated = decoded.truncated
                        self.loadedLocalTranscript = true
                        self.scrollToBottomRequest &+= 1
                        self.forceScrollToBottomRequest &+= 1
                    }
                case let .failure(error):
                    activeBox.markTerminalHandled()
                    self.pendingInitialPrompt = nil
                    self.revertPendingPromptSubmission()
                    let kind = AgentProtocolBridge.errorKind(of: error)
                    if !preservingBoundSession {
                        self.currentSessionID = nil
                        self.currentExternalSessionID = nil
                    }
                    if kind == "history.incomplete_session" || kind == "history.invalid_state_transition" {
                        self.sessionResumeUnavailable = true
                        self.blockResumeWithNewSessionGuidance(message: AgentProtocolBridge.localizeError(error))
                    } else {
                        self.errorMessage = AgentProtocolBridge.localizeError(error)
                    }
                    self.phase = .failed
                    return
                }
            } else {
                // 新会话阶段 1：快照硬闸门（未成功达到 ready/usable 绝不 spawn 或调用 runtimeFactory）。
                let snapshotResult: Result<AgentSessionInfo, Error> = await Task.detached {
                    Result {
                        if let snapshotOverride {
                            return try snapshotOverride(vaultRoot, cancellation)
                        }
                        return try core.beginAgentSessionWithCancellation(vault: vaultRoot, cancellation: cancellation)
                    }
                }.value

                guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else {
                    if case let .success(record) = snapshotResult {
                        persistence.enqueue {
                            _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                        }
                    }
                    return
                }

                switch snapshotResult {
                case let .success(record):
                    guard record.usable && record.state == "ready" else {
                        activeBox.markTerminalHandled()
                        persistence.enqueue {
                            _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                        }
                        self.pendingInitialPrompt = nil
                        self.revertPendingPromptSubmission()
                        self.phase = .failed
                        self.errorMessage = L10n.string(
                            "Snapshot failed: %@. Agent was not started.",
                            L10n.string("This session has no complete snapshot and cannot be reviewed")
                        )
                        return
                    }
                    resolvedLocalSessionID = record.id
                    self.currentSessionID = record.id
                    activeBox.recordSnapshotReady(
                        localSessionID: record.id,
                        core: core,
                        reusedExistingSession: false
                    )
                    self.phase = .connecting
                case let .failure(error):
                    activeBox.markTerminalHandled()
                    self.pendingInitialPrompt = nil
                    self.revertPendingPromptSubmission()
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
            }

            let connectResult: Result<(AgentPanelSession, AgentSessionControlsInfo, Bool, Bool), Error>
            if let api = profile.apiProfile, let apiConnection {
                let messages = initialMessages
                let launchModel = apiLaunchControls?.modelId ?? api.model
                let launchAvailableModels = apiLaunchControls?.availableModels ?? []
                let launchEffort = apiLaunchControls?.effort
                connectResult = await Task.detached {
                    guard let inFlight = activeBox.beginOpenInFlight(matching: openCancellation) else {
                        return .failure(CoreError.Failure(kind: "agent.transport_closed"))
                    }
                    defer { activeBox.finishOpenInFlight(inFlight) }
                    return Result {
                        let bridge = try AgentApiSessionBridge.start(profile: api, connection: apiConnection,
                            vaultRoot: vaultRoot, localSessionID: resolvedLocalSessionID,
                            permissionMode: chosenPermission, initialMessages: messages,
                            model: launchModel, availableModels: launchAvailableModels,
                            effort: launchEffort, thoughtLevels: thoughtLevels, factory: apiFactory)
                        if openCancellation.isCancelled() || activeBox.isShuttingDown() {
                            try? bridge.close()
                            throw CoreError.Failure(kind: "agent.transport_closed")
                        }
                        return (.api(bridge), bridge.controlsSnapshot(), true, false)
                    }
                }.value
            } else if case let .cli(profile) = profile {
                // 阶段 2：解析登录 PATH、系统代理与登录代理、可执行命令与内置 hortus MCP（存在性守卫）。
                let loginSnapshot = await Self.resolveLoginSnapshot(
                    loginPathOverride: loginOverride,
                    loginProxyOverride: loginProxyOverride
                )
                guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

                let preparedConfigResult: Result<AgentSessionStartConfig, Error> = await Task.detached {
                    Result {
                        let effectivePath = core.effectiveAgentPath(loginPath: loginSnapshot.path)
                        let probe = core.probeAgentProfile(
                            command: profile.command,
                            args: profile.args,
                            adapter: profile.adapter,
                            loginPath: loginSnapshot.path
                        )
                        let resolvedCLI: String?
                        switch cliOverride {
                        case .automatic:
                            resolvedCLI = CLIHelper.resolveExistingHortusCLI(effectivePath: effectivePath)
                        case let .forced(path):
                            resolvedCLI = path
                        }
                        let systemProxy = sysProxyOverride?() ?? AgentProtocolBridge.readSystemProxySettings()
                        let processEnv = procEnvOverride ?? ProcessInfo.processInfo.environment
                        return try AgentProtocolBridge.buildSessionStartConfig(
                            profile: profile,
                            resolvedExecutable: probe.executable,
                            vaultRoot: vaultRoot,
                            effectivePath: effectivePath,
                            hortusCLIPath: resolvedCLI,
                            permissionMode: chosenPermission,
                            systemProxy: systemProxy,
                            processEnvironment: processEnv,
                            loginProxyEnvironment: loginSnapshot.proxyEnvironment
                        )
                    }
                }.value

                guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }

                let startConfig: AgentSessionStartConfig
                switch preparedConfigResult {
                case let .success(cfg):
                    startConfig = cfg
                    self.lastBuiltStartConfig = cfg
                case let .failure(error):
                    activeBox.markTerminalHandled()
                    persistence.enqueue {
                        _ = try? core.markAgentSession(id: resolvedLocalSessionID, state: abortState, exitCode: nil)
                    }
                    self.pendingInitialPrompt = nil
                    self.revertPendingPromptSubmission()
                    if !preservingBoundSession {
                        self.currentSessionID = nil
                        self.currentExternalSessionID = nil
                    }
                    self.phase = .failed
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                    return
                }

                // 阶段 3：在后台以可取消方式启动或恢复协议会话。
                let resumeExternalID = resumeTarget?.externalSessionID
                connectResult = await Task.detached {
                    guard let inFlight = activeBox.beginOpenInFlight(matching: openCancellation) else {
                        return .failure(CoreError.Failure(kind: "agent.transport_closed"))
                    }
                    defer { activeBox.finishOpenInFlight(inFlight) }
                    return Result {
                        let runtime = try factory.makeRuntime()
                        let handle: AgentSessionHandle
                        if let resumeExternalID {
                            handle = try runtime.resumeSessionCancellable(
                                config: startConfig,
                                externalSessionId: resumeExternalID,
                                cancellation: openCancellation
                            )
                            if openCancellation.isCancelled() || activeBox.isShuttingDown() {
                                try? handle.closeSession()
                                throw CoreError.Failure(kind: "agent.transport_closed")
                            }
                            return (.cli(runtime: runtime, handle: handle), handle.controls(), true, false)
                        } else {
                            handle = try runtime.startSessionCancellable(
                                config: startConfig,
                                cancellation: openCancellation
                            )
                            if openCancellation.isCancelled() || activeBox.isShuttingDown() {
                                try? handle.closeSession()
                                throw CoreError.Failure(kind: "agent.transport_closed")
                            }
                            let restored = Self.restorePreferredControlsOnBackground(
                                handle: handle,
                                preference: savedPreference
                            )
                            return (.cli(runtime: runtime, handle: handle), restored.controls, restored.evaluatedCatalog, restored.hitTurnBusy)
                        }
                    }
                }.value

            } else {
                connectResult = .failure(CoreError.Failure(kind: "agent.invalid_config"))
            }

            guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else {
                if case let .success((handle, _, _, _)) = connectResult {
                    await Task.detached {
                        try? handle.closeSession()
                    }.value
                }
                return
            }

            switch connectResult {
            case let .success((handle, initialControls, evaluatedCatalog, hitTurnBusy)):
                var effectivePermission = chosenPermission
                if self.permissionMode != chosenPermission {
                    let desiredPermission = self.permissionMode
                    if handle.isAPI || Self.supportsHotPermissionSwitch(from: chosenPermission, to: desiredPermission) {
                        let switched = await Task.detached {
                            (try? handle.setPermissionMode(mode: desiredPermission)) != nil
                        }.value
                        guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else {
                            await Task.detached {
                                try? handle.closeSession()
                            }.value
                            return
                        }
                        if switched {
                            effectivePermission = desiredPermission
                        } else {
                            self.permissionMode = chosenPermission
                        }
                    } else {
                        // 建链中途切换至/离开 .readOnly：立即关闭不兼容句柄并复用同一本地快照重建，绝不向旧句柄提交。
                        let queuedPrompt = self.pendingInitialPrompt
                        let savedSubmission = self.pendingPromptSubmission
                        self.pendingInitialPrompt = nil
                        activeBox.markTerminalHandled()
                        await Task.detached {
                            try? handle.closeSession()
                        }.value
                        guard self.sessionGeneration == gen, !activeBox.isShuttingDown() else { return }
                        self.startupTask = nil
                        self.pendingPromptSubmission = savedSubmission
                        if let resumeTarget {
                            self.startSessionFlow(
                                profile: profile,
                                resumeTarget: resumeTarget,
                                initialPrompt: queuedPrompt,
                                previousTranscript: nil
                            )
                        } else {
                            self.startSessionFlow(
                                profile: profile,
                                resumeTarget: nil,
                                initialPrompt: queuedPrompt,
                                previousTranscript: nil,
                                reusedLocalSessionID: resolvedLocalSessionID
                            )
                        }
                        return
                    }
                }
                guard activeBox.attachLive(handle: handle) else {
                    activeBox.markTerminalHandled()
                    persistence.enqueue {
                        try? handle.closeSession()
                        _ = try? core.markAgentSession(id: resolvedLocalSessionID, state: abortState, exitCode: nil)
                    }
                    return
                }
                self.resetActiveTimelineIndices()
                self.sessionPermissionMode = effectivePermission
                self.appliedDeferredControlRestore = isResuming || (evaluatedCatalog && !hitTurnBusy)
                self.pendingDeferredControlRestore = !isResuming && hitTurnBusy
                self.applySessionControls(initialControls)
                self.startEventPollLoop(handle: handle, generation: gen)
                if case let .api(bridge) = handle,
                   let api = profile.apiProfile,
                   let apiConnection,
                   self.silentApiModelsRefreshEnabled {
                    self.pendingSilentApiRefresh = (
                        profileID: api.id,
                        connection: apiConnection,
                        factory: apiFactory,
                        bridge: bridge,
                        thoughtLevels: thoughtLevels,
                        generation: gen
                    )
                }
            case let .failure(error):
                activeBox.markTerminalHandled()
                persistence.enqueue {
                    _ = try? core.markAgentSession(id: resolvedLocalSessionID, state: abortState, exitCode: nil)
                }
                self.pendingInitialPrompt = nil
                self.revertPendingPromptSubmission()
                let kind = AgentProtocolBridge.errorKind(of: error)
                if !preservingBoundSession {
                    self.currentSessionID = nil
                    self.currentExternalSessionID = nil
                }
                if isResuming && (kind == "agent.resume_unavailable"
                                      || kind == "agent.unsupported_capability"
                                      || kind == "history.incomplete_session") {
                    self.sessionResumeUnavailable = true
                    self.blockResumeWithNewSessionGuidance()
                } else {
                    self.errorMessage = profile.apiProfile == nil ? AgentProtocolBridge.localizeError(error)
                        : AgentApiConfiguration.errorMessage(error)
                }
                self.phase = .failed
            }
        }
    }

    private func startEventPollLoop(handle: AgentPanelSession, generation: UInt64) {
        pollTask?.cancel()
        pollTask = Task.detached(priority: .userInitiated) { [weak self, handle] in
            while !Task.isCancelled {
                let events = handle.pollEvents()
                if !events.isEmpty {
                    let shouldContinue = await MainActor.run { [weak self] () -> Bool in
                        guard let self, self.sessionGeneration == generation else { return false }
                        self.handleEventBatch(events, handle: handle, generation: generation)
                        return self.sessionGeneration == generation
                    }
                    if !shouldContinue { break }
                    if events.contains(where: \.isExit) {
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

    private func submitTurnToHandle(_ handle: AgentPanelSession, text: String, generation: UInt64) {
        submitTokenSerial &+= 1
        let token = submitTokenSerial
        pendingSubmitToken = token
        let pendingSwitch = permissionSwitchTask
        turnModel = nil
        Task { [weak self, handle] in
            if let pendingSwitch {
                await pendingSwitch.value
            }
            guard let self, self.sessionGeneration == generation, self.pendingSubmitToken == token else { return }
            if let liveMode = self.sessionPermissionMode, liveMode != self.permissionMode {
                self.pendingSubmitToken = nil
                self.revertPendingPromptSubmission()
                self.phase = handle.isClosed() ? .exited : .ready
                return
            }
            self.persistTranscriptIfPossible()
            let submitResult: Result<UInt64, Error> = await Task.detached {
                Result { try handle.submitTurn(text: text) }
            }.value
            guard self.sessionGeneration == generation, self.pendingSubmitToken == token else { return }
            self.pendingSubmitToken = nil
            switch submitResult {
            case let .success(turnId):
                self.pendingPromptSubmission = nil
                if self.activeTurnID == nil, self.phase.isBusy {
                    self.activeTurnID = turnId
                    if self.phase == .cancelling { self.sendTurnCancellation(to: handle, turnId: turnId) }
                }
            case let .failure(error):
                self.revertPendingPromptSubmission()
                self.errorMessage = AgentProtocolBridge.localizeError(error)
                if self.phase == .running || self.phase == .cancelling {
                    self.phase = handle.isClosed() ? .exited : .ready
                }
            }
        }
    }

    // MARK: - Event Handling & Strict Timeline Segmentation (A6, A7)

    /// 供单测直接注入协议事件以检验预连接审批护栏等内部边界行为。
    func injectEventsForTesting(_ events: [AgentEventInfo], handle: AgentSessionHandle) {
        handleEventBatch(events.map(AgentPanelEvent.init), handle: .cli(runtime: nil, handle: handle),
                         generation: sessionGeneration)
    }

    private func handleEventBatch(
        _ events: [AgentPanelEvent],
        handle: AgentPanelSession,
        generation: UInt64
    ) {
        for event in events {
            guard sessionGeneration == generation else { return }
            switch event {
            case let .ready(adapter, externalID, model, turnModel, capabilities):
                handleReady(adapter: adapter, externalSessionId: externalID, sessionModel: model,
                    turnModel: turnModel, capabilities: capabilities, handle: handle, generation: generation)
            case let .update(event):
                handleSingleEvent(event, handle: handle, generation: generation)
            }
        }
        scrollToBottomRequest &+= 1
    }

    private func handleReady(adapter: String, externalSessionId: String, sessionModel: String?,
                             turnModel: String?, capabilities: AgentCapabilitiesInfo,
                             handle: AgentPanelSession, generation: UInt64) {
        let existingControlModel = self.sessionControls.currentModelId?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let existingControlModel, !existingControlModel.isEmpty {
            self.sessionModel = existingControlModel
        } else {
            self.sessionModel = sessionModel
        }
        self.turnModel = turnModel
        self.capabilities = capabilities
        self.currentExternalSessionID = externalSessionId
        self.currentSessionAdapter = adapter
        self.phase = .ready

        if existingControlModel?.isEmpty != false,
           let confirmed = (turnModel ?? sessionModel)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !confirmed.isEmpty,
           let profileID = currentSessionProfileID ?? selectedProfile?.id {
            lastKnownModelByProfile[profileID] = confirmed
        }

        let core = workspace?.core
        let localID = currentSessionID
        let shouldCheckReplay = !handle.isAPI && isResumingExistingSession && !loadedLocalTranscript
        let readyControlsRevision = controlsRevision
        let initialPrompt = pendingInitialPrompt
        pendingInitialPrompt = nil
        let transcriptSnapshot = isResumingExistingSession ? nil : encodedTranscriptSnapshotForCurrentSession()
        let profileID = currentSessionProfileID ?? selectedProfile?.id
        let persistence = self.persistence
        let titleSnapshot = currentSessionTitle

        if let initialPrompt, localID != nil, let core {
            phase = .running
            Task { [weak self, handle] in
                guard let self else { return }
                let bindResult = await self.bindAndMarkRunning(
                    core: core,
                    localID: localID!,
                    adapter: adapter,
                    externalID: externalSessionId,
                    profileID: profileID,
                    transcript: transcriptSnapshot
                )
                guard self.sessionGeneration == generation else { return }
                if case let .failure(error) = bindResult {
                    self.failLivePreConnectAfterSnapshotError(
                        message: AgentProtocolBridge.localizeError(error),
                        localIDToCancel: nil,
                        core: core
                    )
                    return
                }
                let initialControls = await Task.detached { handle.controls() }.value
                guard self.sessionGeneration == generation else { return }
                if self.controlsRevision == readyControlsRevision {
                    self.applySessionControls(initialControls)
                    self.maybeRestoreDeferredControls(handle: handle, generation: generation)
                }
                self.notifyChangesRefresh(immediate: true)
                self.submitTurnToHandle(handle, text: initialPrompt, generation: generation)
            }
        } else {
            if let core, let localID {
                persistence.enqueue {
                    if !externalSessionId.isEmpty {
                        _ = try? core.bindAgentSessionMeta(
                            id: localID,
                            adapter: adapter,
                            externalSessionId: externalSessionId,
                            profileId: profileID,
                            title: titleSnapshot
                        )
                    }
                    _ = try? core.markAgentSession(id: localID, state: "running", exitCode: nil)
                    persistence.save(transcriptSnapshot)
                }
            }

            Task.detached { [weak self, handle] in
                if localID != nil {
                    await persistence.flush()
                }
                let initialControls = handle.controls()
                let replayedEntries = shouldCheckReplay ? handle.replayedEntries() : []
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == generation else { return }
                    if self.controlsRevision == readyControlsRevision {
                        self.applySessionControls(initialControls)
                        self.maybeRestoreDeferredControls(handle: handle, generation: generation)
                    }
                    if shouldCheckReplay && !self.loadedLocalTranscript && !replayedEntries.isEmpty {
                        let rebuilt = Self.timelineItems(fromReplayedEntries: replayedEntries)
                        if !rebuilt.isEmpty {
                            if self.timeline.isEmpty {
                                self.timeline = rebuilt
                            } else {
                                self.timeline.insert(contentsOf: rebuilt, at: 0)
                            }
                            self.loadedLocalTranscript = true
                            self.scrollToBottomRequest &+= 1
                            self.forceScrollToBottomRequest &+= 1
                            if self.currentSessionTitle == nil,
                               let firstUser = rebuilt.first(where: { if case .user = $0 { return true }; return false }),
                               case let .user(msg) = firstUser,
                               let derived = Self.deriveSessionTitle(from: msg.text) {
                                self.currentSessionTitle = derived
                                if let core, let localID {
                                    self.persistence.enqueue {
                                        _ = try? core.updateAgentSessionTitle(id: localID, title: derived)
                                    }
                                }
                            }
                            self.persistTranscriptIfPossible()
                        }
                    }
                    if localID != nil {
                        self.notifyChangesRefresh(immediate: true)
                    }
                }
            }

            if let initialPrompt {
                beginSnapshotAndSubmitOnLiveHandle(handle: handle, text: initialPrompt, generation: generation)
            }
        }

    }

    private func handleSingleEvent(
        _ event: AgentEventInfo,
        handle: AgentPanelSession,
        generation: UInt64
    ) {
        switch event {
        case let .controlsUpdated(controls):
            applySessionControls(controls)
            maybeRestoreDeferredControls(handle: handle, generation: generation)

        case .ready:
            break

        case let .turnStarted(turnId):
            sealOpenTailItems()
            pendingPromptSubmission = nil
            let needsCancellation = phase == .cancelling && activeTurnID == nil
            activeTurnID = turnId
            turnModel = nil
            turnUsage = nil
            turnLastAssistantSegmentID = nil
            if needsCancellation { sendTurnCancellation(to: handle, turnId: turnId) }
            if phase != .cancelling { phase = .running }

        case let .textDelta(turnId, itemId, text):
            guard !text.isEmpty else { return }
            finalizeAndSealActiveTraceGroup()
            if let segID = activeTextSegmentID,
               let idx = timeline.firstIndex(where: { $0.id == segID }),
               case var .assistant(seg) = timeline[idx],
               seg.turnId == turnId,
               seg.itemId == itemId {
                seg.text.append(text)
                seg.isStreaming = true
                timeline[idx] = .assistant(seg)
            } else {
                sealActiveTextSegment()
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
               group.steps.last?.id == existing.stepID,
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

        case let .toolUpdated(turnId, itemId, kind, title, status, structuredContent, content):
            let key = AgentItemKey(turnId: turnId, itemId: itemId)
            let formattedOutput = Self.formatToolOutput(
                structuredContent: structuredContent,
                content: content
            )
            let trimmedTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedStatus = status?.trimmingCharacters(in: .whitespacesAndNewlines)

            if let existing = toolLocations[key],
               let gIdx = timeline.firstIndex(where: { $0.id == existing.groupID }),
               case var .traceGroup(group) = timeline[gIdx],
               let sIdx = group.steps.firstIndex(where: { $0.id == existing.stepID }),
               case var .tool(step) = group.steps[sIdx] {
                // 更新已存在的历史工具步骤不打断当前正在流式输出的正文段。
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
                // 仅在新建工具步骤时封口当前正文段，避免 ACP 复用固定 ItemId 造成回复倒灌。
                sealActiveTextSegment()
                thoughtLocations = [:]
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
            guard currentSessionID != nil else {
                onPreConnectApprovalDenied?(approvalId)
                Task.detached { [handle] in
                    try? handle.decideApproval(approvalId: approvalId, decision: .deny)
                }
                return
            }
            let item = AgentApprovalItem.make(
                approvalId: approvalId,
                turnId: turnId,
                title: title,
                options: options
            )
            let allowsOnce = options.isEmpty || options.contains(where: { $0.kind == .allowOnce })
            if !handle.isAPI && sessionPermissionMode == .autoApprove && allowsOnce {
                // 静默自动审批绝不提前封口 TraceGroup，保持思考与工具轨迹连续。
                hiddenAutoApprovals[approvalId] = item
            } else {
                sealOpenTailItems()
                timeline.append(.approval(item))
                approvalLocations[approvalId] = item.id
                if phase != .cancelling { phase = .awaitingApproval }
            }

        case let .approvalResolved(approvalId, disposition):
            if var hidden = hiddenAutoApprovals.removeValue(forKey: approvalId) {
                if disposition != "allowed" {
                    sealOpenTailItems()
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
            switch usage.scope {
            case "turn":
                turnUsage = usage
            case "session":
                sessionUsage = usage
            default:
                if turnUsage?.scope != "turn" {
                    turnUsage = usage
                }
            }

        case let .turnFinished(turnId, status, usage, resolvedModel):
            sealOpenTailItems()
            pendingPromptSubmission = nil
            if let resolvedModel, !resolvedModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                turnModel = resolvedModel
            }
            let effectiveModel = resolvedModel ?? turnModel ?? sessionModel
            let effectiveUsage: AgentUsageInfo?
            if let usage {
                if usage.scope == "session" {
                    sessionUsage = usage
                    effectiveUsage = (turnUsage?.scope == "session") ? nil : turnUsage
                } else {
                    effectiveUsage = usage
                }
            } else {
                effectiveUsage = (turnUsage?.scope == "session") ? nil : turnUsage
            }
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
            } else if status != "completed" && !meta.isEmpty {
                timeline.append(.assistant(AgentAssistantSegment(
                    id: UUID(),
                    turnId: turnId,
                    itemId: 0,
                    text: "",
                    meta: meta,
                    isStreaming: false
                )))
            }
            activeTurnID = nil
            turnUsage = nil
            if phase != .exited && phase != .failed {
                phase = .ready
                if pendingDeferredControlRestore {
                    maybeRestoreDeferredControls(handle: handle, generation: generation)
                }
                if handle.isAPI && status == "completed" {
                    triggerPendingSilentApiModelsRefreshIfNeeded(generation: generation)
                }
            }
            persistTranscriptIfPossible()
            notifyChangesRefresh(immediate: true)
            notifyCleanDocumentsRefresh()

        case let .error(code, stage, _):
            errorMessage = handle.isAPI ? AgentApiConfiguration.errorMessage(code)
                : AgentProtocolBridge.localizeErrorKey(code)
            if stage == "connect" || activeBox.currentHandle() == nil {
                sealOpenTailItems()
                phase = .failed
            }

        case let .exited(code, _, requested, _):
            handleExited(code: code, requested: requested)
        }
    }

    private func handleExited(code: Int32?, requested: Bool) {
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        activeBox.cancelSnapshotOnly()
        sealOpenTailItems()
        collapseUnresolvedApprovalsAsCancelled()
        resetActiveTimelineIndices()
        activeTurnID = nil
        pendingInitialPrompt = nil
        pendingSubmitToken = nil
        revertPendingPromptSubmission()
        connectingProfileID = nil
        connectingPermissionMode = nil
        switchingModel = false
        switchingThoughtLevel = false
        pendingDeferredControlRestore = false
        restoringControlsInFlight = false
        if requested {
            currentSessionID = nil
            currentExternalSessionID = nil
            currentSessionAdapter = nil
            phase = .idle
            syncApiControlsIfIdle()
        } else {
            phase = .exited
            syncApiControlsIfIdle()
        }

        let transcript = encodedTranscriptSnapshotForCurrentSession()
        let onTruncated = makeTruncationHandler()
        let persistence = self.persistence
        if let record = activeBox.markExitedHandled() {
            persistence.enqueue {
                persistence.save(transcript, onTruncated: onTruncated)
                _ = try? record.core.markAgentSession(
                    id: record.localSessionID,
                    state: "exited",
                    exitCode: code
                )
            }
            let generation = sessionGeneration
            Task { [weak self] in
                await persistence.flush()
                guard let self, self.sessionGeneration == generation else { return }
                self.notifyChangesRefresh(immediate: true)
            }
        } else {
            persistTranscriptIfPossible()
            notifyChangesRefresh(immediate: true)
        }
        notifyCleanDocumentsRefresh()
    }

    // MARK: - Sanitized Local Transcript & Engine Replay Mapping (A3)

    private func makeTruncationHandler() -> @Sendable (String) -> Void {
        let generation = sessionGeneration
        return { [weak self] sessionID in
            Task { @MainActor [weak self] in
                guard let self,
                      self.sessionGeneration == generation,
                      self.currentSessionID == sessionID else { return }
                self.transcriptTruncated = true
            }
        }
    }

    private func bindAndMarkRunning(
        core: WorkspaceCore,
        localID: String,
        adapter: String,
        externalID: String?,
        profileID: String?,
        transcript: AgentSessionPersistence.Transcript?
    ) async -> Result<Void, Error> {
        let title = currentSessionTitle
        let onTruncated = makeTruncationHandler()
        let persistence = self.persistence
        return await persistence.perform {
            do {
                if let externalID, !externalID.isEmpty {
                    _ = try core.bindAgentSessionMeta(
                        id: localID,
                        adapter: adapter,
                        externalSessionId: externalID,
                        profileId: profileID,
                        title: title
                    )
                }
                try core.markAgentSession(id: localID, state: "running", exitCode: nil)
                persistence.save(transcript, onTruncated: onTruncated)
                return .success(())
            } catch {
                return .failure(error)
            }
        }
    }

    private func encodedTranscriptSnapshotForCurrentSession(
        overrideSessionID: String? = nil
    ) -> AgentSessionPersistence.Transcript? {
        guard let core = workspace?.core,
              let localID = overrideSessionID ?? currentSessionID,
              !timeline.isEmpty,
              let json = Self.encodeTranscriptJSON(from: timeline) else {
            return nil
        }
        return persistence.transcript(core: core, sessionID: localID, json: json)
    }

    private func persistTranscriptIfPossible() {
        guard let snapshot = encodedTranscriptSnapshotForCurrentSession() else { return }
        let onTruncated = makeTruncationHandler()
        let persistence = self.persistence
        persistence.enqueue {
            persistence.save(snapshot, onTruncated: onTruncated)
        }
    }

    nonisolated static func encodeTranscriptJSON(from timeline: [AgentTimelineItem]) -> String? {
        var entries: [PersistedAgentTranscript.Entry] = []
        entries.reserveCapacity(timeline.count)

        for item in timeline {
            switch item {
            case let .user(message):
                let badges = message.contextBadges.map { badge in
                    let kind = badge.symbolName == "text.quote" ? "selection" : "note"
                    return PersistedAgentTranscript.Badge(kind: kind, label: badge.label, tooltip: badge.tooltip)
                }
                entries.append(.user(PersistedAgentTranscript.UserItem(text: message.text, badges: badges)))

            case let .traceGroup(group):
                let steps: [PersistedAgentTranscript.TraceEntry] = group.steps.map { step in
                    switch step {
                    case let .thought(thought):
                        return .thought(PersistedAgentTranscript.ThoughtItem(text: thought.text))
                    case let .tool(tool):
                        let output: String
                        if tool.output.count > PersistedAgentTranscript.maxToolOutputCharacters {
                            output = String(tool.output.prefix(PersistedAgentTranscript.maxToolOutputCharacters)) + "…"
                        } else {
                            output = tool.output
                        }
                        return .tool(PersistedAgentTranscript.ToolItem(
                            kind: tool.kind,
                            title: tool.title,
                            status: tool.rawStatus,
                            output: output
                        ))
                    }
                }
                if !steps.isEmpty {
                    entries.append(.traceGroup(PersistedAgentTranscript.TraceGroupItem(
                        steps: steps,
                        latestTitle: group.latestTitle
                    )))
                }

            case let .approval(approval):
                if let disposition = approval.disposition {
                    entries.append(.approval(PersistedAgentTranscript.ApprovalItem(
                        title: approval.title,
                        disposition: disposition
                    )))
                }

            case let .assistant(segment):
                if !segment.text.isEmpty || !segment.meta.isEmpty {
                    entries.append(.assistant(PersistedAgentTranscript.AssistantItem(
                        text: segment.text,
                        meta: segment.meta
                    )))
                }
            }
        }

        guard !entries.isEmpty else { return nil }
        let doc = PersistedAgentTranscript(version: PersistedAgentTranscript.currentVersion, items: entries)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        guard let data = try? encoder.encode(doc) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    nonisolated static func decodeTranscriptTimeline(from json: String) -> [AgentTimelineItem]? {
        decodeTranscriptResult(from: json)?.items
    }

    nonisolated static func decodeTranscriptResult(from json: String) -> (items: [AgentTimelineItem], truncated: Bool)? {
        guard let data = json.data(using: .utf8),
              let doc = try? JSONDecoder().decode(PersistedAgentTranscript.self, from: data),
              doc.version == PersistedAgentTranscript.currentVersion else {
            return nil
        }
        var items: [AgentTimelineItem] = []
        items.reserveCapacity(doc.items.count)
        var nextItemID: UInt64 = 1

        for entry in doc.items {
            switch entry {
            case let .user(user):
                let badges = user.badges.map { badge in
                    AgentContextBadge(
                        id: UUID().uuidString,
                        symbolName: badge.kind == "selection" ? "text.quote" : "doc.text",
                        label: badge.label,
                        tooltip: badge.tooltip
                    )
                }
                items.append(.user(AgentUserMessage(id: UUID(), text: user.text, contextBadges: badges)))

            case let .traceGroup(group):
                var steps: [AgentTraceStep] = []
                for step in group.steps {
                    let stepNum = nextItemID
                    nextItemID += 1
                    switch step {
                    case let .thought(thought):
                        steps.append(.thought(AgentThoughtStep(
                            id: UUID(),
                            turnId: 0,
                            itemId: stepNum,
                            text: thought.text,
                            expanded: false
                        )))
                    case let .tool(tool):
                        steps.append(.tool(AgentToolStep(
                            id: UUID(),
                            turnId: 0,
                            itemId: stepNum,
                            kind: tool.kind,
                            title: tool.title,
                            rawStatus: tool.status,
                            statusTone: AgentToolStatusTone.classify(tool.status),
                            output: tool.output,
                            expanded: false
                        )))
                    }
                }
                if !steps.isEmpty {
                    var restoredGroup = AgentTraceGroup(
                        id: UUID(),
                        steps: steps,
                        latestTitle: group.latestTitle,
                        finalized: true,
                        userToggled: false,
                        isExpanded: steps.count < 2
                    )
                    restoredGroup.finalize()
                    items.append(.traceGroup(restoredGroup))
                }

            case let .approval(approval):
                let item = AgentApprovalItem(
                    id: UUID(),
                    approvalId: nextItemID,
                    turnId: 0,
                    title: approval.title,
                    allowControl: nil,
                    denyControl: nil,
                    alwaysAllowControl: nil,
                    submittedOrResolved: true,
                    userInteracted: false,
                    disposition: approval.disposition
                )
                nextItemID += 1
                items.append(.approval(item))

            case let .assistant(assistant):
                let itemNum = nextItemID
                nextItemID += 1
                items.append(.assistant(AgentAssistantSegment(
                    id: UUID(),
                    turnId: 0,
                    itemId: itemNum,
                    text: assistant.text,
                    meta: assistant.meta,
                    isStreaming: false
                )))
            }
        }
        return (items, doc.truncated == true)
    }

    static func timelineItems(fromReplayedEntries entries: [AgentReplayedEntryInfo]) -> [AgentTimelineItem] {
        var items: [AgentTimelineItem] = []
        var openTraceGroup: AgentTraceGroup?
        var nextItemID: UInt64 = 1

        func flushTraceGroup() {
            if var group = openTraceGroup, !group.steps.isEmpty {
                group.finalize()
                items.append(.traceGroup(group))
            }
            openTraceGroup = nil
        }

        for entry in entries {
            switch entry.kind {
            case "user_message":
                flushTraceGroup()
                let text = entry.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if !text.isEmpty {
                    items.append(.user(AgentUserMessage(id: UUID(), text: text)))
                }

            case "agent_thought":
                let text = entry.text ?? ""
                guard !text.isEmpty else { continue }
                var group = openTraceGroup ?? AgentTraceGroup(id: UUID())
                let step = AgentThoughtStep(
                    id: UUID(),
                    turnId: 0,
                    itemId: nextItemID,
                    text: text,
                    expanded: false
                )
                nextItemID += 1
                group.steps.append(.thought(step))
                group.latestTitle = L10n.string("Thinking")
                openTraceGroup = group

            case "tool":
                var group = openTraceGroup ?? AgentTraceGroup(id: UUID())
                let trimmedTitle = entry.title?.trimmingCharacters(in: .whitespacesAndNewlines)
                let resolvedTitle = (trimmedTitle?.isEmpty == false ? trimmedTitle! : L10n.string("Tool Call"))
                let rawStatus = entry.status?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let output = formatStructuredContent(entry.content)
                let step = AgentToolStep(
                    id: UUID(),
                    turnId: 0,
                    itemId: nextItemID,
                    kind: entry.toolKind,
                    title: resolvedTitle,
                    rawStatus: rawStatus,
                    statusTone: AgentToolStatusTone.classify(rawStatus),
                    output: output,
                    expanded: false
                )
                nextItemID += 1
                group.steps.append(.tool(step))
                group.latestTitle = resolvedTitle
                openTraceGroup = group

            case "agent_message":
                flushTraceGroup()
                let text = entry.text ?? ""
                if !text.isEmpty {
                    items.append(.assistant(AgentAssistantSegment(
                        id: UUID(),
                        turnId: 0,
                        itemId: nextItemID,
                        text: text,
                        meta: "",
                        isStreaming: false
                    )))
                    nextItemID += 1
                }

            default:
                continue
            }
        }
        flushTraceGroup()
        return items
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
        thoughtLocations = [:]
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

    private static func formatToolOutput(structuredContent: [String], content: [String]) -> String {
        var seen: Set<String> = []
        var merged: [String] = []
        for raw in content + structuredContent {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, seen.insert(trimmed).inserted else { continue }
            merged.append(trimmed)
        }
        return merged.joined(separator: "\n")
    }

    private static func formatStructuredContent(_ items: [String]) -> String {
        formatToolOutput(structuredContent: items, content: [])
    }
}
