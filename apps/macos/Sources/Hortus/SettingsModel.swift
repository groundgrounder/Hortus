import AppKit
import HortusCore
import SwiftUI

/// 设置界面展示的本机已安装官方协议 Agent；由核心只读静态发现，不启动任何外部进程。
struct DetectedAgent: Identifiable, Hashable {
    let id: String
    let displayName: String
    let binaryName: String
    let executable: String
    let adapter: String
    let suggestedArgs: [String]
    let canonicalExecutable: String

    init(
        id: String,
        displayName: String,
        binaryName: String,
        executable: String,
        adapter: String,
        suggestedArgs: [String],
        canonicalExecutable: String? = nil
    ) {
        self.id = id
        self.displayName = displayName
        self.binaryName = binaryName
        self.executable = executable
        self.adapter = adapter
        self.suggestedArgs = suggestedArgs
        self.canonicalExecutable = canonicalExecutable
            ?? URL(fileURLWithPath: executable).standardizedFileURL.path
    }
}

/// 设置界面编辑中的协议 Agent 配置档。
struct EditableAgentProfile: Identifiable, Hashable {
    let id: String
    var name: String
    var command: String
    var args: [String]
    var adapter: String
    var homeMode: String = "native"
    var env: [String: String] = [:]
    var envUnset: [String] = []
    var proxyMode: String? = nil
    var proxyUrl: String? = nil
    var proxyProfile: String? = nil
}

/// 设置窗口的唯一状态：读取 `config.toml` 快照、校验并保存，再把结果广播给所有窗口。
@Observable @MainActor
final class SettingsModel {
    enum Tab: Hashable {
        case general
        case terminal
        case agent
        case configuration
    }

    let application: ApplicationWorkspace
    let api: AgentApiSettings
    @ObservationIgnored private var inactiveCLIProfiles: [String: EditableAgentProfile] = [:]
    @ObservationIgnored private var inactiveAPIProfiles: [String: EditableApiAgentProfile] = [:]
    var tab: Tab = .general
    var fontSize = 15.0
    var defaultView = "reading"
    var bodyFont: String?
    var codeFont: String?
    var terminalFont: String?
    var showToolbarLabels = false
    var externalEditorPresets: [ExternalEditorPresetInfo] = HortusCore.externalEditorPresets()
    var agentProtocolPresets: [AgentProtocolPreset] = AgentProtocolPreset.all(from: HortusCore.protocolAgentPresets())
    var externalEditorPreset: String = "system"
    var externalEditorCommand: String = ""
    var externalEditorArgs: [String] = []
    var externalEditorArgsText: String = ""
    var externalEditorProbe: ExternalEditorProbeInfo?
    var externalEditorValidationError: String?
    var agentCommand = "" { didSet { if oldValue != agentCommand { cancelAgentConnectionTest() } } }
    var agentArgs: [String] = [] { didSet { if oldValue != agentArgs { cancelAgentConnectionTest() } } }
    var agentArgsText = ""
    var agentAdapter = "acp" { didSet { if oldValue != agentAdapter { cancelAgentConnectionTest() } } }
    var agentProxyMode = "follow" { didSet { if oldValue != agentProxyMode { cancelAgentConnectionTest() } } }
    var agentProxyURL = "" { didSet { if oldValue != agentProxyURL { cancelAgentConnectionTest() } } }
    var agentEnvText = "" { didSet { if oldValue != agentEnvText { cancelAgentConnectionTest() } } }
    var agentEnvUnsetText = "" { didSet { if oldValue != agentEnvUnsetText { cancelAgentConnectionTest() } } }
    var envValidationError: String?
    var agentProfiles: [EditableAgentProfile] = [] {
        didSet {
            refreshCanonicalCommandsCache()
            recomputeUnaddedDetectedAgents()
        }
    }
    var selectedProfileID: String? {
        didSet {
            if oldValue != selectedProfileID { cancelAgentConnectionTest() }
        }
    }
    var agentDefaultProfile: String?
    var cliStatus: CLIHelper.SymlinkStatus = .notInstalled
    var cliMessage: String?
    var cliMessageIsError = false
    var probe: AgentProbeInfo?
    var detectedAgents: [DetectedAgent] = [] {
        didSet {
            recomputeUnaddedDetectedAgents()
        }
    }
    private(set) var unaddedDetectedAgents: [DetectedAgent] = []
    @ObservationIgnored private var canonicalCommandCache: [String: String] = [:]
    @ObservationIgnored private var canonicalCommandTask: Task<Void, Never>?
    var agentScanning = false
    var agentScanComplete = false
    var configPath = ""
    var digest: String?
    var diagnostics: [String] = []
    var bodyFontFamilies: [String] = []
    var fontFamilies: [String] = []
    var localizedFontNames: [String: String] = [:]
    var fontsLoading = true
    #if DEBUG
    var inspectionApiAdvancedExpanded = false
    var inspectionBodyFontPopoverPresented = false
    var inspectionCodeFontPopoverPresented = false
    #endif
    var loading = true
    var saving = false
    var statusMessage: String?
    var statusIsError = false
    var conflict = false
    @ObservationIgnored var loginPathOverride: String?
    @ObservationIgnored nonisolated(unsafe) private var probeTask: Task<Void, Never>?
    @ObservationIgnored private var runtimeFactory: any AgentRuntimeFactory
    @ObservationIgnored nonisolated(unsafe) private var agentConnectionTask: Task<Void, Never>?
    @ObservationIgnored nonisolated(unsafe) private var agentConnectionCancellation: AgentOpenCancellation?
    var agentConnectionTesting = false
    var agentConnectionResult: Result<AgentProtocolProbeInfo, Error>?
    @ObservationIgnored nonisolated(unsafe) private var externalEditorProbeTask: Task<Void, Never>?
    @ObservationIgnored nonisolated(unsafe) private var agentScanTask: Task<Void, Never>?
    @ObservationIgnored private var loginPath: String?
    @ObservationIgnored private var loaded = false
    /// 保留 1.4.0 旧配置中的非协议配置档与单命令字段，确保升级加载不报错且无损兼容。
    @ObservationIgnored private var preservedLegacyProfiles: [StructuredAgentProfileInfo] = []
    @ObservationIgnored private var legacyAgentCommand: String?
    @ObservationIgnored private var legacyAgentArgs: [String] = []
    @ObservationIgnored private var loadedHadProtocolProfiles = false
    /// 保留未通过解析的各配置档环境变量草稿，防止切换/新增/保存时静默丢弃用户输入。
    @ObservationIgnored private var rawEnvDraftByProfile: [String: (env: String, unset: String)] = [:]
    @ObservationIgnored private var lastFetchedApiModels: [String: (format: ApiProviderFormat, baseUrl: String, models: [String])] = [:]

    init(application: ApplicationWorkspace,
         runtimeFactory: any AgentRuntimeFactory = ProductionAgentRuntimeFactory(),
         apiRuntimeFactory: any AgentApiRuntimeFactory = ProductionAgentApiRuntimeFactory()) {
        self.application = application
        self.api = AgentApiSettings(secrets: application.agentApiSecrets, runtimeFactory: apiRuntimeFactory)
        self.runtimeFactory = runtimeFactory
        showToolbarLabels = application.showToolbarLabels
        self.api.onModelsFetched = { [weak self] id, format, baseUrl, models in
            guard let self else { return }
            let normalized = AgentApiSessionBridge.normalizedModels(models)
            guard !normalized.isEmpty else { return }
            let normalizedURL = AgentApiConfiguration.validBaseURL(baseUrl) ?? baseUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            self.lastFetchedApiModels[id] = (format: format, baseUrl: normalizedURL, models: normalized)
            if let saved = self.application.apiAgentProfiles.first(where: { $0.id == id }),
               saved.format == format,
               (AgentApiConfiguration.validBaseURL(saved.baseUrl) ?? saved.baseUrl) == normalizedURL {
                self.application.applyApiModels(normalized, for: id)
            }
        }
    }

    deinit {
        probeTask?.cancel()
        agentScanTask?.cancel()
        externalEditorProbeTask?.cancel()
        agentConnectionTask?.cancel()
        agentConnectionCancellation?.cancel()
    }

    var fontSizeIsValid: Bool {
        fontSize.isFinite && (9.0...40.0).contains(fontSize)
    }

    var bodyFontAvailability: FontAvailability {
        AppFonts.bodyFontAvailability(family: bodyFont)
    }

    var codeFontAvailability: FontAvailability {
        AppFonts.monospacedFontAvailability(family: codeFont)
    }

    var terminalFontAvailability: FontAvailability {
        AppFonts.monospacedFontAvailability(family: terminalFont)
    }

    var terminalFontUnavailable: Bool {
        switch terminalFontAvailability {
        case .notInstalled, .notMonospaced: true
        case .systemDefault, .installed: false
        }
    }

    var canSave: Bool {
        !saving && loaded && application.core != nil && fontSizeIsValid
    }

    var profileIDs: [String] { agentProfiles.map(\.id) + api.profiles.map(\.id) }

    var effectiveDefaultProfileID: String? {
        if let id = agentDefaultProfile, profileIDs.contains(id) { return id }
        return profileIDs.first
    }

    var selectedApiProfile: EditableApiAgentProfile? {
        api.profiles.first { $0.id == selectedProfileID }
    }

    var selectedProtocol: String { selectedApiProfile == nil ? agentAdapter : "api" }

    func updateApiProfile(_ update: (inout EditableApiAgentProfile) -> Void) {
        guard let index = api.profiles.firstIndex(where: { $0.id == selectedProfileID }) else { return }
        let previous = api.profiles[index]
        update(&api.profiles[index])
        let current = api.profiles[index]
        guard current != previous else { return }
        let connectionChanged = current.info.format != previous.info.format
            || current.info.baseUrl != previous.info.baseUrl
            || current.info.proxyMode != previous.info.proxyMode
            || current.info.proxyUrl != previous.info.proxyUrl
            || current.info.proxyProfile != previous.info.proxyProfile
        if connectionChanged {
            lastFetchedApiModels.removeValue(forKey: current.id)
            api.cancelRequest()
            return
        }
        let generationChanged = current.info.model != previous.info.model
            || current.info.reasoningEffort != previous.info.reasoningEffort
            || current.info.temperature != previous.info.temperature
            || current.info.maxTokens != previous.info.maxTokens
            || current.info.maxSteps != previous.info.maxSteps
            || current.temperature != previous.temperature
            || current.maxTokens != previous.maxTokens
            || current.maxSteps != previous.maxSteps
        if generationChanged {
            api.cancelProbe()
        }
    }

    @discardableResult
    func addApiProfile() -> String {
        syncCurrentProfileFromFields()
        let id = "api-" + UUID().uuidString.lowercased()
        let name = L10n.string("Custom API")
        api.profiles.append(EditableApiAgentProfile(id: id, name: name,
            preset: AgentApiConfiguration.presets.first))
        selectApiProfile(id)
        return id
    }

    private func selectApiProfile(_ id: String) {
        selectedProfileID = id
        clearEditorFields()
        api.refreshKeyStatus(id)
        scheduleProbe()
    }

    func selectApiProvider(_ providerID: String) {
        let currentProviderID = AgentApiConfiguration.preset(for: selectedApiProfile?.info.baseUrl ?? "")?.id ?? "custom"
        if currentProviderID == providerID { return }
        guard let preset = AgentApiConfiguration.presets.first(where: { $0.id == providerID }) else {
            updateApiProfile { $0.info.baseUrl = "" }
            return
        }
        updateApiProfile { profile in
            let usesPresetName = AgentApiConfiguration.presets.contains { $0.displayName == profile.info.name }
            if profile.info.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                || profile.info.name == L10n.string("Custom API") || usesPresetName {
                profile.info.name = preset.displayName
            }
            profile.info.format = preset.format
            profile.info.baseUrl = preset.baseUrl
            profile.info.model = preset.models.first ?? ""
        }
    }

    func testApiConnection() {
        guard let profile = selectedApiProfile else { return }
        api.start(.probe, for: profile)
    }

    func fetchApiModels() {
        guard let profile = selectedApiProfile else { return }
        api.start(.models, for: profile)
    }

    func selectApiModel(_ model: String) {
        updateApiProfile { $0.info.model = model }
    }

    var selectedProfile: EditableAgentProfile? {
        guard let id = selectedProfileID else { return nil }
        return agentProfiles.first { $0.id == id }
    }

    /// 后台预计算命令行与已发现 Agent 的真实路径，避免在 SwiftUI `body` 渲染期同步调用 `realpath`。
    private func recomputeUnaddedDetectedAgents() {
        unaddedDetectedAgents = detectedAgents.filter { !isDetectedAgentConfigured($0) }
    }

    private func refreshCanonicalCommandsCache() {
        let missing = Array(Set(agentProfiles.map {
            $0.command.trimmingCharacters(in: .whitespacesAndNewlines)
        }.filter { !$0.isEmpty && canonicalCommandCache[$0] == nil }))
        guard !missing.isEmpty else { return }
        canonicalCommandTask?.cancel()
        canonicalCommandTask = Task { @MainActor [weak self] in
            let resolved: [String: String] = await Task.detached {
                var table: [String: String] = [:]
                for cmd in missing {
                    table[cmd] = URL(fileURLWithPath: cmd).resolvingSymlinksInPath().standardizedFileURL.path
                }
                return table
            }.value
            guard !Task.isCancelled, let self else { return }
            for (cmd, path) in resolved {
                self.canonicalCommandCache[cmd] = path
            }
            self.recomputeUnaddedDetectedAgents()
        }
    }

    func isDetectedAgentConfigured(_ agent: DetectedAgent) -> Bool {
        let targetAdapter = AgentProtocolBridge.normalizedAdapter(agent.adapter)
        let targetExec = agent.canonicalExecutable
        return agentProfiles.contains { profile in
            guard AgentProtocolBridge.normalizedAdapter(profile.adapter) == targetAdapter else {
                return false
            }
            let cmd = profile.command.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cmd.isEmpty else { return false }
            if cmd == agent.executable || cmd == agent.binaryName {
                return true
            }
            let cmdBase = URL(fileURLWithPath: cmd).lastPathComponent
            if cmdBase == agent.binaryName {
                return true
            }
            if let cached = canonicalCommandCache[cmd] {
                return cached == targetExec
            }
            return URL(fileURLWithPath: cmd).standardizedFileURL.path == targetExec
        }
    }

    func load() async {
        cancelAgentConnectionTest()
        guard let core = application.core else {
            loading = false
            statusMessage = L10n.string("Hortus configuration is unavailable")
            statusIsError = true
            return
        }
        loading = true
        defer { loading = false }
        do {
            let (info, apiProfiles, editorConfig) = try await Task.detached {
                let info = try core.editableConfigStructured()
                let profiles = try core.apiAgentProfiles()
                let editor = try core.externalEditorConfig()
                guard try core.editableConfigStructured().digest == info.digest else {
                    throw CoreError.Failure(kind: "config.externally_modified")
                }
                return (info, profiles, editor)
            }.value
            api.load(apiProfiles)
            apply(info)
            applyExternalEditor(editorConfig)
            loaded = true
            statusMessage = nil
            statusIsError = false
            envValidationError = nil
            externalEditorValidationError = nil
            conflict = false
        } catch {
            statusMessage = AgentProtocolBridge.localizeError(error)
            statusIsError = true
            return
        }
        refreshCLIStatus()
        refreshDetectedAgents()
        scheduleProbe()
        scheduleExternalEditorProbe()
    }

    var selectedProfileName: String {
        get {
            if let profile = selectedApiProfile { return profile.info.name }
            guard let id = selectedProfileID,
                  let profile = agentProfiles.first(where: { $0.id == id }) else { return "" }
            return profile.name
        }
        set {
            if selectedApiProfile != nil {
                updateApiProfile { $0.info.name = newValue }
                return
            }
            guard let id = selectedProfileID,
                  let index = agentProfiles.firstIndex(where: { $0.id == id }) else { return }
            if agentProfiles[index].name != newValue {
                cancelAgentConnectionTest()
                agentProfiles[index].name = newValue
            }
        }
    }

    func updateAgentArgsFromText(_ raw: String) {
        agentArgsText = raw
        agentArgs = AgentProtocolBridge.parseArguments(raw)
        syncCurrentProfileFromFields()
        scheduleProbe()
    }

    func syncCurrentProfileFromFields() {
        guard let id = selectedProfileID,
              let index = agentProfiles.firstIndex(where: { $0.id == id }) else { return }
        let normalizedAdapter = AgentProtocolBridge.normalizedAdapter(agentAdapter) ?? "acp"
        agentProfiles[index].command = agentCommand
        agentProfiles[index].args = agentArgs
        agentProfiles[index].adapter = normalizedAdapter
        if agentProfiles[index].homeMode.isEmpty {
            agentProfiles[index].homeMode = "native"
        }
        agentProfiles[index].proxyMode = agentProxyMode
        if agentProxyMode == "force_proxy" {
            let trimmed = agentProxyURL.trimmingCharacters(in: .whitespacesAndNewlines)
            agentProfiles[index].proxyUrl = trimmed.isEmpty ? nil : trimmed
        } else {
            agentProfiles[index].proxyUrl = nil
        }
        if case let .success(parsedEnv) = AgentProtocolBridge.parseEnvOverrides(agentEnvText) {
            agentProfiles[index].env = parsedEnv
        }
        if case let .success(parsedUnset) = AgentProtocolBridge.parseEnvUnset(agentEnvUnsetText) {
            agentProfiles[index].envUnset = parsedUnset
        }
        if envValidationErrorMessage(envText: agentEnvText, unsetText: agentEnvUnsetText) != nil {
            rawEnvDraftByProfile[id] = (env: agentEnvText, unset: agentEnvUnsetText)
        } else {
            rawEnvDraftByProfile.removeValue(forKey: id)
        }
    }

    #if DEBUG
    func setInspectionRuntimeFactory(_ factory: any AgentRuntimeFactory) {
        runtimeFactory = factory
    }
    #endif

    func cancelAgentConnectionTest() {
        api.cancelRequest()
        agentConnectionCancellation?.cancel()
        agentConnectionTask?.cancel()
        agentConnectionTask = nil
        agentConnectionCancellation = nil
        agentConnectionTesting = false
        agentConnectionResult = nil
    }

    func testAgentConnection() {
        cancelAgentConnectionTest()
        guard let profile = selectedProfile, let core = application.core else { return }
        guard case let .success(env) = AgentProtocolBridge.parseEnvOverrides(agentEnvText),
              case let .success(unset) = AgentProtocolBridge.parseEnvUnset(agentEnvUnsetText) else {
            envValidationError = envValidationErrorMessage(envText: agentEnvText, unsetText: agentEnvUnsetText)
            return
        }
        guard agentProxyMode != "force_proxy" || AgentProtocolBridge.validateProxyURL(agentProxyURL) != nil else {
            envValidationError = AgentProtocolBridge.localizeErrorKey("agent.proxy_url_missing")
            return
        }
        envValidationError = nil
        let current = EditableAgentProfile(id: profile.id, name: profile.name, command: agentCommand,
            args: agentArgs, adapter: agentAdapter, homeMode: profile.homeMode, env: env,
            envUnset: unset, proxyMode: agentProxyMode, proxyUrl: agentProxyURL)
        let cancellation = AgentOpenCancellation()
        agentConnectionCancellation = cancellation
        agentConnectionTesting = true
        let overridePath = loginPathOverride
        let factory = runtimeFactory
        agentConnectionTask = Task { [weak self] in
            let outcome: Result<AgentProtocolProbeInfo, Error>
            do {
                let snapshot: LoginShellEnvironment.Snapshot
                if let override = overridePath {
                    snapshot = .init(path: override, proxyEnvironment: [:])
                } else {
                    snapshot = await LoginShellEnvironment.resolvedEnvironment()
                }
                let path = snapshot.path
                guard !Task.isCancelled else { return }
                let structured = StructuredAgentProfileInfo(id: current.id, name: current.name,
                    command: current.command, args: current.args, adapter: current.adapter,
                    homeMode: current.homeMode, env: current.env, envUnset: current.envUnset,
                    proxyMode: current.proxyMode ?? "follow", proxyUrl: current.proxyUrl,
                    proxyProfile: nil)
                let config = try AgentProtocolBridge.buildSessionStartConfig(profile: structured,
                    resolvedExecutable: nil, vaultRoot: FileManager.default.temporaryDirectory.path,
                    effectivePath: core.effectiveAgentPath(loginPath: path), hortusCLIPath: nil,
                    permissionMode: .interactive, systemProxy: AgentProtocolBridge.readSystemProxySettings(),
                    processEnvironment: ProcessInfo.processInfo.environment,
                    loginProxyEnvironment: snapshot.proxyEnvironment)
                let result = try await Task.detached {
                    let runtime = try factory.makeRuntime()
                    return try runtime.probeProtocol(config: config, timeoutMs: 8_000, cancellation: cancellation)
                }.value
                outcome = .success(result)
            } catch {
                outcome = .failure(error)
            }
            guard !Task.isCancelled, let self, agentConnectionCancellation === cancellation else { return }
            agentConnectionResult = outcome
            agentConnectionTask = nil
            agentConnectionTesting = false
            agentConnectionCancellation = nil
        }
    }

    private func envValidationErrorMessage(envText: String, unsetText: String) -> String? {
        if case let .failure(err) = AgentProtocolBridge.parseEnvOverrides(envText) {
            return L10n.string(
                "Invalid environment entry on line %d. Use KEY=VALUE with a non-empty key.",
                err.line
            )
        }
        if case let .failure(err) = AgentProtocolBridge.parseEnvUnset(unsetText) {
            return L10n.string(
                "Invalid variable name to remove on line %d.",
                err.line
            )
        }
        return nil
    }

    private func loadFields(from profile: EditableAgentProfile) {
        agentCommand = profile.command
        agentArgs = profile.args
        agentArgsText = AgentProtocolBridge.formatArguments(profile.args)
        agentAdapter = AgentProtocolBridge.normalizedAdapter(profile.adapter) ?? "acp"
        agentProxyMode = AgentProtocolBridge.proxyModeKey(for: profile.proxyMode)
        agentProxyURL = profile.proxyUrl ?? ""
        if let draft = rawEnvDraftByProfile[profile.id] {
            agentEnvText = draft.env
            agentEnvUnsetText = draft.unset
            envValidationError = envValidationErrorMessage(envText: draft.env, unsetText: draft.unset)
        } else {
            agentEnvText = AgentProtocolBridge.formatEnvOverrides(profile.env)
            agentEnvUnsetText = AgentProtocolBridge.formatEnvUnset(profile.envUnset)
            envValidationError = nil
        }
    }

    private func clearEditorFields() {
        agentCommand = ""
        agentArgs = []
        agentArgsText = ""
        agentAdapter = "acp"
        agentProxyMode = "follow"
        agentProxyURL = ""
        agentEnvText = ""
        agentEnvUnsetText = ""
        envValidationError = nil
        probe = nil
    }

    func selectProfile(_ id: String) {
        if id == selectedProfileID { return }
        if selectedProfile != nil,
           let err = envValidationErrorMessage(envText: agentEnvText, unsetText: agentEnvUnsetText) {
            envValidationError = err
            statusMessage = err
            statusIsError = true
            return
        }
        syncCurrentProfileFromFields()
        if api.profiles.contains(where: { $0.id == id }) {
            selectApiProfile(id)
            return
        }
        guard let profile = agentProfiles.first(where: { $0.id == id }) else { return }
        selectedProfileID = id
        loadFields(from: profile)
        scheduleProbe()
    }

    func setAgentAdapter(_ raw: String) {
        let defaultID = effectiveDefaultProfileID
        if raw == "api" {
            guard let profile = selectedProfile else { return }
            syncCurrentProfileFromFields()
            inactiveCLIProfiles[profile.id] = selectedProfile
            agentProfiles.removeAll { $0.id == profile.id }
            var draft = inactiveAPIProfiles.removeValue(forKey: profile.id)
                ?? EditableApiAgentProfile(id: profile.id, name: profile.name,
                    preset: AgentApiConfiguration.presets.first { $0.id == "openai" })
            draft.info.name = profile.name
            api.profiles.append(draft)
            agentDefaultProfile = defaultID
            cancelAgentConnectionTest()
            selectApiProfile(profile.id)
            return
        }
        if let profile = selectedApiProfile {
            inactiveAPIProfiles[profile.id] = profile
            api.profiles.removeAll { $0.id == profile.id }
            var cli = inactiveCLIProfiles.removeValue(forKey: profile.id)
                ?? EditableAgentProfile(id: profile.id, name: profile.info.name, command: "", args: [], adapter: raw)
            cli.name = profile.info.name
            cli.adapter = raw
            agentProfiles.append(cli)
            agentDefaultProfile = defaultID
            cancelAgentConnectionTest()
            loadFields(from: cli)
        }
        let normalized = AgentProtocolBridge.normalizedAdapter(raw) ?? "acp"
        agentAdapter = normalized
        envValidationError = nil
        syncCurrentProfileFromFields()
        scheduleProbe()
    }

    /// 点击本机已安装项的「+ 添加」：始终追加并选中新配置档，绝不覆盖当前编辑项。
    @discardableResult
    func addDetectedAgent(_ agent: DetectedAgent) -> EditableAgentProfile {
        syncCurrentProfileFromFields()
        let newID = makeProfileID(base: agent.id)
        let adapter = AgentProtocolBridge.normalizedAdapter(agent.adapter) ?? "acp"
        let profile = EditableAgentProfile(
            id: newID,
            name: agent.displayName,
            command: agent.executable,
            args: agent.suggestedArgs,
            adapter: adapter,
            homeMode: "native"
        )
        agentProfiles.append(profile)
        if effectiveDefaultProfileID == nil {
            agentDefaultProfile = newID
        }
        selectedProfileID = newID
        loadFields(from: profile)
        scheduleProbe()
        return profile
    }

    /// 从底栏 `+` 菜单按官方协议预设追加配置档并选中，绝不覆盖当前编辑项。
    @discardableResult
    func addPresetProfile(_ preset: AgentProtocolPreset) -> EditableAgentProfile {
        syncCurrentProfileFromFields()
        let detected = detectedAgents.first {
            $0.binaryName == preset.command
                && AgentProtocolBridge.normalizedAdapter($0.adapter) == preset.adapter
        }
        let newID = makeProfileID(base: preset.profileBaseID)
        let profile = EditableAgentProfile(
            id: newID,
            name: preset.displayName,
            command: detected?.executable ?? preset.command,
            args: detected?.suggestedArgs ?? preset.args,
            adapter: preset.adapter,
            homeMode: "native"
        )
        agentProfiles.append(profile)
        if effectiveDefaultProfileID == nil {
            agentDefaultProfile = newID
        }
        selectedProfileID = newID
        loadFields(from: profile)
        scheduleProbe()
        return profile
    }

    /// 从底栏 `+` 菜单新增自定义协议 Agent 并选中，绝不覆盖当前编辑项。
    @discardableResult
    func addCustomProfile(name: String? = nil) -> EditableAgentProfile {
        syncCurrentProfileFromFields()
        let resolvedName = name?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? name!
            : L10n.string("Custom Agent")
        let newID = makeProfileID(base: "custom")
        let profile = EditableAgentProfile(
            id: newID,
            name: resolvedName,
            command: "",
            args: [],
            adapter: "acp",
            homeMode: "native"
        )
        agentProfiles.append(profile)
        if effectiveDefaultProfileID == nil {
            agentDefaultProfile = newID
        }
        selectedProfileID = newID
        loadFields(from: profile)
        scheduleProbe()
        return profile
    }

    func deleteSelectedProfile() {
        guard let id = selectedProfileID else { return }
        deleteProfile(id)
    }

    func deleteProfile(_ id: String) {
        cancelAgentConnectionTest()
        let deletingSelected = selectedProfileID == id
        if !deletingSelected {
            syncCurrentProfileFromFields()
        }
        rawEnvDraftByProfile.removeValue(forKey: id)
        inactiveCLIProfiles.removeValue(forKey: id)
        inactiveAPIProfiles.removeValue(forKey: id)
        lastFetchedApiModels.removeValue(forKey: id)
        api.discardDraft(id)
        let removedIndex = profileIDs.firstIndex(of: id)
        agentProfiles.removeAll { $0.id == id }
        api.profiles.removeAll { $0.id == id }
        if agentDefaultProfile == id {
            agentDefaultProfile = profileIDs.first
        }
        if deletingSelected {
            selectedProfileID = nil
            clearEditorFields()
            let ids = profileIDs
            if !ids.isEmpty { selectProfile(ids[min(removedIndex ?? 0, ids.count - 1)]) }
        }
        scheduleProbe()
    }

    func setDefaultProfile(_ id: String) {
        guard profileIDs.contains(id) else { return }
        cancelAgentConnectionTest()
        agentDefaultProfile = id
    }

    private func makeProfileID(base: String) -> String {
        let existing = Set(profileIDs + preservedLegacyProfiles.map(\.id))
        if !existing.contains(base) { return base }
        var suffix = 2
        while existing.contains("\(base)-\(suffix)") { suffix += 1 }
        return "\(base)-\(suffix)"
    }

    func refreshCLIStatus() {
        cliStatus = CLIHelper.symlinkStatus()
    }

    func installCLISymlink() {
        do {
            let destination = try CLIHelper.installSymlink()
            refreshCLIStatus()
            cliMessage = destination.path
            cliMessageIsError = false
        } catch {
            refreshCLIStatus()
            cliMessage = error.localizedDescription
            cliMessageIsError = true
        }
    }

    func copyMCPConfiguration() {
        _ = CLIHelper.copyMCPConfiguration(vaultPath: application.active?.workspace.root)
        cliMessage = L10n.string("MCP configuration copied")
        cliMessageIsError = false
    }

    /// 后台只读扫描本机官方协议 CLI（`discoverProtocolAgents`）；绝不启动外部进程，不阻塞表单。
    func refreshDetectedAgents() {
        guard let core = application.core else { return }
        agentScanTask?.cancel()
        agentScanning = true
        let overridePath = loginPathOverride
        agentScanTask = Task { [weak self] in
            let resolvedLoginPath: String?
            if let overridePath {
                resolvedLoginPath = overridePath
            } else {
                resolvedLoginPath = await LoginShellEnvironment.resolvedPath()
            }
            guard !Task.isCancelled, let self else { return }
            self.loginPath = resolvedLoginPath
            let agents = await Task.detached {
                let searchPath = overridePath ?? core.effectiveAgentPath(loginPath: resolvedLoginPath)
                return core.discoverProtocolAgents(loginPath: searchPath).map { info in
                    DetectedAgent(
                        id: info.id,
                        displayName: info.displayName,
                        binaryName: info.binaryName,
                        executable: info.executable,
                        adapter: info.adapter,
                        suggestedArgs: info.suggestedArgs,
                        canonicalExecutable: URL(fileURLWithPath: info.executable).resolvingSymlinksInPath().standardizedFileURL.path
                    )
                }
            }.value
            guard !Task.isCancelled else { return }
            self.detectedAgents = agents
            self.agentScanning = false
            self.agentScanComplete = true
            self.scheduleProbe()
        }
    }

    func loadFonts() async {
        guard fontsLoading || fontFamilies.isEmpty || bodyFontFamilies.isEmpty else { return }
        let scanned = await Task.detached(priority: .userInitiated) {
            AppFonts.availableFamiliesWithLocalizedNames()
        }.value
        bodyFontFamilies = scanned.body
        fontFamilies = scanned.monospaced
        localizedFontNames = scanned.localizedNames
        fontsLoading = false
    }

    func selectExternalEditorPreset(_ id: String) {
        externalEditorPreset = id
        externalEditorValidationError = nil
        if id == "system" {
            externalEditorCommand = ""
            externalEditorArgs = []
            externalEditorArgsText = ""
            externalEditorProbe = nil
            return
        }
        if let preset = externalEditorPresets.first(where: { $0.id == id }) {
            externalEditorCommand = preset.command
            externalEditorArgs = preset.args
            externalEditorArgsText = AgentProtocolBridge.formatArguments(preset.args)
        } else if id == "custom" {
            if externalEditorArgs.isEmpty {
                externalEditorArgs = ["{file}"]
                externalEditorArgsText = "{file}"
            }
        }
        scheduleExternalEditorProbe()
    }

    func updateExternalEditorArgsFromText(_ raw: String) {
        externalEditorArgsText = raw
        externalEditorArgs = AgentProtocolBridge.parseArguments(raw)
        externalEditorValidationError = nil
        scheduleExternalEditorProbe()
    }

    func currentExternalEditorConfig() -> ExternalEditorConfigInfo {
        if externalEditorPreset == "system" {
            return ExternalEditorConfigInfo(preset: nil, command: nil, args: [], configured: false)
        }
        let trimmedCmd = externalEditorCommand.trimmingCharacters(in: .whitespacesAndNewlines)
        return ExternalEditorConfigInfo(
            preset: externalEditorPreset,
            command: trimmedCmd.isEmpty ? nil : trimmedCmd,
            args: externalEditorArgs,
            configured: true
        )
    }

    func validateExternalEditorForSave() -> Result<ExternalEditorConfigInfo, ValidationError> {
        let config = currentExternalEditorConfig()
        guard config.configured else {
            return .success(config)
        }
        guard let cmd = config.command, !cmd.isEmpty else {
            return .failure(ValidationError(message: L10n.macErrorKey("external_editor.command_missing")))
        }
        if cmd.contains("\0") || config.args.contains(where: { $0.contains("\0") }) {
            return .failure(ValidationError(message: L10n.macErrorKey("external_editor.invalid_argument")))
        }
        if cmd.contains("/") && !cmd.hasPrefix("/") {
            return .failure(ValidationError(message: L10n.macErrorKey("external_editor.command_not_absolute")))
        }
        if !config.args.contains(where: { $0.contains("{file}") }) {
            return .failure(ValidationError(message: L10n.macErrorKey("external_editor.file_placeholder_missing")))
        }
        return .success(config)
    }

    func scheduleExternalEditorProbe() {
        externalEditorProbeTask?.cancel()
        let config = currentExternalEditorConfig()
        guard config.configured else {
            externalEditorProbe = nil
            return
        }
        let currentLoginPath = loginPath ?? loginPathOverride
        externalEditorProbeTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled, let self, let core = application.core else { return }
            let status = await Task.detached {
                core.probeExternalEditor(config: config, loginPath: currentLoginPath)
            }.value
            guard !Task.isCancelled else { return }
            externalEditorProbe = status
        }
    }

    func chooseExternalEditorCommand() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = L10n.string("Choose")
        panel.message = L10n.string("Choose an external editor executable")
        if panel.runModal() == .OK, let url = panel.url {
            if externalEditorPreset == "system" {
                externalEditorPreset = "custom"
            }
            externalEditorCommand = url.path
            if externalEditorArgs.isEmpty {
                externalEditorArgs = ["{file}"]
                externalEditorArgsText = "{file}"
            }
            externalEditorValidationError = nil
            scheduleExternalEditorProbe()
        }
    }

    private func applyExternalEditor(_ config: ExternalEditorConfigInfo) {
        if !config.configured {
            externalEditorPreset = "system"
            externalEditorCommand = ""
            externalEditorArgs = []
            externalEditorArgsText = ""
            externalEditorProbe = nil
            return
        }
        let presetID = config.preset?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "custom"
        if presetID == "custom" || externalEditorPresets.contains(where: { $0.id == presetID }) {
            externalEditorPreset = presetID
        } else {
            externalEditorPreset = "custom"
        }
        if let preset = externalEditorPresets.first(where: { $0.id == externalEditorPreset }) {
            externalEditorCommand = config.command ?? preset.command
            externalEditorArgs = config.args.isEmpty ? preset.args : config.args
        } else {
            externalEditorCommand = config.command ?? ""
            externalEditorArgs = config.args
        }
        externalEditorArgsText = AgentProtocolBridge.formatArguments(externalEditorArgs)
    }

    private func apply(_ info: EditableConfigFullInfo) {
        configPath = info.configPath
        digest = info.digest
        fontSize = info.fontSize
        defaultView = info.defaultView
        bodyFont = info.bodyFont
        codeFont = info.codeFont
        terminalFont = info.terminalFont
        showToolbarLabels = application.showToolbarLabels
        legacyAgentCommand = info.agentCommand
        legacyAgentArgs = info.agentArgs

        var protocolProfiles: [EditableAgentProfile] = []
        var legacyProfiles: [StructuredAgentProfileInfo] = []
        for profile in info.agentProfiles {
            if let adapter = AgentProtocolBridge.normalizedAdapter(profile.adapter) {
                protocolProfiles.append(EditableAgentProfile(
                    id: profile.id,
                    name: profile.name,
                    command: profile.command,
                    args: profile.args,
                    adapter: adapter,
                    homeMode: profile.homeMode ?? "native",
                    env: profile.env,
                    envUnset: profile.envUnset,
                    proxyMode: profile.proxyMode,
                    proxyUrl: profile.proxyUrl,
                    proxyProfile: profile.proxyProfile
                ))
            } else {
                legacyProfiles.append(profile)
            }
        }
        agentProfiles = protocolProfiles
        preservedLegacyProfiles = legacyProfiles
        loadedHadProtocolProfiles = !protocolProfiles.isEmpty
        rawEnvDraftByProfile.removeAll()

        inactiveCLIProfiles.removeAll()
        inactiveAPIProfiles.removeAll()
        lastFetchedApiModels.removeAll()
        if let preferredDefault = info.agentDefaultProfile, profileIDs.contains(preferredDefault) {
            agentDefaultProfile = preferredDefault
        } else {
            agentDefaultProfile = profileIDs.first
        }

        let previous = selectedProfileID
        selectedProfileID = nil
        clearEditorFields()
        if let preferred = previous, profileIDs.contains(preferred) {
            selectProfile(preferred)
        } else if let preferred = effectiveDefaultProfileID {
            selectProfile(preferred)
        }
        diagnostics = info.diagnostics
    }

    struct ValidationError: Error, Equatable {
        let message: String
        var isAdvanced: Bool = false
    }

    /// 保存前校验所有协议配置档的环境变量与代理配置，并保留 1.4.0 旧配置档无损写回。
    func validatedProfilesForSave() -> Result<[StructuredAgentProfileInfo], ValidationError> {
        var working = agentProfiles
        if let selectedID = selectedProfileID,
           let index = working.firstIndex(where: { $0.id == selectedID }) {
            switch AgentProtocolBridge.parseEnvOverrides(agentEnvText) {
            case let .success(parsedEnv):
                working[index].env = parsedEnv
            case let .failure(err):
                return .failure(ValidationError(message: L10n.string(
                    "Invalid environment entry on line %d. Use KEY=VALUE with a non-empty key.",
                    err.line
                )))
            }
            switch AgentProtocolBridge.parseEnvUnset(agentEnvUnsetText) {
            case let .success(parsedUnset):
                working[index].envUnset = parsedUnset
            case let .failure(err):
                return .failure(ValidationError(message: L10n.string(
                    "Invalid variable name to remove on line %d.",
                    err.line
                )))
            }
            if agentProxyMode == "force_proxy" {
                guard let validURL = AgentProtocolBridge.validateProxyURL(agentProxyURL) else {
                    return .failure(ValidationError(message: L10n.string(
                        "Enter a valid proxy URL when custom proxy is selected."
                    )))
                }
                working[index].proxyMode = "force_proxy"
                working[index].proxyUrl = validURL
            } else if agentProxyMode == "force_direct" {
                working[index].proxyMode = "force_direct"
                working[index].proxyUrl = nil
                working[index].proxyProfile = nil
            } else {
                let keepFollow = working[index].proxyMode == "follow" || working[index].proxyProfile != nil
                working[index].proxyMode = keepFollow ? "follow" : nil
                working[index].proxyUrl = nil
            }
        }

        var output: [StructuredAgentProfileInfo] = preservedLegacyProfiles
        output.reserveCapacity(preservedLegacyProfiles.count + working.count)
        for profile in working {
            if profile.id != selectedProfileID,
               let draft = rawEnvDraftByProfile[profile.id],
               let err = envValidationErrorMessage(envText: draft.env, unsetText: draft.unset) {
                return .failure(ValidationError(message: err))
            }
            let normalizedAdapter = AgentProtocolBridge.normalizedAdapter(profile.adapter) ?? "acp"
            let modeKey = AgentProtocolBridge.proxyModeKey(for: profile.proxyMode)
            let finalProxyMode: String?
            let finalProxyURL: String?
            let finalProxyProfile: String?
            if modeKey == "force_proxy" {
                guard let validURL = AgentProtocolBridge.validateProxyURL(profile.proxyUrl ?? "") else {
                    return .failure(ValidationError(message: L10n.string(
                        "Enter a valid proxy URL when custom proxy is selected."
                    )))
                }
                finalProxyMode = "force_proxy"
                finalProxyURL = validURL
                finalProxyProfile = profile.proxyProfile
            } else if modeKey == "force_direct" {
                finalProxyMode = "force_direct"
                finalProxyURL = nil
                finalProxyProfile = nil
            } else if profile.proxyMode != nil || profile.proxyProfile != nil {
                finalProxyMode = "follow"
                finalProxyURL = nil
                finalProxyProfile = profile.proxyProfile
            } else {
                finalProxyMode = nil
                finalProxyURL = nil
                finalProxyProfile = nil
            }
            output.append(StructuredAgentProfileInfo(
                id: profile.id,
                name: profile.name,
                command: profile.command,
                args: profile.args,
                adapter: normalizedAdapter,
                homeMode: profile.homeMode.isEmpty ? "native" : profile.homeMode,
                env: profile.env,
                envUnset: profile.envUnset,
                proxyMode: finalProxyMode,
                proxyUrl: finalProxyURL,
                proxyProfile: finalProxyProfile
            ))
        }
        return .success(output)
    }

    /// 保存成功后立即更新应用级默认值与所有已打开窗口；返回 `true` 仅当真正写盘成功。
    @discardableResult
    func save(force: Bool = false) async -> Bool {
        guard let core = application.core, fontSizeIsValid, !saving else { return false }
        cancelAgentConnectionTest()
        saving = true
        defer { saving = false }
        syncCurrentProfileFromFields()
        let profilesToSave: [StructuredAgentProfileInfo]
        switch validatedProfilesForSave() {
        case let .success(profiles):
            profilesToSave = profiles
            envValidationError = nil
        case let .failure(err):
            envValidationError = err.message
            statusMessage = err.message
            statusIsError = true
            return false
        }
        var apiProfilesToSave: [ApiAgentProfileInfo] = []
        for draft in api.profiles {
            do {
                apiProfilesToSave.append(try draft.validated())
            } catch let error as ValidationError {
                selectProfile(draft.id)
                api.validation = error.message
                api.validationIsAdvanced = error.isAdvanced
                statusMessage = error.message
                statusIsError = true
                return false
            } catch {
                return false
            }
        }
        let editorToSave: ExternalEditorConfigInfo
        switch validateExternalEditorForSave() {
        case let .success(editor):
            editorToSave = editor
            externalEditorValidationError = nil
        case let .failure(err):
            externalEditorValidationError = err.message
            statusMessage = err.message
            statusIsError = true
            return false
        }
        // 当原配置含有协议配置档且全部协议配置档与旧配置档均已清空时，不再把 `[agent]` 兼容镜像当作旧单命令写回。
        let clearLegacyMirror = profilesToSave.isEmpty && loadedHadProtocolProfiles
        let input = EditableConfigInputInfo(
            fontSize: fontSize,
            defaultView: defaultView == "editing" ? "editing" : "reading",
            bodyFont: Self.normalizedFontInput(bodyFont),
            codeFont: Self.normalizedFontInput(codeFont),
            terminalFont: Self.normalizedFontInput(terminalFont),
            agentCommand: clearLegacyMirror ? nil : legacyAgentCommand,
            agentArgs: clearLegacyMirror ? [] : legacyAgentArgs
        )
        let defaultProfileToSave = effectiveDefaultProfileID
        do {
            let expected = force ? nil : digest
            let pendingShowToolbarLabels = showToolbarLabels
            let apiProfiles = apiProfilesToSave
            let previousApiProfilesByID = Dictionary(uniqueKeysWithValues: application.apiAgentProfiles.map { ($0.id, $0) })
            let info = try await Task.detached {
                try core.saveEditableConfigWithAllProfiles(input: input, agentProfiles: profilesToSave,
                    apiProfiles: apiProfiles, agentDefaultProfile: defaultProfileToSave,
                    externalEditor: editorToSave, expectedDigest: expected)
            }.value
            let pendingFetchedModels = lastFetchedApiModels
            api.applySavedProfiles(apiProfiles)
            let keysSaved = await api.commitKeys()
            application.applyShowToolbarLabels(pendingShowToolbarLabels)
            apply(info)
            applyExternalEditor(editorToSave)
            application.applySettings(fontSize: info.fontSize,
                                      defaultView: info.defaultView,
                                      bodyFont: info.bodyFont,
                                      codeFont: info.codeFont,
                                      terminalFont: info.terminalFont)
            for savedProfile in apiProfiles {
                let normalizedURL = AgentApiConfiguration.validBaseURL(savedProfile.baseUrl) ?? savedProfile.baseUrl
                if let fetched = pendingFetchedModels[savedProfile.id],
                   fetched.format == savedProfile.format,
                   fetched.baseUrl == normalizedURL {
                    application.applyApiModels(fetched.models, for: savedProfile.id)
                } else if let previous = previousApiProfilesByID[savedProfile.id],
                          previous.format != savedProfile.format || previous.baseUrl != savedProfile.baseUrl {
                    application.removeApiModels(for: savedProfile.id)
                }
            }
            application.applyAgentProfiles(info.agentProfiles, apiProfiles: apiProfiles,
                defaultProfile: info.agentDefaultProfile)
            application.applyExternalEditor(editorToSave)
            statusMessage = keysSaved ? L10n.string("Settings saved")
                : L10n.string("Settings saved. Try again to update the saved API key.")
            statusIsError = !keysSaved
            envValidationError = nil
            externalEditorValidationError = nil
            conflict = false
            scheduleProbe()
            scheduleExternalEditorProbe()
            return keysSaved
        } catch {
            if Self.kind(of: error) == "config.externally_modified" {
                conflict = true
                statusMessage = L10n.macErrorKey("config.externally_modified")
                statusIsError = true
            } else {
                let msg = Self.kind(of: error).map(L10n.macErrorKey) ?? AgentProtocolBridge.localizeError(error)
                statusMessage = msg
                statusIsError = true
            }
            return false
        }
    }

    func scheduleProbe() {
        probeTask?.cancel()
        guard selectedProfile != nil else {
            probe = nil
            return
        }
        let command = agentCommand
        let args = agentArgs
        let adapter = AgentProtocolBridge.normalizedAdapter(agentAdapter) ?? "acp"
        let currentLoginPath = loginPath ?? loginPathOverride
        guard !command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            probe = nil
            return
        }
        probeTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled, let self, let core = application.core else { return }
            let status = await Task.detached {
                core.probeAgentProfile(command: command, args: args, adapter: adapter, loginPath: currentLoginPath)
            }.value
            guard !Task.isCancelled else { return }
            probe = status
        }
    }

    func chooseAgentCommand() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = L10n.string("Choose")
        panel.message = L10n.string("Choose the executable used to start an Agent")
        if panel.runModal() == .OK, let url = panel.url {
            agentCommand = url.path
            syncCurrentProfileFromFields()
            scheduleProbe()
        }
    }

    func openConfigFile() {
        guard !configPath.isEmpty else { return }
        NSWorkspace.shared.open(URL(fileURLWithPath: configPath))
    }

    private static func normalizedFontInput(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func kind(of error: Error) -> String? {
        guard let error = error as? CoreError else { return nil }
        switch error {
        case let .Failure(kind): return kind
        }
    }
}
