import AppKit
import CFNetwork
import Darwin
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite("M27b v2 Controls, In-Place Resume & Welcome Cap", .serialized) @MainActor
struct M27bV2ControlsAndResumeTests {

    private final class MockFactory: AgentRuntimeFactory, @unchecked Sendable {
        private let lock = NSLock()
        private let runtime: AgentRuntimeHandle
        private var _makeCount: Int = 0

        init(scriptJSON: String) throws {
            self.runtime = try AgentRuntimeHandle.newMock(scriptJson: scriptJSON)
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
            return runtime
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
        private let previousDataDir: String?

        init() throws {
            _ = NSApplication.shared
            defaultsSuiteName = "app.hortus.tests.m27bv2.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: defaultsSuiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: defaultsSuiteName)
            userDefaults = defaults
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m27bv2-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            dataDir = directory.appendingPathComponent("data", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            try "# Architecture\n\nPublic demo note.\n".write(
                to: vault.appendingPathComponent("Architecture.md"),
                atomically: true,
                encoding: .utf8
            )
            previousDataDir = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", dataDir.path, 1)
            core = try WorkspaceCore.inDirectories(
                config: directory.appendingPathComponent("config").path,
                cache: directory.appendingPathComponent("cache").path
            )
        }

        func makeWorkspace(
            profiles: [StructuredAgentProfileInfo],
            defaultProfile: String? = nil
        ) async throws -> (ApplicationWorkspace, Workspace) {
            let application = ApplicationWorkspace(userDefaults: userDefaults)
            application.core = core
            await application.bootstrapCoreIfNeeded(core: core)
            application.applyAgentProfiles(profiles, defaultProfile: defaultProfile ?? profiles.first?.id)
            let context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            let workspace = application.initial.workspace
            await workspace.attach(context, state: nil)
            workspace.agentPanel.hortusCLIOverride = .forced(nil)
            workspace.agentPanel.loginPathOverride = ""
            return (application, workspace)
        }

        func snapshotDirectoryCount() -> Int {
            let sessionsDir = dataDir.appendingPathComponent("agent-sessions", isDirectory: true)
            let entries = (try? FileManager.default.contentsOfDirectory(atPath: sessionsDir.path)) ?? []
            return entries.filter { name in
                let snap = sessionsDir.appendingPathComponent(name).appendingPathComponent("snapshot")
                var isDir: ObjCBool = false
                return FileManager.default.fileExists(atPath: snap.path, isDirectory: &isDir) && isDir.boolValue
            }.count
        }

        func shutdown(_ application: ApplicationWorkspace) async {
            await withCheckedContinuation { continuation in
                application.beginShutdownCleanup { continuation.resume() }
            }
        }

        func cleanup() {
            if let previousDataDir {
                setenv("HORTUS_DATA_DIR", previousDataDir, 1)
            } else {
                unsetenv("HORTUS_DATA_DIR")
            }
            userDefaults.removePersistentDomain(forName: defaultsSuiteName)
            try? FileManager.default.removeItem(at: directory)
        }
    }

    private func waitUntil(
        timeoutSeconds: Double = 5.0,
        condition: @MainActor () -> Bool
    ) async -> Bool {
        let deadline = ContinuousClock.now + .seconds(timeoutSeconds)
        while ContinuousClock.now < deadline {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(15))
        }
        return condition()
    }

    private func profile(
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

    // MARK: - A2: ACP model + thought level discovery, switching, busy guard & hide when absent

    @Test func acpControlsModelAndThoughtLevelSwitchingBusyGuardAndHideWhenAbsent() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [agy])
        let panel = workspace.agentPanel

        // 1) ACP 同时提供 model 与 thought_level，空闲切换须以引擎回传值为准，忙态阻断
        let fullControlsScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "acp-ctrl-1",
                  "configOptions": [
                    {
                      "id": "model",
                      "category": "model",
                      "currentValue": "gemini-2.5-pro",
                      "options": [
                        { "value": "gemini-2.5-pro", "name": "Gemini 2.5 Pro" },
                        { "value": "gemini-2.5-flash", "name": "Gemini 2.5 Flash" }
                      ]
                    },
                    {
                      "id": "thought_level",
                      "category": "thought_level",
                      "currentValue": "high",
                      "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "medium", "name": "Medium" },
                        { "value": "high", "name": "High" }
                      ]
                    }
                  ]
                }
              }
            },
            {
              "method": "session/prompt",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-ctrl-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Done." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            },
            {
              "method": "session/set_config_option",
              "contains": "gemini-2.5-flash",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "configOptions": [
                    {
                      "id": "model",
                      "category": "model",
                      "currentValue": "gemini-2.5-flash",
                      "options": [
                        { "value": "gemini-2.5-pro", "name": "Gemini 2.5 Pro" },
                        { "value": "gemini-2.5-flash", "name": "Gemini 2.5 Flash" }
                      ]
                    },
                    {
                      "id": "thought_level",
                      "category": "thought_level",
                      "currentValue": "high",
                      "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "medium", "name": "Medium" },
                        { "value": "high", "name": "High" }
                      ]
                    }
                  ]
                }
              }
            },
            {
              "method": "session/set_config_option",
              "contains": "\"value\":\"low\"",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "configOptions": [
                    {
                      "id": "model",
                      "category": "model",
                      "currentValue": "gemini-2.5-flash",
                      "options": [
                        { "value": "gemini-2.5-pro", "name": "Gemini 2.5 Pro" },
                        { "value": "gemini-2.5-flash", "name": "Gemini 2.5 Flash" }
                      ]
                    },
                    {
                      "id": "thought_level",
                      "category": "thought_level",
                      "currentValue": "low",
                      "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "medium", "name": "Medium" },
                        { "value": "high", "name": "High" }
                      ]
                    }
                  ]
                }
              }
            },
            {
              "method": "session/prompt",
              "delay_ms": 800,
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        let factory = try MockFactory(scriptJSON: fullControlsScript)
        panel.runtimeFactory = factory
        panel.submitPrompt("Hello controls")

        let readyWithControls = await waitUntil {
            panel.phase == .ready
                && panel.availableModels.count == 2
                && panel.availableThoughtLevels.count == 3
        }
        #expect(readyWithControls)
        #expect(panel.sessionControls.currentModelId == "gemini-2.5-pro")
        #expect(panel.currentModelDisplayName == "Gemini 2.5 Pro")
        #expect(panel.sessionControls.currentThoughtLevelId == "high")
        #expect(panel.currentThoughtLevelDisplayName == "High")

        // 空闲切模型
        panel.selectModel("gemini-2.5-flash")
        let modelSwitched = await waitUntil {
            !panel.switchingModel && panel.sessionControls.currentModelId == "gemini-2.5-flash"
        }
        #expect(modelSwitched)
        #expect(panel.currentModelDisplayName == "Gemini 2.5 Flash")

        // 空闲切思考强度
        panel.selectThoughtLevel("low")
        let levelSwitched = await waitUntil {
            !panel.switchingThoughtLevel && panel.sessionControls.currentThoughtLevelId == "low"
        }
        #expect(levelSwitched)
        #expect(panel.currentThoughtLevelDisplayName == "Low")

        // 忙态（turnBusy）禁止切换并给出本地化温和提示，绝不乐观覆盖
        panel.submitPrompt("Long running turn")
        let becameBusy = await waitUntil { panel.phase == .running }
        #expect(becameBusy)
        panel.selectModel("gemini-2.5-pro")
        #expect(panel.errorMessage == AgentProtocolBridge.localizeErrorKey("agent.turn_busy"))
        #expect(panel.sessionControls.currentModelId == "gemini-2.5-flash")
        panel.selectThoughtLevel("high")
        #expect(panel.sessionControls.currentThoughtLevelId == "low")

        await panel.stopAndReset()

        // 2) ACP 仅返回 model（无 thought_level）：思考强度段自动隐藏，手动调用返回 unsupportedCapability 提示
        let modelOnlyScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "acp-model-only",
                  "configOptions": [
                    {
                      "id": "model",
                      "category": "model",
                      "currentValue": "claude-sonnet",
                      "options": [
                        { "value": "claude-sonnet", "name": "Claude Sonnet" }
                      ]
                    }
                  ]
                }
              }
            },
            {
              "method": "session/prompt",
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        panel.runtimeFactory = try MockFactory(scriptJSON: modelOnlyScript)
        panel.submitPrompt("No thought level")
        let modelOnlyReady = await waitUntil {
            panel.phase == .ready && panel.availableModels.count == 1
        }
        #expect(modelOnlyReady)
        #expect(panel.availableThoughtLevels.isEmpty)
        #expect(panel.currentThoughtLevelDisplayName == nil)

        panel.selectThoughtLevel("high")
        let unsupportedShown = await waitUntil {
            !panel.switchingThoughtLevel && panel.errorMessage != nil
        }
        #expect(unsupportedShown)
        #expect(panel.errorMessage == AgentProtocolBridge.localizeErrorKey("agent.unsupported_capability"))
        #expect(panel.sessionControls.currentThoughtLevelId == nil)

        await fixture.shutdown(application)
    }

    // MARK: - A2: Codex async model/list + model switching updates available thought levels

    @Test func codexAsyncModelListAndSwitchingUpdatesThoughtLevels() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let codex = profile(
            id: "codex",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [codex])
        let panel = workspace.agentPanel

        let codexScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "userAgent": "codex-mock" } }
            },
            {
              "method": "thread/start",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "thread": { "id": "codex-thread-1" },
                  "model": "gpt-5.3-codex",
                  "reasoningEffort": "high"
                }
              }
            },
            {
              "method": "model/list",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "data": [
                    {
                      "id": "gpt-5.3-codex",
                      "model": "gpt-5.3-codex",
                      "displayName": "GPT-5.3 Codex",
                      "defaultReasoningEffort": "high",
                      "supportedReasoningEfforts": [
                        { "reasoningEffort": "low" },
                        { "reasoningEffort": "medium" },
                        { "reasoningEffort": "high" },
                        { "reasoningEffort": "xhigh" }
                      ]
                    },
                    {
                      "id": "gpt-5-mini",
                      "model": "gpt-5-mini",
                      "displayName": "GPT-5 Mini",
                      "defaultReasoningEffort": "medium",
                      "supportedReasoningEfforts": [
                        { "reasoningEffort": "low" },
                        { "reasoningEffort": "medium" }
                      ]
                    }
                  ]
                }
              }
            },
            {
              "method": "turn/start",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "id": "$id",
                  "result": { "turn": { "id": "t-1" } }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "item/agentMessage/delta",
                  "params": { "threadId": "codex-thread-1", "turnId": "t-1", "itemId": "msg-1", "delta": "Codex ready." }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "codex-thread-1", "turn": { "id": "t-1", "status": "completed" } }
                }
              ]
            }
          ]
        }
        """#
        panel.runtimeFactory = try MockFactory(scriptJSON: codexScript)
        panel.submitPrompt("Inspect codex controls")

        let ready = await waitUntil {
            panel.phase == .ready
                && panel.availableModels.count == 2
                && panel.availableThoughtLevels.count == 4
        }
        #expect(ready)
        #expect(panel.sessionControls.currentModelId == "gpt-5.3-codex")
        #expect(panel.sessionControls.currentThoughtLevelId == "high")
        #expect(panel.currentModelDisplayName == "GPT-5.3 Codex")
        #expect(panel.currentThoughtLevelDisplayName == "high")

        // 切至仅支持 low/medium 的 gpt-5-mini：思考强度列表与当前确认值应联动收束为 medium
        panel.selectModel("gpt-5-mini")
        let switched = await waitUntil {
            !panel.switchingModel
                && panel.sessionControls.currentModelId == "gpt-5-mini"
                && panel.availableThoughtLevels.count == 2
        }
        #expect(switched)
        #expect(panel.sessionControls.currentThoughtLevelId == "medium")
        #expect(panel.currentModelDisplayName == "GPT-5 Mini")
        #expect(panel.currentThoughtLevelDisplayName == "medium")

        await fixture.shutdown(application)
    }

    // MARK: - A3: Consecutive 2x in-place resume, exact profileId match, zero snapshot proliferation & sanitized transcript

    @Test func consecutiveInPlaceResumeMatchesProfileIdPreventsSnapshotProliferationAndRestoresTranscript() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let omp = profile(
            id: "omp",
            name: "OMP",
            adapter: "acp",
            command: "omp",
            args: ["--mode=acp"],
            env: ["PRIVATE_TEST_SECRET": "do-not-write-to-transcript"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [agy, omp], defaultProfile: "omp")
        let panel = workspace.agentPanel

        let script = #"""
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
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "omp-ext-1" } }
            },
            {
              "method": "session/load",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "$param_session_id" } }
            },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "omp-ext-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Summary of Architecture.md" } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        var completedTurns = 0
        func sendFastTurn(_ prompt: String) async throws {
            panel.submitPrompt(prompt)
            completedTurns += 1
            try #require(await waitUntil {
                guard panel.phase == .ready,
                      panel.currentExternalSessionID == "omp-ext-1",
                      panel.timeline.count == completedTurns * 2,
                      case let .assistant(reply) = panel.timeline.last else { return false }
                return reply.text == "Summary of Architecture.md" && !reply.isStreaming
            })
        }

        panel.runtimeFactory = try MockFactory(scriptJSON: script)
        try await sendFastTurn("Summarize Architecture.md for me")
        let originalLocalID = try #require(panel.currentSessionID)

        func requireExitedTranscript() throws -> String {
            let records = try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path)
            let record = try #require(records.first { $0.base.id == originalLocalID })
            #expect(record.base.state == "exited")
            let raw = try #require(try fixture.core.loadAgentTranscript(id: originalLocalID))
            let restored = try #require(AgentPanelModel.decodeTranscriptTimeline(from: raw))
            #expect(restored.count == completedTurns * 2)
            guard case let .assistant(reply) = restored.last else {
                Issue.record("落盘对话缺少最后一条助手回复")
                return raw
            }
            #expect(reply.text == "Summary of Architecture.md")
            return raw
        }

        // 首轮快速返回后立即关闭并读取磁盘。
        await panel.stopAndReset()
        let rawTranscript = try requireExitedTranscript()
        panel.selectProfile("agy")
        #expect(panel.selectedProfileID == "agy")

        // 验证落盘 transcript.json 存在且绝对脱敏（零 env 凭据、零原始 jsonrpc 帧）
        #expect(rawTranscript.contains("Summarize Architecture.md for me"))
        #expect(rawTranscript.contains("Summary of Architecture.md"))
        #expect(!rawTranscript.contains("PRIVATE_TEST_SECRET"))
        #expect(!rawTranscript.contains("do-not-write-to-transcript"))
        #expect(!rawTranscript.contains("\"jsonrpc\""))

        let sessionsBefore = try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).count
        let snapshotsBefore = fixture.snapshotDirectoryCount()
        #expect(sessionsBefore == 1)
        #expect(snapshotsBefore == 1)

        await panel.loadRecoverableSessions()
        let record = try #require(panel.recoverableSessions.first { $0.externalSessionId == "omp-ext-1" })
        #expect(record.profileId == "omp")
        #expect(panel.displayTitle(for: record) == "Summarize Architecture.md for me")

        // 第二次恢复直接切换活跃会话，最后一轮则紧接应用退出。
        for attempt in 1...2 {
            panel.runtimeFactory = try MockFactory(scriptJSON: script)
            panel.resumeSession(record)

            let resumed = await waitUntil {
                panel.phase == .ready
                    && panel.currentSessionID == originalLocalID
                    && panel.timeline.count == completedTurns * 2
            }
            try #require(resumed, "第 \(attempt) 次原位恢复失败")
            #expect(panel.selectedProfileID == "omp", "必须按 profileId 精确匹配 omp，不得串档到 agy")
            #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).count == sessionsBefore)
            #expect(fixture.snapshotDirectoryCount() == snapshotsBefore)

            for turn in 1...3 {
                try await sendFastTurn("Follow-up \(attempt).\(turn)")
            }
        }

        await fixture.shutdown(application)
        let finalTranscript = try requireExitedTranscript()
        #expect(finalTranscript.contains("Follow-up 2.3"))
    }

    // MARK: - A3: Layer 2 ACP replay fallback, history deduplication & corrupt snapshot safe failure

    @Test func layer2AcpReplayFallbackDeduplicationAndCorruptSnapshotSafeError() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [agy])
        let panel = workspace.agentPanel

        // 构造两条共享同一外部会话 ID 的历史记录以检验去重（保留最新记录），且均无本地 transcript.json
        let older = try fixture.core.beginAgentSession(vault: fixture.vault.path)
        _ = try fixture.core.bindAgentSessionMeta(
            id: older.id,
            adapter: "acp",
            externalSessionId: "acp-replay-shared",
            profileId: "agy",
            title: "Older Duplicate"
        )
        _ = try fixture.core.markAgentSession(id: older.id, state: "exited", exitCode: 0)
        try await Task.sleep(for: .milliseconds(20))

        let newer = try fixture.core.beginAgentSession(vault: fixture.vault.path)
        _ = try fixture.core.bindAgentSessionMeta(
            id: newer.id,
            adapter: "acp",
            externalSessionId: "acp-replay-shared",
            profileId: "agy",
            title: "Latest Readable Title"
        )
        _ = try fixture.core.markAgentSession(id: newer.id, state: "exited", exitCode: 0)

        await panel.loadRecoverableSessions()
        let sharedEntries = panel.recoverableSessions.filter { $0.externalSessionId == "acp-replay-shared" }
        #expect(sharedEntries.count == 1)
        let target = try #require(sharedEntries.first)
        #expect(target.base.id == newer.id)
        #expect(panel.displayTitle(for: target) == "Latest Readable Title")

        // 无 transcript.json 时，第二层 ACP session/load 回放必须非空重建时间线并补存本地记录
        let replayScript = #"""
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
              "method": "session/load",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-replay-shared",
                    "update": { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Replay user question" } }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-replay-shared",
                    "update": { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Checking files." } }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-replay-shared",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Replay assistant answer." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "$param_session_id" } }
              ]
            }
          ]
        }
        """#
        let sessionsBefore = try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).count
        panel.runtimeFactory = try MockFactory(scriptJSON: replayScript)
        panel.resumeSession(target)

        let replayed = await waitUntil {
            panel.phase == .ready && panel.timeline.count >= 3
        }
        #expect(replayed)
        #expect(panel.currentSessionID == newer.id)
        #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).count == sessionsBefore)
        if case let .user(userMsg) = panel.timeline.first {
            #expect(userMsg.text == "Replay user question")
        } else {
            Issue.record("Expected first replayed item to be user message")
        }

        await panel.stopAndReset()

        // 破坏快照目录后尝试恢复：必须安全报错，绝不崩、绝不拉起任何运行时进程
        let broken = try fixture.core.beginAgentSession(vault: fixture.vault.path)
        _ = try fixture.core.bindAgentSessionMeta(
            id: broken.id,
            adapter: "acp",
            externalSessionId: "acp-broken-snap",
            profileId: "agy",
            title: "Broken Snapshot Session"
        )
        _ = try fixture.core.markAgentSession(id: broken.id, state: "exited", exitCode: 0)
        let brokenDetail = try #require(
            try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).first { $0.base.id == broken.id }
        )
        try FileManager.default.removeItem(atPath: broken.snapshotPath)

        let neverSpawnFactory = try MockFactory(scriptJSON: #"{"rules":[]}"#)
        panel.runtimeFactory = neverSpawnFactory
        panel.resumeSession(brokenDetail)
        let failedSafely = await waitUntil {
            panel.phase == .failed && panel.errorMessage != nil
        }
        #expect(failedSafely)
        #expect(neverSpawnFactory.makeCount == 0)
        #expect(panel.errorMessage == AgentProtocolBridge.localizeErrorKey("history.incomplete_session"))

        await fixture.shutdown(application)
    }

    // MARK: - A5: Welcome page caps displayed recent folders at 6 while keeping full history

    @Test func welcomeRecentFoldersPolicyCapsDisplayAtSixWhileKeepingFullList() {
        let suiteName = "app.hortus.tests.m27bv2.welcome.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }
        let application = ApplicationWorkspace(userDefaults: defaults)
        let workspace = application.initial.workspace
        workspace.application = application
        let syntheticRecent = (1...12).map { index in
            VaultState(
                path: "/tmp/hortus-demo-folder-\(String(format: "%02d", index))",
                tabs: [],
                selected: nil,
                views: nil,
                visible: nil
            )
        }
        application.recent = syntheticRecent

        let displayed = WelcomeRecentFoldersPolicy.displayed(workspace.recent)
        #expect(application.recent.count == 12)
        #expect(workspace.recent.count == 12)
        #expect(WelcomeRecentFoldersPolicy.displayLimit == 6)
        #expect(displayed.count == 6)
        #expect(displayed.map(\.path) == syntheticRecent.prefix(6).map(\.path))
    }

    // MARK: - M27b v3 A2: Raw thought level passthrough (zero forced translation)

    @Test func rawThoughtLevelPassthroughPreservesEngineValuesAndFallbacks() {
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "low", name: "low") == "low")
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "high", name: "high") == "high")
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "xhigh", name: "xhigh") == "xhigh")
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "off", name: "off") == "off")
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "max", name: "Max") == "Max")
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "high", name: "High") == "High")
        #expect(AgentProtocolBridge.rawThoughtLevelDisplayName(id: "xhigh", name: "   ") == "xhigh")

        let suiteName = "app.hortus.tests.m27bv2.thought.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }
        let panel = AgentPanelModel(userDefaults: defaults)
        panel.applySessionControls(AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.3-codex",
                    name: "gpt-5.3-codex",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "xhigh", name: "xhigh", description: nil),
                        AgentThoughtLevelOptionInfo(id: "max", name: "Max", description: nil),
                    ],
                    defaultThoughtLevelId: "xhigh"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "xhigh", name: "xhigh", description: nil),
                AgentThoughtLevelOptionInfo(id: "max", name: "Max", description: nil),
            ],
            currentModelId: "gpt-5.3-codex",
            currentThoughtLevelId: "xhigh",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        #expect(panel.currentThoughtLevelDisplayName == "xhigh")

        panel.applySessionControls(AgentSessionControlsInfo(
            models: [],
            thoughtLevels: [],
            currentModelId: nil,
            currentThoughtLevelId: nil,
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        #expect(panel.currentThoughtLevelDisplayName == nil)
    }

    // MARK: - M27b v3 A3: Auto pre-connect (zero snapshot), switches, approval guardrail, hard gate & retry

    @Test func autoPreConnectRespectsVisibilityPopulatesControlsAndLeavesZeroSnapshotsAcrossSwitches() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let codex = profile(
            id: "codex",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )
        let agy = profile(
            id: "agy",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [codex, agy], defaultProfile: "codex")
        let panel = workspace.agentPanel

        let codexPreConnectScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} }
            },
            {
              "method": "thread/start",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "thread": { "id": "preconnect-codex-1" },
                  "model": "gpt-5.3-codex",
                  "reasoningEffort": "high"
                }
              }
            },
            {
              "method": "model/list",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "data": [
                    {
                      "id": "gpt-5.3-codex",
                      "model": "gpt-5.3-codex",
                      "displayName": "gpt-5.3-codex",
                      "defaultReasoningEffort": "high",
                      "supportedReasoningEfforts": [
                        { "reasoningEffort": "low" },
                        { "reasoningEffort": "medium" },
                        { "reasoningEffort": "high" },
                        { "reasoningEffort": "xhigh" }
                      ]
                    }
                  ]
                }
              }
            }
          ]
        }
        """#
        let codexFactory = try MockFactory(scriptJSON: codexPreConnectScript)
        panel.runtimeFactory = codexFactory

        // 面板不可见时绝不触发预连接。
        #expect(!panel.isPanelVisible)
        panel.preConnectIfNeeded()
        try? await Task.sleep(for: .milliseconds(80))
        #expect(codexFactory.makeCount == 0)
        #expect(panel.phase == .idle)
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 面板可见后自动预连接并填充真实模型与原始思考档位，零快照、零历史记录。
        panel.setPanelVisible(true)
        let preConnected = await waitUntil {
            panel.phase == .ready
                && panel.hasActiveSessionHandle
                && panel.availableModels.count == 1
                && panel.availableThoughtLevels.count == 4
        }
        #expect(preConnected)
        #expect(panel.currentSessionID == nil)
        #expect(panel.currentModelDisplayName == "gpt-5.3-codex")
        #expect(panel.currentThoughtLevelDisplayName == "high")
        #expect(fixture.snapshotDirectoryCount() == 0)
        #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).isEmpty)

        // 预连接态无快照期间可直接切换思考强度，仍零快照。
        panel.selectThoughtLevel("xhigh")
        let switchedEffort = await waitUntil {
            !panel.switchingThoughtLevel && panel.currentThoughtLevelDisplayName == "xhigh"
        }
        #expect(switchedEffort)
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 预连接安全护栏：无快照期间收到意外审批请求必须自动拒绝且绝不进入 awaitingApproval。
        var deniedIDs: [UInt64] = []
        panel.onPreConnectApprovalDenied = { deniedIDs.append($0) }
        let dummyHandle = try codexFactory.handle.startSession(config: AgentSessionStartConfig(
            adapter: .codex,
            command: "codex",
            args: ["app-server", "--stdio"],
            cwd: fixture.vault.path,
            envSet: [:],
            envUnset: [],
            proxyMode: .follow,
            proxyUrl: nil,
            permissionMode: .interactive,
            mcp: []
        ))
        panel.injectEventsForTesting(
            [
                .approvalRequested(
                    approvalId: 999,
                    turnId: 1,
                    itemId: nil,
                    title: "rm -rf notes",
                    options: [
                        AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow"),
                        AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
                    ]
                ),
            ],
            handle: dummyHandle
        )
        #expect(deniedIDs == [999])
        #expect(panel.phase == .ready)
        #expect(panel.timeline.isEmpty)
        try? dummyHandle.closeSession()

        // 预连接态切换配置档、切换权限模式、点新对话均干净关闭旧句柄、零空快照，并在可见时自动重连。
        let acpScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "preconnect-acp-1",
                  "configOptions": [
                    {
                      "id": "model",
                      "category": "model",
                      "currentValue": "gemini-3-pro",
                      "options": [{ "value": "gemini-3-pro", "name": "Gemini 3 Pro" }]
                    },
                    {
                      "id": "thought_level",
                      "category": "thought_level",
                      "currentValue": "High",
                      "options": [{ "value": "High", "name": "High" }, { "value": "Max", "name": "Max" }]
                    }
                  ]
                }
              }
            }
          ]
        }
        """#
        let acpFactory = try MockFactory(scriptJSON: acpScript)
        panel.runtimeFactory = acpFactory
        panel.selectProfile("agy")
        let switchedProfileReady = await waitUntil {
            panel.phase == .ready
                && panel.currentExternalSessionID == "preconnect-acp-1"
                && panel.availableThoughtLevels.count == 2
        }
        #expect(switchedProfileReady)
        #expect(codexFactory.handle.mockShutdownCount() >= 1)
        #expect(panel.currentSessionID == nil)
        #expect(panel.currentThoughtLevelDisplayName == "High")
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 预连接态下 询问 <-> 自动允许 就地热切：零重连、零空快照、保留会话与控制状态。
        let spawnsBeforePerm = acpFactory.handle.mockSpawnCount()
        panel.setPermissionMode(.autoApprove)
        try? await Task.sleep(for: .milliseconds(80))
        #expect(panel.phase == .ready)
        #expect(panel.permissionMode == .autoApprove)
        #expect(acpFactory.handle.mockSpawnCount() == spawnsBeforePerm)
        #expect(panel.currentExternalSessionID == "preconnect-acp-1")
        #expect(panel.currentSessionID == nil)
        #expect(fixture.snapshotDirectoryCount() == 0)

        let spawnsBeforeNew = acpFactory.handle.mockSpawnCount()
        panel.newSession()
        let newSessionReady = await waitUntil {
            panel.phase == .ready && acpFactory.handle.mockSpawnCount() > spawnsBeforeNew
        }
        #expect(newSessionReady)
        #expect(panel.currentSessionID == nil)
        #expect(fixture.snapshotDirectoryCount() == 0)
        #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).isEmpty)

        await fixture.shutdown(application)
        #expect(fixture.snapshotDirectoryCount() == 0)
    }

    @Test func preConnectedFirstMessageSnapshotHardGateAndQueuedEarlySendAndFailureRetry() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let codex = profile(
            id: "codex",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [codex])
        let panel = workspace.agentPanel

        let script = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} }
            },
            {
              "method": "thread/start",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "thread": { "id": "gate-thread-1" },
                  "model": "gpt-5.3-codex",
                  "reasoningEffort": "high"
                }
              }
            },
            {
              "method": "turn/start",
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-gate-1" } } },
                {
                  "jsonrpc": "2.0",
                  "method": "item/agentMessage/delta",
                  "params": { "threadId": "gate-thread-1", "turnId": "t-gate-1", "itemId": "m-1", "delta": "Gate verified." }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "gate-thread-1", "turn": { "id": "t-gate-1", "status": "completed" } }
                }
              ]
            }
          ]
        }
        """#
        let factory = try MockFactory(scriptJSON: script)
        panel.runtimeFactory = factory
        panel.setPanelVisible(true)
        let preReady = await waitUntil {
            panel.phase == .ready && panel.hasActiveSessionHandle && panel.currentSessionID == nil
        }
        #expect(preReady)
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 1) 预连接态发送首条消息但快照取消 -> 中止发送，submitTurn 严格为 0，保持预连接句柄可用。
        panel.snapshotBeginOverride = { _, cancellation in
            cancellation.cancel()
            throw CoreError.Failure(kind: "history.cancelled")
        }
        panel.submitPrompt("Cancelled before turn")
        let backToReady = await waitUntil { panel.phase == .ready && panel.currentSessionID == nil }
        #expect(backToReady)
        #expect(factory.handle.mockOutboundLines().filter { $0.contains("\"turn/start\"") }.isEmpty)
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 2) 预连接态发送首条消息但快照失败 -> phase == .failed，submitTurn 严格为 0。
        panel.snapshotBeginOverride = { _, _ in
            throw CoreError.Failure(kind: "io.permission_denied")
        }
        panel.submitPrompt("Failed snapshot before turn")
        let failedSnap = await waitUntil { panel.phase == .failed && panel.errorMessage != nil }
        #expect(failedSnap)
        #expect(panel.currentSessionID == nil)
        #expect(factory.handle.mockOutboundLines().filter { $0.contains("\"turn/start\"") }.isEmpty)
        #expect(fixture.snapshotDirectoryCount() == 0)

        // 3) 恢复正常快照并在新预连接态下提交首条消息：必须先建快照、绑定元信息、落盘 transcript，再在同一句柄上 submitTurn。
        panel.snapshotBeginOverride = nil
        await panel.stopAndReset()
        let freshFactory = try MockFactory(scriptJSON: script)
        panel.runtimeFactory = freshFactory
        panel.preConnectIfNeeded()
        let readyAgain = await waitUntil {
            panel.phase == .ready && panel.hasActiveSessionHandle && panel.currentSessionID == nil
        }
        #expect(readyAgain)
        let spawnsAfterPreConnect = freshFactory.handle.mockSpawnCount()
        #expect(spawnsAfterPreConnect == 1)
        #expect(fixture.snapshotDirectoryCount() == 0)

        panel.submitPrompt("First real message")
        let turnCompleted = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Gate verified." }
                return false
            }
        }
        #expect(turnCompleted)
        #expect(freshFactory.handle.mockSpawnCount() == 1)
        #expect(fixture.snapshotDirectoryCount() == 1)
        let boundSessionID = try #require(panel.currentSessionID)
        let detail = try #require(
            try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).first { $0.base.id == boundSessionID }
        )
        #expect(detail.adapter == "codex")
        #expect(detail.externalSessionId == "gate-thread-1")
        #expect(detail.profileId == "codex")
        #expect(detail.title == "First real message")
        #expect(detail.base.state == "running")

        // 4) 预连接尚未完成（connecting 且 currentSessionID == nil）提前点击发送：入队待握手后过同一快照硬闸门再 submitTurn。
        await panel.stopAndReset()
        let slowConnectScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} }
            },
            {
              "method": "thread/start",
              "delay_ms": 180,
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "thread": { "id": "slow-thread-1" }, "model": "gpt-5.3-codex" }
              }
            },
            {
              "method": "turn/start",
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-slow-1" } } },
                {
                  "jsonrpc": "2.0",
                  "method": "item/agentMessage/delta",
                  "params": { "threadId": "slow-thread-1", "turnId": "t-slow-1", "itemId": "m-1", "delta": "Queued reply ok." }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "slow-thread-1", "turn": { "id": "t-slow-1", "status": "completed" } }
                }
              ]
            }
          ]
        }
        """#
        let slowFactory = try MockFactory(scriptJSON: slowConnectScript)
        panel.runtimeFactory = slowFactory
        panel.preConnectIfNeeded()
        let enteredConnecting = await waitUntil { panel.phase == .connecting && panel.currentSessionID == nil }
        #expect(enteredConnecting)
        #expect(panel.isPreConnectingWithoutPendingPrompt)
        #expect(!panel.isStopAction)
        panel.composerText = "Queued while connecting"
        #expect(panel.canSend)
        panel.submitPrompt()
        #expect(panel.isStopAction)

        let queuedDone = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Queued reply ok." }
                return false
            }
        }
        #expect(queuedDone)
        #expect(panel.currentSessionID != nil)
        #expect(fixture.snapshotDirectoryCount() == 2)

        // 5) 预连接失败绝不死循环重试，且支持显式 retryConnection() 恢复。
        await panel.stopAndReset()
        let failFactory = try MockFactory(scriptJSON: #"{"spawn_error":true,"rules":[]}"#)
        panel.runtimeFactory = failFactory
        panel.preConnectIfNeeded()
        let failedConnect = await waitUntil {
            panel.phase == .failed && panel.errorMessage != nil && panel.canRetryConnection
        }
        #expect(failedConnect)
        #expect(failFactory.makeCount == 1)
        panel.preConnectIfNeeded()
        try? await Task.sleep(for: .milliseconds(80))
        #expect(failFactory.makeCount == 1)

        let recoverFactory = try MockFactory(scriptJSON: script)
        panel.runtimeFactory = recoverFactory
        panel.retryConnection()
        let recovered = await waitUntil {
            panel.phase == .ready && panel.hasActiveSessionHandle && panel.errorMessage == nil
        }
        #expect(recovered)
        #expect(panel.currentSessionID == nil)
        #expect(fixture.snapshotDirectoryCount() == 2)

        await fixture.shutdown(application)
    }

    // MARK: - M27b v3 A4: macOS Follow-System proxy parsing, priority, login shell parsing & direct/custom modes

    @Test func macOSSystemProxyParsingPriorityLoginShellFallbackAndDirectCustomModes() async throws {
        // 1) CFNetwork 字典解析（HTTP / HTTPS / SOCKS / ExceptionsList / SOCKS 兜底 / IPv6）
        let fullDict: [String: Any] = [
            kCFNetworkProxiesHTTPEnable as String: NSNumber(value: 1),
            kCFNetworkProxiesHTTPProxy as String: "127.0.0.1",
            kCFNetworkProxiesHTTPPort as String: NSNumber(value: 7890),
            kCFNetworkProxiesHTTPSEnable as String: NSNumber(value: 1),
            kCFNetworkProxiesHTTPSProxy as String: "127.0.0.1",
            kCFNetworkProxiesHTTPSPort as String: NSNumber(value: 7891),
            kCFNetworkProxiesSOCKSEnable as String: NSNumber(value: 1),
            kCFNetworkProxiesSOCKSProxy as String: "127.0.0.1",
            kCFNetworkProxiesSOCKSPort as String: NSNumber(value: 7892),
            kCFNetworkProxiesExceptionsList as String: ["*.local", "169.254/16", "localhost"],
        ]
        let parsedFull = AgentProtocolBridge.parseSystemProxySettings(fullDict)
        #expect(parsedFull.http == "http://127.0.0.1:7890")
        #expect(parsedFull.https == "http://127.0.0.1:7891")
        #expect(parsedFull.all == "socks5://127.0.0.1:7892")
        #expect(parsedFull.exceptions == ["*.local", "169.254/16", "localhost"])

        // 仅启 SOCKS 时自动作为 HTTP/HTTPS 兜底
        let socksOnlyDict: [String: Any] = [
            kCFNetworkProxiesHTTPEnable as String: NSNumber(value: 0),
            kCFNetworkProxiesHTTPProxy as String: "127.0.0.1",
            kCFNetworkProxiesHTTPPort as String: NSNumber(value: 7890),
            kCFNetworkProxiesSOCKSEnable as String: NSNumber(value: 1),
            kCFNetworkProxiesSOCKSProxy as String: "::1",
            kCFNetworkProxiesSOCKSPort as String: NSNumber(value: 1080),
        ]
        let parsedSocks = AgentProtocolBridge.parseSystemProxySettings(socksOnlyDict)
        #expect(parsedSocks.all == "socks5://[::1]:1080")
        #expect(parsedSocks.http == "socks5://[::1]:1080")
        #expect(parsedSocks.https == "socks5://[::1]:1080")

        // 2) 登录 shell 单次探测输出解析（忽略登录脚本噪声）
        let noisyProbeOutput = """
        Welcome to demo shell
        __HORTUS_LOGIN_ENV_BEGIN__
        PATH=/opt/homebrew/bin:/usr/bin
        HTTP_PROXY=http://127.0.0.1:8001
        HTTPS_PROXY=
        ALL_PROXY=socks5://127.0.0.1:8002
        NO_PROXY=corp.internal
        http_proxy=http://127.0.0.1:8001
        https_proxy=
        all_proxy=
        no_proxy=
        __HORTUS_LOGIN_ENV_END__
        """
        let loginSnap = LoginShellEnvironment.parseProbeOutput(noisyProbeOutput)
        #expect(loginSnap.path == "/opt/homebrew/bin:/usr/bin")
        #expect(loginSnap.proxyEnvironment["HTTP_PROXY"] == "http://127.0.0.1:8001")
        #expect(loginSnap.proxyEnvironment["ALL_PROXY"] == "socks5://127.0.0.1:8002")
        #expect(loginSnap.proxyEnvironment["NO_PROXY"] == "corp.internal")
        #expect(loginSnap.proxyEnvironment["HTTPS_PROXY"] == nil)

        // 3) 优先级：用户 profile.env/envUnset > macOS 系统代理 > 进程环境 > 登录 shell
        let userPriorityProfile = StructuredAgentProfileInfo(
            id: "p1",
            name: "Codex",
            command: "codex",
            args: ["app-server", "--stdio"],
            adapter: "codex",
            homeMode: "native",
            env: ["HTTP_PROXY": "http://127.0.0.1:9001"],
            envUnset: ["HTTPS_PROXY"],
            proxyMode: "follow",
            proxyUrl: nil,
            proxyProfile: nil
        )
        let cfgPriority = try AgentProtocolBridge.buildSessionStartConfig(
            profile: userPriorityProfile,
            resolvedExecutable: "/usr/local/bin/codex",
            vaultRoot: "/tmp/demo-vault",
            effectivePath: "/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive,
            systemProxy: parsedFull,
            processEnvironment: [
                "HTTP_PROXY": "http://127.0.0.1:7001",
                "HTTPS_PROXY": "http://127.0.0.1:7002",
                "ALL_PROXY": "socks5://127.0.0.1:7003",
                "NO_PROXY": "proc.local",
            ],
            loginProxyEnvironment: loginSnap.proxyEnvironment
        )
        #expect(cfgPriority.envSet["HTTP_PROXY"] == "http://127.0.0.1:9001")
        #expect(cfgPriority.envSet["http_proxy"] == nil)
        #expect(cfgPriority.envSet["HTTPS_PROXY"] == nil)
        #expect(cfgPriority.envSet["https_proxy"] == nil)
        #expect(cfgPriority.envUnset == ["HTTPS_PROXY"])
        #expect(cfgPriority.envSet["ALL_PROXY"] == "socks5://127.0.0.1:7892")
        #expect(cfgPriority.envSet["all_proxy"] == "socks5://127.0.0.1:7892")
        let noProxyParts = (cfgPriority.envSet["NO_PROXY"] ?? "").split(separator: ",").map(String.init)
        #expect(noProxyParts.contains("*.local"))
        #expect(noProxyParts.contains("169.254/16"))
        #expect(noProxyParts.contains("proc.local"))
        #expect(noProxyParts.contains("corp.internal"))
        #expect(noProxyParts.contains("127.0.0.1"))
        #expect(noProxyParts.contains("localhost"))
        #expect(noProxyParts.contains("::1"))
        #expect(noProxyParts.filter { $0.lowercased() == "localhost" }.count == 1)

        // 系统代理为空时：进程环境 > 登录 shell
        let plainFollowProfile = profile(id: "p2", name: "Codex", adapter: "codex", command: "codex", args: [])
        let cfgProcOverShell = try AgentProtocolBridge.buildSessionStartConfig(
            profile: plainFollowProfile,
            resolvedExecutable: "/usr/local/bin/codex",
            vaultRoot: "/tmp/demo-vault",
            effectivePath: "/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive,
            systemProxy: .empty,
            processEnvironment: ["HTTP_PROXY": "http://127.0.0.1:7001"],
            loginProxyEnvironment: [
                "HTTP_PROXY": "http://127.0.0.1:8001",
                "ALL_PROXY": "socks5://127.0.0.1:8002",
            ]
        )
        #expect(cfgProcOverShell.envSet["HTTP_PROXY"] == "http://127.0.0.1:7001")
        #expect(cfgProcOverShell.envSet["http_proxy"] == "http://127.0.0.1:7001")
        #expect(cfgProcOverShell.envSet["ALL_PROXY"] == "socks5://127.0.0.1:8002")
        #expect(cfgProcOverShell.envSet["all_proxy"] == "socks5://127.0.0.1:8002")

        // 4) force_direct 绝不注入系统/登录代理，交由内核清除全部代理；force_proxy 强制自定义 URL
        var directProfile = plainFollowProfile
        directProfile.proxyMode = "force_direct"
        let cfgDirect = try AgentProtocolBridge.buildSessionStartConfig(
            profile: directProfile,
            resolvedExecutable: "/usr/local/bin/codex",
            vaultRoot: "/tmp/demo-vault",
            effectivePath: "/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive,
            systemProxy: parsedFull,
            processEnvironment: ["HTTP_PROXY": "http://127.0.0.1:7001"],
            loginProxyEnvironment: loginSnap.proxyEnvironment
        )
        #expect(cfgDirect.proxyMode == .forceDirect)
        #expect(cfgDirect.proxyUrl == nil)
        #expect(cfgDirect.envSet["HTTP_PROXY"] == nil)
        #expect(cfgDirect.envSet["HTTPS_PROXY"] == nil)
        #expect(cfgDirect.envSet["ALL_PROXY"] == nil)

        var customProfile = plainFollowProfile
        customProfile.proxyMode = "force_proxy"
        customProfile.proxyUrl = "http://127.0.0.1:9999"
        let cfgCustom = try AgentProtocolBridge.buildSessionStartConfig(
            profile: customProfile,
            resolvedExecutable: "/usr/local/bin/codex",
            vaultRoot: "/tmp/demo-vault",
            effectivePath: "/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive,
            systemProxy: parsedFull,
            processEnvironment: ["HTTP_PROXY": "http://127.0.0.1:7001"],
            loginProxyEnvironment: loginSnap.proxyEnvironment
        )
        #expect(cfgCustom.proxyMode == .forceProxy)
        #expect(cfgCustom.proxyUrl == "http://127.0.0.1:9999")
        #expect(cfgCustom.envSet["HTTP_PROXY"] == nil)

        // 5) 验证面板在每次启动/预连接时实时读取系统代理（开关系统代理无需重启 App 立即生效）
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let liveProfile = profile(
            id: "codex-proxy",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [liveProfile])
        let panel = workspace.agentPanel
        let simpleScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} } },
            { "method": "thread/start", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "proxy-t1" } } } }
          ]
        }
        """#
        panel.runtimeFactory = try MockFactory(scriptJSON: simpleScript)
        panel.processEnvironmentOverride = [:]
        panel.loginProxyEnvironmentOverride = [:]
        panel.systemProxyOverride = { parsedFull }
        panel.setPanelVisible(true)
        #expect(await waitUntil { panel.phase == .ready && panel.lastBuiltStartConfig != nil })
        #expect(panel.lastBuiltStartConfig?.envSet["HTTP_PROXY"] == "http://127.0.0.1:7890")
        #expect(panel.lastBuiltStartConfig?.envSet["HTTPS_PROXY"] == "http://127.0.0.1:7891")

        // 切换系统代理后点新对话：无需重启 App 即刻切换至新系统代理
        panel.systemProxyOverride = { parsedSocks }
        panel.newSession()
        #expect(await waitUntil {
            panel.phase == .ready && panel.lastBuiltStartConfig?.envSet["ALL_PROXY"] == "socks5://[::1]:1080"
        })
        #expect(panel.lastBuiltStartConfig?.envSet["HTTP_PROXY"] == "socks5://[::1]:1080")
        await fixture.shutdown(application)
    }

    // MARK: - M27b v3 A5: Codex transient retry suppression & network error localization in macOS panel

    @Test func codexRetrySuppressionAndNetworkErrorLocalizationInPanel() async throws {
        let netMsg = AgentProtocolBridge.localizeErrorKey("agent.network_error")
        let protoMsg = AgentProtocolBridge.localizeErrorKey("agent.protocol_error")
        #expect(!netMsg.isEmpty)
        #expect(netMsg != protoMsg)

        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let codex = profile(
            id: "codex",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [codex])
        let panel = workspace.agentPanel

        let codexErrorsScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} }
            },
            {
              "method": "thread/start",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "err-thread-1" } } }
            },
            {
              "method": "turn/start",
              "contains": "Retry succeeds",
              "once": true,
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-1" } } },
                {
                  "jsonrpc": "2.0",
                  "method": "error",
                  "params": {
                    "threadId": "err-thread-1",
                    "turnId": "t-1",
                    "willRetry": true,
                    "error": {
                      "message": "Reconnecting... 2/5",
                      "codexErrorInfo": "responseStreamDisconnected",
                      "additionalDetails": "Connection reset by peer"
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "item/agentMessage/delta",
                  "params": { "threadId": "err-thread-1", "turnId": "t-1", "itemId": "m-1", "delta": "Recovered cleanly." }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "err-thread-1", "turn": { "id": "t-1", "status": "completed" } }
                }
              ]
            },
            {
              "method": "turn/start",
              "contains": "Network fails",
              "once": true,
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-2" } } },
                {
                  "jsonrpc": "2.0",
                  "method": "error",
                  "params": {
                    "threadId": "err-thread-1",
                    "turnId": "t-2",
                    "willRetry": false,
                    "error": {
                      "message": "Stream disconnected",
                      "codexErrorInfo": "responseStreamDisconnected",
                      "additionalDetails": "Connection reset by peer"
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "err-thread-1", "turn": { "id": "t-2", "status": "failed" } }
                }
              ]
            },
            {
              "method": "turn/start",
              "contains": "Protocol fails",
              "once": true,
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-3" } } },
                {
                  "jsonrpc": "2.0",
                  "method": "error",
                  "params": {
                    "threadId": "err-thread-1",
                    "turnId": "t-3",
                    "willRetry": false,
                    "error": {
                      "message": "Context window exceeded",
                      "codexErrorInfo": "contextWindowExceeded"
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "err-thread-1", "turn": { "id": "t-3", "status": "failed" } }
                }
              ]
            }
          ]
        }
        """#
        panel.runtimeFactory = try MockFactory(scriptJSON: codexErrorsScript)

        // 1) willRetry: true 不显示错误并正常完成。
        panel.submitPrompt("Retry succeeds")
        let turn1Done = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Recovered cleanly." }
                return false
            }
        }
        #expect(turn1Done)
        #expect(panel.errorMessage == nil)

        // 2) 网络错误映射为检查网络/代理提示。
        panel.submitPrompt("Network fails")
        let turn2Done = await waitUntil { panel.phase == .ready && panel.errorMessage != nil }
        #expect(turn2Done)
        #expect(panel.errorMessage == netMsg)

        // 3) 非网络错误保持协议异常提示。
        panel.submitPrompt("Protocol fails")
        let turn3Done = await waitUntil { panel.phase == .ready && panel.errorMessage == protoMsg }
        #expect(turn3Done)

        await fixture.shutdown(application)
    }
}
