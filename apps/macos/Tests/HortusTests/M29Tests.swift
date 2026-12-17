import AppKit
import Darwin
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M29Tests {
    enum Workload: CaseIterable {
        case idle, ready, preConnecting, agent, terminal, both

        var phase: AgentPanelPhase {
            switch self {
            case .ready: .ready
            case .preConnecting: .connecting
            case .agent, .both: .running
            case .idle, .terminal: .idle
            }
        }

        var summary: ActiveTasksSummary {
            ActiveTasksSummary(activeAgents: phase == .running ? 1 : 0,
                               activeTerminals: self == .terminal || self == .both ? 1 : 0)
        }

        @MainActor
        func configure(_ workspace: Workspace, terminal: TerminalSession) {
            workspace.agentPanel.phase = phase
            terminal.inspectionMarkRunning()
            terminal.foregroundTaskDetectorOverride = { summary.activeTerminals > 0 }
        }
    }

    private final class KeyWindow: NSWindow {
        var acceptsEscapeRouting = true
        override var isKeyWindow: Bool { acceptsEscapeRouting }
    }

    @MainActor
    private final class EscapeFixture {
        let workspace: Workspace
        let window: KeyWindow
        let panel = NSView(frame: NSRect(x: 0, y: 0, width: 240, height: 360))
        let router: AgentPanelEscapeRouter

        init(workspace: Workspace = Workspace()) {
            self.workspace = workspace
            _ = NSApplication.shared
            window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 360),
                               styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView?.addSubview(panel)
            router = AgentPanelEscapeRouter(workspace: workspace, popupPresented: { false })
            router.install(in: panel)
            workspace.agentPanel.autoPreConnectEnabled = false
            workspace.agentPanel.setPanelVisible(true)
        }

        func event(modifiers: NSEvent.ModifierFlags = []) throws -> NSEvent {
            try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers,
                                          timestamp: 0, windowNumber: window.windowNumber, context: nil,
                                          characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}",
                                          isARepeat: false, keyCode: 53))
        }

        func close() {
            router.uninstall()
            window.close()
        }
    }

    @Test func composerEscCancelsAndMarkedTextReachesAppKit() throws {
        let fixture = EscapeFixture()
        defer { fixture.close() }
        let composer = ComposerNSTextView(frame: fixture.panel.bounds)
        fixture.panel.addSubview(composer)
        try #require(fixture.window.makeFirstResponder(composer))
        let agent = fixture.workspace.agentPanel
        let event = try fixture.event()
        var attempts = 0
        composer.onCancelAttempt = { window in
            attempts += 1
            return fixture.router.cancelIfAvailable(in: window)
        }

        agent.phase = .snapshotting
        #expect(!fixture.router.route(event))
        composer.keyDown(with: event)
        #expect(agent.phase == .idle)
        #expect(attempts == 1)

        agent.phase = .snapshotting
        composer.setMarkedText("拼", selectedRange: NSRange(location: 1, length: 0),
                               replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(composer.hasMarkedText())
        composer.keyDown(with: event)
        #expect(attempts == 1)
        #expect(agent.phase == .snapshotting)
        composer.unmarkText()

        composer.keyDown(with: try fixture.event(modifiers: .shift))
        #expect(attempts == 1)
        #expect(agent.phase == .snapshotting)
    }

    @Test func mountedAgentPanelWiresEscapeToItsNativeComposer() async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        _ = NSApplication.shared
        let application = ApplicationWorkspace()
        application.core = document.core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        await attach(document, to: workspace, application: application)
        let agent = workspace.agentPanel
        agent.autoPreConnectEnabled = false
        agent.syncProfiles([Self.mockProfile], defaultProfile: Self.mockProfile.id)
        let window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 360, height: 480),
                               styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: AgentPanelView(model: agent).environment(workspace))
        window.orderFront(nil)
        defer { window.close() }
        func findComposer(in view: NSView) -> ComposerNSTextView? {
            (view as? ComposerNSTextView) ?? view.subviews.lazy.compactMap(findComposer(in:)).first
        }
        try #require(await waitUntil {
            window.contentView?.layoutSubtreeIfNeeded()
            return agent.isPanelVisible && window.contentView.flatMap(findComposer(in:))?.window === window
        })
        let composer = try #require(window.contentView.flatMap(findComposer(in:)))
        try #require(window.makeFirstResponder(composer))
        agent.phase = .snapshotting
        let escape = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        window.sendEvent(escape)
        #expect(agent.phase == .idle)
        try #require(window.makeFirstResponder(window))
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .idle)
        await application.detach(workspace)
    }

    @Test func panelAndWindowFocusCancelOnlyWhenAgentCanStop() throws {
        let fixture = EscapeFixture()
        defer { fixture.close() }
        let text = NSTextView(frame: fixture.panel.bounds)
        fixture.panel.addSubview(text)
        let agent = fixture.workspace.agentPanel
        let event = try fixture.event()

        for responder in [text, fixture.window] as [NSResponder] {
            try #require(fixture.window.makeFirstResponder(responder))
            agent.phase = .snapshotting
            #expect(fixture.router.route(event))
            #expect(agent.phase == .idle)

            for phase in [AgentPanelPhase.ready, .idle, .connecting, .cancelling, .failed, .exited] {
                agent.phase = phase
                #expect(agent.hasActiveTurn == (phase == .cancelling))
                #expect(!fixture.router.route(event))
                #expect(agent.phase == phase)
            }
        }

        try #require(fixture.window.makeFirstResponder(text))
        agent.phase = .snapshotting
        text.setMarkedText("かな", selectedRange: NSRange(location: 2, length: 0),
                           replacementRange: NSRange(location: NSNotFound, length: 0))
        try #require(text.hasMarkedText())
        #expect(!fixture.router.route(event))
        #expect(agent.phase == .snapshotting)
        text.unmarkText()
    }

    @Test func escapePassesThroughOutsidePanelAndDuringPresentation() throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let fixture = EscapeFixture()
        defer { fixture.close() }
        let workspace = fixture.workspace
        let event = try fixture.event()
        workspace.agentPanel.phase = .snapshotting
        let terminal = HortusTerminalView(session: TerminalSession())
        let editor = DiagramTextView(diagramLayout: true)
        let findField = NSSearchField()
        let searchOrTagField = NativeSearchField(frame: .zero)
        let renameField = NSTextField()
        for view in [terminal, editor, findField, searchOrTagField, renameField] as [NSView] {
            fixture.window.contentView?.addSubview(view)
            try #require(fixture.window.makeFirstResponder(view))
            #expect(!fixture.router.route(event))
            fixture.window.makeFirstResponder(fixture.window)
            view.removeFromSuperview()
        }

        try #require(fixture.window.makeFirstResponder(fixture.window))
        fixture.window.acceptsEscapeRouting = false
        #expect(!fixture.router.route(event))
        fixture.window.acceptsEscapeRouting = true
        workspace.agentPanel.setPanelVisible(false)
        #expect(!fixture.router.route(event))
        workspace.agentPanel.setPanelVisible(true)
        workspace.quickOpenVisible = true
        #expect(!fixture.router.route(event))
        workspace.quickOpenVisible = false
        workspace.focusSession = DiagramFocusSession(note: "note.md", vault: document.vault.path,
            ordinal: 1, document: document.document, reading: true,
            selection: NSRange(location: 0, length: 0), scroll: .zero, initial: nil)
        #expect(!fixture.router.route(event))
        workspace.focusSession = nil

        let menu = NSMenu()
        NotificationCenter.default.post(name: NSMenu.didBeginTrackingNotification, object: menu)
        #expect(!fixture.router.route(event))
        NotificationCenter.default.post(name: NSMenu.didEndTrackingNotification, object: menu)
        let sheet = NSWindow(contentRect: fixture.panel.bounds, styleMask: [.titled], backing: .buffered, defer: false)
        fixture.window.beginSheet(sheet)
        try #require(fixture.window.attachedSheet === sheet)
        #expect(!fixture.router.route(event))
        fixture.window.endSheet(sheet)
        sheet.orderOut(nil)

        let popover = AgentPanelEscapeRouter(workspace: workspace, popupPresented: { true })
        popover.install(in: fixture.panel)
        #expect(!popover.route(event))
        popover.uninstall()
        #expect(workspace.agentPanel.phase == .snapshotting)
    }

    private struct MockRuntime: AgentRuntimeFactory {
        let runtime: AgentRuntimeHandle

        func makeRuntime() throws -> AgentRuntimeHandle { runtime }
    }

    private static let mockProfile = StructuredAgentProfileInfo(id: "mock", name: "Mock", command: "mock", args: [],
        adapter: "acp", homeMode: "native", env: [:], envUnset: [], proxyMode: nil, proxyUrl: nil, proxyProfile: nil)

    @Test(arguments: [AgentPanelPhase.running, .awaitingApproval])
    func escSendsOneRuntimeCancellation(phase: AgentPanelPhase) async throws {
        let data = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let oldData = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
        setenv("HORTUS_DATA_DIR", data.path, 1)
        defer {
            if let oldData { setenv("HORTUS_DATA_DIR", oldData, 1) } else { unsetenv("HORTUS_DATA_DIR") }
            try? FileManager.default.removeItem(at: data)
        }
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        application.core = document.core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        let fixture = EscapeFixture(workspace: workspace)
        defer { fixture.close() }
        await attach(document, to: workspace, application: application)
        let agent = workspace.agentPanel
        let approvalFrame = phase == .awaitingApproval ? #"""
            ,{"jsonrpc":"2.0","id":91,"method":"session/request_permission","params":{
                "sessionId":"mock","toolCall":{"toolCallId":"task","title":"Run a command"},
                "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},
                           {"optionId":"deny","name":"Deny","kind":"reject_once"}]}}
            """# : ""
        let runtime = try AgentRuntimeHandle.newMock(scriptJson: #"""
            {"rules":[
                {"method":"initialize","reply":{"jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1,"agentCapabilities":{}}}},
                {"method":"session/new","reply":{"jsonrpc":"2.0","id":"$id","result":{"sessionId":"mock"}}},
                {"method":"session/prompt","frames":[{"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":"mock","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Working"}}}}
                    \#(approvalFrame)]},
                {"method":"session/cancel","frames":[{"jsonrpc":"2.0","id":"$method_id:session/prompt","result":{"stopReason":"cancelled"}}]}
            ]}
            """#)
        agent.runtimeFactory = MockRuntime(runtime: runtime)
        agent.hortusCLIOverride = .forced(nil)
        agent.loginPathOverride = ""
        agent.syncProfiles([Self.mockProfile], defaultProfile: Self.mockProfile.id)

        if phase == .running {
            agent.autoPreConnectEnabled = true
            agent.preConnectIfNeeded()
            try #require(agent.isPreConnectingWithoutPendingPrompt)
            try #require(fixture.window.makeFirstResponder(fixture.window))
            let escape = try fixture.event()
            #expect(!fixture.router.route(escape))
            agent.submitPrompt("Queued during pre-connect")
            #expect(agent.phase == .connecting)
            #expect(agent.hasActiveTurn)
            #expect(fixture.router.route(escape))
            #expect(agent.phase == .cancelling)
            #expect(!fixture.router.route(escape))
            try #require(await waitUntil { agent.phase == .idle })
            agent.autoPreConnectEnabled = false
        }
        agent.submitPrompt("Run task")
        try #require(await waitUntil { agent.phase == phase && agent.activeTurnID != nil })

        let responder: NSResponder
        if phase == .running {
            let message = NSTextView(frame: fixture.panel.bounds)
            fixture.panel.addSubview(message)
            responder = message
        } else {
            responder = fixture.window
        }
        try #require(fixture.window.makeFirstResponder(responder))
        let event = try fixture.event()
        #expect(fixture.router.route(event))
        #expect(agent.phase == .cancelling)
        #expect(!fixture.router.route(event))
        #expect(await waitUntil { agent.phase == .ready && agent.activeTurnID == nil })
        #expect(runtime.mockOutboundLines().filter { $0.contains("\"session/cancel\"") }.count == 1)
        await application.detach(workspace)
    }

    @Test func terminalForegroundDetectionUsesRealPTYJobControl() async throws {
        _ = NSApplication.shared
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let session = TerminalSession()
        #expect(!session.hasForegroundTask)
        session.setInitialRoot(directory.path)
        #expect(!session.hasForegroundTask)
        let view = startTestShell(session, in: directory)
        let shellPid = session.inspectionShellPid
        try #require(shellPid > 0)
        defer { if kill(shellPid, 0) == 0 { view.terminate() } }
        func marker(_ name: String) -> Bool {
            FileManager.default.fileExists(atPath: directory.appendingPathComponent(name).path)
        }

        session.inspectionSend("/bin/sleep 15 & print $! > background-pid\r")
        try #require(await waitUntil { marker("background-pid") })
        let backgroundPid = try #require(pid_t(String(contentsOf: directory.appendingPathComponent("background-pid"),
            encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))
        try #require(kill(backgroundPid, 0) == 0)
        defer { _ = kill(backgroundPid, SIGTERM) }
        #expect(!session.hasForegroundTask)

        session.inspectionSend("/bin/sh -c 'echo $$ > foreground-pid; exec /bin/sleep 2'; : > finished\r")
        try #require(await waitUntil { marker("foreground-pid") && session.hasForegroundTask })
        let foregroundPid = try #require(pid_t(String(contentsOf: directory.appendingPathComponent("foreground-pid"),
            encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))
        try #require(await waitUntil { marker("finished") && !session.hasForegroundTask })
        #expect(kill(foregroundPid, 0) == -1 && errno == ESRCH)
        #expect(kill(backgroundPid, 0) == 0)
        session.inspectionSend("kill $!; wait $!; exit 0\r")
        try #require(await waitUntil { session.state == .exited(0) })
        #expect(!session.hasForegroundTask)
        #expect(kill(shellPid, 0) == -1 && errno == ESRCH)
        #expect(kill(backgroundPid, 0) == -1 && errno == ESRCH)

        // The launch failure callback is separate from a child exiting with an exec error.
        view.delegateProxy.processFailedToStart(source: view, error: .forkFailed(EAGAIN))
        #expect(session.state == .failed)
        #expect(!session.hasForegroundTask)
    }

    @Test func terminalCloseCancellationKeepsRealPTYJobAlive() async throws {
        _ = NSApplication.shared
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        application.core = document.core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        await attach(document, to: workspace, application: application)
        let tab = try #require(workspace.terminals.allTabs.first)
        let session = tab.session
        let view = startTestShell(session, in: document.vault)
        let shellPid = session.inspectionShellPid
        try #require(shellPid > 0)
        defer { if view.process.running { view.terminate() } }
        let pidFile = document.vault.appendingPathComponent("foreground-pid")
        session.inspectionSend("/bin/sh -c 'echo $$ > foreground-pid; exec /bin/sleep 15'\r")
        try #require(await waitUntil { FileManager.default.fileExists(atPath: pidFile.path) && session.hasForegroundTask })
        let jobPid = try #require(pid_t(String(contentsOf: pidFile, encoding: .utf8)
            .trimmingCharacters(in: .whitespacesAndNewlines)))
        var prompts = 0
        workspace.promptActiveTasks = { _, action in
            #expect(action == .terminalTab)
            prompts += 1
            return prompts == 2
        }
        await workspace.terminals.close(tab)
        #expect(session.hasForegroundTask)
        #expect(kill(jobPid, 0) == 0)
        #expect(workspace.terminals.tab(tab.id) === tab)

        await workspace.terminals.close(tab)
        #expect(prompts == 2)
        #expect(workspace.terminals.tab(tab.id) == nil)
        #expect(await waitUntil { kill(shellPid, 0) == -1 && errno == ESRCH })
        #expect(await waitUntil { kill(jobPid, 0) == -1 && errno == ESRCH })
        await application.detach(workspace)
    }

    private func startTestShell(_ session: TerminalSession, in directory: URL) -> HortusTerminalView {
        // Use SwiftTerm's PTY with zsh's job control and no user startup files.
        session.inspectionMarkRunning()
        let view = session.makeView(fontSize: 15, terminalFont: nil)
        view.startProcess(executable: "/bin/zsh", args: ["-f", "-i"],
                          environment: ["TERM=xterm-256color", "PATH=/usr/bin:/bin", "ZDOTDIR=\(directory.path)"],
                          currentDirectory: directory.path)
        return view
    }

    @Test(arguments: Workload.allCases)
    func terminalTabCloseChecksOnlyThatTab(workload: Workload) async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        application.core = document.core
        let record = application.initial
        application.configure(record)
        let workspace = record.workspace
        await attach(document, to: workspace, application: application)
        let target = try #require(workspace.terminals.allTabs.first)
        let other = try #require(workspace.addShell(in: .bottom))
        workload.configure(workspace, terminal: target.session)
        other.session.inspectionMarkRunning()
        other.session.foregroundTaskDetectorOverride = { true }
        var prompts = 0
        var proceed = false
        workspace.promptActiveTasks = { summary, action in
            prompts += 1
            #expect(action == .terminalTab)
            #expect(summary == ActiveTasksSummary(activeTerminals: 1))
            return proceed
        }

        if workload.summary.activeTerminals > 0 {
            await workspace.terminals.close(target)
            #expect(prompts == 1)
            #expect(workspace.terminals.hasForegroundTask(for: target.id))
            #expect(record.layout.terminalIDs.contains(target.id))
        }
        proceed = true
        workspace.closeTool(.terminal(target.id))
        #expect(await waitUntil { !record.layout.terminalIDs.contains(target.id) })
        #expect(prompts == workload.summary.activeTerminals * 2)
        #expect(workspace.terminals.hasForegroundTask(for: other.id))
        #expect(workspace.terminals.activeForegroundTaskCount == 1)
        #expect(workspace.agentPanel.phase == workload.phase)
        await application.detach(workspace)
    }

    @Test(arguments: Workload.allCases)
    func folderClosePreservesTasksOnCancelAndDetachesOnConfirmation(workload: Workload) async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        application.core = document.core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        await attach(document, to: workspace, application: application)
        let terminal = try #require(workspace.terminals.allTabs.first)
        workload.configure(workspace, terminal: terminal.session)
        var prompts = 0
        var proceed = false
        workspace.promptActiveTasks = { summary, action in
            prompts += 1
            #expect(action == .close)
            #expect(summary == workload.summary)
            return proceed
        }

        if !workload.summary.isEmpty {
            let root = workspace.root
            await workspace.closeFolder()
            #expect(prompts == 1)
            #expect(workspace.root == root)
            #expect(workspace.activeTasks == workload.summary)
            #expect(workspace.agentPanel.phase == workload.phase)
        }
        proceed = true
        await workspace.closeFolder()
        #expect(prompts == (workload.summary.isEmpty ? 0 : 2))
        #expect(workspace.root == nil)
        #expect(workspace.agentPanel.phase == .idle)
        #expect(workspace.terminals.allTabs.isEmpty)
        #expect(application.contexts.isEmpty)
    }

    @Test(arguments: Workload.allCases)
    func windowCloseOnlyChecksTheRequestedWindow(workload: Workload) async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        _ = NSApplication.shared
        let application = ApplicationWorkspace()
        application.core = document.core
        let target = WindowRecord(layout: Layout())
        application.records.append(target)
        application.configure(target)
        await attach(document, to: target.workspace, application: application)
        let terminal = try #require(target.workspace.terminals.allTabs.first)
        workload.configure(target.workspace, terminal: terminal.session)
        application.initial.workspace.agentPanel.phase = .running
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 240),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let delegate = VaultWindowDelegate(application: application, record: target, forwarding: nil)
        target.window = window
        target.delegate = delegate
        window.delegate = delegate
        var prompts = 0
        var proceed = false
        application.promptActiveTasks = { summary, action in
            prompts += 1
            #expect(summary == workload.summary)
            #expect(action == .close)
            return proceed
        }

        if !workload.summary.isEmpty {
            window.performClose(nil)
            #expect(prompts == 1)
            #expect(!target.closing)
            #expect(application.records.contains { $0 === target })
            #expect(target.workspace.activeTasks == workload.summary)
        }
        proceed = true
        window.performClose(nil)
        #expect(await waitUntil { application.records.count == 1 })
        #expect(prompts == (workload.summary.isEmpty ? 0 : 2))
        #expect(target.workspace.root == nil)
        #expect(target.workspace.agentPanel.phase == .idle)
        #expect(target.workspace.terminals.allTabs.isEmpty)
        #expect(application.activeTasks == ActiveTasksSummary(activeAgents: 1))
    }

    @Test(arguments: Workload.allCases)
    func quitChecksAllWindowsBeforeTerminationGate(workload: Workload) async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        let other = WindowRecord(layout: Layout())
        application.records.append(other)
        let agent = application.initial.workspace.agentPanel
        agent.phase = workload.phase
        other.workspace.terminals.setInitialRoot(document.vault.path)
        let terminal = try #require(other.workspace.terminals.createShell())
        terminal.session.inspectionMarkRunning()
        terminal.session.foregroundTaskDetectorOverride = { workload.summary.activeTerminals == 1 }
        var prompts = 0
        var proceed = false
        application.promptActiveTasks = { summary, action in
            prompts += 1
            #expect(summary == workload.summary)
            #expect(action == .quit)
            return proceed
        }
        let delegate = AppDelegate()
        delegate.application = application
        var replies: [Bool] = []
        let quit = {
            delegate.requestTermination(reply: { replies.append($0) },
                                        retry: { Issue.record("Unexpected quit retry") })
        }

        if !workload.summary.isEmpty {
            #expect(quit() == .terminateCancel)
            #expect(prompts == 1)
            #expect(replies.isEmpty)
            #expect(agent.phase == workload.phase)
            #expect(terminal.session.state == .running)
            #expect(application.activeTasks == workload.summary)
        }
        proceed = true
        #expect(quit() == .terminateLater)
        #expect(await waitUntil { replies == [true] })
        #expect(prompts == (workload.summary.isEmpty ? 0 : 2))
        #expect(terminal.session.state == .empty)
    }

    @Test func inspectionLaunchClosesAndQuitsWithActiveWork() async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        await application.start(arguments: ["Hortus", "--empty"], core: document.core)
        #expect(application.skipsActiveTaskPrompts)
        let record = application.initial
        let workspace = record.workspace
        await attach(document, to: workspace, application: application)
        let terminal = try #require(workspace.terminals.allTabs.first)
        Workload.both.configure(workspace, terminal: terminal.session)
        workspace.promptActiveTasks = { _, _ in Issue.record("Unexpected workspace prompt during inspection"); return false }
        application.promptActiveTasks = { _, _ in Issue.record("Unexpected app prompt during inspection"); return false }
        await workspace.terminals.close(terminal)
        #expect(!record.layout.terminalIDs.contains(terminal.id))
        await workspace.closeFolder()
        #expect(workspace.root == nil)

        let extra = WindowRecord(layout: Layout())
        application.records.append(extra)
        extra.workspace.agentPanel.phase = .running
        application.requestClose(extra)
        #expect(await waitUntil { application.records.count == 1 })
        workspace.agentPanel.phase = .running
        let delegate = AppDelegate()
        delegate.application = application
        var replies: [Bool] = []
        #expect(delegate.requestTermination(reply: { replies.append($0) },
                                            retry: { Issue.record("Unexpected quit retry") }) == .terminateLater)
        #expect(await waitUntil { replies == [true] })
    }

    @Test(arguments: [UnsavedDecision.retry, .discard, .cancel])
    func confirmedQuitRetainsDecisionOnlyAcrossUnsavedRetries(decision: UnsavedDecision) async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        let application = ApplicationWorkspace()
        let workspace = application.initial.workspace
        workspace.agentPanel.phase = .running
        workspace.tabs = [NoteTab(path: "note.md", document: document.document, loading: false)]
        document.document.edited(range: NSRange(location: 0, length: 0), replacement: "Unsaved")
        document.makeUnwritable()
        let delegate = AppDelegate()
        delegate.application = application
        var activePrompts = 0
        var unsavedPrompts = 0
        var confirmQuit = true
        var replies: [Bool] = []
        application.promptActiveTasks = { _, _ in
            activePrompts += 1
            return confirmQuit
        }
        workspace.promptUnsaved = { notes, quitting in
            #expect(quitting)
            #expect(notes == [application.initial.id + "/note.md"])
            #expect(workspace.agentPanel.phase == .running)
            unsavedPrompts += 1
            if decision == .retry { document.makeWritable() }
            return decision
        }
        let reply: (Bool) -> Void = { replies.append($0) }
        let firstReply = delegate.requestTermination(reply: reply, retry: {
            #expect(delegate.requestTermination(reply: reply, retry: { Issue.record("Repeated retry") }) == .terminateLater)
        })
        #expect(firstReply == .terminateLater)
        #expect(await waitUntil { unsavedPrompts == 1 })
        if decision == .cancel {
            #expect(replies == [false])
            confirmQuit = false
            #expect(delegate.requestTermination(reply: reply, retry: { Issue.record("Unexpected retry") }) == .terminateCancel)
            #expect(activePrompts == 2)
            #expect(workspace.agentPanel.hasActiveTurn)
        } else {
            #expect(await waitUntil { replies == [false, true] })
            #expect(activePrompts == 1)
        }
    }

    @Test func activeTaskAlertsUseCancelAsDefaultAndNameTheAffectedWork() {
        _ = NSApplication.shared
        for action in [ActiveTasksCloseAction.close, .quit] {
            let agent = Workload.agent.summary.makeAlert(for: action)
            let terminal = Workload.terminal.summary.makeAlert(for: action)
            let both = Workload.both.summary.makeAlert(for: action)
            #expect(Set([agent.informativeText, terminal.informativeText, both.informativeText]).count == 3)
            #expect(agent.messageText == L10n.string("Tasks are still running"))
            #expect(agent.buttons.map(\.title) == [L10n.string("Cancel"),
                action == .quit ? L10n.string("Quit Anyway") : L10n.string("Close Anyway")])
            #expect(agent.buttons.first?.keyEquivalent == "\r")
            #expect(agent.buttons.last?.hasDestructiveAction == true)
        }
        let tab = Workload.terminal.summary.makeAlert(for: .terminalTab)
        #expect(tab.messageText == L10n.string("A terminal task is still running"))
        #expect(tab.buttons.first?.keyEquivalent == "\r")
        #expect(tab.buttons.last?.hasDestructiveAction == true)
    }

    private func attach(_ document: CloseTests.Fixture, to workspace: Workspace, application: ApplicationWorkspace) async {
        guard let handle = try? document.core.openVault(path: document.vault.path) else {
            Issue.record("The test vault could not be opened")
            return
        }
        let context = VaultContext(handle: handle)
        application.contexts[context.root] = context
        await workspace.attach(context, state: nil)
    }

    private func waitUntil(_ condition: @MainActor () -> Bool) async -> Bool {
        let deadline = ContinuousClock.now + .seconds(5)
        while !condition(), ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        return condition()
    }
}
