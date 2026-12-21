import AppKit
import Foundation
import HortusCore
import Testing
@testable import Hortus

@MainActor
struct NavSrc01Tests {
    private func makeTempDir(_ prefix: String) throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("\(prefix)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func waitUntil(timeoutSeconds: Double = 5.0, _ condition: () -> Bool) async -> Bool {
        let deadline = ProcessInfo.processInfo.systemUptime + timeoutSeconds
        while !condition() {
            if ProcessInfo.processInfo.systemUptime >= deadline { return false }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return true
    }

    @Test func sourceLineUtilitiesComputesRangesAndClampsOutOfBounds() {
        let text = "line1\nline2\nline3\nline4\n"
        let single = SourceLineUtilities.utf16Range(for: SourceLineReveal(startLine: 2), in: text)
        #expect(single.clampedStartLine == 2)
        #expect(single.clampedEndLine == 2)
        #expect((text as NSString).substring(with: single.range) == "line2")

        let range = SourceLineUtilities.utf16Range(for: SourceLineReveal(startLine: 2, endLine: 3), in: text)
        #expect(range.clampedStartLine == 2)
        #expect(range.clampedEndLine == 3)
        #expect((text as NSString).substring(with: range.range) == "line2\nline3")

        // 越界行号安全钳位至末行
        let oob = SourceLineUtilities.utf16Range(for: SourceLineReveal(startLine: 999), in: text)
        #expect(oob.clampedStartLine == oob.totalLines)
        #expect(oob.clampedEndLine == oob.totalLines)
        #expect(oob.range.location <= (text as NSString).length)
    }

    @Test func vaultMultiPaneAsyncLineRevealFocusesExistingPaneWithoutDirtyingDocument() async throws {
        let root = try makeTempDir("hortus-nav-src-multipane")
        defer { try? FileManager.default.removeItem(at: root) }
        let cfg = root.appendingPathComponent("cfg", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let alpha = vaultDir.appendingPathComponent("Alpha.md")
        let beta = vaultDir.appendingPathComponent("Beta.md")
        let configToml = vaultDir.appendingPathComponent("config.toml")
        try "# Alpha\n\nSee [Beta](Beta.md#L15-L18) and [[config.toml#L3]].\n".write(
            to: alpha, atomically: true, encoding: .utf8
        )
        let betaLines = (1...40).map { "Beta line \($0) content" }.joined(separator: "\n") + "\n"
        try betaLines.write(to: beta, atomically: true, encoding: .utf8)
        try "a = 1\nb = 2\nc = 3\nd = 4\n".write(to: configToml, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: cfg.path, cache: cache.path)
        let app = ApplicationWorkspace()
        await app.bootstrapCoreIfNeeded(core: core)
        let record = try #require(await app.openFolderReturningRecord(vaultDir.path))
        let workspace = record.workspace
        let scanned = await waitUntil { !workspace.scanning && workspace.entries["Beta.md"] != nil }
        #expect(scanned)

        // 先打开 Alpha 和 Beta，并将 Beta 拆到右侧分栏
        workspace.openNote("Alpha.md")
        workspace.openNote("Beta.md")
        let loadedBoth = await waitUntil {
            workspace.tabs.count == 2 && workspace.tabs.allSatisfy { !$0.loading && $0.document != nil }
        }
        #expect(loadedBoth)
        #expect(workspace.splitTabRight("Beta.md"))
        #expect(workspace.panes.count == 2)

        // 切回左侧分栏 Alpha.md
        workspace.focusPane(workspace.panes[0].id, selecting: "Alpha.md")
        #expect(workspace.focusedPaneID == workspace.panes[0].id)
        #expect(workspace.selected == "Alpha.md")

        // 从 Alpha 点击标准 Markdown 链接 Beta.md#L15-L18 -> 应跨栏聚焦到 Beta 所在右栏，且不置脏
        let outcome = await SourceNavigator.openSourceLink(
            rawLink: "Beta.md#L15-L18",
            sourceFilePath: alpha.path,
            vaultWorkspace: workspace,
            application: app
        )
        #expect(outcome == .openedVaultNote(
            path: "Beta.md",
            line: SourceLineReveal(startLine: 15, endLine: 18),
            heading: nil
        ))
        #expect(workspace.focusedPaneID == workspace.panes[1].id)
        #expect(workspace.selected == "Beta.md")
        let betaDoc = try #require(workspace.tabs.first { $0.path == "Beta.md" }?.document)
        let revealed = await waitUntil { betaDoc.lastRevealedLineRange == 15...18 }
        #expect(revealed)
        #expect(betaDoc.dirty == false)

        // 测试异步加载新伴随纯文本文件 [[config.toml#L3]]（尚未打开 -> pendingLineReveal 自动落位）
        let wikiOutcome = await SourceNavigator.openWikiLink(
            sourcePath: "Alpha.md",
            target: "config.toml",
            heading: "L3",
            vaultWorkspace: workspace,
            application: app
        )
        #expect(wikiOutcome == .openedVaultNote(
            path: "config.toml",
            line: SourceLineReveal(startLine: 3),
            heading: nil
        ))
        let tomlLoaded = await waitUntil {
            workspace.tabs.first { $0.path == "config.toml" }?.document != nil
        }
        #expect(tomlLoaded)
        let tomlDoc = try #require(workspace.tabs.first { $0.path == "config.toml" }?.document)
        #expect(tomlDoc.lastRevealedLineRange == 3...3)
        #expect(tomlDoc.dirty == false)

        // 测试越界行号安全钳位
        workspace.openNoteAtLine(path: "config.toml", reveal: SourceLineReveal(startLine: 500))
        let clamped = await waitUntil { tomlDoc.lastRevealedLineRange == 5...5 }
        #expect(clamped)
        #expect(tomlDoc.dirty == false)
    }

    @Test func standaloneWindowOpensOutsideSupportedFileAndRevealsLineWithHighlight() async throws {
        let root = try makeTempDir("hortus-nav-src-standalone")
        defer { try? FileManager.default.removeItem(at: root) }
        let cfg = root.appendingPathComponent("cfg", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        let outsideDir = root.appendingPathComponent("outside", isDirectory: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: outsideDir, withIntermediateDirectories: true)

        let noteInVault = vaultDir.appendingPathComponent("Note.md")
        let outsideMd = outsideDir.appendingPathComponent("External.md")
        try "# Note\n".write(to: noteInVault, atomically: true, encoding: .utf8)
        let extBody = (1...25).map { "Outside line \($0)" }.joined(separator: "\n") + "\n"
        try extBody.write(to: outsideMd, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: cfg.path, cache: cache.path)
        let app = ApplicationWorkspace()
        await app.bootstrapCoreIfNeeded(core: core)
        let record = try #require(await app.openFolderReturningRecord(vaultDir.path))
        let outcome = await SourceNavigator.openSourceLink(
            rawLink: "../outside/External.md#L12-L14",
            sourceFilePath: noteInVault.path,
            vaultWorkspace: record.workspace,
            application: app
        )
        guard case let .openedStandaloneFile(_, line, _) = outcome else {
            Issue.record("Expected openedStandaloneFile, got \(outcome)")
            return
        }
        #expect(line == SourceLineReveal(startLine: 12, endLine: 14))
        let standalone = try #require(app.standaloneRecords.first)
        #expect(standalone.document.lastRevealedLineRange == 12...14)
        #expect(standalone.document.dirty == false)

        // 挂载原生 DiagramTextView 验证闪动行高亮且零脏状态
        let textView = DiagramTextView(diagramLayout: true)
        let scroll = DiagramScrollView(frame: CGRect(x: 0, y: 0, width: 640, height: 320))
        scroll.documentView = textView
        textView.frame = CGRect(x: 0, y: 0, width: 640, height: 800)
        textView.string = extBody
        textView.sourceUTF16Length = (extBody as NSString).length
        let range = SourceLineUtilities.utf16Range(for: SourceLineReveal(startLine: 12, endLine: 14), in: extBody).range
        textView.flashLineHighlight(displayRange: range)
        #expect(textView.lineHighlightVisible)
        #expect(textView.activeLineHighlightRange == range)
        #expect(textView.lineHighlightFrame.height >= 18)
        #expect(standalone.document.dirty == false)

        await standalone.stopWatchingAndWait()
    }

    @Test func externalCodeFileEditorLaunchSystemFallbackAndExecutableBlocking() async throws {
        let root = try makeTempDir("hortus-nav-src-external")
        defer { try? FileManager.default.removeItem(at: root) }
        let cfg = root.appendingPathComponent("cfg", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let binDir = root.appendingPathComponent("bin", isDirectory: true)
        let workDir = root.appendingPathComponent("work", isDirectory: true)
        try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)

        let fakeEditor = binDir.appendingPathComponent("code")
        try "#!/bin/sh\nexit 0\n".write(to: fakeEditor, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fakeEditor.path)

        let noteFile = workDir.appendingPathComponent("note.md")
        let rustFile = workDir.appendingPathComponent("main.rs")
        let scriptFile = workDir.appendingPathComponent("deploy.sh")
        let bundleDir = workDir.appendingPathComponent("Evil.app")
        try "# Note\n".write(to: noteFile, atomically: true, encoding: .utf8)
        try "fn main() {\n    println!(\"hi\");\n}\n".write(to: rustFile, atomically: true, encoding: .utf8)
        try "#!/bin/sh\necho hi\n".write(to: scriptFile, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptFile.path)
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)

        let core = try WorkspaceCore.inDirectories(config: cfg.path, cache: cache.path)
        let app = ApplicationWorkspace()
        await app.bootstrapCoreIfNeeded(core: core)
        app.sourceNavigation.loginPathOverride = binDir.path

        var openedSystemFiles: [URL] = []
        var openedURLs: [URL] = []
        var launchedCommands: [(String, [String])] = []
        app.sourceNavigation.openSystemDefaultFile = { url in
            openedSystemFiles.append(url)
            return true
        }
        app.sourceNavigation.openExternalURL = { url in
            openedURLs.append(url)
            return true
        }
        app.sourceNavigation.launchExternalEditor = { exec, args in
            launchedCommands.append((exec, args))
        }

        // 1. 未配外部编辑器：安全非可执行代码文件走系统默认打开桩
        let fallbackOutcome = await SourceNavigator.openSourceLink(
            rawLink: "main.rs#L2",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        guard case .openedSystemDefault = fallbackOutcome else {
            Issue.record("Expected openedSystemDefault, got \(fallbackOutcome)")
            return
        }
        #expect(openedSystemFiles.count == 1)
        #expect(launchedCommands.isEmpty)

        // 2. 未配外部编辑器：可执行脚本被拦截并提示配置外部编辑器
        let blockedScript = await SourceNavigator.openSourceLink(
            rawLink: "deploy.sh#L1",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        #expect(blockedScript == .blockedExecutable(reason: "executable_without_editor"))
        #expect(app.initial.workspace.knowledgeMessage != nil)
        #expect(openedSystemFiles.count == 1)

        // 3. 外链走系统浏览器桩，危险方案拦截
        let extURL = await SourceNavigator.openSourceLink(
            rawLink: "https://example.com/docs",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        #expect(extURL == .openedExternalURL("https://example.com/docs"))
        #expect(openedURLs.count == 1)

        let unsafe = await SourceNavigator.openSourceLink(
            rawLink: "javascript:alert(1)",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        #expect(unsafe == .blockedUnsafeScheme("javascript"))

        // 4. 配置外部编辑器后：代码文件与 +x 脚本文本均经零 Shell 桩精确展开 argv，应用包仍拦截
        let settings = SettingsModel(application: app)
        settings.loginPathOverride = binDir.path
        await settings.load()
        settings.selectExternalEditorPreset("vscode")
        let saved = await settings.save()
        #expect(saved)
        #expect(app.externalEditorConfigured)

        let editorOutcome = await SourceNavigator.openSourceLink(
            rawLink: "main.rs:2:5",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        guard case let .launchedExternalEditor(exec, args) = editorOutcome else {
            Issue.record("Expected launchedExternalEditor, got \(editorOutcome)")
            return
        }
        let expectedRust = StandalonePathFormatting.realPath(for: rustFile.path) ?? rustFile.path
        #expect(exec == (StandalonePathFormatting.realPath(for: fakeEditor.path) ?? fakeEditor.path))
        #expect(args == ["--goto", "\(expectedRust):2:5"])
        #expect(launchedCommands.count == 1)

        // +x 文本脚本在已配外部编辑器时允许以文本方式打开
        let scriptOutcome = await SourceNavigator.openSourceLink(
            rawLink: "deploy.sh#L2",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        guard case .launchedExternalEditor = scriptOutcome else {
            Issue.record("Expected launchedExternalEditor for script, got \(scriptOutcome)")
            return
        }
        #expect(launchedCommands.count == 2)

        // .app 应用包即使已配外部编辑器仍严格拦截
        let blockedApp = await SourceNavigator.openSourceLink(
            rawLink: "Evil.app",
            sourceFilePath: noteFile.path,
            vaultWorkspace: app.initial.workspace,
            application: app
        )
        #expect(blockedApp == .blockedExecutable(reason: "binary_or_bundle"))
        #expect(launchedCommands.count == 2)
    }

    @Test func settingsModelExternalEditorPresetValidationCommentsDigestConflictAndSync() async throws {
        let root = try makeTempDir("hortus-nav-src-settings")
        defer { try? FileManager.default.removeItem(at: root) }
        let cfg = root.appendingPathComponent("cfg", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let binDir = root.appendingPathComponent("bin", isDirectory: true)
        try FileManager.default.createDirectory(at: cfg, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)

        let zedBin = binDir.appendingPathComponent("zed")
        try "#!/bin/sh\nexit 0\n".write(to: zedBin, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: zedBin.path)

        let configFile = cfg.appendingPathComponent("config.toml")
        try """
        # keep top comment
        font_size = 15.0 # keep inline
        default_view = "reading"
        custom_unknown = "stay"
        """.write(to: configFile, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: cfg.path, cache: cache.path)
        let app = ApplicationWorkspace()
        await app.bootstrapCoreIfNeeded(core: core)
        #expect(!app.externalEditorConfigured)

        let model = SettingsModel(application: app)
        model.loginPathOverride = binDir.path
        await model.load()
        #expect(model.externalEditorPreset == "system")

        // 自定义模板缺少 {file} 校验失败不落盘
        model.selectExternalEditorPreset("custom")
        model.externalEditorCommand = zedBin.path
        model.updateExternalEditorArgsFromText("--line {line}")
        let rejected = await model.save()
        #expect(!rejected)
        #expect(model.externalEditorValidationError != nil)
        #expect(!app.externalEditorConfigured)

        // 切换至 Zed 预设并保存 -> 原子写入并即时同步 ApplicationWorkspace，保留注释与未知键
        model.selectExternalEditorPreset("zed")
        let saved = await model.save()
        #expect(saved)
        #expect(app.externalEditorConfigured)
        #expect(app.externalEditor.preset == "zed")
        let onDisk = try String(contentsOf: configFile, encoding: .utf8)
        #expect(onDisk.contains("# keep top comment"))
        #expect(onDisk.contains("# keep inline"))
        #expect(onDisk.contains("custom_unknown = \"stay\""))
        #expect(onDisk.contains("[external_editor]"))

        // 外部修改 config.toml 后，digest 乐观锁必须检测冲突
        try (onDisk + "\n# external touch\n").write(to: configFile, atomically: true, encoding: .utf8)
        model.selectExternalEditorPreset("vscode")
        let conflicted = await model.save()
        #expect(!conflicted)
        #expect(model.conflict)
    }

    private let clickSample = """
        正文😀 [standard target](<Target Note.md#L2>)
        [[Target.md#L2|line target]]
        [[config.toml#L3|settings target]]
        """

    private func click(
        _ label: String, in fixture: EditingTests.Fixture, modifiers: NSEvent.ModifierFlags
    ) throws {
        fixture.layoutHost()
        let labelRange = (fixture.view.string as NSString).range(of: label)
        try #require(labelRange.location != NSNotFound)
        let rect = fixture.view.firstRect(
            forCharacterRange: NSRange(location: labelRange.location + 2, length: 2), actualRange: nil
        )
        try #require(!rect.isEmpty)
        let point = fixture.window.convertPoint(fromScreen: CGPoint(x: rect.midX, y: rect.midY))
        let event = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: point, modifierFlags: modifiers,
            timestamp: 0, windowNumber: fixture.window.windowNumber,
            context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        fixture.view.suppressSuperMouseDownForTesting = true
        defer { fixture.view.suppressSuperMouseDownForTesting = false }
        fixture.view.mouseDown(with: event)
    }

    private func openClickTestFolder(_ fixture: EditingTests.Fixture) throws -> VaultHandle {
        try "# Target\nline two\n".write(
            to: fixture.vault.appendingPathComponent("Target.md"), atomically: true, encoding: .utf8
        )
        try "a = 1\nb = 2\nc = 3\n".write(
            to: fixture.vault.appendingPathComponent("config.toml"), atomically: true, encoding: .utf8
        )
        return try fixture.core.openVault(path: fixture.vault.path)
    }

    private enum LinkClick: Equatable {
        case markdown(String)
        case wiki(String, String?)
    }

    private func verifyLinkClicks(
        in fixture: EditingTests.Fixture, modifiers: NSEvent.ModifierFlags,
        hits: () -> [LinkClick]
    ) async throws {
        let cases: [(String, LinkClick)] = [
            ("standard target", .markdown("Target Note.md#L2")),
            ("line target", .wiki("Target.md", "L2")),
            ("settings target", .wiki("config.toml", "L3"))
        ]
        var expected: [LinkClick] = []
        for (label, hit) in cases {
            try click(label, in: fixture, modifiers: modifiers)
            expected.append(hit)
            _ = await waitUntil(timeoutSeconds: 1) { hits().count >= expected.count }
            #expect(hits() == expected)
        }
    }

    @Test(arguments: [false, true])
    func readingLinkClicksInStandaloneAndFolderWindows(inFolder: Bool) async throws {
        let fixture = try ReadingTests.Fixture(clickSample)
        let handle = inFolder ? try openClickTestFolder(fixture.editing) : nil
        defer { handle?.close() }
        try await fixture.start(knowledgeHandle: handle)
        var hits: [LinkClick] = []
        var input = try #require(fixture.coordinator.input)
        input.openLink = { hits.append(.wiki($0, $1)) }
        input.openSourceLink = { hits.append(.markdown($0)) }
        fixture.coordinator.update(input)
        try await fixture.ready()
        try await verifyLinkClicks(in: fixture.editing, modifiers: [], hits: { hits })
        await fixture.close()
    }

    @Test(arguments: [false, true], [false, true])
    func commandLinkClicksInStandaloneAndFolderWindows(inFolder: Bool, sourceMode: Bool) async throws {
        let fixture = try EditingTests.Fixture(clickSample)
        try await fixture.ready()
        let handle = inFolder ? try openClickTestFolder(fixture) : nil
        defer { handle?.close() }
        var hits: [LinkClick] = []
        fixture.coordinator.update(NoteText(
            text: clickSample, path: fixture.path, vault: fixture.vault.path, fontSize: 15,
            service: fixture.service, core: inFolder ? fixture.core : nil, document: fixture.document,
            sourceMode: sourceMode, remember: { _, _ in }, knowledgeHandle: handle,
            openLink: { hits.append(.wiki($0, $1)) },
            openSourceLink: { hits.append(.markdown($0)) }
        ))
        try await fixture.ready()
        #expect(fixture.view.sourceMode == sourceMode)
        try await verifyLinkClicks(in: fixture, modifiers: [.command], hits: { hits })
        await fixture.close()
    }
}
