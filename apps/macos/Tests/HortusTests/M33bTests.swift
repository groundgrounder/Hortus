import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M33bTests {
    // MARK: - Helper Fixture

    @MainActor
    private final class MultiPaneFixture {
        let directory: URL
        let vault: URL
        let config: URL
        let cache: URL
        let core: WorkspaceCore
        let suiteName: String
        let userDefaults: UserDefaults
        let application: ApplicationWorkspace
        let record: WindowRecord
        let workspace: Workspace
        let context: VaultContext

        init(notes: [String: String]) async throws {
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m33b-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            config = directory.appendingPathComponent("config", isDirectory: true)
            cache = directory.appendingPathComponent("cache", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: config, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
            for (name, body) in notes {
                let url = vault.appendingPathComponent(name)
                try FileManager.default.createDirectory(
                    at: url.deletingLastPathComponent(),
                    withIntermediateDirectories: true
                )
                try Data(body.utf8).write(to: url)
            }
            core = try WorkspaceCore.inDirectories(config: config.path, cache: cache.path)
            suiteName = "app.hortus.tests.m33b.\(UUID().uuidString)"
            userDefaults = UserDefaults(suiteName: suiteName)!
            application = ApplicationWorkspace(userDefaults: userDefaults)
            application.core = core
            application.configure(application.initial)
            record = application.initial
            workspace = record.workspace
            context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            await workspace.attach(context, state: nil)
            for _ in 0..<150 where workspace.scanning {
                try await Task.sleep(for: .milliseconds(15))
            }
        }

        func openAndWait(_ paths: [String]) async throws {
            for path in paths { workspace.openNote(path) }
            try await waitLoads()
        }

        func waitLoads() async throws {
            for _ in 0..<150 where workspace.tabs.contains(where: \.loading) {
                try await Task.sleep(for: .milliseconds(15))
            }
        }

        func cleanup() async {
            await workspace.releaseDocuments()
            for extra in application.records where extra !== record {
                await extra.workspace.releaseDocuments()
            }
            await context.close()
            userDefaults.removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: directory)
        }
    }

    private func descendants(_ root: NSView) -> [NSView] {
        [root] + root.subviews.flatMap(descendants)
    }

    private func settle(_ window: NSWindow, ms: UInt64 = 260) async throws {
        window.layoutIfNeeded()
        window.displayIfNeeded()
        try await Task.sleep(for: .milliseconds(ms))
        window.layoutIfNeeded()
        window.displayIfNeeded()
    }

    // MARK: - A1.1 动态 260 pt 物理宽度策略（无 3 栏硬上限）

    @Test func splitPolicyRespects260PtMinimumWithoutThreePaneCap() {
        #expect(NoteSplitPolicy.minPaneWidth == 260)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 200) == 1)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 260) == 1)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 520) == 1)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 521) == 2)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 781) == 2)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 782) == 3)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 1042) == 3)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 1043) == 4)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 1304) == 5)
        #expect(NoteSplitPolicy.maxPanes(availableWidth: 1565) == 6)

        #expect(!NoteSplitPolicy.canAddSplit(currentPaneCount: 1, availableWidth: 520))
        #expect(NoteSplitPolicy.canAddSplit(currentPaneCount: 1, availableWidth: 521))
        #expect(NoteSplitPolicy.canAddSplit(currentPaneCount: 3, availableWidth: 1043))
        #expect(NoteSplitPolicy.canAddSplit(currentPaneCount: 4, availableWidth: 1304))

        // 宽足时严格保护每栏 >= 260 pt
        let clampedWidths = NoteSplitPolicy.paneWidths(ratios: [0.05, 0.95], totalWidth: 601, dividerThickness: 1)
        #expect(clampedWidths.count == 2)
        #expect(abs(clampedWidths[0] - 260) < 0.01)
        #expect(abs(clampedWidths[1] - 340) < 0.01)

        // 极端缩窗时按比例平滑让步，不产生负数或溢出
        let shrunkWidths = NoteSplitPolicy.paneWidths(ratios: [1, 1, 1], totalWidth: 602, dividerThickness: 1)
        #expect(shrunkWidths.count == 3)
        #expect(abs(shrunkWidths.reduce(0, +) - 600) < 0.01)
        #expect(shrunkWidths.allSatisfy { abs($0 - 200) < 0.01 })

        // 拖拽分隔线严格钳位在相邻两栏 >= 260 pt
        let clampedLeft = NoteSplitPolicy.clampedSplitPosition(
            proposed: 120, dividerIndex: 0, currentWidths: [350, 350], dividerThickness: 1
        )
        #expect(abs(clampedLeft - 260) < 0.01)
        let clampedRight = NoteSplitPolicy.clampedSplitPosition(
            proposed: 600, dividerIndex: 0, currentWidths: [350, 350], dividerThickness: 1
        )
        #expect(abs(clampedRight - 440) < 0.01)
    }

    // MARK: - A1.2 唯一性、跨栏普通打开、openNoteInNewSplit、splitTabRight、空栏邻栏切焦

    @Test func multiPaneModelInvariantsAndDynamicFourPaneSplitting() async throws {
        let fixture = try await MultiPaneFixture(notes: [
            "A.md": "# A\n",
            "B.md": "# B\n",
            "C.md": "# C\n",
            "D.md": "# D\n",
            "E.md": "# E\n",
        ])
        defer { Task { await fixture.cleanup() } }
        let ws = fixture.workspace

        // 空工作区调用 openNoteInNewSplit：直接单栏打开，绝不产生非法空首栏
        #expect(ws.canOpenNoteInNewSplit("A.md", availableWidth: 400))
        #expect(ws.openNoteInNewSplit("A.md", availableWidth: 400))
        try await fixture.waitLoads()
        #expect(ws.panes.count == 1)
        #expect(ws.panes[0].tabPaths == ["A.md"])
        #expect(ws.selected == "A.md")

        // 单标签工作区宽不足时 openNoteInNewSplit 拒拆并给提示，宽足时拆出第 2 栏
        #expect(!ws.canOpenNoteInNewSplit("B.md", availableWidth: 500))
        #expect(!ws.openNoteInNewSplit("B.md", availableWidth: 500))
        #expect(ws.panes.count == 1)
        #expect(ws.knowledgeMessage == L10n.string("Not enough width to split"))

        #expect(ws.canOpenNoteInNewSplit("B.md", availableWidth: 1200))
        #expect(ws.openNoteInNewSplit("B.md", availableWidth: 1200))
        try await fixture.waitLoads()
        #expect(ws.panes.count == 2)
        #expect(ws.panes[0].tabPaths == ["A.md"])
        #expect(ws.panes[1].tabPaths == ["B.md"])
        #expect(ws.focusedPaneID == ws.panes[1].id)
        #expect(ws.selected == "B.md")

        // 在栏 1 再打开 C.md，聚焦回 A.md；然后拆出非活跃标签 C.md 时不得误改源栏选中 A.md
        ws.focusPane(ws.panes[0].id)
        ws.openNote("C.md")
        try await fixture.waitLoads()
        ws.focusPane(ws.panes[0].id, selecting: "A.md")
        let docC = try #require(ws.tabs.first(where: { $0.path == "C.md" })?.document)

        // 切焦到栏 2 后，通过普通 openNote 命中栏 1 非活跃标签 C.md -> 切焦至栏 1 并激活 C.md（不重复打开）
        ws.focusPane(ws.panes[1].id)
        #expect(ws.selected == "B.md")
        ws.openNote("C.md")
        #expect(ws.panes.count == 2)
        #expect(ws.focusedPaneID == ws.panes[0].id)
        #expect(ws.panes[0].selected == "C.md")
        #expect(ws.selected == "C.md")
        #expect(ws.tabs.filter { $0.path == "C.md" }.count == 1)

        // 选回 A.md 后，对已开在多标签栏的 C.md 调 openNoteInNewSplit（宽足）-> 直接拆出第 3 栏且复用同一 NoteDocument
        ws.focusPane(ws.panes[0].id, selecting: "A.md")
        #expect(ws.openNoteInNewSplit("C.md", availableWidth: 1200))
        #expect(ws.panes.count == 3)
        #expect(ws.panes[0].selected == "A.md", "拆出非活跃标签 C.md 时源栏选中项必须保持 A.md")
        #expect(ws.panes[1].tabPaths == ["C.md"])
        #expect(ws.focusedPaneID == ws.panes[1].id)
        #expect(ws.tabs.first(where: { $0.path == "C.md" })?.document === docC)

        // 继续拆至 4 栏（验证无 3 栏硬上限）
        #expect(ws.openNoteInNewSplit("D.md", availableWidth: 1200))
        try await fixture.waitLoads()
        #expect(ws.panes.count == 4)
        #expect(ws.panes.map(\.tabPaths) == [["A.md"], ["C.md"], ["D.md"], ["B.md"]])

        // 宽不足时第 5 栏被拒
        #expect(!ws.canOpenNoteInNewSplit("E.md", availableWidth: 1200))

        // 聚焦第 4 栏（B.md），关闭 B.md 折叠空栏 -> 焦点必须迁移至相邻第 3 栏（D.md），绝不固定跳回 panes[0]
        ws.focusPane(ws.panes[3].id)
        #expect(ws.selected == "B.md")
        ws.closeTab("B.md")
        for _ in 0..<100 where ws.tabs.contains(where: { $0.path == "B.md" }) {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(ws.panes.count == 3)
        #expect(ws.focusedPaneID == ws.panes[2].id)
        #expect(ws.selected == "D.md")

        // moveTab 直接迁移同一 NoteDocument 实例并自动折叠空源栏
        let docD = try #require(ws.tabs.first(where: { $0.path == "D.md" })?.document)
        let targetPaneID = ws.panes[0].id
        #expect(ws.moveTab("D.md", toPane: targetPaneID))
        #expect(ws.panes.count == 2)
        #expect(ws.panes[0].tabPaths == ["A.md", "D.md"])
        #expect(ws.focusedPaneID == targetPaneID)
        #expect(ws.selected == "D.md")
        #expect(ws.tabs.first(where: { $0.path == "D.md" })?.document === docD)
    }

    // MARK: - A1.3 closeOtherTabs 单栏隔离、F-04 关闭保护、loading 保栏、rename & trash

    @Test func closeOtherTabsOnlyAffectsOwningPaneAndPreservesLoadingAndRenamePersistence() async throws {
        let fixture = try await MultiPaneFixture(notes: [
            "A.md": "# A\n",
            "B.md": "# B\n",
            "C.md": "# C\n",
            "D.md": "# D\n",
        ])
        defer { Task { await fixture.cleanup() } }
        let ws = fixture.workspace
        try await fixture.openAndWait(["A.md", "B.md", "C.md", "D.md"])
        #expect(ws.splitTabRight("C.md", availableWidth: 1200))
        #expect(ws.moveTab("D.md", toPane: ws.panes[1].id))
        // Pane 0: [A, B], Pane 1: [C, D]
        #expect(ws.panes[0].tabPaths == ["A.md", "B.md"])
        #expect(ws.panes[1].tabPaths == ["C.md", "D.md"])

        // 仅关 Pane 0 的其他标签（保留 A.md），Pane 1 的 [C, D] 必须完好无损
        ws.closeOtherTabs(keeping: "A.md")
        for _ in 0..<100 where ws.tabs.contains(where: { $0.path == "B.md" }) || ws.preparingClose {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(ws.panes.count == 2)
        #expect(ws.panes[0].tabPaths == ["A.md"])
        #expect(ws.panes[1].tabPaths == ["C.md", "D.md"])

        // F-04 未保存保护：模拟不可写，取消后标签仍在
        let urlC = fixture.vault.appendingPathComponent("C.md")
        let docC = try #require(ws.tabs.first(where: { $0.path == "C.md" })?.document)
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: urlC.path)
        let recoveryDir = fixture.cache.appendingPathComponent("recovery")
        try FileManager.default.createDirectory(at: recoveryDir, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: recoveryDir.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: recoveryDir.path)
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: urlC.path)
        }
        docC.edited(range: NSRange(location: 0, length: 0), replacement: "unsaved ")
        var promptedPaths: [String] = []
        ws.promptUnsaved = { paths, _ in
            promptedPaths = paths
            return .cancel
        }
        ws.closeOtherTabs(keeping: "D.md")
        for _ in 0..<120 where ws.preparingClose {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(promptedPaths == ["C.md"])
        #expect(ws.panes[1].tabPaths == ["C.md", "D.md"])

        // 放弃修改后允许安全关闭
        ws.promptUnsaved = { _, _ in .discard }
        ws.closeOtherTabs(keeping: "D.md")
        for _ in 0..<120 where ws.preparingClose || ws.tabs.contains(where: { $0.path == "C.md" }) {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(ws.panes[1].tabPaths == ["D.md"])

        // applyRename 更新多栏路径并持久化到 UserDefaults
        let renamedEntry = TreeEntry(path: "D-renamed.md", parent: "", name: "D-renamed.md", directory: false)
        _ = ws.applyRename(oldPath: "D.md", entry: renamedEntry)
        #expect(ws.panes[1].tabPaths == ["D-renamed.md"])
        #expect(ws.panes[1].selected == "D-renamed.md")
        let persisted = try #require(NotePanesStore.load(windowID: ws.panePersistenceID, userDefaults: fixture.userDefaults))
        #expect(persisted.panes.map(\.tabs) == [["A.md"], ["D-renamed.md"]])

        // discardTabForTrash 移除并折叠空栏
        ws.discardTabForTrash("D-renamed.md")
        #expect(ws.panes.count == 1)
        #expect(ws.panes[0].tabPaths == ["A.md"])
        #expect(ws.selected == "A.md")

        // commitClosingTabs 保留仍在加载中的标签在原分栏，不误迁至 panes[0]
        let loadingTab = NoteTab(path: "LoadingInPane2.md", loading: true)
        ws.tabs.append(loadingTab)
        #expect(ws.splitTabRight("LoadingInPane2.md", availableWidth: 1200))
        ws.openNote("B.md", in: ws.panes[1].id)
        try await fixture.waitLoads()
        #expect(ws.panes[1].tabPaths == ["LoadingInPane2.md", "B.md"])
        ws.closeOtherTabs(keeping: "B.md")
        for _ in 0..<100 where ws.preparingClose {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(ws.panes[1].tabPaths.contains("LoadingInPane2.md"))
        #expect(!ws.panes[0].tabPaths.contains("LoadingInPane2.md"))
    }

    // MARK: - A1.4 UserDefaults 重启往返恢复与首窗 ID 同步 & 旧会话兼容

    @Test func panePersistenceRoundtripsAcrossRealApplicationRestartAndSupportsLegacySessions() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m33b-persist-\(UUID().uuidString)", isDirectory: true)
        let vault = dir.appendingPathComponent("vault", isDirectory: true)
        let config = dir.appendingPathComponent("config", isDirectory: true)
        let cache = dir.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: config, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        for name in ["Alpha.md", "Beta.md", "Gamma.md"] {
            try Data("# \(name)\n".utf8).write(to: vault.appendingPathComponent(name))
        }
        let suiteName = "app.hortus.tests.m33b.persist.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer {
            defaults.removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: dir)
        }

        // Session 1: 建立双栏与自定义比例并持久化会话（正常启动参数，允许写入会话与分栏状态）
        let core1 = try WorkspaceCore.inDirectories(config: config.path, cache: cache.path)
        let app1 = ApplicationWorkspace(userDefaults: defaults)
        await app1.start(arguments: ["Hortus"], core: core1)
        await app1.openFolder(vault.path, source: app1.initial.workspace)
        let ws1 = app1.initial.workspace
        for _ in 0..<120 where ws1.scanning { try await Task.sleep(for: .milliseconds(15)) }
        for name in ["Alpha.md", "Beta.md", "Gamma.md"] { ws1.openNote(name) }
        for _ in 0..<120 where ws1.tabs.contains(where: \.loading) { try await Task.sleep(for: .milliseconds(15)) }
        #expect(ws1.splitTabRight("Gamma.md", availableWidth: 1200))
        ws1.focusPane(ws1.panes[0].id, selecting: "Beta.md")
        ws1.updatePaneRatios([0.35, 0.65])
        let savedWindowID = app1.initial.id
        let savedFocusedPaneID = ws1.focusedPaneID
        await app1.persistSession()
        await app1.detach(ws1)

        // Session 2: 全新 ApplicationWorkspace 复用 initial 恢复 -> record.id 与 panePersistenceID 必须对齐且完整恢复 2 栏
        let core2 = try WorkspaceCore.inDirectories(config: config.path, cache: cache.path)
        let app2 = ApplicationWorkspace(userDefaults: defaults)
        #expect(app2.initial.id != savedWindowID)
        await app2.start(arguments: ["Hortus"], core: core2)
        let ws2 = app2.initial.workspace
        for _ in 0..<120 where ws2.tabs.contains(where: \.loading) { try await Task.sleep(for: .milliseconds(15)) }
        #expect(app2.initial.id == savedWindowID)
        #expect(ws2.panePersistenceID == savedWindowID)
        #expect(ws2.panes.count == 2)
        #expect(ws2.panes[0].tabPaths == ["Alpha.md", "Beta.md"])
        #expect(ws2.panes[0].selected == "Beta.md")
        #expect(ws2.panes[1].tabPaths == ["Gamma.md"])
        #expect(ws2.panes[1].selected == "Gamma.md")
        #expect(ws2.focusedPaneID == savedFocusedPaneID)
        #expect(ws2.selected == "Beta.md")
        #expect(abs(ws2.panes[0].ratio - 0.35) < 0.01)
        #expect(abs(ws2.panes[1].ratio - 0.65) < 0.01)
        await app2.detach(ws2)

        // Session 3: 清空 UserDefaults 模拟旧会话无分栏记录 -> 平滑恢复为单栏
        defaults.removeObject(forKey: NotePanesStore.defaultsKey)
        let core3 = try WorkspaceCore.inDirectories(config: config.path, cache: cache.path)
        let app3 = ApplicationWorkspace(userDefaults: defaults)
        await app3.start(arguments: ["Hortus"], core: core3)
        let ws3 = app3.initial.workspace
        for _ in 0..<120 where ws3.tabs.contains(where: \.loading) { try await Task.sleep(for: .milliseconds(15)) }
        #expect(ws3.panes.count == 1)
        #expect(ws3.panes[0].tabPaths == ["Alpha.md", "Beta.md", "Gamma.md"])
        #expect(ws3.selected == "Beta.md")
        await app3.detach(ws3)
    }

    // MARK: - A2 原生 AppKit 嵌套分栏、拖拽 260 pt 下限、顶栏每栏坐标对齐与溢出菜单

    @Test func nativeNoteSplitViewAndToolbarRailsAlignWithoutSeamCrossingOrOverlap() async throws {
        TestWindowSupport.ensureBackgroundHost()
        var notes: [String: String] = [:]
        for i in 1...14 {
            notes["Note\(i).md"] = "# Note \(i)\n\n## Section \(i)\n\nParagraph content for note \(i).\n"
        }
        notes["Diagram.mmd"] = "flowchart LR\n  A --> B\n"
        let fixture = try await MultiPaneFixture(notes: notes)
        defer { Task { await fixture.cleanup() } }
        let ws = fixture.workspace
        let layout = fixture.record.layout
        let shell = fixture.application.vaultController(for: fixture.record)
        let window = try #require(shell.window)
        defer { window.close() }
        let noteSplit = try #require(shell.splitController.noteSplitController)

        layout.visible = [.left: true, .right: true]
        layout.size = [.left: 240, .right: 240]
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1380, height: 760))
        try await fixture.openAndWait(["Note1.md", "Note2.md", "Note3.md"])
        try await settle(window, ms: 340)

        // 单栏回归：零焦点圆点，全部宿主 sizingOptions == []
        let singleMetrics = M33bInspection.measureMultiPane(
            window: window, workspace: ws, layout: layout, noteSplit: noteSplit
        )
        #expect(singleMetrics["pane_count"] as? Int == 1)
        #expect(singleMetrics["focus_dot_count"] as? Int == 0)
        #expect(singleMetrics["hosting_sizing_all_empty"] as? Bool == true)
        #expect(singleMetrics["window_constraints_reported"] as? Int == 0)
        #expect(shell.splitController.hostingSizingOptions == [[], [], []])

        // 拆出 2 栏并验证顶栏每栏标签轨严格位于对应正文分栏水平区间内，且仅焦点栏有 1 枚焦点圆点
        #expect(ws.splitTabRight("Note3.md"))
        try await settle(window, ms: 380)
        #expect(noteSplit.splitViewItems.count == 2)
        #expect(noteSplit.hostingSizingOptions == [[], []])
        #expect(shell.splitController.hostingSizingOptions == [[], [], [], []])

        let twoPaneMetrics = M33bInspection.measureMultiPane(
            window: window, workspace: ws, layout: layout, noteSplit: noteSplit
        )
        #expect(twoPaneMetrics["pane_count"] as? Int == 2)
        #expect(twoPaneMetrics["crosses_seam"] as? Bool == false)
        #expect(twoPaneMetrics["overlaps_source_mode"] as? Bool == false)
        #expect(twoPaneMetrics["overlaps_read_edit"] as? Bool == false)
        #expect(twoPaneMetrics["focus_dot_count"] as? Int == 1)
        #expect(twoPaneMetrics["window_constraints_reported"] as? Int == 0)
        #expect(twoPaneMetrics["toolbar_overflow_button_visible"] as? Bool == false)
        #expect((twoPaneMetrics["pane_rails"] as? [[String: Any]])?.count == 2)

        // 拖拽正文内部分隔线：遵循 260 pt 下限且松手后将新比例写回 Workspace（修复 v1 captureRatio 死代码）
        let nativeNoteSplit = try #require(noteSplit.splitView as? HortusSplitView)
        let firstNotePaneView = try #require(nativeNoteSplit.arrangedSubviews.first)
        let seamX = firstNotePaneView.frame.maxX
        let seamPoint = nativeNoteSplit.convert(NSPoint(x: seamX, y: nativeNoteSplit.bounds.midY), to: nil)
        let downEvent = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: seamPoint, modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            eventNumber: 1, clickCount: 1, pressure: 1
        ))
        // 验证 constrainSplitPosition 拒绝拖到 260 pt 以下
        let clampedLow = noteSplit.splitView(nativeNoteSplit, constrainSplitPosition: 100, ofSubviewAt: 0)
        #expect(clampedLow >= NoteSplitPolicy.minPaneWidth - 0.5)

        try #require(ws.panes.count >= 2)
        let ratioBefore = ws.panes[0].ratio
        nativeNoteSplit.trackMouseDown(with: downEvent) {
            #expect(noteSplit.isUserDraggingDivider)
            nativeNoteSplit.setPosition(300, ofDividerAt: 0)
        }
        #expect(!noteSplit.isUserDraggingDivider)
        try await settle(window, ms: 260)
        #expect(abs(ws.panes[0].ratio - ratioBefore) > 0.02, "松手后必须写回拖拽后的新栏宽比例")

        // 拆出 3 栏 + .iconAndLabel 模式验证零跨缝、零重叠、零约束告警
        #expect(ws.splitTabRight("Note2.md"))
        fixture.application.applyShowToolbarLabels(true)
        try await settle(window, ms: 380)
        let threePaneLabels = M33bInspection.measureMultiPane(
            window: window, workspace: ws, layout: layout, noteSplit: noteSplit
        )
        #expect(threePaneLabels["pane_count"] as? Int == 3)
        #expect(threePaneLabels["crosses_seam"] as? Bool == false)
        #expect(threePaneLabels["overlaps_source_mode"] as? Bool == false)
        #expect(threePaneLabels["overlaps_read_edit"] as? Bool == false)
        #expect(threePaneLabels["window_constraints_reported"] as? Int == 0)
        #expect(threePaneLabels["toolbar_overflow_button_visible"] as? Bool == false)
        fixture.application.applyShowToolbarLabels(false)

        // 极端缩窗至 900 pt（3 栏）：平滑让步不弹大窗口、零约束冲突
        window.setFrame(NSRect(x: 60, y: 60, width: 900, height: 680), display: true)
        try await settle(window, ms: 320)
        #expect(abs(window.frame.width - 900) <= 1.0)
        let shrunkMetrics = M33bInspection.measureMultiPane(
            window: window, workspace: ws, layout: layout, noteSplit: noteSplit
        )
        #expect(shrunkMetrics["window_constraints_reported"] as? Int == 0)

        // 折叠侧栏 + 2 栏多标签溢出（每栏 7 个标签，7×56+6×2+6 = 410 pt > 每栏可用轨宽）：每栏独立 >= 56 pt + 各自 ▾ 菜单仅列本栏标签
        ws.closeTab("Note2.md")
        for _ in 0..<80 where ws.tabs.contains(where: { $0.path == "Note2.md" }) {
            try await Task.sleep(for: .milliseconds(15))
        }
        layout.visible = [.left: false, .right: false]
        ws.updatePaneRatios([0.5, 0.5])
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 960, height: 700))
        try #require(ws.panes.count >= 2)
        ws.focusPane(ws.panes[0].id)
        try await fixture.openAndWait(["Note4.md", "Note5.md", "Note6.md", "Note7.md", "Note8.md", "Note9.md"])
        ws.focusPane(ws.panes[1].id)
        try await fixture.openAndWait(["Note10.md", "Note11.md", "Note12.md", "Note13.md", "Note14.md"])
        #expect(ws.moveTab("Note9.md", toPane: ws.panes[1].id))
        #expect(ws.panes[0].tabPaths.count == 6)
        #expect(ws.panes[1].tabPaths.count == 7)
        try await settle(window, ms: 380)
        let overflowMetrics = M33bInspection.measureMultiPane(
            window: window, workspace: ws, layout: layout, noteSplit: noteSplit
        )
        #expect(overflowMetrics["crosses_seam"] as? Bool == false)
        #expect(overflowMetrics["overlaps_source_mode"] as? Bool == false)
        #expect(overflowMetrics["overlaps_read_edit"] as? Bool == false)
        #expect((overflowMetrics["min_tab_slot_width"] as? CGFloat ?? 0) >= 55.5)

        let toolbarViews = (window.toolbar?.visibleItems ?? []).compactMap(\.view).flatMap(descendants)
        let pickers = toolbarViews.compactMap { $0 as? EditorTabPickerButton }
        #expect(pickers.count == 2)
        for picker in pickers {
            let pid = try #require(picker.paneID)
            let expectedTitles = ws.tabs(in: pid).map(\.title)
            #expect(picker.tabMenu().items.map(\.title) == expectedTitles)
        }
    }

    // MARK: - A3 焦点全链路路由、底部格式栏唯一、EditorFind / SendToTerminal / Agent 与拖拽保留撤销栈

    @Test func focusRoutingMenusAndSameWindowPlusM21TabDragPreserveDocumentAndUndoStack() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try await MultiPaneFixture(notes: [
            "Alpha.md": "# Alpha Heading\n\nAlpha line with [[Beta]].\n",
            "Beta.md": "# Beta Heading\n\nBeta body content.\n",
            "Diagram.mmd": "flowchart TD\n  Start --> End\n",
        ])
        defer { Task { await fixture.cleanup() } }
        let app = fixture.application
        let ws = fixture.workspace
        let shell = app.vaultController(for: fixture.record)
        let window = try #require(shell.window)
        defer { window.close() }
        let noteSplit = try #require(shell.splitController.noteSplitController)

        fixture.record.layout.visible = [.left: true, .right: true]
        fixture.record.layout.size = [.left: 240, .right: 260]
        TestWindowSupport.present(window)
        TestWindowSupport.setFrameFittingScreenHeight(window, origin: NSPoint(x: 60, y: 60), size: NSSize(width: 1380, height: 760))
        try await fixture.openAndWait(["Alpha.md", "Beta.md", "Diagram.mmd"])
        #expect(ws.splitTabRight("Beta.md"))
        try await settle(window, ms: 380)

        let docA = try #require(ws.tabs.first(where: { $0.path == "Alpha.md" })?.document)
        let docB = try #require(ws.tabs.first(where: { $0.path == "Beta.md" })?.document)
        let docMmd = try #require(ws.tabs.first(where: { $0.path == "Diagram.mmd" })?.document)

        // 两栏均切为 Markdown 编辑态 -> 必须仅焦点分栏显示唯一 1 条底部格式栏
        docA.reading = false
        docB.reading = false
        try #require(ws.panes.count >= 2)
        ws.focusPane(ws.panes[0].id, selecting: "Alpha.md")
        try await settle(window, ms: 400)

        let viewA = try #require(docA.mountedTextView)
        let viewB = try #require(docB.mountedTextView)
        #expect(viewA !== viewB)
        #expect(EditorFind.targetTextView(in: ws) === viewA)

        let contentViews1 = window.contentView.map(descendants) ?? []
        let formatBars1 = contentViews1.filter {
            $0.identifier?.rawValue.hasPrefix("format-toolbar-pane-") == true && !$0.isHiddenOrHasHiddenAncestor
        }
        #expect(formatBars1.count == 1)
        let formatBar1 = try #require(formatBars1.first)
        #expect(formatBar1.identifier?.rawValue == "format-toolbar-pane-" + ws.panes[0].id.uuidString)

        // 点击/聚焦栏 2 的 DiagramTextView -> 立即切焦至栏 2，格式栏、EditorFind、Agent 上下文全部切换至 Beta.md
        #expect(window.makeFirstResponder(viewB))
        try await settle(window, ms: 260)
        #expect(ws.focusedPaneID == ws.panes[1].id)
        #expect(ws.selected == "Beta.md")
        #expect(EditorFind.targetTextView(in: ws) === viewB)

        let contentViews2 = window.contentView.map(descendants) ?? []
        let formatBars2 = contentViews2.filter {
            $0.identifier?.rawValue.hasPrefix("format-toolbar-pane-") == true && !$0.isHiddenOrHasHiddenAncestor
        }
        #expect(formatBars2.count == 1)
        let formatBar2 = try #require(formatBars2.first)
        #expect(formatBar2.identifier?.rawValue == "format-toolbar-pane-" + ws.panes[1].id.uuidString)

        // 校验选区归属隔离：把未聚焦栏 1 的内嵌模拟视图作为 firstResponder，SendToTerminalSelection 绝不能误取旧栏选区
        let fakeEmbedded = DiagramTextView(frame: NSRect(x: 0, y: 0, width: 100, height: 40))
        fakeEmbedded.isEmbedded = true
        fakeEmbedded.embeddedTerminalSelection = { ("Alpha.md", "STALE", 1...1) }
        viewA.addSubview(fakeEmbedded)
        #expect(window.makeFirstResponder(fakeEmbedded))
        // 注意：回到栏 2 焦点后，栏 1 的 embedded 视图不应泄漏选区
        ws.focusPane(ws.panes[1].id, selecting: "Beta.md")
        viewB.setSelectedRange(NSRange(location: 0, length: 6))
        let sel = SendToTerminalSelection.current(in: ws, window: window)
        #expect(sel?.path == "Beta.md")
        fakeEmbedded.removeFromSuperview()

        // 切到栏 1 激活非 Markdown（Diagram.mmd）-> 顶栏唯一 </> 必须隐藏，切回 Markdown 重新显示
        ws.focusPane(ws.panes[0].id, selecting: "Diagram.mmd")
        try await settle(window, ms: 260)
        let hasSourceForMmd = window.toolbar?.items.contains { $0.itemIdentifier == ShellToolbarController.ItemID.sourceMode } ?? false
        #expect(!hasSourceForMmd)
        #expect(!ws.canToggleSourceMode)
        _ = docMmd

        ws.focusPane(ws.panes[1].id, selecting: "Beta.md")
        try await settle(window, ms: 260)
        let hasSourceForMd = window.toolbar?.items.contains { $0.itemIdentifier == ShellToolbarController.ItemID.sourceMode } ?? false
        #expect(hasSourceForMd)
        #expect(ws.canToggleSourceMode)

        // 验证统一右键菜单模型在 2 栏下包含 Split Right + Move to Split N + Close 系列
        let modelA = TabContextMenuModel.build(for: "Alpha.md", in: ws)
        #expect(modelA.canSplitRight)
        #expect(modelA.moveTargets.count == 1)
        let moveTargetA = try #require(modelA.moveTargets.first)
        #expect(moveTargetA.displayIndex == 2)
        #expect(modelA.canCloseOthers)

        let modelB = TabContextMenuModel.build(for: "Beta.md", in: ws)
        #expect(!modelB.canSplitRight, "仅 1 标签的分栏禁用 Split Right")
        #expect(!modelB.canCloseOthers, "仅 1 标签的分栏禁用 Close Other Tabs")
        #expect(modelB.moveTargets.count == 1)
        let moveTargetB = try #require(modelB.moveTargets.first)
        #expect(moveTargetB.displayIndex == 1)

        // 验证同窗拖拽右缘拆栏 & 跨栏拖入合并均保留同一 NoteDocument 与 NSUndoManager 撤销栈
        ws.focusPane(ws.panes[0].id, selecting: "Alpha.md")
        try await settle(window, ms: 240)
        let editViewA = try #require(docA.mountedTextView)
        #expect(editViewA.isEditable)
        editViewA.insertText("UNDO_ME ", replacementRange: NSRange(location: 0, length: 0))
        #expect(editViewA.string.hasPrefix("UNDO_ME "))
        #expect(editViewA.undoManager?.canUndo == true)

        // 1) 同窗拖至栏 2 右缘热区拆出第 3 栏
        let pane1Geom = try #require(noteSplit.paneGeometriesInWindow().last)
        let rightEdgeWindowPt = NSPoint(
            x: pane1Geom.frameInWindow.maxX - 30,
            y: pane1Geom.frameInWindow.midY
        )
        let rightEdgeScreenPt = window.convertPoint(toScreen: rightEdgeWindowPt)
        let payloadSplit = try #require(app.beginTabDrag(workspace: ws, path: "Alpha.md"))
        app.updateTabDrag(payloadSplit, at: rightEdgeScreenPt)
        #expect(ws.activeTabDropTarget == .splitRight(paneID: pane1Geom.paneID))
        let splitWindow = app.finishTabDrag(payloadSplit, at: rightEdgeScreenPt)
        #expect(splitWindow == nil)
        #expect(ws.activeTabDropTarget == nil)
        try #require(ws.panes.count == 3)
        #expect(ws.panes[2].tabPaths == ["Alpha.md"])
        try await settle(window, ms: 320)
        let movedViewA = try #require(docA.mountedTextView)
        #expect(movedViewA === editViewA, "同窗拆栏必须经 NoteText.Host.take 复用原编辑表面")
        #expect(movedViewA.string.hasPrefix("UNDO_ME "))
        #expect(movedViewA.undoManager?.canUndo == true)

        // 2) 同窗拖至栏 2 顶栏标签轨合并
        let geomsAfterSplit = noteSplit.paneGeometriesInWindow()
        try #require(geomsAfterSplit.count >= 2)
        let targetPane1 = geomsAfterSplit[1]
        let toolbarBand = try #require(shell.splitController.toolbarController?.editorTabsHostFrameInWindow)
        let railWindowPt = NSPoint(x: targetPane1.frameInWindow.midX, y: toolbarBand.midY)
        let railScreenPt = window.convertPoint(toScreen: railWindowPt)
        let payloadMerge = try #require(app.beginTabDrag(workspace: ws, path: "Alpha.md"))
        app.updateTabDrag(payloadMerge, at: railScreenPt)
        #expect(ws.activeTabDropTarget == .mergeIntoPane(paneID: targetPane1.paneID))
        _ = app.finishTabDrag(payloadMerge, at: railScreenPt)
        try #require(ws.panes.count == 2)
        #expect(ws.panes[1].tabPaths.contains("Alpha.md"))
        try await settle(window, ms: 320)
        let mergedViewA = try #require(docA.mountedTextView)
        #expect(mergedViewA === editViewA, "同窗跨栏合并必须保留原编辑表面与撤销栈")
        #expect(mergedViewA.undoManager?.canUndo == true)
        mergedViewA.undoManager?.undo()
        #expect(!mergedViewA.string.hasPrefix("UNDO_ME "))

        // 3) 拖出所有窗口外释放 -> M21 新建同库窗且同步 panes[0]
        let outsidePoint = NSPoint(x: -5000, y: -5000)
        let payloadOut = try #require(app.beginTabDrag(workspace: ws, path: "Alpha.md"))
        let tornOut = try #require(app.finishTabDrag(payloadOut, at: outsidePoint))
        #expect(tornOut.workspace.tabs.map(\.path) == ["Alpha.md"])
        let tornPane = try #require(tornOut.workspace.panes.first)
        #expect(tornOut.workspace.panes.count == 1)
        #expect(tornPane.tabPaths == ["Alpha.md"])
        #expect(tornPane.selected == "Alpha.md")
        #expect(tornOut.workspace.selected == "Alpha.md")
        #expect(tornOut.workspace.tabs.first?.document === docA)
    }

    // MARK: - A3 文件树右键菜单 Open in New Split 启用态校验

    @Test func fileTreeContextMenuEnablesOpenInNewSplitForEmptySingleAndRejectsWhenTooNarrow() async throws {
        let fixture = try await MultiPaneFixture(notes: [
            "First.md": "# First\n",
            "Second.md": "# Second\n",
        ])
        defer { Task { await fixture.cleanup() } }
        let ws = fixture.workspace
        let coordinator = FileTree.Coordinator(workspace: ws)
        let outline = DrawingOutlineView()
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.dataSource = coordinator
        outline.delegate = coordinator
        outline.frame = NSRect(x: 0, y: 0, width: 220, height: 200)
        coordinator.update(outline, version: ws.treeVersion, selected: nil, root: ws.root)

        let firstRow = outline.row(forItem: coordinator.nodes["First.md"])
        let secondRow = outline.row(forItem: coordinator.nodes["Second.md"])
        #expect(firstRow >= 0 && secondRow >= 0)

        func menuForRow(_ row: Int) throws -> NSMenu {
            let rect = outline.rect(ofRow: row)
            let location = outline.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil)
            let event = try #require(NSEvent.mouseEvent(
                with: .rightMouseDown, location: location,
                modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                eventNumber: 0, clickCount: 1, pressure: 0
            ))
            return try #require(coordinator.menu(for: event, outline: outline))
        }

        // 空工作区：Open in New Split 必须启用
        ws.liveAvailableSplitWidth = { 800 }
        let emptyMenu = try menuForRow(firstRow)
        let emptyItem = try #require(emptyMenu.items.first { $0.title == L10n.string("Open in New Split") })
        #expect(emptyItem.isEnabled)

        // 单标签工作区且宽够：对未开笔记 Second.md 必须启用
        try await fixture.openAndWait(["First.md"])
        let singleWideMenu = try menuForRow(secondRow)
        let singleWideItem = try #require(singleWideMenu.items.first { $0.title == L10n.string("Open in New Split") })
        #expect(singleWideItem.isEnabled)

        // 宽不足（< 521 pt）：对未开笔记 Second.md 禁用
        ws.liveAvailableSplitWidth = { 420 }
        let narrowMenu = try menuForRow(secondRow)
        let narrowItem = try #require(narrowMenu.items.first { $0.title == L10n.string("Open in New Split") })
        #expect(!narrowItem.isEnabled)
    }
}
