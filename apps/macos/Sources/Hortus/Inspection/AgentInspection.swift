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
        if mode == "doc-assets-160" {
            return try await runDocAssets160(workspace: workspace, layout: layout, arguments: arguments)
        }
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

    /// 公开演示库 1.6.0 文档配图抓拍（严格后台无打扰、零光标悬停高亮、零私密路径）。
    private static func runDocAssets160(
        workspace: Workspace,
        layout: Layout,
        arguments: [String]
    ) async throws -> [String: Any] {
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        guard let outputDir = argument("doc-assets-output", in: arguments),
              let application = workspace.application,
              let mainWindow = application.records.first(where: { $0.workspace === workspace })?.window
                ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.coderValueNotFound)
        }
        let scene = argument("doc-assets-scene", in: arguments) ?? "reading"
        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)
        application.applyShowToolbarLabels(false)

        func clearFileTreeHover(in root: NSView?) {
            guard let root else { return }
            if let row = root as? FileTreeRowView, row.isHovered {
                row.isHovered = false
            }
            for child in root.subviews {
                clearFileTreeHover(in: child)
            }
        }

        func findFileTreeScroll(in root: NSView) -> FileTreeScrollView? {
            if let scroll = root as? FileTreeScrollView { return scroll }
            for child in root.subviews {
                if let found = findFileTreeScroll(in: child) { return found }
            }
            return nil
        }

        func syncFileTree(expandAll: Bool, selectPath: String) {
            guard let content = mainWindow.contentView,
                  let scroll = findFileTreeScroll(in: content),
                  let outline = scroll.documentView as? NSOutlineView else { return }
            if expandAll {
                outline.expandItem(nil, expandChildren: true)
            } else {
                outline.collapseItem(nil, collapseChildren: true)
            }
            outline.layoutSubtreeIfNeeded()
            let targetName = URL(fileURLWithPath: selectPath).lastPathComponent
            for row in 0..<outline.numberOfRows {
                if let rowView = outline.rowView(atRow: row, makeIfNecessary: false) as? FileTreeRowView {
                    rowView.isHovered = false
                }
                if let cell = outline.view(atColumn: 0, row: row, makeIfNecessary: false),
                   let field = cell.subviews.compactMap({ $0 as? NSTextField }).first,
                   field.stringValue == targetName {
                    outline.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                }
            }
            clearFileTreeHover(in: outline)
        }

        func scrollNoteToTop(_ view: DiagramTextView) {
            guard let scroll = view.enclosingScrollView else { return }
            let topY: CGFloat = scroll.documentView?.isFlipped == true ? -scroll.contentInsets.top : max(0, (scroll.documentView?.bounds.height ?? 0) - scroll.contentView.bounds.height + scroll.contentInsets.top)
            scroll.contentView.scroll(to: NSPoint(x: 0, y: topY))
            scroll.reflectScrolledClipView(scroll.contentView)
            view.layoutSubtreeIfNeeded()
        }

        func settleAppearance(_ appearanceName: NSAppearance.Name, expandAll: Bool, selectPath: String, editing: Bool) async throws {
            let appearance = NSAppearance(named: appearanceName)
            NSApp.appearance = appearance
            mainWindow.appearance = appearance
            if !editing { mainWindow.makeFirstResponder(nil) }
            InspectionWindowPolicy.present(mainWindow)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await wait(seconds: 12, until: "文档渲染完成") {
                let activeDocs = workspace.panes.compactMap { pane -> NoteDocument? in
                    guard let path = pane.selected else { return nil }
                    return workspace.tabs.first(where: { $0.path == path })?.document
                }
                guard !activeDocs.isEmpty else { return false }
                return activeDocs.allSatisfy { doc in
                    guard let view = doc.mountedTextView else { return false }
                    return !view.diagramPending && view.isReading == !editing
                }
            }
            for pane in workspace.panes {
                if let path = pane.selected,
                   let view = workspace.tabs.first(where: { $0.path == path })?.document?.mountedTextView {
                    scrollNoteToTop(view)
                }
            }
            syncFileTree(expandAll: expandAll, selectPath: selectPath)
            try await Task.sleep(for: .milliseconds(600))
            clearFileTreeHover(in: mainWindow.contentView)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(200))
            clearFileTreeHover(in: mainWindow.contentView)
        }

        let baseName: String
        let expandAll: Bool
        let selectPath: String
        let editing: Bool

        switch scene {
        case "reading", "editing":
            baseName = scene == "reading" ? "workspace-reading" : "workspace-editing"
            expandAll = false
            selectPath = "Markdown field guide.md"
            editing = (scene == "editing")

            let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
            mainWindow.setContentSize(NSSize(width: 1320, height: max(760, targetHeight)))
            mainWindow.center()
            layout.visible[.left] = true
            layout.size[.left] = 270
            layout.visible[.right] = true
            layout.size[.right] = 262
            workspace.showStaticTool(.outline, in: .right)

            let notes = ["Start here.md", "Learning/Learning map.md", "Markdown field guide.md"]
            for note in notes { workspace.openNote(note) }
            workspace.selected = selectPath
            try await wait(seconds: 15, until: "演示笔记加载完成") {
                workspace.tabs.count == notes.count
                    && !workspace.tabs.contains(where: \.loading)
                    && workspace.current?.document?.mountedTextView != nil
                    && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
            }
            if let doc = workspace.current?.document {
                doc.sourceMode = false
                if doc.reading == editing {
                    await workspace.toggleCurrentView()
                }
            }
            try await wait(seconds: 10, until: "阅读/编辑模式切换完成") {
                guard let view = workspace.current?.document?.mountedTextView else { return false }
                return view.isReading == !editing && !view.diagramPending
            }
            if editing, let view = workspace.current?.document?.mountedTextView {
                // 将光标置于一级标题行，直观展开 Live Preview 源码标记并保持其余块级元素原地渲染。
                let ns = view.string as NSString
                let range = ns.range(of: "# Markdown field guide")
                let location = range.location != NSNotFound ? range.location + 2 : 0
                view.setSelectedRange(NSRange(location: location, length: 0))
                view.editingCoordinator?.mediaSelectionChanged()
                scrollNoteToTop(view)
                view.displayIfNeeded()
            } else if let view = workspace.current?.document?.mountedTextView {
                scrollNoteToTop(view)
            }

        case "split":
            baseName = "macos-split"
            expandAll = false
            selectPath = "Markdown field guide.md"
            editing = false

            let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
            mainWindow.setContentSize(NSSize(width: 1320, height: max(760, targetHeight)))
            mainWindow.center()
            layout.visible[.left] = true
            layout.size[.left] = 270
            layout.visible[.right] = true
            layout.size[.right] = 262
            layout.mergeGroups(in: .right)
            workspace.showStaticTool(.outline, in: .right)
            InspectionWindowPolicy.present(mainWindow)
            mainWindow.layoutIfNeeded()

            let notes = ["Markdown field guide.md", "Learning/Study loop.md"]
            for note in notes { workspace.openNote(note) }
            try await wait(seconds: 15, until: "分屏演示笔记加载完成") {
                workspace.tabs.count == notes.count
                    && !workspace.tabs.contains(where: \.loading)
                    && workspace.tabs.allSatisfy { $0.document != nil }
            }
            for tab in workspace.tabs {
                if let doc = tab.document {
                    doc.sourceMode = false
                    doc.reading = true
                }
            }
            workspace.selected = "Markdown field guide.md"
            guard workspace.splitTabRight("Learning/Study loop.md", availableWidth: 780) else {
                throw NSError(domain: "Hortus.AgentInspection", code: 5,
                              userInfo: [NSLocalizedDescriptionKey: "splitTabRight 失败"])
            }
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await wait(seconds: 15, until: "双分栏阅读态与图表渲染完成") {
                let docs = workspace.panes.compactMap { pane in
                    pane.selected.flatMap { path in workspace.tabs.first(where: { $0.path == path })?.document }
                }
                return docs.count == 2 && docs.allSatisfy { doc in
                    guard let view = doc.mountedTextView else { return false }
                    return view.isReading && !view.diagramPending
                }
            }
            for pane in workspace.panes {
                if let path = pane.selected,
                   let view = workspace.tabs.first(where: { $0.path == path })?.document?.mountedTextView {
                    scrollNoteToTop(view)
                }
            }

        case "sidebar":
            baseName = "macos-sidebar"
            expandAll = false
            selectPath = "Markdown field guide.md"
            editing = false

            let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
            mainWindow.setContentSize(NSSize(width: 1320, height: max(760, targetHeight)))
            mainWindow.center()
            layout.visible[.left] = true
            layout.size[.left] = 270
            layout.visible[.right] = true
            layout.size[.right] = 262
            layout.mergeGroups(in: .right)
            workspace.showStaticTool(.outline, in: .right)
            InspectionWindowPolicy.present(mainWindow)
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()

            let notes = ["Start here.md", "Learning/Learning map.md", "Markdown field guide.md"]
            for note in notes { workspace.openNote(note) }
            workspace.selected = selectPath
            try await wait(seconds: 15, until: "侧栏拆分演示笔记加载完成") {
                workspace.tabs.count == notes.count
                    && !workspace.tabs.contains(where: \.loading)
                    && workspace.current?.document?.mountedTextView != nil
                    && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
            }
            if let doc = workspace.current?.document {
                doc.sourceMode = false
                doc.reading = true
            }
            try await Task.sleep(for: .milliseconds(300))
            mainWindow.layoutIfNeeded()
            layout.split(.tool(.backlinks), to: .right)
            if layout.groups(in: .right).count < 2 {
                layout.splitTool(in: .right, preferredGroupIndex: 0, preferredTool: .tool(.backlinks), usableHeight: 720)
            }
            mainWindow.layoutIfNeeded()
            mainWindow.displayIfNeeded()
            try await wait(seconds: 10, until: "右侧栏双组与反链加载完成") {
                layout.groups(in: .right).count == 2
                    && workspace.current?.document?.mountedTextView?.isReading == true
                    && !(workspace.current?.document?.mountedTextView?.diagramPending ?? true)
            }
            try await Task.sleep(for: .milliseconds(400))
            if let view = workspace.current?.document?.mountedTextView {
                scrollNoteToTop(view)
            }

        case "agent":
            baseName = "agent-panel"
            expandAll = true
            selectPath = "Project/Project workflow.md"
            editing = false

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
            application.applyAgentProfiles(profiles, defaultProfile: "demo-codex")
            let targetHeight = min(840, (mainWindow.screen?.visibleFrame.height ?? 840) - 40)
            mainWindow.setContentSize(NSSize(width: 1340, height: max(760, targetHeight)))
            mainWindow.center()
            layout.visible[.left] = true
            layout.size[.left] = 270
            layout.visible[.right] = true
            layout.size[.right] = 356

            let notes = ["Start here.md", "Learning/Study loop.md", "Project/Project workflow.md"]
            for note in notes { workspace.openNote(note) }
            workspace.selected = selectPath
            try await wait(seconds: 15, until: "Agent 演示笔记加载完成") {
                workspace.tabs.count == notes.count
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
                    3. If unclear, adjust one variable and repeat; otherwise write what changed and share a short note.

                    Open items in [[Weekly review]]: explain aloud versus writing, compare gaps, and update [[Reading plan]].
                    """,
                    meta: "GPT-5.4 · 96 in · 118 out",
                    isStreaming: false
                )),
            ]
            panel.contextChips.removeAll()
            panel.composerText = ""

        default:
            throw NSError(domain: "Hortus.AgentInspection", code: 3,
                          userInfo: [NSLocalizedDescriptionKey: "未知 doc-assets-scene \(scene)"])
        }

        try await settleAppearance(.aqua, expandAll: expandAll, selectPath: selectPath, editing: editing)
        let lightShot = URL(fileURLWithPath: outputDir).appendingPathComponent("\(baseName)-light.png").path
        try await AppDelegate.snapshot(to: lightShot, window: mainWindow)

        try await settleAppearance(.darkAqua, expandAll: expandAll, selectPath: selectPath, editing: editing)
        let darkShot = URL(fileURLWithPath: outputDir).appendingPathComponent("\(baseName)-dark.png").path
        try await AppDelegate.snapshot(to: darkShot, window: mainWindow)

        return [
            "mode": "doc-assets-160",
            "scene": scene,
            "shots": [lightShot, darkShot],
            "selected": workspace.selected ?? "",
            "tabs": workspace.tabs.map(\.path),
        ]
        #else
        throw NSError(domain: "Hortus.AgentInspection", code: 4,
                      userInfo: [NSLocalizedDescriptionKey: "需要 HORTUS_DEBUG_INSPECTION 构建"])
        #endif
    }
}
#endif
