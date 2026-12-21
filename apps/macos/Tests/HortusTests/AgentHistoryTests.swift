import AppKit
import Darwin
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite("AGENT-HIST-01 Agent History Search, Rename, Delete & Cleanup", .serialized) @MainActor
struct AgentHistoryTests {

    private final class MockFactory: AgentRuntimeFactory, @unchecked Sendable {
        private let runtime: AgentRuntimeHandle
        init(scriptJSON: String) throws {
            self.runtime = try AgentRuntimeHandle.newMock(scriptJson: scriptJSON)
        }
        func makeRuntime() throws -> AgentRuntimeHandle { runtime }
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
            defaultsSuiteName = "app.hortus.tests.agenthist.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: defaultsSuiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: defaultsSuiteName)
            userDefaults = defaults
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-agent-hist-\(UUID().uuidString)", isDirectory: true)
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

        func makeWorkspace() async throws -> (ApplicationWorkspace, Workspace) {
            let application = ApplicationWorkspace(userDefaults: userDefaults)
            application.core = core
            await application.bootstrapCoreIfNeeded(core: core)
            let profiles = [
                StructuredAgentProfileInfo(
                    id: "prof-acp",
                    name: "ACP Demo",
                    command: "/usr/bin/true",
                    args: [],
                    adapter: "acp",
                    homeMode: "native",
                    env: [:],
                    envUnset: [],
                    proxyMode: nil,
                    proxyUrl: nil,
                    proxyProfile: nil
                ),
                StructuredAgentProfileInfo(
                    id: "prof-codex",
                    name: "Codex Demo",
                    command: "/usr/bin/true",
                    args: [],
                    adapter: "codex",
                    homeMode: "native",
                    env: [:],
                    envUnset: [],
                    proxyMode: nil,
                    proxyUrl: nil,
                    proxyProfile: nil
                ),
            ]
            application.applyAgentProfiles(profiles, defaultProfile: "prof-acp")
            let context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            let workspace = application.initial.workspace
            workspace.agentPanel.autoPreConnectEnabled = false
            await workspace.attach(context, state: nil)
            return (application, workspace)
        }

        func seedSession(
            adapter: String?,
            externalID: String?,
            profileID: String?,
            title: String?,
            state: String,
            transcriptJSON: String? = nil
        ) throws -> String {
            let info = try core.beginAgentSession(vault: vault.path)
            if let adapter, let externalID {
                _ = try core.bindAgentSessionMeta(
                    id: info.id,
                    adapter: adapter,
                    externalSessionId: externalID,
                    profileId: profileID,
                    title: title
                )
            } else if let title {
                _ = try core.renameAgentSession(id: info.id, title: title)
            }
            if let transcriptJSON {
                try core.saveAgentTranscript(id: info.id, json: transcriptJSON)
            }
            switch state {
            case "running":
                try core.markAgentSession(id: info.id, state: "running", exitCode: nil)
            case "exited":
                try core.markAgentSession(id: info.id, state: "running", exitCode: nil)
                try core.markAgentSession(id: info.id, state: "exited", exitCode: 0)
            case "interrupted":
                try core.markAgentSession(id: info.id, state: "running", exitCode: nil)
                try core.markAgentSession(id: info.id, state: "interrupted", exitCode: nil)
            case "failed":
                try core.markAgentSession(id: info.id, state: "failed", exitCode: 1)
            case "cancelled":
                try core.markAgentSession(id: info.id, state: "cancelled", exitCode: nil)
            default:
                break
            }
            return info.id
        }

        func shutdown(_ application: ApplicationWorkspace) async {
            await withCheckedContinuation { continuation in
                application.beginShutdownCleanup { continuation.resume() }
            }
        }

        func directoryRegularBytes(at url: URL) -> UInt64 {
            var total: UInt64 = 0
            let fm = FileManager.default
            guard let attrs = try? fm.attributesOfItem(atPath: url.path),
                  let type = attrs[.type] as? FileAttributeType else {
                return 0
            }
            if type == .typeSymbolicLink {
                return 0
            }
            if type == .typeRegular {
                return (attrs[.size] as? NSNumber)?.uint64Value ?? 0
            }
            if type == .typeDirectory,
               let children = try? fm.contentsOfDirectory(at: url, includingPropertiesForKeys: nil) {
                for child in children {
                    total += directoryRegularBytes(at: child)
                }
            }
            return total
        }

        func sessionDirectory(id: String) -> URL {
            dataDir
                .appendingPathComponent("agent-sessions", isDirectory: true)
                .appendingPathComponent(id, isDirectory: true)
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

    @Test("异步关键词搜索、适配器与状态筛选及正文命中摘要呈现")
    func searchAndFiltersReturnBodySnippetsAndAdapterStateMatches() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let titleID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-1",
            profileID: "prof-acp",
            title: "Rust 架构规划",
            state: "exited"
        )
        let bodyID = try fixture.seedSession(
            adapter: "codex",
            externalID: "ext-2",
            profileID: "prof-codex",
            title: "日常记录",
            state: "exited",
            transcriptJSON: #"{"version":1,"items":[{"user":{"_0":{"text":"请梳理 RUST 索引架构与迁移细节","badges":[]}}}]}"#
        )
        let failedID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-3",
            profileID: "prof-acp",
            title: "失败会话",
            state: "failed"
        )

        let model = workspace.agentPanel
        await model.refreshHistory()
        #expect(model.historyItems.count == 3)
        #expect(model.historyAvailableAdapters.contains("acp"))
        #expect(model.historyAvailableAdapters.contains("codex"))

        // Keyword search: title hit ranks ahead of body hit; body hit exposes matchedSnippet.
        model.historyQuery = "rust 架构"
        await model.refreshHistory()
        #expect(model.historyItems.map(\.detail.base.id) == [titleID, bodyID])
        #expect(model.historyItems[0].matchedInTitle == true)
        #expect(model.historyItems[0].matchedSnippet == nil)
        #expect(model.historyItems[1].matchedInTitle == false)
        #expect(model.historyItems[1].matchedSnippet?.contains("RUST") == true)

        // Adapter filter narrows down to codex only.
        model.historyAdapterFilter = "codex"
        await model.refreshHistory()
        #expect(model.historyItems.map(\.detail.base.id) == [bodyID])

        // State filter isolates failed sessions; non-recoverable failed session is flagged safely.
        model.historyQuery = ""
        model.historyAdapterFilter = nil
        model.historyStateFilter = .failed
        await model.refreshHistory()
        #expect(model.historyItems.map(\.detail.base.id) == [failedID])
        #expect(model.isHistoryItemRecoverable(model.historyItems[0]) == false)

        // Formatting always uses KB/MB, never KiB/MiB.
        for bytes: UInt64 in [0, 512, 1_536, 24_500, 3_400_000, 1_250_000_000] {
            let formatted = AgentHistoryFormatting.formatBytes(bytes)
            #expect(!formatted.contains("KiB"))
            #expect(!formatted.contains("MiB"))
            #expect(!formatted.contains("GiB"))
        }

        await fixture.shutdown(app)
    }

    @Test("重命名拒绝空白输入并成功更新历史列表与持久化标题")
    func renameRejectsBlankAndUpdatesHistoryList() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let sessionID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-rename",
            profileID: "prof-acp",
            title: "旧标题",
            state: "exited"
        )
        let model = workspace.agentPanel
        await model.refreshHistory()

        let rejected = await model.renameHistorySession(id: sessionID, title: "   \n\t ")
        #expect(rejected == false)
        #expect(model.historyError != nil)

        let renamed = await model.renameHistorySession(id: sessionID, title: "  新架构复盘  ")
        #expect(renamed == true)
        #expect(model.historyError == nil)
        let updated = try #require(model.historyItems.first { $0.detail.base.id == sessionID })
        #expect(updated.detail.title == "新架构复盘")

        await fixture.shutdown(app)
    }

    @Test("运行中会话禁删（UI 禁用态与模型层拦截双重护栏）")
    func runningSessionCannotBeDeletedInUIOrModel() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let runningID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-run",
            profileID: "prof-acp",
            title: "运行中任务",
            state: "running"
        )
        let model = workspace.agentPanel
        await model.refreshHistory()
        let runningItem = try #require(model.historyItems.first { $0.detail.base.id == runningID })

        #expect(model.canDeleteHistoryItem(runningItem) == false)
        #expect(model.makeDeleteConfirmation(for: runningItem) == nil)
        #expect(model.historyError != nil)

        // Even a crafted confirmation targeting the running session is blocked by model + Rust.
        let crafted = AgentHistoryDeleteConfirmation(
            id: runningID,
            sessionID: runningID,
            title: "运行中任务",
            hasUsableSnapshot: true,
            snapshotBytes: runningItem.snapshotBytes,
            diskBytes: runningItem.diskBytes,
            confirmTitle: "Delete Session",
            message: "test",
            destructiveLabel: "Delete"
        )
        let deleted = await model.confirmDeleteHistorySession(crafted)
        #expect(deleted == false)
        await model.refreshHistory()
        #expect(model.historyItems.contains { $0.detail.base.id == runningID })

        await fixture.shutdown(app)
    }

    @Test("带可用快照单删触发显式快照警告，确认后删除并联动刷新 ChangesModel")
    func singleDeleteWithSnapshotWarnsAndRefreshesChangesModel() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let exitedID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-snap",
            profileID: "prof-acp",
            title: "带快照会话",
            state: "exited"
        )
        let failedID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-fail",
            profileID: "prof-acp",
            title: "失败记录",
            state: "failed"
        )

        var changesRefreshHookCount = 0
        let model = workspace.agentPanel
        model.onChangesRefresh = { changesRefreshHookCount += 1 }
        await workspace.changes.refreshSessions()
        #expect(workspace.changes.sessions.contains { $0.id == exitedID })

        await model.refreshHistory()
        let snapItem = try #require(model.historyItems.first { $0.detail.base.id == exitedID })
        let failedItem = try #require(model.historyItems.first { $0.detail.base.id == failedID })
        #expect(snapItem.hasUsableSnapshot == true)
        #expect(failedItem.hasUsableSnapshot == false)

        let actualSessionDir = fixture.sessionDirectory(id: exitedID)
        let actualSnapshotBytes = fixture.directoryRegularBytes(
            at: actualSessionDir.appendingPathComponent("snapshot", isDirectory: true)
        )
        let actualTotalBytes = fixture.directoryRegularBytes(at: actualSessionDir)
        #expect(actualSnapshotBytes > 0)
        #expect(actualTotalBytes > actualSnapshotBytes)
        #expect(snapItem.snapshotBytes == actualSnapshotBytes)
        #expect(snapItem.diskBytes == actualTotalBytes)

        // Usable snapshot confirmation explicitly warns about snapshot removal & restore loss
        // and distinguishes real snapshot size from total reclaimed session size.
        let snapConfirmation = try #require(model.makeDeleteConfirmation(for: snapItem))
        #expect(snapConfirmation.hasUsableSnapshot == true)
        #expect(snapConfirmation.snapshotBytes == actualSnapshotBytes)
        #expect(snapConfirmation.diskBytes == actualTotalBytes)
        #expect(snapConfirmation.message.contains("snapshot") || snapConfirmation.message.contains("快照"))
        #expect(snapConfirmation.message.contains("restored") || snapConfirmation.message.contains("恢复"))
        #expect(snapConfirmation.message.contains(AgentHistoryFormatting.formatBytes(actualSnapshotBytes)))
        #expect(snapConfirmation.message.contains(AgentHistoryFormatting.formatBytes(actualTotalBytes)))

        // Failed session without usable snapshot gives concise confirmation without snapshot warning.
        let failedConfirmation = try #require(model.makeDeleteConfirmation(for: failedItem))
        #expect(failedConfirmation.hasUsableSnapshot == false)
        #expect(!failedConfirmation.message.contains("snapshot") && !failedConfirmation.message.contains("快照"))

        // Cancelling confirmation leaves the session untouched.
        model.requestDeleteHistoryItem(snapItem)
        #expect(model.pendingHistoryDeleteConfirmation?.sessionID == exitedID)
        model.pendingHistoryDeleteConfirmation = nil
        await model.refreshHistory()
        #expect(model.historyItems.contains { $0.detail.base.id == exitedID })

        // Confirming deletes the session, invokes refresh hook, and removes it from ChangesModel.
        let deleted = await model.confirmDeleteHistorySession(snapConfirmation)
        #expect(deleted == true)
        #expect(changesRefreshHookCount >= 1)
        #expect(!model.historyItems.contains { $0.detail.base.id == exitedID })
        #expect(!workspace.changes.sessions.contains { $0.id == exitedID })

        await fixture.shutdown(app)
    }

    @Test("批量清理预览汇总空间与快照警告，执行时保留运行中会话并联动刷新")
    func batchCleanupPreviewWarnsAboutSnapshotsAndPreservesRunningSessions() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let runningID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-batch-run",
            profileID: "prof-acp",
            title: "运行中保留",
            state: "running"
        )
        let exitedID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-batch-exit",
            profileID: "prof-acp",
            title: "已退出含快照",
            state: "exited"
        )
        let failedID = try fixture.seedSession(
            adapter: "codex",
            externalID: "ext-batch-fail",
            profileID: "prof-codex",
            title: "失败清理项",
            state: "failed"
        )

        let model = workspace.agentPanel
        await workspace.changes.refreshSessions()
        #expect(workspace.changes.sessions.count == 3)

        let confirmation = try #require(await model.prepareEndedSessionsCleanup())
        #expect(confirmation.preview.sessionCount == 2)
        #expect(confirmation.preview.snapshotSessionCount == 1)
        #expect(confirmation.preview.skippedActiveCount == 1)
        #expect(confirmation.preview.estimatedReclaimBytes > 0)
        #expect(confirmation.message.contains("snapshot") || confirmation.message.contains("快照"))
        #expect(confirmation.message.contains("Running") || confirmation.message.contains("运行中"))

        let report = try #require(await model.executeEndedSessionsCleanup(confirmation))
        #expect(Set(report.deletedIds) == Set([exitedID, failedID]))
        #expect(report.failed.isEmpty)
        #expect(report.reclaimedBytes > 0)

        // Running session remains intact in both history and ChangesModel; ended ones are gone.
        #expect(model.historyItems.map(\.detail.base.id) == [runningID])
        #expect(workspace.changes.sessions.map(\.id) == [runningID])

        // Re-running preview with only a running session left returns nil and sets notice.
        let secondPreview = await model.prepareEndedSessionsCleanup()
        #expect(secondPreview == nil)
        #expect(model.historyNotice != nil)

        await fixture.shutdown(app)
    }

    @Test("删除当前正在展示的已结束会话后干净复位至空闲态并同步更新标题")
    func deletingCurrentlyDisplayedEndedSessionResetsPanelToIdle() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let mockScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } } }
            },
            {
              "method": "session/load",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "ext-displayed" } }
            }
          ]
        }
        """#

        let displayedID = try fixture.seedSession(
            adapter: "acp",
            externalID: "ext-displayed",
            profileID: "prof-acp",
            title: "当前展示会话",
            state: "exited",
            transcriptJSON: #"{"version":1,"items":[{"user":{"_0":{"text":"你好","badges":[]}}},{"assistant":{"_0":{"text":"已完成整理。","meta":"demo"}}}]}"#
        )

        let model = workspace.agentPanel
        model.runtimeFactory = try MockFactory(scriptJSON: mockScript)
        model.hortusCLIOverride = .forced(nil)
        model.loginPathOverride = ""
        await model.refreshHistory()

        let item = try #require(model.historyItems.first { $0.detail.base.id == displayedID })
        model.resumeSession(item.detail)
        let loaded = await waitUntil {
            model.currentSessionID == displayedID && model.phase == .ready && !model.timeline.isEmpty
        }
        #expect(loaded == true)

        // Rename updates currentSessionTitle in place as well.
        let renamed = await model.renameHistorySession(id: displayedID, title: "已重命名当前会话")
        #expect(renamed == true)
        #expect(model.currentSessionTitle == "已重命名当前会话")

        // Simulate session reaching ended state on disk and in panel before deletion.
        try fixture.core.markAgentSession(id: displayedID, state: "exited", exitCode: 0)
        model.phase = .exited
        await model.refreshHistory()
        let endedItem = try #require(model.historyItems.first { $0.detail.base.id == displayedID })
        let confirmation = try #require(model.makeDeleteConfirmation(for: endedItem))
        let deleted = await model.confirmDeleteHistorySession(confirmation)
        #expect(deleted == true)
        #expect(model.currentSessionID == nil)
        #expect(model.currentSessionTitle == nil)
        #expect(model.timeline.isEmpty)
        #expect(model.phase == .idle)

        await fixture.shutdown(app)
    }

    @Test("缺损快照不可触发恢复且相对时间 60 秒内格式化为刚刚 / Just now")
    func damagedSnapshotIsNotRecoverableAndRecentTimestampsShowJustNow() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (app, workspace) = try await fixture.makeWorkspace()
        defer { Task { await fixture.shutdown(app) } }

        let damagedID = try fixture.seedSession(
            adapter: "codex",
            externalID: "ext-damaged",
            profileID: "prof-codex",
            title: "缺损记录验证",
            state: "exited"
        )
        let model = workspace.agentPanel
        await model.refreshHistory()
        let beforeItem = try #require(model.historyItems.first { $0.detail.base.id == damagedID })
        #expect(beforeItem.hasUsableSnapshot == true)
        #expect(model.isHistoryItemRecoverable(beforeItem) == true)

        // Delete the snapshot note file while leaving snapshot/ dir and manifest.json intact.
        let sessionDir = fixture.sessionDirectory(id: damagedID)
        let snapshotNote = sessionDir
            .appendingPathComponent("snapshot", isDirectory: true)
            .appendingPathComponent("Architecture.md")
        try FileManager.default.removeItem(at: snapshotNote)
        let expectedTotalBytes = fixture.directoryRegularBytes(at: sessionDir)

        await model.refreshHistory()
        let damagedItem = try #require(model.historyItems.first { $0.detail.base.id == damagedID })
        #expect(damagedItem.hasUsableSnapshot == false)
        #expect(damagedItem.snapshotBytes == 0)
        #expect(damagedItem.diskBytes == expectedTotalBytes)
        #expect(model.isHistoryItemRecoverable(damagedItem) == false)
        #expect(!model.recoverableSessions.contains { $0.base.id == damagedID })

        // Recoverable filter excludes the damaged session.
        model.historyStateFilter = .recoverable
        await model.refreshHistory()
        #expect(model.historyItems.isEmpty)

        // Single delete confirmation treats damaged snapshot as having no usable snapshot.
        let confirmation = try #require(model.makeDeleteConfirmation(for: damagedItem))
        #expect(confirmation.hasUsableSnapshot == false)
        #expect(!confirmation.message.contains("snapshot") && !confirmation.message.contains("快照"))

        // Relative timestamp < 60 seconds always formats as "Just now" / "刚刚" (never "0秒后").
        let reference = Date(timeIntervalSince1970: 1_750_000_000)
        let expectedJustNow = L10n.string("Just now")
        for offsetSeconds: Double in [-5, 0, 1, 59] {
            let tsMs = Int64((reference.timeIntervalSince1970 - offsetSeconds) * 1000.0)
            let label = AgentHistoryFormatting.friendlyRelativeTimestamp(
                timestampMs: tsMs,
                relativeTo: reference
            )
            #expect(label == expectedJustNow)
            #expect(!label.contains("0秒后"))
            #expect(!label.contains("in 0 sec"))
        }
        let twoMinutesAgoMs = Int64((reference.timeIntervalSince1970 - 120) * 1000.0)
        let olderLabel = AgentHistoryFormatting.friendlyRelativeTimestamp(
            timestampMs: twoMinutesAgoMs,
            relativeTo: reference
        )
        #expect(olderLabel != expectedJustNow)

        await fixture.shutdown(app)
    }
}
