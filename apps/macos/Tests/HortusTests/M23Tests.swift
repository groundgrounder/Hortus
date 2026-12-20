import AppKit
import Foundation
import HortusApple
import HortusCore
import SwiftUI
import Testing
import UniformTypeIdentifiers
@testable import Hortus

@Suite(.serialized) @MainActor
struct M23Tests {
    @MainActor
    final class CloseEventCounter: @unchecked Sendable {
        var count = 0
    }

    private func makeWindow() -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 920, height: 760),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        return window
    }

    // MARK: - A1. Info.plist、命令行目标解析与统一路由

    @Test func infoPlistCoversAllSupportedDocumentTypesAndMinimumSystemVersion() throws {
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let sourcePlist = repoRoot.appendingPathComponent("apps/macos/Info.plist")
        let builtPlist = repoRoot.appendingPathComponent("build/Hortus.app/Contents/Info.plist")
        let plistPaths = [sourcePlist] + (FileManager.default.fileExists(atPath: builtPlist.path) ? [builtPlist] : [])

        let requiredEditorUTIs: Set<String> = [
            "net.daringfireball.markdown",
            "io.github.groundgrounder.hortus.mermaid",
            "public.plain-text",
            "public.yaml",
            "org.toml.toml",
            "public.json",
            "public.comma-separated-values-text",
            "public.tab-separated-values-text",
        ]
        let requiredExtensions: Set<String> = [
            "md", "markdown", "mkd", "mdown", "mkdn", "mmd", "txt", "yaml", "yml", "toml",
            "json", "csv", "tsv",
        ]

        for plistURL in plistPaths {
            let data = try Data(contentsOf: plistURL)
            let raw = try PropertyListSerialization.propertyList(from: data, format: nil)
            let dict = try #require(raw as? [String: Any])
            #expect(dict["LSMinimumSystemVersion"] as? String == "26.0")

            let docTypes = try #require(dict["CFBundleDocumentTypes"] as? [[String: Any]])
            var editorContentTypes = Set<String>()
            var hasFolderViewer = false

            for entry in docTypes {
                let role = entry["CFBundleTypeRole"] as? String
                let rank = entry["LSHandlerRank"] as? String
                #expect(rank == "Alternate")
                let types = entry["LSItemContentTypes"] as? [String] ?? []
                if role == "Editor" {
                    editorContentTypes.formUnion(types)
                }
                if types.contains("public.folder"), role == "Viewer" {
                    hasFolderViewer = true
                }
            }

            #expect(requiredEditorUTIs.isSubset(of: editorContentTypes))
            #expect(hasFolderViewer)

            let imported = try #require(dict["UTImportedTypeDeclarations"] as? [[String: Any]])
            let importedIDs = Set(imported.compactMap { $0["UTTypeIdentifier"] as? String })
            #expect(importedIDs.contains("net.daringfireball.markdown"))
            #expect(importedIDs.contains("io.github.groundgrounder.hortus.mermaid"))
            #expect(importedIDs.contains("org.toml.toml"))

            var coveredExtensions = Set<String>()
            for entry in imported {
                guard let id = entry["UTTypeIdentifier"] as? String,
                      editorContentTypes.contains(id),
                      let tagSpec = entry["UTTypeTagSpecification"] as? [String: Any],
                      let exts = tagSpec["public.filename-extension"] as? [String] else { continue }
                coveredExtensions.formUnion(exts.map { $0.lowercased() })
            }
            let resolvedEditorUTTypes = editorContentTypes.compactMap { UTType($0) }
            for ext in requiredExtensions where !coveredExtensions.contains(ext) {
                if let resolved = UTType(filenameExtension: ext),
                   resolvedEditorUTTypes.contains(where: { resolved.conforms(to: $0) }) {
                    coveredExtensions.insert(ext)
                }
            }
            #expect(requiredExtensions.isSubset(of: coveredExtensions))
        }
    }

    @Test func openTargetParserAndPathFormattingHandleAllTargetShapes() {
        let cwd = "/Users/tester/docs"
        let parsed = OpenTargetParser.parse(
            arguments: [
                "/Applications/Hortus.app/Contents/MacOS/Hortus",
                "-psn_0_12345",
                "-AppleLanguages", "(zh-Hans)",
                "-NSRecentDocuments", "YES",
                "--dark",
                "--snapshot=/tmp/out.png",
                "relative/note.md",
                "file:///Users/tester/other/spec.toml",
                "~/quick.mmd",
                "--",
                "-dash-file.txt",
            ],
            currentDirectory: cwd
        )

        #expect(parsed.count == 4)
        #expect(parsed[0].path == "/Users/tester/docs/relative/note.md")
        #expect(parsed[1].path == "/Users/tester/other/spec.toml")
        #expect(parsed[2].lastPathComponent == "quick.mmd")
        #expect(parsed[3].path == "/Users/tester/docs/-dash-file.txt")

        #expect(OpenTargetParser.hasExplicitFolderOrInspectionLaunch(arguments: ["Hortus", "--vault=/tmp/v"]))
        #expect(OpenTargetParser.hasExplicitFolderOrInspectionLaunch(arguments: ["Hortus", "--empty"]))
        #expect(!OpenTargetParser.hasExplicitFolderOrInspectionLaunch(arguments: ["Hortus", "--light", "/tmp/a.md", "--snapshot=/tmp/s.png"]))

        #expect(StandalonePathFormatting.displayFileName(for: "/Users/tester/.config/hortus/config.toml") == "config.toml")
        #expect(
            StandalonePathFormatting.shortenedParentDirectory(
                for: "/Users/tester/.config/hortus/config.toml",
                homeDirectory: "/Users/tester"
            ) == "~/.config/hortus"
        )
        #expect(
            StandalonePathFormatting.shortenedParentDirectory(
                for: "/Users/tester/readme.md",
                homeDirectory: "/Users/tester"
            ) == "~"
        )
        #expect(
            StandalonePathFormatting.shortenedParentDirectory(
                for: "/Users/Shared/notes/a.md",
                homeDirectory: "/Users/tester"
            ) == "/Users/Shared/notes"
        )
    }

    @Test func openRouterHandlesAllSixAcceptanceRoutingScenarios() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let vaultA = try fixture.makeDirectory("vault_a")
        let vaultB = try fixture.makeDirectory("vault_b")
        let other = try fixture.makeDirectory("other")
        let subNote = try fixture.writeFile("vault_a/sub/note.md", "# Note\n\nBody.\n")
        let hiddenInVault = try fixture.writeFile("vault_a/.hidden.md", "# Hidden\n")
        let hiddenDirJSON = try fixture.writeFile("vault_a/.obsidian/app.json", "{\"vimMode\": true}\n")
        let externalDoc = try fixture.writeFile("other/doc.md", "# External\n")
        let externalAlias = other.appendingPathComponent("alias.md")
        try FileManager.default.createSymbolicLink(atPath: externalAlias.path, withDestinationPath: externalDoc.path)
        let extraOne = try fixture.writeFile("other/one.md", "# One\n")
        let extraTwo = try fixture.writeFile("other/two.toml", "title = \"two\"\n")
        let badPDF = try fixture.writeFile("other/bad.pdf", "%PDF-1.4\n")
        let oversized = other.appendingPathComponent("huge.txt")
        try Data(repeating: UInt8(ascii: "a"), count: 4 * 1024 * 1024 + 128).write(to: oversized)
        let missingFile = other.appendingPathComponent("does-not-exist.md")

        let application = try await fixture.makeApplication()
        var recordedAlerts: [[(path: String, message: String)]] = []
        application.presentOpenAlert = { failures in recordedAlerts.append(failures) }

        // 打开文件夹窗口 vault_a
        let vaultARecord = try #require(await application.openFolderReturningRecord(vaultA.path))
        let vaultAWindow = makeWindow()
        vaultARecord.window = vaultAWindow

        // 1. 已开文件夹窗口 vault_a，路由 vault_a/sub/note.md → 激活 vault_a 并开标签，不新建轻量窗
        let route1 = await application.openExternalURLs([subNote])
        #expect(route1 == [.routedToVaultTab(recordID: vaultARecord.id, relativePath: "sub/note.md")])
        #expect(application.standaloneRecords.isEmpty)
        try await settle { vaultARecord.workspace.tabs.contains(where: { $0.path == "sub/note.md" && !$0.loading }) }
        #expect(vaultARecord.workspace.selected == "sub/note.md")

        // 2. 路由 vault_a/.hidden.md、vault_a/.obsidian/app.json、库外 other/doc.md → 各自新建独立轻量窗
        let route2 = await application.openExternalURLs([hiddenInVault, hiddenDirJSON, externalDoc])
        #expect(route2.count == 3)
        for outcome in route2 {
            if case .openedStandaloneWindow = outcome {
                continue
            }
            Issue.record("隐藏文件与库外文件必须各自打开独立轻量窗，实际：\(outcome)")
        }
        #expect(application.standaloneRecords.count == 3)
        guard case let .openedStandaloneWindow(docControllerID) = route2[2] else {
            Issue.record("未获得 other/doc.md 的轻量窗 ID")
            return
        }

        // 3. 再次路由同一文件（含经符号链接）→ 激活已有轻量窗，不重复建窗
        let route3Direct = await application.openExternalURLs([externalDoc])
        let route3Symlink = await application.openExternalURLs([externalAlias])
        #expect(route3Direct == [.activatedStandaloneWindow(controllerID: docControllerID)])
        #expect(route3Symlink == [.activatedStandaloneWindow(controllerID: docControllerID)])
        #expect(application.standaloneRecords.count == 3)

        // 4. 一次路由 2 个库外文件 → 开 2 个独立轻量窗
        let route4 = await application.openExternalURLs([extraOne, extraTwo])
        #expect(route4.count == 2)
        if case let .openedStandaloneWindow(id1) = route4[0],
           case let .openedStandaloneWindow(id2) = route4[1] {
            #expect(id1 != id2)
        } else {
            Issue.record("一次路由 2 个库外文件必须打开 2 个独立轻量窗")
        }
        #expect(application.standaloneRecords.count == 5)

        // 5. 路由目录走文件夹模式；不支持后缀 / 超 4 MB / 不存在 → 给出克制本地化提示且不建新窗
        let countBefore = application.standaloneRecords.count
        let routeDir = await application.openExternalURLs([vaultB])
        if case .openedFolderWindow = routeDir.first {
            // ok
        } else {
            Issue.record("目录目标必须进入文件夹模式，实际：\(routeDir)")
        }
        let routeErrors = await application.openExternalURLs([badPDF, oversized, missingFile])
        #expect(routeErrors.count == 3)
        for outcome in routeErrors {
            if case let .failed(_, message) = outcome {
                #expect(!message.isEmpty)
            } else {
                Issue.record("非法目标必须失败并提示，实际：\(outcome)")
            }
        }
        #expect(application.standaloneRecords.count == countBefore)
        #expect(recordedAlerts.count == 1)
        #expect(recordedAlerts[0].count == 3)

        await fixture.shutdown(application)

        // 6. 冷启动直接携带单文件目标 → 不恢复历史文件夹窗口、不激活文件夹会话
        let sessionContent = """
        last_vault = "\(vaultA.path)"

        [[windows]]
        id = "saved-win"
        path = "\(vaultA.path)"
        tabs = ["sub/note.md"]
        selected = "sub/note.md"
        """
        try Data(sessionContent.utf8).write(to: fixture.sessionFile)

        let coldApp = try await fixture.makeApplication()
        let coldRoute = await coldApp.openExternalURLs([externalDoc])
        #expect(coldRoute.count == 1)
        if case .openedStandaloneWindow = coldRoute[0] {} else {
            Issue.record("冷启动单文件应打开独立轻量窗")
        }
        #expect(!coldApp.isFolderSessionActive)
        #expect(coldApp.vaultWindowControllers.isEmpty)
        #expect(coldApp.initial.workspace.root == nil)
        #expect(coldApp.records.count == 1)
        #expect(coldApp.standaloneRecords.count == 1)
        await fixture.shutdown(coldApp)
    }

    // MARK: - A2. 默认编辑态、全能力复用、纯内存专注、直解图片、高亮与菜单路由

    @Test func standaloneOpensAllKindsInEditingModeWithHighlightingImagesOutlineFocusAndNoLinkCompletion() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let dir = try fixture.makeDirectory("docs")
        // 最小 1x1 PNG 供相对路径本地图片直解验证
        let pngBase64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2c8AAAAASUVORK5CYII="
        let pngData = try #require(Data(base64Encoded: pngBase64))
        try pngData.write(to: dir.appendingPathComponent("pic.png"))

        let mdFile = try fixture.writeFile(
            "docs/guide.md",
            """
            # Guide

            ![Diagram](pic.png)

            ## Flow

            ```mermaid
            flowchart LR
                A[Open] --> B[Edit]
            ```

            | Col | Val |
            | --- | --- |
            | one | 1 |

            Hello [[
            """
        )
        let mmdFile = try fixture.writeFile("docs/arch.mmd", "flowchart TD\n    A[Start] --> B[Done]\n")
        let hiddenToml = try fixture.writeFile(".config/hortus/config.toml", "font_size = 15.0\ndefault_view = \"editing\"\n")
        let dotJson = try fixture.writeFile("docs/.prettierrc.json", "{\n  \"semi\": false,\n  \"singleQuote\": true\n}\n")
        let rawNoExt = try fixture.writeFile("docs/raw_note", "# Raw Target\n\nParagraph.\n")
        let symlinkMD = dir.appendingPathComponent("alias.md")
        try FileManager.default.createSymbolicLink(atPath: symlinkMD.path, withDestinationPath: rawNoExt.path)
        let readOnlyFile = try fixture.writeFile("docs/readonly.md", "# Read Only\n\nLocked content.\n")
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: readOnlyFile.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: readOnlyFile.path)
        }

        let application = try await fixture.makeApplication()
        let outcomes = await application.openExternalURLs([mdFile, mmdFile, hiddenToml, dotJson, symlinkMD, readOnlyFile])
        #expect(outcomes.count == 6)
        #expect(application.standaloneRecords.count == 6)

        // 所有 6 类文件均默认进入编辑态
        for controller in application.standaloneRecords {
            #expect(!controller.document.reading, "单文件 \(controller.displayFileName) 必须默认进入编辑态")
        }

        let mdController = application.standaloneRecords[0]
        let mmdController = application.standaloneRecords[1]
        let tomlController = application.standaloneRecords[2]
        let jsonController = application.standaloneRecords[3]
        let symlinkController = application.standaloneRecords[4]
        let readOnlyController = application.standaloneRecords[5]

        // 1. 无后缀符号链接 alias.md -> raw_note 保持 Markdown 类型语义
        #expect(symlinkController.displayFileName == "alias.md")
        #expect(symlinkController.document.fileKind == .markdown)
        #expect(symlinkController.document.isMarkdown)
        #expect(symlinkController.canToggleOutline)
        #expect(symlinkController.canToggleSourceMode)

        // 2. 只读文件正常打开且标记只读，不拒开
        #expect(readOnlyController.document.readOnlyReason != nil)
        #expect(!readOnlyController.document.reading)

        // 3. 隐藏目录 TOML 与点开头 JSON：等宽 + 语法高亮 + 禁用大纲/源码模式
        #expect(tomlController.document.isPlainText)
        #expect(tomlController.document.plainTextSyntaxLanguage == "toml")
        #expect(!tomlController.canToggleOutline)
        #expect(!tomlController.canToggleSourceMode)
        let tomlStyled = PlainTextStyling.highlight(text: tomlController.document.text, syntaxLanguage: "toml")
        #expect(!tomlStyled.spans.isEmpty)

        #expect(jsonController.document.isPlainText)
        #expect(jsonController.document.plainTextSyntaxLanguage == "json")
        #expect(!jsonController.canToggleOutline)
        #expect(!jsonController.canToggleSourceMode)
        let jsonStyled = PlainTextStyling.highlight(text: jsonController.document.text, syntaxLanguage: "json")
        #expect(!jsonStyled.spans.isEmpty)

        // 4. .mmd 独立图文件识别
        #expect(mmdController.document.isMermaid)
        #expect(!mmdController.canToggleOutline)
        #expect(!mmdController.canToggleSourceMode)

        // 5. Markdown：大纲默认折叠可切、⌘E 往返切换、⌘/ 源码切换、相对图片直解（builds == 0）
        #expect(mdController.canToggleOutline)
        #expect(!mdController.outlineVisible)
        mdController.toggleOutline()
        #expect(mdController.outlineVisible)
        mdController.toggleOutline()
        #expect(!mdController.outlineVisible)

        #expect(mdController.canToggleSourceMode)
        #expect(!mdController.isCurrentSourceMode)
        await mdController.toggleCurrentSourceMode()
        #expect(mdController.isCurrentSourceMode)
        await mdController.toggleCurrentSourceMode()
        #expect(!mdController.isCurrentSourceMode)

        await mdController.toggleCurrentView()
        #expect(mdController.document.reading)
        await mdController.toggleCurrentView()
        #expect(!mdController.document.reading)

        let media = try mdController.document.io.session.mediaBlocks(width: 720, size: 15)
        #expect(!media.isEmpty)
        #expect(mdController.document.io.session.attachmentMetrics().builds == 0)

        // 6. 挂载真实 DiagramTextView：无 [[ 链接补全、纯内存 Mermaid 专注模式无 root 且不写 session.toml
        // 即使强行传入真实 VaultHandle，轻量窗仍禁止弹出 [[ 链接补全
        let vaultDir = try fixture.makeDirectory("link_vault")
        _ = try fixture.writeFile("link_vault/TargetNote.md", "# Target\n")
        let vaultHandle = try fixture.core.openVault(path: vaultDir.path)
        defer { vaultHandle.close() }
        try await settle { mdController.textView?.isEditable == true }
        let textView = try #require(mdController.textView)
        let window = try #require(mdController.window)
        #expect(textView.isStandaloneDocument)
        #expect(window.makeFirstResponder(textView))
        let opening = (textView.string as NSString).range(of: "[[")
        try #require(opening.location != NSNotFound)
        textView.setSelectedRange(NSRange(location: NSMaxRange(opening), length: 0))
        let linkCompletion = LinkCompletion()
        linkCompletion.update(view: textView, handle: vaultHandle, edited: true)
        try await Task.sleep(for: .milliseconds(100))
        #expect(!linkCompletion.onScreen)

        // 纯内存 Mermaid 专注模式（vault == ""，零 session.toml 落盘）
        mdController.enterFocus(block: 0)
        #expect(mdController.focusSession != nil)
        #expect(mdController.focusSession?.vault == "")
        mdController.exitFocus(restore: false)
        #expect(mdController.focusSession == nil)
        #expect(!FileManager.default.fileExists(atPath: fixture.sessionFile.path))

        await fixture.shutdown(application)
    }

    @Test func standaloneCloseRouterMenuAvailabilityAndNarrowToolbarGeometry() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let vault = try fixture.makeDirectory("vault")
        _ = try fixture.writeFile("vault/a.md", "# A\n")
        let externalMD = try fixture.writeFile("ext/doc.md", "# Doc\n")
        let externalTOML = try fixture.writeFile("ext/cfg.toml", "k = 1\n")

        let application = try await fixture.makeApplication()
        let folderRecord = try #require(await application.openFolderReturningRecord(vault.path))
        let folderWindow = makeWindow()
        folderRecord.window = folderWindow
        folderRecord.workspace.tabs = [NoteTab(path: "a.md", loading: false)]
        folderRecord.workspace.selected = "a.md"

        _ = await application.openExternalURLs([externalMD, externalTOML])
        #expect(application.standaloneRecords.count == 2)
        let mdStandalone = application.standaloneRecords[0]
        let tomlStandalone = application.standaloneRecords[1]
        #expect(application.standaloneWindowControllers[mdStandalone.id]?.window != nil)
        #expect(application.standaloneWindowControllers[tomlStandalone.id]?.window != nil)

        // ⌘W 路由到轻量窗本身，绝不关闭文件夹窗标签
        let activeStandaloneWindow = try #require(application.standaloneWindowControllers[mdStandalone.id]?.window)
        switch CloseCommandRouter.target(for: activeStandaloneWindow, in: application) {
        case let .window(target):
            #expect(target === activeStandaloneWindow)
        case .tab, .none:
            Issue.record("轻量窗上的 ⌘W 必须直接路由到关闭窗口")
        }
        // M21 菜单枚举契约保持不变
        #expect(CloseMenuCommand.allCases.map(\.titleKey) == ["Close Tab", "Close All Tabs", "Close Window"])

        // 激活 Markdown 单文件窗
        application.becameActiveStandalone(mdStandalone)
        #expect(!CloseMenuCommand.allTabs.isEnabled(application: application))
        let mdMenu = HortusCommandAvailability(application: application)
        #expect(mdMenu.isStandalone)
        #expect(!mdMenu.canNewNote)
        #expect(!mdMenu.canNewFolder)
        #expect(!mdMenu.canCloseAllTabs)
        #expect(!mdMenu.canQuickOpen)
        #expect(!mdMenu.canSearchNotes)
        #expect(!mdMenu.canShowTerminal)
        #expect(!mdMenu.canClearTerminal)
        #expect(!mdMenu.canSendNotePathToTerminal)
        #expect(!mdMenu.canSendSelectionToTerminal)
        #expect(!mdMenu.canNewShell)
        #expect(!mdMenu.canShowAgent)
        #expect(!mdMenu.canToggleLeftSidebar)
        #expect(!mdMenu.canResetLayout)
        #expect(mdMenu.canSave)
        #expect(mdMenu.canToggleView)
        #expect(mdMenu.canAlignTableSource)
        #expect(mdMenu.canToggleSourceMode)
        #expect(mdMenu.canToggleRightSidebar)

        // 激活 TOML 轻量窗：右侧大纲与源码模式亦禁用
        application.becameActiveStandalone(tomlStandalone)
        let tomlMenu = HortusCommandAvailability(application: application)
        #expect(tomlMenu.isStandalone)
        #expect(!tomlMenu.canAlignTableSource)
        #expect(!tomlMenu.canToggleSourceMode)
        #expect(!tomlMenu.canToggleRightSidebar)

        // 切回文件夹窗：文件夹命令恢复
        application.becameActive(folderRecord)
        #expect(CloseMenuCommand.allTabs.isEnabled(application: application))
        let folderMenu = HortusCommandAvailability(application: application)
        #expect(!folderMenu.isStandalone)
        #expect(folderMenu.canNewNote)
        #expect(folderMenu.canQuickOpen)
        #expect(folderMenu.canSearchNotes)
        #expect(folderMenu.canShowTerminal)
        #expect(folderMenu.canToggleLeftSidebar)
        #expect(folderMenu.canResetLayout)

        // 通过真实 delegate 验证异步关窗清理，避免测试宿主执行系统的末窗退出流程。
        let registered = try #require(application.standaloneWindowControllers[mdStandalone.id])
        #expect(activeStandaloneWindow.delegate === registered)
        #expect(!registered.windowShouldClose(activeStandaloneWindow))
        try await settle { application.standaloneWindowControllers[mdStandalone.id] == nil }
        #expect(!activeStandaloneWindow.isVisible)
        #expect(application.standaloneRecords.map(\.id) == [tomlStandalone.id])
        #expect(folderRecord.workspace.tabs.map(\.path) == ["a.md"])

        // 窄窗 620 pt 标题安全宽度不溢出
        let narrowTitle = StandaloneToolbarLayout.maxTitleWidth(for: 620)
        #expect(narrowTitle >= 120 && narrowTitle <= 620 - 360)

        await fixture.shutdown(application)
    }

    // MARK: - A3. DocumentIO 回退与符号链接、非递归监听、会话零污染与一键升格

    @Test func documentIOStandaloneFallbackSaveAndSymlinkPreservation() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let target1 = try fixture.writeFile("sym/target1.md", "# Target 1\n")
        let target2 = try fixture.writeFile("sym/target2.md", "# Target 2\n")
        let link = fixture.directory.appendingPathComponent("sym/link.md")
        try FileManager.default.createSymbolicLink(atPath: link.path, withDestinationPath: target1.path)

        let session = try fixture.core.openStandaloneDocument(path: link.path)
        let io = DocumentIO(session: session, url: URL(fileURLWithPath: session.canonicalPath()))
        // 强制 itemReplacementDirectory 失败，验证单文件路径自动回退 Rust 直写（temporary: ""）
        io.standaloneTemporaryDirectoryOverride = { _ in throw CocoaError(.fileWriteNoPermission) }

        let document = NoteDocument(
            io: io,
            initial: try session.initial(),
            prepareSourceStyles: false,
            standaloneDisplayPath: link.path
        )
        document.reading = false
        document.edited(range: NSRange(location: document.text.utf16.count, length: 0), replacement: "Saved via fallback.\n")
        await document.saveNow()

        #expect(!document.dirty)
        let saved1 = try String(contentsOf: target1, encoding: .utf8)
        #expect(saved1.contains("Saved via fallback."))
        let linkValues = try link.resourceValues(forKeys: [.isSymbolicLinkKey])
        #expect(linkValues.isSymbolicLink == true, "保存后符号链接本身不得被覆盖为普通文件")

        // 符号链接换靶后刷新，canonicalPath 与 DocumentIO.url 同步指向新目标
        try FileManager.default.removeItem(at: link)
        try FileManager.default.createSymbolicLink(atPath: link.path, withDestinationPath: target2.path)
        document.refresh()
        try await settle { document.text.contains("# Target 2") }
        #expect(document.canonicalPath == StandalonePathFormatting.realPath(for: target2.path))

        document.edited(range: NSRange(location: document.text.utf16.count, length: 0), replacement: "On target 2.\n")
        let closeResult = await document.prepareToClose()
        #expect(closeResult == .persisted)
        let saved2 = try String(contentsOf: target2, encoding: .utf8)
        #expect(saved2.contains("On target 2."))
    }

    @Test func standaloneWatcherDetectsExternalChangesIgnoresSiblingsAndCleansUpWithoutLeaks() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let watched = try fixture.writeFile("watch/watched.md", "# Initial\n")
        let sibling = try fixture.writeFile("watch/sibling.md", "# Sibling\n")

        let application = try await fixture.makeApplication()
        _ = await application.openExternalURLs([watched])
        weak let weakFirst = application.standaloneRecords.first
        weak let weakSecond: StandaloneDocumentController?
        do {
            let controller = try #require(application.standaloneRecords.first)
            try await settle(timeoutMs: 3000) { controller.hasActiveWatcher }
            // 等待 FSEvents 吸收建档时的初始历史事件后再验证同目录兄弟文件静默。
            try await Task.sleep(for: .milliseconds(400))
            let baselineExternalChanges = controller.externalChangeCount

            // 改同目录兄弟文件不触发本窗刷新
            try Data("# Sibling Updated\n".utf8).write(to: sibling, options: .atomic)
            try await Task.sleep(for: .milliseconds(500))
            #expect(controller.externalChangeCount == baselineExternalChanges)

            // 无未保存修改时外部覆写 → 2 秒内自动刷新
            try Data("# External V2\n".utf8).write(to: watched, options: .atomic)
            try await settle(timeoutMs: 2500) { controller.document.text.contains("# External V2") }
            #expect(controller.document.text.contains("# External V2"))
            #expect(controller.externalChangeCount > baselineExternalChanges)

            // 有未保存修改时外部覆写 → 进入冲突状态，ConflictCopy 经 OpenRouter 路由开新轻量窗
            controller.document.edited(range: NSRange(location: 0, length: 0), replacement: "Local dirty\n")
            #expect(controller.document.dirty)
            try Data("# External V3 Conflict\n".utf8).write(to: watched, options: .atomic)
            try await settle(timeoutMs: 2500) { controller.document.issue == .conflict }
            #expect(controller.document.issue == .conflict)

            await controller.document.saveNow(.conflictCopy)
            try await settle(timeoutMs: 3000) { application.standaloneRecords.count == 2 }
            #expect(application.standaloneRecords.count == 2)
            weakSecond = application.standaloneRecords[1]

            // 关闭全部轻量窗后监听线程完全停止且控制器可释放（无强引用循环）
            for item in Array(application.standaloneRecords) {
                await application.closeStandaloneAfterPromotion(item)
                #expect(!item.hasActiveWatcher)
            }
        }
        #expect(application.standaloneRecords.isEmpty)
        try await settle(timeoutMs: 1000) { weakFirst == nil && weakSecond == nil }
        #expect(weakFirst == nil)
        #expect(weakSecond == nil)
        await fixture.shutdown(application)
    }

    @Test func standaloneNeverPollutesSessionTomlOrLayoutTomlInPureAndCoexistenceModes() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let vault = try fixture.makeDirectory("vault")
        _ = try fixture.writeFile("vault/in_vault.md", "# In Vault\n")
        let external = try fixture.writeFile(
            "ext/standalone.md",
            """
            # Standalone

            ```mermaid
            flowchart LR
                A --> B
            ```
            """
        )

        let initialSession = """
        last_vault = "\(vault.path)"

        [[recent]]
        path = "\(vault.path)"
        tabs = ["in_vault.md"]
        selected = "in_vault.md"

        [[windows]]
        id = "win-baseline"
        path = "\(vault.path)"
        tabs = ["in_vault.md"]
        selected = "in_vault.md"
        """
        let initialLayout = """
        version = 1

        [regions.left]
        size = 277.0
        visible = true

        [regions.right]
        size = 266.0
        visible = true
        """
        try Data(initialSession.utf8).write(to: fixture.sessionFile)
        try Data(initialLayout.utf8).write(to: fixture.layoutFile)

        let baselineSessionBytes = try Data(contentsOf: fixture.sessionFile)
        let baselineLayoutBytes = try Data(contentsOf: fixture.layoutFile)

        // 链路 1：纯轻量模式冷启动 → 切阅读/编辑、切源码、展开/改宽大纲、进出专注、关窗与退出清理
        let pureApp = try await fixture.makeApplication()
        _ = await pureApp.openExternalURLs([external])
        let pureController = try #require(pureApp.standaloneRecords.first)
        let pureWindow = try #require(pureApp.standaloneWindowControllers[pureController.id]?.window)
        pureController.toggleOutline()
        pureController.outlineWidth = 312
        await pureController.toggleCurrentSourceMode()
        await pureController.toggleCurrentView()
        await pureController.toggleCurrentView()
        pureController.enterFocus(block: 0)
        pureController.exitFocus(restore: false)
        pureWindow.setContentSize(NSSize(width: 700, height: 520))
        await pureApp.closeStandaloneAfterPromotion(pureController)
        await fixture.shutdown(pureApp)
        try await Task.sleep(for: .milliseconds(350))

        #expect(try Data(contentsOf: fixture.sessionFile) == baselineSessionBytes)
        #expect(try Data(contentsOf: fixture.layoutFile) == baselineLayoutBytes)

        // 链路 2：文件夹窗 + 轻量窗共存 → 在轻量窗执行同样操作并关轻量窗 → 两份文件零变化
        let mixedApp = try await fixture.makeApplication()
        await mixedApp.start(arguments: ["Hortus"], core: fixture.core)
        try await settle { mixedApp.ready && mixedApp.initial.workspace.root != nil }
        try await Task.sleep(for: .milliseconds(400))

        let coexistenceSessionBefore = try Data(contentsOf: fixture.sessionFile)
        let coexistenceLayoutBefore = try Data(contentsOf: fixture.layoutFile)

        _ = await mixedApp.openExternalURLs([external])
        let mixedStandalone = try #require(mixedApp.standaloneRecords.first)
        let mixedWindow = try #require(mixedApp.standaloneWindowControllers[mixedStandalone.id]?.window)
        mixedStandalone.toggleOutline()
        mixedStandalone.outlineWidth = 330
        await mixedStandalone.toggleCurrentSourceMode()
        await mixedStandalone.toggleCurrentView()
        await mixedStandalone.toggleCurrentView()
        mixedWindow.setContentSize(NSSize(width: 680, height: 500))
        mixedApp.requestCloseStandalone(mixedStandalone, terminateIfLast: false)
        try await settle { mixedApp.standaloneRecords.isEmpty }
        try await Task.sleep(for: .milliseconds(400))

        #expect(try Data(contentsOf: fixture.sessionFile) == coexistenceSessionBefore)
        #expect(try Data(contentsOf: fixture.layoutFile) == coexistenceLayoutBefore)

        await fixture.shutdown(mixedApp)
    }

    @Test func openContainingFolderPromotesNormalAndKeepsDirtyHiddenFileUnlocked() async throws {
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }

        let dir = try fixture.makeDirectory("project")
        let normalFile = try fixture.writeFile("project/readme.md", "# Readme\n")
        let hiddenFile = try fixture.writeFile("project/.secret.md", "# Secret\n")

        let application = try await fixture.makeApplication()

        // 1. 常规脏文件升格：落盘 → 打开所在文件夹并开标签 → 关闭原轻量窗
        _ = await application.openExternalURLs([normalFile])
        let normalController = try #require(application.standaloneRecords.first)
        normalController.document.edited(
            range: NSRange(location: normalController.document.text.utf16.count, length: 0),
            replacement: "Promoted body.\n"
        )
        #expect(normalController.document.dirty)

        let promotedNormal = await normalController.openContainingFolder()
        #expect(promotedNormal)
        #expect(application.standaloneRecords.isEmpty)
        let savedNormal = try String(contentsOf: normalFile, encoding: .utf8)
        #expect(savedNormal.contains("Promoted body."))
        let folderRecord = try #require(application.existingFolderWindow(matchingDirectory: dir.path))
        try await settle { folderRecord.workspace.tabs.contains(where: { $0.path == "readme.md" && !$0.loading }) }
        #expect(folderRecord.workspace.selected == "readme.md")

        // 2. 隐藏脏文件升格：落盘 → 打开/激活所在文件夹 → 提示并保留原轻量窗 → 解除锁定仍可继续编辑保存
        _ = await application.openExternalURLs([hiddenFile])
        let hiddenController = try #require(application.standaloneRecords.first)
        hiddenController.document.edited(
            range: NSRange(location: hiddenController.document.text.utf16.count, length: 0),
            replacement: "First hidden edit.\n"
        )
        #expect(hiddenController.document.dirty)

        let promotedHidden = await hiddenController.openContainingFolder()
        #expect(promotedHidden)
        #expect(try String(contentsOf: hiddenFile, encoding: .utf8).contains("First hidden edit."))
        #expect(application.standaloneRecords.contains(where: { $0 === hiddenController }))
        #expect(hiddenController.noticeMessage != nil)
        #expect(!hiddenController.closing)
        #expect(!hiddenController.preparingClose)

        // 验证编辑器绝未锁死：继续编辑并落盘成功
        hiddenController.document.edited(
            range: NSRange(location: hiddenController.document.text.utf16.count, length: 0),
            replacement: "Second hidden edit.\n"
        )
        #expect(hiddenController.document.dirty)
        await hiddenController.saveAllDocuments()
        #expect(!hiddenController.document.dirty)
        let savedHidden = try String(contentsOf: hiddenFile, encoding: .utf8)
        #expect(savedHidden.contains("First hidden edit."))
        #expect(savedHidden.contains("Second hidden edit."))

        await fixture.shutdown(application)
    }

    @Test func coldStandalonePromotionKeepsApplicationAliveUntilAllWindowsClose() async throws {
        let sender = NSApplication.shared
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }
        let note = try fixture.writeFile("project/readme.md", "# Readme\n")
        let otherNote = try fixture.writeFile("elsewhere/other.md", "# Other\n")
        let application = try await fixture.makeApplication()
        let delegate = AppDelegate()
        delegate.application = application

        await application.openExternalURLs([note])
        let controller = try #require(application.standaloneRecords.first)
        let standaloneWindow = try #require(application.standaloneWindowControllers[controller.id]?.window)
        let folderRecord = application.initial
        #expect(application.standaloneRecords.count == 1)
        #expect(folderRecord.window == nil)
        #expect(application.vaultWindowControllers.isEmpty)

        application.presentsVaultWindows = true
        let closeCounter = CloseEventCounter()
        let closeObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification, object: standaloneWindow, queue: .main
        ) { _ in
            MainActor.assumeIsolated {
                closeCounter.count += 1
                #expect(application.standaloneRecords.isEmpty)
                #expect(application.vaultWindowControllers.count == 1)
                #expect(folderRecord.window != nil)
                #expect(folderRecord.window === application.vaultWindowControllers[folderRecord.id]?.window)
                #expect(folderRecord.workspace.selected == "readme.md")
                #expect(!delegate.applicationShouldTerminateAfterLastWindowClosed(sender))
            }
        }
        #expect(await controller.openContainingFolder())
        NotificationCenter.default.removeObserver(closeObserver)
        #expect(closeCounter.count == 1)
        #expect(!standaloneWindow.isVisible)

        #expect(folderRecord.window?.delegate is VaultWindowController)
        try await settle { folderRecord.workspace.current?.document != nil }
        #expect(folderRecord.workspace.current?.document != nil)
        #expect(folderRecord.workspace.selected == "readme.md")

        // 先关闭主窗，再关闭最后一个轻量窗；测试宿主继续运行以便检查退出判定。
        await application.openExternalURLs([otherNote])
        let otherController = try #require(application.standaloneRecords.first)
        #expect(application.standaloneWindowControllers[otherController.id]?.window != nil)
        application.requestClose(folderRecord)
        try await settle { folderRecord.window == nil }
        #expect(folderRecord.window == nil)
        #expect(application.vaultWindowControllers.isEmpty)
        application.requestCloseStandalone(otherController, terminateIfLast: false)
        try await settle { otherController.window == nil }
        #expect(otherController.window == nil)
        #expect(delegate.applicationShouldTerminateAfterLastWindowClosed(sender))

        // Dock 重开时空窗已经同步绑定。
        #expect(delegate.applicationShouldHandleReopen(sender, hasVisibleWindows: false))
        #expect(application.vaultWindowControllers.count == 1)
        #expect(folderRecord.window != nil)
        defer { folderRecord.window?.close() }
        #expect(folderRecord.workspace.root == nil)
        #expect(!delegate.applicationShouldTerminateAfterLastWindowClosed(sender))

        await fixture.shutdown(application)
    }

    @Test func mountedStandaloneEditorAndReaderKeepWindowMetadataInSync() async throws {
        _ = NSApplication.shared
        let fixture = try M23Fixture()
        defer { fixture.cleanup() }
        let source = try fixture.writeFile("first/note.md", "# First\n")
        let editorRefresh = try fixture.writeFile("second/note.md", "# Editor refresh\n")
        let editorUseDisk = try fixture.writeFile("third/note.md", "# Editor use disk\n")
        let readerRefresh = try fixture.writeFile("fourth/note.md", "# Reader refresh\n")
        let readerUseDisk = try fixture.writeFile("fifth/note.txt", "Reader use disk\n")
        let link = fixture.directory.appendingPathComponent("alias")
        let pendingLink = fixture.directory.appendingPathComponent("incoming")
        let files = FileManager.default
        try files.createSymbolicLink(at: link, withDestinationURL: source)

        let application = try await fixture.makeApplication()
        await application.openExternalURLs([link])
        let controller = try #require(application.standaloneRecords.first)
        let document = controller.document
        // 单独验证文档回调，避免监听器先更新控制器而掩盖回归。
        await controller.stopWatchingAndWait()
        let windowController = try #require(application.standaloneWindowControllers[controller.id])
        let window = try #require(windowController.window)
        windowController.show()

        func retarget(to target: URL) throws {
            try files.createSymbolicLink(at: pendingLink, withDestinationURL: target)
            guard rename(pendingLink.path, link.path) == 0 else {
                throw POSIXError(.init(rawValue: errno) ?? .EIO)
            }
        }

        func expectMetadata(at target: URL, sourceLocation: SourceLocation = #_sourceLocation) throws {
            let canonical = try #require(StandalonePathFormatting.realPath(for: target.path), sourceLocation: sourceLocation)
            #expect(document.canonicalPath == canonical, sourceLocation: sourceLocation)
            #expect(controller.canonicalPath == canonical, sourceLocation: sourceLocation)
            #expect(controller.parentDir == URL(fileURLWithPath: canonical).deletingLastPathComponent().path,
                    sourceLocation: sourceLocation)
            #expect(window.representedURL == URL(fileURLWithPath: canonical), sourceLocation: sourceLocation)
        }

        try await settle {
            controller.window === window && document.viewOwner is NoteText.EditorCoordinator
                && controller.textView?.window === window && controller.textView?.isEditable == true
        }
        let editor = try #require(document.viewOwner as? NoteText.EditorCoordinator)
        let editorView = try #require(editor.view)
        #expect(editorView.window === window)
        try expectMetadata(at: source)

        try retarget(to: editorRefresh)
        document.refresh()
        try await settle { document.text == "# Editor refresh\n" }
        #expect(document.text == "# Editor refresh\n")
        try expectMetadata(at: editorRefresh)

        // 同一路径权限变化只走状态回调，编辑视图必须能够锁定并恢复。
        try files.setAttributes([.posixPermissions: 0o444], ofItemAtPath: editorRefresh.path)
        document.refresh()
        try await settle { document.readOnlyReason != nil && !editorView.isEditable }
        #expect(document.readOnlyReason != nil)
        #expect(!editorView.isEditable)
        try files.setAttributes([.posixPermissions: 0o644], ofItemAtPath: editorRefresh.path)
        document.refresh()
        try await settle { document.readOnlyReason == nil && editorView.isEditable }
        #expect(document.readOnlyReason == nil)
        #expect(editorView.isEditable)
        #expect(document.viewOwner === editor)
        #expect(document.mountedTextView === editorView)
        #expect(document.onStateChange != nil)

        editorView.insertText("Draft ", replacementRange: NSRange(location: 0, length: 0))
        try await settle(timeoutMs: 500) { window.isDocumentEdited }
        #expect(document.dirty)
        #expect(window.isDocumentEdited)
        try retarget(to: editorUseDisk)
        await document.useDisk()
        #expect(document.text == "# Editor use disk\n")
        try expectMetadata(at: editorUseDisk)
        #expect(!document.dirty)
        try await settle { !window.isDocumentEdited }
        #expect(!window.isDocumentEdited)

        await controller.toggleCurrentView()
        try await settle {
            document.viewOwner is ReadingText.Coordinator
                && controller.textView?.window === window && controller.textView?.isReading == true
        }
        let reader = try #require(document.viewOwner as? ReadingText.Coordinator)
        #expect(reader.view?.window === window)
        #expect(document.onStateChange == nil)
        controller.toggleOutline()
        #expect(controller.outlineVisible)

        try retarget(to: readerRefresh)
        document.refresh()
        try await settle { document.text == "# Reader refresh\n" }
        #expect(document.text == "# Reader refresh\n")
        try expectMetadata(at: readerRefresh)

        try retarget(to: readerUseDisk)
        await document.useDisk()
        #expect(document.text == "Reader use disk\n")
        try expectMetadata(at: readerUseDisk)
        #expect(document.viewOwner === reader)
        #expect(!document.isMarkdown)
        #expect(!controller.outlineVisible)

        await fixture.shutdown(application)
    }

    // MARK: - 测试夹具

    @MainActor
    private final class M23Fixture {
        let directory: URL
        let configDir: URL
        let cacheDir: URL
        let core: WorkspaceCore

        var sessionFile: URL { cacheDir.appendingPathComponent("session.toml") }
        var layoutFile: URL { configDir.appendingPathComponent("layout.toml") }

        init() throws {
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m23-\(UUID().uuidString)")
            configDir = directory.appendingPathComponent("config")
            cacheDir = directory.appendingPathComponent("cache")
            try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
            core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        }

        @discardableResult
        func makeDirectory(_ relative: String) throws -> URL {
            let url = directory.appendingPathComponent(relative)
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            return url
        }

        @discardableResult
        func writeFile(_ relative: String, _ content: String) throws -> URL {
            let url = directory.appendingPathComponent(relative)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(content.utf8).write(to: url)
            return url
        }

        func makeApplication() async throws -> ApplicationWorkspace {
            let app = ApplicationWorkspace()
            app.core = core
            await app.bootstrapCoreIfNeeded(core: core)
            return app
        }

        func shutdown(_ application: ApplicationWorkspace) async {
            await withCheckedContinuation { continuation in
                application.beginShutdownCleanup {
                    continuation.resume()
                }
            }
        }

        func cleanup() {
            try? FileManager.default.removeItem(at: directory)
        }
    }

    private func settle(timeoutMs: Int = 5000, _ predicate: () -> Bool) async throws {
        let attempts = max(1, timeoutMs / 10)
        for _ in 0..<attempts where !predicate() {
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}
