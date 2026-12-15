import AppKit
import HortusCore
import SwiftUI

/// 设置界面展示的已发现 Agent；只含核心静态解析出的绝对路径与预设参数。
struct DetectedAgent: Identifiable, Hashable {
    let id: String
    let displayName: String
    let binaryName: String
    let executable: String
    let suggestedArgs: [String]
}

/// 设置界面编辑中的命名 Agent 配置档。
struct EditableAgentProfile: Identifiable, Hashable {
    let id: String
    var name: String
    var command: String
    var args: [String]
    var adapter: String? = nil
    var homeMode: String? = nil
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
    var tab: Tab = .general
    var fontSize = 15.0
    var defaultView = "reading"
    var bodyFont: String?
    var codeFont: String?
    var terminalFont: String?
    var agentCommand = ""
    var agentArgs: [String] = []
    var agentAdapter = ""
    var agentProxyMode = "follow"
    var agentProxyURL = ""
    var agentEnvText = ""
    var agentEnvUnsetText = ""
    var envValidationError: String?
    var agentProfiles: [EditableAgentProfile] = []
    var selectedProfileID: String?
    var agentDefaultProfile: String?
    var cliStatus: CLIHelper.SymlinkStatus = .notInstalled
    var cliMessage: String?
    var cliMessageIsError = false
    var probe: AgentProbeInfo?
    var detectedAgents: [DetectedAgent] = []
    var agentScanning = false
    var agentScanComplete = false
    var guideText = ""
    var guideOverridden = false
    var guidePath = ""
    var guideDefaultText = ""
    var configPath = ""
    var digest: String?
    var diagnostics: [String] = []
    var bodyFontFamilies: [String] = []
    var fontFamilies: [String] = []
    var localizedFontNames: [String: String] = [:]
    var fontsLoading = true
    #if DEBUG
    var inspectionBodyFontPopoverPresented = false
    var inspectionCodeFontPopoverPresented = false
    #endif
    var loading = true
    var saving = false
    var statusMessage: String?
    var statusIsError = false
    var guideMessage: String?
    var guideMessageIsError = false
    var conflict = false
    @ObservationIgnored private var probeTask: Task<Void, Never>?
    @ObservationIgnored private var agentScanTask: Task<Void, Never>?
    @ObservationIgnored private var loginPath: String?
    @ObservationIgnored private var loaded = false

    init(application: ApplicationWorkspace) {
        self.application = application
    }

    var fontSizeIsValid: Bool {
        fontSize.isFinite && (9.0...40.0).contains(fontSize)
    }

    var guideIncludesPlaceholder: Bool {
        agentArgs.contains { $0.contains("{guide}") }
    }

    var isStructuredMode: Bool {
        AgentProtocolBridge.isStructuredAdapter(agentAdapter)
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

    func load() async {
        guard let core = application.core else {
            loading = false
            statusMessage = L10n.string("Hortus configuration is unavailable")
            statusIsError = true
            return
        }
        loading = true
        defer { loading = false }
        do {
            let info = try await Task.detached { try core.editableConfigStructured() }.value
            apply(info)
            loaded = true
            statusMessage = nil
            statusIsError = false
            envValidationError = nil
            conflict = false
        } catch {
            statusMessage = AgentProtocolBridge.localizeError(error)
            statusIsError = true
            return
        }
        await loadGuide(core)
        refreshCLIStatus()
        refreshDetectedAgents()
        scheduleProbe()
    }

    var selectedProfileName: String {
        get {
            guard let id = selectedProfileID,
                  let profile = agentProfiles.first(where: { $0.id == id }) else { return "" }
            return profile.name
        }
        set {
            guard let id = selectedProfileID,
                  let index = agentProfiles.firstIndex(where: { $0.id == id }) else { return }
            agentProfiles[index].name = newValue
        }
    }

    func syncCurrentProfileFromFields() {
        guard let id = selectedProfileID,
              let index = agentProfiles.firstIndex(where: { $0.id == id }) else { return }
        agentProfiles[index].command = agentCommand
        agentProfiles[index].args = agentArgs
        if let adapter = AgentProtocolBridge.normalizedAdapter(agentAdapter) {
            agentProfiles[index].adapter = adapter
            if agentProfiles[index].homeMode == nil {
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
        } else {
            agentProfiles[index].adapter = nil
            agentProfiles[index].homeMode = nil
            agentProfiles[index].env = [:]
            agentProfiles[index].envUnset = []
            agentProfiles[index].proxyMode = nil
            agentProfiles[index].proxyUrl = nil
            agentProfiles[index].proxyProfile = nil
        }
    }

    private func loadFields(from profile: EditableAgentProfile) {
        agentCommand = profile.command
        agentArgs = profile.args
        agentAdapter = AgentProtocolBridge.normalizedAdapter(profile.adapter) ?? ""
        agentProxyMode = AgentProtocolBridge.proxyModeKey(for: profile.proxyMode)
        agentProxyURL = profile.proxyUrl ?? ""
        agentEnvText = AgentProtocolBridge.formatEnvOverrides(profile.env)
        agentEnvUnsetText = AgentProtocolBridge.formatEnvUnset(profile.envUnset)
        envValidationError = nil
    }

    private func clearStructuredEditorFields() {
        agentAdapter = ""
        agentProxyMode = "follow"
        agentProxyURL = ""
        agentEnvText = ""
        agentEnvUnsetText = ""
        envValidationError = nil
    }

    func selectProfile(_ id: String) {
        syncCurrentProfileFromFields()
        guard let profile = agentProfiles.first(where: { $0.id == id }) else { return }
        selectedProfileID = id
        loadFields(from: profile)
        scheduleProbe()
    }

    func setAgentAdapter(_ raw: String) {
        let normalized = AgentProtocolBridge.normalizedAdapter(raw) ?? ""
        if !normalized.isEmpty, selectedProfileID == nil {
            addProfile(name: nil, command: agentCommand, args: agentArgs, adapter: normalized)
            if agentCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && agentArgs == ["{guide}"] {
                agentArgs = []
            }
            syncCurrentProfileFromFields()
            scheduleProbe()
            return
        }
        agentAdapter = normalized
        if !normalized.isEmpty,
           agentCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
           agentArgs == ["{guide}"] {
            agentArgs = []
        }
        envValidationError = nil
        syncCurrentProfileFromFields()
        scheduleProbe()
    }

    /// 预填公开官方结构化预设，不覆盖未保存的其它配置档，且不写盘（用户仍需点 Save）。
    func applyStructuredPreset(_ preset: StructuredAgentPreset) {
        syncCurrentProfileFromFields()
        if selectedProfileID == nil {
            addProfile(
                name: preset.displayName,
                command: preset.command,
                args: preset.args,
                adapter: preset.adapter
            )
            return
        }
        let currentName = selectedProfileName.trimmingCharacters(in: .whitespacesAndNewlines)
        if currentName.isEmpty || isAutoGeneratedProfileName(currentName) {
            selectedProfileName = preset.displayName
        }
        agentAdapter = preset.adapter
        agentCommand = preset.command
        agentArgs = preset.args
        envValidationError = nil
        syncCurrentProfileFromFields()
        scheduleProbe()
    }

    private func isAutoGeneratedProfileName(_ name: String) -> Bool {
        if name.hasPrefix("Profile "), Int(name.dropFirst("Profile ".count)) != nil {
            return true
        }
        let localizedTemplate = L10n.string("Profile %d", 0)
        if let zeroRange = localizedTemplate.range(of: "0") {
            let prefix = String(localizedTemplate[..<zeroRange.lowerBound])
            let suffix = String(localizedTemplate[zeroRange.upperBound...])
            if !prefix.isEmpty, name.hasPrefix(prefix), name.hasSuffix(suffix) {
                let inner = name.dropFirst(prefix.count).dropLast(suffix.count)
                if Int(inner) != nil { return true }
            }
        }
        return false
    }

    func addProfile(
        name: String? = nil,
        command: String = "",
        args: [String] = ["{guide}"],
        adapter: String? = nil
    ) {
        syncCurrentProfileFromFields()
        // 首次从单配置升级为多配置档时，自动保留当前已填配置为首个配置档。
        if agentProfiles.isEmpty {
            let trimmed = agentCommand.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                let firstID = makeProfileID(base: "default")
                let firstName = URL(fileURLWithPath: trimmed).lastPathComponent
                agentProfiles.append(EditableAgentProfile(
                    id: firstID,
                    name: firstName.isEmpty ? "Default" : firstName,
                    command: agentCommand,
                    args: agentArgs
                ))
                agentDefaultProfile = firstID
            }
        }
        let nextIndex = agentProfiles.count + 1
        let resolvedName = name?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? name!
            : L10n.string("Profile %d", nextIndex)
        let normalizedAdapter = AgentProtocolBridge.normalizedAdapter(adapter)
        let newID = makeProfileID(base: "profile-\(nextIndex)")
        let profile = EditableAgentProfile(
            id: newID,
            name: resolvedName,
            command: command,
            args: args,
            adapter: normalizedAdapter,
            homeMode: normalizedAdapter != nil ? "native" : nil
        )
        agentProfiles.append(profile)
        if agentDefaultProfile == nil {
            agentDefaultProfile = newID
        }
        selectedProfileID = newID
        loadFields(from: profile)
        scheduleProbe()
    }

    func deleteProfile(_ id: String) {
        syncCurrentProfileFromFields()
        agentProfiles.removeAll { $0.id == id }
        if agentDefaultProfile == id {
            agentDefaultProfile = agentProfiles.first?.id
        }
        if selectedProfileID == id {
            if let next = agentProfiles.first {
                selectedProfileID = next.id
                loadFields(from: next)
            } else {
                selectedProfileID = nil
                agentCommand = ""
                agentArgs = []
                clearStructuredEditorFields()
            }
        }
        scheduleProbe()
    }

    func profileSubtitle(_ profile: EditableAgentProfile) -> String {
        let cmd = profile.command.trimmingCharacters(in: .whitespacesAndNewlines)
        switch AgentProtocolBridge.normalizedAdapter(profile.adapter) {
        case "acp":
            return cmd.isEmpty ? "ACP" : "ACP · \(cmd)"
        case "codex":
            return cmd.isEmpty ? "Codex" : "Codex · \(cmd)"
        default:
            return cmd
        }
    }

    func setDefaultProfile(_ id: String) {
        guard agentProfiles.contains(where: { $0.id == id }) else { return }
        agentDefaultProfile = id
    }

    private func makeProfileID(base: String) -> String {
        let existing = Set(agentProfiles.map(\.id))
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

    /// 后台只读扫描内置预设；扫描完成前不阻塞表单。
    func refreshDetectedAgents() {
        guard let core = application.core else { return }
        agentScanTask?.cancel()
        agentScanning = true
        agentScanTask = Task { [weak self] in
            let loginPath = await LoginShellEnvironment.resolvedPath()
            guard !Task.isCancelled, let self else { return }
            self.loginPath = loginPath
            let agents = await Task.detached {
                core.discoverAgents(loginPath: loginPath)
            }.value
            guard !Task.isCancelled else { return }
            self.detectedAgents = agents.map { info in
                DetectedAgent(id: info.id,
                              displayName: info.displayName,
                              binaryName: info.binaryName,
                              executable: info.executable,
                              suggestedArgs: info.suggestedArgs)
            }
            self.agentScanning = false
            self.agentScanComplete = true
            // 登录 PATH 到达后重新解析裸命令名与扩展目录。
            self.scheduleProbe()
        }
    }

    /// 只预填表单，不写盘；用户仍需点 Save。
    func useAgent(_ agent: DetectedAgent) {
        agentAdapter = ""
        agentCommand = agent.executable
        agentArgs = agent.suggestedArgs
        envValidationError = nil
        syncCurrentProfileFromFields()
        scheduleProbe()
    }

    func isAgentSelected(_ agent: DetectedAgent) -> Bool {
        agentCommand.trimmingCharacters(in: .whitespacesAndNewlines) == agent.executable
    }

    private func loadGuide(_ core: WorkspaceCore) async {
        do {
            let state = try await Task.detached { try core.agentGuideState() }.value
            applyGuide(state)
        } catch {
            guideText = ""
            guideMessage = L10n.macError(error)
            guideMessageIsError = true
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

    private func apply(_ info: EditableConfigFullInfo) {
        configPath = info.configPath
        digest = info.digest
        fontSize = info.fontSize
        defaultView = info.defaultView
        bodyFont = info.bodyFont
        codeFont = info.codeFont
        terminalFont = info.terminalFont
        agentProfiles = info.agentProfiles.map {
            EditableAgentProfile(
                id: $0.id,
                name: $0.name,
                command: $0.command,
                args: $0.args,
                adapter: $0.adapter,
                homeMode: $0.homeMode,
                env: $0.env,
                envUnset: $0.envUnset,
                proxyMode: $0.proxyMode,
                proxyUrl: $0.proxyUrl,
                proxyProfile: $0.proxyProfile
            )
        }
        agentDefaultProfile = info.agentDefaultProfile
        if !agentProfiles.isEmpty {
            let preferredID = selectedProfileID.flatMap { id in
                agentProfiles.contains(where: { $0.id == id }) ? id : nil
            } ?? agentDefaultProfile ?? agentProfiles[0].id
            selectedProfileID = preferredID
            if let current = agentProfiles.first(where: { $0.id == preferredID }) {
                loadFields(from: current)
            }
        } else {
            selectedProfileID = nil
            agentCommand = info.agentCommand ?? ""
            agentArgs = info.agentArgs
            clearStructuredEditorFields()
        }
        diagnostics = info.diagnostics
    }

    private func applyGuide(_ info: AgentGuideInfo) {
        guideText = info.text
        guideOverridden = info.overridden
        guidePath = info.path
        guideDefaultText = info.defaultText
        guideMessage = nil
        guideMessageIsError = false
    }

    struct ValidationError: Error, Equatable {
        let message: String
    }

    /// 保存前校验当前选中结构化档的环境变量与代理配置，并规范化全部配置档字段。
    func validatedProfilesForSave() -> Result<[StructuredAgentProfileInfo], ValidationError> {
        var working = agentProfiles
        if let selectedID = selectedProfileID,
           let index = working.firstIndex(where: { $0.id == selectedID }),
           isStructuredMode {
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

        var output: [StructuredAgentProfileInfo] = []
        output.reserveCapacity(working.count)
        for profile in working {
            if let normalizedAdapter = AgentProtocolBridge.normalizedAdapter(profile.adapter) {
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
                    homeMode: profile.homeMode ?? "native",
                    env: profile.env,
                    envUnset: profile.envUnset,
                    proxyMode: finalProxyMode,
                    proxyUrl: finalProxyURL,
                    proxyProfile: finalProxyProfile
                ))
            } else {
                output.append(StructuredAgentProfileInfo(
                    id: profile.id,
                    name: profile.name,
                    command: profile.command,
                    args: profile.args,
                    adapter: nil,
                    homeMode: nil,
                    env: [:],
                    envUnset: [],
                    proxyMode: nil,
                    proxyUrl: nil,
                    proxyProfile: nil
                ))
            }
        }
        return .success(output)
    }

    /// 保存成功后立即更新应用级默认值与所有已打开窗口；不重建终端视图或进程。
    func save(force: Bool = false) async {
        guard let core = application.core, fontSizeIsValid else { return }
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
            return
        }
        let input = EditableConfigInputInfo(
            fontSize: fontSize,
            defaultView: defaultView == "editing" ? "editing" : "reading",
            bodyFont: Self.normalizedFontInput(bodyFont),
            codeFont: Self.normalizedFontInput(codeFont),
            terminalFont: Self.normalizedFontInput(terminalFont),
            agentCommand: agentCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : agentCommand,
            agentArgs: agentArgs
        )
        let defaultProfileToSave = agentDefaultProfile
        do {
            let expected = force ? nil : digest
            let info = try await Task.detached {
                try core.saveEditableConfigStructured(
                    input: input,
                    agentProfiles: profilesToSave,
                    agentDefaultProfile: defaultProfileToSave,
                    expectedDigest: expected
                )
            }.value
            apply(info)
            application.applySettings(fontSize: info.fontSize,
                                      defaultView: info.defaultView,
                                      bodyFont: info.bodyFont,
                                      codeFont: info.codeFont,
                                      terminalFont: info.terminalFont)
            application.applyAgentProfiles(info.agentProfiles, defaultProfile: info.agentDefaultProfile)
            statusMessage = L10n.string("Settings saved")
            statusIsError = false
            envValidationError = nil
            conflict = false
            scheduleProbe()
        } catch {
            if Self.kind(of: error) == "config.externally_modified" {
                conflict = true
                statusMessage = L10n.macErrorKey("config.externally_modified")
                statusIsError = true
            } else {
                statusMessage = AgentProtocolBridge.localizeError(error)
                statusIsError = true
            }
        }
    }

    func saveGuide() async {
        guard let core = application.core else { return }
        let content = guideText
        do {
            let state = try await Task.detached {
                try core.saveAgentGuide(content: content)
            }.value
            applyGuide(state)
            guideMessage = L10n.string("Guide saved")
            guideMessageIsError = false
        } catch {
            guideMessage = L10n.macError(error)
            guideMessageIsError = true
        }
    }

    func resetGuide() async {
        guard let core = application.core else { return }
        do {
            let state = try await Task.detached { try core.resetAgentGuide() }.value
            applyGuide(state)
            guideMessage = L10n.string("Built-in guide restored")
            guideMessageIsError = false
        } catch {
            guideMessage = L10n.macError(error)
            guideMessageIsError = true
        }
    }

    func scheduleProbe() {
        probeTask?.cancel()
        let command = agentCommand
        let args = agentArgs
        let adapter = isStructuredMode ? agentAdapter : nil
        let loginPath = loginPath
        probeTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled, let self, let core = application.core else { return }
            let status = await Task.detached {
                core.probeAgentProfile(command: command, args: args, adapter: adapter, loginPath: loginPath)
            }.value
            guard !Task.isCancelled else { return }
            probe = status
        }
    }

    func addArgument() {
        agentArgs.append("")
        scheduleProbe()
    }

    func removeArgument(at index: Int) {
        guard agentArgs.indices.contains(index) else { return }
        agentArgs.remove(at: index)
        scheduleProbe()
    }

    func moveArgument(at index: Int, by offset: Int) {
        let target = index + offset
        guard agentArgs.indices.contains(index), agentArgs.indices.contains(target) else { return }
        agentArgs.swapAt(index, target)
        scheduleProbe()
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
