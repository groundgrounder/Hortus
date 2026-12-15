import AppKit
import Darwin
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite("M27a macOS Agent Panel Core", .serialized) @MainActor
struct M27aAgentPanelTests {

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
                .appendingPathComponent("hortus-m27a-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            dataDir = directory.appendingPathComponent("data", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            try "# Welcome\n\nInitial note body.\n".write(
                to: vault.appendingPathComponent("note.md"),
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

        func makeExecutable(relativePath: String) throws -> URL {
            let url = directory.appendingPathComponent(relativePath, isDirectory: false)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try "#!/bin/sh\nexit 0\n".write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
            return url
        }

        func makeWorkspace(
            profiles: [StructuredAgentProfileInfo] = [],
            defaultProfile: String? = nil
        ) async throws -> (ApplicationWorkspace, Workspace) {
            let application = ApplicationWorkspace()
            application.core = core
            await application.bootstrapCoreIfNeeded(core: core)
            if !profiles.isEmpty {
                application.applyAgentProfiles(profiles, defaultProfile: defaultProfile ?? profiles.first?.id)
            }
            let context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            let workspace = application.initial.workspace
            await workspace.attach(context, state: nil)
            workspace.agentPanel.hortusCLIOverride = .forced(nil)
            workspace.agentPanel.loginPathOverride = ""
            return (application, workspace)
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

    private func structuredProfile(
        id: String,
        name: String,
        adapter: String,
        command: String,
        args: [String]
    ) -> StructuredAgentProfileInfo {
        StructuredAgentProfileInfo(
            id: id,
            name: name,
            command: command,
            args: args,
            adapter: adapter,
            homeMode: "native",
            env: [:],
            envUnset: [],
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil
        )
    }

    private func terminalProfile(
        id: String,
        name: String,
        command: String
    ) -> StructuredAgentProfileInfo {
        StructuredAgentProfileInfo(
            id: id,
            name: name,
            command: command,
            args: ["{guide}"],
            adapter: nil,
            homeMode: nil,
            env: [:],
            envUnset: [],
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil
        )
    }

    // MARK: - A3: StaticTool.agent docking, legacy layout mount, shortcut & smart routing

    @Test func staticToolAgentDockingLegacyMountShortcutAndSmartRouting() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let legacyBin = try fixture.makeExecutable(relativePath: "bin/legacy-agent")

        let acpProfile = structuredProfile(
            id: "acp-1",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let codexProfile = structuredProfile(
            id: "codex-1",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )

        let (application, workspace) = try await fixture.makeWorkspace(
            profiles: [acpProfile, codexProfile],
            defaultProfile: acpProfile.id
        )
        let layout = try #require(workspace.layout)

        // 默认停靠右侧栏，选中项仍为 `.outline`；支持移到左/底栏及序列化往返。
        #expect(layout.region(containing: .tool(.agent)) == .right)
        #expect(layout.availableGroups(in: .right).first?.selected == .tool(.outline))
        layout.moveToRegion(.tool(.agent), .left)
        #expect(layout.region(containing: .tool(.agent)) == .left)
        layout.moveToRegion(.tool(.agent), .bottom)
        #expect(layout.region(containing: .tool(.agent)) == .bottom)
        let encoded = try JSONEncoder().encode(layout.state)
        let roundTrip = Layout()
        roundTrip.restore(try JSONDecoder().decode(LayoutState.self, from: encoded))
        #expect(roundTrip.region(containing: .tool(.agent)) == .bottom)

        // 兼容加载 1.4.0 无 "agent" 旧布局，并通过 Show Agent (⌘⇧A) 挂载并展开右侧栏。
        let legacy140 = LayoutState(regions: [
            "left": .init(groups: [.init(id: UUID(), tabs: ["files", "search", "tags"], selected: "files")], visible: true, size: 260),
            "right": .init(groups: [.init(id: UUID(), tabs: ["outline", "backlinks", "changes"], selected: "outline")], visible: false, size: 250),
            "bottom": .init(groups: [.init(id: UUID(), tabs: ["terminal"], selected: "terminal")], visible: false, size: 230),
        ])
        layout.restore(legacy140)
        #expect(layout.locateTool(.tool(.agent)) == nil)
        #expect(!layout.isShown(.right))

        workspace.showAgentPanel()
        #expect(layout.region(containing: .tool(.agent)) == .right)
        #expect(layout.isShown(.right))
        #expect(layout.group(containing: .tool(.agent))?.selected == .tool(.agent))

        // 主菜单可用性：文件夹模式 canShowAgent == true，独立单文件轻量窗 canShowAgent == false。
        let folderAvailability = HortusCommandAvailability(application: application)
        #expect(folderAvailability.canShowAgent)

        let externalNote = fixture.directory.appendingPathComponent("outside/standalone.md")
        try FileManager.default.createDirectory(at: externalNote.deletingLastPathComponent(), withIntermediateDirectories: true)
        try "# Standalone\n".write(to: externalNote, atomically: true, encoding: .utf8)
        _ = await application.openExternalURLs([externalNote])
        let standalone = try #require(application.standaloneRecords.first)
        application.becameActiveStandalone(standalone)
        let standaloneAvailability = HortusCommandAvailability(application: application)
        #expect(standaloneAvailability.isStandalone)
        #expect(!standaloneAvailability.canShowAgent)
        await application.closeStandaloneAfterPromotion(standalone)
        application.becameActive(application.initial)

        // 结构化配置档智能路由：默认档与指定结构化档均直达原生 AgentPanel，不建 PTY，零错误弹窗。
        let beforeTabs = workspace.terminals.allTabs.count
        let routedDefault = workspace.addAgent(to: layout.defaultTerminalGroupID, launchMode: .defaultProfile)
        #expect(routedDefault == nil)
        #expect(workspace.terminals.allTabs.count == beforeTabs)
        #expect(workspace.agentPanel.selectedProfileID == acpProfile.id)
        #expect(workspace.error == nil)

        let routedCodex = workspace.addAgent(
            to: layout.defaultTerminalGroupID,
            launchMode: .profile(id: codexProfile.id, name: codexProfile.name)
        )
        #expect(routedCodex == nil)
        #expect(workspace.terminals.allTabs.count == beforeTabs)
        #expect(workspace.agentPanel.selectedProfileID == codexProfile.id)
        #expect(workspace.error == nil)

        // 终端兜底防回环：仅有结构化配置档时新建干净 Shell；存在旧终端档时启动该旧终端档。
        let fallbackShell = try #require(workspace.openAgentTerminalFallback())
        #expect(fallbackShell.kind == .shell)

        let legacy = terminalProfile(id: "legacy-term", name: "Legacy Terminal", command: legacyBin.path)
        application.applyAgentProfiles([acpProfile, legacy], defaultProfile: acpProfile.id)
        let fallbackLegacy = try #require(workspace.openAgentTerminalFallback())
        #expect(fallbackLegacy.kind == .agent)
        #expect(fallbackLegacy.agentLaunchMode == .profile(id: legacy.id, name: legacy.name))

        await fixture.shutdown(application)
    }

    // MARK: - A5: Snapshot hard gate, MCP existence guard & login PATH injection

    @Test func snapshotHardGateBlocksRuntimeSpawnOnFailureAndPreCancellation() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let acpProfile = structuredProfile(
            id: "acp-gate",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [acpProfile])
        let panel = workspace.agentPanel
        let factory = try MockFactory(scriptJSON: #"{"rules":[]}"#)
        panel.runtimeFactory = factory

        // 1) 快照抛出 I/O 失败 -> 必须硬阻断，spawnCount 严格为 0。
        panel.snapshotBeginOverride = { _, _ in
            throw CoreError.Failure(kind: "io.permission_denied")
        }
        panel.submitPrompt("hello")
        let failedSettled = await waitUntil { panel.phase == .failed }
        #expect(failedSettled)
        #expect(panel.errorMessage != nil)
        #expect(factory.makeCount == 0)
        #expect(factory.handle.mockSpawnCount() == 0)

        // 2) 快照返回 unusable 记录 -> 必须硬阻断，spawnCount 严格为 0。
        panel.snapshotBeginOverride = { vault, _ in
            AgentSessionInfo(
                id: "broken-snap",
                vault: vault,
                state: "failed",
                snapshotPath: "",
                createdAtMs: 0,
                startedAtMs: nil,
                endedAtMs: nil,
                entries: 0,
                bytes: 0,
                method: "copy",
                error: "history.snapshot_failed",
                usable: false,
                snapshotAtMs: 0,
                exitCode: nil
            )
        }
        panel.submitPrompt("retry")
        let unusableSettled = await waitUntil { panel.phase == .failed }
        #expect(unusableSettled)
        #expect(factory.makeCount == 0)
        #expect(factory.handle.mockSpawnCount() == 0)

        // 3) 快照被预取消 -> 平滑回落 idle 可重试，spawnCount 严格为 0。
        panel.snapshotBeginOverride = { _, cancellation in
            cancellation.cancel()
            throw CoreError.Failure(kind: "history.cancelled")
        }
        panel.submitPrompt("cancelled")
        let cancelledSettled = await waitUntil { panel.phase == .idle }
        #expect(cancelledSettled)
        #expect(factory.makeCount == 0)
        #expect(factory.handle.mockSpawnCount() == 0)

        await fixture.shutdown(application)
    }

    @Test func mcpExistenceGuardAndLoginPathInjectionRespectUserEnv() throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let fakeApp = fixture.directory.appendingPathComponent("FakeHortus.app", isDirectory: true)
        let missingLink = fixture.directory.appendingPathComponent("home/.local/bin/hortus")
        let emptyPathDir = fixture.directory.appendingPathComponent("empty-path", isDirectory: true)
        try FileManager.default.createDirectory(at: emptyPathDir, withIntermediateDirectories: true)

        // 全部路径缺失 -> 返回 nil，绝不挂载空壳 MCP。
        #expect(CLIHelper.resolveExistingHortusCLI(
            effectivePath: emptyPathDir.path,
            bundleURL: fakeApp,
            linkURL: missingLink
        ) == nil)

        // 悬空软链或不可执行文件均返回 nil。
        try FileManager.default.createDirectory(at: missingLink.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(
            atPath: missingLink.path,
            withDestinationPath: fixture.directory.appendingPathComponent("does-not-exist").path
        )
        #expect(CLIHelper.resolveExistingHortusCLI(
            effectivePath: emptyPathDir.path,
            bundleURL: fakeApp,
            linkURL: missingLink
        ) == nil)

        // 优先级：有效 link > bundle helper > PATH。
        let pathBin = try fixture.makeExecutable(relativePath: "path-dir/hortus")
        #expect(CLIHelper.resolveExistingHortusCLI(
            effectivePath: pathBin.deletingLastPathComponent().path,
            bundleURL: fakeApp,
            linkURL: missingLink
        ) == pathBin.standardizedFileURL.path)

        let bundledBin = try fixture.makeExecutable(relativePath: "FakeHortus.app/Contents/Helpers/hortus")
        #expect(CLIHelper.resolveExistingHortusCLI(
            effectivePath: pathBin.deletingLastPathComponent().path,
            bundleURL: fakeApp,
            linkURL: missingLink
        ) == bundledBin.standardizedFileURL.path)

        try FileManager.default.removeItem(at: missingLink)
        try FileManager.default.createSymbolicLink(atPath: missingLink.path, withDestinationPath: bundledBin.path)
        #expect(CLIHelper.resolveExistingHortusCLI(
            effectivePath: pathBin.deletingLastPathComponent().path,
            bundleURL: fakeApp,
            linkURL: missingLink
        ) == missingLink.standardizedFileURL.path)

        // buildSessionStartConfig: 无真实可执行文件时 mcp 为空，存在时挂绝对路径。
        var profile = structuredProfile(
            id: "acp-mcp",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let cfgWithoutCLI = try AgentProtocolBridge.buildSessionStartConfig(
            profile: profile,
            resolvedExecutable: nil,
            vaultRoot: fixture.vault.path,
            effectivePath: "/opt/homebrew/bin:/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive
        )
        #expect(cfgWithoutCLI.mcp.isEmpty)
        #expect(cfgWithoutCLI.envSet["PATH"] == "/opt/homebrew/bin:/usr/bin")

        let cfgWithCLI = try AgentProtocolBridge.buildSessionStartConfig(
            profile: profile,
            resolvedExecutable: nil,
            vaultRoot: fixture.vault.path,
            effectivePath: "/opt/homebrew/bin:/usr/bin",
            hortusCLIPath: bundledBin.path,
            permissionMode: .interactive
        )
        #expect(cfgWithCLI.mcp.count == 1)
        #expect(cfgWithCLI.mcp[0].name == "hortus")
        #expect(cfgWithCLI.mcp[0].command == bundledBin.path)
        #expect(cfgWithCLI.mcp[0].args == ["mcp", "--vault", fixture.vault.path])

        // 不覆盖用户显式配置的 PATH，也不违背 envUnset 中的 PATH。
        profile.env = ["PATH": "/custom/user/bin"]
        let cfgUserPath = try AgentProtocolBridge.buildSessionStartConfig(
            profile: profile,
            resolvedExecutable: nil,
            vaultRoot: fixture.vault.path,
            effectivePath: "/opt/homebrew/bin:/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive
        )
        #expect(cfgUserPath.envSet["PATH"] == "/custom/user/bin")

        profile.env = [:]
        profile.envUnset = ["PATH"]
        let cfgUnsetPath = try AgentProtocolBridge.buildSessionStartConfig(
            profile: profile,
            resolvedExecutable: nil,
            vaultRoot: fixture.vault.path,
            effectivePath: "/opt/homebrew/bin:/usr/bin",
            hortusCLIPath: nil,
            permissionMode: .interactive
        )
        #expect(cfgUnsetPath.envSet["PATH"] == nil)
        #expect(cfgUnsetPath.envUnset == ["PATH"])
    }

    // MARK: - A6: L27-equivalent ACP + Codex scripts, strict timeline, trace collapse, truthful meta & changes sync

    @Test func acpAndCodexL27ScriptsStrictTimelineTraceGroupingMetaAndChangesSync() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let acpProfile = structuredProfile(
            id: "acp-l27",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let codexProfile = structuredProfile(
            id: "codex-l27",
            name: "Codex",
            adapter: "codex",
            command: "codex",
            args: ["app-server", "--stdio"]
        )

        let (application, workspace) = try await fixture.makeWorkspace(
            profiles: [acpProfile, codexProfile],
            defaultProfile: acpProfile.id
        )
        let panel = workspace.agentPanel
        panel.toolRefreshThrottleInterval = .seconds(5)

        var changesRefreshCount = 0
        var cleanDocRefreshCount = 0
        panel.onChangesRefresh = { changesRefreshCount += 1 }
        panel.onCleanDocumentsRefresh = { cleanDocRefreshCount += 1 }

        // Part A: ACP 剧本 —— 同一固定 ItemId 前置文本 → 思考 → 2 项工具 → 最终回复（无 model/usage）。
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
                    "sessionCapabilities": { "resume": {} }
                  }
                }
              }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "sessionId": "acp-l27-1" }
              }
            },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-l27-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "Checking notes…" }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-l27-1",
                    "update": {
                      "sessionUpdate": "agent_thought_chunk",
                      "content": { "type": "text", "text": "Inspecting markdown structure." }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-l27-1",
                    "update": {
                      "sessionUpdate": "tool_call",
                      "toolCallId": "tool-read",
                      "title": "Read note.md",
                      "kind": "read",
                      "status": "in_progress"
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-l27-1",
                    "update": {
                      "sessionUpdate": "tool_call_update",
                      "toolCallId": "tool-read",
                      "status": "completed",
                      "content": [{ "type": "content", "content": { "type": "text", "text": "# Welcome" } }]
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-l27-1",
                    "update": {
                      "sessionUpdate": "tool_call",
                      "toolCallId": "tool-edit",
                      "title": "Update note.md",
                      "kind": "edit",
                      "status": "completed"
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-l27-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "Updated note.md cleanly." }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "id": "$id",
                  "result": { "stopReason": "end_turn" }
                }
              ]
            }
          ]
        }
        """#
        let acpFactory = try MockFactory(scriptJSON: acpScript)
        panel.runtimeFactory = acpFactory
        panel.submitPrompt("Inspect and update note.md")

        let acpFinished = await waitUntil {
            panel.phase == .ready && panel.timeline.count == 4
        }
        #expect(acpFinished)
        #expect(!panel.phase.showsStatusIndicator)

        // 历史会话绑定 adapter + external_session_id 并转 running，Workspace.currentAgentSessionID 命中本次会话。
        let localID = try #require(panel.currentSessionID)
        #expect(workspace.currentAgentSessionID == localID)
        let boundReady = await waitUntil {
            let list = (try? fixture.core.listAgentSessionsStructured(vault: fixture.vault.path)) ?? []
            return list.first(where: { $0.base.id == localID })?.externalSessionId == "acp-l27-1"
        }
        #expect(boundReady)
        let records = try fixture.core.listAgentSessionsStructured(vault: fixture.vault.path)
        let acpRecord = try #require(records.first { $0.base.id == localID })
        #expect(acpRecord.adapter == "acp")
        #expect(acpRecord.externalSessionId == "acp-l27-1")
        #expect(acpRecord.base.state == "running")

        // 严格时间线顺序：user -> preface assistant -> traceGroup (3 steps, collapsed) -> final assistant（绝不倒灌）。
        guard case let .user(u0) = panel.timeline[0],
              case let .assistant(preface) = panel.timeline[1],
              case let .traceGroup(group) = panel.timeline[2],
              case let .assistant(finalReply) = panel.timeline[3] else {
            Issue.record("Unexpected ACP timeline order: \(panel.timeline)")
            await fixture.shutdown(application)
            return
        }
        #expect(u0.text == "Inspect and update note.md")
        #expect(preface.text == "Checking notes…")
        #expect(group.steps.count == 3)
        #expect(group.isGrouped)
        #expect(group.finalized)
        #expect(!group.isExpanded)
        #expect(group.summaryText.contains("3"))
        #expect(finalReply.text == "Updated note.md cleanly.")
        // ACP 未返回 model / usage -> 页脚严格为空，绝不杜撰。
        #expect(finalReply.meta.isEmpty)

        // 点击展开过程组生效。
        panel.toggleTraceGroup(group.id)
        if case let .traceGroup(expandedGroup) = panel.timeline[2] {
            #expect(expandedGroup.isExpanded)
        } else {
            Issue.record("Expected traceGroup at index 2")
        }

        // 工具更新受节流控制，TurnFinished 强制刷新 Changes 与已开干净文档。
        #expect(changesRefreshCount >= 2)
        #expect(changesRefreshCount <= 4)
        #expect(cleanDocRefreshCount >= 1)

        // Part B: Codex 剧本 —— 验证真实 resolved_model 与 usage 页脚呈现与时间线顺序。
        await panel.stopAndReset()
        panel.selectProfile(codexProfile.id)
        let codexScript = #"""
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
                  "thread": { "id": "codex-l27-1" },
                  "model": "gpt-5.3-codex"
                }
              }
            },
            {
              "method": "turn/start",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "id": "$id",
                  "result": { "turn": { "id": "turn-1" } }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "item/reasoning/summaryTextDelta",
                  "params": { "threadId": "codex-l27-1", "turnId": "turn-1", "itemId": "r1", "delta": "Planning edit." }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "item/started",
                  "params": {
                    "threadId": "codex-l27-1",
                    "turnId": "turn-1",
                    "item": { "id": "cmd-1", "type": "commandExecution", "command": "ls", "status": "inProgress" }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "item/completed",
                  "params": {
                    "threadId": "codex-l27-1",
                    "turnId": "turn-1",
                    "item": { "id": "cmd-1", "type": "commandExecution", "command": "ls", "status": "completed" }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "item/agentMessage/delta",
                  "params": { "threadId": "codex-l27-1", "turnId": "turn-1", "itemId": "msg-1", "delta": "Codex reply complete." }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "thread/tokenUsage/updated",
                  "params": {
                    "threadId": "codex-l27-1",
                    "turnId": "turn-1",
                    "tokenUsage": {
                      "last": { "inputTokens": 120, "outputTokens": 45, "totalTokens": 165 }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "turn/completed",
                  "params": { "threadId": "codex-l27-1", "turn": { "id": "turn-1", "status": "completed" } }
                }
              ]
            }
          ]
        }
        """#
        let codexFactory = try MockFactory(scriptJSON: codexScript)
        panel.runtimeFactory = codexFactory
        panel.submitPrompt("Summarize vault")

        let codexFinished = await waitUntil {
            if panel.phase != .ready || panel.timeline.count != 3 { return false }
            if case let .assistant(seg) = panel.timeline[2] { return !seg.meta.isEmpty }
            return false
        }
        #expect(codexFinished)
        guard panel.timeline.count == 3,
              case .user = panel.timeline[0],
              case let .traceGroup(codexGroup) = panel.timeline[1],
              case let .assistant(codexReply) = panel.timeline[2] else {
            Issue.record("Unexpected Codex timeline: \(panel.timeline)")
            await fixture.shutdown(application)
            return
        }
        #expect(codexGroup.steps.count == 2)
        #expect(!codexGroup.isExpanded)
        #expect(codexReply.text == "Codex reply complete.")
        #expect(codexReply.meta.contains("gpt-5.3-codex"))
        #expect(codexReply.meta.contains("120"))
        #expect(codexReply.meta.contains("45"))

        await fixture.shutdown(application)
    }

    // MARK: - A7: Borderless 3-control approval, 2-option approval, AutoApprove zero residue, cancel+follow-up & resume

    @Test func approvalControlsAutoApproveCancelFollowUpAndHistoryResume() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let acpProfile = structuredProfile(
            id: "acp-a7",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let (application, workspace) = try await fixture.makeWorkspace(profiles: [acpProfile])
        let panel = workspace.agentPanel

        // 1) 2 选项审批仅暴露 2 枚控件（无 Always Allow）。
        let twoOptItem = AgentApprovalItem.make(
            approvalId: 1,
            turnId: 1,
            title: "rm temp.txt",
            options: [
                AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow once"),
                AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
            ]
        )
        #expect(twoOptItem.visibleControls.count == 2)
        #expect(twoOptItem.allowControl != nil)
        #expect(twoOptItem.denyControl != nil)
        #expect(twoOptItem.alwaysAllowControl == nil)

        // 2) 4 选项审批（含 RejectAlways）严格仅暴露 3 枚控件（左 ✓/× + 右 Always allow，绝无第 4 枚）。
        let approvalScript = #"""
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
                    "sessionCapabilities": { "resume": {} }
                  }
                }
              }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "sessionId": "acp-approval-1" }
              }
            },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "id": 91,
                  "method": "session/request_permission",
                  "params": {
                    "sessionId": "acp-approval-1",
                    "toolCall": { "toolCallId": "tc-1", "title": "Run git status" },
                    "options": [
                      { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                      { "optionId": "allow-always", "name": "Always allow", "kind": "allow_always" },
                      { "optionId": "reject-once", "name": "Reject once", "kind": "reject_once" },
                      { "optionId": "reject-always", "name": "Always reject", "kind": "reject_always" }
                    ]
                  }
                }
              ]
            },
            {
              "response_id": 91,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-approval-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "Command finished." }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "id": "$method_id:session/prompt",
                  "result": { "stopReason": "end_turn" }
                }
              ]
            }
          ]
        }
        """#
        let approvalFactory = try MockFactory(scriptJSON: approvalScript)
        panel.runtimeFactory = approvalFactory
        panel.setPermissionMode(.interactive)
        panel.submitPrompt("Check git status")

        let awaiting = await waitUntil { panel.phase == .awaitingApproval }
        #expect(awaiting)
        #expect(panel.phase.showsStatusIndicator)

        let approvalEntry = try #require(panel.timeline.compactMap { item -> AgentApprovalItem? in
            if case let .approval(a) = item { return a }
            return nil
        }.first)
        #expect(approvalEntry.visibleControls.count == 3)
        #expect(approvalEntry.visibleControls.map(\.role) == [.allow, .deny, .alwaysAllow])
        #expect(approvalEntry.actionsVisible)
        #expect(approvalEntry.showsPendingGuideLine)
        #expect(approvalEntry.statusText == nil)
        #expect(!approvalEntry.buttonsDisabled)

        // 点击允许后立即禁用防重入；收到 ApprovalResolved 后隐藏动作条并坍缩为单行终态。
        let allowControl = try #require(approvalEntry.allowControl)
        panel.decideApproval(approvalId: approvalEntry.approvalId, decision: allowControl.decision)
        if let immediate = panel.timeline.compactMap({ item -> AgentApprovalItem? in
            if case let .approval(a) = item, a.approvalId == approvalEntry.approvalId { return a }
            return nil
        }).first {
            #expect(immediate.buttonsDisabled)
            #expect(immediate.userInteracted)
        } else {
            Issue.record("Missing approval item after click")
        }

        let resolvedAndFinished = await waitUntil { panel.phase == .ready }
        #expect(resolvedAndFinished)
        let resolvedItem = try #require(panel.timeline.compactMap { item -> AgentApprovalItem? in
            if case let .approval(a) = item, a.approvalId == approvalEntry.approvalId { return a }
            return nil
        }.first)
        #expect(!resolvedItem.actionsVisible)
        #expect(!resolvedItem.showsPendingGuideLine)
        #expect(resolvedItem.disposition == "allowed")
        #expect(resolvedItem.statusText != nil)

        // 3) AutoApprove 自动放行零残留。
        await panel.stopAndReset()
        let autoFactory = try MockFactory(scriptJSON: approvalScript)
        panel.runtimeFactory = autoFactory
        panel.setPermissionMode(.autoApprove)
        panel.submitPrompt("Auto approve check")
        let autoDone = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Command finished." }
                return false
            }
        }
        #expect(autoDone)
        let visibleApprovals = panel.timeline.filter {
            if case .approval = $0 { return true }
            return false
        }
        #expect(visibleApprovals.isEmpty)

        // 4) 运行中停止触发 cancel_turn -> cancelled -> 续问完成。
        await panel.stopAndReset()
        let cancelScript = #"""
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
                    "sessionCapabilities": { "resume": {} }
                  }
                }
              }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "sessionId": "acp-cancel-1" }
              }
            },
            {
              "method": "session/prompt",
              "contains": "Slow task",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-cancel-1",
                    "update": {
                      "sessionUpdate": "agent_thought_chunk",
                      "content": { "type": "text", "text": "Working slowly…" }
                    }
                  }
                }
              ]
            },
            {
              "method": "session/cancel",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "id": "$method_id:session/prompt",
                  "result": { "stopReason": "cancelled" }
                }
              ]
            },
            {
              "method": "session/prompt",
              "contains": "Continue",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-cancel-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "Follow-up completed." }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "id": "$id",
                  "result": { "stopReason": "end_turn" }
                }
              ]
            }
          ]
        }
        """#
        let cancelFactory = try MockFactory(scriptJSON: cancelScript)
        panel.runtimeFactory = cancelFactory
        panel.setPermissionMode(.interactive)
        panel.submitPrompt("Slow task")
        let runningFirst = await waitUntil {
            panel.phase == .running && panel.activeTurnID != nil && panel.timeline.count >= 2
        }
        #expect(runningFirst)

        panel.cancelActiveTurn()
        let cancelledBackToReady = await waitUntil { panel.phase == .ready && panel.activeTurnID == nil }
        #expect(cancelledBackToReady)
        #expect(cancelFactory.handle.mockOutboundLines().contains { $0.contains("\"session/cancel\"") })

        panel.submitPrompt("Continue")
        let followUpDone = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Follow-up completed." }
                return false
            }
        }
        #expect(followUpDone)

        // 5) 历史恢复先过新快照闸门，再经 resume_session 传原 external_session_id。
        let boundForResume = await waitUntil {
            let list = (try? fixture.core.listAgentSessionsStructured(vault: fixture.vault.path)) ?? []
            return list.contains { $0.externalSessionId == "acp-cancel-1" }
        }
        #expect(boundForResume)
        await panel.loadRecoverableSessions()
        let recordToResume = try #require(panel.recoverableSessions.first { $0.externalSessionId == "acp-cancel-1" })
        let sessionsBeforeResume = try fixture.core.listAgentSessionsStructured(vault: fixture.vault.path).count

        let resumeScript = #"""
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
                    "sessionCapabilities": { "resume": {} }
                  }
                }
              }
            },
            {
              "method": "session/load",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "sessionId": "$param_session_id" }
              }
            },
            {
              "method": "session/resume",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "sessionId": "$param_session_id" }
              }
            }
          ]
        }
        """#
        let resumeFactory = try MockFactory(scriptJSON: resumeScript)
        panel.runtimeFactory = resumeFactory
        panel.resumeSession(recordToResume)

        let resumedReady = await waitUntil {
            panel.phase == .ready && panel.currentExternalSessionID == "acp-cancel-1"
        }
        #expect(resumedReady)
        let sessionsAfterResume = try fixture.core.listAgentSessionsStructured(vault: fixture.vault.path).count
        #expect(sessionsAfterResume == sessionsBeforeResume + 1)
        #expect(panel.currentSessionID != recordToResume.base.id)
        #expect(resumeFactory.handle.mockOutboundLines().contains {
            ($0.contains("\"session/load\"") || $0.contains("\"session/resume\"")) && $0.contains("acp-cancel-1")
        })

        await fixture.shutdown(application)
    }

    // MARK: - A8: Vault switch, releaseDocuments, TerminationGate shutdown & zero retain cycle

    @Test func teardownOnReleaseDocumentsTerminationGateShutdownAndZeroRetainCycle() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }

        let acpProfile = structuredProfile(
            id: "acp-a8",
            name: "Antigravity CLI",
            adapter: "acp",
            command: "agy",
            args: ["acp", "--stdio"]
        )
        let readyScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "protocolVersion": 1, "agentCapabilities": {} }
              }
            },
            {
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": { "sessionId": "acp-teardown-1" }
              }
            },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-teardown-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "Alive." }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "id": "$id",
                  "result": { "stopReason": "end_turn" }
                }
              ]
            }
          ]
        }
        """#

        let (application, workspace) = try await fixture.makeWorkspace(profiles: [acpProfile])
        let panel = workspace.agentPanel

        // 1) releaseDocuments() 回收活跃会话并清空时间线。
        let factory1 = try MockFactory(scriptJSON: readyScript)
        panel.runtimeFactory = factory1
        panel.submitPrompt("Stay alive")
        #expect(await waitUntil { panel.phase == .ready && !panel.timeline.isEmpty })
        await workspace.releaseDocuments()
        #expect(factory1.handle.mockShutdownCount() >= 1)
        #expect(panel.phase == .idle)
        #expect(panel.timeline.isEmpty)
        #expect(panel.currentSessionID == nil)

        // 2) TerminationGate 路径：beginShutdownCleanup 不依赖 MainActor Task（直接阻塞等待 DispatchSemaphore 验证不会死锁）。
        let context2 = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        application.contexts[context2.root] = context2
        await workspace.attach(context2, state: nil)
        let factory2 = try MockFactory(scriptJSON: readyScript)
        panel.runtimeFactory = factory2
        panel.submitPrompt("Before quit")
        #expect(await waitUntil { panel.phase == .ready })

        let waitResult = Self.runShutdownBlockingMainThread(workspace)
        #expect(waitResult == .success)
        #expect(factory2.handle.mockShutdownCount() >= 1)

        // 2b) 切库（attach 新目录）时自动回收旧库活跃会话并清空面板状态。
        let vault2Dir = fixture.directory.appendingPathComponent("vault-2", isDirectory: true)
        try FileManager.default.createDirectory(at: vault2Dir, withIntermediateDirectories: true)
        try "# Second Vault\n".write(
            to: vault2Dir.appendingPathComponent("second.md"),
            atomically: true,
            encoding: .utf8
        )
        let contextSwitch1 = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
        application.contexts[contextSwitch1.root] = contextSwitch1
        await workspace.attach(contextSwitch1, state: nil)
        let factorySwitch = try MockFactory(scriptJSON: readyScript)
        panel.runtimeFactory = factorySwitch
        panel.submitPrompt("Before vault switch")
        #expect(await waitUntil { panel.phase == .ready })

        let contextSwitch2 = VaultContext(handle: try fixture.core.openVault(path: vault2Dir.path))
        application.contexts[contextSwitch2.root] = contextSwitch2
        await workspace.attach(contextSwitch2, state: nil)
        #expect(factorySwitch.handle.mockShutdownCount() >= 1)
        #expect(panel.phase == .idle)
        #expect(panel.timeline.isEmpty)

        // 2c) 快照在途时触发 beginShutdownCleanup：立即取消快照令牌且退出不挂起、不触发 spawn。
        let factoryInflight = try MockFactory(scriptJSON: readyScript)
        panel.runtimeFactory = factoryInflight
        final class SnapshotGate: @unchecked Sendable {
            private let lock = NSLock()
            private var _entered = false
            let release = DispatchSemaphore(value: 0)
            var entered: Bool {
                lock.lock(); defer { lock.unlock() }
                return _entered
            }
            func markEntered() {
                lock.lock(); _entered = true; lock.unlock()
            }
        }
        let gate = SnapshotGate()
        panel.snapshotBeginOverride = { _, _ in
            gate.markEntered()
            _ = gate.release.wait(timeout: .now() + .seconds(2))
            throw CoreError.Failure(kind: "history.cancelled")
        }
        panel.submitPrompt("Quit during snapshot")
        let started = await waitUntil { gate.entered && panel.phase == .snapshotting }
        #expect(started)
        let inflightShutdown = Self.runShutdownBlockingMainThread(workspace)
        gate.release.signal()
        #expect(inflightShutdown == .success)
        #expect(factoryInflight.makeCount == 0)
        #expect(factoryInflight.handle.mockSpawnCount() == 0)
        panel.snapshotBeginOverride = nil

        // 3) 零循环引用验证：独立 AgentPanelModel 在 stopAndReset 后释放。
        weak var weakModel: AgentPanelModel?
        do {
            let localWorkspace = Workspace()
            let localApp = ApplicationWorkspace()
            localApp.core = fixture.core
            await localApp.bootstrapCoreIfNeeded(core: fixture.core)
            localApp.applyAgentProfiles([acpProfile], defaultProfile: acpProfile.id)
            localWorkspace.configure(application: localApp, core: fixture.core, layout: Layout())
            let localContext = VaultContext(handle: try fixture.core.openVault(path: fixture.vault.path))
            await localWorkspace.attach(localContext, state: nil)
            localWorkspace.agentPanel.hortusCLIOverride = .forced(nil)
            localWorkspace.agentPanel.loginPathOverride = ""
            let factory3 = try MockFactory(scriptJSON: readyScript)
            localWorkspace.agentPanel.runtimeFactory = factory3
            weakModel = localWorkspace.agentPanel
            localWorkspace.agentPanel.submitPrompt("Check deinit")
            #expect(await waitUntil { localWorkspace.agentPanel.phase == .ready })
            await localWorkspace.releaseDocuments()
            await localContext.close()
        }
        #expect(weakModel == nil)

        await fixture.shutdown(application)
    }

    @Test func frozenPrepareInlineMarkdownWorksInMemoryFromSwiftWithAndWithoutVault() throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let vaultHandle = try fixture.core.openVault(path: fixture.vault.path)
        let markdown = """
        # Reply

        See [[note]] and #topic.

        $$E = mc^2$$

        ```mermaid
        flowchart LR
          A --> B
        ```

        | Col | Val |
        | --- | --- |
        | a | 1 |
        """

        let withVault = try prepareInlineMarkdown(markdown: markdown, vault: vaultHandle, width: 600, size: 15)
        #expect(!withVault.blocks.isEmpty)
        #expect(!withVault.math.isEmpty)
        #expect(!withVault.diagrams.isEmpty)
        #expect(withVault.links.contains { $0.target == "note" })
        #expect(withVault.tags.contains { $0.tag == "topic" })

        let withoutVault = try prepareInlineMarkdown(markdown: markdown, vault: nil, width: 600, size: 15)
        #expect(!withoutVault.blocks.isEmpty)
        #expect(!withoutVault.math.isEmpty)
        #expect(!withoutVault.diagrams.isEmpty)

        // 确认纯内存准备绝不向笔记库写盘。
        let vaultFiles = try FileManager.default.contentsOfDirectory(atPath: fixture.vault.path)
        #expect(vaultFiles == ["note.md"])
        vaultHandle.close()
    }

    /// 同步阻塞主线程等待退出清理完成：若 `stopForShutdown` 依赖 `MainActor Task` 则会超时死锁。
    private static func runShutdownBlockingMainThread(_ workspace: Workspace) -> DispatchTimeoutResult {
        let sem = DispatchSemaphore(value: 0)
        workspace.beginShutdownCleanup {
            sem.signal()
        }
        return sem.wait(timeout: .now() + .seconds(5))
    }
}
