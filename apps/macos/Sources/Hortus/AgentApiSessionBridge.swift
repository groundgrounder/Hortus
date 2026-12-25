import Foundation
import HortusCore
import Synchronization

enum AgentPanelProfile: Sendable {
    case cli(StructuredAgentProfileInfo)
    case api(ApiAgentProfileInfo)

    var id: String {
        switch self {
        case let .cli(profile): profile.id
        case let .api(profile): profile.id
        }
    }

    var name: String {
        switch self {
        case let .cli(profile): profile.name
        case let .api(profile): profile.name
        }
    }

    var adapter: String? {
        switch self {
        case let .cli(profile): AgentProtocolBridge.normalizedAdapter(profile.adapter)
        case let .api(profile): profile.format.adapterID
        }
    }

    var apiProfile: ApiAgentProfileInfo? {
        if case let .api(profile) = self { return profile }
        return nil
    }

    static func historyAdapter(_ value: String?) -> String? {
        let value = value?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if value == "openai" || value == "anthropic" { return value }
        return AgentProtocolBridge.normalizedAdapter(value)
    }
}

enum AgentPanelEvent: Sendable {
    case ready(adapter: String, sessionID: String, model: String?, turnModel: String?, capabilities: AgentCapabilitiesInfo)
    case update(AgentEventInfo)

    init(_ event: AgentEventInfo) {
        if case let .ready(adapter, id, model, turnModel, capabilities) = event {
            self = .ready(adapter: AgentProtocolBridge.adapterName(adapter), sessionID: id,
                          model: model, turnModel: turnModel, capabilities: capabilities)
        } else {
            self = .update(event)
        }
    }

    var isExit: Bool {
        if case .update(.exited) = self { return true }
        return false
    }
}

enum AgentPanelSession: Sendable {
    case cli(runtime: AgentRuntimeHandle?, handle: AgentSessionHandle)
    case api(AgentApiSessionBridge)

    var isAPI: Bool {
        if case .api = self { return true }
        return false
    }

    func closeSession() throws {
        switch self {
        case let .cli(_, handle): try handle.closeSession()
        case let .api(bridge): try bridge.close()
        }
    }

    func isClosed() -> Bool {
        switch self {
        case let .cli(_, handle): handle.isClosed()
        case let .api(bridge): bridge.handle.state() == "exited"
        }
    }

    func submitTurn(text: String) throws -> UInt64 {
        switch self {
        case let .cli(_, handle): try handle.submitTurn(text: text)
        case let .api(bridge): try bridge.handle.sendTurn(text: text)
        }
    }

    func cancelTurn(turnId: UInt64) throws {
        switch self {
        case let .cli(_, handle): try handle.cancelTurn(turnId: turnId)
        case let .api(bridge): try bridge.handle.cancelTurn(turnId: turnId)
        }
    }

    func decideApproval(approvalId: UInt64, decision: AgentApprovalDecisionInput) throws {
        switch self {
        case let .cli(_, handle): try handle.decideApproval(approvalId: approvalId, decision: decision)
        case let .api(bridge): try bridge.handle.resolveApproval(id: approvalId, decision: decision)
        }
    }

    func setPermissionMode(mode: AgentPermissionMode) throws {
        switch self {
        case let .cli(_, handle): try handle.setPermissionMode(mode: mode)
        case let .api(bridge): try bridge.handle.setPermissionMode(mode: mode)
        }
    }

    func controls() -> AgentSessionControlsInfo {
        switch self {
        case let .cli(_, handle): handle.controls()
        case let .api(bridge): bridge.controlsSnapshot()
        }
    }

    func setModel(modelId: String) throws {
        switch self {
        case let .cli(_, handle): try handle.setModel(modelId: modelId)
        case let .api(bridge): try bridge.setModel(modelId)
        }
    }

    func setThoughtLevel(levelId: String) throws {
        switch self {
        case let .cli(_, handle): try handle.setThoughtLevel(levelId: levelId)
        case let .api(bridge): try bridge.setThoughtLevel(levelId)
        }
    }

    func replayedEntries() -> [AgentReplayedEntryInfo] {
        if case let .cli(_, handle) = self { return handle.replayedEntries() }
        return []
    }

    func pollEvents() -> [AgentPanelEvent] {
        switch self {
        case let .cli(_, handle):
            handle.pollEvents(maxWaitMs: 100, batchWindowMs: 35).map(AgentPanelEvent.init)
        case let .api(bridge):
            bridge.pollEvents()
        }
    }
}

final class AgentApiSessionBridge: Sendable {
    let handle: ApiAgentSessionHandle
    private let adapter: String
    private let localSessionID: String
    private let staging: URL
    private let controls: Mutex<AgentSessionControlsInfo>

    private init(handle: ApiAgentSessionHandle, adapter: String, localSessionID: String,
                 staging: URL, model: String, availableModels: [String], effort: String?,
                 thoughtLevels: [AgentThoughtLevelOptionInfo]) {
        self.handle = handle
        self.adapter = adapter
        self.localSessionID = localSessionID
        self.staging = staging
        let options = Self.buildModelOptions(
            availableModels: availableModels,
            currentModel: model,
            thoughtLevels: thoughtLevels
        )
        controls = Mutex(AgentSessionControlsInfo(models: options, thoughtLevels: thoughtLevels,
            currentModelId: model, currentThoughtLevelId: effort ?? "default",
            modelConfigId: nil, thoughtLevelConfigId: nil))
    }

    static func start(profile: ApiAgentProfileInfo, connection: ApiConnectionConfigInfo,
                      vaultRoot: String, localSessionID: String, permissionMode: AgentPermissionMode,
                      initialMessages: [ApiHistoryMessageInfo], model: String? = nil,
                      availableModels: [String] = [], effort: String?,
                      thoughtLevels: [AgentThoughtLevelOptionInfo],
                      factory: any AgentApiRuntimeFactory) throws -> AgentApiSessionBridge {
        let trimmedModel = model?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedModel = (trimmedModel?.isEmpty == false ? trimmedModel! : profile.model)
        let staging = try makeStagingDirectory(for: URL(fileURLWithPath: vaultRoot, isDirectory: true))
        do {
            let handle = try factory.makeRuntime().start(config: ApiSessionStartConfig(connection: connection,
                vaultRoot: vaultRoot, temporary: staging.path, model: resolvedModel, reasoningEffort: effort,
                temperature: profile.temperature, maxTokens: profile.maxTokens, maxSteps: profile.maxSteps,
                permissionMode: permissionMode, initialMessages: initialMessages))
            return AgentApiSessionBridge(handle: handle, adapter: profile.format.adapterID,
                localSessionID: localSessionID, staging: staging, model: resolvedModel,
                availableModels: availableModels, effort: effort, thoughtLevels: thoughtLevels)
        } catch {
            try? FileManager.default.removeItem(at: staging)
            throw error
        }
    }

    static func normalizedModels(_ models: [String]) -> [String] {
        var seen: Set<String> = []
        var result: [String] = []
        for raw in models {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, seen.insert(trimmed).inserted else { continue }
            result.append(trimmed)
        }
        return result
    }

    static func resolvedModelIDs(
        for profile: ApiAgentProfileInfo,
        cachedModels: [String]?,
        selectedModel: String?
    ) -> [String] {
        let cached = cachedModels.map(normalizedModels) ?? []
        var candidates = cached.isEmpty
            ? normalizedModels(AgentApiConfiguration.preset(for: profile.baseUrl)?.models ?? [])
            : cached
        if let selected = selectedModel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !selected.isEmpty, !candidates.contains(selected) {
            candidates.append(selected)
        }
        let profileModel = profile.model.trimmingCharacters(in: .whitespacesAndNewlines)
        if !profileModel.isEmpty, !candidates.contains(profileModel) {
            candidates.append(profileModel)
        }
        return candidates
    }

    static func buildModelOptions(
        availableModels: [String],
        currentModel: String,
        thoughtLevels: [AgentThoughtLevelOptionInfo]
    ) -> [AgentModelOptionInfo] {
        var models = normalizedModels(availableModels)
        let trimmedCurrent = currentModel.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedCurrent.isEmpty, !models.contains(trimmedCurrent) {
            models.append(trimmedCurrent)
        }
        return models.map { model in
            AgentModelOptionInfo(id: model, name: model, description: nil,
                                 thoughtLevels: thoughtLevels, defaultThoughtLevelId: nil)
        }
    }

    static func makeStagingDirectory(for vault: URL) throws -> URL {
        let manager = FileManager.default
        let root = vault.resolvingSymlinksInPath().standardizedFileURL
        let staging = try manager.url(for: .itemReplacementDirectory, in: .userDomainMask,
                                      appropriateFor: root, create: true).resolvingSymlinksInPath()
        do {
            let rootDevice = try manager.attributesOfItem(atPath: root.path)[.systemNumber] as? NSNumber
            let stagingDevice = try manager.attributesOfItem(atPath: staging.path)[.systemNumber] as? NSNumber
            let isInsideVault = staging.pathComponents.starts(with: root.pathComponents)
            // Native volume-root replacement directories are cleaned after the session.
            let relative = staging.pathComponents.dropFirst(root.pathComponents.count)
            let isSystemReplacement = relative.first == ".TemporaryItems" && staging.lastPathComponent.hasPrefix("NSIRD_")
            guard rootDevice != nil, rootDevice == stagingDevice, !isInsideVault || isSystemReplacement else {
                throw CoreError.Failure(kind: "agent.invalid_config")
            }
            return staging
        } catch {
            try? manager.removeItem(at: staging)
            throw error
        }
    }

    static func initialMessages(from timeline: [AgentTimelineItem]) -> [ApiHistoryMessageInfo] {
        var messages: [ApiHistoryMessageInfo] = []
        for item in timeline {
            switch item {
            case let .user(message) where !message.text.isEmpty:
                messages.append(.user(text: message.text))
            case let .assistant(message) where !message.text.isEmpty:
                if case let .assistant(previous)? = messages.last {
                    messages[messages.count - 1] = .assistant(text: previous + "\n" + message.text)
                } else {
                    messages.append(.assistant(text: message.text))
                }
            default:
                continue
            }
        }
        return messages
    }

    @MainActor static func thoughtLevels() -> [AgentThoughtLevelOptionInfo] {
        [
            AgentThoughtLevelOptionInfo(id: "default", name: L10n.string("Default"), description: nil),
            AgentThoughtLevelOptionInfo(id: "low", name: L10n.string("Low"), description: nil),
            AgentThoughtLevelOptionInfo(id: "medium", name: L10n.string("Medium"), description: nil),
            AgentThoughtLevelOptionInfo(id: "high", name: L10n.string("High"), description: nil),
        ]
    }

    func updateAvailableModels(_ models: [String], thoughtLevels: [AgentThoughtLevelOptionInfo]) {
        let normalized = Self.normalizedModels(models)
        guard !normalized.isEmpty else { return }
        controls.withLock { state in
            let currentModel = state.currentModelId ?? ""
            state.models = Self.buildModelOptions(
                availableModels: normalized,
                currentModel: currentModel,
                thoughtLevels: thoughtLevels
            )
        }
    }

    func controlsSnapshot() -> AgentSessionControlsInfo {
        controls.withLock { $0 }
    }

    func setModel(_ model: String) throws {
        try handle.setModel(model: model)
        controls.withLock { $0.currentModelId = model }
    }

    func setThoughtLevel(_ level: String) throws {
        try handle.setReasoningEffort(effort: level == "default" ? nil : level)
        controls.withLock { $0.currentThoughtLevelId = level }
    }

    private let closedLock = Mutex(false)

    func close() throws {
        let shouldClose = closedLock.withLock { closed -> Bool in
            if closed { return false }
            closed = true
            return true
        }
        guard shouldClose else { return }
        defer { try? FileManager.default.removeItem(at: staging) }
        try handle.close()
    }

    deinit {
        let shouldClose = closedLock.withLock { closed -> Bool in
            if closed { return false }
            closed = true
            return true
        }
        guard shouldClose else { return }
        let handle = self.handle
        let staging = self.staging
        DispatchQueue.global(qos: .utility).async {
            try? handle.close()
            try? FileManager.default.removeItem(at: staging)
        }
    }

    func pollEvents() -> [AgentPanelEvent] {
        guard let first = handle.pollEvent(timeoutMs: 100) else { return [] }
        let mappedFirst = map(first)
        var result = [mappedFirst]
        // 先排空当前已就绪事件，再对纯流式 delta 开启 ~33 ms 批合并窗口降低主线程唤醒频率。
        while result.count < 128, let event = handle.pollEvent(timeoutMs: 0) {
            result.append(map(event))
        }
        func isCoalescableDelta(_ event: AgentPanelEvent) -> Bool {
            switch event {
            case .update(.textDelta), .update(.thoughtDelta): true
            default: false
            }
        }
        guard result.count < 128, result.allSatisfy(isCoalescableDelta) else { return result }
        let deadline = ProcessInfo.processInfo.systemUptime + 0.033
        while result.count < 128 {
            let remaining = deadline - ProcessInfo.processInfo.systemUptime
            guard remaining > 0 else { break }
            let timeoutMs = max(1, UInt32(min(remaining * 1000, Double(UInt32.max))))
            guard let next = handle.pollEvent(timeoutMs: timeoutMs) else { break }
            let mapped = map(next)
            result.append(mapped)
            if !isCoalescableDelta(mapped) { break }
        }
        return result
    }

    private func map(_ event: ApiAgentEventInfo) -> AgentPanelEvent {
        switch event {
        case let .ready(_, capabilities):
            return .ready(adapter: adapter, sessionID: localSessionID,
                          model: controlsSnapshot().currentModelId, turnModel: nil, capabilities: capabilities)
        case let .turnStarted(id):
            return .update(.turnStarted(turnId: id))
        case let .textDelta(id, text):
            return .update(.textDelta(turnId: id, itemId: 0, text: text))
        case let .thoughtDelta(id, text):
            return .update(.thoughtDelta(turnId: id, itemId: 0, text: text))
        case let .toolUpdated(turn, item, kind, title, status, content):
            return .update(.toolUpdated(turnId: turn, itemId: item, kind: kind, title: title,
                status: status, structuredContent: [], content: content))
        case let .approvalRequested(id, turn, item, title, options):
            return .update(.approvalRequested(approvalId: id, turnId: turn, itemId: item, title: title, options: options))
        case let .approvalResolved(id, disposition):
            return .update(.approvalResolved(approvalId: id, disposition: disposition))
        case let .usageUpdated(turn, usage):
            return .update(.usageUpdated(turnId: turn, usage: usage))
        case let .turnFinished(turn, status):
            return .update(.turnFinished(turnId: turn, status: status, usage: nil, resolvedModel: nil))
        case let .error(_, code):
            return .update(.error(code: code, stage: "turn", protocolCode: nil))
        case .exited:
            return .update(.exited(code: nil, signal: nil, requested: false, groupReaped: true))
        }
    }
}
