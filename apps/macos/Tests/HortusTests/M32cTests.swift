import AppKit
import Darwin
import Foundation
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite("M32c Sidebar Capsule, Resize Handle & Agent Persistence", .serialized) @MainActor
struct M32cTests {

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

    @MainActor
    private final class AgentFixture {
        let directory: URL
        let vault: URL
        let dataDir: URL
        let core: WorkspaceCore
        let suiteName: String
        let userDefaults: UserDefaults
        private let previousDataDir: String?

        init() throws {
            _ = NSApplication.shared
            suiteName = "app.hortus.tests.m32c.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: suiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: suiteName)
            userDefaults = defaults

            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m32c-agent-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            dataDir = directory.appendingPathComponent("data", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            try "# Demo\n\nPublic sample.\n".write(
                to: vault.appendingPathComponent("Demo.md"),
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

    private func walkAll(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap { walkAll($0) }
    }

    private func measureCapsule(
        in scrollView: FileTreeScrollView,
        rowView: FileTreeRowView
    ) -> (
        scrollWidth: CGFloat,
        contentInsets: NSEdgeInsets,
        clipOriginX: CGFloat,
        outlineWidth: CGFloat,
        columnWidth: CGFloat,
        rowWidth: CGFloat,
        capsuleMinX: CGFloat,
        capsuleMaxX: CGFloat,
        leftGap: CGFloat,
        rightGap: CGFloat
    ) {
        let outline = scrollView.documentView as? DrawingOutlineView
        let columnWidth = outline?.outlineTableColumn?.width ?? -1
        let outlineWidth = outline?.frame.width ?? -1
        let capsuleInRow = rowView.bounds.insetBy(dx: 2, dy: 0.5)
        let capsuleInScroll = rowView.convert(capsuleInRow, to: scrollView)
        let leftGap = capsuleInScroll.minX
        let rightGap = scrollView.bounds.width - capsuleInScroll.maxX
        return (
            scrollWidth: scrollView.bounds.width,
            contentInsets: scrollView.contentInsets,
            clipOriginX: scrollView.contentView.bounds.origin.x,
            outlineWidth: outlineWidth,
            columnWidth: columnWidth,
            rowWidth: rowView.frame.width,
            capsuleMinX: capsuleInScroll.minX,
            capsuleMaxX: capsuleInScroll.maxX,
            leftGap: leftGap,
            rightGap: rightGap
        )
    }

    private static let agyFullScript = #"""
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
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": {
              "sessionId": "agy-sess-1",
              "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                  { "modelId": "gemini-4-neon-high", "name": "Gemini Neon (High)" },
                  { "modelId": "gemini-helium-high", "name": "Gemini Helium (High)" }
                ]
              },
              "configOptions": [
                {
                  "id": "model",
                  "category": "model",
                  "currentValue": "gemini-4-neon",
                  "options": [
                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                    { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "high",
                  "options": [
                    { "value": "low", "name": "Low" },
                    { "value": "high", "name": "High" },
                    { "value": "xhigh", "name": "Extra" }
                  ]
                },
                {
                  "id": "mode",
                  "category": "mode",
                  "currentValue": "default",
                  "options": [
                    { "value": "default", "name": "Default" },
                    { "value": "auto", "name": "Auto" }
                  ]
                }
              ]
            }
          }
        },
        {
          "method": "session/load",
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": {
              "sessionId": "agy-sess-1",
              "configOptions": [
                {
                  "id": "model",
                  "category": "model",
                  "currentValue": "gemini-helium",
                  "options": [
                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                    { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "xhigh",
                  "options": [
                    { "value": "low", "name": "Low" },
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
                    { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "high",
                  "options": [
                    { "value": "low", "name": "Low" },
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
          "contains": "gemini-4-carbon",
          "reply": {
            "jsonrpc": "2.0",
            "id": "$id",
            "result": {
              "configOptions": [
                {
                  "id": "model",
                  "category": "model",
                  "currentValue": "gemini-4-carbon",
                  "options": [
                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                    { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "high",
                  "options": [
                    { "value": "low", "name": "Low" },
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
                    { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                    { "value": "gemini-helium", "name": "Gemini Helium" }
                  ]
                },
                {
                  "id": "thought_level",
                  "category": "thought_level",
                  "currentValue": "xhigh",
                  "options": [
                    { "value": "low", "name": "Low" },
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
          "contains": "trigger-eof",
          "frames": [
            { "eof": true }
          ]
        },
        {
          "method": "session/prompt",
          "contains": "resolved-turn-model",
          "frames": [
            {
              "jsonrpc": "2.0",
              "method": "session/update",
              "params": {
                "sessionId": "agy-sess-1",
                "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Reply." } }
              }
            },
            {
              "jsonrpc": "2.0",
              "id": "$id",
              "result": { "stopReason": "end_turn", "modelId": "gemini-helium-2026" }
            }
          ]
        },
        {
          "method": "session/prompt",
          "frames": [
            {
              "jsonrpc": "2.0",
              "method": "session/update",
              "params": {
                "sessionId": "agy-sess-1",
                "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "OK." } }
              }
            },
            {
              "jsonrpc": "2.0",
              "id": "$id",
              "result": { "stopReason": "end_turn" }
            }
          ]
        },
        {
          "method": "session/close",
          "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} }
        }
      ]
    }
    """#

    // MARK: - A1: 左侧栏文件胶囊首帧、切库、收放与调宽左右对称留白

    @Test func a1FileTreeCapsuleSymmetryAcrossColdOpenFolderSwitchToggleAndResize() async throws {
        _ = NSApplication.shared
        let suiteName = "app.hortus.tests.m32c.a1.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let temp = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m32c-a1-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: temp) }
        let configDir = temp.appendingPathComponent("config", isDirectory: true)
        let cacheDir = temp.appendingPathComponent("cache", isDirectory: true)
        let vaultA = temp.appendingPathComponent("vault-alpha", isDirectory: true)
        let vaultB = temp.appendingPathComponent("vault-beta", isDirectory: true)
        let nestedDir = vaultA.appendingPathComponent("nested-guides/deep", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: nestedDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultB, withIntermediateDirectories: true)

        let longBilingual = "中文与English超长笔记标题-Verification-For-Sidebar-Capsule-Clipping-2026.md"
        let nestedLong = "deep-nested-中文与English超长文件名-Should-Not-Widen-Outline-View.md"
        let nestedRel = "nested-guides/deep/\(nestedLong)"
        try "# Agents\n\nBody.\n".write(to: vaultA.appendingPathComponent("AGENTS.md"), atomically: true, encoding: .utf8)
        try "# Long\n\nBody.\n".write(to: vaultA.appendingPathComponent(longBilingual), atomically: true, encoding: .utf8)
        try "# Nested\n\nBody.\n".write(to: nestedDir.appendingPathComponent(nestedLong), atomically: true, encoding: .utf8)
        try "# Beta Note\n\nBody.\n".write(to: vaultB.appendingPathComponent("BetaNote-超长标题测试-SecondVault.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace(userDefaults: defaults)
        application.core = core
        let record = application.initial
        application.configure(record)
        let workspace = record.workspace
        let layout = record.layout
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 260
        layout.size[.right] = 250

        let contextA = VaultContext(handle: try core.openVault(path: vaultA.path))
        application.contexts[contextA.root] = contextA
        await workspace.attach(contextA, state: nil)
        // 冷开即定位至两层嵌套超长文件名，模拟冷启动还原深层标签展开目录
        workspace.openNote(nestedRel)
        for _ in 0..<200 where workspace.entries.isEmpty || workspace.tabs.contains(where: \.loading) {
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.selected = nestedRel

        let window = try #require(application.vaultController(for: record).window)
        window.setFrame(NSRect(x: 60, y: 60, width: 1280, height: 800), display: true)
        TestWindowSupport.present(window)
        defer { window.close() }

        func settle(_ ms: Int = 220) async throws {
            window.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.layoutIfNeeded()
        }

        func verifyCurrentFileTree(label: String) throws {
            let contentRoot = try #require(window.contentView)
            let views = walkAll(contentRoot)
            let scrollView = try #require(views.compactMap { $0 as? FileTreeScrollView }.first, "\(label): missing FileTreeScrollView")
            let outline = try #require(scrollView.documentView as? DrawingOutlineView, "\(label): missing DrawingOutlineView")
            #expect(!outline.autoresizesOutlineColumn, "\(label): autoresizesOutlineColumn must stay disabled")
            #expect(outline.numberOfRows > 0, "\(label): outline has 0 rows")
            let selectedRow = outline.selectedRow
            #expect(selectedRow >= 0, "\(label): expected selected row")
            let selectedRowView = try #require(
                outline.rowView(atRow: selectedRow, makeIfNecessary: true) as? FileTreeRowView,
                "\(label): missing selected FileTreeRowView"
            )
            let metrics = measureCapsule(in: scrollView, rowView: selectedRowView)
            print("M32c A1 [\(label)] scrollW=\(metrics.scrollWidth) insets=(\(metrics.contentInsets.left),\(metrics.contentInsets.right)) clipX=\(metrics.clipOriginX) outlineW=\(metrics.outlineWidth) colW=\(metrics.columnWidth) rowW=\(metrics.rowWidth) capsule=[\(metrics.capsuleMinX)..\(metrics.capsuleMaxX)] leftGap=\(metrics.leftGap) rightGap=\(metrics.rightGap)")

            #expect(metrics.leftGap >= 6.0, "\(label): leftGap=\(metrics.leftGap) < 6 pt")
            #expect(metrics.rightGap >= 6.0, "\(label): rightGap=\(metrics.rightGap) < 6 pt (clipped!)")
            #expect(abs(metrics.leftGap - metrics.rightGap) <= 1.5, "\(label): asymmetric gaps left=\(metrics.leftGap) right=\(metrics.rightGap)")
            #expect(metrics.capsuleMaxX <= metrics.scrollWidth - 6.0 + 0.01, "\(label): capsule overflows right edge")
            #expect(abs(metrics.clipOriginX - (-metrics.contentInsets.left)) <= 0.5, "\(label): unexpected horizontal scroll drift \(metrics.clipOriginX)")

            let hoverRow = outline.numberOfRows > 1 ? (selectedRow == 0 ? 1 : 0) : selectedRow
            let hoverRowView = try #require(
                outline.rowView(atRow: hoverRow, makeIfNecessary: true) as? FileTreeRowView,
                "\(label): missing hover FileTreeRowView"
            )
            hoverRowView.isHovered = true
            defer { hoverRowView.isHovered = false }
            let hoverMetrics = measureCapsule(in: scrollView, rowView: hoverRowView)
            #expect(hoverMetrics.leftGap >= 6.0, "\(label) hover: leftGap=\(hoverMetrics.leftGap)")
            #expect(hoverMetrics.rightGap >= 6.0, "\(label) hover: rightGap=\(hoverMetrics.rightGap)")
            #expect(abs(hoverMetrics.leftGap - hoverMetrics.rightGap) <= 1.5, "\(label) hover: asymmetric left=\(hoverMetrics.leftGap) right=\(hoverMetrics.rightGap)")
        }

        // 场景 1：冷开首帧（0 拖拽调宽，已展开 2 层嵌套超长文件名）
        try await settle(300)
        try verifyCurrentFileTree(label: "cold-open-nested-long-260")

        // 选中顶层 AGENTS.md 同样保持对称无裁切
        workspace.openNote("AGENTS.md")
        for _ in 0..<200 where workspace.tabs.contains(where: \.loading) {
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.selected = "AGENTS.md"
        try await settle(150)
        try verifyCurrentFileTree(label: "cold-open-root-agents")

        // 场景 2：动态调宽（窄 200 -> 宽 340 -> 默认 260）
        for width: CGFloat in [200, 340, 260] {
            layout.size[.left] = width
            try await settle(180)
            try verifyCurrentFileTree(label: "resized-\(Int(width))")
        }

        // 场景 3：收起再展开左侧栏
        layout.visible[.left] = false
        try await settle(180)
        layout.visible[.left] = true
        try await settle(250)
        try verifyCurrentFileTree(label: "reopened-left-sidebar")

        // 场景 4：切换文件夹（切至第二演示库）
        let contextB = VaultContext(handle: try core.openVault(path: vaultB.path))
        application.contexts[contextB.root] = contextB
        await workspace.attach(contextB, state: nil)
        for _ in 0..<200 where workspace.entries.isEmpty {
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.openNote("BetaNote-超长标题测试-SecondVault.md")
        for _ in 0..<200 where workspace.tabs.contains(where: \.loading) {
            try await Task.sleep(for: .milliseconds(10))
        }
        workspace.selected = "BetaNote-超长标题测试-SecondVault.md"
        try await settle(250)
        try verifyCurrentFileTree(label: "switched-folder")

        await workspace.releaseDocuments()
        await contextA.close()
        await contextB.close()
    }

    // MARK: - A2: 移除侧边栏调宽蓝线/橙线提示 + 保留自动收回

    @Test func a2NativeSplitSeparatorsKeepCollapsePolicyWithoutDecorativeLines() throws {
        let layout = Layout()
        let sourcesDir = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus", isDirectory: true)

        let standaloneSplitSource = try String(contentsOf: sourcesDir.appendingPathComponent("StandaloneWindowController.swift"), encoding: .utf8)
        #expect(standaloneSplitSource.contains("HortusSplitView"))
        #expect(standaloneSplitSource.contains("SidebarResizePolicy.collapseThreshold"))
        #expect(standaloneSplitSource.contains("onDividerDragStateChanged"))
        #expect(!standaloneSplitSource.contains("Color.accentColor"))
        #expect(!standaloneSplitSource.contains("Color.orange"))
        let shellSource = try String(contentsOf: sourcesDir.appendingPathComponent("VaultSplitViewController.swift"), encoding: .utf8)
        #expect(shellSource.contains("HortusSplitView"))
        #expect(shellSource.contains("onDividerDragStateChanged"))

        let step = SidebarResizePolicy.apply(to: layout, region: .left, startWidth: 280, signedDelta: -170)
        #expect(step == .collapse(restoredWidth: 280))
        #expect(layout.visible[.left] == false)
        #expect(layout.size[.left] == 280)
    }

    // MARK: - A5: ACP 持久记忆、新会话/重连/切档/早发、过时 turnModel 清理与零标准偏好污染

    @Test func a5AcpModelAndThoughtLevelPersistenceAcrossRelaunchNewSessionRetryProfileSwitchAndEarlySend() async throws {
        let standardBefore = UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey)
        defer {
            let standardAfter = UserDefaults.standard.data(forKey: AgentPanelModel.profileControlsDefaultsKey)
            #expect(standardAfter == standardBefore, "UserDefaults.standard must never be mutated by tests")
        }

        let fixture = try AgentFixture()
        defer { fixture.cleanup() }

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let codex = profile(id: "codex", name: "Codex", adapter: "codex", command: "codex", args: ["app-server", "--stdio"])

        // 1) 首次预连接返回默认 gemini-4-neon + high：引擎默认值绝不写入持久化偏好
        let (app1, ws1) = try await fixture.makeWorkspace(profiles: [agy, codex], defaultProfile: "agy")
        let panel1 = ws1.agentPanel
        let factory1 = try MockFactory(scriptJSON: Self.agyFullScript)
        panel1.autoPreConnectEnabled = false
        panel1.runtimeFactory = factory1
        panel1.setPanelVisible(true)
        #expect(panel1.phase == .idle && !panel1.hasActiveSessionHandle)
        panel1.submitPrompt("init-agy-1")

        let connected1 = await waitUntil {
            panel1.phase == .ready && panel1.sessionControls.currentModelId == "gemini-4-neon"
        }
        #expect(connected1)
        #expect(panel1.persistedControls(for: "agy") == nil, "Engine handshake default must NOT be persisted")
        #expect(fixture.userDefaults.data(forKey: AgentPanelModel.profileControlsDefaultsKey) == nil)

        // 用户主动切换模型至 Gemini Helium、思考强度至 Extra (xhigh) -> 确认后持久化
        panel1.selectModel("gemini-helium")
        #expect(await waitUntil { !panel1.switchingModel && panel1.sessionControls.currentModelId == "gemini-helium" })
        panel1.selectThoughtLevel("xhigh")
        #expect(await waitUntil { !panel1.switchingThoughtLevel && panel1.sessionControls.currentThoughtLevelId == "xhigh" })

        let saved = try #require(panel1.persistedControls(for: "agy"))
        #expect(saved.modelId == "gemini-helium")
        #expect(saved.thoughtLevelId == "xhigh")
        #expect(saved.displayName == "Gemini Helium")

        // 切档至 codex 再切回 agy -> 自动恢复 agy 记忆的 Helium + xhigh
        let codexSimpleScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} } },
            { "method": "thread/start", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "thread": { "id": "c-1" }, "model": "gpt-5.3-codex", "reasoningEffort": "high" } } },
            { "method": "turn/start", "frames": [
              { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "t-c1" } } },
              { "jsonrpc": "2.0", "method": "turn/completed", "params": { "threadId": "c-1", "turn": { "id": "t-c1", "status": "completed" } } }
            ] }
          ]
        }
        """#
        panel1.runtimeFactory = try MockFactory(scriptJSON: codexSimpleScript)
        panel1.newSession()
        #expect(await waitUntil { panel1.phase == .idle && !panel1.hasActiveSessionHandle })
        panel1.selectProfile("codex")
        panel1.submitPrompt("init-codex-1")
        #expect(await waitUntil { panel1.phase == .ready && panel1.currentExternalSessionID == "c-1" })

        let agyReturnFactory = try MockFactory(scriptJSON: Self.agyFullScript)
        panel1.runtimeFactory = agyReturnFactory
        panel1.newSession()
        #expect(await waitUntil { panel1.phase == .idle && !panel1.hasActiveSessionHandle })
        panel1.selectProfile("agy")
        panel1.submitPrompt("init-agy-return")
        let returnedAgy = await waitUntil {
            panel1.phase == .ready
                && panel1.currentExternalSessionID == "agy-sess-1"
                && panel1.sessionControls.currentModelId == "gemini-helium"
                && panel1.sessionControls.currentThoughtLevelId == "xhigh"
        }
        #expect(returnedAgy)

        // 过时 turnModel 在切换模型时同步清空
        panel1.submitPrompt("resolved-turn-model")
        #expect(await waitUntil { panel1.phase == .ready && panel1.turnModel == "gemini-helium-2026" })
        panel1.selectModel("gemini-4-carbon")
        #expect(await waitUntil { !panel1.switchingModel && panel1.sessionControls.currentModelId == "gemini-4-carbon" })
        #expect(panel1.turnModel == nil, "Changing currentModelId must clear stale turnModel")
        #expect(!panel1.statusTooltip.contains("gemini-helium-2026"))

        // 恢复保存为 gemini-helium + xhigh 供重建测试使用
        panel1.selectModel("gemini-helium")
        #expect(await waitUntil { !panel1.switchingModel && panel1.sessionControls.currentModelId == "gemini-helium" })
        panel1.selectThoughtLevel("xhigh")
        #expect(await waitUntil { !panel1.switchingThoughtLevel && panel1.sessionControls.currentThoughtLevelId == "xhigh" })

        await fixture.shutdown(app1)

        // 2) 重建全新 ApplicationWorkspace / AgentPanelModel（共享同一隔离 UserDefaults）
        let (app2, ws2) = try await fixture.makeWorkspace(profiles: [agy, codex], defaultProfile: "agy")
        let panel2 = ws2.agentPanel
        // 空闲/连接前即展示持久化记忆名，绝不闪回 Default
        #expect(panel2.phase == .idle)
        #expect(panel2.currentModelDisplayName == "Gemini Helium")

        let relaunchFactory = try MockFactory(scriptJSON: Self.agyFullScript)
        panel2.autoPreConnectEnabled = false
        panel2.runtimeFactory = relaunchFactory
        panel2.setPanelVisible(true)
        #expect(panel2.phase == .idle && !panel2.hasActiveSessionHandle)
        panel2.submitPrompt("relaunch-init")
        let relaunched = await waitUntil {
            panel2.phase == .ready
                && panel2.sessionControls.currentModelId == "gemini-helium"
                && panel2.sessionControls.currentThoughtLevelId == "xhigh"
        }
        #expect(relaunched)
        #expect(panel2.errorMessage == nil)

        // 3) 新建对话 (newSession) 回到空闲且保持记忆展示；首条消息拍快照启动后自动恢复 Helium + xhigh
        let spawnsBeforeNew = relaunchFactory.handle.mockSpawnCount()
        panel2.newSession()
        #expect(await waitUntil { panel2.phase == .idle && !panel2.hasActiveSessionHandle })
        #expect(panel2.currentModelDisplayName == "Gemini Helium")
        panel2.submitPrompt("new-session-init")
        let afterNew = await waitUntil {
            relaunchFactory.handle.mockSpawnCount() > spawnsBeforeNew
                && panel2.phase == .ready
                && panel2.sessionControls.currentModelId == "gemini-helium"
                && panel2.sessionControls.currentThoughtLevelId == "xhigh"
        }
        #expect(afterNew)

        // 4) 意外退出后 retryConnection 必须原位恢复（session/load、快照增量严格为 0）并保持 Helium + xhigh
        panel2.submitPrompt("trigger-eof")
        #expect(await waitUntil { panel2.phase == .exited })
        let snapsBeforeRetry = fixture.snapshotDirectoryCount()
        let sessionNewBeforeRetry = relaunchFactory.handle.mockOutboundLines().filter { $0.contains("\"session/new\"") }.count
        panel2.retryConnection()
        let retried = await waitUntil {
            panel2.phase == .ready
                && panel2.sessionControls.currentModelId == "gemini-helium"
                && panel2.sessionControls.currentThoughtLevelId == "xhigh"
        }
        #expect(retried)
        #expect(fixture.snapshotDirectoryCount() == snapsBeforeRetry, "retryConnection on bound session MUST reuse snapshot (+0)")
        let retryOutbound = relaunchFactory.handle.mockOutboundLines()
        #expect(retryOutbound.contains { $0.contains("\"session/load\"") && $0.contains("agy-sess-1") })
        #expect(retryOutbound.filter { $0.contains("\"session/new\"") }.count == sessionNewBeforeRetry)

        await fixture.shutdown(app2)

        // 5) 冷启动早发消息：必须在首条 session/prompt 之前完成 set_config_option(model & thought_level)
        let (app3, ws3) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel3 = ws3.agentPanel
        let earlyFactory = try MockFactory(scriptJSON: Self.agyFullScript)
        panel3.runtimeFactory = earlyFactory

        panel3.submitPrompt("Cold start first message")
        let earlyDone = await waitUntil {
            panel3.phase == .ready && panel3.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "OK." }
                return false
            }
        }
        #expect(earlyDone)
        #expect(panel3.sessionControls.currentModelId == "gemini-helium")
        #expect(panel3.sessionControls.currentThoughtLevelId == "xhigh")

        let outbound = earlyFactory.handle.mockOutboundLines()
        let setModelIdx = try #require(outbound.firstIndex { $0.contains("session/set_config_option") && $0.contains("gemini-helium") })
        let setThoughtIdx = try #require(outbound.firstIndex { $0.contains("session/set_config_option") && $0.contains("\"xhigh\"") })
        let promptIdx = try #require(outbound.firstIndex { $0.contains("session/prompt") && $0.contains("Cold start first message") })
        #expect(setModelIdx < setThoughtIdx)
        #expect(setThoughtIdx < promptIdx, "Model and thought level MUST be restored before first session/prompt")

        await fixture.shutdown(app3)
    }

    @Test func a5StalePersistedModelSilentlyDegradesAndHistoryResumeNeverOverwrites() async throws {
        let fixture = try AgentFixture()
        defer { fixture.cleanup() }

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])

        // 1) 预写入已下线的过时模型与档位：静默保留引擎确认默认值，绝不弹错误横幅
        let staleStore: [String: PersistedAgentProfileControls] = [
            "agy": PersistedAgentProfileControls(
                modelId: "obsolete-model-removed",
                thoughtLevelId: "obsolete-tier",
                displayName: "Obsolete Model"
            ),
        ]
        fixture.userDefaults.set(try JSONEncoder().encode(staleStore), forKey: AgentPanelModel.profileControlsDefaultsKey)

        let (app1, ws1) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel1 = ws1.agentPanel
        let factory1 = try MockFactory(scriptJSON: Self.agyFullScript)
        panel1.runtimeFactory = factory1
        panel1.setPanelVisible(true)
        panel1.submitPrompt("stale-init")

        let degradedReady = await waitUntil {
            panel1.phase == .ready && panel1.sessionControls.currentModelId == "gemini-4-neon"
        }
        #expect(degradedReady)
        #expect(panel1.sessionControls.currentThoughtLevelId == "high")
        #expect(panel1.errorMessage == nil, "Stale persisted model must degrade silently without error banner")
        #expect(!factory1.handle.mockOutboundLines().contains { $0.contains("session/set_config_option") })

        // 2) 历史会话恢复不覆写原历史会话引擎模型
        let validStore: [String: PersistedAgentProfileControls] = [
            "agy": PersistedAgentProfileControls(
                modelId: "gemini-helium",
                thoughtLevelId: "xhigh",
                displayName: "Gemini Helium"
            ),
        ]
        fixture.userDefaults.set(try JSONEncoder().encode(validStore), forKey: AgentPanelModel.profileControlsDefaultsKey)
        panel1.setUserDefaults(fixture.userDefaults)

        let sessionRecord = try fixture.core.beginAgentSession(vault: fixture.vault.path)
        _ = try fixture.core.bindAgentSessionMeta(
            id: sessionRecord.id,
            adapter: "acp",
            externalSessionId: "hist-acp-42",
            profileId: "agy",
            title: "Historical Session"
        )
        _ = try fixture.core.markAgentSession(id: sessionRecord.id, state: "exited", exitCode: 0)
        let detail = try #require(
            try fixture.core.listAgentSessionsDetail(vault: fixture.vault.path).first { $0.base.id == sessionRecord.id }
        )

        let resumeScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } } }
            },
            {
              "method": "session/load",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "configOptions": [
                    {
                      "id": "model",
                      "category": "model",
                      "currentValue": "gemini-4-carbon",
                      "options": [
                        { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                        { "value": "gemini-helium", "name": "Gemini Helium" }
                      ]
                    },
                    {
                      "id": "thought_level",
                      "category": "thought_level",
                      "currentValue": "low",
                      "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "xhigh", "name": "Extra" }
                      ]
                    }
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
        let resumeFactory = try MockFactory(scriptJSON: resumeScript)
        panel1.runtimeFactory = resumeFactory
        panel1.resumeSession(detail)

        let resumedReady = await waitUntil {
            panel1.phase == .ready
                && panel1.currentExternalSessionID == "hist-acp-42"
                && panel1.sessionControls.currentModelId == "gemini-4-carbon"
        }
        #expect(resumedReady)
        #expect(panel1.sessionControls.currentThoughtLevelId == "low")
        #expect(!resumeFactory.handle.mockOutboundLines().contains { $0.contains("session/set_config_option") })

        await fixture.shutdown(app1)
    }

    @Test func a5CodexAsyncModelListRestoresPersistedControlsIdleAndDeferredAfterBusyTurn() async throws {
        let fixture = try AgentFixture()
        defer { fixture.cleanup() }

        let codex = profile(id: "codex", name: "Codex", adapter: "codex", command: "codex", args: ["app-server", "--stdio"])

        func makeCodexScript(modelListDelayMs: Int, firstTurnDelayMs: Int) -> String {
            """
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
                      "thread": { "id": "codex-t-1" },
                      "model": "gpt-5.3-codex",
                      "reasoningEffort": "high"
                    }
                  }
                },
                {
                  "method": "model/list",
                  "delay_ms": \(modelListDelayMs),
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
                            { "reasoningEffort": "high" }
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
                  "contains": "busy-turn",
                  "once": true,
                  "frames": [
                    { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "turn-busy" } } },
                    {
                      "delay_ms": \(firstTurnDelayMs),
                      "frame": {
                        "jsonrpc": "2.0",
                        "method": "item/agentMessage/delta",
                        "params": { "threadId": "codex-t-1", "turnId": "turn-busy", "itemId": "m1", "delta": "First done." }
                      }
                    },
                    {
                      "jsonrpc": "2.0",
                      "method": "turn/completed",
                      "params": { "threadId": "codex-t-1", "turn": { "id": "turn-busy", "status": "completed" } }
                    }
                  ]
                },
                {
                  "method": "turn/start",
                  "contains": "idle-turn-1",
                  "once": true,
                  "frames": [
                    { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "turn-idle-1" } } },
                    {
                      "jsonrpc": "2.0",
                      "method": "item/agentMessage/delta",
                      "params": { "threadId": "codex-t-1", "turnId": "turn-idle-1", "itemId": "m-idle-1", "delta": "Idle init done." }
                    },
                    {
                      "jsonrpc": "2.0",
                      "method": "turn/completed",
                      "params": { "threadId": "codex-t-1", "turn": { "id": "turn-idle-1", "status": "completed" } }
                    }
                  ]
                },
                {
                  "method": "turn/start",
                  "frames": [
                    { "jsonrpc": "2.0", "id": "$id", "result": { "turn": { "id": "turn-next" } } },
                    {
                      "jsonrpc": "2.0",
                      "method": "item/agentMessage/delta",
                      "params": { "threadId": "codex-t-1", "turnId": "turn-next", "itemId": "m2", "delta": "Next done." }
                    },
                    {
                      "jsonrpc": "2.0",
                      "method": "turn/completed",
                      "params": { "threadId": "codex-t-1", "turn": { "id": "turn-next", "status": "completed" } }
                    }
                  ]
                }
              ]
            }
            """
        }

        // 1) 用户首次主动选定 gpt-5-mini + low
        let (app1, ws1) = try await fixture.makeWorkspace(profiles: [codex], defaultProfile: "codex")
        let panel1 = ws1.agentPanel
        panel1.runtimeFactory = try MockFactory(scriptJSON: makeCodexScript(modelListDelayMs: 20, firstTurnDelayMs: 0))
        panel1.setPanelVisible(true)
        panel1.submitPrompt("codex-init-1")
        #expect(await waitUntil { panel1.phase == .ready && panel1.availableModels.count == 2 })
        panel1.selectModel("gpt-5-mini")
        #expect(await waitUntil { !panel1.switchingModel && panel1.sessionControls.currentModelId == "gpt-5-mini" })
        panel1.selectThoughtLevel("low")
        #expect(await waitUntil { !panel1.switchingThoughtLevel && panel1.sessionControls.currentThoughtLevelId == "low" })
        await fixture.shutdown(app1)

        // 2) 空闲重开：异步 model/list 到达后自动恢复 gpt-5-mini + low
        let (app2, ws2) = try await fixture.makeWorkspace(profiles: [codex], defaultProfile: "codex")
        let panel2 = ws2.agentPanel
        #expect(panel2.currentModelDisplayName == "GPT-5 Mini")
        let idleFactory = try MockFactory(scriptJSON: makeCodexScript(modelListDelayMs: 80, firstTurnDelayMs: 0))
        panel2.runtimeFactory = idleFactory
        panel2.setPanelVisible(true)
        panel2.submitPrompt("idle-turn-1")
        let idleRestored = await waitUntil {
            panel2.phase == .ready
                && !panel2.switchingModel
                && !panel2.switchingThoughtLevel
                && panel2.sessionControls.currentModelId == "gpt-5-mini"
                && panel2.sessionControls.currentThoughtLevelId == "low"
        }
        #expect(idleRestored)
        #expect(panel2.errorMessage == nil)

        panel2.submitPrompt("idle-turn-2")
        #expect(await waitUntil {
            panel2.phase == .ready && panel2.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Next done." }
                return false
            }
        })
        let idleTurnLine = try #require(idleFactory.handle.mockOutboundLines().filter { $0.contains("turn/start") }.last)
        #expect(idleTurnLine.contains("\"model\":\"gpt-5-mini\""))
        #expect(idleTurnLine.contains("\"effort\":\"low\""))
        await fixture.shutdown(app2)

        // 3) 忙态延后补齐：首回合运行中异步 model/list 到达 -> 不报 TurnBusy，回合结束后补齐 gpt-5-mini + low
        let (app3, ws3) = try await fixture.makeWorkspace(profiles: [codex], defaultProfile: "codex")
        let panel3 = ws3.agentPanel
        let busyFactory = try MockFactory(scriptJSON: makeCodexScript(modelListDelayMs: 120, firstTurnDelayMs: 320))
        panel3.runtimeFactory = busyFactory
        panel3.submitPrompt("busy-turn")

        let deferredRestored = await waitUntil(timeoutSeconds: 6.0) {
            panel3.phase == .ready
                && panel3.sessionControls.currentModelId == "gpt-5-mini"
                && panel3.sessionControls.currentThoughtLevelId == "low"
        }
        #expect(deferredRestored)
        #expect(panel3.errorMessage == nil, "Deferred Codex restore during busy turn must NEVER show TurnBusy banner")

        panel3.submitPrompt("follow-up-turn")
        #expect(await waitUntil {
            panel3.phase == .ready && panel3.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Next done." }
                return false
            }
        })
        let turnStarts = busyFactory.handle.mockOutboundLines().filter { $0.contains("turn/start") }
        #expect(turnStarts.count == 2)
        #expect(turnStarts[1].contains("\"model\":\"gpt-5-mini\""))
        #expect(turnStarts[1].contains("\"effort\":\"low\""))
        await fixture.shutdown(app3)
    }

    @Test func a5PermissionHotSwitchInPlaceIdleAndPendingApprovalAndExpiryReconnectPreservesModel() async throws {
        let fixture = try AgentFixture()
        defer { fixture.cleanup() }

        let agy = profile(id: "agy", name: "Antigravity CLI", adapter: "acp", command: "agy", args: ["acp", "--stdio"])
        let approvalAndExitScript = #"""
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
              "method": "session/load",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "agy-perm-1",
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
              "method": "session/new",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "agy-perm-1",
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
              "contains": "need-approval",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/request_permission",
                  "id": 501,
                  "params": {
                    "sessionId": "agy-perm-1",
                    "toolCall": { "toolCallId": "call-501", "title": "Write demo file" },
                    "options": [
                      { "optionId": "allow-once", "kind": "allow_once", "name": "Allow" },
                      { "optionId": "reject-once", "kind": "reject_once", "name": "Deny" }
                    ]
                  }
                }
              ]
            },
            {
              "response_id": 501,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "agy-perm-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Approved live." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$method_id:session/prompt", "result": { "stopReason": "end_turn" } }
              ]
            },
            {
              "method": "session/prompt",
              "contains": "follow-up-same-session",
              "once": true,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "agy-perm-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Same session reply." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            },
            {
              "method": "session/prompt",
              "contains": "crash-after-expiry",
              "once": true,
              "frames": [
                { "eof": true }
              ]
            },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "agy-perm-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Reconnected reply." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#

        let (app, ws) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel = ws.agentPanel
        let factory = try MockFactory(scriptJSON: approvalAndExitScript)
        panel.runtimeFactory = factory
        panel.setPanelVisible(true)
        panel.submitPrompt("init-perm")

        #expect(await waitUntil { panel.phase == .ready && panel.sessionControls.currentModelId == "gemini-4-neon" })

        // 选择 Gemini Helium + Extra (xhigh)
        panel.selectModel("gemini-helium")
        #expect(await waitUntil { !panel.switchingModel && panel.sessionControls.currentModelId == "gemini-helium" })
        panel.selectThoughtLevel("xhigh")
        #expect(await waitUntil { !panel.switchingThoughtLevel && panel.sessionControls.currentThoughtLevelId == "xhigh" })

        let baselineSpawns = factory.handle.mockSpawnCount()
        #expect(baselineSpawns == 1)

        // 1) 空闲态 询问 <-> 自动允许 就地热切：spawn 增量严格为 0、模型不变
        panel.setPermissionMode(.autoApprove)
        try? await Task.sleep(for: .milliseconds(80))
        #expect(factory.handle.mockSpawnCount() == baselineSpawns)
        #expect(panel.sessionControls.currentModelId == "gemini-helium")
        #expect(panel.sessionControls.currentThoughtLevelId == "xhigh")

        panel.setPermissionMode(.interactive)
        try? await Task.sleep(for: .milliseconds(80))
        #expect(factory.handle.mockSpawnCount() == baselineSpawns)
        #expect(panel.sessionControls.currentModelId == "gemini-helium")
        #expect(panel.sessionControls.currentThoughtLevelId == "xhigh")

        // 2) 待审批态从 询问 热切为 自动允许：立即自动放行待审批项、0 重连、模型保持 Helium + xhigh
        panel.submitPrompt("need-approval")
        #expect(await waitUntil { panel.phase == .awaitingApproval })

        panel.setPermissionMode(.autoApprove)
        let approvedLive = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Approved live." }
                return false
            }
        }
        #expect(approvedLive)
        #expect(factory.handle.mockSpawnCount() == baselineSpawns, "Hot switch while awaiting approval must NOT respawn")
        #expect(panel.sessionControls.currentModelId == "gemini-helium")
        #expect(panel.sessionControls.currentThoughtLevelId == "xhigh")
        let approvalEntry = try #require(panel.timeline.compactMap { item -> AgentApprovalItem? in
            if case let .approval(a) = item { return a }
            return nil
        }.first)
        #expect(approvalEntry.disposition == "allowed")

        // 3) 热切后续发消息继续复用同一会话：spawn 增量仍为 0、模型保持不变
        panel.submitPrompt("follow-up-same-session")
        #expect(await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Same session reply." }
                return false
            }
        })
        #expect(factory.handle.mockSpawnCount() == baselineSpawns)
        #expect(panel.sessionControls.currentModelId == "gemini-helium")
        #expect(panel.sessionControls.currentThoughtLevelId == "xhigh")

        // 4) 意外退出后续发必须调用 session/load 原位恢复（快照增量严格为 0、绝不静默 session/new）并保留 Helium + xhigh
        panel.submitPrompt("crash-after-expiry")
        #expect(await waitUntil { panel.phase == .exited })
        #expect(panel.currentModelDisplayName == "Gemini Helium")
        let snapsBeforeReconnect = fixture.snapshotDirectoryCount()
        let sessionNewBeforeReconnect = factory.handle.mockOutboundLines().filter { $0.contains("\"session/new\"") }.count

        panel.submitPrompt("continue-after-exit")
        let reconnected = await waitUntil {
            panel.phase == .ready && panel.timeline.contains { item in
                if case let .assistant(seg) = item { return seg.text == "Reconnected reply." }
                return false
            }
        }
        #expect(reconnected)
        #expect(factory.handle.mockSpawnCount() == baselineSpawns + 1)
        #expect(fixture.snapshotDirectoryCount() == snapsBeforeReconnect, "Follow-up after exit MUST NOT create a new snapshot")
        let reconnectOutbound = factory.handle.mockOutboundLines()
        #expect(reconnectOutbound.contains { $0.contains("\"session/load\"") && $0.contains("agy-perm-1") })
        #expect(reconnectOutbound.filter { $0.contains("\"session/new\"") }.count == sessionNewBeforeReconnect)
        #expect(panel.sessionControls.currentModelId == "gemini-helium")
        #expect(panel.sessionControls.currentThoughtLevelId == "xhigh")

        await fixture.shutdown(app)

        // 5) 纯预连接进行中切 询问 -> 自动允许：不拆建会话，连接完成后自动补调热切并恢复 Helium + xhigh（仅 1 次 spawn）
        let slowPreConnectScript = #"""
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
              "method": "session/load",
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "agy-perm-1",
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
              "method": "session/new",
              "delay_ms": 220,
              "reply": {
                "jsonrpc": "2.0",
                "id": "$id",
                "result": {
                  "sessionId": "agy-slow-preconnect",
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
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
            }
          ]
        }
        """#
        let (app2, ws2) = try await fixture.makeWorkspace(profiles: [agy], defaultProfile: "agy")
        let panel2 = ws2.agentPanel
        let slowFactory = try MockFactory(scriptJSON: slowPreConnectScript)
        panel2.runtimeFactory = slowFactory
        panel2.setPanelVisible(true)
        panel2.submitPrompt("init-slow")
        #expect(await waitUntil { panel2.phase == .connecting })
        panel2.setPermissionMode(.autoApprove)
        let slowReady = await waitUntil {
            panel2.phase == .ready
                && panel2.sessionControls.currentModelId == "gemini-helium"
                && panel2.sessionControls.currentThoughtLevelId == "xhigh"
        }
        #expect(slowReady)
        #expect(panel2.permissionMode == .autoApprove)
        #expect(slowFactory.handle.mockSpawnCount() == 1)

        await fixture.shutdown(app2)
    }
}
