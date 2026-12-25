#if DEBUG
import AppKit
import CoreGraphics
import Darwin
import Foundation
import HortusCore

/// 终端多标签启动自检（供 `tools/check-terminal.py` `--agent-mode=tabs` 使用）。
/// 仅在 Debug 构建编译；Release 二进制不包含此文件。
@MainActor
enum AgentInspection {
    private static func argument(_ name: String, in arguments: [String]) -> String? {
        arguments.first { $0.hasPrefix("--\(name)=") }.map { String($0.dropFirst(name.count + 3)) }
    }

    private static func wait(seconds: Double, until description: String, _ condition: () -> Bool) async throws {
        let deadline = ProcessInfo.processInfo.systemUptime + seconds
        while ProcessInfo.processInfo.systemUptime < deadline {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        throw NSError(domain: "Hortus.AgentInspection", code: 1,
                      userInfo: [NSLocalizedDescriptionKey: "等待超时：\(description)"])
    }

    private static func screen(_ tab: TerminalTab) -> String {
        guard let view = tab.session.attachedView else { return "" }
        return view.visibleRowsText(0..<view.terminalDimensions.rows).joined(separator: "\n")
    }

    private static func waitShell(_ tab: TerminalTab, seconds: Double = 10) async throws {
        try await wait(seconds: seconds, until: "Shell 启动完成") {
            tab.session.activeShellPid > 0 && tab.session.inspectionViewAttached
        }
    }

    private static func currentDirectory(_ pid: pid_t) -> String {
        var info = proc_vnodepathinfo()
        let size = Int32(MemoryLayout<proc_vnodepathinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &info, size) == size else { return "" }
        return withUnsafePointer(to: info.pvi_cdir.vip_path) {
            $0.withMemoryRebound(to: CChar.self, capacity: Int(MAXPATHLEN)) { String(cString: $0) }
        }
    }

    private static func alive(_ pid: pid_t) -> Bool {
        pid > 0 && kill(pid, 0) == 0
    }

    private static func sessions(_ workspace: Workspace) -> [[String: Any]] {
        guard let root = workspace.root, let core = workspace.core,
              let list = try? core.listAgentSessions(vault: root) else {
            return []
        }
        return list.map {
            ["id": $0.id, "state": $0.state, "usable": $0.usable, "exit_code": $0.exitCode ?? NSNull()]
        }
    }

    private static func tabStates(_ controller: TerminalController) -> [[String: Any]] {
        controller.inspectionTabStates()
    }

    private static func send(_ tab: TerminalTab, _ line: String) {
        tab.session.inspectionSend(line + "\n")
    }

    private static func ensureShell(_ controller: TerminalController) async throws -> TerminalTab {
        if controller.shellTabs.isEmpty { controller.newShellTab() }
        guard let tab = controller.shellTabs.first else { throw CocoaError(.coderValueNotFound) }
        try await waitShell(tab)
        return tab
    }

    static func run(workspace: Workspace, layout: Layout, arguments: [String]) async throws -> [String: Any] {
        let mode = argument("agent-mode", in: arguments) ?? "tabs"
        let controller = workspace.terminals
        workspace.showTerminal()
        var result: [String: Any] = ["mode": mode, "root": workspace.root ?? ""]

        switch mode {
        case "tabs":
            let first = try await ensureShell(controller)
            guard let second = controller.newShellTab() else { throw CocoaError(.coderValueNotFound) }
            try await waitShell(second)
            send(first, "printf 'HORTUS_SESSION_ENV=%s\\n' \"${HORTUS_AGENT_SESSION-unset}\"")
            send(first, "printf 'HORTUS_GUIDE_ENV=%s\\n' \"${HORTUS_AGENT_GUIDE_FILE-unset}\"")
            send(first, "printf 'HORTUS_SHELL_ID=%s\\n' \"$$\"")
            try await wait(seconds: 8, until: "Shell 环境输出") {
                let text = screen(first)
                return text.contains("HORTUS_SESSION_ENV=unset") && text.contains("HORTUS_GUIDE_ENV=unset")
                    && text.contains("HORTUS_SHELL_ID=\(first.session.activeShellPid)")
            }
            let firstPid = first.session.activeShellPid
            let secondPid = second.session.activeShellPid
            await controller.stopAndRemove(second.id)
            layout.remove(.terminal(second.id))
            try await wait(seconds: 5, until: "第二个 Shell 退出") { !alive(secondPid) }
            result["first_pid"] = firstPid
            result["second_pid"] = secondPid
            result["first_alive"] = alive(firstPid)
            result["second_alive"] = alive(secondPid)
            result["first_cwd"] = currentDirectory(firstPid)
            result["first_screen"] = screen(first)
            result["sessions"] = sessions(workspace)
            result["tabs"] = tabStates(controller)

        default:
            throw NSError(domain: "Hortus.AgentInspection", code: 2,
                          userInfo: [NSLocalizedDescriptionKey: "未知 agent-mode \(mode)"])
        }
        return result
    }
}
#endif
