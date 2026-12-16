import AppKit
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
        private let previousDataDir: String?

        init() throws {
            _ = NSApplication.shared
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
            let application = ApplicationWorkspace()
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
        #expect(panel.currentThoughtLevelDisplayName == L10n.string("High"))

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
        #expect(panel.currentThoughtLevelDisplayName == L10n.string("Low"))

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
        #expect(panel.currentThoughtLevelDisplayName == L10n.string("High"))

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
        #expect(panel.currentThoughtLevelDisplayName == L10n.string("Medium"))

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

        let initialScript = #"""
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
        panel.runtimeFactory = try MockFactory(scriptJSON: initialScript)
        panel.submitPrompt("Summarize Architecture.md for me")

        let firstDone = await waitUntil {
            panel.phase == .ready && panel.timeline.count >= 2 && panel.currentExternalSessionID == "omp-ext-1"
        }
        #expect(firstDone)
        let originalLocalID = try #require(panel.currentSessionID)

        // 切到同协议的另一个配置档 agy 并结束当前会话，验证稍后恢复时仍精确匹配 omp
        await panel.stopAndReset()
        panel.selectProfile("agy")
        #expect(panel.selectedProfileID == "agy")

        // 验证落盘 transcript.json 存在且绝对脱敏（零 env 凭据、零原始 jsonrpc 帧）
        let rawTranscript = try #require(try fixture.core.loadAgentTranscript(id: originalLocalID))
        #expect(rawTranscript.contains("Summarize Architecture.md for me"))
        #expect(rawTranscript.contains("Summary of Architecture.md"))
        #expect(!rawTranscript.contains("PRIVATE_TEST_SECRET"))
        #expect(!rawTranscript.contains("do-not-write-to-transcript"))
        #expect(!rawTranscript.contains("\"jsonrpc\""))

        let sessionsBefore = try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).count
        let snapshotsBefore = fixture.snapshotDirectoryCount()
        #expect(sessionsBefore == 1)
        #expect(snapshotsBefore == 1)

        let resumeScript = #"""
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
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "$param_session_id" } }
            }
          ]
        }
        """#

        // 连续原位恢复 2 次：会话数 +0、快照目录数 +0、精确命中 omp、时间线完整非空
        for attempt in 1...2 {
            panel.selectProfile("agy")
            await panel.loadRecoverableSessions()
            let record = try #require(panel.recoverableSessions.first { $0.externalSessionId == "omp-ext-1" })
            #expect(record.profileId == "omp")
            #expect(panel.displayTitle(for: record) == "Summarize Architecture.md for me")

            panel.runtimeFactory = try MockFactory(scriptJSON: resumeScript)
            panel.resumeSession(record)

            let resumed = await waitUntil {
                panel.phase == .ready
                    && panel.currentSessionID == originalLocalID
                    && panel.timeline.count >= 2
            }
            #expect(resumed, "第 \(attempt) 次原位恢复失败")
            #expect(panel.selectedProfileID == "omp", "必须按 profileId 精确匹配 omp，不得串档到 agy")
            #expect(try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).count == sessionsBefore)
            #expect(fixture.snapshotDirectoryCount() == snapshotsBefore)

            await panel.stopAndReset()
        }

        await fixture.shutdown(application)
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
        let application = ApplicationWorkspace()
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
}
