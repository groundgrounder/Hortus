#if DEBUG
import AppKit
import Foundation
import HortusCore

@MainActor
enum AgentCliInspection {
    nonisolated static let argument = "--agent-cli-inspection="

    static func run(application: ApplicationWorkspace, outputDirectory: URL) async {
        do {
            try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)
            let fixtureDirectory = try makeExecutableFixtures()
            defer { try? FileManager.default.removeItem(at: fixtureDirectory) }
            let runtime = try AgentRuntimeHandle.newMock(scriptJson: """
                {"rules":[
                    {"session_index":0,"method":"initialize","reply":{
                        "jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1,
                        "agentInfo":{"name":"Hortus ACP Demo","version":"1.0"},
                        "agentCapabilities":{"loadSession":true}}
                    }},
                    {"session_index":1,"method":"initialize","reply":{
                        "jsonrpc":"2.0","id":"$id","error":{"code":-32000,"message":"Authentication required"}
                    }}
                ]}
                """)
            SettingsInspectionBridge.loginPathOverride = fixtureDirectory.path
            defer { SettingsInspectionBridge.loginPathOverride = nil }

            let previous = Set(NSApp.windows.map(ObjectIdentifier.init))
            application.preferredSettingsTab = .agent
            let window = try await SettingsInspection.openSettingsWindow(excluding: previous, application: application)
            let dark = ProcessInfo.processInfo.arguments.contains("--dark")
            try await wait("loading Agent settings") {
                guard let model = SettingsInspectionBridge.current else { return false }
                return model.tab == .agent && !model.loading && model.agentScanComplete
            }
            guard let model = SettingsInspectionBridge.current else {
                throw failure("Settings model unavailable")
            }
            model.setInspectionRuntimeFactory(InspectionAgentRuntimeFactory(runtime: runtime))
            model.loginPathOverride = fixtureDirectory.path
            model.refreshDetectedAgents()
            try await wait("discovering fixture executables") { !model.agentScanning }
            guard model.detectedAgents.count == model.agentProtocolPresets.count,
                  let agent = model.detectedAgents.first(where: { $0.id == "claude-code" }) else {
                throw failure("Found \(model.detectedAgents.count) of \(model.agentProtocolPresets.count) fixture executables")
            }
            _ = model.addDetectedAgent(agent)
            try await wait("resolving executable") { model.probe?.available == true }
            if !dark {
                try await snapshot("settings-agent-presets-light.png", window: window, in: outputDirectory)
            }

            model.testAgentConnection()
            try await wait("successful handshake") { !model.agentConnectionTesting }
            guard case let .success(result) = model.agentConnectionResult,
                  result.serverName == "Hortus ACP Demo", result.capabilities.loadSession else {
                throw failure("Unexpected successful handshake result")
            }
            if dark {
                try await snapshot("settings-agent-probe-ok-dark.png", window: window, in: outputDirectory)
                window.performClose(nil)
                NSApp.terminate(nil)
                return
            }
            try await snapshot("settings-agent-probe-ok-light.png", window: window, in: outputDirectory)
            model.testAgentConnection()
            try await wait("authentication response") { !model.agentConnectionTesting }
            guard case let .failure(error) = model.agentConnectionResult,
                  AgentProtocolBridge.errorKind(of: error) == "agent.auth_required",
                  runtime.mockShutdownCount() == 2 else {
                throw failure("Expected a reaped handshake to return agent.auth_required")
            }
            try await snapshot("settings-agent-probe-auth-light.png", window: window, in: outputDirectory)
            window.performClose(nil)
            NSApp.terminate(nil)
        } catch {
            fputs("Agent CLI inspection failed: \(error)\n", stderr)
            exit(1)
        }
    }

    private static func makeExecutableFixtures() throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        for preset in HortusCore.protocolAgentPresets() {
            let file = directory.appendingPathComponent(preset.binaryName)
            try Data("#!/bin/sh\nexit 1\n".utf8).write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        }
        return directory
    }

    private static func wait(_ stage: String, until condition: () -> Bool) async throws {
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(20)
        while !condition() {
            guard clock.now < deadline else {
                throw failure("Timed out \(stage)")
            }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    private static func failure(_ message: String) -> NSError {
        NSError(domain: "Hortus.AgentCliInspection", code: 1,
                userInfo: [NSLocalizedDescriptionKey: message])
    }

    private static func snapshot(_ name: String, window: NSWindow, in directory: URL) async throws {
        window.layoutIfNeeded()
        window.displayIfNeeded()
        try await AppDelegate.snapshot(to: directory.appendingPathComponent(name).path, window: window)
    }
}

private struct InspectionAgentRuntimeFactory: AgentRuntimeFactory {
    let runtime: AgentRuntimeHandle
    func makeRuntime() throws -> AgentRuntimeHandle { runtime }
}
#endif
