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

    @Test func usingDetectedAgentOnlyPrefillsTheForm() {
        let model = SettingsModel(application: ApplicationWorkspace())
        let agent = DetectedAgent(id: "omp", displayName: "OMP", binaryName: "omp",
                                  executable: "/opt/homebrew/bin/omp",
                                  suggestedArgs: ["--append-system-prompt={guide}"])
        #expect(!model.isAgentSelected(agent))
        model.useAgent(agent)
        #expect(model.agentCommand == "/opt/homebrew/bin/omp")
        #expect(model.agentArgs == ["--append-system-prompt={guide}"])
        #expect(model.isAgentSelected(agent))
        model.agentCommand = "  /opt/homebrew/bin/omp  "
        #expect(model.isAgentSelected(agent))
        model.agentCommand = "/opt/homebrew/bin/codex"
        #expect(!model.isAgentSelected(agent))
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

    @Test func guidePlaceholderDetectionUsesArgvElements() {
        let model = SettingsModel(application: ApplicationWorkspace())
        model.agentArgs = ["--guide", "{guide}"]
        #expect(model.guideIncludesPlaceholder)
        model.agentArgs = ["--guide", "--guide={guide}"]
        #expect(model.guideIncludesPlaceholder)
        model.agentArgs = ["--guide", "guide"]
        #expect(!model.guideIncludesPlaceholder)
    }

    @Test func structuredPresetsValidationAndCommentPreservingSaveSyncToOpenWindows() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("hortus-m27a-settings-\(UUID().uuidString)", isDirectory: true)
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
        await model.load()
        #expect(!model.isStructuredMode)
        #expect(model.agentProfiles.count == 1)

        // 1) 三项公开官方结构化快捷预设（新增档后逐一验证，不覆盖未保存的 legacy 档）。
        model.addProfile()
        model.applyStructuredPreset(.antigravity)
        #expect(model.selectedProfileName == "Antigravity CLI")
        #expect(model.agentAdapter == "acp")
        #expect(model.agentCommand == "agy")
        #expect(model.agentArgs == ["acp", "--stdio"])
        #expect(model.isStructuredMode)
        model.agentCommand = agyBin.path
        model.syncCurrentProfileFromFields()

        // 结构化档无需 `{guide}`，静态探测应直接通过。
        let agyProbe = core.probeAgentProfile(
            command: agyBin.path,
            args: ["acp", "--stdio"],
            adapter: "acp",
            loginPath: nil
        )
        #expect(agyProbe.available)
        #expect(agyProbe.error == nil)

        model.addProfile()
        model.applyStructuredPreset(.omp)
        #expect(model.selectedProfileName == "OMP")
        #expect(model.agentAdapter == "acp")
        #expect(model.agentCommand == "omp")
        #expect(model.agentArgs == ["--mode=acp"])
        model.agentCommand = ompBin.path
        model.agentProxyMode = "force_direct"
        model.syncCurrentProfileFromFields()

        model.addProfile()
        model.applyStructuredPreset(.codex)
        #expect(model.selectedProfileName == "Codex")
        #expect(model.agentAdapter == "codex")
        #expect(model.agentCommand == "codex")
        #expect(model.agentArgs == ["app-server", "--stdio"])
        model.agentCommand = codexBin.path
        model.agentProxyMode = "force_proxy"
        model.agentProxyURL = "   "
        model.syncCurrentProfileFromFields()

        // 2) 非法代理地址与非法环境变量必须阻断保存，不改写 config.toml。
        let diskBeforeInvalid = try String(contentsOf: configFile, encoding: .utf8)
        await model.save()
        #expect(model.statusIsError)
        #expect(model.envValidationError != nil)
        #expect(try String(contentsOf: configFile, encoding: .utf8) == diskBeforeInvalid)

        model.agentProxyURL = "http://127.0.0.1:7890"
        model.agentEnvText = "BROKEN_LINE_WITHOUT_EQ"
        await model.save()
        #expect(model.statusIsError)
        #expect(model.envValidationError != nil)
        #expect(try String(contentsOf: configFile, encoding: .utf8) == diskBeforeInvalid)

        model.agentEnvText = "NO_COLOR=1\nTOKEN=a=b=="
        model.agentEnvUnsetText = "INVALID=NAME"
        await model.save()
        #expect(model.statusIsError)
        #expect(try String(contentsOf: configFile, encoding: .utf8) == diskBeforeInvalid)

        // 3) 合法配置保存后原位保留注释、热同步到 ApplicationWorkspace 与已开窗口，且重读无损。
        model.agentEnvUnsetText = "HTTP_PROXY\nHTTPS_PROXY\nHTTP_PROXY"
        model.setDefaultProfile(try #require(model.selectedProfileID))
        await model.save()
        #expect(!model.statusIsError)
        #expect(model.envValidationError == nil)

        let savedText = try String(contentsOf: configFile, encoding: .utf8)
        #expect(savedText.contains("# keep-user-comment"))

        #expect(application.agentProfiles.count == 4)
        #expect(application.initial.workspace.agentPanel.structuredProfiles.count == 3)
        #expect(application.initial.workspace.agentPanel.selectedProfile?.adapter == "codex")

        // 重新加载验证全部结构化字段与旧终端档 100% 往返无损。
        let reloaded = SettingsModel(application: application)
        await reloaded.load()
        #expect(reloaded.agentProfiles.count == 4)
        let legacyLoaded = try #require(reloaded.agentProfiles.first { $0.id == "legacy" })
        #expect(legacyLoaded.adapter == nil)
        #expect(legacyLoaded.args == ["--guide={guide}"])
        let codexLoaded = try #require(reloaded.agentProfiles.first { $0.adapter == "codex" })
        #expect(codexLoaded.proxyMode == "force_proxy")
        #expect(codexLoaded.proxyUrl == "http://127.0.0.1:7890")
        #expect(codexLoaded.env["NO_COLOR"] == "1")
        #expect(codexLoaded.env["TOKEN"] == "a=b==")
        #expect(codexLoaded.envUnset == ["HTTP_PROXY", "HTTPS_PROXY"])

        // 4) 外部修改冲突检测保持有效。
        try (savedText + "\n# external-edit\n").write(to: configFile, atomically: true, encoding: .utf8)
        await reloaded.save()
        #expect(reloaded.conflict)
        #expect(reloaded.statusIsError)
    }
}
