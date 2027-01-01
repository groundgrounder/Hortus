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

    @Test func settingsPresetsKeepCodexOnItsNativeProtocol() throws {
        let model = SettingsModel(application: ApplicationWorkspace())
        let codex = try #require(model.agentProtocolPresets.first { $0.id == "codex" })
        let profile = model.addPresetProfile(codex)
        #expect(profile.adapter == "codex")
        #expect(profile.args == ["app-server", "--stdio"])
    }

    private final class KeyWindow: NSWindow {
        var acceptsEscapeRouting = true
        override var isKeyWindow: Bool { acceptsEscapeRouting }
    }

    private final class MockNSToolbarFullScreenWindow: NSWindow {}
    private final class MockNSToolTipWindow: NSWindow {}
    private final class MockTUINSWindow: NSWindow {}

    @Observable @MainActor
    final class PopupStateBox {
        var isPresented = false
    }

    private struct MountedAgentPanelHarness: View {
        let model: AgentPanelModel
        @Bindable var popupState: PopupStateBox

        var body: some View {
            HStack(spacing: 0) {
                Color.clear
                    .frame(width: 480)
                AgentPanelView(model: model, historyPresented: $popupState.isPresented)
                    .frame(width: 360)
            }
            .frame(width: 840, height: 480)
        }
    }

    private struct AnchorPopupHarness: View {
        let router: AgentPanelEscapeRouter
        let workspace: Workspace
        @Bindable var popupState: PopupStateBox

        var body: some View {
            Color.clear
                .frame(width: 280, height: 320)
                .background(
                    AgentPanelEscapeAnchor(
                        router: router,
                        workspace: workspace,
                        popupPresented: popupState.isPresented
                    )
                )
        }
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
            TestWindowSupport.configure(window)
            window.contentView?.addSubview(panel)
            router = AgentPanelEscapeRouter(workspace: workspace, popupPresented: { false })
            router.install(in: panel)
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
        TestWindowSupport.present(window)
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

    @Test func mountedAgentPanelHasNoNestedHostingViewAndRoutesPanelFocusSafely() async throws {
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
        agent.timeline = [
            .user(AgentUserMessage(id: UUID(), text: "Explain the native focus boundary.")),
            .assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: 1,
                itemId: 1,
                text: "Selection inside the Agent panel may stop the turn with Esc.",
                isStreaming: false
            )),
        ]

        let popupState = PopupStateBox()
        let window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 840, height: 480),
                               styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let rootHost = NSHostingView(rootView: MountedAgentPanelHarness(model: agent, popupState: popupState)
            .environment(workspace))
        window.contentView = rootHost
        TestWindowSupport.present(window)
        defer { window.close() }

        func allViews(in view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap(allViews(in:))
        }
        func findComposer(in view: NSView) -> ComposerNSTextView? {
            (view as? ComposerNSTextView) ?? view.subviews.lazy.compactMap(findComposer(in:)).first
        }
        func findMarkdownTextView(in view: NSView) -> DiagramTextView? {
            if let text = view as? DiagramTextView, text.isEmbedded, text.superview is AgentMarkdownContentView {
                return text
            }
            return view.subviews.lazy.compactMap(findMarkdownTextView(in:)).first
        }

        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return agent.isPanelVisible
                && findComposer(in: rootHost)?.window === window
                && findMarkdownTextView(in: rootHost)?.window === window
        })

        // 1. 零嵌套 NSHostingView：整窗仅保留最外层 rootHost 一个 NSHostingView。
        let hostingViews = allViews(in: rootHost).filter {
            NSStringFromClass(type(of: $0)).contains("NSHostingView")
        }
        #expect(hostingViews.count == 1)
        #expect(hostingViews.first === rootHost)

        let escape = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))

        // 2. 面板内消息区选中文字（含真实渲染的助手消息文本与同域 NSTextView）可按 Esc 中止。
        let markdownText = try #require(findMarkdownTextView(in: rootHost))
        try #require(window.makeFirstResponder(markdownText))
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .idle)

        let panelMessageText = NSTextView(frame: NSRect(x: 520, y: 180, width: 260, height: 120))
        rootHost.addSubview(panelMessageText)
        defer { panelMessageText.removeFromSuperview() }
        try #require(window.makeFirstResponder(panelMessageText))
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .idle)

        // 3. 整窗根视图、零尺寸兄弟视图与域外控件（终端、正文编辑器、搜索框、文本框及字段编辑器）均不误伤。
        try #require(window.makeFirstResponder(rootHost))
        #expect(window.firstResponder === rootHost)
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .snapshotting)

        let zeroSibling = NSTextView(frame: .zero)
        rootHost.addSubview(zeroSibling)
        defer { zeroSibling.removeFromSuperview() }
        try #require(window.makeFirstResponder(zeroSibling))
        #expect(window.firstResponder === zeroSibling)
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .snapshotting)

        let leftColumnText = NSTextView(frame: NSRect(x: 20, y: 120, width: 320, height: 180))
        rootHost.addSubview(leftColumnText)
        defer { leftColumnText.removeFromSuperview() }
        try #require(window.makeFirstResponder(leftColumnText))
        #expect(window.firstResponder === leftColumnText)
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .snapshotting)

        let externalTerminal = HortusTerminalView(session: TerminalSession())
        externalTerminal.frame = NSRect(x: 500, y: 100, width: 260, height: 120)
        let externalEditor = DiagramTextView(diagramLayout: true)
        externalEditor.frame = NSRect(x: 500, y: 100, width: 260, height: 120)
        let externalSearch = NSSearchField(frame: NSRect(x: 500, y: 100, width: 220, height: 24))
        let externalNativeSearch = NativeSearchField(frame: NSRect(x: 500, y: 100, width: 220, height: 24))
        let externalTextField = NSTextField(frame: NSRect(x: 500, y: 100, width: 220, height: 24))
        for control in [externalTerminal, externalEditor, externalSearch, externalNativeSearch, externalTextField] as [NSView] {
            rootHost.addSubview(control)
            try #require(window.makeFirstResponder(control))
            agent.phase = .snapshotting
            NSApp.sendEvent(escape)
            #expect(agent.phase == .snapshotting)
            window.makeFirstResponder(window)
            control.removeFromSuperview()
        }

        // 4. historyPresented 动态更新实时阻断 Esc，关闭后立即恢复（覆盖零子窗同步与实窗弹出）。
        let anchorRouter = AgentPanelEscapeRouter()
        let anchorPopup = PopupStateBox()
        let anchorWindow = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 320),
                                     styleMask: [.titled], backing: .buffered, defer: false)
        anchorWindow.isReleasedWhenClosed = false
        let anchorHost = NSHostingView(rootView: AnchorPopupHarness(router: anchorRouter, workspace: workspace,
                                                                    popupState: anchorPopup))
        anchorWindow.contentView = anchorHost
        TestWindowSupport.present(anchorWindow)
        defer { anchorWindow.close() }
        let anchorEscape = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: anchorWindow.windowNumber, context: nil,
            characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        try #require(anchorWindow.makeFirstResponder(anchorWindow))
        try #require(await waitUntil {
            anchorHost.layoutSubtreeIfNeeded()
            agent.phase = .snapshotting
            return anchorRouter.route(anchorEscape)
        })
        #expect(agent.phase == .idle)

        anchorPopup.isPresented = true
        try #require(await waitUntil {
            anchorHost.layoutSubtreeIfNeeded()
            agent.phase = .snapshotting
            return (anchorWindow.childWindows?.isEmpty ?? true) && !anchorRouter.route(anchorEscape)
        })
        #expect(agent.phase == .snapshotting)

        anchorPopup.isPresented = false
        try #require(await waitUntil {
            anchorHost.layoutSubtreeIfNeeded()
            agent.phase = .snapshotting
            return anchorRouter.route(anchorEscape)
        })
        #expect(agent.phase == .idle)

        let composer = try #require(findComposer(in: rootHost))
        try #require(window.makeFirstResponder(composer))
        popupState.isPresented = true
        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return window.childWindows?.contains(where: AgentPanelEscapeRouter.isBlockingChildWindow) == true
        })
        agent.phase = .snapshotting
        window.sendEvent(escape)
        #expect(agent.phase == .snapshotting)

        popupState.isPresented = false
        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return window.childWindows?.contains(where: AgentPanelEscapeRouter.isBlockingChildWindow) != true
        })
        try #require(window.makeFirstResponder(composer))
        agent.phase = .snapshotting
        window.sendEvent(escape)
        #expect(agent.phase == .idle)

        await application.detach(workspace)
    }

    @Test func mountedAgentPanelKeepsEscapeAliveAcrossEmptyNonEmptyBranchSwitch() async throws {
        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        _ = NSApplication.shared
        let application = ApplicationWorkspace()
        application.core = document.core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        await attach(document, to: workspace, application: application)
        let agent = workspace.agentPanel
        agent.hortusCLIOverride = .forced(nil)
        agent.loginPathOverride = ""
        agent.syncProfiles([Self.mockProfile], defaultProfile: Self.mockProfile.id)
        let branchSwitchScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "m29-branch-1" } } },
            { "method": "session/prompt", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } } }
          ]
        }
        """#
        let branchRuntime = try AgentRuntimeHandle.newMock(scriptJson: branchSwitchScript)
        agent.runtimeFactory = MockRuntime(runtime: branchRuntime)
        #expect(agent.timeline.isEmpty)

        let window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 360, height: 480),
                               styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let rootHost = NSHostingView(rootView: AgentPanelView(model: agent).environment(workspace))
        window.contentView = rootHost
        TestWindowSupport.present(window)
        defer { window.close() }

        func allViews(in view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap(allViews(in:))
        }
        func findComposer(in view: NSView) -> ComposerNSTextView? {
            (view as? ComposerNSTextView) ?? view.subviews.lazy.compactMap(findComposer(in:)).first
        }
        func findAnchor(in view: NSView) -> NSView? {
            if NSStringFromClass(type(of: view)).contains("AgentPanelEscapeAnchorView") { return view }
            return view.subviews.lazy.compactMap(findAnchor(in:)).first
        }
        func findTimelineScroll(in root: NSView) -> NSScrollView? {
            if let scroll = root as? NSScrollView,
               !(scroll.documentView is ComposerNSTextView) {
                return scroll
            }
            for sub in root.subviews {
                if let found = findTimelineScroll(in: sub) { return found }
            }
            return nil
        }
        func keyEvent(_ keyCode: UInt16, characters: String,
                      modifiers: NSEvent.ModifierFlags = []) throws -> NSEvent {
            try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers,
                timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: characters, charactersIgnoringModifiers: characters,
                isARepeat: false, keyCode: keyCode))
        }
        func withVisibleChild<T>(_ child: NSWindow, _ body: () throws -> T) rethrows -> T {
            TestWindowSupport.presentChild(child, of: window)
            defer {
                window.removeChildWindow(child)
                child.orderOut(nil)
                child.close()
            }
            return try body()
        }

        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return agent.isPanelVisible
                && findComposer(in: rootHost)?.window === window
                && findAnchor(in: rootHost) != nil
        })
        let composer = try #require(findComposer(in: rootHost))
        let anchor = try #require(findAnchor(in: rootHost))
        #expect(findTimelineScroll(in: rootHost) == nil)
        try #require(window.makeFirstResponder(composer))
        #expect(window.firstResponder === composer)

        // 1-2. 真实提交首条消息触发 empty -> non-empty 分支切换：输入框与探针实例不重建，整窗零嵌套宿主。
        composer.string = "First message after opening a new session"
        window.sendEvent(try keyEvent(36, characters: "\r"))
        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return agent.timeline.count == 1
                && findTimelineScroll(in: rootHost) != nil
                && agent.phase == .ready
        })
        try await Task.sleep(for: .milliseconds(120))
        rootHost.layoutSubtreeIfNeeded()
        #expect(findComposer(in: rootHost) === composer)
        #expect(composer.window === window)
        #expect(window.firstResponder === composer)
        #expect(findAnchor(in: rootHost) === anchor)
        #expect(anchor.window === window)
        #expect(agent.isPanelVisible)
        let hostingViews = allViews(in: rootHost).filter {
            NSStringFromClass(type(of: $0)).contains("NSHostingView")
        }
        #expect(hostingViews.count == 1)
        #expect(hostingViews.first === rootHost)

        // 3. 输入框焦点与窗口焦点两条路径按 Esc 均立即中止。
        let escape = try keyEvent(53, characters: "\u{1b}")
        agent.phase = .snapshotting
        window.sendEvent(escape)
        #expect(agent.phase == .ready)
        #expect(window.firstResponder === composer)

        try #require(window.makeFirstResponder(window))
        agent.phase = .snapshotting
        NSApp.sendEvent(escape)
        #expect(agent.phase == .ready)
        try #require(window.makeFirstResponder(composer))
        #expect(window.firstResponder === composer)

        // 4. 切回空态后再发送消息切回非空态，Esc 仍可中止。
        agent.timeline = []
        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return findTimelineScroll(in: rootHost) == nil
        })
        #expect(findComposer(in: rootHost) === composer)
        #expect(findAnchor(in: rootHost) === anchor)
        try #require(window.makeFirstResponder(composer))
        composer.string = "Second message after returning to the empty state"
        window.sendEvent(try keyEvent(36, characters: "\r"))
        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return agent.timeline.count == 1
                && findTimelineScroll(in: rootHost) != nil
                && agent.phase == .ready
        })
        try await Task.sleep(for: .milliseconds(120))
        rootHost.layoutSubtreeIfNeeded()
        #expect(findComposer(in: rootHost) === composer)
        #expect(findAnchor(in: rootHost) === anchor)
        #expect(window.firstResponder === composer)
        agent.phase = .snapshotting
        window.sendEvent(escape)
        #expect(agent.phase == .ready)

        // 5. Caps Lock 开启时 Esc 正常中止；主动修饰键严格不中止。
        try #require(window.makeFirstResponder(composer))
        agent.phase = .snapshotting
        window.sendEvent(try keyEvent(53, characters: "\u{1b}", modifiers: .capsLock))
        #expect(agent.phase == .ready)
        for modifier in [NSEvent.ModifierFlags.shift, .command, .control, .option] {
            let modified = try keyEvent(53, characters: "\u{1b}", modifiers: modifier)
            #expect(!AgentPanelEscapeRouter.isEscape(modified))
        }
        #expect(AgentPanelEscapeRouter.isEscape(try keyEvent(53, characters: "\u{1b}", modifiers: .capsLock)))
        try #require(window.makeFirstResponder(window))
        agent.phase = .snapshotting
        NSApp.sendEvent(try keyEvent(53, characters: "\u{1b}", modifiers: .capsLock))
        #expect(agent.phase == .ready)

        // 6. 系统非阻塞辅助子窗放行 Esc，常规弹出子窗继续严格阻断。
        try #require(window.makeFirstResponder(composer))
        let toolTip = MockNSToolTipWindow(contentRect: NSRect(x: 0, y: 0, width: 180, height: 32),
            styleMask: [.borderless], backing: .buffered, defer: false)
        toolTip.isReleasedWhenClosed = false
        let tuins = MockTUINSWindow(contentRect: NSRect(x: 0, y: 0, width: 120, height: 32),
            styleMask: [.borderless], backing: .buffered, defer: false)
        tuins.isReleasedWhenClosed = false
        for auxiliary in [toolTip, tuins] as [NSWindow] {
            try withVisibleChild(auxiliary) {
                try #require(auxiliary.isVisible)
                #expect(!AgentPanelEscapeRouter.isBlockingChildWindow(auxiliary))
                agent.phase = .snapshotting
                window.sendEvent(escape)
                #expect(agent.phase == .ready)
            }
        }
        let popup = NSWindow(contentRect: NSRect(x: 40, y: 40, width: 220, height: 180),
            styleMask: [.borderless], backing: .buffered, defer: false)
        popup.isReleasedWhenClosed = false
        try withVisibleChild(popup) {
            try #require(popup.isVisible)
            #expect(AgentPanelEscapeRouter.isBlockingChildWindow(popup))
            agent.phase = .snapshotting
            window.sendEvent(escape)
            #expect(agent.phase == .snapshotting)
        }
        agent.phase = .snapshotting
        window.sendEvent(escape)
        #expect(agent.phase == .ready)

        await application.detach(workspace)
    }

    @Test func escapeRouterAttributionUninstallPreservesActiveAnchor() throws {
        _ = NSApplication.shared
        let fixture = EscapeFixture()
        defer { fixture.close() }
        TestWindowSupport.present(fixture.window)
        try #require(fixture.window.makeFirstResponder(fixture.window))
        let agent = fixture.workspace.agentPanel
        let event = try fixture.event()

        // 7. 旧探针归属卸载与无窗口离屏探针覆盖均不得误卸当前活跃探针。
        let staleAnchor = NSView(frame: fixture.panel.bounds)
        fixture.router.uninstall(from: staleAnchor)
        agent.phase = .snapshotting
        #expect(fixture.router.route(event))
        #expect(agent.phase == .idle)

        let offscreenAnchor = NSView(frame: fixture.panel.bounds)
        fixture.router.install(in: offscreenAnchor)
        agent.phase = .snapshotting
        #expect(fixture.router.route(event))
        #expect(agent.phase == .idle)

        for modifier in [NSEvent.ModifierFlags.shift, .command, .control, .option] {
            let modified = try fixture.event(modifiers: modifier)
            #expect(!AgentPanelEscapeRouter.isEscape(modified))
            agent.phase = .snapshotting
            #expect(!fixture.router.route(modified))
            #expect(agent.phase == .snapshotting)
        }
        agent.phase = .snapshotting
        #expect(fixture.router.route(try fixture.event(modifiers: .capsLock)))
        #expect(agent.phase == .idle)

        fixture.router.uninstall(from: fixture.panel)
        agent.phase = .snapshotting
        #expect(!fixture.router.route(event))
        #expect(agent.phase == .snapshotting)
    }

    @Test func fullscreenToolbarChildWindowDoesNotBlockEscapeWhileOtherChildWindowsDo() throws {
        let fixture = EscapeFixture()
        defer { fixture.close() }
        TestWindowSupport.present(fixture.window)
        try #require(fixture.window.makeFirstResponder(fixture.window))
        let agent = fixture.workspace.agentPanel
        let event = try fixture.event()

        let toolbarWindow = MockNSToolbarFullScreenWindow(
            contentRect: NSRect(x: 0, y: 0, width: 480, height: 32),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        toolbarWindow.isReleasedWhenClosed = false
        TestWindowSupport.presentChild(toolbarWindow, of: fixture.window)
        defer {
            fixture.window.removeChildWindow(toolbarWindow)
            toolbarWindow.close()
        }
        try #require(toolbarWindow.isVisible)
        #expect(!AgentPanelEscapeRouter.isBlockingChildWindow(toolbarWindow))

        agent.phase = .snapshotting
        #expect(fixture.router.route(event))
        #expect(agent.phase == .idle)

        let popupChild = NSWindow(
            contentRect: NSRect(x: 40, y: 40, width: 220, height: 180),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        popupChild.isReleasedWhenClosed = false
        TestWindowSupport.presentChild(popupChild, of: fixture.window)
        defer {
            fixture.window.removeChildWindow(popupChild)
            popupChild.close()
        }
        try #require(popupChild.isVisible)
        #expect(AgentPanelEscapeRouter.isBlockingChildWindow(popupChild))

        agent.phase = .snapshotting
        #expect(!fixture.router.route(event))
        #expect(agent.phase == .snapshotting)

        fixture.window.removeChildWindow(popupChild)
        popupChild.orderOut(nil)
        #expect(fixture.router.route(event))
        #expect(agent.phase == .idle)
    }

    @Test func resumeSessionIncrementsForceScrollAndLandsLongConversationAtBottom() async throws {
        let data = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let oldData = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
        setenv("HORTUS_DATA_DIR", data.path, 1)
        defer {
            if let oldData { setenv("HORTUS_DATA_DIR", oldData, 1) } else { unsetenv("HORTUS_DATA_DIR") }
            try? FileManager.default.removeItem(at: data)
        }

        let document = try CloseTests.Fixture()
        defer { document.cleanup() }
        _ = NSApplication.shared
        let application = ApplicationWorkspace()
        application.core = document.core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        await attach(document, to: workspace, application: application)
        let agent = workspace.agentPanel
        agent.hortusCLIOverride = .forced(nil)
        agent.loginPathOverride = ""
        agent.syncProfiles([Self.mockProfile], defaultProfile: Self.mockProfile.id)

        // 1. 构造 18 轮超视口长对话并落盘本地 transcript.json。
        var longTimeline: [AgentTimelineItem] = []
        for turn in 1...18 {
            longTimeline.append(.user(AgentUserMessage(
                id: UUID(),
                text: "Turn \(turn): summarize note section \(turn) and verify vertical scroll anchoring."
            )))
            longTimeline.append(.assistant(AgentAssistantSegment(
                id: UUID(),
                turnId: UInt64(turn),
                itemId: UInt64(turn * 2),
                text: """
                Answer \(turn) covers the layout details for section \(turn).

                - First verified detail for turn \(turn).
                - Second verified detail keeping the conversation taller than the panel viewport.
                """,
                meta: "mock · 42 in · 36 out",
                isStreaming: false
            )))
        }
        let localSession = try document.core.beginAgentSession(vault: document.vault.path)
        _ = try document.core.bindAgentSessionMeta(
            id: localSession.id,
            adapter: "acp",
            externalSessionId: "m29-local-long",
            profileId: Self.mockProfile.id,
            title: "Local Long Transcript"
        )
        let transcriptJSON = try #require(AgentPanelModel.encodeTranscriptJSON(from: longTimeline))
        try document.core.saveAgentTranscript(id: localSession.id, json: transcriptJSON)
        _ = try document.core.markAgentSession(id: localSession.id, state: "exited", exitCode: 0)

        // 2. 构造另一条无本地 transcript.json 的历史会话，用于验证第二层引擎回放。
        let replaySession = try document.core.beginAgentSession(vault: document.vault.path)
        _ = try document.core.bindAgentSessionMeta(
            id: replaySession.id,
            adapter: "acp",
            externalSessionId: "m29-replay-long",
            profileId: Self.mockProfile.id,
            title: "Replay Long History"
        )
        _ = try document.core.markAgentSession(id: replaySession.id, state: "exited", exitCode: 0)

        let window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 360, height: 420),
                               styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let rootHost = NSHostingView(rootView: AgentPanelView(model: agent).environment(workspace))
        window.contentView = rootHost
        TestWindowSupport.present(window)
        defer { window.close() }

        func findTimelineScroll(in root: NSView) -> NSScrollView? {
            if let scroll = root as? NSScrollView,
               !(scroll.documentView is ComposerNSTextView) {
                return scroll
            }
            for sub in root.subviews {
                if let found = findTimelineScroll(in: sub) { return found }
            }
            return nil
        }
        func scrollMetrics(_ scroll: NSScrollView) -> (originY: CGFloat, minY: CGFloat, maxY: CGFloat, docHeight: CGFloat, visibleHeight: CGFloat)? {
            guard let doc = scroll.documentView else { return nil }
            let insets = scroll.contentInsets
            let visibleHeight = scroll.contentView.bounds.height
            let docHeight = doc.frame.height
            let minY = -insets.top
            let maxY = max(minY, docHeight + insets.bottom - visibleHeight)
            return (scroll.contentView.bounds.origin.y, minY, maxY, docHeight, visibleHeight)
        }
        func waitForStableScroll(_ matches: @MainActor () -> Bool) async -> Bool {
            var stableSince: ContinuousClock.Instant?
            return await waitUntil {
                rootHost.layoutSubtreeIfNeeded()
                guard matches() else {
                    stableSince = nil
                    return false
                }
                let now = ContinuousClock.now
                let start = stableSince ?? now
                stableSince = start
                return now - start >= .milliseconds(160)
            }
        }

        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            return agent.isPanelVisible
        })

        // 恢复本地 transcript.json 长对话：递增 forceScrollToBottomRequest 且真实滚动视图落底而非停顶。
        await agent.loadRecoverableSessions()
        let localRecord = try #require(agent.recoverableSessions.first { $0.base.id == localSession.id })
        let localRuntime = try AgentRuntimeHandle.newMock(scriptJson: #"""
            {"rules":[
                {"method":"initialize","reply":{"jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}},
                {"method":"session/load","reply":{"jsonrpc":"2.0","id":"$id","result":{"sessionId":"$param_session_id"}}},
                {"method":"session/prompt","frames":[
                    {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"m29-local-long","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Follow-up reply"}}}},
                    {"jsonrpc":"2.0","id":"$id","result":{"stopReason":"end_turn"}}
                ]}
            ]}
            """#)
        agent.runtimeFactory = MockRuntime(runtime: localRuntime)
        let forceBeforeLocal = agent.forceScrollToBottomRequest
        agent.resumeSession(localRecord)
        try #require(await waitUntil {
            agent.phase == .ready
                && agent.timeline.count == longTimeline.count
                && agent.forceScrollToBottomRequest == forceBeforeLocal + 1
        })
        try #require(await waitForStableScroll {
            guard let scroll = findTimelineScroll(in: rootHost),
                  let metrics = scrollMetrics(scroll) else { return false }
            return metrics.docHeight > metrics.visibleHeight + 200
                && metrics.originY > metrics.minY + 100
                && metrics.maxY - metrics.originY <= 36
        })

        // 用户手动上翻阅读后，被动流式增量不强拉回底部；再次发送消息则强制落底。
        let timelineScroll = try #require(findTimelineScroll(in: rootHost))
        let topMetrics = try #require(scrollMetrics(timelineScroll))
        timelineScroll.contentView.scroll(to: NSPoint(x: 0, y: topMetrics.minY))
        timelineScroll.reflectScrolledClipView(timelineScroll.contentView)
        // 跨多轮布局确认视口停在顶部，等 SwiftUI 同步滚动几何后再发出被动请求。
        try #require(await waitForStableScroll {
            guard let metrics = scrollMetrics(timelineScroll) else { return false }
            return abs(metrics.originY - metrics.minY) <= 1
        })
        let forceBeforePassive = agent.forceScrollToBottomRequest
        agent.scrollToBottomRequest &+= 1
        var stayedAtTop = true
        try #require(await waitForStableScroll {
            guard let metrics = scrollMetrics(timelineScroll) else { return false }
            stayedAtTop = stayedAtTop && metrics.originY <= metrics.minY + 40
            return true
        })
        #expect(agent.forceScrollToBottomRequest == forceBeforePassive)
        let afterPassive = try #require(scrollMetrics(timelineScroll))
        #expect(stayedAtTop && afterPassive.originY <= afterPassive.minY + 40)

        agent.submitPrompt("Scroll back to bottom on new prompt")
        #expect(agent.forceScrollToBottomRequest == forceBeforePassive + 1)
        try #require(await waitUntil { agent.phase == .ready })
        let landedAfterSend = await waitForStableScroll {
            guard let scroll = findTimelineScroll(in: rootHost),
                  let metrics = scrollMetrics(scroll) else { return false }
            return metrics.originY > metrics.minY + 100
                && metrics.maxY - metrics.originY <= 36
        }
        try #require(landedAfterSend, "发送后应回到底部，滚动位置：\(String(describing: scrollMetrics(timelineScroll)))")

        // 恢复第二层引擎回放长对话：递增 forceScrollToBottomRequest 且真实滚动视图落底。
        let replayFrames = (1...14).flatMap { turn -> [String] in
            [
                #"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"m29-replay-long","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Replayed question \#(turn) with enough detail to wrap across lines."}}}}"#,
                #"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"m29-replay-long","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Replayed answer \#(turn) confirming multi-turn history overflows the viewport cleanly."}}}}"#,
            ]
        }.joined(separator: ",")
        let replayRuntime = try AgentRuntimeHandle.newMock(scriptJson: #"""
            {"rules":[
                {"method":"initialize","reply":{"jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}},
                {"method":"session/load","frames":[\#(replayFrames),{"jsonrpc":"2.0","id":"$id","result":{"sessionId":"$param_session_id"}}]}
            ]}
            """#)
        agent.runtimeFactory = MockRuntime(runtime: replayRuntime)
        let replayRecord = try #require(agent.recoverableSessions.first { $0.base.id == replaySession.id })
        let forceBeforeReplay = agent.forceScrollToBottomRequest
        agent.resumeSession(replayRecord)
        try #require(await waitUntil {
            agent.phase == .ready
                && agent.timeline.count == 28
                && agent.forceScrollToBottomRequest == forceBeforeReplay + 1
        })
        try #require(await waitUntil {
            rootHost.layoutSubtreeIfNeeded()
            guard let scroll = findTimelineScroll(in: rootHost),
                  let metrics = scrollMetrics(scroll) else { return false }
            return metrics.docHeight > metrics.visibleHeight + 200
                && metrics.originY > metrics.minY + 100
                && metrics.maxY - metrics.originY <= 36
        })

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
        TestWindowSupport.configure(sheet)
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
            agent.preConnectIfNeeded()
            #expect(agent.phase == .snapshotting || agent.phase == .connecting || agent.phase == .ready)
            #expect(!agent.canCancelWithEscape)
            try #require(fixture.window.makeFirstResponder(fixture.window))
            let escape = try fixture.event()
            #expect(!fixture.router.route(escape))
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
        let shellPid = session.activeShellPid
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
        let tab = try #require(workspace.addShell(in: .right))
        let session = tab.session
        let view = startTestShell(session, in: document.vault)
        let shellPid = session.activeShellPid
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
        let target = try #require(workspace.addShell(in: .right))
        let other = try #require(workspace.addShell(in: .right))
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
        let terminal = try #require(workspace.addShell(in: .right))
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
        let terminal = try #require(target.workspace.addShell(in: .right))
        workload.configure(target.workspace, terminal: terminal.session)
        application.initial.workspace.agentPanel.phase = .running
        let window = try #require(application.vaultController(for: target).window)
        #expect(window.delegate is VaultWindowController)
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
        // 普通 `--empty` / `--vault=` 启动不应跳过活跃任务确认；仅 DEBUG 自检/测试宿主免确认（测试宿主自带 HORTUS_TEST_BACKGROUND=1）。
        await application.start(arguments: ["Hortus", "--empty"], core: document.core)
        #expect(!ApplicationWorkspace.isAutomatedInspectionLaunch(arguments: ["Hortus", "--empty"], environment: [:]))
        #expect(!ApplicationWorkspace.isAutomatedInspectionLaunch(arguments: ["Hortus", "--vault=/tmp/v"], environment: [:]))
        #expect(ApplicationWorkspace.isAutomatedInspectionLaunch(arguments: ["Hortus", "--settings-inspection=out.json"], environment: [:]))
        application.inspectionInProgress = true
        #expect(application.skipsActiveTaskPrompts)
        let record = application.initial
        let workspace = record.workspace
        await attach(document, to: workspace, application: application)
        let terminal = try #require(workspace.addShell(in: .right))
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
