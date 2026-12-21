import Darwin
import Foundation
import HortusCore
import Synchronization
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct AgentCli01Tests {
    private final class Factory: AgentRuntimeFactory {
        let runtime: AgentRuntimeHandle
        private let calls = Mutex(0)

        init(runtime: AgentRuntimeHandle) {
            self.runtime = runtime
        }

        var callCount: Int { calls.withLock { $0 } }

        func makeRuntime() throws -> AgentRuntimeHandle {
            calls.withLock { $0 += 1 }
            return runtime
        }
    }

    @MainActor
    private struct Fixture {
        let root: URL
        let model: SettingsModel
        let runtime: AgentRuntimeHandle
        let factory: Factory

        init(script: String = AgentCli01Tests.success) throws {
            root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
            let app = ApplicationWorkspace()
            let dataDirectory = root.appendingPathComponent("data").path
            let previous = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", dataDirectory, 1)
            defer {
                if let previous { setenv("HORTUS_DATA_DIR", previous, 1) }
                else { unsetenv("HORTUS_DATA_DIR") }
            }
            app.core = try WorkspaceCore.inDirectories(
                config: root.appendingPathComponent("config").path,
                cache: root.appendingPathComponent("cache").path)
            runtime = try AgentRuntimeHandle.newMock(scriptJson: script)
            factory = Factory(runtime: runtime)
            model = SettingsModel(application: app, runtimeFactory: factory)
            model.loginPathOverride = root.path
        }

        func cleanUp() {
            model.cancelAgentConnectionTest()
            try? FileManager.default.removeItem(at: root)
        }

        func configure() -> EditableAgentProfile {
            let profile = model.addCustomProfile()
            model.agentCommand = "example"
            return profile
        }

        func wait(_ condition: () -> Bool) async throws {
            let clock = ContinuousClock()
            let deadline = clock.now + .seconds(3)
            while !condition(), clock.now < deadline {
                try await Task.sleep(for: .milliseconds(10))
            }
            try #require(condition())
        }
    }

    nonisolated private static let success = #"""
        {"rules":[{"method":"initialize","reply":{
            "jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1,"agentInfo":{"name":"Test ACP","version":"1.2"},
            "agentCapabilities":{"loadSession":true}}
        }}]}
        """#

    @Test func presetsUseRustCatalogAndPassiveEditingDoesNotLaunch() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanUp() }
        let model = fixture.model
        #expect(model.agentProtocolPresets.count == 13)
        #expect(model.agentProtocolPresets.map(\.id) == HortusCore.protocolAgentPresets().map(\.id))
        for (id, command) in [("claude-code", "claude-agent-acp"), ("opencode", "opencode"), ("hermes", "hermes"), ("pi", "pi-acp")] {
            let preset = try #require(model.agentProtocolPresets.first { $0.id == id })
            let profile = model.addPresetProfile(preset)
            #expect(profile.id == id)
            #expect(profile.command == command)
            #expect(profile.adapter == "acp")
            #expect(profile.args == preset.args)
        }
        model.selectProfile("opencode")
        model.agentCommand = "missing"
        model.updateAgentArgsFromText("--stdio")
        model.setAgentAdapter("codex")
        model.refreshDetectedAgents()
        try await fixture.wait { model.agentScanComplete && model.probe != nil }
        #expect(fixture.factory.callCount == 0)
        #expect(fixture.runtime.mockSpawnCount() == 0)
        #expect(model.agentConnectionResult == nil)
    }

    @Test func explicitProbeClearsValidationErrorAndReportsCapabilities() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanUp() }
        let model = fixture.model
        _ = fixture.configure()
        model.agentEnvText = "INVALID"
        model.testAgentConnection()
        #expect(model.envValidationError != nil)
        #expect(fixture.factory.callCount == 0)
        #expect(fixture.runtime.mockSpawnCount() == 0)
        model.agentEnvText = "TEST_MODE=demo"
        model.agentProxyMode = "force_proxy"
        model.agentProxyURL = "invalid"
        model.testAgentConnection()
        #expect(model.envValidationError != nil)
        #expect(fixture.factory.callCount == 0)
        #expect(fixture.runtime.mockSpawnCount() == 0)
        model.agentProxyMode = "follow"
        model.testAgentConnection()
        #expect(model.envValidationError == nil)
        try await fixture.wait { !model.agentConnectionTesting }
        let outcome = try #require(model.agentConnectionResult).get()
        #expect(outcome.serverName == "Test ACP")
        #expect(outcome.serverVersion == "1.2")
        #expect(outcome.capabilities.loadSession)
        #expect(fixture.runtime.mockOutboundLines().count == 1)
        #expect(fixture.runtime.mockShutdownCount() == 1)
    }

    @Test(arguments: [true, false]) func reportsHandshakeFailures(auth: Bool) async throws {
        let script = auth ? #"""
            {"rules":[{"method":"initialize","reply":{
                "jsonrpc":"2.0","id":"$id","error":{"code":-32000,"message":"private server message"}
            }}]}
            """# : #"{"spawn_error":true}"#
        let fixture = try Fixture(script: script)
        defer { fixture.cleanUp() }
        _ = fixture.configure()
        fixture.model.testAgentConnection()
        try await fixture.wait { !fixture.model.agentConnectionTesting }
        guard case let .failure(error) = fixture.model.agentConnectionResult else {
            Issue.record("Expected a failed handshake")
            return
        }
        #expect(AgentProtocolBridge.errorKind(of: error) == (auth ? "agent.auth_required" : "agent.spawn_failed"))
        #expect(!AgentProtocolBridge.localizeError(error).contains("private server message"))
    }

    @Test func cancellationAndProfileSwitchDiscardStaleResults() async throws {
        let fixture = try Fixture(script: #"""
            {"rules":[{"method":"initialize","delay_ms":3000,"reply":{
                "jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1}
            }}]}
            """#)
        defer { fixture.cleanUp() }
        let model = fixture.model
        _ = fixture.configure()
        let other = model.addCustomProfile(name: "Another Agent")
        model.agentCommand = "second"
        model.testAgentConnection()
        try await fixture.wait { fixture.runtime.mockSpawnCount() == 1 }
        model.cancelAgentConnectionTest()
        model.testAgentConnection()
        try await fixture.wait { fixture.runtime.mockSpawnCount() == 2 && fixture.runtime.mockShutdownCount() == 1 }
        #expect(model.agentConnectionTesting)
        let first = try #require(model.agentProfiles.first { $0.id != other.id })
        model.selectProfile(first.id)
        try await fixture.wait { fixture.runtime.mockShutdownCount() == 2 }
        #expect(model.selectedProfileID == first.id)
        #expect(!model.agentConnectionTesting)
        #expect(model.agentConnectionResult == nil)
    }
}
