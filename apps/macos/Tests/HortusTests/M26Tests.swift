import AppKit
import Foundation
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M26Tests {
    @Test func settingsSceneAndStartupHaveNoShortGraceTimer() throws {
        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("apps/macos/Sources/Hortus/App.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        #expect(source.contains("Settings {"))
        #expect(!source.contains("WindowGroup(\"standalone\""))
        #expect(!source.contains("id: \"main\""))
        #expect(!source.contains("id: \"vault\""))
        #expect(!source.contains("launchGraceItem"))
        #expect(source.contains("applicationWillFinishLaunching"))
        #expect(source.contains("kAEOpenDocuments"))
        #expect(source.contains("kAEOpenApplication"))
    }

    @Test func launchDispositionSeparatesFinderDocumentsFromNormalLaunches() {
        #expect(LaunchDisposition.decide(
            event: .openDocuments,
            hasExplicitFolderTarget: false,
            hasCommandLineTargets: false,
            hasQueuedDocuments: false
        ) == .waitForOpenDocuments)
        #expect(LaunchDisposition.decide(
            event: .openApplication,
            hasExplicitFolderTarget: false,
            hasCommandLineTargets: false,
            hasQueuedDocuments: false
        ) == .openFolder)
        #expect(LaunchDisposition.decide(
            event: .other,
            hasExplicitFolderTarget: false,
            hasCommandLineTargets: true,
            hasQueuedDocuments: false
        ) == .openDocuments)
        #expect(LaunchDisposition.decide(
            event: .openDocuments,
            hasExplicitFolderTarget: true,
            hasCommandLineTargets: false,
            hasQueuedDocuments: false
        ) == .openFolder)
    }

    @Test func standaloneMountActivatesTargetAfterRegistrationAndDeduplicates() async throws {
        InspectionWindowPolicy.modeOverrideForTesting = .interactive
        InspectionWindowPolicy.suppressAppActivationForTesting = true
        defer {
            InspectionWindowPolicy.modeOverrideForTesting = nil
            InspectionWindowPolicy.suppressAppActivationForTesting = false
        }
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let note = try fixture.writeFile("outside/readme.md", "# Readme\n")
        let application = try await fixture.makeApplication()
        let oldWindow = TrackingWindow(title: "Folder")
        defer { oldWindow.close() }
        application.initial.window = oldWindow
        TestWindowSupport.present(oldWindow)

        var mountedWindow: NSWindow?
        defer { mountedWindow?.close() }
        let first = await application.openExternalURLs([note])
        guard let standalone = application.standaloneRecords.first else {
            Issue.record("库外文件应打开轻量窗")
            return
        }
        let windowController = try #require(application.standaloneWindowControllers[standalone.id])
        mountedWindow = windowController.window
        #expect(mountedWindow?.isVisible == true)
        #expect(standalone.window === mountedWindow)
        #expect(application.standaloneWindowControllers.count == 1)
        #expect(application.activeStandalone === standalone)
        #expect(first.count == 1)
        if case .openedStandaloneWindow = first[0] {
            // expected
        } else {
            Issue.record("库外文件应打开轻量窗，实际为 \(first[0])")
        }
        #expect(application.hasLiveFolderWindow)
        #expect(application.initial.window === oldWindow)
        #expect(application.standaloneRecords.count == 1)
        mountedWindow?.orderOut(nil)
        #expect(mountedWindow?.isVisible == false)

        let second = await application.openExternalURLs([note])
        #expect(second.count == 1)
        if case .activatedStandaloneWindow = second[0] {
            // expected
        } else {
            Issue.record("重复打开应激活既有轻量窗，实际为 \(second[0])")
        }
        #expect(application.standaloneRecords.count == 1)
        #expect(windowController.window === mountedWindow)
        #expect(mountedWindow?.isVisible == true)
        #expect(application.standaloneWindowControllers[standalone.id] === windowController)
        await fixture.shutdown(application)
    }

    @Test func folderVisibleMarkdownRouteRaisesOwningFolderWindow() async throws {
        InspectionWindowPolicy.modeOverrideForTesting = .interactive
        InspectionWindowPolicy.suppressAppActivationForTesting = true
        defer {
            InspectionWindowPolicy.modeOverrideForTesting = nil
            InspectionWindowPolicy.suppressAppActivationForTesting = false
        }
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let note = try fixture.writeFile("vault/in_vault.md", "# In folder\n")
        let application = try await fixture.makeApplication()
        let record = try #require(await application.openFolderReturningRecord(fixture.vault.path))
        let window = TrackingWindow(title: "Folder")
        defer { window.close() }
        record.window = window
        let activationsBeforeOpen = window.makeKeyCount

        let outcomes = await application.openExternalURLs([note])
        #expect(outcomes == [.routedToVaultTab(recordID: record.id, relativePath: "in_vault.md")])
        #expect(window.makeKeyCount > activationsBeforeOpen)
        #expect(application.standaloneRecords.isEmpty)
        #expect(record.workspace.selected == "in_vault.md")
        await fixture.shutdown(application)
    }

    @Test func terminalInSidebarsPreservesSessionsAcrossRegionsAndDoesNotRespawnClosedSessions() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (_, workspace) = try await fixture.makeWorkspace()
        let layout = try #require(workspace.layout)
        #expect(layout.terminalIDs.isEmpty)
        let original = try #require(workspace.addShell(in: .right))
        let originalID = original.id
        layout.moveToRegion(.terminal(originalID), .left)
        let sidebarIDs = layout.groups(in: .left).flatMap { $0.tabs.compactMap(\ToolID.terminalID) }
        let sidebarTitles = workspace.terminals.allTabs
            .filter { sidebarIDs.contains($0.id) }
            .map(\TerminalTab.title)
        workspace.showTerminal(focus: false)
        #expect(layout.currentTerminalID == originalID)
        #expect(layout.region(containing: .terminal(originalID)) == .left)
        #expect(layout.isShown(.left))

        let rightTerminal = try #require(workspace.addShell(in: .right))
        let rightID = rightTerminal.id
        #expect(layout.isShown(.right))
        #expect(layout.region(containing: .terminal(rightID)) == .right)
        #expect(layout.groups(in: .left).flatMap { $0.tabs.compactMap(\ToolID.terminalID) } == sidebarIDs)
        #expect(workspace.terminals.allTabs.filter { sidebarIDs.contains($0.id) }.map(\TerminalTab.title) == sidebarTitles)

        workspace.toggleRegion(.right)
        #expect(!layout.isShown(.right))
        workspace.toggleRegion(.right)
        #expect(layout.isShown(.right))
        #expect(layout.groups(in: .right).flatMap { $0.tabs.compactMap(\ToolID.terminalID) } == [rightID])

        workspace.showTerminal(focus: false)
        #expect(layout.currentTerminalID == rightID)
        #expect(layout.region(containing: .terminal(rightID)) == .right)
        #expect(layout.isShown(.right))
        await fixture.shutdownCurrentWorkspace(workspace)
    }

    @Test func emptySidebarsUseTargetRegionWhenAllStaticToolsMovedAway() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (_, workspace) = try await fixture.makeWorkspace()
        let layout = try #require(workspace.layout)
        let originalID = try #require(workspace.addShell(in: .right)?.id)
        for tool in StaticTool.allCases { layout.moveToRegion(.tool(tool), .right) }
        layout.moveToRegion(.terminal(originalID), .right)
        #expect(layout.availableGroups(in: .left).isEmpty)
        workspace.toggleRegion(.left)
        let leftID = try #require(layout.groups(in: .left).flatMap { $0.tabs.compactMap(\ToolID.terminalID) }.first)
        #expect(layout.region(containing: .terminal(leftID)) == .left)
        #expect(workspace.terminals.tab(leftID) != nil)
        #expect(layout.groups(in: .right).flatMap { $0.tabs.compactMap(\ToolID.terminalID) }.contains(originalID))

        let second = try Fixture()
        defer { second.cleanup() }
        let (_, rightWorkspace) = try await second.makeWorkspace()
        let rightLayout = try #require(rightWorkspace.layout)
        for tool in StaticTool.allCases { rightLayout.moveToRegion(.tool(tool), .left) }
        #expect(rightLayout.availableGroups(in: .right).isEmpty)
        rightWorkspace.toggleRegion(.right)
        let rightID = try #require(rightLayout.groups(in: .right).flatMap { $0.tabs.compactMap(\ToolID.terminalID) }.first)
        #expect(rightLayout.region(containing: .terminal(rightID)) == .right)
        #expect(rightWorkspace.terminals.tab(rightID) != nil)
        #expect(rightLayout.groups(in: .left).flatMap { $0.tabs.compactMap(\ToolID.terminalID) }.count == 0)
        await fixture.shutdownCurrentWorkspace(workspace)
        await second.shutdownCurrentWorkspace(rightWorkspace)
    }

    @Test func emptyRightToggleWithNoRootCreatesLayoutPlaceholderWithoutTerminalSession() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let application = ApplicationWorkspace()
        application.core = fixture.core
        await application.bootstrapCoreIfNeeded(core: fixture.core)
        let workspace = application.initial.workspace
        let layout = try #require(workspace.layout)
        for tool in StaticTool.allCases { layout.moveToRegion(.tool(tool), .left) }
        layout.removeAllTerminalTools()
        layout.visible[.right] = false
        workspace.toggleRegion(.right)
        #expect(layout.isShown(.right))
        #expect(layout.terminalIDs.count == 1)
        #expect(workspace.terminals.allTabs.isEmpty)
        await fixture.shutdown(application)
    }

    private final class TrackingWindow: NSWindow {
        var makeKeyCount = 0

        init(title: String) {
            super.init(
                contentRect: NSRect(x: 60, y: 60, width: 920, height: 640),
                styleMask: [.titled, .closable, .resizable],
                backing: .buffered,
                defer: false
            )
            self.title = title
            isReleasedWhenClosed = false
        }

        override func makeKeyAndOrderFront(_ sender: Any?) {
            makeKeyCount += 1
            TestWindowSupport.present(self)
        }
    }

    @MainActor
    private final class Fixture {
        let directory: URL
        let vault: URL
        let core: WorkspaceCore

        init() throws {
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m26-\(UUID().uuidString)")
            vault = directory.appendingPathComponent("vault")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            core = try WorkspaceCore.inDirectories(
                config: directory.appendingPathComponent("config").path,
                cache: directory.appendingPathComponent("cache").path
            )
        }

        func writeFile(_ relative: String, _ contents: String) throws -> URL {
            let url = directory.appendingPathComponent(relative)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(contents.utf8).write(to: url)
            return url
        }

        func makeApplication() async throws -> ApplicationWorkspace {
            let application = ApplicationWorkspace()
            application.core = core
            await application.bootstrapCoreIfNeeded(core: core)
            return application
        }

        func makeWorkspace() async throws -> (ApplicationWorkspace, Workspace) {
            let application = try await makeApplication()
            let context = VaultContext(handle: try core.openVault(path: vault.path))
            application.contexts[context.root] = context
            let workspace = application.initial.workspace
            await workspace.attach(context, state: nil)
            return (application, workspace)
        }

        func shutdownCurrentWorkspace(_ workspace: Workspace) async {
            if let application = workspace.application {
                await shutdown(application)
            }
        }

        func shutdown(_ application: ApplicationWorkspace) async {
            await withCheckedContinuation { continuation in
                application.beginShutdownCleanup { continuation.resume() }
            }
        }

        func cleanup() {
            try? FileManager.default.removeItem(at: directory)
        }
    }
}
