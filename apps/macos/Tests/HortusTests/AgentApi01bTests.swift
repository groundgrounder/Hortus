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
                                permission: config.permissionMode))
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

    @MainActor
    private struct Fixture {
        let root: URL
        let vault: URL
        let config: URL
        let core: WorkspaceCore
        let secrets: InMemoryAgentApiSecretStore
        let app: ApplicationWorkspace
        let model: SettingsModel
        let factory: Factory

        init(_ responses: [[String: Any]] = []) throws {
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
            app = ApplicationWorkspace(agentApiSecrets: secrets)
            app.core = core
            factory = try Factory(responses)
            model = SettingsModel(application: app, apiRuntimeFactory: factory)
            model.loginPathOverride = root.path
        }

        func cleanup() {
            model.cancelAgentConnectionTest()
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
        #expect(model.api.requestError == L10n.string("Could not access the API key in Keychain."))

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
