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
    private var reusedExistingSession = false
    private var markedTerminal = false
    private var shuttingDown = false

    func beginAttempt(cancellation: ReviewCancellation, reusedExistingSession: Bool = false) {
        lock.lock()
        shuttingDown = false
        self.cancellation = cancellation
        self.runtime = nil
        self.handle = nil
        self.localSessionID = nil
        self.core = nil
        self.sessionStarted = false
        self.reusedExistingSession = reusedExistingSession
        self.markedTerminal = false
        lock.unlock()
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
        guard !markedTerminal else { return nil }
        markedTerminal = true
        handle = nil
        runtime = nil
        cancellation = nil
        guard let localSessionID, let core else { return nil }
        return (localSessionID, core)
    }

    func markTerminalHandled() {
        lock.lock()
        markedTerminal = true
        handle = nil
        runtime = nil
        localSessionID = nil
        core = nil
        cancellation = nil
        lock.unlock()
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
            shouldMarkCancelled: !markedTerminal && localSessionID != nil && !sessionStarted && !reusedExistingSession,
            shouldMarkExited: !markedTerminal && localSessionID != nil && (sessionStarted || reusedExistingSession)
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

    func save(_ transcript: Transcript?) {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let transcript, transcript.version > savedVersions[transcript.sessionID, default: 0] else { return }
        if (try? transcript.core.saveAgentTranscript(id: transcript.sessionID, json: transcript.json)) != nil {
            savedVersions[transcript.sessionID] = transcript.version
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
}

/// 窗口级原生 Agent 对话面板状态机。
@Observable @MainActor
final class AgentPanelModel {
    nonisolated static let profileControlsDefaultsKey = "HortusAgentProfileControls"
    nonisolated private static let persistence = AgentSessionPersistence()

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
    var selectedProfileID: String?
    var permissionMode: AgentPermissionMode = .interactive
    var composerText: String = ""
    var contextChips: [AgentContextChip] = []
    var timeline: [AgentTimelineItem] = []
    var errorMessage: String?
    var recoverableSessions: [AgentSessionDetailInfo] = []
    var loadingHistory = false
    var focusInputRequest = 0
    var scrollToBottomRequest = 0
    var forceScrollToBottomRequest = 0

    var sessionControls: AgentSessionControlsInfo = AgentPanelModel.emptyControls
    var switchingModel = false
    var switchingThoughtLevel = false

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
    @ObservationIgnored var runtimeFactory: any AgentRuntimeFactory = ProductionAgentRuntimeFactory()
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
    @ObservationIgnored private let activeBox = ActiveAgentSessionBox()
    @ObservationIgnored private var currentSessionAdapter: AgentAdapterKind?
    @ObservationIgnored private var sessionPermissionMode: AgentPermissionMode?
    @ObservationIgnored private var connectingProfileID: String?
    @ObservationIgnored private var connectingPermissionMode: AgentPermissionMode?
    @ObservationIgnored private var startupTask: Task<Void, Never>?
    @ObservationIgnored private var snapshotTask: Task<Void, Never>?
    @ObservationIgnored private var snapshotSerial: UInt64 = 0
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private var permissionSwitchTask: Task<Void, Never>?
    @ObservationIgnored private var throttledRefreshTask: Task<Void, Never>?
    @ObservationIgnored private var lastChangesRefreshAt: ContinuousClock.Instant?
    @ObservationIgnored private var pendingInitialPrompt: String?
    @ObservationIgnored private var lastKnownModelByProfile: [String: String] = [:]
    @ObservationIgnored private var userDefaults: UserDefaults
    private var persistedControlsByProfile: [String: PersistedAgentProfileControls] = [:]
    @ObservationIgnored private var userSelectedControlsInSession = false
    @ObservationIgnored private var pendingDeferredControlRestore = false
    @ObservationIgnored private var appliedDeferredControlRestore = false
    @ObservationIgnored private var restoringControlsInFlight = false
    @ObservationIgnored private var loadedLocalTranscript = false
    @ObservationIgnored private var isResumingExistingSession = false

    init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
        self.persistedControlsByProfile = Self.loadPersistedControls(from: userDefaults)
    }

    func setUserDefaults(_ defaults: UserDefaults) {
        userDefaults = defaults
        persistedControlsByProfile = Self.loadPersistedControls(from: defaults)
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

    private func maybeRestoreDeferredControls(handle: AgentSessionHandle, generation: UInt64) {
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

        let needsModelSwitch = preference.modelId
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap { savedID -> Bool? in
                guard !savedID.isEmpty else { return nil }
                return sessionControls.models.contains(where: { $0.id == savedID })
                    && sessionControls.currentModelId != savedID
            } ?? false
        let needsThoughtSwitch = preference.thoughtLevelId
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap { savedID -> Bool? in
                guard !savedID.isEmpty else { return nil }
                return sessionControls.thoughtLevels.contains(where: { $0.id == savedID })
                    && sessionControls.currentThoughtLevelId != savedID
            } ?? false

        guard needsModelSwitch || needsThoughtSwitch else {
            appliedDeferredControlRestore = true
            pendingDeferredControlRestore = false
            return
        }

        guard phase == .ready && !phase.isBusy && !switchingModel && !switchingThoughtLevel else {
            pendingDeferredControlRestore = true
            return
        }

        pendingDeferredControlRestore = false
        restoringControlsInFlight = true
        Task.detached { [weak self, handle] in
            let restored = Self.restorePreferredControlsOnBackground(handle: handle, preference: preference)
            await MainActor.run { [weak self] in
                guard let self, self.sessionGeneration == generation else { return }
                self.restoringControlsInFlight = false
                if restored.hitTurnBusy {
                    if !self.userSelectedControlsInSession {
                        self.pendingDeferredControlRestore = true
                    }
                    return
                }
                self.appliedDeferredControlRestore = true
                self.pendingDeferredControlRestore = false
                if !self.userSelectedControlsInSession {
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
        guard let handle = activeBox.currentHandle(), !handle.isClosed() else { return }
        guard !switchingModel else { return }
        if sessionControls.currentModelId == trimmed { return }

        switchingModel = true
        userSelectedControlsInSession = true
        pendingDeferredControlRestore = false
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
        guard let handle = activeBox.currentHandle(), !handle.isClosed() else { return }
        guard !switchingThoughtLevel else { return }
        if sessionControls.currentThoughtLevelId == trimmed { return }

        switchingThoughtLevel = true
        userSelectedControlsInSession = true
        pendingDeferredControlRestore = false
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
        guard let profile = selectedProfile else { return }
        guard activeBox.currentHandle() == nil, startupTask == nil else { return }
        guard phase == .idle else { return }
        startPreConnectFlow(profile: profile)
    }

    /// 连接失败或意外退出后的显式重试入口（绝不自动死循环重试）。
    func retryConnection() {
        guard workspace?.root != nil, workspace?.core != nil else { return }
        guard let profile = selectedProfile else { return }
        guard activeBox.currentHandle() == nil, startupTask == nil else { return }
        guard phase == .failed || phase == .exited || phase == .idle else { return }
        errorMessage = nil
        phase = .idle
        startPreConnectFlow(profile: profile)
    }

    func syncProfiles(_ allProfiles: [StructuredAgentProfileInfo], defaultProfile: String?) {
        let previousSelected = selectedProfile
        let filtered = allProfiles.filter { AgentProtocolBridge.isStructuredProfile($0) }
        structuredProfiles = filtered
        if let currentID = selectedProfileID,
           filtered.contains(where: { $0.id == currentID }) {
            let updatedSelected = filtered.first(where: { $0.id == currentID })
            if phase == .failed, previousSelected != updatedSelected {
                errorMessage = nil
                phase = .idle
            }
            preConnectIfNeeded()
            return
        }
        if let defaultProfile,
           filtered.contains(where: { $0.id == defaultProfile }) {
            selectedProfileID = defaultProfile
        } else {
            selectedProfileID = filtered.first?.id
        }
        if phase == .failed, previousSelected != selectedProfile {
            errorMessage = nil
            phase = .idle
        }
        preConnectIfNeeded()
    }

    func selectProfile(_ id: String) {
        guard structuredProfiles.contains(where: { $0.id == id }) else { return }
        if selectedProfileID == id { return }
        selectedProfileID = id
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

    func setPermissionMode(_ mode: AgentPermissionMode) {
        guard permissionMode != mode else { return }
        permissionMode = mode

        if let handle = activeBox.currentHandle(), !handle.isClosed() {
            if Self.supportsHotPermissionSwitch(from: sessionPermissionMode, to: mode) {
                sessionPermissionMode = mode
                let gen = sessionGeneration
                let previousTask = permissionSwitchTask
                permissionSwitchTask = Task { [weak self, handle] in
                    await previousTask?.value
                    guard !Task.isCancelled else { return }
                    let result: Result<Void, Error> = await Task.detached {
                        Result { try handle.setPermissionMode(mode: mode) }
                    }.value
                    guard let self, self.sessionGeneration == gen else { return }
                    if case let .failure(error) = result {
                        let kind = AgentProtocolBridge.errorKind(of: error)
                        if kind != "agent.transport_closed" && !handle.isClosed() {
                            self.errorMessage = AgentProtocolBridge.localizeError(error)
                        }
                    }
                }
                return
            }
            if !phase.isBusy {
                Task { [weak self] in
                    guard let self else { return }
                    let teardownGen = await self.stopActiveSessionKeepingTimeline(resetFailed: true)
                    guard self.sessionGeneration == teardownGen else { return }
                    self.preConnectIfNeeded()
                }
            }
            return
        }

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

        if phase == .failed || phase == .exited {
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
        forceScrollToBottomRequest &+= 1

        if currentSessionTitle == nil, let derived = Self.deriveSessionTitle(from: trimmed) {
            currentSessionTitle = derived
            if let core = workspace?.core, let localID = currentSessionID {
                Self.persistence.enqueue {
                    _ = try? core.updateAgentSessionTitle(id: localID, title: derived)
                }
            }
        }

        if phase == .ready,
           let handle = activeBox.currentHandle(),
           !handle.isClosed(),
           sessionPermissionMode == permissionMode,
           currentSessionProfileID == profile.id {
            let gen = sessionGeneration
            if currentSessionID != nil {
                persistTranscriptIfPossible()
                phase = .running
                submitTurnToHandle(handle, text: wirePrompt, generation: gen)
            } else {
                beginSnapshotAndSubmitOnLiveHandle(handle: handle, text: wirePrompt, generation: gen)
            }
        } else if preConnectingIdle,
                  connectingProfileID == profile.id,
                  connectingPermissionMode == permissionMode {
            pendingInitialPrompt = wirePrompt
        } else {
            currentSessionProfileID = profile.id
            startSessionFlow(profile: profile, resumeTarget: nil, initialPrompt: wirePrompt)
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

    private func sendTurnCancellation(to handle: AgentSessionHandle, turnId: UInt64) {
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
                && AgentProtocolBridge.parseAdapter(record.adapter) != nil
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
            guard let adapter = AgentProtocolBridge.normalizedAdapter(record.adapter),
                  let externalID = record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !externalID.isEmpty else { continue }
            let key = "\(adapter)::\(externalID)"
            if seen.insert(key).inserted {
                unique.append(record)
            }
        }
        return unique
    }

    func profileDisplayName(for record: AgentSessionDetailInfo) -> String? {
        if let profileID = record.profileId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !profileID.isEmpty,
           let matched = structuredProfiles.first(where: { $0.id == profileID }) {
            return matched.name
        }
        if let adapter = AgentProtocolBridge.normalizedAdapter(record.adapter) {
            return adapter == "codex" ? "Codex" : "ACP"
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
        let date = Date(timeIntervalSince1970: Double(ms) / 1000.0)
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .abbreviated
        return formatter.localizedString(for: date, relativeTo: Date())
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
        guard let targetAdapter = AgentProtocolBridge.normalizedAdapter(record.adapter),
              let externalID = record.externalSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !externalID.isEmpty else {
            errorMessage = AgentProtocolBridge.localizeErrorKey("agent.resume_unavailable")
            return
        }
        let matchingProfile: StructuredAgentProfileInfo?
        if let recordProfileID = record.profileId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !recordProfileID.isEmpty,
           let exact = structuredProfiles.first(where: { $0.id == recordProfileID }) {
            matchingProfile = exact
        } else if let current = selectedProfile,
                  AgentProtocolBridge.normalizedAdapter(current.adapter) == targetAdapter {
            matchingProfile = current
        } else {
            matchingProfile = structuredProfiles.first {
                AgentProtocolBridge.normalizedAdapter($0.adapter) == targetAdapter
            }
        }
        guard let profile = matchingProfile else {
            errorMessage = L10n.string("No matching Agent profile found in Settings.")
            return
        }

        let previousTranscript = encodedTranscriptSnapshotForCurrentSession()
        selectedProfileID = profile.id
        currentSessionProfileID = profile.id
        let trimmedTitle = record.title?.trimmingCharacters(in: .whitespacesAndNewlines)
        currentSessionTitle = trimmedTitle?.isEmpty == false ? trimmedTitle : nil
        clearConversationTimeline()
        errorMessage = nil
        startSessionFlow(
            profile: profile,
            resumeTarget: AgentResumeTarget(
                localSessionID: record.base.id,
                externalSessionID: externalID,
                existingTitle: currentSessionTitle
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
        pendingInitialPrompt = nil
        connectingProfileID = nil
        connectingPermissionMode = nil

        let snapshot = activeBox.takeForTeardown(shutdown: false)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: pendingTranscript)
        await Self.persistence.flush()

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
        sessionControls = Self.emptyControls
        switchingModel = false
        switchingThoughtLevel = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false
        loadedLocalTranscript = false
        isResumingExistingSession = false
        errorMessage = nil
        recoverableSessions = []
        phase = .idle
        return gen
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
        pendingInitialPrompt = nil
        connectingProfileID = nil
        connectingPermissionMode = nil

        let snapshot = activeBox.takeForTeardown(shutdown: true)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: pendingTranscript, completion: completion)
    }

    nonisolated private static func enqueueTeardown(
        _ snapshot: ActiveAgentSessionBox.Snapshot,
        transcript: AgentSessionPersistence.Transcript?,
        completion: @escaping @Sendable () -> Void = {}
    ) {
        persistence.enqueue {
            if let handle = snapshot.handle {
                try? handle.closeSession()
            }
            persistence.save(transcript)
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
        pendingInitialPrompt = nil
        connectingProfileID = nil
        connectingPermissionMode = nil
        let snapshot = activeBox.takeForTeardown(shutdown: false)
        currentSessionID = nil
        Self.enqueueTeardown(snapshot, transcript: pendingTranscript)
        await Self.persistence.flush()
        guard sessionGeneration == gen else { return gen }
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        sessionModel = nil
        turnModel = nil
        activeTurnID = nil
        sessionPermissionMode = nil
        sessionControls = Self.emptyControls
        switchingModel = false
        switchingThoughtLevel = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false
        sealOpenTailItems()
        if resetFailed {
            errorMessage = nil
            phase = .idle
        } else if phase != .failed {
            phase = .idle
        }
        return gen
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

        isResumingExistingSession = false
        loadedLocalTranscript = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = false
        restoringControlsInFlight = false

        let previousSnapshot = activeBox.takeForTeardown(shutdown: false)
        Self.enqueueTeardown(previousSnapshot, transcript: encodedTranscriptSnapshotForCurrentSession())
        let cancellation = ReviewCancellation()
        activeBox.beginAttempt(cancellation: cancellation, reusedExistingSession: false)

        let chosenPermission = permissionMode
        let savedPreference = persistedControls(for: profile.id)
        phase = .connecting
        connectingProfileID = profile.id
        connectingPermissionMode = chosenPermission
        currentSessionID = nil
        currentSessionProfileID = profile.id
        currentExternalSessionID = nil
        currentSessionAdapter = nil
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

        startupTask = Task { [weak self] in
            defer {
                if let self, self.sessionGeneration == gen {
                    self.startupTask = nil
                    self.connectingProfileID = nil
                    self.connectingPermissionMode = nil
                }
            }

            await Self.persistence.flush()

            guard let self, self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

            let loginSnapshot = await Self.resolveLoginSnapshot(
                loginPathOverride: loginOverride,
                loginProxyOverride: loginProxyOverride
            )
            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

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

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

            let startConfig: AgentSessionStartConfig
            switch preparedConfigResult {
            case let .success(cfg):
                startConfig = cfg
                self.lastBuiltStartConfig = cfg
            case let .failure(error):
                self.activeBox.markTerminalHandled()
                self.pendingInitialPrompt = nil
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
                return
            }

            let connectResult: Result<(AgentRuntimeHandle, AgentSessionHandle, AgentSessionControlsInfo, Bool, Bool), Error> = await Task.detached {
                Result {
                    let runtime = try factory.makeRuntime()
                    let handle = try runtime.startSession(config: startConfig)
                    let restored = Self.restorePreferredControlsOnBackground(
                        handle: handle,
                        preference: savedPreference
                    )
                    return (runtime, handle, restored.controls, restored.evaluatedCatalog, restored.hitTurnBusy)
                }
            }.value

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                if case let .success((_, handle, _, _, _)) = connectResult {
                    await Task.detached {
                        try? handle.closeSession()
                    }.value
                }
                return
            }

            switch connectResult {
            case let .success((runtime, handle, initialControls, evaluatedCatalog, hitTurnBusy)):
                var effectivePermission = chosenPermission
                if self.permissionMode != chosenPermission {
                    let desiredPermission = self.permissionMode
                    if Self.supportsHotPermissionSwitch(from: chosenPermission, to: desiredPermission) {
                        let switched = await Task.detached {
                            (try? handle.setPermissionMode(mode: desiredPermission)) != nil
                        }.value
                        guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                            await Task.detached {
                                try? handle.closeSession()
                            }.value
                            return
                        }
                        if switched {
                            effectivePermission = desiredPermission
                        }
                    } else {
                        let queuedPrompt = self.pendingInitialPrompt
                        self.pendingInitialPrompt = nil
                        self.activeBox.markTerminalHandled()
                        await Task.detached {
                            try? handle.closeSession()
                        }.value
                        guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }
                        self.phase = .idle
                        if let queuedPrompt {
                            self.startSessionFlow(profile: profile, resumeTarget: nil, initialPrompt: queuedPrompt)
                        } else {
                            self.preConnectIfNeeded()
                        }
                        return
                    }
                }
                guard self.activeBox.attachLive(runtime: runtime, handle: handle) else {
                    self.activeBox.markTerminalHandled()
                    await Task.detached {
                        try? handle.closeSession()
                    }.value
                    return
                }
                self.sessionPermissionMode = effectivePermission
                self.appliedDeferredControlRestore = evaluatedCatalog && !hitTurnBusy
                self.pendingDeferredControlRestore = hitTurnBusy
                self.applySessionControls(initialControls)
                self.startEventPollLoop(handle: handle, generation: gen)
            case let .failure(error):
                self.activeBox.markTerminalHandled()
                self.pendingInitialPrompt = nil
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
            }
        }
    }

    private func beginSnapshotAndSubmitOnLiveHandle(
        handle: AgentSessionHandle,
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
        if let adapter = currentSessionAdapter {
            adapterStr = AgentProtocolBridge.adapterName(adapter)
        } else if let normalized = selectedProfile.flatMap({ AgentProtocolBridge.normalizedAdapter($0.adapter) }) {
            adapterStr = normalized
        } else {
            adapterStr = "acp"
        }
        let externalSessionID = currentExternalSessionID
        let profileID = currentSessionProfileID ?? selectedProfile?.id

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
                  !self.activeBox.isShuttingDown(),
                  !handle.isClosed() else {
                if case let .success(record) = snapshotResult {
                    Self.persistence.enqueue {
                        _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                    }
                }
                return
            }

            switch snapshotResult {
            case let .success(record):
                guard record.usable && record.state == "ready" else {
                    Self.persistence.enqueue {
                        _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                    }
                    self.phase = .failed
                    self.errorMessage = L10n.string(
                        "Snapshot failed: %@. Agent was not started.",
                        L10n.string("This session has no complete snapshot and cannot be reviewed")
                    )
                    return
                }

                self.currentSessionID = record.id
                self.activeBox.recordSnapshotReady(
                    localSessionID: record.id,
                    core: core,
                    reusedExistingSession: false
                )

                self.enqueueRunningSession(
                    core: core,
                    localID: record.id,
                    adapter: adapterStr,
                    externalID: externalSessionID,
                    profileID: profileID,
                    transcript: self.encodedTranscriptSnapshotForCurrentSession()
                )
                await Self.persistence.flush()

                guard self.sessionGeneration == generation,
                      self.snapshotSerial == snapSeq,
                      !self.activeBox.isShuttingDown(),
                      !handle.isClosed() else {
                    return
                }

                self.phase = .running
                self.notifyChangesRefresh(immediate: true)
                self.submitTurnToHandle(handle, text: text, generation: generation)

            case let .failure(error):
                let kind = AgentProtocolBridge.errorKind(of: error)
                if kind == "history.cancelled" || kind == "review.cancelled" {
                    self.phase = (self.activeBox.currentHandle() != nil && !handle.isClosed()) ? .ready : .idle
                } else {
                    self.phase = .failed
                    self.errorMessage = L10n.string(
                        "Snapshot failed: %@. Agent was not started.",
                        AgentProtocolBridge.localizeError(error)
                    )
                }
            }
        }
    }

    private func startSessionFlow(
        profile: StructuredAgentProfileInfo,
        resumeTarget: AgentResumeTarget?,
        initialPrompt: String?,
        previousTranscript: AgentSessionPersistence.Transcript? = nil
    ) {
        guard let vaultRoot = workspace?.root, let core = workspace?.core else { return }

        let savedPreviousTranscript = previousTranscript ?? encodedTranscriptSnapshotForCurrentSession()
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
        connectingProfileID = nil
        connectingPermissionMode = nil

        let isResuming = resumeTarget != nil
        isResumingExistingSession = isResuming
        loadedLocalTranscript = false
        userSelectedControlsInSession = false
        pendingDeferredControlRestore = false
        appliedDeferredControlRestore = isResuming
        restoringControlsInFlight = false
        let savedPreference = isResuming ? nil : persistedControls(for: profile.id)

        let previousSnapshot = activeBox.takeForTeardown(shutdown: false)
        Self.enqueueTeardown(previousSnapshot, transcript: savedPreviousTranscript)
        let cancellation = ReviewCancellation()
        activeBox.beginAttempt(cancellation: cancellation, reusedExistingSession: isResuming)

        phase = isResuming ? .connecting : .snapshotting
        currentSessionID = nil
        currentSessionProfileID = profile.id
        currentExternalSessionID = nil
        currentSessionAdapter = nil
        sessionModel = nil
        turnModel = nil
        capabilities = nil
        activeTurnID = nil
        sessionControls = Self.emptyControls
        switchingModel = false
        switchingThoughtLevel = false

        let chosenPermission = permissionMode
        let factory = runtimeFactory
        let cliOverride = hortusCLIOverride
        let loginOverride = loginPathOverride
        let loginProxyOverride = loginProxyEnvironmentOverride
        let sysProxyOverride = systemProxyOverride
        let procEnvOverride = processEnvironmentOverride
        let snapshotOverride = snapshotBeginOverride
        let abortState = isResuming ? "exited" : "cancelled"

        startupTask = Task { [weak self] in
            defer {
                if let self, self.sessionGeneration == gen {
                    self.startupTask = nil
                }
            }

            // 等旧句柄关闭并刷盘后，才开始新会话或原位恢复。
            await Self.persistence.flush()

            guard let self, self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

            let resolvedLocalSessionID: String

            if let resumeTarget {
                // 恢复模式：调用 resumeLocalAgentSession 原位复用原会话与基线快照，绝不新建快照目录。
                let activeBox = self.activeBox
                let resumeResult: Result<(AgentSessionDetailInfo, String?), Error> = await Self.persistence.perform {
                    Result {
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
                        return (detail, try? core.loadAgentTranscript(id: detail.base.id))
                    }
                }

                guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

                switch resumeResult {
                case let .success((detail, localTranscriptJSON)):
                    resolvedLocalSessionID = detail.base.id
                    self.currentSessionID = detail.base.id
                    if self.currentSessionTitle == nil,
                       let storedTitle = detail.title?.trimmingCharacters(in: .whitespacesAndNewlines),
                       !storedTitle.isEmpty {
                        self.currentSessionTitle = storedTitle
                    }
                    // 第一层回放：优先加载脱敏本地对话记录 transcript.json；缺失或损坏时回退至第二层引擎回放。
                    if let localTranscriptJSON,
                       let restored = Self.decodeTranscriptTimeline(from: localTranscriptJSON),
                       !restored.isEmpty {
                        self.timeline = restored
                        self.loadedLocalTranscript = true
                        self.scrollToBottomRequest &+= 1
                        self.forceScrollToBottomRequest &+= 1
                    }
                case let .failure(error):
                    self.activeBox.markTerminalHandled()
                    self.pendingInitialPrompt = nil
                    self.currentSessionID = nil
                    self.phase = .failed
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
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

                guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                    if case let .success(record) = snapshotResult {
                        Self.persistence.enqueue {
                            _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                        }
                    }
                    return
                }

                switch snapshotResult {
                case let .success(record):
                    guard record.usable && record.state == "ready" else {
                        self.activeBox.markTerminalHandled()
                        Self.persistence.enqueue {
                            _ = try? core.markAgentSession(id: record.id, state: "cancelled", exitCode: nil)
                        }
                        self.pendingInitialPrompt = nil
                        self.phase = .failed
                        self.errorMessage = L10n.string(
                            "Snapshot failed: %@. Agent was not started.",
                            L10n.string("This session has no complete snapshot and cannot be reviewed")
                        )
                        return
                    }
                    resolvedLocalSessionID = record.id
                    self.currentSessionID = record.id
                    self.activeBox.recordSnapshotReady(
                        localSessionID: record.id,
                        core: core,
                        reusedExistingSession: false
                    )
                    self.phase = .connecting
                case let .failure(error):
                    self.activeBox.markTerminalHandled()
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
            }

            // 阶段 2：解析登录 PATH、系统代理与登录代理、可执行命令与内置 hortus MCP（存在性守卫）。
            let loginSnapshot = await Self.resolveLoginSnapshot(
                loginPathOverride: loginOverride,
                loginProxyOverride: loginProxyOverride
            )
            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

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

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else { return }

            let startConfig: AgentSessionStartConfig
            switch preparedConfigResult {
            case let .success(cfg):
                startConfig = cfg
                self.lastBuiltStartConfig = cfg
            case let .failure(error):
                self.activeBox.markTerminalHandled()
                Self.persistence.enqueue {
                    _ = try? core.markAgentSession(id: resolvedLocalSessionID, state: abortState, exitCode: nil)
                }
                self.pendingInitialPrompt = nil
                self.phase = .failed
                self.errorMessage = AgentProtocolBridge.localizeError(error)
                return
            }

            // 阶段 3：在后台启动或恢复协议会话。
            let resumeExternalID = resumeTarget?.externalSessionID
            let connectResult: Result<(AgentRuntimeHandle, AgentSessionHandle, AgentSessionControlsInfo, Bool, Bool), Error> = await Task.detached {
                Result {
                    let runtime = try factory.makeRuntime()
                    let handle: AgentSessionHandle
                    if let resumeExternalID {
                        handle = try runtime.resumeSession(config: startConfig, externalSessionId: resumeExternalID)
                        return (runtime, handle, handle.controls(), true, false)
                    } else {
                        handle = try runtime.startSession(config: startConfig)
                        let restored = Self.restorePreferredControlsOnBackground(
                            handle: handle,
                            preference: savedPreference
                        )
                        return (runtime, handle, restored.controls, restored.evaluatedCatalog, restored.hitTurnBusy)
                    }
                }
            }.value

            guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                if case let .success((_, handle, _, _, _)) = connectResult {
                    await Task.detached {
                        try? handle.closeSession()
                    }.value
                }
                return
            }

            switch connectResult {
            case let .success((runtime, handle, initialControls, evaluatedCatalog, hitTurnBusy)):
                var effectivePermission = chosenPermission
                if self.permissionMode != chosenPermission {
                    let desiredPermission = self.permissionMode
                    if Self.supportsHotPermissionSwitch(from: chosenPermission, to: desiredPermission) {
                        let switched = await Task.detached {
                            (try? handle.setPermissionMode(mode: desiredPermission)) != nil
                        }.value
                        guard self.sessionGeneration == gen, !self.activeBox.isShuttingDown() else {
                            await Task.detached {
                                try? handle.closeSession()
                            }.value
                            return
                        }
                        if switched {
                            effectivePermission = desiredPermission
                        }
                    }
                }
                guard self.activeBox.attachLive(runtime: runtime, handle: handle) else {
                    self.activeBox.markTerminalHandled()
                    Self.persistence.enqueue {
                        try? handle.closeSession()
                        _ = try? core.markAgentSession(id: resolvedLocalSessionID, state: abortState, exitCode: nil)
                    }
                    return
                }
                self.sessionPermissionMode = effectivePermission
                self.appliedDeferredControlRestore = isResuming || (evaluatedCatalog && !hitTurnBusy)
                self.pendingDeferredControlRestore = !isResuming && hitTurnBusy
                self.applySessionControls(initialControls)
                self.startEventPollLoop(handle: handle, generation: gen)
            case let .failure(error):
                self.activeBox.markTerminalHandled()
                Self.persistence.enqueue {
                    _ = try? core.markAgentSession(id: resolvedLocalSessionID, state: abortState, exitCode: nil)
                }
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
                    if self.activeTurnID == nil, self.phase.isBusy {
                        self.activeTurnID = turnId
                        if self.phase == .cancelling { self.sendTurnCancellation(to: handle, turnId: turnId) }
                    }
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self, self.sessionGeneration == generation else { return }
                    self.errorMessage = AgentProtocolBridge.localizeError(error)
                    if self.phase == .running || self.phase == .cancelling {
                        self.phase = .ready
                    }
                }
            }
        }
    }

    // MARK: - Event Handling & Strict Timeline Segmentation (A6, A7)

    /// 供单测直接注入协议事件以检验预连接审批护栏等内部边界行为。
    func injectEventsForTesting(_ events: [AgentEventInfo], handle: AgentSessionHandle) {
        handleEventBatch(events, handle: handle, generation: sessionGeneration)
    }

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
        case let .controlsUpdated(controls):
            applySessionControls(controls)
            maybeRestoreDeferredControls(handle: handle, generation: generation)

        case let .ready(adapter, externalSessionId, sessionModel, turnModel, capabilities):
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
            let shouldCheckReplay = isResumingExistingSession && !loadedLocalTranscript
            if let core, let localID {
                enqueueRunningSession(
                    core: core,
                    localID: localID,
                    adapter: AgentProtocolBridge.adapterName(adapter),
                    externalID: externalSessionId,
                    profileID: currentSessionProfileID ?? selectedProfile?.id,
                    transcript: isResumingExistingSession ? nil : encodedTranscriptSnapshotForCurrentSession()
                )
            }

            let readyControlsRevision = controlsRevision
            Task.detached { [weak self, handle] in
                if localID != nil {
                    await Self.persistence.flush()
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
                                    Self.persistence.enqueue {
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

            if let initialPrompt = pendingInitialPrompt {
                pendingInitialPrompt = nil
                if currentSessionID != nil {
                    phase = .running
                    submitTurnToHandle(handle, text: initialPrompt, generation: generation)
                } else {
                    beginSnapshotAndSubmitOnLiveHandle(handle: handle, text: initialPrompt, generation: generation)
                }
            }

        case let .turnStarted(turnId):
            sealOpenTailItems()
            let needsCancellation = phase == .cancelling && activeTurnID == nil
            activeTurnID = turnId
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

        case let .toolUpdated(turnId, itemId, kind, title, status, structuredContent, _):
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
            guard currentSessionID != nil else {
                onPreConnectApprovalDenied?(approvalId)
                Task.detached { [handle] in
                    try? handle.decideApproval(approvalId: approvalId, decision: .deny)
                }
                return
            }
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
                if phase != .cancelling { phase = .awaitingApproval }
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
                if pendingDeferredControlRestore {
                    maybeRestoreDeferredControls(handle: handle, generation: generation)
                }
            }
            persistTranscriptIfPossible()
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
        snapshotSerial &+= 1
        snapshotTask?.cancel()
        snapshotTask = nil
        permissionSwitchTask?.cancel()
        permissionSwitchTask = nil
        activeBox.cancelSnapshotOnly()
        sealOpenTailItems()
        collapseUnresolvedApprovalsAsCancelled()
        hiddenAutoApprovals.removeAll()
        activeTurnID = nil
        pendingInitialPrompt = nil
        connectingProfileID = nil
        connectingPermissionMode = nil
        switchingModel = false
        switchingThoughtLevel = false
        pendingDeferredControlRestore = false
        restoringControlsInFlight = false
        phase = requested ? .idle : .exited

        if let record = activeBox.markExitedHandled() {
            let transcript = encodedTranscriptSnapshotForCurrentSession()
            Self.persistence.enqueue {
                Self.persistence.save(transcript)
                _ = try? record.core.markAgentSession(
                    id: record.localSessionID,
                    state: "exited",
                    exitCode: code
                )
            }
            let generation = sessionGeneration
            Task { [weak self] in
                await Self.persistence.flush()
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

    private func enqueueRunningSession(
        core: WorkspaceCore,
        localID: String,
        adapter: String,
        externalID: String?,
        profileID: String?,
        transcript: AgentSessionPersistence.Transcript?
    ) {
        let title = currentSessionTitle
        Self.persistence.enqueue {
            if let externalID, !externalID.isEmpty {
                _ = try? core.bindAgentSessionMeta(
                    id: localID,
                    adapter: adapter,
                    externalSessionId: externalID,
                    profileId: profileID,
                    title: title
                )
            }
            _ = try? core.markAgentSession(id: localID, state: "running", exitCode: nil)
            Self.persistence.save(transcript)
        }
    }

    private func encodedTranscriptSnapshotForCurrentSession() -> AgentSessionPersistence.Transcript? {
        guard let core = workspace?.core,
              let localID = currentSessionID,
              !timeline.isEmpty,
              let json = Self.encodeTranscriptJSON(from: timeline) else {
            return nil
        }
        return Self.persistence.transcript(core: core, sessionID: localID, json: json)
    }

    private func persistTranscriptIfPossible() {
        guard let snapshot = encodedTranscriptSnapshotForCurrentSession() else { return }
        Self.persistence.enqueue {
            Self.persistence.save(snapshot)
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
                if !segment.text.isEmpty {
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
        return items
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
