import Foundation
import HortusCore
import Observation

struct EditableApiAgentProfile: Identifiable, Equatable {
    var info: ApiAgentProfileInfo
    var temperature: String
    var maxTokens: String
    var maxSteps: String

    var id: String { info.id }

    init(_ info: ApiAgentProfileInfo) {
        self.info = info
        temperature = info.temperature.map { String($0) } ?? ""
        maxTokens = info.maxTokens.map { String($0) } ?? ""
        maxSteps = info.maxSteps.map { String($0) } ?? "16"
    }

    init(id: String, name: String, preset: ApiProviderPresetInfo?) {
        self.init(ApiAgentProfileInfo(id: id, name: name, format: preset?.format ?? .openAi,
            baseUrl: preset?.baseUrl ?? "", model: preset?.models.first ?? "",
            proxyMode: nil, proxyUrl: nil, proxyProfile: nil, reasoningEffort: nil,
            temperature: nil, maxTokens: nil, maxSteps: nil))
    }

    @MainActor func validated() throws -> ApiAgentProfileInfo {
        func error(_ message: String, isAdvanced: Bool = false) -> SettingsModel.ValidationError {
            SettingsModel.ValidationError(message: message, isAdvanced: isAdvanced)
        }
        var result = info
        result.name = result.name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !result.name.isEmpty else { throw error(L10n.string("Enter an Agent name.")) }
        guard let address = AgentApiConfiguration.validBaseURL(result.baseUrl) else {
            throw error(L10n.string("Enter a valid HTTP or HTTPS base URL."))
        }
        result.baseUrl = address
        result.model = result.model.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !result.model.isEmpty else { throw error(L10n.string("Enter a model name.")) }
        if result.proxyMode == .forceProxy {
            guard let url = AgentProtocolBridge.validateProxyURL(result.proxyUrl ?? "") else {
                throw error(AgentProtocolBridge.localizeErrorKey("agent.proxy_url_missing"))
            }
            result.proxyUrl = url
        } else {
            result.proxyUrl = nil
        }

        let temperatureText = temperature.trimmingCharacters(in: .whitespacesAndNewlines)
        result.temperature = Double(temperatureText)
        if !temperatureText.isEmpty, result.temperature.map({ (0...2).contains($0) }) != true {
            throw error(L10n.string("Enter a temperature from 0 to 2."), isAdvanced: true)
        }
        let tokensText = maxTokens.trimmingCharacters(in: .whitespacesAndNewlines)
        result.maxTokens = UInt32(tokensText)
        if !tokensText.isEmpty, result.maxTokens.map({ $0 > 0 }) != true {
            throw error(L10n.string("Enter a maximum output greater than zero."), isAdvanced: true)
        }
        result.maxSteps = UInt32(maxSteps.trimmingCharacters(in: .whitespacesAndNewlines))
        guard result.maxSteps.map({ (1...32).contains($0) }) == true else {
            throw error(L10n.string("Enter a tool step limit from 1 to 32."), isAdvanced: true)
        }
        return result
    }
}

@Observable @MainActor
final class AgentApiSettings {
    enum Request { case probe, models }

    private enum Output: Sendable {
        case probe(ApiProbeResultInfo)
        case models([String])
    }

    var profiles: [EditableApiAgentProfile] = []
    var validation: String?
    var validationIsAdvanced = false
    var request: Request?
    var probe: ApiProbeResultInfo?
    var models: [String]?
    var requestError: String?
    var modelsError: String?
    @ObservationIgnored var runtimeFactory: any AgentApiRuntimeFactory
    @ObservationIgnored var onModelsFetched: ((String, ApiProviderFormat, String, [String]) -> Void)?
    @ObservationIgnored private let secrets: any AgentApiSecretStore
    @ObservationIgnored private let secretsQueue = DispatchQueue(label: "app.hortus.api-secrets", qos: .userInitiated)
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var cancellation: ApiRequestCancellation?
    @ObservationIgnored private var statusGeneration: UInt64 = 0
    @ObservationIgnored private var statusTask: Task<Void, Never>?
    private var storedIDs: Set<String> = []
    private var keyDrafts: [String: String] = [:]
    private var pendingDeletes: Set<String> = []
    private var savedProfileIDs: Set<String> = []

    init(secrets: any AgentApiSecretStore, runtimeFactory: any AgentApiRuntimeFactory) {
        self.secrets = secrets
        self.runtimeFactory = runtimeFactory
    }

    func load(_ profiles: [ApiAgentProfileInfo]) {
        cancelRequest()
        applySavedProfiles(profiles)
        pendingDeletes.removeAll()
        keyDrafts.removeAll()
        storedIDs.removeAll()
    }

    func applySavedProfiles(_ profiles: [ApiAgentProfileInfo]) {
        self.profiles = profiles.map(EditableApiAgentProfile.init)
        let newIDs = Set(profiles.map(\.id))
        pendingDeletes.formUnion(savedProfileIDs.subtracting(newIDs))
        pendingDeletes.subtract(newIDs)
        savedProfileIDs = newIDs
    }

    func refreshKeyStatus(_ id: String) {
        statusGeneration &+= 1
        let gen = statusGeneration
        statusTask?.cancel()
        let secrets = self.secrets
        let queue = self.secretsQueue
        statusTask = Task { @MainActor [weak self] in
            let present: Bool = await withCheckedContinuation { continuation in
                queue.async {
                    continuation.resume(returning: secrets.hasKey(profileID: id))
                }
            }
            guard !Task.isCancelled, let self, self.statusGeneration == gen else { return }
            if present {
                self.storedIDs.insert(id)
            } else {
                self.storedIDs.remove(id)
            }
        }
    }

    func hasStoredKey(_ id: String) -> Bool { storedIDs.contains(id) }
    func keyDraft(_ id: String) -> String { keyDrafts[id] ?? "" }
    func hasKeyDraft(_ id: String) -> Bool { keyDrafts[id] != nil }

    func readStoredKey(_ id: String) async throws -> String? {
        let secrets = self.secrets
        return try await Task.detached { try secrets.readKey(profileID: id) }.value
    }

    func setKeyDraft(_ key: String, for id: String) {
        if keyDrafts[id] == nil && key.isEmpty { return }
        if keyDrafts[id] == key { return }
        keyDrafts[id] = key
        cancelRequest()
    }

    func discardDraft(_ id: String) {
        keyDrafts.removeValue(forKey: id)
        cancelRequest()
    }

    // Called only after config.toml commits. Runs serialized off MainActor and keeps failed mutations for a subsequent Save.
    func commitKeys() async -> Bool {
        let deletes = Array(pendingDeletes)
        let drafts = keyDrafts.filter { savedProfileIDs.contains($0.key) }
        guard !deletes.isEmpty || !drafts.isEmpty else { return true }
        let secrets = self.secrets
        let queue = self.secretsQueue
        let outcome: (deletedIDs: Set<String>, savedIDs: Set<String>, clearedDrafts: Set<String>, removedIDs: Set<String>, succeeded: Bool) =
            await withCheckedContinuation { continuation in
                queue.async {
                    var succeeded = true
                    var deletedIDs = Set<String>()
                    var savedIDs = Set<String>()
                    var clearedDrafts = Set<String>()
                    var removedIDs = Set<String>()
                    for id in deletes {
                        do {
                            try secrets.deleteKey(profileID: id)
                            deletedIDs.insert(id)
                            removedIDs.insert(id)
                        } catch {
                            succeeded = false
                        }
                    }
                    for (id, draft) in drafts {
                        do {
                            let key = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                            if key.isEmpty {
                                try secrets.deleteKey(profileID: id)
                                removedIDs.insert(id)
                            } else {
                                try secrets.saveKey(key, profileID: id)
                                savedIDs.insert(id)
                            }
                            clearedDrafts.insert(id)
                        } catch {
                            succeeded = false
                        }
                    }
                    continuation.resume(returning: (deletedIDs, savedIDs, clearedDrafts, removedIDs, succeeded))
                }
            }
        pendingDeletes.subtract(outcome.deletedIDs)
        storedIDs.subtract(outcome.removedIDs)
        storedIDs.formUnion(outcome.savedIDs)
        for id in outcome.clearedDrafts where keyDrafts[id] == drafts[id] {
            keyDrafts.removeValue(forKey: id)
        }
        return outcome.succeeded
    }

    func recordKeyReadError(_ error: Error) {
        probe = nil
        requestError = AgentApiConfiguration.errorMessage(error)
    }

    func cancelProbe() {
        if request == .probe {
            cancellation?.cancel()
            task?.cancel()
            cancellation = nil
            task = nil
            request = nil
        }
        probe = nil
        requestError = nil
        validation = nil
        validationIsAdvanced = false
    }

    func cancelRequest() {
        cancellation?.cancel()
        task?.cancel()
        cancellation = nil
        task = nil
        request = nil
        probe = nil
        models = nil
        requestError = nil
        modelsError = nil
        validation = nil
        validationIsAdvanced = false
    }

    func start(_ kind: Request, for profile: EditableApiAgentProfile) {
        cancellation?.cancel()
        task?.cancel()
        cancellation = nil
        task = nil
        request = nil
        validation = nil
        validationIsAdvanced = false
        switch kind {
        case .probe:
            probe = nil
            requestError = nil
        case .models:
            models = nil
            modelsError = nil
        }
        let cancellation = ApiRequestCancellation()
        self.cancellation = cancellation
        request = kind
        let id = profile.id
        let info = profile.info
        let draft = keyDrafts[id]
        let secrets = self.secrets
        let factory = runtimeFactory
        task = Task { [weak self] in
            let result = await Task.detached {
                Result {
                    let key = try draft ?? secrets.readKey(profileID: id)
                    let connection = try AgentApiConfiguration.connection(for: info, key: key)
                    let runtime = try factory.makeRuntime()
                    switch kind {
                    case .probe:
                        return Output.probe(try runtime.probeApi(config: connection,
                            model: info.model.trimmingCharacters(in: .whitespacesAndNewlines),
                            cancellation: cancellation))
                    case .models:
                        return Output.models(try runtime.listApiModels(config: connection,
                            cancellation: cancellation).models)
                    }
                }
            }.value
            guard let self, !Task.isCancelled, self.cancellation === cancellation else { return }
            self.cancellation = nil
            self.task = nil
            request = nil
            switch result {
            case let .success(.probe(value)): probe = value
            case let .success(.models(value)):
                models = value
                if !value.isEmpty {
                    onModelsFetched?(id, info.format, info.baseUrl, value)
                }
            case let .failure(error):
                let message = AgentApiConfiguration.errorMessage(error)
                switch kind {
                case .probe: requestError = message
                case .models: modelsError = message
                }
            }
        }
    }
}
