import Foundation

#if DEBUG
import AppKit
import CoreGraphics
import Darwin
import Foundation
import HortusCore

/// Agent 启动、快照闭锁、多标签与恢复的真实窗口自检。
/// 只在 Debug 构建里存在；Release 可执行文件不包含这些参数。
@MainActor
enum AgentInspection {
    /// 另一窗口写入检查使用的完整布局与会话 JSON。
    private nonisolated static let persistedLayoutJSON = """
    {"regions":{"left":{"groups":[{"id":"1","tabs":["files","search","tags"],"selected":"files"}],"size":260.0},"right":{"groups":[{"id":"2","tabs":["outline","backlinks"],"selected":"outline"}],"size":250.0},"bottom":{"groups":[{"id":"3","tabs":["terminal","changes"],"selected":"terminal"}],"size":230.0}}}
    """
    private nonisolated static let emptySessionJSON = """
    {"diagrams":[],"last_vault":null,"recent":[],"windows":[],"default_visible":{}}
    """
    private static func argument(_ name: String, in arguments: [String]) -> String? {
        arguments.first { $0.hasPrefix("--\(name)=") }.map { String($0.dropFirst(name.count + 3)) }
    }

    private static func wait(seconds: Double, until description: String, _ condition: () -> Bool) async throws {
        let deadline = ProcessInfo.processInfo.systemUptime + seconds
        while !condition() {
            guard ProcessInfo.processInfo.systemUptime < deadline else {
                throw NSError(domain: "Hortus.AgentInspection", code: 1,
                              userInfo: [NSLocalizedDescriptionKey: "等待超时（\(seconds) s）：\(description)"])
            }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    private static func screen(_ tab: TerminalTab) -> String {
        guard let view = tab.session.inspectionView else { return "" }
        return view.visibleRowsText(0..<view.terminalDimensions.rows).joined(separator: "\n")
    }

    /// 跨区后终端宽度变化会重排尾随空格；比较实际文字而不是列宽。
    private static func normalizedText(_ text: String) -> String {
        text.split(separator: "\n", omittingEmptySubsequences: false)
            .map { $0.replacingOccurrences(of: " +$", with: "", options: .regularExpression) }
            .joined(separator: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func normalizedScreen(_ tab: TerminalTab) -> String { normalizedText(screen(tab)) }

    /// 去掉所有空白后比较：跨区重排只改变折行，不改变终端里已有的文字。
    private static func collapsedText(_ text: String) -> String {
        text.filter { !$0.isWhitespace }
    }

    private static func collapsedScreen(_ tab: TerminalTab) -> String { collapsedText(screen(tab)) }

    private static func waitShell(_ tab: TerminalTab, seconds: Double = 20) async throws {
        try await wait(seconds: seconds, until: "shell \(tab.title) 启动") {
            tab.session.state == .running && tab.session.inspectionShellPid > 0 && tab.session.inspectionViewAttached
        }
    }

    private static func currentDirectory(_ pid: pid_t) -> String? {
        var info = proc_vnodepathinfo()
        let size = Int32(MemoryLayout<proc_vnodepathinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &info, size) == size else { return nil }
        return withUnsafeBytes(of: info.pvi_cdir.vip_path) {
            String(cString: $0.bindMemory(to: CChar.self).baseAddress!)
        }
    }

    private static func normalizedPath(_ path: String?) -> String {
        guard let path, !path.isEmpty else { return "" }
        return URL(fileURLWithPath: path).resolvingSymlinksInPath().path
    }

    #if DEBUG
    private static func dragTool(_ tool: ToolID, to region: Region, layout: Layout, window: NSWindow,
                                 step: String) async throws -> Bool {
        let groups = layout.availableGroups(in: region)
        DragInspection.note("target_lookup", [
            "region": region.rawValue,
            "groups": groups.count,
            "visible": layout.visible[region] ?? false,
            "shown": layout.isShown(region),
        ])
        guard let group = groups.first else { return false }
        DragInspection.note("target_group", ["group": group.id.uuidString, "tabs": group.tabs.map(\.id)])
        let sourceGroup = layout.group(containing: tool)?.id
        return try await ToolDragInspection.drag(
            from: tool.probeName,
            to: "group-tabs-\(group.id.uuidString)",
            containedIn: sourceGroup.map { "group-tabs-\($0.uuidString)" },
            window: window, step: step)
    }

    private static func dragTerminal(_ tab: TerminalTab, to region: Region, layout: Layout, window: NSWindow,
                                     step: String) async throws -> Bool {
        try await dragTool(.terminal(tab.id), to: region, layout: layout, window: window, step: step)
    }

    /// 拖动结束必须由明确状态确认：拖动会话收起，且目标区域已经生效。
    private static func waitDrag(_ description: String, layout: Layout, region: Region?, tool: ToolID) async throws {
        try await wait(seconds: 3, until: description + "：拖动状态收起") { layout.dragging == nil }
        if let region {
            try await wait(seconds: 3, until: description + "：落点 " + region.rawValue) {
                layout.region(containing: tool) == region
            }
        }
        DragInspection.note("region_after", [
            "region": layout.region(containing: tool)?.rawValue ?? "nil",
            "dragging": layout.dragging?.id ?? "nil",
        ])
    }
    #endif

    private static func alive(_ pid: pid_t) -> Bool { pid > 0 && kill(pid, 0) == 0 }

    private static func scratch(_ directory: String?) -> [String: Any] {
        guard let directory else { return [:] }
        let url = URL(fileURLWithPath: directory)
        var result: [String: Any] = [:]
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory)) ?? []
        for name in names.sorted() {
            if let value = try? String(contentsOf: url.appendingPathComponent(name), encoding: .utf8) {
                result[name] = value
            }
        }
        return result
    }

    private static func sessions(_ workspace: Workspace, all: Bool = false) -> [[String: Any]] {
        guard let core = workspace.core else { return [] }
        let records = (try? core.listAgentSessions(vault: all ? nil : workspace.root)) ?? []
        return records.map { record in
            [
                "id": record.id,
                "vault": record.vault,
                "state": record.state,
                "snapshot_path": record.snapshotPath,
                "created_at_ms": record.createdAtMs,
                "started_at_ms": record.startedAtMs ?? -1,
                "ended_at_ms": record.endedAtMs ?? -1,
                "entries": record.entries,
                "bytes": record.bytes,
                "method": record.method,
                "error": record.error ?? "",
            ]
        }
    }

    private static func tabStates(_ controller: TerminalController) -> [[String: Any]] {
        controller.inspectionTabStates()
    }

    private static func send(_ tab: TerminalTab, _ text: String) {
        tab.session.inspectionSend(text + "\r")
    }

    /// 假 Agent 的写入相对 exec 是异步的；读到 argv 之前不能判定证据缺失。
    private static func waitScratch(_ directory: String?, seconds: Double = 10) async throws {
        guard let directory else { return }
        let marker = URL(fileURLWithPath: directory).appendingPathComponent("argc")
        try await wait(seconds: seconds, until: "假 Agent 写入 argv") {
            FileManager.default.fileExists(atPath: marker.path)
        }
    }

    private static func ensureShell(_ controller: TerminalController) async throws -> TerminalTab {
        if controller.shellTabs.isEmpty { controller.newShellTab() }
        guard let tab = controller.shellTabs.first else { throw CocoaError(.coderValueNotFound) }
        try await waitShell(tab)
        return tab
    }

    static func run(workspace: Workspace, layout: Layout, arguments: [String]) async throws -> [String: Any] {
        let mode = argument("agent-mode", in: arguments) ?? "history"
        if mode.hasPrefix("review-") {
            return try await ReviewInspection.run(workspace: workspace, layout: layout,
                                                  arguments: arguments, mode: mode)
        }
        if mode.hasPrefix("rollback-") {
            return try await RollbackInspection.run(workspace: workspace, layout: layout,
                                                    arguments: arguments, mode: mode)
        }
        if mode == "panel-demo-snapshots" {
            return try await runPanelDemoSnapshots(workspace: workspace, layout: layout, arguments: arguments)
        }
        if mode == "m28-demo-snapshots" {
            return try await runM28DemoSnapshots(workspace: workspace, layout: layout, arguments: arguments)
        }
        if mode == "m28-v2-demo-snapshots" {
            return try await runM28V2DemoSnapshots(workspace: workspace, layout: layout, arguments: arguments)
        }
        if mode == "m30-demo-snapshots" {
            return try await runM30DemoSnapshots(workspace: workspace, layout: layout, arguments: arguments)
        }
        if mode == "readme-agent-snapshots" {
            return try await runReadmeAgentSnapshots(workspace: workspace, layout: layout, arguments: arguments)
        }
        if mode == "agent-hist-01-snapshots" {
            return try await runAgentHist01Snapshots(workspace: workspace, layout: layout, arguments: arguments)
        }
        let controller = workspace.terminals
        workspace.showTerminal()
        var result: [String: Any] = ["mode": mode, "root": workspace.root ?? ""]

        switch mode {
        case "history":
            result["app_start_recovered"] = workspace.application?.recoveredSessions ?? 0
            result["recovered"] = (try? workspace.core?.recoverAgentSessions()) ?? 0
            result["sessions"] = sessions(workspace, all: true)
            result["tabs"] = tabStates(controller)

        case "tabs":
            let first = try await ensureShell(controller)
            guard let second = controller.newShellTab() else { throw CocoaError(.coderValueNotFound) }
            try await waitShell(second)
            send(first, "printf 'HORTUS_SESSION_ENV=%s\\n' \"${HORTUS_AGENT_SESSION-unset}\"")
            try await wait(seconds: 10, until: "普通 shell 不继承 Agent 会话标识") {
                screen(first).contains("HORTUS_SESSION_ENV=unset")
            }
            send(first, "printf 'HORTUS_TAB_ONE\\n'")
            send(second, "printf 'HORTUS_TAB_TWO\\n'")
            try await wait(seconds: 10, until: "两个 shell 输出各自标记") {
                screen(first).contains("HORTUS_TAB_ONE") && screen(second).contains("HORTUS_TAB_TWO")
            }
            let firstPid = first.session.inspectionShellPid
            let secondPid = second.session.inspectionShellPid
            let firstBuffer = screen(first)
            let secondBuffer = screen(second)
            result["shell_pids"] = [Int(firstPid), Int(secondPid)]
            result["shell_cwds"] = [currentDirectory(firstPid) ?? "", currentDirectory(secondPid) ?? ""]
            result["buffers_distinct"] = firstBuffer != secondBuffer
                && firstBuffer.contains("HORTUS_TAB_ONE") && !firstBuffer.contains("HORTUS_TAB_TWO")

            // 切换标签不重启进程、不清空 scrollback。
            controller.select(first)
            try await Task.sleep(for: .milliseconds(150))
            controller.select(second)
            try await Task.sleep(for: .milliseconds(150))
            result["switch_pids"] = [Int(first.session.inspectionShellPid), Int(second.session.inspectionShellPid)]
            result["switch_markers"] = screen(first).contains("HORTUS_TAB_ONE")
                && screen(second).contains("HORTUS_TAB_TWO")
                && screen(first).count >= firstBuffer.count * 8 / 10
                && screen(second).count >= secondBuffer.count * 8 / 10

            // 停靠移动只复用视图，不重启进程。
            layout.moveToRegion(.terminal(first.id), .left)
            try await Task.sleep(for: .milliseconds(300))
            layout.moveToRegion(.terminal(first.id), .right)
            try await Task.sleep(for: .milliseconds(300))
            result["dock_pids"] = [Int(first.session.inspectionShellPid), Int(second.session.inspectionShellPid)]
            result["dock_markers"] = screen(first).contains("HORTUS_TAB_ONE")
                && screen(second).contains("HORTUS_TAB_TWO")
                && screen(first).count >= firstBuffer.count * 8 / 10
                && screen(second).count >= secondBuffer.count * 8 / 10

            // 关闭一个标签只终止它自己的进程组。
            await controller.close(second)
            try await Task.sleep(for: .milliseconds(300))
            result["closed_tab_pid"] = Int(secondPid)
            result["closed_dead"] = !alive(secondPid)
            result["other_shell_alive"] = alive(firstPid) && first.session.inspectionShellPid == firstPid
            result["tabs"] = tabStates(controller)
            result["sessions"] = sessions(workspace)
            result["shell_cwds_after"] = [currentDirectory(firstPid) ?? ""]
            result["buffers_after_close"] = screen(first).contains("HORTUS_TAB_ONE")
            controller.select(first)
            try await Task.sleep(for: .milliseconds(150))

        case "two-windows":
            guard let secondVault = argument("agent-second-vault", in: arguments),
                  let application = workspace.application,
                  let firstRecord = application.records.first(where: { $0.workspace === workspace })
            else { throw CocoaError(.coderValueNotFound) }
            let firstTab = try await ensureShell(controller)
            guard let firstExtra = controller.newShellTab() else { throw CocoaError(.coderValueNotFound) }
            try await waitShell(firstExtra)
            await workspace.openFolder(secondVault)
            guard let secondRecord = application.records.first(where: { $0.workspace !== workspace && $0.workspace.root != nil })
            else { throw CocoaError(.coderValueNotFound) }
            let secondWorkspace = secondRecord.workspace
            secondWorkspace.showTerminal()
            application.activate(secondRecord)
            try await Task.sleep(for: .milliseconds(300))
            let secondFirst = try await ensureShell(secondWorkspace.terminals)
            guard let secondExtra = secondWorkspace.terminals.newShellTab() else { throw CocoaError(.coderValueNotFound) }
            try await waitShell(secondExtra)
            let tabs = [firstTab, firstExtra, secondFirst, secondExtra]
            let pids = tabs.map(\.session.inspectionShellPid)
            let expectedRoots = [workspace.root ?? "", workspace.root ?? "",
                                 secondWorkspace.root ?? "", secondWorkspace.root ?? ""]
            for (pid, root) in zip(pids, expectedRoots) {
                try await wait(seconds: 10, until: "shell cwd 切到库根") {
                    normalizedPath(currentDirectory(pid)) == normalizedPath(root)
                }
            }
            result["pids"] = pids.map(Int.init)
            result["cwds"] = pids.map { currentDirectory($0) ?? "" }
            result["roots"] = [workspace.root ?? "", secondWorkspace.root ?? ""]
            result["distinct_pids"] = Set(pids).count == 4
            application.activate(firstRecord)
            try await Task.sleep(for: .milliseconds(200))
            await controller.close(firstExtra)
            try await Task.sleep(for: .milliseconds(300))
            result["closed_pid"] = Int(pids[1])
            result["closed_dead"] = !alive(pids[1])
            result["remaining_alive"] = [alive(pids[0]), alive(pids[2]), alive(pids[3])]
            result["tabs"] = tabStates(controller)

        case "data-inside-vault":
            guard let blocked = argument("agent-blocked-vault", in: arguments) else {
                throw CocoaError(.coderValueNotFound)
            }
            let first = try await ensureShell(controller)
            send(first, "printf 'HORTUS_SHELL_READY\\n'")
            try await wait(seconds: 10, until: "普通 shell 响应") {
                screen(first).contains("HORTUS_SHELL_READY")
            }
            await workspace.openFolder(blocked)
            try await Task.sleep(for: .milliseconds(500))
            result["error"] = workspace.error ?? ""
            result["sessions"] = sessions(workspace)
            result["tabs"] = tabStates(controller)
            result["shell_alive"] = alive(first.session.inspectionShellPid)
            result["shell_ran"] = screen(first).contains("HORTUS_SHELL_READY")

        default:
            throw NSError(domain: "Hortus.AgentInspection", code: 2,
                          userInfo: [NSLocalizedDescriptionKey: "未知 agent-mode \(mode)"])
        }
        return result
    }

    private static func findAgentMarkdownViews(in view: NSView) -> [AgentMarkdownContentView] {
        var found: [AgentMarkdownContentView] = []
        if let md = view as? AgentMarkdownContentView {
            found.append(md)
        }
        for sub in view.subviews {
            found.append(contentsOf: findAgentMarkdownViews(in: sub))
        }
        return found
    }

    /// 仅用于公开演示库的 M27b 浅/深视觉自证截图（绝对不触碰任何私人库或真实 CLI）。
    private static func runPanelDemoSnapshots(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        guard let outputDir = argument("agent-demo-output", in: arguments),
              let application = workspace.application,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
                ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.coderValueNotFound)
        }

        let fm = FileManager.default
        try fm.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let profiles: [StructuredAgentProfileInfo] = [
            StructuredAgentProfileInfo(
                id: "demo-acp",
                name: "Antigravity CLI",
                command: "agy",
                args: ["acp", "--stdio"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-omp",
                name: "OMP",
                command: "omp",
                args: ["--mode=acp"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-codex",
                name: "Codex",
                command: "codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")

        // 统一窗口与侧栏尺寸，打开公开演示笔记并展开右侧 Agent 面板。
        let targetHeight = min(980, (mainWindow.screen?.visibleFrame.height ?? 980) - 24)
        mainWindow.setContentSize(NSSize(width: 1340, height: max(860, targetHeight)))
        mainWindow.center()
        layout.visible[.left] = true
        layout.size[.left] = 210
        layout.visible[.right] = true
        layout.size[.right] = 380
        workspace.agentPanel.autoPreConnectEnabled = false
        workspace.showAgentPanel(selectingProfileID: "demo-codex")

        if let demoNote = argument("agent-demo-note", in: arguments) {
            workspace.openNote(demoNote)
        }
        try await wait(seconds: 10, until: "演示笔记加载完成") {
            !workspace.tabs.contains(where: \.loading) && workspace.current?.document?.mountedTextView != nil
        }

        let richReplyMarkdown = """
        ## Architecture Summary

        Reviewed [[Overview]] and #design. Inline: $E = mc^2$, [Hortus Docs](https://example.org/hortus).

        ```swift
        struct Key: Hashable { let hash: UInt64 }
        ```

        $$
        \\int_0^1 x^2 \\, dx = \\frac{1}{3}
        $$

        | Layer | Role | Cost |
        | --- | --- | ---: |
        | Parser | AST | 1.2 ms |
        | Layout | TextKit | 2.4 ms |

        ```mermaid
        flowchart LR
          A[Parse] --> B[Native] --> C[View]
        ```
        """

        let panel = workspace.agentPanel
        let notePath = workspace.selected ?? "Architecture.md"
        let collapsedTrace = AgentTraceGroup(
            id: UUID(),
            steps: [
                .thought(AgentThoughtStep(
                    id: UUID(),
                    turnId: 1,
                    itemId: 1,
                    text: "Scanning vault structure and checking diagram blocks."
                )),
                .tool(AgentToolStep(
                    id: UUID(),
                    turnId: 1,
                    itemId: 2,
                    kind: "read",
                    title: "Read \(notePath)",
                    rawStatus: "completed",
                    statusTone: .done,
                    output: "# Architecture\nNative pipeline summary."
                )),
                .tool(AgentToolStep(
                    id: UUID(),
                    turnId: 1,
                    itemId: 3,
                    kind: "search",
                    title: "Resolve links for Overview",
                    rawStatus: "completed",
                    statusTone: .done,
                    output: "Overview.md"
                )),
            ],
            latestTitle: "Resolve links for Overview",
            finalized: true,
            userToggled: false,
            isExpanded: false
        )

        let richBadges = [
            AgentContextChip.activeNote(relpath: notePath).badge,
            AgentContextChip.selection(
                sourcePath: notePath,
                text: "Native text views own input, cursor, and undo.",
                lineRange: 3...4
            ).badge,
        ]
        let demoControls = AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.3-codex",
                    name: "gpt-5.3-codex",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                        AgentThoughtLevelOptionInfo(id: "high", name: "high", description: nil),
                        AgentThoughtLevelOptionInfo(id: "xhigh", name: "xhigh", description: nil),
                    ],
                    defaultThoughtLevelId: "high"
                ),
                AgentModelOptionInfo(
                    id: "gpt-5-mini",
                    name: "gpt-5-mini",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                    ],
                    defaultThoughtLevelId: "medium"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                AgentThoughtLevelOptionInfo(id: "high", name: "high", description: nil),
                AgentThoughtLevelOptionInfo(id: "xhigh", name: "xhigh", description: nil),
            ],
            currentModelId: "gpt-5.3-codex",
            currentThoughtLevelId: "high",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        )
        panel.phase = .ready
        panel.applySessionControls(demoControls)
        panel.timeline = [
            .user(AgentUserMessage(
                id: UUID(),
                text: "Summarize the rendering pipeline with a diagram and metrics table.",
                contextBadges: richBadges
            )),
            .traceGroup(collapsedTrace),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 10,
                text: richReplyMarkdown,
                meta: "gpt-5.3-codex · 142 in · 68 out",
                isStreaming: false
            )),
        ]
        panel.clearContextChips()
        panel.addActiveNoteChip(notePath)
        panel.composerText = ""

        func waitRichRendered() async throws -> [AgentMarkdownContentView] {
            var views: [AgentMarkdownContentView] = []
            try await wait(seconds: 15, until: "Agent 富文本渲染就绪") {
                guard let content = mainWindow.contentView else { return false }
                views = findAgentMarkdownViews(in: content)
                guard let first = views.first else { return false }
                return first.inspectionCodeBlockCount >= 1
                    && first.inspectionHasTable
                    && first.inspectionMathCount >= 2
                    && first.inspectionDiagramCount >= 1
                    && first.bounds.height > 120
            }
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(350))
            return views
        }

        // 1. 浅色模式：完整富文本 Agent 面板
        NSApp.appearance = NSAppearance(named: .aqua)
        InspectionWindowPolicy.present(mainWindow)
        try await Task.sleep(for: .milliseconds(400))
        let lightViews = try await waitRichRendered()
        let lightCodeBlocks = lightViews.first?.inspectionCodeBlockCount ?? 0
        let lightMathCount = lightViews.first?.inspectionMathCount ?? 0
        let lightDiagramCount = lightViews.first?.inspectionDiagramCount ?? 0
        let lightHasTable = lightViews.first?.inspectionHasTable ?? false
        let shot1 = URL(fileURLWithPath: outputDir).appendingPathComponent("01-agent-panel-light.png").path
        try await AppDelegate.snapshot(to: shot1, window: mainWindow)

        // 2. 深色模式：完整富文本 Agent 面板（同步验证深色输入框零灰底盒）
        NSApp.appearance = NSAppearance(named: .darkAqua)
        InspectionWindowPolicy.present(mainWindow)
        try await Task.sleep(for: .milliseconds(500))
        let darkViews = try await waitRichRendered()
        let darkCodeBlocks = darkViews.first?.inspectionCodeBlockCount ?? 0
        let darkMathCount = darkViews.first?.inspectionMathCount ?? 0
        let darkDiagramCount = darkViews.first?.inspectionDiagramCount ?? 0
        let darkHasTable = darkViews.first?.inspectionHasTable ?? false
        let shot2 = URL(fileURLWithPath: outputDir).appendingPathComponent("02-agent-panel-dark.png").path
        try await AppDelegate.snapshot(to: shot2, window: mainWindow)

        // 3. 深色模式窄栏（<= 290 pt）：纯盾牌图标收起 + 展开过程组 + 无卡片 3 控件审批行 + 上下文芯片
        layout.size[.right] = 285
        let expandedTrace = AgentTraceGroup(
            id: UUID(),
            steps: [
                .thought(AgentThoughtStep(
                    id: UUID(),
                    turnId: 2,
                    itemId: 1,
                    text: "Preparing a concise architecture update and verifying references.",
                    expanded: true
                )),
                .tool(AgentToolStep(
                    id: UUID(),
                    turnId: 2,
                    itemId: 2,
                    kind: "read",
                    title: "Read \(notePath)",
                    rawStatus: "completed",
                    statusTone: .done,
                    output: "## Pipeline\nPure in-memory preparation.",
                    expanded: false
                )),
                .tool(AgentToolStep(
                    id: UUID(),
                    turnId: 2,
                    itemId: 3,
                    kind: "edit",
                    title: "Update Overview.md",
                    rawStatus: "in_progress",
                    statusTone: .running,
                    output: "",
                    expanded: false
                )),
            ],
            latestTitle: "Update Overview.md",
            finalized: false,
            userToggled: true,
            isExpanded: true
        )
        let pendingApproval = AgentApprovalItem.make(
            approvalId: 42,
            turnId: 2,
            title: "write_note Overview.md",
            options: [
                AgentApprovalOptionInfo(kind: .allowOnce, label: L10n.string("Allow Once")),
                AgentApprovalOptionInfo(kind: .allowAlways, label: L10n.string("Always Allow")),
                AgentApprovalOptionInfo(kind: .rejectOnce, label: L10n.string("Deny")),
                AgentApprovalOptionInfo(kind: .rejectAlways, label: L10n.string("Deny")),
            ]
        )
        var resolvedApproval = AgentApprovalItem.make(
            approvalId: 41,
            turnId: 2,
            title: "read_note Architecture.md",
            options: [
                AgentApprovalOptionInfo(kind: .allowOnce, label: L10n.string("Allow Once")),
                AgentApprovalOptionInfo(kind: .rejectOnce, label: L10n.string("Deny")),
            ]
        )
        resolvedApproval.submittedOrResolved = true
        resolvedApproval.disposition = "allowed"

        panel.phase = .awaitingApproval
        panel.timeline = [
            .user(AgentUserMessage(
                id: UUID(),
                text: "Apply the architecture summary to Overview.md.",
                contextBadges: [AgentContextChip.activeNote(relpath: notePath).badge]
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 2,
                itemId: 10,
                text: "I will check [[Overview]] first and request confirmation before writing.",
                isStreaming: false
            )),
            .traceGroup(expandedTrace),
            .approval(resolvedApproval),
            .approval(pendingApproval),
        ]
        panel.clearContextChips()
        panel.addActiveNoteChip(notePath)
        panel.addSelectionChip(
            sourcePath: notePath,
            text: "Zero WebView across every client.",
            lineRange: 7...7
        )
        panel.composerText = ""
        try await Task.sleep(for: .milliseconds(550))
        mainWindow.layoutIfNeeded()
        mainWindow.displayIfNeeded()
        let shot3 = URL(fileURLWithPath: outputDir).appendingPathComponent("03-agent-panel-narrow-approval-dark.png").path
        try await AppDelegate.snapshot(to: shot3, window: mainWindow)

        // 4. 浅色模式：Master-Detail Settings -> Agent（已配置 2 项 + 本机已安装未添加 1 项，无默认蓝框）
        NSApp.appearance = NSAppearance(named: .aqua)
        try await Task.sleep(for: .milliseconds(250))
        let existingWindows = Set(NSApp.windows.map { ObjectIdentifier($0) })
        application.openSettings(tab: .agent)
        try await Task.sleep(for: .milliseconds(450))
        if !NSApp.windows.contains(where: {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existingWindows.contains(ObjectIdentifier($0))
                && !($0.delegate is VaultWindowController)
        }) {
            _ = NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
        }
        try await wait(seconds: 15, until: "设置窗口打开并加载 Agent 页") {
            guard let model = SettingsInspectionBridge.current, !model.loading else { return false }
            return NSApp.windows.contains {
                $0.isVisible && $0.styleMask.contains(.titled)
                    && !existingWindows.contains(ObjectIdentifier($0))
                    && !($0.delegate is VaultWindowController)
            }
        }
        if let settingsModel = SettingsInspectionBridge.current {
            settingsModel.tab = .agent
            settingsModel.agentProfiles = [
                EditableAgentProfile(
                    id: "demo-codex",
                    name: "Codex",
                    command: "/usr/local/bin/codex",
                    args: ["app-server", "--stdio"],
                    adapter: "codex",
                    homeMode: "native",
                    env: [:],
                    envUnset: [],
                    proxyMode: "follow",
                    proxyUrl: nil,
                    proxyProfile: nil
                ),
                EditableAgentProfile(
                    id: "demo-acp",
                    name: "Antigravity CLI",
                    command: "/usr/local/bin/agy",
                    args: ["acp", "--stdio"],
                    adapter: "acp",
                    homeMode: "native",
                    env: [:],
                    envUnset: [],
                    proxyMode: "follow",
                    proxyUrl: nil,
                    proxyProfile: nil
                ),
            ]
            settingsModel.agentDefaultProfile = "demo-codex"
            settingsModel.detectedAgents = [
                DetectedAgent(
                    id: "omp",
                    displayName: "OMP",
                    binaryName: "omp",
                    executable: "/usr/local/bin/omp",
                    adapter: "acp",
                    suggestedArgs: ["--mode=acp"]
                ),
            ]
            settingsModel.agentScanComplete = true
            settingsModel.selectProfile("demo-codex")
        }
        guard let settingsWindow = NSApp.windows.first(where: {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existingWindows.contains(ObjectIdentifier($0))
                && !($0.delegate is VaultWindowController)
        }) else {
            throw CocoaError(.fileWriteUnknown)
        }
        InspectionWindowPolicy.present(settingsWindow)
        try await Task.sleep(for: .milliseconds(400))
        if let settingsModel = SettingsInspectionBridge.current {
            settingsModel.probe = AgentProbeInfo(
                available: true,
                executable: "/usr/local/bin/codex",
                error: nil
            )
        }
        try await Task.sleep(for: .milliseconds(200))
        settingsWindow.layoutIfNeeded()
        settingsWindow.displayIfNeeded()
        let shot4 = URL(fileURLWithPath: outputDir).appendingPathComponent("04-settings-agent-light.png").path
        try await AppDelegate.snapshot(to: shot4, window: settingsWindow)

        // 4b. 深色模式：方案 A Settings -> Agent（重点验证全宽顶栏与左栏圆角卡片零穿透）
        NSApp.appearance = NSAppearance(named: .darkAqua)
        InspectionWindowPolicy.present(settingsWindow)
        try await Task.sleep(for: .milliseconds(450))
        settingsWindow.layoutIfNeeded()
        settingsWindow.displayIfNeeded()
        let shot4b = URL(fileURLWithPath: outputDir).appendingPathComponent("04b-settings-agent-dark.png").path
        try await AppDelegate.snapshot(to: shot4b, window: settingsWindow)
        settingsWindow.close()

        // 5. 浅色模式：空欢迎页（注入 12 条公开合成路径，验证严格仅显示前 6 条且左上角无蓝色焦点框）
        NSApp.appearance = NSAppearance(named: .aqua)
        try await Task.sleep(for: .milliseconds(250))
        await workspace.releaseDocuments()
        layout.visible[.left] = false
        layout.visible[.right] = false
        application.recent = (1...12).map { index in
            VaultState(
                path: "/tmp/hortus-demo/project-\(String(format: "%02d", index))",
                tabs: [],
                selected: nil,
                views: nil,
                visible: nil
            )
        }
        mainWindow.setContentSize(NSSize(width: 960, height: 740))
        mainWindow.center()
        InspectionWindowPolicy.present(mainWindow)
        try await Task.sleep(for: .milliseconds(550))
        mainWindow.layoutIfNeeded()
        mainWindow.displayIfNeeded()
        let shot5 = URL(fileURLWithPath: outputDir).appendingPathComponent("05-empty-welcome-recent-cap-light.png").path
        try await AppDelegate.snapshot(to: shot5, window: mainWindow)

        return [
            "mode": "panel-demo-snapshots",
            "shots": [shot1, shot2, shot3, shot4, shot4b, shot5],
            "welcome_recent_total": workspace.recent.count,
            "welcome_recent_displayed": WelcomeRecentFoldersPolicy.displayed(workspace.recent).count,
            "light_markdown_views": lightViews.count,
            "dark_markdown_views": darkViews.count,
            "light_code_blocks": lightCodeBlocks,
            "light_math_count": lightMathCount,
            "light_diagram_count": lightDiagramCount,
            "light_has_table": lightHasTable,
            "dark_code_blocks": darkCodeBlocks,
            "dark_math_count": darkMathCount,
            "dark_diagram_count": darkDiagramCount,
            "dark_has_table": darkHasTable,
        ]
    }

    /// 仅用于公开演示库的 M28 视觉自证（6 张 2x Retina PNG，绝不触碰任何私人库或真实 CLI）。
    private static func runM28DemoSnapshots(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        guard let outputDir = argument("agent-demo-output", in: arguments),
              let application = workspace.application,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
                ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.coderValueNotFound)
        }

        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let profiles: [StructuredAgentProfileInfo] = [
            StructuredAgentProfileInfo(
                id: "demo-codex",
                name: "Codex",
                command: "/usr/local/bin/hortus-demo-codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-omp",
                name: "OMP",
                command: "/usr/local/bin/hortus-demo-omp",
                args: ["--mode=acp"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        workspace.agentPanel.autoPreConnectEnabled = false
        workspace.agentPanel.errorMessage = nil
        application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")
        application.applyShowToolbarLabels(false)

        let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
        mainWindow.setContentSize(NSSize(width: 1340, height: max(760, targetHeight)))
        mainWindow.center()
        layout.visible[.left] = true
        layout.size[.left] = 256
        layout.visible[.right] = true
        layout.size[.right] = 352
        workspace.showAgentPanel(selectingProfileID: "demo-codex")

        let notePath = argument("agent-demo-note", in: arguments) ?? "specs/Architecture.md"
        workspace.openNote(notePath)
        try await wait(seconds: 12, until: "M28 演示笔记加载完成") {
            !workspace.tabs.contains(where: \.loading)
                && workspace.current?.document?.mountedTextView != nil
                && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
        }

        // 填充公开演示 Agent 对话流（用于同时展示右侧面板静态与滚入顶栏背后柔边效果）。
        let panel = workspace.agentPanel
        panel.errorMessage = nil
        panel.phase = .ready
        panel.applySessionControls(AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.3-codex",
                    name: "gpt-5.3-codex",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                        AgentThoughtLevelOptionInfo(id: "high", name: "high", description: nil),
                    ],
                    defaultThoughtLevelId: "high"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                AgentThoughtLevelOptionInfo(id: "high", name: "high", description: nil),
            ],
            currentModelId: "gpt-5.3-codex",
            currentThoughtLevelId: "high",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        panel.timeline = [
            .user(AgentUserMessage(
                id: UUID(),
                text: "Summarize the single-row glass toolbar and soft scroll-edge behavior.",
                contextBadges: [AgentContextChip.activeNote(relpath: notePath).badge]
            )),
            .traceGroup(AgentTraceGroup(
                id: UUID(),
                steps: [
                    .tool(AgentToolStep(
                        id: UUID(),
                        turnId: 1,
                        itemId: 1,
                        kind: "read",
                        title: "Read Architecture.md",
                        rawStatus: "completed",
                        statusTone: .done,
                        output: "Native rendering pipeline."
                    )),
                ],
                latestTitle: "Read Architecture.md",
                finalized: true,
                userToggled: false,
                isExpanded: false
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 2,
                text: """
                Four visual refinements are now aligned:

                1. Edge-to-edge sidebar with a calm dark 1 pt seam.
                2. Single-row 32 pt floating glass toolbar with pure-icon tool switchers.
                3. Neutral translucent file tree selection with accent icons and tail truncation.
                4. Full-bleed scrolling behind the toolbar with soft edge blur across all three columns.
                """,
                meta: "gpt-5.3-codex · 128 in · 64 out",
                isStreaming: false
            )),
            .user(AgentUserMessage(
                id: UUID(),
                text: "Verify forward-compatible layout loading and startup resilience.",
                contextBadges: []
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 2,
                itemId: 3,
                text: """
                Shared `hortus-config` now sanitizes unknown future panel identifiers, duplicate entries, and out-of-bounds widths in memory while keeping `save_layout` strict and leaving user files untouched on disk.

                Corrupt `layout.toml` or `session.toml` degrades cleanly without blocking core bootstrap or folder opening.
                """,
                meta: "gpt-5.3-codex · 96 in · 54 out",
                isStreaming: false
            )),
        ]
        panel.clearContextChips()
        panel.composerText = ""

        func findFileTreeScroll(in root: NSView) -> FileTreeScrollView? {
            if let s = root as? FileTreeScrollView { return s }
            for sub in root.subviews {
                if let found = findFileTreeScroll(in: sub) { return found }
            }
            return nil
        }

        func expandAllFileTreeFolders() {
            guard let content = mainWindow.contentView,
                  let scroll = findFileTreeScroll(in: content),
                  let outline = scroll.documentView as? NSOutlineView else { return }
            outline.expandItem(nil, expandChildren: true)
            outline.layoutSubtreeIfNeeded()
        }

        func findAgentTimelineScroll(in root: NSView, excluding excluded: Set<ObjectIdentifier>) -> NSScrollView? {
            if let scroll = root as? NSScrollView,
               !excluded.contains(ObjectIdentifier(scroll)),
               !(scroll is DiagramScrollView),
               !(scroll is FileTreeScrollView) {
                let frameInWindow = scroll.convert(scroll.bounds, to: nil)
                if frameInWindow.minX > (mainWindow.contentView?.bounds.width ?? 1000) * 0.65,
                   frameInWindow.height > 200 {
                    return scroll
                }
            }
            for sub in root.subviews {
                if let found = findAgentTimelineScroll(in: sub, excluding: excluded) { return found }
            }
            return nil
        }

        func scrollColumns(noteDelta: CGFloat, treeDelta: CGFloat, agentDelta: CGFloat = 0) {
            var excluded: Set<ObjectIdentifier> = []
            if let textView = workspace.current?.document?.mountedTextView,
               let scroll = textView.enclosingScrollView {
                excluded.insert(ObjectIdentifier(scroll))
                let y = min(textView.maxScrollY, max(textView.minScrollY, textView.minScrollY + noteDelta))
                scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
                scroll.reflectScrolledClipView(scroll.contentView)
            }
            if let content = mainWindow.contentView,
               let treeScroll = findFileTreeScroll(in: content) {
                excluded.insert(ObjectIdentifier(treeScroll))
                let topInset = treeScroll.contentInsets.top
                let y = -topInset + treeDelta
                treeScroll.contentView.scroll(to: NSPoint(x: 0, y: y))
                treeScroll.reflectScrolledClipView(treeScroll.contentView)
                treeScroll.reportScrollOffset()
            }
            if let content = mainWindow.contentView,
               let agentScroll = findAgentTimelineScroll(in: content, excluding: excluded) {
                let topInset = agentScroll.contentInsets.top
                let y = -topInset + agentDelta
                agentScroll.contentView.scroll(to: NSPoint(x: 0, y: y))
                agentScroll.reflectScrolledClipView(agentScroll.contentView)
            }
        }

        func settle(_ ms: Int = 450) async throws {
            InspectionWindowPolicy.present(mainWindow)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
        }

        expandAllFileTreeFolders()

        // 1. 01-shell-dark-icon-only.png
        NSApp.appearance = NSAppearance(named: .darkAqua)
        application.applyShowToolbarLabels(false)
        try await settle(300)
        scrollColumns(noteDelta: 0, treeDelta: 0, agentDelta: 0)
        try await settle(500)
        let shot1 = URL(fileURLWithPath: outputDir).appendingPathComponent("01-shell-dark-icon-only.png").path
        try await AppDelegate.snapshot(to: shot1, window: mainWindow)

        // 2. 02-shell-light-icon-only.png
        NSApp.appearance = NSAppearance(named: .aqua)
        scrollColumns(noteDelta: 0, treeDelta: 0, agentDelta: 0)
        try await settle(550)
        let shot2 = URL(fileURLWithPath: outputDir).appendingPathComponent("02-shell-light-icon-only.png").path
        try await AppDelegate.snapshot(to: shot2, window: mainWindow)

        // 3. 03-shell-dark-scrolled-under.png（正文与左右侧栏向下滚动穿过顶栏柔边虚化）
        NSApp.appearance = NSAppearance(named: .darkAqua)
        try await settle(250)
        scrollColumns(noteDelta: 132, treeDelta: 76, agentDelta: 68)
        try await settle(550)
        let shot3 = URL(fileURLWithPath: outputDir).appendingPathComponent("03-shell-dark-scrolled-under.png").path
        try await AppDelegate.snapshot(to: shot3, window: mainWindow)

        // 4. 04-shell-dark-with-labels.png（开启 Finder 同款顶栏下方文字标签）
        application.applyShowToolbarLabels(true)
        try await settle(350)
        scrollColumns(noteDelta: 0, treeDelta: 0, agentDelta: 0)
        try await settle(550)
        let toolbarModeWithLabels = mainWindow.toolbar?.displayMode == .iconAndLabel
        let shot4 = URL(fileURLWithPath: outputDir).appendingPathComponent("04-shell-dark-with-labels.png").path
        try await AppDelegate.snapshot(to: shot4, window: mainWindow)

        // 5. 05-settings-general-toolbar-toggle.png（设置 → 通用 新增开关）
        let existingWindows = Set(NSApp.windows.map { ObjectIdentifier($0) })
        application.openSettings(tab: .general)
        try await Task.sleep(for: .milliseconds(450))
        if !NSApp.windows.contains(where: {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existingWindows.contains(ObjectIdentifier($0))
                && !($0.delegate is VaultWindowController)
        }) {
            _ = NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
        }
        try await wait(seconds: 15, until: "设置窗口打开并加载通用页") {
            guard let model = SettingsInspectionBridge.current, !model.loading else { return false }
            return NSApp.windows.contains {
                $0.isVisible && $0.styleMask.contains(.titled)
                    && !existingWindows.contains(ObjectIdentifier($0))
                    && !($0.delegate is VaultWindowController)
            }
        }
        guard let settingsWindow = NSApp.windows.first(where: {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existingWindows.contains(ObjectIdentifier($0))
                && !($0.delegate is VaultWindowController)
        }) else {
            throw CocoaError(.fileWriteUnknown)
        }
        SettingsInspectionBridge.current?.tab = .general
        InspectionWindowPolicy.present(settingsWindow)
        try await Task.sleep(for: .milliseconds(500))
        settingsWindow.layoutIfNeeded()
        settingsWindow.displayIfNeeded()
        let shot5 = URL(fileURLWithPath: outputDir).appendingPathComponent("05-settings-general-toolbar-toggle.png").path
        try await AppDelegate.snapshot(to: shot5, window: settingsWindow)
        settingsWindow.close()

        // 6. 06-shell-light-scrolled-under.png（浅色模式向下滚动穿过顶栏柔边虚化）
        application.applyShowToolbarLabels(false)
        NSApp.appearance = NSAppearance(named: .aqua)
        try await settle(400)
        scrollColumns(noteDelta: 132, treeDelta: 76, agentDelta: 68)
        try await settle(550)
        let shot6 = URL(fileURLWithPath: outputDir).appendingPathComponent("06-shell-light-scrolled-under.png").path
        try await AppDelegate.snapshot(to: shot6, window: mainWindow)

        let toolbarReport = ToolbarInspection.measure(window: mainWindow, layout: layout)
        return [
            "mode": "m28-demo-snapshots",
            "shots": [shot1, shot2, shot3, shot4, shot5, shot6],
            "toolbar_mode_with_labels": toolbarModeWithLabels,
            "toolbar_measure": toolbarReport,
        ]
    }

    /// 仅用于公开演示库的 M28 v2 方案 A 顶栏严守竖缝、侧栏收放与统一底栏 6 张 2x Retina PNG 视觉自证。
    private static func runM28V2DemoSnapshots(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        guard let outputDir = argument("agent-demo-output", in: arguments),
              let application = workspace.application,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
                ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.coderValueNotFound)
        }

        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let profiles: [StructuredAgentProfileInfo] = [
            StructuredAgentProfileInfo(
                id: "demo-codex",
                name: "Codex",
                command: "/usr/local/bin/hortus-demo-codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-omp",
                name: "OMP",
                command: "/usr/local/bin/hortus-demo-omp",
                args: ["--mode=acp"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        workspace.agentPanel.autoPreConnectEnabled = false
        workspace.agentPanel.errorMessage = nil
        application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")
        application.applyShowToolbarLabels(false)

        let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
        mainWindow.setContentSize(NSSize(width: 1340, height: max(760, targetHeight)))
        mainWindow.center()

        // 打开公开演示笔记并切入编辑态，使正文列右缘 [</>] 源码模式按钮可见。
        let primaryNote = argument("agent-demo-note", in: arguments) ?? "specs/Architecture.md"
        if let secondaryNote = argument("agent-demo-note-secondary", in: arguments) {
            workspace.openNote(secondaryNote)
        }
        workspace.openNote(primaryNote)
        try await wait(seconds: 12, until: "M28 v2 演示笔记加载完成") {
            !workspace.tabs.contains(where: \.loading)
                && workspace.current?.document?.mountedTextView != nil
                && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
        }
        if workspace.current?.document?.reading == true {
            workspace.toggleView()
            try await Task.sleep(for: .milliseconds(250))
        }

        // 确保重置为双侧栏基础布局：左 3 工具、右 5 工具（含 1 个终端）。
        if let rightGroup = layout.availableGroups(in: .right).first {
            let rightTerminalCount = rightGroup.tabs.compactMap(\.terminalID).count
            if rightTerminalCount == 0, let rightTerminal = workspace.addShell(to: rightGroup.id) {
                try await waitShell(rightTerminal, seconds: 15)
            }
        }
        workspace.showAgentPanel(selectingProfileID: "demo-codex")

        // 填充公开演示 Agent 对话流
        let panel = workspace.agentPanel
        panel.errorMessage = nil
        panel.phase = .ready
        panel.applySessionControls(AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.3-codex",
                    name: "gpt-5.3-codex",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                        AgentThoughtLevelOptionInfo(id: "high", name: "high", description: nil),
                    ],
                    defaultThoughtLevelId: "high"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "low", name: "low", description: nil),
                AgentThoughtLevelOptionInfo(id: "medium", name: "medium", description: nil),
                AgentThoughtLevelOptionInfo(id: "high", name: "high", description: nil),
            ],
            currentModelId: "gpt-5.3-codex",
            currentThoughtLevelId: "high",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        panel.timeline = [
            .user(AgentUserMessage(
                id: UUID(),
                text: "Verify Plan A column-bounded overflow and unified bottom panel.",
                contextBadges: [AgentContextChip.activeNote(relpath: primaryNote).badge]
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 1,
                text: """
                Plan A keeps all toolbar capsules strictly inside their vertical seams:

                - Wide sidebars show every tool icon and `+`.
                - Narrow sidebars dynamically collapse into active icons + `···`.
                - Ultra-narrow sidebars switch to a compact `[icon ▾]` picker.
                """,
                meta: "gpt-5.3-codex · 112 in · 58 out",
                isStreaming: false
            )),
        ]
        panel.clearContextChips()
        panel.composerText = ""

        func findFileTreeScroll(in root: NSView) -> FileTreeScrollView? {
            if let s = root as? FileTreeScrollView { return s }
            for sub in root.subviews {
                if let found = findFileTreeScroll(in: sub) { return found }
            }
            return nil
        }

        func expandAllFileTreeFolders() {
            guard let content = mainWindow.contentView,
                  let scroll = findFileTreeScroll(in: content),
                  let outline = scroll.documentView as? NSOutlineView else { return }
            outline.expandItem(nil, expandChildren: true)
            outline.layoutSubtreeIfNeeded()
        }

        func frameInWindow(_ view: NSView) -> CGRect {
            let local = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return local }
            if host === mainWindow { return local }
            return mainWindow.convertFromScreen(host.convertToScreen(local))
        }

        func measureShot(_ name: String) -> [String: Any] {
            let toolbar = mainWindow.toolbar
            let visible = toolbar?.visibleItems ?? []
            func itemFrame(_ id: String) -> CGRect? {
                guard let view = visible.first(where: { $0.itemIdentifier.rawValue == id })?.view else { return nil }
                return frameInWindow(view.superview ?? view)
            }
            let winW = mainWindow.frame.width
            let leftW = layout.size[.left] ?? 0
            let rightW = layout.size[.right] ?? 0
            let leftPanel = itemFrame("left-panel")
            let leftTools = itemFrame("left-tools")
            let tabs = itemFrame("editor-tabs")
            let sourceMode = itemFrame("source-mode")
            let rightTools = itemFrame("right-tools")
            let rightPanel = itemFrame("right-panel")
            let panelMinX = rightPanel?.minX ?? -1
            let rightSeamX = winW - rightW
            let focusInToolbar = (mainWindow.firstResponder as? NSView).map { view in
                toolbar?.items.contains { item in item.view.map { view.isDescendant(of: $0) } ?? false } ?? false
            } ?? false
            return [
                "shot": name,
                "window_width": winW,
                "left_shown": layout.isShown(.left),
                "right_shown": layout.isShown(.right),
                "left_width": leftW,
                "right_width": rightW,
                "display_mode": toolbar?.displayMode == .iconAndLabel ? "iconAndLabel" : "iconOnly",
                "left_panel_max_x": leftPanel?.maxX ?? -1,
                "left_tools_min_x": leftTools?.minX ?? -1,
                "left_tools_max_x": leftTools?.maxX ?? -1,
                "left_tools_width": leftTools?.width ?? -1,
                "left_seam_margin": leftTools.map { leftW - $0.maxX } ?? 999,
                "tabs_min_x": tabs?.minX ?? -1,
                "tabs_max_x": tabs?.maxX ?? -1,
                "source_mode_min_x": sourceMode?.minX ?? -1,
                "source_mode_max_x": sourceMode?.maxX ?? -1,
                "source_mode_to_right_seam": sourceMode.map { rightSeamX - $0.maxX } ?? 999,
                "right_tools_min_x": rightTools?.minX ?? -1,
                "right_tools_max_x": rightTools?.maxX ?? -1,
                "right_tools_width": rightTools?.width ?? -1,
                "right_seam_margin": rightTools.map { $0.minX - rightSeamX } ?? 999,
                "panel_buttons_min_x": panelMinX,
                "first_responder_in_toolbar": focusInToolbar,
            ]
        }

        func clearFocusAndSettle(_ ms: Int = 500) async throws {
            mainWindow.makeFirstResponder(nil)
            InspectionWindowPolicy.present(mainWindow)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            mainWindow.makeFirstResponder(nil)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(120))
        }

        expandAllFileTreeFolders()
        var measurements: [[String: Any]] = []
        var shots: [String] = []

        func capture(_ filename: String) async throws {
            let path = URL(fileURLWithPath: outputDir).appendingPathComponent(filename).path
            try await AppDelegate.snapshot(to: path, window: mainWindow)
            shots.append(path)
            measurements.append(measureShot(filename))
        }

        // 1. 01-narrow-215-245-dark.png（复刻用户实拍窄栏 215/245 pt + 右栏 5 工具 + 编辑态 [</>]）
        NSApp.appearance = NSAppearance(named: .darkAqua)
        application.applyShowToolbarLabels(false)
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 215
        layout.size[.right] = 245
        try await clearFocusAndSettle(650)
        try await capture("01-narrow-215-245-dark.png")

        // 2. 02-narrow-180-180-dark.png（极限最窄 180/180 pt 紧凑胶囊）
        layout.size[.left] = 180
        layout.size[.right] = 180
        try await clearFocusAndSettle(550)
        try await capture("02-narrow-180-180-dark.png")

        // 3. 03-wide-310-350-dark.png（宽栏 310/350 pt 完整平铺 + '+'）
        layout.size[.left] = 310
        layout.size[.right] = 350
        try await clearFocusAndSettle(550)
        try await capture("03-wide-310-350-dark.png")

        // 4. 04-sidebars-collapsed-dark.png（侧栏收起态零错位）
        layout.visible[.left] = false
        layout.visible[.right] = false
        try await clearFocusAndSettle(550)
        try await capture("04-sidebars-collapsed-dark.png")

        // 5. 05-narrow-215-245-light-bottom.png（浅色窄栏）
        NSApp.appearance = NSAppearance(named: .aqua)
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 215
        layout.size[.right] = 245
        try await clearFocusAndSettle(400)
        expandAllFileTreeFolders()
        try await clearFocusAndSettle(350)
        try await capture("05-narrow-215-245-light-bottom.png")

        // 6. 06-dark-with-labels.png（开启下方文字标签态，并经过收起→展开侧栏验证标签恢复）
        NSApp.appearance = NSAppearance(named: .darkAqua)
        layout.size[.left] = 260
        layout.size[.right] = 310
        application.applyShowToolbarLabels(true)
        try await clearFocusAndSettle(350)
        layout.visible[.left] = false
        layout.visible[.right] = false
        try await clearFocusAndSettle(250)
        layout.visible[.left] = true
        layout.visible[.right] = true
        try await clearFocusAndSettle(350)
        expandAllFileTreeFolders()
        try await clearFocusAndSettle(350)
        try await capture("06-dark-with-labels.png")

        application.applyShowToolbarLabels(false)

        return [
            "mode": "m28-v2-demo-snapshots",
            "shots": shots,
            "measurements": measurements,
        ]
    }

    /// 仅用于公开演示库的 M30（macOS 27 视觉与交互打磨）Retina PNG 视觉自证。
    private static func runM30DemoSnapshots(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        guard let outputDir = argument("agent-demo-output", in: arguments),
              let application = workspace.application,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
                ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.coderValueNotFound)
        }

        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let profiles: [StructuredAgentProfileInfo] = [
            StructuredAgentProfileInfo(
                id: "demo-codex",
                name: "Codex",
                command: "/usr/local/bin/hortus-demo-codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-omp",
                name: "OMP",
                command: "/usr/local/bin/hortus-demo-omp",
                args: ["--mode=acp"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        workspace.agentPanel.autoPreConnectEnabled = false
        workspace.agentPanel.errorMessage = nil
        application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")
        application.applyShowToolbarLabels(false)
        application.applyShowFormatToolbar(true)

        let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
        mainWindow.setContentSize(NSSize(width: 1340, height: max(760, targetHeight)))
        mainWindow.center()

        // 打开 3 枚演示库笔记形成多标签统一玻璃轨道
        let initialNotes = [
            "Start here.md",
            "Markdown field guide.md",
            "Project/Project workflow.md",
        ]
        for note in initialNotes {
            workspace.openNote(note)
        }
        workspace.selected = "Markdown field guide.md"
        try await wait(seconds: 15, until: "M30 初始演示笔记加载完成") {
            workspace.tabs.count == initialNotes.count
                && !workspace.tabs.contains(where: \.loading)
                && workspace.current?.document?.mountedTextView != nil
                && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
        }
        if let doc = workspace.current?.document {
            doc.reading = true
            doc.sourceMode = false
        }

        // 右侧展示 Agent 全细线对话流（默认布局 4 工具：无底栏、无常驻终端）
        workspace.showAgentPanel(selectingProfileID: "demo-codex")
        let panel = workspace.agentPanel
        panel.errorMessage = nil
        panel.phase = .ready
        panel.applySessionControls(AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.4",
                    name: "GPT-5.4",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "Low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                        AgentThoughtLevelOptionInfo(id: "high", name: "High", description: nil),
                    ],
                    defaultThoughtLevelId: "high"
                ),
                AgentModelOptionInfo(
                    id: "gpt-5.4-mini",
                    name: "GPT-5.4 Mini",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "Low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                    ],
                    defaultThoughtLevelId: "medium"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "low", name: "Low", description: nil),
                AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                AgentThoughtLevelOptionInfo(id: "high", name: "High", description: nil),
            ],
            currentModelId: "gpt-5.4",
            currentThoughtLevelId: "high",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        panel.timeline = [
            .user(AgentUserMessage(
                id: UUID(),
                text: "Check the topbar mirror symmetry and Apple Mail frameless hairline composer.",
                contextBadges: [AgentContextChip.activeNote(relpath: "Markdown field guide.md").badge]
            )),
            .traceGroup(AgentTraceGroup(
                id: UUID(),
                steps: [
                    .tool(AgentToolStep(
                        id: UUID(),
                        turnId: 1,
                        itemId: 1,
                        kind: "read",
                        title: "Read Markdown field guide.md",
                        rawStatus: "completed",
                        statusTone: .done,
                        output: "Verified heading hierarchy and syntax blocks."
                    )),
                ],
                latestTitle: "Read Markdown field guide.md",
                finalized: true,
                userToggled: false,
                isExpanded: false
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 2,
                text: """
                All six polish goals are aligned:

                1. Bottom panel removed; terminals open on demand in the right sidebar.
                2. Left and right topbar tool switchers mirror cleanly around the center rail.
                3. Multi-tabs auto-shrink inside one unified Liquid Glass rail without horizontal scrolling.
                4. Agent messages and bottom composer use frameless 0.5 pt hairlines with zero glass overlap.
                """,
                meta: "GPT-5.4 · 142 in · 78 out",
                isStreaming: false
            )),
            .user(AgentUserMessage(
                id: UUID(),
                text: "How does reading-mode source view behave when clicking </>?",
                contextBadges: []
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 2,
                itemId: 3,
                text: """
                Clicking `[</>]` in reading mode switches into a **read-only syntax-highlighted source** view while keeping the format toolbar hidden and blocking any text or checklist mutations.

                Pressing `⌘E` or clicking the right toggle button transitions smoothly into editing mode.
                """,
                meta: "GPT-5.4 · 88 in · 62 out",
                isStreaming: false
            )),
        ]
        panel.clearContextChips()
        panel.composerText = ""

        func findFileTreeScroll(in root: NSView) -> FileTreeScrollView? {
            if let s = root as? FileTreeScrollView { return s }
            for sub in root.subviews {
                if let found = findFileTreeScroll(in: sub) { return found }
            }
            return nil
        }

        func expandAllFileTreeFolders() {
            guard let content = mainWindow.contentView,
                  let scroll = findFileTreeScroll(in: content),
                  let outline = scroll.documentView as? NSOutlineView else { return }
            outline.expandItem(nil, expandChildren: true)
            outline.layoutSubtreeIfNeeded()
        }

        func findAgentTimelineScroll(in root: NSView, excluding excluded: Set<ObjectIdentifier>) -> NSScrollView? {
            if let scroll = root as? NSScrollView,
               !excluded.contains(ObjectIdentifier(scroll)),
               !(scroll is DiagramScrollView),
               !(scroll is FileTreeScrollView) {
                let frameInWindow = scroll.convert(scroll.bounds, to: nil)
                if frameInWindow.minX > (mainWindow.contentView?.bounds.width ?? 1000) * 0.60,
                   frameInWindow.height > 180 {
                    return scroll
                }
            }
            for sub in root.subviews {
                if let found = findAgentTimelineScroll(in: sub, excluding: excluded) { return found }
            }
            return nil
        }

        func scrollColumns(noteDelta: CGFloat, treeDelta: CGFloat, agentDelta: CGFloat) {
            var excluded: Set<ObjectIdentifier> = []
            if let textView = workspace.current?.document?.mountedTextView,
               let scroll = textView.enclosingScrollView {
                excluded.insert(ObjectIdentifier(scroll))
                let y = min(textView.maxScrollY, max(textView.minScrollY, textView.minScrollY + noteDelta))
                scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
                scroll.reflectScrolledClipView(scroll.contentView)
            }
            if let content = mainWindow.contentView,
               let treeScroll = findFileTreeScroll(in: content) {
                excluded.insert(ObjectIdentifier(treeScroll))
                let topInset = treeScroll.contentInsets.top
                let y = -topInset + treeDelta
                treeScroll.contentView.scroll(to: NSPoint(x: 0, y: y))
                treeScroll.reflectScrolledClipView(treeScroll.contentView)
                treeScroll.reportScrollOffset()
            }
            if let content = mainWindow.contentView,
               let agentScroll = findAgentTimelineScroll(in: content, excluding: excluded) {
                let topInset = agentScroll.contentInsets.top
                let y = -topInset + agentDelta
                agentScroll.contentView.scroll(to: NSPoint(x: 0, y: y))
                agentScroll.reflectScrolledClipView(agentScroll.contentView)
            }
        }

        func frameInWindow(_ view: NSView, window: NSWindow) -> CGRect {
            let local = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return local }
            if host === window { return local }
            return window.convertFromScreen(host.convertToScreen(local))
        }

        func measureShot(_ name: String, window: NSWindow) -> [String: Any] {
            let toolbar = window.toolbar
            let visible = toolbar?.visibleItems ?? []
            func findProbe(_ probeID: String, in root: NSView) -> NSView? {
                if root.identifier?.rawValue == probeID { return root }
                for child in root.subviews {
                    if let hit = findProbe(probeID, in: child) { return hit }
                }
                return nil
            }
            func itemContainerFrame(_ id: String) -> CGRect? {
                guard let view = visible.first(where: { $0.itemIdentifier.rawValue == id })?.view else { return nil }
                return frameInWindow(view.superview ?? view, window: window)
            }
            func itemControlFrame(_ id: String, probeID: String? = nil) -> CGRect? {
                guard let view = visible.first(where: { $0.itemIdentifier.rawValue == id })?.view else { return nil }
                if let probeID, let probe = findProbe(probeID, in: view) {
                    return frameInWindow(probe, window: window)
                }
                return frameInWindow(view, window: window)
            }
            func rectDict(_ rect: CGRect) -> [String: Any] {
                [
                    "min_x": (rect.minX * 100).rounded() / 100,
                    "max_x": (rect.maxX * 100).rounded() / 100,
                    "min_y": (rect.minY * 100).rounded() / 100,
                    "max_y": (rect.maxY * 100).rounded() / 100,
                    "width": (rect.width * 100).rounded() / 100,
                    "height": (rect.height * 100).rounded() / 100,
                    "mid_y": (rect.midY * 100).rounded() / 100,
                ]
            }
            let winW = window.frame.width
            let leftW = layout.size[.left] ?? 0
            let rightW = layout.size[.right] ?? 0
            let leftGroupID = layout.availableGroups(in: .left).first?.id.uuidString
            let rightGroupID = layout.availableGroups(in: .right).first?.id.uuidString
            let leftToolsContainer = itemContainerFrame("left-tools")
            let rightToolsContainer = itemContainerFrame("right-tools")
            let leftPanel = itemControlFrame("left-panel", probeID: "toolbar-left-panel")
            let leftToolsCapsule = itemControlFrame("left-tools", probeID: "toolbar-left-tools-capsule")
            let leftAdd: CGRect? = leftGroupID.flatMap { gid in
                visible.first(where: { $0.itemIdentifier.rawValue == "left-tools" })?.view
                    .flatMap { findProbe("group-add-\(gid)", in: $0) }
                    .map { frameInWindow($0, window: window) }
            }
            let sourceMode = itemControlFrame("source-mode", probeID: "toolbar-source-mode")
            let tabsCapsule = itemControlFrame("editor-tabs", probeID: "editor-tabs-capsule")
            let readEdit = itemControlFrame("read-edit-toggle", probeID: "toolbar-read-edit-toggle")
            let rightAdd: CGRect? = rightGroupID.flatMap { gid in
                visible.first(where: { $0.itemIdentifier.rawValue == "right-tools" })?.view
                    .flatMap { findProbe("group-add-\(gid)", in: $0) }
                    .map { frameInWindow($0, window: window) }
            }
            let rightToolsCapsule = itemControlFrame("right-tools", probeID: "toolbar-right-tools-capsule")
            let rightPanel = itemControlFrame("right-panel", probeID: "toolbar-right-panel")

            // 仅将真正独立的 36×36 `+` 按钮记作 left-add / right-add（溢出态 group-add 探针为胶囊内 28×28 省略号）。
            let leftAddStandalone = leftAdd.flatMap { $0.height >= 33 ? $0 : nil }
            let rightAddStandalone = rightAdd.flatMap { $0.height >= 33 ? $0 : nil }

            var controls: [String: [String: Any]] = [:]
            var circleRects: [(String, CGRect)] = []
            var capsuleRects: [(String, CGRect)] = []
            for (key, rect) in [
                ("left-panel", leftPanel),
                ("left-add", leftAddStandalone),
                ("source-mode", sourceMode),
                ("read-edit-toggle", readEdit),
                ("right-add", rightAddStandalone),
                ("right-panel", rightPanel),
            ] {
                if let rect {
                    controls[key] = rectDict(rect)
                    circleRects.append((key, rect))
                }
            }
            for (key, rect) in [
                ("left-tools", leftToolsCapsule),
                ("editor-tabs", tabsCapsule),
                ("right-tools", rightToolsCapsule),
            ] {
                if let rect {
                    controls[key] = rectDict(rect)
                    capsuleRects.append((key, rect))
                }
            }
            let allRects = circleRects.map(\.1) + capsuleRects.map(\.1)
            let midYs = allRects.map(\.midY)
            let maxMidYDeviation = (midYs.max() ?? 0) - (midYs.min() ?? 0)
            let circlesUniform36 = !circleRects.isEmpty && circleRects.allSatisfy { _, rect in
                abs(rect.width - 36) <= 1.0
                    && abs(rect.height - 36) <= 1.0
                    && abs(rect.width - rect.height) <= 1.0
            }
            let capsulesUniform36 = !capsuleRects.isEmpty && capsuleRects.allSatisfy { _, rect in
                abs(rect.height - 36) <= 1.0
            }

            let rightSeamX = winW - rightW
            let focusInToolbar = (window.firstResponder as? NSView).map { view in
                toolbar?.items.contains { item in item.view.map { view.isDescendant(of: $0) } ?? false } ?? false
            } ?? false
            var labels: [String: String] = [:]
            for item in visible {
                labels[item.itemIdentifier.rawValue] = item.label
            }
            return [
                "shot": name,
                "window_width": winW,
                "left_width": leftW,
                "right_width": rightW,
                "left_seam_margin": leftToolsContainer.map { leftW - $0.maxX } ?? 999,
                "source_mode_min_x": sourceMode?.minX ?? -1,
                "source_mode_max_x": sourceMode?.maxX ?? -1,
                "tabs_min_x": tabsCapsule?.minX ?? -1,
                "tabs_max_x": tabsCapsule?.maxX ?? -1,
                "read_edit_min_x": readEdit?.minX ?? -1,
                "read_edit_max_x": readEdit?.maxX ?? -1,
                "right_tools_min_x": rightToolsContainer?.minX ?? -1,
                "right_tools_max_x": rightToolsContainer?.maxX ?? -1,
                "right_panel_min_x": rightPanel?.minX ?? -1,
                "right_seam_margin": rightToolsContainer.map { $0.minX - rightSeamX } ?? 999,
                "source_mode_past_left_seam": sourceMode.map { $0.minX >= leftW - 1 } ?? true,
                "read_edit_before_right_seam": readEdit.map { $0.maxX <= rightSeamX + 1 } ?? true,
                "first_responder_in_toolbar": focusInToolbar,
                "show_format_toolbar": application.showFormatToolbar,
                "toolbar_display_mode": toolbar?.displayMode == .iconAndLabel ? "icon_and_label" : "icon_only",
                "toolbar_item_labels": labels,
                "topbar_controls": controls,
                "circle_button_count": circleRects.count,
                "capsule_count": capsuleRects.count,
                "circles_uniform_36": circlesUniform36,
                "capsules_uniform_36": capsulesUniform36,
                "max_mid_y_deviation": (maxMidYDeviation * 100).rounded() / 100,
                "tab_count": workspace.tabs.count,
                "doc_reading": workspace.current?.document?.reading ?? false,
                "doc_source_mode": workspace.current?.document?.sourceMode ?? false,
            ]
        }

        func clearFocusAndSettle(_ window: NSWindow, ms: Int = 500) async throws {
            window.makeFirstResponder(nil)
            InspectionWindowPolicy.present(window)
            window.layoutIfNeeded()
            window.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
            window.makeFirstResponder(nil)
            window.layoutIfNeeded()
            window.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(120))
        }

        expandAllFileTreeFolders()
        var measurements: [[String: Any]] = []
        var shots: [String] = []

        func capture(_ filename: String, window: NSWindow = mainWindow) async throws {
            let path = URL(fileURLWithPath: outputDir).appendingPathComponent(filename).path
            try await AppDelegate.snapshot(to: path, window: window)
            shots.append(path)
            measurements.append(measureShot(filename, window: window))
        }

        // 1. 01-light-uniform-topbar.png（浅色宽栏：直观核对 6 圆钮 + 3 胶囊完全等高 36 pt 正圆对称）
        NSApp.appearance = NSAppearance(named: .aqua)
        application.applyShowToolbarLabels(false)
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 290
        layout.size[.right] = 315
        try await clearFocusAndSettle(mainWindow, ms: 650)
        expandAllFileTreeFolders()
        scrollColumns(noteDelta: 0, treeDelta: 0, agentDelta: 0)
        try await clearFocusAndSettle(mainWindow, ms: 400)
        try await capture("01-light-uniform-topbar.png")

        // 2. 02-narrow-uniform-topbar.png（窄栏镜像 + 6 枚自动变窄标签 + 竖缝安全余量）
        let extraNotes = [
            "Learning/Learning map.md",
            "Learning/Study loop.md",
            "Project/Reviews/Weekly review.md",
        ]
        for note in extraNotes {
            workspace.openNote(note)
        }
        try await wait(seconds: 12, until: "6 枚演示标签加载完成") {
            workspace.tabs.count == 6 && !workspace.tabs.contains(where: \.loading)
        }
        workspace.selected = "Markdown field guide.md"
        if let rightGroup = layout.availableGroups(in: .right).first,
           rightGroup.tabs.compactMap(\.terminalID).isEmpty,
           let rightTerminal = workspace.addShell(to: rightGroup.id) {
            try await waitShell(rightTerminal, seconds: 15)
        }
        workspace.showAgentPanel(selectingProfileID: "demo-codex")
        layout.size[.left] = 215
        layout.size[.right] = 225
        try await clearFocusAndSettle(mainWindow, ms: 600)
        scrollColumns(noteDelta: 0, treeDelta: 0, agentDelta: 0)
        try await clearFocusAndSettle(mainWindow, ms: 400)
        try await capture("02-narrow-uniform-topbar.png")

        // 收回多余标签回到 3 标签，恢复宽栏准备第 3、4 张对比截图
        for note in extraNotes {
            workspace.closeTab(note)
        }
        if let terminalID = layout.terminalIDs.first {
            await workspace.closeTerminal(terminalID)
        }
        workspace.selected = "Markdown field guide.md"
        workspace.showAgentPanel(selectingProfileID: "demo-codex")
        NSApp.appearance = NSAppearance(named: .aqua)
        layout.size[.left] = 290
        layout.size[.right] = 315
        try await clearFocusAndSettle(mainWindow, ms: 450)

        // 3. 03-reading-readonly-source-active.png（阅读态只读源码：[</>] 强调态清晰且与 [✏️] 同径 36 × 36，无格式栏）
        if let doc = workspace.current?.document {
            doc.reading = true
            doc.sourceMode = false
        }
        await workspace.toggleCurrentSourceMode()
        try await wait(seconds: 8, until: "只读源码视图挂载完成") {
            guard let doc = workspace.current?.document,
                  let tv = doc.mountedTextView else { return false }
            return doc.reading && doc.sourceMode && !tv.isEditable && tv.sourceMode
        }
        try await clearFocusAndSettle(mainWindow, ms: 550)
        try await capture("03-reading-readonly-source-active.png")

        // 4. 04-topbar-with-labels.png（开启「显示工具栏文字标签」验证全部按钮下方文字完整无重叠）
        await workspace.toggleCurrentSourceMode()
        try await wait(seconds: 8, until: "切回阅读渲染态") {
            guard let doc = workspace.current?.document else { return false }
            return doc.reading && !doc.sourceMode
        }
        application.applyShowToolbarLabels(true)
        try await clearFocusAndSettle(mainWindow, ms: 600)
        try await capture("04-topbar-with-labels.png")
        application.applyShowToolbarLabels(false)

        return [
            "mode": "m30-demo-snapshots",
            "shots": shots,
            "measurements": measurements,
        ]
    }

    /// 仅用于公开演示库的 README Agent 面板浅/深激活态截图（零内部研发术语、零强滚动贴边）。
    private static func runReadmeAgentSnapshots(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        guard let outputDir = argument("agent-demo-output", in: arguments),
              let application = workspace.application,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
                ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.coderValueNotFound)
        }

        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let profiles: [StructuredAgentProfileInfo] = [
            StructuredAgentProfileInfo(
                id: "demo-codex",
                name: "Codex",
                command: "/usr/local/bin/hortus-demo-codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-omp",
                name: "OMP",
                command: "/usr/local/bin/hortus-demo-omp",
                args: ["--mode=acp"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        workspace.agentPanel.autoPreConnectEnabled = false
        workspace.agentPanel.errorMessage = nil
        application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")
        application.applyShowToolbarLabels(false)

        let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
        mainWindow.setContentSize(NSSize(width: 1340, height: max(760, targetHeight)))
        mainWindow.center()
        layout.visible[.left] = true
        layout.size[.left] = 250
        layout.visible[.right] = true
        layout.size[.right] = 356

        let initialNotes = [
            "Start here.md",
            "Learning/Study loop.md",
            "Project/Project workflow.md",
        ]
        for note in initialNotes {
            workspace.openNote(note)
        }
        workspace.selected = "Project/Project workflow.md"
        try await wait(seconds: 15, until: "README Agent 演示笔记加载完成") {
            workspace.tabs.count == initialNotes.count
                && !workspace.tabs.contains(where: \.loading)
                && workspace.current?.document?.mountedTextView != nil
                && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
        }
        if let doc = workspace.current?.document {
            doc.reading = true
            doc.sourceMode = false
        }

        workspace.showAgentPanel(selectingProfileID: "demo-codex")
        let panel = workspace.agentPanel
        panel.errorMessage = nil
        panel.phase = .ready
        panel.applySessionControls(AgentSessionControlsInfo(
            models: [
                AgentModelOptionInfo(
                    id: "gpt-5.4",
                    name: "GPT-5.4",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "Low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                        AgentThoughtLevelOptionInfo(id: "high", name: "High", description: nil),
                    ],
                    defaultThoughtLevelId: "high"
                ),
                AgentModelOptionInfo(
                    id: "gpt-5.4-mini",
                    name: "GPT-5.4 Mini",
                    description: nil,
                    thoughtLevels: [
                        AgentThoughtLevelOptionInfo(id: "low", name: "Low", description: nil),
                        AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                    ],
                    defaultThoughtLevelId: "medium"
                ),
            ],
            thoughtLevels: [
                AgentThoughtLevelOptionInfo(id: "low", name: "Low", description: nil),
                AgentThoughtLevelOptionInfo(id: "medium", name: "Medium", description: nil),
                AgentThoughtLevelOptionInfo(id: "high", name: "High", description: nil),
            ],
            currentModelId: "gpt-5.4",
            currentThoughtLevelId: "high",
            modelConfigId: nil,
            thoughtLevelConfigId: nil
        ))
        panel.timeline = [
            .user(AgentUserMessage(
                id: UUID(),
                text: "Summarize the experiment steps in this note and check which review items still need to be filled in.",
                contextBadges: [AgentContextChip.activeNote(relpath: "Project/Project workflow.md").badge]
            )),
            .traceGroup(AgentTraceGroup(
                id: UUID(),
                steps: [
                    .tool(AgentToolStep(
                        id: UUID(),
                        turnId: 1,
                        itemId: 1,
                        kind: "read",
                        title: "Read Project workflow.md",
                        rawStatus: "completed",
                        statusTone: .done,
                        output: "Question, experiment, and decision flow."
                    )),
                    .tool(AgentToolStep(
                        id: UUID(),
                        turnId: 1,
                        itemId: 2,
                        kind: "search",
                        title: "Check links",
                        rawStatus: "completed",
                        statusTone: .done,
                        output: "Found [[Weekly review]] and [[Reading plan]]."
                    )),
                ],
                latestTitle: "Check links",
                finalized: true,
                userToggled: false,
                isExpanded: false
            )),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 3,
                text: """
                Here is the experiment flow in **Project workflow**:

                1. **Choose a question** and plan a small experiment.
                2. **Run the experiment** and check whether the evidence is useful.
                3. If not yet clear, adjust one variable and plan another trial; otherwise write what changed and share a short note.

                Open checklist items in this note:

                - Keep the experiment small enough for one session.
                - Link the result back to the question.

                In [[Weekly review]], all three next actions are still open: try explaining aloud versus writing on one short topic, compare the gaps, and update [[Reading plan]].
                """,
                meta: "GPT-5.4 · 96 in · 118 out",
                isStreaming: false
            )),
        ]
        panel.clearContextChips()
        panel.composerText = ""

        func findFileTreeScroll(in root: NSView) -> FileTreeScrollView? {
            if let s = root as? FileTreeScrollView { return s }
            for sub in root.subviews {
                if let found = findFileTreeScroll(in: sub) { return found }
            }
            return nil
        }

        func expandAllFileTreeFolders() {
            guard let content = mainWindow.contentView,
                  let scroll = findFileTreeScroll(in: content),
                  let outline = scroll.documentView as? NSOutlineView else { return }
            outline.expandItem(nil, expandChildren: true)
            outline.layoutSubtreeIfNeeded()
        }

        func settle(_ appearanceName: NSAppearance.Name) async throws {
            let appearance = NSAppearance(named: appearanceName)
            NSApp.appearance = appearance
            mainWindow.appearance = appearance
            mainWindow.makeFirstResponder(nil)
            InspectionWindowPolicy.present(mainWindow)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await wait(seconds: 10, until: "README Agent 图表重绘完成") {
                !(workspace.current?.document?.mountedTextView?.diagramPending ?? false)
            }
            expandAllFileTreeFolders()
            try await Task.sleep(for: .milliseconds(650))
            mainWindow.makeFirstResponder(nil)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(150))
        }

        try await settle(.aqua)
        let lightShot = URL(fileURLWithPath: outputDir).appendingPathComponent("agent-panel-light.png").path
        try await AppDelegate.snapshot(to: lightShot, window: mainWindow)

        try await settle(.darkAqua)
        let darkShot = URL(fileURLWithPath: outputDir).appendingPathComponent("agent-panel-dark.png").path
        try await AppDelegate.snapshot(to: darkShot, window: mainWindow)

        return [
            "mode": "readme-agent-snapshots",
            "shots": [lightShot, darkShot],
            "selected": workspace.selected ?? "",
            "tabs": workspace.tabs.map(\.path),
        ]
    }

    /// AGENT-HIST-01 视觉取证：采集浅色/深色历史弹出面板（含搜索框、筛选条、正文命中摘要与体积徽标）
    /// 以及带快照单删与批量清理原生确认弹窗的 Retina 截图。仅在 `#if DEBUG` 构建中存在。
    private static func runAgentHist01Snapshots(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        guard let outputDir = argument("agent-output-dir", in: arguments),
              let application = workspace.application,
              let root = workspace.root,
              let core = workspace.core,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
        else { throw CocoaError(.coderValueNotFound) }

        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let profiles: [StructuredAgentProfileInfo] = [
            StructuredAgentProfileInfo(
                id: "demo-codex",
                name: "Codex",
                command: "/usr/local/bin/hortus-demo-codex",
                args: ["app-server", "--stdio"],
                adapter: "codex",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
            StructuredAgentProfileInfo(
                id: "demo-acp",
                name: "ACP CLI",
                command: "/usr/local/bin/hortus-demo-acp",
                args: ["acp", "--stdio"],
                adapter: "acp",
                homeMode: "native",
                env: [:],
                envUnset: [],
                proxyMode: nil,
                proxyUrl: nil,
                proxyProfile: nil
            ),
        ]
        workspace.agentPanel.autoPreConnectEnabled = false
        workspace.agentPanel.errorMessage = nil
        application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")

        let targetHeight = min(820, (mainWindow.screen?.visibleFrame.height ?? 820) - 40)
        mainWindow.setContentSize(NSSize(width: 1280, height: max(740, targetHeight)))
        mainWindow.center()
        layout.visible[.left] = true
        layout.visible[.right] = true
        layout.size[.left] = 240
        layout.size[.right] = 400

        workspace.showAgentPanel(selectingProfileID: "demo-codex")
        let panel = workspace.agentPanel
        panel.phase = .idle

        // Seed 4 realistic sessions for visual inspection.
        let s1 = try core.beginAgentSession(vault: root)
        _ = try core.bindAgentSessionMeta(
            id: s1.id,
            adapter: "codex",
            externalSessionId: "ext-hist-1",
            profileId: "demo-codex",
            title: "Architecture review & Mermaid outline"
        )
        try core.saveAgentTranscript(
            id: s1.id,
            json: #"{"version":1,"items":[{"user":{"_0":{"text":"Review the Mermaid architecture flow and summarize key modules.","badges":[]}}},{"assistant":{"_0":{"text":"Summarized the layout pipeline and scene rendering steps.","meta":"codex"}}}]}"#
        )
        try core.markAgentSession(id: s1.id, state: "running", exitCode: nil)
        try core.markAgentSession(id: s1.id, state: "exited", exitCode: 0)

        let s2 = try core.beginAgentSession(vault: root)
        _ = try core.bindAgentSessionMeta(
            id: s2.id,
            adapter: "acp",
            externalSessionId: "ext-hist-2",
            profileId: "demo-acp",
            title: "Weekly reading notes cleanup"
        )
        try core.saveAgentTranscript(
            id: s2.id,
            json: #"{"version":1,"items":[{"user":{"_0":{"text":"Check whether the Mermaid diagram notes have broken links or missing headings.","badges":[]}}},{"assistant":{"_0":{"text":"Found two Mermaid links to update in Study loop.md.","meta":"acp"}}}]}"#
        )
        try core.markAgentSession(id: s2.id, state: "running", exitCode: nil)
        try core.markAgentSession(id: s2.id, state: "exited", exitCode: 0)

        let s3 = try core.beginAgentSession(vault: root)
        _ = try core.bindAgentSessionMeta(
            id: s3.id,
            adapter: "acp",
            externalSessionId: "ext-hist-3",
            profileId: "demo-acp",
            title: "Live Mermaid diagram refactor"
        )
        try core.markAgentSession(id: s3.id, state: "running", exitCode: nil)

        let s4 = try core.beginAgentSession(vault: root)
        _ = try core.bindAgentSessionMeta(
            id: s4.id,
            adapter: "codex",
            externalSessionId: "ext-hist-4",
            profileId: "demo-codex",
            title: "Failed snapshot attempt"
        )
        try core.markAgentSession(id: s4.id, state: "failed", exitCode: 1)

        func settle(_ window: NSWindow, ms: Int = 450) async throws {
            InspectionWindowPolicy.present(window)
            window.layoutIfNeeded()
            window.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(ms))
        }

        func findPopoverWindow() -> NSWindow? {
            NSApp.windows.first { win in
                win !== mainWindow
                    && win.isVisible
                    && (NSStringFromClass(type(of: win)).contains("Popover")
                        || win.frame.width >= 340 && win.frame.width <= 420 && win.frame.height >= 200)
            }
        }

        var shots: [String] = []
        func capture(_ filename: String, window: NSWindow) async throws {
            let path = URL(fileURLWithPath: outputDir).appendingPathComponent(filename).path
            try await AppDelegate.snapshot(to: path, window: window)
            shots.append(path)
        }

        // 1. Light mode history popover (showing search query "Mermaid", title hit + body snippet hit + running item + size badges)
        NSApp.appearance = NSAppearance(named: .aqua)
        panel.historyQuery = "Mermaid"
        await panel.refreshHistory()
        panel.historyPopoverPresented = true
        try await settle(mainWindow, ms: 650)
        try await wait(seconds: 6, until: "历史弹出面板窗口显示") { findPopoverWindow() != nil }
        try await Task.sleep(for: .milliseconds(450))
        try await capture("01-history-popover-light.png", window: mainWindow)

        // 2. Dark mode history popover (showing search query "Mermaid", title hit + body snippet hit + running item + size badges)
        NSApp.appearance = NSAppearance(named: .darkAqua)
        panel.historyQuery = "Mermaid"
        await panel.refreshHistory()
        try await settle(mainWindow, ms: 450)
        try await Task.sleep(for: .milliseconds(350))
        try await capture("02-history-popover-dark.png", window: mainWindow)

        // 3. Single-delete with usable snapshot confirmation alert (Light mode)
        panel.historyPopoverPresented = false
        NSApp.appearance = NSAppearance(named: .aqua)
        panel.historyQuery = ""
        await panel.refreshHistory()
        try await settle(mainWindow, ms: 400)
        if let snapItem = panel.historyItems.first(where: { $0.detail.base.id == s1.id }) {
            panel.requestDeleteHistoryItem(snapItem)
            try await wait(seconds: 6, until: "单删确认弹窗显示") { mainWindow.attachedSheet != nil }
            try await Task.sleep(for: .milliseconds(450))
            try await capture("03-delete-snapshot-confirm-light.png", window: mainWindow)
            if let sheet = mainWindow.attachedSheet {
                mainWindow.endSheet(sheet)
            }
            panel.pendingHistoryDeleteConfirmation = nil
            try await Task.sleep(for: .milliseconds(300))
        }

        // 4. Batch cleanup confirmation alert with snapshot warning (Dark mode)
        NSApp.appearance = NSAppearance(named: .darkAqua)
        try await settle(mainWindow, ms: 350)
        await panel.requestEndedSessionsCleanup()
        try await wait(seconds: 6, until: "批量清理确认弹窗显示") { mainWindow.attachedSheet != nil }
        try await Task.sleep(for: .milliseconds(450))
        try await capture("04-batch-cleanup-confirm-dark.png", window: mainWindow)
        if let sheet = mainWindow.attachedSheet {
            mainWindow.endSheet(sheet)
        }
        panel.pendingHistoryCleanupConfirmation = nil

        return [
            "mode": "agent-hist-01-snapshots",
            "shots": shots,
            "history_count": panel.historyItems.count,
        ]
    }
}

/// 主线程响应间隔：快照/复制在后台时不应出现长阻塞。
@MainActor
private final class GapRecorder {
    private var task: Task<Void, Never>?
    private var last = 0.0
    private(set) var maxGapMilliseconds = 0.0

    func start() {
        last = ProcessInfo.processInfo.systemUptime
        task = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(5))
                guard let self else { return }
                let now = ProcessInfo.processInfo.systemUptime
                self.maxGapMilliseconds = max(self.maxGapMilliseconds, (now - self.last) * 1000)
                self.last = now
            }
        }
    }

    func stop() {
        task?.cancel()
        task = nil
    }
}

/// 另一窗口写入的完成状态；轮询在主线程，实际写入在后台任务。
private final class Measurement: @unchecked Sendable {
    struct Sample {
        let completed: Bool
        let elapsed: Double
    }

    private let lock = NSLock()
    private var done = false
    private var duration = 0.0

    func finish(_ elapsed: Double) {
        lock.lock()
        duration = elapsed
        done = true
        lock.unlock()
    }

    var snapshot: Sample {
        lock.lock()
        defer { lock.unlock() }
        return Sample(completed: done, elapsed: duration)
    }
}
#endif
