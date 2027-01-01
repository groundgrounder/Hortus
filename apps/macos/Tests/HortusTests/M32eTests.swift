import AppKit
import Darwin
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite("M32e Agent, Changes & Settings Hardening", .serialized) @MainActor
struct M32eTests {

    // MARK: - Helpers

    private final class MockFactory: AgentRuntimeFactory, @unchecked Sendable {
        private let lock = NSLock()
        private let runtime: AgentRuntimeHandle
        private var _makeCount = 0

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

    private final class SequenceMockFactory: AgentRuntimeFactory, @unchecked Sendable {
        private let lock = NSLock()
        private let runtimes: [AgentRuntimeHandle]
        private var index = 0

        init(scripts: [String]) throws {
            self.runtimes = try scripts.map { try AgentRuntimeHandle.newMock(scriptJson: $0) }
        }

        func makeRuntime() throws -> AgentRuntimeHandle {
            lock.lock()
            defer { lock.unlock() }
            let chosen = runtimes[min(index, runtimes.count - 1)]
            index += 1
            return chosen
        }

        func runtime(at idx: Int) -> AgentRuntimeHandle {
            runtimes[idx]
        }
    }

    @MainActor
    private final class Fixture {
        let directory: URL
        let vault: URL
        let dataDir: URL
        let configDir: URL
        let cacheDir: URL
        let core: WorkspaceCore
        let suiteName: String
        let userDefaults: UserDefaults
        private let previousDataDir: String?

        init() throws {
            _ = NSApplication.shared
            suiteName = "app.hortus.tests.m32e.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: suiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: suiteName)
            userDefaults = defaults

            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m32e-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            dataDir = directory.appendingPathComponent("data", isDirectory: true)
            configDir = directory.appendingPathComponent("config", isDirectory: true)
            cacheDir = directory.appendingPathComponent("cache", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            try "# Demo\n\nInitial content.\n".write(
                to: vault.appendingPathComponent("Demo.md"),
                atomically: true,
                encoding: .utf8
            )
            previousDataDir = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", dataDir.path, 1)
            core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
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
            let root = dataDir.appendingPathComponent("agent-sessions", isDirectory: true)
            let entries = (try? FileManager.default.contentsOfDirectory(
                at: root,
                includingPropertiesForKeys: [.isDirectoryKey],
                options: [.skipsHiddenFiles]
            )) ?? []
            return entries.filter {
                (try? $0.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true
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
            userDefaults.removePersistentDomain(forName: suiteName)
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

    private func collectTools(from timeline: [AgentTimelineItem]) -> [AgentToolStep] {
        var result: [AgentToolStep] = []
        for item in timeline {
            if case let .traceGroup(group) = item {
                for step in group.steps {
                    if case let .tool(tool) = step { result.append(tool) }
                }
            }
        }
        return result
    }

    // MARK: - A1: 会话零失忆、原位恢复、跨重连索引清零与不可恢复阻断

    @Test func a1AcpAndCodexExitResumeInPlaceAndKeepHistoricalToolsAndRetryChain() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let acpScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "protocolVersion": 1,
                  "agentCapabilities": {
                    "loadSession": true,
                    "sessionCapabilities": { "resume": {}, "close": {} }
                  }
                }
              }
            },
            {
              "method": "session/new",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-m32e-1" } }
            },
            {
              "method": "session/load",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-m32e-1" } }
            },
            {
              "method": "session/prompt",
              "contains": "turn-one",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-m32e-1",
                    "update": { "sessionUpdate": "tool_call", "toolCallId": "tc-1", "title": "First turn tool", "status": "completed" }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-m32e-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Reply 1." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            },
            {
              "method": "session/prompt",
              "contains": "drop-now",
              "once": true,
              "frames": [{ "eof": true }]
            },
            {
              "method": "session/prompt",
              "contains": "turn-two",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-m32e-1",
                    "update": { "sessionUpdate": "tool_call", "toolCallId": "tc-1", "title": "Second turn tool", "status": "completed" }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-m32e-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Reply 2." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: acpScript)
        panel.runtimeFactory = factory

        panel.submitPrompt("turn-one")
        #expect(await waitUntil {
            panel.phase == .ready && panel.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "Reply 1." }
                return false
            }
        })
        let originalLocalID = try #require(panel.currentSessionID)
        let originalExternalID = try #require(panel.currentExternalSessionID)
        #expect(fixture.snapshotDirectoryCount() == 1)

        // 触发意外 EOF -> .exited，续发必须走 session/load，快照数增量严格为 0，且新工具绝不覆写旧工具。
        panel.submitPrompt("drop-now")
        #expect(await waitUntil { panel.phase == .exited })
        #expect(panel.currentSessionID == originalLocalID)
        #expect(panel.currentExternalSessionID == originalExternalID)

        panel.submitPrompt("turn-two")
        #expect(await waitUntil {
            panel.phase == .ready && panel.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "Reply 2." }
                return false
            }
        })
        #expect(fixture.snapshotDirectoryCount() == 1)
        #expect(panel.currentSessionID == originalLocalID)
        #expect(panel.currentExternalSessionID == originalExternalID)
        let acpOutbound = factory.handle.mockOutboundLines()
        #expect(acpOutbound.filter { $0.contains("\"session/new\"") }.count == 1)
        #expect(acpOutbound.contains { $0.contains("\"session/load\"") && $0.contains("acp-m32e-1") })
        let toolTitles = collectTools(from: panel.timeline).map(\.title)
        #expect(toolTitles.contains("First turn tool"))
        #expect(toolTitles.contains("Second turn tool"))

        // 连续两次恢复失败后第三次仍保留原双 ID 并成功原位恢复。
        let failScript = #"{"spawn_error":true,"rules":[]}"#
        let seqFactory = try SequenceMockFactory(scripts: [failScript, failScript, acpScript])
        panel.submitPrompt("drop-now")
        #expect(await waitUntil { panel.phase == .exited })
        panel.runtimeFactory = seqFactory
        panel.retryConnection()
        #expect(await waitUntil { panel.phase == .failed })
        #expect(panel.currentSessionID == originalLocalID)
        #expect(panel.currentExternalSessionID == originalExternalID)

        panel.retryConnection()
        #expect(await waitUntil { panel.phase == .failed && seqFactory.runtime(at: 1).mockSpawnCount() == 1 })
        #expect(panel.currentSessionID == originalLocalID)
        #expect(panel.currentExternalSessionID == originalExternalID)

        panel.retryConnection()
        #expect(await waitUntil { panel.phase == .ready && panel.hasActiveSessionHandle })
        #expect(panel.currentSessionID == originalLocalID)
        #expect(panel.currentExternalSessionID == originalExternalID)
        #expect(fixture.snapshotDirectoryCount() == 1)
        #expect(seqFactory.runtime(at: 2).mockOutboundLines().contains { $0.contains("\"session/load\"") })

        await fixture.shutdown(app)

        // Codex 分支：退出后续发必须调用 thread/resume，快照数增量严格为 0。
        let codexScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} } },
            { "method": "thread/start", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "codex-m32e-1" }, "model": "gpt-5" } } },
            { "method": "thread/resume", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "codex-m32e-1" }, "model": "gpt-5" } } },
            {
              "method": "turn/start",
              "contains": "codex-1",
              "once": true,
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-1" } } },
                { "jsonrpc": "2.0", "method": "turn/started", "params": { "threadId": "codex-m32e-1", "turn": { "id": "t-1" } } },
                { "jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": { "threadId": "codex-m32e-1", "turnId": "t-1", "itemId": "m-1", "delta": "Codex 1." } },
                { "jsonrpc": "2.0", "method": "turn/completed", "params": { "threadId": "codex-m32e-1", "turn": { "id": "t-1", "status": "completed" } } }
              ]
            },
            {
              "method": "turn/start",
              "contains": "codex-drop",
              "once": true,
              "frames": [{ "eof": true }]
            },
            {
              "method": "turn/start",
              "contains": "codex-2",
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-1" } } },
                { "jsonrpc": "2.0", "method": "turn/started", "params": { "threadId": "codex-m32e-1", "turn": { "id": "t-1" } } },
                { "jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": { "threadId": "codex-m32e-1", "turnId": "t-1", "itemId": "m-1", "delta": "Codex 2." } },
                { "jsonrpc": "2.0", "method": "turn/completed", "params": { "threadId": "codex-m32e-1", "turn": { "id": "t-1", "status": "completed" } } }
              ]
            }
          ]
        }
        """#
        let codex = profile(id: "codex", name: "Codex", adapter: "codex", command: "codex", args: ["app-server", "--stdio"])
        let (app2, ws2) = try await fixture.makeWorkspace(profiles: [codex], defaultProfile: "codex")
        let panel2 = ws2.agentPanel
        let codexFactory = try MockFactory(scriptJSON: codexScript)
        panel2.runtimeFactory = codexFactory

        panel2.submitPrompt("codex-1")
        #expect(await waitUntil {
            panel2.phase == .ready && panel2.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "Codex 1." }
                return false
            }
        })
        let codexLocalID = try #require(panel2.currentSessionID)
        let snapsBeforeCodexDrop = fixture.snapshotDirectoryCount()
        panel2.submitPrompt("codex-drop")
        #expect(await waitUntil { panel2.phase == .exited })
        panel2.submitPrompt("codex-2")
        #expect(await waitUntil {
            panel2.phase == .ready && panel2.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "Codex 2." }
                return false
            }
        })
        #expect(fixture.snapshotDirectoryCount() == snapsBeforeCodexDrop)
        #expect(panel2.currentSessionID == codexLocalID)
        let codexOutbound = codexFactory.handle.mockOutboundLines()
        #expect(codexOutbound.filter { $0.contains("\"thread/start\"") }.count == 1)
        #expect(codexOutbound.contains { $0.contains("\"thread/resume\"") && $0.contains("codex-m32e-1") })

        await fixture.shutdown(app2)
    }

    @Test func a1ResumeUnavailableProfileMismatchDeletedProfileAndDedupBlockCorrectly() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let noResumeScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } }
            },
            {
              "method": "session/new",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-no-resume" } }
            },
            {
              "method": "session/prompt",
              "contains": "hi",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-no-resume",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hello." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            },
            {
              "method": "session/prompt",
              "contains": "die",
              "frames": [{ "eof": true }]
            }
          ]
        }
        """#

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let other = profile(id: "omp", name: "OMP", adapter: "acp", command: "omp", args: ["--mode=acp"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy, other], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: noResumeScript)
        panel.runtimeFactory = factory

        panel.submitPrompt("hi")
        #expect(await waitUntil { panel.phase == .ready && panel.currentExternalSessionID == "acp-no-resume" })
        let localID = try #require(panel.currentSessionID)
        panel.submitPrompt("die")
        #expect(await waitUntil { panel.phase == .exited })

        // 1) 无恢复能力 -> 明确阻断续发、保留草稿、引导新建会话，绝不静默开空会话或污染旧 transcript.json。
        let snapsBefore = fixture.snapshotDirectoryCount()
        let transcriptBeforeBlock = try fixture.core.loadAgentTranscript(id: localID) ?? ""
        panel.composerText = "unsent follow up"
        panel.submitPrompt()
        #expect(panel.needsNewSessionAction)
        #expect(panel.composerText == "unsent follow up")
        #expect(panel.errorMessage != nil)
        #expect(fixture.snapshotDirectoryCount() == snapsBefore)
        #expect(factory.handle.mockOutboundLines().filter { $0.contains("\"session/new\"") }.count == 1)
        let transcriptAfterBlock = try fixture.core.loadAgentTranscript(id: localID) ?? ""
        #expect(transcriptAfterBlock == transcriptBeforeBlock)
        #expect(!transcriptAfterBlock.contains("unsent follow up"))

        // 2) 切换到不同配置档同样阻断续发。
        panel.selectProfile("omp")
        panel.submitPrompt()
        #expect(panel.needsNewSessionAction)
        #expect(panel.composerText == "unsent follow up")
        #expect(fixture.snapshotDirectoryCount() == snapsBefore)

        // 3) 历史会话原配置档已删除 -> 阻断，不静默回退到另一同协议配置档。
        await panel.stopAndReset()
        let saved = try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path)
        let target = try #require(saved.first { $0.base.id == localID })
        panel.syncProfiles([other], defaultProfile: "omp")
        panel.resumeSession(target)
        #expect(panel.needsNewSessionAction)
        #expect(panel.errorMessage == L10n.string("The Agent profile used by this session has been deleted."))
        #expect(panel.currentExternalSessionID == nil)

        // 4) 同 adapter 同 externalSessionId 但不同 profileId 的记录去重时必须保留两条。
        let recA = AgentSessionDetailInfo(
            base: AgentSessionInfo(
                id: "s1",
                vault: fixture.vault.path,
                state: "exited",
                snapshotPath: "",
                createdAtMs: 10,
                startedAtMs: 10,
                endedAtMs: 11,
                entries: 1,
                bytes: 10,
                method: "copy",
                error: nil,
                usable: true,
                snapshotAtMs: 10,
                exitCode: 0
            ),
            adapter: "acp",
            externalSessionId: "shared-ext",
            profileId: "agy",
            title: "A",
            updatedAtMs: 11,
            hasTranscript: false
        )
        let recB = AgentSessionDetailInfo(
            base: AgentSessionInfo(
                id: "s2",
                vault: fixture.vault.path,
                state: "exited",
                snapshotPath: "",
                createdAtMs: 12,
                startedAtMs: 12,
                endedAtMs: 13,
                entries: 1,
                bytes: 10,
                method: "copy",
                error: nil,
                usable: true,
                snapshotAtMs: 12,
                exitCode: 0
            ),
            adapter: "acp",
            externalSessionId: "shared-ext",
            profileId: "omp",
            title: "B",
            updatedAtMs: 13,
            hasTranscript: false
        )
        #expect(AgentPanelModel.deduplicateRecoverableSessions([recA, recB]).count == 2)

        await fixture.shutdown(app)
    }

    @Test func a1MarkRunningFailureAbortsSubmissionAndRestoresDraft() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let readyScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-bad-snap" } } }
          ]
        }
        """#

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: readyScript)
        panel.autoPreConnectEnabled = false
        panel.runtimeFactory = factory
        panel.setPanelVisible(true)
        #expect(panel.phase == .idle && !panel.hasActiveSessionHandle)

        let core = fixture.core
        let vaultPath = fixture.vault.path
        panel.snapshotBeginOverride = { _, _ in
            let info = try core.beginAgentSession(vault: vaultPath)
            // 人为将快照推进终态，模拟 markAgentSession("running") 触发 history.invalid_state_transition。
            try core.markAgentSession(id: info.id, state: "failed", exitCode: 1)
            return info
        }
        panel.composerText = "Should abort"
        panel.submitPrompt()
        #expect(await waitUntil { panel.phase == .failed && panel.errorMessage != nil })
        #expect(panel.composerText == "Should abort")
        #expect(factory.handle.mockOutboundLines().filter { $0.contains("\"session/prompt\"") }.isEmpty)
        panel.snapshotBeginOverride = nil

        await fixture.shutdown(app)
    }

    // MARK: - A2: 权限全 4 态生效、AutoApprove 无死锁与审批按钮语义

    @Test func a2ReadOnlyEnforcedDuringSnapshottingConnectingAndRunning() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let codexScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} } },
            { "method": "thread/start", "delay_ms": 180, "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "c-ro" }, "model": "gpt-5" } } },
            {
              "method": "turn/start",
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-1" } } },
                { "jsonrpc": "2.0", "method": "turn/started", "params": { "threadId": "c-ro", "turn": { "id": "t-1" } } },
                { "jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": { "threadId": "c-ro", "turnId": "t-1", "itemId": "m-1", "delta": "RO reply." } },
                { "jsonrpc": "2.0", "method": "turn/completed", "params": { "threadId": "c-ro", "turn": { "id": "t-1", "status": "completed" } } }
              ]
            }
          ]
        }
        """#

        let codex = profile(id: "codex", name: "Codex", adapter: "codex", command: "codex", args: ["app-server", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [codex], defaultProfile: "codex")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: codexScript)
        panel.runtimeFactory = factory

        // 1) startSessionFlow 建链中途切换至 .readOnly：必须关闭旧 .autoApprove 句柄并复用同一快照以 .readOnly 重建。
        panel.setPermissionMode(.autoApprove)
        panel.submitPrompt("Read only during connect")
        #expect(await waitUntil { panel.phase == .connecting })
        panel.setPermissionMode(.readOnly)
        #expect(await waitUntil {
            panel.phase == .ready && panel.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "RO reply." }
                return false
            }
        })
        #expect(fixture.snapshotDirectoryCount() == 1)
        #expect(panel.lastBuiltStartConfig?.permissionMode == .readOnly)
        #expect(factory.handle.mockSpawnCount() == 2)
        #expect(factory.handle.mockOutboundLines().filter { $0.contains("\"turn/start\"") }.count == 1)

        // 2) 快照期间从 .autoApprove 切换至 .readOnly：必须以 .readOnly 启动会话并使用该快照。
        await panel.stopAndReset()
        let snapFactory = try MockFactory(scriptJSON: codexScript)
        panel.autoPreConnectEnabled = false
        panel.runtimeFactory = snapFactory
        panel.setPermissionMode(.autoApprove)
        panel.setPanelVisible(true)
        #expect(panel.phase == .idle && !panel.hasActiveSessionHandle)

        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let core = fixture.core
        let vaultPath = fixture.vault.path
        panel.snapshotBeginOverride = { _, _ in
            entered.signal()
            _ = release.wait(timeout: .now() + .seconds(2))
            return try core.beginAgentSession(vault: vaultPath)
        }
        panel.submitPrompt("Read only during snapshot")
        let snapStarted = await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(returning: entered.wait(timeout: .now() + .seconds(2)) == .success)
            }
        }
        #expect(snapStarted)
        panel.setPermissionMode(.readOnly)
        release.signal()
        #expect(await waitUntil {
            panel.phase == .ready && panel.timeline.contains {
                if case let .assistant(seg) = $0 { return seg.text == "RO reply." }
                return false
            }
        })
        #expect(panel.lastBuiltStartConfig?.permissionMode == .readOnly)
        #expect(snapFactory.handle.mockOutboundLines().filter { $0.contains("\"turn/start\"") }.count == 1)
        #expect(fixture.snapshotDirectoryCount() == 2)
        panel.snapshotBeginOverride = nil

        // 3) 运行中切换至 .readOnly -> 明确阻止且 UI 不伪装成已切换。
        let slowTurnScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} } },
            { "method": "thread/start", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "c-run" }, "model": "gpt-5" } } },
            { "method": "turn/start", "frames": [{ "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-1" } } }, { "jsonrpc": "2.0", "method": "turn/started", "params": { "threadId": "c-run", "turn": { "id": "t-1" } } }] }
          ]
        }
        """#
        await panel.stopAndReset()
        panel.runtimeFactory = try MockFactory(scriptJSON: slowTurnScript)
        panel.setPermissionMode(.interactive)
        panel.submitPrompt("Run slowly")
        #expect(await waitUntil { panel.phase == .running && panel.activeTurnID != nil })
        panel.setPermissionMode(.readOnly)
        #expect(panel.permissionMode == .interactive)
        #expect(panel.errorMessage != nil)

        // 4) 建链中途（snapshot 后）切换至 .readOnly：必须真正重建而非因 startupTask 非空空操作。
        let slowConnect = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} } },
            { "method": "thread/start", "delay_ms": 180, "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "c-pre-ro" }, "model": "gpt-5" } } },
            {
              "method": "turn/start",
              "frames": [
                { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-2" } } },
                { "jsonrpc": "2.0", "method": "turn/started", "params": { "threadId": "c-pre-ro", "turn": { "id": "t-2" } } },
                { "jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": { "threadId": "c-pre-ro", "turnId": "t-2", "itemId": "m-2", "delta": "RO rebuilt." } },
                { "jsonrpc": "2.0", "method": "turn/completed", "params": { "threadId": "c-pre-ro", "turn": { "id": "t-2", "status": "completed" } } }
              ]
            }
          ]
        }
        """#
        await panel.stopAndReset()
        let preFactory = try MockFactory(scriptJSON: slowConnect)
        panel.autoPreConnectEnabled = false
        panel.runtimeFactory = preFactory
        panel.setPermissionMode(.autoApprove)
        panel.setPanelVisible(true)
        panel.submitPrompt("Rebuild on slow connect")
        #expect(await waitUntil {
            panel.phase == .connecting && preFactory.handle.mockSpawnCount() == 1
        })
        panel.setPermissionMode(.readOnly)
        #expect(await waitUntil {
            panel.phase == .ready && panel.lastBuiltStartConfig?.permissionMode == .readOnly
        })
        #expect(preFactory.handle.mockSpawnCount() >= 2)

        await fixture.shutdown(app)
    }

    @Test func a2AutoApproveShowsManualCardForAllowAlwaysOnlyAndApprovalControlsAreHonest() async throws {
        // 1) 控件语义：只有 AllowAlways 时绝不绑定为 allowControl (✓)，始终提供 denyControl (×)。
        let alwaysOnly = AgentApprovalItem.make(
            approvalId: 1,
            turnId: 1,
            title: "Run deploy",
            options: [
                AgentApprovalOptionInfo(kind: .allowAlways, label: ""),
                AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
            ]
        )
        #expect(alwaysOnly.allowControl == nil)
        #expect(alwaysOnly.alwaysAllowControl?.label == L10n.string("Always Allow"))
        #expect(alwaysOnly.denyControl != nil)

        let allowOnlyNoReject = AgentApprovalItem.make(
            approvalId: 2,
            turnId: 1,
            title: "Allow only",
            options: [
                AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow"),
            ]
        )
        #expect(allowOnlyNoReject.allowControl != nil)
        #expect(allowOnlyNoReject.denyControl?.decision == .deny)

        // 2) AutoApprove 实时收到仅含 AllowAlways 的审批 -> 不隐藏，直接弹出可见人工审批卡片。
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let alwaysScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-aa" } } },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "id": 77,
                  "method": "session/request_permission",
                  "params": {
                    "sessionId": "acp-aa",
                    "toolCall": { "toolCallId": "tc-77", "title": "Write global config" },
                    "options": [
                      { "optionId": "always", "kind": "allow_always", "name": "Always Allow" },
                      { "optionId": "reject", "kind": "reject_once", "name": "Deny" }
                    ]
                  }
                }
              ]
            },
            {
              "response_id": 77,
              "frames": [
                { "jsonrpc": "2.0", "id": "$method_id:session/prompt", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        panel.runtimeFactory = try MockFactory(scriptJSON: alwaysScript)
        panel.setPermissionMode(.autoApprove)
        panel.submitPrompt("Trigger always only")
        #expect(await waitUntil { panel.phase == .awaitingApproval })
        let card = try #require(panel.timeline.compactMap { item -> AgentApprovalItem? in
            if case let .approval(a) = item { return a }
            return nil
        }.first)
        #expect(card.actionsVisible)
        #expect(card.allowControl == nil)
        #expect(card.alwaysAllowControl != nil)
        #expect(card.denyControl != nil)

        await fixture.shutdown(app)
    }

    // MARK: - A3: 时间线保真、工具输出、空正文终态、用量作用域隔离与本地化

    @Test func a3TraceGroupOrderToolContentCrossItemTextUsageIsolationAndLocalization() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let script = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-a3" } } },
            { "method": "session/prompt", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } } }
          ]
        }
        """#
        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: script)
        panel.runtimeFactory = factory
        panel.setPermissionMode(.autoApprove)
        panel.submitPrompt("Setup")
        #expect(await waitUntil { panel.phase == .ready && panel.currentSessionID != nil })
        let handle = try #require(try? factory.handle.startSession(config: panel.lastBuiltStartConfig!))
        defer { try? handle.closeSession() }

        // 注入交错流：Thought -> AutoApprove(allowed) -> Thought -> Tool(1) -> Thought -> Text(1) -> old Tool(1) update -> Text(1) -> Text(2)
        panel.injectEventsForTesting([
            .turnStarted(turnId: 10),
            .thoughtDelta(turnId: 10, itemId: 1, text: "First"),
            .approvalRequested(
                approvalId: 901,
                turnId: 10,
                itemId: nil,
                title: "Read file",
                options: [
                    AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow"),
                    AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
                ]
            ),
            .approvalResolved(approvalId: 901, disposition: "allowed"),
            .thoughtDelta(turnId: 10, itemId: 1, text: " part"),
            .toolUpdated(turnId: 10, itemId: 5, kind: "read", title: "List files", status: "running", structuredContent: [], content: []),
            .thoughtDelta(turnId: 10, itemId: 1, text: "After tool"),
            .textDelta(turnId: 10, itemId: 2, text: "Hello"),
            .toolUpdated(turnId: 10, itemId: 5, kind: "read", title: "List files", status: "completed", structuredContent: ["count=1"], content: ["Demo.md", "count=1"]),
            .textDelta(turnId: 10, itemId: 2, text: " world"),
            .textDelta(turnId: 10, itemId: 3, text: "Second segment"),
            .usageUpdated(turnId: 10, usage: AgentUsageInfo(input: 12, output: 34, cacheRead: nil, cacheWrite: nil, reasoning: nil, total: 46, costAmount: nil, costCurrency: nil, costScope: nil, scope: "turn")),
            .usageUpdated(turnId: 10, usage: AgentUsageInfo(input: 999, output: 888, cacheRead: nil, cacheWrite: nil, reasoning: nil, total: 1887, costAmount: nil, costCurrency: nil, costScope: nil, scope: "session")),
            .turnFinished(turnId: 10, status: "completed", usage: nil, resolvedModel: "model-turn-1"),
        ], handle: handle)

        let groups = panel.timeline.compactMap { item -> AgentTraceGroup? in
            if case let .traceGroup(g) = item { return g }
            return nil
        }
        #expect(groups.count == 1, "Hidden auto-approval must NOT split trace groups")
        let steps = try #require(groups.first?.steps)
        #expect(steps.count == 3)
        if case let .thought(t1) = steps[0] {
            #expect(t1.text == "First part")
        } else {
            Issue.record("Step 0 must be first thought")
        }
        if case let .tool(tool) = steps[1] {
            #expect(tool.output == "Demo.md\ncount=1")
        } else {
            Issue.record("Step 1 must be tool")
        }
        if case let .thought(t2) = steps[2] {
            #expect(t2.text == "After tool")
        } else {
            Issue.record("Step 2 must be thought AFTER tool")
        }

        let assistants = panel.timeline.compactMap { item -> AgentAssistantSegment? in
            if case let .assistant(seg) = item { return seg }
            return nil
        }
        #expect(assistants.count == 2)
        #expect(assistants[0].text == "Hello world")
        #expect(assistants[1].text == "Second segment")
        #expect(assistants[1].meta.contains("12"))
        #expect(assistants[1].meta.contains("34"))
        #expect(!assistants[1].meta.contains("999"))
        #expect(assistants[1].meta.contains("model-turn-1"))

        // 第二轮：仅工具失败、无正文 + session 范围用量 -> 不泄露 model-turn-1、不拿 session 用量当 turn 用量、保留并可持久化终态提示。
        panel.injectEventsForTesting([
            .turnStarted(turnId: 11),
            .toolUpdated(turnId: 11, itemId: 6, kind: "exec", title: "Run check", status: "declined", structuredContent: [], content: []),
            .usageUpdated(turnId: 11, usage: AgentUsageInfo(input: 5000, output: 4000, cacheRead: nil, cacheWrite: nil, reasoning: nil, total: 9000, costAmount: nil, costCurrency: nil, costScope: nil, scope: "session")),
            .turnFinished(turnId: 11, status: "failed", usage: nil, resolvedModel: nil),
        ], handle: handle)

        let lastAssistant = try #require(panel.timeline.compactMap { item -> AgentAssistantSegment? in
            if case let .assistant(seg) = item { return seg }
            return nil
        }.last)
        #expect(lastAssistant.text.isEmpty)
        #expect(lastAssistant.meta.contains(L10n.string("Failed")))
        #expect(!lastAssistant.meta.contains("model-turn-1"))
        #expect(!lastAssistant.meta.contains("5000"))

        let encoded = try #require(AgentPanelModel.encodeTranscriptJSON(from: panel.timeline))
        let decoded = try #require(AgentPanelModel.decodeTranscriptTimeline(from: encoded))
        #expect(decoded.contains {
            if case let .assistant(seg) = $0 { return seg.text.isEmpty && seg.meta == lastAssistant.meta }
            return false
        })

        // 状态分类与本地化短词（rawStatus 原串保留）。
        let errorStatuses = ["failed", "error", "denied", "declined", "rejected", "cancelled", "canceled", "aborted", "timeout", "timed_out", "expired"]
        for status in errorStatuses {
            #expect(AgentToolStatusTone.classify(status) == .error, "Status '\(status)' must classify as .error")
        }
        let timedOutStep = AgentToolStep(
            id: UUID(),
            turnId: 1,
            itemId: 1,
            kind: "exec",
            title: "cmd",
            rawStatus: "timed_out",
            statusTone: AgentToolStatusTone.classify("timed_out"),
            output: ""
        )
        #expect(timedOutStep.rawStatus == "timed_out")
        #expect(timedOutStep.displayStatus == L10n.string("Timed Out"))

        await fixture.shutdown(app)
    }

    // MARK: - A4: 可取消建链、并发关闭、8 MiB 转录与状态机竞态

    @Test func a4CancellableHandshakeStopsPromptlyAndLeavesZeroOrphans() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        // 生成一个忽略 stdin 且延迟很久才退出的本地子进程，模拟握手卡死。
        let pidFile = fixture.directory.appendingPathComponent("child.pid")
        let hanging = profile(
            id: "hang",
            name: "Hang Agent",
            adapter: "acp",
            command: "/bin/sh",
            args: ["-c", "echo $$ > \"$1\"; exec /bin/sleep 30", "sh", pidFile.path]
        )
        let (app, ws) = try await fixture.makeWorkspace(profiles: [hanging], defaultProfile: "hang")
        let panel = ws.agentPanel
        panel.setPanelVisible(true)
        panel.submitPrompt("hang-handshake")
        let pidAppeared = await waitUntil(timeoutSeconds: 2.0) {
            FileManager.default.fileExists(atPath: pidFile.path)
        }
        #expect(pidAppeared, "pid file missing; phase=\(panel.phase), error=\(panel.errorMessage ?? "nil"), cmd=\(panel.lastBuiltStartConfig?.command ?? "nil"), args=\(panel.lastBuiltStartConfig?.args ?? [])")
        let pidString = try String(contentsOf: pidFile, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        let childPID = try #require(pid_t(pidString))

        let start = ContinuousClock.now
        await fixture.shutdown(app)
        let elapsed = start.duration(to: .now)
        #expect(elapsed < .milliseconds(1500), "Handshake cancellation should return promptly, took \(elapsed)")
        // 等内核回收进程组后确认零孤儿。
        let reaped = await waitUntil(timeoutSeconds: 1.0) {
            kill(-childPID, 0) != 0 && errno == ESRCH
        }
        #expect(reaped, "Process group \(childPID) must be reaped after shutdown")
    }

    @Test func a4BoundedTranscriptTrimsOver8MiBAndSyncProfilesRecyclesAndInvalidInputLocalized() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        // 1) agent.invalid_input 精确本地化。
        #expect(AgentProtocolBridge.localizeErrorKey("agent.invalid_input") != AgentProtocolBridge.localizeErrorKey("agent.invalid_config"))

        // 2) > 8 MiB 转录自动裁剪并标记 truncated: true，且重读时识别 truncated。
        let session = try fixture.core.beginAgentSession(vault: fixture.vault.path)
        let bigOutput = String(repeating: "x", count: 3_000_000)
        var items: [AgentTimelineItem] = []
        for idx in 0..<4 {
            items.append(.traceGroup(AgentTraceGroup(
                id: UUID(),
                steps: [.tool(AgentToolStep(
                    id: UUID(),
                    turnId: UInt64(idx + 1),
                    itemId: 1,
                    kind: "exec",
                    title: "step-\(idx)",
                    rawStatus: "completed",
                    statusTone: .done,
                    output: bigOutput
                ))],
                latestTitle: "step-\(idx)",
                finalized: true,
                isExpanded: true
            )))
        }
        // 直接构造 > 8 MiB JSON 测试有界写入与解码 truncated 标志。
        let oversizedJSON = "{\"version\":1,\"items\":["
            + (0..<4).map { idx in
                "{\"traceGroup\":{\"_0\":{\"latestTitle\":\"t-\(idx)\",\"steps\":[{\"tool\":{\"_0\":{\"kind\":\"exec\",\"output\":\"\(bigOutput)\",\"status\":\"completed\",\"title\":\"t-\(idx)\"}}}]}}}"
            }.joined(separator: ",")
            + "]}"
        #expect(oversizedJSON.utf8.count > 8 * 1024 * 1024)
        let wasTruncated = try fixture.core.saveAgentTranscriptBounded(id: session.id, json: oversizedJSON)
        #expect(wasTruncated)
        let reloaded = try #require(try fixture.core.loadAgentTranscript(id: session.id))
        let decoded = try #require(AgentPanelModel.decodeTranscriptResult(from: reloaded))
        #expect(decoded.truncated)
        #expect(!decoded.items.isEmpty)
        _ = items

        // 3) syncProfiles 改参或删除活跃配置档时回收旧预连接句柄。
        let readyScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-sync" } } }
          ]
        }
        """#
        let agyV1 = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"], env: ["FOO": "1"])
        let agyV2 = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"], env: ["FOO": "2"])
        let (app, ws) = try await fixture.makeWorkspace(profiles: [agyV1], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: readyScript)
        panel.autoPreConnectEnabled = false
        panel.runtimeFactory = factory
        panel.setPanelVisible(true)
        #expect(panel.phase == .idle && !panel.hasActiveSessionHandle)

        // 未拍快照前 syncProfiles 绝不预启动真实子进程。
        panel.syncProfiles([agyV2], defaultProfile: "agy")
        try? await Task.sleep(for: .milliseconds(60))
        #expect(factory.handle.mockSpawnCount() == 0)
        #expect(panel.phase == .idle)

        // 4) 首轮快照失败分离活句柄 -> canRetryConnection == true。
        panel.snapshotBeginOverride = { _, _ in throw CoreError.Failure(kind: "io.permission_denied") }
        panel.submitPrompt("fail snapshot")
        #expect(await waitUntil { panel.phase == .failed })
        #expect(!panel.hasActiveSessionHandle)
        #expect(panel.canRetryConnection)
        panel.snapshotBeginOverride = nil

        // 5) 瞬时审批报错（非过期/断开：越界选项触发 agent.invalid_input）后按钮恢复可点，且 cancelTurn 失败退出 .cancelling。
        let approvalFailScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-appr" } } },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "id": 303,
                  "method": "session/request_permission",
                  "params": {
                    "sessionId": "acp-appr",
                    "toolCall": { "toolCallId": "tc-303", "title": "Check retry" },
                    "options": [
                      { "optionId": "allow-once", "kind": "allow_once", "name": "Allow" },
                      { "optionId": "reject-once", "kind": "reject_once", "name": "Deny" }
                    ]
                  }
                }
              ]
            },
            {
              "response_id": 303,
              "frames": [
                { "jsonrpc": "2.0", "id": "$method_id:session/prompt", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        await panel.stopAndReset()
        let apprFactory = try MockFactory(scriptJSON: approvalFailScript)
        panel.runtimeFactory = apprFactory
        panel.submitPrompt("start-approval")
        #expect(await waitUntil { panel.phase == .awaitingApproval })
        let pendingCard = try #require(panel.timeline.compactMap { elem -> AgentApprovalItem? in
            if case let .approval(a) = elem, a.actionsVisible { return a }
            return nil
        }.first)
        panel.decideApproval(approvalId: pendingCard.approvalId, decision: .select(index: 99))
        #expect(await waitUntil {
            guard panel.errorMessage != nil,
                  let item = panel.timeline.compactMap({ elem -> AgentApprovalItem? in
                      if case let .approval(a) = elem, a.approvalId == pendingCard.approvalId { return a }
                      return nil
                  }).first else { return false }
            return !item.submittedOrResolved && item.disposition == nil
        })
        panel.decideApproval(approvalId: pendingCard.approvalId, decision: .select(index: 0))
        #expect(await waitUntil { panel.phase == .ready })

        // 6) 延迟思考档位：models 先到、thoughtLevels 后到仍恢复保存的 xhigh。
        let savedPref = ["agy": PersistedAgentProfileControls(modelId: "m2", thoughtLevelId: "xhigh", displayName: "Model 2")]
        let data = try JSONEncoder().encode(savedPref)
        fixture.userDefaults.set(data, forKey: AgentPanelModel.profileControlsDefaultsKey)
        panel.setUserDefaults(fixture.userDefaults)
        let deferredScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "acp-def",
                  "configOptions": [
                    { "id": "model", "category": "model", "currentValue": "m1", "options": [{ "value": "m1", "name": "M1" }, { "value": "m2", "name": "M2" }] }
                  ]
                }
              }
            },
            {
              "method": "session/set_config_option",
              "contains": "m2",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "configOptions": [
                    { "id": "model", "category": "model", "currentValue": "m2", "options": [{ "value": "m1", "name": "M1" }, { "value": "m2", "name": "M2" }] },
                    { "id": "thought_level", "category": "thought_level", "currentValue": "low", "options": [{ "value": "low", "name": "Low" }, { "value": "xhigh", "name": "Extra" }] }
                  ]
                }
              }
            },
            {
              "method": "session/set_config_option",
              "contains": "xhigh",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "configOptions": [
                    { "id": "model", "category": "model", "currentValue": "m2", "options": [{ "value": "m1", "name": "M1" }, { "value": "m2", "name": "M2" }] },
                    { "id": "thought_level", "category": "thought_level", "currentValue": "xhigh", "options": [{ "value": "low", "name": "Low" }, { "value": "xhigh", "name": "Extra" }] }
                  ]
                }
              }
            },
            {
              "method": "session/prompt",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
            }
          ]
        }
        """#
        await panel.stopAndReset()
        panel.runtimeFactory = try MockFactory(scriptJSON: deferredScript)
        panel.submitPrompt("Deferred thought")
        #expect(await waitUntil {
            panel.phase == .ready
                && panel.sessionControls.currentModelId == "m2"
                && panel.sessionControls.currentThoughtLevelId == "xhigh"
        })

        await fixture.shutdown(app)
    }

    @Test func a4DualWindowConcurrentShutdownAndCancelFailureExitsCancelling() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        // 构造两个忽略 TERM 的进程（各靠 SIGKILL 快速回收）验证多窗口退出并发收尾而非串行等待。
        let slowScript = fixture.directory.appendingPathComponent("slow-close.sh")
        let slowContent = """
        #!/bin/sh
        trap '' TERM
        sleep 30
        """
        try slowContent.write(to: slowScript, atomically: true, encoding: .utf8)
        chmod(slowScript.path, 0o755)
        let slowProfile = profile(id: "slow", name: "Slow Agent", adapter: "acp", command: slowScript.path, args: [])

        let (app, ws1) = try await fixture.makeWorkspace(profiles: [slowProfile], defaultProfile: "slow")
        let context = try #require(ws1.context)
        let ws2 = Workspace(userDefaults: fixture.userDefaults)
        ws2.configure(application: app, core: fixture.core, layout: Layout())
        await ws2.attach(context, state: nil)
        ws2.agentPanel.hortusCLIOverride = .forced(nil)
        ws2.agentPanel.loginPathOverride = ""
        ws1.agentPanel.setPanelVisible(true)
        ws2.agentPanel.setPanelVisible(true)
        ws1.agentPanel.submitPrompt("hold-1")
        ws2.agentPanel.submitPrompt("hold-2")
        #expect(await waitUntil(timeoutSeconds: 2.0) {
            ws1.agentPanel.phase == .connecting && ws2.agentPanel.phase == .connecting
        })
        try? await Task.sleep(for: .milliseconds(150))

        let start = ContinuousClock.now
        let group = DispatchGroup()
        group.enter()
        ws1.agentPanel.stopForShutdown { group.leave() }
        group.enter()
        ws2.agentPanel.stopForShutdown { group.leave() }
        let finished = await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(returning: group.wait(timeout: .now() + .seconds(3)) == .success)
            }
        }
        let elapsed = start.duration(to: .now)
        #expect(finished)
        #expect(elapsed < .milliseconds(1500), "Concurrent dual-window close took \(elapsed)")

        // cancelTurn 失败（如回合恰已结束返回 agent.invalid_input）退出 .cancelling，不永久卡死。
        let idleScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-cancel" } } },
            { "method": "session/prompt", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } } }
          ]
        }
        """#
        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let (app2, ws3) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws3.agentPanel
        let factory = try MockFactory(scriptJSON: idleScript)
        panel.runtimeFactory = factory
        panel.setPanelVisible(true)
        panel.submitPrompt("prepare-handle")
        #expect(await waitUntil { panel.phase == .ready && panel.hasActiveSessionHandle })
        let tempHandle = try factory.handle.startSession(config: panel.lastBuiltStartConfig!)
        defer { try? tempHandle.closeSession() }
        panel.injectEventsForTesting([.turnStarted(turnId: 77)], handle: tempHandle)
        #expect(panel.phase == .running)
        panel.cancelActiveTurn()
        #expect(await waitUntil { panel.phase != .cancelling })
        #expect(panel.phase == .ready)
        await fixture.shutdown(app2)
        await fixture.shutdown(app)
    }

    // MARK: - A5: Changes 回滚冻结与 Running 拦截 + Settings 删除最后配置档与非法 Env 保护

    @Test func a5ChangesFrozenRollbackAndRunningGuards() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let fileA = fixture.vault.appendingPathComponent("A.md")
        let fileB = fixture.vault.appendingPathComponent("B.md")
        try "alpha original\n".write(to: fileA, atomically: true, encoding: .utf8)

        let session = try fixture.core.beginAgentSession(vault: fixture.vault.path)
        try fixture.core.markAgentSession(id: session.id, state: "running", exitCode: nil)
        try "alpha changed\n".write(to: fileA, atomically: true, encoding: .utf8)

        let (app, ws) = try await fixture.makeWorkspace(profiles: [])
        let changes = ws.changes
        await changes.activate(preferred: session.id)
        let entryA = try #require(changes.summary?.entries.first { $0.id == "A.md" })
        await changes.selectEntry("A.md")

        // Running 态拦截单文件与单 hunk 回滚。
        #expect(changes.sessionIsActive)
        #expect(!changes.canRevertSelectedEntry)
        #expect(!changes.canRevertHunks)
        #expect(await changes.rollbackSelectedEntry() == false)
        if let hunk = changes.detail?.hunks.first {
            #expect(await changes.rollbackHunk(hunk, index: 0) == false)
        }
        #expect(try String(contentsOf: fileA, encoding: .utf8) == "alpha changed\n")

        // 结束后冻结 [A.md] 快照，期间磁盘新增 B.md 并刷新 summary，回滚全部只恢复 A.md，绝不碰 B.md。
        try fixture.core.markAgentSession(id: session.id, state: "exited", exitCode: 0)
        await changes.activate(preferred: session.id)
        let frozenExpectations = [ChangesModel.expectation(entryA)]
        let frozenPaths = ChangesModel.affectedPaths(entryA)

        try "beta new\n".write(to: fileB, atomically: true, encoding: .utf8)
        await changes.refreshSummary()
        #expect(changes.summary?.entries.contains(where: { $0.id == "B.md" }) == true)

        let ok = await changes.rollbackAll(
            sessionID: session.id,
            expectations: frozenExpectations,
            affectedPaths: frozenPaths
        )
        #expect(ok)
        #expect(try String(contentsOf: fileA, encoding: .utf8) == "alpha original\n")
        #expect(FileManager.default.fileExists(atPath: fileB.path))
        #expect(try String(contentsOf: fileB, encoding: .utf8) == "beta new\n")

        await fixture.shutdown(app)
    }

    @Test func a5SettingsDeletesLastProtocolProfileAndPreservesInvalidEnvDrafts() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, _) = try await fixture.makeWorkspace(profiles: [])
        let settings = SettingsModel(application: app)
        await settings.load()

        let agy = settings.addCustomProfile(name: "Antigravity")
        settings.agentCommand = "agy"
        settings.updateAgentArgsFromText("acp --stdio")
        #expect(await settings.save())

        // 重新加载后删除最后一个协议配置档并保存：绝不触发 agent.guide_missing。
        let reloaded = SettingsModel(application: app)
        await reloaded.load()
        #expect(reloaded.agentProfiles.count == 1)
        reloaded.deleteSelectedProfile()
        #expect(reloaded.agentProfiles.isEmpty)
        let deletedSaved = await reloaded.save()
        #expect(deletedSaved, "Deleting last protocol profile failed: \(reloaded.statusMessage ?? "")")
        #expect(!reloaded.statusIsError)

        // 非法 Env 行：selectProfile 阻断切档并保留原文与错误。
        let pA = reloaded.addCustomProfile(name: "Profile A")
        reloaded.agentCommand = "agy"
        let pB = reloaded.addCustomProfile(name: "Profile B")
        reloaded.agentCommand = "codex"
        reloaded.selectProfile(pA.id)
        reloaded.agentEnvText = "INVALID_LINE_NO_EQUALS"
        reloaded.syncCurrentProfileFromFields()
        reloaded.selectProfile(pB.id)
        #expect(reloaded.selectedProfileID == pA.id)
        #expect(reloaded.agentEnvText == "INVALID_LINE_NO_EQUALS")
        #expect(reloaded.envValidationError != nil)

        // 新增配置档时亦保留旧档非法 Unset 草稿，保存被阻断，切回后原文仍在。
        reloaded.agentEnvText = ""
        reloaded.agentEnvUnsetText = "BAD=NAME"
        reloaded.syncCurrentProfileFromFields()
        _ = reloaded.addCustomProfile(name: "Profile C")
        #expect(await reloaded.save() == false)
        reloaded.selectProfile(pA.id)
        #expect(reloaded.agentEnvUnsetText == "BAD=NAME")
        #expect(reloaded.envValidationError != nil)

        _ = agy
        await fixture.shutdown(app)
    }
}
