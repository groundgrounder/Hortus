import Darwin
import Foundation
import HortusCore
import Synchronization
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct AgentApi01bTests {
    private final class Runtime: ApiAgentRuntimeHandle, @unchecked Sendable {
        struct Start: Sendable {
            let temporary: String?
            let messages: [ApiHistoryMessageInfo]
            let permission: AgentPermissionMode
            let model: String
            let reasoningEffort: String?
        }

        private let handle: ApiAgentRuntimeHandle
        private let starts = Mutex<[Start]>([])

        init(_ responses: [[String: Any]]) throws {
            let data = try JSONSerialization.data(withJSONObject: responses)
            handle = try ApiAgentRuntimeHandle.newMock(scriptJson: String(decoding: data, as: UTF8.self))
            super.init(noHandle: .init())
        }

        required init(unsafeFromHandle handle: UInt64) {
            self.handle = ApiAgentRuntimeHandle(unsafeFromHandle: handle)
            super.init(noHandle: .init())
        }

        var startSnapshots: [Start] { starts.withLock { $0 } }

        override func start(config: ApiSessionStartConfig) throws -> ApiAgentSessionHandle {
            starts.withLock {
                $0.append(Start(temporary: config.temporary, messages: config.initialMessages,
                                permission: config.permissionMode, model: config.model,
                                reasoningEffort: config.reasoningEffort))
            }
            return try handle.start(config: config)
        }

        override func probeApi(config: ApiConnectionConfigInfo, model: String,
                               cancellation: ApiRequestCancellation) throws -> ApiProbeResultInfo {
            try handle.probeApi(config: config, model: model, cancellation: cancellation)
        }

        override func listApiModels(config: ApiConnectionConfigInfo,
                                    cancellation: ApiRequestCancellation) throws -> ApiModelListResultInfo {
            try handle.listApiModels(config: config, cancellation: cancellation)
        }
    }

    private final class Factory: AgentApiRuntimeFactory {
        let runtime: Runtime
        private let requests = Mutex(0)
        init(_ responses: [[String: Any]]) throws { runtime = try Runtime(responses) }
        var calls: Int { requests.withLock { $0 } }
        func makeRuntime() -> ApiAgentRuntimeHandle {
            requests.withLock { $0 += 1 }
            return runtime
        }
    }

    private final class CountingSecretStore: AgentApiSecretStore, @unchecked Sendable {
        private let inner = InMemoryAgentApiSecretStore()
        private let reads = Mutex(0)
        private let checks = Mutex(0)
        var readCount: Int { reads.withLock { $0 } }
        var hasKeyCount: Int { checks.withLock { $0 } }
        func readKey(profileID: String) throws -> String? {
            reads.withLock { $0 += 1 }
            return inner.readKey(profileID: profileID)
        }
        func saveKey(_ key: String, profileID: String) throws {
            inner.saveKey(key, profileID: profileID)
        }
        func deleteKey(profileID: String) throws {
            inner.deleteKey(profileID: profileID)
        }
        func hasKey(profileID: String) -> Bool {
            checks.withLock { $0 += 1 }
            return inner.hasKey(profileID: profileID)
        }
    }

    @MainActor
    private struct Fixture {
        let root: URL
        let vault: URL
        let config: URL
        let core: WorkspaceCore
        let defaultsSuiteName: String
        let userDefaults: UserDefaults
        let secrets: InMemoryAgentApiSecretStore
        let app: ApplicationWorkspace
        let model: SettingsModel
        let factory: Factory

        init(_ responses: [[String: Any]] = []) throws {
            defaultsSuiteName = "app.hortus.tests.api01b.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: defaultsSuiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: defaultsSuiteName)
            userDefaults = defaults
            root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
            vault = root.appendingPathComponent("notes", isDirectory: true)
            config = root.appendingPathComponent("config/config.toml")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try "# Test note\n".write(to: vault.appendingPathComponent("test.md"), atomically: true, encoding: .utf8)
            let oldData = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", root.appendingPathComponent("data").path, 1)
            defer {
                if let oldData { setenv("HORTUS_DATA_DIR", oldData, 1) }
                else { unsetenv("HORTUS_DATA_DIR") }
            }
            core = try WorkspaceCore.inDirectories(config: config.deletingLastPathComponent().path,
                                                  cache: root.appendingPathComponent("cache").path)
            secrets = InMemoryAgentApiSecretStore()
            app = ApplicationWorkspace(userDefaults: userDefaults, agentApiSecrets: secrets)
            app.core = core
            factory = try Factory(responses)
            model = SettingsModel(application: app, apiRuntimeFactory: factory)
            model.loginPathOverride = root.path
        }

        func cleanup() {
            model.cancelAgentConnectionTest()
            userDefaults.removePersistentDomain(forName: defaultsSuiteName)
            try? FileManager.default.removeItem(at: root)
        }

        func configureProfile(key: String = "test-credential") -> String {
            let id = model.addApiProfile()
            model.selectApiProvider("openai")
            if !key.isEmpty { model.api.setKeyDraft(key, for: id) }
            return id
        }

        func panel(profile: ApiAgentProfileInfo, key: String? = "test-credential") async throws -> AgentPanelModel {
            await app.bootstrapCoreIfNeeded(core: core)
            let record = try #require(await app.openFolderReturningRecord(vault.path))
            if let key { secrets.saveKey(key, profileID: profile.id) }
            let panel = record.workspace.agentPanel
            panel.autoPreConnectEnabled = false
            panel.apiRuntimeFactory = factory
            panel.syncProfiles([], apiProfiles: [profile], defaultProfile: profile.id)
            return panel
        }
    }

    private static func wait(_ condition: () -> Bool) async throws {
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(5)
        while !condition() && clock.now < deadline { try await Task.sleep(for: .milliseconds(10)) }
        try #require(condition())
    }

    private static func stop(_ panel: AgentPanelModel) async {
        await withCheckedContinuation { continuation in
            panel.stopForShutdown { continuation.resume() }
        }
    }

    @Test func configPrecedesKeychainAndBroadcastsBothPools() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let app = fixture.app
        await app.bootstrapCoreIfNeeded(core: fixture.core)
        _ = await app.openFolderReturningRecord(fixture.vault.path)
        let sibling = fixture.root.appendingPathComponent("other", isDirectory: true)
        try FileManager.default.createDirectory(at: sibling, withIntermediateDirectories: false)
        let another = try #require(await app.openFolderReturningRecord(sibling.path))
        let model = fixture.model
        await model.load()
        let cli = model.addCustomProfile(name: "Test Tool")
        model.agentCommand = "demo-command"
        let id = fixture.configureProfile()
        model.setDefaultProfile(id)
        #expect(!fixture.secrets.hasKey(profileID: id))
        #expect(await model.save())
        #expect(app.agentProfiles.contains { $0.id == cli.id })
        #expect(app.apiAgentProfiles.map(\.id) == [id])
        #expect(app.agentDefaultProfile == id)
        #expect(another.workspace.agentPanel.profiles.map(\.id) == [cli.id, id])
        #expect(fixture.secrets.readKey(profileID: id) == "test-credential")

        model.api.setKeyDraft("updated-credential", for: id)
        var config = try String(contentsOf: fixture.config, encoding: .utf8)
        try (config + "\n# Concurrent edit\n").write(to: fixture.config, atomically: true, encoding: .utf8)
        #expect(!(await model.save()))
        #expect(model.conflict)
        #expect(fixture.secrets.readKey(profileID: id) == "test-credential")
        #expect(await model.save(force: true))
        #expect(fixture.secrets.readKey(profileID: id) == "updated-credential")
        config = try String(contentsOf: fixture.config, encoding: .utf8)
        #expect(!config.contains("test-credential"))
        #expect(!config.contains("updated-credential"))
        #expect(!config.contains("api_key"))

        model.api.setKeyDraft("discarded-credential", for: id)
        await model.load()
        #expect(model.api.keyDraft(id).isEmpty)
        #expect(fixture.secrets.readKey(profileID: id) == "updated-credential")
        model.deleteProfile(id)
        #expect(fixture.secrets.hasKey(profileID: id))
        #expect(await model.save())
        #expect(fixture.secrets.readKey(profileID: id) == nil)
        #expect(app.apiAgentProfiles.isEmpty)
        #expect(another.workspace.agentPanel.profiles.map(\.id) == [cli.id])
    }

    @Test func settingsPresetRoundTripAndValidationAreOffline() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let model = fixture.model
        await model.load()
        let id = fixture.configureProfile()
        let presets = HortusCore.apiProviderPresets()
        #expect(presets.count == 7)
        #expect(AgentApiConfiguration.presets == presets)
        for preset in presets {
            model.selectApiProvider(preset.id)
            let draft = try #require(model.selectedApiProfile)
            #expect(draft.info.format == preset.format)
            #expect(draft.info.baseUrl == preset.baseUrl)
            #expect(draft.info.model == preset.models.first)
            #expect(AgentApiConfiguration.preset(for: draft.info.baseUrl + "/") == preset)
        }
        model.updateApiProfile { $0.info.baseUrl = "https://example.invalid/v1" }
        #expect(AgentApiConfiguration.preset(for: "https://example.invalid/v1") == nil)
        let name = model.selectedProfileName
        model.setAgentAdapter("acp")
        #expect(model.selectedProtocol == "acp")
        model.setAgentAdapter("codex")
        #expect(model.selectedProtocol == "codex")
        model.setAgentAdapter("api")
        #expect(model.selectedProfileID == id)
        #expect(model.selectedProfileName == name)
        #expect(model.selectedApiProfile?.info.baseUrl == "https://example.invalid/v1")

        model.updateApiProfile { $0.info.baseUrl = "ftp://example.invalid/v1" }
        #expect(!(await model.save()))
        #expect(model.api.validation == L10n.string("Enter a valid HTTP or HTTPS base URL."))
        model.selectApiProvider("openai")
        model.updateApiProfile { $0.temperature = "2.5" }
        #expect(!(await model.save()))
        #expect(model.api.validation == L10n.string("Enter a temperature from 0 to 2."))
        model.updateApiProfile {
            $0.temperature = ""
            $0.maxSteps = "33"
        }
        #expect(!(await model.save()))
        #expect(model.api.validation == L10n.string("Enter a tool step limit from 1 to 32."))
        #expect(!fixture.secrets.hasKey(profileID: id))
        #expect(try fixture.core.apiAgentProfiles().isEmpty)
        #expect(fixture.factory.calls == 0)
    }

    @Test func explicitRequestsCancelAndKeepTheirProfile() async throws {
        let fixture = try Fixture([
            ["body": Self.reply("OK"), "expect_path": "/v1/chat/completions",
             "expect_headers": ["authorization": "Bearer test-credential"]],
            ["status": 401, "body": "test-credential"],
            ["delay_ms": 500, "body": Self.reply("Stale")],
            ["delay_ms": 500, "body": Self.reply("Other profile")],
            ["body": #"{"data":[{"id":"first"},{"id":"second"}]}"#, "expect_path": "/v1/models"],
            ["delay_ms": 500, "body": #"{"data":[{"id":"stale"}]}"#],
        ])
        defer { fixture.cleanup() }
        let model = fixture.model
        await model.load()
        let id = fixture.configureProfile()
        model.testApiConnection()
        try await Self.wait { model.api.probe != nil }
        #expect(model.api.probe?.model == "confirmed")
        #expect(model.api.probe?.capabilities.readOnly == true)
        model.testApiConnection()
        try await Self.wait { model.api.requestError != nil }
        #expect(model.api.requestError == L10n.string("Authentication failed. Check the API key and try again."))

        model.testApiConnection()
        try await Self.wait { fixture.factory.calls == 3 }
        try await Task.sleep(for: .milliseconds(80))
        model.api.cancelRequest()
        #expect(model.api.request == nil)
        model.testApiConnection()
        try await Self.wait { fixture.factory.calls == 4 }
        try await Task.sleep(for: .milliseconds(80))
        _ = model.addCustomProfile()
        try await Task.sleep(for: .milliseconds(520))
        #expect(model.api.probe == nil)
        #expect(model.api.requestError == nil)

        model.selectProfile(id)
        model.fetchApiModels()
        try await Self.wait { model.api.models != nil || model.api.modelsError != nil }
        #expect(model.api.models == ["first", "second"])
        model.selectApiModel("second")
        #expect(model.selectedApiProfile?.info.model == "second")
        #expect(model.api.models == ["first", "second"])
        model.fetchApiModels()
        try await Self.wait { fixture.factory.calls == 6 }
        model.updateApiProfile { $0.temperature = "0.7" }
        #expect(model.api.request == .models)
        try await Self.wait { model.api.models != nil || model.api.modelsError != nil }
        #expect(model.api.models == ["stale"])
        #expect(model.api.requestError == nil)
        #expect(model.api.modelsError == nil)
        model.updateApiProfile { $0.info.baseUrl = "https://other.invalid/v1" }
        #expect(model.api.models == nil)
        #expect(model.api.probe == nil)
    }

    @Test func noOpCallbacksPreserveModelsRequestAndKeychainAndScopedInvalidation() async throws {
        let fixture = try Fixture([
            ["delay_ms": 200, "body": #"{"data":[{"id":"deepseek-flash"},{"id":"deepseek-v4-pro"}]}"#,
             "expect_path": "/v1/models", "expect_headers": ["authorization": "Bearer stored-key"]],
            ["body": Self.reply("OK"), "expect_path": "/v1/chat/completions"],
            ["body": Self.reply("OK"), "expect_path": "/v1/chat/completions"],
            ["body": "[]", "expect_path": "/v1/models"],
            ["status": 401, "body": "stored-key", "expect_path": "/v1/models"],
            ["delay_ms": 200, "body": #"{"models":[{"id":"kept-model"}]}"#, "expect_path": "/v1/models"],
        ])
        defer { fixture.cleanup() }
        let model = fixture.model
        await model.load()
        let id = model.addApiProfile()
        let deepseek = try #require(AgentApiConfiguration.presets.first { $0.id == "deepseek" })
        #expect(deepseek.models == ["deepseek-flash", "deepseek-v4-pro"])
        #expect(model.selectedApiProfile?.info.model == "deepseek-flash")

        fixture.secrets.saveKey("stored-key", profileID: id)
        model.api.refreshKeyStatus(id)
        #expect(model.api.hasStoredKey(id))
        #expect(!model.api.hasKeyDraft(id))

        model.fetchApiModels()
        try await Self.wait { fixture.factory.calls == 1 }
        model.updateApiProfile { _ in }
        model.updateApiProfile { $0.info.name = $0.info.name }
        model.selectedProfileName = model.selectedProfileName
        model.selectedProfileName = "DeepSeek Primary"
        model.api.setKeyDraft("", for: id)
        model.selectApiProvider("deepseek")
        model.updateApiProfile { $0.info.model = "deepseek-v4-pro" }
        model.selectApiProvider("deepseek")
        #expect(model.api.request == .models)
        #expect(!model.api.hasKeyDraft(id))
        #expect(fixture.secrets.readKey(profileID: id) == "stored-key")
        #expect(model.selectedApiProfile?.info.model == "deepseek-v4-pro")

        try await Self.wait { model.api.models != nil || model.api.modelsError != nil }
        #expect(model.api.models == ["deepseek-flash", "deepseek-v4-pro"])
        #expect(model.api.modelsError == nil)

        model.testApiConnection()
        try await Self.wait { model.api.probe != nil }
        #expect(model.api.models == ["deepseek-flash", "deepseek-v4-pro"])
        model.selectedProfileName = "DeepSeek Renamed"
        #expect(model.api.probe != nil)
        #expect(model.api.models == ["deepseek-flash", "deepseek-v4-pro"])
        model.selectApiModel("deepseek-flash")
        #expect(model.api.probe == nil)
        #expect(model.api.models == ["deepseek-flash", "deepseek-v4-pro"])

        model.testApiConnection()
        try await Self.wait { model.api.probe != nil }
        model.api.recordKeyReadError(AgentApiSecretError.unavailable)
        #expect(model.api.probe == nil)
        #expect(model.api.requestError == L10n.string("Could not access the saved API key."))

        model.fetchApiModels()
        try await Self.wait { model.api.models != nil || model.api.modelsError != nil }
        #expect(model.api.models == [])
        #expect(model.api.modelsError == nil)

        model.fetchApiModels()
        try await Self.wait { model.api.modelsError != nil }
        #expect(model.api.models == nil)
        #expect(model.api.modelsError == L10n.string("Authentication failed. Check the API key and try again."))

        model.api.setKeyDraft("override-key", for: id)
        model.fetchApiModels()
        try await Self.wait { fixture.factory.calls == 6 }
        model.api.setKeyDraft("override-key", for: id)
        #expect(model.api.request == .models)
        model.api.setKeyDraft("", for: id)
        #expect(model.api.request == nil)
        #expect(model.api.hasKeyDraft(id))
    }

    @Test func apiErrorMappingsAndValidationScopeAreAccurate() async throws {
        let fallback = L10n.string("Unable to complete the snapshot")
        let stepLimit = AgentApiConfiguration.errorMessage("agent.step_limit")
        let cancelled = AgentApiConfiguration.errorMessage("agent.cancelled")
        let closed = AgentApiConfiguration.errorMessage("agent.closed")
        #expect(stepLimit == L10n.string("Reached the tool step limit before finishing. Increase Max Steps in Agent settings if needed."))
        #expect(cancelled == L10n.string("Request cancelled."))
        #expect(closed == L10n.string("The Agent session is closed. Start a new session to continue."))
        for message in [stepLimit, cancelled, closed] {
            #expect(message != fallback)
        }
        #expect(Set([stepLimit, cancelled, closed]).count == 3)

        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let model = fixture.model
        await model.load()
        _ = fixture.configureProfile()

        model.updateApiProfile { $0.info.name = "" }
        #expect(!(await model.save()))
        #expect(model.api.validation != nil)
        #expect(!model.api.validationIsAdvanced)

        model.updateApiProfile {
            $0.info.name = "Valid"
            $0.info.baseUrl = "ftp://example.invalid/v1"
        }
        #expect(!(await model.save()))
        #expect(!model.api.validationIsAdvanced)

        model.updateApiProfile {
            $0.info.baseUrl = "https://api.openai.com/v1"
            $0.info.model = ""
        }
        #expect(!(await model.save()))
        #expect(!model.api.validationIsAdvanced)

        model.updateApiProfile {
            $0.info.model = "gpt-5.2"
            $0.info.proxyMode = .forceProxy
            $0.info.proxyUrl = "invalid"
        }
        #expect(!(await model.save()))
        #expect(!model.api.validationIsAdvanced)

        model.updateApiProfile {
            $0.info.proxyMode = .follow
            $0.info.proxyUrl = nil
            $0.temperature = "2.5"
        }
        #expect(!(await model.save()))
        #expect(model.api.validationIsAdvanced)

        model.updateApiProfile {
            $0.temperature = ""
            $0.maxTokens = "0"
        }
        #expect(!(await model.save()))
        #expect(model.api.validationIsAdvanced)

        model.updateApiProfile {
            $0.maxTokens = ""
            $0.maxSteps = "33"
        }
        #expect(!(await model.save()))
        #expect(model.api.validationIsAdvanced)
    }

    @Test func missingKeyAndSnapshotFailureGateRuntimeStart() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let id = fixture.configureProfile(key: "")
        let profile = try #require(fixture.model.selectedApiProfile?.info)
        let panel = try await fixture.panel(profile: profile, key: nil)
        panel.setPanelVisible(true)
        panel.submitPrompt("Do not start")
        try await Self.wait { panel.phase == .failed }
        #expect(panel.errorMessage == L10n.string("Enter an API key in Agent settings."))
        #expect(fixture.factory.calls == 0)
        #expect(panel.currentSessionID == nil)

        fixture.secrets.saveKey("test-credential", profileID: id)
        panel.snapshotBeginOverride = { _, _ in throw CocoaError(.fileWriteNoPermission) }
        panel.submitPrompt("Snapshot fails")
        try await Self.wait { panel.phase == .failed && panel.errorMessage != nil }
        #expect(fixture.factory.calls == 0)
        #expect(panel.currentSessionID == nil)
        await Self.stop(panel)
    }

    @Test func apiTimelinePermissionsCancellationAndHistory() async throws {
        let fixture = try Fixture([
            ["body": Self.reply("Read-only reply", thought: "Plan the answer"), "chunk_bytes": 3],
            ["body": Self.tool("allowed.md")], ["body": Self.reply("Saved the note")],
            ["body": Self.tool("denied.md")], ["body": Self.reply("No note saved")],
            ["body": Self.tool("blocked.md")], ["body": Self.reply("Read-only mode blocked this change")],
            ["body": Self.tool("automatic.md")], ["body": Self.reply("Saved automatically")],
            ["delay_ms": 2000, "body": Self.reply("Cancelled response")],
            ["body": Self.reply("Continued the conversation")],
        ])
        defer { fixture.cleanup() }
        _ = fixture.configureProfile()
        let profile = try #require(fixture.model.selectedApiProfile?.info)
        let panel = try await fixture.panel(profile: profile)
        panel.silentApiModelsRefreshEnabled = false
        panel.setPermissionMode(.readOnly)
        panel.submitPrompt("Read the note")
        try await Self.wait { panel.phase == .ready && Self.text(panel).contains("Read-only reply") }
        let first = try #require(fixture.factory.runtime.startSnapshots.first)
        #expect(first.permission == .readOnly)
        let stage = try #require(first.temporary)
        #expect(!URL(fileURLWithPath: stage).pathComponents.starts(with: fixture.vault.resolvingSymlinksInPath().pathComponents))
        let attributes = try FileManager.default.attributesOfItem(atPath: stage)
        let vaultAttributes = try FileManager.default.attributesOfItem(atPath: fixture.vault.path)
        #expect(attributes[.systemNumber] as? NSNumber == vaultAttributes[.systemNumber] as? NSNumber)
        #expect(panel.timeline.contains { if case .traceGroup = $0 { return true }; return false })
        #expect(panel.capabilities?.readOnly == true)

        panel.setPermissionMode(.interactive)
        panel.selectThoughtLevel("high")
        try await Self.wait { panel.sessionControls.currentThoughtLevelId == "high" }
        panel.submitPrompt("Create the first note")
        try await Self.wait { panel.phase == .awaitingApproval }
        let allowed = try #require(Self.approvals(panel).last)
        panel.decideApproval(approvalId: allowed.approvalId, decision: .allowOnce)
        try await Self.wait { panel.phase == .ready && Self.text(panel).contains("Saved the note") }
        #expect(FileManager.default.fileExists(atPath: fixture.vault.appendingPathComponent("allowed.md").path))

        panel.submitPrompt("Try another note")
        try await Self.wait { panel.phase == .awaitingApproval }
        let denied = try #require(Self.approvals(panel).last)
        panel.decideApproval(approvalId: denied.approvalId, decision: .deny)
        try await Self.wait { panel.phase == .ready && Self.text(panel).contains("No note saved") }
        #expect(!FileManager.default.fileExists(atPath: fixture.vault.appendingPathComponent("denied.md").path))
        panel.submitPrompt("Try a write, then switch to read-only")
        try await Self.wait { panel.phase == .awaitingApproval }
        panel.setPermissionMode(.readOnly)
        try await Self.wait { panel.phase == .ready && Self.text(panel).contains("Read-only mode blocked this change") }
        #expect(Self.approvals(panel).last?.disposition == "denied")
        #expect(!FileManager.default.fileExists(atPath: fixture.vault.appendingPathComponent("blocked.md").path))

        let approvalCount = Self.approvals(panel).count
        panel.setPermissionMode(.autoApprove)
        panel.submitPrompt("Create a note automatically")
        try await Self.wait { panel.phase == .ready && Self.text(panel).contains("Saved automatically") }
        #expect(FileManager.default.fileExists(atPath: fixture.vault.appendingPathComponent("automatic.md").path))
        #expect(Self.approvals(panel).count == approvalCount)
        panel.submitPrompt("Stop this request")
        try await Self.wait { panel.activeTurnID != nil }
        try await Task.sleep(for: .milliseconds(120))
        panel.cancelActiveTurn()
        try await Self.wait { panel.phase == .ready }
        #expect(!Self.text(panel).contains("Cancelled response"))
        #expect(fixture.factory.runtime.startSnapshots.count == 1)

        let localID = try #require(panel.currentSessionID)
        await Self.stop(panel)
        #expect(!FileManager.default.fileExists(atPath: stage))
        let review = try fixture.core.reviewAgentSession(id: localID, cancellation: ReviewCancellation())
        #expect(Set(review.entries.compactMap(\.newPath)) == ["allowed.md", "automatic.md"])
        let transcript = try #require(try fixture.core.loadAgentTranscript(id: localID))
        let record = try #require(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).first { $0.base.id == localID })
        #expect(record.adapter == "openai")
        #expect(record.profileId == profile.id)
        #expect(AgentHistoryFormatting.adapterDisplayName("openai") == "OpenAI")
        #expect(AgentHistoryFormatting.adapterDisplayName("anthropic") == "Anthropic")
        let prior = AgentApiSessionBridge.initialMessages(from: try #require(AgentPanelModel.decodeTranscriptResult(from: transcript)).items)
        #expect(prior.contains(.assistant(text: "Saved the note")))

        panel.resumeSession(record)
        try await Self.wait { panel.phase == .ready && panel.hasActiveSessionHandle }
        #expect(panel.currentSessionID == localID)
        #expect(fixture.factory.runtime.startSnapshots.last?.messages == prior)
        panel.submitPrompt("Continue")
        try await Self.wait { panel.phase == .ready && Self.text(panel).contains("Continued the conversation") }
        await Self.stop(panel)
        let expectations = review.entries.map(ChangesModel.expectation)
        let report = try fixture.core.rollbackAgentSession(id: localID, expectations: expectations,
            temporary: nil, cancellation: ReviewCancellation())
        #expect(report.failed.isEmpty)
        #expect(!FileManager.default.fileExists(atPath: fixture.vault.appendingPathComponent("allowed.md").path))
    }

    @Test func idleApiControlsShowSharedAndPresetModelsWithoutReadingKeychain() async throws {
        let standardControlsBefore = UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey)
        let standardModelsBefore = UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey)
        defer {
            #expect(UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey) == standardControlsBefore)
            #expect(UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey) == standardModelsBefore)
        }

        let fixture = try Fixture([
            ["body": #"{"data":[{"id":"deepseek-flash"},{"id":"deepseek-v4-pro"},{"id":"deepseek-custom-r2"},{"id":"deepseek-v4-pro"}]}"#,
             "expect_path": "/v1/models"],
        ])
        defer { fixture.cleanup() }

        let countingSecrets = CountingSecretStore()
        let app = ApplicationWorkspace(userDefaults: fixture.userDefaults, agentApiSecrets: countingSecrets)
        app.core = fixture.core
        await app.bootstrapCoreIfNeeded(core: fixture.core)
        let first = try #require(await app.openFolderReturningRecord(fixture.vault.path))
        let siblingURL = fixture.root.appendingPathComponent("sibling", isDirectory: true)
        try FileManager.default.createDirectory(at: siblingURL, withIntermediateDirectories: false)
        let second = try #require(await app.openFolderReturningRecord(siblingURL.path))
        first.workspace.agentPanel.autoPreConnectEnabled = false
        second.workspace.agentPanel.autoPreConnectEnabled = false

        let settings = SettingsModel(application: app, apiRuntimeFactory: fixture.factory)
        settings.loginPathOverride = fixture.root.path
        await settings.load()
        let id = settings.addApiProfile()
        settings.selectApiProvider("deepseek")
        settings.api.setKeyDraft("deepseek-test-key", for: id)
        #expect(await settings.save())
        #expect(countingSecrets.readCount == 0)

        let panel1 = first.workspace.agentPanel
        let panel2 = second.workspace.agentPanel
        #expect(!panel1.hasActiveSessionHandle)
        #expect(panel1.phase == .idle)
        #expect(panel1.availableModels.map(\.id) == ["deepseek-flash", "deepseek-v4-pro"])
        #expect(panel1.availableThoughtLevels.map(\.id) == ["default", "low", "medium", "high"])
        #expect(panel1.sessionControls.currentModelId == "deepseek-flash")
        #expect(panel1.sessionControls.currentThoughtLevelId == "default")
        #expect(countingSecrets.readCount == 0)

        settings.fetchApiModels()
        try await Self.wait { settings.api.models != nil || settings.api.modelsError != nil }
        #expect(settings.api.modelsError == nil)
        #expect(countingSecrets.readCount == 1)
        let expectedFetched = ["deepseek-custom-r2", "deepseek-flash", "deepseek-v4-pro"]
        #expect(app.apiModelsByProfile[id] == expectedFetched)
        #expect(panel1.availableModels.map(\.id) == expectedFetched)
        #expect(panel2.availableModels.map(\.id) == expectedFetched)

        // Fresh ApplicationWorkspace sharing isolated UserDefaults restores cached models with 0 additional Keychain reads.
        let reloadedApp = ApplicationWorkspace(userDefaults: fixture.userDefaults, agentApiSecrets: countingSecrets)
        reloadedApp.core = fixture.core
        await reloadedApp.bootstrapCoreIfNeeded(core: fixture.core)
        #expect(reloadedApp.apiModelsByProfile[id] == expectedFetched)
        #expect(reloadedApp.initial.workspace.agentPanel.availableModels.map(\.id) == expectedFetched)
        #expect(countingSecrets.readCount == 1)

        // Ensure current custom model is appended when absent from cached list.
        let customProfile = ApiAgentProfileInfo(
            id: id,
            name: "DeepSeek",
            format: .openAi,
            baseUrl: "https://api.deepseek.com/v1",
            model: "manual-only-model",
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil,
            reasoningEffort: nil,
            temperature: nil,
            maxTokens: nil,
            maxSteps: nil
        )
        panel1.syncProfiles([], apiProfiles: [customProfile], defaultProfile: id)
        #expect(panel1.availableModels.map(\.id) == expectedFetched + ["manual-only-model"])
        #expect(panel1.sessionControls.currentModelId == "manual-only-model")

        // Deleting the profile and saving prunes its cached model list.
        settings.deleteProfile(id)
        #expect(await settings.save())
        #expect(app.apiModelsByProfile[id] == nil)
        #expect(reloadedApp.userDefaults.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey) != nil)
        let verifyPruned = ApplicationWorkspace(userDefaults: fixture.userDefaults, agentApiSecrets: countingSecrets)
        #expect(verifyPruned.apiModelsByProfile[id] == nil)
    }

    @Test func idleApiSelectionStartsWithChosenModelAndEffortAndSupportsLiveSwitch() async throws {
        let standardControlsBefore = UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey)
        let standardModelsBefore = UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey)
        defer {
            #expect(UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey) == standardControlsBefore)
            #expect(UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey) == standardModelsBefore)
        }

        let fixture = try Fixture([
            ["body": Self.reply("Hello from chosen model")],
            ["body": #"{"data":[{"id":"deepseek-flash"},{"id":"deepseek-v4-pro"},{"id":"deepseek-reasoner-max"},{"id":"deepseek-live-added"}]}"#,
             "expect_path": "/v1/models"],
            ["body": Self.reply("Reply after live switch")],
        ])
        defer { fixture.cleanup() }

        let countingSecrets = CountingSecretStore()
        try countingSecrets.saveKey("stored-key", profileID: "deepseek-main")
        let app = ApplicationWorkspace(userDefaults: fixture.userDefaults, agentApiSecrets: countingSecrets)
        app.core = fixture.core
        await app.bootstrapCoreIfNeeded(core: fixture.core)
        let record = try #require(await app.openFolderReturningRecord(fixture.vault.path))
        let panel = record.workspace.agentPanel
        panel.autoPreConnectEnabled = false
        panel.apiRuntimeFactory = fixture.factory

        let profile = ApiAgentProfileInfo(
            id: "deepseek-main",
            name: "DeepSeek",
            format: .openAi,
            baseUrl: "https://api.deepseek.com/v1",
            model: "deepseek-flash",
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil,
            reasoningEffort: nil,
            temperature: nil,
            maxTokens: nil,
            maxSteps: nil
        )
        app.applyAgentProfiles([], apiProfiles: [profile], defaultProfile: profile.id)
        app.applyApiModels(["deepseek-flash", "deepseek-v4-pro", "deepseek-reasoner-max"], for: profile.id)

        #expect(panel.phase == .idle)
        #expect(!panel.hasActiveSessionHandle)
        #expect(countingSecrets.readCount == 0)

        panel.selectModel("deepseek-v4-pro")
        panel.selectThoughtLevel("high")
        #expect(panel.sessionControls.currentModelId == "deepseek-v4-pro")
        #expect(panel.sessionControls.currentThoughtLevelId == "high")
        #expect(panel.currentModelDisplayName == "deepseek-v4-pro")
        #expect(countingSecrets.readCount == 0)

        panel.submitPrompt("Use the selected model")
        try await Self.wait {
            panel.phase == .ready && Self.text(panel).contains("Hello from chosen model")
        }
        let start = try #require(fixture.factory.runtime.startSnapshots.first)
        #expect(start.model == "deepseek-v4-pro")
        #expect(start.reasoningEffort == "high")

        // Silent background listApiModels refreshes controls.models and shared cache without blocking chat.
        try await Self.wait {
            panel.availableModels.map(\.id).contains("deepseek-live-added")
        }
        let expectedLive = ["deepseek-flash", "deepseek-live-added", "deepseek-reasoner-max", "deepseek-v4-pro"]
        #expect(panel.availableModels.map(\.id) == expectedLive)
        #expect(app.apiModelsByProfile[profile.id] == expectedLive)
        #expect(panel.sessionControls.currentModelId == "deepseek-v4-pro")
        #expect(panel.sessionControls.currentThoughtLevelId == "high")

        panel.selectModel("deepseek-reasoner-max")
        try await Self.wait { !panel.switchingModel && panel.sessionControls.currentModelId == "deepseek-reasoner-max" }
        #expect(panel.availableModels.count == 4)
        panel.submitPrompt("Follow-up after switch")
        try await Self.wait {
            panel.phase == .ready && Self.text(panel).contains("Reply after live switch")
        }

        await Self.stop(panel)
        panel.newSession()
        try await Self.wait { panel.phase == .idle }
        #expect(panel.availableModels.map(\.id) == expectedLive)
        #expect(panel.sessionControls.currentModelId == "deepseek-reasoner-max")
    }

    @Test func refreshApiModelsUpdatesSharedCacheAndPreservesUserDefaultsIsolation() async throws {
        let standardControlsBefore = UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey)
        let standardModelsBefore = UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey)
        defer {
            #expect(UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey) == standardControlsBefore)
            #expect(UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey) == standardModelsBefore)
        }

        let fixture = try Fixture([
            ["body": #"{"data":[{"id":"deepseek-flash"},{"id":"deepseek-v4-pro"},{"id":"deepseek-fresh-1"}]}"#,
             "expect_path": "/v1/models"],
            ["status": 401, "body": "bad-key", "expect_path": "/v1/models"],
        ])
        defer { fixture.cleanup() }

        let secrets = InMemoryAgentApiSecretStore()
        secrets.saveKey("valid-key", profileID: "api-ds")
        let app = ApplicationWorkspace(userDefaults: fixture.userDefaults, agentApiSecrets: secrets)
        app.core = fixture.core
        await app.bootstrapCoreIfNeeded(core: fixture.core)
        let record1 = try #require(await app.openFolderReturningRecord(fixture.vault.path))
        let siblingURL = fixture.root.appendingPathComponent("other-win", isDirectory: true)
        try FileManager.default.createDirectory(at: siblingURL, withIntermediateDirectories: false)
        let record2 = try #require(await app.openFolderReturningRecord(siblingURL.path))
        let panel1 = record1.workspace.agentPanel
        let panel2 = record2.workspace.agentPanel
        panel1.autoPreConnectEnabled = false
        panel2.autoPreConnectEnabled = false
        panel1.apiRuntimeFactory = fixture.factory

        let profile = ApiAgentProfileInfo(
            id: "api-ds",
            name: "DeepSeek",
            format: .openAi,
            baseUrl: "https://api.deepseek.com/v1",
            model: "deepseek-flash",
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil,
            reasoningEffort: nil,
            temperature: nil,
            maxTokens: nil,
            maxSteps: nil
        )
        app.applyAgentProfiles([], apiProfiles: [profile], defaultProfile: profile.id)
        #expect(panel1.availableModels.map(\.id) == ["deepseek-flash", "deepseek-v4-pro"])

        panel1.refreshApiModels()
        try await Self.wait { !panel1.refreshingApiModels }
        let expectedRefreshed = ["deepseek-flash", "deepseek-fresh-1", "deepseek-v4-pro"]
        #expect(panel1.errorMessage == nil)
        #expect(panel1.availableModels.map(\.id) == expectedRefreshed)
        #expect(panel2.availableModels.map(\.id) == expectedRefreshed)
        #expect(app.apiModelsByProfile["api-ds"] == expectedRefreshed)

        // Verify isolated UserDefaults round-trip.
        let restoredApp = ApplicationWorkspace(userDefaults: fixture.userDefaults, agentApiSecrets: secrets)
        #expect(restoredApp.apiModelsByProfile["api-ds"] == expectedRefreshed)

        // Explicit refresh failure surfaces clear error and preserves previously cached models.
        panel1.refreshApiModels()
        try await Self.wait { !panel1.refreshingApiModels }
        #expect(panel1.errorMessage == L10n.string("Authentication failed. Check the API key and try again."))
        #expect(panel1.availableModels.map(\.id) == expectedRefreshed)
    }

    @Test func fileSecretStorePermissionsRoundTripAndRejectsSymlinkOrDirectory() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-secret-store-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storeDir = root.appendingPathComponent("Hortus", isDirectory: true)
        let storeFile = storeDir.appendingPathComponent("api-keys.json", isDirectory: false)
        let store = FileAgentApiSecretStore(fileURL: storeFile)

        #expect(!store.hasKey(profileID: "p1"))
        #expect(try store.readKey(profileID: "p1") == nil)
        try store.deleteKey(profileID: "p1")
        #expect(!FileManager.default.fileExists(atPath: storeDir.path))

        try store.saveKey("first-secret", profileID: "p1")
        var dirStat = stat()
        #expect(lstat(storeDir.path, &dirStat) == 0)
        #expect((dirStat.st_mode & S_IFMT) == S_IFDIR)
        #expect((dirStat.st_mode & 0o777) == 0o700)
        var fileStat = stat()
        #expect(lstat(storeFile.path, &fileStat) == 0)
        #expect((fileStat.st_mode & S_IFMT) == S_IFREG)
        #expect((fileStat.st_mode & 0o777) == 0o600)
        #expect(store.hasKey(profileID: "p1"))
        #expect(try store.readKey(profileID: "p1") == "first-secret")

        let entries = try FileManager.default.contentsOfDirectory(atPath: storeDir.path)
        #expect(entries == ["api-keys.json"])
        let raw = try Data(contentsOf: storeFile)
        let json = try #require(JSONSerialization.jsonObject(with: raw) as? [String: Any])
        #expect(json["version"] as? Int == 1)
        #expect((json["keys"] as? [String: String])?["p1"] == "first-secret")

        #expect(chmod(storeDir.path, 0o755) == 0)
        try store.saveKey("updated-secret", profileID: "p1")
        try store.saveKey("second-secret", profileID: "p2")
        #expect(lstat(storeDir.path, &dirStat) == 0)
        #expect((dirStat.st_mode & 0o777) == 0o700)
        #expect(lstat(storeFile.path, &fileStat) == 0)
        #expect((fileStat.st_mode & 0o777) == 0o600)

        let reloaded = FileAgentApiSecretStore(fileURL: storeFile)
        #expect(try reloaded.readKey(profileID: "p1") == "updated-secret")
        #expect(try reloaded.readKey(profileID: "p2") == "second-secret")

        try reloaded.deleteKey(profileID: "p1")
        try reloaded.deleteKey(profileID: "missing")
        #expect(!reloaded.hasKey(profileID: "p1"))
        #expect(try reloaded.readKey(profileID: "p1") == nil)
        #expect(try reloaded.readKey(profileID: "p2") == "second-secret")
        #expect(lstat(storeFile.path, &fileStat) == 0)
        #expect((fileStat.st_mode & 0o777) == 0o600)

        let symlinkDir = root.appendingPathComponent("symlink-case", isDirectory: true)
        try FileManager.default.createDirectory(at: symlinkDir, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let victimFile = root.appendingPathComponent("victim.txt", isDirectory: false)
        try "original".write(to: victimFile, atomically: true, encoding: .utf8)
        let symlinkURL = symlinkDir.appendingPathComponent("api-keys.json", isDirectory: false)
        #expect(symlink(victimFile.path, symlinkURL.path) == 0)
        let symlinkStore = FileAgentApiSecretStore(fileURL: symlinkURL)
        #expect(!symlinkStore.hasKey(profileID: "p1"))
        do { _ = try symlinkStore.readKey(profileID: "p1"); Issue.record("Expected unavailable for symlink read") }
        catch AgentApiSecretError.unavailable {}
        do { try symlinkStore.saveKey("bad", profileID: "p1"); Issue.record("Expected unavailable for symlink save") }
        catch AgentApiSecretError.unavailable {}
        do { try symlinkStore.deleteKey(profileID: "p1"); Issue.record("Expected unavailable for symlink delete") }
        catch AgentApiSecretError.unavailable {}
        #expect(try String(contentsOf: victimFile, encoding: .utf8) == "original")

        let dirTargetParent = root.appendingPathComponent("dir-case", isDirectory: true)
        let dirTargetURL = dirTargetParent.appendingPathComponent("api-keys.json", isDirectory: true)
        try FileManager.default.createDirectory(at: dirTargetURL, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let dirTargetStore = FileAgentApiSecretStore(fileURL: dirTargetURL)
        #expect(!dirTargetStore.hasKey(profileID: "p1"))
        do { _ = try dirTargetStore.readKey(profileID: "p1"); Issue.record("Expected unavailable for directory read") }
        catch AgentApiSecretError.unavailable {}
        do { try dirTargetStore.saveKey("bad", profileID: "p1"); Issue.record("Expected unavailable for directory save") }
        catch AgentApiSecretError.unavailable {}
        do { try dirTargetStore.deleteKey(profileID: "p1"); Issue.record("Expected unavailable for directory delete") }
        catch AgentApiSecretError.unavailable {}

        let outsideDir = root.appendingPathComponent("outside", isDirectory: true)
        try FileManager.default.createDirectory(at: outsideDir, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let parentLink = root.appendingPathComponent("linked-parent", isDirectory: false)
        #expect(symlink(outsideDir.path, parentLink.path) == 0)
        let parentLinkStore = FileAgentApiSecretStore(fileURL: parentLink.appendingPathComponent("api-keys.json"))
        do { _ = try parentLinkStore.readKey(profileID: "p1"); Issue.record("Expected unavailable for symlink parent read") }
        catch AgentApiSecretError.unavailable {}
        do { try parentLinkStore.saveKey("bad", profileID: "p1"); Issue.record("Expected unavailable for symlink parent save") }
        catch AgentApiSecretError.unavailable {}
        do { try parentLinkStore.deleteKey(profileID: "p1"); Issue.record("Expected unavailable for symlink parent delete") }
        catch AgentApiSecretError.unavailable {}

        let corruptURL = root.appendingPathComponent("corrupt/api-keys.json", isDirectory: false)
        try FileManager.default.createDirectory(at: corruptURL.deletingLastPathComponent(),
                                                withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        try "{not-json".write(to: corruptURL, atomically: true, encoding: .utf8)
        let corruptStore = FileAgentApiSecretStore(fileURL: corruptURL)
        do {
            _ = try corruptStore.readKey(profileID: "p1")
            Issue.record("Expected unavailable for corrupt file")
        } catch let error as AgentApiSecretError {
            #expect(!String(describing: error).contains(corruptURL.path))
        }
    }

    @Test func syncProfilesCancelsInFlightRefreshOnConnectionChanges() async throws {
        let standardControlsBefore = UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey)
        let standardModelsBefore = UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey)
        defer {
            #expect(UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey) == standardControlsBefore)
            #expect(UserDefaults.standard.data(forKey: ApplicationWorkspace.apiModelsByProfileDefaultsKey) == standardModelsBefore)
        }

        let fixture = try Fixture([
            ["delay_ms": 250, "body": #"{"data":[{"id":"stale-url-model"}]}"#, "expect_path": "/v1/models"],
            ["delay_ms": 250, "body": #"{"data":[{"id":"stale-proxy-model"}]}"#, "expect_path": "/v1/models"],
            ["delay_ms": 250, "body": #"{"data":[{"id":"stale-format-model"}]}"#, "expect_path": "/v1/models"],
            ["delay_ms": 250, "body": #"{"data":[{"id":"stale-proxy-url-model"}]}"#, "expect_path": "/v1/models"],
        ])
        defer { fixture.cleanup() }

        let baseProfile = ApiAgentProfileInfo(
            id: "api-cancel",
            name: "Primary",
            format: .openAi,
            baseUrl: "https://api.openai.com/v1",
            model: "gpt-5.2",
            proxyMode: .follow,
            proxyUrl: nil,
            proxyProfile: nil,
            reasoningEffort: nil,
            temperature: nil,
            maxTokens: nil,
            maxSteps: nil
        )
        let panel = try await fixture.panel(profile: baseProfile, key: "test-key")

        let proxyChanged = ApiAgentProfileInfo(
            id: baseProfile.id, name: baseProfile.name, format: baseProfile.format,
            baseUrl: baseProfile.baseUrl, model: baseProfile.model,
            proxyMode: .forceDirect, proxyUrl: nil, proxyProfile: nil,
            reasoningEffort: nil, temperature: nil, maxTokens: nil, maxSteps: nil
        )
        let proxyURLChanged = ApiAgentProfileInfo(
            id: baseProfile.id, name: baseProfile.name, format: baseProfile.format,
            baseUrl: baseProfile.baseUrl, model: baseProfile.model,
            proxyMode: .forceProxy, proxyUrl: "http://127.0.0.1:7890", proxyProfile: nil,
            reasoningEffort: nil, temperature: nil, maxTokens: nil, maxSteps: nil
        )
        let formatChanged = ApiAgentProfileInfo(
            id: baseProfile.id, name: baseProfile.name, format: .anthropic,
            baseUrl: baseProfile.baseUrl, model: baseProfile.model,
            proxyMode: .forceProxy, proxyUrl: "http://127.0.0.1:7890", proxyProfile: nil,
            reasoningEffort: nil, temperature: nil, maxTokens: nil, maxSteps: nil
        )
        let urlChanged = ApiAgentProfileInfo(
            id: baseProfile.id, name: baseProfile.name, format: .anthropic,
            baseUrl: "https://example.invalid/v1", model: baseProfile.model,
            proxyMode: .forceProxy, proxyUrl: "http://127.0.0.1:7890", proxyProfile: nil,
            reasoningEffort: nil, temperature: nil, maxTokens: nil, maxSteps: nil
        )

        let steps: [(ApiAgentProfileInfo, String)] = [
            (proxyChanged, "stale-url-model"),
            (proxyURLChanged, "stale-proxy-model"),
            (formatChanged, "stale-format-model"),
            (urlChanged, "stale-proxy-url-model"),
        ]
        var expectedCalls = 0
        for (nextProfile, staleModel) in steps {
            expectedCalls += 1
            panel.refreshApiModels()
            #expect(panel.refreshingApiModels)
            try await Self.wait { fixture.factory.calls == expectedCalls }
            panel.syncProfiles([], apiProfiles: [nextProfile], defaultProfile: nextProfile.id)
            #expect(!panel.refreshingApiModels)
            try await Task.sleep(for: .milliseconds(320))
            #expect(!panel.availableModels.map(\.id).contains(staleModel))
            #expect(panel.errorMessage == nil)
        }
    }

    private static func text(_ panel: AgentPanelModel) -> String {
        panel.timeline.compactMap {
            if case let .assistant(message) = $0 { return message.text }
            return nil
        }.joined()
    }

    private static func approvals(_ panel: AgentPanelModel) -> [AgentApprovalItem] {
        panel.timeline.compactMap {
            if case let .approval(item) = $0 { return item }
            return nil
        }
    }

    private static func reply(_ text: String, thought: String? = nil) -> String {
        var delta = ["content": text]
        delta["reasoning_content"] = thought
        return sse(["model": "confirmed", "choices": [["delta": delta, "finish_reason": "stop"]]])
    }

    private static func tool(_ path: String) -> String {
        sse(["choices": [["delta": ["tool_calls": [["index": 0, "id": path, "function": [
            "name": "create_note", "arguments": "{\"path\":\"\(path)\",\"content\":\"Created by a test.\"}",
        ]]]], "finish_reason": "tool_calls"]]])
    }

    private static func sse(_ value: [String: Any]) -> String {
        let json = try! JSONSerialization.data(withJSONObject: value)
        return "data: \(String(decoding: json, as: UTF8.self))\n\ndata: [DONE]\n\n"
    }
}
