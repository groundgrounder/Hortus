import AppKit
import Foundation
import HortusCore
import Testing
@testable import Hortus

@MainActor
struct SettingsTests {
    @Test func terminalFontResolvesInstalledFamilyAndFallsBack() throws {
        let families = TerminalFonts.monospacedFamilies()
        #expect(!families.isEmpty)
        #expect(families == families.sorted { $0.localizedStandardCompare($1) == .orderedAscending })
        let family = try #require(families.first { $0.localizedCaseInsensitiveContains("Menlo") } ?? families.first)
        let installed = try #require(TerminalFonts.installedFont(family: family, size: 17))
        #expect((installed.familyName ?? "").caseInsensitiveCompare(family) == .orderedSame)
        #expect(installed.pointSize == 17)
        #expect(TerminalFonts.installedFont(family: "Definitely Missing Font \(UUID().uuidString)", size: 17) == nil)
        let fallback = TerminalFonts.font(family: "Definitely Missing Font \(UUID().uuidString)", size: 17)
        #expect(fallback.fontName == NSFont.monospacedSystemFont(ofSize: 17, weight: .regular).fontName)
        #expect(TerminalFonts.font(family: nil, size: 17).fontName == fallback.fontName)
        #expect(!families.contains("Times New Roman"))
    }

    @Test func terminalAppearanceChangesFontWithoutReplacingTheView() throws {
        let catalog = TerminalFonts.monospacedFamilies()
        let family = try #require(catalog.first { !$0.localizedCaseInsensitiveContains("Nerd") } ?? catalog.first)
        let session = TerminalSession()
        let view = HortusTerminalView(frame: CGRect(x: 0, y: 0, width: 600, height: 200), session: session)
        view.applyAppearance(fontSize: 15, terminalFont: nil)
        #expect(view.font.fontName == NSFont.monospacedSystemFont(ofSize: 15, weight: .regular).fontName)
        view.applyAppearance(fontSize: 19, terminalFont: family)
        #expect(view.font.pointSize == 19)
        #expect((view.font.familyName ?? "").caseInsensitiveCompare(family) == .orderedSame)
        let sameView = view
        view.applyAppearance(fontSize: 21, terminalFont: family)
        #expect(sameView === view)
        #expect(view.font.pointSize == 21)
        view.applyAppearance(fontSize: 21, terminalFont: nil)
        #expect(view.font.fontName == NSFont.monospacedSystemFont(ofSize: 21, weight: .regular).fontName)
    }

    @Test func settingsFontValidationCoversBounds() {
        let model = SettingsModel(application: ApplicationWorkspace())
        model.fontSize = 9
        #expect(model.fontSizeIsValid)
        model.fontSize = 40
        #expect(model.fontSizeIsValid)
        model.fontSize = 8.9
        #expect(!model.fontSizeIsValid)
        model.fontSize = 40.1
        #expect(!model.fontSizeIsValid)
        model.fontSize = .infinity
        #expect(!model.fontSizeIsValid)
    }

    @Test func addingDetectedAgentAppendsAndSelectsWithoutOverwritingCurrentProfile() {
        let model = SettingsModel(application: ApplicationWorkspace())
        let existing = model.addCustomProfile(name: "Existing Agent")
        model.agentCommand = "/usr/local/bin/custom-acp"
        model.updateAgentArgsFromText("acp --stdio")
        model.syncCurrentProfileFromFields()

        let detected = DetectedAgent(
            id: "omp",
            displayName: "OMP",
            binaryName: "omp",
            executable: "/opt/homebrew/bin/omp",
            adapter: "acp",
            suggestedArgs: ["--mode=acp"]
        )
        model.detectedAgents = [detected]
        #expect(model.unaddedDetectedAgents.map(\.id) == ["omp"])

        let added = model.addDetectedAgent(detected)
        #expect(model.agentProfiles.count == 2)
        #expect(model.selectedProfileID == added.id)
        #expect(model.agentCommand == "/opt/homebrew/bin/omp")
        #expect(model.agentArgs == ["--mode=acp"])
        #expect(model.agentArgsText == "--mode=acp")

        // 原有编辑中的配置档绝不被覆盖
        let preserved = model.agentProfiles.first { $0.id == existing.id }
        #expect(preserved?.name == "Existing Agent")
        #expect(preserved?.command == "/usr/local/bin/custom-acp")
        #expect(preserved?.args == ["acp", "--stdio"])

        // 已添加的官方工具立即从未添加列表中隐藏
        #expect(model.unaddedDetectedAgents.isEmpty)
    }

    @Test func debugLoginPathInjectionHandlesAbsentAndEmptyValues() {
        #expect(LoginShellEnvironment.injectedPath(arguments: []) == .absent)
        #expect(LoginShellEnvironment.injectedPath(arguments: ["--settings-login-path=/tmp/login"])
                == .path("/tmp/login"))
        #expect(LoginShellEnvironment.injectedPath(arguments: ["--settings-login-path="])
                == .path(nil))
        #expect(LoginShellEnvironment.injectedPath(arguments: ["--settings-login-path=   "])
                == .path(nil))
    }

    @Test func singleLineArgumentsParseAndFormatRoundTripSafely() {
        let args = ["acp", "--stdio", "--label=My Folder", "plain"]
        let formatted = AgentProtocolBridge.formatArguments(args)
        #expect(formatted == #"acp --stdio "--label=My Folder" plain"#)
        #expect(AgentProtocolBridge.parseArguments(formatted) == args)
        #expect(AgentProtocolBridge.parseArguments("  --mode=acp  'a b'  ") == ["--mode=acp", "a b"])
        #expect(AgentProtocolBridge.parseArguments("   ").isEmpty)
    }

    @Test func masterDetailProtocolDiscoveryPresetsLegacy140CompatAndSaveAutoClose() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m27b-settings-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let configDir = root.appendingPathComponent("config", isDirectory: true)
        let cacheDir = root.appendingPathComponent("cache", isDirectory: true)
        let binDir = root.appendingPathComponent("bin", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)

        let agyBin = binDir.appendingPathComponent("agy")
        let ompBin = binDir.appendingPathComponent("omp")
        let codexBin = binDir.appendingPathComponent("codex")
        let legacyBin = binDir.appendingPathComponent("legacy-cli")
        for url in [agyBin, ompBin, codexBin, legacyBin] {
            try "#!/bin/sh\nexit 0\n".write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        }

        // 1.4.0 旧版 config.toml（含无 adapter 的旧终端档）：宽容加载不报错，仅向设置页展示协议档，同时写回时无损保留旧档。
        let configFile = configDir.appendingPathComponent("config.toml")
        try """
        # keep-user-comment
        font_size = 15.0
        default_view = "reading"

        [[agent.profiles]]
        id = "legacy"
        name = "Legacy CLI"
        command = "\(legacyBin.path)"
        args = ["--guide={guide}"]
        """.write(to: configFile, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.bootstrapCoreIfNeeded(core: core)
        #expect(application.agentProfiles.count == 1)
        #expect(application.agentProfiles[0].adapter == nil)

        let model = SettingsModel(application: application)
        model.loginPathOverride = binDir.path
        await model.load()
        #expect(!model.statusIsError)
        #expect(model.agentProfiles.isEmpty)

        // 只读协议发现应扫出 binDir 里的官方工具，且不执行任何二进制。
        for _ in 0..<100 where !model.agentScanComplete {
            try? await Task.sleep(for: .milliseconds(15))
        }
        #expect(model.agentScanComplete)
        #expect(model.detectedAgents.map(\.id).contains("omp"))
        #expect(model.detectedAgents.map(\.id).contains("codex"))
        #expect(model.detectedAgents.map(\.id).contains("agy"))

        // 1) 从未添加列表直接点击追加，依次添加 agy / omp / codex，绝不覆盖已有编辑项。
        let agyDetected = try #require(model.unaddedDetectedAgents.first { $0.id == "agy" })
        model.addDetectedAgent(agyDetected)
        #expect(model.selectedProfileName == "Antigravity CLI")
        #expect(model.agentAdapter == "acp")
        #expect(
            URL(fileURLWithPath: model.agentCommand).resolvingSymlinksInPath().path
                == agyBin.resolvingSymlinksInPath().path
        )
        #expect(model.agentArgs == ["acp", "--stdio"])

        let ompDetected = try #require(model.unaddedDetectedAgents.first { $0.id == "omp" })
        model.addDetectedAgent(ompDetected)
        #expect(model.selectedProfileName == "OMP")
        #expect(model.agentAdapter == "acp")
        #expect(model.agentArgs == ["--mode=acp"])
        model.agentProxyMode = "force_direct"
        model.syncCurrentProfileFromFields()

        let codexDetected = try #require(model.unaddedDetectedAgents.first { $0.id == "codex" })
        model.addDetectedAgent(codexDetected)
        #expect(model.selectedProfileName == "Codex")
        #expect(model.agentAdapter == "codex")
        #expect(model.agentArgs == ["app-server", "--stdio"])
        #expect(model.unaddedDetectedAgents.isEmpty)

        // 2) 非法代理地址与非法环境变量阻断保存且不触发关闭回调，不改写 config.toml。
        model.agentProxyMode = "force_proxy"
        model.agentProxyURL = "   "
        model.syncCurrentProfileFromFields()
        let diskBeforeInvalid = try String(contentsOf: configFile, encoding: .utf8)
        var closeCount = 0
        let invalidProxySaved = await SettingsSaveAction.saveAndCloseIfSucceeded(model: model) {
            closeCount += 1
        }
        #expect(!invalidProxySaved)
        #expect(closeCount == 0)
        #expect(model.statusIsError)
        #expect(model.envValidationError != nil)
        #expect(try String(contentsOf: configFile, encoding: .utf8) == diskBeforeInvalid)

        model.agentProxyURL = "http://127.0.0.1:7890"
        model.agentEnvText = "BROKEN_LINE_WITHOUT_EQ"
        let invalidEnvSaved = await SettingsSaveAction.saveAndCloseIfSucceeded(model: model) {
            closeCount += 1
        }
        #expect(!invalidEnvSaved)
        #expect(closeCount == 0)
        #expect(model.statusIsError)
        #expect(model.envValidationError != nil)
        #expect(try String(contentsOf: configFile, encoding: .utf8) == diskBeforeInvalid)

        model.agentEnvText = "NO_COLOR=1\nTOKEN=a=b=="
        model.agentEnvUnsetText = "INVALID=NAME"
        let invalidUnsetSaved = await SettingsSaveAction.saveAndCloseIfSucceeded(model: model) {
            closeCount += 1
        }
        #expect(!invalidUnsetSaved)
        #expect(closeCount == 0)
        #expect(model.statusIsError)
        #expect(try String(contentsOf: configFile, encoding: .utf8) == diskBeforeInvalid)

        // 3) 合法配置保存成功：原位保留注释与 1.4.0 旧档、热同步到打开窗口，并触发窗口关闭回调。
        model.agentEnvUnsetText = "HTTP_PROXY\nHTTPS_PROXY\nHTTP_PROXY"
        model.setDefaultProfile(try #require(model.selectedProfileID))
        let validSaved = await SettingsSaveAction.saveAndCloseIfSucceeded(model: model) {
            closeCount += 1
        }
        #expect(validSaved)
        #expect(closeCount == 1)
        #expect(!model.statusIsError)
        #expect(model.envValidationError == nil)

        let savedText = try String(contentsOf: configFile, encoding: .utf8)
        #expect(savedText.contains("# keep-user-comment"))
        #expect(savedText.contains("id = \"legacy\""))

        #expect(application.agentProfiles.count == 4)
        #expect(application.initial.workspace.agentPanel.structuredProfiles.count == 3)
        #expect(application.initial.workspace.agentPanel.selectedProfile?.adapter == "codex")

        // 重新加载验证全部协议配置档字段 100% 往返无损。
        let reloaded = SettingsModel(application: application)
        reloaded.loginPathOverride = binDir.path
        await reloaded.load()
        #expect(reloaded.agentProfiles.count == 3)
        let codexLoaded = try #require(reloaded.agentProfiles.first { $0.adapter == "codex" })
        #expect(codexLoaded.proxyMode == "force_proxy")
        #expect(codexLoaded.proxyUrl == "http://127.0.0.1:7890")
        #expect(codexLoaded.env["NO_COLOR"] == "1")
        #expect(codexLoaded.env["TOKEN"] == "a=b==")
        #expect(codexLoaded.envUnset == ["HTTP_PROXY", "HTTPS_PROXY"])

        // 4) 外部修改冲突检测：阻断保存、保持窗口打开（closeCount 不递增）。
        try (savedText + "\n# external-edit\n").write(to: configFile, atomically: true, encoding: .utf8)
        let conflictSaved = await SettingsSaveAction.saveAndCloseIfSucceeded(model: reloaded) {
            closeCount += 1
        }
        #expect(!conflictSaved)
        #expect(closeCount == 1)
        #expect(reloaded.conflict)
        #expect(reloaded.statusIsError)

        // 强制覆盖后保存成功并触发关闭。
        let forcedSaved = await SettingsSaveAction.saveAndCloseIfSucceeded(model: reloaded, force: true) {
            closeCount += 1
        }
        #expect(forcedSaved)
        #expect(closeCount == 2)
    }
}
