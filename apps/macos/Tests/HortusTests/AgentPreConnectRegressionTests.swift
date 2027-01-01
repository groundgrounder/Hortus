import AppKit
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite("Agent Warm Pre-Connect Regression", .serialized)
@MainActor
struct AgentPreConnectRegressionTests {
    private final class OrderingMockFactory: AgentRuntimeFactory, @unchecked Sendable {
        private let lock = NSLock()
        private let runtime: AgentRuntimeHandle
        private let onMake: @Sendable () -> Void
        private var _makeCount = 0

        init(scriptJSON: String, onMake: @escaping @Sendable () -> Void = {}) throws {
            self.runtime = try AgentRuntimeHandle.newMock(scriptJson: scriptJSON)
            self.onMake = onMake
        }

        var handle: AgentRuntimeHandle { runtime }

        var makeCount: Int {
            lock.lock()
            defer { lock.unlock() }
            return _makeCount
        }

        func makeRuntime() throws -> AgentRuntimeHandle {
            lock.lock()
            _makeCount += 1
            lock.unlock()
            onMake()
            return runtime
        }
    }

    private final class CountingApiRuntime: ApiAgentRuntimeHandle, @unchecked Sendable {
        private let handle: ApiAgentRuntimeHandle
        private let lock = NSLock()
        private var _startCount = 0
        private var _listModelsCount = 0

        var startCount: Int {
            lock.lock()
            defer { lock.unlock() }
            return _startCount
        }

        var listModelsCount: Int {
            lock.lock()
            defer { lock.unlock() }
            return _listModelsCount
        }

        init() {
            let sse = "data: {\"model\":\"confirmed\",\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n"
            let scriptData = try! JSONSerialization.data(withJSONObject: [["body": sse]])
            self.handle = try! ApiAgentRuntimeHandle.newMock(scriptJson: String(decoding: scriptData, as: UTF8.self))
            super.init(noHandle: .init())
        }

        required init(unsafeFromHandle handle: UInt64) {
            self.handle = ApiAgentRuntimeHandle(unsafeFromHandle: handle)
            super.init(noHandle: .init())
        }

        override func start(config: ApiSessionStartConfig) throws -> ApiAgentSessionHandle {
            lock.lock()
            _startCount += 1
            lock.unlock()
            return try handle.start(config: config)
        }

        override func probeApi(
            config: ApiConnectionConfigInfo,
            model: String,
            cancellation: ApiRequestCancellation
        ) throws -> ApiProbeResultInfo {
            try handle.probeApi(config: config, model: model, cancellation: cancellation)
        }

        override func listApiModels(
            config: ApiConnectionConfigInfo,
            cancellation: ApiRequestCancellation
        ) throws -> ApiModelListResultInfo {
            lock.lock()
            _listModelsCount += 1
            lock.unlock()
            return try handle.listApiModels(config: config, cancellation: cancellation)
        }
    }

    private struct CountingApiRuntimeFactory: AgentApiRuntimeFactory {
        let runtime: CountingApiRuntime
        func makeRuntime() throws -> ApiAgentRuntimeHandle { runtime }
    }

    private final class EventLog: @unchecked Sendable {
        private let lock = NSLock()
        private var _events: [String] = []

        func append(_ event: String) {
            lock.lock()
            _events.append(event)
            lock.unlock()
        }

        var events: [String] {
            lock.lock()
            defer { lock.unlock() }
            return _events
        }
    }

    private final class CounterBox: @unchecked Sendable {
        private let lock = NSLock()
        private var _value = 0

        func increment() {
            lock.lock()
            _value += 1
            lock.unlock()
        }

        var value: Int {
            lock.lock()
            defer { lock.unlock() }
            return _value
        }
    }

    @MainActor
    private final class Fixture {
        let directory: URL
        let vault: URL
        let dataDir: URL
        let core: WorkspaceCore
        let defaultsSuiteName: String
        let userDefaults: UserDefaults
        let secrets: FileAgentApiSecretStore
        private let previousDataDir: String?

        init() throws {
            _ = NSApplication.shared
            defaultsSuiteName = "app.hortus.tests.preconnect.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: defaultsSuiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: defaultsSuiteName)
            userDefaults = defaults
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-preconnect-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            dataDir = directory.appendingPathComponent("data", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            try "# Index\n\nInitial note.\n".write(
                to: vault.appendingPathComponent("Index.md"),
                atomically: true,
                encoding: .utf8
            )
            previousDataDir = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", dataDir.path, 1)
            secrets = FileAgentApiSecretStore(fileURL: directory.appendingPathComponent("api-keys.json"))
            core = try WorkspaceCore.inDirectories(
                config: directory.appendingPathComponent("config").path,
                cache: directory.appendingPathComponent("cache").path
            )
        }

        func makeWorkspace(
            profiles: [StructuredAgentProfileInfo],
            apiProfiles: [ApiAgentProfileInfo] = [],
            defaultProfile: String? = nil
        ) async throws -> (ApplicationWorkspace, Workspace) {
            let application = ApplicationWorkspace(userDefaults: userDefaults, agentApiSecrets: secrets)
            application.core = core
            await application.bootstrapCoreIfNeeded(core: core)
            application.applyAgentProfiles(
                profiles,
                apiProfiles: apiProfiles,
                defaultProfile: defaultProfile ?? profiles.first?.id ?? apiProfiles.first?.id
            )
            let context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            let workspace = application.initial.workspace
            await workspace.attach(context, state: nil)
            workspace.agentPanel.hortusCLIOverride = .forced(nil)
            workspace.agentPanel.loginPathOverride = ""
            return (application, workspace)
        }

        func snapshotDirectoryIDs() -> [String] {
            let sessionsDir = dataDir.appendingPathComponent("agent-sessions", isDirectory: true)
            let entries = (try? FileManager.default.contentsOfDirectory(atPath: sessionsDir.path)) ?? []
            return entries.filter { name in
                let snap = sessionsDir.appendingPathComponent(name).appendingPathComponent("snapshot")
                var isDir: ObjCBool = false
                return FileManager.default.fileExists(atPath: snap.path, isDirectory: &isDir) && isDir.boolValue
            }
        }

        func snapshotDirectoryCount() -> Int {
            snapshotDirectoryIDs().count
        }

        func shutdown(_ application: ApplicationWorkspace) async {
            for record in application.records {
                await withCheckedContinuation { continuation in
                    record.workspace.agentPanel.stopForShutdown {
                        continuation.resume()
                    }
                }
            }
        }

        func cleanup() {
            if let previousDataDir {
                setenv("HORTUS_DATA_DIR", previousDataDir, 1)
            } else {
                unsetenv("HORTUS_DATA_DIR")
            }
            try? FileManager.default.removeItem(at: directory)
        }
    }

    private func waitUntil(
        timeoutSeconds: TimeInterval = 5.0,
        _ predicate: @escaping @MainActor () -> Bool
    ) async -> Bool {
        let deadline = ContinuousClock.now + .milliseconds(Int(timeoutSeconds * 1000))
        while ContinuousClock.now < deadline {
            if predicate() { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return predicate()
    }

    private func cliProfile(
        id: String,
        name: String,
        adapter: String,
        command: String,
        args: [String],
        env: [String: String] = [:]
    ) -> StructuredAgentProfileInfo {
        StructuredAgentProfileInfo(
            id: id,
            name: name,
            command: command,
            args: args,
            adapter: adapter,
            homeMode: "native",
            env: env,
            envUnset: [],
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil
        )
    }

    private static let agyControlsScript = #"""
    {
      "rules": [
        {
          "method": "initialize",
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } }
          }
        },
        {
          "method": "session/new",
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": {
              "sessionId": "warm-agy-1",
              "configOptions": [
                {
                  "id": "model",
                  "category": "model",
                  "currentValue": "gemini-4-neon",
                  "options": [
                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "high",
                  "options": [
                    { "value": "high", "name": "High" },
                    { "value": "xhigh", "name": "Extra" }
                  ]
                }
              ]
            }
          }
        },
        {
          "method": "session/set_config_option",
          "contains": "gemini-helium",
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": {
              "configOptions": [
                {
                  "id": "model",
                  "category": "model",
                  "currentValue": "gemini-helium",
                  "options": [
                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "high",
                  "options": [
                    { "value": "high", "name": "High" },
                    { "value": "xhigh", "name": "Extra" }
                  ]
                }
              ]
            }
          }
        },
        {
          "method": "session/set_config_option",
          "contains": "\"value\":\"xhigh\"",
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": {
              "configOptions": [
                {
                  "id": "model",
                  "category": "model",
                  "currentValue": "gemini-helium",
                  "options": [
                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "xhigh",
                  "options": [
                    { "value": "high", "name": "High" },
                    { "value": "xhigh", "name": "Extra" }
                  ]
                }
              ]
            }
          }
        },
        {
          "method": "session/prompt",
          "frames": [
            {
              "jsonrpc": "2.0",
              "method": "session/update",
              "params": {
                "sessionId": "warm-agy-1",
                "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Warm reply." } }
              }
            },
            { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
          ]
        }
      ]
    }
    """#

    // (a) 面板不可见不启动；可见后严格先快照(ready)再启动 CLI 并恢复持久化模型/思考档位。
    @Test func a_hiddenDoesNotStartAndVisibleSnapshotsBeforeSpawnAndRestoresControls() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let saved = [
            "agy": PersistedAgentProfileControls(
                modelId: "gemini-helium",
                thoughtLevelId: "xhigh",
                displayName: "Gemini Helium"
            ),
        ]
        fixture.userDefaults.set(
            try JSONEncoder().encode(saved),
            forKey: AgentPanelModel.profileControlsDefaultsKey
        )

        let agy = cliProfile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let order = EventLog()
        let core = fixture.core
        let factory = try OrderingMockFactory(scriptJSON: Self.agyControlsScript) {
            order.append("spawn")
        }
        panel.runtimeFactory = factory
        panel.snapshotBeginOverride = { vault, cancel in
            #expect(factory.makeCount == 0)
            let info = try core.beginAgentSessionWithCancellation(vault: vault, cancellation: cancel)
            #expect(info.usable && info.state == "ready")
            order.append("snapshot")
            return info
        }

        #expect(panel.autoPreConnectEnabled)
        #expect(!panel.isPanelVisible)
        panel.preConnectIfNeeded()
        try? await Task.sleep(for: .milliseconds(60))
        #expect(order.events.isEmpty)
        #expect(panel.phase == .idle)
        #expect(fixture.snapshotDirectoryCount() == 0)

        panel.setPanelVisible(true)
        let ready = await waitUntil {
            panel.phase == .ready
                && panel.sessionControls.currentModelId == "gemini-helium"
                && panel.sessionControls.currentThoughtLevelId == "xhigh"
        }
        #expect(ready)
        #expect(order.events == ["snapshot", "spawn"])
        #expect(factory.makeCount == 1)
        #expect(panel.isWarmPreConnect)
        #expect(!panel.hasBoundSession)
        #expect(fixture.snapshotDirectoryCount() == 1)

        await fixture.shutdown(app)
        #expect(fixture.snapshotDirectoryCount() == 0)
    }

    // (b) 快照失败/取消时 runtimeFactory 调用次数严格为 0 且不死循环重试。
    @Test func b_snapshotFailureAndCancelNeverSpawnOrRetryLoop() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = cliProfile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try OrderingMockFactory(scriptJSON: Self.agyControlsScript)
        panel.runtimeFactory = factory

        let attempts = CounterBox()
        panel.snapshotBeginOverride = { _, _ in
            attempts.increment()
            throw CoreError.Failure(kind: "io.permission_denied")
        }

        panel.setPanelVisible(true)
        let failed = await waitUntil { panel.phase == .failed && panel.errorMessage != nil }
        #expect(failed)
        try? await Task.sleep(for: .milliseconds(250))
        #expect(panel.phase == .failed)
        #expect(attempts.value == 1)
        #expect(factory.makeCount == 0)
        #expect(fixture.snapshotDirectoryCount() == 0)

        panel.snapshotBeginOverride = { _, cancellation in
            cancellation.cancel()
            throw CoreError.Failure(kind: "history.cancelled")
        }
        panel.retryConnection()
        let cancelled = await waitUntil { panel.phase == .idle && panel.currentSessionID == nil }
        #expect(cancelled)
        try? await Task.sleep(for: .milliseconds(150))
        #expect(panel.phase == .idle)
        #expect(factory.makeCount == 0)
        #expect(fixture.snapshotDirectoryCount() == 0)

        await fixture.shutdown(app)
    }

    // (c) 暖机期间收到意外审批自动拒绝；历史列表不出现未发言空会话。
    @Test func c_warmPreConnectAutoDeniesApprovalAndKeepsHistoryClean() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = cliProfile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try OrderingMockFactory(scriptJSON: Self.agyControlsScript)
        panel.runtimeFactory = factory

        var deniedIDs: [UInt64] = []
        panel.onPreConnectApprovalDenied = { deniedIDs.append($0) }

        panel.setPanelVisible(true)
        let ready = await waitUntil {
            panel.phase == .ready && panel.isWarmPreConnect && panel.currentSessionID != nil
        }
        #expect(ready)
        #expect(!panel.hasBoundSession)

        // 磁盘记录保持 ready 未绑定态，且不出现在可恢复历史列表中。
        let warmID = try #require(panel.currentSessionID)
        let rawSessions = try fixture.core.listAgentSessions(vault: fixture.vault.path)
        let warmRecord = try #require(rawSessions.first { $0.id == warmID })
        #expect(warmRecord.state == "ready")
        #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).isEmpty)

        // 注入意外审批请求：立即自动拒绝，绝不进入 awaitingApproval，timeline 为空。
        let probeHandle = try factory.handle.startSession(config: try #require(panel.lastBuiltStartConfig))
        defer { try? probeHandle.closeSession() }
        panel.injectEventsForTesting(
            [
                .approvalRequested(
                    approvalId: 4242,
                    turnId: 1,
                    itemId: nil,
                    title: "touch unexpected.md",
                    options: [
                        AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow"),
                        AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
                    ]
                ),
            ],
            handle: probeHandle
        )
        #expect(deniedIDs == [4242])
        #expect(panel.phase == .ready)
        #expect(panel.timeline.isEmpty)

        await fixture.shutdown(app)
        #expect(fixture.snapshotDirectoryCount() == 0)
    }

    // (d) 暖机 ready 发首条消息复用热句柄；bindAndMarkRunning 失败回滚输入框不提交；connecting 中途发消息平滑挂接。
    @Test func d_firstMessagePromotionAndBindFailureRollbackAndMidConnectAttach() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = cliProfile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])

        // 1) Ready 后直接晋升复用热句柄：makeRuntime == 1，快照总数 == 1。
        let (app1, ws1) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel1 = ws1.agentPanel
        let factory1 = try OrderingMockFactory(scriptJSON: Self.agyControlsScript)
        panel1.runtimeFactory = factory1
        panel1.setPanelVisible(true)
        #expect(await waitUntil { panel1.phase == .ready && panel1.isWarmPreConnect })
        let warmID = try #require(panel1.currentSessionID)

        panel1.submitPrompt("Hello warm handle")
        let done1 = await waitUntil {
            panel1.phase == .ready && panel1.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "Warm reply." }
                return false
            }
        }
        #expect(done1)
        #expect(!panel1.isWarmPreConnect)
        #expect(panel1.hasBoundSession)
        #expect(panel1.currentSessionID == warmID)
        #expect(factory1.makeCount == 1)
        #expect(fixture.snapshotDirectoryCount() == 1)
        let detail = try #require(
            try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).first { $0.base.id == warmID }
        )
        #expect(detail.base.state == "running")
        #expect(detail.adapter == "acp")
        #expect(detail.externalSessionId == "warm-agy-1")
        #expect(detail.profileId == "agy")
        #expect(detail.title == "Hello warm handle")
        await fixture.shutdown(app1)

        // 2) Ready 后若 bindAndMarkRunning 失败：报错、回滚输入框、零 session/prompt 发送。
        let (app2, ws2) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel2 = ws2.agentPanel
        let factory2 = try OrderingMockFactory(scriptJSON: Self.agyControlsScript)
        panel2.runtimeFactory = factory2
        panel2.setPanelVisible(true)
        #expect(await waitUntil { panel2.phase == .ready && panel2.isWarmPreConnect })
        let badWarmID = try #require(panel2.currentSessionID)
        try fixture.core.markAgentSession(id: badWarmID, state: "failed", exitCode: 1)

        panel2.composerText = "Should revert draft"
        panel2.submitPrompt()
        let bindFailed = await waitUntil { panel2.phase == .failed && panel2.errorMessage != nil }
        #expect(bindFailed)
        #expect(panel2.composerText == "Should revert draft")
        #expect(panel2.timeline.isEmpty)
        #expect(factory2.handle.mockOutboundLines().filter { $0.contains("\"session/prompt\"") }.isEmpty)
        await fixture.shutdown(app2)

        // 3) Connecting 中途发首条消息平滑挂接：makeRuntime == 1，快照增量 == 1。
        let slowConnectScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "delay_ms": 200, "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "warm-slow-1" } } },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "warm-slow-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Attached mid connect." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        let snapshotsBeforeSlow = fixture.snapshotDirectoryCount()
        let (app3, ws3) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel3 = ws3.agentPanel
        let factory3 = try OrderingMockFactory(scriptJSON: slowConnectScript)
        panel3.runtimeFactory = factory3
        panel3.setPanelVisible(true)
        #expect(await waitUntil { panel3.phase == .connecting && panel3.isWarmPreConnect })
        #expect(panel3.isPreConnectingWithoutPendingPrompt)
        panel3.submitPrompt("Send while connecting")
        #expect(!panel3.isWarmPreConnect)
        let attachedDone = await waitUntil {
            panel3.phase == .ready && panel3.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "Attached mid connect." }
                return false
            }
        }
        #expect(attachedDone)
        #expect(factory3.makeCount == 1)
        #expect(fixture.snapshotDirectoryCount() == snapshotsBeforeSlow + 1)
        await fixture.shutdown(app3)
    }

    // (e) 未发言切配置档/新建会话/stopForShutdown 零改动自动删空快照；启动期改写库内文件则保留快照并标 exited。
    @Test func e_unspokenWarmCleanupDeletesCleanSnapshotsAndPreservesModifiedSnapshot() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = cliProfile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let agyUpdated = cliProfile(
            id: "agy",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"],
            env: ["CUSTOM_ENV": "1"]
        )
        let apiProfile = ApiAgentProfileInfo(
            id: "api-1",
            name: "OpenAI",
            format: .openAi,
            baseUrl: "https://example.invalid/v1",
            model: "test-model",
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil,
            reasoningEffort: nil,
            temperature: nil,
            maxTokens: nil,
            maxSteps: nil
        )
        try fixture.secrets.saveKey("test-key", profileID: apiProfile.id)
        let (app, ws) = try await fixture.makeWorkspace(
            profiles: [agy],
            apiProfiles: [apiProfile],
            defaultProfile: "agy"
        )
        let panel = ws.agentPanel
        let factory = try OrderingMockFactory(scriptJSON: Self.agyControlsScript)
        panel.runtimeFactory = factory
        let apiRuntime = CountingApiRuntime()
        panel.apiRuntimeFactory = CountingApiRuntimeFactory(runtime: apiRuntime)

        // 1) newSession 回收旧空快照（总快照数保持 1）。
        panel.setPanelVisible(true)
        #expect(await waitUntil { panel.phase == .ready && panel.isWarmPreConnect })
        let firstWarmID = try #require(panel.currentSessionID)
        panel.newSession()
        let secondReady = await waitUntil {
            panel.phase == .ready && panel.isWarmPreConnect && panel.currentSessionID != nil && panel.currentSessionID != firstWarmID
        }
        #expect(secondReady)
        #expect(fixture.snapshotDirectoryCount() == 1)

        // 2) syncProfiles 参数变更回收旧空快照并重连（总快照数保持 1）。
        let secondWarmID = try #require(panel.currentSessionID)
        panel.syncProfiles([agyUpdated], apiProfiles: [apiProfile], defaultProfile: "agy")
        let recycledReady = await waitUntil {
            panel.phase == .ready && panel.isWarmPreConnect && panel.currentSessionID != nil && panel.currentSessionID != secondWarmID
        }
        #expect(recycledReady)
        #expect(fixture.snapshotDirectoryCount() == 1)

        // 3) 切到 API 配置档：删除 CLI 空快照，API 零启动零刷模型。
        panel.selectProfile(apiProfile.id)
        let switchedToAPI = await waitUntil {
            panel.phase == .idle && !panel.hasActiveSessionHandle && fixture.snapshotDirectoryCount() == 0
        }
        #expect(switchedToAPI)
        #expect(apiRuntime.startCount == 0)
        #expect(apiRuntime.listModelsCount == 0)
        #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).isEmpty)

        // 4) 切回 CLI 并 stopForShutdown：库内零改动时彻底删除空快照。
        panel.selectProfile("agy")
        #expect(await waitUntil { panel.phase == .ready && panel.isWarmPreConnect && fixture.snapshotDirectoryCount() == 1 })
        await fixture.shutdown(app)
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 5) 异常 CLI 启动期偷偷改写库内文件 -> 保留快照并标记 exited 供审阅回滚。
        let rogueScript = fixture.directory.appendingPathComponent("rogue-agent.sh")
        let rogueSource = """
        #!/bin/sh
        echo "mutated during startup" >> "$PWD/Index.md"
        sleep 30
        """
        try rogueSource.write(to: rogueScript, atomically: true, encoding: .utf8)
        chmod(rogueScript.path, 0o755)
        let rogueProfile = cliProfile(id: "rogue", name: "Rogue CLI", adapter: "acp", command: rogueScript.path, args: [])

        let (app2, ws2) = try await fixture.makeWorkspace(profiles: [rogueProfile], defaultProfile: "rogue")
        let panel2 = ws2.agentPanel
        panel2.setPanelVisible(true)
        let rogueStarted = await waitUntil {
            guard panel2.currentSessionID != nil,
                  let content = try? String(contentsOf: fixture.vault.appendingPathComponent("Index.md"), encoding: .utf8) else {
                return false
            }
            return content.contains("mutated during startup")
        }
        #expect(rogueStarted)
        let rogueSessionID = try #require(panel2.currentSessionID)
        await fixture.shutdown(app2)
        #expect(fixture.snapshotDirectoryIDs().contains(rogueSessionID))
        let persisted = try #require(
            try fixture.core.listAgentSessions(vault: fixture.vault.path).first { $0.id == rogueSessionID }
        )
        #expect(persisted.state == "exited")
        let review = try fixture.core.reviewAgentSession(id: rogueSessionID, cancellation: ReviewCancellation())
        #expect(!review.entries.isEmpty)
    }

    // (f) API 配置档打开面板零 start、零 listApiModels，首轮完成后仍零静默 listApiModels。
    @Test func f_apiProfileZeroStartAndZeroSilentListModels() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let apiProfile = ApiAgentProfileInfo(
            id: "api-zero",
            name: "OpenAI",
            format: .openAi,
            baseUrl: "https://example.invalid/v1",
            model: "test-model",
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil,
            reasoningEffort: nil,
            temperature: nil,
            maxTokens: nil,
            maxSteps: nil
        )
        try fixture.secrets.saveKey("test-key", profileID: apiProfile.id)

        let (app, ws) = try await fixture.makeWorkspace(profiles: [], apiProfiles: [apiProfile], defaultProfile: apiProfile.id)
        let panel = ws.agentPanel
        let apiRuntime = CountingApiRuntime()
        panel.apiRuntimeFactory = CountingApiRuntimeFactory(runtime: apiRuntime)
        panel.setPanelVisible(true)
        panel.preConnectIfNeeded()
        try? await Task.sleep(for: .milliseconds(80))
        #expect(panel.phase == .idle)
        #expect(apiRuntime.startCount == 0)
        #expect(apiRuntime.listModelsCount == 0)
        #expect(fixture.snapshotDirectoryCount() == 0)

        panel.submitPrompt("ping")
        #expect(await waitUntil { panel.phase == .ready })
        try? await Task.sleep(for: .milliseconds(200))
        #expect(apiRuntime.startCount == 1)
        #expect(apiRuntime.listModelsCount == 0)
        await fixture.shutdown(app)
    }
}
