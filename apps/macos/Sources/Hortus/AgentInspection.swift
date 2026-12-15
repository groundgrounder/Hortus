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

    private static func ensureAgent(_ controller: TerminalController) throws -> TerminalTab {
        guard let tab = controller.newAgentTab() else { throw CocoaError(.coderValueNotFound) }
        return tab
    }

    /// 外部检查用来判断时机的标记目录；应用只写标记，不阻塞快照。
    private static func markerDirectory(_ arguments: [String]) throws -> URL {
        guard let path = argument("agent-marker", in: arguments) else {
            throw CocoaError(.coderValueNotFound)
        }
        return URL(fileURLWithPath: path)
    }

    private static func writeMarker(_ marker: URL, _ name: String) {
        _ = FileManager.default.createFile(
            atPath: marker.appendingPathComponent(name).path, contents: Data())
    }

    /// 快照记录在扫描前先写 `preparing`；检查据此在快照进行中操作。
    private static func waitPreparing(_ workspace: Workspace, seconds: Double = 120) async throws {
        let directory = URL(fileURLWithPath: workspace.core?.dataDirectory() ?? "")
            .appendingPathComponent("agent-sessions")
        try await wait(seconds: seconds, until: "出现 preparing 会话") {
            let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
            for name in names {
                let metadata = directory.appendingPathComponent(name).appendingPathComponent("session.json")
                if let text = try? String(contentsOf: metadata, encoding: .utf8),
                   text.contains("\"preparing\"") {
                    return true
                }
            }
            return false
        }
    }

    private static func waitSessionState(
        _ workspace: Workspace, _ state: String, seconds: Double
    ) async throws -> [[String: Any]] {
        var latest: [[String: Any]] = []
        try await wait(seconds: seconds, until: "会话进入 \(state)") {
            latest = sessions(workspace)
            return latest.contains { $0["state"] as? String == state }
        }
        return latest
    }

    static func run(workspace: Workspace, layout: Layout, arguments: [String]) async throws -> [String: Any] {
        let mode = argument("agent-mode", in: arguments) ?? "launch"
        let scratchDirectory = argument("agent-scratch", in: arguments)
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
        let controller = workspace.terminals
        workspace.showTerminal()
        var result: [String: Any] = ["mode": mode, "root": workspace.root ?? ""]
        if let delay = argument("agent-gate-delay", in: arguments).flatMap(Double.init) {
            controller.inspectionSetGateDelay(delay)
        }
        if mode.hasPrefix("late-") || mode == "preparing" {
            controller.inspectionSetGateDelay(
                argument("agent-gate-delay", in: arguments).flatMap(Double.init) ?? 30)
        }

        switch mode {
        case "history":
            result["app_start_recovered"] = workspace.application?.recoveredSessions ?? 0
            result["recovered"] = (try? workspace.core?.recoverAgentSessions()) ?? 0
            result["sessions"] = sessions(workspace, all: true)
            result["tabs"] = tabStates(controller)

        case "launch", "fail", "preparing", "exit":
            let firstShell = try await ensureShell(controller)
            send(firstShell, "printf 'HORTUS_SHELL_READY\\n'")
            try await wait(seconds: 10, until: "普通 shell 响应") {
                screen(firstShell).contains("HORTUS_SHELL_READY")
            }
            let tab = try ensureAgent(controller)
            if mode == "launch" {
                send(firstShell, "printf 'HORTUS_AFTER_PREPARE\\n'")
            }
            let gap: GapRecorder? = mode == "preparing" || mode == "launch" ? GapRecorder() : nil
            gap?.start()
            if mode == "preparing" {
                try await wait(seconds: 60, until: "快照完成并等待 exec") {
                    tab.agentSessionID != nil && tab.agentPhase == .preparing
                }
            } else {
                try await wait(seconds: 90, until: "Agent 进入运行、退出或失败") {
                    switch tab.agentPhase {
                    case .running: tab.session.inspectionShellPid > 0
                    case .exited, .failed: true
                    case .idle, .preparing: false
                    }
                }
            }
            gap?.stop()
            if mode == "exit" {
                try await wait(seconds: 60, until: "Agent 进程退出") {
                    if case .exited = tab.agentPhase { return true }
                    return false
                }
            }
            if case .running = tab.agentPhase { try await waitScratch(scratchDirectory) }
            if mode == "launch" {
                // 快照期间主线程仍处理 shell 的 PTY 输入与输出。
                try await wait(seconds: 10, until: "准备期间 shell 仍可执行") {
                    screen(firstShell).contains("HORTUS_AFTER_PREPARE")
                }
                result["max_main_gap_ms"] = gap?.maxGapMilliseconds ?? 0
            }
            result["tabs"] = tabStates(controller)
            result["sessions"] = sessions(workspace)
            result["scratch"] = scratch(scratchDirectory)
            result["shell_alive"] = alive(firstShell.session.inspectionShellPid)
            result["agent_tab"] = tab.id.uuidString
            if case .failed(let message) = tab.agentPhase { result["failure"] = message }
            if case .exited(let code) = tab.agentPhase { result["exit_code"] = code.map { Int($0) } ?? -1 }
            if mode == "preparing" {
                result["snapshot_ready_before_exec"] = tab.agentSessionID != nil
                if let window = workspace.application?.records.first(where: { $0.workspace === workspace })?.window {
                    let generation = tab.generation, session = tab.agentSessionID
                    let moved = try await dragTerminal(tab, to: .right, layout: layout, window: window,
                                                       step: "preparing_to_right")
                    let right = layout.region(containing: .terminal(tab.id)) == .right
                        && tab.generation == generation && tab.agentSessionID == session
                        && tab.agentPhase == .preparing
                    _ = try await dragTerminal(tab, to: .bottom, layout: layout, window: window,
                                               step: "preparing_to_bottom")
                    result["preparing_drag_valid"] = moved && right && tab.generation == generation
                        && tab.agentSessionID == session && tab.agentPhase == .preparing
                }
            }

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

            let gap = GapRecorder()
            gap.start()
            guard let agentTab = controller.newAgentTab() else { throw CocoaError(.coderValueNotFound) }
            try await wait(seconds: 90, until: "Agent 运行") {
                agentTab.agentPhase == .running && agentTab.session.inspectionShellPid > 0
            }
            try await waitScratch(scratchDirectory)
            gap.stop()
            result["max_main_gap_ms"] = gap.maxGapMilliseconds

            #if DEBUG
            // 连续真实拖动：每次完整 HID 序列只执行一次；跨区后 PID、cwd、scrollback、
            // Agent 会话与视图身份不变，迟到的旧会话回调不能清掉新拖动。
            if let window = workspace.application?.records.first(where: { $0.workspace === workspace })?.window {
                // 静态大纲先放左侧，第二个 Shell 作为右侧落点组；拖动本身仍走真实 HID。
                layout.moveToRegion(.tool(.outline), .left)
                layout.moveToRegion(.terminal(second.id), .right)
                try await Task.sleep(for: .milliseconds(400))

                let agentTool = ToolID.terminal(agentTab.id)
                let shellTool = ToolID.terminal(first.id)
                let outlineTool = ToolID.tool(.outline)
                let agentPidBefore = agentTab.session.inspectionShellPid
                let agentSessionBefore = agentTab.agentSessionID
                let agentCwdBefore = currentDirectory(agentPidBefore) ?? ""
                let agentBufferBefore = collapsedScreen(agentTab)
                let agentViewBefore = agentTab.session.inspectionView
                let shellCwdBefore = currentDirectory(firstPid) ?? ""
                let shellViewBefore = first.session.inspectionView
                let secondCwdBefore = currentDirectory(secondPid) ?? ""
                let secondViewBefore = second.session.inspectionView
                var steps: [[String: Any]] = []
                func recordStep(_ name: String, _ ok: Bool, _ tool: ToolID, _ detail: [String: Any] = [:]) {
                    steps.append(["step": name, "ok": ok,
                                  "region": layout.region(containing: tool)?.rawValue ?? "nil",
                                  "dragging": layout.dragging?.id ?? "nil"]
                        .merging(detail) { current, _ in current })
                }

                // Agent 底部 → 右侧 → 底部。
                let agentToRight = try await dragTerminal(agentTab, to: .right, layout: layout, window: window,
                                                          step: "agent_to_right")
                try await waitDrag("Agent 拖到右侧", layout: layout, region: .right, tool: agentTool)
                let agentRegionRight = layout.region(containing: agentTool) == .right
                let agentPidRight = agentTab.session.inspectionShellPid == agentPidBefore
                let agentSessionRight = agentTab.agentSessionID == agentSessionBefore
                let agentCwdRight = (currentDirectory(agentPidBefore) ?? "") == agentCwdBefore
                let agentBufferRight = collapsedScreen(agentTab) == agentBufferBefore
                let agentViewRight = agentTab.session.inspectionView === agentViewBefore
                let agentRightOK = agentRegionRight && controller.tab(agentTab.id) === agentTab
                    && agentPidRight && agentSessionRight && agentCwdRight && agentBufferRight && agentViewRight
                recordStep("agent_to_right", agentToRight && agentRightOK, agentTool, [
                    "event": agentToRight, "region_ok": agentRegionRight, "pid": agentPidRight,
                    "session": agentSessionRight, "cwd": agentCwdRight, "buffer": agentBufferRight,
                    "view": agentViewRight,
                ])

                let agentToBottom = try await dragTerminal(agentTab, to: .bottom, layout: layout, window: window,
                                                           step: "agent_to_bottom")
                try await waitDrag("Agent 拖回底部", layout: layout, region: .bottom, tool: agentTool)
                let agentRegionBottom = layout.region(containing: agentTool) == .bottom
                let agentPidBottom = agentTab.session.inspectionShellPid == agentPidBefore
                let agentSessionBottom = agentTab.agentSessionID == agentSessionBefore
                let agentCwdBottom = (currentDirectory(agentPidBefore) ?? "") == agentCwdBefore
                let agentBufferBottom = collapsedScreen(agentTab) == agentBufferBefore
                let agentViewBottom = agentTab.session.inspectionView === agentViewBefore
                let agentBottomOK = agentRegionBottom && agentPidBottom && agentSessionBottom
                    && agentCwdBottom && agentBufferBottom && agentViewBottom
                recordStep("agent_to_bottom", agentToBottom && agentBottomOK, agentTool, [
                    "event": agentToBottom, "region_ok": agentRegionBottom, "pid": agentPidBottom,
                    "session": agentSessionBottom, "cwd": agentCwdBottom, "buffer": agentBufferBottom,
                    "view": agentViewBottom,
                ])

                // Shell 底部 → 左侧 → 底部。
                let shellToLeft = try await dragTerminal(first, to: .left, layout: layout, window: window,
                                                         step: "shell_to_left")
                try await waitDrag("Shell 拖到左侧", layout: layout, region: .left, tool: shellTool)
                let shellRegionLeft = layout.region(containing: shellTool) == .left
                let shellPidLeft = first.session.inspectionShellPid == firstPid
                let shellCwdLeft = (currentDirectory(firstPid) ?? "") == shellCwdBefore
                let shellBufferLeft = screen(first).contains("HORTUS_TAB_ONE")
                let shellViewLeft = first.session.inspectionView === shellViewBefore
                let shellLeftOK = shellRegionLeft && shellPidLeft && shellCwdLeft && shellBufferLeft && shellViewLeft
                recordStep("shell_to_left", shellToLeft && shellLeftOK, shellTool, [
                    "event": shellToLeft, "region_ok": shellRegionLeft, "pid": shellPidLeft,
                    "cwd": shellCwdLeft, "buffer": shellBufferLeft, "view": shellViewLeft,
                ])

                let shellToBottom = try await dragTerminal(first, to: .bottom, layout: layout, window: window,
                                                           step: "shell_to_bottom")
                try await waitDrag("Shell 拖回底部", layout: layout, region: .bottom, tool: shellTool)
                let shellRegionBottom = layout.region(containing: shellTool) == .bottom
                let shellPidBottom = first.session.inspectionShellPid == firstPid
                let shellCwdBottom = (currentDirectory(firstPid) ?? "") == shellCwdBefore
                let shellBufferBottom = screen(first).contains("HORTUS_TAB_ONE")
                let shellViewBottom = first.session.inspectionView === shellViewBefore
                let shellBottomOK = shellRegionBottom && shellPidBottom && shellCwdBottom
                    && shellBufferBottom && shellViewBottom
                recordStep("shell_to_bottom", shellToBottom && shellBottomOK, shellTool, [
                    "event": shellToBottom, "region_ok": shellRegionBottom, "pid": shellPidBottom,
                    "cwd": shellCwdBottom, "buffer": shellBufferBottom, "view": shellViewBottom,
                ])

                // 静态大纲 左 → 右 → 底部。
                let staticToRight = try await dragTool(outlineTool, to: .right, layout: layout, window: window,
                                                       step: "static_to_right")
                try await waitDrag("大纲拖到右侧", layout: layout, region: .right, tool: outlineTool)
                let staticRegionRight = layout.region(containing: outlineTool) == .right
                let staticUniqueRight = layout.staticTools.filter { $0 == .outline }.count == 1
                let staticPidsRight = first.session.inspectionShellPid == firstPid
                    && second.session.inspectionShellPid == secondPid
                    && agentTab.session.inspectionShellPid == agentPidBefore
                let staticRightOK = staticRegionRight && staticUniqueRight && staticPidsRight
                recordStep("static_to_right", staticToRight && staticRightOK, outlineTool, [
                    "event": staticToRight, "region_ok": staticRegionRight, "unique": staticUniqueRight,
                    "terminal_pids": staticPidsRight,
                ])

                let staticToBottom = try await dragTool(outlineTool, to: .bottom, layout: layout, window: window,
                                                        step: "static_to_bottom")
                try await waitDrag("大纲拖回底部", layout: layout, region: .bottom, tool: outlineTool)
                let staticRegionBottom = layout.region(containing: outlineTool) == .bottom
                let staticUniqueBottom = layout.staticTools.filter { $0 == .outline }.count == 1
                let staticPidsBottom = first.session.inspectionShellPid == firstPid
                    && second.session.inspectionShellPid == secondPid
                    && agentTab.session.inspectionShellPid == agentPidBefore
                let staticBottomOK = staticRegionBottom && staticUniqueBottom && staticPidsBottom
                recordStep("static_to_bottom", staticToBottom && staticBottomOK, outlineTool, [
                    "event": staticToBottom, "region_ok": staticRegionBottom, "unique": staticUniqueBottom,
                    "terminal_pids": staticPidsBottom,
                ])

                // 无效落点：拖到标题栏松开，布局与进程都不变。
                let invalidRegionBefore = layout.region(containing: agentTool)
                let displayHeight = CGDisplayBounds(CGMainDisplayID()).height
                let invalidPoint = CGPoint(x: window.frame.midX, y: displayHeight - (window.frame.maxY - 10))
                let invalidDragged = try await ToolDragInspection.drag(
                    from: agentTool.probeName, to: invalidPoint,
                    containedIn: layout.group(containing: agentTool).map { "group-tabs-\($0.id.uuidString)" },
                    window: window, step: "invalid_drop")
                try await wait(seconds: 3, until: "无效落点后拖动状态收起") { layout.dragging == nil }
                try await Task.sleep(for: .milliseconds(300))
                let invalidRegion = layout.region(containing: agentTool)
                let invalidOK = invalidRegion == invalidRegionBefore && layout.dragging == nil
                    && agentTab.session.inspectionShellPid == agentPidBefore
                    && agentTab.agentSessionID == agentSessionBefore
                recordStep("invalid_drop", invalidDragged && invalidOK, agentTool, [
                    "event": invalidDragged, "region_before": invalidRegionBefore?.rawValue ?? "nil",
                    "region_after": invalidRegion?.rawValue ?? "nil",
                ])

                // 取消：拖离后按 Escape，布局不变、标签不丢。
                let cancelRegionBefore = layout.region(containing: shellTool)
                let cancelled = try await ToolDragInspection.cancel(
                    from: shellTool.probeName,
                    containedIn: layout.group(containing: shellTool).map { "group-tabs-\($0.id.uuidString)" },
                    window: window, step: "cancel")
                try await wait(seconds: 3, until: "取消后拖动状态收起") { layout.dragging == nil }
                let cancelOK = layout.region(containing: shellTool) == cancelRegionBefore
                    && layout.dragging == nil
                    && first.session.inspectionShellPid == firstPid
                    && first.session.inspectionView === shellViewBefore
                recordStep("cancel", cancelled && cancelOK, shellTool, [
                    "event": cancelled, "region_before": cancelRegionBefore?.rawValue ?? "nil",
                ])

                let finalPids = [first.session.inspectionShellPid, second.session.inspectionShellPid,
                                 agentTab.session.inspectionShellPid]
                let finalCwds = [currentDirectory(firstPid) ?? "", currentDirectory(secondPid) ?? "",
                                 currentDirectory(agentPidBefore) ?? ""]
                let finalViews = [first.session.inspectionView === shellViewBefore,
                                  second.session.inspectionView === secondViewBefore,
                                  agentTab.session.inspectionView === agentViewBefore]
                let invariants: [String: Any] = [
                    "pids": [Int(firstPid), Int(secondPid), Int(agentPidBefore)],
                    "pids_same": finalPids == [firstPid, secondPid, agentPidBefore],
                    "cwds_same": finalCwds == [shellCwdBefore, secondCwdBefore, agentCwdBefore],
                    "views_same": finalViews.allSatisfy { $0 },
                    "agent_session_same": agentTab.agentSessionID == agentSessionBefore,
                    "buffers_marked": screen(first).contains("HORTUS_TAB_ONE")
                        && screen(second).contains("HORTUS_TAB_TWO")
                        && collapsedScreen(agentTab) == agentBufferBefore,
                ]
                result["real_drag"] = [
                    "agent_to_right": agentToRight && agentRightOK,
                    "agent_to_bottom": agentToBottom && agentBottomOK,
                    "shell_to_left": shellToLeft && shellLeftOK,
                    "shell_to_bottom": shellToBottom && shellBottomOK,
                    "static_to_right": staticToRight && staticRightOK,
                    "static_to_bottom": staticToBottom && staticBottomOK,
                    "invalid_drop": invalidDragged && invalidOK,
                    "cancel": cancelled && cancelOK,
                ]
                result["real_drag_steps"] = steps
                result["real_drag_detail"] = [
                    "agent_event": agentToRight,
                    "agent_region_right": agentRegionRight,
                    "agent_pid_right": agentPidRight,
                    "agent_session_right": agentSessionRight,
                    "agent_cwd_right": agentCwdRight,
                    "agent_buffer_right": agentBufferRight,
                    "agent_view_right": agentViewRight,
                    "agent_bottom": agentBottomOK,
                    "agent_region_bottom": agentRegionBottom,
                    "agent_pid_bottom": agentPidBottom,
                    "agent_session_bottom": agentSessionBottom,
                    "agent_buffer_bottom": agentBufferBottom,
                    "agent_view_bottom": agentViewBottom,
                    "shell_left_event": shellToLeft,
                    "shell_left_ok": shellLeftOK,
                    "shell_bottom_ok": shellBottomOK,
                    "static_right_event": staticToRight,
                    "static_right_ok": staticRightOK,
                    "static_bottom_event": staticToBottom,
                    "static_bottom_ok": staticBottomOK,
                    "invalid_event": invalidDragged,
                    "invalid_ok": invalidOK,
                    "cancel_event": cancelled,
                    "cancel_dragging": layout.dragging == nil,
                    "cancel_pid_same": first.session.inspectionShellPid == firstPid,
                ]
                result["real_drag_invariants"] = invariants
                result["drag_sessions"] = DragInspection.sessionSummary()
                result["drag_trace"] = DragInspection.dump()
            }
            #endif

            // 切换标签不重启进程、不清空 scrollback。
            controller.select(first)
            try await Task.sleep(for: .milliseconds(150))
            controller.select(second)
            try await Task.sleep(for: .milliseconds(150))
            controller.select(agentTab)
            try await Task.sleep(for: .milliseconds(150))
            result["switch_pids"] = [Int(first.session.inspectionShellPid), Int(second.session.inspectionShellPid),
                                     Int(agentTab.session.inspectionShellPid)]
            result["switch_markers"] = screen(first).contains("HORTUS_TAB_ONE")
                && screen(second).contains("HORTUS_TAB_TWO")
                && screen(first).count >= firstBuffer.count * 8 / 10
                && screen(second).count >= secondBuffer.count * 8 / 10

            // 停靠移动只复用视图，不重启进程。
            layout.moveToRegion(.terminal(first.id), .right)
            try await Task.sleep(for: .milliseconds(300))
            layout.moveToRegion(.terminal(first.id), .bottom)
            try await Task.sleep(for: .milliseconds(300))
            result["dock_pids"] = [Int(first.session.inspectionShellPid), Int(second.session.inspectionShellPid),
                                   Int(agentTab.session.inspectionShellPid)]
            result["dock_markers"] = screen(first).contains("HORTUS_TAB_ONE")
                && screen(second).contains("HORTUS_TAB_TWO")
                && screen(first).count >= firstBuffer.count * 8 / 10
                && screen(second).count >= secondBuffer.count * 8 / 10

            // 焦点与清屏只作用于当前标签。
            controller.select(first)
            try await wait(seconds: 3, until: "当前终端切到第一个 Shell") { controller.current === first }
            controller.focus()
            try await wait(seconds: 3, until: "第一个 Shell 获得焦点") {
                first.session.inspectionView?.window?.firstResponder === first.session.inspectionView
            }
            let focusFirst = first.session.inspectionView?.window?.firstResponder === first.session.inspectionView
            controller.select(second)
            try await wait(seconds: 3, until: "当前终端切到第二个 Shell") { controller.current === second }
            controller.focus()
            try await wait(seconds: 3, until: "第二个 Shell 获得焦点") {
                second.session.inspectionView?.window?.firstResponder === second.session.inspectionView
            }
            let focusSecond = second.session.inspectionView?.window?.firstResponder === second.session.inspectionView
            result["focus"] = [focusFirst, focusSecond,
                               first.session.inspectionView?.window != nil,
                               second.session.inspectionView?.window != nil]
            controller.clearScreen()
            try await wait(seconds: 3, until: "清屏移除第二个 Shell 的标记") {
                !screen(second).contains("HORTUS_TAB_TWO")
            }
            result["focus_isolated"] = focusFirst && focusSecond
            result["focus_detail"] = [
                "first_view_attached": first.session.inspectionView?.window != nil,
                "second_view_attached": second.session.inspectionView?.window != nil,
                "current_is_first": controller.current === first,
                "first_is_first_responder": first.session.inspectionView?.window?.firstResponder === first.session.inspectionView,
                "second_is_first_responder": second.session.inspectionView?.window?.firstResponder === second.session.inspectionView,
            ]
            result["clear_isolated"] = !screen(second).contains("HORTUS_TAB_TWO")
                && screen(first).contains("HORTUS_SESSION_ENV=unset")
                && screen(first).contains("HORTUS_TAB_ONE")
                && first.session.inspectionShellPid == firstPid

            // 关闭一个标签只终止它自己的进程组。
            let agentPid = agentTab.session.inspectionShellPid
            await controller.close(second)
            try await Task.sleep(for: .milliseconds(300))
            result["closed_tab_pid"] = Int(secondPid)
            result["closed_dead"] = !alive(secondPid)
            result["other_shell_alive"] = alive(firstPid) && first.session.inspectionShellPid == firstPid
            result["agent_alive"] = alive(agentPid) && agentTab.session.inspectionShellPid == agentPid
            result["tabs"] = tabStates(controller)
            result["sessions"] = sessions(workspace)
            result["scratch"] = scratch(scratchDirectory)
            result["shell_cwds_after"] = [currentDirectory(firstPid) ?? ""]
            result["buffers_after_close"] = screen(first).contains("HORTUS_TAB_ONE")
            // 截图停在仍有输出的 shell 标签，而不是安静的 Agent。
            controller.select(first)
            try await Task.sleep(for: .milliseconds(150))

        case "restart":
            _ = try await ensureShell(controller)
            let tab = try ensureAgent(controller)
            try await wait(seconds: 90, until: "第一次 Agent 结束") {
                if case .exited = tab.agentPhase { return true }
                return false
            }
            try await waitScratch(scratchDirectory)
            let firstID = tab.agentSessionID ?? ""
            result["first_session"] = firstID
            controller.restart(tab)
            try await wait(seconds: 90, until: "新会话 ID 与新快照") {
                guard let id = tab.agentSessionID, id != firstID else { return false }
                switch tab.agentPhase {
                case .running, .exited: return true
                case .idle, .preparing, .failed: return false
                }
            }
            result["second_session"] = tab.agentSessionID ?? ""
            try await Task.sleep(for: .milliseconds(300))
            result["tabs"] = tabStates(controller)
            result["sessions"] = sessions(workspace)
            result["scratch"] = scratch(scratchDirectory)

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
            // 子进程 fork 后先继承应用 cwd，再由当前目录参数切换；等切换完成再取样。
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

        case "late-close-tab":
            let first = try await ensureShell(controller)
            let tab = try ensureAgent(controller)
            try await wait(seconds: 90, until: "快照完成") { tab.agentSessionID != nil }
            result["session_before"] = tab.agentSessionID ?? ""
            await controller.close(tab)
            try await Task.sleep(for: .milliseconds(1500))
            result["sessions"] = sessions(workspace)
            result["tabs"] = tabStates(controller)
            result["scratch"] = scratch(scratchDirectory)
            result["shell_alive"] = alive(first.session.inspectionShellPid)

        case "late-vault":
            let tab = try ensureAgent(controller)
            try await wait(seconds: 90, until: "快照完成") { tab.agentSessionID != nil }
            result["session_before"] = tab.agentSessionID ?? ""
            await workspace.releaseDocuments()
            try await Task.sleep(for: .milliseconds(1500))
            result["sessions"] = sessions(workspace)
            result["tabs"] = tabStates(controller)
            result["scratch"] = scratch(scratchDirectory)

        case "late-window":
            guard let secondVault = argument("agent-second-vault", in: arguments) else {
                throw CocoaError(.coderValueNotFound)
            }
            let tab = try ensureAgent(controller)
            try await wait(seconds: 90, until: "快照完成") { tab.agentSessionID != nil }
            result["session_before"] = tab.agentSessionID ?? ""
            await workspace.openFolder(secondVault)
            try await Task.sleep(for: .milliseconds(500))
            guard let record = workspace.application?.records.first(where: { $0.workspace === workspace }) else {
                throw CocoaError(.coderValueNotFound)
            }
            record.window?.performClose(nil)
            try await Task.sleep(for: .milliseconds(1500))
            result["sessions"] = sessions(workspace)
            result["scratch"] = scratch(scratchDirectory)

        case "late-quit":
            let tab = try ensureAgent(controller)
            try await wait(seconds: 90, until: "快照完成") { tab.agentSessionID != nil }
            result["session_before"] = tab.agentSessionID ?? ""
            result["sessions"] = sessions(workspace)
            result["scratch"] = scratch(scratchDirectory)

        case "during-close-tab":
            let first = try await ensureShell(controller)
            let tab = try ensureAgent(controller)
            try await waitPreparing(workspace)
            await controller.close(tab)
            result["sessions"] = try await waitSessionState(workspace, "cancelled", seconds: 30)
            result["tabs"] = tabStates(controller)
            result["scratch"] = scratch(scratchDirectory)
            result["shell_alive"] = alive(first.session.inspectionShellPid)

        case "during-vault":
            _ = try await ensureShell(controller)
            _ = try ensureAgent(controller)
            try await waitPreparing(workspace)
            await workspace.releaseDocuments()
            result["sessions"] = try await waitSessionState(workspace, "cancelled", seconds: 30)
            result["scratch"] = scratch(scratchDirectory)

        case "during-window":
            guard let secondVault = argument("agent-second-vault", in: arguments),
                  let application = workspace.application else {
                throw CocoaError(.coderValueNotFound)
            }
            _ = try await ensureShell(controller)
            _ = try ensureAgent(controller)
            try await waitPreparing(workspace)
            await workspace.openFolder(secondVault)
            try await Task.sleep(for: .milliseconds(300))
            guard let record = application.records.first(where: { $0.workspace === workspace }) else {
                throw CocoaError(.coderValueNotFound)
            }
            let started = ProcessInfo.processInfo.systemUptime
            record.window?.performClose(nil)
            try await Task.sleep(for: .milliseconds(300))
            result["window_close_ms"] = (ProcessInfo.processInfo.systemUptime - started) * 1000
            result["sessions"] = try await waitSessionState(workspace, "cancelled", seconds: 30)
            result["scratch"] = scratch(scratchDirectory)

        case "during-quit":
            _ = try await ensureShell(controller)
            _ = try ensureAgent(controller)
            try await waitPreparing(workspace)
            // 快照仍在进行时请求退出；结果写出后应用立即终止。
            writeMarker(try markerDirectory(arguments), "quit")
            result["quit"] = true

        case "during-hold":
            _ = try ensureAgent(controller)
            try await waitPreparing(workspace)
            writeMarker(try markerDirectory(arguments), "holding")
            try await Task.sleep(for: .seconds(120))

        case "during-saves":
            guard let core = workspace.core,
                  let root = workspace.root else { throw CocoaError(.coderValueNotFound) }
            _ = try await ensureShell(controller)
            // 先建立一个 ready 会话，作为状态写入对象。
            let baseline = try await Task.detached { try core.beginAgentSession(vault: root) }.value
            let tab = try ensureAgent(controller)
            try await waitPreparing(workspace)
            let measurement = Measurement()
            let gap = GapRecorder()
            gap.start()
            Task.detached {
                let before = ProcessInfo.processInfo.systemUptime
                _ = try? core.saveLayout(json: Self.persistedLayoutJSON)
                _ = try? core.saveWindowSession(json: Self.emptySessionJSON)
                _ = try? core.markAgentSession(id: baseline.id, state: "running", exitCode: nil)
                measurement.finish(ProcessInfo.processInfo.systemUptime - before)
            }
            let deadline = ProcessInfo.processInfo.systemUptime + 1.2
            while ProcessInfo.processInfo.systemUptime < deadline,
                  !measurement.snapshot.completed {
                try await Task.sleep(for: .milliseconds(20))
            }
            let sampled = measurement.snapshot
            gap.stop()
            result["save_within_2s"] = sampled.completed
            result["save_ms"] = sampled.elapsed * 1000
            result["max_main_gap_ms"] = gap.maxGapMilliseconds
            try await wait(seconds: 30, until: "快照完成并尝试启动") {
                switch tab.agentPhase {
                case .running, .exited, .failed: return true
                case .idle, .preparing: return false
                }
            }
            // argv 由假 Agent 进程异步写入；读取前等它落盘。
            try await waitScratch(scratchDirectory)
            result["tabs"] = tabStates(controller)
            result["sessions"] = sessions(workspace)
            result["scratch"] = scratch(scratchDirectory)
            result["baseline"] = baseline.id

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
        layout.visible[.bottom] = false
        layout.visible[.right] = true
        layout.size[.right] = 380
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
        panel.phase = .ready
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
        mainWindow.makeKeyAndOrderFront(nil)
        NSApp.activate()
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
        mainWindow.makeKeyAndOrderFront(nil)
        try await Task.sleep(for: .milliseconds(500))
        let darkViews = try await waitRichRendered()
        let darkCodeBlocks = darkViews.first?.inspectionCodeBlockCount ?? 0
        let darkMathCount = darkViews.first?.inspectionMathCount ?? 0
        let darkDiagramCount = darkViews.first?.inspectionDiagramCount ?? 0
        let darkHasTable = darkViews.first?.inspectionHasTable ?? false
        let shot2 = URL(fileURLWithPath: outputDir).appendingPathComponent("02-agent-panel-dark.png").path
        try await AppDelegate.snapshot(to: shot2, window: mainWindow)

        // 3. 深色模式：展开过程组 + 无卡片 3 控件审批行 + 上下文芯片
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
                AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow Once"),
                AgentApprovalOptionInfo(kind: .allowAlways, label: "Always Allow"),
                AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
                AgentApprovalOptionInfo(kind: .rejectAlways, label: "Reject Always"),
            ]
        )
        var resolvedApproval = AgentApprovalItem.make(
            approvalId: 41,
            turnId: 2,
            title: "read_note Architecture.md",
            options: [
                AgentApprovalOptionInfo(kind: .allowOnce, label: "Allow Once"),
                AgentApprovalOptionInfo(kind: .rejectOnce, label: "Deny"),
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
        let shot3 = URL(fileURLWithPath: outputDir).appendingPathComponent("03-agent-panel-trace-approval-dark.png").path
        try await AppDelegate.snapshot(to: shot3, window: mainWindow)

        // 4. 浅色模式：Settings -> Agent 结构化配置档页面
        NSApp.appearance = NSAppearance(named: .aqua)
        try await Task.sleep(for: .milliseconds(250))
        let existingWindows = Set(NSApp.windows.map { ObjectIdentifier($0) })
        application.openSettings(tab: .agent)
        try await Task.sleep(for: .milliseconds(450))
        if !NSApp.windows.contains(where: {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existingWindows.contains(ObjectIdentifier($0))
                && !($0.delegate is VaultWindowDelegate)
        }) {
            _ = NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
        }
        try await wait(seconds: 15, until: "设置窗口打开并加载 Agent 页") {
            guard let model = SettingsInspectionBridge.current, !model.loading else { return false }
            return NSApp.windows.contains {
                $0.isVisible && $0.styleMask.contains(.titled)
                    && !existingWindows.contains(ObjectIdentifier($0))
                    && !($0.delegate is VaultWindowDelegate)
            }
        }
        if let settingsModel = SettingsInspectionBridge.current {
            settingsModel.tab = .agent
        }
        guard let settingsWindow = NSApp.windows.first(where: {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existingWindows.contains(ObjectIdentifier($0))
                && !($0.delegate is VaultWindowDelegate)
        }) else {
            throw CocoaError(.fileWriteUnknown)
        }
        settingsWindow.makeKeyAndOrderFront(nil)
        NSApp.activate()
        try await Task.sleep(for: .milliseconds(450))
        settingsWindow.layoutIfNeeded()
        settingsWindow.displayIfNeeded()
        let shot4 = URL(fileURLWithPath: outputDir).appendingPathComponent("04-settings-agent-light.png").path
        try await AppDelegate.snapshot(to: shot4, window: settingsWindow)

        return [
            "mode": "panel-demo-snapshots",
            "shots": [shot1, shot2, shot3, shot4],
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
#endif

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
