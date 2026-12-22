#if DEBUG
import AppKit
import HortusCore
import SwiftUI

@MainActor
enum AgentApiInspection {
    nonisolated static let argument = "--agent-api-inspection="

    private struct Runtime: AgentApiRuntimeFactory {
        let handle: ApiAgentRuntimeHandle
        func makeRuntime() -> ApiAgentRuntimeHandle { handle }
    }

    static func run(application: ApplicationWorkspace, record: WindowRecord,
                    outputDirectory: URL, dark: Bool) async {
        do {
            try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)
            let secrets = InMemoryAgentApiSecretStore()
            let settingsApp = ApplicationWorkspace(agentApiSecrets: secrets)
            settingsApp.core = application.core
            settingsApp.preferredSettingsTab = .agent
            SettingsInspectionBridge.current = nil
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 680, height: 600),
                                  styleMask: [.titled, .closable], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.title = L10n.string("Settings")
            window.contentViewController = NSHostingController(rootView: SettingsView(application: settingsApp))
            window.center()
            InspectionWindowPolicy.present(window)
            defer { window.close() }

            try await wait {
                guard let model = SettingsInspectionBridge.current else { return false }
                return model.tab == .agent && !model.loading && model.canSave
            }
            guard let model = SettingsInspectionBridge.current else { throw CocoaError(.fileReadUnknown) }
            let openAI = model.addApiProfile()
            model.selectApiProvider("openai")
            secrets.saveKey("inspection-key", profileID: openAI)
            model.api.refreshKeyStatus(openAI)
            let openAIProfile = try require(model.selectedApiProfile?.info)
            let anthropic = model.addApiProfile()
            model.selectApiProvider("anthropic")
            secrets.saveKey("inspection-key", profileID: anthropic)
            model.api.refreshKeyStatus(anthropic)
            let anthropicProfile = try require(model.selectedApiProfile?.info)
            if dark {
                model.selectProfile(anthropic)
                model.inspectionApiAdvancedExpanded = true
                try await capture("settings-api-anthropic-dark.png", window: window, in: outputDirectory)
            } else {
                model.selectProfile(openAI)
                model.api.runtimeFactory = Runtime(handle: try mock([
                    ["body": #"data: {"model":"gpt-5.2","choices":[{"delta":{"content":"OK"},"finish_reason":"stop"}]}"# + "\n\ndata: [DONE]\n\n"],
                    ["status": 401],
                ]))
                model.testApiConnection()
                try await wait { model.api.probe != nil }
                try await capture("settings-api-openai-light.png", window: window, in: outputDirectory)
                model.testApiConnection()
                try await wait { model.api.requestError != nil }
                try await capture("settings-api-auth-err-light.png", window: window, in: outputDirectory)
                window.close()
                try await capturePanel(record, profiles: [openAIProfile, anthropicProfile],
                                       secrets: secrets, in: outputDirectory)
            }
            NSApp.terminate(nil)
        } catch {
            fputs("Agent API inspection failed: \(error)\n", stderr)
            exit(1)
        }
    }

    private static func capturePanel(_ record: WindowRecord, profiles: [ApiAgentProfileInfo],
                                     secrets: InMemoryAgentApiSecretStore, in directory: URL) async throws {
        let workspace = record.workspace
        let panel = workspace.agentPanel
        let window = try require(record.window)
        guard workspace.root != nil else { throw CocoaError(.fileNoSuchFile) }
        panel.apiSecrets = secrets
        panel.apiRuntimeFactory = Runtime(handle: try mock([["body": approvalStream]]))
        panel.syncProfiles([], apiProfiles: profiles, defaultProfile: profiles.first?.id)
        panel.setPermissionMode(.interactive)
        let tool = ToolID.tool(.agent)
        let group = try require(record.layout.group(containing: tool))
        let region = try require(record.layout.region(containing: tool))
        record.layout.visible[region] = true
        record.layout.size[region] = 400
        record.layout.select(tool, in: group.id)
        panel.submitPrompt("Create a note with a short field observation.")
        try await wait { panel.phase == .awaitingApproval }
        if let trace = panel.timeline.compactMap({ item -> AgentTraceGroup? in
            if case let .traceGroup(group) = item { return group }
            return nil
        }).last, !trace.isExpanded {
            panel.toggleTraceGroup(trace.id)
        }
        try await capture("panel-api-turn-approval-light.png", window: window, in: directory)
        panel.cancelActiveTurn()
        try await wait { panel.phase == .ready }
        await withCheckedContinuation { continuation in
            panel.stopForShutdown { continuation.resume() }
        }
    }

    private static var approvalStream: String {
        [
            #"{"choices":[{"delta":{"content":"I can save the observation in a new note."}}]}"#,
            #"{"choices":[{"delta":{"reasoning_content":"A separate note keeps this observation easy to find."}}]}"#,
            #"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"field-note","function":{"name":"create_note","arguments":"{\"path\":\"Field observation.md\",\"content\":\"A robin visited the garden this morning.\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ].map { "data: \($0)\n\n" }.joined()
    }

    private static func mock(_ replies: [[String: Any]]) throws -> ApiAgentRuntimeHandle {
        let json = try JSONSerialization.data(withJSONObject: replies)
        return try ApiAgentRuntimeHandle.newMock(scriptJson: String(decoding: json, as: UTF8.self))
    }

    private static func capture(_ name: String, window: NSWindow, in directory: URL) async throws {
        try await Task.sleep(for: .milliseconds(350))
        window.layoutIfNeeded()
        window.displayIfNeeded()
        try await AppDelegate.snapshot(to: directory.appendingPathComponent(name).path, window: window)
    }

    private static func require<T>(_ value: T?) throws -> T {
        guard let value else { throw CocoaError(.fileReadUnknown) }
        return value
    }

    private static func wait(_ condition: () -> Bool) async throws {
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(15)
        while !condition() {
            guard clock.now < deadline else { throw CocoaError(.fileReadUnknown) }
            try await Task.sleep(for: .milliseconds(20))
        }
    }
}
#endif
